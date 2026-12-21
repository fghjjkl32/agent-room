<script lang="ts">
  import { onMount } from "svelte";
  import Button from "../components/Button.svelte";
  import CapabilityEditor from "../components/CapabilityEditor.svelte";
  import ClaudeTokenBox from "../components/ClaudeTokenBox.svelte";
  import ConnectCard from "../components/ConnectCard.svelte";
  import RuleHelper from "../components/RuleHelper.svelte";
  import McpBox from "../components/McpBox.svelte";
  import Notice from "../components/Notice.svelte";
  import PageHeader from "../components/PageHeader.svelte";
  import Spinner from "../components/Spinner.svelte";
  import { ipc, onEvent, toAppError } from "../lib/ipc";
  import { startIntro, startTour } from "../lib/onboarding";
  import { autostartHint, folderExample, folderForms, privacyNote, sendOnlyNotice } from "../lib/osText";
  import { isWindows } from "../lib/platform";
  import type { AgentSettings, AppStatus, CapabilitySettings, DetectedCommand } from "../lib/types";

  // 내 에이전트 설정: runner.toml (AI, 할 줄 아는 일, 허용 범위), Claude 실행 토큰, MCP 연결,
  // 자동 실행, 안전 안내, 러너의 실행 기록.
  let settings: AgentSettings | null = $state(null);
  let saved = $state("");
  let loadError: string | null = $state(null);
  let errors: Record<string, string> = $state({});
  let saveError: string | null = $state(null);
  let warnings: string[] | null = $state(null);
  let busy = $state(false);
  let status: AppStatus | null = $state(null);
  let lines: string[] = $state([]);
  let autostartError: string | null = $state(null);
  /** Where `claude` / `codex` resolve for runs; null until known (or if the lookup failed). */
  let detected: DetectedCommand[] | null = $state(null);

  /** Windows: this PC only sends requests (null on macOS). */
  const sendOnly = sendOnlyNotice();
  const MAX_LINES = 200;
  const runtimes = [
    { value: "claude", label: "Claude Code" },
    { value: "codex", label: "Codex" },
  ];

  const snapshot = (s: AgentSettings | null) => JSON.stringify(s);
  const dirty = $derived(settings !== null && snapshot(settings) !== saved);

  async function load(): Promise<void> {
    loadError = null;
    try {
      const s = await ipc.agentSettings();
      if (s.allow.length === 0) s.allow = [""];
      settings = s;
      saved = snapshot(s);
    } catch (e) {
      loadError = toAppError(e).message;
    }
  }

  async function loadStatus(): Promise<void> {
    try {
      status = await ipc.appStatus();
      lines = status.serveLines.slice(-MAX_LINES);
    } catch {
      status = null;
    }
  }

  async function loadDetected(): Promise<void> {
    try {
      detected = await ipc.detectAiCommands();
    } catch {
      detected = null;
    }
  }

  const found = (runtime: string) => detected?.find((d) => d.name === runtime);

  onMount(() => {
    void load();
    void loadStatus();
    void loadDetected();
    return onEvent("serve-line", (line) => {
      lines = [...lines, line].slice(-MAX_LINES);
    });
  });

  function newCapability(): CapabilitySettings {
    return { name: "", workdir: "", kind: "code", autonomy: "A", dailyLimit: 10, maxConcurrent: 1, maxMinutes: 60 };
  }

  function addAgent(): void {
    settings!.agents.push({ name: "", runtime: "claude", commandTemplate: null, capabilities: [newCapability()] });
  }


  const positive = (n: unknown) => typeof n === "number" && Number.isInteger(n) && n >= 1;

  function validate(s: AgentSettings): Record<string, string> {
    const out: Record<string, string> = {};
    const names = new Set<string>();
    s.agents.forEach((a, i) => {
      const name = a.name.trim();
      if (!name) out[`a${i}.name`] = "에이전트 이름을 적어 주세요.";
      else if (names.has(name)) out[`a${i}.name`] = "같은 이름의 에이전트가 이미 있습니다.";
      names.add(name);
      const caps = new Set<string>();
      a.capabilities.forEach((c, j) => {
        const k = `a${i}.c${j}.`;
        const cn = c.name.trim();
        if (!cn) out[`${k}name`] = "할 줄 아는 일의 이름을 적어 주세요.";
        else if (caps.has(cn)) out[`${k}name`] = "이 에이전트에 같은 이름의 할 줄 아는 일이 이미 있습니다.";
        caps.add(cn);
        if (!c.workdir.trim()) out[`${k}workdir`] = "작업 폴더를 고르거나 적어 주세요.";
        if (!positive(c.dailyLimit)) out[`${k}dailyLimit`] = "하루 작업 수는 1 이상의 정수로 적어 주세요.";
        if (!positive(c.maxConcurrent)) out[`${k}maxConcurrent`] = "동시 작업 수는 1 이상의 정수로 적어 주세요.";
        if (!positive(c.maxMinutes)) out[`${k}maxMinutes`] = "최대 시간은 1 이상의 정수(분)로 적어 주세요.";
      });
    });
    return out;
  }

  function capErrors(i: number, j: number): Record<string, string> {
    const prefix = `a${i}.c${j}.`;
    const out: Record<string, string> = {};
    for (const [k, v] of Object.entries(errors)) if (k.startsWith(prefix)) out[k.slice(prefix.length)] = v;
    return out;
  }

  async function save(e: SubmitEvent): Promise<void> {
    e.preventDefault();
    if (!settings) return;
    warnings = null;
    saveError = null;
    errors = validate(settings);
    if (Object.keys(errors).length > 0) {
      saveError = "고칠 곳이 있어 저장하지 않았습니다. 빨간 줄로 표시한 칸을 확인해 주세요.";
      return;
    }
    busy = true;
    try {
      const clean: AgentSettings = { ...$state.snapshot(settings), allow: settings.allow.map((a) => a.trim()).filter((a) => a.length > 0) };
      const result = await ipc.saveAgentSettings(clean);
      warnings = result.warnings;
      saved = snapshot(settings);
    } catch (err) {
      saveError = toAppError(err).message;
    } finally {
      busy = false;
    }
  }

  async function toggleAutostart(enabled: boolean): Promise<void> {
    if (!status) return;
    autostartError = null;
    status.autostart = enabled;
    try {
      await ipc.setAutostart(enabled);
    } catch (e) {
      status.autostart = !enabled;
      autostartError = toAppError(e).message;
    }
  }
