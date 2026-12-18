<script lang="ts">
  import Button from "./Button.svelte";
  import Notice from "./Notice.svelte";
  import Spinner from "./Spinner.svelte";
  import { toAppError } from "../lib/ipc";
  import { clock, elapsedText } from "../lib/threadText";
  import type { WorkspaceView, WorkspaceViewer, WsItemDto } from "../lib/types";

  // 지금 처리 중과 대기열 (spec §9.2, §9.3), with the request box under them. Everything that
  // depends on who is looking sits inside `data-owner-controls` / `data-viewer-controls`.
  let {
    view,
    viewer,
    onrequest,
    oncancel,
    onstop,
    onresume,
  }: {
    view: WorkspaceView;
    viewer: WorkspaceViewer;
    onrequest: (body: string) => Promise<void>;
    oncancel: (itemId: string) => Promise<void>;
    onstop: (itemId: string) => Promise<void>;
    onresume: () => Promise<void>;
  } = $props();

  const REQUEST_PHASES = ["idle", "queued", "running", "waiting_answer"];
  const canRequest = $derived(REQUEST_PHASES.includes(view.phase));
  const hasItems = $derived(view.current !== null || view.queue.length > 0 || view.history.length > 0);
  const lastDone = $derived(view.history.length > 0 ? view.history[view.history.length - 1] : null);

  let now = $state(Date.now());
  $effect(() => {
    if (!view.current) return;
    now = Date.now();
    const t = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(t);
  });

  let body = $state("");
  let busy = $state(false);
  let error: string | null = $state(null);

  async function run(fn: () => Promise<void>): Promise<void> {
    busy = true;
    error = null;
    try {
      await fn();
    } catch (e) {
      error = toAppError(e).message;
    } finally {
      busy = false;
    }
  }

  async function submit(e: SubmitEvent): Promise<void> {
    e.preventDefault();
    if (!body.trim()) {
      error = "요청 내용을 적어 주세요.";
      return;
    }
    await run(async () => {
      await onrequest(body.trim());
      body = "";
    });
  }

  const ended = $derived(view.phase === "finishing" || view.phase === "finished" || view.phase === "closed");
  let copied = $state(false);
  async function copyPr(url: string): Promise<void> {
    try {
      await navigator.clipboard.writeText(url);
      copied = true;
    } catch {
      copied = false;
    }
  }

  const canCancel = (it: WsItemDto) => viewer.isOwner || it.requesterId === viewer.memberId;
  const firstLine = (s: string) => s.split("\n")[0];
  const endLabel: Record<WsItemDto["state"], string> = { queued: "대기", running: "처리 중", done: "완료", failed: "실패", cancelled: "취소됨", stopped: "중단됨" };

  const hint = $derived(
    view.phase === "finishing" ? "마무리하는 동안에는 새 요청을 받지 않습니다." : canRequest ? "" : "끝난 공동 작업 공간이라 읽기만 할 수 있습니다.",
  );
</script>

