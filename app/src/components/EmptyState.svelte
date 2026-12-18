<script lang="ts">
  import type { Snippet } from "svelte";
  import Icon, { type IconName } from "./Icon.svelte";

  // What a list shows when it has nothing yet: what is missing and what to do about it.
  let { icon, title, body, actions }: { icon: IconName; title: string; body?: string; actions?: Snippet } = $props();
</script>

<div class="empty">
  <span class="mark"><Icon name={icon} size={20} /></span>
  <p class="title">{title}</p>
  {#if body}<p class="body">{body}</p>{/if}
  {#if actions}<div class="actions">{@render actions()}</div>{/if}
</div>

<style>
  .empty {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 6px;
    padding: var(--space-4) var(--space-3);
  }
  .mark {
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    margin-bottom: 4px;
    border-radius: 8px;
    border: 1px solid var(--separator-strong);
    color: var(--text-secondary);
  }
  .title {
    margin: 0;
    font-weight: 600;
  }
  .body {
    margin: 0;
    max-width: 46ch;
    color: var(--text-secondary);
    font-size: var(--text-body);
  }
  .actions {
    display: flex;
    gap: var(--space-2);
    margin-top: var(--space-2);
  }
</style>
