<script lang="ts">
  import Button from "./Button.svelte";
  import type { PendingDto } from "../lib/types";

  // Join requests waiting for the host. Each button stays disabled while its call runs.
  let {
    pending,
    onapprove,
    onreject,
  }: {
    pending: PendingDto[];
    onapprove: (memberId: string) => Promise<void>;
    onreject: (memberId: string) => Promise<void>;
  } = $props();

  let busy: string | null = $state(null);

  async function act(memberId: string, f: (id: string) => Promise<void>): Promise<void> {
    busy = memberId;
    try {
      await f(memberId);
    } finally {
      busy = null;
    }
  }
</script>

{#if pending.length === 0}
  <div class="group"><div class="row muted">승인을 기다리는 참여 요청이 없습니다.</div></div>
{:else}
  <ul class="group" role="list" aria-label="참여 승인 대기">
    {#each pending as p (p.memberId)}
      <li class="row">
        <span class="text">
          <span class="name">{p.name}</span>
          <span class="meta">참여를 요청했습니다.</span>
        </span>
        <Button variant="danger" disabled={busy !== null} onclick={() => void act(p.memberId, onreject)}>거절</Button>
        <Button variant="primary" disabled={busy !== null} onclick={() => void act(p.memberId, onapprove)}>승인</Button>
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
  .row {
    gap: var(--space-2);
  }
  .muted {
    color: var(--text-secondary);
  }
  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .name {
    font-weight: 600;
  }
  .meta {
    font-size: var(--text-small);
    color: var(--text-secondary);
  }
</style>
