//! Pinned-TLS client for the room server: join flow, one thin method per host route, and the
//! event stream with automatic reconnect.

use crate::error::{MemberError, Result};
use crate::net::{local_ifaces, same_subnet};
use crate::state::{agent_room_home, save_room, KeychainTokenStore, SavedRoom, TokenStore};
use futures_util::{SinkExt, Stream, StreamExt};
use proto::*;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Text of the TLS error the pin verifier raises; found again in error chains to tell a wrong
/// certificate (never fixed by retrying) apart from a network problem.
const PIN_MISMATCH: &str = "agent-room certificate fingerprint mismatch";

/// Whether an error (anywhere in its source chain) is the pin verifier refusing the certificate.
/// The chain wraps it in io and hyper errors whose types differ by library, so its debug text is
/// searched for the verifier's own marker.
fn is_pin_mismatch(e: &dyn std::fmt::Debug) -> bool {
    format!("{e:?}").contains(PIN_MISMATCH)
}

/// Accepts exactly one certificate: the one whose SHA-256 equals the invite's fingerprint.
/// The host name is irrelevant (LAN IPs, self-signed cert); the signature checks still run.
#[derive(Debug)]
struct PinVerifier {
    expected: [u8; 32],
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        let got: [u8; 32] = Sha256::digest(end_entity.as_ref()).into();
        if got == self.expected {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(PIN_MISMATCH.into()))
        }
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// rustls config that trusts only the certificate with this SHA-256 fingerprint.
#[allow(deprecated)] // classical TLS is enough for a LAN-only, fingerprint-pinned channel
pub fn pinned_tls_config(fingerprint: [u8; 32]) -> ClientConfig {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .expect("ring supports the default protocol versions")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinVerifier { expected: fingerprint, provider }))
        .with_no_client_auth()
}

fn build_http(tls: &ClientConfig) -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .use_preconfigured_tls(tls.clone())
        .connect_timeout(CONNECT_TIMEOUT)
        .build()
        .map_err(|e| MemberError::Protocol(e.to_string()))
}

fn net_err(e: reqwest::Error) -> MemberError {
    if is_pin_mismatch(&e) {
        MemberError::CertMismatch
    } else if e.is_decode() {
        MemberError::Protocol(e.to_string())
    } else {
        MemberError::ConnectFailed(e.to_string())
    }
}

/// Maps a non-2xx response to `MemberError::Api` using the host's `{"error": code}` body.
async fn check(resp: reqwest::Response) -> Result<reqwest::Response> {
    if resp.status().is_success() {
        return Ok(resp);
    }
    let status = resp.status().as_u16();
    let code = resp
        .json::<serde_json::Value>()
        .await
        .ok()
        .and_then(|v| v["error"].as_str().map(str::to_string))
        .unwrap_or_else(|| format!("http_{status}"));
    Err(MemberError::Api { status, code })
}

async fn json_of<T: DeserializeOwned>(resp: reqwest::Response) -> Result<T> {
    check(resp).await?.json().await.map_err(|e| MemberError::Protocol(e.to_string()))
}

/// Room facts from `GET /v1/room`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RoomInfo {
    pub id: RoomId,
    pub name: String,
    pub room_max: Autonomy,
    pub scope_rules: Vec<ScopeRule>,
}

/// Receives Korean progress lines meant for the person (e.g. retries while waiting).
pub type Notice = Arc<dyn Fn(&str) + Send + Sync>;

/// Knobs for joining. `Default` is the production setting: subnet check on, default home,
/// OS keychain, 1 s poll.
#[derive(Clone)]
pub struct JoinOptions {
    /// Skip the same-subnet check (tests, CLI `--allow-loopback`).
    pub allow_loopback: bool,
    /// Storage root; `None` → `AGENT_ROOM_HOME` or `~/.agent-room`.
    pub home: Option<PathBuf>,
    /// Token storage; `None` → OS keychain.
    pub tokens: Option<Arc<dyn TokenStore>>,
    /// Delay between approval polls.
    pub poll_interval: Duration,
    /// How long to keep polling when approved but the token has not shown up.
    pub token_grace: Duration,
    /// Longest wait between retries after a network error while waiting for approval.
    pub max_retry_delay: Duration,
    /// After approval, how long to keep retrying the room lookup when the host is unreachable
    /// (the token has already been handed out once and would be lost).
    pub room_retry_for: Duration,
    /// Where to tell the person about retries (Korean text). `None` → silent.
    pub notice: Option<Notice>,
}

impl Default for JoinOptions {
    fn default() -> Self {
        Self {
            allow_loopback: false,
            home: None,
            tokens: None,
            poll_interval: Duration::from_secs(1),
            token_grace: Duration::from_secs(10),
            max_retry_delay: Duration::from_secs(15),
            room_retry_for: Duration::from_secs(120),
            notice: None,
        }
    }
}

#[derive(Clone)]
struct Inner {
    http: reqwest::Client,
    tls: Arc<ClientConfig>,
    addr: SocketAddr,
    token: String,
    session: Option<String>,
    saved: SavedRoom,
}

/// Authenticated handle to one room. Cheap to clone.
#[derive(Clone)]
pub struct RoomClient {
    inner: Arc<Inner>,
}

