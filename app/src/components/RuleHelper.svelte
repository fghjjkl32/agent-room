<script lang="ts">
  // Picks work-scope rules instead of typing them: this PC's development folders and remote
  // owners as one-click chips, a folder picker, a checklist of local repositories, and rules
  // suggested from a sentence ("웹 프로젝트만, 게임은 빼고"). Suggestions are matched locally
  // against the scanned repository names (lib/scopeHelp.ts); nothing goes to an AI, and nothing
  // is added until the person presses 추가. The preview counts what the current list allows.
  import { onMount } from "svelte";
  import Button from "./Button.svelte";
  import { pickFolder } from "../lib/dialog";
  import { ipc, toAppError } from "../lib/ipc";
  import { allowedRepos, quickPicks, repoRule, suggestRules, type Suggestion } from "../lib/scopeHelp";
  import type { RepoScan } from "../lib/types";

  let { rules, onadd, onremove }: { rules: string[]; onadd: (rule: string) => void; onremove: (rule: string) => void } = $props();

  let scan = $state<RepoScan | null>(null);
  let error: string | null = $state(null);
  let showRepos = $state(false);
  let sentence = $state("");
  let suggestion = $state<Suggestion | null>(null);

  const live = $derived(rules.map((r) => r.trim()).filter((r) => r.length > 0));
  const has = (rule: string): boolean => live.includes(rule);
  const allowed = $derived(scan ? allowedRepos(live, scan) : []);
  const picks = $derived(scan ? quickPicks(scan) : []);

  onMount(async () => {
    try {
      scan = await ipc.scanRepos();
    } catch (e) {
      error = toAppError(e).message;
    }
  });

  async function chooseFolder(): Promise<void> {
    const dir = await pickFolder();
    if (!dir) return;
    const home = scan?.home;
    const rule = home && (dir === home || dir.startsWith(`${home}/`)) ? `~${dir.slice(home.length)}` || "~" : dir;
    if (!has(rule)) onadd(rule);
  }

  function toggleRepo(rule: string, on: boolean): void {
    if (on && !has(rule)) onadd(rule);
    if (!on && has(rule)) onremove(rule);
  }

  function suggest(e: SubmitEvent): void {
    e.preventDefault();
    if (scan && sentence.trim()) suggestion = suggestRules(sentence, scan);
  }
</script>

