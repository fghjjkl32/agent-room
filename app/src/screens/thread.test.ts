import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { get } from "svelte/store";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import Thread from "./Thread.svelte";
import { ipc } from "../lib/ipc";
import * as mock from "../lib/mock";
import { route } from "../lib/router";
import { elapsedText, findPrLink, groupSteps, parseChanges } from "../lib/threadText";

beforeEach(() => {
  mock.reset();
  route.set({ name: "thread", roomId: "r-web", taskId: "t-done" });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const open = (taskId: string) => render(Thread, { roomId: "r-web", taskId });
const tab = (name: string) => screen.findByRole("tab", { name: new RegExp(`^${name}`) });

describe("Thread", () => {
  it("shows the four tabs and the progress of a finished task", async () => {
    open("t-done");
    for (const name of ["대화", "작업 내역", "변경 내용", "결과"]) expect(await tab(name)).toBeTruthy();
    expect(await screen.findByRole("heading", { name: "로그인 화면 버튼 색 바꾸기" })).toBeTruthy();
    expect(screen.getByText("완료", { selector: ".state" })).toBeTruthy();
    expect((await tab("대화")).getAttribute("aria-selected")).toBe("true");
  });

  it("marks AI and human answers and the failure reason", async () => {
    open("t-done");
    expect(await screen.findByText("AI 답변")).toBeTruthy();
    expect(screen.getByText("질문")).toBeTruthy();
    expect(screen.queryByRole("form", { name: "사람의 답이 필요합니다" })).toBeNull();
    cleanup();

    const failed = await ipc.threadDetail("r-web", "t-done");
    failed.task.state = "failed";
    failed.messages.push({ id: "f1", fromName: "design-claude", kind: "failure", label: "실패", body: "테스트가 실패했습니다.", needsHuman: false, answeredBy: null, at: failed.task.createdAt + 1 });
    failed.result = "테스트가 실패했습니다.";
    vi.spyOn(ipc, "threadDetail").mockResolvedValue(failed);
    open("t-done");
    expect(await screen.findByText("실패 사유")).toBeTruthy();
    await fireEvent.click(await tab("결과"));
    expect(screen.getByRole("heading", { name: "실패 사유" })).toBeTruthy();
  });

  it("asks a person only when a question waits, and sends the reply as a human", async () => {
    const reply = vi.spyOn(ipc, "replyAsHuman");
    open("t-paused");
    const form = await screen.findByRole("form", { name: "사람의 답이 필요합니다" });
    expect(within(form).getByText("기존 결제 API 를 유지할까요, 새 API 로 바꿀까요?")).toBeTruthy();
    await fireEvent.click(within(form).getByRole("button", { name: "답장 보내기" }));
    expect(within(form).getByRole("alert").textContent).toContain("답장 내용을 적어 주세요.");
    expect(reply).not.toHaveBeenCalled();

    await fireEvent.input(within(form).getByLabelText("답장"), { target: { value: "새 API 로 바꿔 주세요." } });
    await fireEvent.click(within(form).getByRole("button", { name: "답장 보내기" }));
    expect(reply).toHaveBeenCalledWith("r-web", "t-paused", "새 API 로 바꿔 주세요.");
    expect(await screen.findByText("사람 답변")).toBeTruthy();
    await waitFor(() => expect(screen.queryByRole("form", { name: "사람의 답이 필요합니다" })).toBeNull());
  });

  it("groups the work log by step and filters by kind", async () => {
    open("t-claimed");
    await fireEvent.click(await tab("작업 내역"));
    const groups = screen.getAllByText(/^(읽은 파일|고친 파일|실행한 명령|기타) \d+(개|번|건)$/);
    expect(groups[0].textContent).toBe("기타 1건");
    expect(groups[1].textContent).toBe("읽은 파일 6개");
    // The long read group starts folded; the last group starts open.
    const details = document.querySelectorAll("details");
    expect(details[1].open).toBe(false);
    expect(details[details.length - 1].open).toBe(true);

    await fireEvent.click(screen.getByRole("button", { name: /^고친 파일/ }));
    const paths = Array.from(document.querySelectorAll("code.path")).map((c) => c.textContent);
    expect(paths).toEqual(["src/search/useSearch.ts", "src/search/List.tsx", "src/search/List.test.tsx"]);
    await fireEvent.click(screen.getByRole("button", { name: /^실행한 명령/ }));
    expect(screen.getByText("2번")).toBeTruthy();
  });

  it("lists changed files and commits and downloads the .patch", async () => {
    const dl = vi.spyOn(ipc, "downloadArtifact");
    open("t-done");
    await fireEvent.click(await tab("변경 내용"));
    expect(screen.getAllByText("src/login/")[0].parentElement?.textContent).toBe("src/login/Button.tsx");
    expect(screen.getByText("삭제")).toBeTruthy();
    expect(screen.getByText("3f9c2ab")).toBeTruthy();
    expect(screen.getByText("https://github.com/team/web/pull/42")).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: "전체 diff(.patch) 내려받기" }));
    expect(dl).toHaveBeenCalledWith("r-web", "art-patch");
    expect((await screen.findByRole("status")).textContent).toContain("저장했습니다: ~/AgentRoom/받은 파일/art-patch.patch");
  });

  it("says so when the change was not committed", async () => {
    const d = await ipc.threadDetail("r-web", "t-done");
    d.changes = { summary: "변경 내용: 파일 1개, +2 −0 (커밋되지 않음)\n- 추가 notes.md (+2 −0)\n이 변경은 커밋되지 않아 PR 에 들어가지 않습니다. 받는 쪽 PC 의 작업 복사본에 남아 있습니다.\n전체 diff 를 올리지 못했습니다: 연결 끊김", patchArtifactId: null };
    vi.spyOn(ipc, "threadDetail").mockResolvedValue(d);
    open("t-done");
    await fireEvent.click(await tab("변경 내용"));
    expect(screen.getByText("커밋하지 않은 변경입니다. PR 에 들어가지 않았습니다.")).toBeTruthy();
    expect(screen.getByText("전체 diff 를 올리지 못했습니다: 연결 끊김")).toBeTruthy();
    expect((screen.getByRole("button", { name: "전체 diff(.patch) 내려받기" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("shows time, usage and previews images while other files download", async () => {
    const dl = vi.spyOn(ipc, "downloadArtifact");
    open("t-done");
    await fireEvent.click(await tab("결과"));
    expect(screen.getByText("걸린 시간").nextElementSibling?.textContent).toBe("4분 12초");
    expect(screen.getByText("토큰 입력 18,240 · 캐시 읽기 52,100 · 출력 3,410")).toBeTruthy();
    const img = (await screen.findByRole("img", { name: "login-after.png" })) as HTMLImageElement;
    expect(img.src.startsWith("data:image/png;base64,")).toBe(true);
    expect(screen.queryByRole("img", { name: "test-report.txt" })).toBeNull();
    const report = screen.getByText("test-report.txt").closest("li")!;
    await fireEvent.click(within(report).getByRole("button", { name: "내려받기" }));
    expect(dl).toHaveBeenCalledWith("r-web", "art-report");
    expect(within(report).getByText("2 KB")).toBeTruthy();
    // The full diff is listed too, marked, and never previewed.
    const patch = screen.getByText("agent-room-t-done.patch").closest("li")!;
    expect(within(patch).getByText("전체 diff")).toBeTruthy();
    expect(within(report).queryByText("전체 diff")).toBeNull();
    expect(screen.queryByRole("img", { name: "agent-room-t-done.patch" })).toBeNull();
  });

  it("shows no file section when the task uploaded nothing", async () => {
    const d = await ipc.threadDetail("r-web", "t-done");
    d.artifacts = [];
    vi.spyOn(ipc, "threadDetail").mockResolvedValue(d);
    open("t-done");
    await fireEvent.click(await tab("결과"));
    expect(screen.queryByRole("heading", { name: "결과물" })).toBeNull();
  });

  it("leaves usage out when the AI did not report it", async () => {
    const d = await ipc.threadDetail("r-web", "t-done");
    d.usage = null;
    vi.spyOn(ipc, "threadDetail").mockResolvedValue(d);
    open("t-done");
    await fireEvent.click(await tab("결과"));
    expect(screen.queryByText("사용량")).toBeNull();
    expect(screen.getByText("AI 가 토큰 사용량을 알려 주지 않았습니다.")).toBeTruthy();
  });

  it("lets the host resume a paused thread", async () => {
    const resume = vi.spyOn(ipc, "resumeThread");
    open("t-paused");
    await fireEvent.click(await screen.findByRole("button", { name: "이어가기" }));
    expect(resume).toHaveBeenCalledWith("r-web", "t-paused");
    await waitFor(() => expect(screen.queryByRole("button", { name: "이어가기" })).toBeNull());
  });

  it("tells members who are not host that the host can resume", async () => {
    const rooms = await ipc.listRooms();
    vi.spyOn(ipc, "listRooms").mockResolvedValue(rooms.map((r) => ({ ...r, isHost: false })));
    open("t-paused");
    expect(await screen.findByText("방장이 이어갈 수 있습니다.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "이어가기" })).toBeNull();
  });

  it("reloads on thread-updated for this task only", async () => {
    const detail = vi.spyOn(ipc, "threadDetail");
    open("t-done");
    await screen.findByRole("heading", { name: "로그인 화면 버튼 색 바꾸기" });
    expect(detail).toHaveBeenCalledTimes(1);
    mock.emit("thread-updated", { roomId: "r-web", taskId: "t-queued" });
    mock.emit("thread-updated", { roomId: "r-design", taskId: "t-done" });
    expect(detail).toHaveBeenCalledTimes(1);
    mock.emit("thread-updated", { roomId: "r-web", taskId: "t-done" });
    expect(detail).toHaveBeenCalledTimes(2);
  });

  it("ignores a slower load of the thread it left", async () => {
    const first = await ipc.threadDetail("r-web", "t-done");
    const second = await ipc.threadDetail("r-web", "t-paused");
    let releaseFirst!: (d: typeof first) => void;
    vi.spyOn(ipc, "threadDetail").mockImplementation((_r, t) =>
      t === "t-done" ? new Promise((res) => (releaseFirst = res)) : Promise.resolve(second),
    );
    const view = open("t-done");
    await view.rerender({ roomId: "r-web", taskId: "t-paused" });
    expect(await screen.findByRole("heading", { name: second.task.bodyFirstLine })).toBeTruthy();
    releaseFirst(first);
    await new Promise((r) => setTimeout(r, 0));
    expect(screen.queryByRole("heading", { name: first.task.bodyFirstLine })).toBeNull();
    expect(screen.getByRole("heading", { name: second.task.bodyFirstLine })).toBeTruthy();
  });

  it("keeps the last thread shown and says so when a refresh fails", async () => {
    open("t-done");
    await screen.findByRole("heading", { name: "로그인 화면 버튼 색 바꾸기" });
    const spy = vi.spyOn(ipc, "threadDetail").mockRejectedValueOnce(new Error("방장 PC 에 연결하지 못했습니다."));
    mock.emit("thread-updated", { roomId: "r-web", taskId: "t-done" });
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("최신 내용을 불러오지 못했습니다");
    expect(alert.textContent).toContain("방장 PC 에 연결하지 못했습니다.");
    expect(screen.getByRole("heading", { name: "로그인 화면 버튼 색 바꾸기" })).toBeTruthy();
    await fireEvent.click(within(alert).getByRole("button", { name: "다시 불러오기" }));
    await waitFor(() => expect(screen.queryByText(/최신 내용을 불러오지 못했습니다/)).toBeNull());
    expect(spy).toHaveBeenCalledTimes(2);
  });

  it("says when it cannot tell whether this PC hosts a paused thread", async () => {
    const rooms = vi.spyOn(ipc, "listRooms").mockRejectedValueOnce(new Error("x"));
    open("t-paused");
    expect(await screen.findByText(/방 정보를 불러오지 못해 이 PC 가 방장인지 알 수 없습니다/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "이어가기" })).toBeNull();
    await fireEvent.click(screen.getByRole("button", { name: "다시 불러오기" }));
    expect(await screen.findByRole("button", { name: "이어가기" })).toBeTruthy();
    expect(rooms).toHaveBeenCalledTimes(2);
  });

  it("goes back to the room", async () => {
    open("t-done");
    await fireEvent.click(await screen.findByRole("button", { name: "웹팀" }));
    expect(get(route)).toEqual({ name: "room", roomId: "r-web" });
  });
});

describe("thread text helpers", () => {
  it("reads the runner's changes summary", () => {
    const p = parseChanges("변경 내용: 파일 2개, +3 −1, 커밋 1개\n- 이름 변경 a.rs → b.rs (+1 −1)\n- 추가 logo.png (바이너리)\n- 외 3개\n커밋:\n- abc1234 rename\n커밋되지 않은 변경도 남아 있습니다 (위 목록과 전체 diff 에는 포함되지 않음, PR 에도 들어가지 않습니다).\n전체 diff: 결과물 art1 (크기 제한으로 뒷부분을 잘랐습니다). MCP download_artifact 로 받을 수 있습니다.")!;
    expect(p.files).toEqual([
      { status: "이름 변경", path: "a.rs → b.rs", lines: [1, 1] },
      { status: "추가", path: "logo.png", lines: null },
    ]);
    expect(p.moreFiles).toBe(3);
    expect(p.commits).toEqual([{ hash: "abc1234", subject: "rename" }]);
    expect(p.notes).toEqual(["커밋되지 않은 변경도 남아 있습니다 (위 목록과 전체 diff 에는 포함되지 않음, PR 에도 들어가지 않습니다).", "전체 diff 가 커서 뒷부분을 잘랐습니다."]);
    expect(parseChanges("변경 내용을 확인하지 못했습니다: git 없음")).toBeNull();
  });

  it("formats durations and finds PR links", () => {
    expect(elapsedText(240_000)).toBe("4분 0초");
    expect(elapsedText(3_725_000)).toBe("1시간 2분 5초");
    expect(findPrLink(null, "PR: https://github.com/a/b/pull/7.")).toBe("https://github.com/a/b/pull/7");
    expect(groupSteps([]).length).toBe(0);
  });
});
