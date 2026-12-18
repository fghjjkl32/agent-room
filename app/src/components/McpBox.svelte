<script lang="ts">
  import { onMount } from "svelte";
  import Button from "./Button.svelte";
  import { ipc, toAppError } from "../lib/ipc";

  // How to connect an AI client to this PC's local MCP (same text as `agent-room mcp-config`).
  let text: string | null = $state(null);
  let error: string | null = $state(null);
  let copied: "idle" | "done" | "failed" = $state("idle");

  onMount(async () => {
    try {
      text = await ipc.mcpConfigText();
    } catch (e) {
      error = toAppError(e).message;
    }
  });

  async function copy(): Promise<void> {
    if (text === null) return;
    try {
      await navigator.clipboard.writeText(text);
      copied = "done";
    } catch {
      copied = "failed";
    }
  }
</script>

<div class="box">
  <div class="head">
    <p class="guide">AI 클라이언트에 이 명령을 넣으면 그 AI 가 방에 요청을 보내고 결과를 받을 수 있습니다. 이 PC 전용 토큰이 들어 있으니 다른 사람에게 보내지 마세요.</p>
    <Button icon={copied === "done" ? "check" : "copy"} disabled={text === null} onclick={() => void copy()}>{copied === "done" ? "복사했습니다" : "복사"}</Button>
  </div>
  {#if error}
    <p class="err" role="alert">{error}</p>
  {:else if text !== null}
    <pre>{text}</pre>
  {/if}
  {#if copied === "failed"}
    <p class="err" role="alert">복사하지 못했습니다. 글을 직접 선택해 복사해 주세요.</p>
  {/if}
</div>

<style>
  .box {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: var(--space-3);
  }
  .head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--space-3);
  }
  .guide {
    margin: 0;
    color: var(--text-secondary);
    font-size: var(--text-small);
    line-height: 1.55;
  }
  pre {
    margin: 0;
    padding: 10px 12px;
    border-radius: var(--radius);
    background: var(--bg-field);
    border: 1px solid var(--separator);
    font-family: var(--font-mono);
    font-size: 12px;
    line-height: 1.6;
    white-space: pre-wrap;
    word-break: break-all;
    user-select: text;
  }
  .err {
    margin: 0;
    color: var(--danger);
    font-size: var(--text-small);
  }
</style>
