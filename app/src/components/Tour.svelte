<script lang="ts">
  // The coach-mark tour: dims the window, spotlights one part of a screen and puts a card next to
  // it. Screens mark their parts with `data-tour="…"`; the overlay finds them every frame, so the
  // spotlight follows loading, scrolling and window resizes. Input outside the card is blocked.
  import { onMount, tick } from "svelte";
  import Button from "./Button.svelte";
  import ConnectCard from "./ConnectCard.svelte";
  import { ipc } from "../lib/ipc";
  import { navigate, type Route } from "../lib/router";
  import { cardOrigin, isFirst, isLast, label, next, paddedWithin, prev, progress, stepsFor, type Progress, type Rect, type StepScreen } from "../lib/onboarding";
  import { trapTab } from "../lib/focusTrap";

  let { step = 0, onclose }: { step?: number; onclose: () => void } = $props();

  /** How long a step waits for its target to appear before it centres the card instead. */
  const WAIT_MS = 1200;
  const SPOT_PAD = 6;
  const HOLE_R = 10;
  /** Room left above a target scrolled into view. */
  const SCROLL_TOP = 24;

  // svelte-ignore state_referenced_locally
  const STEPS = stepsFor();
  let p: Progress = $state(progress(STEPS.length, step)!);
  const current = $derived(STEPS[p.index]);

  let win = $state({ w: window.innerWidth, h: window.innerHeight });
  let hole: Rect | null = $state(null);
  /** The target was not found in time (or the step has none). */
  let missing = $state(false);
  /** Found the target or gave up: the card may show. */
  let settled = $state(false);
  let cardW = $state(380);
  let cardH = $state(220);
  let card: HTMLDivElement | undefined = $state();

  const origin = $derived(cardOrigin(hole, { w: cardW, h: cardH }, win));
  /** The 연결하기 step's live status: 다음 waits for it, 나중에 연결 skips it. */
  let connected = $state(false);
  const isConnect = $derived(current.kind === "connect");
  const body = $derived(missing && current.bodyNoTarget ? current.bodyNoTarget : current.body);

  let firstRoomId: string | null | undefined = undefined;

  async function screenRoute(s: StepScreen): Promise<Route> {
    if (s !== "firstRoom") return { name: s };
    if (firstRoomId === undefined) {
      try {
        firstRoomId = (await ipc.listRooms())[0]?.roomId ?? null;
      } catch {
        firstRoomId = null;
      }
    }
    return firstRoomId ? { name: "room", roomId: firstRoomId } : { name: "rooms" };
  }

  // Bumped on every step change so a slow `listRooms` from an older step does nothing.
  let generation = 0;
  let stepStarted = 0;
  /** Scrolls done for this step: once to bring the target in, again if loading pushed it away. */
  let scrolls = 0;
  /** The step's screen is not on yet (waiting for the room list): the old screen is not measured. */
  let navigating = false;

  async function show(index: number): Promise<void> {
    const gen = ++generation;
    p = { ...p, index };
    hole = null;
    missing = false;
    settled = false;
    scrolls = 0;
    navigating = true;
    stepStarted = performance.now();
    const s = STEPS[index];
    const r = await screenRoute(s.screen);
    if (gen !== generation) return;
    navigate(r);
    navigating = false;
    stepStarted = performance.now();
    if (s.target === null) {
      missing = true;
      settled = true;
    }
  }

  // The card is hidden until it has a place; focus it once it shows (a hidden element takes no focus).
  $effect(() => {
    if (settled && card) void tick().then(() => card?.focus());
  });

  const MAX_SCROLLS = 4;

  function setHole(next: Rect | null): void {
    const same = next === hole || (next && hole && next.x === hole.x && next.y === hole.y && next.w === hole.w && next.h === hole.h);
    if (!same) hole = next;
  }

  /**
   * Scroll the screen so the target sits near its top, leaving room for the card below. Only the
   * main column scrolls: `scrollIntoView` would also scroll the window itself at the end of a page.
   */
  function bringIn(el: HTMLElement): void {
    const box = el.closest("main");
    if (!box) return;
    box.scrollTop += el.getBoundingClientRect().top - box.getBoundingClientRect().top - SCROLL_TOP;
  }

  /** One frame: where the target is now. */
  function locate(): void {
    if (window.innerWidth !== win.w || window.innerHeight !== win.h) win = { w: window.innerWidth, h: window.innerHeight };
    if (card && card.offsetWidth > 0 && (card.offsetWidth !== cardW || card.offsetHeight !== cardH)) {
      cardW = card.offsetWidth;
      cardH = card.offsetHeight;
    }
    const s = current;
    if (s.target === null || navigating) return;
    const el = document.querySelector<HTMLElement>(`[data-tour="${s.target}"]`);
    const r = el?.getBoundingClientRect();
    if (el && r && r.width > 0 && r.height > 0) {
      // Scroll it into view first, and again if the screen finished loading and pushed it out.
      const out = r.bottom > win.h || r.top < 0;
      if (scrolls === 0 || (out && scrolls < MAX_SCROLLS)) {
        scrolls++;
        bringIn(el);
        return; // measure after the scroll
      }
      const h = paddedWithin({ x: r.left, y: r.top, w: r.width, h: r.height }, SPOT_PAD, win);
      setHole(h.w > 0 && h.h > 0 ? h : null);
      missing = false;
      settled = true;
    } else {
      setHole(null);
      if (performance.now() - stepStarted > WAIT_MS) {
        missing = true;
        settled = true;
      }
    }
  }

  /** Next step; the 연결하기 step only moves on once connected, unless skipped (`later`). */
  function forward(later = false): void {
    if (isConnect && !connected && !later) return;
    const n = next(p);
    if (n) void show(n.index);
    else onclose();
  }

  function back(): void {
    if (!isFirst(p)) void show(prev(p).index);
  }

  function onkey(e: KeyboardEvent): void {
    if (e.key === "Tab") {
      if (card) trapTab(e, card);
      return;
    }
    // App and system shortcuts (⌘Q, ⌘W, …) keep working.
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    // Only the card's own buttons; anything focused behind the overlay gets no keys.
    const isButton = e.target instanceof HTMLButtonElement && !!card?.contains(e.target);
    if (e.key === "Escape") onclose();
    else if (e.key === "ArrowRight") forward();
    else if (e.key === "ArrowLeft") back();
    else if (e.key === "Enter" && !isButton) forward();
    // A focused card button handles Enter and Space itself.
    else if (isButton && (e.key === "Enter" || e.key === " ")) return;
    // Any other key goes nowhere while the tour is on: the screen underneath waits.
    e.preventDefault();
    e.stopPropagation();
  }

  onMount(() => {
    // Give focus back to what started the tour (e.g. 튜토리얼 다시 보기) when it ends.
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    void show(p.index);
    let frame = requestAnimationFrame(function loop() {
      locate();
      frame = requestAnimationFrame(loop);
    });
    window.addEventListener("keydown", onkey, true);
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener("keydown", onkey, true);
      if (opener?.isConnected) opener.focus();
    };
  });

  /** Keep clicks from reaching the screen, and focus in the card. */
  function block(e: Event): void {
    e.preventDefault();
    e.stopPropagation();
    card?.focus();
  }
