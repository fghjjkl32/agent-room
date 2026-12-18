<script lang="ts">
  import Button from "./Button.svelte";
  import Field from "./Field.svelte";
  import { ipc, toAppError } from "../lib/ipc";
  import type { WorkspaceChoices } from "../lib/types";

  // 공동 작업 공간 만들기 (spec §9.1): the capability it runs on, a title and up to three members.
  let {
    roomId,
    choices,
    oncreated,
    oncancel,
  }: { roomId: string; choices: WorkspaceChoices; oncreated: (workspaceId: string) => void; oncancel: () => void } = $props();

  const MAX_MEMBERS = 3;
  const MAX_TITLE = 80;

  let selected = $state(0);
  let title = $state("");
  let picked: string[] = $state([]);
  let busy = $state(false);
  let error: string | null = $state(null);

  const trimmed = $derived(title.trim());
  const titleLength = $derived([...trimmed].length);
  const titleOk = $derived(titleLength >= 1 && titleLength <= MAX_TITLE);
  const full = $derived(picked.length >= MAX_MEMBERS);

  function toggle(id: string, on: boolean): void {
    picked = on ? (picked.includes(id) ? picked : [...picked, id].slice(0, MAX_MEMBERS)) : picked.filter((p) => p !== id);
  }

  async function submit(e: Event): Promise<void> {
    e.preventDefault();
    const cap = choices.capabilities[selected];
    if (!cap || !titleOk || busy) return;
    busy = true;
    error = null;
    try {
      oncreated(await ipc.createWorkspace(roomId, cap.agentId, cap.capability, trimmed, picked));
    } catch (err) {
      error = toAppError(err).message;
    } finally {
      busy = false;
    }
  }
</script>

<form class="group form" onsubmit={submit} aria-label="공동 작업 공간 만들기">
  <Field label="할 줄 아는 일" id="ws-capability">
    <select id="ws-capability" bind:value={selected}>
      {#each choices.capabilities as c, i (c.agentId + c.capability)}
        <option value={i}>{c.capability} · {c.agentName} · {c.folderName}</option>
      {/each}
    </select>
  </Field>
  <Field label="제목" id="ws-title" hint="1자 이상 {MAX_TITLE}자 이하로 적어 주세요. ({titleLength}/{MAX_TITLE})">
    <input id="ws-title" type="text" bind:value={title} autocomplete="off" />
  </Field>
  <fieldset>
    <legend>초대할 멤버 (최대 {MAX_MEMBERS}명)</legend>
    {#if choices.members.length === 0}
      <p class="muted">초대할 수 있는 멤버가 없습니다.</p>
    {/if}
    {#each choices.members as m (m.memberId)}
      {@const on = picked.includes(m.memberId)}
      <label class="check">
        <input type="checkbox" checked={on} disabled={!on && full} onchange={(e) => toggle(m.memberId, e.currentTarget.checked)} />
        <span>{m.name}</span>
      </label>
    {/each}
  </fieldset>
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  <div class="actions">
    <Button onclick={oncancel}>취소</Button>
    <Button type="submit" variant="primary" disabled={!titleOk || busy}>만들기</Button>
  </div>
</form>

<style>
  .form {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    padding: var(--space-3);
  }
  select {
    padding: 7px 10px;
    border-radius: var(--radius);
    border: 1px solid var(--separator-strong);
    background: var(--bg-control);
    font-size: var(--text-body);
  }
  fieldset {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    margin: 0;
    padding: 0;
    border: none;
  }
  legend {
    padding: 0;
    margin-bottom: 6px;
    font-weight: 600;
    font-size: var(--text-body);
  }
  .check {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: var(--text-body);
  }
  .muted {
    margin: 0;
    color: var(--text-secondary);
  }
  .error {
    margin: 0;
    color: var(--danger);
    font-size: var(--text-small);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--space-2);
  }
</style>
