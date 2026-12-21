import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import Workspace from "./Workspace.svelte";
import { ipc } from "../lib/ipc";
import * as mock from "../lib/mock";
import { WS_ID, WS_PHASES, WS_QUESTION_ID, WS_ROOM, WS_VIEWERS, workspaceFixture } from "../lib/mockWorkspace";
import { route } from "../lib/router";
import type { WorkspaceDetail, WorkspacePhase, WorkspaceView } from "../lib/types";
import { splitPatch } from "../lib/workspaceText";

beforeEach(() => {
  mock.reset();
  route.set({ name: "workspace", roomId: WS_ROOM, workspaceId: WS_ID });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

type Who = "owner" | "participant";

function detailOf(view: WorkspaceView, who: Who): WorkspaceDetail {
  return { view, viewer: { ...WS_VIEWERS[who] } };
}

/** Renders the screen on one phase's fixture (optionally changed first) as `who`. */
async function show(phase: WorkspacePhase, who: Who, change?: (v: WorkspaceView) => void) {
  const view = workspaceFixture(phase);
  change?.(view);
  vi.spyOn(ipc, "workspaceDetail").mockResolvedValue(detailOf(view, who));
  const r = render(Workspace, { roomId: WS_ROOM, workspaceId: WS_ID });
  await screen.findByRole("heading", { level: 1, name: view.title });
  return r;
}

const queueArea = () => screen.getByRole("region", { name: "요청 현황" });
const requestBox = () => screen.getByLabelText("요청 내용") as HTMLTextAreaElement;
const chatBox = () => screen.getByLabelText("대화 내용") as HTMLInputElement;
const button = (name: string) => screen.queryByRole("button", { name });

describe("Workspace", () => {
  it("phase_table: badge, top-left copy and input availability per phase", async () => {
    const expected: Record<WorkspacePhase, { badge: string; copy: string; request: boolean; chat: boolean }> = {
      idle: { badge: "비어 있음", copy: "아직 요청이 없습니다. 아래에 첫 요청을 적어 주세요.", request: true, chat: true },
      queued: { badge: "대기 중", copy: "주인의 PC가 연결되면 시작합니다.", request: true, chat: true },
      running: { badge: "작업 중", copy: "결제 버튼 색을 브랜드 색으로 바꿔 주세요", request: true, chat: true },
      waiting_answer: { badge: "질문 대기", copy: "AI가 답을 기다립니다", request: true, chat: true },
      finishing: { badge: "마무리 중", copy: "PR을 만드는 중입니다.", request: false, chat: true },
      finished: { badge: "종료됨", copy: "https://github.com/team/web/pull/128", request: false, chat: false },
      closed: { badge: "종료됨", copy: "주인이 공동 작업 공간을 닫았습니다.", request: false, chat: false },
    };
    for (const phase of WS_PHASES) {
      const want = expected[phase];
      const { container } = await show(phase, "owner");
      expect(container.querySelector("[data-badge]")?.textContent?.trim(), phase).toBe(want.badge);
      expect(within(queueArea()).getByText(want.copy, { exact: false }), phase).toBeTruthy();
      expect(requestBox().disabled, `${phase} request`).toBe(!want.request);
      expect(chatBox().disabled, `${phase} chat`).toBe(!want.chat);
      cleanup();
      vi.restoreAllMocks();
    }
  });

  it("phase_table: an idle workspace with finished items reads 대기 없음 and shows the last item", async () => {
    const { container } = await show("idle", "owner", (v) => {
      v.history = workspaceFixture("running").history;
    });
    expect(container.querySelector("[data-badge]")?.textContent?.trim()).toBe("대기 없음");
    expect(within(queueArea()).getByText("제목을 한 줄로 줄였습니다.", { exact: false })).toBeTruthy();
  });

  it("owner_vs_participant_buttons", async () => {
    await show("running", "owner");
    for (const name of ["중단", "참여자 관리", "마무리", "닫기"]) expect(button(name), name).toBeTruthy();
    expect(button("나가기")).toBeNull();
    expect(within(queueArea()).getAllByRole("button", { name: "취소" })).toHaveLength(1);
    // While an item runs, finishing and closing wait, and the tooltip says why.
    expect((button("마무리") as HTMLButtonElement).disabled).toBe(true);
    expect((button("닫기") as HTMLButtonElement).disabled).toBe(true);
    expect(button("마무리")!.closest("[title]")?.getAttribute("title")).toBe("실행 중인 요청이 끝나야 할 수 있습니다.");
    cleanup();
    vi.restoreAllMocks();

    await show("queued", "owner");
    expect(within(queueArea()).getAllByRole("button", { name: "취소" })).toHaveLength(2);
    expect((button("마무리") as HTMLButtonElement).disabled).toBe(false);
    cleanup();
    vi.restoreAllMocks();

    await show("queued", "participant", (v) => {
      v.queue.push({ ...v.queue[0], id: "wi-mine", requesterId: "m-junho", requesterName: "준호", body: "결제 버튼에 로딩 표시를 넣어 주세요" });
    });
    for (const name of ["중단", "참여자 관리", "마무리", "닫기"]) expect(button(name), name).toBeNull();
    expect(button("나가기")).toBeTruthy();
    const cancels = within(queueArea()).getAllByRole("button", { name: "취소" });
    expect(cancels).toHaveLength(1);
    expect(cancels[0].closest("li")?.textContent).toContain("결제 버튼에 로딩 표시를 넣어 주세요");
  });

  it("same_dom_except_controls", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date("2026-12-18T02:25:00Z"));
    const strip = (root: HTMLElement): string => {
      const copy = root.cloneNode(true) as HTMLElement;
      copy.querySelectorAll("[data-owner-controls], [data-viewer-controls]").forEach((e) => e.remove());
      return copy.innerHTML.replace(/<!--[^]*?-->/g, "");
    };
    const owner = await show("running", "owner");
    await screen.findByText("결제 버튼 구조를 먼저 살펴봅니다.", { exact: false });
    const a = strip(owner.container);
    cleanup();
    vi.restoreAllMocks();
    const participant = await show("running", "participant");
    await screen.findByText("결제 버튼 구조를 먼저 살펴봅니다.", { exact: false });
    const b = strip(participant.container);
    expect(a.length).toBeGreaterThan(1000);
    expect(b).toBe(a);
  });

  it("ignores_stale_seq_response", async () => {
    const at = (seq: number, title: string): WorkspaceDetail => {
      const v = workspaceFixture("running");
      v.seq = seq;
      v.title = title;
      return detailOf(v, "owner");
    };
    let resolve6!: (d: WorkspaceDetail) => void;
    let resolve7!: (d: WorkspaceDetail) => void;
    const spy = vi
      .spyOn(ipc, "workspaceDetail")
      .mockResolvedValueOnce(at(5, "순번 5"))
      .mockReturnValueOnce(new Promise((r) => (resolve6 = r)))
      .mockReturnValueOnce(new Promise((r) => (resolve7 = r)));
    render(Workspace, { roomId: WS_ROOM, workspaceId: WS_ID });
    await screen.findByRole("heading", { level: 1, name: "순번 5" });

    mock.emit("workspace-updated", { roomId: WS_ROOM, workspaceId: WS_ID, seq: 6 });
    mock.emit("workspace-updated", { roomId: WS_ROOM, workspaceId: WS_ID, seq: 7 });
    // An older or equal seq, or another workspace, does not refetch.
    mock.emit("workspace-updated", { roomId: WS_ROOM, workspaceId: WS_ID, seq: 5 });
    mock.emit("workspace-updated", { roomId: WS_ROOM, workspaceId: "w-other", seq: 99 });
    expect(spy).toHaveBeenCalledTimes(3);

    resolve7(at(7, "순번 7"));
    await screen.findByRole("heading", { level: 1, name: "순번 7" });
    resolve6(at(6, "순번 6"));
    await new Promise((r) => setTimeout(r, 20));
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("순번 7");

    // Once at 7, a wake for 7 is not news.
    mock.emit("workspace-updated", { roomId: WS_ROOM, workspaceId: WS_ID, seq: 7 });
    expect(spy).toHaveBeenCalledTimes(3);
  });

  it("answer_box_for_everyone", async () => {
    const post = vi.spyOn(ipc, "workspacePost").mockResolvedValue(undefined);
    await show("waiting_answer", "participant");
    const chat = screen.getByRole("region", { name: "공동 대화" });
    const question = within(chat).getByText("브랜드 색이 #3B5BDB와 #4C6EF5 두 가지인데, 어느 쪽으로 할까요?");
    const form = within(chat).getByRole("form", { name: "AI 질문에 답하기" });
    // The box sits right under the question.
    expect(question.compareDocumentPosition(form) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    await fireEvent.input(within(form).getByLabelText("답"), { target: { value: "#4C6EF5로 해 주세요" } });
    await fireEvent.click(within(form).getByRole("button", { name: "답 보내기" }));
    await waitFor(() => expect(post).toHaveBeenCalledWith(WS_ROOM, WS_ID, "#4C6EF5로 해 주세요", WS_QUESTION_ID));
  });

  it("paused_item_resume: only the owner sees 이어 가기 and it resumes the item", async () => {
    const resume = vi.spyOn(ipc, "workspaceResume").mockResolvedValue(undefined);
    await show("running", "owner", (v) => {
      v.paused = true;
    });
    expect(within(queueArea()).getByText("대화 상한에 닿아 멈췄습니다")).toBeTruthy();
    await fireEvent.click(button("이어 가기")!);
    await waitFor(() => expect(resume).toHaveBeenCalledWith(WS_ROOM, WS_ID));
    cleanup();
    vi.restoreAllMocks();

    await show("running", "participant", (v) => {
      v.paused = true;
    });
    expect(within(queueArea()).getByText("대화 상한에 닿아 멈췄습니다")).toBeTruthy();
    expect(button("이어 가기")).toBeNull();
    cleanup();
    vi.restoreAllMocks();

    await show("running", "owner");
    expect(button("이어 가기")).toBeNull();
  });

  it("closed_question_has_no_reply_box: a question whose item ended is shown as closed", async () => {
    await show("idle", "participant", (v) => {
      v.conversation.push({ id: "wq-old", kind: "question", authorName: "코더 (AI)", authorId: null, itemId: "old", replyTo: null, body: "아무도 답하지 않은 질문", answered: true, at: 1 });
      v.openQuestionId = null;
    });
    const chat = screen.getByRole("region", { name: "공동 대화" });
    expect(within(chat).getByText("아무도 답하지 않은 질문")).toBeTruthy();
    expect(within(chat).queryByRole("form", { name: "AI 질문에 답하기" })).toBeNull();
    expect(within(chat).queryByText("답을 기다립니다")).toBeNull();
  });

  it("offline_owner_notice", async () => {
    await show("queued", "participant");
    expect(within(queueArea()).getByText("주인의 PC가 연결되면 시작합니다.")).toBeTruthy();
    cleanup();
    vi.restoreAllMocks();
    await show("queued", "participant", (v) => {
      v.owner.online = true;
      v.members[0].online = true;
    });
    expect(screen.queryByText("주인의 PC가 연결되면 시작합니다.")).toBeNull();
  });

  it("sends requests and chat, and refetches the patch only when its artifact changes", async () => {
    const request = vi.spyOn(ipc, "workspaceRequest").mockResolvedValue(undefined);
    const patch = vi.spyOn(ipc, "workspacePatch");
    await show("running", "owner");
    await waitFor(() => expect(patch).toHaveBeenCalledTimes(1));
    await fireEvent.input(requestBox(), { target: { value: "결제 완료 문구도 바꿔 주세요" } });
    await fireEvent.click(screen.getByRole("button", { name: "요청 보내기" }));
    await waitFor(() => expect(request).toHaveBeenCalledWith(WS_ROOM, WS_ID, "결제 완료 문구도 바꿔 주세요"));
    // The same patch after a refetch is not fetched again.
    const again = workspaceFixture("running");
    again.seq = 2;
    vi.mocked(ipc.workspaceDetail).mockResolvedValue(detailOf(again, "owner"));
    mock.emit("workspace-updated", { roomId: WS_ROOM, workspaceId: WS_ID, seq: 2 });
    await waitFor(() => expect(ipc.workspaceDetail).toHaveBeenCalledTimes(3));
    await new Promise((r) => setTimeout(r, 20));
    expect(patch).toHaveBeenCalledTimes(1);
  });

  it("shows the diff by file with added and removed lines", async () => {
    await show("running", "owner");
    await fireEvent.click(screen.getByRole("tab", { name: /변경 내용/ }));
    const diff = await screen.findByRole("region", { name: "diff" });
    await waitFor(() => expect(diff.querySelectorAll(".add").length).toBeGreaterThan(0));
    expect(diff.querySelectorAll(".del").length).toBeGreaterThan(0);
    expect(diff.textContent).toContain("src/pay/old.css");
  });
});

describe("Workspace patch retry", () => {
  it("offers 다시 시도 when the patch fails, and refetches it", async () => {
    const patch = vi.spyOn(ipc, "workspacePatch").mockRejectedValueOnce({ code: "error", message: "결과물을 찾지 못했습니다." });
    await show("running", "owner");
    await fireEvent.click(screen.getByRole("tab", { name: /변경 내용/ }));
    await fireEvent.click(await screen.findByRole("button", { name: "다시 시도" }));
    await screen.findByRole("region", { name: "diff" });
    expect(patch).toHaveBeenCalledTimes(2);
  });
});

describe("splitPatch", () => {
  it("splits a patch by file and keeps the deleted file's old path", () => {
    const files = splitPatch(mockPatch());
    expect(files.map((f) => f.path)).toEqual(["src/a.ts", "src/gone.css"]);
    expect(files[0].lines.map((l) => l.kind)).toEqual(["hunk", "ctx", "del", "add"]);
  });
});

function mockPatch(): string {
  return [
    "diff --git a/src/a.ts b/src/a.ts",
    "index 1..2 100644",
    "--- a/src/a.ts",
    "+++ b/src/a.ts",
    "@@ -1,2 +1,2 @@",
    " keep",
    "-old",
    "+new",
    "diff --git a/src/gone.css b/src/gone.css",
    "--- a/src/gone.css",
    "+++ /dev/null",
    "@@ -1 +0,0 @@",
    "-.x {}",
    "",
  ].join("\n");
}
