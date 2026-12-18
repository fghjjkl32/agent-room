//! Errors a member can hit. Display text is Korean and safe to show to people.

use crate::net::{network_notice, NetHint};

#[derive(Debug, thiserror::Error)]
pub enum MemberError {
    /// The invite's host is not on any of this machine's networks.
    #[error("{}", network_notice(NetHint::Join))]
    NotSameNetwork,
    /// Could not reach the host, or its certificate did not match the invite.
    #[error("{}", network_notice(NetHint::ConnectFailed))]
    ConnectFailed(String),
    /// The host's certificate is not the one in the invite (host folder reset, or another
    /// machine at that address). Retrying cannot fix it.
    #[error("방 서버의 인증서 지문이 초대 코드와 다릅니다. 방장에게 새 초대 코드를 받아 다시 참여해 주세요.")]
    CertMismatch,
    /// The host answered with an error status.
    #[error("{}", api_message(.code))]
    Api { status: u16, code: String },
    #[error("방장이 참여를 거절했습니다.")]
    JoinRejected,
    #[error("승인은 되었지만 인증 정보를 받지 못했습니다. 방장에게 새 초대 코드를 받아 다시 참여해 주세요.")]
    TokenNotDelivered,
    #[error("이 PC 에 저장된 인증 정보가 없습니다. 방장에게 새 초대 코드를 받아 다시 참여해 주세요.")]
    NoToken,
    #[error("저장소 오류: {0}")]
    Store(String),
    #[error("방장 응답을 해석하지 못했습니다: {0}")]
    Protocol(String),
    #[error("파일 오류: {0}")]
    Io(String),
}

fn api_message(code: &str) -> String {
    match code {
        "invite_invalid" => "초대 코드가 올바르지 않습니다.".into(),
        "invite_used" => "이미 사용된 초대 코드입니다. 방장에게 새 초대 코드를 받아 주세요.".into(),
        "invite_expired" => "초대 코드가 만료되었습니다. 방장에게 새 초대 코드를 받아 주세요.".into(),
        "unauthorized" => "인증이 만료되었거나 방에서 제외되었습니다. 방장에게 새 초대 코드를 받아 다시 참여해 주세요.".into(),
        other => format!("방장이 요청을 거절했습니다 ({other})."),
    }
}

impl MemberError {
    /// The machine-readable host error code, if this is an API error.
    pub fn code(&self) -> Option<&str> {
        match self {
            MemberError::Api { code, .. } => Some(code),
            _ => None,
        }
    }

    /// Worth retrying: the host could not be reached, or answered 5xx / 408 / 429.
    pub fn is_transient(&self) -> bool {
        match self {
            MemberError::ConnectFailed(_) => true,
            MemberError::Api { status, .. } => *status >= 500 || *status == 408 || *status == 429,
            _ => false,
        }
    }
}

pub type Result<T> = std::result::Result<T, MemberError>;
