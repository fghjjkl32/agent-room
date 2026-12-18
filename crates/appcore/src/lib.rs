//! Everything the desktop app does, without Tauri (spec addendum §2.1): hosted rooms, joining,
//! the `serve` supervisor, queries, agent settings and notification decisions. The Tauri shell
//! only maps IPC commands and events onto this crate.

pub mod dto;
pub mod error;
pub mod hosted;
pub mod join;
pub mod serve_sup;

pub use dto::*;
pub use error::AppError;
