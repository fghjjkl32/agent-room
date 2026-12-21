<script lang="ts">
  import { onMount } from "svelte";
  import Button from "../components/Button.svelte";
  import RuleHelper from "../components/RuleHelper.svelte";
  import Field from "../components/Field.svelte";
  import Notice from "../components/Notice.svelte";
  import PageHeader from "../components/PageHeader.svelte";
  import { ipc, toAppError } from "../lib/ipc";
  import { folderExample, folderForms } from "../lib/osText";
  import { navigate } from "../lib/router";
  import type { Autonomy, CreatedRoom } from "../lib/types";

  let notice: string | null = $state(null);
  let name = $state("");
  let autonomy: Autonomy = $state("A");
  let rules: string[] = $state([""]);
  let nameError: string | null = $state(null);
  let error: string | null = $state(null);
  let busy = $state(false);
  let created: CreatedRoom | null = $state(null);
  let copied: "idle" | "done" | "failed" = $state("idle");

  const levels: { value: Autonomy; label: string }[] = [
    { value: "A", label: "A  PR까지" },
    { value: "B", label: "B  머지까지" },
    { value: "C", label: "C  배포까지" },
  ];

  onMount(async () => {
    try {
      notice = await ipc.networkNotice("create");
    } catch (e) {
      error = toAppError(e).message;
    }
  });

  async function submit(e: SubmitEvent): Promise<void> {
    e.preventDefault();
    error = null;
    if (!name.trim()) {
      nameError = "방 이름을 입력해 주세요.";
      return;
    }
    nameError = null;
    busy = true;
    try {
      created = await ipc.createRoom(name.trim(), autonomy, rules.map((r) => r.trim()).filter((r) => r.length > 0));
    } catch (err) {
      error = toAppError(err).message;
    } finally {
      busy = false;
    }
  }

  async function copy(text: string): Promise<void> {
    try {
      await navigator.clipboard.writeText(text);
      copied = "done";
    } catch {
      copied = "failed";
    }
  }
</script>