/// A join the host has not decided yet.
pub struct PendingJoin {
    http: reqwest::Client,
    tls: Arc<ClientConfig>,
    addr: SocketAddr,
    invite: Invite,
    member_id: MemberId,
    poll_token: String,
    opts: JoinOptions,
}

#[derive(Deserialize)]
struct JoinAccepted {
    member_id: MemberId,
    poll_token: String,
}

#[derive(Deserialize)]
struct JoinStatus {
    status: String,
    token: Option<String>,
}

impl RoomClient {
    /// Joins with production defaults. Fails with `NotSameNetwork` before connecting when the
    /// host is not on one of this machine's networks.
    pub async fn join(invite: &Invite, member_name: &str) -> Result<PendingJoin> {
        Self::join_with(invite, member_name, JoinOptions::default()).await
    }

    pub async fn join_with(invite: &Invite, member_name: &str, opts: JoinOptions) -> Result<PendingJoin> {
        if !opts.allow_loopback && !same_subnet(&local_ifaces(), invite.addr) {
            return Err(MemberError::NotSameNetwork);
        }
        let tls = Arc::new(pinned_tls_config(invite.fingerprint));
        let http = build_http(&tls)?;
        let addr = SocketAddr::new(invite.addr, invite.port);
        let resp = http
            .post(format!("https://{addr}/v1/join"))
            .timeout(REQUEST_TIMEOUT)
            .json(&serde_json::json!({ "secret": invite.secret, "member_name": member_name }))
            .send()
            .await
            .map_err(net_err)?;
        let accepted: JoinAccepted = json_of(resp).await?;
        Ok(PendingJoin { http, tls, addr, invite: invite.clone(), member_id: accepted.member_id, poll_token: accepted.poll_token, opts })
    }

    /// Reconnects with the token in the OS keychain.
    pub async fn connect(saved: &SavedRoom) -> Result<RoomClient> {
        Self::connect_with(saved, &KeychainTokenStore).await
    }

    /// Reconnects with a token from `tokens`, and checks that the host still accepts it.
    pub async fn connect_with(saved: &SavedRoom, tokens: &dyn TokenStore) -> Result<RoomClient> {
        let token = tokens.get(&saved.room_id, &saved.member_id)?.ok_or(MemberError::NoToken)?;
        let client = Self::build(saved.clone(), token)?;
        client.room().await?;
        Ok(client)
    }

    /// A client for a saved room without asking the host first, for when the host is not
    /// reachable yet (the caller retries). Fails only when no token is stored.
    pub fn offline_with(saved: &SavedRoom, tokens: &dyn TokenStore) -> Result<RoomClient> {
        let token = tokens.get(&saved.room_id, &saved.member_id)?.ok_or(MemberError::NoToken)?;
        Self::build(saved.clone(), token)
    }

    fn build(saved: SavedRoom, token: String) -> Result<RoomClient> {
        let tls = Arc::new(pinned_tls_config(saved.fingerprint));
        let http = build_http(&tls)?;
        let addr = SocketAddr::new(saved.addr, saved.port);
        Ok(RoomClient { inner: Arc::new(Inner { http, tls, addr, token, session: None, saved }) })
    }

    /// Same client, but every request carries `X-Agent-Session: <session>`. The host uses it to
    /// refuse task creation from runner-launched sessions (prefix `runner`).
    pub fn with_session(&self, session: impl Into<String>) -> RoomClient {
        RoomClient { inner: Arc::new(Inner { session: Some(session.into()), ..(*self.inner).clone() }) }
    }

    pub fn member_id(&self) -> &MemberId {
        &self.inner.saved.member_id
    }

    pub fn room_id(&self) -> &RoomId {
        &self.inner.saved.room_id
    }

    /// The record to persist for reconnecting (no token in it).
    pub fn saved_room(&self) -> &SavedRoom {
        &self.inner.saved
    }

    fn req(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        let mut r = self.inner.http.request(method, format!("https://{}{path}", self.inner.addr)).bearer_auth(&self.inner.token);
        if let Some(s) = &self.inner.session {
            r = r.header("x-agent-session", s);
        }
        r
    }

    /// Sends a JSON-sized request and returns the checked response.
    async fn send(&self, rb: reqwest::RequestBuilder) -> Result<reqwest::Response> {
        check(rb.timeout(REQUEST_TIMEOUT).send().await.map_err(net_err)?).await
    }

