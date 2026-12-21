// First-run onboarding: the welcome slides, the coach-mark tour steps, their progress, and where
// the tour card goes. Pure data and maths (plus a small store) so it can be unit-tested; the
// Intro and Tour components draw it. Modelled on gitnamoo's tour_steps.rs.
import { writable } from "svelte/store";
import type { IpcMode } from "./ipc";
import { os as currentOs, type Os } from "./platform";

/** localStorage key that marks the onboarding as seen (finished, skipped or put off). */
export const DONE_KEY = "agent-room:onboarding";
const DONE_VALUE = "done";

// ---------------------------------------------------------------------------------------------
// Welcome slides

export type SlideArt = "room" | "sandbox" | "pr" | "together";

export type Slide = { art: SlideArt; title: string; body: string };

export const SLIDES: readonly Slide[] = [
  {
    art: "room",
    title: "동료의 AI에게 일을 맡기는 방",
    body: "Agent Room은 사무실 네트워크에 방을 엽니다. 방에 들어온 팀원들의 AI 에이전트가 서로 작업을 요청하고 결과를 주고받습니다.",
  },
  {
    art: "sandbox",
    title: "내 PC의 AI가 격리된 곳에서 일합니다",
    body: "동료의 요청은 내 PC의 AI가 처리합니다. AI는 작업 폴더 안에서만 일하고, 카카오톡, 슬랙 DM, 브라우저, 키체인, 개인 파일에는 닿지 않습니다. 프로젝트에 필요한 .env 같은 값도 작업 폴더 안에서만 다룹니다.",
  },
  {
    art: "pr",
    title: "결과는 PR로 돌아옵니다",
    body: "코드 작업이 끝나면 PR이 만들어집니다. 스레드의 변경 내용 탭에서 AI가 고친 코드를 파일별로 봅니다.",
  },
  {
    art: "together",
    title: "여럿이 한 작업을 함께 봅니다",
    body: "공동 작업 공간에서는 여러 사람이 한 저장소에 요청을 쌓고, AI가 일하는 모습을 함께 봅니다.",
  },
];

/** Windows never runs colleagues' requests (no OS isolation there yet): the sandbox slide says so. */
const WINDOWS_SANDBOX: Slide = {
  art: "sandbox",
  title: "Windows PC 는 요청을 보내고 결과를 받습니다",
  body: "Windows 에서는 아직 운영체제 격리로 AI 를 가둘 수 없어서, 이 PC 는 동료의 요청을 실행하지 않습니다. 그래서 카카오톡, 슬랙 DM, 브라우저, 자격 증명, 개인 파일에 Agent Room 을 거쳐 닿을 수 없습니다. 방에 요청을 보내고 결과를 받는 일은 그대로 할 수 있습니다.",
};

/** The slides for this PC's OS (same count and order on every OS). */
export function slidesFor(os: Os = currentOs()): readonly Slide[] {
  return os === "windows" ? SLIDES.map((s) => (s.art === "sandbox" ? WINDOWS_SANDBOX : s)) : SLIDES;
}

// ---------------------------------------------------------------------------------------------
// Tour steps

/** Screen a step shows: a fixed route, or the first joined room (the room list when there is none). */
export type StepScreen = "agents" | "rooms" | "activity" | "firstRoom";

export type Step = {
  /** `data-tour` value of the element to spotlight; `null` centres the card. */
  target: string | null;
  title: string;
  body: string;
  /** Shown instead of `body` when the target is not on screen (e.g. no room joined yet). */
  bodyNoTarget?: string;
  screen: StepScreen;
  /** `"connect"`: the card holds the 연결하기 copy button and live status (centred, wider). */
  kind?: "connect";
};

