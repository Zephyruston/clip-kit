//! Isolated headless GNOME Shell integration test for MOD-002.
//!
//! Run inside `dbus-run-session` with an isolated headless GNOME Shell (see
//! `scripts/test-gnome-isolated.sh`). Skipped unless the harness environment is present.

use std::io::{Cursor, Write};
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use clip_kit::bridge::{
    self, AppServer, BridgeEvent, ExtensionClient, PROTOCOL_VERSION, spawn_extension_watcher,
    write_back_with_guard,
};
use clip_kit::content::Content;
use clip_kit::spool::Spool;
use clip_kit::store::{ItemKind, ItemView, Store};
use clip_kit::worker::{CoreCommand, CoreEvent, WorkerHandle};
use zbus::Proxy;

const EXT_UUID: &str = "clip-kit@local";
const SHELL_EXT_INTERFACE: &str = "org.gnome.Shell.Extensions";
const SHELL_EXT_PATH: &str = "/org/gnome/Shell/Extensions";
const ALPHA: &str = "SECRET_MARKER_CLIPKIT_ALPHA_中文";
const BRAVO: &str = "SECRET_MARKER_CLIPKIT_BRAVO";
const AFTER_REENABLE: &str = "SECRET_MARKER_CLIPKIT_REENABLE";

fn x11_command(program: &str) -> Command {
    let display = std::env::var("CLIPKIT_TEST_X11_DISPLAY").expect("X11 display env");
    let authority = std::env::var("CLIPKIT_TEST_X11_AUTHORITY").expect("X11 authority env");
    let mut cmd = Command::new(program);
    cmd.env("DISPLAY", display).env("XAUTHORITY", authority);
    cmd
}

fn xsel_set(text: &str) {
    let mut child = x11_command("xsel")
        .args(["--clipboard", "--input"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn xsel set");
    child
        .stdin
        .take()
        .expect("xsel stdin")
        .write_all(text.as_bytes())
        .expect("write xsel input");
    let status = child.wait().expect("wait xsel set");
    assert!(status.success(), "xsel set failed: {status}");
}

fn xsel_get() -> String {
    let output = x11_command("xsel")
        .args(["--clipboard", "--output"])
        .output()
        .expect("run xsel get");
    assert!(output.status.success(), "xsel get failed");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn sample_png(width: u32, height: u32) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(width, height, image::Rgba([10, 200, 30, 255]));
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .expect("encode png");
    out
}

fn sample_jpeg(width: u32, height: u32) -> Vec<u8> {
    let image = image::RgbImage::from_pixel(width, height, image::Rgb([10, 200, 30]));
    let mut out = Vec::new();
    image::DynamicImage::ImageRgb8(image)
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Jpeg)
        .expect("encode jpeg");
    out
}

fn wait_until<T>(timeout: Duration, mut probe: impl FnMut() -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(value) = probe() {
            return Some(value);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}

fn load_items(worker: &WorkerHandle, events: &Receiver<CoreEvent>) -> Vec<ItemView> {
    worker
        .send(CoreCommand::LoadList { limit: 500 })
        .expect("send LoadList");
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match events.recv_timeout(remaining.min(Duration::from_millis(200))) {
            Ok(CoreEvent::ListLoaded(items)) => return items,
            Ok(_) => continue,
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                panic!("list load timed out");
            }
            Err(error) => panic!("core events disconnected: {error}"),
        }
    }
}

