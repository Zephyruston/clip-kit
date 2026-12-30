//! GPUI application runtime wiring: worker/bridge event forwarding, extension
//! operations thread, image loader and window lifecycle.

use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use std::time::Instant;

use futures::StreamExt as _;
use futures::channel::mpsc::{self as futures_mpsc, UnboundedSender};
use gpui::{App, AppContext as _, AsyncApp, KeyBinding, QuitMode, WindowHandle, WindowOptions};
use gpui_platform::application;

use crate::bridge::{
    APP_ID, AppServer, AutoPasteConfig, BridgeError, BridgeEvent, ExtensionClient, ExtensionWatcher,
};
use crate::content::Content;
use crate::spool::Spool;
use crate::store::MAX_ITEMS;
use crate::ui::images::{ImageKind, ImageLoader};
use crate::ui::input;
use crate::ui::panel::{
    ActivateSelected, ClosePanel, DeleteSelected, MoveDown, MovePageDown, MovePageUp, MoveUp,
    PanelDeps, PanelView, QuickSelect1, QuickSelect2, QuickSelect3, QuickSelect4, QuickSelect5,
    QuickSelect6, QuickSelect7, QuickSelect8, QuickSelect9, TogglePin, panel_window_options,
};
use crate::worker::{CoreCommand, CoreEvent, WorkerHandle};

const EXTENSION_OP_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
const EXTENSION_ACTIVATE_TIMEOUT: Duration = Duration::from_secs(1);
const FORWARDER_JOIN_TIMEOUT: Duration = Duration::from_secs(2);
const CANCEL_SET_CAP: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteFailure {
    ExtensionOffline,
    Rejected,
    Timeout,
    Unavailable,
    Cancelled,
    Other,
}

impl WriteFailure {
    pub fn reason(self) -> &'static str {
        match self {
            Self::ExtensionOffline => "扩展未连接",
            Self::Rejected => "扩展拒绝",
            Self::Timeout => "超时",
            Self::Unavailable => "内容不可用",
            Self::Cancelled => "已取消",
            Self::Other => "未知错误",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigError {
    Offline,
    InvalidShortcut,
    InvalidBindings,
    ReadFailed,
    WriteFailed,
    Other,
}

impl ConfigError {
    pub fn reason(self) -> &'static str {
        match self {
            Self::Offline => "扩展未连接",
            Self::InvalidShortcut => "快捷键格式无效",
            Self::InvalidBindings => "按应用快捷键格式无效",
            Self::ReadFailed => "读取配置失败",
            Self::WriteFailed => "保存配置失败",
            Self::Other => "未知错误",
        }
    }
}

pub enum ExtensionTask {
    ActivatePanel,
    WriteBack {
        content: Content,
        write_id: u64,
    },
    LoadAutoPasteConfig {
        request_id: u64,
    },
    SaveAutoPasteConfig {
        request_id: u64,
        config: AutoPasteConfig,
    },
    Shutdown,
}

pub enum UiEvent {
    Core(CoreEvent),
    Bridge(BridgeEvent),
    WriteFinished {
        write_id: u64,
        result: Result<(), WriteFailure>,
    },
    ImageReady {
        kind: ImageKind,
        id: i64,
    },
    AutoPasteConfigLoaded {
        request_id: u64,
        result: Result<AutoPasteConfig, ConfigError>,
    },
    AutoPasteConfigSaved {
        request_id: u64,
        result: Result<(), ConfigError>,
    },
    Shutdown,
}

#[derive(Default)]
struct CancelSet {
    ids: HashSet<u64>,
    order: VecDeque<u64>,
}

impl CancelSet {
    fn cancel(&mut self, write_id: u64) {
        if self.ids.insert(write_id) {
            self.order.push_back(write_id);
            while self.order.len() > CANCEL_SET_CAP {
                if let Some(oldest) = self.order.pop_front() {
                    self.ids.remove(&oldest);
                }
            }
        }
    }

    fn take(&mut self, write_id: u64) -> bool {
        self.ids.remove(&write_id)
    }
}

fn cancel_write(cancelled: &Arc<Mutex<CancelSet>>, write_id: u64) {
    if let Ok(mut set) = cancelled.lock() {
        set.cancel(write_id);
    }
}

fn take_cancelled(cancelled: &Arc<Mutex<CancelSet>>, write_id: u64) -> bool {
    cancelled
        .lock()
        .map(|mut set| set.take(write_id))
        .unwrap_or(false)
}

/// Allocate a process-wide monotonic write id, skipping the reserved 0 value.
pub fn next_write_id(counter: &AtomicU64) -> u64 {
    loop {
        let value = counter.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        if value != 0 {
            return value;
        }
    }
}

/// Cloneable handle for queuing and cancelling extension operations.
#[derive(Clone)]
pub struct ExtensionHandle {
    tx: Sender<ExtensionTask>,
    cancelled: Arc<Mutex<CancelSet>>,
}

impl ExtensionHandle {
    pub fn activate(&self) -> bool {
        self.tx.send(ExtensionTask::ActivatePanel).is_ok()
    }

    pub fn write_back(&self, content: Content, write_id: u64) -> bool {
        self.tx
            .send(ExtensionTask::WriteBack { content, write_id })
            .is_ok()
    }

    pub fn cancel(&self, write_id: u64) {
        cancel_write(&self.cancelled, write_id);
    }

    pub fn load_auto_paste_config(&self, request_id: u64) -> bool {
        self.tx
            .send(ExtensionTask::LoadAutoPasteConfig { request_id })
            .is_ok()
    }

