// Fixed copy for shared workspaces (spec §9.3).
import type { WorkspacePhase } from "./types";

/** The badge text of a phase; `idle` reads `비어 있음` while nothing was ever requested. */
export function phaseLabel(phase: WorkspacePhase, hasItems = true): string {
  switch (phase) {
    case "idle":
      return hasItems ? "대기 없음" : "비어 있음";
    case "queued":
      return "대기 중";
    case "running":
      return "작업 중";
    case "waiting_answer":
      return "질문 대기";
    case "finishing":
      return "마무리 중";
    default:
      return "종료됨";
  }
}

/** A workspace that still takes requests or is being finished. */
export function isOpenPhase(phase: WorkspacePhase): boolean {
  return phase !== "finished" && phase !== "closed";
}

export const NO_CODE_CAPABILITY = "코드 작업을 등록해야 만들 수 있습니다.";

export type DiffLineKind = "hunk" | "add" | "del" | "ctx";
export interface DiffFile {
  path: string;
  lines: { kind: DiffLineKind; text: string }[];
}

/** A unified patch split by file: each file's hunks, with `+`/`-` lines marked (headers dropped). */
export function splitPatch(text: string): DiffFile[] {
  const files: DiffFile[] = [];
  let cur: DiffFile | null = null;
  let inHunk = false;
  for (const line of text.split("\n")) {
    if (line.startsWith("diff --git ")) {
      const m = / b\/(.+)$/.exec(line);
      cur = { path: m ? m[1] : line.slice(11), lines: [] };
      files.push(cur);
      inHunk = false;
      continue;
    }
    if (!cur) continue;
    if (!inHunk && line.startsWith("+++ ")) {
      // A deleted file's new side is /dev/null: keep the path from the `diff --git` line.
      if (line !== "+++ /dev/null") cur.path = line.slice(4).replace(/^b\//, "");
      continue;
    }
    if (line.startsWith("@@")) {
      inHunk = true;
      cur.lines.push({ kind: "hunk", text: line });
    } else if (inHunk && line.startsWith("+")) cur.lines.push({ kind: "add", text: line });
    else if (inHunk && line.startsWith("-")) cur.lines.push({ kind: "del", text: line });
    else if (inHunk && line.startsWith(" ")) cur.lines.push({ kind: "ctx", text: line });
  }
  return files;
}
