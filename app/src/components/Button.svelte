<script lang="ts">
  import type { Snippet } from "svelte";
  import Icon, { type IconName } from "./Icon.svelte";

  let {
    variant = "secondary",
    icon,
    type = "button",
    disabled = false,
    onclick,
    label,
    children,
  }: {
    variant?: "primary" | "secondary" | "plain" | "danger";
    icon?: IconName;
    type?: "button" | "submit";
    disabled?: boolean;
    onclick?: (e: MouseEvent) => void;
    /** Accessible name when the button shows only an icon. */
    label?: string;
    children?: Snippet;
  } = $props();
</script>

<button class="btn {variant}" class:icon-only={!children} {type} {disabled} {onclick} aria-label={label}>
  {#if icon}<Icon name={icon} />{/if}
  {#if children}<span>{@render children()}</span>{/if}
</button>

<style>
  .btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    min-height: 32px;
    padding: 0 14px;
    border-radius: var(--radius);
    border: 1px solid transparent;
    font-size: var(--text-body);
    font-weight: 500;
    line-height: 1;
    white-space: nowrap;
    cursor: default;
    transition: background-color 0.12s ease;
  }
  .btn:disabled {
    opacity: 0.45;
  }
  .icon-only {
    padding: 0;
    width: 32px;
  }
  .primary {
    background: var(--accent);
    color: var(--accent-text);
  }
  .primary:not(:disabled):hover {
    background: var(--accent-hover);
  }
  .secondary {
    background: var(--bg-control);
    border-color: var(--separator-strong);
  }
  .secondary:not(:disabled):hover {
    background: var(--bg-hover);
  }
  .plain {
    background: transparent;
    color: var(--accent);
    padding: 0 8px;
  }
  .plain:not(:disabled):hover {
    background: var(--accent-soft);
  }
  .danger {
    background: transparent;
    color: var(--danger);
    border-color: var(--separator-strong);
  }
  .danger:not(:disabled):hover {
    background: var(--danger-soft);
  }
</style>