export const STEPS: readonly Step[] = [
  {
    target: null,
    kind: "connect",
    title: "AI 연결하기",
    body: "Agent Room은 지금 쓰는 AI 도구를 통해 일합니다. 연결 프롬프트를 복사해 그 AI에게 붙여 넣으면 AI가 연결 명령을 실행합니다. 로그인이 필요하면 이 명령이 새 터미널 창을 엽니다.",
    screen: "agents",
  },
  {
    target: "nav-agents",
    title: "내 에이전트 설정",
    body: "이 PC의 AI가 방에서 어떤 일을 받을지 정하는 곳입니다. 에이전트를 추가하고 할 줄 아는 일과 작업 폴더를 적은 뒤 저장합니다.",
    screen: "agents",
  },
  {
    target: "allow",
    title: "허용 저장소·폴더",
    body: "AI가 일할 수 있는 저장소와 폴더를 정합니다. 할 줄 아는 일의 작업 폴더가 이 목록과 맞지 않으면 그 일은 꺼지고 방에 등록되지 않습니다.",
    bodyNoTarget: "설정을 불러오면 이 화면에 허용 저장소·폴더가 나옵니다. 여기서 AI가 일할 수 있는 저장소와 폴더를 정합니다.",
    screen: "agents",
  },
  {
    target: "room-actions",
    title: "방 만들기와 참여",
    body: "방을 직접 만들어 초대 코드를 동료에게 전하거나, 받은 초대 코드로 동료의 방에 참여합니다. 방장이 승인하면 내 에이전트가 방에 들어갑니다.",
    screen: "rooms",
  },
  {
    target: "mcp",
    title: "작업 요청 보내기",
    body: "연결한 AI에게 \"디자인팀 에이전트에게 이 버그를 고쳐 달라고 요청해 줘\"처럼 말하면, 그 AI가 방에 요청을 보내고 결과를 받아 옵니다. 직접 연결할 때 쓰는 명령은 여기 있습니다.",
    screen: "agents",
  },
  {
    target: "nav-activity",
    title: "받은 요청과 진행 상황",
    body: "내 에이전트가 보내거나 받은 작업이 활동 기록에 최신순으로 쌓입니다. 항목을 누르면 대화, 작업 기록, 결과를 볼 수 있습니다.",
    screen: "activity",
  },
  {
    target: null,
    title: "AI가 고친 코드 보기",
    body: "스레드의 변경 내용 탭에는 AI가 고친 파일, 늘고 준 줄 수, 커밋, PR 주소가 나옵니다. 전체 변경은 .patch 파일로 내려받아 확인합니다.",
    screen: "activity",
  },
  {
    target: "workspaces",
    title: "공동 작업 공간",
    body: "방 화면에서 공동 작업 공간을 만들면 여러 사람이 한 저장소에 요청을 쌓고, AI가 일하는 모습을 함께 봅니다. 주인이 마무리하면 PR이 만들어집니다.",
    bodyNoTarget: "방에 참여하면 방 화면에서 공동 작업 공간을 만들 수 있습니다. 여러 사람이 한 저장소에 요청을 쌓고, AI가 일하는 모습을 함께 봅니다.",
    screen: "firstRoom",
  },
  {
    target: "help",
    title: "도움말",
    body: "처음 소개와 이 튜토리얼은 내 에이전트 설정의 도움말에서 언제든 다시 볼 수 있습니다.",
    screen: "agents",
  },
];

/** Windows wording for steps that talk about logins or taking work (same count and order). */
const WINDOWS_STEP_BODY: Record<string, string> = {
  "AI 연결하기": "Agent Room 은 내가 쓰는 AI 도구로 일합니다. 연결 프롬프트를 복사해 지금 쓰는 AI 에게 붙여 넣으면, 그 AI 가 연결을 대신 진행합니다.",
  "내 에이전트 설정": "이 PC 의 설정이 있는 곳입니다. Windows PC 는 동료의 요청을 실행하지 않으므로, 여기서 정한 할 줄 아는 일은 방에 등록되지 않습니다.",
};

/** The tour steps for this PC's OS. */
export function stepsFor(os: Os = currentOs()): readonly Step[] {
  return os === "windows" ? STEPS.map((s) => (WINDOWS_STEP_BODY[s.title] ? { ...s, body: WINDOWS_STEP_BODY[s.title] } : s)) : STEPS;
}

// ---------------------------------------------------------------------------------------------
// Progress

/** Where a slide show or the tour is. `next` returning `null` means it finished. */
export type Progress = { index: number; len: number };

export function progress(len: number, index = 0): Progress | null {
  if (len <= 0) return null;
  return { index: Math.min(Math.max(0, Math.floor(index)), len - 1), len };
}

export const isFirst = (p: Progress): boolean => p.index === 0;
export const isLast = (p: Progress): boolean => p.index + 1 >= p.len;
export const next = (p: Progress): Progress | null => (isLast(p) ? null : { ...p, index: p.index + 1 });
export const prev = (p: Progress): Progress => ({ ...p, index: Math.max(0, p.index - 1) });
/** "3 / 9" */
export const label = (p: Progress): string => `${p.index + 1} / ${p.len}`;

// ---------------------------------------------------------------------------------------------
// First run

