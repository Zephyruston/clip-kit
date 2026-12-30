//! Session D-Bus bridge between clip-kit and the GNOME Shell extension.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use zbus::connection::Builder as ConnectionBuilder;
use zbus::fdo::DBusProxy;
use zbus::{Connection, Proxy};

use crate::content::{Content, MAX_IMAGE_BYTES, MAX_TEXT_BYTES, mime_allowed, text_mime_allowed};
use crate::spool::{Spool, SpoolError};
use crate::worker::{CoreCommand, CoreEvent};

pub const PROTOCOL_VERSION: u32 = 2;
pub const APP_BUS_NAME: &str = "org.clipkit.ClipKit";
pub const APP_OBJECT_PATH: &str = "/org/clipkit/ClipKit";
pub const APP_INTERFACE: &str = "org.clipkit.ClipKit";
pub const EXT_BUS_NAME: &str = "org.clipkit.ClipKit.Extension";
pub const EXT_OBJECT_PATH: &str = "/org/clipkit/ClipKit/Extension";
pub const EXT_INTERFACE: &str = "org.clipkit.ClipKit.Extension";
pub const APP_ID: &str = "org.clipkit.ClipKit";

const EXTENSION_WRITE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Error)]
pub enum BridgeError {
    #[error("d-bus error: {0}")]
    Dbus(#[from] zbus::Error),
    #[error("d-bus fdo error: {0}")]
    Fdo(#[from] zbus::fdo::Error),
    #[error("invalid extension info: {0}")]
    InvalidInfo(String),
    #[error("extension protocol mismatch: expected {expected}, got {got}")]
    ProtocolMismatch { expected: u32, got: u32 },
    #[error("extension rejected config: {0}")]
    ConfigRejected(String),
    #[error("extension rejected clipboard write")]
    ExtensionRejected,
    #[error("another clip-kit instance is already running")]
    AlreadyRunning,
    #[error(transparent)]
    Spool(#[from] SpoolError),
    #[error("bridge service error: {0}")]
    Startup(String),
    #[error("failed to spawn bridge thread: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("bridge thread did not stop within timeout")]
    ShutdownTimeout,
    #[error("bridge thread panicked")]
    ThreadPanicked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeEvent {
    Toggle,
    ExtensionStatus { online: bool },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExtensionInfo {
    pub protocol: u32,
    pub uuid: String,
    #[serde(default)]
    pub shell: String,
}

/// Auto-paste configuration owned by the extension schema (protocol v2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoPasteConfig {
    pub auto_paste: bool,
    pub default_paste_keybinding: String,
    pub paste_keybindings: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct GetConfigResponse {
    ok: bool,
    #[serde(default)]
    error: String,
    #[serde(default)]
    config: Option<AutoPasteConfig>,
}

#[derive(Debug, Deserialize)]
struct SetConfigResponse {
    ok: bool,
    #[serde(default)]
    error: String,
}

/// Blocking client for the extension's exported D-Bus interface.
#[derive(Clone)]
pub struct ExtensionClient {
    conn: Arc<Connection>,
}

impl ExtensionClient {
    pub fn connect() -> Result<Self, BridgeError> {
        Self::connect_with_timeout(EXTENSION_WRITE_TIMEOUT)
    }

    pub fn connect_with_timeout(timeout: Duration) -> Result<Self, BridgeError> {
        let conn = zbus::block_on(ConnectionBuilder::session().method_timeout(timeout).build())?;
        Ok(Self {
            conn: Arc::new(conn),
        })
    }

    pub fn with_connection(conn: Arc<Connection>) -> Self {
        Self { conn }
    }

    pub fn is_online(&self) -> bool {
        let Ok(name) = zbus::names::BusName::try_from(EXT_BUS_NAME) else {
            return false;
        };
        zbus::block_on(async {
            let Ok(dbus) = DBusProxy::new(self.conn.as_ref()).await else {
                return false;
            };
            dbus.name_has_owner(name).await.unwrap_or(false)
        })
    }

    pub fn get_info(&self) -> Result<ExtensionInfo, BridgeError> {
        zbus::block_on(self.get_info_async())
    }

    async fn get_info_async(&self) -> Result<ExtensionInfo, BridgeError> {
        let proxy = Proxy::new(
            self.conn.as_ref(),
            EXT_BUS_NAME,
            EXT_OBJECT_PATH,
            EXT_INTERFACE,
        )
        .await?;
        let raw: String = proxy.call("GetInfo", &()).await?;
        serde_json::from_str(&raw).map_err(|error| BridgeError::InvalidInfo(error.to_string()))
    }

    /// Fetch extension info and verify protocol compatibility.
    pub fn handshake(&self) -> Result<ExtensionInfo, BridgeError> {
        zbus::block_on(self.handshake_async())
    }

    async fn handshake_async(&self) -> Result<ExtensionInfo, BridgeError> {
        let info = self.get_info_async().await?;
        if info.protocol != PROTOCOL_VERSION {
            return Err(BridgeError::ProtocolMismatch {
                expected: PROTOCOL_VERSION,
                got: info.protocol,
            });
        }
        Ok(info)
    }

    pub fn set_clipboard(
        &self,
        mime: &str,
        size: u64,
        spool_path: &Path,
        write_id: u64,
    ) -> Result<bool, BridgeError> {
        let path = spool_path.to_str().ok_or(SpoolError::InvalidPath)?;
        zbus::block_on(async {
            let proxy = Proxy::new(
                self.conn.as_ref(),
                EXT_BUS_NAME,
                EXT_OBJECT_PATH,
                EXT_INTERFACE,
            )
            .await?;
            let ok: bool = proxy
                .call("SetClipboard", &(mime, size, path, write_id))
                .await?;
            Ok(ok)
        })
    }

    pub fn get_auto_paste_config(&self) -> Result<AutoPasteConfig, BridgeError> {
        zbus::block_on(async {
            let proxy = Proxy::new(
                self.conn.as_ref(),
                EXT_BUS_NAME,
                EXT_OBJECT_PATH,
                EXT_INTERFACE,
            )
            .await?;
            let raw: String = proxy.call("GetAutoPasteConfig", &()).await?;
            let response: GetConfigResponse = serde_json::from_str(&raw)
                .map_err(|error| BridgeError::InvalidInfo(error.to_string()))?;
            if !response.ok {
                return Err(BridgeError::ConfigRejected(response.error));
            }
            response
                .config
                .ok_or_else(|| BridgeError::InvalidInfo("missing auto-paste config".to_owned()))
        })
    }

    pub fn set_auto_paste_config(&self, config: &AutoPasteConfig) -> Result<(), BridgeError> {
        zbus::block_on(async {
            let proxy = Proxy::new(
                self.conn.as_ref(),
                EXT_BUS_NAME,
                EXT_OBJECT_PATH,
                EXT_INTERFACE,
            )
            .await?;
            let raw: String = proxy
                .call(
                    "SetAutoPasteConfig",
                    &(
                        config.auto_paste,
                        config.default_paste_keybinding.as_str(),
                        config.paste_keybindings.as_slice(),
                    ),
                )
                .await?;
            let response: SetConfigResponse = serde_json::from_str(&raw)
                .map_err(|error| BridgeError::InvalidInfo(error.to_string()))?;
            if response.ok {
                Ok(())
            } else {
                Err(BridgeError::ConfigRejected(response.error))
            }
        })
    }

    pub fn activate_panel(&self, app_id: &str, center: bool) -> Result<bool, BridgeError> {
        zbus::block_on(async {
            let proxy = Proxy::new(
                self.conn.as_ref(),
                EXT_BUS_NAME,
                EXT_OBJECT_PATH,
                EXT_INTERFACE,
            )
            .await?;
            let ok: bool = proxy.call("ActivatePanel", &(app_id, center)).await?;
            Ok(ok)
        })
    }

    /// Ask the app service to toggle the panel (used by tests / CLI integration).
    pub fn toggle_app(&self) -> Result<(), BridgeError> {
        zbus::block_on(async {
            let proxy = Proxy::new(
                self.conn.as_ref(),
                APP_BUS_NAME,
                APP_OBJECT_PATH,
                APP_INTERFACE,
            )
            .await?;
            let _: () = proxy.call("Toggle", &()).await?;
            Ok(())
        })
    }
}

/// Returns true when another clip-kit instance already owns the app bus name.
///
/// Used as a cheap preflight before opening the store/spool so a duplicate launch
/// does not run orphan cleanup against a live instance.
pub fn running_instance_exists() -> Result<bool, BridgeError> {
    let conn = zbus::block_on(
        ConnectionBuilder::session()
            .method_timeout(Duration::from_secs(2))
            .build(),
    )?;
    let name = zbus::names::BusName::try_from(APP_BUS_NAME)
        .map_err(|_| BridgeError::Startup("invalid app bus name".to_owned()))?;
    zbus::block_on(async {
        let dbus = DBusProxy::new(&conn).await?;
        Ok(dbus.name_has_owner(name).await?)
    })
}

/// Toggle the panel of a running clip-kit app (CLI `clip-kit toggle`).
pub fn toggle_running_app() -> Result<(), BridgeError> {
    let conn = zbus::block_on(
        ConnectionBuilder::session()
            .method_timeout(Duration::from_secs(2))
            .build(),
    )?;
    zbus::block_on(async {
        let proxy = Proxy::new(&conn, APP_BUS_NAME, APP_OBJECT_PATH, APP_INTERFACE).await?;
        let _: Option<()> = proxy
            .call_with_flags("Toggle", zbus::proxy::MethodFlags::NO_AUTO_START, &())
            .await?;
        Ok(())
    })
}

/// Write content back to the system clipboard through the extension.
///
/// The spool file is removed on every path (success, rejection, timeout, error).
pub fn write_back_via_extension(
    extension: &ExtensionClient,
    spool: &Spool,
    content: &Content,
    write_id: u64,
) -> Result<(), BridgeError> {
    let path = spool.write(content.bytes())?;
    let result = (|| -> Result<(), BridgeError> {
        let ok = extension.set_clipboard(
            content.mime(),
            content.bytes().len() as u64,
            &path,
            write_id,
        )?;
        if ok {
            Ok(())
        } else {
            Err(BridgeError::ExtensionRejected)
        }
    })();
    spool.remove(&path);
    result
}

/// Write back through the extension and report the result/cancel the write guard on failure.
pub fn write_back_with_guard(
    extension: &ExtensionClient,
    spool: &Spool,
    content: &Content,
    write_id: u64,
    core_tx: &Sender<CoreCommand>,
    events: &Sender<CoreEvent>,
) -> Result<(), BridgeError> {
    let result = write_back_via_extension(extension, spool, content, write_id);
    let ok = result.is_ok();
    if !ok {
        let _ = core_tx.send(CoreCommand::CancelWrite { write_id });
    }
    let _ = events.send(CoreEvent::ExtensionWriteResult { write_id, ok });
    tracing::info!(event = "writeback", write_id, ok);
    result
}

/// App-side D-Bus service (`org.clipkit.ClipKit`).
pub struct AppService {
    core_tx: Mutex<Sender<CoreCommand>>,
    ui_tx: Mutex<Sender<BridgeEvent>>,
    spool: Spool,
    paused: AtomicBool,
}

impl AppService {
    pub fn new(core_tx: Sender<CoreCommand>, ui_tx: Sender<BridgeEvent>, spool: Spool) -> Self {
        Self {
            core_tx: Mutex::new(core_tx),
            ui_tx: Mutex::new(ui_tx),
            spool,
            paused: AtomicBool::new(false),
        }
    }

    fn process_capture(&self, mime: &str, size: u64, spool_path: &str, hint_write_id: u64) -> bool {
        let path = PathBuf::from(spool_path);
        let max_size = if text_mime_allowed(mime) {
            MAX_TEXT_BYTES as u64
        } else if mime_allowed(mime) {
            MAX_IMAGE_BYTES as u64
        } else {
            self.spool.remove(&path);
            return false;
        };
        if size == 0 || size > max_size {
            self.spool.remove(&path);
            return false;
        }
        if let Err(error) = self.spool.validate_pending(&path, size) {
            tracing::warn!(event = "capture_rejected", error = %error);
            return false;
        }
        if self.paused.load(Ordering::Relaxed) {
            self.spool.remove(&path);
            return true;
        }
        let Ok(core_tx) = self.core_tx.lock() else {
            self.spool.remove(&path);
            return false;
        };
        let command = CoreCommand::CaptureFromSpool {
            mime: mime.to_owned(),
            size,
            spool_path: path.clone(),
            hint_write_id,
            spool: self.spool.clone(),
        };
        let ok = core_tx.send(command).is_ok();
        if !ok {
            self.spool.remove(&path);
        }
        ok
    }
}

#[zbus::interface(name = "org.clipkit.ClipKit")]
impl AppService {
    #[zbus(name = "Toggle")]
    fn toggle(&self) {
        if let Ok(ui_tx) = self.ui_tx.lock() {
            let _ = ui_tx.send(BridgeEvent::Toggle);
        }
    }

    #[zbus(name = "Capture")]
    fn capture(&self, mime: String, size: u64, spool_path: String, hint_write_id: u64) -> bool {
        self.process_capture(&mime, size, &spool_path, hint_write_id)
    }

    #[zbus(name = "GetProtocolVersion")]
    fn get_protocol_version(&self) -> u32 {
        PROTOCOL_VERSION
    }

    #[zbus(name = "PauseCapture")]
    fn pause_capture(&self) {
        self.paused.store(true, Ordering::Relaxed);
    }

    #[zbus(name = "ResumeCapture")]
    fn resume_capture(&self) {
        self.paused.store(false, Ordering::Relaxed);
    }
}

/// Running app D-Bus service.
pub struct AppServer {
    shutdown: Option<Sender<()>>,
    join: Option<JoinHandle<()>>,
}

impl AppServer {
    pub fn start(
        core_tx: Sender<CoreCommand>,
        ui_tx: Sender<BridgeEvent>,
        spool: Spool,
    ) -> Result<Self, BridgeError> {
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), BridgeError>>();
        let (shutdown_tx, shutdown_rx) = mpsc::channel::<()>();
        let join = thread::Builder::new()
            .name("clipkit-dbus".to_owned())
            .spawn(move || {
                let service = AppService::new(core_tx, ui_tx, spool);
                let setup: Result<Connection, BridgeError> = zbus::block_on(async {
                    let connection = ConnectionBuilder::session()
                        .serve_at(APP_OBJECT_PATH, service)
                        .method_timeout(EXTENSION_WRITE_TIMEOUT)
                        .build()
                        .await?;
                    // DoNotQueue only: never queue behind or replace an existing instance.
                    let flags = zbus::fdo::RequestNameFlags::DO_NOT_QUEUE;
                    match connection
                        .request_name_with_flags(APP_BUS_NAME, flags)
                        .await
                    {
                        Ok(zbus::fdo::RequestNameReply::PrimaryOwner) => Ok(connection),
                        Ok(reply) => {
                            tracing::debug!(event = "dbus_name_unavailable", reply = %reply);
                            Err(BridgeError::AlreadyRunning)
                        }
                        Err(zbus::Error::NameTaken) => Err(BridgeError::AlreadyRunning),
                        Err(error) => Err(BridgeError::Dbus(error)),
                    }
                });
                match setup {
                    Ok(connection) => {
                        let _ = ready_tx.send(Ok(()));
                        let _ = shutdown_rx.recv();
                        let _ = zbus::block_on(connection.close());
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(error));
                    }
                }
            })?;
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Self {
                shutdown: Some(shutdown_tx),
                join: Some(join),
            }),
            Ok(Err(error)) => Err(error),
            Err(mpsc::RecvTimeoutError::Timeout) => Err(BridgeError::Startup(
                "D-Bus service startup timed out".to_owned(),
            )),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(BridgeError::Startup(
                "D-Bus service thread exited before startup".to_owned(),
            )),
        }
    }

    pub fn shutdown(mut self) -> Result<(), BridgeError> {
        self.stop()
    }

    fn stop(&mut self) -> Result<(), BridgeError> {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(join) = self.join.take() {
            return join_with_timeout(join, Duration::from_secs(2));
        }
        Ok(())
    }
}

impl Drop for AppServer {
    fn drop(&mut self) {
        if let Err(error) = self.stop() {
            tracing::warn!(event = "app_server_stop_failed", error = %error);
        }
    }
}

fn join_with_timeout(join: JoinHandle<()>, timeout: Duration) -> Result<(), BridgeError> {
    let deadline = Instant::now() + timeout;
    while !join.is_finished() {
        if Instant::now() >= deadline {
            return Err(BridgeError::ShutdownTimeout);
        }
        thread::sleep(Duration::from_millis(5));
    }
    join.join().map_err(|_| BridgeError::ThreadPanicked)
}

/// Handle for the extension online/protocol watcher thread.
pub struct ExtensionWatcher {
    shutdown: Option<Connection>,
    join: Option<JoinHandle<()>>,
}

impl ExtensionWatcher {
    pub fn shutdown(mut self) -> Result<(), BridgeError> {
        self.stop()
    }

