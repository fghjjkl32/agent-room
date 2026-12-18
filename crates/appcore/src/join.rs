//! Joining rooms from the app (spec addendum §2.2, §4 `join-progress`) and the host PC joining
//! its own room so its agents take part (R5).

use crate::hosted::HostedRooms;
use crate::{AppError, JoinProgress, JoinTicket};
use member::{forget_room, load_saved_rooms, MemberError, Notice, TokenStore};
use proto::{MemberId, RoomId};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::task::JoinHandle;

/// Receives every progress step of a join.
pub type ProgressSink = Arc<dyn Fn(JoinProgress) + Send + Sync>;

const WAITING: &str = "방장이 승인할 때까지 기다립니다.";

struct Running {
    member_id: MemberId,
    task: JoinHandle<()>,
}

/// Joins waiting for the owner's decision.
pub struct Joins {
    home: PathBuf,
    tokens: Arc<dyn TokenStore>,
    allow_loopback: bool,
    running: Arc<Mutex<HashMap<String, Running>>>,
}

fn progress(join_id: &str, stage: &str, message: impl Into<String>) -> JoinProgress {
    JoinProgress { join_id: join_id.to_string(), stage: stage.to_string(), message: message.into() }
}

impl Joins {
    pub fn new(home: PathBuf, tokens: Arc<dyn TokenStore>, allow_loopback: bool) -> Self {
        Joins { home, tokens, allow_loopback, running: Arc::new(Mutex::new(HashMap::new())) }
    }

    /// Sends the join request and returns at once; the owner's decision arrives on `sink`
    /// (`waiting`, then `retrying` lines while the host is unreachable, then `approved`,
    /// `rejected` or `failed`). An unreadable, used or expired invite is an error here.
    pub async fn start(&self, invite: &str, name: &str, sink: ProgressSink) -> Result<JoinTicket, AppError> {
        let join_id = proto::MessageId::new().to_string();
        let notice: Notice = {
            let (sink, join_id) = (sink.clone(), join_id.clone());
            Arc::new(move |line: &str| sink(progress(&join_id, "retrying", line)))
        };
        let pending = cli::join_room(&self.home, invite.trim(), name, self.allow_loopback, self.tokens.clone(), Some(notice)).await?;
        let member_id = pending.member_id().clone();
        let ticket = JoinTicket { join_id: join_id.clone(), room_name: pending.room_name().to_string(), member_id: member_id.to_string() };
        sink(progress(&join_id, "waiting", WAITING));

        // Held until the task is registered, so a fast finish cannot run before the entry exists.
        let mut running = self.running.lock().unwrap();
        let registry = self.running.clone();
        let id = join_id.clone();
        let task = tokio::spawn(async move {
            let res = pending.wait_approved().await;
            // Cancel took the entry: it owns the outcome and cleans up.
            if registry.lock().unwrap().remove(&id).is_none() {
                return;
            }
            sink(match res {
                Ok(client) => progress(&id, "approved", format!("'{}' 방에 참여했습니다.", client.saved_room().room_name)),
                Err(e @ MemberError::JoinRejected) => progress(&id, "rejected", e.to_string()),
                Err(e) => progress(&id, "failed", AppError::from_member(&e).message),
            });
        });
        running.insert(join_id, Running { member_id, task });
        Ok(ticket)
    }

    /// Stops waiting for `join_id` and removes anything the join saved (room record and token).
    /// Unknown or finished joins are ignored.
    pub async fn cancel(&self, join_id: &str) {
        let Some(run) = self.running.lock().unwrap().remove(join_id) else { return };
        run.task.abort();
        let _ = run.task.await;
        for r in load_saved_rooms(&self.home).unwrap_or_default().into_iter().filter(|r| r.member_id == run.member_id) {
            let _ = forget_room(&self.home, &r.room_id, &r.member_id);
            let _ = self.tokens.delete(&r.room_id, &r.member_id);
        }
    }
}

/// Joins the room this PC hosts as a member named `name` and approves the request at once (R5),
/// so this PC's agents work in its own room. Saves the room like any other join.
pub async fn self_join(home: &Path, hosted: &HostedRooms, room: &RoomId, name: &str, tokens: Arc<dyn TokenStore>) -> Result<(), AppError> {
    if load_saved_rooms(home)?.iter().any(|r| &r.room_id == room) {
        hosted.with(room, |_| ())?;
        return Ok(());
    }
    let (invite, loopback) = hosted.with(room, |h| (h.create_invite().encode(), h.addr.ip().is_loopback()))?;
    let pending = cli::join_room(home, &invite, name, loopback, tokens, None).await?;
    hosted.approve(room, pending.member_id())?;
    pending.wait_approved().await?;
    Ok(())
}
