// Fixed shared-workspace data for the mock shell (spec §9.4): one workspace in seven phases,
// picked with `?ws=<phase>`; the viewer with `?viewer=owner|participant`.
import type { WorkspacePhase, WorkspaceView, WorkspaceViewer, WsChangesDto, WsItemDto, WsMemberDto, WsMessageDto } from "./types";

export const WS_PHASES: WorkspacePhase[] = ["idle", "queued", "running", "waiting_answer", "finishing", "finished", "closed"];
export const WS_ROOM = "r-web";
export const WS_ID = "w-payment";
export const WS_PATCH_ARTIFACT = "art-ws-patch";
export const WS_QUESTION_ID = "wm-question";

// Anchored on page load (whole minutes), so the running item's elapsed time reads a few minutes.
const T0 = Math.floor((Date.now() - 22 * 60_000) / 60_000) * 60_000;
const min = (n: number) => T0 + n * 60_000;

const owner = (online: boolean): WsMemberDto => ({ memberId: "m-minji", name: "민지", role: "owner", online });
const people = (ownerOnline: boolean): WsMemberDto[] => [
  owner(ownerOnline),
  { memberId: "m-junho", name: "준호", role: "participant", online: true },
  { memberId: "m-seoyeon", name: "서연", role: "participant", online: true },
  { memberId: "m-taemin", name: "태민", role: "participant", online: false },
];

export const WS_VIEWERS: Record<"owner" | "participant", WorkspaceViewer> = {
  owner: { memberId: "m-minji", isOwner: true },
  participant: { memberId: "m-junho", isOwner: false },
};

function item(id: string, requesterId: string, requesterName: string, body: string, state: WsItemDto["state"], at: number, extra: Partial<WsItemDto> = {}): WsItemDto {
  return { id, requesterName, requesterId, body, state, createdAt: min(at), startedAt: null, endedAt: null, result: null, ...extra };
}

function chat(id: string, kind: WsMessageDto["kind"], authorName: string, authorId: string | null, body: string, at: number, extra: Partial<WsMessageDto> = {}): WsMessageDto {
  return { id, kind, authorName, authorId, itemId: null, replyTo: null, body, answered: false, at: min(at), ...extra };
}

export const WS_PATCH_TEXT = [
  "diff --git a/src/pay/Button.tsx b/src/pay/Button.tsx",
  "--- a/src/pay/Button.tsx",
  "+++ b/src/pay/Button.tsx",
  "@@ -10,7 +10,9 @@ export function PayButton({ label }: Props) {",
  "   return (",
  "-    <button className=\"pay\" style={{ background: \"#2f5fe0\" }}>",
  "+    <button className=\"pay\" style={{ background: \"#3B5BDB\" }}>",
  "       {label}",
  "     </button>",
  "   );",
  "diff --git a/src/pay/Result.tsx b/src/pay/Result.tsx",
  "--- a/src/pay/Result.tsx",
  "+++ b/src/pay/Result.tsx",
  "@@ -3,4 +3,6 @@",
  "+export const FAIL_TEXT = \"결제하지 못했습니다. 다시 시도해 주세요.\";",
  "diff --git a/src/pay/old.css b/src/pay/old.css",
  "--- a/src/pay/old.css",
  "+++ /dev/null",
  "@@ -1,3 +0,0 @@",
  "-.pay { color: #2f5fe0; }",
  "",
].join("\n");

const changes: WsChangesDto = {
  files: [
    { path: "src/pay/Button.tsx", status: "modified", added: 30, removed: 3 },
    { path: "src/pay/Result.tsx", status: "modified", added: 12, removed: 1 },
    { path: "src/pay/old.css", status: "deleted", added: 0, removed: 3 },
  ],
  filesOmitted: 0,
  totalAdded: 42,
  totalRemoved: 7,
  commits: [
    { sha: "a1b2c3d", subject: "agent-room: 결제 버튼 색을 브랜드 색으로" },
    { sha: "e4f5a6b", subject: "agent-room: 결제 실패 문구 추가" },
  ],
  patchArtifactId: WS_PATCH_ARTIFACT,
  patchTruncated: false,
  patchError: null,
  afterItem: "wi-1",
  at: min(30),
};

const doneItem = item("wi-0", "m-seoyeon", "서연", "결제 화면 제목을 한 줄로 줄여 주세요", "done", 1, { startedAt: min(2), endedAt: min(6), result: "제목을 한 줄로 줄였습니다." });

function steps(): WorkspaceView["steps"] {
  const at = (s: number) => min(20) + s * 1000;
  return [
    { at: at(5), kind: "note", text: "결제 버튼 구조를 먼저 살펴봅니다." },
    { at: at(12), kind: "read", text: "src/pay/Button.tsx" },
    { at: at(18), kind: "read", text: "src/pay/Result.tsx" },
    { at: at(25), kind: "read", text: "src/styles/tokens.css" },
    { at: at(40), kind: "edit", text: "src/pay/Button.tsx" },
    { at: at(55), kind: "edit", text: "src/pay/Result.tsx" },
    { at: at(70), kind: "command", text: "npm test -- src/pay" },
  ];
}

