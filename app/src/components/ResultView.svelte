<script lang="ts">
  import { untrack } from "svelte";
  import Button from "./Button.svelte";
  import Notice from "./Notice.svelte";
  import Spinner from "./Spinner.svelte";
  import ThreadIcon from "./ThreadIcon.svelte";
  import { ipc, toAppError } from "../lib/ipc";
  import { elapsedText, sizeText } from "../lib/threadText";
  import type { ArtifactPreview, ResultArtifact, ThreadDetail } from "../lib/types";

  // The final answer (or why it failed), time taken, usage when the AI reported it, and the files
  // it produced: images inline, anything else (and the full diff, marked) as a download.
  let { roomId, detail }: { roomId: string; detail: ThreadDetail } = $props();

  const finished = $derived(detail.task.state === "done" || detail.task.state === "failed");
  const failed = $derived(detail.task.state === "failed");
  const attachments = $derived(detail.artifacts);

  /** Per attachment id: a loaded image, `"file"` (not an image), or still loading. */
  let previews: Record<string, ArtifactPreview | "file" | "loading"> = $state({});
  let saved: Record<string, string> = $state({});
  let errors: Record<string, string> = $state({});

  $effect(() => {
    const list = attachments;
    untrack(() => {
      for (const a of list) {
        if (previews[a.id] !== undefined) continue;
        if (a.kind !== "image") {
          previews[a.id] = "file";
          continue;
        }
        previews[a.id] = "loading";
        ipc.previewArtifact(roomId, a.id).then(
          (p) => {
            previews[a.id] = p;
          },
          () => {
            previews[a.id] = "file";
          },
        );
      }
    });
  });

  async function download(a: ResultArtifact): Promise<void> {
    delete errors[a.id];
    try {
      saved[a.id] = await ipc.downloadArtifact(roomId, a.id);
    } catch (e) {
      errors[a.id] = toAppError(e).message;
    }
  }

</script>

<section aria-labelledby="final-title">
  <h3 class="section-title" id="final-title">{failed ? "실패 사유" : "최종 결과"}</h3>
  {#if detail.result}
    <div class="group final" class:failed><p class="final-text">{detail.result}</p></div>
  {:else}
    <div class="group"><p class="row muted">{finished ? "AI 가 결과를 남기지 않았습니다." : "아직 결과가 없습니다. 작업이 끝나면 여기에 보입니다."}</p></div>
  {/if}
</section>

<section aria-labelledby="cost-title">
  <h3 class="section-title" id="cost-title">걸린 시간과 사용량</h3>
  <dl class="group facts">
    <div class="row">
      <dt>걸린 시간</dt>
      <dd>{detail.elapsedMs !== null ? elapsedText(detail.elapsedMs) : finished ? "알 수 없음" : "작업이 끝나면 계산합니다."}</dd>
    </div>
    {#if detail.usage}
      <div class="row">
        <dt>사용량</dt>
        <dd>{detail.usage}</dd>
      </div>
    {/if}
  </dl>
  {#if !detail.usage && finished}<p class="foot">AI 가 토큰 사용량을 알려 주지 않았습니다.</p>{/if}
</section>

{#if attachments.length > 0}
  <section aria-labelledby="files-title">
    <h3 class="section-title" id="files-title">결과물</h3>
    <ul class="files" role="list">
      {#each attachments as a (a.id)}
        {@const p = previews[a.id]}
        <li class="file group">
          {#if p && p !== "file" && p !== "loading"}
            <div class="shot"><img src="data:{p.mime};base64,{p.dataBase64}" alt={a.name} /></div>
          {:else if p === "loading"}
            <div class="shot loading"><Spinner /></div>
          {/if}
          <div class="row f-row">
            <span class="f-icon"><ThreadIcon name={p && p !== "file" ? "image" : "file"} /></span>
            <span class="f-name">{a.name}</span>
            {#if a.kind === "patch"}<span class="f-tag">전체 diff</span>{/if}
            <span class="f-size">{sizeText(a.size)}</span>
            <Button variant="plain" icon="download" onclick={() => void download(a)}>내려받기</Button>
          </div>
          {#if saved[a.id]}<p class="row saved" role="status">저장했습니다: <code>{saved[a.id]}</code></p>{/if}
          {#if errors[a.id]}<div class="f-err"><Notice tone="error" text={errors[a.id]} /></div>{/if}
        </li>
      {/each}
    </ul>
  </section>
{/if}

<style>
  section + section {
    margin-top: var(--space-4);
  }
  .muted {
    color: var(--text-secondary);
  }
  p.row {
    margin: 0;
  }
  .final {
    padding: 14px var(--space-3);
    border-left: 3px solid var(--ok);
  }
  .final.failed {
    border-left-color: var(--danger);
  }
  .final-text {
    margin: 0;
    white-space: pre-wrap;
    line-height: 1.65;
  }
  .facts {
    margin: 0;
  }
  .facts .row {
    min-height: 44px;
  }
  dt {
    flex: none;
    width: 88px;
    color: var(--text-secondary);
  }
  dd {
    margin: 0;
    flex: 1;
    min-width: 0;
    font-variant-numeric: tabular-nums;
  }
  .foot {
    margin: var(--space-2) 0 0 var(--space-1);
    font-size: var(--text-small);
    color: var(--text-secondary);
  }
  .files {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
  }
  .shot {
    display: grid;
    place-items: center;
    padding: var(--space-3);
    background: var(--bg-field);
    border-bottom: 1px solid var(--separator);
  }
  .shot.loading {
    min-height: 120px;
  }
  .shot img {
    display: block;
    max-width: 100%;
    max-height: 360px;
    border-radius: 4px;
    box-shadow: 0 0 0 1px var(--separator);
  }
  .f-row {
    min-height: 44px;
  }
  .f-icon {
    color: var(--text-secondary);
  }
  .f-name {
    flex: 1;
    min-width: 0;
    font-family: var(--font-mono);
    font-size: 12.5px;
    word-break: break-all;
  }
  .f-tag {
    flex: none;
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--accent-soft);
    color: var(--accent);
    font-size: var(--text-small);
  }
  .f-size {
    flex: none;
    color: var(--text-secondary);
    font-size: var(--text-small);
    font-variant-numeric: tabular-nums;
  }
  .saved {
    min-height: 36px;
    border-top: 1px solid var(--separator);
    font-size: var(--text-small);
    color: var(--ok);
  }
  .saved code {
    color: var(--text);
    word-break: break-all;
  }
  .f-err {
    padding: 0 var(--space-3) var(--space-3);
  }
</style>
