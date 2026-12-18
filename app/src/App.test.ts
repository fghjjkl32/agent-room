import { cleanup, render, screen } from "@testing-library/svelte";
import { afterEach, describe, expect, it } from "vitest";
import App from "./App.svelte";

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
