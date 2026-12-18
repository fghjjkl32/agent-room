//! Machine-readable AI output → worklog entries and the final answer (spec §12.4), and secret
//! redaction before anything leaves this PC.
//!
//! Formats (checked against the CLIs' current output, Dec 2026):
//! - Claude Code `-p --output-format stream-json --verbose`: one JSON object per line;
//!   `{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{...}}]}}`
//!   for tool calls and a closing `{"type":"result","result":"...","usage":{...}}`.
//! - Codex `exec --json`: JSONL `ThreadEvent`s; `item.completed` with `item.type` of
//!   `command_execution` / `file_change` / `agent_message`, and `turn.completed` with `usage`.
//! - Any other runtime: no worklog from stdout; the final answer is the last non-empty line.

use proto::{WorklogEntry, WorklogKind};
use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn entry(kind: WorklogKind, text: impl Into<String>) -> WorklogEntry {
    WorklogEntry { at: now_ms(), kind, text: text.into() }
}

fn n(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(Value::as_u64).unwrap_or(0)
}

fn claude_tool(name: &str, input: &Value) -> Option<WorklogEntry> {
    let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    match name {
        "Read" => Some(entry(WorklogKind::Read, s("file_path"))),
        "Grep" | "Glob" => {
            let where_ = s("path");
            let pat = s("pattern");
            Some(entry(WorklogKind::Read, if where_.is_empty() { format!("{name} {pat}") } else { format!("{name} {pat} ({where_})") }))
        }
        "Edit" | "MultiEdit" | "Write" => Some(entry(WorklogKind::Edit, s("file_path"))),
        "NotebookEdit" => Some(entry(WorklogKind::Edit, s("notebook_path"))),
        "Bash" => Some(entry(WorklogKind::Command, s("command"))),
        _ => None,
    }
}

/// All entries one stdout line yields (a Claude message may hold several tool calls).
pub fn parse_line(runtime: &str, line: &str) -> Vec<WorklogEntry> {
    let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { return vec![] };
    let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
    match runtime {
        "claude" => match ty {
            "assistant" => v["message"]["content"]
                .as_array()
                .map(|blocks| {
                    blocks
                        .iter()
                        .filter(|b| b["type"] == "tool_use")
                        .filter_map(|b| claude_tool(b["name"].as_str().unwrap_or(""), &b["input"]))
                        .collect()
                })
                .unwrap_or_default(),
            "result" => {
                let u = &v["usage"];
                let mut text = format!(
                    "토큰 입력 {} · 캐시 읽기 {} · 캐시 쓰기 {} · 출력 {}",
                    n(u, "input_tokens"),
                    n(u, "cache_read_input_tokens"),
                    n(u, "cache_creation_input_tokens"),
                    n(u, "output_tokens")
                );
                if let Some(cost) = v["total_cost_usd"].as_f64() {
                    text.push_str(&format!(", 비용 ${cost:.4}"));
                }
                if let Some(ms) = v["duration_ms"].as_u64() {
                    text.push_str(&format!(", {:.1}초", ms as f64 / 1000.0));
                }
                vec![entry(WorklogKind::Usage, text)]
            }
            _ => vec![],
        },
        "codex" => match ty {
            "item.completed" => {
                let item = &v["item"];
                match item["type"].as_str().unwrap_or("") {
                    "command_execution" => vec![entry(WorklogKind::Command, item["command"].as_str().unwrap_or(""))],
                    "file_change" => item["changes"]
                        .as_array()
                        .map(|cs| cs.iter().map(|c| entry(WorklogKind::Edit, c["path"].as_str().unwrap_or(""))).collect())
                        .unwrap_or_default(),
                    _ => vec![],
                }
            }
            "turn.completed" => {
                let u = &v["usage"];
                vec![entry(
                    WorklogKind::Usage,
                    format!("토큰 입력 {} · 캐시 읽기 {} · 출력 {}", n(u, "input_tokens"), n(u, "cached_input_tokens"), n(u, "output_tokens")),
                )]
            }
            _ => vec![],
        },
        _ => vec![],
    }
}