    async fn get_json<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        json_of(self.send(self.req(reqwest::Method::GET, path)).await?).await
    }

    async fn send_json<B: Serialize + ?Sized, T: DeserializeOwned>(&self, method: reqwest::Method, path: &str, body: &B) -> Result<T> {
        json_of(self.send(self.req(method, path).json(body)).await?).await
    }

    // ---- room & agents ----

    pub async fn room(&self) -> Result<RoomInfo> {
        self.get_json("/v1/room").await
    }

    /// Replaces this member's agents. Capabilities outside the room scope come back in `rejected`.
    pub async fn register_agents(&self, regs: &[AgentRegistration]) -> Result<RegisterAgentsResponse> {
        self.send_json(reqwest::Method::PUT, "/v1/agents", regs).await
    }

    pub async fn agents(&self) -> Result<Vec<AgentInfo>> {
        self.get_json("/v1/agents").await
    }

    // ---- tasks ----

    pub async fn create_task(&self, task: &NewTask) -> Result<TaskId> {
        let v: serde_json::Value = self.send_json(reqwest::Method::POST, "/v1/tasks", task).await?;
        v["task_id"].as_str().map(|s| TaskId(s.to_string())).ok_or_else(|| MemberError::Protocol("missing task_id".into()))
    }

    /// Newest first; `limit` defaults to 50 on the host.
    pub async fn list_tasks(&self, state: Option<TaskState>, limit: Option<u32>) -> Result<Vec<TaskView>> {
        let mut rb = self.req(reqwest::Method::GET, "/v1/tasks");
        if let Some(s) = state {
            let s = serde_json::to_value(s).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            rb = rb.query(&[("state", s)]);
        }
        if let Some(l) = limit {
            rb = rb.query(&[("limit", l)]);
        }
        let tasks: Vec<TaskView> = json_of(self.send(rb).await?).await?;
        // Task ids end up in file paths and branch names on the runner: drop unsafe ones.
        Ok(tasks.into_iter().filter(|t| proto::is_safe_id(t.id.as_str())).collect())
    }

    /// Fails with `Protocol` if `id` or the returned task id is not a safe id (see `proto::is_safe_id`).
    pub async fn task(&self, id: &TaskId) -> Result<TaskView> {
        check_task_id(id)?;
        let t: TaskView = self.get_json(&format!("/v1/tasks/{id}")).await?;
        if &t.id != id {
            return Err(MemberError::Protocol(format!("unexpected task id {:?}", t.id.as_str())));
        }
        Ok(t)
    }

    pub async fn claim(&self, id: &TaskId, agent: &AgentId) -> Result<ClaimResponse> {
        self.send_json(reqwest::Method::POST, &format!("/v1/tasks/{id}/claim"), &ClaimRequest { agent_id: agent.clone() }).await
    }

    pub async fn heartbeat(&self, id: &TaskId, lease_id: &str) -> Result<()> {
        let _: serde_json::Value = self
            .send_json(reqwest::Method::POST, &format!("/v1/tasks/{id}/heartbeat"), &HeartbeatRequest { lease_id: lease_id.into() })
            .await?;
        Ok(())
    }

    pub async fn finish(&self, id: &TaskId, state: TaskState, body: &str, lease_id: &str) -> Result<()> {
        let req = FinishRequest { state, body: body.into(), lease_id: lease_id.into() };
        let _: serde_json::Value = self.send_json(reqwest::Method::POST, &format!("/v1/tasks/{id}/finish"), &req).await?;
        Ok(())
    }

    // ---- threads ----

    pub async fn post_message(&self, id: &TaskId, msg: &PostMessage) -> Result<Message> {
        self.send_json(reqwest::Method::POST, &format!("/v1/tasks/{id}/messages"), msg).await
    }

    /// Messages in order; with `after`, only those newer than that message.
    pub async fn messages(&self, id: &TaskId, after: Option<&MessageId>) -> Result<Vec<Message>> {
        let mut rb = self.req(reqwest::Method::GET, &format!("/v1/tasks/{id}/messages"));
        if let Some(a) = after {
            rb = rb.query(&[("after", a.as_str())]);
        }
        json_of(self.send(rb).await?).await
    }

    pub async fn post_worklog(&self, id: &TaskId, entries: &[WorklogEntry]) -> Result<()> {
        let _: serde_json::Value = self.send_json(reqwest::Method::POST, &format!("/v1/tasks/{id}/worklog"), entries).await?;
        Ok(())
    }

    pub async fn worklog(&self, id: &TaskId) -> Result<Vec<WorklogEntry>> {
        self.get_json(&format!("/v1/tasks/{id}/worklog")).await
    }

    // ---- shared workspaces ----

    async fn ws_post_unit<B: Serialize + ?Sized>(&self, method: reqwest::Method, path: &str, body: &B) -> Result<()> {
        let _: serde_json::Value = self.send_json(method, path, body).await?;
        Ok(())
    }

    pub async fn create_workspace(&self, req: &NewWorkspace) -> Result<WorkspaceSnapshot> {
        let snap: WorkspaceSnapshot = self.send_json(reqwest::Method::POST, "/v1/workspaces", req).await?;
        check_workspace_id(&snap.id)?;
        Ok(snap)
    }

    /// The workspaces this member takes part in.
    pub async fn workspaces(&self) -> Result<Vec<WorkspaceSummary>> {
        let list: Vec<WorkspaceSummary> = self.get_json("/v1/workspaces").await?;
        Ok(list.into_iter().filter(|w| proto::is_safe_id(w.id.as_str())).collect())
    }

    /// Fails with `Protocol` if `id` or the returned workspace id is not a safe id.
    pub async fn workspace(&self, id: &WorkspaceId) -> Result<WorkspaceSnapshot> {
        check_workspace_id(id)?;
        let snap: WorkspaceSnapshot = self.get_json(&format!("/v1/workspaces/{id}")).await?;
        if &snap.id != id {
            return Err(MemberError::Protocol(format!("unexpected workspace id {:?}", snap.id.as_str())));
        }
        Ok(snap)
    }

    /// The snapshot body exactly as the host sent it (for byte comparison).
    pub async fn workspace_raw(&self, id: &WorkspaceId) -> Result<Vec<u8>> {
        check_workspace_id(id)?;
        let resp = self.send(self.req(reqwest::Method::GET, &format!("/v1/workspaces/{id}"))).await?;
        Ok(resp.bytes().await.map_err(net_err)?.to_vec())
    }

    pub async fn workspace_request(&self, id: &WorkspaceId, body: &str) -> Result<WorkspaceItem> {
        check_workspace_id(id)?;
        self.send_json(reqwest::Method::POST, &format!("/v1/workspaces/{id}/requests"), &WorkspaceRequest { body: body.into() }).await
    }

    pub async fn workspace_cancel(&self, id: &WorkspaceId, item: &TaskId) -> Result<()> {
        check_workspace_id(id)?;
        check_task_id(item)?;
        self.ws_post_unit(reqwest::Method::POST, &format!("/v1/workspaces/{id}/requests/{item}/cancel"), &serde_json::json!({})).await
    }

    pub async fn workspace_post(&self, id: &WorkspaceId, post: &WorkspacePost) -> Result<WorkspaceMessage> {
        check_workspace_id(id)?;
        self.send_json(reqwest::Method::POST, &format!("/v1/workspaces/{id}/messages"), post).await
    }

    pub async fn workspace_stop(&self, id: &WorkspaceId, item: &TaskId) -> Result<()> {
        check_workspace_id(id)?;
        self.ws_post_unit(reqwest::Method::POST, &format!("/v1/workspaces/{id}/stop"), &WorkspaceStop { item_id: item.clone() }).await
    }

    pub async fn workspace_invite(&self, id: &WorkspaceId, members: &[MemberId]) -> Result<()> {
        check_workspace_id(id)?;
        self.ws_post_unit(reqwest::Method::POST, &format!("/v1/workspaces/{id}/members"), &WorkspaceInvite { members: members.to_vec() }).await
    }

    pub async fn workspace_remove(&self, id: &WorkspaceId, member: &MemberId) -> Result<()> {
        check_workspace_id(id)?;
        if !proto::is_safe_id(member.as_str()) {
            return Err(MemberError::Protocol(format!("invalid member id {:?}", member.as_str())));
        }
        self.ws_post_unit(reqwest::Method::POST, &format!("/v1/workspaces/{id}/members/{member}/remove"), &serde_json::json!({})).await
    }

    pub async fn workspace_leave(&self, id: &WorkspaceId) -> Result<()> {
        check_workspace_id(id)?;
        self.ws_post_unit(reqwest::Method::POST, &format!("/v1/workspaces/{id}/leave"), &serde_json::json!({})).await
    }

    pub async fn workspace_set_base(&self, id: &WorkspaceId, base: &str) -> Result<()> {
        check_workspace_id(id)?;
        self.ws_post_unit(reqwest::Method::POST, &format!("/v1/workspaces/{id}/base"), &WorkspaceBase { base_commit: base.into() }).await
    }

    pub async fn workspace_report_changes(&self, id: &WorkspaceId, c: &WorkspaceChanges) -> Result<()> {
        check_workspace_id(id)?;
        self.ws_post_unit(reqwest::Method::PUT, &format!("/v1/workspaces/{id}/changes"), &WorkspaceChangesReport { changes: c.clone() }).await
    }

    /// The owner resumes the current item paused at the thread cap.
    pub async fn workspace_resume(&self, id: &WorkspaceId) -> Result<()> {
        check_workspace_id(id)?;
        self.ws_post_unit(reqwest::Method::POST, &format!("/v1/workspaces/{id}/resume"), &serde_json::json!({})).await
    }

    pub async fn workspace_finish(&self, id: &WorkspaceId) -> Result<()> {
        check_workspace_id(id)?;
        self.ws_post_unit(reqwest::Method::POST, &format!("/v1/workspaces/{id}/finish"), &serde_json::json!({})).await
    }

    pub async fn workspace_finished(&self, id: &WorkspaceId, r: &WorkspaceFinished) -> Result<()> {
        check_workspace_id(id)?;
        self.ws_post_unit(reqwest::Method::POST, &format!("/v1/workspaces/{id}/finished"), r).await
    }

    pub async fn workspace_close(&self, id: &WorkspaceId) -> Result<()> {
        check_workspace_id(id)?;
        self.ws_post_unit(reqwest::Method::POST, &format!("/v1/workspaces/{id}/close"), &serde_json::json!({})).await
    }

    // ---- artifacts ----

    /// The files uploaded for a task, oldest first.
    pub async fn task_artifacts(&self, id: &TaskId) -> Result<Vec<ArtifactInfo>> {
        self.get_json(&format!("/v1/tasks/{id}/artifacts")).await
    }

    async fn upload(&self, task: Option<&TaskId>, part: reqwest::multipart::Part) -> Result<ArtifactId> {
        let mut form = reqwest::multipart::Form::new();
        if let Some(t) = task {
            form = form.text("task_id", t.to_string());
        }
        form = form.part("file", part);
        // No overall timeout: uploads can be large.
        let resp = check(self.req(reqwest::Method::POST, "/v1/artifacts").multipart(form).send().await.map_err(net_err)?).await?;
        let v: serde_json::Value = resp.json().await.map_err(|e| MemberError::Protocol(e.to_string()))?;
        v["artifact_id"].as_str().map(|s| ArtifactId(s.to_string())).ok_or_else(|| MemberError::Protocol("missing artifact_id".into()))
    }

    pub async fn upload_artifact(&self, task: Option<&TaskId>, file_name: &str, bytes: Vec<u8>) -> Result<ArtifactId> {
        self.upload(task, reqwest::multipart::Part::bytes(bytes).file_name(file_name.to_string())).await
    }

    /// Streams a file from disk; the display name is the file's base name.
    pub async fn upload_artifact_file(&self, task: Option<&TaskId>, path: &Path) -> Result<ArtifactId> {
        let io = |e: std::io::Error| MemberError::Io(format!("{}: {e}", path.display()));
        let file = tokio::fs::File::open(path).await.map_err(io)?;
        let len = file.metadata().await.map_err(io)?.len();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        self.upload(task, reqwest::multipart::Part::stream_with_length(reqwest::Body::from(file), len).file_name(name)).await
    }

    /// Streams an artifact to `dest` and returns its size. A partial file is removed on failure.
    pub async fn download_artifact(&self, id: &ArtifactId, dest: &Path) -> Result<u64> {
        let io = |e: std::io::Error| MemberError::Io(format!("{}: {e}", dest.display()));
        let resp = check(self.req(reqwest::Method::GET, &format!("/v1/artifacts/{id}")).send().await.map_err(net_err)?).await?;
        let out = tokio::fs::File::create(dest).await.map_err(io)?;
        let size = write_body(resp, out, dest).await?;
        mark_downloaded(dest);
        Ok(size)
    }

    /// Streams an artifact into `dir` under the name the uploader gave it (from
    /// `Content-Disposition`; the artifact id if there is none). An existing file is never
    /// overwritten: `name (1).ext`, `name (2).ext`, ... are tried instead. Returns the path.
    pub async fn download_artifact_into(&self, id: &ArtifactId, dir: &Path) -> Result<PathBuf> {
        let resp = check(self.req(reqwest::Method::GET, &format!("/v1/artifacts/{id}")).send().await.map_err(net_err)?).await?;
        let name = resp
            .headers()
            .get(reqwest::header::CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok())
            .and_then(disposition_file_name)
            .and_then(|n| safe_file_name(&n))
            .unwrap_or_else(|| id.to_string());
        tokio::fs::create_dir_all(dir).await.map_err(|e| MemberError::Io(format!("{}: {e}", dir.display())))?;
        let (path, out) = create_unique(dir, &name).await?;
        write_body(resp, out, &path).await?;
        mark_downloaded(&path);
        Ok(path)
    }

    // ---- events ----

    /// Live room events. Reconnects forever with backoff 1 s → 30 s (doubling, reset after a
    /// successful connect), pings every 20 s and treats 45 s of silence as a dead connection; the
    /// host closes lagging sockets and re-sends queued work on connect. Dropping the stream stops
    /// the connection. Use [`RoomClient::event_feed`] to also learn when to resync.
    pub fn events(&self) -> impl Stream<Item = Event> + Send + 'static {
        self.events_with_backoff(Duration::from_secs(1), Duration::from_secs(30))
    }

    pub fn events_with_backoff(&self, initial: Duration, max: Duration) -> impl Stream<Item = Event> + Send + 'static {
        let opts = EventOptions { initial_backoff: initial, max_backoff: max, ..EventOptions::default() };
        self.event_feed(opts).filter_map(|item| async move {
            match item {
                EventItem::Event(e) => Some(e),
                EventItem::Resync | EventItem::Fatal(_) => None,
            }
        })
    }

    /// Events plus an [`EventItem::Resync`] after every reconnect: events may have been missed
    /// while the connection was down, so the caller should refetch what it cares about.
    pub fn event_feed(&self, opts: EventOptions) -> impl Stream<Item = EventItem> + Send + 'static {
        let (tx, rx) = tokio::sync::mpsc::channel(256);
        tokio::spawn(run_events(self.inner.clone(), tx, opts));
        tokio_stream::wrappers::ReceiverStream::new(rx)
    }
}

