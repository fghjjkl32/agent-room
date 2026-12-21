import { describe, expect, it } from "vitest";
import { autostartHint, credentialStore, folderExample, folderForms, privacyNote, sendOnlyNotice } from "./osText";

describe("OS-specific hints", () => {
  it("autostart: menu bar on macOS, notification area on Windows", () => {
    expect(autostartHint("macos")).toBe("맥에 로그인하면 Agent Room이 메뉴 막대에서 자동으로 시작합니다.");
    expect(autostartHint("windows")).toBe("Windows에 로그인하면 Agent Room이 알림 영역(작업 표시줄 오른쪽)에서 자동으로 시작합니다.");
  });

  it("privacy: OS isolation on macOS, no runs at all on Windows", () => {
    expect(privacyNote("macos")).toContain("운영체제가 격리한 환경에서 돌아");
    expect(privacyNote("macos")).toContain("키체인");
    const w = privacyNote("windows");
    expect(w).toContain("이 Windows PC는 동료의 요청을 실행하지 않습니다.");
    expect(w).toContain("자격 증명 관리자");
    expect(w).toContain("방에 요청을 보내고 결과를 받는 일은 그대로 할 수 있습니다.");
    expect(w).not.toContain("키체인");
    expect(sendOnlyNotice("macos")).toBeNull();
    expect(sendOnlyNotice("windows")).toContain("동료의 요청은 실행하지 않습니다");
  });

  it("folder examples use the OS's path form", () => {
    expect(folderExample("dev", "macos")).toBe("~/development");
    expect(folderExample("dev", "windows")).toBe("C:\\Users\\me\\dev");
    expect(folderExample("workWeb", "windows")).toBe("C:\\Users\\me\\work\\web");
    expect(folderExample("devWeb", "macos")).toBe("~/development/web");
    expect(folderForms("macos")).toBe("~/… 또는 /…");
    expect(folderForms("windows")).toBe("C:\\… 또는 ~/…");
    expect([credentialStore("macos"), credentialStore("windows")]).toEqual(["키체인", "자격 증명"]);
  });
});
