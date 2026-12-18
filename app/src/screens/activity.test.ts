import { cleanup, fireEvent, render, screen, within } from "@testing-library/svelte";
import { get } from "svelte/store";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import Activity from "./Activity.svelte";
import { ipc } from "../lib/ipc";
import * as mock from "../lib/mock";
import { route } from "../lib/router";

beforeEach(() => {
  mock.reset();
  route.set({ name: "activity" });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

async function items(): Promise<HTMLElement[]> {
  await screen.findByText("README 오타 고치기");
  return screen.getAllByRole("listitem");
}

describe("Activity", () => {
  it("lists tasks newest first with room, direction and state", async () => {
    render(Activity);
    const rows = await items();
    expect(rows.map((r) => within(r).getByRole("button").textContent)).toHaveLength(4);
    expect(rows[0].textContent).toContain("결제 모듈 리팩터링");
    expect(rows[0].textContent).toContain("멈춤");
    expect(rows[0].textContent).toContain("사람 확인 필요");
    expect(rows[3].textContent).toContain("README 오타 고치기");
    expect(rows[3].textContent).toContain("대기 중");
    expect(rows[3].textContent).toContain("웹팀");
    expect(rows.map((r) => (r.textContent!.includes("보냄") ? "보냄" : "받음"))).toEqual(["받음", "보냄", "받음", "보냄"]);
  });

  it("opens the thread of a row", async () => {
    render(Activity);
    await items();
    await fireEvent.click(screen.getByRole("button", { name: /로그인 화면 버튼 색 바꾸기/ }));
    expect(get(route)).toEqual({ name: "thread", roomId: "r-web", taskId: "t-done" });
  });

  it("filters by direction and by state", async () => {
    render(Activity);
    await items();
    await fireEvent.click(screen.getByRole("radio", { name: "받은 작업" }));
    expect(screen.getAllByRole("listitem")).toHaveLength(2);
    expect(screen.getByText("2건 (전체 4건 중)")).toBeTruthy();
    await fireEvent.change(screen.getByLabelText("상태"), { target: { value: "done" } });
    expect(screen.getByText("조건에 맞는 작업이 없습니다.")).toBeTruthy();
    await fireEvent.click(screen.getByRole("radio", { name: "전체" }));
    const rows = screen.getAllByRole("listitem");
    expect(rows).toHaveLength(1);
    expect(rows[0].textContent).toContain("완료");
  });

  it("names the rooms that did not answer", async () => {
    mock.scenario("unreachable");
    render(Activity);
    await items();
    expect(screen.getByText(/응답하지 않은 방이 있어 그 방의 작업은 빠져 있습니다: 디자인팀/)).toBeTruthy();
  });

  it("shows the empty state", async () => {
    vi.spyOn(ipc, "activity").mockResolvedValue({ rows: [], unreachable: [] });
    render(Activity);
    expect(await screen.findByText("아직 보내거나 받은 작업이 없습니다.")).toBeTruthy();
  });

  it("shows a failure with a retry", async () => {
    const spy = vi.spyOn(ipc, "activity").mockRejectedValueOnce({ code: "error", message: "활동 기록을 읽지 못했습니다." });
    render(Activity);
    expect((await screen.findByRole("alert")).textContent).toContain("활동 기록을 읽지 못했습니다.");
    await fireEvent.click(screen.getByRole("button", { name: "다시 시도" }));
    await items();
    expect(spy).toHaveBeenCalledTimes(2);
  });

  it("reloads when a thread changes", async () => {
    const spy = vi.spyOn(ipc, "activity");
    render(Activity);
    await items();
    mock.emit("thread-updated", { roomId: "r-web", taskId: "t-done" });
    await vi.waitFor(() => expect(spy).toHaveBeenCalledTimes(2));
  });
});
