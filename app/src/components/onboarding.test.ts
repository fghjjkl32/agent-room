import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { get } from "svelte/store";
import { afterEach, describe, expect, it } from "vitest";
import App from "../App.svelte";
import { DONE_KEY, onboarding, SLIDES, startIntro, startTour, STEPS } from "../lib/onboarding";
import * as mock from "../lib/mock";
import { navigate, route } from "../lib/router";

afterEach(() => {
  cleanup();
  mock.reset();
  onboarding.set({ kind: "off" });
  localStorage.removeItem(DONE_KEY);
  navigate({ name: "rooms" });
});

describe("first-run onboarding", () => {
  it("does not start by itself outside the real app", () => {
    render(App);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("walks the welcome slides into the tour", async () => {
    render(App);
    startIntro();
    const dialog = await screen.findByRole("dialog", { name: SLIDES[0].title });
    expect(dialog.textContent).toContain(`1 / ${SLIDES.length}`);
    expect(screen.queryByRole("button", { name: "이전" })).toBeNull();
    for (let i = 1; i < SLIDES.length; i++) {
      await fireEvent.click(screen.getByRole("button", { name: "다음" }));
      expect(await screen.findByRole("dialog", { name: SLIDES[i].title })).toBeTruthy();
    }
    // The last slide offers the tour, or later.
    expect(screen.queryByRole("button", { name: "다음" })).toBeNull();
    expect(screen.getByRole("button", { name: "나중에" })).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: "튜토리얼 시작" }));
    expect(await screen.findByRole("dialog", { name: STEPS[0].title })).toBeTruthy();
    expect(get(onboarding)).toEqual({ kind: "tour", step: 0 });
    // The first step shows the agent settings screen.
    await waitFor(() => expect(get(route)).toEqual({ name: "agents" }));
  });

  it("moves with the keyboard and the arrow keys, and Esc skips for good", async () => {
    render(App);
    startIntro();
    await screen.findByRole("dialog", { name: SLIDES[0].title });
    await fireEvent.keyDown(window, { key: "ArrowRight" });
    expect(await screen.findByRole("dialog", { name: SLIDES[1].title })).toBeTruthy();
    await fireEvent.keyDown(window, { key: "ArrowLeft" });
    expect(await screen.findByRole("dialog", { name: SLIDES[0].title })).toBeTruthy();
    await fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(localStorage.getItem(DONE_KEY)).toBe("done");
  });

  it("tour steps switch screens, count, and finish on the last step", async () => {
    render(App);
    startTour();
    const card = await screen.findByRole("dialog", { name: STEPS[0].title });
    expect(card.textContent).toContain(`1 / ${STEPS.length}`);
    // The first step is 연결하기: 다음 waits until an AI tool is connected.
    expect(await within(card).findByText("아직 연결되지 않았습니다")).toBeTruthy();
    expect((within(card).getByRole("button", { name: "다음" }) as HTMLButtonElement).disabled).toBe(true);
    await fireEvent.keyDown(window, { key: "ArrowRight" });
    expect(screen.getByRole("dialog", { name: STEPS[0].title })).toBeTruthy();
    expect(within(card).getByRole("button", { name: "연결 프롬프트 복사" })).toBeTruthy();
    // The pasted prompt did its work (mock): the status turns and the tour may go on.
    mock.simulateConnect();
    expect(await within(card).findByText("연결 확인됨: Claude Code")).toBeTruthy();
    expect(within(card).queryByRole("button", { name: "나중에 연결" })).toBeNull();
    await fireEvent.keyDown(window, { key: "ArrowRight" });
    expect(await screen.findByRole("dialog", { name: STEPS[1].title })).toBeTruthy();
    // Typing does not reach the screen underneath (clicks are covered by the overlay; jsdom has
    // no hit testing, so the screenshot run checks those).
    const typed = new KeyboardEvent("keydown", { key: "a", bubbles: true, cancelable: true });
    window.dispatchEvent(typed);
    expect(typed.defaultPrevented).toBe(true);
    const quit = new KeyboardEvent("keydown", { key: "q", metaKey: true, bubbles: true, cancelable: true });
    window.dispatchEvent(quit);
    expect(quit.defaultPrevented).toBe(false);
    // Jump to the room-actions step: it shows the room list.
    const roomsStep = STEPS.findIndex((s) => s.screen === "rooms");
    for (let i = 1; i < roomsStep; i++) await fireEvent.click(screen.getByRole("button", { name: "다음" }));
    expect(await screen.findByRole("dialog", { name: STEPS[roomsStep].title })).toBeTruthy();
    await waitFor(() => expect(get(route)).toEqual({ name: "rooms" }));
    // The shared-workspace step opens the first joined room.
    const wsStep = STEPS.findIndex((s) => s.screen === "firstRoom");
    for (let i = roomsStep; i < wsStep; i++) await fireEvent.click(screen.getByRole("button", { name: "다음" }));
    await waitFor(() => expect(get(route)).toMatchObject({ name: "room" }));
    for (let i = wsStep; i < STEPS.length - 1; i++) await fireEvent.click(screen.getByRole("button", { name: "다음" }));
    expect(await screen.findByRole("dialog", { name: "도움말" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "건너뛰기" })).toBeNull();
    await fireEvent.click(screen.getByRole("button", { name: "마치기" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(localStorage.getItem(DONE_KEY)).toBe("done");
  });

  it("the 연결하기 step can be put off", async () => {
    render(App);
    startTour();
    await screen.findByRole("dialog", { name: STEPS[0].title });
    await fireEvent.click(await screen.findByRole("button", { name: "나중에 연결" }));
    expect(await screen.findByRole("dialog", { name: STEPS[1].title })).toBeTruthy();
  });

  it("replays from the help section of the agent settings", async () => {
    render(App);
    navigate({ name: "agents" });
    await fireEvent.click(await screen.findByRole("button", { name: "튜토리얼 다시 보기" }));
    expect(await screen.findByRole("dialog", { name: STEPS[0].title })).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: "건너뛰기" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await fireEvent.click(await screen.findByRole("button", { name: "처음 소개 다시 보기" }));
    expect(await screen.findByRole("dialog", { name: SLIDES[0].title })).toBeTruthy();
  });

  it("keeps the replay buttons off while agent settings are unsaved", async () => {
    render(App);
    navigate({ name: "agents" });
    const name = (await screen.findByLabelText("이름", { selector: "#agent-0-name" })) as HTMLInputElement;
    await fireEvent.input(name, { target: { value: name.value + "-x" } });
    await waitFor(() => expect((screen.getByRole("button", { name: "튜토리얼 다시 보기" }) as HTMLButtonElement).disabled).toBe(true));
    expect((screen.getByRole("button", { name: "처음 소개 다시 보기" }) as HTMLButtonElement).disabled).toBe(true);
  });
});
