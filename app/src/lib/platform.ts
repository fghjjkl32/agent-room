// The OS the app runs on, read once at startup (`platform` command) so every screen can pick its
// copy-paste text and hints synchronously. The mock build takes it from `?os=windows` or
// `VITE_MOCK_OS` (screenshots of the Windows variant); default macOS.
import { ipc } from "./ipc";

export type Os = "macos" | "windows" | "linux";

const OSES: readonly Os[] = ["macos", "windows", "linux"];

let current: Os = "macos";

export function os(): Os {
  return current;
}

export function isWindows(): boolean {
  return current === "windows";
}

/** Startup (mock build) and tests. */
export function setOs(o: Os): void {
  current = o;
}

export function parseOs(v: unknown): Os | null {
  return typeof v === "string" && (OSES as readonly string[]).includes(v) ? (v as Os) : null;
}

/** The mock build's OS: `?os=` first, then `VITE_MOCK_OS`, else macOS. */
export function mockOs(search: string, env: unknown = import.meta.env.VITE_MOCK_OS): Os {
  return parseOs(new URLSearchParams(search).get("os")) ?? parseOs(env) ?? "macos";
}

/** Asks the shell once. An older shell without the command leaves macOS. */
export async function loadPlatform(): Promise<Os> {
  try {
    current = parseOs((await ipc.platform()).os) ?? "macos";
  } catch {
    current = "macos";
  }
  return current;
}
