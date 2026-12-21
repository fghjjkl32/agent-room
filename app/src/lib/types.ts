// Mirrors of the appcore DTOs (crates/appcore/src/dto.rs); field names are camelCase on the wire.

export type Connected = "online" | "offline" | "connecting";
export type Autonomy = "A" | "B" | "C";
export type TaskState = "queued" | "claimed" | "done" | "failed" | "paused";
export type NetHint = "create" | "join" | "connect_failed";

export interface RoomSummary {
  roomId: string;
  name: string;
  isHost: boolean;
  connected: Connected;
  memberCount: number;
  pendingCount: number;
}

export interface MemberDto {
  id: string;
  name: string;
  status: "pending" | "approved";
  online: boolean;
}

export interface CapabilityDto {
  name: string;
  kind: "code" | "lending";
  repo: string | null;
}

export interface AgentDto {
  id: string;
  name: string;
  memberName: string;
  runtime: string;
  status: "online" | "busy" | "offline";
  capabilities: CapabilityDto[];
}

export interface PendingDto {
  memberId: string;
  name: string;
}

export interface RoomDetail {
  summary: RoomSummary;
  roomMax: Autonomy;
  scopeRules: string[];
  members: MemberDto[];
  agents: AgentDto[];
  pending: PendingDto[];
}

export interface DiscoveredRoomDto {
  name: string;
  addr: string;
  port: number;
}

export interface CreatedRoom {
  room: RoomSummary;
  invite: string;
}

export interface JoinTicket {
  joinId: string;
  roomName: string;
  memberId: string;
}

export interface JoinProgress {
  joinId: string;
  stage: "waiting" | "retrying" | "approved" | "rejected" | "failed";
  message: string;
}

export interface TaskRow {
  id: string;
  from: string;
  target: string;
  kind: string;
  bodyFirstLine: string;
  state: TaskState;
  createdAt: number;
  needsHuman: boolean;
}

export interface MessageDto {
  id: string;
  fromName: string;
  kind: "request" | "question" | "answer" | "result" | "failure" | "system";
  label: string;
  body: string;
  needsHuman: boolean;
  answeredBy: "ai" | "human" | null;
  at: number;
}

export interface StepDto {
  at: number;
  kind: "read" | "edit" | "command" | "note";
  text: string;
}

export interface ChangesDto {
  summary: string;
  patchArtifactId: string | null;
}

/** A file the task's claimer uploaded for it (result tab). */
export interface ResultArtifact {
  id: string;
  name: string;
  size: number;
  /** `patch` is the full diff the changes tab names; `image` is judged by file name only. */
  kind: "patch" | "image" | "file";
}

export interface ThreadDetail {
  task: TaskRow;
  autonomy: string;
  result: string | null;
  messages: MessageDto[];
  steps: StepDto[];
  changes: ChangesDto | null;
  /** Oldest first. */
  artifacts: ResultArtifact[];
  usage: string | null;
  elapsedMs: number | null;
  paused: boolean;
  waitingHumanQuestionId: string | null;
}

export interface ArtifactPreview {
  mime: string;
  dataBase64: string;
}

export interface ActivityRow {
  roomId: string;
  roomName: string;
  direction: "sent" | "received";
  task: TaskRow;
}

/** A joined room that did not answer the activity log in time. */
export interface UnreachableRoom {
  roomId: string;
  roomName: string;
}

export interface ActivityReport {
  rows: ActivityRow[];
  unreachable: UnreachableRoom[];
}

export interface CapabilitySettings {
  name: string;
  workdir: string;
  kind: "code" | "lending";
  autonomy: Autonomy;
  dailyLimit: number;
  maxConcurrent: number;
  maxMinutes: number;
}

export interface AgentSettingsAgent {
  name: string;
  runtime: string;
  commandTemplate: string | null;
  capabilities: CapabilitySettings[];
}

export interface AgentSettings {
  allow: string[];
  privacy: string;
  agents: AgentSettingsAgent[];
}

export interface SaveResult {
  warnings: string[];
}

export interface AppStatus {
  hostedCount: number;
  serveRunning: boolean;
  serveLines: string[];
  autostart: boolean;
}

/** Where a built-in AI command resolves for runs; `path` null when not found. */
export interface DetectedCommand {
  name: "claude" | "codex";
  path: string | null;
}

/** One AI tool in the 연결하기 card (crates/appcore/src/setup.rs). */
export interface AgentSetup {
  id: "claude" | "codex" | "gemini";
  label: string;
  path: string | null;
  mcp: "registered" | "outdated" | "missing";
  runner: "ready" | "needs_login" | "not_supported" | "os_unsupported";
}