function base(phase: WorkspacePhase): WorkspaceView {
  return {
    id: WS_ID,
    seq: 1,
    title: "결제 화면 개편",
    phase,
    state: "open",
    owner: owner(true),
    members: people(true),
    agentName: "웹 코드 수정",
    capability: "웹 코드 수정",
    repo: "github.com/team/web",
    folderName: "web",
    branch: `agent-room/ws-${WS_ID}`,
    current: null,
    queue: [],
    history: [],
    steps: [],
    stepsTruncated: false,
    conversation: [],
    conversationTruncated: false,
    changes: null,
    prUrl: null,
    endNote: null,
    openQuestionId: null,
    paused: false,
  };
}

const running = (): WsItemDto => item("wi-1", "m-junho", "준호", "결제 버튼 색을 브랜드 색으로 바꿔 주세요", "running", 18, { startedAt: min(20) });
const requestMsg = (it: WsItemDto): WsMessageDto => chat(`wm-${it.id}`, "request", it.requesterName, it.requesterId, it.body, 18, { itemId: it.id });

/** The fixture of one phase (a fresh copy each call). */
export function workspaceFixture(phase: WorkspacePhase): WorkspaceView {
  const v = base(phase);
  switch (phase) {
    case "idle":
      return v;
    case "queued": {
      const q = [item("wi-2", "m-seoyeon", "서연", "결제 실패 문구를 더 친절하게 고쳐 주세요", "queued", 10), item("wi-3", "m-taemin", "태민", "결제 완료 화면에 영수증 링크를 넣어 주세요", "queued", 12)];
      v.owner = owner(false);
      v.members = people(false);
      v.queue = q;
      v.conversation = q.map(requestMsg);
      return v;
    }
    case "running": {
      const cur = running();
      v.current = cur;
      v.queue = [item("wi-2", "m-seoyeon", "서연", "결제 실패 문구를 더 친절하게 고쳐 주세요", "queued", 19)];
      v.history = [doneItem];
      v.steps = steps();
      v.changes = structuredClone(changes);
      v.conversation = [requestMsg(cur), chat("wm-c1", "chat", "준호", "m-junho", "색은 브랜드 가이드에 있는 걸로 맞춰 주세요", 19)];
      return v;
    }
    case "waiting_answer": {
      const cur = running();
      v.current = cur;
      v.history = [doneItem];
      v.steps = steps().slice(0, 4);
      v.conversation = [
        requestMsg(cur),
        chat(WS_QUESTION_ID, "question", "웹 코드 수정 (AI)", null, "브랜드 색이 #3B5BDB와 #4C6EF5 두 가지인데, 어느 쪽으로 할까요?", 21, { itemId: cur.id }),
      ];
      v.openQuestionId = WS_QUESTION_ID;
      return v;
    }
    case "finishing": {
      v.state = "finishing";
      v.history = [doneItem, { ...running(), state: "done", endedAt: min(30), result: "결제 버튼 색을 바꿨습니다." }];
      v.steps = steps();
      v.changes = structuredClone(changes);
      v.conversation = [chat("wm-sys", "system", "Agent Room", null, "마무리를 시작해 남은 요청 1개를 취소했습니다.", 31)];
      return v;
    }
    case "finished": {
      v.state = "finished";
      v.history = [doneItem, { ...running(), state: "done", endedAt: min(30), result: "결제 버튼 색을 바꿨습니다." }];
      v.changes = structuredClone(changes);
      v.prUrl = "https://github.com/team/web/pull/128";
      v.conversation = [chat("wm-sys", "system", "Agent Room", null, "PR을 만들었습니다: https://github.com/team/web/pull/128", 33)];
      return v;
    }
    case "closed": {
      v.state = "closed";
      v.history = [doneItem];
      v.endNote = "주인이 공동 작업 공간을 닫았습니다.";
      v.conversation = [chat("wm-sys", "system", "Agent Room", null, "주인이 공동 작업 공간을 닫았습니다.", 40)];
      return v;
    }
  }
}

/** The phase a view is in after a change (spec §4.2 order). */
export function derivePhase(v: WorkspaceView): WorkspacePhase {
  if (v.state === "closed") return "closed";
  if (v.state === "finished") return "finished";
  if (v.state === "finishing") return "finishing";
  if (v.current) return v.openQuestionId ? "waiting_answer" : "running";
  return v.queue.length > 0 ? "queued" : "idle";
}

/** `?ws=`, `?viewer=` and `?paused=1` of the page (defaults: idle-less `running`, owner, not paused). */
export function pickFromQuery(search: string): { phase: WorkspacePhase; viewer: WorkspaceViewer; paused: boolean } {
  const q = new URLSearchParams(search);
  const ws = q.get("ws");
  const phase = WS_PHASES.find((p) => p === ws) ?? "running";
  return { phase, viewer: q.get("viewer") === "participant" ? WS_VIEWERS.participant : WS_VIEWERS.owner, paused: q.get("paused") === "1" };
}
