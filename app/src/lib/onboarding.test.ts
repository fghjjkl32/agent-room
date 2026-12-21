import { afterEach, describe, expect, it } from "vitest";
import { get } from "svelte/store";
import {
  slidesFor,
  stepsFor,
  cardOrigin,
  DONE_KEY,
  finishOnboarding,
  fromQuery,
  GAP,
  isFirst,
  isLast,
  label,
  loadDone,
  MARGIN,
  next,
  onboarding,
  paddedWithin,
  prev,
  progress,
  shouldAutoStart,
  SLIDES,
  startTour,
  STEPS,
  type Rect,
} from "./onboarding";

describe("slides and steps", () => {
  it("has a short intro and a tour over the first-use path", () => {
    expect(SLIDES.length).toBeGreaterThanOrEqual(3);
    expect(SLIDES.length).toBeLessThanOrEqual(5);
    const titles = STEPS.map((s) => s.title);
    // Connecting comes first: nothing works without it.
    expect(titles[0]).toBe("AI 연결하기");
    expect(STEPS[0].kind).toBe("connect");
    expect(titles[1]).toBe("내 에이전트 설정");
    expect(titles.at(-1)).toBe("도움말");
    for (const t of ["방 만들기와 참여", "허용 저장소·폴더", "작업 요청 보내기", "받은 요청과 진행 상황", "AI가 고친 코드 보기", "공동 작업 공간"]) {
      expect(titles).toContain(t);
    }
    // Every card is short, and no text carries an emoji.
    const emoji = /\p{Extended_Pictographic}/u;
    for (const s of [...STEPS.map((x) => [x.title, x.body, x.bodyNoTarget ?? ""]), ...SLIDES.map((x) => [x.title, x.body])].flat()) {
      expect(s.length).toBeLessThan(160);
      expect(emoji.test(s)).toBe(false);
    }
    // A step on a screen that may not exist yet explains itself without the target.
    expect(STEPS.filter((s) => s.screen === "firstRoom").every((s) => s.bodyNoTarget)).toBe(true);
  });
});

describe("slides and steps per OS", () => {
  it("macOS keeps the sandbox slide; Windows says this PC only sends requests", () => {
    expect(slidesFor("macos")).toBe(SLIDES);
    expect(stepsFor("macos")).toBe(STEPS);
    const win = slidesFor("windows");
    expect(win.map((x) => x.art)).toEqual(SLIDES.map((x) => x.art));
    const sandbox = win.find((x) => x.art === "sandbox")!;
    expect(sandbox.title).toBe("Windows PC 는 요청을 보내고 결과를 받습니다");
    expect(sandbox.body).toContain("동료의 요청을 실행하지 않습니다");
    expect(sandbox.body).not.toContain("키체인");
    const steps = stepsFor("windows");
    expect(steps.map((x) => x.title)).toEqual(STEPS.map((x) => x.title));
    expect(steps[0].body).not.toContain("로그인");
    expect(steps[1].body).toContain("동료의 요청을 실행하지 않으므로");
  });
});

describe("progress", () => {
  it("moves and finishes", () => {
    expect(progress(0)).toBeNull();
    const p = progress(3)!;
    expect(isFirst(p)).toBe(true);
    expect(prev(p)).toEqual(p);
    expect(label(p)).toBe("1 / 3");
    const p2 = next(p)!;
    expect(p2.index).toBe(1);
    expect(prev(p2)).toEqual(p);
    const p3 = next(p2)!;
    expect(isLast(p3)).toBe(true);
    expect(label(p3)).toBe("3 / 3");
    expect(next(p3)).toBeNull();
    // Out-of-range starts are clamped.
    expect(progress(3, 9)!.index).toBe(2);
    expect(progress(3, -2)!.index).toBe(0);
  });
});

