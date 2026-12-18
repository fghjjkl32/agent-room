<script lang="ts">
  import type { MemberDto } from "../lib/types";

  // The room's members: name, whether they are connected, and a mark for those still waiting.
  let { members }: { members: MemberDto[] } = $props();

  const sorted = $derived([...members].sort((a, b) => Number(a.status === "pending") - Number(b.status === "pending")));
</script>

{#if members.length === 0}
  <div class="group"><div class="row muted">아직 멤버가 없습니다.</div></div>
{:else}
  <ul class="group" role="list" aria-label="멤버">
    {#each sorted as m (m.id)}
      <li class="row">
        <span class="avatar" aria-hidden="true">{m.name.slice(0, 1)}</span>
        <span class="name">{m.name}</span>
        {#if m.status === "pending"}
          <span class="tag">승인 대기</span>
        {:else}
          <span class="status" class:on={m.online}><span class="dot"></span>{m.online ? "접속 중" : "접속 안 함"}</span>
        {/if}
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
    --row-inset: 56px;
    min-height: 44px;
  }
  .muted {
    color: var(--text-secondary);
  }
  .avatar {
    display: grid;
    place-items: center;
    flex: none;
    width: 24px;
    height: 24px;
    border-radius: 50%;
    background: var(--bg-field);
    border: 1px solid var(--separator);
    font-size: 12px;
    font-weight: 600;
    color: var(--text-secondary);
  }
  .name {
    flex: 1;
    min-width: 0;
  }
  .tag {
    padding: 1px 6px;
    border-radius: 4px;
    border: 1px solid var(--separator-strong);
    font-size: 12px;
    color: var(--text-secondary);
  }
  .status {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--text-small);
    color: var(--text-secondary);
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    box-shadow: inset 0 0 0 1.5px var(--text-tertiary);
  }
  .on .dot {
    background: var(--ok);
    box-shadow: none;
  }
</style>
