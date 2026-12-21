<script lang="ts">
  import { onMount } from "svelte";
  import CreateWorkspace from "../components/CreateWorkspace.svelte";
  import AgentList from "../components/AgentList.svelte";
  import Button from "../components/Button.svelte";
  import Icon from "../components/Icon.svelte";
  import MemberList from "../components/MemberList.svelte";
  import Notice from "../components/Notice.svelte";
  import PageHeader from "../components/PageHeader.svelte";
  import PendingList from "../components/PendingList.svelte";
  import ScopeEditor from "../components/ScopeEditor.svelte";
  import Spinner from "../components/Spinner.svelte";
  import { ipc, onEvent, onWorkspaceUpdated, toAppError } from "../lib/ipc";
  import { navigate } from "../lib/router";
  import type { RoomDetail, TaskRow, WorkspaceChoices, WorkspaceSummary } from "../lib/types";
  import { NO_CODE_CAPABILITY, phaseLabel } from "../lib/workspaceText";

  // 방 상세 (spec addendum §5.4): members, agents with what they can do, connection state and the
  // room's threads; the host also gets join approvals, scope rules and new invite codes.
  let { roomId }: { roomId: string } = $props();

  let detail: RoomDetail | null = $state(null);
  let error: string | null = $state(null);
  let threads: TaskRow[] | null = $state(null);
  let threadsError: string | null = $state(null);
  let actionError: string | null = $state(null);
  let invite: string | null = $state(null);
  let inviteBusy = $state(false);
  let inviteError: string | null = $state(null);
  let workspaces: WorkspaceSummary[] | null = $state(null);
  let workspacesError: string | null = $state(null);
  let choices: WorkspaceChoices | null = $state(null);
  let creating = $state(false);
  let copied: "idle" | "done" | "failed" = $state("idle");

  const connectedLabel = { online: "연결됨", offline: "연결 끊김", connecting: "연결 중" } as const;
  const stateLabel = { queued: "대기 중", claimed: "처리 중", done: "완료", failed: "실패", paused: "멈춤" } as const;
  const autonomyLabel = { A: "A  PR 까지", B: "B  머지까지", C: "C  배포까지" } as const;

  async function loadDetail(): Promise<void> {
    try {
      detail = await ipc.roomDetail(roomId);
      error = null;
    } catch (e) {
      error = toAppError(e).message;
    }
  }

  async function loadThreads(): Promise<void> {
    try {
      threads = await ipc.listThreads(roomId);
      threadsError = null;
    } catch (e) {
      threadsError = toAppError(e).message;
    }
  }

  async function loadWorkspaces(): Promise<void> {
    try {
      [workspaces, choices] = await Promise.all([ipc.listWorkspaces(roomId), ipc.workspaceChoices(roomId)]);
      workspacesError = null;
    } catch (e) {
      workspacesError = toAppError(e).message;
    }
  }

  function workspaceCreated(workspaceId: string): void {
    creating = false;
    navigate({ name: "workspace", roomId, workspaceId });
  }

  async function decide(memberId: string, approve: boolean): Promise<void> {
    actionError = null;
    try {
      if (approve) await ipc.approveMember(roomId, memberId);
      else await ipc.rejectMember(roomId, memberId);
    } catch (e) {
      actionError = toAppError(e).message;
    }
    await loadDetail();
  }

  async function saveRules(rules: string[]): Promise<string[]> {
    const saved = await ipc.setScopeRules(roomId, rules);
    if (detail) detail.scopeRules = saved;
    return saved;
  }

  async function newInvite(): Promise<void> {
    inviteBusy = true;
    inviteError = null;
    copied = "idle";
    try {
      invite = await ipc.createInvite(roomId);
    } catch (e) {
      inviteError = toAppError(e).message;
    } finally {
      inviteBusy = false;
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

  function time(ms: number): string {
    const d = new Date(ms);
    const pad = (n: number) => String(n).padStart(2, "0");
    return `${d.getMonth() + 1}월 ${d.getDate()}일 ${pad(d.getHours())}:${pad(d.getMinutes())}`;
  }

  onMount(() => {
    void loadDetail();
    void loadThreads();
    void loadWorkspaces();
    const offs = [
      onWorkspaceUpdated((p) => {
        if (p.roomId === roomId) void loadWorkspaces();
      }),
      onEvent("rooms-changed", () => void loadDetail()),
      onEvent("member-pending", (p) => {
        if (p.roomId === roomId) void loadDetail();
      }),
      onEvent("thread-updated", (p) => {
        if (p.roomId === roomId) void loadThreads();
      }),
    ];
    return () => offs.forEach((off) => off());
  });

  const isHost = $derived.by(() => detail?.summary.isHost ?? false);
  const onlineMembers = $derived.by(() => (detail ? detail.members.filter((m) => m.status === "approved" && m.online).length : 0));
</script>

{#if error && !detail}
  <PageHeader title="방" />
  <Notice tone="error" text={error}>
    <div><Button onclick={() => void loadDetail()}>다시 시도</Button></div>
  </Notice>
{:else if !detail}
  <PageHeader title="방" />
  <div class="group"><div class="row muted"><Spinner /> 방 정보를 불러오는 중입니다.</div></div>
{:else}
  <PageHeader
    title={detail.summary.name}
    subtitle={isHost ? "이 PC 가 방장인 방입니다. 창을 닫아도 방은 계속 열려 있습니다." : "참여한 방입니다. 방 설정은 방장만 바꿀 수 있습니다."}
  >
    {#snippet actions()}
      <Button icon="back" onclick={() => navigate({ name: "rooms" })}>방 목록</Button>
    {/snippet}
  </PageHeader>

  {#if error}<Notice tone="error" text={error} />{/if}

  <section aria-labelledby="state-title">
    <h2 class="section-title" id="state-title">상태</h2>
    <dl class="group facts">
      <div class="row">
        <dt>연결</dt>
        <dd><span class="status {detail.summary.connected}"><span class="dot"></span>{connectedLabel[detail.summary.connected]}</span></dd>
      </div>
      <div class="row">
        <dt>내 역할</dt>
        <dd>{isHost ? "방장" : "멤버"}</dd>
      </div>
      <div class="row">
        <dt>멤버</dt>
        <dd>{detail.summary.memberCount}명, 지금 접속 {onlineMembers}명</dd>
      </div>
      <div class="row">
        <dt>최대 자율 단계</dt>
        <dd class="pre">{autonomyLabel[detail.roomMax]}</dd>
      </div>
    </dl>
    <p class="note">지금 버전은 A 단계(PR 까지)만 실행합니다.</p>
  </section>

  {#if isHost}
    <section aria-labelledby="pending-title">
      <h2 class="section-title" id="pending-title">참여 승인 대기</h2>
      <PendingList pending={detail.pending} onapprove={(id) => decide(id, true)} onreject={(id) => decide(id, false)} />
      {#if actionError}<p class="note error" role="alert">{actionError}</p>{/if}
    </section>
  {/if}

  <section aria-labelledby="members-title">
    <h2 class="section-title" id="members-title">멤버</h2>
    <MemberList members={detail.members} />
  </section>

  <section aria-labelledby="agents-title">
    <h2 class="section-title" id="agents-title">에이전트와 할 줄 아는 일</h2>
    <AgentList agents={detail.agents} />
  </section>

  <section aria-labelledby="scope-title">
    <h2 class="section-title" id="scope-title">방 작업 범위 규칙</h2>
    <ScopeEditor rules={detail.scopeRules} editable={isHost} onsave={saveRules} />
  </section>

  {#if isHost}
    <section aria-labelledby="invite-title">
      <h2 class="section-title" id="invite-title">초대</h2>
      <div class="group">
        {#if invite}
          <div class="row invite">
            <code class="code">{invite}</code>
            <Button icon={copied === "done" ? "check" : "copy"} onclick={() => void copy(invite!)}>{copied === "done" ? "복사했습니다" : "복사"}</Button>
          </div>
        {/if}
        <div class="row">
          <span class="grow muted">{invite ? "한 번만 쓸 수 있고 24시간 동안 유효합니다." : "새 사람을 부르려면 초대 코드를 만들어 전해 주세요."}</span>
          <Button icon="plus" disabled={inviteBusy} onclick={() => void newInvite()}>새 초대 코드</Button>
        </div>
      </div>
      {#if copied === "failed"}<p class="note error" role="alert">복사하지 못했습니다. 코드를 직접 선택해 복사해 주세요.</p>{/if}
      {#if inviteError}<p class="note error" role="alert">{inviteError}</p>{/if}
    </section>
  {/if}

  <section aria-labelledby="workspaces-title" data-tour="workspaces">
    <h2 class="section-title" id="workspaces-title">공동 작업 공간</h2>
    {#if workspacesError}
      <Notice tone="error" text={workspacesError}>
        <div><Button onclick={() => void loadWorkspaces()}>다시 시도</Button></div>
      </Notice>
    {:else if workspaces === null || choices === null}
      <div class="group"><div class="row muted"><Spinner /> 공동 작업 공간을 불러오는 중입니다.</div></div>
    {:else}
      {#if workspaces.length === 0}
        <div class="group"><div class="row muted">참여 중인 공동 작업 공간이 없습니다.</div></div>
      {:else}
        <ul class="group" role="list" aria-label="공동 작업 공간">
          {#each workspaces as w (w.id)}
            <li class="row thread">
              <button type="button" class="thread-link" onclick={() => navigate({ name: "workspace", roomId, workspaceId: w.id })}>
                <span class="thread-text">
                  <span class="thread-title">{w.title}</span>
                  <span class="thread-meta">주인 {w.ownerName} · 참여 {w.memberCount}명</span>
                </span>
                {#if w.queueLen > 0}<span class="state">대기 {w.queueLen}개</span>{/if}
                <span class="state {w.phase}">{phaseLabel(w.phase)}</span>
                <span class="chev"><Icon name="chevron" /></span>
              </button>
            </li>
          {/each}
        </ul>
      {/if}
      {#if creating}
        <CreateWorkspace {roomId} {choices} oncreated={workspaceCreated} oncancel={() => (creating = false)} />
      {:else}
        <div class="create">
          <Button icon="plus" disabled={choices.capabilities.length === 0} onclick={() => (creating = true)}>공동 작업 공간 만들기</Button>
        </div>
        {#if choices.capabilities.length === 0}<p class="note">{NO_CODE_CAPABILITY}</p>{/if}
      {/if}
    {/if}
  </section>

  <section aria-labelledby="threads-title">
    <h2 class="section-title" id="threads-title">스레드</h2>
    {#if threadsError}
      <Notice tone="error" text={threadsError}>
        <div><Button onclick={() => void loadThreads()}>다시 시도</Button></div>
      </Notice>
    {:else if threads === null}
      <div class="group"><div class="row muted"><Spinner /> 스레드를 불러오는 중입니다.</div></div>
    {:else if threads.length === 0}
      <div class="group"><div class="row muted">아직 이 방에서 주고받은 작업이 없습니다.</div></div>
    {:else}
      <ul class="group" role="list" aria-label="스레드">
        {#each threads as t (t.id)}
          <li class="row thread">
            <button type="button" class="thread-link" onclick={() => navigate({ name: "thread", roomId, taskId: t.id })}>
              <span class="thread-text">
                <span class="thread-title">{t.bodyFirstLine}</span>
                <span class="thread-meta">{t.from} → {t.target} · {time(t.createdAt)}</span>
              </span>
              {#if t.needsHuman}<span class="flag">사람 확인 필요</span>{/if}
              <span class="state {t.state}">{stateLabel[t.state]}</span>
              <span class="chev"><Icon name="chevron" /></span>
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  </section>
{/if}

<style>
  section + section {
    margin-top: var(--space-5);
  }
  ul,
  dl {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .muted {
    color: var(--text-secondary);
    gap: 10px;
  }
  .grow {
    flex: 1;
    min-width: 0;
  }
  .facts .row {
    min-height: 40px;
  }
  dt {
    flex: none;
    width: 128px;
    color: var(--text-secondary);
  }
  dd {
    margin: 0;
    flex: 1;
    min-width: 0;
  }
  .pre {
    white-space: pre;
  }
  .status {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--text-tertiary);
  }
  .online .dot {
    background: var(--ok);
  }
  .connecting .dot {
    background: var(--warn);
  }
  .offline .dot {
    background: transparent;
    box-shadow: inset 0 0 0 1.5px var(--text-tertiary);
  }
  .note {
    margin: var(--space-2) 0 0 var(--space-1);
    font-size: var(--text-small);
    color: var(--text-secondary);
  }
  .note.error {
    color: var(--danger);
  }
  .invite {
    padding: var(--space-3);
  }
  .code {
    flex: 1;
    min-width: 0;
    font-family: var(--font-mono);
    line-height: 1.6;
    word-break: break-all;
    user-select: all;
  }
  .thread {
    padding: 0;
  }
  .thread-link {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    width: 100%;
    min-height: 56px;
    padding: var(--space-2) var(--space-3);
    border: none;
    background: transparent;
    text-align: left;
    cursor: default;
  }
  .thread-link:hover {
    background: var(--bg-hover);
  }
  .thread-text {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
  }
  .thread-title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .thread-meta {
    font-size: var(--text-small);
    color: var(--text-secondary);
  }
  .flag {
    flex: none;
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--danger-soft);
    color: var(--danger);
    font-size: 12px;
    font-weight: 500;
  }
  .state {
    flex: none;
    font-size: var(--text-small);
    color: var(--text-secondary);
  }
  .state.claimed {
    color: var(--accent);
  }
  .state.failed {
    color: var(--danger);
  }
  .state.paused {
    color: var(--warn);
  }
  .state.running {
    color: var(--accent);
  }
  .state.waiting_answer {
    color: var(--warn);
    font-weight: 600;
  }
  .create {
    margin-top: var(--space-2);
  }
  .chev {
    color: var(--text-tertiary);
  }
</style>