<div class="helper">
  <div class="head">
    <span class="title">쉽게 고르기</span>
    {#if scan}
      <span class="count" role="status">
        {#if live.length === 0}
          비워 두면 이 PC의 저장소 {scan.repos.length}개가 모두 허용됩니다
        {:else}
          이 규칙으로 허용되는 이 PC의 저장소: {allowed.length}개 / {scan.repos.length}개
        {/if}
      </span>
    {/if}
  </div>

  <div class="chips" aria-label="빠른 선택">
    <button type="button" class="chip" onclick={() => void chooseFolder()}>폴더 하나 고르기…</button>
    {#each picks as p (p.rule)}
      <button type="button" class="chip" disabled={has(p.rule)} onclick={() => onadd(p.rule)} title={p.rule}>
        {p.label} <span class="n">{p.count}개</span>
      </button>
    {/each}
  </div>

  {#if error}<p class="err" role="alert">{error}</p>{/if}

  {#if scan && scan.repos.length > 0}
    <button type="button" class="link" aria-expanded={showRepos} onclick={() => (showRepos = !showRepos)}>{showRepos ? "저장소 목록 닫기" : `이 PC의 저장소에서 고르기 (${scan.repos.length}개)`}</button>
    {#if showRepos}
      <ul class="repos" aria-label="이 PC의 저장소">
        {#each scan.repos as r (r.path)}
          {@const rule = repoRule(r)}
          <li>
            <label>
              <input type="checkbox" checked={has(rule)} onchange={(e) => toggleRepo(rule, e.currentTarget.checked)} />
              <span class="path">{r.path}</span>
              <span class="remote">{r.remote ?? "원격 저장소 없음 (폴더 규칙)"}</span>
              {#if live.length > 0 && !has(rule) && allowed.includes(r)}<span class="already">다른 규칙으로 허용됨</span>{/if}
            </label>
          </li>
        {/each}
      </ul>
      {#if scan.truncated}<p class="hint">저장소가 많아 일부만 보여 줍니다.</p>{/if}
    {/if}
  {/if}

  <form class="ask" onsubmit={suggest}>
    <label for="rule-sentence">말로 적기</label>
    <div class="ask-row">
      <input id="rule-sentence" type="text" bind:value={sentence} placeholder="예: 팀 웹 프로젝트만, 게임은 빼고" autocomplete="off" />
      <Button type="submit" disabled={!scan || !sentence.trim()}>규칙 제안 받기</Button>
    </div>
    <p class="hint">이 PC에 있는 저장소의 이름에서 맞는 것을 찾아 규칙을 제안합니다. 적은 글은 PC 밖으로 나가지 않습니다. 추가를 눌러야 규칙에 반영됩니다.</p>
  </form>
  {#if suggestion}
    <div class="suggest" role="status">
      <p>{suggestion.note}</p>
      {#if suggestion.rules.length > 0}
        <div class="chips">
          {#each suggestion.rules as r (r)}
            <button type="button" class="chip add" disabled={has(r)} onclick={() => onadd(r)}>{has(r) ? `${r} (추가됨)` : `${r} 추가`}</button>
          {/each}
        </div>
        {#if suggestion.rules.some((r) => !has(r))}
          <div><Button variant="primary" onclick={() => suggestion?.rules.filter((r) => !has(r)).forEach((r) => onadd(r))}>제안 모두 추가</Button></div>
        {/if}
      {/if}
    </div>
  {/if}
</div>

<style>
  .helper {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: var(--space-3);
    border-top: 1px solid var(--separator);
    font-size: 14px;
  }
  .head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--space-3);
    flex-wrap: wrap;
  }
  .title {
    font-weight: 600;
  }
  .count {
    color: var(--text-secondary);
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .chip {
    padding: 5px 12px;
    border-radius: 999px;
    border: 1px solid var(--separator-strong);
    background: var(--bg-control);
    color: var(--text);
    font: inherit;
    font-size: 14px;
    cursor: pointer;
  }
  .chip:hover:not(:disabled) {
    border-color: var(--accent);
  }
  .chip:disabled {
    color: var(--text-tertiary);
    cursor: default;
  }
  .chip:focus-visible,
  .link:focus-visible {
    outline: 2px solid var(--focus);
  }
  .n {
    color: var(--text-secondary);
  }
  .link {
    align-self: flex-start;
    padding: 0;
    border: none;
    background: none;
    color: var(--accent);
    font: inherit;
    font-size: 14px;
    cursor: pointer;
  }
  .repos {
    list-style: none;
    margin: 0;
    padding: 0;
    max-height: 240px;
    overflow: auto;
    border: 1px solid var(--separator);
    border-radius: var(--radius);
  }
  .repos li + li {
    border-top: 1px solid var(--separator);
  }
  .repos label {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 10px;
    cursor: pointer;
    flex-wrap: wrap;
  }
  .path {
    font-family: var(--font-mono);
    font-size: 14px;
  }
  .remote,
  .already {
    color: var(--text-secondary);
  }
  .already {
    margin-left: auto;
  }
  .ask {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .ask label {
    font-weight: 600;
  }
  .ask-row {
    display: flex;
    gap: var(--space-2);
  }
  .ask input {
    flex: 1;
    min-width: 0;
    padding: 6px 10px;
    border-radius: var(--radius);
    border: 1px solid var(--separator-strong);
    background: var(--bg-control);
    font: inherit;
    font-size: 14px;
  }
  .ask input:focus {
    outline: none;
    border-color: var(--accent);
    box-shadow: 0 0 0 3px var(--focus);
  }
  .hint {
    margin: 0;
    color: var(--text-secondary);
  }
  .suggest {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 10px 12px;
    border-radius: var(--radius);
    background: var(--bg-field);
  }
  .suggest p {
    margin: 0;
  }
  .err {
    margin: 0;
    color: var(--danger);
  }
</style>
