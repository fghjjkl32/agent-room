<script lang="ts">
  import { onMount } from "svelte";
  import Button from "../components/Button.svelte";
  import EmptyState from "../components/EmptyState.svelte";
  import Icon from "../components/Icon.svelte";
  import Notice from "../components/Notice.svelte";
  import PageHeader from "../components/PageHeader.svelte";
  import Spinner from "../components/Spinner.svelte";
  import { ipc, onEvent, toAppError } from "../lib/ipc";
  import { navigate } from "../lib/router";
  import type { DiscoveredRoomDto, RoomSummary } from "../lib/types";

  let rooms: RoomSummary[] | null = $state(null);
  let roomsError: string | null = $state(null);
  let found: DiscoveredRoomDto[] | null = $state(null);
  let searching = $state(false);
  let foundError: string | null = $state(null);

  const statusLabel = { online: "연결됨", offline: "연결 끊김", connecting: "연결 중" } as const;

  async function loadRooms(): Promise<void> {
    try {
      rooms = await ipc.listRooms();
      roomsError = null;
    } catch (e) {
      roomsError = toAppError(e).message;
    }
  }

  async function discover(): Promise<void> {
    searching = true;
    foundError = null;
    try {
      found = await ipc.discoverRooms();
    } catch (e) {
      foundError = toAppError(e).message;
    } finally {
      searching = false;
    }
  }

  function meta(r: RoomSummary): string {
    const parts = [`멤버 ${r.memberCount}명`];
    if (r.isHost && r.pendingCount > 0) parts.push(`참여 요청 ${r.pendingCount}건`);
    return parts.join(", ");
  }

  onMount(() => {
    void loadRooms();
    void discover();
    return onEvent("rooms-changed", () => void loadRooms());
  });
</script>

<PageHeader title="방 목록" subtitle="이 PC 가 참여한 방과, 같은 네트워크에 열려 있는 방입니다.">
  {#snippet actions()}
    <Button icon="join" onclick={() => navigate({ name: "joinRoom" })}>초대 코드로 참여</Button>
    <Button variant="primary" icon="plus" onclick={() => navigate({ name: "createRoom" })}>방 만들기</Button>
  {/snippet}
</PageHeader>

<section aria-labelledby="joined-title">
  <h2 class="section-title" id="joined-title">참여한 방</h2>
  {#if roomsError}
    <Notice tone="error" text={roomsError}>
      <div><Button onclick={() => void loadRooms()}>다시 시도</Button></div>
    </Notice>
  {:else if rooms === null}
    <div class="group"><div class="row muted"><Spinner /> 방 목록을 불러오는 중입니다.</div></div>
  {:else if rooms.length === 0}
    <div class="group">
      <EmptyState icon="room" title="아직 참여한 방이 없습니다." body="방을 직접 만들어 동료를 초대하거나, 방장에게 받은 초대 코드로 참여하세요.">
        {#snippet actions()}
          <Button variant="primary" icon="plus" onclick={() => navigate({ name: "createRoom" })}>방 만들기</Button>
          <Button icon="join" onclick={() => navigate({ name: "joinRoom" })}>초대 코드로 참여</Button>
        {/snippet}
      </EmptyState>
    </div>
  {:else}
    <ul class="group" role="list">
      {#each rooms as room (room.roomId)}
        <li class="row room">
          <button type="button" class="room-link" onclick={() => navigate({ name: "room", roomId: room.roomId })}>
            <span class="room-icon"><Icon name="room" /></span>
            <span class="room-text">
              <span class="room-name">
                {room.name}
                {#if room.isHost}<span class="badge">방장</span>{/if}
              </span>
              <span class="room-meta">{meta(room)}</span>
            </span>
            <span class="status {room.connected}"><span class="dot"></span>{statusLabel[room.connected]}</span>
            <span class="chev"><Icon name="chevron" /></span>
          </button>
        </li>
      {/each}
    </ul>
  {/if}
</section>

<section aria-labelledby="found-title">
  <div class="section-head">
    <h2 class="section-title" id="found-title">같은 네트워크에서 찾은 방</h2>
    <Button variant="plain" disabled={searching} onclick={() => void discover()}>다시 찾기</Button>
  </div>
  {#if foundError}
    <Notice tone="error" text={foundError} />
  {:else if searching && found === null}
    <div class="group"><div class="row muted"><Spinner /> 같은 네트워크에 열린 방을 찾는 중입니다.</div></div>
  {:else if found && found.length > 0}
    <ul class="group" role="list">
      {#each found as f (`${f.addr}:${f.port}`)}
        <li class="row">
          <span class="room-icon quiet"><Icon name="network" /></span>
          <span class="room-text">
            <span class="room-name">{f.name}</span>
            <span class="room-meta">{f.addr}:{f.port}</span>
          </span>
          <Button onclick={() => navigate({ name: "joinRoom" })}>초대 코드로 참여</Button>
        </li>
      {/each}
    </ul>
  {:else}
    <div class="group"><div class="row muted">같은 네트워크에서 열린 방을 찾지 못했습니다.</div></div>
  {/if}
  <p class="foot">목록에 보이는 방에 들어가려면 방장에게 받은 초대 코드가 필요합니다.</p>
</section>

<style>
  section + section {
    margin-top: var(--space-5);
  }
  .section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 4px;
  }
  .section-head .section-title {
    margin-bottom: 0;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .muted {
    color: var(--text-secondary);
    gap: 10px;
  }
  .room {
    padding: 0;
    --row-inset: 60px;
  }
  .room-link {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    width: 100%;
    min-height: 60px;
    padding: var(--space-2) var(--space-3);
    border: none;
    background: transparent;
    text-align: left;
    cursor: default;
  }
  .room-link:hover {
    background: var(--bg-hover);
  }
  .room-icon {
    display: grid;
    place-items: center;
    flex: none;
    width: 28px;
    height: 28px;
    border-radius: 7px;
    background: var(--accent-soft);
    color: var(--accent);
  }
  .room-icon.quiet {
    background: var(--bg-field);
    color: var(--text-secondary);
  }
  .room-text {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
  }
  .room-name {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    font-weight: 600;
  }
  .room-meta {
    color: var(--text-secondary);
    font-size: var(--text-small);
  }
  .badge {
    padding: 1px 6px;
    border-radius: 4px;
    border: 1px solid var(--separator-strong);
    font-size: 12px;
    font-weight: 500;
    color: var(--text-secondary);
  }
  .status {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex: none;
    font-size: var(--text-small);
    color: var(--text-secondary);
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
  .chev {
    color: var(--text-tertiary);
  }
  .foot {
    margin: var(--space-2) 0 0 var(--space-1);
    font-size: var(--text-small);
    color: var(--text-secondary);
  }
</style>