fn wait_for_items(
    worker: &WorkerHandle,
    events: &Receiver<CoreEvent>,
    timeout: Duration,
    predicate: impl Fn(&[ItemView]) -> bool,
) -> Vec<ItemView> {
    let deadline = Instant::now() + timeout;
    loop {
        let items = load_items(worker, events);
        if predicate(&items) {
            return items;
        }
        if Instant::now() >= deadline {
            panic!("timed out waiting for items; last={}", items.len());
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}

fn wait_for_content_for_write(events: &Receiver<CoreEvent>, write_id: u64) -> Content {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match events.recv_timeout(remaining.min(Duration::from_millis(200))) {
            Ok(CoreEvent::ContentForWrite {
                write_id: got,
                content,
                ..
            }) if got == write_id => return content,
            Ok(_) => continue,
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                panic!("timed out waiting for ContentForWrite")
            }
            Err(error) => panic!("core events disconnected: {error}"),
        }
    }
}

fn wait_extension_status(ui_rx: &Receiver<BridgeEvent>, expected: bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        match ui_rx.recv_timeout(remaining.min(Duration::from_millis(200))) {
            Ok(BridgeEvent::ExtensionStatus { online }) if online == expected => return true,
            Ok(_) => continue,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => return false,
        }
    }
}

