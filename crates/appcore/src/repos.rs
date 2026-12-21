//! The rule helper of the 허용 저장소·폴더 and 방 작업 범위 editors: the git repositories in this
//! PC's usual development folders, so rules can be picked instead of typed. Reads only folder
//! names and each repository's `.git/config` (for the origin remote); never the personal folders
//! (Desktop, Documents, Downloads, Library, …) and never file contents.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Folder names under `~` that usually hold code.
pub const DEV_ROOTS: [&str; 11] = ["development", "dev", "Developer", "work", "workspace", "projects", "Projects", "src", "code", "repos", "git"];

/// How deep below a development folder repositories are looked for.
const MAX_DEPTH: usize = 4;
/// At most this many repositories are listed.
const MAX_REPOS: usize = 400;
/// At most this many folders are opened in one scan.
const MAX_DIRS: usize = 5000;

/// Folders never entered: build output and dependencies (large, never a repo of their own).
const SKIP: [&str; 8] = ["node_modules", "target", "vendor", "dist", "build", "Pods", "DerivedData", "venv"];

/// One repository found.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LocalRepo {
    /// `~/development/web` form.
    pub path: String,
    /// `github.com/team/web`, when the origin remote is set.
    pub remote: Option<String>,
}

/// What the scan found.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RepoScan {
    /// The absolute home folder (to compare `/Users/…` rules with `~/…` paths).
    pub home: String,
    /// Development folders that exist, as `~/development`.
    pub roots: Vec<String>,
    pub repos: Vec<LocalRepo>,
    /// The list was cut at the limit.
    pub truncated: bool,
}

fn tilde(p: &Path, home: &Path) -> String {
    match p.strip_prefix(home) {
        // `/` on every OS: these become scope rules (`~/dev/web`), which use `/`.
        Ok(rest) => format!("~/{}", rest.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")),
        Err(_) => p.display().to_string(),
    }
}

/// The origin remote of a repository, from `.git/config` (`None` for a worktree's `.git` file).
fn origin_remote(repo: &Path) -> Option<String> {
    let text = std::fs::read_to_string(repo.join(".git").join("config")).ok()?;
    let mut in_origin = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_origin = t.replace(' ', "") == "[remote\"origin\"]";
        } else if in_origin {
            if let Some(v) = t.strip_prefix("url").map(str::trim_start).and_then(|r| r.strip_prefix('=')) {
                return proto::normalize_remote(v.trim());
            }
        }
    }
    None
}

/// Scans the development folders under `home` for git repositories.
pub fn scan_repos(home: &Path) -> RepoScan {
    let mut roots = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let home_canon = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    for name in DEV_ROOTS {
        let p = home.join(name);
        // Same folder under two names (case-insensitive disks: Projects and projects).
        let Ok(canon) = p.canonicalize() else { continue };
        // A root that is (a link to) home or a folder above it would walk into Documents, Desktop….
        let personal = home_canon.starts_with(&canon) || proto::PERSONAL_FOLDERS.iter().any(|f| canon.starts_with(home_canon.join(f)) || canon.starts_with(home.join(f)));
        if canon.is_dir() && !personal && seen.insert(canon) {
            roots.push(p);
        }
    }
    let mut repos = Vec::new();
    let mut dirs = 0usize;
    let mut truncated = false;
    let mut stack: Vec<(PathBuf, usize)> = roots.iter().rev().map(|r| (r.clone(), 0)).collect();
    while let Some((dir, depth)) = stack.pop() {
        dirs += 1;
        if repos.len() >= MAX_REPOS || dirs > MAX_DIRS {
            truncated = true;
            break;
        }
        if dir.join(".git").exists() {
            repos.push(LocalRepo { path: tilde(&dir, home), remote: origin_remote(&dir) });
            continue;
        }
        if depth >= MAX_DEPTH {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut subs: Vec<PathBuf> = rd
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
            .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| !n.starts_with('.') && !SKIP.contains(&n)))
            .collect();
        subs.sort();
        stack.extend(subs.into_iter().rev().map(|p| (p, depth + 1)));
    }
    repos.sort_by(|a, b| a.path.cmp(&b.path));
    RepoScan { home: home.display().to_string(), roots: roots.iter().map(|r| tilde(r, home)).collect(), repos, truncated }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(dir: &Path, remote: Option<&str>) {
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        if let Some(r) = remote {
            std::fs::write(dir.join(".git/config"), format!("[core]\n\tbare = false\n[remote \"origin\"]\n\turl = {r}\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n")).unwrap();
        }
    }

    #[test]
    fn finds_repos_in_dev_folders_only() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        repo(&home.join("development/web"), Some("git@github.com:team/web.git"));
        repo(&home.join("development/clients/acme/api"), Some("https://github.com/acme/api"));
        repo(&home.join("development/notes"), None);
        // Inside a repo, in dependencies, hidden, too deep, or personal: not listed.
        repo(&home.join("development/web/packages/inner"), None);
        repo(&home.join("development/tool/node_modules/dep"), None);
        repo(&home.join("development/.cache/x"), None);
        repo(&home.join("development/a/b/c/d/e"), None);
        repo(&home.join("Documents/secret"), None);
        repo(&home.join("Desktop/x"), None);

        let s = scan_repos(&home);
        assert_eq!(s.roots, ["~/development"]);
        assert!(!s.truncated);
        let got: Vec<(&str, Option<&str>)> = s.repos.iter().map(|r| (r.path.as_str(), r.remote.as_deref())).collect();
        assert_eq!(got, [("~/development/clients/acme/api", Some("github.com/acme/api")), ("~/development/notes", None), ("~/development/web", Some("github.com/team/web"))]);
    }

    #[cfg(unix)]
    #[test]
    fn a_dev_root_linked_to_home_is_not_walked() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        repo(&home.join("Documents/secret"), None);
        std::os::unix::fs::symlink(&home, home.join("dev")).unwrap();
        std::os::unix::fs::symlink(home.parent().unwrap(), home.join("code")).unwrap();
        std::os::unix::fs::symlink(home.join("Documents"), home.join("work")).unwrap();
        let s = scan_repos(&home);
        assert!(s.roots.is_empty() && s.repos.is_empty(), "{s:?}");
    }

    #[test]
    fn nothing_to_scan_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let s = scan_repos(dir.path());
        assert!(s.roots.is_empty() && s.repos.is_empty());
    }
}
