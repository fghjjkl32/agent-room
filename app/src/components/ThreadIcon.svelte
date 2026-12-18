<script lang="ts" module>
  export type ThreadIconName = "read" | "edit" | "command" | "note" | "person" | "ai" | "commit" | "file" | "image" | "pause" | "pr";
</script>

<script lang="ts">
  // Thread-only stroke icons on the same 16px grid as Icon.svelte (currentColor).
  let { name, size = 16 }: { name: ThreadIconName; size?: number } = $props();
</script>

<svg
  class="icon"
  width={size}
  height={size}
  viewBox="0 0 16 16"
  fill="none"
  stroke="currentColor"
  stroke-width="1.4"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
  data-icon={name}
>
  {#if name === "read"}
    <path d="M1.5 8s2.4-4.5 6.5-4.5S14.5 8 14.5 8 12.1 12.5 8 12.5 1.5 8 1.5 8Z" />
    <circle cx="8" cy="8" r="2" />
  {:else if name === "edit"}
    <path d="M10.5 2.5 13.5 5.5 6 13H3v-3Z" />
    <path d="M9 4l3 3" />
  {:else if name === "command"}
    <rect x="1.5" y="2.5" width="13" height="11" rx="1.5" />
    <path d="m4.5 6.5 2 1.75-2 1.75M8.5 10.5h3" />
  {:else if name === "note"}
    <path d="M3.5 2.5h6l3 3v8h-9Z" />
    <path d="M6 8h4M6 10.5h4" />
  {:else if name === "person"}
    <circle cx="8" cy="5.5" r="2.5" />
    <path d="M3 13.5c.6-2.6 2.6-4 5-4s4.4 1.4 5 4" />
  {:else if name === "ai"}
    <rect x="3" y="5" width="10" height="8" rx="2" />
    <path d="M8 5V2.5M6 9h.01M10 9h.01" />
  {:else if name === "commit"}
    <circle cx="8" cy="8" r="2.5" />
    <path d="M1.5 8h4M10.5 8h4" />
  {:else if name === "file"}
    <path d="M4 1.5h5.5l3 3v10H4Z" />
    <path d="M9.5 1.5v3h3" />
  {:else if name === "image"}
    <rect x="2" y="3" width="12" height="10" rx="1.5" />
    <circle cx="6" cy="6.5" r="1" />
    <path d="m2.5 12 3.5-3.5 2.5 2.5 2-2 3 3" />
  {:else if name === "pause"}
    <circle cx="8" cy="8" r="6.25" />
    <path d="M6.5 5.75v4.5M9.5 5.75v4.5" />
  {:else if name === "pr"}
    <circle cx="4.5" cy="3.5" r="1.5" />
    <circle cx="4.5" cy="12.5" r="1.5" />
    <circle cx="11.5" cy="12.5" r="1.5" />
    <path d="M4.5 5v6M11.5 11V6.5a2 2 0 0 0-2-2H7M8.5 3 7 4.5 8.5 6" />
  {/if}
</svg>

<style>
  .icon {
    flex: none;
    display: block;
  }
</style>
