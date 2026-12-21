<script lang="ts">
  // The welcome slides shown on first launch: what Agent Room is, picture first.
  import { onMount, tick } from "svelte";
  import Button from "./Button.svelte";
  import IntroArt from "./IntroArt.svelte";
  import { isFirst, isLast, label, next, prev, progress, slidesFor, type Progress } from "../lib/onboarding";
  import { trapTab } from "../lib/focusTrap";

  let { slide = 0, onstarttour, onclose }: { slide?: number; onstarttour: () => void; onclose: () => void } = $props();

  // svelte-ignore state_referenced_locally
  const SLIDES = slidesFor();
  let p: Progress = $state(progress(SLIDES.length, slide)!);
  const current = $derived(SLIDES[p.index]);
  let dialog: HTMLDivElement | undefined = $state();

  /** The buttons change between slides; keep focus in the dialog when the focused one goes away. */
  async function keepFocus(): Promise<void> {
    await tick();
    if (dialog && !dialog.contains(document.activeElement)) dialog.focus();
  }

  function forward(): void {
    const n = next(p);
    if (n) p = n;
    void keepFocus();
  }

  function back(): void {
    p = prev(p);
    void keepFocus();
  }

  function onkey(e: KeyboardEvent): void {
    if (e.key === "Tab") {
      if (dialog) trapTab(e, dialog);
      return;
    }
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    const isButton = e.target instanceof HTMLButtonElement && !!dialog?.contains(e.target);
    if (e.key === "Escape") onclose();
    else if (e.key === "ArrowRight" || (e.key === "Enter" && !isButton)) isLast(p) ? onstarttour() : forward();
    else if (e.key === "ArrowLeft") back();
    else return;
    e.preventDefault();
    e.stopPropagation();
  }

  onMount(() => {
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    dialog?.focus();
    window.addEventListener("keydown", onkey, true);
    return () => {
      window.removeEventListener("keydown", onkey, true);
      if (opener?.isConnected) opener.focus();
    };
  });
</script>

<div class="backdrop" data-onboarding="intro">
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="intro-title" aria-describedby="intro-body" tabindex="-1" bind:this={dialog}>
    <div class="picture"><IntroArt art={current.art} /></div>
    <div class="text">
      <div class="progress">
        <span class="dots" aria-hidden="true">
          {#each SLIDES as _, i (i)}<span class="d" class:on={i === p.index}></span>{/each}
        </span>
        <span class="count">{label(p)}</span>
      </div>
      <h2 id="intro-title">{current.title}</h2>
      <p id="intro-body">{current.body}</p>
      {#if isLast(p)}<p class="later">튜토리얼은 내 에이전트 설정의 도움말에서 언제든 다시 볼 수 있습니다.</p>{/if}
    </div>
    <div class="buttons">
      {#if !isLast(p)}<Button variant="plain" onclick={onclose}>건너뛰기</Button>{/if}
      <span class="grow"></span>
      {#if !isFirst(p)}<Button onclick={back}>이전</Button>{/if}
      {#if isLast(p)}
        <Button onclick={onclose}>나중에</Button>
        <Button variant="primary" onclick={onstarttour}>튜토리얼 시작</Button>
      {:else}
        <Button variant="primary" onclick={forward}>다음</Button>
      {/if}
    </div>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 1000;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: var(--space-4);
    background: rgba(18, 18, 28, 0.5);
  }
  @media (prefers-color-scheme: dark) {
    .backdrop {
      background: rgba(0, 0, 0, 0.62);
    }
  }
  .dialog {
    display: flex;
    flex-direction: column;
    width: 560px;
    max-width: 100%;
    max-height: 100%;
    overflow: auto;
    border-radius: 14px;
    background: var(--bg);
    border: 1px solid var(--separator-strong);
    box-shadow: 0 20px 60px rgba(0, 0, 0, 0.28);
  }
  .dialog:focus {
    outline: none;
  }
  .picture {
    padding: var(--space-4) var(--space-5) var(--space-3);
    background: var(--bg-group);
    border-bottom: 1px solid var(--separator);
  }
  .text {
    /* Room for the last slide's extra line, so the dialog keeps its size between slides. */
    min-height: 150px;
    padding: var(--space-3) var(--space-5) 0;
  }
  .progress {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .dots {
    display: flex;
    gap: 6px;
  }
  .d {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--separator-strong);
  }
  .d.on {
    background: var(--accent);
  }
  .count {
    font-size: 14px;
    color: var(--text-secondary);
  }
  h2 {
    margin: var(--space-2) 0 6px;
    font-size: 20px;
    font-weight: 650;
    line-height: 1.35;
  }
  p {
    margin: 0;
    font-size: 15px;
    line-height: 1.6;
    color: var(--text-secondary);
  }
  .later {
    margin-top: var(--space-2);
    font-size: 14px;
    color: var(--text-tertiary);
  }
  .buttons {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    padding: var(--space-4) var(--space-5) var(--space-4);
  }
  .grow {
    flex: 1;
  }
</style>
