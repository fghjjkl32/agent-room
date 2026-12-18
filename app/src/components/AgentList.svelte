<script lang="ts">
  import Icon from "./Icon.svelte";
  import type { AgentDto } from "../lib/types";

  // The room's agents, each with the person running it and what it can do (할 줄 아는 일).
  let { agents }: { agents: AgentDto[] } = $props();

  const statusLabel = { online: "준비됨", busy: "작업 중", offline: "꺼짐" } as const;
  const kindLabel = { code: "코드 작업", lending: "빌려주기" } as const;
  const runtimeLabel: Record<string, string> = { claude: "Claude Code", codex: "Codex" };
</script>

{#if agents.length === 0}
  <div class="group"><div class="row muted">아직 등록된 에이전트가 없습니다. 멤버가 내 에이전트 설정에서 할 줄 아는 일을 등록하면 여기에 보입니다.</div></div>
{:else}
  <ul class="group" role="list" aria-label="에이전트">
    {#each agents as a (a.id)}
      <li class="row agent">
        <span class="glyph"><Icon name="agent" /></span>
        <div class="body">
          <div class="head">
            <span class="name">{a.name}</span>
            <span class="status {a.status}"><span class="dot"></span>{statusLabel[a.status]}</span>
          </div>
          <div class="meta">{a.memberName} · {runtimeLabel[a.runtime] ?? a.runtime}</div>
          {#if a.capabilities.length > 0}
            <ul class="caps" role="list" aria-label="{a.name} 이 할 줄 아는 일">
              {#each a.capabilities as c (c.name)}
                <li>
                  <span class="cap-name">{c.name}</span>
                  <span class="cap-kind">{kindLabel[c.kind]}</span>
                  {#if c.repo}<code class="cap-repo">{c.repo}</code>{/if}
                </li>
              {/each}
            </ul>
          {:else}
            <p class="none">등록한 할 줄 아는 일이 없습니다.</p>
          {/if}
        </div>
      </li>
    {/each}
  </ul>
{/if}

<style>
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .muted {
    color: var(--text-secondary);
  }
  .agent {
    --row-inset: 56px;
    align-items: flex-start;
    padding-top: var(--space-3);
    padding-bottom: var(--space-3);
  }
  .glyph {
    display: grid;
    place-items: center;
    flex: none;
    width: 24px;
    height: 24px;
    border-radius: 6px;
    background: var(--accent-soft);
    color: var(--accent);
  }
  .body {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }
  .name {
    font-weight: 600;
    font-family: var(--font-mono);
    font-size: var(--text-small);
  }
  .meta {
    color: var(--text-secondary);
    font-size: var(--text-small);
  }
  .status {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex: none;
    font-size: var(--text-small);
    color: var(--text-secondary);
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
  }
  .online .dot {
    background: var(--ok);
  }
  .busy .dot {
    background: var(--warn);
  }
  .offline .dot {
    box-shadow: inset 0 0 0 1.5px var(--text-tertiary);
  }
  .caps {
    margin-top: var(--space-2);
    border-top: 1px solid var(--separator);
  }
  .caps li {
    display: flex;
    align-items: baseline;
    gap: var(--space-2);
    padding: 6px 0;
    border-bottom: 1px solid var(--separator);
  }
  .caps li:last-child {
    border-bottom: none;
    padding-bottom: 0;
  }
  .cap-name {
    flex: none;
  }
  .cap-kind {
    flex: none;
    font-size: 12px;
    color: var(--text-secondary);
  }
  .cap-repo {
    margin-left: auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text-secondary);
  }
  .none {
    margin: var(--space-1) 0 0;
    font-size: var(--text-small);
    color: var(--text-secondary);
  }
</style>
