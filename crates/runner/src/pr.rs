//! Pull requests (spec §12.1): after a code task committed something, push its branch and open a
//! PR on GitHub or Bitbucket Cloud. The AI only commits; this step is the runner's.

use crate::git::{self, GitHost};
use crate::worklog::redact;
use crate::worktree::{self, Worktree};
use anyhow::{anyhow, bail, Context, Result};
use proto::{ItemState, TaskView, WorkspaceItem, WorkspaceSnapshot};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

/// Exact failure text when no git account is configured for the host.
pub const MISSING_CREDS_MESSAGE: &str = "PR 을 만들 Git 계정이 설정되어 있지 않습니다.";

/// Keychain service holding the git host credentials.
pub const KEYCHAIN_SERVICE: &str = "agent-room-git";

const TITLE_MAX_CHARS: usize = 72;
const API_TIMEOUT: Duration = Duration::from_secs(30);
const ERROR_BODY_MAX: usize = 500;

/// Account for the PR API (never a git password: pushes use the user's own git setup).
#[derive(Clone, PartialEq, Eq)]
pub enum HostCreds {
    /// A personal access token, sent as `Authorization: Bearer <token>`.
    GitHub { token: String },
    /// A Bitbucket username with an app password, sent as HTTP Basic auth.
    Bitbucket { username: String, app_password: String },
}

impl std::fmt::Debug for HostCreds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HostCreds::GitHub { .. } => f.write_str("HostCreds::GitHub { .. }"),
            HostCreds::Bitbucket { username, .. } => write!(f, "HostCreds::Bitbucket {{ username: {username:?}, .. }}"),
        }
    }
}

impl HostCreds {
    /// Keychain value for account `github`: the token itself.
    pub fn parse_github(secret: &str) -> Option<HostCreds> {
        let token = secret.trim();
        (!token.is_empty()).then(|| HostCreds::GitHub { token: token.to_string() })
    }

    /// Keychain value for account `bitbucket`: `username:app_password` (split at the first `:`).
    pub fn parse_bitbucket(secret: &str) -> Option<HostCreds> {
        let (user, pw) = secret.trim().split_once(':')?;
        (!user.is_empty() && !pw.is_empty()).then(|| HostCreds::Bitbucket { username: user.to_string(), app_password: pw.to_string() })
    }
}

/// Which host's credentials to look up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKind {
    GitHub,
    Bitbucket,
}

impl HostKind {
    pub fn of(host: &GitHost) -> HostKind {
        match host {
            GitHost::GitHub { .. } => HostKind::GitHub,
            GitHost::Bitbucket { .. } => HostKind::Bitbucket,
        }
    }

    /// Keychain account name.
    pub fn account(self) -> &'static str {
        match self {
            HostKind::GitHub => "github",
            HostKind::Bitbucket => "bitbucket",
        }
    }
}

/// Where git host credentials come from. `Ok(None)` = none configured.
pub trait CredsSource: Send + Sync {
    fn get(&self, kind: HostKind) -> Result<Option<HostCreds>>;
}

/// OS keychain: service `agent-room-git`, account `github` (value: the token) or `bitbucket`
/// (value: `username:app_password`).
#[derive(Debug, Default, Clone, Copy)]
pub struct KeychainCreds;

impl CredsSource for KeychainCreds {
    fn get(&self, kind: HostKind) -> Result<Option<HostCreds>> {
        let entry = keyring::Entry::new(KEYCHAIN_SERVICE, kind.account()).map_err(|e| anyhow!("키체인을 열지 못했습니다: {e}"))?;
        let secret = match entry.get_password() {
            Ok(s) => s,
            Err(keyring::Error::NoEntry) => return Ok(None),
            Err(e) => bail!("키체인에서 Git 계정을 읽지 못했습니다: {e}"),
        };
        Ok(match kind {
            HostKind::GitHub => HostCreds::parse_github(&secret),
            HostKind::Bitbucket => HostCreds::parse_bitbucket(&secret),
        })
    }
}

/// Fixed credentials; for tests and tools.
#[derive(Debug, Default, Clone)]
pub struct StaticCreds {
    pub github: Option<HostCreds>,
    pub bitbucket: Option<HostCreds>,
}

