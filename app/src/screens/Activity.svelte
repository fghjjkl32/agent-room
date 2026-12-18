<script lang="ts">
  import { onMount } from "svelte";
  import Button from "../components/Button.svelte";
  import EmptyState from "../components/EmptyState.svelte";
  import Icon from "../components/Icon.svelte";
  import Notice from "../components/Notice.svelte";
  import PageHeader from "../components/PageHeader.svelte";
  import Spinner from "../components/Spinner.svelte";
  import { ipc, onEvent, toAppError } from "../lib/ipc";
  import { navigate } from "../lib/router";
  import type { ActivityReport, ActivityRow, TaskState } from "../lib/types";

  // 활동 기록: every task this PC's agents sent or took, across joined rooms, newest first.
  let report: ActivityReport | null = $state(null);
  let error: string | null = $state(null);
  let loading = $state(false);
  let direction: "all" | ActivityRow["direction"] = $state("all");
  let stateFilter: "all" | TaskState = $state("all");

  const directions = [
    { value: "all", label: "전체" },
    { value: "sent", label: "보낸 작업" },
    { value: "received", label: "받은 작업" },
  ] as const;
  const stateLabel: Record<TaskState, string> = { queued: "대기 중", claimed: "진행 중", done: "완료", failed: "실패", paused: "멈춤" };
  const states: TaskState[] = ["queued", "claimed", "paused", "done", "failed"];

  const rows = $derived.by(() =>
    [...(report?.rows ?? [])]
      .filter((r) => direction === "all" || r.direction === direction)
      .filter((r) => stateFilter === "all" || r.task.state === stateFilter)
      .sort((a, b) => b.task.createdAt - a.task.createdAt),
  );

  async function load(): Promise<void> {
    loading = true;
    try {
      report = await ipc.activity();
      error = null;
    } catch (e) {
      error = toAppError(e).message;
    } finally {
      loading = false;
    }
  }

  const when = new Intl.DateTimeFormat("ko-KR", { month: "long", day: "numeric", hour: "2-digit", minute: "2-digit", hour12: false });

  onMount(() => {
    void load();
    const offThread = onEvent("thread-updated", () => void load());
    const offRooms = onEvent("rooms-changed", () => void load());
    return () => {
      offThread();
      offRooms();
    };
  });
</script>

