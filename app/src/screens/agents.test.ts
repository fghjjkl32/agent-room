import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import Agents from "./Agents.svelte";
import { ipc } from "../lib/ipc";
import * as mock from "../lib/mock";
import { setOs } from "../lib/platform";

const dialogOpen = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: dialogOpen }));

beforeEach(() => {
  mock.reset();
  dialogOpen.mockReset();
});
afterEach(() => {
  cleanup();
  setOs("macos");
  vi.restoreAllMocks();
});

async function loaded(): Promise<void> {
  await screen.findByDisplayValue("web-claude");
}

describe("Agents settings", () => {
  it("offers Claude Code and Codex as the AI", async () => {
    render(Agents);
    await loaded();
    const select = screen.getByLabelText("AI") as HTMLSelectElement;
    const options = [...select.options].map((o) => [o.textContent, o.value]);
    expect(options).toEqual([
      ["Claude Code", "claude"],
      ["Codex", "codex"],
    ]);
    expect(select.value).toBe("claude");
    expect((await screen.findByText("/Users/me/.local/bin/claude")).parentElement?.textContent).toContain("기본 claude 명령");
  });

  it("says when the chosen AI command is not found on this PC", async () => {
    render(Agents);
    await loaded();
    await fireEvent.change(screen.getByLabelText("AI"), { target: { value: "codex" } });
    expect((await screen.findByRole("alert")).textContent).toContain("codex 명령을 찾지 못했습니다");
  });

  it("falls back to the PATH hint when the lookup fails", async () => {
    vi.spyOn(ipc, "detectAiCommands").mockRejectedValue(new Error("x"));
    render(Agents);
    await loaded();
    expect(screen.getByText(/러너의 PATH 에서 찾습니다/)).toBeTruthy();
  });

  it("shows the runner's warning after saving Codex with a lending capability", async () => {
    render(Agents);
    await loaded();
    await fireEvent.change(screen.getByLabelText("AI"), { target: { value: "codex" } });
    await fireEvent.click(screen.getByRole("button", { name: "설정 저장" }));
    expect(await screen.findByText("저장했지만 러너가 다음 내용을 알려 왔습니다.")).toBeTruthy();
    expect(screen.getByText(/Codex 는 셸 없이 실행할 수 없어 사용량 빌려주기에 쓸 수 없습니다/)).toBeTruthy();
    expect((await ipc.agentSettings()).agents[0].runtime).toBe("codex");
  });

  it("saves edits and confirms", async () => {
    const spy = vi.spyOn(ipc, "saveAgentSettings");
    render(Agents);
    await loaded();
    const save = screen.getByRole("button", { name: "설정 저장" }) as HTMLButtonElement;
    expect(save.disabled).toBe(true);
    await fireEvent.input(screen.getByLabelText("허용 규칙 1"), { target: { value: "  github.com/team/*  " } });
    expect(save.disabled).toBe(false);
    await fireEvent.click(save);
    expect(await screen.findByText("저장했습니다. 러너를 다시 시작합니다.")).toBeTruthy();
    expect(spy.mock.calls[0][0].allow).toEqual(["github.com/team/*"]);
    expect(spy.mock.calls[0][0]).not.toHaveProperty("unknown");
  });

  it("refuses to save an empty name or folder and marks the fields", async () => {
    const spy = vi.spyOn(ipc, "saveAgentSettings");
    render(Agents);
    await loaded();
    await fireEvent.input(screen.getAllByLabelText("이름")[1], { target: { value: "" } });
    await fireEvent.input(screen.getAllByLabelText("작업 폴더")[0], { target: { value: " " } });
    await fireEvent.click(screen.getByRole("button", { name: "설정 저장" }));
    expect(await screen.findByText("할 줄 아는 일의 이름을 적어 주세요.")).toBeTruthy();
    expect(screen.getByText("작업 폴더를 고르거나 적어 주세요.")).toBeTruthy();
    expect(screen.getByText(/고칠 곳이 있어 저장하지 않았습니다/)).toBeTruthy();
    expect(spy).not.toHaveBeenCalled();
  });

  it("shows a save failure from the shell", async () => {
    vi.spyOn(ipc, "saveAgentSettings").mockRejectedValueOnce({ code: "error", message: "에이전트 'x' 의 runtime 'y' 은 기본 실행 명령이 없습니다." });
    render(Agents);
    await loaded();
    await fireEvent.input(screen.getAllByLabelText("이름")[0], { target: { value: "web-claude-2" } });
    await fireEvent.click(screen.getByRole("button", { name: "설정 저장" }));
    expect((await screen.findByText(/기본 실행 명령이 없습니다/)).closest("[role=alert]")).toBeTruthy();
  });

  it("offers only A as the autonomy, with B and C marked for the second version", async () => {
    render(Agents);
    await loaded();
    const group = screen.getAllByRole("radiogroup", { name: "자동화 수준" })[0];
    const radios = within(group).getAllByRole("radio") as HTMLInputElement[];
    expect(radios.map((r) => [r.value, r.disabled])).toEqual([
      ["A", false],
      ["B", true],
      ["C", true],
    ]);
    expect(screen.getAllByText(/B·C 는 2차 버전에서 열립니다/).length).toBe(2);
  });

  it("adds a capability and fills its folder from the mock picker", async () => {
    render(Agents);
    await loaded();
    await fireEvent.click(screen.getByRole("button", { name: "할 줄 아는 일 추가" }));
    const folders = screen.getAllByLabelText("작업 폴더") as HTMLInputElement[];
    expect(folders).toHaveLength(3);
    await fireEvent.click(screen.getAllByRole("button", { name: "폴더 선택" })[2]);
    await waitFor(() => expect(folders[2].value).toBe("~/work/new-project"));
  });

  it("removes a capability", async () => {
    render(Agents);
    await loaded();
    const doc = screen.getByRole("group", { name: "문서 다듬기" });
    await fireEvent.click(within(doc).getByRole("button", { name: "지우기" }));
    expect(screen.queryByRole("group", { name: "문서 다듬기" })).toBeNull();
  });

  it("toggles autostart", async () => {
    const spy = vi.spyOn(ipc, "setAutostart");
    render(Agents);
    const toggle = (await screen.findByRole("switch", { name: /로그인 시 자동 실행/ })) as HTMLInputElement;
    await waitFor(() => expect(toggle.disabled).toBe(false));
    await fireEvent.click(toggle);
    expect(spy).toHaveBeenCalledWith(true);
    expect((await ipc.appStatus()).autostart).toBe(true);
  });

  it("shows the safety notes", async () => {
    render(Agents);
    expect(screen.getByText(/토큰, 비밀번호, .env 같은 비밀 값은 요청 본문에 직접 적지 마세요/)).toBeTruthy();
    expect(screen.getByText(/Claude 실행 토큰은 AI 에게 넘기지 않습니다/)).toBeTruthy();
    expect(screen.getByText(/개인 정보는 어떤 요청으로도 이 PC 밖으로 나가지 않습니다/)).toBeTruthy();
    expect(screen.getByText("A 단계는 PR 까지만 만듭니다. 저장소 기본 브랜치에 보호 규칙을 걸어 두세요.")).toBeTruthy();
    await loaded();
    expect(screen.getByText(/extra_deny/)).toBeTruthy();
  });

  it("lists the runner's lines under 실행 기록 and appends new ones", async () => {
    render(Agents);
    expect(screen.getByRole("heading", { name: "실행 기록" })).toBeTruthy();
    expect(await screen.findByText("러너를 시작했습니다.")).toBeTruthy();
    expect(screen.getByText("러너 실행 중")).toBeTruthy();
    mock.emit("serve-line", "[웹팀] 작업을 가져왔습니다.");
    expect(await screen.findByText("[웹팀] 작업을 가져왔습니다.")).toBeTruthy();
  });
});