    pub fn save_auto_paste_config(&self, request_id: u64, config: AutoPasteConfig) -> bool {
        self.tx
            .send(ExtensionTask::SaveAutoPasteConfig { request_id, config })
            .is_ok()
    }
}

/// Worker thread that serializes blocking D-Bus calls to the extension.
pub struct ExtensionWorker {
    handle: ExtensionHandle,
    join: Option<JoinHandle<()>>,
}

impl ExtensionWorker {
    pub fn spawn(
        spool: Spool,
        core_tx: Sender<CoreCommand>,
        notify: impl Fn(UiEvent) + Send + Sync + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<ExtensionTask>();
        let cancelled = Arc::new(Mutex::new(CancelSet::default()));
        let worker_cancelled = cancelled.clone();
        let notify = Arc::new(notify);
        let join = match thread::Builder::new()
            .name("clipkit-ext-ops".to_owned())
            .spawn(move || {
                let mut client: Option<ExtensionClient> = None;
                let mut activate_client: Option<ExtensionClient> = None;
                while let Ok(task) = rx.recv() {
                    match task {
                        ExtensionTask::ActivatePanel => {
                            let Some(extension) = ensure_activate_client(&mut activate_client)
                            else {
                                continue;
                            };
                            for attempt in 0..2 {
                                match extension.activate_panel(APP_ID, true) {
                                    Ok(true) => break,
                                    Ok(false) => {
                                        if attempt < 1 {
                                            thread::sleep(Duration::from_millis(60));
                                        }
                                    }
                                    Err(_) => {
                                        tracing::debug!(event = "activate_panel_failed");
                                        break;
                                    }
                                }
                            }
                        }
                        ExtensionTask::WriteBack { content, write_id } => {
                            if take_cancelled(&worker_cancelled, write_id) {
                                let _ = core_tx.send(CoreCommand::CancelWrite { write_id });
                                tracing::debug!(event = "writeback_cancelled", write_id);
                                continue;
                            }
                            let content_hash = content.hash();
                            let _ = core_tx.send(CoreCommand::ArmWriteGuard {
                                write_id,
                                content_hash,
                            });
                            let result = perform_write_back_cancellable(
                                &mut client,
                                &spool,
                                &content,
                                write_id,
                                &worker_cancelled,
                            );
                            match result {
                                Ok(()) => {
                                    // Re-arm from the actual dispatch/confirmation moment so
                                    // the self-write capture is suppressed even after a UI
                                    // timeout or panel close marked this write canceled.
                                    let _ = core_tx.send(CoreCommand::ArmWriteGuard {
                                        write_id,
                                        content_hash,
                                    });
                                    tracing::info!(event = "writeback", write_id, ok = true);
                                    (notify)(UiEvent::WriteFinished {
                                        write_id,
                                        result: Ok(()),
                                    });
                                }
                                Err(WriteFailure::Cancelled) => {
                                    let _ = core_tx.send(CoreCommand::CancelWrite { write_id });
                                    tracing::debug!(event = "writeback_cancelled", write_id);
                                }
                                Err(failure) => {
                                    let _ = core_tx.send(CoreCommand::CancelWrite { write_id });
                                    tracing::info!(
                                        event = "writeback",
                                        write_id,
                                        ok = false,
                                        failure = ?failure
                                    );
                                    (notify)(UiEvent::WriteFinished {
                                        write_id,
                                        result: Err(failure),
                                    });
                                }
                            }
                        }
                        ExtensionTask::LoadAutoPasteConfig { request_id } => {
                            let result = match ensure_client(&mut client) {
                                Some(extension) => extension
                                    .get_auto_paste_config()
                                    .map_err(|error| map_config_error(&error, false)),
                                None => Err(ConfigError::Offline),
                            };
                            tracing::debug!(event = "auto_paste_config_load", ok = result.is_ok());
                            (notify)(UiEvent::AutoPasteConfigLoaded { request_id, result });
                        }
                        ExtensionTask::SaveAutoPasteConfig { request_id, config } => {
                            let result = match ensure_client(&mut client) {
                                Some(extension) => extension
                                    .set_auto_paste_config(&config)
                                    .map_err(|error| map_config_error(&error, true)),
                                None => Err(ConfigError::Offline),
                            };
                            tracing::debug!(event = "auto_paste_config_save", ok = result.is_ok());
                            (notify)(UiEvent::AutoPasteConfigSaved { request_id, result });
                        }
                        ExtensionTask::Shutdown => break,
                    }
                }
            }) {
            Ok(handle) => Some(handle),
            Err(error) => {
                tracing::warn!(event = "extension_worker_spawn_failed", error = %error);
                None
            }
        };
        Self {
            handle: ExtensionHandle { tx, cancelled },
            join,
        }
    }

    pub fn handle(&self) -> ExtensionHandle {
        self.handle.clone()
    }

