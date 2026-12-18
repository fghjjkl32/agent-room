import { render, screen } from "@testing-library/svelte";
import { describe, expect, it } from "vitest";
import App from "./App.svelte";

describe("App", () => {
  it("renders the three sidebar items", () => {
    render(App);
    for (const label of ["방", "활동 기록", "내 에이전트"]) {
      expect(screen.getByRole("button", { name: label })).toBeTruthy();
    }
  });
});
