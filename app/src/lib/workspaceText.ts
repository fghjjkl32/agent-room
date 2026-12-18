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
