<script lang="ts">
  import Button from "./Button.svelte";
  import HumanReply from "./HumanReply.svelte";
  import Notice from "./Notice.svelte";
  import { toAppError } from "../lib/ipc";
  import { clock } from "../lib/threadText";
  import type { WorkspaceView, WsMessageDto } from "../lib/types";

  // 공동 대화 (spec §9.2): everyone's chat, requests, the AI's questions and results. The open
  // question stands out and has the answer box right under it, for every participant.
  let {
    view,
    onpost,
  }: {
    view: WorkspaceView;
    onpost: (body: string, replyTo?: string) => Promise<void>;
  } = $props();

  const canChat = $derived(view.phase !== "finished" && view.phase !== "closed");

  const kindLabel: Record<WsMessageDto["kind"], string> = {
    chat: "",
    request: "요청",
    question: "AI 질문",
    answer: "답",
    result: "결과",
    failure: "실패",
    system: "안내",
  };

  let list: HTMLOListElement | undefined = $state();
  $effect(() => {
    // Keep the open question in view while it waits; otherwise the newest message.
    void view.conversation.length;
    const open = view.openQuestionId;
    if (!list) return;
    const q = open ? Array.from(list.children).find((li): li is HTMLElement => li instanceof HTMLElement && li.dataset.messageId === open) : undefined;
    list.scrollTop = q ? q.offsetTop - 8 : list.scrollHeight;
  });

  let body = $state("");
  let sending = $state(false);
  let error: string | null = $state(null);

  async function submit(e: SubmitEvent): Promise<void> {
    e.preventDefault();
    if (!body.trim()) {
      error = "대화 내용을 적어 주세요.";
      return;
    }
    sending = true;
    error = null;
    try {
      await onpost(body.trim());
      body = "";
    } catch (err) {
      error = toAppError(err).message;
    } finally {
      sending = false;
    }
  }
</script>

<section class="ws-chat" aria-labelledby="ws-chat-title">
  <h2 class="section-title" id="ws-chat-title">공동 대화</h2>
  <ol class="msgs" bind:this={list}>
    {#if view.conversationTruncated}<li class="older">오래된 대화는 생략했습니다.</li>{/if}
    {#if view.conversation.length === 0}<li class="older">아직 대화가 없습니다.</li>{/if}
    {#each view.conversation as m (m.id)}
      {@const open = m.id === view.openQuestionId}
      <li class="msg {m.kind}" class:open data-message-id={m.id}>
        <div class="head">
          <span class="author">{m.authorName}</span>
          {#if kindLabel[m.kind]}<span class="kind">{kindLabel[m.kind]}</span>{/if}
          {#if open}<span class="kind wait">답을 기다립니다</span>{/if}
          <time datetime={new Date(m.at).toISOString()}>{clock(m.at)}</time>
        </div>
        <p class="body">{m.body}</p>
        {#if open && canChat}
          <div class="reply-box">
            <HumanReply send={(b) => onpost(b.trim(), m.id)} />
          </div>
        {/if}
      </li>
    {/each}
  </ol>
  <form class="say" onsubmit={submit}>
    <label class="visually-hidden" for="ws-chat">대화 내용</label>
    <input
      id="ws-chat"
      type="text"
      autocomplete="off"
      placeholder={canChat ? "모두에게 보낼 말을 적어 주세요" : "끝난 공동 작업 공간입니다"}
      bind:value={body}
      disabled={!canChat || sending}
    />
    <Button type="submit" disabled={!canChat || sending}>보내기</Button>
  </form>
  {#if error}<Notice tone="error" text={error} />{/if}
</section>

<style>
  .ws-chat {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    min-height: 0;
  }
  .section-title {
    margin: 0 0 0 var(--space-1);
    font-size: var(--text-body);
  }
  .msgs {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    margin: 0;
    padding: 4px 12px;
    list-style: none;
    border: 1px solid var(--separator);
    border-radius: var(--radius-group);
    background: var(--bg-group);
  }
  .older {
    padding: 8px 0;
    color: var(--text-secondary);
  }
  .msg {
    padding: 8px 0;
  }
  .msg + .msg {
    border-top: 1px solid var(--separator);
  }
  .head {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }
  .author {
    font-weight: 600;
  }
  .kind {
    padding: 0 6px;
    border-radius: 4px;
    background: var(--bg-field);
    color: var(--text-secondary);
    font-size: var(--text-body);
  }
  .request .kind {
    background: var(--accent-soft);
    color: var(--accent);
  }
  .question .kind,
  .kind.wait {
    background: color-mix(in srgb, var(--warn) 14%, transparent);
    color: var(--warn);
  }
  .failure .kind {
    background: var(--danger-soft);
    color: var(--danger);
  }
  .result .kind,
  .answer .kind {
    background: color-mix(in srgb, var(--ok) 14%, transparent);
    color: var(--ok);
  }
  time {
    margin-left: auto;
    color: var(--text-tertiary);
    font-size: var(--text-body);
    font-variant-numeric: tabular-nums;
  }
  .body {
    margin: 2px 0 0;
    white-space: pre-wrap;
  }
  .system .body {
    color: var(--text-secondary);
  }
  .msg.open {
    margin: 4px -8px;
    padding: 8px;
    border-radius: var(--radius);
    background: color-mix(in srgb, var(--warn) 8%, transparent);
    box-shadow: inset 3px 0 0 var(--warn);
  }
  .msg.open + .msg,
  .msg + .msg.open {
    border-top-color: transparent;
  }
  .reply-box {
    margin-top: 8px;
  }
  .say {
    display: flex;
    gap: var(--space-2);
    flex: none;
  }
  input {
    flex: 1;
    min-width: 0;
    height: 32px;
    padding: 0 10px;
    border-radius: var(--radius);
    border: 1px solid var(--separator-strong);
    background: var(--bg-control);
    font-size: var(--text-body);
  }
  input:focus {
    outline: none;
    border-color: var(--accent);
    box-shadow: 0 0 0 3px var(--focus);
  }
  input:disabled {
    background: var(--bg-field);
  }
</style>
