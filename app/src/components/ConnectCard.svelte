<script lang="ts">
  // AI 연결하기: one copy button for one prompt that works in Claude Code, Codex or Gemini CLI,
  // a live status that turns to 연결 확인됨 once the pasted prompt has done its work, read-only
  // rows per tool, and a small terminal alternative. Used by the first tour step and by
  // 내 에이전트 설정. The status is polled while the card is on screen: the prompt changes files
  // outside the app (the AI tools' settings), which send no event.
  import { onMount } from "svelte";
  import Button from "./Button.svelte";
  import { ipc, onEvent, toAppError } from "../lib/ipc";
  import { agentRows, cliNote, connectHeadline, connectPrompt, isConnected, linkLabel, terminalCommand, terminalHint } from "../lib/setupPrompt";
  import { os } from "../lib/platform";
  import type { SetupStatus } from "../lib/types";

  let { onstatus, compact = false }: { onstatus?: (connected: boolean) => void; compact?: boolean } = $props();

  const POLL_MS = 2500;
  // Read once at startup (main.ts): every copied line is for this PC's shell.
  const pcOs = os();

  let status = $state<SetupStatus | null>(null);
  let error: string | null = $state(null);
  let copied: "none" | "prompt" | "terminal" | "failed" = $state("none");
  let showTerminal = $state(false);
  let showPrompt = $state(false);
  let linking = $state(false);
  let linkError: string | null = $state(null);
  let checking = $state(false);

  const connected = $derived(status !== null && isConnected(status));
  const prompt = $derived(status?.cliPath ? connectPrompt({ cliPath: status.cliPath, mcpUrl: status.mcpUrl }, pcOs) : null);
  const oneLiner = $derived(status?.cliPath ? terminalCommand(status.cliPath, pcOs) : null);

  async function refresh(): Promise<void> {
    checking = true;
    try {
      status = await ipc.setupStatus();
      error = null;
      onstatus?.(isConnected(status));
    } catch (e) {
      error = toAppError(e).message;
    } finally {
      checking = false;
    }
  }

  async function copy(text: string | null, what: "prompt" | "terminal"): Promise<void> {
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      copied = what;
    } catch {
      copied = "failed";
    }
  }

  async function link(): Promise<void> {
    linking = true;
    linkError = null;
    try {
      await ipc.linkCli();
      await refresh();
    } catch (e) {
      linkError = toAppError(e).message;
    } finally {
      linking = false;
    }
  }

  onMount(() => {
    void refresh();
    // Each check runs a few small processes: never overlap them, and skip while the window is hidden.
    const timer = setInterval(() => {
      if (!checking && !document.hidden) void refresh();
    }, POLL_MS);
    const off = onEvent("setup-changed", () => void refresh());
    return () => {
      clearInterval(timer);
      off();
    };
  });
</script>