/// The first worklog entry one stdout line yields: tool use → `read`/`edit`/`command`, final
/// usage → `usage`. `None` for lines that carry nothing to log (or are not JSON).
pub fn parse_events(runtime: &str, line: &str) -> Option<WorklogEntry> {
    parse_line(runtime, line).into_iter().next()
}

/// The AI's final answer from its whole stdout: Claude's `result` event, Codex's last
/// `agent_message`, or (other runtimes) the last non-empty line.
pub fn final_message<S: AsRef<str>>(runtime: &str, lines: &[S]) -> Option<String> {
    let json = |l: &S| serde_json::from_str::<Value>(l.as_ref().trim()).ok();
    match runtime {
        "claude" => lines.iter().rev().filter_map(json).find(|v| v["type"] == "result").and_then(|v| v["result"].as_str().map(str::to_string)),
        "codex" => lines
            .iter()
            .rev()
            .filter_map(json)
            .find(|v| v["type"] == "item.completed" && v["item"]["type"] == "agent_message")
            .and_then(|v| v["item"]["text"].as_str().map(str::to_string)),
        _ => lines.iter().rev().map(|l| l.as_ref().trim()).find(|l| !l.is_empty()).map(str::to_string),
    }
}

/// Claude's `result` event says whether the run failed even when the exit code is 0.
pub fn reported_error(runtime: &str, lines: &[String]) -> bool {
    runtime == "claude"
        && lines
            .iter()
            .rev()
            .filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok())
            .find(|v| v["type"] == "result")
            .is_some_and(|v| v["is_error"].as_bool() == Some(true))
}

pub const MASK: &str = "[가림]";

/// `(pattern, replacement, label)`. A label means a match in a file's contents is a secret
/// (see `secrets`); patterns without one are masked in text but too broad to block a push on
/// (any PEM block, e.g. a certificate; a user name alone in an http URL).
fn secret_patterns() -> &'static [(Regex, &'static str, Option<&'static str>)] {
    static P: OnceLock<Vec<(Regex, &'static str, Option<&'static str>)>> = OnceLock::new();
    P.get_or_init(|| {
        [
            (r"(?s)-----BEGIN [A-Z0-9 ]+-----.*?-----END [A-Z0-9 ]+-----", MASK, None),
            (r"\bsk-[A-Za-z0-9_\-]{16,}", MASK, Some("API 키(sk-…)")),
            (r"\b(?:gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,})", MASK, Some("GitHub 토큰")),
            (r"\bxox[abposr]-[A-Za-z0-9\-]{10,}", MASK, Some("Slack 토큰")),
            (r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b", MASK, Some("AWS 키")),
            (r"(?i)\bBearer\s+[A-Za-z0-9._~+/=\-]{8,}", "Bearer [가림]", Some("Bearer 토큰")),
            // User info in URLs: any for http(s) (a token alone works as the user name), and
            // `user:password` for other schemes.
            (r#"(?i)\b(https?://)[^\s/@'"]+@"#, "${1}[가림]@", None),
            (r#"(?i)\b([a-z][a-z0-9+.\-]*://)[^\s/@:'"]+:[^\s/@'"]+@"#, "${1}[가림]@", Some("주소 속 비밀번호")),
        ]
        .into_iter()
        .map(|(re, with, label)| (Regex::new(re).expect("valid secret pattern"), with, label))
        .collect()
    })
}

/// Labels of the secret shapes found in `text` (only the specific ones, see [`secret_patterns`]).
pub(crate) fn secret_kinds(text: &str) -> Vec<&'static str> {
    secret_patterns().iter().filter_map(|(re, _, label)| label.filter(|_| re.is_match(text))).collect()
}

/// Masks strings shaped like secrets (`sk-…`, `ghp_…`, `xox…-…`, `AKIA…`, PEM blocks,
/// `Bearer …`, user info in URLs such as `https://user:token@`) as `[가림]`.
pub fn redact(text: &str) -> String {
    let mut out = text.to_string();
    for (re, with, _) in secret_patterns() {
        if re.is_match(&out) {
            out = re.replace_all(&out, *with).into_owned();
        }
    }
    out
}

/// Shortens paths in a shared-workspace item's worklog before it leaves this PC: everyone in
/// the workspace sees it, and the owner's home path carries the user name (spec §3.3 rule 9).
/// Paths in the worktree become worktree-relative (the worktree itself `.`); other paths under
/// the user's home (or the Agent Room home) become `~/…/<last name>`.
#[derive(Debug, Clone, Default)]
pub struct PathScrub {
    worktree: Vec<String>,
    homes: Vec<String>,
}

fn path_forms(p: &std::path::Path) -> Vec<String> {
    let mut out = vec![p.display().to_string()];
    if let Ok(c) = p.canonicalize() {
        let c = c.display().to_string();
        if let Some(rest) = c.strip_prefix("/private") {
            out.push(rest.to_string());
        }
        out.push(c);
    }
    out.retain(|s| s.len() > 1);
    out.sort_by_key(|s| std::cmp::Reverse(s.len()));
    out.dedup();
    out
}

fn path_end(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | '`' | ')' | ']' | '>' | ',' | ';' | '|' | '&')
}

