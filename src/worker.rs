//! Core worker thread owning the history store and write-suppression state.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use thiserror::Error;

use crate::content::Content;
use crate::spool::Spool;
use crate::store::{InsertOutcome, ItemKind, ItemView, Store};

pub const SELF_WRITE_WINDOW: Duration = Duration::from_secs(3);
pub const WRITE_GUARD_CAP: usize = 16;
pub const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone)]
pub struct CaptureJob {
    pub content: Content,
    pub hint_write_id: u64,
}

pub enum CoreCommand {
    Capture(CaptureJob),
    CaptureFromSpool {
        mime: String,
        size: u64,
        spool_path: PathBuf,
        hint_write_id: u64,
        spool: Spool,
    },
    LoadList {
        limit: usize,
    },
    Pin {
        id: i64,
        pinned: bool,
    },
    Delete {
        id: i64,
    },
    DeleteMany {
        ids: Vec<i64>,
    },
    ClearUnpinned {
        kind: Option<ItemKind>,
    },
    GetContent {
        id: i64,
        write_id: u64,
    },
    ArmWriteGuard {
        write_id: u64,
        content_hash: [u8; 32],
    },
    CancelWrite {
        write_id: u64,
    },
    Shutdown,
}

pub enum CoreEvent {
    HistoryChanged,
    ListLoaded(Vec<ItemView>),
    ContentForWrite {
        id: i64,
        write_id: u64,
        content: Content,
    },
    ContentWriteFailed {
        id: i64,
        write_id: u64,
        error: String,
    },
    OperationFailed {
        op: &'static str,
        error: String,
    },
    ExtensionWriteResult {
        write_id: u64,
        ok: bool,
    },
}

#[derive(Debug, Error)]
pub enum WorkerError {
    #[error("core worker is disconnected")]
    Disconnected,
    #[error("core worker thread panicked")]
    Panicked,
    #[error("core worker did not shut down within timeout")]
    ShutdownTimeout,
    #[error("failed to spawn core worker: {0}")]
    Spawn(#[from] std::io::Error),
}

#[derive(Debug, Clone)]
pub struct WriteGuardEntry {
    pub write_id: u64,
    pub content_hash: [u8; 32],
    pub deadline: Instant,
}

/// Suppresses the capture that results from our own clipboard write-back.
#[derive(Debug, Default)]
pub struct WriteGuard {
    entries: VecDeque<WriteGuardEntry>,
}

impl WriteGuard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, write_id: u64, content_hash: [u8; 32], now: Instant, ttl: Duration) {
        self.prune(now);
        if let Some(index) = self
            .entries
            .iter()
            .position(|entry| entry.write_id == write_id)
        {
            self.entries.remove(index);
        }
        self.entries.push_back(WriteGuardEntry {
            write_id,
            content_hash,
            deadline: now + ttl,
        });
        while self.entries.len() > WRITE_GUARD_CAP {
            self.entries.pop_front();
        }
    }

    pub fn cancel(&mut self, write_id: u64) {
        self.entries.retain(|entry| entry.write_id != write_id);
    }

    /// Returns true when the capture should be dropped as our own write-back.
    pub fn should_suppress(
        &mut self,
        content_hash: [u8; 32],
        hint_write_id: u64,
        now: Instant,
    ) -> bool {
        self.prune(now);
        if hint_write_id != 0 {
            let position = self.entries.iter().position(|entry| {
                entry.write_id == hint_write_id && entry.content_hash == content_hash
            });
            if let Some(index) = position {
                self.entries.remove(index);
                return true;
            }
            return false;
        }
        let position = self
            .entries
            .iter()
            .position(|entry| entry.content_hash == content_hash);
        if let Some(index) = position {
            self.entries.remove(index);
            return true;
        }
        false
    }

    fn prune(&mut self, now: Instant) {
        self.entries.retain(|entry| now < entry.deadline);
    }
}

