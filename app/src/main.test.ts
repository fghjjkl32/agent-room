import { cleanup, screen } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { NO_SHELL } from "./lib/ipc";

// main.ts runs on import: each test loads a fresh copy against a fresh #app.
beforeEach(() => {
  vi.resetModules();
  document.body.innerHTML = '<div id="app"></div>';
  history.replaceState(null, "", "/");
});
afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
  document.body.innerHTML = "";
  history.replaceState(null, "", "/");
  delete (window as unknown as { __agentRoomMock?: unknown }).__agentRoomMock;
});

describe("main", () => {
  it("in the mock build, takes the scenario and route from the URL (screenshots)", async () => {
    vi.stubEnv("MODE", "mock");
    history.replaceState(null, "", "/?scenario=empty#activity");
    const { default: app } = await import("./main");
    expect(app).toBeDefined();
    expect((window as unknown as { __agentRoomMock?: unknown }).__agentRoomMock).toBeDefined();
    const { get } = await import("svelte/store");
    const { route } = await import("./lib/router");
    expect(get(route)).toEqual({ name: "activity" });
    const { ipc } = await import("./lib/ipc");
    expect(await ipc.listRooms()).toEqual([]);
    expect(screen.queryByText(NO_SHELL)).toBeNull();
  });

  it("in a real build without the Tauri shell, shows an error instead of mock data", async () => {
    vi.stubEnv("MODE", "production");
    history.replaceState(null, "", "/?scenario=empty#activity");
    const { default: app } = await import("./main");
    expect(app).toBeUndefined();
    expect(screen.getByRole("alert").textContent).toBe(NO_SHELL);
    expect((window as unknown as { __agentRoomMock?: unknown }).__agentRoomMock).toBeUndefined();
  });
});