<PageHeader title="활동 기록" subtitle="참여한 모든 방에서 이 PC 의 에이전트가 보내거나 받은 작업입니다. 최신 작업이 위에 있습니다.">
  {#snippet actions()}
    <Button disabled={loading} onclick={() => void load()}>새로고침</Button>
  {/snippet}
</PageHeader>

<div class="filters">
  <div class="segmented" role="radiogroup" aria-label="방향">
    {#each directions as d (d.value)}
      <label class:on={direction === d.value}>
        <input type="radio" name="direction" value={d.value} bind:group={direction} />
        <span>{d.label}</span>
      </label>
    {/each}
  </div>
  <label class="state-filter">
    <span>상태</span>
    <select bind:value={stateFilter} aria-label="상태">
      <option value="all">모든 상태</option>
      {#each states as s (s)}<option value={s}>{stateLabel[s]}</option>{/each}
    </select>
  </label>
</div>

{#if report && report.unreachable.length > 0}
  <div class="unreachable">
    <Notice tone="network" text="응답하지 않은 방이 있어 그 방의 작업은 빠져 있습니다: {report.unreachable.map((r) => r.roomName).join(', ')}. 방장 PC 가 켜져 있고 같은 네트워크에 있는지 확인한 뒤 새로고침해 주세요." />
  </div>
{/if}

{#if error}
  <Notice tone="error" text={error}>
    <div><Button onclick={() => void load()}>다시 시도</Button></div>
  </Notice>
{:else if report === null}
  <div class="group"><div class="row muted"><Spinner /> 활동 기록을 불러오는 중입니다.</div></div>
{:else if report.rows.length === 0}
  <div class="group">
    <EmptyState icon="activity" title="아직 보내거나 받은 작업이 없습니다." body="AI 클라이언트에서 방에 요청을 보내거나, 내 에이전트가 요청을 받으면 여기에 쌓입니다." />
  </div>
{:else if rows.length === 0}
  <div class="group"><div class="row muted">조건에 맞는 작업이 없습니다.</div></div>
{:else}
  <ul class="group" role="list">
    {#each rows as r (`${r.roomId}/${r.task.id}`)}
      <li class="row item">
        <button type="button" class="link" onclick={() => navigate({ name: "thread", roomId: r.roomId, taskId: r.task.id })}>
          <span class="dir {r.direction}">{r.direction === "sent" ? "보냄" : "받음"}</span>
          <span class="text">
            <span class="title">
              <span class="body">{r.task.bodyFirstLine || "(내용 없음)"}</span>
              {#if r.task.needsHuman}<span class="badge warn">사람 확인 필요</span>{/if}
            </span>
            <span class="meta">{r.roomName} · {r.task.from} → {r.task.target} · <time datetime={new Date(r.task.createdAt).toISOString()}>{when.format(r.task.createdAt)}</time></span>
          </span>
          <span class="state {r.task.state}"><span class="dot"></span>{stateLabel[r.task.state] ?? r.task.state}</span>
          <span class="chev"><Icon name="chevron" /></span>
        </button>
      </li>
    {/each}
  </ul>
  <p class="count">{rows.length}건{rows.length !== report.rows.length ? ` (전체 ${report.rows.length}건 중)` : ""}</p>
{/if}

<style>
  .filters {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    margin-bottom: var(--space-3);
  }
  .segmented {
    display: inline-flex;
    padding: 2px;
    border-radius: 8px;
    background: var(--bg-field);
    border: 1px solid var(--separator);
  }
  .segmented label {
    position: relative;
    padding: 4px 14px;
    border-radius: 6px;
    color: var(--text-secondary);
  }
  .segmented label.on {
    background: var(--bg-control);
    color: var(--text);
    font-weight: 600;
    box-shadow: 0 0 0 1px var(--separator-strong);
  }
  .segmented input {
    position: absolute;
    opacity: 0;
    inset: 0;
    margin: 0;
  }
  .segmented label:has(input:focus-visible) {
    outline: 3px solid var(--focus);
  }
  .state-filter {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
    color: var(--text-secondary);
  }
  select {
    padding: 5px 10px;
    border-radius: var(--radius);
    border: 1px solid var(--separator-strong);
    background: var(--bg-control);
    color: var(--text);
  }
  select:focus {
    outline: none;
    border-color: var(--accent);
    box-shadow: 0 0 0 3px var(--focus);
  }
  .unreachable {
    margin-bottom: var(--space-3);
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .muted {
    color: var(--text-secondary);
    gap: 10px;
  }
  .item {
    padding: 0;
    --row-inset: 78px;
  }
  .link {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    width: 100%;
    min-height: 60px;
    padding: var(--space-2) var(--space-3);
    border: none;
    background: transparent;
    text-align: left;
    cursor: default;
  }
  .link:hover {
    background: var(--bg-hover);
  }
  .dir {
    flex: none;
    width: 46px;
    padding: 2px 0;
    border-radius: 5px;
    text-align: center;
    font-size: 12px;
    font-weight: 600;
  }
  .dir.sent {
    background: var(--accent-soft);
    color: var(--accent);
  }
  .dir.received {
    background: var(--bg-field);
    color: var(--text-secondary);
    box-shadow: inset 0 0 0 1px var(--separator);
  }
  .text {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
  }
  .title {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    min-width: 0;
  }
  .body {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 600;
  }
  .meta {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-secondary);
    font-size: var(--text-small);
  }
  .badge {
    flex: none;
    padding: 1px 6px;
    border-radius: 4px;
    font-size: 12px;
    font-weight: 500;
  }
  .badge.warn {
    color: var(--warn);
    box-shadow: inset 0 0 0 1px var(--warn);
  }
  .state {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex: none;
    min-width: 64px;
    font-size: var(--text-small);
    color: var(--text-secondary);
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
  .failed {
    color: var(--danger);
  }
  .paused .dot {
    background: var(--warn);
  }
  .queued .dot {
    background: transparent;
    box-shadow: inset 0 0 0 1.5px var(--text-tertiary);
  }
  .chev {
    color: var(--text-tertiary);
  }
  .count {
    margin: var(--space-2) 0 0 var(--space-1);
    font-size: var(--text-small);
    color: var(--text-secondary);
  }
</style>
