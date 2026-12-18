//! Reading a saved room's tasks (`agent-room log` / `tasks`, and the desktop app).

use anyhow::{anyhow, Result};
use member::{load_saved_rooms, RoomClient, TokenStore};
use proto::{TaskId, Target};
use std::collections::HashMap;
use std::path::Path;

use crate::{format_log, state_label};

/// The saved room named `room` (name or id), or the only/first saved room.
pub async fn connect_saved(home: &Path, room: Option<&str>, tokens: &dyn TokenStore) -> Result<RoomClient> {
    let rooms = load_saved_rooms(home)?;
    let saved = match room {
        Some(r) => rooms.into_iter().find(|s| s.room_name == r || s.room_id.as_str() == r).ok_or_else(|| anyhow!("저장된 방 중에 '{r}' 이 없습니다."))?,
        None => rooms.into_iter().next().ok_or_else(|| anyhow!("저장된 방이 없습니다. 먼저 `agent-room join` 으로 참여해 주세요."))?,
    };
    Ok(RoomClient::connect_with(&saved, tokens).await?)
}

/// A task's conversation and work log in time order, followed by its final result if any.
pub async fn task_log_text(client: &RoomClient, task_id: &TaskId, fmt_time: &dyn Fn(i64) -> String) -> Result<String> {
    let task = client.task(task_id).await?;
    let thread = client.messages(task_id, None).await?;
    let worklog = client.worklog(task_id).await?;
    let names = client.agents().await?.into_iter().map(|a| (a.id, a.name)).collect();
    let mut text = format_log(&task, &thread, &worklog, &names, fmt_time);
    if let Some(r) = &task.result {
        text.push_str(&format!("\n최종 결과:\n{r}\n"));
    }
    Ok(text)
}

/// The room's latest tasks, one line each (newest first as the host lists them).
pub async fn tasks_text(client: &RoomClient, fmt_time: &dyn Fn(i64) -> String) -> Result<String> {
    let names: HashMap<_, _> = client.agents().await?.into_iter().map(|a| (a.id, a.name)).collect();
    let tasks = client.list_tasks(None, Some(50)).await?;
    let mut text = String::new();
    if tasks.is_empty() {
        text.push_str("작업이 없습니다.\n");
    }
    for t in tasks {
        let from = names.get(&t.from_agent).cloned().unwrap_or_else(|| t.from_agent.to_string());
        let target = match &t.target {
            Target::Agent(a) => names.get(a).cloned().unwrap_or_else(|| a.to_string()),
            Target::Capability(c) => c.clone(),
        };
        let body = t.body.lines().next().unwrap_or("");
        text.push_str(&format!("{} {} [{}] {} → {}: {}\n", fmt_time(t.created_at), t.id, state_label(t.state), from, target, body));
    }
    Ok(text)
}
