<script lang="ts">
  import { onMount } from "svelte";
  import Sidebar from "./components/Sidebar.svelte";
  import Activity from "./screens/Activity.svelte";
  import Agents from "./screens/Agents.svelte";
  import CreateRoom from "./screens/CreateRoom.svelte";
  import JoinRoom from "./screens/JoinRoom.svelte";
  import RoomDetail from "./screens/RoomDetail.svelte";
  import RoomList from "./screens/RoomList.svelte";
  import Thread from "./screens/Thread.svelte";
  import Workspace from "./screens/Workspace.svelte";
  import Intro from "./components/Intro.svelte";
  import Tour from "./components/Tour.svelte";
  import { ipc, ipcMode, onEvent } from "./lib/ipc";
  import { finishOnboarding, loadDone, onboarding, shouldAutoStart, startIntro, startTour } from "./lib/onboarding";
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

  onMount(() => {
    // First launch of the real app: what it is, then the tour (once; replay from 내 에이전트 설정).
    if ($onboarding.kind === "off" && shouldAutoStart(loadDone(), ipcMode())) startIntro();
    void loadRooms();
    const offRooms = onEvent("rooms-changed", () => void loadRooms());
    // A tray or notification click ends the onboarding first, so the screen it opens is usable.
    const offNav = onEvent("navigate", (p) => {
      if ($onboarding.kind !== "off") finishOnboarding();
      navigate(p.route);
    });
    return () => {
      offRooms();
      offNav();
    };
  });
</script>

<div class="shell" inert={$onboarding.kind !== "off"}>
  <Sidebar {rooms} current={$route} />
  <main>
    <div class="content" class:wide={$route.name === "workspace"}>
      {#if $route.name === "rooms"}
        <RoomList />
      {:else if $route.name === "createRoom"}
        <CreateRoom />
      {:else if $route.name === "joinRoom"}
        <JoinRoom />
      {:else if $route.name === "room"}
        {#key $route.roomId}<RoomDetail roomId={$route.roomId} />{/key}
      {:else if $route.name === "thread"}
        <Thread roomId={$route.roomId} taskId={$route.taskId} />
      {:else if $route.name === "workspace"}
        <Workspace roomId={$route.roomId} workspaceId={$route.workspaceId} />
      {:else if $route.name === "agents"}
        <Agents />
      {:else if $route.name === "activity"}
        <Activity />
      {/if}
    </div>
  </main>
</div>

{#if $onboarding.kind === "intro"}
  <Intro slide={$onboarding.slide} onstarttour={() => startTour()} onclose={finishOnboarding} />
{:else if $onboarding.kind === "tour"}
  <Tour step={$onboarding.step} onclose={finishOnboarding} />
{/if}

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
  /* The shared workspace uses the whole window: two columns that scroll on their own. */
  .content.wide {
    max-width: none;
    height: 100%;
    padding: var(--space-4) var(--space-5);
  }
</style>
