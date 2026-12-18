//! HTTP surface of the room server. Everything except the join routes needs a bearer token.

use crate::store::{JoinOutcome, JoinRequest};
use crate::{now_ms, random_secret, sha256_hex, HostState};
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use proto::MemberId;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

type Shared = Arc<HostState>;

pub fn router(state: Shared) -> Router {
    let authed = Router::new()
        .route("/v1/room", get(room))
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

async fn room(State(state): State<Shared>, Extension(_caller): Extension<Caller>) -> Json<serde_json::Value> {
    Json(json!({ "id": state.room_id, "name": state.room_name, "room_max": state.room_max }))
}
