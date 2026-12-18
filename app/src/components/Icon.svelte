<script lang="ts" module>
  export type IconName =
    | "room"
    | "activity"
    | "agent"
    | "plus"
    | "join"
    | "copy"
    | "download"
    | "check"
    | "x"
    | "chevron"
    | "back"
    | "info"
    | "warning"
    | "network"
    | "list";
</script>

<script lang="ts">
  // Stroke icons drawn on a 16px grid; colour follows the text (currentColor).
  let { name, size = 16 }: { name: IconName; size?: number } = $props();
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
  {#if name === "room"}
    <path d="M2.5 6.5 8 2.5l5.5 4v6.5a.5.5 0 0 1-.5.5H3a.5.5 0 0 1-.5-.5Z" />
    <path d="M6.5 13.5v-4h3v4" />
  {:else if name === "activity"}
    <path d="M1.5 8h3l1.75-4.5 3.5 9L11.5 8h3" />
  {:else if name === "agent"}
    <rect x="3" y="5" width="10" height="8" rx="2" />
    <path d="M8 5V2.5M6 9h.01M10 9h.01M1.5 8.5v2M14.5 8.5v2" />
  {:else if name === "plus"}
    <path d="M8 3v10M3 8h10" />
  {:else if name === "join"}
    <path d="M9.5 2.5h3a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1h-3" />
    <path d="M2.5 8h7M6.5 5l3 3-3 3" />
  {:else if name === "copy"}
    <rect x="5.5" y="5.5" width="8" height="8" rx="1.5" />
    <path d="M3.5 10.5h-.5a.5.5 0 0 1-.5-.5V3a.5.5 0 0 1 .5-.5h7a.5.5 0 0 1 .5.5v.5" />
  {:else if name === "download"}
    <path d="M8 2.5v8M4.5 7 8 10.5 11.5 7M3 13.5h10" />
  {:else if name === "check"}
    <path d="m3 8.5 3 3 7-7" />
  {:else if name === "x"}
    <path d="m4 4 8 8M12 4l-8 8" />
  {:else if name === "chevron"}
    <path d="m6 3.5 4.5 4.5L6 12.5" />
  {:else if name === "back"}
    <path d="M10 3.5 5.5 8l4.5 4.5" />
  {:else if name === "info"}
    <circle cx="8" cy="8" r="6" />
    <path d="M8 7.25V11M8 5h.01" />
  {:else if name === "warning"}
    <path d="M7.13 2.5a1 1 0 0 1 1.74 0l5.5 9.75a1 1 0 0 1-.87 1.5H2.5a1 1 0 0 1-.87-1.5Z" />
    <path d="M8 6.5v3M8 11.5h.01" />
  {:else if name === "network"}
    <path d="M1.75 6.25a9 9 0 0 1 12.5 0M4 8.75a5.75 5.75 0 0 1 8 0M6.25 11.25a2.5 2.5 0 0 1 3.5 0" />
    <path d="M8 13.5h.01" />
  {:else if name === "list"}
    <path d="M5.5 4h8M5.5 8h8M5.5 12h8M2.5 4h.01M2.5 8h.01M2.5 12h.01" />
  {/if}
</svg>

<style>
  .icon {
    flex: none;
    display: block;
  }
</style>
