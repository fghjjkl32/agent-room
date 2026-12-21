// A stand-in for the shell, used by tests, `vite dev` in a browser and the screenshot build
// (`--mode mock`). Fixture: two joined rooms (one hosted with a join request), one room found
// on the network, four threads (queued, claimed, done with changes and usage, paused waiting for
// a person) and one Claude agent with two capabilities.
import type {
  ActivityRow,
  AgentSettings,
  AgentSetup,
  AppError,
  DiscoveredRoomDto,
  EventName,
  EventPayloads,
  MessageDto,
  NetHint,
  RoomDetail,
  RepoScan,
  RoomSummary,
  SetupStatus,
  TaskRow,
  ThreadDetail,
  UnreachableRoom,
  WorkspaceChoices,
  WorkspaceSummary,
  WorkspaceView,
  WorkspaceViewer,
} from "./types";
import type { Os } from "./platform";
import { WS_PATCH_ARTIFACT, WS_PATCH_TEXT, WS_ROOM, derivePhase, pickFromQuery, workspaceFixture } from "./mockWorkspace";

/** Copied from `crates/member/src/net.rs` (test `network_notice_copy_is_exact`). */
export const NETWORK_NOTICES: Record<NetHint, string> = {
  create: "같은 사무실 네트워크(같은 사내 Wi-Fi 또는 유선망)에 있는 사람만 참여할 수 있습니다. 게스트 Wi-Fi 나 VPN 에 연결된 사람은 참여할 수 없습니다.",
  join: "방장과 같은 사무실 네트워크에 연결되어 있어야 참여할 수 있습니다.",
  connect_failed:
    "방장 PC 에 연결하지 못했습니다. 방장과 같은 사무실 네트워크에 있는지, 게스트 Wi-Fi 나 VPN 에 연결되어 있지 않은지 확인해 주세요. 방장 PC 가 켜져 있는지도 확인해 주세요.",
};

/** A 480x300 drawing of a login screen, for the result tab preview. */
const PREVIEW_PNG = "iVBORw0KGgoAAAANSUhEUgAAAeAAAAEsBAMAAADp0H1pAAAAGFBMVEX////3+Pry9Pjh5OrW2uLIzNQrYskoKDBVyr2PAAAC+0lEQVR42u3cMWobQRQG4FlbUSqDcoXUARtUG1LkAGnSq3LtLmdwl9qV+jQ+QAqDa0FCcg8ZVFmWcaoYpTAozjzpreb7i7VAw7Afb2ZndzW4FBERERGRKumePg0n5bIB8MGat5y1BJ48HdoAD9eObVS4lRysj+gWxnSzFQYG3jPw9K8/Krx/4OXasY0KT9sY0eXwz4eHnydNPC2JiIiISFS6cWPgwdwbD2BgYGBgYGBgYGBgYGBgYGBgYGBgYOCwDOp11Y3iTnOeENwdzeLA43m6Id0dfQ8ciLM36cCh3lJmo2TgLtZbyo9k4KPoq+vDyLK0S3D4iK42plU46RSuNolVGBgYGBgYGBgYGBgYuMS+l37K6/MNG17sR4U39pbPhnQvwechTVUYGBg4CPwlpKkK5wHfbVy3iz25tby7cNECBgYGBgYGBgYGBgYGBgYGLv1+xVM+VOpndd0P8GBW+x/nJh/Sp7U6enjfC/Cg3u74X70An9brKqDEliVgYGBgYGBgYGBgYGBgYGDgDXJTr6vD6z6AVyfVunrXjyF9k7jAIS/iV+PGfnko31ylgYGBgYGBge3xsMej2ONhj4c9HpYlYGBgYGBgYGBgYGBgYGBgezyKPR7FHg97POzxcJUGBgYGBgYGBgYGBgYGBgYGLpGveM4q9bOc9qPCw3QdBYMnCXuKBA9TdhUIniTty7IEDAwM3Oit5TO5fH69nexjhZcv+qrH4OkLvzOHgZOCJ9t9LNo9eLjdB98Ey9KZOQwMDAwMvHXwNGlfYeBlyq4ih/Q0cYFDwMvEBY65tbx0lQYGBgYGBgYGBgYufi7993zauOX91T5U+FVI08Tgj0FtzWHgHYGvgtqmBd+HNM28LH01h4GBgYGBtwpexJ/p4a0K7xD8eBJ+psfm8E7Bi55M4Wrg8DF9nG1ZWsSKx7fZwI+h4vG8Vk/d22on1Y3iwPOMz8OP81LcWgIDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDA/9/fgP/xGYNxhlbfwAAAABJRU5ErkJggg==";

