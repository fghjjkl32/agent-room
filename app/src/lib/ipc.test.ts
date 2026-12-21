import { afterEach, describe, expect, it, vi } from "vitest";
import { IpcError, ipc, ipcMode, NO_SHELL, onEvent, onWorkspaceUpdated, toAppError, usesMock } from "./ipc";
import { reset } from "./mock";
import { parseRoute, routePath } from "./router";

afterEach(() => reset());

describe("ipc", () => {
  it("uses mock without tauri", async () => {
    expect(usesMock()).toBe(true);
    const rooms = await ipc.listRooms();
    expect(rooms.map((r) => r.name)).toEqual(["웹팀", "디자인팀"]);
    expect(rooms.filter((r) => r.isHost)).toHaveLength(1);
    const detail = await ipc.roomDetail("r-web");
    expect(detail.pending).toHaveLength(1);
    expect(await ipc.discoverRooms()).toHaveLength(1);
    const states = (await ipc.listThreads("r-web")).map((t) => t.state);
    expect(states).toEqual(expect.arrayContaining(["queued", "claimed", "done", "paused"]));
    const settings = await ipc.agentSettings();
    expect(settings.agents).toHaveLength(1);
    expect(settings.agents[0].capabilities).toHaveLength(2);
  });

  it("network notices are the engine strings", async () => {
    expect(await ipc.networkNotice("create")).toBe(
      "같은 사무실 네트워크(같은 사내 Wi-Fi 또는 유선망)에 있는 사람만 참여할 수 있습니다. 게스트 Wi-Fi나 VPN에 연결된 사람은 참여할 수 없습니다.",
    );
    expect(await ipc.networkNotice("join")).toBe("방장과 같은 사무실 네트워크에 연결되어 있어야 참여할 수 있습니다.");
    expect(await ipc.networkNotice("connect_failed")).toBe(
      "방장 PC에 연결하지 못했습니다. 방장과 같은 사무실 네트워크에 있는지, 게스트 Wi-Fi나 VPN에 연결되어 있지 않은지 확인해 주세요. 방장 PC가 켜져 있는지도 확인해 주세요.",
    );
  });

  it("AppError surfaces message", async () => {
    const err = await ipc.replyAsHuman("r-web", "t-paused", "  ").catch((e: unknown) => e);
    expect(err).toBeInstanceOf(IpcError);
    expect((err as IpcError).message).toBe("답장 내용을 적어 주세요.");
    expect((err as IpcError).code).toBe("error");
    const offline = await ipc.joinRoom("offline", "나").catch((e: unknown) => e);
    expect((offline as IpcError).code).toBe("connect_failed");
    // The shape the Tauri shell rejects with.
    expect(toAppError({ code: "connect_failed", message: "연결 실패" })).toEqual({ code: "connect_failed", message: "연결 실패" });
    expect(toAppError("문장")).toEqual({ code: "error", message: "문장" });
    expect(toAppError(undefined).message).toBe("알 수 없는 오류가 발생했습니다.");
  });

  it("delivers events until unsubscribed", async () => {
    const seen: string[] = [];
    const stop = onEvent("join-progress", (p) => seen.push(p.stage));
    const ticket = await ipc.joinRoom("AR1-code", "나");
    await Promise.resolve();
    expect(ticket.roomName).toBe("모바일팀");
    expect(seen).toEqual(["waiting"]);
    stop();
    await ipc.joinRoom("AR1-code", "나");
    await Promise.resolve();
    expect(seen).toEqual(["waiting"]);
  });

  it("parses routes from the shell's navigate event", () => {
    expect(parseRoute("room/r-web")).toEqual({ name: "room", roomId: "r-web" });
    expect(parseRoute("thread/r-web/t-1")).toEqual({ name: "thread", roomId: "r-web", taskId: "t-1" });
    expect(parseRoute("agents")).toEqual({ name: "agents" });
    expect(parseRoute("nonsense/x/y/z")).toEqual({ name: "rooms" });
    expect(routePath({ name: "thread", roomId: "r 1", taskId: "t" })).toBe("thread/r%201/t");
    expect(parseRoute(routePath({ name: "thread", roomId: "r 1", taskId: "t" }))).toEqual({ name: "thread", roomId: "r 1", taskId: "t" });
  });
});

