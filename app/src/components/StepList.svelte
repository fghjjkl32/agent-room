<script lang="ts">
  import ThreadIcon from "./ThreadIcon.svelte";
  import { clockSeconds, groupSteps, splitPath, STEP_LABEL, type StepKind } from "../lib/threadText";
  import type { StepDto } from "../lib/types";

  // The work log. Consecutive steps of one kind fold into a group so a long run reads as a few
  // phases; a kind filter lists every file read or edited and every command, once each.
  let { steps }: { steps: StepDto[] } = $props();

  const kinds: StepKind[] = ["read", "edit", "command", "note"];
  /** Groups with more steps than this start folded (the last group always starts open). */
  const FOLD_OVER = 4;

  let filter: StepKind | "all" = $state("all");
  let opened: Record<number, boolean> = $state({});

  const groups = $derived(groupSteps(steps));
  const counts = $derived(Object.fromEntries(kinds.map((k) => [k, steps.filter((s) => s.kind === k).length])) as Record<StepKind, number>);

  /** Steps of one kind, the same text once, with how many times it came up. */
  const flat = $derived.by(() => {
    if (filter === "all") return [];
    const seen = new Map<string, { step: StepDto; times: number }>();
    for (const s of steps) {
      if (s.kind !== filter) continue;
      const hit = seen.get(s.text);
      if (hit) hit.times += 1;
      else seen.set(s.text, { step: s, times: 1 });
    }
    return [...seen.values()];
  });

  function isOpen(i: number): boolean {
    return opened[i] ?? (groups[i].steps.length <= FOLD_OVER || i === groups.length - 1);
  }

  function setAll(open: boolean): void {
    opened = Object.fromEntries(groups.map((_, i) => [i, open]));
  }

  const allOpen = $derived(groups.every((_, i) => isOpen(i)));

  function range(g: StepDto[]): string {
    const a = clockSeconds(g[0].at);
    const b = clockSeconds(g[g.length - 1].at);
    return a === b ? a : `${a} – ${b}`;
  }

  const unit = (k: StepKind) => (k === "command" ? "번" : k === "note" ? "건" : "개");
</script>

