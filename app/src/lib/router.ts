// The screen being shown. The shell's `navigate` event carries the same path text.
import { writable } from "svelte/store";

export type Route =
  | { name: "rooms" }
  | { name: "createRoom" }
  | { name: "joinRoom" }
  | { name: "room"; roomId: string }
  | { name: "thread"; roomId: string; taskId: string }
  | { name: "workspace"; roomId: string; workspaceId: string }
  | { name: "agents" }
  | { name: "activity" };

const simple = ["rooms", "createRoom", "joinRoom", "agents", "activity"] as const;

/** `rooms`, `room/{id}`, `thread/{roomId}/{taskId}`, …; anything else is the room list. */
export function parseRoute(path: string): Route {
  const parts = path.split("/").filter((p) => p.length > 0).map(decodeURIComponent);
  const [head, a, b] = parts;
  if (parts.length === 1) {
    const s = simple.find((n) => n === head);
    if (s) return { name: s };
  }
  if (head === "room" && parts.length === 2) return { name: "room", roomId: a };
  if (head === "thread" && parts.length === 3) return { name: "thread", roomId: a, taskId: b };
  if (head === "workspace" && parts.length === 3) return { name: "workspace", roomId: a, workspaceId: b };
  return { name: "rooms" };
}

export function routePath(r: Route): string {
  switch (r.name) {
    case "room":
      return `room/${encodeURIComponent(r.roomId)}`;
    case "thread":
      return `thread/${encodeURIComponent(r.roomId)}/${encodeURIComponent(r.taskId)}`;
    case "workspace":
      return `workspace/${encodeURIComponent(r.roomId)}/${encodeURIComponent(r.workspaceId)}`;
    default:
      return r.name;
  }
}

export const route = writable<Route>({ name: "rooms" });

export function navigate(to: Route | string): void {
  route.set(typeof to === "string" ? parseRoute(to) : to);
}
