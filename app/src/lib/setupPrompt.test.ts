import { describe, expect, it } from "vitest";
import { agentRows, cliNote, connectHeadline, connectPrompt, isConnected, shQuote, terminalCommand } from "./setupPrompt";
import type { AgentSetup, SetupStatus } from "./types";

const APP_CLI = "/Users/me/Applications/Agent Room.app/Contents/MacOS/agent-room";

function status(over: Partial<SetupStatus> = {}, agents: Partial<Record<AgentSetup["id"], Partial<AgentSetup>>> = {}): SetupStatus {
  const a = (id: AgentSetup["id"], label: string, runner: AgentSetup["runner"]): AgentSetup => ({ id, label, path: `/bin/${id}`, mcp: "missing", runner, ...agents[id] });
  return {
    agents: [a("claude", "Claude Code", "needs_login"), a("codex", "Codex", "ready"), a("gemini", "Gemini CLI", "not_supported")],
    tokenSaved: false,
    mcpUrl: "http://127.0.0.1:7421/mcp",
    cliPath: APP_CLI,
    bundledCli: APP_CLI,
    cliLinked: false,
    linkPath: "/Users/me/.local/bin/agent-room",
    ...over,
  };
}

describe("connect prompt", () => {
  const p = connectPrompt({ cliPath: APP_CLI, mcpUrl: "http://127.0.0.1:7421/mcp" });

  it("fills in this PC's values and quotes the path with spaces", () => {
    expect(p).toContain(`- Agent Room 명령줄 도구: '${APP_CLI}'`);
    expect(p).toContain("- 로컬 MCP 주소: http://127.0.0.1:7421/mcp");
    expect(p).toContain(`   '${APP_CLI}' setup --agent <도구>`);
    expect(p).toContain(`'${APP_CLI}' status --agent <도구>`);
  });

  it("works for each of the three tools", () => {
    for (const [name, id] of [["Claude Code", "claude"], ["Codex", "codex"], ["Gemini CLI", "gemini"]]) expect(p).toContain(`${name} 이면 ${id}`);
  });

  it("never carries a token and tells the AI not to show one", () => {
    expect(p).not.toMatch(/Bearer [A-Za-z0-9]/);
    expect(p).not.toMatch(/sk-ant-[A-Za-z0-9]/);
    expect(p).toContain("토큰 값(sk-ant- 로 시작하는 값, Bearer 뒤의 값)을 출력하거나 대화에 적지 않습니다.");
  });

  it("is plain Korean without emoji", () => {
    expect(/\p{Extended_Pictographic}/u.test(p)).toBe(false);
    expect(p.split("\n").length).toBeLessThan(25);
  });

  it("terminal line quotes only when needed", () => {
    expect(terminalCommand("/Users/me/.local/bin/agent-room")).toBe("/Users/me/.local/bin/agent-room setup");
    expect(terminalCommand(APP_CLI)).toBe(`'${APP_CLI}' setup`);
    expect(shQuote("it's")).toBe(`'it'\\''s'`);
  });
});

describe("status", () => {
  it("is connected once any tool has the MCP registered", () => {
    expect(isConnected(status())).toBe(false);
    expect(connectHeadline(status())).toBe("아직 연결되지 않았습니다");
    const s = status({}, { codex: { mcp: "registered" }, gemini: { mcp: "registered" } });
    expect(isConnected(s)).toBe(true);
    expect(connectHeadline(s)).toBe("연결 확인됨: Codex, Gemini CLI");
    expect(isConnected(status({}, { claude: { mcp: "outdated" } }))).toBe(false);
  });

  it("rows say what each tool can do, installed ones first", () => {
    const rows = agentRows(status({}, { claude: { path: null }, codex: { mcp: "registered" } }));
    expect(rows.map((r) => r.id)).toEqual(["codex", "gemini", "claude"]);
    expect(rows[0]).toMatchObject({ connected: true, detail: "연결됨. 동료의 일도 받을 수 있습니다." });
    expect(rows[1].detail).toContain("Claude Code 나 Codex 가 필요합니다");
    expect(rows[2]).toMatchObject({ installed: false, detail: "설치되어 있지 않습니다." });
    expect(agentRows(status())[0].detail).toContain("Claude 실행 토큰이 필요합니다");
  });

  it("offers linking the app's CLI only when it is not linked", () => {
    expect(cliNote(status()).canLink).toBe(true);
    expect(cliNote(status({ cliLinked: true })).canLink).toBe(false);
    expect(cliNote(status({ bundledCli: null, cliPath: "/x/agent-room" })).text).toBe("명령줄 도구: /x/agent-room");
    expect(cliNote(status({ bundledCli: null, cliPath: null })).text).toContain("찾지 못했습니다");
  });
});