pub struct WorkerHandle {
    tx: Sender<CoreCommand>,
    join: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    pub fn spawn(store: Store, events: Sender<CoreEvent>) -> Result<Self, WorkerError> {
        let (tx, rx) = std::sync::mpsc::channel();
        let join = thread::Builder::new()
            .name("clipkit-core".to_owned())
            .spawn(move || run_worker(store, events, rx))?;
        Ok(Self {
            tx,
            join: Some(join),
        })
    }

    pub fn send(&self, command: CoreCommand) -> Result<(), WorkerError> {
        self.tx.send(command).map_err(|_| WorkerError::Disconnected)
    }

    pub fn sender(&self) -> Sender<CoreCommand> {
        self.tx.clone()
    }

    /// Ask the worker to stop and wait up to [`SHUTDOWN_TIMEOUT`] for it to finish.
    ///
    /// On timeout the thread is detached (it cannot be forcibly killed) and
    /// `WorkerError::ShutdownTimeout` is returned to the caller.
    pub fn shutdown(mut self) -> Result<(), WorkerError> {
        let _ = self.tx.send(CoreCommand::Shutdown);
        let Some(join) = self.join.take() else {
            return Ok(());
        };
        let deadline = Instant::now() + SHUTDOWN_TIMEOUT;
        while !join.is_finished() {
            if Instant::now() >= deadline {
                return Err(WorkerError::ShutdownTimeout);
            }
            thread::sleep(Duration::from_millis(5));
        }
        join.join().map_err(|_| WorkerError::Panicked)?;
        Ok(())
    }
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        // Best-effort non-blocking shutdown; callers that need to wait for
        // completion must call `shutdown()`.
        if let Some(join) = self.join.take() {
            let _ = self.tx.send(CoreCommand::Shutdown);
            if join.is_finished() {
                let _ = join.join();
            }
        }
    }
}