describe("ClaudeTokenBox", () => {
  it("is write-only: password input, saved state, cleared after save, setup-token guidance", async () => {
    render(Agents);
    expect(await screen.findByText("저장되지 않음")).toBeTruthy();
    expect(screen.getByText("claude setup-token")).toBeTruthy();
    const input = screen.getByLabelText("Claude 실행 토큰", { selector: "input" }) as HTMLInputElement;
    expect(input.type).toBe("password");
    const box = input.closest("form")!;
    await fireEvent.click(within(box).getByRole("button", { name: "토큰 저장" }));
    expect(await screen.findByText("토큰을 붙여 넣어 주세요.")).toBeTruthy();
    await fireEvent.input(input, { target: { value: "sk-ant-oat01-secret" } });
    await fireEvent.click(within(box).getByRole("button", { name: "토큰 저장" }));
    expect(await screen.findByText("저장됨")).toBeTruthy();
    expect(input.value).toBe("");
    expect(screen.queryByText(/sk-ant-oat01-secret/)).toBeNull();
  });
});

describe("McpBox", () => {
  it("shows the MCP text in a pre with a copy button", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    render(Agents);
    const text = await ipc.mcpConfigText();
    const pre = await waitFor(() => {
      const el = document.querySelector("pre");
      if (!el || el.textContent !== text) throw new Error("not yet");
      return el;
    });
    const section = pre.closest("section")!;
    await fireEvent.click(within(section).getByRole("button", { name: "복사" }));
    expect(writeText).toHaveBeenCalledWith(text);
    expect(await within(section).findByText("복사했습니다")).toBeTruthy();
  });
});

