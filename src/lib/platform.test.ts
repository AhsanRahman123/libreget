import { afterEach, describe, expect, it, vi } from "vitest";
import { currentOs, isAndroid, isMac, isMobilePlatform, platformKind } from "./platform";

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("platform helpers", () => {
  it("detects Android runtime from navigator.userAgent", () => {
    vi.stubGlobal("navigator", {
      platform: "Linux armv8l",
      userAgent: "Mozilla/5.0 (Linux; Android 15; Pixel 8) AppleWebKit/537.36",
    });

    expect(isAndroid()).toBe(true);
    expect(isMobilePlatform()).toBe(true);
    expect(isMac()).toBe(false);
    expect(platformKind()).toBe("android");
    expect(currentOs()).toBe("android");
  });

  it("detects macOS runtime from platform metadata", () => {
    vi.stubGlobal("navigator", {
      platform: "MacIntel",
      userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)",
    });

    expect(isAndroid()).toBe(false);
    expect(isMobilePlatform()).toBe(false);
    expect(isMac()).toBe(true);
    expect(platformKind()).toBe("macos");
    expect(currentOs()).toBe("macos");
  });

  it("detects Windows/Linux desktop runtimes cleanly", () => {
    vi.stubGlobal("navigator", {
      platform: "Win32",
      userAgent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
    });

    expect(isAndroid()).toBe(false);
    expect(platformKind()).toBe("other");
    expect(currentOs()).toBe("windows");
  });
});