    pub fn shutdown(mut self) {
        let _ = self.handle.tx.send(ExtensionTask::Shutdown);
        if let Some(join) = self.join.take() {
            let deadline = Instant::now() + EXTENSION_OP_SHUTDOWN_TIMEOUT;
            while !join.is_finished() {
                if Instant::now() >= deadline {
                    tracing::warn!(event = "extension_worker_shutdown_timeout");
                    return;
                }
                thread::sleep(Duration::from_millis(5));
            }
            if join.join().is_err() {
                tracing::warn!(event = "extension_worker_panicked");
            }
        }
    }
}

fn ensure_client(client: &mut Option<ExtensionClient>) -> Option<&ExtensionClient> {
    if client.is_none() {
        match ExtensionClient::connect() {
            Ok(connected) => *client = Some(connected),
            Err(_) => {
                tracing::debug!(event = "extension_client_connect_failed");
                return None;
            }
        }
    }
    client.as_ref()
}

fn ensure_activate_client(client: &mut Option<ExtensionClient>) -> Option<&ExtensionClient> {
    if client.is_none() {
        match ExtensionClient::connect_with_timeout(EXTENSION_ACTIVATE_TIMEOUT) {
            Ok(connected) => *client = Some(connected),
            Err(_) => {
                tracing::debug!(event = "activate_client_connect_failed");
                return None;
            }
        }
    }
    client.as_ref()
}

fn perform_write_back_cancellable(
    client: &mut Option<ExtensionClient>,
    spool: &Spool,
    content: &Content,
    write_id: u64,
    cancelled: &Arc<Mutex<CancelSet>>,
) -> Result<(), WriteFailure> {
    if take_cancelled(cancelled, write_id) {
        return Err(WriteFailure::Cancelled);
    }
    let Some(extension) = ensure_client(client) else {
        return Err(WriteFailure::ExtensionOffline);
    };
    perform_write_back_with_client_cancellable(extension, spool, content, write_id, cancelled)
}

fn perform_write_back_with_client_cancellable(
    extension: &ExtensionClient,
    spool: &Spool,
    content: &Content,
    write_id: u64,
    cancelled: &Arc<Mutex<CancelSet>>,
) -> Result<(), WriteFailure> {
    if !extension.is_online() {
        return Err(WriteFailure::ExtensionOffline);
    }
    if take_cancelled(cancelled, write_id) {
        return Err(WriteFailure::Cancelled);
    }
    let path = spool
        .write(content.bytes())
        .map_err(|_| WriteFailure::Other)?;
    if take_cancelled(cancelled, write_id) {
        spool.remove(&path);
        return Err(WriteFailure::Cancelled);
    }
    let result = extension.set_clipboard(
        content.mime(),
        content.bytes().len() as u64,
        &path,
        write_id,
    );
    spool.remove(&path);
    match result {
        Ok(true) => {
            // The extension may have completed the clipboard write even if the
            // UI canceled while this blocking call was in flight; keep the
            // guard armed so its owner-changed capture is still suppressed.
            let _ = take_cancelled(cancelled, write_id);
            Ok(())
        }
        Ok(false) => {
            if take_cancelled(cancelled, write_id) {
                Err(WriteFailure::Cancelled)
            } else {
                Err(WriteFailure::Rejected)
            }
        }
        Err(error) => {
            if take_cancelled(cancelled, write_id) {
                Err(WriteFailure::Cancelled)
            } else {
                Err(map_bridge_error(&error))
            }
        }
    }
}

fn map_config_error(error: &BridgeError, saving: bool) -> ConfigError {
    match error {
        BridgeError::ConfigRejected(code) => match code.as_str() {
            "invalid_shortcut" => ConfigError::InvalidShortcut,
            "invalid_bindings" => ConfigError::InvalidBindings,
            "settings_read_failed" => ConfigError::ReadFailed,
            "settings_write_failed" => ConfigError::WriteFailed,
            _ => ConfigError::Other,
        },
        BridgeError::Dbus(zbus::Error::MethodError(name, _, _))
            if matches!(
                name.as_str(),
                "org.freedesktop.DBus.Error.ServiceUnknown"
                    | "org.freedesktop.DBus.Error.NameHasNoOwner"
                    | "org.freedesktop.DBus.Error.UnknownObject"
            ) =>
        {
            ConfigError::Offline
        }
        BridgeError::Dbus(zbus::Error::FDO(fdo)) => match fdo.as_ref() {
            zbus::fdo::Error::ServiceUnknown(_)
            | zbus::fdo::Error::NameHasNoOwner(_)
            | zbus::fdo::Error::UnknownObject(_) => ConfigError::Offline,
            _ if saving => ConfigError::WriteFailed,
            _ => ConfigError::ReadFailed,
        },
        _ if saving => ConfigError::WriteFailed,
        _ => ConfigError::ReadFailed,
    }
}

#[cfg(test)]
pub fn test_extension_handle() -> (ExtensionHandle, mpsc::Receiver<ExtensionTask>) {
    let (tx, rx) = mpsc::channel();
    (
        ExtensionHandle {
            tx,
            cancelled: Arc::new(Mutex::new(CancelSet::default())),
        },
        rx,
    )
}

fn map_bridge_error(error: &BridgeError) -> WriteFailure {
    match error {
        BridgeError::ExtensionRejected => WriteFailure::Rejected,
        BridgeError::Dbus(zbus::Error::InputOutput(io_error))
            if io_error.kind() == std::io::ErrorKind::TimedOut =>
        {
            WriteFailure::Timeout
        }
        BridgeError::Dbus(zbus::Error::MethodError(name, _, _))
            if matches!(
                name.as_str(),
                "org.freedesktop.DBus.Error.ServiceUnknown"
                    | "org.freedesktop.DBus.Error.NameHasNoOwner"
                    | "org.freedesktop.DBus.Error.UnknownObject"
            ) =>
        {
            WriteFailure::ExtensionOffline
        }
        BridgeError::Dbus(zbus::Error::FDO(fdo)) => match fdo.as_ref() {
            zbus::fdo::Error::ServiceUnknown(_)
            | zbus::fdo::Error::NameHasNoOwner(_)
            | zbus::fdo::Error::UnknownObject(_) => WriteFailure::ExtensionOffline,
            zbus::fdo::Error::Timeout(_)
            | zbus::fdo::Error::TimedOut(_)
            | zbus::fdo::Error::NoReply(_) => WriteFailure::Timeout,
            _ => WriteFailure::Other,
        },
        _ => WriteFailure::Other,
    }
}

pub struct UiResources {
    pub core_tx: Sender<CoreCommand>,
    pub core_events_rx: Receiver<CoreEvent>,
    pub bridge_events_rx: Receiver<BridgeEvent>,
    pub spool: Spool,
    pub data_dir: PathBuf,
    pub worker: WorkerHandle,
    pub server: AppServer,
    pub watcher: Option<ExtensionWatcher>,
    pub shutdown_rx: Receiver<()>,
    pub signal_handle: signal_hook::iterator::Handle,
}

pub fn run_ui(resources: UiResources) {
    let UiResources {
        core_tx,
        core_events_rx,
        bridge_events_rx,
        spool,
        data_dir,
        worker,
        server,
        watcher,
        shutdown_rx,
        signal_handle,
    } = resources;

    let (ui_tx, ui_rx) = futures_mpsc::unbounded::<UiEvent>();
    let core_forwarder = spawn_forwarder(
        "clipkit-core-fwd",
        core_events_rx,
        ui_tx.clone(),
        UiEvent::Core,
    );
    let bridge_forwarder = spawn_forwarder(
        "clipkit-bridge-fwd",
        bridge_events_rx,
        ui_tx.clone(),
        UiEvent::Bridge,
    );
    let signal_forwarder =
        spawn_forwarder("clipkit-signal-fwd", shutdown_rx, ui_tx.clone(), |_| {
            UiEvent::Shutdown
        });

    let image_notify_tx = ui_tx.clone();
    let images = ImageLoader::spawn(
        data_dir,
        Arc::new(move |kind, id| {
            let _ = image_notify_tx.unbounded_send(UiEvent::ImageReady { kind, id });
        }),
    );
    let extension_notify_tx = ui_tx.clone();
    let extension_worker = ExtensionWorker::spawn(spool, core_tx.clone(), move |event| {
        let _ = extension_notify_tx.unbounded_send(event);
    });
    let extension = extension_worker.handle();
    let write_ids = Arc::new(AtomicU64::new(0));
    drop(ui_tx);

    let images_for_app = images.clone();
    let core_tx_for_app = core_tx.clone();
    let extension_for_app = extension.clone();
    let write_ids_for_app = write_ids.clone();

    application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            install_key_bindings(cx);
            let shared = UiShared {
                slot: Rc::new(RefCell::new(None)),
                images: images_for_app.clone(),
                extension: extension_for_app,
                core_tx: core_tx_for_app,
                ext_online: Rc::new(Cell::new(false)),
                write_ids: write_ids_for_app,
            };

            let shared_for_closed = shared.clone();
            cx.on_window_closed(move |_cx, _window_id| {
                shared_for_closed.slot.borrow_mut().take();
                shared_for_closed.images.clear_all();
                tracing::debug!(event = "panel_closed");
            })
            .detach();

            cx.spawn(async move |cx: &mut AsyncApp| {
                let mut events = ui_rx;
                while let Some(event) = events.next().await {
                    handle_event(event, cx, &shared).await;
                }
            })
            .detach();
        });

    signal_handle.close();
    images.shutdown();
    extension_worker.shutdown();
    if let Some(watcher) = watcher
        && let Err(error) = watcher.shutdown()
    {
        tracing::warn!(event = "watcher_shutdown_failed", error = %error);
    }
    if let Err(error) = server.shutdown() {
        tracing::warn!(event = "app_server_shutdown_failed", error = %error);
    }
    if let Err(error) = worker.shutdown() {
        tracing::warn!(event = "worker_shutdown_failed", error = %error);
    }
    join_forwarder(core_forwarder, "clipkit-core-fwd");
    join_forwarder(bridge_forwarder, "clipkit-bridge-fwd");
    join_forwarder(signal_forwarder, "clipkit-signal-fwd");
}

