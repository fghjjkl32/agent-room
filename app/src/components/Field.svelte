<script lang="ts">
  import type { Snippet } from "svelte";

  // One labelled form row: label on top, the control, then a hint or an error line.
  let {
    label,
    id,
    hint,
    error,
    children,
  }: { label: string; id: string; hint?: string; error?: string | null; children: Snippet } = $props();
</script>

<div class="field" class:invalid={!!error}>
  <label for={id}>{label}</label>
  {@render children()}
  {#if error}
    <p class="error" id="{id}-error" role="alert">{error}</p>
  {:else if hint}
    <p class="hint" id="{id}-hint">{hint}</p>
  {/if}
</div>

<style>
  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  label {
    font-weight: 600;
    font-size: var(--text-body);
  }
  .hint,
  .error {
    margin: 0;
    font-size: var(--text-small);
    line-height: 1.45;
  }
  .hint {
    color: var(--text-secondary);
  }
  .error {
    color: var(--danger);
  }
  .field :global(input),
  .field :global(textarea) {
    width: 100%;
    padding: 7px 10px;
    border-radius: var(--radius);
    border: 1px solid var(--separator-strong);
    background: var(--bg-control);
    font-size: var(--text-body);
    line-height: 1.4;
  }
  .field :global(textarea) {
    resize: vertical;
    min-height: 72px;
    font-family: var(--font-mono);
    font-size: var(--text-small);
  }
  .field :global(input:focus),
  .field :global(textarea:focus) {
    outline: none;
    border-color: var(--accent);
    box-shadow: 0 0 0 3px var(--focus);
  }
  .invalid :global(input),
  .invalid :global(textarea) {
    border-color: var(--danger);
  }
</style>
