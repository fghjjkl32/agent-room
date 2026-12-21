<script lang="ts">
  import Button from "../components/Button.svelte";
  import ChangesView from "../components/ChangesView.svelte";
  import HumanReply from "../components/HumanReply.svelte";
  import Icon from "../components/Icon.svelte";
  import MessageList from "../components/MessageList.svelte";
  import Notice from "../components/Notice.svelte";
  import ResultView from "../components/ResultView.svelte";
  import Spinner from "../components/Spinner.svelte";
  import StepList from "../components/StepList.svelte";
  import ThreadIcon from "../components/ThreadIcon.svelte";
  import { ipc, onEvent, toAppError } from "../lib/ipc";
  import { navigate } from "../lib/router";
  import { dateTime, clock, findPrLink, parseChanges } from "../lib/threadText";
  import type { RoomSummary, TaskState, ThreadDetail } from "../lib/types";

  // One request seen whole (spec §12.4): conversation, progress, work log, code changes, result.
  let { roomId, taskId }: { roomId: string; taskId: string } = $props();

  type Tab = "talk" | "log" | "changes" | "result";

  let detail = $state<ThreadDetail | null>(null);
  let room = $state<RoomSummary | null>(null);
  let loadError: string | null = $state(null);
  /** The room list failed to load and the room is not known: whether this PC hosts is unknown. */
  let roomUnknown = $state(false);
  let tab: Tab = $state("talk");
  let resuming = $state(false);
  let resumeError: string | null = $state(null);

  /** Bumped by every load and thread change: only the latest load may write its result. */
  let loadToken = 0;

  async function load(): Promise<void> {
    const token = ++loadToken;
    const [r, t] = [roomId, taskId];
    try {
      const [d, rooms] = await Promise.all([ipc.threadDetail(r, t), ipc.listRooms().catch(() => null)]);
      if (token !== loadToken) return;
      detail = d;
      if (rooms) room = rooms.find((x) => x.roomId === r) ?? null;
      roomUnknown = rooms === null && room === null;
      loadError = null;
    } catch (e) {
      if (token !== loadToken) return;
      loadError = toAppError(e).message;
    }
  }

  $effect(() => {
    // Another thread: start over on the conversation tab.
    void roomId;
    void taskId;
    detail = null;
    room = null;
    roomUnknown = false;
    loadError = null;
    tab = "talk";
    void load();
    return onEvent("thread-updated", (p) => {
      if (p.roomId === roomId && p.taskId === taskId) void load();
    });
  });

  async function resume(): Promise<void> {
    resuming = true;
    resumeError = null;
    try {
      await ipc.resumeThread(roomId, taskId);
      await load();
    } catch (e) {
      resumeError = toAppError(e).message;
    } finally {
      resuming = false;
    }
  }

  const stateLabel: Record<TaskState, string> = { queued: "대기 중", claimed: "작업 중", paused: "멈춤", done: "완료", failed: "실패" };
  const kindLabel = (k: string) => (k === "code" ? "코드 작업" : k === "lending" ? "빌려주기" : k);

  const question = $derived(detail?.messages.find((m) => m.id === detail?.waitingHumanQuestionId) ?? null);
  const parsedChanges = $derived(detail?.changes ? parseChanges(detail.changes.summary) : null);
  const prLink = $derived(detail ? findPrLink(detail.result, ...detail.messages.filter((m) => m.kind === "result").map((m) => m.body)) : null);

  /** Request → taken → finished, with where the task is now. */
  type Stage = { label: string; note: string; tone: "done" | "now" | "todo" | "warn" | "fail" };
  const stages = $derived.by((): Stage[] => {
    if (!detail) return [];
    const t = detail.task;
    const s = t.state;
    const lastAt = detail.messages.length > 0 ? detail.messages[detail.messages.length - 1].at : t.createdAt;
    const taken: Stage =
      s === "queued" ? { label: "맡음", note: "맡을 에이전트를 기다립니다", tone: "now" } : { label: "맡음", note: t.target, tone: "done" };
    const end: Stage =
      s === "done"
        ? { label: "완료", note: clock(lastAt), tone: "done" }
        : s === "failed"
          ? { label: "실패", note: clock(lastAt), tone: "fail" }
          : s === "paused"
            ? { label: "멈춤", note: "대화 상한에 닿았습니다", tone: "warn" }
            : s === "claimed"
              ? { label: detail.waitingHumanQuestionId ? "답을 기다림" : "작업 중", note: detail.waitingHumanQuestionId ? "사람의 답이 필요합니다" : `작업 기록 ${detail.steps.length}건`, tone: detail.waitingHumanQuestionId ? "warn" : "now" }
              : { label: "끝남", note: "", tone: "todo" };
    return [{ label: "요청", note: `${t.from} · ${clock(t.createdAt)}`, tone: "done" }, taken, end];
  });

  const tabs = $derived.by((): { id: Tab; label: string; count: number | null }[] => [
    { id: "talk", label: "대화", count: detail?.messages.length ?? null },
    { id: "log", label: "작업 기록", count: detail?.steps.length ?? null },
    { id: "changes", label: "변경 내용", count: parsedChanges?.fileCount ?? null },
    { id: "result", label: "결과", count: null },
  ]);

  function onTabKey(e: KeyboardEvent, i: number): void {
    const step = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
    if (!step) return;
    e.preventDefault();
    const next = tabs[(i + step + tabs.length) % tabs.length];
    tab = next.id;
    document.getElementById(`tab-${next.id}`)?.focus();
  }

  function answerNow(): void {
    tab = "talk";
    queueMicrotask(() => document.getElementById("reply-body")?.focus());
  }
