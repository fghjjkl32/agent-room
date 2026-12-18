// The folder picker for 작업 폴더. In the app it is the system dialog (tauri-plugin-dialog);
// in mock mode (tests, browser, screenshots) the mock answers.
import { usesMock } from "./ipc";
import * as mock from "./mock";

/** The chosen folder's path, or `null` when the person closed the dialog. */
export async function pickFolder(): Promise<string | null> {
  if (usesMock()) return mock.pickFolder();
  const { open } = await import("@tauri-apps/plugin-dialog");
  const picked = await open({ directory: true, multiple: false });
  return typeof picked === "string" ? picked : null;
}
