//! Tracing initialization. Logs record metadata only, never clipboard content.

use thiserror::Error;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Error)]
pub enum LoggingError {
    #[error("failed to install tracing subscriber")]
    AlreadyInitialized,
}

pub const DEFAULT_FILTER: &str = "info,zbus=warn,tracing=warn";

/// Initialize tracing with environment filter override (`RUST_LOG`).
pub fn init() -> Result<(), LoggingError> {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_FILTER));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .with_timer(tracing_subscriber::fmt::time::SystemTime)
        .try_init()
        .map_err(|_| LoggingError::AlreadyInitialized)
}