describe("pickFolder", () => {
  it("uses the system folder dialog in the app", async () => {
    vi.resetModules();
    vi.doMock("../lib/ipc", async (orig) => ({ ...(await orig<typeof import("../lib/ipc")>()), usesMock: () => false }));
    dialogOpen.mockResolvedValue("/Users/me/work/web");
    const { pickFolder } = await import("../lib/dialog");
    expect(await pickFolder()).toBe("/Users/me/work/web");
    expect(dialogOpen).toHaveBeenCalledWith({ directory: true, multiple: false });
    dialogOpen.mockResolvedValue(null);
    expect(await pickFolder()).toBeNull();
    vi.doUnmock("../lib/ipc");
  });
});

describe("Agents settings on Windows", () => {
  beforeEach(() => {
    mock.setOs("windows");
    setOs("windows");
  });

  it("copies a PowerShell line, says this PC does not run colleagues' requests, and has no run token box", async () => {
    render(Agents);
    await loaded();
    const ps = "& 'C:\\Users\\me\\AppData\\Local\\Programs\\Agent Room\\agent-room.exe' setup";
    await fireEvent.click(await screen.findByRole("button", { name: "AI 없이 터미널에서 직접 하기" }));
    const line = await screen.findByText(ps);
    expect(screen.getByText(/PowerShell\(시작 메뉴에서 PowerShell 검색\)/)).toBeTruthy();
    expect(screen.queryByText(/응용 프로그램 → 유틸리티/)).toBeNull();
    const write = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, "clipboard", { value: { writeText: write }, configurable: true });
    await fireEvent.click(within(line.parentElement!).getByRole("button", { name: "복사" }));
    expect(write).toHaveBeenCalledWith(ps);
    await fireEvent.click(screen.getByRole("button", { name: "연결 프롬프트 복사" }));
    expect(write).toHaveBeenLastCalledWith(expect.stringContaining("PowerShell: & 'C:\\Users\\me\\AppData\\Local\\Programs\\Agent Room\\agent-room.exe' setup --agent <도구>"));
    expect(screen.getByText(/이 Windows PC 는 동료의 요청을 실행하지 않습니다\. Windows 에서는 아직 운영체제 격리로/)).toBeTruthy();
    expect(screen.getAllByText(/이 Windows PC 는 방에 요청을 보낼 수 있고, 동료의 요청은 실행하지 않습니다\./).length).toBe(2);
    expect(screen.getByText(/알림 영역\(작업 표시줄 오른쪽\)/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "PATH 에 추가" })).toBeTruthy();
    expect(screen.queryByText("Claude 실행 토큰을 직접 붙여 넣기")).toBeNull();
    expect(screen.queryByText(/키체인|메뉴 막대/)).toBeNull();
  });
});
