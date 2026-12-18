// Reading helpers for the thread screen: the changes summary the runner writes (spec §12.4.1),
// work-log grouping, times and durations.
import type { StepDto, ThreadDetail } from "./types";

/** A file a task produced, when the thread carries them (not part of the appcore DTO yet). */
export interface ThreadAttachment {
  id: string;
  name?: string;
}

/** `ThreadDetail` plus the optional attachment list the result tab can show. */
export type ThreadView = ThreadDetail & { attachments?: ThreadAttachment[] };

export type FileStatus = "추가" | "수정" | "삭제" | "이름 변경";

export interface ChangedFile {
  status: FileStatus;
  path: string;
  /** `[added, removed]`; `null` for a binary file. */
  lines: [number, number] | null;
}

export interface ParsedChanges {
  fileCount: number;
  added: number;
  removed: number;
  /** `null` when the change was not committed. */
  commitCount: number | null;
  files: ChangedFile[];
  /** Files beyond the listed ones ("외 N개"). */
  moreFiles: number;
  commits: { hash: string; subject: string }[];
  moreCommits: number;
  /** Lines about uncommitted work, new files left out, a cut or failed diff. */
  notes: string[];
}

const HEAD = /^변경 내용: 파일 (\d+)개, \+(\d+) [−-](\d+)(?:, 커밋 (\d+)개| \(커밋되지 않음\))?/;
const FILE = /^- (추가|수정|삭제|이름 변경) (.+) \((?:\+(\d+) [−-](\d+)|바이너리)\)$/;
const MORE = /^- 외 (\d+)개$/;
const COMMIT = /^- ([0-9a-f]{4,40}) (.*)$/;

/** Reads the runner's summary text; `null` when it is not in that shape (show it as text). */
export function parseChanges(summary: string): ParsedChanges | null {
  const lines = summary.split("\n").map((l) => l.trimEnd());
  const head = HEAD.exec(lines[0] ?? "");
  if (!head) return null;
  const out: ParsedChanges = {
    fileCount: Number(head[1]),
    added: Number(head[2]),
    removed: Number(head[3]),
    commitCount: head[4] === undefined ? null : Number(head[4]),
    files: [],
    moreFiles: 0,
    commits: [],
    moreCommits: 0,
    notes: [],
  };
  let inCommits = false;
  for (const line of lines.slice(1)) {
    if (line === "") continue;
    if (line === "커밋:") {
      inCommits = true;
      continue;
    }
    const more = MORE.exec(line);
    if (more) {
      if (inCommits) out.moreCommits = Number(more[1]);
      else out.moreFiles = Number(more[1]);
      continue;
    }
    if (!inCommits) {
      const f = FILE.exec(line);
      if (f) {
        out.files.push({ status: f[1] as FileStatus, path: f[2], lines: f[3] === undefined ? null : [Number(f[3]), Number(f[4])] });
        continue;
      }
    } else {
      const c = COMMIT.exec(line);
      if (c) {
        out.commits.push({ hash: c[1], subject: c[2] });
        continue;
      }
    }
    inCommits = false;
    // The download button stands for the "전체 diff: 결과물 …" line; keep only what it adds.
    if (line.startsWith("전체 diff: 결과물 ")) {
      if (line.includes("잘랐습니다")) out.notes.push("전체 diff 가 커서 뒷부분을 잘랐습니다.");
      continue;
    }
    out.notes.push(line);
  }
  return out;
}

/** The first pull-request address in the given texts. */
export function findPrLink(...texts: (string | null | undefined)[]): string | null {
  for (const t of texts) {
    const m = t?.match(/https?:\/\/[^\s)>"']+\/(?:pull|pull-requests|merge_requests)\/\d+/);
    if (m) return m[0];
  }
  return null;
}

/** `{m}분 {s}초`, with hours when it took an hour or more. */
export function elapsedText(ms: number): string {
  const total = Math.max(0, Math.round(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  return h > 0 ? `${h}시간 ${m}분 ${s}초` : `${m}분 ${s}초`;
}

const two = (n: number) => String(n).padStart(2, "0");

/** `14:05` in local time. */
export function clock(at: number): string {
  const d = new Date(at);
  return `${two(d.getHours())}:${two(d.getMinutes())}`;
}

/** `14:05:09` in local time. */
export function clockSeconds(at: number): string {
  const d = new Date(at);
  return `${clock(at)}:${two(d.getSeconds())}`;
}

/** `12월 18일 14:05`. */
export function dateTime(at: number): string {
  const d = new Date(at);
  return `${d.getMonth() + 1}월 ${d.getDate()}일 ${clock(at)}`;
}

export type StepKind = StepDto["kind"];

export const STEP_LABEL: Record<StepKind, string> = {
  read: "읽은 파일",
  edit: "고친 파일",
  command: "실행한 명령",
  note: "기타",
};

export interface StepGroup {
  kind: StepKind;
  steps: StepDto[];
}

/** Consecutive steps of one kind form a group, so a long log reads as a few phases. */
export function groupSteps(steps: StepDto[]): StepGroup[] {
  const groups: StepGroup[] = [];
  for (const s of steps) {
    const last = groups[groups.length - 1];
    if (last && last.kind === s.kind) last.steps.push(s);
    else groups.push({ kind: s.kind, steps: [s] });
  }
  return groups;
}

/** Splits a path into its folder (with the trailing `/`) and its last part. */
export function splitPath(path: string): [string, string] {
  const i = path.lastIndexOf("/", path.length - 2);
  return i < 0 ? ["", path] : [path.slice(0, i + 1), path.slice(i + 1)];
}

const IMAGE_EXT = /\.(png|jpe?g|gif|webp)$/i;

/** Whether an attachment is worth asking a preview for (no name: ask and see). */
export function mayBeImage(a: ThreadAttachment): boolean {
  return a.name === undefined || IMAGE_EXT.test(a.name);
}