fn run_worker(mut store: Store, events: Sender<CoreEvent>, rx: Receiver<CoreCommand>) {
    let mut guard = WriteGuard::new();
    while let Ok(command) = rx.recv() {
        match command {
            CoreCommand::Capture(job) => handle_capture(&mut store, &events, &mut guard, job),
            CoreCommand::CaptureFromSpool {
                mime,
                size,
                spool_path,
                hint_write_id,
                spool,
            } => match spool.read_and_remove(&spool_path, size) {
                Ok(bytes) => match Content::from_mime_bytes(&mime, bytes) {
                    Ok(content) => handle_capture(
                        &mut store,
                        &events,
                        &mut guard,
                        CaptureJob {
                            content,
                            hint_write_id,
                        },
                    ),
                    Err(error) => {
                        tracing::warn!(event = "capture_rejected", error = %error);
                    }
                },
                Err(error) => {
                    tracing::warn!(event = "spool_read_failed", error = %error);
                }
            },
            CoreCommand::LoadList { limit } => match store.list(limit) {
                Ok(items) => {
                    let _ = events.send(CoreEvent::ListLoaded(items));
                }
                Err(error) => {
                    tracing::warn!(event = "load_list_failed", error = %error);
                    let _ = events.send(CoreEvent::OperationFailed {
                        op: "load_list",
                        error: error.to_string(),
                    });
                }
            },
            CoreCommand::Pin { id, pinned } => match store.set_pinned(id, pinned) {
                Ok(()) => {
                    let _ = events.send(CoreEvent::HistoryChanged);
                }
                Err(error) => {
                    tracing::warn!(event = "pin_failed", id, error = %error);
                    let _ = events.send(CoreEvent::OperationFailed {
                        op: "pin",
                        error: error.to_string(),
                    });
                }
            },
            CoreCommand::Delete { id } => match store.delete(id) {
                Ok(()) => {
                    let _ = events.send(CoreEvent::HistoryChanged);
                }
                Err(error) => {
                    tracing::warn!(event = "delete_failed", id, error = %error);
                    let _ = events.send(CoreEvent::OperationFailed {
                        op: "delete",
                        error: error.to_string(),
                    });
                }
            },
            CoreCommand::DeleteMany { ids } => match store.delete_many(&ids) {
                Ok(count) => {
                    tracing::info!(event = "delete_many", removed = count);
                    let _ = events.send(CoreEvent::HistoryChanged);
                }
                Err(error) => {
                    tracing::warn!(event = "delete_many_failed", error = %error);
                    let _ = events.send(CoreEvent::OperationFailed {
                        op: "delete",
                        error: error.to_string(),
                    });
                }
            },
            CoreCommand::ClearUnpinned { kind } => match store.clear_unpinned(kind) {
                Ok(count) => {
                    tracing::info!(
                        event = "clear_unpinned",
                        removed = count,
                        kind = kind.map(ItemKind::as_str).unwrap_or("all")
                    );
                    let _ = events.send(CoreEvent::HistoryChanged);
                }
                Err(error) => {
                    tracing::warn!(event = "clear_unpinned_failed", error = %error);
                    let _ = events.send(CoreEvent::OperationFailed {
                        op: "clear_unpinned",
                        error: error.to_string(),
                    });
                }
            },
            CoreCommand::GetContent { id, write_id } => match store.content(id) {
                Ok(content) => {
                    let hash = content.hash();
                    guard.register(write_id, hash, Instant::now(), SELF_WRITE_WINDOW);
                    let _ = events.send(CoreEvent::ContentForWrite {
                        id,
                        write_id,
                        content,
                    });
                }
                Err(error) => {
                    tracing::warn!(event = "get_content_failed", id, error = %error);
                    let _ = events.send(CoreEvent::ContentWriteFailed {
                        id,
                        write_id,
                        error: error.to_string(),
                    });
                }
            },
            CoreCommand::ArmWriteGuard {
                write_id,
                content_hash,
            } => guard.register(write_id, content_hash, Instant::now(), SELF_WRITE_WINDOW),
            CoreCommand::CancelWrite { write_id } => guard.cancel(write_id),
            CoreCommand::Shutdown => break,
        }
    }
}

fn handle_capture(
    store: &mut Store,
    events: &Sender<CoreEvent>,
    guard: &mut WriteGuard,
    job: CaptureJob,
) {
    let hash = job.content.hash();
    if guard.should_suppress(hash, job.hint_write_id, Instant::now()) {
        log_capture(&job.content, "suppressed", Some("self_write"));
        return;
    }
    match store.insert_with_hash(&job.content, hash) {
        Ok(InsertOutcome::New) => {
            log_capture(&job.content, "new", None);
            let _ = events.send(CoreEvent::HistoryChanged);
        }
        Ok(InsertOutcome::MovedTop) => {
            log_capture(&job.content, "moved", None);
            let _ = events.send(CoreEvent::HistoryChanged);
        }
        Ok(InsertOutcome::Suppressed) => {
            log_capture(&job.content, "suppressed", None);
        }
        Err(error) => {
            tracing::warn!(event = "capture_failed", error = %error);
            let _ = events.send(CoreEvent::OperationFailed {
                op: "capture",
                error: error.to_string(),
            });
        }
    }
}

