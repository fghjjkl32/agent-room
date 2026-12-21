// AI 연결하기 (first tour step and 내 에이전트 설정): one prompt the person pastes into whichever AI
// tool they already use (Claude Code, Codex or Gemini CLI), the one-line terminal alternative,
// and the read-only status rows. Pure so it can be unit-tested. No token is ever part of this:
// `agent-room setup` reads the local MCP token from its file and saves logins itself.
import { os as currentOs, type Os } from "./platform";
import type { AgentSetup, SetupStatus } from "./types";

/** Single-quotes `s` for `sh` when it needs quoting (spaces in `Agent Room.app`). */
export function shQuote(s: string): string {
  return /^[A-Za-z0-9_./~@%+=:,-]+$/.test(s) ? s : `'${s.replace(/'/g, `'\\''`)}'`;
}

/** A PowerShell single-quoted string: nothing inside expands, every quote mark PowerShell reads as
 *  `'` (also the typographic ‘ ’ ‚ ‛) is written twice. */
export function psQuote(s: string): string {
  return `'${s.replace(/['\u2018\u2019\u201A\u201B]/g, "$&$&")}'`;
}

/** The one line to paste into a terminal: every installed tool is registered, logins run in place. */
export function terminalCommand(cliPath: string, os: Os = currentOs()): string {
  return os === "windows" ? `& ${psQuote(cliPath)} setup` : `${shQuote(cliPath)} setup`;
}

/** Where to paste {@link terminalCommand}. */
export function terminalHint(os: Os = currentOs()): string {
  return os === "windows"
    ? "PowerShell에 붙여 넣고 Enter를 누릅니다. PowerShell은 시작 메뉴에서 찾을 수 있습니다. 이 명령이 설치된 AI 도구를 모두 연결합니다."
    : "터미널에 붙여 넣고 Enter를 누릅니다. 터미널은 응용 프로그램 → 유틸리티 폴더에 있습니다. 이 명령이 설치된 AI 도구를 모두 연결하고, 필요한 로그인 창을 차례로 엽니다.";
}

/** The request for any of the three AI tools, with this PC's real values filled in. */
export function connectPrompt(s: { cliPath: string; mcpUrl: string }, os: Os = currentOs()): string {
  if (os === "windows") return windowsPrompt(s);
  const cli = shQuote(s.cliPath);
  return [
    "Agent Room 연결을 도와주세요. 아래 순서대로 하고, 끝나면 결과를 한국어로 짧게 알려 주세요.",
    "",
    "이 PC의 값",
    `- Agent Room 명령줄 도구: ${cli}`,
    `- 로컬 MCP 주소: ${s.mcpUrl}`,
    "",
    "1. 지금 당신이 어떤 AI 도구인지 확인합니다. Claude Code이면 claude, Codex이면 codex, Gemini CLI이면 gemini입니다.",
    "2. 다음 명령을 실행합니다. <도구> 자리에 1번의 이름을 넣습니다. 샌드박스나 권한 때문에 막히면 저에게 허락을 받아 다시 실행합니다.",
    `   ${cli} setup --agent <도구>`,
    "   이 명령이 MCP 서버 agent-room을 모든 폴더용으로 등록하고, 동료의 일을 받는 데 필요한 로그인이 없으면 새 터미널 창을 엽니다. 인증 값은 명령이 파일에서 직접 읽으므로 따로 넣지 않습니다.",
    '3. 출력에 "새 터미널 창을 열었습니다"가 있으면 저에게 "새 터미널 창과 브라우저에서 로그인을 마쳐 주세요"라고 안내하고, 제가 끝났다고 할 때까지 기다립니다.',
    `4. ${cli} status --agent <도구>를 실행해 "MCP 등록: 등록됨"이 나오는지 확인합니다. 아니면 출력 내용을 저에게 보여 줍니다.`,
    "5. 지금 쓰는 AI 도구를 다시 시작해야 agent-room 도구가 보인다고 알려 줍니다.",
    "",
    "지켜 주세요",
    "- 토큰 값(sk-ant- 로 시작하는 값, Bearer 뒤의 값)을 출력하거나 대화에 적지 않습니다.",
    "- ~/.agent-room 폴더와 AI 도구 설정 파일은 직접 열거나 고치지 않습니다. 위 명령만 실행합니다.",
  ].join("\n");
}

/** Windows: PowerShell (Codex, Gemini CLI) or Git Bash (Claude Code), no login window, send-only PC. */
function windowsPrompt(s: { cliPath: string; mcpUrl: string }): string {
  const ps = `& ${psQuote(s.cliPath)}`;
  const sh = shQuote(s.cliPath.replace(/\\/g, "/"));
  return [
    "Agent Room 연결을 도와주세요. 아래 순서대로 진행하고, 끝나면 결과를 한국어로 짧게 알려 주세요.",
    "",
    "이 PC 의 값 (Windows)",
    `- Agent Room 명령줄 도구: ${s.cliPath}`,
    `- 로컬 MCP 주소: ${s.mcpUrl}`,
    "",
    "1. 지금 당신이 어떤 AI 도구인지 확인합니다. Claude Code 이면 claude, Codex 이면 codex, Gemini CLI 이면 gemini 입니다.",
    "2. 다음 명령을 실행합니다. <도구> 자리에 1번의 이름을 넣습니다. 샌드박스나 권한 때문에 막히면 저에게 허락을 받아 다시 실행합니다.",
    `   PowerShell: ${ps} setup --agent <도구>`,
    `   bash(Git Bash): ${sh} setup --agent <도구>`,
    "   명령을 실행하는 셸이 PowerShell 이면 첫 줄을, bash 이면 둘째 줄을 씁니다. Codex 와 Gemini CLI 는 보통 PowerShell 이고, Claude Code 는 Git Bash 입니다.",
    "   이 명령이 MCP 서버 agent-room 을 모든 폴더용으로 등록합니다. 인증 값은 명령이 파일에서 직접 읽으므로 따로 넣지 않습니다. Windows 에서는 로그인 창을 열지 않습니다.",
    `3. 같은 셸에서 setup 대신 status --agent <도구> 를 실행해(PowerShell: ${ps} status --agent <도구>) "MCP 등록: 등록됨" 이 나오는지 확인합니다. 아니면 출력 내용을 저에게 보여 줍니다.`,
    "4. 지금 쓰는 AI 도구를 다시 시작해야 agent-room 도구가 보인다고 알려 줍니다. 이 Windows PC 는 방에 요청을 보내고 결과를 받을 수 있지만, 동료의 요청은 실행하지 않는다는 것도 알려 줍니다.",
    "",
    "지켜 주세요",
    "- 토큰 값(sk-ant- 로 시작하는 값, Bearer 뒤의 값)을 출력하거나 대화에 적지 않습니다.",
    "- %USERPROFILE%\\.agent-room 폴더와 AI 도구 설정 파일은 직접 열거나 고치지 않습니다. 위 명령만 실행합니다.",
  ].join("\n");
}

/** Tools with the MCP registered: these can send requests to the room. */
export function connectedAgents(s: SetupStatus): AgentSetup[] {
  return s.agents.filter((a) => a.mcp === "registered");
}

/** At least one AI tool can reach this PC's Agent Room. */
export function isConnected(s: SetupStatus): boolean {
  return connectedAgents(s).length > 0;
}

/** The status line of the 연결하기 card. */
export function connectHeadline(s: SetupStatus): string {
  const c = connectedAgents(s);
  return c.length === 0 ? "아직 연결되지 않았습니다" : `연결 확인됨: ${c.map((a) => a.label).join(", ")}`;
}

export type AgentRow = {
  id: string;
  label: string;
  installed: boolean;
  /** 연결됨 (MCP registered). */
  connected: boolean;
  /** One short sentence: MCP state, then whether it can take work. */
  detail: string;
};

/** Read-only rows, one per tool, installed ones first. */
export function agentRows(s: SetupStatus): AgentRow[] {
  const rows = s.agents.map((a): AgentRow => {
    if (!a.path) return { id: a.id, label: a.label, installed: false, connected: false, detail: "설치되어 있지 않습니다." };
    const mcp = { registered: "연결됨.", outdated: "주소나 토큰이 바뀌어 다시 연결해야 합니다.", missing: "아직 연결되지 않았습니다." }[a.mcp];
    const work =
      a.runner === "os_unsupported"
        ? "이 Windows PC는 방에 요청을 보낼 수 있고, 동료의 요청은 실행하지 않습니다."
        : a.runner === "not_supported"
        ? "방에 요청을 보낼 수 있습니다. 동료의 일을 받으려면 Claude Code나 Codex가 필요합니다."
        : a.runner === "ready"
          ? "동료의 일도 받을 수 있습니다."
          : a.id === "claude"
            ? "동료의 일을 받으려면 Claude 실행 토큰이 필요합니다. 연결 프롬프트를 AI에게 붙여 넣으면 로그인 창이 열립니다."
            : "동료의 일을 받으려면 로그인이 필요합니다. 연결 프롬프트를 AI에게 붙여 넣으면 로그인 창이 열립니다.";
    return { id: a.id, label: a.label, installed: true, connected: a.mcp === "registered", detail: `${mcp} ${work}` };
  });
  return [...rows.filter((r) => r.installed), ...rows.filter((r) => !r.installed)];
}

/** The CLI line under the rows: linked, inside the app (link offered), or missing. */
export function cliNote(s: SetupStatus, os: Os = currentOs()): { text: string; canLink: boolean } {
  if (os === "windows") {
    if (s.cliLinked) return { text: `명령줄 도구: ${s.linkPath}. 이 폴더가 PATH에 추가되어 있습니다.`, canLink: false };
    if (s.bundledCli) return { text: `명령줄 도구: ${s.bundledCli}. PATH에 추가하면 PowerShell에서 agent-room 명령을 쓸 수 있습니다.`, canLink: true };
  }
  if (s.cliLinked) return { text: `명령줄 도구: ${s.linkPath}에 연결되어 있습니다.`, canLink: false };
  if (s.bundledCli) return { text: `명령줄 도구: 앱 안에 있습니다. ${s.linkPath}에 연결하면 터미널에서 agent-room 명령을 쓸 수 있습니다.`, canLink: true };
  if (s.cliPath) return { text: `명령줄 도구: ${s.cliPath}`, canLink: false };
  return { text: "명령줄 도구를 찾지 못했습니다. README의 설치 방법으로 앱을 다시 설치해 주세요.", canLink: false };
}

/** The button that links the CLI (macOS: `~/.local/bin`, Windows: the user PATH), idle and busy. */
export function linkLabel(busy: boolean, os: Os = currentOs()): string {
  if (os === "windows") return busy ? "PATH 에 추가하는 중…" : "PATH 에 추가";
  return busy ? "연결하는 중…" : "터미널에 연결";
}
