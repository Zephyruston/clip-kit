//! Core library for clip-kit.
//!
//! Scope: validated content model, history storage, core worker,
//! GNOME extension D-Bus bridge/spool channel, selection/filter state machine,
//! GPUI panel UI, CLI parsing and logging.

pub use gpui;
pub use gpui_platform;

pub mod bridge;
pub mod cli;
pub mod content;
pub mod logging;
pub mod selection;
pub mod spool;
pub mod store;
pub mod ui;
pub mod worker;