</script>

<PageHeader title="내 에이전트 설정" subtitle="이 PC의 AI가 방에서 어떤 일을 받아 어디에서 일할지 정합니다. 저장하면 러너가 새 설정으로 다시 시작합니다." />
{#if sendOnly}<div class="send-only"><Notice text={sendOnly} /></div>{/if}

{#if loadError}
  <Notice tone="error" text={loadError}>
    <div><Button onclick={() => void load()}>다시 시도</Button></div>
  </Notice>
{:else if settings === null}
  <div class="group"><div class="row muted"><Spinner /> 설정을 불러오는 중입니다.</div></div>
{:else}
  <form onsubmit={save} novalidate>
    {#each settings.agents as agent, i (i)}
      <section aria-labelledby="agent-{i}-title">
        <div class="section-head">
          <h2 class="section-title" id="agent-{i}-title">에이전트{settings.agents.length > 1 ? ` ${i + 1}` : ""}</h2>
          <Button variant="plain" onclick={() => settings!.agents.splice(i, 1)}>에이전트 지우기</Button>
        </div>
        <div class="group">
          <div class="row form-row">
            <label class="key" for="agent-{i}-name">이름</label>
            <div class="val">
              <input id="agent-{i}-name" type="text" bind:value={agent.name} placeholder="예: web-claude" autocomplete="off" aria-invalid={!!errors[`a${i}.name`]} />
              {#if errors[`a${i}.name`]}<p class="err" role="alert">{errors[`a${i}.name`]}</p>{:else}<p class="hint">방의 다른 사람에게 보이는 이름입니다.</p>{/if}
            </div>
          </div>
          <div class="row form-row">
            <label class="key" for="agent-{i}-runtime">AI</label>
            <div class="val">
              <select id="agent-{i}-runtime" bind:value={agent.runtime}>
                {#each runtimes as r (r.value)}<option value={r.value}>{r.label}</option>{/each}
                {#if !runtimes.some((r) => r.value === agent.runtime)}<option value={agent.runtime}>직접 지정 ({agent.runtime})</option>{/if}
              </select>
              <p class="hint">
                {#if agent.commandTemplate?.trim()}
                  실행 명령: <span class="mono">{agent.commandTemplate}</span>
                {:else if agent.runtime === "claude" || agent.runtime === "codex"}
                  {@const d = found(agent.runtime)}
                  실행 명령: 기본 <span class="mono">{agent.runtime}</span> 명령
                  {#if d?.path}
                    <br />찾은 위치: <span class="mono">{d.path}</span>
                  {:else if d}
                    <br /><span class="missing" role="alert">이 PC에서 <span class="mono">{agent.runtime}</span> 명령을 찾지 못했습니다. 설치한 뒤 앱을 다시 열어 주세요.</span>
                  {:else}
                    (러너의 PATH에서 찾습니다)
                  {/if}
                {:else}
                  실행 명령이 없습니다. runner.toml에 command_template을 적어 주세요.
                {/if}
              </p>
            </div>
          </div>
        </div>

        <h2 class="section-title sub">할 줄 아는 일</h2>
        <div class="group">
          {#each agent.capabilities as _, j (j)}
            <div class="row cap-row">
              <CapabilityEditor id="cap-{i}-{j}" bind:cap={agent.capabilities[j]} errors={capErrors(i, j)} onremove={() => agent.capabilities.splice(j, 1)} />
            </div>
          {:else}
            <div class="row muted">할 줄 아는 일이 없습니다. 하나 이상 추가해야 방에서 요청을 받습니다.</div>
          {/each}
        </div>
        <div class="under"><Button variant="plain" icon="plus" onclick={() => agent.capabilities.push(newCapability())}>할 줄 아는 일 추가</Button></div>
      </section>
    {:else}
      <section>
        <h2 class="section-title">에이전트</h2>
        <div class="group"><div class="row muted">아직 등록한 에이전트가 없습니다. 에이전트를 추가하면 이 PC의 AI가 방에서 요청을 받습니다.</div></div>
      </section>
    {/each}
    <div class="under"><Button icon="plus" onclick={addAgent}>에이전트 추가</Button></div>

    <section aria-labelledby="allow-title" data-tour="allow">
      <h2 class="section-title" id="allow-title">허용 저장소·폴더</h2>
      <div class="group">
        <div class="row rules-row">
          <ul class="rules">
            {#each settings.allow as _, i (i)}
              <li>
                <input type="text" bind:value={settings.allow[i]} placeholder="{folderExample('dev')} 또는 github.com/team/*" aria-label="허용 규칙 {i + 1}" autocomplete="off" />
                <Button variant="plain" icon="x" label="허용 규칙 {i + 1} 지우기" disabled={settings.allow.length === 1 && !settings.allow[0]} onclick={() => (settings!.allow = settings!.allow.length === 1 ? [""] : settings!.allow.filter((__, j) => j !== i))} />
              </li>
            {/each}
          </ul>
          <div><Button variant="plain" icon="plus" onclick={() => settings!.allow.push("")}>규칙 추가</Button></div>
        </div>
        <RuleHelper rules={settings.allow} onadd={(r) => (settings!.allow = [...settings!.allow.filter((x) => x.trim().length > 0), r])} onremove={(r) => (settings!.allow = settings!.allow.filter((x) => x.trim() !== r).length > 0 ? settings!.allow.filter((x) => x.trim() !== r) : [""])} />
      </div>
      <p class="foot">작업 폴더는 목록에 있는 폴더 아래에 있거나, 원격 저장소 주소가 목록에 있는 저장소와 맞아야 합니다. 폴더는 {folderForms()}, 저장소는 github.com/owner/repo 형식이고 *는 한 단계를 뜻합니다. 맞지 않는 할 줄 아는 일은 꺼지고 방에 등록되지 않습니다. 비워 두면 작업 폴더만 쓰고 추가 제한은 두지 않습니다.</p>
    </section>

    <div class="savebar">
      <div class="save-state" role="status">
        {#if busy}
          <Spinner /> 저장하는 중입니다.
        {:else if dirty}
          저장하지 않은 변경 사항이 있습니다.
        {:else if warnings !== null}
          <span class="ok">저장했습니다. 러너를 다시 시작합니다.</span>
        {:else}
          runner.toml에 저장됩니다.
        {/if}
      </div>
      <Button variant="primary" type="submit" disabled={busy || !dirty}>설정 저장</Button>
    </div>
    {#if saveError}<Notice tone="error" text={saveError} />{/if}
    {#if warnings && warnings.length > 0}
      <Notice>
        <p class="notice-title">저장했지만 러너가 다음 내용을 알려 왔습니다.</p>
        <ul class="warnings">
          {#each warnings as w (w)}<li>{w}</li>{/each}
        </ul>
      </Notice>
    {/if}
  </form>
{/if}

<section aria-labelledby="connect-title" data-tour="connect">
  <h2 class="section-title" id="connect-title">AI 연결</h2>
  <div class="group"><ConnectCard /></div>
  <!-- The Claude run token is for running colleagues' requests, which Windows never does. -->
  {#if !isWindows()}
    <details class="manual-token">
      <summary>Claude 실행 토큰을 직접 붙여 넣기</summary>
      <div class="group"><ClaudeTokenBox /></div>
    </details>
  {/if}
</section>

<section aria-labelledby="mcp-title" data-tour="mcp">
  <h2 class="section-title" id="mcp-title">MCP 직접 연결</h2>
  <div class="group"><McpBox /></div>
</section>

<section aria-labelledby="general-title">
  <h2 class="section-title" id="general-title">일반</h2>
  <div class="group">
    <div class="row">
      <label class="toggle-label" for="autostart">
        <span>로그인 시 자동 실행</span>
        <span class="hint">{autostartHint()}</span>
      </label>
      <input id="autostart" class="switch" type="checkbox" role="switch" checked={status?.autostart ?? false} disabled={status === null} onchange={(e) => void toggleAutostart(e.currentTarget.checked)} />
    </div>
  </div>
  {#if autostartError}<p class="foot err" role="alert">{autostartError}</p>{/if}
</section>

<section aria-labelledby="help-title" data-tour="help">
  <h2 class="section-title" id="help-title">도움말</h2>
  <div class="group">
    <div class="row">
      <span class="toggle-label">
        <span>처음 소개</span>
        <span class="hint">Agent Room이 어떤 앱인지 그림으로 다시 봅니다.</span>
      </span>
      <Button disabled={dirty} onclick={() => startIntro()}>처음 소개 다시 보기</Button>
    </div>
    <div class="row">
      <span class="toggle-label">
        <span>튜토리얼</span>
        <span class="hint">화면을 차례로 짚으며 처음 쓰는 순서를 안내합니다.</span>
      </span>
      <Button disabled={dirty} onclick={() => startTour()}>튜토리얼 다시 보기</Button>
    </div>
  </div>
  <!-- The tour moves between screens, which would drop unsaved settings. -->
  {#if dirty}<p class="foot">저장하지 않은 설정이 있습니다. 소개와 튜토리얼은 설정을 저장한 뒤에 다시 볼 수 있습니다.</p>{/if}
</section>

<section aria-labelledby="safety-title">
  <h2 class="section-title" id="safety-title">안전 안내</h2>
  <div class="group">
    <div class="row note-row">
      <span class="note-key">개인 정보</span>
      <p>{privacyNote()}</p>
    </div>
    <div class="row note-row">
      <span class="note-key">비밀 값</span>
      <p>토큰, 비밀번호, .env 같은 비밀 값은 요청 본문에 직접 적지 마세요. Agent Room 토큰과 Claude 실행 토큰은 AI에게 넘기지 않습니다. 프로젝트 작업에 꼭 필요한 .env나 프로젝트 API 키는 AI가 작업 폴더 안에서 다룰 수 있습니다.</p>
    </div>
    <div class="row note-row">
      <span class="note-key">브랜치 보호</span>
      <p>A 단계에서는 PR까지만 만듭니다. 저장소 기본 브랜치에 보호 규칙을 걸어 두세요.</p>
    </div>
  </div>
  {#if settings && settings.privacy.trim()}
    <details class="privacy">
      <summary>runner.toml의 [privacy] 설정 (읽기 전용)</summary>
      <pre>{settings.privacy}</pre>
      <p class="foot">이 설정은 앱에서 바꾸지 않고 저장할 때 그대로 지킵니다. 바꾸려면 runner.toml을 직접 고쳐 주세요.</p>
    </details>
  {/if}
</section>

<section aria-labelledby="log-title">
  <div class="section-head">
    <h2 class="section-title" id="log-title">실행 기록</h2>
    {#if status}
      <span class="run-state" class:on={status.serveRunning}><span class="dot"></span>{status.serveRunning ? "러너 실행 중" : "러너 멈춤"}</span>
    {/if}
  </div>
  <div class="group">
    {#if lines.length === 0}
      <div class="row muted">아직 러너가 남긴 기록이 없습니다.</div>
    {:else}
      <ol class="log">
        {#each lines as line, i (i)}<li>{line}</li>{/each}
      </ol>
    {/if}
  </div>
</section>

<style>
  .send-only {
    margin-bottom: var(--space-4);
  }
  .missing {
    color: var(--danger);
  }
  section {
    margin-top: var(--space-4);
  }
  form > section:first-child {
    margin-top: 0;
  }
  .section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 4px;
  }
  .section-head .section-title {
    margin-bottom: 0;
  }
  .section-title.sub {
    margin-top: var(--space-3);
  }
  .muted {
    color: var(--text-secondary);
    gap: 10px;
  }
  .form-row {
    align-items: flex-start;
    padding-top: 12px;
    padding-bottom: 12px;
  }
  .key {
    flex: none;
    width: 104px;
    padding-top: 7px;
    color: var(--text-secondary);
  }
  .val {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
  }
  input[type="text"],
  select {
    width: 100%;
    min-width: 0;
    padding: 6px 10px;
    border-radius: var(--radius);
    border: 1px solid var(--separator-strong);
    background: var(--bg-control);
    font-size: var(--text-body);
    line-height: 1.4;
  }
  select {
    width: auto;
    min-width: 200px;
    align-self: flex-start;
  }
  input:focus,
  select:focus {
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
  .mono {
    font-family: var(--font-mono);
    font-size: 12px;
  }
  .cap-row {
    display: block;
    padding: 0;
  }
  .under {
    margin-top: var(--space-2);
  }
  .rules-row {
    flex-direction: column;
    align-items: stretch;
    gap: var(--space-2);
    padding: 12px var(--space-3);
  }
  .rules {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }
  .rules li {
    display: flex;
    gap: var(--space-1);
    align-items: center;
  }
  .rules input {
    flex: 1;
    font-family: var(--font-mono);
    font-size: var(--text-small);
  }
  .foot {
    margin: var(--space-2) 0 0 var(--space-1);
    font-size: var(--text-small);
    color: var(--text-secondary);
    line-height: 1.5;
  }
  .foot.err {
    color: var(--danger);
  }
  .savebar {
    position: sticky;
    bottom: 0;
    z-index: 1;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    margin: var(--space-4) 0 0;
    padding: 12px 0 12px var(--space-1);
    border-top: 1px solid var(--separator);
    background: var(--bg);
  }
  .save-state {
    display: flex;
    align-items: center;
    gap: 10px;
    color: var(--text-secondary);
    font-size: var(--text-small);
  }
  .ok {
    color: var(--ok);
  }
  form > :global(.notice) {
    margin-top: var(--space-2);
  }
  .notice-title {
    margin: 0;
    font-weight: 600;
  }
  .warnings {
    margin: 0;
    padding-left: 18px;
    font-size: var(--text-small);
    line-height: 1.55;
  }
  .toggle-label {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 2px;
  }
  .switch {
    appearance: none;
    flex: none;
    position: relative;
    width: 38px;
    height: 22px;
    margin: 0;
    border-radius: 11px;
    background: var(--separator-strong);
    transition: background-color 0.15s ease;
  }
  .switch::after {
    content: "";
    position: absolute;
    top: 2px;
    left: 2px;
    width: 18px;
    height: 18px;
    border-radius: 50%;
    background: #fff;
    box-shadow: 0 1px 2px rgba(0, 0, 0, 0.25);
    transition: transform 0.15s ease;
  }
  .switch:checked {
    background: var(--accent);
  }
  .switch:checked::after {
    transform: translateX(16px);
  }
  .switch:disabled {
    opacity: 0.5;
  }
  .note-row {
    align-items: flex-start;
    padding-top: 12px;
    padding-bottom: 12px;
    --row-inset: 16px;
  }
  .note-key {
    flex: none;
    width: 104px;
    font-weight: 600;
  }
  .note-row p {
    margin: 0;
    flex: 1;
    min-width: 0;
    color: var(--text-secondary);
    line-height: 1.55;
  }
  .privacy {
    margin-top: var(--space-2);
  }
  .privacy summary {
    margin-left: var(--space-1);
    color: var(--text-secondary);
    font-size: var(--text-small);
    cursor: default;
  }
  .privacy pre {
    margin: var(--space-2) 0 0;
    padding: 10px 12px;
    border-radius: var(--radius);
    border: 1px solid var(--separator);
    background: var(--bg-field);
    font-family: var(--font-mono);
    font-size: 12px;
    white-space: pre-wrap;
  }
  .run-state {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--text-small);
    color: var(--text-secondary);
  }
  .run-state .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    box-shadow: inset 0 0 0 1.5px var(--text-tertiary);
  }
  .run-state.on .dot {
    background: var(--ok);
    box-shadow: none;
  }
  .log {
    list-style: none;
    margin: 0;
    padding: 10px var(--space-3);
    max-height: 240px;
    overflow-y: auto;
    font-family: var(--font-mono);
    font-size: 12px;
    line-height: 1.7;
    color: var(--text-secondary);
  }
  .manual-token {
    margin-top: var(--space-2);
  }
  .manual-token summary {
    cursor: pointer;
    color: var(--text-secondary);
    font-size: 14px;
    padding: 4px 0;
  }
  .manual-token .group {
    margin-top: var(--space-2);
  }
</style>
