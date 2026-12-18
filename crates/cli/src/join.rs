//! Joining a room with an invite code (`agent-room join`, and the desktop app).

use anyhow::{anyhow, Result};
use member::{JoinOptions, Notice, PendingJoin, RoomClient, TokenStore};
use proto::Invite;
use std::path::Path;
use std::sync::Arc;

/// Decodes `invite` and asks the host to let `name` in. The room is saved under `home` once the
/// owner approves ([`PendingJoin::wait_approved`]).
pub async fn join_room(home: &Path, invite: &str, name: &str, allow_loopback: bool, tokens: Arc<dyn TokenStore>, notice: Option<Notice>) -> Result<PendingJoin> {
    let invite = Invite::decode(invite).map_err(|e| anyhow!("초대 코드를 읽을 수 없습니다: {e}"))?;
    let opts = JoinOptions { allow_loopback, home: Some(home.to_path_buf()), tokens: Some(tokens), notice, ..JoinOptions::default() };
    Ok(RoomClient::join_with(&invite, name, opts).await?)
}