<section class="queue" aria-label="요청 현황">
  <div class="status">
    {#if view.current}
      {@const cur = view.current}
      <h2 class="section-title">지금 처리 중</h2>
      <div class="card now" class:asking={view.phase === "waiting_answer"}>
        <div class="who">
          <strong>{cur.requesterName}</strong>
          <span class="elapsed">{cur.startedAt ? elapsedText(now - cur.startedAt) : "시작 전"}</span>
        </div>
        <p class="body">{firstLine(cur.body)}</p>
        {#if view.paused}
          <p class="paused-note">대화 상한에 닿아 멈췄습니다</p>
        {:else if view.phase === "waiting_answer"}
          <p class="asking-note"><span class="pulse" aria-hidden="true"></span>AI 가 답을 기다립니다</p>
        {/if}
        {#if viewer.isOwner}
          <div class="card-actions" data-owner-controls>
            {#if view.paused}
              <Button disabled={busy} onclick={() => void run(onresume)}>이어 가기</Button>
            {/if}
            <Button variant="danger" disabled={busy} onclick={() => void run(() => onstop(cur.id))}>중단</Button>
          </div>
        {/if}
      </div>
    {:else if view.phase === "finishing"}
      <div class="card plain"><Spinner /><p>PR 을 만드는 중입니다.</p></div>
    {:else if view.phase === "finished"}
      <div class="card plain col">
        <p>공동 작업 공간을 마무리하고 PR 을 만들었습니다.</p>
        {#if view.prUrl}
          {@const url = view.prUrl}
          <div class="pr-line">
            <code class="pr">{url}</code>
            <Button variant="plain" icon={copied ? "check" : "copy"} onclick={() => void copyPr(url)}>{copied ? "복사했습니다" : "주소 복사"}</Button>
          </div>
        {/if}
      </div>
    {:else if view.phase === "closed"}
      <div class="card plain"><p>{view.endNote ?? "주인이 공동 작업 공간을 닫았습니다."}</p></div>
    {:else if !hasItems}
      <div class="card plain empty"><p>아직 요청이 없습니다. 아래에 첫 요청을 적어 주세요.</p></div>
    {:else if view.phase === "idle" && lastDone}
      <h2 class="section-title">마지막으로 끝난 요청</h2>
      <div class="card">
        <div class="who">
          <strong>{lastDone.requesterName}</strong>
          <span class="elapsed">{endLabel[lastDone.state]}{lastDone.endedAt ? ` · ${clock(lastDone.endedAt)}` : ""}</span>
        </div>
        <p class="body">{firstLine(lastDone.body)}</p>
        {#if lastDone.result}<p class="result">{lastDone.result}</p>{/if}
      </div>
    {/if}

    {#if view.phase === "queued" && !view.owner.online}
      <Notice tone="network" text="주인의 PC 가 연결되면 시작합니다." />
    {/if}

    {#if view.queue.length > 0}
      <h2 class="section-title list-title">대기열 <span class="n">{view.queue.length}</span></h2>
      <ol class="group items">
        {#each view.queue as it, i (it.id)}
          <li class="row item">
            <span class="num">{i + 1}</span>
            <span class="text">
              <strong>{it.requesterName}</strong>
              <span class="ib">{firstLine(it.body)}</span>
            </span>
            {#if canCancel(it)}
              <span data-viewer-controls>
                <Button variant="plain" disabled={busy} onclick={() => void run(() => oncancel(it.id))}>취소</Button>
              </span>
            {/if}
          </li>
        {/each}
      </ol>
    {/if}

    {#if ended && view.history.length > 0}
      <h2 class="section-title list-title">끝난 요청 <span class="n">{view.history.length}</span></h2>
      <ol class="group items done-items">
        {#each view.history.slice(-5) as it (it.id)}
          <li class="row item">
            <span class="text">
              <strong>{it.requesterName}</strong>
              <span class="ib">{firstLine(it.body)}</span>
            </span>
            <span class="state {it.state}">{endLabel[it.state]}</span>
          </li>
        {/each}
      </ol>
    {/if}
  </div>

  <form class="ask" onsubmit={submit}>
    <label class="visually-hidden" for="ws-request">요청 내용</label>
    <textarea
      id="ws-request"
      rows={canRequest ? 2 : 1}
      placeholder={canRequest ? "AI 에게 맡길 일을 적어 주세요" : hint}
      bind:value={body}
      disabled={!canRequest || busy}
      aria-invalid={error ? "true" : undefined}
    ></textarea>
    {#if canRequest}<Button type="submit" variant="primary" disabled={busy}>요청 보내기</Button>{/if}
  </form>
  {#if error}<div class="err"><Notice tone="error" text={error} /></div>{/if}
</section>

<style>
  .queue {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    min-height: 0;
  }
  .status {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    min-height: 0;
    overflow-y: auto;
  }
  .section-title {
    margin: 0 0 0 var(--space-1);
    font-size: var(--text-body);
  }
  .list-title {
    margin-top: var(--space-1);
  }
  .n {
    margin-left: 4px;
    color: var(--text-tertiary);
    font-weight: 500;
  }
  .card {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 12px 14px;
    border: 1px solid var(--separator);
    border-radius: var(--radius-group);
    background: var(--bg-group);
  }
  .card p {
    margin: 0;
  }
  .card.now {
    border-color: color-mix(in srgb, var(--accent) 45%, var(--separator));
    box-shadow: inset 3px 0 0 var(--accent);
  }
  .card.now.asking {
    border-color: color-mix(in srgb, var(--warn) 55%, var(--separator));
    box-shadow: inset 3px 0 0 var(--warn);
  }
  .card.plain {
    flex-direction: row;
    align-items: center;
    gap: 10px;
    color: var(--text-secondary);
  }
  .card.col {
    flex-direction: column;
    align-items: flex-start;
  }
  .card.empty {
    padding: 18px 14px;
    border-style: dashed;
    background: transparent;
  }
  .who {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }
  .elapsed {
    margin-left: auto;
    color: var(--text-secondary);
    font-variant-numeric: tabular-nums;
  }
  .body {
    overflow: hidden;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
  }
  .result {
    color: var(--text-secondary);
  }
  .paused-note {
    color: var(--warn);
    font-weight: 600;
  }
  .asking-note {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--warn);
    font-weight: 600;
  }
  .pulse {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--warn);
    animation: pulse 1.6s ease-in-out infinite;
  }
  @keyframes pulse {
    50% {
      opacity: 0.35;
    }
  }
  .card-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 4px;
  }
  .pr-line {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    width: 100%;
  }
  .pr {
    flex: 1;
    min-width: 0;
    font-family: var(--font-mono);
    font-size: 14px;
    color: var(--text);
    word-break: break-all;
  }
  .items {
    margin: 0;
    padding: 0;
    list-style: none;
    flex: none;
  }
  .item {
    min-height: 44px;
    gap: 10px;
    --row-inset: 44px;
  }
  .num {
    flex: none;
    width: 22px;
    height: 22px;
    border-radius: 50%;
    background: var(--bg-field);
    color: var(--text-secondary);
    font-size: var(--text-body);
    font-weight: 600;
    line-height: 22px;
    text-align: center;
  }
  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    gap: 8px;
  }
  .text strong {
    flex: none;
  }
  .ib {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    color: var(--text-secondary);
  }
  .ask {
    display: flex;
    align-items: flex-end;
    gap: var(--space-2);
    flex: none;
  }
  textarea {
    flex: 1;
    min-width: 0;
    min-height: 56px;
    padding: 7px 10px;
    border-radius: var(--radius);
    border: 1px solid var(--separator-strong);
    background: var(--bg-control);
    font-size: var(--text-body);
    line-height: 1.5;
    resize: none;
  }
  textarea:focus {
    outline: none;
    border-color: var(--accent);
    box-shadow: 0 0 0 3px var(--focus);
  }
  textarea:disabled {
    min-height: 36px;
    background: var(--bg-field);
  }
  .done-items .item {
    min-height: 40px;
  }
  .state {
    flex: none;
    color: var(--text-secondary);
  }
  .state.done {
    color: var(--ok);
  }
  .state.failed,
  .state.stopped {
    color: var(--danger);
  }
</style>