/// Timing of the live event connection.
#[derive(Debug, Clone, Copy)]
pub struct EventOptions {
    /// First reconnect delay; doubles up to `max_backoff`, reset after a successful connect.
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
    /// How often the client pings the host.
    pub ping_every: Duration,
    /// No frame at all (event, ping, pong) for this long → the connection is dead; reconnect.
    pub idle_timeout: Duration,
    /// A connection must stay up this long before the reconnect backoff starts over.
    pub stable_after: Duration,
}

impl Default for EventOptions {
    fn default() -> Self {
        Self { initial_backoff: Duration::from_secs(1), max_backoff: Duration::from_secs(30), ping_every: Duration::from_secs(20), idle_timeout: Duration::from_secs(45), stable_after: Duration::from_secs(10) }
    }
}

/// One item of [`RoomClient::event_feed`].
#[derive(Debug, Clone, PartialEq)]
pub enum EventItem {
    Event(Event),
    /// The connection was re-established; events in between may be lost.
    Resync,
    /// The stream has stopped for good; this is its last item.
    Fatal(FatalReason),
}

/// Why an event stream stopped for good.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FatalReason {
    /// The host's certificate is not the pinned one any more (see [`MemberError::CertMismatch`]).
    CertMismatch,
}

impl FatalReason {
    /// The matching error, for its Korean text and handling.
    pub fn error(self) -> MemberError {
        match self {
            FatalReason::CertMismatch => MemberError::CertMismatch,
        }
    }
}

