import { describe, expect, it } from "vitest";
import { allowedRepos, quickPicks, repoRule, ruleAllows, suggestRules } from "./scopeHelp";
import type { RepoScan } from "./types";

const scan: RepoScan = {
  home: "/Users/me",
  roots: ["~/development", "~/work"],
  truncated: false,
  repos: [
    { path: "~/development/team-web", remote: "github.com/team/web" },
    { path: "~/development/team-api", remote: "github.com/team/api" },
    { path: "~/development/side-game", remote: "github.com/me/side-game" },
    { path: "~/work/mobile-app", remote: "github.com/client/mobile-app" },
    { path: "~/work/notes", remote: null },
  ],
};

describe("rule matching (proto::scope_allows)", () => {
  it("folders cover everything below them, by whole names", () => {
    const repo = scan.repos[0];
    expect(ruleAllows("~/development", repo, scan.home)).toBe(true);
    expect(ruleAllows("/Users/me/development", repo, scan.home)).toBe(true);
    expect(ruleAllows("~/develop", repo, scan.home)).toBe(false);
    expect(ruleAllows("~", repo, scan.home)).toBe(true);
    expect(ruleAllows("~/../me/development", repo, scan.home)).toBe(false);
  });

  it("Windows folders: drive paths with either slash, ~/ from the Windows home", () => {
    const home = "C:\\Users\\me";
    const repo = { path: "C:\\Users\\me\\dev\\team-web", remote: null };
    expect(ruleAllows("C:\\Users\\me\\dev", repo, home)).toBe(true);
    expect(ruleAllows("C:/Users/me/dev", repo, home)).toBe(true);
    expect(ruleAllows("~/dev", repo, home)).toBe(true);
    expect(ruleAllows("C:\\Users\\me\\de", repo, home)).toBe(false);
    expect(ruleAllows("D:\\dev", repo, home)).toBe(false);
    expect(ruleAllows("C:\\Users\\me\\..\\me\\dev", repo, home)).toBe(false);
  });

  it("repository patterns match the remote, * is one name, case does not matter", () => {
    expect(ruleAllows("github.com/team/*", scan.repos[1], scan.home)).toBe(true);
    expect(ruleAllows("github.com/Team/WEB", scan.repos[0], scan.home)).toBe(true);
    expect(ruleAllows("github.com/*", scan.repos[0], scan.home)).toBe(false);
    expect(ruleAllows("github.com/team/*", scan.repos[4], scan.home)).toBe(false);
  });

  it("counts what a list allows; empty allows all", () => {
    expect(allowedRepos([], scan)).toHaveLength(5);
    expect(allowedRepos(["", " "], scan)).toHaveLength(5);
    expect(allowedRepos(["github.com/team/*", "~/work/notes"], scan).map((r) => r.path)).toEqual(["~/development/team-web", "~/development/team-api", "~/work/notes"]);
  });
});

describe("quick picks", () => {
  it("offers each development folder and each owner with counts", () => {
    expect(quickPicks(scan)).toEqual([
      { rule: "~/development", label: "~/development 전체", count: 3 },
      { rule: "~/work", label: "~/work 전체", count: 2 },
      { rule: "github.com/team/*", label: "github.com/team 전체", count: 2 },
      { rule: "github.com/client/*", label: "github.com/client 전체", count: 1 },
      { rule: "github.com/me/*", label: "github.com/me 전체", count: 1 },
    ]);
    expect(repoRule(scan.repos[0])).toBe("github.com/team/web");
    expect(repoRule(scan.repos[4])).toBe("~/work/notes");
  });
});

describe("rules from a sentence", () => {
  it("matches Korean words through their usual English names", () => {
    const s = suggestRules("웹 프로젝트만", scan);
    expect(s.rules).toEqual(["github.com/team/web"]);
  });

  it("takes a whole owner when all its repositories match, and leaves out 빼고 clauses", () => {
    const s = suggestRules("team 저장소 전부, 게임은 빼고", scan);
    expect(s.rules).toEqual(["github.com/team/*"]);
    const t = suggestRules("development 아래 전부, 게임은 빼고", scan);
    expect(t.matched.map((r) => r.path)).toEqual(["~/development/team-web", "~/development/team-api"]);
    expect(t.rules).toEqual(["github.com/team/*"]);
  });

  it("앱 and 서버 find mobile and api", () => {
    expect(suggestRules("모바일 앱이랑 서버", scan).rules.sort()).toEqual(["github.com/client/mobile-app", "github.com/team/api"].sort());
  });

  it("says so when nothing matches, and never invents rules", () => {
    expect(suggestRules("블록체인", scan)).toMatchObject({ rules: [], matched: [] });
    expect(suggestRules("회사 프로젝트", scan).note).toContain("낱말");
  });

  it("owner rules fit nested groups, names match whole pieces, rules are unique", () => {
    const nested: RepoScan = {
      home: "/Users/me",
      roots: ["~/development"],
      truncated: false,
      repos: [
        { path: "~/development/alpha", remote: "gitlab.com/group/sub/alpha" },
        { path: "~/development/beta", remote: "gitlab.com/group/sub/beta" },
        { path: "~/development/build-tools", remote: "github.com/x/build-tools" },
        { path: "~/development/web", remote: "github.com/x/web" },
        { path: "~/development/web-copy", remote: "github.com/x/web" },
      ],
    };
    const pick = quickPicks(nested).find((p) => p.rule === "gitlab.com/group/sub/*");
    expect(pick?.count).toBe(2);
    expect(suggestRules("alpha, beta", nested).rules).toEqual(["gitlab.com/group/sub/*"]);
    expect(suggestRules("alpha, beta", nested).note).toContain("나중에 만드는 저장소도 포함됩니다");
    expect(suggestRules("ui", nested).matched).toEqual([]);
    expect(suggestRules("web", nested).rules).toEqual(["github.com/x/web"]);
  });
});
