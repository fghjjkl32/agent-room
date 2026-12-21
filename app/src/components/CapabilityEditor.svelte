<script lang="ts">
  import Button from "./Button.svelte";
  import { pickFolder } from "../lib/dialog";
  import { toAppError } from "../lib/ipc";
  import { folderExample } from "../lib/osText";
  import type { Autonomy, CapabilitySettings } from "../lib/types";

  // One "할 줄 아는 일": its name, kind, 작업 폴더, 자동화 수준 and limits. `errors` is keyed by
  // field name (`name`, `workdir`, `dailyLimit`, …) and comes from the settings screen.
  let {
    cap = $bindable(),
    id,
    errors = {},
    onremove,
  }: { cap: CapabilitySettings; id: string; errors?: Record<string, string>; onremove: () => void } = $props();

  let pickError: string | null = $state(null);

  const kinds = [
    { value: "code", label: "코드 작업", hint: "작업 폴더의 저장소에서 새 브랜치를 만들어 고치고 PR 을 올립니다." },
    { value: "lending", label: "사용량 빌려주기", hint: "요청마다 작업 폴더 안에 빈 폴더를 새로 만들어 그 안에서만 일하고, 끝나면 지웁니다." },
  ] as const;

  const levels: { value: Autonomy; label: string; enabled: boolean }[] = [
    { value: "A", label: "A  PR 까지", enabled: true },
    { value: "B", label: "B  머지까지", enabled: false },
    { value: "C", label: "C  배포까지", enabled: false },
  ];

  async function choose(): Promise<void> {
    pickError = null;
    try {
      const dir = await pickFolder();
      if (dir) cap.workdir = dir;
    } catch (e) {
      pickError = toAppError(e).message;
    }
  }

  const kindHint = $derived(kinds.find((k) => k.value === cap.kind)?.hint ?? "");
</script>

