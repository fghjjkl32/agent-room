<script lang="ts">
  import { onMount } from "svelte";
  import Button from "./Button.svelte";
  import { ipc, toAppError } from "../lib/ipc";

  // The Claude run token (spec §12.6, R12): write-only. The screen learns only whether one is saved.
  let saved: boolean | null = $state(null);
  let token = $state("");
  let error: string | null = $state(null);
  let busy = $state(false);
  let justSaved = $state(false);

  onMount(async () => {
    try {
      saved = (await ipc.claudeTokenStatus()).saved;
    } catch (e) {
      error = toAppError(e).message;
    }
  });

  async function save(e: SubmitEvent): Promise<void> {
    e.preventDefault();
    justSaved = false;
    if (!token.trim()) {
      error = "토큰을 붙여 넣어 주세요.";
      return;
    }
    error = null;
    busy = true;
    try {
      await ipc.saveClaudeToken(token);
      token = "";
      saved = true;
      justSaved = true;
    } catch (err) {
      error = toAppError(err).message;
    } finally {
      busy = false;
    }
  }
</script>

<div class="box">
  <div class="status-line">
    <span class="label">상태</span>
    {#if saved === null}
      <span class="status">확인하는 중</span>
    {:else}
      <span class="status" class:ok={saved}><span class="dot"></span>{saved ? "저장됨" : "저장되지 않음"}</span>
    {/if}
  </div>
  <p class="guide">
    터미널에서 <code>claude setup-token</code>을 실행하면 나오는 토큰을 붙여 넣어 주세요. 러너가 실행하는 Claude는 내 로그인 대신 이 토큰만 씁니다. 내 로그인에 딸린 claude.ai 커넥터와 MCP 토큰도 쓰지 않습니다. 토큰이 없으면 기본 Claude 명령을 쓰는 할 줄 아는 일은 방에 등록되지 않습니다.
  </p>
  <form class="entry" onsubmit={save} novalidate>
    <label class="visually-hidden" for="claude-token">Claude 실행 토큰</label>
    <input id="claude-token" type="password" bind:value={token} placeholder={saved ? "새 토큰으로 바꾸려면 붙여 넣기" : "토큰 붙여 넣기"} autocomplete="off" spellcheck="false" aria-invalid={!!error} />
    <Button type="submit" disabled={busy}>{busy ? "저장하는 중…" : "토큰 저장"}</Button>
  </form>
  {#if error}
    <p class="err" role="alert">{error}</p>
  {:else if justSaved}
    <p class="done" role="status">토큰을 저장했습니다. 화면에는 다시 보이지 않습니다.</p>
  {/if}
</div>

<style>
  .box {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: var(--space-3);
  }
  .status-line {
    display: flex;
    align-items: center;
    gap: var(--space-3);
  }
  .label {
    font-weight: 600;
  }
  .status {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--text-secondary);
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    box-shadow: inset 0 0 0 1.5px var(--text-tertiary);
  }
  .ok {
    color: var(--text);
  }
  .ok .dot {
    background: var(--ok);
    box-shadow: none;
  }
  .guide {
    margin: 0;
    color: var(--text-secondary);
    font-size: var(--text-small);
    line-height: 1.55;
  }
  code {
    padding: 1px 5px;
    border-radius: 4px;
    background: var(--bg-field);
    color: var(--text);
    font-family: var(--font-mono);
    font-size: 12px;
  }
  .entry {
    display: flex;
    gap: var(--space-2);
  }
  input {
    flex: 1;
    min-width: 0;
    padding: 6px 10px;
    border-radius: var(--radius);
    border: 1px solid var(--separator-strong);
    background: var(--bg-control);
    font-family: var(--font-mono);
    font-size: var(--text-small);
  }
  input:focus {
    outline: none;
    border-color: var(--accent);
    box-shadow: 0 0 0 3px var(--focus);
  }
  input[aria-invalid="true"] {
    border-color: var(--danger);
  }
  .err,
  .done {
    margin: 0;
    font-size: var(--text-small);
  }
  .err {
    color: var(--danger);
  }
  .done {
    color: var(--ok);
  }
</style>
