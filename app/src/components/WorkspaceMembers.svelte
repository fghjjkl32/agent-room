<script lang="ts">
  import Button from "./Button.svelte";
  import Notice from "./Notice.svelte";
  import Spinner from "./Spinner.svelte";
  import { ipc, toAppError } from "../lib/ipc";
  import type { WorkspaceView, WsMemberChoice } from "../lib/types";

  // 참여자 관리 (owner only): send members out, or invite room members while fewer than four take part.
  let {
    roomId,
    view,
    onclose,
    onchanged,
  }: { roomId: string; view: WorkspaceView; onclose: () => void; onchanged: () => void } = $props();

  const MAX_TOTAL = 4;

  let choices = $state<WsMemberChoice[] | null>(null);
  let picked: string[] = $state([]);
  let busy = $state(false);
  let error: string | null = $state(null);

  $effect(() => {
    ipc
      .workspaceChoices(roomId)
      .then((c) => (choices = c.members))
      .catch((e) => {
        choices = [];
        error = toAppError(e).message;
      });
  });

  const invitable = $derived((choices ?? []).filter((c) => !view.members.some((m) => m.memberId === c.memberId)));
  const room = $derived(MAX_TOTAL - view.members.length);

  function toggle(id: string, on: boolean): void {
    picked = on ? [...picked, id].slice(0, room) : picked.filter((p) => p !== id);
  }

  async function run(fn: () => Promise<void>): Promise<void> {
    busy = true;
    error = null;
    try {
      await fn();
      onchanged();
    } catch (e) {
      error = toAppError(e).message;
    } finally {
      busy = false;
    }
  }

  const invite = () =>
    run(async () => {
      await ipc.workspaceInvite(roomId, view.id, picked);
      picked = [];
    });
  const remove = (memberId: string) => run(() => ipc.workspaceRemoveMember(roomId, view.id, memberId));
</script>

<section class="group members" aria-labelledby="ws-members-title">
  <div class="top">
    <h2 id="ws-members-title">참여자 관리</h2>
    <Button variant="plain" onclick={onclose}>닫기</Button>
  </div>
  <ul class="list">
    {#each view.members as m (m.memberId)}
      <li>
        <span class="name">{m.name}{m.role === "owner" ? " (주인)" : ""}</span>
        {#if m.role !== "owner"}
          <Button variant="plain" disabled={busy} onclick={() => void remove(m.memberId)}>내보내기</Button>
        {/if}
      </li>
    {/each}
  </ul>
  <fieldset>
    <legend>초대할 멤버 (남은 자리 {room}명)</legend>
    {#if choices === null}
      <p class="muted"><Spinner /> 멤버를 불러오는 중입니다.</p>
    {:else if invitable.length === 0}
      <p class="muted">초대할 수 있는 멤버가 없습니다.</p>
    {:else}
      {#each invitable as c (c.memberId)}
        {@const on = picked.includes(c.memberId)}
        <label class="check">
          <input type="checkbox" checked={on} disabled={!on && picked.length >= room} onchange={(e) => toggle(c.memberId, e.currentTarget.checked)} />
          <span>{c.name}</span>
        </label>
      {/each}
    {/if}
  </fieldset>
  {#if error}<Notice tone="error" text={error} />{/if}
  <div class="actions">
    <Button variant="primary" disabled={busy || picked.length === 0} onclick={() => void invite()}>초대하기</Button>
  </div>
</section>

<style>
  .members {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    padding: var(--space-3);
  }
  .top {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  h2 {
    margin: 0;
    font-size: var(--text-heading);
  }
  .list {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .list li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    min-height: 36px;
  }
  .list li + li {
    border-top: 1px solid var(--separator);
  }
  fieldset {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2) var(--space-3);
    margin: 0;
    padding: 0;
    border: none;
  }
  legend {
    padding: 0;
    margin-bottom: 6px;
    font-weight: 600;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .muted {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0;
    color: var(--text-secondary);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
  }
</style>