impl PathScrub {
    pub fn new(worktree: &std::path::Path, homes: &[&std::path::Path]) -> PathScrub {
        let mut h: Vec<String> = homes.iter().flat_map(|p| path_forms(p)).collect();
        h.sort_by_key(|s| std::cmp::Reverse(s.len()));
        h.dedup();
        PathScrub { worktree: path_forms(worktree), homes: h }
    }

    pub fn apply(&self, text: &str) -> String {
        let mut t = text.to_string();
        for p in &self.worktree {
            t = t.replace(&format!("{p}/"), "").replace(p.as_str(), ".");
        }
        for h in &self.homes {
            let prefix = format!("{h}/");
            let mut out = String::with_capacity(t.len());
            let mut rest = t.as_str();
            while let Some(i) = rest.find(&prefix) {
                out.push_str(&rest[..i]);
                let tail = &rest[i + prefix.len()..];
                let end = tail.find(path_end).unwrap_or(tail.len());
                let seg = tail[..end].trim_end_matches('/');
                match seg.rsplit_once('/') {
                    Some((_, last)) => out.push_str(&format!("~/…/{last}")),
                    None => out.push_str(&format!("~/{seg}")),
                }
                rest = &tail[end..];
            }
            out.push_str(rest);
            t = out.replace(h.as_str(), "~");
        }
        t
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn path_scrub_shortens_worktree_and_home_paths() {
        let p = super::PathScrub { worktree: vec!["/Users/me/.agent-room/workspaces/w1/wt".into()], homes: vec!["/Users/me".into()] };
        assert_eq!(p.apply("/Users/me/.agent-room/workspaces/w1/wt/src/a.ts"), "src/a.ts");
        assert_eq!(p.apply("cd /Users/me/.agent-room/workspaces/w1/wt && ls"), "cd . && ls");
        assert_eq!(p.apply("cat \"/Users/me/Documents/secret/plan.txt\" /Users/me/x"), "cat \"~/…/plan.txt\" ~/x");
        assert_eq!(p.apply("echo /Users/me"), "echo ~");
        assert_eq!(p.apply("/etc/hosts"), "/etc/hosts");
    }

    use super::*;

    #[test]
    fn url_user_info_is_masked() {
        let push_err = "fatal: unable to access 'https://alice:ghx-sekret-123@github.com/exampleco/web.git/': Could not resolve host";
        let red = redact(push_err);
        assert!(!red.contains("sekret") && !red.contains("alice"), "{red}");
        assert!(red.contains("https://[가림]@github.com/exampleco/web.git/"), "{red}");
        assert_eq!(redact("http://tokenonly123@host/x"), "http://[가림]@host/x");
        assert_eq!(redact("ftp://u:p@host/x"), "ftp://[가림]@host/x");
        // No user info, or ssh with only a user name: unchanged.
        for s in ["https://github.com/exampleco/web/pull/42", "ssh://git@github.com/a/b.git", "mail me: a@b.com", "https://x.com/a@b"] {
            assert_eq!(redact(s), s);
        }
    }
}
