#!/usr/bin/env node
// Screenshots of every desktop-app screen in the mock build, light and dark.
//
// Run from app/: `npm run shots` (builds the mock app into dist-mock, then runs this).
// Starts `vite preview` on port 4318 and a headless Chrome, captures each state at 1100x720
// (device scale 2) into $APP_SHOTS_DIR, then stops both processes it started (by PID).
// `SHOTS_OS=windows` shoots the Windows variant (`?os=windows`), files named `…-windows-light.png`.

import { spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const APP = resolve(dirname(fileURLToPath(import.meta.url)), "..", "app");
const OUT = process.env.APP_SHOTS_DIR ?? join(tmpdir(), "agent-room-app-shots");
const CHROME = process.env.CHROME ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const PORT = 4318;
const DEBUG_PORT = 9334;
const WIDTH = 1100;
const HEIGHT = 720;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// In-page helpers, sent as source text with each action.
const HELPERS = `
  const setValue = (sel, v) => {
    const el = document.querySelector(sel);
    if (!el) throw new Error("no element " + sel);
    el.value = v;
    el.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const submit = () => document.querySelector('button[type="submit"]').click();
  const clickText = (text) => {
    // While the tour is on, the screen behind it is inert: click inside the tour card.
    const scope = document.querySelector('[data-onboarding="tour"]') ?? document;
    const b = [...scope.querySelectorAll("button, a")].find((e) => e.textContent.trim().startsWith(text));
    if (!b) throw new Error("no button " + text);
    b.click();
  };
`;

/** name, hash route, optional ?scenario= or raw query, optional in-page action, optional themes, optional wait (ms). */
const SHOTS = [
  { name: "rooms", route: "rooms" },
  { name: "rooms-empty", route: "rooms", scenario: "empty" },
  { name: "create", route: "createRoom" },
  { name: "create-error", route: "createRoom", action: "submit();" },
  { name: "create-done", route: "createRoom", action: `setValue("#room-name", "모바일팀"); submit();` },
  { name: "join", route: "joinRoom" },
  { name: "join-waiting", route: "joinRoom", action: `setValue("#invite", "ar1_example"); setValue("#member-name", "김개발"); submit();` },
  { name: "join-connect-failed", route: "joinRoom", action: `setValue("#invite", "offline"); setValue("#member-name", "김개발"); submit();` },
  { name: "room-host", route: "room/r-web" },
  { name: "room-member", route: "room/r-design" },
  { name: "thread-done", route: "thread/r-web/t-done" },
  { name: "thread-done-result", route: "thread/r-web/t-done", action: `clickText("결과");` },
  { name: "thread-paused", route: "thread/r-web/t-paused" },
  { name: "thread-claimed", route: "thread/r-web/t-claimed" },
  { name: "agents", route: "agents" },
  { name: "activity", route: "activity" },
  { name: "activity-unreachable", route: "activity", scenario: "unreachable" },
  // 공동 작업 공간: 7 phases x 2 viewers (spec §9.4). Light only, plus dark for two of them.
  ...["idle", "queued", "running", "waiting_answer", "finishing", "finished", "closed"].flatMap((phase) =>
    ["owner", "participant"].map((viewer) => ({
      name: `workspace-${phase}-${viewer}`,
      route: "workspace/r-web/w-payment",
      query: `?ws=${phase}&viewer=${viewer}`,
      themes: (phase === "running" && viewer === "owner") || (phase === "waiting_answer" && viewer === "participant") ? ["light", "dark"] : ["light"],
    })),
  ),
  ...["owner", "participant"].map((viewer) => ({ name: `workspace-paused-${viewer}`, route: "workspace/r-web/w-payment", query: `?ws=running&viewer=${viewer}&paused=1`, themes: ["light"] })),
  { name: "workspace-running-owner-changes", route: "workspace/r-web/w-payment", query: "?ws=running&viewer=owner", action: `clickText("변경 내용");`, themes: ["light", "dark"] },
  // First-run onboarding: the welcome slides and each tour step (they switch screens themselves).
  ...[1, 2, 3, 4].map((n) => ({ name: `onboarding-intro-${n}`, route: "rooms", query: `?onboarding=intro&slide=${n}` })),
  ...[1, 2, 3, 4, 5, 6, 7, 8, 9].map((n) => ({ name: `onboarding-tour-${n}`, route: "rooms", query: `?onboarding=tour&step=${n}`, wait: 1600 })),
  // The tour overlay takes every click outside its card, the spotlight included.
  {
    name: "onboarding-tour-blocks-clicks",
    route: "rooms",
    query: "?onboarding=tour&step=1",
    wait: 1600,
    themes: ["light"],
    action: `for (const [x, y] of [[100, 32], [100, 100], [700, 400]]) { const el = document.elementFromPoint(x, y); if (!el || !el.closest('[data-onboarding="tour"]')) throw new Error("tour overlay does not cover " + x + "," + y + ": " + (el && el.outerHTML.slice(0, 80))); }`,
  },
  // AI 연결하기: the tour's first card and the settings section, before and after connecting.
  { name: "setup-tour-connect", route: "rooms", query: "?onboarding=tour&step=1", wait: 1600 },
  { name: "setup-tour-connect-prompt", route: "rooms", query: "?onboarding=tour&step=1", wait: 1600, themes: ["light"], action: `clickText("복사되는 내용 보기");` },
  { name: "setup-tour-connect-terminal", route: "rooms", query: "?onboarding=tour&step=1", wait: 1600, themes: ["light"], action: `clickText("AI 없이 터미널에서");` },
  { name: "setup-tour-connected", route: "rooms", query: "?onboarding=tour&step=1", wait: 1600, action: `window.__agentRoomMock.simulateConnect();` },
  { name: "setup-agents-connect", route: "agents", action: `document.querySelector('[data-tour="connect"]').scrollIntoView();` },
  { name: "setup-agents-connected", route: "agents", scenario: "connected", action: `document.querySelector('[data-tour="connect"]').scrollIntoView();` },
  // Rule helper (허용 저장소·폴더): quick picks, the repository checklist, and suggestions from a sentence.
  { name: "setup-rules-agents", route: "agents", action: `document.querySelector('[data-tour="allow"]').scrollIntoView();` },
  {
    name: "setup-rules-suggest",
    route: "agents",
    themes: ["light"],
    action: `const i = document.querySelector("#rule-sentence"); i.value = "팀 웹 프로젝트랑 서버만"; i.dispatchEvent(new Event("input", { bubbles: true })); setTimeout(() => clickText("규칙 제안 받기"), 50); setTimeout(() => document.querySelector("#rule-sentence").scrollIntoView({ block: "center" }), 200);`,
  },
  { name: "setup-rules-repos", route: "agents", themes: ["light"], action: `clickText("이 PC의 저장소에서 고르기"); setTimeout(() => document.querySelector('[aria-label="이 PC의 저장소"]').scrollIntoView({ block: "center" }), 100);` },
  { name: "setup-rules-create-room", route: "createRoom", themes: ["light"] },
  { name: "onboarding-tour-8-no-room", route: "rooms", query: "?onboarding=tour&step=8&scenario=empty", wait: 2000 },
];

/** `APP_SHOTS_ONLY=workspace-` keeps the shots whose name starts with it. */
const ONLY = process.env.APP_SHOTS_ONLY ?? "";
/** `SHOTS_OS=windows`: the mock answers as that OS; the name gets `-windows`. */
const OS = process.env.SHOTS_OS ?? "";

async function waitFor(url, tries = 100) {
  for (let i = 0; i < tries; i++) {
    try {
      const res = await fetch(url);
      if (res.ok) return res;
    } catch {
      // not up yet
    }
    await sleep(100);
  }
  throw new Error(`${url} did not answer`);
}

class Cdp {
  constructor(ws) {
    this.ws = ws;
    this.id = 0;
    this.pending = new Map();
    this.events = new Map();
    /** Uncaught page errors since the last check. */
    this.exceptions = [];
    ws.addEventListener("message", (ev) => {
      const msg = JSON.parse(ev.data);
      if (msg.id && this.pending.has(msg.id)) {
        const { ok, fail } = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        if (msg.error) fail(new Error(msg.error.message));
        else ok(msg.result);
      } else if (msg.method === "Runtime.exceptionThrown") {
        const d = msg.params.exceptionDetails;
        this.exceptions.push(d.exception?.description ?? d.text);
      } else if (msg.method && this.events.has(msg.method)) {
        this.events.get(msg.method)();
        this.events.delete(msg.method);
      }
    });
  }
  static async open(url) {
    const ws = new WebSocket(url);
    await new Promise((ok, fail) => {
      ws.addEventListener("open", ok, { once: true });
      ws.addEventListener("error", fail, { once: true });
    });
    return new Cdp(ws);
  }
  send(method, params = {}) {
    const id = ++this.id;
    this.ws.send(JSON.stringify({ id, method, params }));
    return new Promise((ok, fail) => this.pending.set(id, { ok, fail }));
  }
  once(method) {
    return new Promise((ok) => this.events.set(method, ok));
  }
}

async function main() {
  mkdirSync(OUT, { recursive: true });
  const procs = [];
  const profile = mkdtempSync(join(tmpdir(), "app-shots-chrome-"));
  try {
    const preview = spawn(join(APP, "node_modules", ".bin", "vite"), ["preview", "--outDir", "dist-mock", "--port", String(PORT), "--strictPort"], { cwd: APP, stdio: "ignore" });
    procs.push(preview);
    await waitFor(`http://localhost:${PORT}/`);

    const chrome = spawn(
      CHROME,
      ["--headless=new", "--mute-audio", "--no-first-run", "--no-default-browser-check", `--user-data-dir=${profile}`, `--remote-debugging-port=${DEBUG_PORT}`, `--window-size=${WIDTH},${HEIGHT}`, "about:blank"],
      { stdio: "ignore" },
    );
    procs.push(chrome);
    await waitFor(`http://127.0.0.1:${DEBUG_PORT}/json/version`);
    const targets = await (await fetch(`http://127.0.0.1:${DEBUG_PORT}/json/list`)).json();
    const page = targets.find((t) => t.type === "page");
    const cdp = await Cdp.open(page.webSocketDebuggerUrl);
    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    await cdp.send("Emulation.setDeviceMetricsOverride", { width: WIDTH, height: HEIGHT, deviceScaleFactor: 2, mobile: false });

    let count = 0;
    for (const theme of ["light", "dark"]) {
      await cdp.send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: theme }] });
      for (const shot of SHOTS) {
        if (!shot.name.startsWith(ONLY) || !(shot.themes ?? ["light", "dark"]).includes(theme)) continue;
        const base = shot.query ?? (shot.scenario ? `?scenario=${shot.scenario}` : "");
        const query = OS ? `${base ? `${base}&` : "?"}os=${OS}` : base;
        // A fresh load per shot, so the mock starts from its fixture every time.
        await cdp.send("Page.navigate", { url: "about:blank" });
        cdp.exceptions = [];
        const loaded = cdp.once("Page.loadEventFired");
        await cdp.send("Page.navigate", { url: `http://localhost:${PORT}/${query}#${shot.route}` });
        await loaded;
        await sleep(shot.wait ?? 500);
        if (shot.action) {
          const r = await cdp.send("Runtime.evaluate", { expression: `(() => { ${HELPERS} ${shot.action} })()`, awaitPromise: true });
          if (r.exceptionDetails) throw new Error(`${shot.name}: ${r.exceptionDetails.exception?.description ?? r.exceptionDetails.text}`);
          await sleep(800);
        }
        if (cdp.exceptions.length > 0) throw new Error(`${shot.name}: page error: ${cdp.exceptions.join("; ")}`);
        const { data } = await cdp.send("Page.captureScreenshot", { format: "png" });
        const file = join(OUT, `${shot.name}${OS ? `-${OS}` : ""}-${theme}.png`);
        writeFileSync(file, Buffer.from(data, "base64"));
        count++;
      }
    }
    cdp.ws.close();
    console.log(`${count} screenshots in ${OUT}`);
  } finally {
    // Stop Chrome first, then the preview server, and wait until each has exited.
    for (const p of procs.reverse()) {
      if (p.exitCode !== null) continue;
      const exited = new Promise((ok) => p.once("exit", ok));
      p.kill("SIGTERM");
      const gone = await Promise.race([exited.then(() => true), sleep(5000).then(() => false)]);
      if (!gone) p.kill("SIGKILL");
    }
    await sleep(1000); // Chrome's helper processes leave shortly after the browser process.
    rmSync(profile, { recursive: true, force: true });
  }
}

main().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