const T0 = Date.UTC(2026, 11, 18, 1, 0, 0);
const min = (n: number) => T0 + n * 60_000;

function fail(message: string, code: AppError["code"] = "error"): never {
  throw { code, message } satisfies AppError;
}

interface State {
  rooms: RoomSummary[];
  details: Record<string, RoomDetail>;
  threads: Record<string, ThreadDetail[]>;
  settings: AgentSettings;
  tokenSaved: boolean;
  /** 연결하기: which tools have the MCP registered, and whether the CLI is linked. */
  connected: AgentSetup["id"][];
  cliLinked: boolean;
  autostart: boolean;
  serveLines: string[];
  found: DiscoveredRoomDto[];
  /** The OS the mock answers for (`?os=windows`, `VITE_MOCK_OS`): Windows paths and no runner. */
  os: Os;
  /** Rooms the activity log reports as not answering (scenario `unreachable`). */
  unreachable: UnreachableRoom[];
  /** Shared workspaces of room `WS_ROOM`, and who is looking (`?ws=`, `?viewer=`). */
  workspaces: WorkspaceView[];
  viewer: WorkspaceViewer;
  seq: number;
}

function task(id: string, state: TaskRow["state"], body: string, at: number, needsHuman = false): TaskRow {
  return { id, from: "web-claude", target: "design-claude", kind: "code", bodyFirstLine: body, state, createdAt: at, needsHuman };
}

function msg(id: string, fromName: string, kind: MessageDto["kind"], label: string, body: string, at: number, extra: Partial<MessageDto> = {}): MessageDto {
  return { id, fromName, kind, label, body, needsHuman: false, answeredBy: null, at, ...extra };
}

function thread(t: TaskRow, rest: Partial<ThreadDetail> = {}): ThreadDetail {
  const request = msg(`${t.id}-m1`, t.from, "request", "요청", t.bodyFirstLine, t.createdAt);
  return { task: t, autonomy: "A", result: null, messages: [request], steps: [], changes: null, usage: null, elapsedMs: null, paused: false, waitingHumanQuestionId: null, artifacts: [], ...rest };
}

/** A long work log for a thread still in progress (thread screen: grouping, filters). */
function claimedSteps(): ThreadDetail["steps"] {
  const at = (sec: number) => min(5) + sec * 1000;
  const reads = ["src/search/List.tsx", "src/search/useSearch.ts", "src/search/api.ts", "src/components/Spinner.tsx", "src/search/List.test.tsx", "package.json"];
  return [
    { at: at(20), kind: "note", text: "검색 목록 구조를 먼저 살펴봅니다." },
    ...reads.map((text, i) => ({ at: at(25 + i * 6), kind: "read" as const, text })),
    { at: at(70), kind: "command", text: "rg -n \"pageSize\" src/search" },
    { at: at(84), kind: "edit", text: "src/search/useSearch.ts" },
    { at: at(96), kind: "edit", text: "src/search/List.tsx" },
    { at: at(110), kind: "command", text: "npm test -- src/search" },
    { at: at(140), kind: "read", text: "src/search/List.test.tsx" },
    { at: at(152), kind: "edit", text: "src/search/List.test.tsx" },
    { at: at(170), kind: "command", text: "npm test -- src/search" },
  ];
}

function doneSteps(): ThreadDetail["steps"] {
  const at = (sec: number) => min(10) + sec * 1000;
  return [
    { at: at(15), kind: "read", text: "src/login/Button.tsx" },
    { at: at(18), kind: "read", text: "src/styles/tokens.css" },
    { at: at(22), kind: "read", text: "docs/design/buttons.md" },
    { at: at(75), kind: "edit", text: "src/login/Button.tsx" },
    { at: at(88), kind: "edit", text: "src/styles/tokens.css" },
    { at: at(102), kind: "edit", text: "src/login/Button.test.tsx" },
    { at: at(130), kind: "command", text: "npm test -- src/login" },
    { at: at(160), kind: "note", text: "테스트 1개 실패: 비활성 버튼 색 기대값이 예전 회색입니다. 기대값을 새 규칙으로 고칩니다." },
    { at: at(170), kind: "edit", text: "src/login/Button.test.tsx" },
    { at: at(185), kind: "command", text: "npm test -- src/login" },
    { at: at(200), kind: "command", text: "git commit -m \"로그인 버튼을 브랜드 색으로\"" },
    { at: at(225), kind: "command", text: "gh pr create --fill" },
  ];
}

