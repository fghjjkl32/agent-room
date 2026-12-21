import { afterEach, describe, expect, it } from "vitest";
import * as mock from "./mock";
import { isWindows, loadPlatform, mockOs, os, parseOs, setOs } from "./platform";

afterEach(() => {
  setOs("macos");
  mock.reset();
});

describe("platform", () => {
  it("defaults to macOS and takes a known OS only", () => {
    expect(os()).toBe("macos");
    expect(isWindows()).toBe(false);
    expect(parseOs("windows")).toBe("windows");
    expect(parseOs("Windows")).toBeNull();
    expect(parseOs(undefined)).toBeNull();
  });

  it("the mock build: ?os= first, then VITE_MOCK_OS, else macOS", () => {
    expect(mockOs("?os=windows", undefined)).toBe("windows");
    expect(mockOs("?scenario=empty&os=windows", "macos")).toBe("windows");
    expect(mockOs("", "windows")).toBe("windows");
    expect(mockOs("?os=dos", undefined)).toBe("macos");
    expect(mockOs("", undefined)).toBe("macos");
  });

  it("reads the shell's answer once", async () => {
    mock.setOs("windows");
    expect(await loadPlatform()).toBe("windows");
    expect(isWindows()).toBe(true);
  });
});
