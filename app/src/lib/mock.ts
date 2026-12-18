// A stand-in for the shell, used by tests, `vite dev` in a browser and the screenshot build
// (VITE_MOCK_IPC=1). Fixture: two joined rooms (one hosted with a join request), one room found
// on the network, four threads (queued, claimed, done with changes and usage, paused waiting for
// a person) and one Claude agent with two capabilities.
import type {
  ActivityRow,
  AgentSettings,
  AppError,
  DiscoveredRoomDto,
  EventName,
  EventPayloads,
  MessageDto,
  NetHint,
  RoomDetail,
  RoomSummary,
  TaskRow,
  ThreadDetail,
  UnreachableRoom,
} from "./types";

/** Copied from `crates/member/src/net.rs` (test `network_notice_copy_is_exact`). */
export const NETWORK_NOTICES: Record<NetHint, string> = {
  create: "같은 사무실 네트워크(같은 사내 Wi-Fi 또는 유선망)에 있는 사람만 참여할 수 있습니다. 게스트 Wi-Fi 나 VPN 에 연결된 사람은 참여할 수 없습니다.",
  join: "방장과 같은 사무실 네트워크에 연결되어 있어야 참여할 수 있습니다.",
  connect_failed:
    "방장 PC 에 연결하지 못했습니다. 방장과 같은 사무실 네트워크에 있는지, 게스트 Wi-Fi 나 VPN 에 연결되어 있지 않은지 확인해 주세요. 방장 PC 가 켜져 있는지도 확인해 주세요.",
};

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
  autostart: boolean;
  serveLines: string[];
  found: DiscoveredRoomDto[];
  /** Rooms the activity log reports as not answering (scenario `unreachable`). */
  unreachable: UnreachableRoom[];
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
  return { task: t, autonomy: "A", result: null, messages: [request], steps: [], changes: null, usage: null, elapsedMs: null, paused: false, waitingHumanQuestionId: null, ...rest };
}

function fixture(): State {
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
          steps: [{ at: min(6), kind: "read", text: "src/search/List.tsx" }],
        }),
        thread(done, {
          result: "버튼 색을 브랜드 색으로 바꾸고 PR 을 만들었습니다.",
          messages: [msg("t-done-m1", "web-claude", "request", "요청", done.bodyFirstLine, min(10)), msg("t-done-m2", "design-claude", "result", "결과", "PR #42 를 만들었습니다.", min(14))],
          steps: [
            { at: min(11), kind: "read", text: "src/login/Button.tsx" },
            { at: min(12), kind: "edit", text: "src/login/Button.tsx" },
            { at: min(13), kind: "command", text: "npm test" },
          ],
          changes: { summary: "변경 내용: 파일 1개, +3 −1, 커밋 1개\n- 수정 src/login/Button.tsx (+3 −1)\n전체 diff: 결과물 art-patch (changes.patch)", patchArtifactId: "art-patch" },
          usage: "입력 1,200 · 출력 340 토큰",
          elapsedMs: 240_000,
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
    autostart: false,
    serveLines: ["러너를 시작했습니다.", "로컬 MCP: http://127.0.0.1:7421/mcp"],
    found: [{ name: "모바일팀", addr: "192.168.0.23", port: 7420 }],
    unreachable: [],
    seq: 0,
  };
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
      // A 1x1 transparent PNG.
      return { mime: "image/png", dataBase64: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=" };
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
    case "claude_token_status":
      return { saved: state.tokenSaved };
    case "save_claude_token":
      if (!str(args, "token").trim()) fail("토큰을 붙여 넣어 주세요.");
      state.tokenSaved = true;
      return undefined;
    case "mcp_config_text":
      return "Claude Code:\n  claude mcp add --transport http agent-room http://127.0.0.1:7421/mcp --header \"Authorization: Bearer (모의 토큰)\"";
    case "app_status":
      return { hostedCount: state.rooms.filter((r) => r.isHost).length, serveRunning: true, serveLines: state.serveLines, autostart: state.autostart };
    case "set_autostart":
      state.autostart = args.enabled === true;
      return undefined;
    default:
      return fail(`알 수 없는 명령입니다: ${cmd}`);
  }
}

/** Answers like the shell would, after a short pause so loading states show. */
export async function invoke<T>(cmd: string, args: Record<string, unknown>): Promise<T> {
  await delay(0);
  return structuredClone(handle(cmd, args)) as T;
}