function fixture(): State {
  const picked = pickFromQuery(typeof location === "undefined" ? "" : location.search);
  const web: RoomSummary = { roomId: "r-web", name: "웹팀", isHost: true, connected: "online", memberCount: 3, pendingCount: 1 };
  const design: RoomSummary = { roomId: "r-design", name: "디자인팀", isHost: false, connected: "online", memberCount: 2, pendingCount: 0 };
  const agents = [
    { id: "a-web", name: "web-claude", memberName: "방장", runtime: "claude", status: "online" as const, capabilities: [{ name: "웹 프론트 수정", kind: "code" as const, repo: "github.com/team/web" }] },
    { id: "a-design", name: "design-claude", memberName: "김디자인", runtime: "claude", status: "busy" as const, capabilities: [{ name: "아이콘 다듬기", kind: "lending" as const, repo: null }] },
  ];
  const done = task("t-done", "done", "로그인 화면 버튼 색 바꾸기", min(10));
  const paused = task("t-paused", "paused", "결제 모듈 리팩터링", min(20), true);
  const question = msg("t-paused-m2", "design-claude", "question", "질문", "기존 결제 API 를 유지할까요, 새 API 로 바꿀까요?", min(22));
  const aiAnswer = msg("t-paused-m3", "web-claude", "answer", "답변 (AI 자동 답변)", "확실하지 않습니다.", min(23), { needsHuman: true, answeredBy: "ai" });
  return {
    rooms: [web, design],
    details: {
      "r-web": {
        summary: web,
        roomMax: "A",
        scopeRules: ["~/work/web 아래"],
        members: [
          { id: "m-host", name: "방장", status: "approved", online: true },
          { id: "m-kim", name: "김디자인", status: "approved", online: true },
          { id: "m-lee", name: "이개발", status: "pending", online: false },
        ],
        agents,
        pending: [{ memberId: "m-lee", name: "이개발" }],
      },
      "r-design": { summary: design, roomMax: "A", scopeRules: [], members: [{ id: "m-kim", name: "김디자인", status: "approved", online: true }], agents: [agents[1]], pending: [] },
    },
    threads: {
      "r-web": [
        thread(task("t-queued", "queued", "README 오타 고치기", min(1))),
        thread(task("t-claimed", "claimed", "검색 페이지 무한 스크롤", min(5)), {
          steps: claimedSteps(),
        }),
        thread(done, {
          result: "로그인 버튼 색을 브랜드 색(#2B62C9)으로 바꾸고, 눌렀을 때와 비활성 상태 색도 맞췄습니다. 테스트를 모두 통과했고 PR 을 만들었습니다.\nhttps://github.com/team/web/pull/42",
          messages: [
            msg("t-done-m1", "web-claude", "request", "요청", `${done.bodyFirstLine}\n지금 회색인 로그인 버튼을 브랜드 색으로 바꿔 주세요. 다크 모드도 같이 봐 주세요.`, min(10)),
            msg("t-done-m2", "design-claude", "question", "질문", "비활성 상태 버튼도 브랜드 색 계열로 바꿀까요, 지금처럼 회색으로 둘까요?", min(11)),
            msg("t-done-m3", "web-claude", "answer", "답변 (AI 자동 답변)", "브랜드 색을 40% 투명도로 써 주세요. 디자인 문서의 버튼 규칙과 같습니다.", min(11) + 20_000, { answeredBy: "ai" }),
            msg("t-done-m4", "design-claude", "result", "결과", "버튼 색을 바꾸고 PR 을 만들었습니다.\nhttps://github.com/team/web/pull/42", min(14)),
          ],
          steps: doneSteps(),
          changes: {
            summary: [
              "변경 내용: 파일 4개, +38 −12, 커밋 2개",
              "- 수정 src/login/Button.tsx (+14 −6)",
              "- 수정 src/styles/tokens.css (+9 −2)",
              "- 추가 src/login/Button.test.tsx (+15 −0)",
              "- 삭제 src/login/old-button.css (+0 −4)",
              "커밋:",
              "- 3f9c2ab 로그인 버튼을 브랜드 색으로",
              "- 81d04e7 비활성 버튼 색 규칙 추가",
              "전체 diff: 결과물 art-patch. MCP download_artifact 로 받을 수 있습니다.",
            ].join("\n"),
            patchArtifactId: "art-patch",
          },
          usage: "토큰 입력 18,240 · 캐시 읽기 52,100 · 출력 3,410",
          elapsedMs: 252_000,
          artifacts: [
            { id: "img-login", name: "login-after.png", size: 48_210, kind: "image" },
            { id: "art-report", name: "test-report.txt", size: 2_140, kind: "file" },
            { id: "art-patch", name: "agent-room-t-done.patch", size: 6_830, kind: "patch" },
          ],
        }),
        thread(paused, {
          messages: [msg("t-paused-m1", "web-claude", "request", "요청", paused.bodyFirstLine, min(20)), question, aiAnswer],
          paused: true,
          waitingHumanQuestionId: question.id,
        }),
      ],
      "r-design": [],
    },
    settings: {
      allow: ["~/work"],
      privacy: '[privacy]\nextra_deny = ["~/Documents/개인"]\n',
      agents: [
        {
          name: "web-claude",
          runtime: "claude",
          commandTemplate: null,
          capabilities: [
            { name: "웹 프론트 수정", workdir: "~/work/web", kind: "code", autonomy: "A", dailyLimit: 20, maxConcurrent: 1, maxMinutes: 30 },
            { name: "문서 다듬기", workdir: "~/work/docs", kind: "lending", autonomy: "A", dailyLimit: 10, maxConcurrent: 1, maxMinutes: 15 },
          ],
        },
      ],
    },
    tokenSaved: false,
    connected: [],
    cliLinked: false,
    autostart: false,
    serveLines: ["러너를 시작했습니다.", "로컬 MCP: http://127.0.0.1:7421/mcp"],
    found: [{ name: "모바일팀", addr: "192.168.0.23", port: 7420 }],
    os: import.meta.env.VITE_MOCK_OS === "windows" ? "windows" : "macos",
    unreachable: [],
    workspaces: [{ ...workspaceFixture(picked.phase), paused: picked.paused && picked.phase === "running" }],
    viewer: picked.viewer,
    seq: 0,
  };
}