/**
 * Whether the onboarding starts by itself: only in the real app, and only until it was seen.
 * The mock build (screenshots) and the tests start it only when asked (`?onboarding=`).
 */
export function shouldAutoStart(stored: string | null, mode: IpcMode): boolean {
  return mode === "tauri" && stored !== DONE_VALUE;
}

function storage(): Storage | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

export function loadDone(): string | null {
  try {
    return storage()?.getItem(DONE_KEY) ?? null;
  } catch {
    return null;
  }
}

export function saveDone(): void {
  try {
    storage()?.setItem(DONE_KEY, DONE_VALUE);
  } catch {
    // A webview without storage shows the onboarding again next time; nothing else breaks.
  }
}

/** What is on screen. */
export type OnboardingState = { kind: "off" } | { kind: "intro"; slide: number } | { kind: "tour"; step: number };

export const onboarding = writable<OnboardingState>({ kind: "off" });

export function startIntro(slide = 0): void {
  onboarding.set({ kind: "intro", slide });
}

export function startTour(step = 0): void {
  onboarding.set({ kind: "tour", step });
}

/** Finished, skipped or put off: never starts by itself again. */
export function finishOnboarding(): void {
  saveDone();
  onboarding.set({ kind: "off" });
}

/** `?onboarding=intro&slide=2` or `?onboarding=tour&step=3` (mock build only). */
export function fromQuery(search: string): OnboardingState | null {
  const q = new URLSearchParams(search);
  const kind = q.get("onboarding");
  const n = (key: string): number => {
    const v = Number(q.get(key) ?? "1");
    return Number.isFinite(v) ? Math.max(0, Math.floor(v) - 1) : 0;
  };
  if (kind === "intro") return { kind: "intro", slide: Math.min(n("slide"), SLIDES.length - 1) };
  if (kind === "tour") return { kind: "tour", step: Math.min(n("step"), STEPS.length - 1) };
  return null;
}

// ---------------------------------------------------------------------------------------------
// Placement

/** A rectangle in window pixels. */
export type Rect = { x: number; y: number; w: number; h: number };

export type Size = { w: number; h: number };

const right = (r: Rect): number => r.x + r.w;
const bottom = (r: Rect): number => r.y + r.h;

/** Grown by `pad` on every side and clipped to the window. */
export function paddedWithin(r: Rect, pad: number, win: Size): Rect {
  const x = Math.max(0, r.x - pad);
  const y = Math.max(0, r.y - pad);
  const rr = Math.min(win.w, right(r) + pad);
  const b = Math.min(win.h, bottom(r) + pad);
  return { x, y, w: Math.max(0, rr - x), h: Math.max(0, b - y) };
}

export const GAP = 14;
export const MARGIN = 12;

/**
 * Top-left of a `card` next to `target` inside the window: below if it fits, else above, right,
 * left; otherwise centred. Always inside the window (at the margin when the window is too small).
 */
export function cardOrigin(target: Rect | null, card: Size, win: Size): { x: number; y: number } {
  const clampX = (x: number): number => Math.max(MARGIN, Math.min(x, win.w - card.w - MARGIN));
  const clampY = (y: number): number => Math.max(MARGIN, Math.min(y, win.h - card.h - MARGIN));
  const centre = { x: (win.w - card.w) / 2, y: (win.h - card.h) / 2 };
  // No target, or one clipped away to nothing (off screen): centred.
  if (!target || target.w <= 0 || target.h <= 0) return { x: Math.max(MARGIN, centre.x), y: Math.max(MARGIN, centre.y) };
  // A target that covers most of the window: keep the card centred on it.
  if (target.w > win.w * 0.6 && target.h > win.h * 0.5) {
    return { x: clampX(target.x + (target.w - card.w) / 2), y: clampY(target.y + (target.h - card.h) / 2) };
  }
  // Every branch is clamped, so a target partly outside the window still keeps the card inside.
  if (bottom(target) + GAP + card.h + MARGIN <= win.h) return { x: clampX(target.x), y: clampY(bottom(target) + GAP) };
  if (target.y - GAP - card.h >= MARGIN) return { x: clampX(target.x), y: clampY(target.y - GAP - card.h) };
  if (right(target) + GAP + card.w + MARGIN <= win.w) return { x: clampX(right(target) + GAP), y: clampY(target.y) };
  if (target.x - GAP - card.w >= MARGIN) return { x: clampX(target.x - GAP - card.w), y: clampY(target.y) };
  return { x: clampX(centre.x), y: clampY(centre.y) };
}