<div class="cap" role="group" aria-labelledby="{id}-title">
  <div class="cap-head">
    <h3 id="{id}-title">{cap.name.trim() || "새 할 줄 아는 일"}</h3>
    <Button variant="plain" icon="x" onclick={onremove}>지우기</Button>
  </div>

  <div class="grid">
    <label class="key" for="{id}-name">이름</label>
    <div class="val">
      <input id="{id}-name" type="text" bind:value={cap.name} placeholder="예: 웹 코드 수정" autocomplete="off" aria-invalid={!!errors.name} />
      {#if errors.name}<p class="err" role="alert">{errors.name}</p>{/if}
    </div>

    <span class="key" id="{id}-kind">종류</span>
    <div class="val">
      <div class="segmented" role="radiogroup" aria-labelledby="{id}-kind">
        {#each kinds as k (k.value)}
          <label class:on={cap.kind === k.value}>
            <input type="radio" name="{id}-kind" value={k.value} bind:group={cap.kind} />
            <span>{k.label}</span>
          </label>
        {/each}
      </div>
      <p class="hint">{kindHint}</p>
    </div>

    <label class="key" for="{id}-workdir">작업 폴더</label>
    <div class="val">
      <div class="inline">
        <input id="{id}-workdir" class="mono" type="text" bind:value={cap.workdir} placeholder={folderExample("devWeb")} autocomplete="off" aria-invalid={!!errors.workdir} />
        <Button onclick={() => void choose()}>폴더 선택</Button>
      </div>
      {#if errors.workdir}<p class="err" role="alert">{errors.workdir}</p>{/if}
      {#if pickError}<p class="err" role="alert">{pickError}</p>{/if}
    </div>

    <span class="key" id="{id}-autonomy">자동화 수준</span>
    <div class="val">
      <div class="segmented" role="radiogroup" aria-labelledby="{id}-autonomy">
        {#each levels as l (l.value)}
          <label class:on={cap.autonomy === l.value} class:off={!l.enabled}>
            <input type="radio" name="{id}-autonomy" value={l.value} bind:group={cap.autonomy} disabled={!l.enabled} />
            <span>{l.label}</span>
          </label>
        {/each}
      </div>
      <p class="hint">B·C 는 2차 버전에서 열립니다. 지금은 A 단계(PR 까지)만 실행합니다.</p>
    </div>

    <span class="key">한도</span>
    <div class="val limits">
      <label class="limit">
        <span>하루 작업 수</span>
        <input type="number" min="1" step="1" bind:value={cap.dailyLimit} aria-invalid={!!errors.dailyLimit} />
      </label>
      <label class="limit">
        <span>동시 작업 수</span>
        <input type="number" min="1" step="1" bind:value={cap.maxConcurrent} aria-invalid={!!errors.maxConcurrent} />
      </label>
      <label class="limit">
        <span>최대 시간(분)</span>
        <input type="number" min="1" step="1" bind:value={cap.maxMinutes} aria-invalid={!!errors.maxMinutes} />
      </label>
      {#each ["dailyLimit", "maxConcurrent", "maxMinutes"] as k (k)}
        {#if errors[k]}<p class="err wide" role="alert">{errors[k]}</p>{/if}
      {/each}
      <p class="hint wide">최대 시간을 넘긴 작업은 멈추고 실패로 끝납니다.{cap.kind === "code" ? " 하루 작업 수는 사용량 빌려주기에만 적용됩니다." : ""}</p>
    </div>
  </div>
</div>

<style>
  .cap {
    padding: var(--space-3);
  }
  .cap-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    margin: -4px -8px var(--space-2) 0;
  }
  h3 {
    margin: 0;
    font-size: var(--text-heading);
    font-weight: 600;
  }
  .grid {
    display: grid;
    grid-template-columns: 104px minmax(0, 1fr);
    column-gap: var(--space-3);
    row-gap: 14px;
    align-items: start;
  }
  .key {
    padding-top: 7px;
    color: var(--text-secondary);
    font-size: var(--text-body);
  }
  .val {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
  }
  .inline {
    display: flex;
    gap: var(--space-2);
  }
  input[type="text"],
  input[type="number"] {
    width: 100%;
    min-width: 0;
    padding: 6px 10px;
    border-radius: var(--radius);
    border: 1px solid var(--separator-strong);
    background: var(--bg-control);
    font-size: var(--text-body);
    line-height: 1.4;
  }
  input.mono {
    font-family: var(--font-mono);
    font-size: var(--text-small);
  }
  input:focus {
    outline: none;
    border-color: var(--accent);
    box-shadow: 0 0 0 3px var(--focus);
  }
  input[aria-invalid="true"] {
    border-color: var(--danger);
  }
  .hint,
  .err {
    margin: 0;
    font-size: var(--text-small);
    line-height: 1.45;
  }
  .hint {
    color: var(--text-secondary);
  }
  .err {
    color: var(--danger);
  }
  .segmented {
    display: inline-flex;
    align-self: flex-start;
    padding: 2px;
    border-radius: 8px;
    background: var(--bg-field);
    border: 1px solid var(--separator);
  }
  .segmented label {
    position: relative;
    padding: 4px 14px;
    border-radius: 6px;
    white-space: pre;
    color: var(--text-secondary);
  }
  .segmented label.on {
    background: var(--bg-control);
    color: var(--text);
    font-weight: 600;
    box-shadow: 0 0 0 1px var(--separator-strong);
  }
  .segmented label.off {
    color: var(--text-tertiary);
  }
  .segmented input {
    position: absolute;
    opacity: 0;
    inset: 0;
    margin: 0;
  }
  .segmented label:has(input:focus-visible) {
    outline: 3px solid var(--focus);
  }
  .limits {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 132px));
    gap: 6px var(--space-3);
  }
  .limit {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: var(--text-small);
    color: var(--text-secondary);
  }
  .limit input {
    color: var(--text);
    font-variant-numeric: tabular-nums;
  }
  .wide {
    grid-column: 1 / -1;
  }
</style>
