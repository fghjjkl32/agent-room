//! Test helpers: a reqwest client that trusts exactly one certificate fingerprint.
#![allow(dead_code)]

use host::{start_host, HostConfig, HostHandle};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerifier};
use rustls::SignatureScheme;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct};
use sha2::{Digest, Sha256};
use std::sync::Arc;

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
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        let got: [u8; 32] = Sha256::digest(end_entity.as_ref()).into();
        if got == self.expected {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("fingerprint mismatch".into()))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

pub fn pinned_tls_config(fingerprint: [u8; 32]) -> ClientConfig {
    let provider = host::tls::ring_provider();
    ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinVerifier { expected: fingerprint, provider }))
        .with_no_client_auth()
}

pub fn pinned_client(fingerprint: [u8; 32]) -> reqwest::Client {
    reqwest::Client::builder().use_preconfigured_tls(pinned_tls_config(fingerprint)).build().unwrap()
}

pub type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Opens `GET /v1/events` over TLS (fingerprint-pinned) with the member's bearer token.
pub async fn ws_connect(h: &HostHandle, token: &str) -> Result<Ws, tokio_tungstenite::tungstenite::Error> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut req = format!("wss://{}/v1/events", h.addr).into_client_request().unwrap();
    req.headers_mut().insert("authorization", format!("Bearer {token}").parse().unwrap());
    let connector = tokio_tungstenite::Connector::Rustls(Arc::new(pinned_tls_config(h.fingerprint)));
    let (ws, _) = tokio_tungstenite::connect_async_tls_with_config(req, None, false, Some(connector)).await?;
    Ok(ws)
}

