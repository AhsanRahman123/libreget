import { describe, it, expect, vi, beforeEach } from "vitest";

const mockInvoke = vi.fn();
const mockCheck = vi.fn();
const mockRelaunch = vi.fn();
const mockIsAndroid = vi.fn();
const mockStoreChangelog = vi.fn();

vi.mock("@tauri-apps/api/core", () => ({
  invoke: mockInvoke,
}));

vi.mock("@tauri-apps/plugin-updater", () => ({
  check: mockCheck,
}));

vi.mock("@tauri-apps/plugin-process", () => ({
  relaunch: mockRelaunch,
}));

vi.mock("$lib/platform", () => ({
  isAndroid: mockIsAndroid,
}));

vi.mock("$lib/stores/changelog-store.svelte", () => ({
  storeChangelogForUpdate: mockStoreChangelog,
}));

vi.mock("$lib/stores/settings-store.svelte", () => ({
  getSettings: () => null,
}));

describe("updater", () => {
  beforeEach(() => {
    vi.resetModules();
    vi.clearAllMocks();
  });

  it("checks and installs GitHub APK updates on Android", async () => {
    mockIsAndroid.mockReturnValue(true);
    mockInvoke
      .mockResolvedValueOnce({
        available: true,
        version: "1.2.0",
        body: "Android release notes",
        assetName: "LibreGet_1.2.0_android-arm64-v8a.apk",
        downloadUrl: "https://github.com/OpenSelena/libreget/releases/download/v1.2.0/LibreGet_1.2.0_android-arm64-v8a.apk",
        sizeBytes: 64000000,
      })
      .mockResolvedValueOnce({
        launched: true,
        needsInstallPermission: false,
      });

    const { checkForUpdate, installUpdate } = await import("./updater");

    const info = await checkForUpdate();
    expect(info).toEqual({
      available: true,
      version: "1.2.0",
      body: "Android release notes",
    });
    expect(mockInvoke).toHaveBeenCalledWith("check_android_update");

    await installUpdate();
    expect(mockStoreChangelog).toHaveBeenCalledWith("Android release notes", "1.2.0");
    expect(mockInvoke).toHaveBeenCalledWith("install_android_update", {
      downloadUrl:
        "https://github.com/OpenSelena/libreget/releases/download/v1.2.0/LibreGet_1.2.0_android-arm64-v8a.apk",
      assetName: "LibreGet_1.2.0_android-arm64-v8a.apk",
      sizeBytes: 64000000,
    });
    expect(mockCheck).not.toHaveBeenCalled();
  });

  it("signals when Android unknown-sources install permission is requested", async () => {
    mockIsAndroid.mockReturnValue(true);
    mockInvoke
      .mockResolvedValueOnce({
        available: true,
        version: "1.2.0",
        body: null,
        assetName: "LibreGet_1.2.0_android-universal.apk",
        downloadUrl: "https://github.com/OpenSelena/libreget/releases/download/v1.2.0/LibreGet_1.2.0_android-universal.apk",
        sizeBytes: 90000000,
      })
      .mockResolvedValueOnce({
        launched: false,
        needsInstallPermission: true,
      });

    const { ANDROID_INSTALL_PERMISSION_ERROR, checkForUpdate, installUpdate } = await import(
      "./updater"
    );

    await checkForUpdate();
    await expect(installUpdate()).rejects.toThrow(ANDROID_INSTALL_PERMISSION_ERROR);
  });

  it("formats Android install-permission and generic update errors", async () => {
    const { ANDROID_INSTALL_PERMISSION_ERROR, getUpdateErrorMessage } = await import("./updater");
    const tr = (k: string) => `t:${k}`;

    expect(getUpdateErrorMessage(new Error(ANDROID_INSTALL_PERMISSION_ERROR), tr)).toEqual({
      level: "info",
      message: "t:settings.update_install_permission",
    });
    expect(getUpdateErrorMessage(new Error("Network timeout"), tr)).toEqual({
      level: "error",
      message: "Network timeout",
    });
    expect(getUpdateErrorMessage("", tr)).toEqual({
      level: "error",
      message: "t:common.error",
    });
  });

  it("uses Tauri desktop updater when not on Android", async () => {
    mockIsAndroid.mockReturnValue(false);
    const downloadAndInstall = vi.fn().mockResolvedValue(undefined);
    mockCheck.mockResolvedValue({
      version: "1.2.0",
      body: "Desktop notes",
      downloadAndInstall,
    });

    const { checkForUpdate, installUpdate } = await import("./updater");

    expect(await checkForUpdate()).toEqual({
      available: true,
      version: "1.2.0",
      body: "Desktop notes",
    });

    await installUpdate();
    expect(mockStoreChangelog).toHaveBeenCalledWith("Desktop notes", "1.2.0");
    expect(downloadAndInstall).toHaveBeenCalledOnce();
    expect(mockRelaunch).toHaveBeenCalledOnce();
    expect(mockInvoke).not.toHaveBeenCalled();
  });
});
