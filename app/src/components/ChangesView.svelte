<script lang="ts">
  import Button from "./Button.svelte";
  import Notice from "./Notice.svelte";
  import ThreadIcon from "./ThreadIcon.svelte";
  import { ipc, toAppError } from "../lib/ipc";
  import { parseChanges, splitPath, type FileStatus, type ParsedChanges } from "../lib/threadText";
  import type { ChangesDto, TaskState, WsChangesDto } from "../lib/types";

  // What the AI changed: files with line counts, commits, the PR, a notice for uncommitted work
  // and the full diff as a download. A shared workspace passes `ws` instead: its file list and
  // commits come structured, a file can be picked (`onpick`) and the diff is shown, not downloaded.
  let {
    roomId,
    changes = null,
    taskKind = "code",
    taskState = "claimed",
    prLink = null,
    ws,
    picked = null,
    onpick,
  }: {
    roomId: string;
    changes?: ChangesDto | null;
    taskKind?: string;
    taskState?: TaskState;
    prLink?: string | null;
    ws?: WsChangesDto | null;
    picked?: string | null;
    onpick?: (path: string) => void;
  } = $props();

  const wsStatus: Record<WsChangesDto["files"][number]["status"], FileStatus> = { added: "추가", modified: "수정", deleted: "삭제", renamed: "이름 변경" };

  function fromWs(w: WsChangesDto): ParsedChanges {
    return {
      fileCount: w.files.length + w.filesOmitted,
      added: w.totalAdded,
      removed: w.totalRemoved,
      commitCount: w.commits.length,
      files: w.files.map((f) => ({ status: wsStatus[f.status], path: f.path, lines: f.added === null || f.removed === null ? null : [f.added, f.removed] })),
      moreFiles: w.filesOmitted,
      commits: w.commits.map((c) => ({ hash: c.sha, subject: c.subject })),
      moreCommits: 0,
      notes: w.patchError ? [`diff 를 올리지 못했습니다: ${w.patchError}`] : [],
    };
  }

  const isWs = $derived(ws !== undefined);
  const parsed = $derived(ws ? fromWs(ws) : changes ? parseChanges(changes.summary) : null);
  const uncommitted = $derived(!isWs && parsed !== null && parsed.commitCount === null);

  let saving = $state(false);
  let saved: string | null = $state(null);
  let saveError: string | null = $state(null);
  let copied = $state(false);

  async function download(id: string): Promise<void> {
    saving = true;
    saveError = null;
    try {
      saved = await ipc.downloadArtifact(roomId, id);
    } catch (e) {
      saveError = toAppError(e).message;
    } finally {
      saving = false;
    }
  }

  async function copyPr(url: string): Promise<void> {
    try {
      await navigator.clipboard.writeText(url);
      copied = true;
    } catch {
      copied = false;
    }
  }

  const statusClass: Record<FileStatus, string> = { 추가: "add", 수정: "mod", 삭제: "del", "이름 변경": "ren" };

  /** Five cells split between added and removed lines, like `git diff --stat`. */
  function bar(lines: [number, number]): ("a" | "r" | "e")[] {
    const [a, r] = lines;
    const total = a + r;
    if (total === 0) return ["e", "e", "e", "e", "e"];
    const cells = Math.min(5, Math.max(1, Math.ceil(Math.log2(total + 1))));
    const adds = Math.round((a / total) * cells);
    return [...Array(5)].map((_, i) => (i < adds ? "a" : i < cells ? "r" : "e"));
  }

  const emptyText = $derived(
    isWs
      ? "요청을 처리해 코드가 바뀌면 바뀐 파일과 커밋이 여기에 정리됩니다."
      : taskKind === "lending"
      ? "빌려주기 작업은 코드를 바꾸지 않아 변경 내용이 없습니다."
      : taskState === "done" || taskState === "failed"
        ? "이 작업에서 바뀐 코드가 없습니다."
        : "작업이 끝나면 AI 가 바꾼 코드가 여기에 정리됩니다.",
  );
