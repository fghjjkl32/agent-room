<script lang="ts">
  import type { Snippet } from "svelte";

  let { title, subtitle, actions }: { title: string; subtitle?: string; actions?: Snippet } = $props();
</script>

<header class="page-head">
  <div class="text">
    <h1>{title}</h1>
    {#if subtitle}<p>{subtitle}</p>{/if}
  </div>
  {#if actions}<div class="actions">{@render actions()}</div>{/if}
</header>

<style>
  .page-head {
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: var(--space-3);
    padding-bottom: var(--space-3);
    margin-bottom: var(--space-4);
    border-bottom: 1px solid var(--separator);
  }
  .text {
    min-width: 0;
  }
  h1 {
    margin: 0;
    font-size: var(--text-title);
    font-weight: 700;
    line-height: 1.25;
    letter-spacing: -0.01em;
  }
  p {
    margin: 6px 0 0;
    max-width: 60ch;
    color: var(--text-secondary);
  }
  .actions {
    display: flex;
    gap: var(--space-2);
    flex: none;
  }
</style>
