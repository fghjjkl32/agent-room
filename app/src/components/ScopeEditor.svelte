<script lang="ts">
  import Button from "./Button.svelte";
  import RuleHelper from "./RuleHelper.svelte";
  import { toAppError } from "../lib/ipc";
  import { folderExample, folderForms } from "../lib/osText";

  // The room's work-scope rules (design §12.5): repository or folder rules. The host edits and
  // saves them; everyone else sees the list. An unreadable rule comes back as an error, shown here.
  let {
    rules,
    editable,
    onsave,
  }: {
    rules: string[];
    editable: boolean;
    onsave?: (rules: string[]) => Promise<string[]>;
  } = $props();

  const EMPTY = "제한 없음 (모든 저장소와 폴더 허용)";

  let editing = $state(false);
  let draft: string[] = $state([]);
  let error: string | null = $state(null);
  let saving = $state(false);
  let saved = $state(false);

  function kind(rule: string): string {
    return rule.startsWith("~") || rule.startsWith("/") ? "폴더" : "저장소";
  }

  function start(): void {
    draft = rules.length > 0 ? [...rules] : [""];
    error = null;
    saved = false;
    editing = true;
  }

  async function save(): Promise<void> {
    if (!onsave) return;
    saving = true;
    error = null;
    try {
      await onsave(draft.map((r) => r.trim()).filter((r) => r.length > 0));
      editing = false;
      saved = true;
    } catch (e) {
      error = toAppError(e).message;
    } finally {
      saving = false;
    }
  }
</script>

{#if editing}
  <div class="group edit">
    <ul class="rules" role="list">
      {#each draft as _, i (i)}
        <li>
          <input type="text" bind:value={draft[i]} placeholder="{folderExample('workWeb')} 또는 github.com/team/*" aria-label="규칙 {i + 1}" autocomplete="off" aria-invalid={!!error} />
          <Button variant="plain" icon="x" label="규칙 {i + 1} 지우기" disabled={draft.length === 1 && !draft[0]} onclick={() => (draft = draft.length === 1 ? [""] : draft.filter((__, j) => j !== i))} />
        </li>
      {/each}
    </ul>
    <div><Button variant="plain" icon="plus" onclick={() => (draft = [...draft, ""])}>규칙 추가</Button></div>
    <RuleHelper rules={draft} onadd={(r) => (draft = [...draft.filter((x) => x.trim().length > 0), r])} onremove={(r) => (draft = draft.filter((x) => x.trim() !== r).length > 0 ? draft.filter((x) => x.trim() !== r) : [""])} />
    <p class="hint">폴더({folderForms()})는 그 아래 모든 폴더를, 저장소(github.com/owner/repo)는 원격 주소가 맞는 저장소를 허용합니다. * 는 이름 하나를 대신합니다. 비워 두면 제한이 없습니다.</p>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <div class="actions">
      <Button variant="primary" disabled={saving} onclick={() => void save()}>{saving ? "저장하는 중…" : "저장"}</Button>
      <Button disabled={saving} onclick={() => (editing = false)}>취소</Button>
    </div>
  </div>
{:else}
  {#if rules.length === 0}
    <div class="group"><div class="row muted">{EMPTY}</div></div>
  {:else}
    <ul class="group" role="list" aria-label="방 작업 범위 규칙">
      {#each rules as r, i (i)}
        <li class="row">
          <code class="rule">{r}</code>
          <span class="kind">{kind(r)}</span>
        </li>
      {/each}
    </ul>
  {/if}
  <div class="below">
    <p class="note">
      {#if saved}저장했습니다. 이미 등록된 할 줄 아는 일도 새 규칙으로 다시 검사합니다.{:else}할 줄 아는 일의 작업 폴더가 이 규칙을 통과해야 방에 등록됩니다.{/if}
    </p>
    {#if editable}<Button variant="plain" onclick={start}>규칙 편집</Button>{/if}
  </div>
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
  .rule {
    flex: 1;
    min-width: 0;
    font-family: var(--font-mono);
    font-size: var(--text-small);
    word-break: break-all;
  }
  .kind {
    font-size: 12px;
    color: var(--text-secondary);
  }
  .below {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    margin: var(--space-1) 0 0 var(--space-1);
  }
  .note {
    margin: 0;
    font-size: var(--text-small);
    color: var(--text-secondary);
  }
  .edit {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    padding: var(--space-3);
  }
  .rules {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }
  .rules li {
    display: flex;
    gap: var(--space-1);
    align-items: center;
  }
  .rules input {
    flex: 1;
    padding: 7px 10px;
    border-radius: var(--radius);
    border: 1px solid var(--separator-strong);
    background: var(--bg-control);
    font-family: var(--font-mono);
    font-size: var(--text-small);
  }
  .rules input:focus {
    outline: none;
    border-color: var(--accent);
    box-shadow: 0 0 0 3px var(--focus);
  }
  .rules input[aria-invalid="true"] {
    border-color: var(--danger);
  }
  .hint {
    margin: 0;
    font-size: var(--text-small);
    color: var(--text-secondary);
  }
  .error {
    margin: 0;
    color: var(--danger);
  }
  .actions {
    display: flex;
    gap: var(--space-2);
  }
</style>