impl CredsSource for StaticCreds {
    fn get(&self, kind: HostKind) -> Result<Option<HostCreds>> {
        Ok(match kind {
            HostKind::GitHub => self.github.clone(),
            HostKind::Bitbucket => self.bitbucket.clone(),
        })
    }
}

/// API base URLs (no trailing slash); tests point these at a local mock server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiBases {
    pub github: String,
    pub bitbucket: String,
}

impl Default for ApiBases {
    fn default() -> Self {
        ApiBases { github: "https://api.github.com".into(), bitbucket: "https://api.bitbucket.org".into() }
    }
}

fn http_client() -> Result<reqwest::Client> {
    // reqwest is built without a bundled TLS provider: use ring and the OS trust store.
    #[allow(deprecated)] // classical TLS is enough for the PR APIs
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = {
        use rustls_platform_verifier::BuilderVerifierExt;
        rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .context("TLS 설정을 만들지 못했습니다")?
            .with_platform_verifier()
            .context("시스템 인증서 검증기를 만들지 못했습니다")?
            .with_no_client_auth()
    };
    reqwest::Client::builder().use_preconfigured_tls(tls).timeout(API_TIMEOUT).user_agent("agent-room").build().context("HTTP 클라이언트를 만들지 못했습니다")
}

/// Opens a pull request from `branch` into `base` and returns its URL.
/// GitHub: `POST {api}/repos/{owner}/{repo}/pulls` (Bearer). Bitbucket:
/// `POST {api}/2.0/repositories/{workspace}/{repo}/pullrequests` (Basic).
pub async fn open_pr(api: &ApiBases, host: &GitHost, creds: &HostCreds, branch: &str, base: &str, title: &str, body: &str) -> Result<String> {
    let http = http_client()?;
    let (request, url_of): (reqwest::RequestBuilder, fn(&serde_json::Value) -> Option<&str>) = match (host, creds) {
        (GitHost::GitHub { owner, repo }, HostCreds::GitHub { token }) => {
            let url = format!("{}/repos/{owner}/{repo}/pulls", api.github.trim_end_matches('/'));
            let req = http
                .post(url)
                .bearer_auth(token)
                .header("Accept", "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28")
                .json(&serde_json::json!({"title": title, "head": branch, "base": base, "body": body}));
            (req, |v| v["html_url"].as_str())
        }
        (GitHost::Bitbucket { workspace, repo }, HostCreds::Bitbucket { username, app_password }) => {
            let url = format!("{}/2.0/repositories/{workspace}/{repo}/pullrequests", api.bitbucket.trim_end_matches('/'));
            let req = http.post(url).basic_auth(username, Some(app_password)).json(&serde_json::json!({
                "title": title,
                "description": body,
                "source": {"branch": {"name": branch}},
                "destination": {"branch": {"name": base}},
            }));
            (req, |v| v["links"]["html"]["href"].as_str())
        }
        _ => bail!("저장소 호스트와 Git 계정 종류가 맞지 않습니다"),
    };
    let resp = request.send().await.map_err(|e| anyhow!("PR 요청을 보내지 못했습니다: {}", redact(&e.to_string())))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let shown: String = text.chars().take(ERROR_BODY_MAX).collect();
        bail!("PR 을 만들지 못했습니다 (HTTP {}): {}", status.as_u16(), redact(&shown));
    }
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|_| anyhow!("PR 응답을 읽지 못했습니다 (HTTP {})", status.as_u16()))?;
    url_of(&json).map(str::to_string).ok_or_else(|| anyhow!("PR 응답에 주소가 없습니다 (HTTP {})", status.as_u16()))
}