fn check_workspace_id(id: &WorkspaceId) -> Result<()> {
    if proto::is_safe_id(id.as_str()) {
        Ok(())
    } else {
        Err(MemberError::Protocol(format!("invalid workspace id {:?}", id.as_str())))
    }
}

fn check_task_id(id: &TaskId) -> Result<()> {
    if proto::is_safe_id(id.as_str()) {
        Ok(())
    } else {
        Err(MemberError::Protocol(format!("invalid task id {:?}", id.as_str())))
    }
}

/// Streams a response body into `out`; removes `dest` if anything fails.
async fn write_body(resp: reqwest::Response, mut out: tokio::fs::File, dest: &Path) -> Result<u64> {
    use tokio::io::AsyncWriteExt;
    let io = |e: std::io::Error| MemberError::Io(format!("{}: {e}", dest.display()));
    let mut stream = resp.bytes_stream();
    let mut size = 0u64;
    let result: Result<()> = async {
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(net_err)?;
            size += chunk.len() as u64;
            out.write_all(&chunk).await.map_err(io)?;
        }
        out.flush().await.map_err(io)
    }
    .await;
    if let Err(e) = result {
        drop(out);
        let _ = tokio::fs::remove_file(dest).await;
        return Err(e);
    }
    Ok(size)
}