describe("first run", () => {
  afterEach(() => localStorage.removeItem(DONE_KEY));
  it("starts by itself once, and only in the real app", () => {
    expect(shouldAutoStart(null, "tauri")).toBe(true);
    expect(shouldAutoStart("done", "tauri")).toBe(false);
    expect(shouldAutoStart("something-else", "tauri")).toBe(true);
    expect(shouldAutoStart(null, "mock")).toBe(false);
    expect(shouldAutoStart(null, "missing")).toBe(false);
  });
  it("remembers that it was seen", () => {
    expect(loadDone()).toBeNull();
    startTour(2);
    expect(get(onboarding)).toEqual({ kind: "tour", step: 2 });
    finishOnboarding();
    expect(get(onboarding)).toEqual({ kind: "off" });
    expect(loadDone()).toBe("done");
    expect(shouldAutoStart(loadDone(), "tauri")).toBe(false);
  });
  it("reads the forcing query of the mock build", () => {
    expect(fromQuery("")).toBeNull();
    expect(fromQuery("?onboarding=intro")).toEqual({ kind: "intro", slide: 0 });
    expect(fromQuery("?onboarding=intro&slide=3")).toEqual({ kind: "intro", slide: 2 });
    expect(fromQuery("?onboarding=tour&step=4")).toEqual({ kind: "tour", step: 3 });
    expect(fromQuery("?onboarding=tour&step=99")).toEqual({ kind: "tour", step: STEPS.length - 1 });
    expect(fromQuery("?onboarding=tour&step=x")).toEqual({ kind: "tour", step: 0 });
    expect(fromQuery("?onboarding=nope")).toBeNull();
  });
});

describe("card placement", () => {
  const win = { w: 1100, h: 720 };
  const card = { w: 360, h: 220 };
  const inside = ({ x, y }: { x: number; y: number }): boolean => x >= 0 && y >= 0 && x + card.w <= win.w && y + card.h <= win.h;

  it("goes below, above, right or left of the target and stays inside", () => {
    // A row near the top: below it.
    const top: Rect = { x: 300, y: 40, w: 400, h: 44 };
    expect(cardOrigin(top, card, win)).toEqual({ x: 300, y: 84 + GAP });
    // Something at the right edge: pulled back inside, still below.
    const corner: Rect = { x: 1060, y: 6, w: 30, h: 26 };
    const o = cardOrigin(corner, card, win);
    expect(inside(o)).toBe(true);
    expect(o.y).toBeGreaterThan(32);
    // Something at the bottom: above it.
    const low: Rect = { x: 100, y: 620, w: 200, h: 60 };
    expect(cardOrigin(low, card, win).y).toBe(620 - GAP - card.h);
    // The tall sidebar: to its right.
    const tall: Rect = { x: 0, y: 40, w: 232, h: 660 };
    const t = cardOrigin(tall, card, win);
    expect(t.x).toBe(232 + GAP);
    expect(inside(t)).toBe(true);
    // A target that covers most of the window: centred on it, inside.
    expect(inside(cardOrigin({ x: 232, y: 0, w: 868, h: 720 }, card, win))).toBe(true);
    // No target: centred.
    expect(cardOrigin(null, card, win)).toEqual({ x: (1100 - 360) / 2, y: (720 - 220) / 2 });
    // A tiny window keeps the card at the margin.
    expect(cardOrigin(top, card, { w: 300, h: 200 })).toEqual({ x: MARGIN, y: MARGIN });
  });

  it("pads the spotlight and clips it to the window", () => {
    expect(paddedWithin({ x: 2, y: 2, w: 10, h: 10 }, 6, { w: 100, h: 100 })).toEqual({ x: 0, y: 0, w: 18, h: 18 });
    const r = paddedWithin({ x: 90, y: 90, w: 10, h: 10 }, 6, { w: 100, h: 100 });
    expect(r.x + r.w).toBe(100);
    expect(r.y + r.h).toBe(100);
  });
});

describe("card placement off screen", () => {
  it("centres the card for a target clipped away and clamps a target below the window", () => {
    const win = { w: 1100, h: 720 };
    const card = { w: 380, h: 220 };
    expect(cardOrigin({ x: 300, y: 720, w: 500, h: 0 }, card, win)).toEqual({ x: (1100 - 380) / 2, y: (720 - 220) / 2 });
    const o = cardOrigin({ x: 300, y: 900, w: 500, h: 80 }, card, win);
    expect(o.y + card.h).toBeLessThanOrEqual(win.h);
    expect(o.y).toBeGreaterThanOrEqual(0);
  });
});
