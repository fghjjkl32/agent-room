// The rule helper for 허용 저장소·폴더 and 방 작업 범위: quick picks from this PC's development
// folders and repositories, a count of the repositories a rule list allows, and rule suggestions
// from a sentence. Deterministic and local: the sentence is matched against the scanned
// repository names, nothing is sent to an AI. Mirrors `proto::scope_allows` (crates/proto).
import type { LocalRepo, RepoScan } from "./types";

/** A Windows absolute path: `C:\x` or `C:/x`. */
const DRIVE = /^[A-Za-z]:[\\/]/;

/** `~/x`, `/abs/x` or (Windows) `C:\abs\x` as absolute path segments (`home` expands `~`). */
function segments(path: string, home: string): string[] | null {
  const abs = path === "~" ? home : path.startsWith("~/") ? `${home}/${path.slice(2)}` : path;
  const win = DRIVE.test(abs);
  if (!abs.startsWith("/") && !win) return null;
  const parts = abs.split(win ? /[\\/]/ : "/").filter((p) => p.length > 0 && p !== ".");
  return parts.includes("..") ? null : parts;
}

function isFolderRule(r: string): boolean {
  return r.startsWith("/") || r === "~" || r.startsWith("~/") || DRIVE.test(r);
}

function repoMatches(pattern: string, remote: string): boolean {
  const p = pattern.split("/");
  const r = remote.split("/");
  return p.length === r.length && p.every((a, i) => a === "*" || a.toLowerCase() === r[i].toLowerCase());
}

/** Whether `rule` lets an agent work in `repo` (folder prefix, or remote pattern). */
export function ruleAllows(rule: string, repo: LocalRepo, home: string): boolean {
  const r = rule.trim();
  if (isFolderRule(r)) {
    const f = segments(r, home);
    const w = segments(repo.path, home);
    return !!f && !!w && w.length >= f.length && f.every((s, i) => s === w[i]);
  }
  return !!repo.remote && repoMatches(r, repo.remote);
}

/** Repositories the list allows; an empty list allows every one. */
export function allowedRepos(rules: string[], scan: RepoScan): LocalRepo[] {
  const live = rules.map((r) => r.trim()).filter((r) => r.length > 0);
  if (live.length === 0) return scan.repos;
  return scan.repos.filter((repo) => live.some((rule) => ruleAllows(rule, repo, scan.home)));
}

/** The rule that allows exactly one repository: its remote when it has one, else its folder. */
export function repoRule(repo: LocalRepo): string {
  return repo.remote ?? repo.path;
}

export type QuickPick = { rule: string; label: string; count: number };

/**
 * The owner of a remote (`github.com/team`, or `gitlab.com/group/sub` for nested groups): every
 * segment but the repository name. `owner/*` matches exactly one more segment.
 */
function ownerOf(remote: string | null | undefined): string | null {
  const parts = remote?.split("/");
  return parts && parts.length >= 3 ? parts.slice(0, -1).join("/") : null;
}

/** One chip per development folder and per remote owner (`github.com/team/*`), with counts. */
export function quickPicks(scan: RepoScan): QuickPick[] {
  const picks: QuickPick[] = scan.roots.map((root) => ({ rule: root, label: `${root} 전체`, count: allowedRepos([root], scan).length }));
  const owners = new Set<string>();
  for (const r of scan.repos) {
    const owner = ownerOf(r.remote);
    if (owner) owners.add(`${owner}/*`);
  }
  const counted = [...owners].map((rule) => ({ rule, label: `${rule.slice(0, -2)} 전체`, count: allowedRepos([rule], scan).length }));
  counted.sort((a, b) => b.count - a.count || a.rule.localeCompare(b.rule));
  return [...picks, ...counted];
}

/** Korean words people use for kinds of projects, and what they look like in repository names. */
const SYNONYMS: Record<string, string[]> = {
  웹: ["web", "front", "site", "www"],
  프론트: ["front", "web", "ui"],
  프론트엔드: ["frontend", "front", "web"],
  백엔드: ["backend", "back", "server", "api"],
  서버: ["server", "api", "backend"],
  앱: ["app", "mobile", "ios", "android"],
  모바일: ["mobile", "ios", "android", "app"],
  문서: ["doc", "docs", "wiki"],
  디자인: ["design", "figma"],
  게임: ["game"],
  인프라: ["infra", "terraform", "deploy", "ops"],
  데이터: ["data", "etl", "analytics"],
};

