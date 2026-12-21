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
    #[error("이 PC에 저장된 인증 정보가 없습니다. 방장에게 새 초대 코드를 받아 다시 참여해 주세요.")]
    NoToken,
    #[error("저장 데이터 오류: {0}")]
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
        "not_your_agent" => "내 에이전트가 아니어서 사용할 수 없습니다.".into(),
        "not_code_capability" => "코드 작업용 일이 아니어서 공동 작업 공간에서 쓸 수 없습니다. 코드 작업용 일을 골라 주세요.".into(),
        "unknown_capability" => "그 일은 에이전트가 할 줄 아는 일 목록에 없습니다. 일 이름을 다시 확인해 주세요.".into(),
        "workspace_exists" => "이미 같은 공동 작업 공간이 열려 있습니다.".into(),
        "too_many_members" => "공동 작업 공간 참여자가 너무 많습니다. 참여자를 줄인 뒤 다시 시도해 주세요.".into(),
        "unknown_member" => "방에 없는 참여자입니다.".into(),
        "bad_title" => "공동 작업 공간 제목이 올바르지 않습니다. 제목을 비우지 말고 너무 길지 않게 입력해 주세요.".into(),
        "workspace_not_open" => "이미 끝났거나 닫힌 공동 작업 공간입니다.".into(),
        "queue_full" => "대기 중인 요청이 너무 많습니다. 앞의 요청이 끝난 뒤 다시 보내 주세요.".into(),
        "empty_message" => "내용이 비어 있습니다. 내용을 입력해 주세요.".into(),
        "message_too_large" => "메시지가 너무 깁니다. 내용을 줄여서 다시 보내 주세요.".into(),
        "not_your_item" => "내가 보낸 요청이 아니어서 취소할 수 없습니다.".into(),
        "not_queued" => "이미 대기열에서 빠진 요청입니다. 시작했거나 취소되었을 수 있습니다.".into(),
        "unknown_message" => "찾을 수 없는 메시지입니다.".into(),
        "not_a_question" => "질문 메시지가 아니어서 답할 수 없습니다.".into(),
        "already_answered" => "다른 참여자가 먼저 답했습니다.".into(),
        "thread_paused" => "대화가 멈춰 있습니다. 대화가 다시 시작된 뒤에 답해 주세요.".into(),
        "not_paused" => "멈춘 작업이 없어 이어 갈 수 없습니다.".into(),
        "owner_only" => "공동 작업 공간 주인만 할 수 있습니다.".into(),
        "not_running" => "지금 실행 중인 요청이 아니어서 중단할 수 없습니다.".into(),
        "cannot_remove_owner" => "공동 작업 공간 주인은 내보낼 수 없습니다.".into(),
        "owner_cannot_leave" => "공동 작업 공간 주인은 나갈 수 없습니다. 공동 작업 공간을 끝내 주세요.".into(),
        "base_already_set" => "이미 기준 상태가 정해져 있습니다.".into(),
        "stale_report" => "더 새로운 변경 내용이 이미 들어와 있습니다.".into(),
        "item_running" => "요청이 실행 중입니다. 끝난 뒤 다시 시도해 주세요.".into(),
        "not_finishing" => "마무리 중인 공동 작업 공간이 아닙니다.".into(),
        "changes_pending" => "마지막 요청의 변경 내용이 아직 방 서버에 오지 않았습니다. 주인 PC의 Agent Room이 켜져 있는지 확인한 뒤 다시 마무리해 주세요. 계속 안 되면 닫기로 끝낼 수 있습니다. 이때 PR은 만들어지지 않습니다.".into(),
        "not_workspace_agent" => "이 공동 작업 공간의 에이전트가 아니어서 요청을 가져갈 수 없습니다.".into(),
        "not_your_turn" => "아직 이 요청의 차례가 아닙니다. 앞의 요청이 끝날 때까지 기다려 주세요.".into(),
        "unknown_task" => "찾을 수 없는 작업입니다.".into(),
        "unknown_artifact" => "찾을 수 없는 결과물입니다.".into(),
        "unknown_workspace" => "찾을 수 없는 공동 작업 공간입니다.".into(),
        "stale_lease" => "이 작업은 이미 중단되었거나 다른 곳에서 넘겨받았습니다.".into(),
        "bad_finished" => "공동 작업 공간 마무리 내용이 올바르지 않습니다.".into(),
        "bad_changes" => "변경 내용이 올바르지 않습니다.".into(),
        "task_finished" => "이미 끝난 작업이라 더 보낼 수 없습니다.".into(),
        "use_workspace" => "공동 작업 공간 화면에서 답해 주세요.".into(),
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

#[cfg(test)]
mod tests {
    use super::api_message;

    const NEW_CODES: &[&str] = &[
        "not_your_agent", "not_code_capability", "unknown_capability", "workspace_exists",
        "too_many_members", "unknown_member", "bad_title", "workspace_not_open", "queue_full",
        "empty_message", "message_too_large", "not_your_item", "not_queued", "unknown_message",
        "not_a_question", "already_answered", "thread_paused", "owner_only", "not_running",
        "cannot_remove_owner", "owner_cannot_leave", "base_already_set", "stale_report",
        "item_running", "not_finishing", "not_workspace_agent", "not_your_turn", "unknown_task",
        "unknown_artifact", "unknown_workspace", "stale_lease", "bad_finished", "bad_changes",
        "task_finished", "changes_pending", "use_workspace", "not_paused",
    ];

    #[test]
    fn workspace_codes_have_korean_text_without_raw_code() {
        for code in NEW_CODES {
            let msg = api_message(code);
            assert!(!msg.contains(code), "{code}: {msg}");
            assert!(msg.chars().any(|c| ('가'..='힣').contains(&c)), "{code}: {msg}");
            assert!(msg.ends_with('.'), "{code}: {msg}");
        }
    }

    #[test]
    fn specified_copy_and_existing_mappings() {
        assert_eq!(api_message("already_answered"), "다른 참여자가 먼저 답했습니다.");
        assert_eq!(
            api_message("queue_full"),
            "대기 중인 요청이 너무 많습니다. 앞의 요청이 끝난 뒤 다시 보내 주세요."
        );
        assert_eq!(api_message("owner_only"), "공동 작업 공간 주인만 할 수 있습니다.");
        assert_eq!(api_message("invite_invalid"), "초대 코드가 올바르지 않습니다.");
        assert_eq!(api_message("zzz"), "방장이 요청을 거절했습니다 (zzz).");
    }
}
