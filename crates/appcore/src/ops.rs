//! The commands that combine several parts: creating a room (host + self-join, R5), joining and
//! leaving (spec addendum §2.3, §3). The shell restarts `serve` and the event bridge afterwards.

use crate::join::{self_join, ProgressSink};
use crate::rooms::saved_rooms;
use crate::{App, AppError, CreatedRoom, JoinTicket};
use member::{forget_room, load_saved_rooms, network_notice, NetHint};
use proto::RoomId;

/// The member name this PC uses in the rooms it hosts.
pub const SELF_MEMBER_NAME: &str = "방장";
const NOT_JOINED: &str = "이 PC 가 참여한 방이 아닙니다.";
const EMPTY_NAME: &str = "이름을 적어 주세요.";

impl App {
    /// Opens a room on this PC, joins it as [`SELF_MEMBER_NAME`] so this PC's agents work in it
    /// and returns the room with a first invite.
    pub async fn create_room(&self, name: &str, max_autonomy: &str, scope_rules: &[String]) -> Result<CreatedRoom, AppError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(AppError::msg(EMPTY_NAME));
        }
        let room_max = cli::parse_autonomy(max_autonomy)?;
        let (id, invite) = self.hosted.create(name, room_max, scope_rules).await?;
        self_join(&self.home, &self.hosted, &id, SELF_MEMBER_NAME, self.tokens.clone()).await?;
        let room = self.summary(&id, name).await;
        Ok(CreatedRoom { room, invite: invite.encode() })
    }

    /// Sends a join request; the outcome arrives on `sink`.
    pub async fn join_room(&self, invite: &str, member_name: &str, sink: ProgressSink) -> Result<JoinTicket, AppError> {
        let member_name = member_name.trim();
        if member_name.is_empty() {
            return Err(AppError::msg(EMPTY_NAME));
        }
        self.joins.start(invite, member_name, sink).await
    }

    /// Forgets every membership of `room` on this PC with its token. A room this PC hosts keeps
    /// running.
    pub async fn leave_room(&self, room: &RoomId) -> Result<(), AppError> {
        if !saved_rooms(self).iter().any(|s| &s.room_id == room) {
            return Err(AppError::msg(NOT_JOINED));
        }
        for r in load_saved_rooms(&self.home)?.into_iter().filter(|r| &r.room_id == room) {
            forget_room(&self.home, &r.room_id, &r.member_id)?;
            let _ = self.tokens.delete(&r.room_id, &r.member_id);
        }
        self.forget_client(room);
        Ok(())
    }
}

/// The fixed network guidance for `"create"`, `"join"` or `"connect_failed"`.
pub fn network_notice_text(hint: &str) -> Result<&'static str, AppError> {
    let h = match hint {
        "create" => NetHint::Create,
        "join" => NetHint::Join,
        "connect_failed" => NetHint::ConnectFailed,
        _ => return Err(AppError::msg("알 수 없는 안내입니다.")),
    };
    Ok(network_notice(h))
}
