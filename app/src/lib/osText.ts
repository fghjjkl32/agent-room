// Hints and examples that differ between macOS and Windows: autostart, the privacy note, folder
// examples in rule fields, and the name of the OS password store. Pure so both variants are tested.
import { os as currentOs, type Os } from "./platform";

/** 로그인 시 자동 실행. */
export function autostartHint(os: Os = currentOs()): string {
  return os === "windows" ? "Windows 에 로그인하면 Agent Room 이 알림 영역(작업 표시줄 오른쪽)에서 바로 시작합니다." : "맥에 로그인하면 Agent Room이 메뉴 막대에서 자동으로 시작합니다.";
}

/** 안전 안내 → 개인 정보. Windows never runs colleagues' requests (no OS isolation there yet). */
export function privacyNote(os: Os = currentOs()): string {
  return os === "windows"
    ? "이 Windows PC 는 동료의 요청을 실행하지 않습니다. Windows 에서는 아직 운영체제 격리로 AI 를 가둘 수 없어서, 다른 사람의 요청으로 AI 를 돌리지 않습니다. 그래서 메신저 대화, 메일, 브라우저 데이터, 자격 증명 관리자, 개인 문서 같은 PC 주인의 개인 정보에 Agent Room 을 거쳐 닿을 수 없습니다. 방에 요청을 보내고 결과를 받는 일은 그대로 할 수 있습니다."
    : "메신저 대화, 메일, 브라우저 데이터, 키체인, 사진, 개인 문서, 연락처·캘린더 같은 PC 주인의 개인 정보는 어떤 요청으로도 이 PC 밖으로 나가지 않습니다. 러너가 실행하는 AI는 운영체제가 격리한 환경에서 돌아가므로 이 위치를 읽을 수 없습니다.";
}

/** Shown on top of 내 에이전트 설정 on Windows only: what is set here does not take work yet. */
export function sendOnlyNotice(os: Os = currentOs()): string | null {
  return os === "windows" ? "이 Windows PC 는 방에 요청을 보내고 결과를 받을 수 있지만, 동료의 요청은 실행하지 않습니다. 여기서 정한 할 줄 아는 일은 방에 등록되지 않습니다." : null;
}

/** The OS password store, as people know it. */
export function credentialStore(os: Os = currentOs()): string {
  return os === "windows" ? "자격 증명" : "키체인";
}

/** Example folders for rule and work folder fields. */
export function folderExample(kind: "dev" | "work" | "workWeb" | "devWeb", os: Os = currentOs()): string {
  const mac = { dev: "~/development", work: "~/work", workWeb: "~/work/web", devWeb: "~/development/web" };
  const win = { dev: "C:\\Users\\me\\dev", work: "C:\\Users\\me\\work", workWeb: "C:\\Users\\me\\work\\web", devWeb: "C:\\Users\\me\\dev\\web" };
  return (os === "windows" ? win : mac)[kind];
}

/** How a folder rule is written, for the hints under rule fields: `(~/… 또는 /…)`. */
export function folderForms(os: Os = currentOs()): string {
  return os === "windows" ? "C:\\… 또는 ~/…" : "~/… 또는 /…";
}
