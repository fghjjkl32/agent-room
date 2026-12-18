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

export interface ClaudeTokenStatus {
  saved: boolean;
}

/** Every command fails with this; `message` is shown as is. */
export interface AppError {
  code: "connect_failed" | "error";
  message: string;
}

export interface EventPayloads {
  "rooms-changed": null;
  "join-progress": JoinProgress;
  "member-pending": { roomId: string; memberId: string; name: string };
  "thread-updated": { roomId: string; taskId: string };
  "serve-line": string;
  navigate: { route: string };
}

export type EventName = keyof EventPayloads;