const MOCK_BUNDLED_CLI = "/Users/me/Applications/Agent Room.app/Contents/MacOS/agent-room";
const MOCK_WINDOWS_CLI = "C:\\Users\\me\\AppData\\Local\\Programs\\Agent Room\\agent-room.exe";

function mockSetupStatus(): SetupStatus {
  const win = state.os === "windows";
  const agent = (id: AgentSetup["id"], label: string, path: string | null, runner: AgentSetup["runner"]): AgentSetup => ({
    id,
    label,
    path,
    mcp: state.connected.includes(id) ? "registered" : "missing",
    runner: win && path ? "os_unsupported" : runner,
  });
  if (win)
    return {
      agents: [
        agent("claude", "Claude Code", "C:\\Users\\me\\.local\\bin\\claude.exe", "os_unsupported"),
        agent("codex", "Codex", "C:\\Users\\me\\AppData\\Roaming\\npm\\codex.cmd", "os_unsupported"),
        agent("gemini", "Gemini CLI", null, "not_supported"),
      ],
      tokenSaved: false,
      mcpUrl: "http://127.0.0.1:7421/mcp",
      cliPath: MOCK_WINDOWS_CLI,
      bundledCli: MOCK_WINDOWS_CLI,
      cliLinked: state.cliLinked,
      linkPath: MOCK_WINDOWS_CLI,
    };
  return {
    agents: [
      agent("claude", "Claude Code", "/Users/me/.local/bin/claude", state.tokenSaved ? "ready" : "needs_login"),
      agent("codex", "Codex", "/opt/homebrew/bin/codex", "ready"),
      agent("gemini", "Gemini CLI", null, "not_supported"),
    ],
    tokenSaved: state.tokenSaved,
    mcpUrl: "http://127.0.0.1:7421/mcp",
    cliPath: state.cliLinked ? "/Users/me/.local/bin/agent-room" : MOCK_BUNDLED_CLI,
    bundledCli: MOCK_BUNDLED_CLI,
    cliLinked: state.cliLinked,
    linkPath: "/Users/me/.local/bin/agent-room",
  };
}

/** Mock only: answer as a Windows (or macOS) PC from now on. */
export function setOs(o: Os): void {
  state.os = o;
}

/** The OS the mock answers for. */
export function currentOs(): Os {
  return state.os;
}

