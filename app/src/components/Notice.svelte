<script lang="ts">
  import type { Snippet } from "svelte";
  import Icon from "./Icon.svelte";

  // An information line (network notices) or an error with what to do next.
  let {
    tone = "info",
    text,
    children,
  }: { tone?: "info" | "network" | "error"; text?: string; children?: Snippet } = $props();
</script>

<div class="notice {tone}" role={tone === "error" ? "alert" : "note"}>
  <span class="glyph"><Icon name={tone === "error" ? "warning" : tone === "network" ? "network" : "info"} /></span>
  <div class="body">
    {#if text}<p>{text}</p>{/if}
    {#if children}{@render children()}{/if}
  </div>
</div>

<style>
  .notice {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    padding: 10px 14px;
    border-radius: var(--radius);
    border-left: 3px solid var(--text-tertiary);
    background: var(--bg-field);
    color: var(--text);
  }
  .glyph {
    margin-top: 2px;
    color: var(--text-secondary);
  }
  .network {
    border-left-color: var(--accent);
    background: var(--accent-soft);
  }
  .network .glyph {
    color: var(--accent);
  }
  .error {
    border-left-color: var(--danger);
    background: var(--danger-soft);
  }
  .error .glyph {
    color: var(--danger);
  }
  .body {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    min-width: 0;
  }
  p {
    margin: 0;
    font-size: var(--text-body);
    line-height: 1.55;
  }
</style>