/// File name from a `Content-Disposition` header; RFC 5987 `filename*=UTF-8''...` wins.
fn disposition_file_name(h: &str) -> Option<String> {
    let mut plain = None;
    for part in h.split(';').map(str::trim) {
        if let Some(enc) = part.strip_prefix("filename*=UTF-8''").or_else(|| part.strip_prefix("filename*=utf-8''")) {
            return percent_decode(enc);
        }
        if let Some(v) = part.strip_prefix("filename=") {
            plain = Some(v.trim_matches('"').to_string());
        }
    }
    plain
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// A bare file name that is safe on every OS, or `None`: the last path segment with control
/// characters dropped, the characters Windows refuses (`: < > " | ? *`) turned into `_`, and
/// surrounding blanks and trailing dots removed. `.`, `..` and Windows device names (`CON`,
/// `nul.txt`, ...) are refused. Without this, `C:x.exe` would be drive-relative on Windows and
/// land in the process's current folder.
fn safe_file_name(name: &str) -> Option<String> {
    let base = name.rsplit(['/', '\\']).next()?;
    let clean: String = base.chars().filter(|c| !c.is_control()).map(|c| if matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*') { '_' } else { c }).collect();
    let clean = clean.trim().trim_end_matches(['.', ' ']);
    (!clean.is_empty() && !is_windows_device_name(clean)).then(|| clean.to_string())
}

/// `CON`, `PRN`, `AUX`, `NUL`, `CONIN$`, `CONOUT$`, `COM1`-`COM9`, `LPT1`-`LPT9`, in any case and
/// with any extension: Windows opens the device instead of a file.
fn is_windows_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_lowercase();
    match stem.as_str() {
        "con" | "prn" | "aux" | "nul" | "conin$" | "conout$" => true,
        s => (s.starts_with("com") || s.starts_with("lpt")) && matches!(&s[3..], "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"),
    }
}

/// Creates `dir/name`, or `dir/stem (n).ext` if taken, atomically (`create_new`). `name` must be a
/// single plain file name, and every candidate must land directly in `dir`.
async fn create_unique(dir: &Path, name: &str) -> Result<(PathBuf, tokio::fs::File)> {
    let mut parts = Path::new(name).components();
    if !matches!((parts.next(), parts.next()), (Some(std::path::Component::Normal(_)), None)) {
        return Err(MemberError::Io(format!("받은 파일 이름 '{name}' 은 쓸 수 없습니다")));
    }
    let p = Path::new(name);
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| name.to_string());
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    for n in 0..1000 {
        let candidate = if n == 0 { dir.join(name) } else { dir.join(format!("{stem} ({n}){ext}")) };
        if candidate.parent() != Some(dir) {
            return Err(MemberError::Io(format!("받은 파일 이름 '{name}' 은 쓸 수 없습니다")));
        }
        match tokio::fs::OpenOptions::new().write(true).create_new(true).open(&candidate).await {
            Ok(f) => return Ok((candidate, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(MemberError::Io(format!("{}: {e}", candidate.display()))),
        }
    }
    Err(MemberError::Io(format!("{}: 같은 이름의 파일이 너무 많습니다", dir.join(name).display())))
}

/// Marks a downloaded file as coming from another computer (Mark-of-the-Web, zone 3), so Windows
/// warns before running it. Best effort; elsewhere nothing is done.
fn mark_downloaded(path: &Path) {
    #[cfg(windows)]
    {
        let mut ads = path.as_os_str().to_owned();
        ads.push(":Zone.Identifier");
        let _ = std::fs::write(ads, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
    #[cfg(not(windows))]
    let _ = path;
}

async fn ws_connect(inner: &Inner) -> std::result::Result<WsStream, tokio_tungstenite::tungstenite::Error> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut req = format!("wss://{}/v1/events", inner.addr).into_client_request()?;
    // The token came from the host as base64url, so this cannot fail.
    if let Ok(v) = format!("Bearer {}", inner.token).parse() {
        req.headers_mut().insert("authorization", v);
    }
    if let Some(s) = inner.session.as_deref().and_then(|s| s.parse().ok()) {
        req.headers_mut().insert("x-agent-session", s);
    }
    let connector = tokio_tungstenite::Connector::Rustls(inner.tls.clone());
    let (ws, _) = tokio::time::timeout(CONNECT_TIMEOUT, tokio_tungstenite::connect_async_tls_with_config(req, None, false, Some(connector)))
        .await
        .map_err(|_| tokio_tungstenite::tungstenite::Error::Io(std::io::ErrorKind::TimedOut.into()))??;
    Ok(ws)
}

type WsStream = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn run_events(inner: Arc<Inner>, tx: tokio::sync::mpsc::Sender<EventItem>, opts: EventOptions) {
    use tokio_tungstenite::tungstenite::Message as Ws;
    let mut delay = opts.initial_backoff;
    let mut connected_before = false;
    loop {
        let attempt = ws_connect(&inner).await;
        // A different certificate never fixes itself: stop instead of reconnecting forever.
        if let Err(e) = &attempt {
            if is_pin_mismatch(e) {
                let _ = tx.send(EventItem::Fatal(FatalReason::CertMismatch)).await;
                return;
            }
        }
        if let Ok(mut ws) = attempt {
            let up_since = tokio::time::Instant::now();
            if connected_before && tx.send(EventItem::Resync).await.is_err() {
                return;
            }
            connected_before = true;
            let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + opts.ping_every, opts.ping_every);
            let mut last_frame = tokio::time::Instant::now();
            loop {
                tokio::select! {
                    _ = tx.closed() => return,
                    _ = tokio::time::sleep_until(last_frame + opts.idle_timeout) => break,
                    _ = ping.tick() => {
                        // A peer that stopped reading must not block us past the idle limit.
                        match tokio::time::timeout(opts.idle_timeout, ws.send(Ws::Ping(Vec::new().into()))).await {
                            Ok(Ok(())) => {}
                            _ => break,
                        }
                    }
                    frame = ws.next() => {
                        last_frame = tokio::time::Instant::now();
                        match frame {
                            Some(Ok(Ws::Text(t))) => {
                                if let Ok(ev) = serde_json::from_str::<Event>(t.as_str()) {
                                    if tx.send(EventItem::Event(ev)).await.is_err() {
                                        return;
                                    }
                                }
                            }
                            Some(Ok(Ws::Ping(p))) => {
                                if tokio::time::timeout(opts.idle_timeout, ws.send(Ws::Pong(p))).await.is_err() {
                                    break;
                                }
                            }
                            Some(Ok(Ws::Close(_))) | None | Some(Err(_)) => break,
                            Some(Ok(_)) => {}
                        }
                    }
                }
            }
            // Only a connection that stayed up resets the backoff; a host that accepts and drops
            // at once is not hammered.
            if up_since.elapsed() >= opts.stable_after {
                delay = opts.initial_backoff;
            }
        }
        tokio::select! {
            _ = tx.closed() => return,
            _ = tokio::time::sleep(delay) => {}
        }
        delay = (delay * 2).min(opts.max_backoff);
    }
}

impl PendingJoin {
    pub fn member_id(&self) -> &MemberId {
        &self.member_id
    }

    /// The room name the invite carried.
    pub fn room_name(&self) -> &str {
        &self.invite.room_name
    }

    /// Polls until the host decides. On approval: keeps the token in the token store, writes
    /// `rooms.json`, and returns the connected client.
    pub async fn wait_approved(self) -> Result<RoomClient> {
        let url = format!("https://{}/v1/join/{}", self.addr, self.member_id);
        let mut approved_since: Option<tokio::time::Instant> = None;
        let mut retry_delay = self.opts.poll_interval;
        let mut told = false;
        let token = loop {
            let polled = async {
                let resp = self.http.get(&url).timeout(REQUEST_TIMEOUT).query(&[("poll_token", &self.poll_token)]).send().await.map_err(net_err)?;
                json_of::<JoinStatus>(resp).await
            }
            .await;
            let st = match polled {
                Ok(st) => st,
                Err(e) if e.is_transient() => {
                    // The host PC may be restarting or the Wi-Fi may blink: keep waiting.
                    if !told {
                        self.notify("방장 PC 에 잠시 연결하지 못했습니다. 연결될 때까지 계속 기다립니다…");
                        told = true;
                    }
                    tokio::time::sleep(retry_delay).await;
                    retry_delay = (retry_delay * 2).min(self.opts.max_retry_delay.max(self.opts.poll_interval));
                    continue;
                }
                Err(e) => return Err(e),
            };
            if told {
                self.notify("방장 PC 에 다시 연결했습니다.");
                told = false;
            }
            retry_delay = self.opts.poll_interval;
            match (st.status.as_str(), st.token) {
                ("approved", Some(t)) => break t,
                // The token is handed out once; if it is missing, give a lost poll a short grace.
                ("approved", None) => {
                    let since = *approved_since.get_or_insert_with(tokio::time::Instant::now);
                    if since.elapsed() >= self.opts.token_grace {
                        return Err(MemberError::TokenNotDelivered);
                    }
                }
                ("rejected", _) => return Err(MemberError::JoinRejected),
                _ => {}
            }
            tokio::time::sleep(self.opts.poll_interval).await;
        };

        let provisional = SavedRoom {
            room_id: RoomId(String::new()),
            room_name: self.invite.room_name.clone(),
            addr: self.invite.addr,
            port: self.invite.port,
            fingerprint: self.invite.fingerprint,
            member_id: self.member_id.clone(),
        };
        let mut client = RoomClient { inner: Arc::new(Inner { http: self.http.clone(), tls: self.tls.clone(), addr: self.addr, token: token.clone(), session: None, saved: provisional }) };
        // The token was handed out exactly once: a blink here must not throw it away.
        let deadline = tokio::time::Instant::now() + self.opts.room_retry_for;
        let mut retry_delay = self.opts.poll_interval;
        let room = loop {
            match client.room().await {
                Ok(r) => break r,
                Err(e) if e.is_transient() && tokio::time::Instant::now() < deadline => {
                    tokio::time::sleep(retry_delay).await;
                    retry_delay = (retry_delay * 2).min(self.opts.max_retry_delay.max(self.opts.poll_interval));
                }
                Err(e) => return Err(e),
            }
        };
        let saved = SavedRoom { room_id: room.id, room_name: room.name, ..client.inner.saved.clone() };
        client = RoomClient { inner: Arc::new(Inner { saved: saved.clone(), ..(*client.inner).clone() }) };

        let tokens: Arc<dyn TokenStore> = self.opts.tokens.clone().unwrap_or_else(|| Arc::new(KeychainTokenStore));
        tokens.set(&saved.room_id, &saved.member_id, &token)?;
        save_room(&agent_room_home(self.opts.home.as_deref()), &saved)?;
        Ok(client)
    }

    fn notify(&self, line: &str) {
        if let Some(n) = &self.opts.notice {
            n(line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_task_ids_are_refused() {
        assert!(check_task_id(&TaskId::new()).is_ok());
        for bad in ["../..", "a/b", ""] {
            assert!(matches!(check_task_id(&TaskId(bad.into())), Err(MemberError::Protocol(_))), "{bad}");
        }
    }

    #[test]
    fn disposition_name_prefers_utf8_and_strips_paths() {
        assert_eq!(disposition_file_name("attachment; filename=\"a.txt\"").as_deref(), Some("a.txt"));
        assert_eq!(disposition_file_name("attachment; filename=\"__.txt\"; filename*=UTF-8''%EB%AA%85.txt").as_deref(), Some("명.txt"));
        assert_eq!(safe_file_name("../../etc/passwd").as_deref(), Some("passwd"));
        assert_eq!(safe_file_name("..\\x.txt").as_deref(), Some("x.txt"));
        assert_eq!(safe_file_name(".."), None);
        assert_eq!(safe_file_name(""), None);
    }

    #[test]
    fn file_names_windows_would_misread_are_cleaned_or_refused() {
        assert_eq!(safe_file_name("C:powershell.exe").as_deref(), Some("C_powershell.exe"));
        assert_eq!(safe_file_name("a<b>.txt").as_deref(), Some("a_b_.txt"));
        assert_eq!(safe_file_name("x:Zone.Identifier").as_deref(), Some("x_Zone.Identifier"));
        assert_eq!(safe_file_name("report. . ").as_deref(), Some("report"));
        assert_eq!(safe_file_name("보고서 (최종).hwp").as_deref(), Some("보고서 (최종).hwp"));
        assert_eq!(safe_file_name("notes.txt").as_deref(), Some("notes.txt"));
        assert_eq!(safe_file_name("console.log").as_deref(), Some("console.log"));
        assert_eq!(safe_file_name("COM10.txt").as_deref(), Some("COM10.txt"));
        for bad in ["CON", "con", "nul.txt", "NUL .tar.gz", "Aux", "PRN.md", "COM1", "lpt9.log", "CONOUT$", "conin$.txt", ".", "...", "  "] {
            assert_eq!(safe_file_name(bad), None, "{bad}");
        }
    }

    #[tokio::test]
    async fn create_unique_refuses_anything_but_a_plain_name() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["..", "a/b.txt", "/etc/x", "", "."] {
            assert!(create_unique(dir.path(), bad).await.is_err(), "{bad}");
        }
        #[cfg(windows)]
        assert!(create_unique(dir.path(), "C:x.exe").await.is_err());
        let (p, _) = create_unique(dir.path(), "명세.txt").await.unwrap();
        assert_eq!(p.parent(), Some(dir.path()));
        let (p2, _) = create_unique(dir.path(), "명세.txt").await.unwrap();
        assert_eq!(p2.file_name().unwrap(), "명세 (1).txt");
    }
}
