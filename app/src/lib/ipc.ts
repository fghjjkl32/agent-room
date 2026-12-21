// One typed function per shell command (spec addendum §3) and the shell's events (§4). Only a
// build made with `--mode mock` (screenshots, browser preview) or the test run talks to the mock in
// ./mock.ts; any other build needs the Tauri runtime and fails without it.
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
  PatchText,
  PlatformInfo,
  RoomDetail,
  RoomSummary,
  RepoScan,
  SaveResult,
  SetupStatus,
  TaskRow,
  ThreadDetail,
  WorkspaceChoices,
  WorkspaceDetail,
  WorkspaceSummary,
  WorkspaceUpdatedEvent,
} from "./types";

/** Where calls go: the mock, the Tauri shell, or nowhere (a real build opened outside the app). */
export type IpcMode = "mock" | "tauri" | "missing";

/** The vite modes that use the mock: the dedicated `mock` build and vitest. */
const MOCK_MODES = ["mock", "test"];

export function ipcMode(viteMode: string = import.meta.env.MODE, hasTauri: boolean = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window): IpcMode {
  if (MOCK_MODES.includes(viteMode)) return "mock";
  return hasTauri ? "tauri" : "missing";
}

export function usesMock(): boolean {
  return ipcMode() === "mock";
}

/** Shown instead of the app when a real build runs without the Tauri shell. */
export const NO_SHELL = "Agent Room 앱 안에서만 열 수 있습니다. 설치한 Agent Room 앱을 실행해 주세요.";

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
    const mode = ipcMode();
    if (mode === "mock") return await mock.invoke<T>(cmd, args);
    if (mode === "missing") throw new Error(NO_SHELL);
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
  setupStatus: () => call<SetupStatus>("setup_status"),
  linkCli: () => call<string>("link_cli"),
  scanRepos: () => call<RepoScan>("scan_repos"),
  appStatus: () => call<AppStatus>("app_status"),
  platform: () => call<PlatformInfo>("platform"),
  setAutostart: (enabled: boolean) => call<void>("set_autostart", { enabled }),
  listWorkspaces: (roomId: string) => call<WorkspaceSummary[]>("list_workspaces", { roomId }),
  workspaceChoices: (roomId: string) => call<WorkspaceChoices>("workspace_choices", { roomId }),
  createWorkspace: (roomId: string, agentId: string, capability: string, title: string, memberIds: string[]) =>
    call<string>("create_workspace", { roomId, agentId, capability, title, memberIds }),
  workspaceDetail: (roomId: string, workspaceId: string) => call<WorkspaceDetail>("workspace_detail", { roomId, workspaceId }),
  workspaceRequest: (roomId: string, workspaceId: string, body: string) => call<void>("workspace_request", { roomId, workspaceId, body }),
  workspaceCancel: (roomId: string, workspaceId: string, itemId: string) => call<void>("workspace_cancel", { roomId, workspaceId, itemId }),
  workspacePost: (roomId: string, workspaceId: string, body: string, replyTo?: string) => call<void>("workspace_post", { roomId, workspaceId, body, replyTo }),
  workspaceStop: (roomId: string, workspaceId: string, itemId: string) => call<void>("workspace_stop", { roomId, workspaceId, itemId }),
  workspaceResume: (roomId: string, workspaceId: string) => call<void>("workspace_resume", { roomId, workspaceId }),
  workspaceInvite: (roomId: string, workspaceId: string, memberIds: string[]) => call<void>("workspace_invite", { roomId, workspaceId, memberIds }),
  workspaceRemoveMember: (roomId: string, workspaceId: string, memberId: string) => call<void>("workspace_remove_member", { roomId, workspaceId, memberId }),
  workspaceLeave: (roomId: string, workspaceId: string) => call<void>("workspace_leave", { roomId, workspaceId }),
  workspaceFinish: (roomId: string, workspaceId: string) => call<void>("workspace_finish", { roomId, workspaceId }),
  workspaceClose: (roomId: string, workspaceId: string) => call<void>("workspace_close", { roomId, workspaceId }),
  workspacePatch: (roomId: string, artifactId: string) => call<PatchText>("workspace_patch", { roomId, artifactId }),
};

/** Calls `cb` whenever a shared workspace's snapshot changed (`{ roomId, workspaceId, seq }`). */
export function onWorkspaceUpdated(cb: (e: WorkspaceUpdatedEvent) => void): () => void {
  return onEvent("workspace-updated", cb);
}

/** Calls `cb` for each `name` event until the returned function is called. */
export function onEvent<K extends EventName>(name: K, cb: (payload: EventPayloads[K]) => void): () => void {
  const mode = ipcMode();
  if (mode === "mock") return mock.listen(name, cb);
  if (mode === "missing") return () => {};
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
