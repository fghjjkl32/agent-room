import { mount } from "svelte";
import "./styles/tokens.css";
import App from "./App.svelte";
import { usesMock } from "./lib/ipc";
import * as mock from "./lib/mock";
import { navigate } from "./lib/router";

// In a browser (mock mode) `?scenario=empty` and `#route` pick what to show, for screenshots.
if (usesMock()) {
  const scenario = new URLSearchParams(location.search).get("scenario");
  if (scenario) mock.scenario(scenario);
  if (location.hash.length > 1) navigate(location.hash.slice(1));
  (window as unknown as { __agentRoomMock: typeof mock }).__agentRoomMock = mock;
}

const app = mount(App, { target: document.getElementById("app")! });

export default app;