/** Mock only: what pasting the prompt into Claude Code would do (MCP registered, token saved). */
export function simulateConnect(): void {
  state.connected = ["claude"];
  state.tokenSaved = true;
  emit("setup-changed", null);
}

let state = fixture();
type Listener = (payload: unknown) => void;
const listeners = new Map<EventName, Set<Listener>>();

/** Back to the fixture, with no listeners (tests). */
export function reset(): void {
  state = fixture();
  listeners.clear();
}

/** Dev and screenshot scenarios on top of the fixture: `empty` = no joined room and none found. */
export function scenario(name: string): void {
  if (name === "empty") {
    state.rooms = [];
    state.details = {};
    state.threads = {};
    state.found = [];
  }
  if (name === "connected") {
    state.connected = ["claude"];
    state.tokenSaved = true;
    state.cliLinked = true;
  }
  if (name === "unreachable") state.unreachable = [{ roomId: "r-design", roomName: "디자인팀" }];
}

/** What the folder dialog answers in mock mode. */
export function pickFolder(): Promise<string | null> {
  return Promise.resolve("~/work/new-project");
}

/** The runner's warning for a Codex agent with a lending capability (crates/runner/src/config.rs). */
function settingsWarnings(s: AgentSettings): string[] {
  const out: string[] = [];
  for (const a of s.agents)
    for (const c of a.capabilities)
      if (a.runtime === "codex" && c.kind === "lending")
        out.push(`'${a.name}' 의 할 줄 아는 일 '${c.name}' 을 껐습니다: Codex 는 셸 없이 실행할 수 없어 사용량 빌려주기에 쓸 수 없습니다. Claude Code 에이전트로 등록해 주세요.`);
  return out;
}

export function listen<K extends EventName>(name: K, cb: (payload: EventPayloads[K]) => void): () => void {
  const set = listeners.get(name) ?? new Set<Listener>();
  listeners.set(name, set);
  const l = cb as Listener;
  set.add(l);
  return () => set.delete(l);
}

export function emit<K extends EventName>(name: K, payload: EventPayloads[K]): void {
  for (const l of listeners.get(name) ?? []) l(payload);
}

function str(args: Record<string, unknown>, key: string): string {
  const v = args[key];
  return typeof v === "string" ? v : "";
}

function room(id: string): RoomDetail {
  return state.details[id] ?? fail("이 PC 가 참여한 방이 아닙니다.");
}

function hostRoom(id: string): RoomDetail {
  const r = room(id);
  if (!r.summary.isHost) fail("이 PC 가 방장인 방이 아닙니다.");
  return r;
}

function findThread(roomId: string, taskId: string): ThreadDetail {
  return (state.threads[roomId] ?? []).find((t) => t.task.id === taskId) ?? fail("작업을 찾지 못했습니다.");
}

function next(prefix: string): string {
  state.seq += 1;
  return `${prefix}-${state.seq}`;
}

function invite(): string {
  return `AR1-${next("invite")}-mock`;
}

function workspace(roomId: string, id: string): WorkspaceView {
  if (roomId !== WS_ROOM) fail("공동 작업 공간을 찾지 못했습니다.");
  return state.workspaces.find((w) => w.id === id) ?? fail("공동 작업 공간을 찾지 못했습니다.");
}

/** A change to a workspace: bumps `seq`, re-derives the phase and tells the screens. */
function touch(roomId: string, w: WorkspaceView): void {
  w.seq += 1;
  w.phase = derivePhase(w);
  emit("workspace-updated", { roomId, workspaceId: w.id, seq: w.seq });
}

function workspaceChoices(roomId: string): WorkspaceChoices {
  const code = state.settings.agents.flatMap((a) => a.capabilities.filter((c) => c.kind === "code").map((c) => ({ agent: a, cap: c })));
  return {
    capabilities: roomId === WS_ROOM ? code.map(({ agent, cap }) => ({ agentId: "a-web", agentName: agent.name, capability: cap.name, folderName: cap.workdir.split("/").pop() ?? cap.workdir })) : [],
    members: [
      { memberId: "m-junho", name: "준호" },
      { memberId: "m-seoyeon", name: "서연" },
      { memberId: "m-taemin", name: "태민" },
      { memberId: "m-dahee", name: "다희" },
    ],
  };
}

function summary(w: WorkspaceView): WorkspaceSummary {
  return { id: w.id, title: w.title, ownerName: w.owner.name, phase: w.phase, seq: w.seq, memberCount: w.members.length, queueLen: w.queue.length, createdAt: 0 };
}

