<script lang="ts">
  import Button from "../components/Button.svelte";
  import ChangesView from "../components/ChangesView.svelte";
  import DiffView from "../components/DiffView.svelte";
  import Icon from "../components/Icon.svelte";
  import Notice from "../components/Notice.svelte";
  import Spinner from "../components/Spinner.svelte";
  import StepList from "../components/StepList.svelte";
  import WorkspaceChat from "../components/WorkspaceChat.svelte";
  import WorkspaceMembers from "../components/WorkspaceMembers.svelte";
  import WorkspaceQueue from "../components/WorkspaceQueue.svelte";
  import { ipc, onWorkspaceUpdated, toAppError } from "../lib/ipc";
  import { navigate } from "../lib/router";
  import type { PatchText, WorkspaceDetail } from "../lib/types";
  import { phaseLabel } from "../lib/workspaceText";

  // 공동 작업 공간 (spec §9.2, §9.3): the queue and the shared chat on the left, the work log and
  // the changes on the right. Every participant sees the same screen; only the controls inside
  // `data-owner-controls` / `data-viewer-controls` differ.
  let { roomId, workspaceId }: { roomId: string; workspaceId: string } = $props();

  type Tab = "log" | "changes";
  type Confirm = "finish" | "close" | "leave";

  const RUNNING_TIP = "실행 중인 요청이 끝나야 할 수 있습니다.";

  let detail = $state<WorkspaceDetail | null>(null);
  let roomName: string | null = $state(null);
  let loadError: string | null = $state(null);
  let tab: Tab = $state("log");
  let showMembers = $state(false);
  let confirming: Confirm | null = $state(null);
  let acting = $state(false);
  let actionError: string | null = $state(null);

  let patch: PatchText | null = $state(null);
  let patchError: string | null = $state(null);
  let pickedFile: string | null = $state(null);
  /** The artifact the patch on screen (or on its way) belongs to; not reactive on purpose. */
  let patchFor: string | null = null;

  /** Fetches the snapshot; a response older than the one on screen is dropped (Review Focus 4). */
  async function load(): Promise<void> {
    const [r, w] = [roomId, workspaceId];
    try {
      const d = await ipc.workspaceDetail(r, w);
      if (r !== roomId || w !== workspaceId) return;
      if (detail && d.view.seq < detail.view.seq) return;
      detail = d;
      loadError = null;
    } catch (e) {
      if (r !== roomId || w !== workspaceId) return;
      loadError = toAppError(e).message;
    }
  }

  $effect(() => {
    void roomId;
    void workspaceId;
    detail = null;
    loadError = null;
    tab = "log";
    showMembers = false;
    confirming = null;
    patch = null;
    patchFor = null;
    pickedFile = null;
    void load();
    ipc
      .listRooms()
      .then((rooms) => (roomName = rooms.find((x) => x.roomId === roomId)?.name ?? null))
      .catch(() => (roomName = null));
    // Refetch only for news: a wake whose seq is not above the screen's is ignored.
    return onWorkspaceUpdated((e) => {
      if (e.roomId !== roomId || e.workspaceId !== workspaceId) return;
      if (detail && e.seq <= detail.view.seq) return;
      void load();
    });
  });

  // The diff is fetched again only when the snapshot points at another patch artifact.
  $effect(() => {
    const id = detail?.view.changes?.patchArtifactId ?? null;
    if (id === patchFor) return;
    patchFor = id;
    loadPatch(id);
  });

  function loadPatch(id: string | null): void {
    patch = null;
    patchError = null;
    if (!id) return;
    ipc
      .workspacePatch(roomId, id)
      .then((p) => {
        if (patchFor === id) patch = p;
      })
      .catch((e) => {
        if (patchFor === id) patchError = toAppError(e).message;
      });
  }

  const view = $derived(detail?.view ?? null);
  const viewer = $derived(detail?.viewer ?? null);
  const hasItems = $derived(view !== null && (view.current !== null || view.queue.length > 0 || view.history.length > 0));
  const running = $derived(view?.current != null);

  async function act(fn: () => Promise<void>): Promise<void> {
    acting = true;
    actionError = null;
    try {
      await fn();
    } catch (e) {
      actionError = toAppError(e).message;
    } finally {
      acting = false;
    }
  }

  const request = async (body: string) => {
    await ipc.workspaceRequest(roomId, workspaceId, body);
    await load();
  };
  const cancel = async (itemId: string) => {
    await ipc.workspaceCancel(roomId, workspaceId, itemId);
    await load();
  };
  const stop = async (itemId: string) => {
    await ipc.workspaceStop(roomId, workspaceId, itemId);
    await load();
  };
  const resume = async () => {
    await ipc.workspaceResume(roomId, workspaceId);
    await load();
  };
  const post = async (body: string, replyTo?: string) => {
    await ipc.workspacePost(roomId, workspaceId, body, replyTo);
    await load();
  };

  function confirmNow(): void {
    const what = confirming;
    void act(async () => {
      if (what === "finish") await ipc.workspaceFinish(roomId, workspaceId);
      else if (what === "close") await ipc.workspaceClose(roomId, workspaceId);
      else if (what === "leave") {
        await ipc.workspaceLeave(roomId, workspaceId);
        navigate({ name: "room", roomId });
        return;
      }
      confirming = null;
      await load();
    });
  }

  const confirmText: Record<Confirm, { text: string; button: string }> = {
    finish: { text: "마무리하면 남은 대기 요청을 취소하고, 지금까지의 커밋으로 PR 을 만듭니다.", button: "마무리 시작" },
    close: { text: "닫으면 PR 을 만들지 않고 공동 작업 공간을 끝냅니다. 남은 대기 요청은 취소됩니다.", button: "공간 닫기" },
    leave: { text: "나가면 이 공동 작업 공간을 더는 볼 수 없고, 내 대기 요청은 취소됩니다.", button: "공간 나가기" },
  };

  function pick(path: string): void {
    pickedFile = pickedFile === path ? null : path;
  }
