//! Process entry point for the clip-kit desktop application.

use std::process::ExitCode;
use std::sync::mpsc;

use clip_kit::bridge::{self, AppServer, BridgeError, BridgeEvent};
use clip_kit::cli::{self, Command};
use clip_kit::logging;
use clip_kit::spool::Spool;
use clip_kit::store::Store;
use clip_kit::ui::runtime::{self, UiResources};
use clip_kit::worker::WorkerHandle;

fn main() -> ExitCode {
    let command = match cli::parse(std::env::args().skip(1)) {
        Ok(command) => command,
        Err(error) => {
            eprintln!("clip-kit: {error}");
            eprint!("{}", cli::USAGE);
            return ExitCode::from(2);
        }
    };
    match dispatch(command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("clip-kit: {error}");
            ExitCode::FAILURE
        }
    }
}

fn dispatch(command: Command) -> Result<(), Box<dyn std::error::Error>> {
    match command {
        Command::Version => {
            println!("clip-kit {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Command::Help => {
            print!("{}", cli::USAGE);
            Ok(())
        }
        Command::Toggle => {
            if let Err(error) = bridge::toggle_running_app() {
                return Err(Box::new(std::io::Error::other(format!(
                    "service is not available: {error}"
                ))));
            }
            Ok(())
        }
        Command::Run => run_service(),
    }
}

fn run_service() -> Result<(), Box<dyn std::error::Error>> {
    logging::init()?;
    match bridge::running_instance_exists() {
        Ok(true) => {
            tracing::info!(event = "already_running", "clip-kit is already running");
            return Ok(());
        }
        Ok(false) => {}
        Err(error) => {
            tracing::debug!(event = "instance_check_failed", error = %error);
        }
    }
    let spool = match Spool::open_default() {
        Ok(spool) => spool,
        Err(error) => {
            tracing::error!(event = "spool_open_failed", error = %error);
            return Err(error.into());
        }
    };
    let store = match Store::open_default() {
        Ok(store) => store,
        Err(error) => {
            tracing::error!(event = "store_open_failed", error = %error);
            return Err(error.into());
        }
    };
    let data_dir = store.dir().to_path_buf();

    let (core_events_tx, core_events_rx) = mpsc::channel();
    let worker = WorkerHandle::spawn(store, core_events_tx)?;
    let (bridge_tx, bridge_rx) = mpsc::channel::<BridgeEvent>();
    let server = match AppServer::start(worker.sender(), bridge_tx.clone(), spool.clone()) {
        Ok(server) => server,
        Err(BridgeError::AlreadyRunning) => {
            tracing::info!(event = "already_running", "clip-kit is already running");
            let _ = worker.shutdown();
            return Ok(());
        }
        Err(error) => {
            let _ = worker.shutdown();
            return Err(error.into());
        }
    };
    let watcher = match bridge::spawn_extension_watcher(bridge_tx.clone()) {
        Ok(watcher) => Some(watcher),
        Err(error) => {
            tracing::warn!(event = "extension_watcher_failed", error = %error);
            None
        }
    };
    drop(bridge_tx);

    let mut signals = signal_hook::iterator::Signals::new([
        signal_hook::consts::SIGTERM,
        signal_hook::consts::SIGINT,
    ])?;
    let signal_handle = signals.handle();
    let (shutdown_tx, shutdown_rx) = mpsc::channel::<()>();
    let signal_thread = std::thread::Builder::new()
        .name("clipkit-signal".to_owned())
        .spawn(move || {
            if signals.forever().next().is_some() {
                let _ = shutdown_tx.send(());
            }
        })?;

    tracing::info!(event = "core_ready", "clip-kit service started");
    runtime::run_ui(UiResources {
        core_tx: worker.sender(),
        core_events_rx,
        bridge_events_rx: bridge_rx,
        spool,
        data_dir,
        worker,
        server,
        watcher,
        shutdown_rx,
        signal_handle,
    });
    if signal_thread.join().is_err() {
        tracing::warn!(event = "signal_thread_panicked");
    }
    tracing::info!(event = "shutdown", "clip-kit service stopping");
    Ok(())
}
