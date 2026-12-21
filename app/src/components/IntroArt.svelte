<script lang="ts">
  // Pictures for the welcome slides, drawn in the app's own line style. Colours come from the
  // design tokens through classes, so both themes follow.
  import type { SlideArt } from "../lib/onboarding";
  import { credentialStore } from "../lib/osText";

  let { art }: { art: SlideArt } = $props();
</script>

<svg class="art" viewBox="0 0 480 220" role="img" aria-hidden="true" data-art={art}>
  <defs>
    <marker id="intro-arrow" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
      <path class="accent-fill" d="M1 1 9 5 1 9Z" />
    </marker>
    <marker id="intro-arrow-ok" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
      <path class="ok-fill" d="M1 1 9 5 1 9Z" />
    </marker>
  </defs>

  {#snippet robot(cx: number, cy: number, s: number)}
    <g class="robot" transform="translate({cx} {cy}) scale({s})">
      <rect x="-14" y="-10" width="28" height="21" rx="6" />
      <path d="M0 -10v-6" />
      <circle class="accent-fill" cx="0" cy="-17.5" r="2.2" />
      <circle class="eye" cx="-6" cy="0" r="2.2" />
      <circle class="eye" cx="6" cy="0" r="2.2" />
    </g>
  {/snippet}

  {#snippet laptop(cx: number, cy: number, name: string, mine: boolean)}
    <g class="laptop" class:mine>
      <rect class="screen" x={cx - 44} y={cy - 32} width="88" height="58" rx="7" />
      <path class="base" d="M{cx - 56} {cy + 30}h112l-7 9h-98Z" />
      {@render robot(cx, cy - 2, 1)}
      <text class="label" x={cx} y={cy + 62} text-anchor="middle">{name}</text>
    </g>
  {/snippet}

  {#snippet chip(x: number, y: number, text: string, tone: string)}
    <g class="chip {tone}">
      <rect x={x - 24} y={y - 13} width="48" height="26" rx="13" />
      <text x={x} y={y + 5} text-anchor="middle">{text}</text>
    </g>
  {/snippet}

  {#snippet person(cx: number, cy: number, on: boolean)}
    <g class="person" class:on>
      <circle cx={cx} cy={cy - 11} r="9" />
      <path d="M{cx - 16} {cy + 16}a16 14 0 0 1 32 0Z" />
    </g>
  {/snippet}

  {#if art === "room"}
    <rect class="room" x="14" y="10" width="452" height="200" rx="20" />
    <g class="wifi">
      <path d="M34 36a14 14 0 0 1 20 0M38 40.5a8 8 0 0 1 12 0" />
      <circle cx="44" cy="45" r="1.6" />
    </g>
    <text class="label strong" x="62" y="44">사무실 네트워크의 방</text>
    {@render laptop(80, 128, "나", true)}
    {@render laptop(256, 106, "동료", false)}
    {@render laptop(400, 128, "동료", false)}
    <path class="flow" d="M128 94C142 72 176 66 204 84" marker-end="url(#intro-arrow)" />
    <path class="flow ok" d="M206 132C186 152 160 156 132 148" marker-end="url(#intro-arrow-ok)" />
    <path class="link" d="M306 104C322 102 336 106 350 116" />
    {@render chip(162, 64, "요청", "accent")}
    {@render chip(170, 172, "결과", "ok")}
  {:else if art === "sandbox"}
    <rect class="room" x="14" y="12" width="214" height="196" rx="18" />
    <text class="label strong" x="121" y="40" text-anchor="middle">격리된 작업 공간</text>
    {@render robot(121, 82, 1.5)}
    <g class="folder">
      <path d="M78 128h26l6 7h34a4 4 0 0 1 4 4v38a4 4 0 0 1-4 4H78a4 4 0 0 1-4-4v-45a4 4 0 0 1 4-4Z" />
      <path class="key" d="M116 160a5 5 0 1 0-0.1 0M116 165v7M116 169h4" />
    </g>
    <text class="label" x="121" y="200" text-anchor="middle">프로젝트 폴더</text>
    <path class="flow" d="M121 102v20" marker-end="url(#intro-arrow)" />

    {#each [{ x: 250, y: 16, t: "메신저" }, { x: 362, y: 16, t: "브라우저" }, { x: 250, y: 116, t: credentialStore() }, { x: 362, y: 116, t: "개인 파일" }] as tile, i (i)}
      <g class="tile">
        <rect x={tile.x} y={tile.y} width="100" height="88" rx="12" />
        <g class="off" transform="translate({tile.x + 50} {tile.y + 36})">
          {#if i === 0}
            <path d="M-16 -12h32a5 5 0 0 1 5 5v14a5 5 0 0 1-5 5H-4l-8 7v-7h-4a5 5 0 0 1-5-5v-14a5 5 0 0 1 5-5Z" />
          {:else if i === 1}
            <rect x="-20" y="-14" width="40" height="30" rx="4" /><path d="M-20 -6h40M-15 -10h.01M-10 -10h.01" />
          {:else if i === 2}
            <circle cx="-8" cy="0" r="8" /><path d="M0 0h18M12 0v7M17 0v5" />
          {:else}
            <path d="M-12 -16h16l8 8v24h-24Z" /><path d="M4 -16v8h8M-6 2h12M-6 8h8" />
          {/if}
        </g>
        <g class="lock" transform="translate({tile.x + 84} {tile.y + 16})">
          <circle r="11" />
          <rect x="-5" y="-1.5" width="10" height="7.5" rx="1.5" />
          <path d="M-3 -1.5v-2.5a3 3 0 0 1 6 0v2.5" />
        </g>
        <text class="label" x={tile.x + 50} y={tile.y + 76} text-anchor="middle">{tile.t}</text>
      </g>
    {/each}
  {:else if art === "pr"}
    <g class="doc">
      <rect x="26" y="18" width="226" height="184" rx="12" />
      <path class="sep" d="M26 50h226" />
      <text class="label strong" x="44" y="40">변경 내용</text>
      {#each [{ y: 70, k: "add", w: 150 }, { y: 94, k: "add", w: 118 }, { y: 118, k: "del", w: 132 }, { y: 142, k: "add", w: 92 }, { y: 166, k: "del", w: 108 }] as l, i (i)}
        <text class="sign {l.k}" x="46" y={l.y + 5} text-anchor="middle">{l.k === "add" ? "+" : "−"}</text>
        <rect class="bar {l.k}" x="62" y={l.y - 5} width={l.w} height="10" rx="5" />
      {/each}
    </g>
    <path class="flow" d="M266 110h54" marker-end="url(#intro-arrow)" />
    <g class="pr">
      <rect x="334" y="46" width="124" height="128" rx="14" />
      <g class="branch">
        <circle cx="372" cy="80" r="7" />
        <circle cx="372" cy="128" r="7" />
        <circle cx="414" cy="128" r="7" />
        <path d="M372 87v34M414 121v-18a14 14 0 0 0-14-14h-12" />
        <path d="m394 82 -6 7 6 7" />
      </g>
      <text class="label strong" x="396" y="160" text-anchor="middle">PR</text>
    </g>
    <g class="check">
      <circle cx="452" cy="52" r="13" />
      <path d="m446 52 4.5 4.5 8-8" />
    </g>
  {:else}
    <g class="window">
      <rect x="92" y="14" width="296" height="146" rx="12" />
      <path class="sep" d="M92 40h296M236 40v120" />
      <circle class="dotc" cx="108" cy="27" r="3.5" />
      <circle class="dotc" cx="120" cy="27" r="3.5" />
      <circle class="dotc" cx="132" cy="27" r="3.5" />
      <g class="live">
        <rect x="312" y="17" width="68" height="20" rx="10" />
        <text x="346" y="32" text-anchor="middle">실시간</text>
      </g>
      <rect class="q now" x="104" y="52" width="120" height="26" rx="6" />
      <rect class="q" x="104" y="86" width="120" height="26" rx="6" />
      <rect class="q" x="104" y="120" width="120" height="26" rx="6" />
      <circle class="accent-fill" cx="117" cy="65" r="4" />
      <path class="qline on" d="M128 65h80" />
      <path class="qline" d="M116 99h88M116 133h70" />
      {#each [56, 76, 96, 116, 136] as y, i (y)}
        <path class="log" class:on={i === 4} d="M252 {y}h{[110, 86, 120, 72, 98][i]}" />
      {/each}
    </g>
    {@render person(150, 194, true)}
    {@render person(240, 194, true)}
    {@render person(330, 194, true)}
    {@render robot(434, 92, 1.4)}
    <text class="label" x="434" y="134" text-anchor="middle">AI</text>
  {/if}
</svg>

<style>
  .art {
    display: block;
    width: 100%;
    height: auto;
    overflow: visible;
    font-family: var(--font);
  }
  .room {
    fill: var(--accent-soft);
    stroke: var(--accent);
    stroke-width: 1.5;
    stroke-opacity: 0.45;
  }
  .label {
    font-size: 14px;
    fill: var(--text-secondary);
  }
  .label.strong {
    font-weight: 600;
    fill: var(--text);
  }
  .accent-fill {
    fill: var(--accent);
  }
  .ok-fill {
    fill: var(--ok);
  }
  .robot rect,
  .robot path {
    fill: var(--bg-group);
    stroke: var(--accent);
    stroke-width: 2;
    stroke-linejoin: round;
  }
  .robot .eye {
    fill: var(--accent);
  }
  .laptop .screen {
    fill: var(--bg-group);
    stroke: var(--text-secondary);
    stroke-width: 1.8;
  }
  .laptop .base {
    fill: var(--bg-control);
    stroke: var(--text-secondary);
    stroke-width: 1.8;
    stroke-linejoin: round;
  }
  .laptop.mine .screen {
    stroke: var(--accent);
    stroke-width: 2.2;
  }
  .laptop.mine .label {
    font-weight: 600;
    fill: var(--accent);
  }
  .wifi path {
    fill: none;
    stroke: var(--accent);
    stroke-width: 1.8;
    stroke-linecap: round;
  }
  .wifi circle {
    fill: var(--accent);
  }
  .flow {
    fill: none;
    stroke: var(--accent);
    stroke-width: 2.2;
    stroke-linecap: round;
  }
  .flow.ok {
    stroke: var(--ok);
  }
  .link {
    fill: none;
    stroke: var(--separator-strong);
    stroke-width: 2;
    stroke-linecap: round;
  }
  .chip rect {
    fill: var(--bg-group);
    stroke-width: 1.5;
  }
  .chip text {
    font-size: 14px;
    font-weight: 600;
  }
  .chip.accent rect {
    stroke: var(--accent);
  }
  .chip.accent text {
    fill: var(--accent);
  }
  .chip.ok rect {
    stroke: var(--ok);
  }
  .chip.ok text {
    fill: var(--ok);
  }
  .folder path {
    fill: var(--bg-group);
    stroke: var(--accent);
    stroke-width: 2;
    stroke-linejoin: round;
  }
  .folder .key {
    fill: none;
    stroke-linecap: round;
  }
  .tile rect {
    fill: var(--bg-field);
    stroke: var(--separator);
  }
  .tile .off path,
  .tile .off rect,
  .tile .off circle {
    fill: none;
    stroke: var(--text-tertiary);
    stroke-width: 1.8;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .lock circle {
    fill: var(--text-secondary);
  }
  .lock rect {
    fill: var(--bg-group);
  }
  .lock path {
    fill: none;
    stroke: var(--bg-group);
    stroke-width: 1.6;
  }
  .doc rect,
  .pr rect,
  .window > rect:first-child {
    fill: var(--bg-group);
    stroke: var(--separator-strong);
    stroke-width: 1.5;
  }
  .sep {
    fill: none;
    stroke: var(--separator-strong);
  }
  .doc .bar,
  .doc .bar.add {
    fill: var(--ok);
    fill-opacity: 0.35;
    stroke: none;
  }
  .doc .bar.del {
    fill: var(--danger);
    fill-opacity: 0.3;
  }
  .sign {
    font-size: 16px;
    font-weight: 700;
  }
  .sign.add {
    fill: var(--ok);
  }
  .sign.del {
    fill: var(--danger);
  }
  .pr rect {
    stroke: var(--accent);
    stroke-width: 2;
  }
  .branch circle,
  .branch path {
    fill: none;
    stroke: var(--accent);
    stroke-width: 2.2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .check circle {
    fill: var(--ok);
  }
  .check path {
    fill: none;
    stroke: #fff;
    stroke-width: 2.4;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .dotc {
    fill: var(--separator-strong);
  }
  .live rect {
    fill: var(--accent);
  }
  .live text {
    font-size: 14px;
    font-weight: 600;
    fill: var(--accent-text);
  }
  .q {
    fill: var(--bg-field);
    stroke: none;
  }
  .q.now {
    fill: var(--accent-soft);
    stroke: var(--accent);
    stroke-width: 1.2;
  }
  .qline,
  .log {
    fill: none;
    stroke: var(--text-tertiary);
    stroke-width: 4;
    stroke-linecap: round;
    stroke-opacity: 0.55;
  }
  .qline.on,
  .log.on {
    stroke: var(--accent);
    stroke-opacity: 0.8;
  }
  .person circle,
  .person path {
    fill: var(--bg-group);
    stroke: var(--text-secondary);
    stroke-width: 1.8;
  }
  .person.on circle,
  .person.on path {
    stroke: var(--accent);
  }
</style>