    fn stop(&mut self) -> Result<(), BridgeError> {
        if let Some(conn) = self.shutdown.take() {
            let _ = zbus::block_on(conn.close());
        }
        if let Some(join) = self.join.take() {
            return join_with_timeout(join, Duration::from_secs(2));
        }
        Ok(())
    }
}

impl Drop for ExtensionWatcher {
    fn drop(&mut self) {
        if let Err(error) = self.stop() {
            tracing::warn!(event = "extension_watcher_stop_failed", error = %error);
        }
    }
}

async fn extension_handshake_online_async(client: &ExtensionClient) -> bool {
    match client.handshake_async().await {
        Ok(_) => true,
        Err(BridgeError::ProtocolMismatch { expected, got }) => {
            tracing::warn!(event = "extension_protocol_mismatch", expected, got);
            false
        }
        Err(error) => {
            tracing::debug!(event = "extension_handshake_failed", error = %error);
            false
        }
    }
}

/// Spawn a watcher thread that reports extension online/offline changes after handshake.
pub fn spawn_extension_watcher(
    events: Sender<BridgeEvent>,
) -> Result<ExtensionWatcher, BridgeError> {
    let conn = zbus::block_on(
        ConnectionBuilder::session()
            .method_timeout(EXTENSION_WRITE_TIMEOUT)
            .build(),
    )?;
    let control_conn = conn.clone();
    let Ok(name) = zbus::names::BusName::try_from(EXT_BUS_NAME) else {
        return Err(BridgeError::Startup(
            "invalid extension bus name".to_owned(),
        ));
    };
    let client = ExtensionClient::with_connection(Arc::new(conn.clone()));
    let join = thread::Builder::new()
        .name("clipkit-ext-watch".to_owned())
        .spawn(move || {
            let _keep_conn = conn;
            zbus::block_on(async move {
                let Ok(dbus) = DBusProxy::new(&_keep_conn).await else {
                    return;
                };
                // Subscribe before the initial probe so an owner change between the two
                // steps is delivered through the stream instead of being missed.
                let Ok(mut stream) = dbus
                    .receive_name_owner_changed_with_args(&[(0, EXT_BUS_NAME)])
                    .await
                else {
                    return;
                };
                let initial = dbus.name_has_owner(name).await.unwrap_or(false);
                let initial_online = if initial {
                    extension_handshake_online_async(&client).await
                } else {
                    false
                };
                if events
                    .send(BridgeEvent::ExtensionStatus {
                        online: initial_online,
                    })
                    .is_err()
                {
                    return;
                }
                while let Some(signal) = stream.next().await {
                    let owned = signal
                        .args()
                        .map(|args| args.new_owner().as_ref().is_some())
                        .unwrap_or(false);
                    let online = if owned {
                        extension_handshake_online_async(&client).await
                    } else {
                        false
                    };
                    if events
                        .send(BridgeEvent::ExtensionStatus { online })
                        .is_err()
                    {
                        break;
                    }
                }
                drop(dbus);
            });
        })?;
    Ok(ExtensionWatcher {
        shutdown: Some(control_conn),
        join: Some(join),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use crate::worker::{CoreEvent, WorkerHandle};
    use std::os::unix::fs::DirBuilderExt as _;

    fn open_test_spool(root: &Path) -> Spool {
        let runtime = root.join("runtime");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&runtime)
            .expect("runtime");
        Spool::open_at(runtime.join("clip-kit").join("spool")).expect("spool")
    }

    fn test_service() -> (
        tempfile::TempDir,
        AppService,
        mpsc::Receiver<CoreCommand>,
        mpsc::Receiver<BridgeEvent>,
    ) {
        let temp = tempfile::tempdir().expect("tempdir");
        let spool = open_test_spool(temp.path());
        let (core_tx, core_rx) = mpsc::channel();
        let (ui_tx, ui_rx) = mpsc::channel();
        let service = AppService::new(core_tx, ui_tx, spool);
        (temp, service, core_rx, ui_rx)
    }

    #[test]
    fn capture_consumes_spool_and_forwards_to_core() {
        let (_temp, service, core_rx, _ui_rx) = test_service();
        let bytes = "  hello 中文  ".as_bytes();
        let path = service.spool.write(bytes).unwrap();
        let path_str = path.to_str().unwrap().to_owned();
        assert!(service.process_capture(
            "text/plain;charset=utf-8",
            bytes.len() as u64,
            &path_str,
            42
        ));
        assert!(path.exists());
        match core_rx.recv_timeout(Duration::from_secs(1)).unwrap() {
            CoreCommand::CaptureFromSpool {
                mime,
                size,
                spool_path,
                hint_write_id,
                ..
            } => {
                assert_eq!(mime, "text/plain;charset=utf-8");
                assert_eq!(size, bytes.len() as u64);
                assert_eq!(spool_path, path);
                assert_eq!(hint_write_id, 42);
            }
            _ => panic!("expected CaptureFromSpool command"),
        }
        service.spool.remove(&path);
    }

    #[test]
    fn capture_rejects_unknown_mime_size_and_bad_paths() {
        let (_temp, service, core_rx, _ui_rx) = test_service();
        let path = service.spool.write(b"abc").unwrap();
        let path_str = path.to_str().unwrap().to_owned();
        assert!(!service.process_capture("text/html", 3, &path_str, 0));
        assert!(!path.exists());

        let path = service.spool.write(b"abc").unwrap();
        let path_str = path.to_str().unwrap().to_owned();
        assert!(!service.process_capture("text/plain", 4, &path_str, 0));
        assert!(!path.exists());

        let path = service.spool.write(b"abc").unwrap();
        let path_str = path.to_str().unwrap().to_owned();
        assert!(!service.process_capture("text/plain", 0, &path_str, 0));
        assert!(!path.exists());

        assert!(!service.process_capture("text/plain", 3, "/etc/passwd", 0));
        assert!(matches!(core_rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
    }

    #[test]
    fn pause_drops_capture_without_forwarding() {
        let (_temp, service, core_rx, _ui_rx) = test_service();
        let path = service.spool.write(b"abc").unwrap();
        let path_str = path.to_str().unwrap().to_owned();
        service.paused.store(true, Ordering::Relaxed);
        assert!(service.process_capture("text/plain", 3, &path_str, 0));
        assert!(!path.exists());
        assert!(matches!(core_rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        service.paused.store(false, Ordering::Relaxed);
    }

    #[test]
    fn toggle_emits_ui_event_and_protocol_version_is_stable() {
        let (_temp, service, _core_rx, ui_rx) = test_service();
        service.toggle();
        assert_eq!(
            ui_rx.recv_timeout(Duration::from_secs(1)).unwrap(),
            BridgeEvent::Toggle
        );
        assert_eq!(service.get_protocol_version(), PROTOCOL_VERSION);
    }

    #[test]
    fn extension_info_is_parsed_and_handshake_checks_protocol() {
        let info: ExtensionInfo =
            serde_json::from_str(r#"{"protocol":2,"uuid":"clip-kit@local","shell":"51.2"}"#)
                .unwrap();
        assert_eq!(info.protocol, 2);
        assert_eq!(info.uuid, "clip-kit@local");
        assert_eq!(info.shell, "51.2");
        let mismatch = BridgeError::ProtocolMismatch {
            expected: PROTOCOL_VERSION,
            got: 3,
        };
        assert!(mismatch.to_string().contains("expected 2, got 3"));
    }

    #[test]
    fn app_server_roundtrip_in_isolated_bus() {
        // Only run when explicitly requested inside an isolated dbus-run-session test.
        if std::env::var_os("CLIPKIT_TEST_ISOLATED_BUS").is_none() {
            return;
        }
        let connection = zbus::block_on(Connection::session()).expect("session bus");
        let temp = tempfile::tempdir().unwrap();
        let spool = open_test_spool(temp.path());
        let store = Store::open_at(temp.path().join("data")).unwrap();
        let (events_tx, events_rx) = mpsc::channel::<CoreEvent>();
        let worker = WorkerHandle::spawn(store, events_tx).unwrap();
        let (ui_tx, ui_rx) = mpsc::channel();
        let server = AppServer::start(worker.sender(), ui_tx, spool.clone()).unwrap();
        let client = ExtensionClient::connect().unwrap();

        let proxy = zbus::block_on(Proxy::new(
            &connection,
            APP_BUS_NAME,
            APP_OBJECT_PATH,
            APP_INTERFACE,
        ))
        .unwrap();
        let version: u32 = zbus::block_on(proxy.call("GetProtocolVersion", &())).unwrap();
        assert_eq!(version, PROTOCOL_VERSION);

        let path = spool.write("hello".as_bytes()).unwrap();
        let path_str = path.to_str().unwrap().to_owned();
        let ok: bool =
            zbus::block_on(proxy.call("Capture", &("text/plain", 5u64, path_str, 0u64))).unwrap();
        assert!(ok);
        match events_rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            CoreEvent::HistoryChanged => {}
            _ => panic!("expected history changed"),
        }
        assert!(!path.exists());

        client.toggle_app().unwrap();
        assert_eq!(
            ui_rx.recv_timeout(Duration::from_secs(1)).unwrap(),
            BridgeEvent::Toggle
        );
        worker.shutdown().unwrap();
        server.shutdown().expect("stop server");
    }
}
