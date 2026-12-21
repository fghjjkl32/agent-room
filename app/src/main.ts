import { mount } from "svelte";
import "./styles/tokens.css";
import App from "./App.svelte";
import { ipcMode, NO_SHELL } from "./lib/ipc";
import * as mock from "./lib/mock";
import { fromQuery, onboarding } from "./lib/onboarding";
import { navigate } from "./lib/router";

const mode = ipcMode();
const target = document.getElementById("app")!;

// In the mock build (`vite --mode mock`) `?scenario=empty`, `?onboarding=…` and `#route` pick what
// to show, for screenshots.
if (mode === "mock") {
  const scenario = new URLSearchParams(location.search).get("scenario");
  if (scenario) mock.scenario(scenario);
  if (location.hash.length > 1) navigate(location.hash.slice(1));
  // `?onboarding=intro&slide=2` or `?onboarding=tour&step=3` shows the first-run onboarding;
  // the mock never starts it by itself.
  const forced = fromQuery(location.search);
  if (forced) onboarding.set(forced);
  (window as unknown as { __agentRoomMock: typeof mock }).__agentRoomMock = mock;
}

// A real build opened outside the Tauri shell (a plain browser): say so instead of showing an app
// whose every call fails, and never fall back to the mock's made-up rooms.
if (mode === "missing") {
  const p = document.createElement("p");
  p.className = "no-shell";
  p.setAttribute("role", "alert");
  p.textContent = NO_SHELL;
  target.replaceChildren(p);
}

const app = mode === "missing" ? undefined : mount(App, { target });

export default app;
