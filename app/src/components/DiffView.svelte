<script lang="ts">
  import Notice from "./Notice.svelte";
  import { splitPath } from "../lib/threadText";
  import { splitPatch } from "../lib/workspaceText";

  // A patch read in place: split by file, added lines green, removed lines red. `only` narrows it
  // to one file; a cut patch says so.
  let { text, truncated = false, only = null }: { text: string; truncated?: boolean; only?: string | null } = $props();

  const files = $derived(splitPatch(text));
  const shown = $derived(only ? files.filter((f) => f.path === only) : files);
</script>

<section class="diff" aria-label="diff">
  {#if truncated}
    <Notice text="diff 가 너무 커서 앞부분만 보여 줍니다. 나머지는 PR 에서 확인할 수 있습니다." />
  {/if}
  {#if shown.length === 0}
    <p class="empty">{only ? "이 파일의 diff 가 잘린 부분에 있어 보여 줄 수 없습니다." : "보여 줄 diff 가 없습니다."}</p>
  {/if}
  {#each shown as f (f.path)}
    {@const [dir, base] = splitPath(f.path)}
    <div class="file">
      <h4 class="name"><code><span class="dir">{dir}</span>{base}</code></h4>
      <pre class="lines">{#each f.lines as l, i (i)}<span class="line {l.kind}">{l.text || " "}</span>{/each}</pre>
    </div>
  {/each}
</section>

<style>
  .diff {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
  }
  .empty {
    margin: 0;
    color: var(--text-secondary);
  }
  .file {
    border: 1px solid var(--separator);
    border-radius: var(--radius-group);
    background: var(--bg-group);
    overflow: hidden;
  }
  .name {
    margin: 0;
    padding: 8px 12px;
    border-bottom: 1px solid var(--separator);
    background: var(--bg-field);
    font-size: var(--text-body);
    font-weight: 600;
  }
  code {
    font-family: var(--font-mono);
    font-size: 14px;
    word-break: break-all;
  }
  .dir {
    color: var(--text-secondary);
    font-weight: 400;
  }
  .lines {
    margin: 0;
    padding: 6px 0;
    overflow-x: auto;
    font-family: var(--font-mono);
    font-size: 14px;
    line-height: 1.55;
  }
  .line {
    display: block;
    padding: 0 12px;
    white-space: pre;
  }
  .add {
    background: color-mix(in srgb, var(--ok) 14%, transparent);
    color: color-mix(in srgb, var(--ok) 70%, var(--text));
  }
  .del {
    background: var(--danger-soft);
    color: color-mix(in srgb, var(--danger) 75%, var(--text));
  }
  .hunk {
    margin: 4px 0;
    color: var(--text-secondary);
    background: var(--accent-soft);
  }
</style>
