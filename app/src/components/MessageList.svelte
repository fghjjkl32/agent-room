<script lang="ts">
  import ThreadIcon from "./ThreadIcon.svelte";
  import { clock } from "../lib/threadText";
  import type { MessageDto } from "../lib/types";

  // The conversation as a timeline: request, questions and answers (who answered), result, failure.
  let { messages, waitingId = null }: { messages: MessageDto[]; waitingId?: string | null } = $props();

  const kindLabel: Record<MessageDto["kind"], string> = {
    request: "요청",
    question: "질문",
    answer: "답변",
    result: "결과",
    failure: "실패 사유",
    system: "안내",
  };
</script>

<ol class="timeline">
  {#each messages as m (m.id)}
    <li class="msg {m.kind}" class:waiting={m.id === waitingId}>
      <span class="rail" aria-hidden="true"><span class="node"></span></span>
      <div class="content">
        <div class="head">
          <span class="kind">{kindLabel[m.kind]}</span>
          {#if m.answeredBy === "ai"}
            <span class="mark ai"><ThreadIcon name="ai" size={13} />AI 답변</span>
          {:else if m.answeredBy === "human"}
            <span class="mark human"><ThreadIcon name="person" size={13} />사람 답변</span>
          {/if}
          {#if m.id === waitingId}
            <span class="mark need">사람의 답을 기다립니다</span>
          {:else if m.needsHuman && m.kind === "answer"}
            <span class="mark need-soft">사람 확인 요청</span>
          {/if}
          <span class="from">{m.fromName}</span>
          <time class="at" datetime={new Date(m.at).toISOString()}>{clock(m.at)}</time>
        </div>
        <p class="body">{m.body}</p>
      </div>
    </li>
  {/each}
</ol>

<style>
  .timeline {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .msg {
    display: grid;
    grid-template-columns: 20px 1fr;
    gap: 12px;
  }
  .rail {
    position: relative;
    display: flex;
    justify-content: center;
  }
  .rail::before {
    content: "";
    position: absolute;
    top: 0;
    bottom: 0;
    width: 1px;
    background: var(--separator-strong);
  }
  .msg:first-child .rail::before {
    top: 12px;
  }
  .msg:last-child .rail::before {
    bottom: calc(100% - 12px);
  }
  .node {
    position: relative;
    margin-top: 7px;
    width: 11px;
    height: 11px;
    border-radius: 50%;
    background: var(--bg);
    box-shadow: inset 0 0 0 2px var(--text-tertiary);
  }
  .request .node {
    box-shadow: inset 0 0 0 2px var(--accent);
  }
  .question .node {
    box-shadow: inset 0 0 0 2px var(--warn);
  }
  .result .node {
    background: var(--ok);
    box-shadow: none;
  }
  .failure .node {
    background: var(--danger);
    box-shadow: none;
  }
  .content {
    min-width: 0;
    padding-bottom: var(--space-4);
  }
  .msg:last-child .content {
    padding-bottom: 0;
  }
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 8px;
    min-height: 24px;
  }
  .kind {
    font-weight: 600;
  }
  .failure .kind {
    color: var(--danger);
  }
  .from {
    color: var(--text-secondary);
    font-size: var(--text-small);
  }
  .at {
    margin-left: auto;
    color: var(--text-tertiary);
    font-size: var(--text-small);
    font-variant-numeric: tabular-nums;
  }
  .mark {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 1px 7px 1px 6px;
    border-radius: 4px;
    font-size: 12px;
    font-weight: 500;
    line-height: 18px;
  }
  .mark.ai {
    background: var(--accent-soft);
    color: var(--accent);
  }
  .mark.human {
    background: var(--bg-field);
    color: var(--text);
    box-shadow: inset 0 0 0 1px var(--separator-strong);
  }
  .mark.need {
    background: color-mix(in srgb, var(--warn) 16%, transparent);
    color: var(--warn);
  }
  .mark.need-soft {
    color: var(--text-secondary);
    box-shadow: inset 0 0 0 1px var(--separator-strong);
  }
  .body {
    margin: 4px 0 0;
    white-space: pre-wrap;
    line-height: 1.6;
  }
  .waiting .body {
    padding: 8px 12px;
    border-left: 3px solid var(--warn);
    border-radius: 0 var(--radius) var(--radius) 0;
    background: color-mix(in srgb, var(--warn) 9%, transparent);
  }
  .failure .body {
    padding: 8px 12px;
    border-left: 3px solid var(--danger);
    border-radius: 0 var(--radius) var(--radius) 0;
    background: var(--danger-soft);
  }
</style>