</script>

<nav class="crumb" aria-label="위치">
  <button type="button" class="back" onclick={() => navigate({ name: "room", roomId })}>
    <Icon name="back" />{room?.name ?? "방"}
  </button>
</nav>

{#if loadError && !detail}
  <Notice tone="error" text={loadError}>
    <div><Button onclick={() => void load()}>다시 시도</Button></div>
  </Notice>
{:else if !detail}
  <div class="group"><div class="row muted"><Spinner /> 스레드를 불러오는 중입니다.</div></div>
{:else}
  <header class="head">
    <div class="title-line">
      <h1>{detail.task.bodyFirstLine}</h1>
      <span class="state {detail.task.state}"><span class="dot"></span>{stateLabel[detail.task.state]}</span>
    </div>
    <p class="meta">
      <span>{detail.task.from} → {detail.task.target}</span>
      <span>{kindLabel(detail.task.kind)}</span>
      <span>자율 단계 {detail.autonomy}</span>
      <span>{dateTime(detail.task.createdAt)}</span>
    </p>
  </header>

  {#if loadError}
    <p class="refresh-err" role="alert">
      <span>최신 내용을 불러오지 못했습니다. 아래는 마지막으로 받은 내용입니다. ({loadError})</span>
      <Button variant="plain" onclick={() => void load()}>다시 시도</Button>
    </p>
  {/if}

  <section class="progress" aria-labelledby="progress-title">
    <h2 class="visually-hidden" id="progress-title">진행 상태</h2>
    <ol class="stages">
      {#each stages as s, i (i)}
        <li class="stage {s.tone}">
          <span class="mark" aria-hidden="true">
            {#if s.tone === "done"}<Icon name="check" size={12} />{:else if s.tone === "fail"}<Icon name="x" size={12} />{/if}
          </span>
          <span class="s-text">
            <span class="s-label">{s.label}</span>
            {#if s.note}<span class="s-note">{s.note}</span>{/if}
          </span>
        </li>
      {/each}
    </ol>
  </section>

  {#if detail.paused}
    <div class="banner warn" role="status">
      <span class="b-icon"><ThreadIcon name="pause" /></span>
      <div class="b-text">
        <strong>대화 상한에 닿아 멈췄습니다.</strong>
        {#if room?.isHost}
          <span>이어 가면 두 AI가 대화를 계속합니다.</span>
        {:else if roomUnknown}
          <span>방 정보를 불러오지 못해 이 PC가 방장인지 알 수 없습니다. 방장이면 다시 시도를 눌러 방 정보를 불러온 뒤 이어 갈 수 있습니다.</span>
        {:else}
          <span>방장이 이어 갈 수 있습니다.</span>
        {/if}
      </div>
      {#if room?.isHost}<Button variant="primary" disabled={resuming} onclick={() => void resume()}>이어 가기</Button>
      {:else if roomUnknown}<Button onclick={() => void load()}>다시 시도</Button>{/if}
    </div>
    {#if resumeError}<div class="gap"><Notice tone="error" text={resumeError} /></div>{/if}
  {/if}
  {#if detail.waitingHumanQuestionId && tab !== "talk"}
    <div class="banner warn" role="status">
      <span class="b-icon"><ThreadIcon name="person" /></span>
      <div class="b-text"><strong>사람의 답이 필요합니다.</strong><span>AI가 스스로 정하지 못한 질문이 있습니다.</span></div>
      <Button onclick={answerNow}>대화에서 답하기</Button>
    </div>
  {/if}

  <div class="tabs" role="tablist" aria-label="스레드 보기">
    {#each tabs as t, i (t.id)}
      <button
        type="button"
        role="tab"
        id="tab-{t.id}"
        aria-selected={tab === t.id}
        aria-controls="panel-{t.id}"
        tabindex={tab === t.id ? 0 : -1}
        onclick={() => (tab = t.id)}
        onkeydown={(e) => onTabKey(e, i)}
      >
        {t.label}{#if t.count !== null && t.count > 0}<span class="count">{t.count}</span>{/if}
      </button>
    {/each}
  </div>

  <div class="panel" role="tabpanel" id="panel-{tab}" aria-labelledby="tab-{tab}">
    {#if tab === "talk"}
      <MessageList messages={detail.messages} waitingId={detail.waitingHumanQuestionId} />
      {#if detail.waitingHumanQuestionId}
        <div class="reply"><HumanReply {roomId} {taskId} {question} onsent={() => void load()} /></div>
      {/if}
    {:else if tab === "log"}
      {#if detail.steps.length === 0}
        <div class="group">
          <p class="row muted">
            {detail.task.state === "queued" ? "에이전트가 작업을 맡으면 읽은 파일, 고친 파일, 실행한 명령이 여기에 쌓입니다." : "남은 작업 기록이 없습니다."}
          </p>
        </div>
      {:else}
        <StepList steps={detail.steps} />
      {/if}
    {:else if tab === "changes"}
      <ChangesView {roomId} changes={detail.changes} taskKind={detail.task.kind} taskState={detail.task.state} {prLink} />
    {:else}
      <ResultView {roomId} {detail} />
    {/if}
  </div>
{/if}

<style>
  .refresh-err {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    margin: 0 0 var(--space-3);
    font-size: var(--text-small);
    color: var(--danger);
  }
  .refresh-err span {
    flex: 1;
    min-width: 0;
  }
  .crumb {
    margin: calc(-1 * var(--space-2)) 0 var(--space-2) -8px;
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
    font-size: var(--text-small);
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
    margin-bottom: var(--space-3);
  }
  .title-line {
    display: flex;
    align-items: flex-start;
    gap: var(--space-3);
  }
  h1 {
    flex: 1;
    min-width: 0;
    margin: 0;
    font-size: var(--text-title);
    font-weight: 700;
    line-height: 1.3;
    letter-spacing: -0.01em;
  }
  .state {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex: none;
    margin-top: 5px;
    padding: 2px 10px 2px 8px;
    border-radius: 12px;
    background: var(--bg-field);
    font-size: var(--text-small);
    font-weight: 500;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--text-tertiary);
  }
  .claimed .dot {
    background: var(--accent);
  }
  .done .dot {
    background: var(--ok);
  }
  .failed .dot {
    background: var(--danger);
  }
  .paused .dot {
    background: var(--warn);
  }
  .meta {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 0;
    margin: 6px 0 0;
    color: var(--text-secondary);
    font-size: var(--text-small);
  }
  .meta span + span::before {
    content: "·";
    margin: 0 8px;
    color: var(--text-tertiary);
  }
  .progress {
    padding: 14px var(--space-3);
    background: var(--bg-group);
    border: 1px solid var(--separator);
    border-radius: var(--radius-group);
  }
  .stages {
    display: grid;
    grid-template-columns: 1fr 1fr minmax(140px, auto);
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .stage {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
    padding-right: var(--space-3);
  }
  .stage:not(:last-child)::after {
    content: "";
    position: absolute;
    top: 9px;
    left: 28px;
    right: 12px;
    height: 2px;
    border-radius: 1px;
    background: var(--separator-strong);
  }
  .stage.done:not(:last-child)::after {
    background: color-mix(in srgb, var(--ok) 55%, transparent);
  }
  .mark {
    display: grid;
    place-items: center;
    flex: none;
    width: 20px;
    height: 20px;
    border-radius: 50%;
    background: var(--bg-group);
    box-shadow: inset 0 0 0 2px var(--separator-strong);
    color: #fff;
  }
  .done .mark {
    background: var(--ok);
    box-shadow: none;
  }
  .fail .mark {
    background: var(--danger);
    box-shadow: none;
  }
  .now .mark {
    box-shadow: inset 0 0 0 2px var(--accent), inset 0 0 0 5px var(--bg-group), inset 0 0 0 10px var(--accent);
  }
  .warn .mark {
    box-shadow: inset 0 0 0 2px var(--warn), inset 0 0 0 5px var(--bg-group), inset 0 0 0 10px var(--warn);
  }
  .s-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .s-label {
    font-weight: 600;
    font-size: var(--text-small);
  }
  .todo .s-label {
    color: var(--text-tertiary);
  }
  .warn .s-label {
    color: var(--warn);
  }
  .fail .s-label {
    color: var(--danger);
  }
  .s-note {
    color: var(--text-secondary);
    font-size: 12px;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .banner {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-top: var(--space-3);
    padding: 10px 12px 10px 14px;
    border-radius: var(--radius);
    border-left: 3px solid var(--warn);
    background: color-mix(in srgb, var(--warn) 10%, transparent);
  }
  .b-icon {
    flex: none;
    color: var(--warn);
  }
  .b-text {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
  }
  .b-text span {
    color: var(--text-secondary);
    font-size: var(--text-small);
  }
  .gap {
    margin-top: var(--space-2);
  }
  .tabs {
    display: flex;
    gap: var(--space-4);
    margin-top: var(--space-4);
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
    min-width: 18px;
    padding: 0 5px;
    border-radius: 9px;
    background: var(--bg-field);
    color: var(--text-secondary);
    font-size: 11.5px;
    font-weight: 500;
    line-height: 18px;
    text-align: center;
    font-variant-numeric: tabular-nums;
  }
  .panel {
    padding-top: var(--space-4);
  }
  .reply {
    margin-top: var(--space-4);
  }
</style>