describe("ipc mode", () => {
  afterEach(() => vi.unstubAllEnvs());

  it("uses the mock only in the mock build and tests, never by missing Tauri", () => {
    expect(ipcMode("mock", false)).toBe("mock");
    expect(ipcMode("mock", true)).toBe("mock");
    expect(ipcMode("test", false)).toBe("mock");
    expect(ipcMode("production", true)).toBe("tauri");
    expect(ipcMode("development", true)).toBe("tauri");
    expect(ipcMode("production", false)).toBe("missing");
    expect(ipcMode("development", false)).toBe("missing");
  });

  it("fails calls in a real build opened outside the app", async () => {
    vi.stubEnv("MODE", "production");
    expect(usesMock()).toBe(false);
    await expect(ipc.listRooms()).rejects.toMatchObject({ name: "IpcError", message: NO_SHELL });
    const stop = onEvent("rooms-changed", () => {});
    expect(typeof stop).toBe("function");
    stop();
  });
});

describe("mock workspace", () => {
  afterEach(() => {
    window.history.replaceState(null, "", "/");
    reset();
  });

  it("defaults to the running phase for the owner", async () => {
    const { view, viewer } = await ipc.workspaceDetail("r-web", "w-payment");
    expect(view.title).toBe("결제 화면 개편");
    expect(view.phase).toBe("running");
    expect(viewer.isOwner).toBe(true);
    expect(view.changes).toMatchObject({ totalAdded: 42, totalRemoved: 7 });
    expect(view.changes?.files).toHaveLength(3);
    expect(view.changes?.commits).toHaveLength(2);
    expect(view.steps.length).toBeGreaterThanOrEqual(6);
    expect((await ipc.workspacePatch("r-web", view.changes!.patchArtifactId!)).text).toContain("diff --git");
  });

  it("workspaceDetail honors ?ws=running&viewer=participant", async () => {
    window.history.replaceState(null, "", "/?ws=running&viewer=participant");
    reset();
    const { view, viewer } = await ipc.workspaceDetail("r-web", "w-payment");
    expect(view.phase).toBe("running");
    expect(viewer).toEqual({ memberId: "m-junho", isOwner: false });
    await expect(ipc.workspaceStop("r-web", "w-payment", "wi-1")).rejects.toBeInstanceOf(IpcError);
  });

  it("has a fixture for every phase", async () => {
    for (const phase of ["idle", "queued", "running", "waiting_answer", "finishing", "finished", "closed"]) {
      window.history.replaceState(null, "", `/?ws=${phase}`);
      reset();
      const { view } = await ipc.workspaceDetail("r-web", "w-payment");
      expect(view.phase).toBe(phase);
    }
    window.history.replaceState(null, "", "/?ws=waiting_answer");
    reset();
    const { view } = await ipc.workspaceDetail("r-web", "w-payment");
    expect(view.conversation.find((m) => m.id === view.openQuestionId)?.body).toBe("브랜드 색이 #3B5BDB와 #4C6EF5 두 가지인데, 어느 쪽으로 할까요?");
    window.history.replaceState(null, "", "/?ws=finished");
    reset();
    expect((await ipc.workspaceDetail("r-web", "w-payment")).view.prUrl).toMatch(/^https:\/\//);
  });

  it("mutations update the fixture, bump seq and emit workspace-updated", async () => {
    const seen: number[] = [];
    const stop = onWorkspaceUpdated((e) => seen.push(e.seq));
    const before = (await ipc.workspaceDetail("r-web", "w-payment")).view.seq;
    await ipc.workspaceRequest("r-web", "w-payment", "버튼 모서리를 둥글게");
    const after = (await ipc.workspaceDetail("r-web", "w-payment")).view;
    expect(after.seq).toBe(before + 1);
    expect(after.queue.map((i) => i.body)).toContain("버튼 모서리를 둥글게");
    expect(seen).toEqual([before + 1]);
    stop();
  });

  it("answering the open question clears it and returns to running", async () => {
    window.history.replaceState(null, "", "/?ws=waiting_answer");
    reset();
    const { view } = await ipc.workspaceDetail("r-web", "w-payment");
    await ipc.workspacePost("r-web", "w-payment", "#4C6EF5", view.openQuestionId!);
    const next = (await ipc.workspaceDetail("r-web", "w-payment")).view;
    expect(next.phase).toBe("running");
    expect(next.openQuestionId).toBeNull();
    await expect(ipc.workspacePost("r-web", "w-payment", "또", view.openQuestionId!)).rejects.toBeInstanceOf(IpcError);
  });
});
