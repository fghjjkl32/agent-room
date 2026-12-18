import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { get } from "svelte/store";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import RoomDetail from "./RoomDetail.svelte";
import { ipc, IpcError } from "../lib/ipc";
import * as mock from "../lib/mock";
import { route } from "../lib/router";

beforeEach(() => {
  mock.reset();
  route.set({ name: "rooms" });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("RoomDetail", () => {
  it("shows members, agents, capabilities and status to a member, without host controls", async () => {
    render(RoomDetail, { roomId: "r-design" });
    expect(await screen.findByRole("heading", { name: "디자인팀" })).toBeTruthy();
    expect(screen.getByRole("heading", { name: "상태" })).toBeTruthy();
    expect(screen.getByText("연결됨")).toBeTruthy();
    expect(within(screen.getByRole("list", { name: "멤버" })).getByText("김디자인")).toBeTruthy();
    expect(screen.getByText("design-claude")).toBeTruthy();
    expect(screen.getByText("아이콘 다듬기")).toBeTruthy();
    for (const name of ["승인", "거절", "규칙 추가", "규칙 편집", "새 초대 코드"]) {
      expect(screen.queryByRole("button", { name })).toBeNull();
    }
    expect(screen.queryByRole("heading", { name: "참여 승인 대기" })).toBeNull();
  });

  it("shows the unrestricted note when the room has no scope rules", async () => {
    render(RoomDetail, { roomId: "r-design" });
    expect(await screen.findByText("제한 없음 (모든 저장소와 폴더 허용)")).toBeTruthy();
  });

  it("lets the host approve and reject join requests", async () => {
    const approve = vi.spyOn(ipc, "approveMember");
    const reject = vi.spyOn(ipc, "rejectMember");
    render(RoomDetail, { roomId: "r-web" });
    const pending = await screen.findByRole("list", { name: "참여 승인 대기" });
    expect(within(pending).getByText("이개발")).toBeTruthy();
    await fireEvent.click(within(pending).getByRole("button", { name: "승인" }));
    await waitFor(() => expect(approve).toHaveBeenCalledWith("r-web", "m-lee"));
    expect(await screen.findByText("승인을 기다리는 참여 요청이 없습니다.")).toBeTruthy();

    cleanup();
    mock.reset();
    render(RoomDetail, { roomId: "r-web" });
    await fireEvent.click(await screen.findByRole("button", { name: "거절" }));
    await waitFor(() => expect(reject).toHaveBeenCalledWith("r-web", "m-lee"));
  });

  it("saves scope rules and shows the engine's refusal inline", async () => {
    render(RoomDetail, { roomId: "r-web" });
    await fireEvent.click(await screen.findByRole("button", { name: "규칙 편집" }));
    await fireEvent.click(screen.getByRole("button", { name: "규칙 추가" }));
    await fireEvent.input(screen.getByLabelText("규칙 2"), { target: { value: "github.com/team/*" } });

    vi.spyOn(ipc, "setScopeRules").mockRejectedValueOnce(new IpcError({ code: "error", message: "규칙을 읽을 수 없습니다: github.com/team/*" }));
    await fireEvent.click(screen.getByRole("button", { name: "저장" }));
    expect((await screen.findByRole("alert")).textContent).toBe("규칙을 읽을 수 없습니다: github.com/team/*");
    expect(screen.getByLabelText("규칙 2")).toBeTruthy();

    await fireEvent.click(screen.getByRole("button", { name: "저장" }));
    const rules = await screen.findByRole("list", { name: "방 작업 범위 규칙" });
    expect(within(rules).getByText("github.com/team/*")).toBeTruthy();
    expect(within(rules).getByText("저장소")).toBeTruthy();
  });

  it("shows a new invite code with a copy button", async () => {
    render(RoomDetail, { roomId: "r-web" });
    await fireEvent.click(await screen.findByRole("button", { name: "새 초대 코드" }));
    expect(await screen.findByText(/^AR1-/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "복사" })).toBeTruthy();
    expect(screen.getByText("한 번만 쓸 수 있고 24시간 동안 유효합니다.")).toBeTruthy();
  });

  it("lists the room's threads and opens one in the thread screen", async () => {
    render(RoomDetail, { roomId: "r-web" });
    const list = await screen.findByRole("list", { name: "스레드" });
    expect(within(list).getAllByRole("button")).toHaveLength(4);
    const paused = within(list).getByRole("button", { name: /결제 모듈 리팩터링/ });
    expect(paused.textContent).toContain("사람 확인 필요");
    expect(paused.textContent).toContain("멈춤");
    await fireEvent.click(paused);
    expect(get(route)).toEqual({ name: "thread", roomId: "r-web", taskId: "t-paused" });
  });

  it("shows the error for a room this PC has not joined", async () => {
    render(RoomDetail, { roomId: "r-missing" });
    expect((await screen.findByRole("alert")).textContent).toContain("이 PC 가 참여한 방이 아닙니다.");
  });
});
