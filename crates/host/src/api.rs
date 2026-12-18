//! HTTP surface of the room server. Everything except the join routes needs a bearer token.

use crate::{artifacts, queue, threads, workspaces as ws};
use crate::store::{JoinOutcome, JoinRequest};
use crate::{random_secret, sha256_hex, Audience, Envelope, HostState};
use axum::extract::ws::{Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use proto::{AgentInfo, AgentRegistration, MemberId, RegisterAgentsResponse};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

pub(crate) type Shared = Arc<HostState>;

pub fn router(state: Shared) -> Router {
    let authed = Router::new()
        .route("/v1/room", get(room))
        .route("/v1/agents", put(put_agents).get(list_agents))
        .route("/v1/events", get(events))
        .route("/v1/tasks", post(queue::create_task).get(queue::list_tasks))
        .route("/v1/tasks/{id}", get(queue::get_task))
        .route("/v1/tasks/{id}/claim", post(queue::claim_task))
        .route("/v1/tasks/{id}/heartbeat", post(queue::heartbeat_task))
        .route("/v1/tasks/{id}/finish", post(queue::finish_task))
        .route("/v1/tasks/{id}/messages", post(threads::post_message).get(threads::get_messages))
        .route("/v1/tasks/{id}/worklog", post(threads::post_worklog).get(threads::get_worklog))
        .route("/v1/tasks/{id}/artifacts", get(artifacts::list_for_task))
        .route("/v1/artifacts", post(artifacts::upload).layer(DefaultBodyLimit::disable()))
        .route("/v1/artifacts/{id}", get(artifacts::download))
        .route("/v1/workspaces", post(ws::ws_create).get(ws::ws_list))
        .route("/v1/workspaces/{id}", get(ws::ws_get))
        .route("/v1/workspaces/{id}/requests", post(ws::ws_request))
        .route("/v1/workspaces/{id}/requests/{task_id}/cancel", post(ws::ws_cancel))
        .route("/v1/workspaces/{id}/messages", post(ws::ws_post))
        .route("/v1/workspaces/{id}/stop", post(ws::ws_stop))
        .route("/v1/workspaces/{id}/resume", post(ws::ws_resume))
        .route("/v1/workspaces/{id}/members", post(ws::ws_invite))
        .route("/v1/workspaces/{id}/members/{member_id}/remove", post(ws::ws_remove))
        .route("/v1/workspaces/{id}/leave", post(ws::ws_leave))
        .route("/v1/workspaces/{id}/base", post(ws::ws_base))
        .route("/v1/workspaces/{id}/changes", put(ws::ws_changes))
        .route("/v1/workspaces/{id}/finish", post(ws::ws_finish))
        .route("/v1/workspaces/{id}/finished", post(ws::ws_finished))
        .route("/v1/workspaces/{id}/close", post(ws::ws_close))
        .layer(middleware::from_fn_with_state(state.clone(), require_member));
    Router::new()
        .route("/v1/join", post(join))
        .route("/v1/join/{member_id}", get(join_status))
        .merge(authed)
        .with_state(state)
}

/// JSON error body `{"error": "<code>"}` with a status.
pub struct ApiError(pub StatusCode, pub &'static str);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

pub(crate) fn internal<E: std::fmt::Display>(e: E) -> ApiError {
    eprintln!("host internal error: {e}");
    ApiError(StatusCode::INTERNAL_SERVER_ERROR, "internal")
}

/// The authenticated caller, available to handlers behind `require_member`.
#[derive(Clone, Debug)]
pub struct Caller(pub MemberId);

async fn require_member(State(state): State<Shared>, mut req: Request, next: Next) -> Result<Response, ApiError> {
    let unauthorized = || ApiError(StatusCode::UNAUTHORIZED, "unauthorized");
    let token = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or_else(unauthorized)?;
    let member = state.store.lock().unwrap().member_by_token(&sha256_hex(token)).map_err(internal)?;
    req.extensions_mut().insert(Caller(member.ok_or_else(unauthorized)?));
    Ok(next.run(req).await)
}

#[derive(Deserialize)]
struct JoinBody {
    secret: String,
    member_name: String,
}

async fn join(State(state): State<Shared>, Json(body): Json<JoinBody>) -> Result<Response, ApiError> {
    let name = body.member_name.trim();
    if name.is_empty() || name.chars().count() > 64 {
        return Err(ApiError(StatusCode::BAD_REQUEST, "bad_member_name"));
    }
    let poll_token = random_secret();
    let outcome = state
        .store
        .lock()
        .unwrap()
        .join(&JoinRequest {
            code_hash: &sha256_hex(&body.secret),
            name,
            poll_hash: &sha256_hex(&poll_token),
            placeholder_hash: &sha256_hex(&random_secret()),
            now: state.now(),
        })
        .map_err(internal)?;
    match outcome {
        JoinOutcome::Pending(member_id) => {
            // No subscribers is fine: the owner UI may not be listening yet.
            state.publish(Audience::All, proto::Event::MemberPending { member_id: member_id.clone(), name: name.to_string() });
            Ok((StatusCode::ACCEPTED, Json(json!({ "member_id": member_id, "poll_token": poll_token }))).into_response())
        }
        JoinOutcome::Invalid => Err(ApiError(StatusCode::FORBIDDEN, "invite_invalid")),
        JoinOutcome::Used => Err(ApiError(StatusCode::GONE, "invite_used")),
        JoinOutcome::Expired => Err(ApiError(StatusCode::GONE, "invite_expired")),
    }
}

#[derive(Deserialize)]
struct PollQuery {
    poll_token: String,
}

async fn join_status(
    State(state): State<Shared>,
    Path(member_id): Path<String>,
    Query(q): Query<PollQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let member = MemberId(member_id);
    let status = state
        .store
        .lock()
        .unwrap()
        .join_status(&member, &sha256_hex(&q.poll_token))
        .map_err(internal)?
        .ok_or(ApiError(StatusCode::FORBIDDEN, "poll_invalid"))?;
    let token = if status == "approved" { state.undelivered.lock().unwrap().remove(&member) } else { None };
    Ok(Json(match token {
        Some(t) => json!({ "status": status, "token": t }),
        None => json!({ "status": status }),
    }))
}

async fn room(State(state): State<Shared>, Extension(_caller): Extension<Caller>) -> Result<Json<serde_json::Value>, ApiError> {
    let scope_rules = state.store.lock().unwrap().scope_rules().map_err(internal)?;
    Ok(Json(json!({
        "id": state.room_id,
        "name": state.room_name,
        "room_max": state.room_max,
        "scope_rules": scope_rules,
    })))
}

/// Replaces the caller's agents. Capabilities outside the room scope are not registered.
async fn put_agents(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Json(regs): Json<Vec<AgentRegistration>>,
) -> Result<Json<RegisterAgentsResponse>, ApiError> {
    let mut names = std::collections::HashSet::new();
    for r in &regs {
        let mut caps = std::collections::HashSet::new();
        if r.name.trim().is_empty()
            || !names.insert(r.name.as_str())
            || r.capabilities.iter().any(|c| c.name.trim().is_empty() || !caps.insert(c.name.as_str()))
        {
            return Err(ApiError(StatusCode::BAD_REQUEST, "bad_agents"));
        }
    }
    let rejected = state.store.lock().unwrap().register_agents(&member, &regs, state.now()).map_err(internal)?;
    Ok(Json(RegisterAgentsResponse { rejected }))
}

async fn list_agents(State(state): State<Shared>, Extension(_caller): Extension<Caller>) -> Result<Json<Vec<AgentInfo>>, ApiError> {
    state.agents_with_status().map(Json).map_err(internal)
}

/// Counts one open socket for a member; presence reads the count.
struct Presence {
    state: Shared,
    member: MemberId,
}

impl Presence {
    fn new(state: Shared, member: MemberId) -> Self {
        let first = {
            let mut conns = state.connections.lock().unwrap();
            let n = conns.entry(member.clone()).or_insert(0);
            *n += 1;
            *n == 1
        };
        // The guard is released first: the workspace snapshot reads `connections`.
        if first {
            presence_changed(&state, &member);
        }
        Self { state, member }
    }
}

impl Drop for Presence {
    fn drop(&mut self) {
        let last = {
            let mut conns = self.state.connections.lock().unwrap();
            match conns.get_mut(&self.member) {
                Some(n) => {
                    *n -= 1;
                    let last = *n == 0;
                    if last {
                        conns.remove(&self.member);
                    }
                    last
                }
                None => false,
            }
        };
        if last {
            presence_changed(&self.state, &self.member);
        }
    }
}

/// Shows a member's presence change in their open workspaces; a failure only costs freshness.
fn presence_changed(state: &HostState, member: &MemberId) {
    if let Err(e) = ws::presence_changed(state, member) {
        eprintln!("host presence update failed: {e}");
    }
}

/// Streams `proto::Event` JSON text frames. `TaskAvailable` only goes to members that could take
/// the task; other events go to everyone. On connect the member is re-told about queued tasks it
/// could take, so work that arrived while it was offline is not lost.
async fn events(State(state): State<Shared>, Extension(Caller(member)): Extension<Caller>, ws: WebSocketUpgrade) -> Result<Response, ApiError> {
    // Subscribe and count presence before the upgrade completes so nothing is missed and the
    // member is online as soon as the client sees the handshake succeed.
    let rx = state.events.subscribe();
    let presence = Presence::new(state.clone(), member.clone());
    let backlog = queue::available_for_member(&state, &member).map_err(internal)?;
    let closing = state.closing.subscribe();
    let timing = state.ws;
    Ok(ws.on_upgrade(move |socket| pump_events(socket, rx, presence, member, backlog, closing, timing)))
}

async fn pump_events(
    mut socket: WebSocket,
    mut rx: tokio::sync::broadcast::Receiver<Envelope>,
    _presence: Presence,
    member: MemberId,
    backlog: Vec<proto::Event>,
    mut closing: tokio::sync::watch::Receiver<bool>,
    timing: crate::WsTiming,
) {
    use tokio::sync::broadcast::error::RecvError;
    for ev in backlog {
        let Ok(text) = serde_json::to_string(&ev) else { continue };
        if !send_within(&mut socket, WsMessage::Text(text.into()), timing.send_timeout).await {
            return;
        }
    }
    let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + timing.ping_every, timing.ping_every);
    let mut last_frame = tokio::time::Instant::now();
    loop {
        if *closing.borrow() {
            send_within(&mut socket, WsMessage::Close(None), timing.send_timeout).await;
            break;
        }
        tokio::select! {
            _ = closing.changed() => continue,
            _ = tokio::time::sleep_until(last_frame + timing.idle_timeout) => break,
            _ = ping.tick() => {
                if !send_within(&mut socket, WsMessage::Ping(Vec::new().into()), timing.send_timeout).await {
                    break;
                }
            }
            env = rx.recv() => match env {
                Ok(Envelope { audience, event }) => {
                    let for_me = match &audience {
                        Audience::All => true,
                        Audience::Members(ms) => ms.contains(&member),
                    };
                    if !for_me {
                        continue;
                    }
                    let Ok(text) = serde_json::to_string(&event) else { continue };
                    if !send_within(&mut socket, WsMessage::Text(text.into()), timing.send_timeout).await {
                        break;
                    }
                }
                // Slow consumer: events were dropped. Close so the client reconnects and resyncs.
                Err(RecvError::Lagged(_)) => {
                    send_within(&mut socket, WsMessage::Close(None), timing.send_timeout).await;
                    break;
                }
                Err(RecvError::Closed) => break,
            },
            incoming = socket.recv() => {
                last_frame = tokio::time::Instant::now();
                match incoming {
                    Some(Ok(WsMessage::Close(_))) | None | Some(Err(_)) => break,
                    // axum answers pings itself; any frame proves the member is alive.
                    Some(Ok(_)) => {}
                }
            }
        }
    }
}

/// Sends one frame; false when it failed or the member did not take it within `limit` (a peer
/// that stopped reading must not hold the pump, and with it the member's presence, forever).
async fn send_within(socket: &mut WebSocket, msg: WsMessage, limit: std::time::Duration) -> bool {
    matches!(tokio::time::timeout(limit, socket.send(msg)).await, Ok(Ok(())))
}
