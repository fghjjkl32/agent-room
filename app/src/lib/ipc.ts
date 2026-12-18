// One typed function per shell command (spec addendum §3) and the shell's events (§4). Without
// the Tauri runtime, or with VITE_MOCK_IPC=1, everything goes to the mock in ./mock.ts.
import * as mock from "./mock";
import type {
  ActivityReport,
  AgentSettings,
  AppError,
  AppStatus,
  ArtifactPreview,
  Autonomy,
  ClaudeTokenStatus,
  CreatedRoom,
  DetectedCommand,
  DiscoveredRoomDto,
  EventName,
  EventPayloads,
  JoinTicket,
  MessageDto,
  NetHint,
  RoomDetail,
  RoomSummary,
  SaveResult,
  TaskRow,
  ThreadDetail,
} from "./types";

export function usesMock(): boolean {
  if (import.meta.env.VITE_MOCK_IPC === "1") return true;
  return typeof window === "undefined" || !("__TAURI_INTERNALS__" in window);
}

const UNKNOWN_ERROR = "알 수 없는 오류가 발생했습니다.";

/** The `{ code, message }` the shell rejects with, from whatever was thrown. */
export function toAppError(e: unknown): AppError {
  if (e instanceof IpcError) return { code: e.code, message: e.message };
  if (typeof e === "object" && e !== null && "message" in e && typeof e.message === "string") {
    const code = "code" in e && e.code === "connect_failed" ? "connect_failed" : "error";
    return { code, message: e.message };
  }
  if (typeof e === "string" && e.length > 0) return { code: "error", message: e };
  return { code: "error", message: UNKNOWN_ERROR };
}

/** Thrown by every `ipc` function; `message` is the Korean sentence to show. */
export class IpcError extends Error {
  readonly code: AppError["code"];
  constructor(e: AppError) {
    super(e.message);
    this.name = "IpcError";
    this.code = e.code;
  }
}

async function call<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  try {
    if (usesMock()) return await mock.invoke<T>(cmd, args);
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<T>(cmd, args);
  } catch (e) {
    throw new IpcError(toAppError(e));
  }
}

export const ipc = {
  listRooms: () => call<RoomSummary[]>("list_rooms"),
  discoverRooms: () => call<DiscoveredRoomDto[]>("discover_rooms"),
  networkNotice: (hint: NetHint) => call<string>("network_notice", { hint }),
  createRoom: (name: string, maxAutonomy: Autonomy, scopeRules: string[]) => call<CreatedRoom>("create_room", { name, maxAutonomy, scopeRules }),
  joinRoom: (invite: string, memberName: string) => call<JoinTicket>("join_room", { invite, memberName }),
  cancelJoin: (joinId: string) => call<void>("cancel_join", { joinId }),
  leaveRoom: (roomId: string) => call<void>("leave_room", { roomId }),
  roomDetail: (roomId: string) => call<RoomDetail>("room_detail", { roomId }),
  approveMember: (roomId: string, memberId: string) => call<void>("approve_member", { roomId, memberId }),
  rejectMember: (roomId: string, memberId: string) => call<void>("reject_member", { roomId, memberId }),
  setScopeRules: (roomId: string, rules: string[]) => call<string[]>("set_scope_rules", { roomId, rules }),
  createInvite: (roomId: string) => call<string>("create_invite", { roomId }),
  listThreads: (roomId: string, limit?: number) => call<TaskRow[]>("list_threads", { roomId, limit }),
  threadDetail: (roomId: string, taskId: string) => call<ThreadDetail>("thread_detail", { roomId, taskId }),
  replyAsHuman: (roomId: string, taskId: string, body: string) => call<MessageDto>("reply_as_human", { roomId, taskId, body }),
  resumeThread: (roomId: string, taskId: string) => call<void>("resume_thread", { roomId, taskId }),
  downloadArtifact: (roomId: string, artifactId: string) => call<string>("download_artifact", { roomId, artifactId }),
  previewArtifact: (roomId: string, artifactId: string) => call<ArtifactPreview>("preview_artifact", { roomId, artifactId }),
  activity: (limit?: number) => call<ActivityReport>("activity", { limit }),
  agentSettings: () => call<AgentSettings>("agent_settings"),
  saveAgentSettings: (settings: AgentSettings) => call<SaveResult>("save_agent_settings", { settings }),
  detectAiCommands: () => call<DetectedCommand[]>("detect_ai_commands"),
  claudeTokenStatus: () => call<ClaudeTokenStatus>("claude_token_status"),
  saveClaudeToken: (token: string) => call<void>("save_claude_token", { token }),
  mcpConfigText: () => call<string>("mcp_config_text"),
  appStatus: () => call<AppStatus>("app_status"),
  setAutostart: (enabled: boolean) => call<void>("set_autostart", { enabled }),
};

/** Calls `cb` for each `name` event until the returned function is called. */
export function onEvent<K extends EventName>(name: K, cb: (payload: EventPayloads[K]) => void): () => void {
  if (usesMock()) return mock.listen(name, cb);
  let stopped = false;
  let unlisten: (() => void) | undefined;
  void import("@tauri-apps/api/event")
    .then(({ listen }) => listen<EventPayloads[K]>(name, (e) => cb(e.payload)))
    .then((u) => {
      if (stopped) u();
      else unlisten = u;
    });
  return () => {
    stopped = true;
    unlisten?.();
  };
}