function workspaceCommand(cmd: string, args: Record<string, unknown>): unknown {
  const roomId = str(args, "roomId");
  switch (cmd) {
    case "list_workspaces":
      return roomId === WS_ROOM ? state.workspaces.map(summary) : [];
    case "workspace_choices":
      return workspaceChoices(roomId);
    case "create_workspace": {
      const title = str(args, "title").trim();
      if (title.length < 1 || [...title].length > 80) fail("제목은 1자 이상 80자 이하로 적어 주세요.");
      const w = workspaceFixture("idle");
      w.id = next("w");
      w.title = title;
      state.workspaces.push(w);
      emit("workspace-updated", { roomId, workspaceId: w.id, seq: w.seq });
      return w.id;
    }
    case "workspace_patch":
      if (str(args, "artifactId") !== WS_PATCH_ARTIFACT) fail("결과물을 찾지 못했습니다.");
      return { text: WS_PATCH_TEXT, truncated: false };
    default:
      break;
  }
  const w = workspace(roomId, str(args, "workspaceId"));
  const open = w.state === "open";
  const mine = state.viewer;
  switch (cmd) {
    case "workspace_detail":
      return structuredClone({ view: w, viewer: mine });
    case "workspace_request": {
      const body = str(args, "body").trim();
      if (!body) fail("요청 내용을 적어 주세요.");
      if (!open) fail("이미 마무리했거나 닫은 공동 작업 공간입니다.");
      const me = w.members.find((m) => m.memberId === mine.memberId);
      w.queue.push({ id: next("wi"), requesterName: me?.name ?? "나", requesterId: mine.memberId, body, state: "queued", createdAt: Date.now(), startedAt: null, endedAt: null, result: null });
      touch(roomId, w);
      return undefined;
    }
    case "workspace_cancel": {
      const id = str(args, "itemId");
      const it = w.queue.find((i) => i.id === id) ?? fail("대기 중인 요청이 아닙니다.");
      if (!mine.isOwner && it.requesterId !== mine.memberId) fail("내 요청만 취소할 수 있습니다.");
      w.queue = w.queue.filter((i) => i.id !== id);
      w.history.push({ ...it, state: "cancelled", endedAt: Date.now(), result: "취소되었습니다." });
      touch(roomId, w);
      return undefined;
    }
    case "workspace_post": {
      const body = str(args, "body").trim();
      if (!body) fail("내용을 적어 주세요.");
      const replyTo = typeof args.replyTo === "string" ? args.replyTo : null;
      const me = w.members.find((m) => m.memberId === mine.memberId);
      if (replyTo) {
        if (w.openQuestionId !== replyTo) fail("이미 답한 질문입니다.");
        const q = w.conversation.find((m) => m.id === replyTo);
        if (q) q.answered = true;
        w.openQuestionId = null;
      }
      w.conversation.push({ id: next("wm"), kind: replyTo ? "answer" : "chat", authorName: me?.name ?? "나", authorId: mine.memberId, itemId: null, replyTo, body, answered: false, at: Date.now() });
      touch(roomId, w);
      return undefined;
    }
    case "workspace_stop": {
      if (!mine.isOwner) fail("주인만 작업을 중단할 수 있습니다.");
      const cur = w.current ?? fail("실행 중인 요청이 없습니다.");
      w.history.push({ ...cur, state: "stopped", endedAt: Date.now(), result: "주인이 작업을 중단했습니다." });
      w.current = null;
      // Like the host: the stopped item's open questions are closed.
      for (const m of w.conversation) if (m.kind === "question" && m.itemId === cur.id) m.answered = true;
      w.openQuestionId = null;
      touch(roomId, w);
      return undefined;
    }
    case "workspace_resume": {
      if (!mine.isOwner) fail("작업 공간 주인만 할 수 있습니다.");
      if (!w.current || !w.paused) fail("멈춘 작업이 없어 이어 갈 수 없습니다.");
      w.paused = false;
      touch(roomId, w);
      return undefined;
    }
    case "workspace_invite": {
      if (!mine.isOwner) fail("주인만 참여자를 초대할 수 있습니다.");
      const ids = Array.isArray(args.memberIds) ? args.memberIds.filter((x): x is string => typeof x === "string") : [];
      for (const c of workspaceChoices(roomId).members) {
        if (ids.includes(c.memberId) && !w.members.some((m) => m.memberId === c.memberId)) w.members.push({ memberId: c.memberId, name: c.name, role: "participant", online: true });
      }
      touch(roomId, w);
      return undefined;
    }
    case "workspace_remove_member": {
      if (!mine.isOwner) fail("주인만 참여자를 내보낼 수 있습니다.");
      const id = str(args, "memberId");
      if (id === w.owner.memberId) fail("주인은 내보낼 수 없습니다.");
      w.members = w.members.filter((m) => m.memberId !== id);
      w.queue = w.queue.filter((i) => i.requesterId !== id);
      touch(roomId, w);
      return undefined;
    }
    case "workspace_leave": {
      if (mine.isOwner) fail("주인은 나갈 수 없습니다. 공동 작업 공간을 닫아 주세요.");
      state.workspaces = state.workspaces.filter((x) => x.id !== w.id);
      emit("workspace-updated", { roomId, workspaceId: w.id, seq: w.seq + 1 });
      return undefined;
    }
    case "workspace_finish":
    case "workspace_close": {
      if (!mine.isOwner) fail("주인만 할 수 있습니다.");
      if (w.current) fail("실행 중인 요청이 있어 지금은 할 수 없습니다.");
      w.state = cmd === "workspace_finish" ? "finishing" : "closed";
      if (cmd === "workspace_close") w.endNote = "주인이 공동 작업 공간을 닫았습니다.";
      w.queue = [];
      touch(roomId, w);
      return undefined;
    }
    default:
      return fail(`알 수 없는 명령입니다: ${cmd}`);
  }
}