</script>

<div class="tour" data-onboarding="tour" data-step={p.index + 1} role="presentation" onpointerdown={block} onclick={block} onwheel={(e) => e.preventDefault()}>
  <svg class="dim" width={win.w} height={win.h} aria-hidden="true">
    <defs>
      <mask id="tour-hole">
        <rect width={win.w} height={win.h} fill="white" />
        {#if hole}<rect x={hole.x} y={hole.y} width={hole.w} height={hole.h} rx={HOLE_R} fill="black" />{/if}
      </mask>
    </defs>
    <rect class="shade" width={win.w} height={win.h} mask="url(#tour-hole)" />
  </svg>
  {#if hole}
    <div class="ring" style:left="{hole.x}px" style:top="{hole.y}px" style:width="{hole.w}px" style:height="{hole.h}px"></div>
  {/if}

  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <div
    class="card"
    class:hidden={!settled}
    class:wide={isConnect}
    role="dialog"
    aria-modal="true"
    aria-labelledby="tour-title"
    aria-describedby="tour-body"
    tabindex="-1"
    style:left="{origin.x}px"
    style:top="{origin.y}px"
    bind:this={card}
    onpointerdown={(e) => e.stopPropagation()}
    onclick={(e) => e.stopPropagation()}
  >
    <div class="progress">
      <span class="dots" aria-hidden="true">
        {#each STEPS as _, i (i)}<span class="d" class:on={i === p.index}></span>{/each}
      </span>
      <span class="count">{label(p)}</span>
    </div>
    <h2 id="tour-title">{current.title}</h2>
    <p id="tour-body">{body}</p>
    {#if isConnect}<ConnectCard compact onstatus={(c) => (connected = c)} />{/if}
    <div class="buttons">
      {#if !isLast(p)}<Button variant="plain" onclick={onclose}>건너뛰기</Button>{/if}
      <span class="grow"></span>
      {#if !isFirst(p)}<Button onclick={back}>이전</Button>{/if}
      {#if isConnect && !connected}<Button onclick={() => forward(true)}>나중에 연결</Button>{/if}
      <Button variant="primary" disabled={isConnect && !connected} onclick={() => forward()}>{isLast(p) ? "마치기" : "다음"}</Button>
    </div>
  </div>
</div>

<style>
  .tour {
    position: fixed;
    inset: 0;
    z-index: 1000;
  }
  .dim {
    position: absolute;
    inset: 0;
    display: block;
  }
  .shade {
    fill: rgba(18, 18, 28, 0.5);
  }
  .ring {
    position: absolute;
    border: 2px solid var(--accent);
    border-radius: 10px;
    pointer-events: none;
    transition:
      left 0.15s ease,
      top 0.15s ease,
      width 0.15s ease,
      height 0.15s ease;
  }
  @media (prefers-color-scheme: dark) {
    .shade {
      fill: rgba(0, 0, 0, 0.62);
    }
  }
  .card {
    position: absolute;
    width: 380px;
    max-width: calc(100vw - 24px);
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 18px 18px 14px;
    border-radius: 12px;
    background: var(--bg);
    border: 1px solid var(--separator-strong);
    box-shadow: 0 16px 48px rgba(0, 0, 0, 0.3);
    color: var(--text);
  }
  .card.wide {
    width: 600px;
    max-height: calc(100vh - 24px);
    overflow: auto;
  }
  .card:focus {
    outline: none;
  }
  .card.hidden {
    visibility: hidden;
  }
  .progress {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .dots {
    display: flex;
    gap: 5px;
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
    margin: 2px 0 0;
    font-size: 17px;
    font-weight: 600;
    line-height: 1.4;
  }
  p {
    margin: 0;
    font-size: 14px;
    line-height: 1.6;
    color: var(--text-secondary);
  }
  .buttons {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    padding-top: 6px;
  }
  .grow {
    flex: 1;
  }
</style>
