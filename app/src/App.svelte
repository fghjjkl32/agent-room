<script lang="ts">
  type Section = "rooms" | "activity" | "agents";

  const sections: { id: Section; label: string }[] = [
    { id: "rooms", label: "방" },
    { id: "activity", label: "활동 기록" },
    { id: "agents", label: "내 에이전트" },
  ];

  let current: Section = $state("rooms");
</script>

<div class="shell">
  <nav aria-label="메뉴">
    {#each sections as s (s.id)}
      <button type="button" aria-current={current === s.id ? "page" : undefined} onclick={() => (current = s.id)}>
        {s.label}
      </button>
    {/each}
  </nav>
  <main>
    <h1>{sections.find((s) => s.id === current)?.label}</h1>
  </main>
</div>

<style>
  :global(body) {
    margin: 0;
    font-family: -apple-system, BlinkMacSystemFont, "Apple SD Gothic Neo", sans-serif;
  }
  .shell {
    display: flex;
    height: 100vh;
  }
  nav {
    display: flex;
    flex-direction: column;
    width: 200px;
    padding: 12px 8px;
    border-right: 1px solid rgba(128, 128, 128, 0.3);
  }
  nav button {
    text-align: left;
    background: none;
    border: none;
    padding: 6px 10px;
    border-radius: 6px;
    font: inherit;
    color: inherit;
  }
  nav button[aria-current="page"] {
    background: rgba(128, 128, 128, 0.18);
  }
  main {
    flex: 1;
    padding: 20px 24px;
  }
  h1 {
    font-size: 20px;
    margin: 0;
  }
</style>