{#if created}
  <PageHeader title="방을 만들었습니다" subtitle="'{created.room.name}' 방이 열렸습니다. 이 PC가 방장입니다. 창을 닫아도 방은 계속 열려 있습니다." />

  <section aria-labelledby="invite-title">
    <h2 class="section-title" id="invite-title">초대 코드</h2>
    <div class="group">
      <div class="row invite">
        <code class="code">{created.invite}</code>
        <Button icon={copied === "done" ? "check" : "copy"} onclick={() => void copy(created!.invite)}>{copied === "done" ? "복사했습니다" : "복사"}</Button>
      </div>
    </div>
    <p class="note">한 번만 쓸 수 있고 24시간 동안 유효합니다.</p>
    {#if copied === "failed"}
      <p class="note error" role="alert">복사하지 못했습니다. 코드를 직접 선택해 복사해 주세요.</p>
    {/if}
    <p class="note">코드를 받은 사람이 참여를 요청하면 알림이 옵니다. 방 화면에서 요청을 승인하거나 거절할 수 있고, 새 초대 코드도 만들 수 있습니다.</p>
  </section>

  <div class="actions">
    <Button variant="primary" onclick={() => navigate({ name: "room", roomId: created!.room.roomId })}>방 열기</Button>
    <Button onclick={() => navigate({ name: "rooms" })}>방 목록으로</Button>
  </div>
{:else}
  <PageHeader title="방 만들기" subtitle="이 PC가 방장이 되어 방을 엽니다. 창을 닫아도 방은 계속 열려 있습니다." />

  {#if notice}<Notice tone="network" text={notice} />{/if}

  <form onsubmit={submit} novalidate>
    <div class="group form">
      <div class="block">
        <Field label="방 이름" id="room-name" error={nameError} hint="참여한 사람 모두에게 보이는 이름입니다.">
          <input id="room-name" type="text" bind:value={name} placeholder="예: 웹팀" autocomplete="off" aria-invalid={!!nameError} aria-describedby={nameError ? "room-name-error" : "room-name-hint"} />
        </Field>
      </div>

      <fieldset class="block">
        <legend>최대 자율 단계</legend>
        <div class="segmented" role="radiogroup" aria-label="최대 자율 단계">
          {#each levels as l (l.value)}
            <label class:on={autonomy === l.value}>
              <input type="radio" name="autonomy" value={l.value} bind:group={autonomy} />
              <span>{l.label}</span>
            </label>
          {/each}
        </div>
        <p class="hint">A는 PR까지, B는 머지까지, C는 배포까지입니다. 지금 버전은 A 단계만 실행합니다.</p>
      </fieldset>

      <fieldset class="block">
        <legend>방 작업 범위 규칙</legend>
        <ul class="rules">
          {#each rules as _, i (i)}
            <li>
              <input type="text" bind:value={rules[i]} placeholder="{folderExample('workWeb')} 또는 github.com/team/*" aria-label="규칙 {i + 1}" autocomplete="off" />
              <Button variant="plain" icon="x" label="규칙 {i + 1} 지우기" disabled={rules.length === 1 && !rules[0]} onclick={() => (rules = rules.length === 1 ? [""] : rules.filter((__, j) => j !== i))} />
            </li>
          {/each}
        </ul>
        <div><Button variant="plain" icon="plus" onclick={() => (rules = [...rules, ""])}>규칙 추가</Button></div>
        <RuleHelper {rules} onadd={(r) => (rules = [...rules.filter((x) => x.trim().length > 0), r])} onremove={(r) => (rules = rules.filter((x) => x.trim() !== r).length > 0 ? rules.filter((x) => x.trim() !== r) : [""])} />
        <p class="hint">에이전트가 일할 수 있는 폴더나 저장소를 적습니다. 폴더는 {folderForms()}, 저장소는 github.com/owner/repo 형식이고 *는 한 단계를 뜻합니다. 나중에 방 화면에서 바꿀 수 있습니다.</p>
      </fieldset>
    </div>

    {#if error}<Notice tone="error" text={error} />{/if}

    <div class="actions">
      <Button variant="primary" type="submit" disabled={busy}>{busy ? "방을 여는 중…" : "방 만들기"}</Button>
      <Button onclick={() => navigate({ name: "rooms" })}>취소</Button>
    </div>
  </form>
{/if}

<style>
  form {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    margin-top: var(--space-3);
  }
  .form > .block + .block {
    border-top: 1px solid var(--separator);
  }
  .block {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    margin: 0;
    padding: var(--space-3);
    border: none;
    min-width: 0;
  }
  legend {
    float: left;
    width: 100%;
    padding: 0;
    font-weight: 600;
  }
  .hint {
    margin: 0;
    font-size: var(--text-small);
    color: var(--text-secondary);
  }
  .segmented {
    display: inline-flex;
    align-self: flex-start;
    padding: 2px;
    border-radius: 8px;
    background: var(--bg-field);
    border: 1px solid var(--separator);
  }
  .segmented label {
    position: relative;
    padding: 5px 16px;
    border-radius: 6px;
    white-space: pre;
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
  .rules {
    list-style: none;
    margin: 0;
    padding: 0;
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
  .actions {
    display: flex;
    gap: var(--space-2);
    margin-top: var(--space-4);
  }
  form .actions {
    margin-top: 0;
  }
  .invite {
    align-items: center;
    padding: var(--space-3);
  }
  .code {
    flex: 1;
    min-width: 0;
    font-family: var(--font-mono);
    font-size: var(--text-body);
    line-height: 1.6;
    word-break: break-all;
    user-select: all;
  }
  .note {
    margin: var(--space-2) 0 0 var(--space-1);
    color: var(--text-secondary);
  }
  .note.error {
    color: var(--danger);
  }
</style>