const delay = (ms: number) => new Promise((r) => setTimeout(r, ms));

function handle(cmd: string, args: Record<string, unknown>): unknown {
  switch (cmd) {
    case "list_rooms":
      return state.rooms;
    case "discover_rooms":
      return state.found;
    case "network_notice": {
      const hint = str(args, "hint") as NetHint;
      return NETWORK_NOTICES[hint] ?? fail("알 수 없는 안내입니다.");
    }
    case "create_room": {
      const name = str(args, "name").trim();
      if (!name) fail("이름을 적어 주세요.");
      const id = next("r-new");
      const summary: RoomSummary = { roomId: id, name, isHost: true, connected: "online", memberCount: 1, pendingCount: 0 };
      const rules = Array.isArray(args.scopeRules) ? (args.scopeRules as string[]) : [];
      state.rooms.push(summary);
      state.details[id] = { summary, roomMax: (str(args, "maxAutonomy") || "A") as RoomDetail["roomMax"], scopeRules: rules, members: [{ id: "m-host", name: "방장", status: "approved", online: true }], agents: [], pending: [] };
      state.threads[id] = [];
      emit("rooms-changed", null);
      return { room: summary, invite: invite() };
    }
    case "join_room": {
      const code = str(args, "invite").trim();
      if (!code) fail("초대 코드를 읽을 수 없습니다.");
      if (code === "offline") fail(NETWORK_NOTICES.connect_failed, "connect_failed");
      const joinId = next("join");
      const ticket = { joinId, roomName: "모바일팀", memberId: next("m") };
      queueMicrotask(() => emit("join-progress", { joinId, stage: "waiting", message: "방장이 승인할 때까지 기다립니다." }));
      return ticket;
    }
    case "cancel_join":
      return undefined;
    case "leave_room": {
      const id = str(args, "roomId");
      room(id);
      state.rooms = state.rooms.filter((r) => r.roomId !== id);
      emit("rooms-changed", null);
      return undefined;
    }
    case "room_detail":
      return room(str(args, "roomId"));
    case "approve_member":
    case "reject_member": {
      const r = hostRoom(str(args, "roomId"));
      const memberId = str(args, "memberId");
      r.pending = r.pending.filter((p) => p.memberId !== memberId);
      r.members = cmd === "approve_member" ? r.members.map((m) => (m.id === memberId ? { ...m, status: "approved" } : m)) : r.members.filter((m) => m.id !== memberId);
      r.summary.pendingCount = r.pending.length;
      emit("rooms-changed", null);
      return undefined;
    }
    case "set_scope_rules": {
      const r = hostRoom(str(args, "roomId"));
      r.scopeRules = Array.isArray(args.rules) ? (args.rules as string[]).map((s) => s.trim()).filter((s) => s.length > 0) : [];
      return r.scopeRules;
    }
    case "create_invite":
      hostRoom(str(args, "roomId"));
      return invite();
    case "list_threads": {
      room(str(args, "roomId"));
      const limit = typeof args.limit === "number" ? args.limit : 50;
      return (state.threads[str(args, "roomId")] ?? []).map((t) => t.task).slice(0, limit);
    }
    case "thread_detail":
      return findThread(str(args, "roomId"), str(args, "taskId"));
    case "reply_as_human": {
      const body = str(args, "body").trim();
      if (!body) fail("답장 내용을 적어 주세요.");
      const t = findThread(str(args, "roomId"), str(args, "taskId"));
      const m = msg(next("m-reply"), t.task.from, "answer", "답변 (사람)", body, Date.now(), { answeredBy: "human" });
      t.messages.push(m);
      t.waitingHumanQuestionId = null;
      t.task.needsHuman = false;
      return m;
    }
    case "resume_thread": {
      const r = hostRoom(str(args, "roomId"));
      const t = findThread(r.summary.roomId, str(args, "taskId"));
      if (!t.paused) fail("대화 상한에 닿아 멈춘 작업만 이어갈 수 있습니다.");
      t.paused = false;
      t.task.state = "claimed";
      return undefined;
    }
    case "download_artifact":
      return `~/AgentRoom/받은 파일/${str(args, "artifactId")}.patch`;
    case "preview_artifact":
      // Ids starting with `img-` are images (a small screen drawing); anything else is refused
      // like the engine refuses a file that is not an image.
      if (!str(args, "artifactId").startsWith("img-")) fail("미리보기는 10MB 이하 이미지에만 됩니다.");
      return { mime: "image/png", dataBase64: PREVIEW_PNG };
    case "activity": {
      const rows: ActivityRow[] = (state.threads["r-web"] ?? []).map((t, i) => ({ roomId: "r-web", roomName: "웹팀", direction: i % 2 === 0 ? "sent" : "received", task: t.task }));
      return { rows: rows.sort((a, b) => b.task.createdAt - a.task.createdAt), unreachable: state.unreachable };
    }
    case "agent_settings":
      return structuredClone(state.settings);
    case "save_agent_settings": {
      const s = args.settings as AgentSettings | undefined;
      if (!s) fail("설정을 읽을 수 없습니다.");
      state.settings = { ...structuredClone(s), privacy: state.settings.privacy };
      return { warnings: settingsWarnings(state.settings) };
    }
    case "detect_ai_commands":
      return [
        { name: "claude", path: state.os === "windows" ? "C:\\Users\\me\\.local\\bin\\claude.exe" : "/Users/me/.local/bin/claude" },
        { name: "codex", path: null },
      ];
    case "claude_token_status":
      return { saved: state.tokenSaved };
    case "save_claude_token":
      if (!str(args, "token").trim()) fail("토큰을 붙여 넣어 주세요.");
      state.tokenSaved = true;
      return undefined;
    case "setup_status":
      return mockSetupStatus();
    case "scan_repos":
      return {
        home: "/Users/me",
        roots: ["~/development", "~/work"],
        truncated: false,
        repos: [
          { path: "~/development/side-game", remote: "github.com/me/side-game" },
          { path: "~/development/team-api", remote: "github.com/team/api" },
          { path: "~/development/team-web", remote: "github.com/team/web" },
          { path: "~/work/docs", remote: "github.com/team/docs" },
          { path: "~/work/mobile-app", remote: "github.com/client/mobile-app" },
          { path: "~/work/notes", remote: null },
        ],
      } satisfies RepoScan;
    case "link_cli":
      state.cliLinked = true;
      return state.os === "windows" ? MOCK_WINDOWS_CLI : "/Users/me/.local/bin/agent-room";
    case "mcp_config_text":
      return "Claude Code:\n  claude mcp add --transport http agent-room http://127.0.0.1:7421/mcp --header \"Authorization: Bearer (모의 토큰)\"";
    case "platform":
      return { os: state.os };
    case "app_status":
      return { hostedCount: state.rooms.filter((r) => r.isHost).length, serveRunning: true, serveLines: state.serveLines, autostart: state.autostart };
    case "set_autostart":
      state.autostart = args.enabled === true;
      return undefined;
    default:
      if (cmd.includes("workspace")) return workspaceCommand(cmd, args);
      return fail(`알 수 없는 명령입니다: ${cmd}`);
  }
}

/** Answers like the shell would, after a short pause so loading states show. */
export async function invoke<T>(cmd: string, args: Record<string, unknown>): Promise<T> {
  await delay(0);
  return structuredClone(handle(cmd, args)) as T;
}
