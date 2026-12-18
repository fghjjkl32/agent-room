<script lang="ts">
  import { onMount } from "svelte";
  import Sidebar from "./components/Sidebar.svelte";
  import Activity from "./screens/Activity.svelte";
  import Agents from "./screens/Agents.svelte";
  import CreateRoom from "./screens/CreateRoom.svelte";
  import JoinRoom from "./screens/JoinRoom.svelte";
  import RoomDetail from "./screens/RoomDetail.svelte";
  import RoomList from "./screens/RoomList.svelte";
  import { ipc, onEvent } from "./lib/ipc";
  import { navigate, route } from "./lib/router";
  import type { RoomSummary } from "./lib/types";

  let rooms: RoomSummary[] = $state([]);

  async function loadRooms(): Promise<void> {
    try {
      rooms = await ipc.listRooms();
    } catch {
      // The room list screen shows the failure; the sidebar keeps the last list it had.
    }
  }

  const titles = {
    room: "방",
    thread: "스레드",
    agents: "내 에이전트 설정",
    activity: "활동 기록",
  } as const;

  onMount(() => {
    void loadRooms();
    const offRooms = onEvent("rooms-changed", () => void loadRooms());
    const offNav = onEvent("navigate", (p) => navigate(p.route));
    return () => {
      offRooms();
      offNav();
    };
  });
</script>

<div class="shell">
  <Sidebar {rooms} current={$route} />
  <main>
    <div class="content">
      {#if $route.name === "rooms"}
        <RoomList />
      {:else if $route.name === "createRoom"}
        <CreateRoom />
      {:else if $route.name === "joinRoom"}
        <JoinRoom />
      {:else if $route.name === "room"}
        {#key $route.roomId}<RoomDetail roomId={$route.roomId} />{/key}
      {:else if $route.name === "agents"}
        <Agents />
      {:else if $route.name === "activity"}
        <Activity />
      {:else}
        <h1>{titles[$route.name]}</h1>
      {/if}
    </div>
  </main>
</div>

<style>
  .shell {
    display: flex;
    height: 100vh;
    min-width: 820px;
    min-height: 560px;
  }
  main {
    flex: 1;
    min-width: 0;
    overflow-y: auto;
    background: var(--bg);
  }
  .content {
    max-width: 720px;
    padding: var(--space-5) var(--space-6) var(--space-6);
  }
  h1 {
    margin: 0;
    font-size: var(--text-title);
    font-weight: 700;
    letter-spacing: -0.01em;
  }
</style>