<div class="connect" class:compact>
  <div class="state" class:ok={connected} role="status" aria-live="polite">
    <span class="dot" aria-hidden="true"></span>
    <span>{status ? connectHeadline(status) : "연결 상태를 확인하는 중입니다"}</span>
  </div>

  <div class="main">
    <p class="lead">지금 쓰는 AI(Claude Code, Codex, Gemini CLI)에게 붙여 넣어 주세요. 그 AI 가 연결을 마치면 위 표시가 바뀝니다.</p>
    <div class="copy-row">
      <Button variant="primary" icon={copied === "prompt" ? "check" : "copy"} disabled={!prompt} onclick={() => void copy(prompt, "prompt")}>
        {copied === "prompt" ? "복사했습니다. AI 에게 붙여 넣어 주세요" : "연결 프롬프트 복사"}
      </Button>
      <button class="link" type="button" aria-expanded={showPrompt} onclick={() => (showPrompt = !showPrompt)}>{showPrompt ? "내용 닫기" : "복사되는 내용 보기"}</button>
    </div>
    {#if showPrompt && prompt}<pre class="prompt">{prompt}</pre>{/if}
    {#if copied === "failed"}<p class="err" role="alert">복사하지 못했습니다. "복사되는 내용 보기" 를 눌러 직접 선택해 복사해 주세요.</p>{/if}
  </div>

  {#if error}
    <p class="err" role="alert">{error}</p>
  {:else if status}
    <ul class="rows" aria-label="AI 도구별 연결 상태">
      {#each agentRows(status) as r (r.id)}
        <li class:off={!r.installed}>
          <span class="mark" class:on={r.connected} aria-hidden="true"></span>
          <span class="name">{r.label}</span>
          <span class="detail">{r.detail}</span>
        </li>
      {/each}
    </ul>
    {#if !compact}
      {@const note = cliNote(status, pcOs)}
      <div class="cli">
        <span>{note.text}</span>
        {#if note.canLink}<Button disabled={linking} onclick={() => void link()}>{linkLabel(linking, pcOs)}</Button>{/if}
      </div>
      {#if linkError}<p class="err" role="alert">{linkError}</p>{/if}
    {/if}
  {/if}

  <div class="foot">
    <button class="link" type="button" aria-expanded={showTerminal} onclick={() => (showTerminal = !showTerminal)}>AI 없이 터미널에서 직접 하기</button>
    <span class="grow"></span>
    <button class="link" type="button" disabled={checking} onclick={() => void refresh()}>다시 확인</button>
  </div>
  {#if showTerminal && oneLiner}
    <div class="terminal">
      <p>{terminalHint(pcOs)}</p>
      <div class="line">
        <code>{oneLiner}</code>
        <Button icon={copied === "terminal" ? "check" : "copy"} onclick={() => void copy(oneLiner, "terminal")}>{copied === "terminal" ? "복사했습니다" : "복사"}</Button>
      </div>
    </div>
  {/if}
</div>

<style>
  .connect {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: var(--space-3);
    font-size: 14px;
  }
  .connect.compact {
    padding: 0;
  }
  .state {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    align-self: flex-start;
    padding: 4px 12px;
    border-radius: 999px;
    background: var(--bg-field);
    color: var(--text-secondary);
    font-weight: 600;
  }
  .state.ok {
    color: var(--ok);
  }
  .dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    box-shadow: inset 0 0 0 1.5px var(--text-tertiary);
  }
  .ok .dot {
    background: var(--ok);
    box-shadow: none;
  }
  .main {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .lead {
    margin: 0;
    line-height: 1.6;
    color: var(--text);
  }
  .copy-row {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    flex-wrap: wrap;
  }
  .link {
    padding: 0;
    border: none;
    background: none;
    color: var(--accent);
    font: inherit;
    font-size: 14px;
    cursor: pointer;
  }
  .link:disabled {
    color: var(--text-tertiary);
    cursor: default;
  }
  .link:focus-visible {
    outline: 2px solid var(--focus);
    border-radius: 4px;
  }
  pre.prompt {
    margin: 0;
    max-height: 220px;
    overflow: auto;
    padding: 10px 12px;
    border-radius: var(--radius);
    background: var(--bg-field);
    border: 1px solid var(--separator);
    font-family: var(--font-mono);
    font-size: 14px;
    line-height: 1.55;
    white-space: pre-wrap;
    word-break: break-word;
    user-select: text;
  }
  .rows {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .rows li {
    display: grid;
    grid-template-columns: 12px 110px 1fr;
    align-items: start;
    gap: 8px;
    line-height: 1.5;
  }
  .rows li.off {
    color: var(--text-tertiary);
  }
  .mark {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    box-shadow: inset 0 0 0 1.5px var(--text-tertiary);
    align-self: start;
    margin-top: 6px;
  }
  .mark.on {
    background: var(--ok);
    box-shadow: none;
  }
  .name {
    font-weight: 600;
  }
  .detail {
    color: var(--text-secondary);
  }
  .off .detail {
    color: var(--text-tertiary);
  }
  .cli {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    color: var(--text-secondary);
    line-height: 1.5;
    word-break: break-all;
  }
  .cli span {
    flex: 1;
  }
  .foot {
    display: flex;
    align-items: center;
    gap: var(--space-3);
  }
  .grow {
    flex: 1;
  }
  .terminal {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .terminal p {
    margin: 0;
    color: var(--text-secondary);
    line-height: 1.55;
  }
  .line {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }
  code {
    flex: 1;
    min-width: 0;
    padding: 6px 10px;
    border-radius: var(--radius);
    background: var(--bg-field);
    font-family: var(--font-mono);
    font-size: 14px;
    word-break: break-all;
    user-select: text;
  }
  .err {
    margin: 0;
    color: var(--danger);
  }
</style>
