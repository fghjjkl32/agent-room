<script lang="ts">
  import Button from "./Button.svelte";
  import Notice from "./Notice.svelte";
  import { ipc, toAppError } from "../lib/ipc";
  import type { MessageDto } from "../lib/types";

  // The person's answer to a question the AI could not settle. Sent as `answered_by = human`.
  let {
    roomId,
    taskId,
    question,
    onsent,
  }: { roomId: string; taskId: string; question: MessageDto | null; onsent: (m: MessageDto) => void } = $props();

  let body = $state("");
  let sending = $state(false);
  let error: string | null = $state(null);

  async function send(e: SubmitEvent): Promise<void> {
    e.preventDefault();
    if (!body.trim()) {
      error = "답장 내용을 적어 주세요.";
      return;
    }
    sending = true;
    error = null;
    try {
      const m = await ipc.replyAsHuman(roomId, taskId, body);
      body = "";
      onsent(m);
    } catch (err) {
      error = toAppError(err).message;
    } finally {
      sending = false;
    }
  }
</script>

<form class="reply" aria-labelledby="reply-title" onsubmit={send}>
  <div class="head">
    <h3 id="reply-title">사람의 답이 필요합니다</h3>
    <p>AI 가 스스로 정하지 못한 질문입니다. 보낸 답은 "사람 답변" 으로 표시되어 상대 AI 에게 전달됩니다.</p>
  </div>
  {#if question}<blockquote>{question.body}</blockquote>{/if}
  <label class="visually-hidden" for="reply-body">답장</label>
  <textarea id="reply-body" rows="3" placeholder="답장을 적어 주세요" bind:value={body} disabled={sending} aria-invalid={error ? "true" : undefined}></textarea>
  {#if error}<Notice tone="error" text={error} />{/if}
  <div class="actions">
    <Button type="submit" variant="primary" disabled={sending}>{sending ? "보내는 중" : "답장 보내기"}</Button>
  </div>
</form>

<style>
  .reply {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: var(--space-3);
    border: 1px solid color-mix(in srgb, var(--warn) 45%, var(--separator));
    border-radius: var(--radius-group);
    background: var(--bg-group);
  }
  h3 {
    margin: 0;
    font-size: var(--text-heading);
    font-weight: 600;
  }
  .head p {
    margin: 2px 0 0;
    color: var(--text-secondary);
    font-size: var(--text-small);
  }
  blockquote {
    margin: 0;
    padding: 8px 12px;
    border-left: 3px solid var(--warn);
    background: color-mix(in srgb, var(--warn) 9%, transparent);
    border-radius: 0 var(--radius) var(--radius) 0;
    white-space: pre-wrap;
  }
  textarea {
    width: 100%;
    min-height: 76px;
    padding: 8px 10px;
    border-radius: var(--radius);
    border: 1px solid var(--separator-strong);
    background: var(--bg-control);
    font-size: var(--text-body);
    line-height: 1.5;
    resize: vertical;
  }
  textarea:focus {
    outline: none;
    border-color: var(--accent);
    box-shadow: 0 0 0 3px var(--focus);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
  }
</style>