</script>

{#if !changes && !ws}
  <div class="group"><p class="row muted">{emptyText}</p></div>
{:else}
  {#if parsed}
    <div class="totals">
      <span class="stat">파일 <strong>{parsed.fileCount}</strong>개</span>
      <span class="stat add"><strong>+{parsed.added}</strong></span>
      <span class="stat del"><strong>−{parsed.removed}</strong></span>
      {#if parsed.commitCount !== null}<span class="stat">커밋 <strong>{parsed.commitCount}</strong>개</span>{/if}
    </div>

    {#if uncommitted || parsed.notes.length > 0}
      <div class="notes">
        <Notice tone={uncommitted ? "error" : "info"}>
          {#if uncommitted}<p class="lead">커밋하지 않은 변경입니다. PR 에 들어가지 않았습니다.</p>{/if}
          {#each parsed.notes as n (n)}<p>{n}</p>{/each}
        </Notice>
      </div>
    {/if}

    <section aria-labelledby="files-title">
      <h3 class="section-title" id="files-title">바뀐 파일</h3>
      <ul class="group files" role="list">
        {#each parsed.files as f (f.path)}
          {@const [dir, base] = splitPath(f.path)}
          <li class="row file">
            <span class="status {statusClass[f.status]}">{f.status}</span>
            {#if onpick}
              <button type="button" class="path pick" aria-pressed={picked === f.path} onclick={() => onpick(f.path)}>
                <code><span class="dir">{dir}</span><span class="base">{base}</span></code>
              </button>
            {:else}
              <code class="path"><span class="dir">{dir}</span><span class="base">{base}</span></code>
            {/if}
            {#if f.lines}
              <span class="counts"><span class="add">+{f.lines[0]}</span> <span class="del">−{f.lines[1]}</span></span>
              <span class="bar" aria-hidden="true">{#each bar(f.lines) as c, i (i)}<span class="cell {c}"></span>{/each}</span>
            {:else}
              <span class="counts muted">바이너리</span>
            {/if}
          </li>
        {/each}
        {#if parsed.moreFiles > 0}<li class="row muted small">외 {parsed.moreFiles}개 파일</li>{/if}
      </ul>
    </section>

    {#if parsed.commits.length > 0}
      <section aria-labelledby="commits-title">
        <h3 class="section-title" id="commits-title">커밋</h3>
        <ul class="group" role="list">
          {#each parsed.commits as c (c.hash)}
            <li class="row commit">
              <span class="c-icon"><ThreadIcon name="commit" /></span>
              <code class="hash">{c.hash}</code>
              <span class="subject">{c.subject}</span>
            </li>
          {/each}
          {#if parsed.moreCommits > 0}<li class="row muted small">외 {parsed.moreCommits}개 커밋</li>{/if}
        </ul>
      </section>
    {/if}
  {:else if changes}
    <pre class="raw">{changes.summary}</pre>
  {/if}

  {#if prLink}
    <section aria-labelledby="pr-title">
      <h3 class="section-title" id="pr-title">PR</h3>
      <div class="group">
        <div class="row">
          <span class="c-icon"><ThreadIcon name="pr" /></span>
          <code class="pr">{prLink}</code>
          <Button variant="plain" icon={copied ? "check" : "copy"} onclick={() => void copyPr(prLink!)}>{copied ? "복사했습니다" : "주소 복사"}</Button>
        </div>
      </div>
    </section>
  {/if}

  {#if changes}
  <section aria-labelledby="diff-title">
    <h3 class="section-title" id="diff-title">전체 diff</h3>
    <div class="group">
      <div class="row diff">
        <span class="d-text">
          {#if changes.patchArtifactId}
            바뀐 줄을 모두 담은 diff 파일입니다. 받은 파일 폴더에 저장합니다.
          {:else}
            전체 diff 가 올라오지 않아 내려받을 수 없습니다.
          {/if}
        </span>
        <Button icon="download" disabled={!changes.patchArtifactId || saving} onclick={() => void download(changes.patchArtifactId!)}>전체 diff(.patch) 내려받기</Button>
      </div>
      {#if saved}<p class="row saved" role="status">저장했습니다: <code>{saved}</code></p>{/if}
    </div>
    {#if saveError}<div class="err"><Notice tone="error" text={saveError} /></div>{/if}
  </section>
  {/if}
{/if}

<style>
  section {
    margin-top: var(--space-4);
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .muted {
    color: var(--text-secondary);
  }
  p.row {
    margin: 0;
  }
  .small {
    min-height: 36px;
    font-size: var(--text-small);
  }
  .totals {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 6px 18px;
    color: var(--text-secondary);
  }
  .totals strong {
    color: var(--text);
    font-size: 17px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .add,
  .totals .add strong {
    color: var(--ok);
  }
  .del,
  .totals .del strong {
    color: var(--danger);
  }
  .notes {
    margin-top: var(--space-3);
  }
  .notes p {
    margin: 0;
    line-height: 1.55;
  }
  .notes .lead {
    font-weight: 600;
  }
  .file {
    min-height: 40px;
    gap: 12px;
    --row-inset: 16px;
  }
  .status {
    flex: none;
    width: 58px;
    text-align: center;
    padding: 1px 0;
    border-radius: 4px;
    font-size: 12px;
    font-weight: 500;
    background: var(--bg-field);
    color: var(--text-secondary);
  }
  .status.add {
    background: color-mix(in srgb, var(--ok) 14%, transparent);
    color: var(--ok);
  }
  .status.del {
    background: var(--danger-soft);
    color: var(--danger);
  }
  .status.mod {
    background: var(--accent-soft);
    color: var(--accent);
  }
  code {
    font-family: var(--font-mono);
    font-size: 12.5px;
  }
  .path {
    flex: 1;
    min-width: 0;
    word-break: break-all;
  }
  .dir {
    color: var(--text-secondary);
  }
  .pick {
    padding: 2px 6px;
    margin: -2px -6px;
    border: none;
    border-radius: 4px;
    background: none;
    color: inherit;
    text-align: left;
    cursor: default;
  }
  .pick:hover {
    background: var(--bg-hover);
  }
  .pick[aria-pressed="true"] {
    background: var(--accent-soft);
  }
  .pick[aria-pressed="true"] .base {
    color: var(--accent);
    font-weight: 600;
  }
  .counts {
    flex: none;
    font-family: var(--font-mono);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }
  .bar {
    display: inline-flex;
    gap: 2px;
    flex: none;
  }
  .cell {
    width: 7px;
    height: 7px;
    border-radius: 1.5px;
    background: var(--separator-strong);
  }
  .cell.a {
    background: var(--ok);
  }
  .cell.r {
    background: var(--danger);
  }
  .commit {
    min-height: 40px;
    gap: 12px;
    --row-inset: 44px;
  }
  .c-icon {
    flex: none;
    color: var(--text-secondary);
  }
  .hash {
    flex: none;
    color: var(--text-secondary);
  }
  .subject {
    flex: 1;
    min-width: 0;
  }
  .pr {
    flex: 1;
    min-width: 0;
    word-break: break-all;
  }
  .diff {
    min-height: 56px;
  }
  .d-text {
    flex: 1;
    color: var(--text-secondary);
    font-size: var(--text-small);
  }
  .saved {
    min-height: 40px;
    font-size: var(--text-small);
    color: var(--ok);
  }
  .saved code {
    color: var(--text);
    word-break: break-all;
  }
  .err {
    margin-top: var(--space-2);
  }
  .raw {
    margin: 0;
    padding: var(--space-3);
    background: var(--bg-group);
    border: 1px solid var(--separator);
    border-radius: var(--radius-group);
    font-family: var(--font-mono);
    font-size: 12.5px;
    white-space: pre-wrap;
    word-break: break-all;
  }
</style>