/** The OS the app runs on (`platform` command). */
export interface PlatformInfo {
  os: "macos" | "windows" | "linux";
}

/** 연결하기 status. Never carries a token. */
export interface SetupStatus {
  agents: AgentSetup[];
  tokenSaved: boolean;
  mcpUrl: string;
  cliPath: string | null;
  bundledCli: string | null;
  cliLinked: boolean;
  linkPath: string;
}

/** A git repository in this PC's development folders (crates/appcore/src/repos.rs). */
export interface LocalRepo {
  /** `~/development/web` form. */
  path: string;
  /** `github.com/team/web`. */
  remote: string | null;
}

export interface RepoScan {
  home: string;
  roots: string[];
  repos: LocalRepo[];
  truncated: boolean;
}

export interface ClaudeTokenStatus {
  saved: boolean;
}

/** Every command fails with this; `message` is shown as is. */
export interface AppError {
  code: "connect_failed" | "error";
  message: string;
}

/** A member of a shared workspace. */
export interface WsMemberDto {
  memberId: string;
  name: string;
  role: "owner" | "participant";
  online: boolean;
}

export type WsItemState = "queued" | "running" | "done" | "failed" | "cancelled" | "stopped";

export interface WsItemDto {
  id: string;
  requesterName: string;
  requesterId: string;
  body: string;
  state: WsItemState;
  createdAt: number;
  startedAt: number | null;
  endedAt: number | null;
  result: string | null;
}

export interface WsMessageDto {
  id: string;
  kind: "chat" | "request" | "question" | "answer" | "result" | "failure" | "system";
  authorName: string;
  authorId: string | null;
  itemId: string | null;
  replyTo: string | null;
  body: string;
  answered: boolean;
  at: number;
}

export interface WsFileDto {
  path: string;
  status: "added" | "modified" | "deleted" | "renamed";
  added: number | null;
  removed: number | null;
}

export interface WsCommitDto {
  sha: string;
  subject: string;
}

export interface WsChangesDto {
  files: WsFileDto[];
  filesOmitted: number;
  totalAdded: number;
  totalRemoved: number;
  commits: WsCommitDto[];
  patchArtifactId: string | null;
  patchTruncated: boolean;
  patchError: string | null;
  afterItem: string;
  at: number;
}

export type WorkspacePhase = "idle" | "queued" | "running" | "waiting_answer" | "finishing" | "finished" | "closed";

export interface WorkspaceView {
  id: string;
  seq: number;
  title: string;
  phase: WorkspacePhase;
  state: "open" | "finishing" | "finished" | "closed";
  owner: WsMemberDto;
  members: WsMemberDto[];
  agentName: string;
  capability: string;
  repo: string | null;
  folderName: string;
  branch: string;
  current: WsItemDto | null;
  queue: WsItemDto[];
  history: WsItemDto[];
  steps: StepDto[];
  stepsTruncated: boolean;
  conversation: WsMessageDto[];
  conversationTruncated: boolean;
  changes: WsChangesDto | null;
  prUrl: string | null;
  endNote: string | null;
  openQuestionId: string | null;
  /** The current item's thread reached its message cap; the owner presses 이어 가기. */
  paused: boolean;
}

/** Who is looking: the only values that differ between participants. */
export interface WorkspaceViewer {
  memberId: string;
  isOwner: boolean;
}

export interface WorkspaceDetail {
  view: WorkspaceView;
  viewer: WorkspaceViewer;
}

export interface WorkspaceSummary {
  id: string;
  title: string;
  ownerName: string;
  phase: WorkspacePhase;
  seq: number;
  memberCount: number;
  queueLen: number;
  createdAt: number;
}

export interface WsCapabilityChoice {
  agentId: string;
  agentName: string;
  capability: string;
  folderName: string;
}

export interface WsMemberChoice {
  memberId: string;
  name: string;
}

export interface WorkspaceChoices {
  capabilities: WsCapabilityChoice[];
  members: WsMemberChoice[];
}

export interface PatchText {
  text: string;
  truncated: boolean;
}

/** The shell's `workspace-updated` event: the workspace's snapshot reached `seq`. */
export interface WorkspaceUpdatedEvent {
  roomId: string;
  workspaceId: string;
  seq: number;
}

export interface EventPayloads {
  "rooms-changed": null;
  "join-progress": JoinProgress;
  "member-pending": { roomId: string; memberId: string; name: string };
  "thread-updated": { roomId: string; taskId: string };
  "serve-line": string;
  "workspace-updated": WorkspaceUpdatedEvent;
  navigate: { route: string };
  /** The Claude run token appeared or went away (saved outside the screen, e.g. by the CLI). */
  "setup-changed": null;
}

export type EventName = keyof EventPayloads;