/// Joins with a fresh invite, approves, and returns (member id, bearer token).
pub async fn join_member(h: &HostHandle, c: &reqwest::Client, name: &str) -> (proto::MemberId, String) {
    let inv = h.create_invite();
    let body: serde_json::Value = c
        .post(url(h, "/v1/join"))
        .json(&serde_json::json!({"secret": inv.secret, "member_name": name}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = proto::MemberId(body["member_id"].as_str().unwrap().to_string());
    h.approve(&id).unwrap();
    let st: serde_json::Value = c
        .get(url(h, &format!("/v1/join/{id}?poll_token={}", body["poll_token"].as_str().unwrap())))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    (id, st["token"].as_str().unwrap().to_string())
}

pub async fn start(dir: &std::path::Path) -> HostHandle {
    start_host(HostConfig::new(dir.to_path_buf(), "127.0.0.1:0".parse().unwrap(), "테스트방".into()))
        .await
        .unwrap()
}

pub fn url(h: &HostHandle, path: &str) -> String {
    format!("https://{}{}", h.addr, path)
}

/// Starts a host on the given data dir with an injected clock.
pub async fn start_with_clock(dir: &std::path::Path, clock: Arc<dyn host::Clock>) -> HostHandle {
    let mut cfg = HostConfig::new(dir.to_path_buf(), "127.0.0.1:0".parse().unwrap(), "테스트방".into());
    cfg.clock = clock;
    start_host(cfg).await.unwrap()
}

pub fn cap(name: &str, workdir: &str, repo: Option<&str>) -> proto::CapabilityInfo {
    proto::CapabilityInfo {
        name: name.into(),
        kind: "code".into(),
        workdir: workdir.into(),
        repo: repo.map(Into::into),
        home: "/Users/me".into(),
    }
}

/// Registers one agent for the member and returns its id.
pub async fn register_agent(
    h: &HostHandle,
    c: &reqwest::Client,
    token: &str,
    name: &str,
    caps: Vec<proto::CapabilityInfo>,
) -> proto::AgentId {
    let regs = vec![proto::AgentRegistration { name: name.into(), runtime: "claude".into(), capabilities: caps }];
    let r = c.put(url(h, "/v1/agents")).bearer_auth(token).json(&regs).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let agents: Vec<proto::AgentInfo> = c.get(url(h, "/v1/agents")).bearer_auth(token).send().await.unwrap().json().await.unwrap();
    agents.into_iter().find(|a| a.name == name).unwrap().id
}

pub fn new_task(from: &proto::AgentId, target: proto::Target) -> proto::NewTask {
    proto::NewTask { from_agent: from.clone(), target, kind: "code".into(), body: "do it".into(), autonomy: None, attachments: vec![] }
}

pub async fn create_task(h: &HostHandle, c: &reqwest::Client, token: &str, t: &proto::NewTask) -> proto::TaskId {
    let r = c.post(url(h, "/v1/tasks")).bearer_auth(token).json(t).send().await.unwrap();
    assert_eq!(r.status(), 200, "{:?}", r.text().await);
    let v: serde_json::Value = r.json().await.unwrap();
    proto::TaskId(v["task_id"].as_str().unwrap().to_string())
}

pub async fn get_task(h: &HostHandle, c: &reqwest::Client, token: &str, id: &proto::TaskId) -> proto::TaskView {
    c.get(url(h, &format!("/v1/tasks/{id}"))).bearer_auth(token).send().await.unwrap().json().await.unwrap()
}

pub async fn claim(h: &HostHandle, c: &reqwest::Client, token: &str, id: &proto::TaskId, agent: &proto::AgentId) -> reqwest::Response {
    c.post(url(h, &format!("/v1/tasks/{id}/claim"))).bearer_auth(token).json(&proto::ClaimRequest { agent_id: agent.clone() }).send().await.unwrap()
}

/// Claims the task and returns the lease id (asserts 200).
pub async fn claim_lease(h: &HostHandle, c: &reqwest::Client, token: &str, id: &proto::TaskId, agent: &proto::AgentId) -> String {
    let r = claim(h, c, token, id, agent).await;
    assert_eq!(r.status(), 200);
    r.json::<proto::ClaimResponse>().await.unwrap().lease_id
}

pub async fn heartbeat(h: &HostHandle, c: &reqwest::Client, token: &str, id: &proto::TaskId, lease: &str) -> reqwest::Response {
    c.post(url(h, &format!("/v1/tasks/{id}/heartbeat"))).bearer_auth(token).json(&proto::HeartbeatRequest { lease_id: lease.into() }).send().await.unwrap()
}

pub async fn finish(h: &HostHandle, c: &reqwest::Client, token: &str, id: &proto::TaskId, state: proto::TaskState, body: &str, lease: &str) -> reqwest::Response {
    let f = proto::FinishRequest { state, body: body.into(), lease_id: lease.into() };
    c.post(url(h, &format!("/v1/tasks/{id}/finish"))).bearer_auth(token).json(&f).send().await.unwrap()
}

/// Starts a host whose config the caller may adjust first.
pub async fn start_configured(dir: &std::path::Path, f: impl FnOnce(&mut HostConfig)) -> HostHandle {
    let mut cfg = HostConfig::new(dir.to_path_buf(), "127.0.0.1:0".parse().unwrap(), "테스트방".into());
    f(&mut cfg);
    start_host(cfg).await.unwrap()
}

/// Joins with a fresh invite and leaves the member pending (not approved).
pub async fn join_pending(h: &HostHandle, c: &reqwest::Client, name: &str) -> proto::MemberId {
    let inv = h.create_invite();
    let body: serde_json::Value = c
        .post(url(h, "/v1/join"))
        .json(&serde_json::json!({"secret": inv.secret, "member_name": name}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    proto::MemberId(body["member_id"].as_str().unwrap().to_string())
}

/// An approved room member as tests drive it.
pub struct Member {
    pub id: proto::MemberId,
    pub token: String,
    pub name: String,
}

/// A host with an owner whose agent has a `code` capability `web` and a `lending` capability
/// `lend`, `n_participants` more approved members to invite, and one approved outsider.
pub struct WsFixture {
    pub host: HostHandle,
    pub c: reqwest::Client,
    pub owner: Member,
    pub agent_id: proto::AgentId,
    pub participants: Vec<Member>,
    pub outsider: Member,
    pub dir: tempfile::TempDir,
}

pub async fn ws_setup(n_participants: usize) -> WsFixture {
    ws_setup_with_clock(n_participants, None).await
}

/// [`ws_setup`] with an injected clock (`None` = the real one).
pub async fn ws_setup_with_clock(n_participants: usize, clock: Option<Arc<dyn host::Clock>>) -> WsFixture {
    let dir = tempfile::tempdir().unwrap();
    let host = match clock {
        Some(c) => start_with_clock(dir.path(), c).await,
        None => start(dir.path()).await,
    };
    let c = pinned_client(host.fingerprint);
    let member = |id: proto::MemberId, token: String, name: &str| Member { id, token, name: name.to_string() };
    let (id, token) = join_member(&host, &c, "주인").await;
    let owner = member(id, token, "주인");
    let mut lend = cap("lend", "/Users/me/lend", None);
    lend.kind = "lending".into();
    let agent_id = register_agent(&host, &c, &owner.token, "코더", vec![cap("web", "/Users/me/web", Some("github.com/o/web")), lend]).await;
    let mut participants = Vec::new();
    for n in 0..n_participants {
        let name = format!("참여자{n}");
        let (id, token) = join_member(&host, &c, &name).await;
        participants.push(member(id, token, &name));
    }
    let (id, token) = join_member(&host, &c, "구경꾼").await;
    let outsider = member(id, token, "구경꾼");
    WsFixture { host, c, owner, agent_id, participants, outsider, dir }
}
