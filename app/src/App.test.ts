import { cleanup, render, screen } from "@testing-library/svelte";
import { afterEach, describe, expect, it } from "vitest";
import App from "./App.svelte";
import { parseRoute, routePath } from "./lib/router";

describe("App", () => {
  afterEach(cleanup);
  it("renders the sidebar menu and the joined rooms", async () => {
    render(App);
    for (const label of ["방 목록", "활동 기록", "내 에이전트 설정"]) {
      expect(screen.getByRole("button", { name: label })).toBeTruthy();
    }
    expect(await screen.findByRole("button", { name: /웹팀/ })).toBeTruthy();
  });
});

describe("workspace route", () => {
  it("parses and serializes workspace/{roomId}/{workspaceId}", () => {
    expect(parseRoute("workspace/r1/w1")).toEqual({ name: "workspace", roomId: "r1", workspaceId: "w1" });
    expect(parseRoute("workspace/r%201/w%2F1")).toEqual({ name: "workspace", roomId: "r 1", workspaceId: "w/1" });
    expect(parseRoute("workspace/r1")).toEqual({ name: "rooms" });
    expect(routePath({ name: "workspace", roomId: "r 1", workspaceId: "w/1" })).toBe("workspace/r%201/w%2F1");
    expect(parseRoute(routePath({ name: "workspace", roomId: "r 1", workspaceId: "w/1" }))).toEqual({ name: "workspace", roomId: "r 1", workspaceId: "w/1" });
  });
});
