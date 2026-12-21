import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import { afterEach, describe, expect, it } from "vitest";
import RuleHelper from "./RuleHelper.svelte";

afterEach(cleanup);

function setup(rules: string[] = [""]) {
  const added: string[] = [];
  const removed: string[] = [];
  render(RuleHelper, { rules, onadd: (r: string) => added.push(r), onremove: (r: string) => removed.push(r) });
  return { added, removed };
}

describe("RuleHelper", () => {
  it("adds a development folder or a whole owner with one click, and counts what is allowed", async () => {
    const { added } = setup(["github.com/team/*"]);
    expect(await screen.findByText("이 규칙으로 허용되는 이 PC의 저장소: 3개 / 6개")).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: /~\/work 전체/ }));
    expect(added).toEqual(["~/work"]);
    // A rule already in the list is not offered again.
    expect((screen.getByRole("button", { name: /github.com\/team 전체/ }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("picks repositories from a checklist", async () => {
    const { added, removed } = setup(["github.com/team/web"]);
    await fireEvent.click(await screen.findByRole("button", { name: "이 PC의 저장소에서 고르기 (6개)" }));
    const notes = screen.getByRole("checkbox", { name: /~\/work\/notes/ });
    await fireEvent.click(notes);
    expect(added).toEqual(["~/work/notes"]);
    await fireEvent.click(screen.getByRole("checkbox", { name: /~\/development\/team-web/ }));
    expect(removed).toEqual(["github.com/team/web"]);
  });

  it("suggests rules from a sentence and adds them only when asked", async () => {
    const { added } = setup();
    expect(await screen.findByText("비워 두면 이 PC의 저장소 6개가 모두 허용됩니다")).toBeTruthy();
    await fireEvent.input(screen.getByLabelText("말로 적기"), { target: { value: "팀 저장소 전부, 게임은 빼고" } });
    await fireEvent.click(screen.getByRole("button", { name: "규칙 제안 받기" }));
    expect(added).toEqual([]);
    expect(await screen.findByText(/저장소 \d+개가 맞습니다/)).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: "제안 모두 추가" }));
    expect(added.length).toBeGreaterThan(0);
    expect(added).not.toContain("github.com/me/side-game");
  });
});