</script>

<div class="ws">
  <nav class="crumb" aria-label="위치">
    <button type="button" class="back" onclick={() => navigate({ name: "room", roomId })}>
      <Icon name="back" />{roomName ?? "방"}
    </button>
  </nav>

  {#if loadError && !view}
    <Notice tone="error" text={loadError}>
      <div><Button onclick={() => void load()}>다시 시도</Button></div>
    </Notice>
  {:else if !view || !viewer}
    <div class="group"><div class="row muted"><Spinner /> 공동 작업 공간을 불러오는 중입니다.</div></div>
  {:else}
    <header class="head">
      <div class="title-line">
        <h1>{view.title}</h1>
        <span class="badge {view.phase}" data-badge><span class="dot"></span>{phaseLabel(view.phase, hasItems)}</span>
        {#if view.state === "open"}
          {#if viewer.isOwner}
            <div class="controls" data-owner-controls>
              <Button onclick={() => (showMembers = !showMembers)}>참여자 관리</Button>
              <span title={running ? RUNNING_TIP : undefined}><Button disabled={running || acting} onclick={() => (confirming = "finish")}>마무리</Button></span>
              <span title={running ? RUNNING_TIP : undefined}><Button disabled={running || acting} onclick={() => (confirming = "close")}>닫기</Button></span>
            </div>
          {:else}
            <div class="controls" data-viewer-controls>
              <Button onclick={() => (confirming = "leave")}>나가기</Button>
            </div>
          {/if}
        {/if}
      </div>
      <div class="meta">
        <span class="where">
          <span>{view.capability}</span>
          <span><code>{view.folderName}</code></span>
          <span><code>{view.branch}</code></span>
        </span>
        <ul class="people" aria-label="참여자">
          {#each view.members as m (m.memberId)}
            <li class:off={!m.online}>
              <span class="dot" aria-hidden="true"></span>{m.name}{#if m.role === "owner"}<span class="role">주인</span>{/if}
              <span class="visually-hidden">{m.online ? "연결됨" : "연결 안 됨"}</span>
            </li>
          {/each}
        </ul>
      </div>
    </header>

    {#if confirming}
      <div class="confirm" role="alertdialog" aria-label={confirmText[confirming].button} data-viewer-controls>
        <p>{confirmText[confirming].text}</p>
        <Button onclick={() => (confirming = null)}>취소</Button>
        <Button variant={confirming === "finish" ? "primary" : "danger"} disabled={acting} onclick={confirmNow}>{confirmText[confirming].button}</Button>
      </div>
    {/if}
    {#if actionError}<div class="gap" data-viewer-controls><Notice tone="error" text={actionError} /></div>{/if}
    {#if loadError}
      <p class="refresh-err" role="alert">
        <span>최신 내용을 불러오지 못했습니다. 아래는 마지막으로 받은 내용입니다. ({loadError})</span>
        <Button variant="plain" onclick={() => void load()}>다시 불러오기</Button>
      </p>
    {/if}
    {#if showMembers && viewer.isOwner}
      <div class="gap" data-owner-controls>
        <WorkspaceMembers {roomId} {view} onclose={() => (showMembers = false)} onchanged={() => void load()} />
      </div>
    {/if}

    <div class="cols">
      <div class="left">
        <WorkspaceQueue {view} {viewer} onrequest={request} oncancel={cancel} onstop={stop} onresume={resume} />
        <WorkspaceChat {view} onpost={post} />
      </div>

      <div class="right">
        <div class="tabs" role="tablist" aria-label="작업 보기">
          <button type="button" role="tab" id="ws-tab-log" aria-selected={tab === "log"} aria-controls="ws-panel" onclick={() => (tab = "log")}>
            작업 기록{#if view.steps.length > 0}<span class="count">{view.steps.length}</span>{/if}
          </button>
          <button type="button" role="tab" id="ws-tab-changes" aria-selected={tab === "changes"} aria-controls="ws-panel" onclick={() => (tab = "changes")}>
            변경 내용{#if view.changes}<span class="add">+{view.changes.totalAdded}</span><span class="del">−{view.changes.totalRemoved}</span>{/if}
          </button>
        </div>
        <div class="panel" role="tabpanel" id="ws-panel" aria-labelledby={tab === "log" ? "ws-tab-log" : "ws-tab-changes"}>
          {#if tab === "log"}
            {#if view.stepsTruncated}<p class="note">오래된 작업 기록은 생략했습니다.</p>{/if}
            {#if view.steps.length === 0}
              <div class="group">
                <p class="row muted">
                  {view.current
                    ? "AI 가 막 시작했습니다. 읽은 파일, 고친 파일, 실행한 명령이 곧 여기에 쌓입니다."
                    : view.state === "open"
                      ? "요청을 처리하면 AI 가 읽은 파일, 고친 파일, 실행한 명령이 여기에 쌓입니다."
                      : "남은 작업 기록이 없습니다."}
                </p>
              </div>
            {:else}
              <div class="log"><StepList steps={view.steps} /></div>
            {/if}
          {:else}
            <ChangesView {roomId} ws={view.changes} picked={pickedFile} onpick={pick} prLink={view.prUrl} />
            {#if view.changes}
              <div class="diff-block">
                <div class="diff-head">
                  <h3 class="section-title">diff{pickedFile ? ` · ${pickedFile}` : ""}</h3>
                  {#if pickedFile}<Button variant="plain" onclick={() => (pickedFile = null)}>전체 보기</Button>{/if}
                </div>
                {#if patchError}
                  <Notice tone="error" text={patchError}>
                    <div><Button onclick={() => loadPatch(patchFor)}>다시 불러오기</Button></div>
                  </Notice>
                {:else if !view.changes.patchArtifactId}
                  <p class="note">diff 가 아직 올라오지 않았습니다.</p>
                {:else if !patch}
                  <p class="note"><Spinner /> diff 를 불러오는 중입니다.</p>
                {:else}
                  <DiffView text={patch.text} truncated={patch.truncated || view.changes.patchTruncated} only={pickedFile} />
                {/if}
              </div>
            {/if}
          {/if}
        </div>
      </div>
    </div>
  {/if}
</div>

<style>
  .ws {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }
  .crumb {
    margin: calc(-1 * var(--space-2)) 0 var(--space-1) -8px;
  }
  .back {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 28px;
    padding: 0 8px 0 4px;
    border: none;
    border-radius: var(--radius);
    background: transparent;
    color: var(--accent);
    font-size: var(--text-body);
    cursor: default;
  }
  .back:hover {
    background: var(--accent-soft);
  }
  .muted {
    color: var(--text-secondary);
    gap: 10px;
  }
  p.row {
    margin: 0;
  }
  .head {
    flex: none;
    margin-bottom: var(--space-3);
  }
  .title-line {
    display: flex;
    align-items: center;
    min-height: 36px;
    gap: var(--space-3);
  }
  h1 {
    min-width: 0;
    margin: 0;
    font-size: var(--text-title);
    font-weight: 700;
    line-height: 1.3;
    letter-spacing: -0.01em;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .badge {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex: none;
    padding: 2px 10px 2px 8px;
    border-radius: 12px;
    background: var(--bg-field);
    color: var(--text-secondary);
    font-size: var(--text-body);
    font-weight: 500;
  }
  .dot {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--text-tertiary);
  }
  .badge.queued {
    color: var(--text);
  }
  .badge.queued .dot {
    background: var(--text-secondary);
  }
  .badge.running {
    background: var(--accent-soft);
    color: var(--accent);
  }
  .badge.running .dot {
    background: var(--accent);
  }
  .badge.waiting_answer {
    background: color-mix(in srgb, var(--warn) 16%, transparent);
    color: var(--warn);
    font-weight: 600;
  }
  .badge.waiting_answer .dot {
    background: var(--warn);
  }
  .badge.finishing .dot {
    background: var(--warn);
  }
  .badge.finished .dot {
    background: var(--ok);
  }
  .controls {
    display: flex;
    gap: var(--space-2);
    margin-left: auto;
    flex: none;
  }
  .controls span {
    display: inline-flex;
  }
  .meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 4px var(--space-3);
    margin-top: 6px;
    color: var(--text-secondary);
  }
  .where {
    display: flex;
    flex-wrap: wrap;
    min-width: 0;
  }
  .where > span + span::before {
    content: "·";
    margin: 0 8px;
    color: var(--text-tertiary);
  }
  code {
    font-family: var(--font-mono);
    font-size: 14px;
  }
  .people {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    margin: 0;
    padding: 0;
    list-style: none;
    color: var(--text);
  }
  .people li {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  .people .dot {
    background: var(--ok);
  }
  .people .off {
    color: var(--text-secondary);
  }
  .people .off .dot {
    background: transparent;
    box-shadow: inset 0 0 0 1.5px var(--text-tertiary);
  }
  .role {
    padding: 0 5px;
    border-radius: 4px;
    background: var(--bg-field);
    color: var(--text-secondary);
    font-size: var(--text-body);
  }
  .confirm {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    flex: none;
    margin-bottom: var(--space-3);
    padding: 10px 12px 10px 14px;
    border-radius: var(--radius);
    border-left: 3px solid var(--warn);
    background: color-mix(in srgb, var(--warn) 10%, transparent);
  }
  .confirm p {
    flex: 1;
    margin: 0;
  }
  .gap {
    flex: none;
    margin-bottom: var(--space-3);
  }
  .refresh-err {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    margin: 0 0 var(--space-3);
    color: var(--danger);
  }
  .refresh-err span {
    flex: 1;
    min-width: 0;
  }
  .cols {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: minmax(0, 5fr) minmax(0, 6fr);
    gap: var(--space-4);
  }
  .left {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    min-width: 0;
    grid-template-rows: minmax(0, auto) minmax(220px, 1fr);
    gap: var(--space-3);
    min-height: 0;
  }
  .right {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }
  .tabs {
    display: flex;
    gap: var(--space-4);
    flex: none;
    border-bottom: 1px solid var(--separator);
  }
  [role="tab"] {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 36px;
    padding: 0 2px;
    border: none;
    background: none;
    color: var(--text-secondary);
    font-weight: 500;
    cursor: default;
  }
  [role="tab"]:hover {
    color: var(--text);
  }
  [role="tab"][aria-selected="true"] {
    color: var(--text);
    font-weight: 600;
  }
  [role="tab"][aria-selected="true"]::after {
    content: "";
    position: absolute;
    left: 0;
    right: 0;
    bottom: -1px;
    height: 2px;
    border-radius: 1px;
    background: var(--accent);
  }
  .count {
    min-width: 20px;
    padding: 0 6px;
    border-radius: 10px;
    background: var(--bg-field);
    color: var(--text-secondary);
    font-size: var(--text-body);
    line-height: 20px;
    text-align: center;
    font-variant-numeric: tabular-nums;
  }
  .add {
    color: var(--ok);
    font-variant-numeric: tabular-nums;
  }
  .del {
    color: var(--danger);
    font-variant-numeric: tabular-nums;
  }
  .panel {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding-top: var(--space-3);
  }
  /* The 모두 접기 link lines up with the first row of filter chips when they wrap. */
  .log :global(.toolbar) {
    align-items: flex-start;
  }
  .log :global(.toolbar > .link) {
    margin-top: 4px;
  }
  .note {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0 0 var(--space-2);
    color: var(--text-secondary);
  }
  .diff-block {
    margin-top: var(--space-4);
  }
  .diff-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    min-height: 32px;
    margin-bottom: var(--space-2);
  }
  .diff-head .section-title {
    margin: 0 0 0 var(--space-1);
  }
</style>
