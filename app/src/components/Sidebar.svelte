<script lang="ts">
  import Icon, { type IconName } from "./Icon.svelte";
  import { navigate, type Route } from "../lib/router";
  import type { RoomSummary } from "../lib/types";

  let { rooms, current }: { rooms: RoomSummary[]; current: Route } = $props();

  const nav: { route: "rooms" | "activity" | "agents"; label: string; icon: IconName }[] = [
    { route: "rooms", label: "방 목록", icon: "list" },
    { route: "activity", label: "활동 기록", icon: "activity" },
    { route: "agents", label: "내 에이전트 설정", icon: "agent" },
  ];

  const statusLabel = { online: "연결됨", offline: "연결 끊김", connecting: "연결 중" } as const;

  function navActive(r: (typeof nav)[number]["route"]): boolean {
    return current.name === r;
  }

  function roomActive(id: string): boolean {
    return (current.name === "room" || current.name === "thread") && current.roomId === id;
  }
</script>

<aside class="sidebar">
  <nav aria-label="메뉴">
    <ul>
      {#each nav as item (item.route)}
        <li>
          <button type="button" class="item" aria-current={navActive(item.route) ? "page" : undefined} onclick={() => navigate({ name: item.route })}>
            <Icon name={item.icon} />
            <span class="label">{item.label}</span>
          </button>
        </li>
      {/each}
    </ul>
  </nav>

  <nav class="rooms" aria-label="참여한 방">
    <h2>참여한 방</h2>
    {#if rooms.length === 0}
      <p class="none">아직 없습니다.</p>
    {:else}
      <ul>
        {#each rooms as room (room.roomId)}
          <li>
            <button
              type="button"
              class="item"
              aria-current={roomActive(room.roomId) ? "page" : undefined}
              onclick={() => navigate({ name: "room", roomId: room.roomId })}
            >
              <span class="dot {room.connected}" title={statusLabel[room.connected]}></span>
              <span class="visually-hidden">{statusLabel[room.connected]}</span>
              <span class="label">{room.name}</span>
              {#if room.pendingCount > 0}
                <span class="count" aria-label="참여 요청 {room.pendingCount}건">{room.pendingCount}</span>
              {/if}
              {#if room.isHost}<span class="badge">방장</span>{/if}
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  </nav>

  <div class="foot">
    <button type="button" class="item" aria-current={current.name === "createRoom" ? "page" : undefined} onclick={() => navigate({ name: "createRoom" })}>
      <Icon name="plus" />
      <span class="label">방 만들기</span>
    </button>
    <button type="button" class="item" aria-current={current.name === "joinRoom" ? "page" : undefined} onclick={() => navigate({ name: "joinRoom" })}>
      <Icon name="join" />
      <span class="label">초대 코드로 참여</span>
    </button>
  </div>
</aside>

<style>
  .sidebar {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    width: 232px;
    flex: none;
    padding: var(--space-3) var(--space-2);
    background: var(--bg-sidebar);
    backdrop-filter: saturate(180%) blur(20px);
    -webkit-backdrop-filter: saturate(180%) blur(20px);
    border-right: 1px solid var(--separator);
    overflow-y: auto;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .item {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    min-height: 32px;
    padding: 0 10px;
    border: none;
    border-radius: var(--radius);
    background: transparent;
    text-align: left;
    font-size: var(--text-body);
    cursor: default;
  }
  .item:hover {
    background: var(--bg-hover);
  }
  .item[aria-current="page"] {
    background: var(--bg-selected);
    font-weight: 600;
  }
  .item :global(.icon) {
    color: var(--text-secondary);
  }
  .item[aria-current="page"] :global(.icon) {
    color: var(--accent);
  }
  .label {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  h2 {
    margin: 0 0 4px;
    padding: 0 10px;
    font-size: var(--text-small);
    font-weight: 600;
    color: var(--text-secondary);
  }
  .rooms {
    flex: 1;
  }
  .none {
    margin: 0;
    padding: 0 10px;
    font-size: var(--text-small);
    color: var(--text-tertiary);
  }
  .dot {
    flex: none;
    width: 8px;
    height: 8px;
    margin: 0 4px;
    border-radius: 50%;
    background: var(--text-tertiary);
  }
  .dot.online {
    background: var(--ok);
  }
  .dot.connecting {
    background: var(--warn);
  }
  .dot.offline {
    background: transparent;
    box-shadow: inset 0 0 0 1.5px var(--text-tertiary);
  }
  .badge {
    flex: none;
    padding: 1px 6px;
    border-radius: 4px;
    border: 1px solid var(--separator-strong);
    font-size: 12px;
    font-weight: 500;
    color: var(--text-secondary);
    line-height: 1.4;
  }
  .count {
    flex: none;
    min-width: 18px;
    padding: 0 5px;
    border-radius: 9px;
    background: var(--accent);
    color: var(--accent-text);
    font-size: 12px;
    font-weight: 600;
    text-align: center;
    line-height: 18px;
  }
  .foot {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding-top: var(--space-2);
    border-top: 1px solid var(--separator);
  }
</style>