fn assert_mode_0600(path: &std::path::Path) {
    let mode = std::fs::metadata(path)
        .expect("metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600, "expected 0600 for {}", path.display());
}

#[test]
#[ignore = "requires isolated headless GNOME Shell (run make test-gnome-isolated)"]
fn gnome_bridge_end_to_end() {
    if std::env::var_os("CLIPKIT_TEST_ISOLATED_BUS").is_none() {
        eprintln!("skipping: CLIPKIT_TEST_ISOLATED_BUS not set");
        return;
    }
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = temp.path().join("data");
    let store = Store::open_at(&data_dir).expect("open store");
    let spool = Spool::open_default().expect("open spool");
    let (core_events_tx, core_events_rx) = mpsc::channel();
    let events_for_writer = core_events_tx.clone();
    let worker = WorkerHandle::spawn(store, core_events_tx).expect("spawn worker");
    let (ui_tx, ui_rx) = mpsc::channel::<BridgeEvent>();
    let server =
        AppServer::start(worker.sender(), ui_tx.clone(), spool.clone()).expect("start app service");
    let watcher = spawn_extension_watcher(ui_tx.clone()).expect("start extension watcher");

    let ext = ExtensionClient::connect().expect("connect extension client");
    let online = wait_until(Duration::from_secs(10), || ext.is_online().then_some(()));
    assert!(online.is_some(), "extension bus name did not appear");

    // Watcher must complete the protocol handshake before reporting online.
    assert!(
        wait_extension_status(&ui_rx, true, Duration::from_secs(5)),
        "watcher did not report extension online after handshake"
    );

    // E1: handshake and extension info.
    let info = ext.handshake().expect("extension handshake");
    assert_eq!(info.protocol, PROTOCOL_VERSION);
    assert_eq!(info.uuid, EXT_UUID);

    // E2/E4: text capture from external clipboard, dedupe and ordering.
    xsel_set(ALPHA);
    let items = wait_for_items(&worker, &core_events_rx, Duration::from_secs(5), |items| {
        items
            .iter()
            .any(|item| item.kind == ItemKind::Text && item.text == ALPHA)
    });
    assert_eq!(items.len(), 1);
    xsel_set(ALPHA);
    std::thread::sleep(Duration::from_millis(600));
    let items = load_items(&worker, &core_events_rx);
    assert_eq!(items.len(), 1, "duplicate capture must not add a row");
    xsel_set(BRAVO);
    let items = wait_for_items(&worker, &core_events_rx, Duration::from_secs(5), |items| {
        items.len() == 2 && items[0].text == BRAVO
    });
    assert_eq!(items[1].text, ALPHA);
    xsel_set(ALPHA);
    let items = wait_for_items(&worker, &core_events_rx, Duration::from_secs(5), |items| {
        items.len() == 2 && items[0].text == ALPHA
    });
    assert_eq!(items[1].text, BRAVO);

    // E3: image capture (PNG + JPEG) written through the extension itself.
    let png = sample_png(8, 8);
    let png_path = spool.write(&png).expect("write png spool");
    let png_len = png.len() as u64;
    let set_ok = ext
        .set_clipboard("image/png", png_len, &png_path, 0)
        .expect("set image clipboard");
    assert!(set_ok, "extension rejected image SetClipboard");
    assert!(!png_path.exists(), "extension must consume spool file");
    let items = wait_for_items(&worker, &core_events_rx, Duration::from_secs(5), |items| {
        items
            .iter()
            .any(|item| item.kind == ItemKind::Image && item.width == 8 && item.height == 8)
    });
    let image_item = items
        .iter()
        .find(|item| item.kind == ItemKind::Image && item.width == 8)
        .expect("png item");
    let stored_image = data_dir.join(&image_item.image_path);
    let stored_thumb = data_dir.join(&image_item.thumb_path);
    assert_eq!(
        std::fs::read(&stored_image).expect("read stored image"),
        png
    );
    assert_mode_0600(&stored_image);
    assert_mode_0600(&stored_thumb);
    let thumb = std::fs::read(&stored_thumb).expect("read thumb");
    let thumb_img = image::load_from_memory(&thumb).expect("decode thumb");
    assert!(thumb_img.width().max(thumb_img.height()) <= 320);

    let jpeg = sample_jpeg(6, 5);
    let jpeg_path = spool.write(&jpeg).expect("write jpeg spool");
    assert!(
        ext.set_clipboard("image/jpeg", jpeg.len() as u64, &jpeg_path, 0)
            .expect("set jpeg clipboard")
    );
    let items = wait_for_items(&worker, &core_events_rx, Duration::from_secs(5), |items| {
        items
            .iter()
            .any(|item| item.kind == ItemKind::Image && item.width == 6 && item.height == 5)
    });
    let jpeg_item = items
        .iter()
        .find(|item| item.kind == ItemKind::Image && item.width == 6)
        .expect("jpeg item");
    assert!(jpeg_item.image_path.ends_with(".jpg"));
    assert_eq!(
        std::fs::read(data_dir.join(&jpeg_item.image_path)).expect("read jpeg"),
        jpeg
    );

    // E5: write back a middle item through the extension; history must not change,
    // and the self-write capture must consume the WriteGuard.
    let ordered_ids: Vec<i64> = items.iter().map(|item| item.id).collect();
    let target = items
        .iter()
        .find(|item| item.kind == ItemKind::Text && item.text == BRAVO)
        .expect("middle item");
    let write_id = 77u64;
    worker
        .send(CoreCommand::GetContent {
            id: target.id,
            write_id,
        })
        .expect("send GetContent");
    let content = wait_for_content_for_write(&core_events_rx, write_id);
    assert_eq!(content, Content::Text(BRAVO.to_owned()));
    write_back_with_guard(
        &ext,
        &spool,
        &content,
        write_id,
        &worker.sender(),
        &events_for_writer,
    )
    .expect("write back via extension");
    assert_eq!(xsel_get(), BRAVO);

    let drain_deadline = Instant::now() + Duration::from_millis(800);
    let mut saw_write_result = false;
    loop {
        let remaining = drain_deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match core_events_rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
            Ok(CoreEvent::HistoryChanged) => {
                panic!("self-write capture must not emit HistoryChanged")
            }
            Ok(CoreEvent::ExtensionWriteResult {
                write_id: got,
                ok: true,
            }) if got == write_id => saw_write_result = true,
            Ok(_) => continue,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(error) => panic!("core events disconnected: {error}"),
        }
    }
    assert!(saw_write_result, "missing ExtensionWriteResult(ok=true)");

    let items_after = load_items(&worker, &core_events_rx);
    let ids_after: Vec<i64> = items_after.iter().map(|item| item.id).collect();
    assert_eq!(
        ids_after, ordered_ids,
        "self-write capture must not reorder or duplicate history"
    );

    // An immediate external copy of the same content must move it to top, proving
    // the guard was consumed by the self-write capture above.
    xsel_set(BRAVO);
    let items = wait_for_items(&worker, &core_events_rx, Duration::from_secs(5), |items| {
        items.first().is_some_and(|item| item.text == BRAVO)
    });
    assert!(items.first().is_some_and(|item| item.text == BRAVO));

    // E6: activate and center the GPUI probe window (launched by the harness).
    let activated = wait_until(Duration::from_secs(5), || {
        ext.activate_panel("org.clipkit.ClipKit", true)
            .ok()
            .filter(|ok| *ok)
    });
    assert!(
        activated.is_some(),
        "extension could not find/activate the GPUI probe window"
    );
    std::thread::sleep(Duration::from_millis(400));
    // Activate again while the panel window already has focus: the focused-monitor
    // lookup must still resolve through the fallback monitor/fallback work area.
    let activated_again = ext
        .activate_panel("org.clipkit.ClipKit", true)
        .expect("activate panel again");
    assert!(
        activated_again,
        "extension could not re-activate the already focused probe window"
    );
    std::thread::sleep(Duration::from_millis(200));

    // E8: malformed / out-of-tree / symlink spool requests are rejected and cleaned up.
    let app_conn = zbus::block_on(zbus::Connection::session()).expect("session bus");
    let app_proxy = zbus::block_on(Proxy::new(
        &app_conn,
        bridge::APP_BUS_NAME,
        bridge::APP_OBJECT_PATH,
        bridge::APP_INTERFACE,
    ))
    .expect("app proxy");
    let bad_path = spool.write(b"abc").expect("write bad spool");
    let bad_path_str = bad_path.to_str().expect("path utf8").to_owned();
    let accepted: bool =
        zbus::block_on(app_proxy.call("Capture", &("text/plain", 99u64, bad_path_str, 0u64)))
            .expect("call Capture");
    assert!(!accepted);
    assert!(!bad_path.exists());
    let outside_accepted: bool = zbus::block_on(app_proxy.call(
        "Capture",
        &("text/plain", 1u64, "/etc/passwd".to_owned(), 0u64),
    ))
    .expect("call Capture outside");
    assert!(!outside_accepted);

    let outside_file = temp.path().join("outside-target.txt");
    std::fs::write(&outside_file, b"safe").expect("write outside target");
    let link_path = spool.dir().join(format!("s-1-{}.bin", "a".repeat(8)));
    std::os::unix::fs::symlink(&outside_file, &link_path).expect("create symlink");
    let link_set = ext
        .set_clipboard("text/plain;charset=utf-8", 4, &link_path, 0)
        .expect("set clipboard with symlink spool");
    assert!(!link_set, "extension must reject symlink spool files");
    assert_eq!(std::fs::read(&outside_file).expect("read outside"), b"safe");
    let _ = std::fs::remove_file(&link_path);

    // E7: disabling the extension takes it offline and writeback fails without wl-clipboard fallback.
    let shell_conn = zbus::block_on(zbus::Connection::session()).expect("session bus");
    let shell_proxy = zbus::block_on(Proxy::new(
        &shell_conn,
        "org.gnome.Shell.Extensions",
        SHELL_EXT_PATH,
        SHELL_EXT_INTERFACE,
    ))
    .expect("shell extensions proxy");
    let disabled: bool =
        zbus::block_on(shell_proxy.call("DisableExtension", &(EXT_UUID.to_owned(),)))
            .expect("disable extension");
    assert!(disabled, "DisableExtension returned false");
    let offline = wait_until(Duration::from_secs(5), || (!ext.is_online()).then_some(()));
    assert!(offline.is_some(), "extension did not go offline");
    assert!(
        wait_extension_status(&ui_rx, false, Duration::from_secs(5)),
        "watcher did not report extension offline"
    );

    // A failed writeback must cancel the pending WriteGuard.
    let alpha_item = {
        let items = load_items(&worker, &core_events_rx);
        items
            .iter()
            .find(|item| item.kind == ItemKind::Text && item.text == ALPHA)
            .cloned()
            .expect("alpha item")
    };
    let failed_write_id = 555u64;
    worker
        .send(CoreCommand::GetContent {
            id: alpha_item.id,
            write_id: failed_write_id,
        })
        .expect("send GetContent");
    let failed_content = wait_for_content_for_write(&core_events_rx, failed_write_id);
    let failed = write_back_with_guard(
        &ext,
        &spool,
        &failed_content,
        failed_write_id,
        &worker.sender(),
        &events_for_writer,
    );
    assert!(
        failed.is_err(),
        "writeback must fail while extension is offline"
    );
    let mut saw_failed_result = false;
    let result_deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < result_deadline && !saw_failed_result {
        match core_events_rx.recv_timeout(Duration::from_millis(100)) {
            Ok(CoreEvent::ExtensionWriteResult {
                write_id,
                ok: false,
            }) if write_id == failed_write_id => saw_failed_result = true,
            Ok(_) => continue,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(error) => panic!("core events disconnected: {error}"),
        }
    }
    assert!(saw_failed_result, "missing ExtensionWriteResult(ok=false)");
    let spool_entries = std::fs::read_dir(spool.dir())
        .expect("read spool dir")
        .count();
    assert_eq!(
        spool_entries, 0,
        "spool must be clean after failed writeback"
    );

    let enabled: bool =
        zbus::block_on(shell_proxy.call("EnableExtension", &(EXT_UUID.to_owned(),)))
            .expect("enable extension");
    assert!(enabled, "EnableExtension returned false");
    let re_online = wait_until(Duration::from_secs(10), || {
        ext.is_online().then(|| ext.handshake().ok()).flatten()
    });
    assert!(re_online.is_some(), "extension did not come back online");
    assert!(
        wait_extension_status(&ui_rx, true, Duration::from_secs(5)),
        "watcher did not report extension online after re-enable"
    );

    // The canceled guard must not suppress a real copy of the same content.
    xsel_set(ALPHA);
    let items = wait_for_items(&worker, &core_events_rx, Duration::from_secs(5), |items| {
        items.first().is_some_and(|item| item.text == ALPHA)
    });
    assert!(items.first().is_some_and(|item| item.text == ALPHA));

    // Capture works again after re-enable.
    xsel_set(AFTER_REENABLE);
    let items = wait_for_items(&worker, &core_events_rx, Duration::from_secs(5), |items| {
        items.iter().any(|item| item.text == AFTER_REENABLE)
    });
    assert!(items.iter().any(|item| item.text == AFTER_REENABLE));

    // E9: second app instance must fail to own the D-Bus name; CLI toggle reaches the app.
    let second = AppServer::start(worker.sender(), ui_tx, spool.clone());
    assert!(
        matches!(second, Err(bridge::BridgeError::AlreadyRunning)),
        "second app server must not acquire the bus name"
    );
    bridge::toggle_running_app().expect("toggle running app");
    let mut saw_toggle = false;
    let toggle_deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < toggle_deadline && !saw_toggle {
        match ui_rx.recv_timeout(Duration::from_millis(100)) {
            Ok(BridgeEvent::Toggle) => saw_toggle = true,
            Ok(_) => continue,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(error) => panic!("ui events disconnected: {error}"),
        }
    }
    assert!(saw_toggle, "toggle_running_app did not deliver Toggle");

    std::thread::sleep(Duration::from_millis(500));
    let spool_entries = std::fs::read_dir(spool.dir())
        .expect("read spool dir")
        .count();
    assert_eq!(spool_entries, 0, "spool must be empty after all operations");

    watcher.shutdown().expect("shutdown watcher");
    worker.shutdown().expect("shutdown worker");
    server.shutdown().expect("shutdown server");
}
