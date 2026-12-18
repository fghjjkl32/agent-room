<script lang="ts">
  import { onMount } from "svelte";
  import Button from "../components/Button.svelte";
  import Field from "../components/Field.svelte";
  import Icon from "../components/Icon.svelte";
  import Notice from "../components/Notice.svelte";
  import PageHeader from "../components/PageHeader.svelte";
  import Spinner from "../components/Spinner.svelte";
  import { ipc, onEvent, toAppError } from "../lib/ipc";
  import { navigate } from "../lib/router";
  import type { JoinProgress, JoinTicket } from "../lib/types";

  type Phase = "form" | "sending" | "waiting" | "approved" | "rejected" | "failed";

  let notice: string | null = $state(null);
  let invite = $state("");
  let memberName = $state("");
  let inviteError: string | null = $state(null);
  let nameError: string | null = $state(null);
  /** An error from sending the request; the form stays so it can be sent again. */
  let sendError: { connectFailed: boolean; message: string } | null = $state(null);
  let phase: Phase = $state("form");
  let ticket: JoinTicket | null = $state(null);
  let progressMessage = $state("");
  let retryMessage: string | null = $state(null);

  // Progress can arrive before `join_room` returns the ticket; keep it until the id is known.
  let early: JoinProgress[] = [];

  function apply(p: JoinProgress): void {
    if (!ticket || p.joinId !== ticket.joinId || phase !== "waiting") return;
    switch (p.stage) {
      case "waiting":
        break;
      case "retrying":
        retryMessage = p.message;
        break;
      case "approved":
      case "rejected":
      case "failed":
        phase = p.stage;
        progressMessage = p.message;
        break;
    }
  }

  onMount(() => {
    const off = onEvent("join-progress", (p) => {
      if (ticket) apply(p);
      else if (phase === "sending") early.push(p);
    });
    ipc.networkNotice("join").then(
      (t) => (notice = t),
      (e) => (sendError = { connectFailed: false, message: toAppError(e).message }),
    );
    return off;
  });

  async function submit(e: SubmitEvent): Promise<void> {
    e.preventDefault();
    inviteError = invite.trim() ? null : "초대 코드를 붙여 넣어 주세요.";
    nameError = memberName.trim() ? null : "이름을 입력해 주세요.";
    if (inviteError || nameError) return;
    sendError = null;
    retryMessage = null;
    early = [];
    phase = "sending";
    try {
      const t = await ipc.joinRoom(invite.trim(), memberName.trim());
      ticket = t;
      phase = "waiting";
      for (const p of early) apply(p);
      early = [];
    } catch (err) {
      const a = toAppError(err);
      phase = "form";
      if (a.code === "connect_failed") {
        let text = a.message;
        try {
          text = await ipc.networkNotice("connect_failed");
        } catch {
          // The shell's own message is the same sentence.
        }
        sendError = { connectFailed: true, message: text };
      } else {
        sendError = { connectFailed: false, message: a.message };
      }
    }
  }

  async function cancel(): Promise<void> {
    const t = ticket;
    ticket = null;
    phase = "form";
    if (t) {
      try {
        await ipc.cancelJoin(t.joinId);
      } catch (err) {
        sendError = { connectFailed: false, message: toAppError(err).message };
      }
    }
  }

  function again(clearInvite: boolean): void {
    ticket = null;
    phase = "form";
    if (clearInvite) invite = "";
  }
</script>

<PageHeader title="초대 코드로 참여" subtitle="방장에게 받은 초대 코드를 붙여 넣으면 방장에게 참여 요청이 갑니다." />

{#if phase === "waiting" && ticket}
  <section class="status-block" aria-live="polite">
    <div class="group">
      <div class="row waiting">
        <Spinner />
        <div class="text">
          <p class="lead">방장이 승인할 때까지 기다립니다…</p>
          <p class="sub">'{ticket.roomName}' 방에 참여 요청을 보냈습니다. 방장이 승인하면 이 PC 의 에이전트가 방에 들어갑니다.</p>
        </div>
        <Button onclick={() => void cancel()}>취소</Button>
      </div>
    </div>
    {#if retryMessage}<Notice tone="info" text={retryMessage} />{/if}
  </section>
{:else if phase === "approved"}
  <section class="status-block" aria-live="polite">
    <div class="group">
      <div class="row result">
        <span class="mark ok"><Icon name="check" /></span>
        <p class="lead">{progressMessage}</p>
      </div>
    </div>
    <div class="actions"><Button variant="primary" onclick={() => navigate({ name: "rooms" })}>방 목록으로</Button></div>
  </section>
{:else if phase === "rejected"}
  <section class="status-block">
    <Notice tone="error" text="방장이 참여를 거절했습니다." />
    <div class="actions"><Button onclick={() => again(true)}>다른 초대 코드로 참여</Button></div>
  </section>
{:else if phase === "failed"}
  <section class="status-block">
    <Notice tone="error" text={progressMessage} />
    <div class="actions"><Button onclick={() => again(true)}>다시 참여하기</Button></div>
  </section>
{:else}
  {#if sendError}
    <Notice tone="error" text={sendError.message} />
  {:else if notice}
    <Notice tone="network" text={notice} />
  {/if}

  <form onsubmit={submit} novalidate>
    <div class="group form">
      <div class="block">
        <Field label="초대 코드" id="invite" error={inviteError} hint="한 번만 쓸 수 있는 코드입니다. 방장에게 새로 받은 코드를 붙여 넣어 주세요.">
          <textarea id="invite" bind:value={invite} rows="3" spellcheck="false" autocomplete="off" aria-invalid={!!inviteError} aria-describedby={inviteError ? "invite-error" : "invite-hint"}></textarea>
        </Field>
      </div>
      <div class="block">
        <Field label="내 이름" id="member-name" error={nameError} hint="방의 다른 사람에게 보이는 이름입니다.">
          <input id="member-name" type="text" bind:value={memberName} placeholder="예: 김개발" autocomplete="off" aria-invalid={!!nameError} aria-describedby={nameError ? "member-name-error" : "member-name-hint"} />
        </Field>
      </div>
    </div>
    <div class="actions">
      <Button variant="primary" type="submit" disabled={phase === "sending"}>{phase === "sending" ? "요청을 보내는 중…" : sendError ? "다시 보내기" : "참여 요청 보내기"}</Button>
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
  .block {
    padding: var(--space-3);
  }
  .form > .block + .block {
    border-top: 1px solid var(--separator);
  }
  .actions {
    display: flex;
    gap: var(--space-2);
  }
  .status-block {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
  }
  .waiting,
  .result {
    align-items: flex-start;
    padding: var(--space-3);
  }
  .waiting :global(.spinner),
  .mark {
    margin-top: 3px;
  }
  .text {
    flex: 1;
    min-width: 0;
  }
  .lead {
    margin: 0;
    font-weight: 600;
  }
  .sub {
    margin: 4px 0 0;
    color: var(--text-secondary);
  }
  .mark.ok {
    color: var(--ok);
  }
</style>
