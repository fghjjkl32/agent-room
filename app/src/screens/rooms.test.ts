import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import { get } from "svelte/store";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import CreateRoom from "./CreateRoom.svelte";
import JoinRoom from "./JoinRoom.svelte";
import RoomList from "./RoomList.svelte";
import { ipc } from "../lib/ipc";
import * as mock from "../lib/mock";
import { route } from "../lib/router";

const { create, join, connect_failed } = mock.NETWORK_NOTICES;

beforeEach(() => {
  mock.reset();
  route.set({ name: "rooms" });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("RoomList", () => {
  it("shows joined rooms and rooms found on the network in two sections", async () => {
    render(RoomList);
    expect(screen.getByRole("heading", { name: "참여한 방" })).toBeTruthy();
    expect(screen.getByRole("heading", { name: "같은 네트워크에서 찾은 방" })).toBeTruthy();
    const web = await screen.findByRole("button", { name: /웹팀/ });
    expect(web.textContent).toContain("방장");
    expect(web.textContent).toContain("참여 요청 1건");
    expect((await screen.findByRole("button", { name: /디자인팀/ })).textContent).not.toContain("방장");
    expect(await screen.findByText("모바일팀")).toBeTruthy();
    await fireEvent.click(web);
    expect(get(route)).toEqual({ name: "room", roomId: "r-web" });
  });

  it("shows the empty state when no room is joined or found", async () => {
    mock.scenario("empty");
    render(RoomList);
    expect(await screen.findByText("아직 참여한 방이 없습니다.")).toBeTruthy();
    expect(await screen.findByText("같은 네트워크에서 열린 방을 찾지 못했습니다.")).toBeTruthy();
  });

  it("shows a failure with a retry", async () => {
    const spy = vi.spyOn(ipc, "listRooms").mockRejectedValueOnce({ code: "error", message: "방 목록을 읽지 못했습니다." });
    render(RoomList);
    expect((await screen.findByRole("alert")).textContent).toContain("방 목록을 읽지 못했습니다.");
    await fireEvent.click(screen.getByRole("button", { name: "다시 시도" }));
    expect(await screen.findByRole("button", { name: /웹팀/ })).toBeTruthy();
    expect(spy).toHaveBeenCalledTimes(2);
  });
});

describe("CreateRoom", () => {
  it("shows the Create network notice and the autonomy help", async () => {
    render(CreateRoom);
    expect(await screen.findByText(create)).toBeTruthy();
    expect(screen.getByText("A: PR 까지, B: 머지까지, C: 배포까지. 지금 버전은 A 단계만 실행합니다.")).toBeTruthy();
  });

  it("refuses an empty name", async () => {
    const spy = vi.spyOn(ipc, "createRoom");
    render(CreateRoom);
    await fireEvent.click(screen.getByRole("button", { name: "방 만들기" }));
    expect(await screen.findByText("방 이름을 입력해 주세요.")).toBeTruthy();
    expect(spy).not.toHaveBeenCalled();
  });

  it("creates the room with its rules and shows the invite with a copy button", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    const spy = vi.spyOn(ipc, "createRoom");
    render(CreateRoom);
    await fireEvent.input(screen.getByLabelText("방 이름"), { target: { value: " 백엔드팀 " } });
    await fireEvent.input(screen.getByLabelText("규칙 1"), { target: { value: "~/work/api" } });
    await fireEvent.click(screen.getByRole("button", { name: "방 만들기" }));
    expect(await screen.findByText("한 번만 쓸 수 있고 24시간 동안 유효합니다.")).toBeTruthy();
    expect(spy).toHaveBeenCalledWith("백엔드팀", "A", ["~/work/api"]);
    const code = screen.getByText(/^AR1-/);
    await fireEvent.click(screen.getByRole("button", { name: "복사" }));
    expect(writeText).toHaveBeenCalledWith(code.textContent);
    expect(await screen.findByRole("button", { name: "복사했습니다" })).toBeTruthy();
  });

  it("shows the shell's error when creating fails", async () => {
    vi.spyOn(ipc, "createRoom").mockRejectedValueOnce({ code: "error", message: "이 PC 의 사설 IP 주소를 찾지 못했습니다." });
    render(CreateRoom);
    await fireEvent.input(screen.getByLabelText("방 이름"), { target: { value: "웹팀" } });
    await fireEvent.click(screen.getByRole("button", { name: "방 만들기" }));
    expect((await screen.findByRole("alert")).textContent).toContain("이 PC 의 사설 IP 주소를 찾지 못했습니다.");
  });
});

async function sendJoin(code = "AR1-test"): Promise<void> {
  await fireEvent.input(screen.getByLabelText("초대 코드"), { target: { value: code } });
  await fireEvent.input(screen.getByLabelText("내 이름"), { target: { value: "김개발" } });
  await fireEvent.click(screen.getByRole("button", { name: "참여 요청 보내기" }));
}

describe("JoinRoom", () => {
  it("shows the Join notice and validates both fields", async () => {
    render(JoinRoom);
    expect(await screen.findByText(join)).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: "참여 요청 보내기" }));
    expect(screen.getByText("초대 코드를 붙여 넣어 주세요.")).toBeTruthy();
    expect(screen.getByText("이름을 입력해 주세요.")).toBeTruthy();
  });

  it("waits for approval and can cancel", async () => {
    const cancel = vi.spyOn(ipc, "cancelJoin");
    render(JoinRoom);
    await sendJoin();
    expect(await screen.findByText("방장이 승인할 때까지 기다립니다…")).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: "취소" }));
    expect(cancel).toHaveBeenCalledWith("join-1");
    expect(await screen.findByRole("button", { name: "참여 요청 보내기" })).toBeTruthy();
  });

  it("shows the ConnectFailed notice when the host cannot be reached", async () => {
    render(JoinRoom);
    await sendJoin("offline");
    expect((await screen.findByRole("alert")).textContent?.trim()).toBe(connect_failed);
    expect(screen.queryByText(join)).toBeNull();
  });

  it("says when the host rejected the request", async () => {
    render(JoinRoom);
    await sendJoin();
    await screen.findByText("방장이 승인할 때까지 기다립니다…");
    mock.emit("join-progress", { joinId: "join-1", stage: "rejected", message: "참여가 거절되었습니다." });
    expect(await screen.findByText("방장이 참여를 거절했습니다.")).toBeTruthy();
  });

  it("shows retry notices while waiting and the approval message", async () => {
    render(JoinRoom);
    await sendJoin();
    await screen.findByText("방장이 승인할 때까지 기다립니다…");
    mock.emit("join-progress", { joinId: "join-1", stage: "retrying", message: "방장 PC 에 잠시 연결하지 못했습니다. 연결될 때까지 계속 기다립니다…" });
    expect(await screen.findByText("방장 PC 에 잠시 연결하지 못했습니다. 연결될 때까지 계속 기다립니다…")).toBeTruthy();
    mock.emit("join-progress", { joinId: "other", stage: "approved", message: "다른 방" });
    expect(screen.queryByText("다른 방")).toBeNull();
    mock.emit("join-progress", { joinId: "join-1", stage: "approved", message: "'모바일팀' 방에 참여했습니다." });
    expect(await screen.findByText("'모바일팀' 방에 참여했습니다.")).toBeTruthy();
    await waitFor(() => expect(screen.getByRole("button", { name: "방 목록으로" })).toBeTruthy());
  });
});
