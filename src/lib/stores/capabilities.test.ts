import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const { invokeMock, isAndroidMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
  isAndroidMock: vi.fn(() => false),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: invokeMock,
}));

vi.mock("$lib/platform", () => ({
  isAndroid: isAndroidMock,
}));

type CapabilitiesModule = typeof import("./capabilities.svelte");
let mod: CapabilitiesModule;

beforeAll(async () => {
  vi.stubGlobal("$state", <T>(value: T) => value);
  mod = await import("./capabilities.svelte");
});

afterAll(() => {
  vi.unstubAllGlobals();
});

describe("capabilities store", () => {
  beforeEach(() => {
    invokeMock.mockReset();
    isAndroidMock.mockReset().mockReturnValue(false);
    mod._setCapabilitiesForTest(mod.defaultCapabilities(false), false);
  });

  it("enables desktop features and disables mobile-only gating by default on desktop", () => {
    const caps = mod.defaultCapabilities(false);
    expect(caps.isMobile).toBe(false);
    expect(caps.ai).toBe(true);
    expect(caps.channels).toBe(true);
    expect(caps.rpc).toBe(true);
    expect(caps.namiReady).toBe(true);
    expect(caps.toolsPage).toBe(true);
  });

  it("disables unported desktop features by default on mobile", () => {
    const caps = mod.defaultCapabilities(true);
    expect(caps.isMobile).toBe(true);
    expect(caps.ai).toBe(false);
    expect(caps.channels).toBe(false);
    expect(caps.rpc).toBe(false);
    expect(caps.browserExtension).toBe(false);
    expect(caps.dedupe).toBe(false);
    expect(caps.videoOps).toBe(false);
    expect(caps.reencode).toBe(false);
    expect(caps.subtitleWorkshop).toBe(false);
    expect(caps.searchVideos).toBe(false);
    expect(caps.namiReady).toBe(false);
    expect(caps.toolsPage).toBe(false);
  });

  it("loads capabilities from backend and merges defaults", async () => {
    invokeMock.mockResolvedValue({
      isMobile: true,
      toolsReady: ["yt-chapters"],
    });

    const loaded = await mod.loadCapabilities(true);
    expect(invokeMock).toHaveBeenCalledWith("get_app_capabilities");
    expect(loaded.isMobile).toBe(true);
    expect(loaded.ai).toBe(false);
    expect(loaded.toolsReady).toEqual(["yt-chapters"]);
    expect(mod.isToolReady("yt-chapters")).toBe(true);
    expect(mod.isToolReady("spicetify")).toBe(false);
  });

  it("falls back safely when get_app_capabilities rejects on Android", async () => {
    isAndroidMock.mockReturnValue(true);
    invokeMock.mockRejectedValue(new Error("unregistered command"));

    const loaded = await mod.loadCapabilities(true);
    expect(loaded.isMobile).toBe(true);
    expect(loaded.rpc).toBe(false);
    expect(mod.getCapabilities().searchVideos).toBe(false);
  });
});