fn log_capture(content: &Content, outcome: &'static str, reason: Option<&'static str>) {
    match content {
        Content::Text(text) => {
            tracing::info!(
                event = "capture",
                kind = "text",
                chars = text.chars().count(),
                outcome,
                reason
            );
        }
        Content::Image { bytes, mime } => {
            tracing::info!(
                event = "capture",
                kind = "image",
                mime = mime.as_str(),
                bytes = bytes.len(),
                outcome,
                reason
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::os::unix::fs::DirBuilderExt as _;
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    fn sample_png() -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .expect("encode png");
        out
    }

    fn recv(events: &Receiver<CoreEvent>) -> CoreEvent {
        events
            .recv_timeout(Duration::from_secs(2))
            .expect("expected core event")
    }

    fn assert_no_event(events: &Receiver<CoreEvent>) {
        assert!(matches!(
            events.recv_timeout(Duration::from_millis(80)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
    }

    #[test]
    fn write_guard_matches_hint_and_falls_back_to_hash() {
        let mut guard = WriteGuard::new();
        let now = Instant::now();
        let hash = [7u8; 32];
        guard.register(1, hash, now, Duration::from_secs(3));
        // Mismatched hint does not suppress.
        assert!(!guard.should_suppress(hash, 2, now));
        // Matching hint suppresses and consumes.
        assert!(guard.should_suppress(hash, 1, now));
        assert!(!guard.should_suppress(hash, 1, now));

        // Fallback hash when no hint is provided.
        guard.register(3, hash, now, Duration::from_secs(3));
        assert!(guard.should_suppress(hash, 0, now));
        assert!(!guard.should_suppress(hash, 0, now));

        // Expiry.
        guard.register(4, hash, now, Duration::from_secs(3));
        assert!(!guard.should_suppress(hash, 0, now + Duration::from_secs(4)));
        assert!(!guard.should_suppress(hash, 4, now + Duration::from_secs(4)));

        // Cancel.
        guard.register(5, hash, now, Duration::from_secs(3));
        guard.cancel(5);
        assert!(!guard.should_suppress(hash, 5, now));
    }

    #[test]
    fn write_guard_evicts_oldest_beyond_cap() {
        let mut guard = WriteGuard::new();
        let now = Instant::now();
        for id in 1..=(WRITE_GUARD_CAP as u64 + 4) {
            guard.register(id, [id as u8; 32], now, Duration::from_secs(60));
        }
        assert_eq!(guard.entries.len(), WRITE_GUARD_CAP);
        assert!(!guard.should_suppress([1u8; 32], 1, now));
        assert!(guard.should_suppress([5u8; 32], 5, now));
    }

    #[test]
    fn worker_handles_capture_list_mutations_and_write_guard() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::open_at(temp.path().join("clip-kit")).unwrap();
        let (events_tx, events_rx) = mpsc::channel();
        let worker = WorkerHandle::spawn(store, events_tx).unwrap();

        let a = Content::text("alpha").unwrap();
        let b = Content::text("bravo").unwrap();
        let c = Content::text("charlie").unwrap();
        worker
            .send(CoreCommand::Capture(CaptureJob {
                content: a.clone(),
                hint_write_id: 0,
            }))
            .unwrap();
        assert!(matches!(recv(&events_rx), CoreEvent::HistoryChanged));
        worker
            .send(CoreCommand::Capture(CaptureJob {
                content: b.clone(),
                hint_write_id: 0,
            }))
            .unwrap();
        assert!(matches!(recv(&events_rx), CoreEvent::HistoryChanged));
        worker
            .send(CoreCommand::Capture(CaptureJob {
                content: c.clone(),
                hint_write_id: 0,
            }))
            .unwrap();
        assert!(matches!(recv(&events_rx), CoreEvent::HistoryChanged));

        // Duplicate already on top: suppressed, no event.
        worker
            .send(CoreCommand::Capture(CaptureJob {
                content: c.clone(),
                hint_write_id: 0,
            }))
            .unwrap();
        assert_no_event(&events_rx);

        worker.send(CoreCommand::LoadList { limit: 500 }).unwrap();
        let items = match recv(&events_rx) {
            CoreEvent::ListLoaded(items) => items,
            _ => panic!("expected list"),
        };
        assert_eq!(
            items
                .iter()
                .map(|item| item.text.as_str())
                .collect::<Vec<_>>(),
            vec!["charlie", "bravo", "alpha"]
        );
        let bravo_id = items[1].id;

        // Write-back of bravo (not top) followed by its self-write capture:
        // suppressed via hint, then cancel path allows a normal move-to-top.
        worker
            .send(CoreCommand::GetContent {
                id: bravo_id,
                write_id: 10,
            })
            .unwrap();
        match recv(&events_rx) {
            CoreEvent::ContentForWrite {
                id,
                write_id,
                content,
            } => {
                assert_eq!(id, bravo_id);
                assert_eq!(write_id, 10);
                assert_eq!(content, b);
            }
            _ => panic!("expected content for write"),
        }
        worker
            .send(CoreCommand::Capture(CaptureJob {
                content: b.clone(),
                hint_write_id: 10,
            }))
            .unwrap();
        assert_no_event(&events_rx);

        worker
            .send(CoreCommand::GetContent {
                id: bravo_id,
                write_id: 11,
            })
            .unwrap();
        assert!(matches!(
            recv(&events_rx),
            CoreEvent::ContentForWrite { .. }
        ));
        worker
            .send(CoreCommand::CancelWrite { write_id: 11 })
            .unwrap();
        worker
            .send(CoreCommand::Capture(CaptureJob {
                content: b.clone(),
                hint_write_id: 11,
            }))
            .unwrap();
        assert!(matches!(recv(&events_rx), CoreEvent::HistoryChanged));

        // Pin, delete, clear.
        worker
            .send(CoreCommand::Pin {
                id: bravo_id,
                pinned: true,
            })
            .unwrap();
        assert!(matches!(recv(&events_rx), CoreEvent::HistoryChanged));
        worker.send(CoreCommand::LoadList { limit: 500 }).unwrap();
        let items = match recv(&events_rx) {
            CoreEvent::ListLoaded(items) => items,
            _ => panic!("expected list"),
        };
        assert_eq!(items[0].id, bravo_id);
        assert!(items[0].pinned);

        worker.send(CoreCommand::Delete { id: 999_999 }).unwrap();
        assert!(matches!(
            recv(&events_rx),
            CoreEvent::OperationFailed { op: "delete", .. }
        ));

        worker
            .send(CoreCommand::ClearUnpinned { kind: None })
            .unwrap();
        assert!(matches!(recv(&events_rx), CoreEvent::HistoryChanged));
        worker.send(CoreCommand::LoadList { limit: 500 }).unwrap();
        let items = match recv(&events_rx) {
            CoreEvent::ListLoaded(items) => items,
            _ => panic!("expected list"),
        };
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, bravo_id);

        // Scoped clear: an unpinned text capture is removed while the pinned
        // text item survives.
        worker
            .send(CoreCommand::Capture(CaptureJob {
                content: Content::text("delta").unwrap(),
                hint_write_id: 0,
            }))
            .unwrap();
        assert!(matches!(recv(&events_rx), CoreEvent::HistoryChanged));
        worker
            .send(CoreCommand::ClearUnpinned {
                kind: Some(ItemKind::Text),
            })
            .unwrap();
        assert!(matches!(recv(&events_rx), CoreEvent::HistoryChanged));
        worker.send(CoreCommand::LoadList { limit: 500 }).unwrap();
        let items = match recv(&events_rx) {
            CoreEvent::ListLoaded(items) => items,
            _ => panic!("expected list"),
        };
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, bravo_id);

        // Batch delete is atomic and tolerates duplicate ids.
        worker
            .send(CoreCommand::Capture(CaptureJob {
                content: Content::text("echo").unwrap(),
                hint_write_id: 0,
            }))
            .unwrap();
        assert!(matches!(recv(&events_rx), CoreEvent::HistoryChanged));
        worker.send(CoreCommand::LoadList { limit: 500 }).unwrap();
        let items = match recv(&events_rx) {
            CoreEvent::ListLoaded(items) => items,
            _ => panic!("expected list"),
        };
        let echo_id = items
            .iter()
            .find(|item| item.text == "echo")
            .expect("echo item")
            .id;
        worker
            .send(CoreCommand::DeleteMany {
                ids: vec![echo_id, 888_888],
            })
            .unwrap();
        assert!(matches!(
            recv(&events_rx),
            CoreEvent::OperationFailed { op: "delete", .. }
        ));
        worker
            .send(CoreCommand::DeleteMany {
                ids: vec![echo_id, echo_id],
            })
            .unwrap();
        assert!(matches!(recv(&events_rx), CoreEvent::HistoryChanged));
        worker.send(CoreCommand::LoadList { limit: 500 }).unwrap();
        let items = match recv(&events_rx) {
            CoreEvent::ListLoaded(items) => items,
            _ => panic!("expected list"),
        };
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, bravo_id);

        // Image capture through the worker.
        let image = Content::image("image/png", sample_png()).unwrap();
        worker
            .send(CoreCommand::Capture(CaptureJob {
                content: image,
                hint_write_id: 0,
            }))
            .unwrap();
        assert!(matches!(recv(&events_rx), CoreEvent::HistoryChanged));
        worker.send(CoreCommand::LoadList { limit: 500 }).unwrap();
        let items = match recv(&events_rx) {
            CoreEvent::ListLoaded(items) => items,
            _ => panic!("expected list"),
        };
        assert_eq!(items.len(), 2);
        let image_item = items
            .iter()
            .find(|item| item.kind == crate::store::ItemKind::Image)
            .unwrap();
        assert_eq!((image_item.width, image_item.height), (4, 4));

        worker.shutdown().unwrap();
        // Worker dropped its event sender; the receiver observes disconnection.
        assert!(matches!(
            events_rx.recv_timeout(Duration::from_secs(1)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
    }

    #[test]
    fn arm_write_guard_registers_and_can_be_canceled() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::open_at(temp.path().join("clip-kit")).unwrap();
        let (events_tx, events_rx) = mpsc::channel();
        let worker = WorkerHandle::spawn(store, events_tx).unwrap();
        let content = Content::text("armed").unwrap();
        let hash = content.hash();
        worker
            .send(CoreCommand::ArmWriteGuard {
                write_id: 900,
                content_hash: hash,
            })
            .unwrap();
        worker
            .send(CoreCommand::Capture(CaptureJob {
                content: content.clone(),
                hint_write_id: 900,
            }))
            .unwrap();
        assert_no_event(&events_rx);

        worker
            .send(CoreCommand::ArmWriteGuard {
                write_id: 901,
                content_hash: hash,
            })
            .unwrap();
        worker
            .send(CoreCommand::CancelWrite { write_id: 901 })
            .unwrap();
        worker
            .send(CoreCommand::Capture(CaptureJob {
                content,
                hint_write_id: 901,
            }))
            .unwrap();
        assert!(matches!(recv(&events_rx), CoreEvent::HistoryChanged));
        worker.shutdown().unwrap();
    }

    #[test]
    fn dropping_worker_handle_stops_thread() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::open_at(temp.path().join("clip-kit")).unwrap();
        let (events_tx, events_rx) = mpsc::channel();
        let worker = WorkerHandle::spawn(store, events_tx).unwrap();
        drop(worker);
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut disconnected = false;
        while Instant::now() < deadline {
            if let Err(mpsc::RecvTimeoutError::Disconnected) =
                events_rx.recv_timeout(Duration::from_millis(50))
            {
                disconnected = true;
                break;
            }
        }
        assert!(disconnected, "worker should stop after handle drop");
    }

    #[test]
    fn capture_logs_are_metadata_only() {
        static CAPTURE_BUF: std::sync::OnceLock<Arc<Mutex<Vec<u8>>>> = std::sync::OnceLock::new();
        #[derive(Clone)]
        struct CaptureBuf(Arc<Mutex<Vec<u8>>>);
        struct BufWriter(Arc<Mutex<Vec<u8>>>);
        impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for CaptureBuf {
            type Writer = BufWriter;
            fn make_writer(&'a self) -> Self::Writer {
                BufWriter(self.0.clone())
            }
        }
        impl std::io::Write for BufWriter {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let buf = CAPTURE_BUF.get_or_init(|| {
            let buf = Arc::new(Mutex::new(Vec::new()));
            let subscriber = tracing_subscriber::fmt()
                .with_writer(CaptureBuf(buf.clone()))
                .with_ansi(false)
                .finish();
            let _ = tracing::subscriber::set_global_default(subscriber);
            buf
        });
        tracing::callsite::rebuild_interest_cache();

        let temp = tempfile::tempdir().unwrap();
        let mut store = Store::open_at(temp.path().join("clip-kit")).unwrap();
        let (events_tx, _events_rx) = mpsc::channel();
        let mut guard = WriteGuard::new();
        let marker = "SECRET_MARKER_LOG_TEXT";
        handle_capture(
            &mut store,
            &events_tx,
            &mut guard,
            CaptureJob {
                content: Content::text(marker).unwrap(),
                hint_write_id: 0,
            },
        );
        let output = String::from_utf8(buf.lock().unwrap().clone()).unwrap();
        assert!(output.contains("capture"), "output={output:?}");
        assert!(output.contains("outcome=\"new\"") || output.contains("outcome=new"));
        assert!(!output.contains(marker));
        let _ = std::io::stdout().flush();
    }
    #[test]
    fn get_content_failure_reports_matching_write_id() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::open_at(temp.path().join("clip-kit")).unwrap();
        let (events_tx, events_rx) = mpsc::channel();
        let worker = WorkerHandle::spawn(store, events_tx).unwrap();
        worker
            .send(CoreCommand::GetContent {
                id: 4242,
                write_id: 77,
            })
            .unwrap();
        match recv(&events_rx) {
            CoreEvent::ContentWriteFailed { id, write_id, .. } => {
                assert_eq!(id, 4242);
                assert_eq!(write_id, 77);
            }
            _ => panic!("expected ContentWriteFailed"),
        }
        worker.shutdown().unwrap();
    }

    #[test]
    fn worker_consumes_spool_capture_off_the_dbus_thread() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::open_at(temp.path().join("clip-kit")).unwrap();
        let runtime = temp.path().join("runtime");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&runtime)
            .unwrap();
        let spool = Spool::open_at(runtime.join("clip-kit").join("spool")).unwrap();
        let (events_tx, events_rx) = mpsc::channel();
        let worker = WorkerHandle::spawn(store, events_tx).unwrap();
        let path = spool.write("spooled 中文".as_bytes()).unwrap();
        let size = "spooled 中文".len() as u64;
        worker
            .send(CoreCommand::CaptureFromSpool {
                mime: "text/plain;charset=utf-8".to_owned(),
                size,
                spool_path: path.clone(),
                hint_write_id: 0,
                spool: spool.clone(),
            })
            .unwrap();
        assert!(matches!(recv(&events_rx), CoreEvent::HistoryChanged));
        assert!(!path.exists());
        worker.send(CoreCommand::LoadList { limit: 10 }).unwrap();
        let items = match recv(&events_rx) {
            CoreEvent::ListLoaded(items) => items,
            _ => panic!("expected list"),
        };
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].text, "spooled 中文");

        // Undecodable image bytes are rejected and the spool file is still consumed.
        let bad_path = spool.write(b"not an image").unwrap();
        worker
            .send(CoreCommand::CaptureFromSpool {
                mime: "image/png".to_owned(),
                size: 12,
                spool_path: bad_path.clone(),
                hint_write_id: 0,
                spool,
            })
            .unwrap();
        assert_no_event(&events_rx);
        assert!(!bad_path.exists());
        worker.shutdown().unwrap();
    }
}