/// First non-empty line of the task body, cut to [`TITLE_MAX_CHARS`] characters.
pub fn pr_title(task: &TaskView) -> String {
    let line = task.body.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if line.is_empty() {
        return format!("Agent Room 요청 {}", task.id);
    }
    if line.chars().count() <= TITLE_MAX_CHARS {
        return line.to_string();
    }
    let cut: String = line.chars().take(TITLE_MAX_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

/// Name shown for a requester who is no longer in the workspace.
pub const DEPARTED_NAME: &str = "나간 참여자";

/// The PR title of a shared workspace: its title, cut like [`pr_title`].
pub fn workspace_pr_title(snap: &WorkspaceSnapshot) -> String {
    let line = snap.title.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if line.is_empty() {
        return format!("Agent Room 공동 작업 {}", snap.id);
    }
    redact(&cut_title(line))
}

fn cut_title(line: &str) -> String {
    if line.chars().count() <= TITLE_MAX_CHARS {
        return line.to_string();
    }
    let cut: String = line.chars().take(TITLE_MAX_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

/// The PR body of a shared workspace (redacted): participants, each finished item with its
/// requester (or [`DEPARTED_NAME`]), request first line and short commit, and the review-needed
/// block when `ai_setup` (files that configure AI tools, from `ai_setup_changes`) is not empty.
pub fn workspace_pr_body(snap: &WorkspaceSnapshot, items: &[WorkspaceItem], ai_setup: &[String]) -> String {
    let mut names: Vec<&str> = vec![snap.owner.name.as_str()];
    names.extend(snap.members.iter().filter(|m| m.member_id != snap.owner.member_id).map(|m| m.name.as_str()));
    let mut body = format!("Agent Room 공동 작업 공간 \"{}\" 의 결과입니다.\n\n참여자: {}\n", snap.title.trim(), names.join(", "));
    let done: Vec<&WorkspaceItem> = items.iter().filter(|i| i.state == ItemState::Done).collect();
    body.push_str("\n## 끝난 요청\n");
    if done.is_empty() {
        body.push_str("(없음)\n");
    }
    for item in done {
        let who = if item.requested_by == snap.owner.member_id {
            snap.owner.name.as_str()
        } else {
            snap.members.iter().find(|m| m.member_id == item.requested_by).map(|m| m.name.as_str()).unwrap_or(DEPARTED_NAME)
        };
        let line = item.body.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
        let commit = item.commit.as_deref().map(|c| format!(" (`{}`)", c.chars().take(7).collect::<String>())).unwrap_or_default();
        body.push_str(&format!("- {who}: {line}{commit}\n"));
    }
    if !ai_setup.is_empty() {
        body.push_str(&format!(
            "\n**검토 필요:** 이 PR 은 AI 도구 설정 파일을 바꿉니다. 합치면 저장소를 여는 사람의 PC 에서 격리 없이 실행될 수 있으니 내용을 꼭 확인해 주세요.\n{}\n",
            ai_setup.iter().map(|p| format!("- `{p}`")).collect::<Vec<_>>().join("\n")
        ));
    }
    redact(&body)
}

/// Reads `(url, source branch)` pairs from a PR list response.
type PrListParser = fn(&serde_json::Value) -> Vec<(String, Option<String>)>;

/// The URL of an open PR whose source branch is `branch`, if there is one (a finish that ran
/// twice must not open a second PR). GitHub: `GET {api}/repos/{owner}/{repo}/pulls?head=owner:branch&state=open`.
/// Bitbucket: `GET {api}/2.0/repositories/{ws}/{repo}/pullrequests?state=OPEN&q=source.branch.name="branch"`.
pub async fn find_open_pr(api: &ApiBases, host: &GitHost, creds: &HostCreds, branch: &str) -> Result<Option<String>> {
    let http = http_client()?;
    let (request, urls_of): (reqwest::RequestBuilder, PrListParser) = match (host, creds) {
        (GitHost::GitHub { owner, repo }, HostCreds::GitHub { token }) => {
            let url = format!("{}/repos/{owner}/{repo}/pulls", api.github.trim_end_matches('/'));
            let req = http
                .get(url)
                .query(&[("head", format!("{owner}:{branch}")), ("state", "open".to_string())])
                .bearer_auth(token)
                .header("Accept", "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28");
            (req, |v| {
                v.as_array()
                    .map(|a| a.iter().filter_map(|p| Some((p["html_url"].as_str()?.to_string(), p["head"]["ref"].as_str().map(str::to_string)))).collect())
                    .unwrap_or_default()
            })
        }
        (GitHost::Bitbucket { workspace, repo }, HostCreds::Bitbucket { username, app_password }) => {
            let url = format!("{}/2.0/repositories/{workspace}/{repo}/pullrequests", api.bitbucket.trim_end_matches('/'));
            let q = format!("source.branch.name=\"{}\"", branch.replace('\\', "\\\\").replace('"', "\\\""));
            let req = http.get(url).query(&[("state", "OPEN".to_string()), ("q", q)]).basic_auth(username, Some(app_password));
            (req, |v| {
                v["values"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|p| Some((p["links"]["html"]["href"].as_str()?.to_string(), p["source"]["branch"]["name"].as_str().map(str::to_string)))).collect())
                    .unwrap_or_default()
            })
        }
        _ => bail!("저장소 호스트와 Git 계정 종류가 맞지 않습니다"),
    };
    let resp = request.send().await.map_err(|e| anyhow!("PR 목록 요청을 보내지 못했습니다: {}", redact(&e.to_string())))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let shown: String = text.chars().take(ERROR_BODY_MAX).collect();
        bail!("PR 목록을 읽지 못했습니다 (HTTP {}): {}", status.as_u16(), redact(&shown));
    }
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|_| anyhow!("PR 목록 응답을 읽지 못했습니다 (HTTP {})", status.as_u16()))?;
    // Trust the server's filter, but never report a PR of another branch if it says its branch.
    Ok(urls_of(&json).into_iter().find(|(_, b)| b.as_deref().is_none_or(|b| b == branch)).map(|(u, _)| u))
}

/// The post-run step for code tasks: no new commits → done without a PR (worktree removed);
/// else check credentials, push, open the PR, remove the worktree (R11). On any failure the
/// worktree and branch stay for inspection and the task fails with the reason.
pub struct PrPostRun {
    creds: Arc<dyn CredsSource>,
    api: ApiBases,
    requester: String,
}

impl PrPostRun {
    /// `requester` is how the requesting agent is named in the PR body.
    pub fn new(creds: Arc<dyn CredsSource>, api: ApiBases, requester: String) -> PrPostRun {
        PrPostRun { creds, api, requester }
    }

    async fn run(&self, task: &TaskView, wt: &Worktree, result: &str) -> Result<String> {
        worktree::verify(wt)?;
        let summary = worktree::change_summary(wt).context("변경 내용을 확인하지 못했습니다")?;
        if summary.is_none() {
            // Edits the AI did not commit are not on the branch; never delete them (R27).
            // `agent-room-out/` is excluded in the repo, so it does not count as dirty.
            let dirty = wt.git(&["status", "--porcelain"]).context("작업 복사본 상태를 확인하지 못했습니다")?;
            if !dirty.trim().is_empty() {
                return Ok(format!("{}\n\n커밋되지 않은 변경이 있어 작업 복사본을 남겨 두었습니다: {}", result.trim(), wt.path.display()));
            }
            let _ = worktree::remove(wt);
            return Ok(result.to_string());
        }
        // Secret-looking files never leave this PC: no push, the worktree stays for the owner.
        let blocked = worktree::pushed_secrets(wt).context("올릴 파일을 검사하지 못했습니다")?;
        if !blocked.is_empty() {
            bail!(
                "비밀 값이 들어 있을 수 있는 새 파일이 커밋에 있어 push 와 PR 을 하지 않았습니다. 작업 복사본은 남겨 두었습니다: {}\n{}",
                wt.path.display(),
                crate::exec::held_list(&blocked)
            );
        }
        // Everything that can say "no PR possible" comes before the push, so nothing is pushed in vain.
        let remote = git::origin_url(wt).await?;
        let host = git::detect_host(&remote).ok_or_else(|| anyhow!("origin 이 GitHub 또는 Bitbucket 저장소가 아니어서 PR 을 만들 수 없습니다 ({}).", redact(&strip_userinfo(&remote))))?;
        let creds = self.creds.get(HostKind::of(&host))?.ok_or_else(|| anyhow!(MISSING_CREDS_MESSAGE))?;
        let base = git::default_branch(wt).await;
        git::push_branch(wt, &wt.branch).await.map_err(|e| anyhow!("브랜치 {} 를 푸시하지 못했습니다: {}", wt.branch, redact(&format!("{e:#}"))))?;
        let mut pr_body = format!("{}\n\n---\nAgent Room 에서 {} 에이전트가 요청한 작업입니다 (작업 {}).", result.trim(), self.requester, task.id);
        let setup = worktree::ai_setup_changes(wt).unwrap_or_default();
        if !setup.is_empty() {
            pr_body.push_str(&format!(
                "\n\n**검토 필요:** 이 PR 은 AI 도구 설정 파일을 바꿉니다. 합치면 저장소를 여는 사람의 PC 에서 격리 없이 실행될 수 있으니 내용을 꼭 확인해 주세요.\n{}",
                setup.iter().map(|p| format!("- `{p}`")).collect::<Vec<_>>().join("\n")
            ));
        }
        let url = open_pr(&self.api, &host, &creds, &wt.branch, &base, &pr_title(task), &pr_body).await?;
        let _ = worktree::remove(wt);
        Ok(format!("{}\n\nPR: {url}", result.trim()))
    }
}

/// Drops `user:password@` from an https remote before it is shown.
fn strip_userinfo(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else { return url.to_string() };
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = authority.rsplit('@').next().unwrap_or(authority);
    format!("{scheme}://{host}/{path}")
}

impl crate::exec::PostRun for PrPostRun {
    fn after_run<'a>(&'a self, task: &'a TaskView, worktree: &'a Worktree, result: &'a str) -> Pin<Box<dyn Future<Output = Result<String>> + Send + 'a>> {
        Box::pin(self.run(task, worktree, result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proto::{AgentId, MemberId, RoomId, TaskId, WorkspaceId, WorkspaceMember, WorkspacePhase, WorkspaceRole, WorkspaceState};

    fn member(id: &str, name: &str, role: WorkspaceRole) -> WorkspaceMember {
        WorkspaceMember { member_id: MemberId(id.into()), name: name.into(), role, online: true }
    }

    fn item(id: &str, by: &str, body: &str, state: ItemState, commit: Option<&str>) -> WorkspaceItem {
        WorkspaceItem { id: TaskId(id.into()), requested_by: MemberId(by.into()), body: body.into(), state, created_at: 1, started_at: None, ended_at: None, result: None, commit: commit.map(String::from) }
    }

    fn snap() -> WorkspaceSnapshot {
        let owner = member("m1", "건우", WorkspaceRole::Owner);
        WorkspaceSnapshot {
            id: WorkspaceId("w1".into()),
            room_id: RoomId("r".into()),
            seq: 1,
            title: "로그인 화면 만들기".into(),
            state: WorkspaceState::Finishing,
            phase: WorkspacePhase::Finishing,
            owner: owner.clone(),
            agent_id: AgentId("a".into()),
            agent_name: "에이전트".into(),
            capability: "code".into(),
            repo: None,
            folder_name: "web".into(),
            branch: "agent-room/ws-w1".into(),
            base_commit: None,
            members: vec![owner, member("m2", "지영", WorkspaceRole::Participant)],
            current: None,
            paused: false,
            queue: vec![],
            history: vec![],
            worklog: vec![],
            worklog_item: None,
            worklog_truncated: false,
            conversation: vec![],
            conversation_truncated: false,
            changes: None,
            pr_url: None,
            end_note: None,
            created_at: 0,
            ended_at: None,
        }
    }

    #[test]
    fn workspace_pr_body_lists_items() {
        let s = snap();
        let items = vec![
            item("t1", "m1", "버튼 추가\n자세한 설명", ItemState::Done, Some("0123456789abcdef")),
            item("t2", "m2", "색 바꾸기", ItemState::Done, Some("fedcba9876543210")),
            item("t3", "gone", "나간 사람의 요청 ghp_0123456789abcdefghijABCDEFGHIJ012345", ItemState::Done, None),
            item("t4", "m1", "취소된 요청", ItemState::Cancelled, None),
        ];
        let body = workspace_pr_body(&s, &items, &[]);
        assert!(body.contains("참여자: 건우, 지영"), "{body}");
        assert!(body.contains("- 건우: 버튼 추가 (`0123456`)"), "{body}");
        assert!(body.contains("- 지영: 색 바꾸기 (`fedcba9`)"), "{body}");
        assert!(body.contains("- 나간 참여자: 나간 사람의 요청"), "{body}");
        assert!(!body.contains("ghp_0123"), "{body}");
        assert!(!body.contains("취소된 요청") && !body.contains("검토 필요"), "{body}");
        let with = workspace_pr_body(&s, &items, &[".claude/settings.json".to_string()]);
        assert!(with.contains("**검토 필요:**") && with.contains("- `.claude/settings.json`"), "{with}");
        assert_eq!(workspace_pr_title(&s), "로그인 화면 만들기");
    }
}
