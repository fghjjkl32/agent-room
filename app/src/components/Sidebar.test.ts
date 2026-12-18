import { cleanup, fireEvent, render, screen, within } from "@testing-library/svelte";
import { get } from "svelte/store";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import Sidebar from "./Sidebar.svelte";
import { route } from "../lib/router";
import type { RoomSummary } from "../lib/types";

const rooms: RoomSummary[] = [
  { roomId: "r-web", name: "웹팀", isHost: true, connected: "online", memberCount: 3, pendingCount: 1 },
  { roomId: "r-design", name: "디자인팀", isHost: false, connected: "offline", memberCount: 2, pendingCount: 0 },
];

describe("Sidebar", () => {
  afterEach(cleanup);
  beforeEach(() => route.set({ name: "rooms" }));

  it("shows joined rooms with a 방장 badge only on hosted ones", () => {
    render(Sidebar, { rooms, current: { name: "rooms" } });
    const roomNav = screen.getByRole("navigation", { name: "참여한 방" });
    const web = within(roomNav).getByRole("button", { name: /웹팀/ });
    const design = within(roomNav).getByRole("button", { name: /디자인팀/ });
    expect(within(web).getByText("방장")).toBeTruthy();
    expect(within(design).queryByText("방장")).toBeNull();
    expect(design.textContent).toContain("연결 끊김");
  });

  it("highlights the active route", () => {
    render(Sidebar, { rooms, current: { name: "thread", roomId: "r-web", taskId: "t1" } });
    expect(screen.getByRole("button", { name: /웹팀/ }).getAttribute("aria-current")).toBe("page");
    expect(screen.getByRole("button", { name: /디자인팀/ }).getAttribute("aria-current")).toBeNull();
    expect(screen.getByRole("button", { name: "방 목록" }).getAttribute("aria-current")).toBeNull();
  });

  it("marks 방 만들기 on the create screen and navigates on click", async () => {
    render(Sidebar, { rooms, current: { name: "createRoom" } });
    expect(screen.getByRole("button", { name: "방 만들기" }).getAttribute("aria-current")).toBe("page");
    expect(screen.getByRole("button", { name: "방 목록" }).getAttribute("aria-current")).toBeNull();
    await fireEvent.click(screen.getByRole("button", { name: "활동 기록" }));
    expect(get(route)).toEqual({ name: "activity" });
    await fireEvent.click(screen.getByRole("button", { name: /디자인팀/ }));
    expect(get(route)).toEqual({ name: "room", roomId: "r-design" });
  });

  it("says when no room is joined yet", () => {
    render(Sidebar, { rooms: [], current: { name: "rooms" } });
    expect(screen.getByText("아직 없습니다.")).toBeTruthy();
  });
});