{#snippet line(s: StepDto, times = 1)}
  <li class="step {s.kind}">
    <time class="t" datetime={new Date(s.at).toISOString()}>{clockSeconds(s.at)}</time>
    {#if s.kind === "read" || s.kind === "edit"}
      {@const [dir, base] = splitPath(s.text)}
      <code class="path"><span class="dir">{dir}</span><span class="base">{base}</span></code>
    {:else if s.kind === "command"}
      <code class="cmd"><span class="prompt" aria-hidden="true">$</span>{s.text}</code>
    {:else}
      <p class="note-text">{s.text}</p>
    {/if}
    {#if times > 1}<span class="times">{times}번</span>{/if}
  </li>
{/snippet}

<div class="toolbar">
  <div class="filters" role="group" aria-label="종류별로 보기">
    <button type="button" class="chip" aria-pressed={filter === "all"} onclick={() => (filter = "all")}>
      전체 <span class="n">{steps.length}</span>
    </button>
    {#each kinds as k (k)}
      <button type="button" class="chip" aria-pressed={filter === k} disabled={counts[k] === 0} onclick={() => (filter = k)}>
        <ThreadIcon name={k} size={14} />{STEP_LABEL[k]} <span class="n">{counts[k]}</span>
      </button>
    {/each}
  </div>
  {#if filter === "all" && groups.length > 1}
    <button type="button" class="link" onclick={() => setAll(!allOpen)}>{allOpen ? "모두 접기" : "모두 펼치기"}</button>
  {/if}
</div>

{#if filter === "all"}
  <ol class="groups">
    {#each groups as g, i (i)}
      <li class="group-item">
        <details open={isOpen(i)} ontoggle={(e) => (opened[i] = (e.currentTarget as HTMLDetailsElement).open)}>
          <summary>
            <span class="badge {g.kind}"><ThreadIcon name={g.kind} size={14} /></span>
            <span class="g-label">{STEP_LABEL[g.kind]} {g.steps.length}{unit(g.kind)}</span>
            {#if !isOpen(i)}<span class="peek">{g.steps[0].text.split("\n")[0]}{g.steps.length > 1 ? " 외" : ""}</span>{/if}
            <span class="g-time">{range(g.steps)}</span>
            <span class="chev" aria-hidden="true"></span>
          </summary>
          <ul class="steps">
            {#each g.steps as s, j (j)}{@render line(s)}{/each}
          </ul>
        </details>
      </li>
    {/each}
  </ol>
{:else}
  <ul class="steps flat">
    {#each flat as f (f.step.text)}{@render line(f.step, f.times)}{/each}
  </ul>
{/if}

<style>
  .toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    margin-bottom: var(--space-3);
  }
  .filters {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 28px;
    padding: 0 10px;
    border-radius: 14px;
    border: 1px solid var(--separator-strong);
    background: var(--bg-control);
    font-size: var(--text-small);
    cursor: default;
  }
  .chip:not(:disabled):hover {
    background: var(--bg-hover);
  }
  .chip[aria-pressed="true"] {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--accent);
  }
  .chip:disabled {
    opacity: 0.45;
  }
  .n {
    color: var(--text-secondary);
    font-variant-numeric: tabular-nums;
  }
  .chip[aria-pressed="true"] .n {
    color: inherit;
  }
  .link {
    flex: none;
    border: none;
    background: none;
    padding: 4px 6px;
    border-radius: var(--radius);
    color: var(--accent);
    font-size: var(--text-small);
    cursor: default;
  }
  .link:hover {
    background: var(--accent-soft);
  }
  .groups {
    list-style: none;
    margin: 0;
    padding: 0;
    background: var(--bg-group);
    border: 1px solid var(--separator);
    border-radius: var(--radius-group);
    overflow: hidden;
  }
  .group-item + .group-item {
    border-top: 1px solid var(--separator);
  }
  summary {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 44px;
    padding: 6px var(--space-3);
    list-style: none;
    cursor: default;
  }
  summary::-webkit-details-marker {
    display: none;
  }
  summary:hover {
    background: var(--bg-hover);
  }
  .badge {
    display: grid;
    place-items: center;
    flex: none;
    width: 24px;
    height: 24px;
    border-radius: 6px;
    background: var(--bg-field);
    color: var(--text-secondary);
  }
  .badge.edit {
    background: var(--accent-soft);
    color: var(--accent);
  }
  .badge.command {
    background: color-mix(in srgb, var(--ok) 14%, transparent);
    color: var(--ok);
  }
  .g-label {
    flex: none;
    font-weight: 600;
  }
  .peek {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    color: var(--text-secondary);
    font-family: var(--font-mono);
    font-size: 12px;
  }
  .g-time {
    margin-left: auto;
    flex: none;
    color: var(--text-tertiary);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }
  .chev {
    flex: none;
    width: 7px;
    height: 7px;
    margin: 0 2px 3px 4px;
    border-right: 1.5px solid var(--text-tertiary);
    border-bottom: 1.5px solid var(--text-tertiary);
    transform: rotate(45deg);
    transition: transform 0.12s ease;
  }
  details:not([open]) .chev {
    transform: rotate(-45deg);
    margin-bottom: 0;
  }
  .steps {
    list-style: none;
    margin: 0;
    padding: 2px 0 10px;
  }
  .steps.flat {
    padding: 6px 0;
    background: var(--bg-group);
    border: 1px solid var(--separator);
    border-radius: var(--radius-group);
  }
  .step {
    display: flex;
    align-items: baseline;
    gap: 12px;
    padding: 3px var(--space-3) 3px 50px;
  }
  .flat .step {
    padding-left: var(--space-3);
  }
  .t {
    flex: none;
    width: 58px;
    color: var(--text-tertiary);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }
  code {
    flex: 1;
    min-width: 0;
    font-family: var(--font-mono);
    font-size: 12.5px;
    line-height: 1.55;
    overflow-wrap: anywhere;
    word-break: break-all;
  }
  .dir {
    color: var(--text-secondary);
  }
  .base {
    color: var(--text);
  }
  .edit .base {
    color: var(--accent);
    font-weight: 600;
  }
  .prompt {
    margin-right: 8px;
    color: var(--text-tertiary);
    user-select: none;
  }
  .note-text {
    flex: 1;
    min-width: 0;
    margin: 0;
    white-space: pre-wrap;
    font-size: var(--text-small);
    line-height: 1.55;
  }
  .times {
    flex: none;
    color: var(--text-tertiary);
    font-size: 12px;
  }
</style>
