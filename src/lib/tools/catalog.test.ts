import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { ALL_OS, DESKTOP_OS, TOOLS, isCrossPlatform, matchesPlatform } from "./catalog";

describe("tools catalog & Android parity", () => {
  it("includes android in ALL_OS while keeping DESKTOP_OS desktop-only", () => {
    expect(ALL_OS).toContain("android");
    expect(DESKTOP_OS).toEqual(["windows", "macos", "linux"]);
  });

  it("matches every android-ready catalog tool with MOBILE_TOOLS_READY in Rust", () => {
    const rs = readFileSync(
      resolve("src-tauri/libreget-app-core/src/commands/app_lifecycle.rs"),
      "utf8",
    );
    const block = rs.match(/const MOBILE_TOOLS_READY: &\[&str\] = &\[([\s\S]*?)\];/);
    expect(block).not.toBeNull();
    const rustReady = [...block![1].matchAll(/"([^"]+)"/g)].map((m) => m[1]).sort();

    const catalogAndroidReady = TOOLS.filter(
      (t) => t.status !== "soon" && t.platforms.includes("android"),
    )
      .map((t) => t.id)
      .sort();

    expect(rustReady).toEqual(catalogAndroidReady);
  });

  it("filters cross-platform vs android vs desktop-only tools cleanly", () => {
    const ytFrames = TOOLS.find((t) => t.id === "yt-frames")!;
    const pdfMerge = TOOLS.find((t) => t.id === "pdf-merge")!;

    expect(isCrossPlatform(ytFrames)).toBe(true);
    expect(matchesPlatform(ytFrames, "android")).toBe(true);
    expect(isCrossPlatform(pdfMerge)).toBe(false);
    expect(matchesPlatform(pdfMerge, "android")).toBe(false);
    expect(matchesPlatform(pdfMerge, "linux")).toBe(true);
  });
});