/** Words that only connect the sentence and match nothing. */
const FILLER = new Set(["회사", "개인", "프로젝트", "저장소", "폴더", "전부", "전체", "모두", "것", "거", "만", "and", "the", "only", "all", "repo", "repos", "project", "projects"]);
/** Particles and endings left on Korean words. */
const ENDINGS = ["이랑", "랑", "들만", "만", "들", "은", "는", "이", "가", "을", "를", "의", "와", "과", "도", "에서", "에", "로", "으로"];
/** A clause with one of these words names what to leave out ("개인 프로젝트는 빼고"). */
const EXCLUDE = /(빼고|빼 줘|빼줘|제외|말고|except|without|not )/i;

function words(text: string): string[] {
  return text
    .toLowerCase()
    .split(/[^0-9a-z가-힣_-]+/)
    .map((w) => {
      for (const e of ENDINGS) if (/[가-힣]$/.test(w) && w.length > e.length && w.endsWith(e)) return w.slice(0, -e.length);
      return w;
    })
    .filter((w) => (w.length >= 2 || w in SYNONYMS) && !FILLER.has(w));
}

function needles(word: string): string[] {
  return [word, ...(SYNONYMS[word] ?? [])];
}

/** Folder and remote name pieces, split on `-`, `_` and `.` too (`team-web` → team, web). */
function nameParts(repo: LocalRepo): string[] {
  const own = repo.path.split(/[\\/]/).filter((p) => p && p !== "~" && !/^[A-Za-z]:$/.test(p));
  const remote = repo.remote ? repo.remote.split("/").slice(1) : [];
  return [...own, ...remote].flatMap((p) => [p, ...p.split(/[-_.]+/)]).map((p) => p.toLowerCase()).filter((p) => p.length > 0);
}

/** A word names a repository when a name piece starts with it (`front` in `frontend`), not
 *  when it only appears inside one (`ui` in `build`). */
function mentions(repo: LocalRepo, ws: string[]): boolean {
  const parts = nameParts(repo);
  return ws.some((w) => needles(w).some((n) => parts.some((p) => p.startsWith(n))));
}

export type Suggestion = { rules: string[]; matched: LocalRepo[]; note: string };

/**
 * Rules for a sentence such as "회사 웹 프로젝트들만, 개인 프로젝트는 빼고": the repositories
 * whose folder or remote names contain its words (or their usual English names), minus those
 * named in a clause with 빼고 / 제외 / 말고. A whole remote owner becomes `host/owner/*` when every one of its
 * repositories here matched. Always a suggestion: the person reviews and adds the rules.
 */
export function suggestRules(sentence: string, scan: RepoScan): Suggestion {
  const clauses = sentence.split(/[,.;\n]|그리고|하고/);
  const include = clauses.filter((c) => !EXCLUDE.test(c)).join(" ");
  const exclude = clauses.filter((c) => EXCLUDE.test(c)).join(" ").replace(EXCLUDE, " ");
  const inWords = words(include);
  const outWords = words(exclude);
  const everything = /(전부|전체|모두|all)/i.test(include) && inWords.length === 0;
  let matched = everything ? [...scan.repos] : scan.repos.filter((r) => mentions(r, inWords));
  if (outWords.length > 0) matched = matched.filter((r) => !mentions(r, outWords));
  if (matched.length === 0) {
    return { rules: [], matched, note: inWords.length === 0 && !everything ? "저장소 이름에 들어 있는 낱말(예: web, api, 앱)을 적어 주세요." : "이 PC의 저장소 중 맞는 것을 찾지 못했습니다. 아래 목록에서 직접 골라 주세요." };
  }
  // Whole owners when all their repositories here matched.
  const rules: string[] = [];
  const byOwner = new Map<string, LocalRepo[]>();
  for (const r of scan.repos) {
    const owner = ownerOf(r.remote);
    if (owner) byOwner.set(owner, [...(byOwner.get(owner) ?? []), r]);
  }
  const covered = new Set<LocalRepo>();
  let wholeOwner = false;
  for (const [owner, repos] of byOwner) {
    if (repos.length > 1 && repos.every((r) => matched.includes(r))) {
      rules.push(`${owner}/*`);
      repos.forEach((r) => covered.add(r));
      wholeOwner = true;
    }
  }
  for (const r of matched) if (!covered.has(r)) rules.push(repoRule(r));
  const note = `저장소 ${matched.length}개가 맞습니다. 확인한 뒤 추가해 주세요.` + (wholeOwner ? " `/*`로 끝나는 규칙은 그 계정의 다른 저장소도 허용합니다. 나중에 만드는 저장소도 포함됩니다." : "");
  // Two clones of one remote give the same rule once.
  return { rules: [...new Set(rules)], matched, note };
}