pub(crate) fn install_key_bindings(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", ClosePanel, None),
        KeyBinding::new("up", MoveUp, None),
        KeyBinding::new("down", MoveDown, None),
        KeyBinding::new("pageup", MovePageUp, None),
        KeyBinding::new("pagedown", MovePageDown, None),
        KeyBinding::new("enter", ActivateSelected, None),
        KeyBinding::new("delete", DeleteSelected, None),
        KeyBinding::new("ctrl-p", TogglePin, None),
        KeyBinding::new("alt-1", QuickSelect1, None),
        KeyBinding::new("alt-2", QuickSelect2, None),
        KeyBinding::new("alt-3", QuickSelect3, None),
        KeyBinding::new("alt-4", QuickSelect4, None),
        KeyBinding::new("alt-5", QuickSelect5, None),
        KeyBinding::new("alt-6", QuickSelect6, None),
        KeyBinding::new("alt-7", QuickSelect7, None),
        KeyBinding::new("alt-8", QuickSelect8, None),
        KeyBinding::new("alt-9", QuickSelect9, None),
        KeyBinding::new("backspace", input::Backspace, None),
        KeyBinding::new("left", input::Left, None),
        KeyBinding::new("right", input::Right, None),
        KeyBinding::new("shift-left", input::SelectLeft, None),
        KeyBinding::new("shift-right", input::SelectRight, None),
        KeyBinding::new("ctrl-a", input::SelectAll, None),
        KeyBinding::new("ctrl-v", input::Paste, None),
        KeyBinding::new("ctrl-c", input::Copy, None),
        KeyBinding::new("ctrl-x", input::Cut, None),
        KeyBinding::new("home", input::Home, None),
        KeyBinding::new("end", input::End, None),
    ]);
}

