//! HTTP surface of the room server. Everything except the join routes needs a bearer token.

use crate::store::{JoinOutcome, JoinRequest};
use crate::{now_ms, random_secret, sha256_hex, HostState};
use axum::extract::ws::{Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use proto::{AgentInfo, AgentRegistration, MemberId, RegisterAgentsResponse};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

type Shared = Arc<HostState>;

pub fn router(state: Shared) -> Router {
    let authed = Router::new()
        .route("/v1/room", get(room))
        .route("/v1/agents", put(put_agents).get(list_agents))
        .route("/v1/events", get(events))
        .layer(middleware::from_fn_with_state(state.clone(), require_member));
    Router::new()
        .route("/v1/join", post(join))
        .route("/v1/join/{member_id}", get(join_status))
        .merge(authed)
        .with_state(state)
}

/// JSON error body `{"error": "<code>"}` with a status.
pub struct ApiError(StatusCode, &'static str);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

fn internal<E: std::fmt::Display>(e: E) -> ApiError {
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
            now: now_ms(),
        })
        .map_err(internal)?;
    match outcome {
        JoinOutcome::Pending(member_id) => {
            // No subscribers is fine: the owner UI may not be listening yet.
            let _ = state.events.send(proto::Event::MemberPending { member_id: member_id.clone(), name: name.to_string() });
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
    let rejected = state.store.lock().unwrap().register_agents(&member, &regs, now_ms()).map_err(internal)?;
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
        *state.connections.lock().unwrap().entry(member.clone()).or_insert(0) += 1;
        Self { state, member }
    }
}

impl Drop for Presence {
    fn drop(&mut self) {
        let mut conns = self.state.connections.lock().unwrap();
        if let Some(n) = conns.get_mut(&self.member) {
            *n -= 1;
            if *n == 0 {
                conns.remove(&self.member);
            }
        }
    }
}

/// Streams `proto::Event` JSON text frames. For now every member gets every event (Task 5 adds targeting).
async fn events(State(state): State<Shared>, Extension(Caller(member)): Extension<Caller>, ws: WebSocketUpgrade) -> Response {
    // Subscribe and count presence before the upgrade completes so nothing is missed and the
    // member is online as soon as the client sees the handshake succeed.
    let rx = state.events.subscribe();
    let presence = Presence::new(state, member);
    ws.on_upgrade(move |socket| pump_events(socket, rx, presence))
}

async fn pump_events(mut socket: WebSocket, mut rx: tokio::sync::broadcast::Receiver<proto::Event>, _presence: Presence) {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(ev) => {
                    let Ok(text) = serde_json::to_string(&ev) else { continue };
                    if socket.send(WsMessage::Text(text.into())).await.is_err() {
                        break;
                    }
                }
                // Slow consumer: skip what was missed and keep streaming.
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            },
            incoming = socket.recv() => match incoming {
                Some(Ok(WsMessage::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            },
        }
    }
}
