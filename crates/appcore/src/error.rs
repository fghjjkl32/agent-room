//! The one error type every app command returns (spec addendum §3).

use member::{network_notice, MemberError, NetHint};
use serde::{Deserialize, Serialize};

/// `{ code, message }`; `message` is a Korean sentence shown to the person as is.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppError {
    /// `"connect_failed"` when the host could not be reached, otherwise `"error"`.
    pub code: String,
    pub message: String,
}

impl AppError {
    /// A plain error with code `"error"`.
    pub fn msg(message: impl Into<String>) -> AppError {
        AppError { code: "error".into(), message: message.into() }
    }

    /// Maps a member error: unreachable host or another network becomes `connect_failed` with
    /// the fixed network guidance; anything else keeps its Korean text.
    pub fn from_member(e: &MemberError) -> AppError {
        if e.is_transient() || matches!(e, MemberError::NotSameNetwork) {
            AppError { code: "connect_failed".into(), message: network_notice(NetHint::ConnectFailed).into() }
        } else {
            AppError::msg(e.to_string())
        }
    }
}

impl From<anyhow::Error> for AppError {
    fn from(e: anyhow::Error) -> AppError {
        match e.downcast_ref::<MemberError>() {
            Some(m) => AppError::from_member(m),
            None => AppError::msg(format!("{e:#}")),
        }
    }
}

impl From<MemberError> for AppError {
    fn from(e: MemberError) -> AppError {
        AppError::from_member(&e)
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AppError {}