fn spawn_forwarder<T: Send + 'static>(
    name: &'static str,
    rx: Receiver<T>,
    tx: UnboundedSender<UiEvent>,
    wrap: fn(T) -> UiEvent,
) -> Option<JoinHandle<()>> {
    match thread::Builder::new().name(name.to_owned()).spawn(move || {
        while let Ok(item) = rx.recv() {
            if tx.unbounded_send(wrap(item)).is_err() {
                break;
            }
        }
    }) {
        Ok(handle) => Some(handle),
        Err(error) => {
            tracing::warn!(event = "forwarder_spawn_failed", name, error = %error);
            None
        }
    }
}

fn join_forwarder(handle: Option<JoinHandle<()>>, name: &'static str) {
    let Some(join) = handle else {
        return;
    };
    let deadline = Instant::now() + FORWARDER_JOIN_TIMEOUT;
    while !join.is_finished() {
        if Instant::now() >= deadline {
            tracing::warn!(event = "forwarder_join_timeout", name);
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
    if join.join().is_err() {
        tracing::warn!(event = "forwarder_panicked", name);
    }
}

#[derive(Clone)]
struct UiShared {
    slot: Rc<RefCell<Option<WindowHandle<PanelView>>>>,
    images: ImageLoader,
    extension: ExtensionHandle,
    core_tx: Sender<CoreCommand>,
    ext_online: Rc<Cell<bool>>,
    write_ids: Arc<AtomicU64>,
}

async fn handle_event(event: UiEvent, cx: &mut AsyncApp, shared: &UiShared) {
    match event {
        UiEvent::Core(core_event) => {
            handle_core_event(core_event, cx, shared);
        }
        UiEvent::Bridge(bridge_event) => {
            handle_bridge_event(bridge_event, cx, shared).await;
        }
        UiEvent::WriteFinished { write_id, result } => {
            cx.update(|cx| {
                if let Some(handle) = shared.slot.borrow().as_ref().copied() {
                    let _ = handle.update(cx, |view, window, cx| {
                        view.on_write_result(write_id, result, window, cx);
                    });
                }
            });
        }
        UiEvent::ImageReady { kind, id } => {
            tracing::debug!(event = "ui_image_ready", kind = ?kind, id);
            cx.update(|cx| {
                if let Some(handle) = shared.slot.borrow().as_ref().copied() {
                    let _ = handle.update(cx, |_view, _window, cx| cx.notify());
                }
            });
        }
        UiEvent::AutoPasteConfigLoaded { request_id, result } => {
            cx.update(|cx| {
                if let Some(handle) = shared.slot.borrow().as_ref().copied() {
                    let _ = handle.update(cx, |view, _window, cx| {
                        view.on_config_loaded(request_id, result, cx);
                    });
                }
            });
        }
        UiEvent::AutoPasteConfigSaved { request_id, result } => {
            cx.update(|cx| {
                if let Some(handle) = shared.slot.borrow().as_ref().copied() {
                    let _ = handle.update(cx, |view, window, cx| {
                        view.on_config_saved(request_id, result, window, cx);
                    });
                }
            });
        }
        UiEvent::Shutdown => {
            cx.update(|cx| cx.quit());
        }
    }
}

fn handle_core_event(event: CoreEvent, cx: &mut AsyncApp, shared: &UiShared) {
    match event {
        CoreEvent::HistoryChanged => {
            let has_window = cx.update(|cx| {
                shared
                    .slot
                    .borrow()
                    .as_ref()
                    .is_some_and(|handle| handle.update(cx, |_view, _window, _cx| ()).is_ok())
            });
            if has_window {
                let _ = shared
                    .core_tx
                    .send(CoreCommand::LoadList { limit: MAX_ITEMS });
            }
        }
        CoreEvent::ListLoaded(items) => {
            cx.update(|cx| {
                if let Some(handle) = shared.slot.borrow().as_ref().copied() {
                    let _ = handle.update(cx, |view, _window, cx| {
                        view.on_items_loaded(items, cx);
                    });
                }
            });
        }
        CoreEvent::ContentForWrite {
            id,
            write_id,
            content,
        } => {
            let dispatch = cx.update(|cx| {
                let Some(handle) = shared.slot.borrow().as_ref().copied() else {
                    let _ = shared.core_tx.send(CoreCommand::CancelWrite { write_id });
                    return None;
                };
                match handle.update(cx, |view, _window, _cx| {
                    view.prepare_write_dispatch(id, write_id, content)
                }) {
                    Ok(result) => result,
                    Err(_) => {
                        let _ = shared.core_tx.send(CoreCommand::CancelWrite { write_id });
                        None
                    }
                }
            });
            if let Some((content, write_id)) = dispatch
                && !shared.extension.write_back(content, write_id)
            {
                cx.update(|cx| {
                    if let Some(handle) = shared.slot.borrow().as_ref().copied() {
                        let _ = handle.update(cx, |view, _window, cx| {
                            view.on_write_dispatch_failed(write_id, cx);
                        });
                    }
                });
            }
        }
        CoreEvent::ContentWriteFailed {
            id: _,
            write_id,
            error: _,
        } => {
            tracing::debug!(event = "ui_content_unavailable", write_id);
            cx.update(|cx| {
                if let Some(handle) = shared.slot.borrow().as_ref().copied() {
                    let _ = handle.update(cx, |view, _window, cx| {
                        view.on_content_write_failed(write_id, cx);
                    });
                }
            });
        }
        CoreEvent::OperationFailed { op, error: _ } => {
            tracing::debug!(event = "ui_operation_failed", op);
            cx.update(|cx| {
                if let Some(handle) = shared.slot.borrow().as_ref().copied() {
                    let _ = handle.update(cx, |view, _window, cx| {
                        view.on_operation_failed(op, cx);
                    });
                }
            });
        }
        CoreEvent::ExtensionWriteResult { write_id, ok } => {
            cx.update(|cx| {
                if let Some(handle) = shared.slot.borrow().as_ref().copied() {
                    let result = if ok { Ok(()) } else { Err(WriteFailure::Other) };
                    let _ = handle.update(cx, |view, window, cx| {
                        view.on_write_result(write_id, result, window, cx);
                    });
                }
            });
        }
    }
}

async fn handle_bridge_event(event: BridgeEvent, cx: &mut AsyncApp, shared: &UiShared) {
    match event {
        BridgeEvent::ExtensionStatus { online } => {
            shared.ext_online.set(online);
            tracing::info!(event = "extension_status", online);
            cx.update(|cx| {
                if let Some(handle) = shared.slot.borrow().as_ref().copied() {
                    let _ = handle.update(cx, |view, _window, cx| {
                        view.on_ext_status(online, cx);
                    });
                }
            });
        }
        BridgeEvent::Toggle => {
            let existing = shared.slot.borrow_mut().take();
            if let Some(handle) = existing {
                let closed = cx.update(|cx| {
                    handle
                        .update(cx, |_view, window, _cx| window.remove_window())
                        .is_ok()
                });
                if closed {
                    return;
                }
            }
            let options: WindowOptions = cx.update(panel_window_options);
            let deps = PanelDeps {
                worker_tx: shared.core_tx.clone(),
                images: shared.images.clone(),
                ext_online: shared.ext_online.get(),
                extension: shared.extension.clone(),
                write_ids: shared.write_ids.clone(),
            };
            let opening = cx.open_window(options, move |window, cx| {
                cx.new(|cx| {
                    let mut view = PanelView::new(window, cx, deps);
                    view.start_initial_load(cx);
                    view
                })
            });
            match opening.await {
                Ok(handle) => {
                    *shared.slot.borrow_mut() = Some(handle);
                    if !shared.extension.activate() {
                        tracing::warn!(event = "extension_task_send_failed");
                    }
                }
                Err(_) => tracing::warn!(event = "panel_open_failed"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::EXT_OBJECT_PATH;
    use std::io::{BufRead as _, BufReader};
    use std::os::unix::fs::DirBuilderExt as _;
    use std::process::{Child, Command, Stdio};
    use std::sync::Mutex;

    fn open_test_spool(temp: &tempfile::TempDir) -> Spool {
        let runtime = temp.path().join("runtime");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&runtime)
            .expect("runtime");
        Spool::open_at(runtime.join("clip-kit").join("spool")).expect("spool")
    }

    struct PrivateBus {
        child: Child,
        address: String,
    }

    impl PrivateBus {
        fn start() -> Option<Self> {
            let mut child = Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--print-address=1", "--nopidfile"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let stdout = child.stdout.take()?;
            let mut reader = BufReader::new(stdout);
            let mut address = String::new();
            reader.read_line(&mut address).ok()?;
            let address = address.trim().to_owned();
            if address.is_empty() {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Some(Self { child, address })
        }
    }

    impl Drop for PrivateBus {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    #[derive(Clone)]
    struct MockCall {
        mime: String,
        size: u64,
        write_id: u64,
        bytes: Vec<u8>,
    }

    struct MockExtension {
        accept: bool,
        calls: Arc<Mutex<Vec<MockCall>>>,
    }

    #[zbus::interface(name = "org.clipkit.ClipKit.Extension")]
    impl MockExtension {
        #[zbus(name = "SetClipboard")]
        fn set_clipboard(
            &self,
            mime: String,
            size: u64,
            spool_path: String,
            write_id: u64,
        ) -> bool {
            let bytes = std::fs::read(&spool_path).unwrap_or_default();
            self.calls.lock().unwrap().push(MockCall {
                mime,
                size,
                write_id,
                bytes,
            });
            self.accept
        }

        #[zbus(name = "ActivatePanel")]
        fn activate_panel(&self, _app_id: String, _center: bool) -> bool {
            true
        }

        #[zbus(name = "GetInfo")]
        fn get_info(&self) -> String {
            r#"{"protocol":2,"uuid":"clip-kit@local","shell":"test"}"#.to_owned()
        }

        #[zbus(name = "GetAutoPasteConfig")]
        fn get_auto_paste_config(&self) -> String {
            r#"{"ok":true,"config":{"auto_paste":true,"default_paste_keybinding":"<Control>v","paste_keybindings":[]}}"#.to_owned()
        }

        #[zbus(name = "SetAutoPasteConfig")]
        fn set_auto_paste_config(
            &self,
            _auto_paste: bool,
            _default_paste_keybinding: String,
            _paste_keybindings: Vec<String>,
        ) -> String {
            r#"{"ok":true,"error":""}"#.to_owned()
        }
    }

    fn connect(address: &str) -> zbus::Connection {
        zbus::block_on(zbus::connection::Builder::address(address).build()).expect("connection")
    }

    fn start_mock(address: &str, accept: bool) -> (zbus::Connection, Arc<Mutex<Vec<MockCall>>>) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let service = MockExtension {
            accept,
            calls: calls.clone(),
        };
        let connection = zbus::block_on(
            zbus::connection::Builder::address(address)
                .serve_at(EXT_OBJECT_PATH, service)
                .build(),
        )
        .expect("service connection");
        zbus::block_on(connection.request_name_with_flags(
            crate::bridge::EXT_BUS_NAME,
            zbus::fdo::RequestNameFlags::DO_NOT_QUEUE,
        ))
        .expect("own extension name");
        (connection, calls)
    }

    #[test]
    fn map_config_error_maps_rejections_and_offline() {
        assert_eq!(
            map_config_error(
                &BridgeError::ConfigRejected("invalid_shortcut".to_owned()),
                true
            ),
            ConfigError::InvalidShortcut
        );
        assert_eq!(
            map_config_error(
                &BridgeError::ConfigRejected("invalid_bindings".to_owned()),
                true
            ),
            ConfigError::InvalidBindings
        );
        assert_eq!(
            map_config_error(
                &BridgeError::ConfigRejected("settings_read_failed".to_owned()),
                false
            ),
            ConfigError::ReadFailed
        );
        assert_eq!(
            map_config_error(
                &BridgeError::ConfigRejected("settings_write_failed".to_owned()),
                true
            ),
            ConfigError::WriteFailed
        );
        assert_eq!(
            map_config_error(&BridgeError::InvalidInfo("bad".to_owned()), false),
            ConfigError::ReadFailed
        );
        assert_eq!(
            map_config_error(&BridgeError::InvalidInfo("bad".to_owned()), true),
            ConfigError::WriteFailed
        );
        assert_eq!(ConfigError::Offline.reason(), "扩展未连接");
        assert_eq!(ConfigError::InvalidShortcut.reason(), "快捷键格式无效");
        assert_eq!(
            ConfigError::InvalidBindings.reason(),
            "按应用快捷键格式无效"
        );
    }

    #[test]
    fn map_bridge_error_distinguishes_rejection_and_timeout() {
        assert_eq!(
            map_bridge_error(&BridgeError::ExtensionRejected),
            WriteFailure::Rejected
        );
        let timeout = zbus::Error::InputOutput(Arc::new(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "timed out",
        )));
        assert_eq!(
            map_bridge_error(&BridgeError::Dbus(timeout)),
            WriteFailure::Timeout
        );
        assert_eq!(
            map_bridge_error(&BridgeError::Dbus(zbus::Error::Failure("x".to_owned()))),
            WriteFailure::Other
        );
        assert_eq!(
            map_bridge_error(&BridgeError::Dbus(zbus::Error::FDO(Box::new(
                zbus::fdo::Error::ServiceUnknown("gone".to_owned())
            )))),
            WriteFailure::ExtensionOffline
        );
        assert_eq!(
            map_bridge_error(&BridgeError::Dbus(zbus::Error::FDO(Box::new(
                zbus::fdo::Error::NoReply("slow".to_owned())
            )))),
            WriteFailure::Timeout
        );
    }

    #[test]
    fn cancel_set_is_bounded_and_takes_ids_once() {
        let mut set = CancelSet::default();
        for id in 1..=(CANCEL_SET_CAP as u64 + 5) {
            set.cancel(id);
        }
        assert!(!set.take(1));
        assert!(set.take(CANCEL_SET_CAP as u64 + 5));
        assert!(!set.take(CANCEL_SET_CAP as u64 + 5));

        let counter = AtomicU64::new(u64::MAX);
        assert_eq!(next_write_id(&counter), 1);
        assert_eq!(next_write_id(&counter), 2);
    }

    #[test]
    fn write_back_with_mock_extension_success_rejection_and_offline() {
        let Some(bus) = PrivateBus::start() else {
            eprintln!("skipping: dbus-daemon is unavailable");
            return;
        };
        let temp = tempfile::tempdir().expect("tempdir");
        let spool = open_test_spool(&temp);

        // Offline: no extension owns the name, no spool file is created.
        let cancelled = Arc::new(Mutex::new(CancelSet::default()));
        let offline_conn = connect(&bus.address);
        let offline_client = ExtensionClient::with_connection(Arc::new(offline_conn));
        let content = Content::text("SECRET_MARKER_WRITEBACK 中文").expect("content");
        assert_eq!(
            perform_write_back_with_client_cancellable(
                &offline_client,
                &spool,
                &content,
                91,
                &cancelled
            ),
            Err(WriteFailure::ExtensionOffline)
        );
        assert_eq!(
            std::fs::read_dir(spool.dir()).expect("spool dir").count(),
            0
        );

        // Success: mock extension receives the spooled bytes and write id.
        let (mock_conn, calls) = start_mock(&bus.address, true);
        let online_conn = connect(&bus.address);
        let online_client = ExtensionClient::with_connection(Arc::new(online_conn));
        assert_eq!(
            perform_write_back_with_client_cancellable(
                &online_client,
                &spool,
                &content,
                92,
                &cancelled
            ),
            Ok(())
        );
        let recorded = calls.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].mime, "text/plain;charset=utf-8");
        assert_eq!(recorded[0].size, content.bytes().len() as u64);
        assert_eq!(recorded[0].write_id, 92);
        assert_eq!(recorded[0].bytes, content.bytes());
        drop(recorded);
        assert_eq!(
            std::fs::read_dir(spool.dir()).expect("spool dir").count(),
            0
        );
        drop(mock_conn);

        // Rejection: extension returns false, spool is still cleaned up.
        let (reject_conn, reject_calls) = start_mock(&bus.address, false);
        let reject_client = ExtensionClient::with_connection(Arc::new(connect(&bus.address)));
        assert_eq!(
            perform_write_back_with_client_cancellable(
                &reject_client,
                &spool,
                &content,
                93,
                &cancelled
            ),
            Err(WriteFailure::Rejected)
        );
        assert_eq!(
            std::fs::read_dir(spool.dir()).expect("spool dir").count(),
            0
        );
        // Cancellation before dispatch; no spool file is written and no D-Bus
        // call reaches the mock extension.
        let calls_before = reject_calls.lock().unwrap().len();
        cancelled.lock().unwrap().cancel(94);
        assert_eq!(
            perform_write_back_with_client_cancellable(
                &reject_client,
                &spool,
                &content,
                94,
                &cancelled
            ),
            Err(WriteFailure::Cancelled)
        );
        assert_eq!(reject_calls.lock().unwrap().len(), calls_before);
        assert_eq!(
            std::fs::read_dir(spool.dir()).expect("spool dir").count(),
            0
        );
        drop(reject_conn);
    }

    struct ConfigMockExtension {
        calls: Arc<Mutex<Vec<AutoPasteConfig>>>,
        reject: Option<&'static str>,
    }

    #[zbus::interface(name = "org.clipkit.ClipKit.Extension")]
    impl ConfigMockExtension {
        #[zbus(name = "GetAutoPasteConfig")]
        fn get_auto_paste_config(&self) -> String {
            r#"{"ok":true,"config":{"auto_paste":false,"default_paste_keybinding":"<Shift><Insert>","paste_keybindings":["xterm|<Shift><Insert>"]}}"#.to_owned()
        }

        #[zbus(name = "SetAutoPasteConfig")]
        fn set_auto_paste_config(
            &self,
            auto_paste: bool,
            default_paste_keybinding: String,
            paste_keybindings: Vec<String>,
        ) -> String {
            if let Some(error) = self.reject {
                return format!(r#"{{"ok":false,"error":"{error}"}}"#);
            }
            self.calls.lock().unwrap().push(AutoPasteConfig {
                auto_paste,
                default_paste_keybinding,
                paste_keybindings,
            });
            r#"{"ok":true,"error":""}"#.to_owned()
        }
    }

    #[test]
    fn config_client_roundtrip_and_rejection() {
        let Some(bus) = PrivateBus::start() else {
            eprintln!("skipping: dbus-daemon is unavailable");
            return;
        };
        let calls = Arc::new(Mutex::new(Vec::new()));
        let connection = zbus::block_on(
            zbus::connection::Builder::address(bus.address.as_str())
                .serve_at(
                    EXT_OBJECT_PATH,
                    ConfigMockExtension {
                        calls: calls.clone(),
                        reject: None,
                    },
                )
                .build(),
        )
        .expect("config mock");
        zbus::block_on(connection.request_name_with_flags(
            crate::bridge::EXT_BUS_NAME,
            zbus::fdo::RequestNameFlags::DO_NOT_QUEUE,
        ))
        .expect("own extension name");
        let client = ExtensionClient::with_connection(Arc::new(connect(&bus.address)));

        let loaded = client.get_auto_paste_config().expect("get config");
        assert_eq!(
            loaded,
            AutoPasteConfig {
                auto_paste: false,
                default_paste_keybinding: "<Shift><Insert>".to_owned(),
                paste_keybindings: vec!["xterm|<Shift><Insert>".to_owned()],
            }
        );
        let update = AutoPasteConfig {
            auto_paste: true,
            default_paste_keybinding: "<Control>v".to_owned(),
            paste_keybindings: vec!["kitty|<Shift><Control>v".to_owned()],
        };
        client.set_auto_paste_config(&update).expect("save config");
        assert_eq!(
            calls.lock().unwrap().as_slice(),
            std::slice::from_ref(&update)
        );

        // Reject response maps to a matchable error code.
        drop(connection);
        drop(client);
        let reject_conn = zbus::block_on(
            zbus::connection::Builder::address(bus.address.as_str())
                .serve_at(
                    EXT_OBJECT_PATH,
                    ConfigMockExtension {
                        calls: calls.clone(),
                        reject: Some("invalid_shortcut"),
                    },
                )
                .build(),
        )
        .expect("reject config mock");
        zbus::block_on(reject_conn.request_name_with_flags(
            crate::bridge::EXT_BUS_NAME,
            zbus::fdo::RequestNameFlags::DO_NOT_QUEUE,
        ))
        .expect("own extension name");
        let reject_client = ExtensionClient::with_connection(Arc::new(connect(&bus.address)));
        let error = reject_client
            .set_auto_paste_config(&update)
            .expect_err("rejected config");
        assert_eq!(map_config_error(&error, true), ConfigError::InvalidShortcut);
    }
}
