import { afterEach, describe, expect, it, vi } from "vitest";
import {
  ANDROID_MEDIA_DEFAULT_URI,
  deriveDefaultFileName,
  flattenFilterExtensions,
  formatOutputDisplayPath,
  isVirtualOutputUri,
  pickDirectory,
  pickFile,
  pickFiles,
  saveFilePath,
} from "./platform-picker";

const mockInvoke = vi.hoisted(() => vi.fn());
const mockDialogOpen = vi.hoisted(() => vi.fn());
const mockDialogSave = vi.hoisted(() => vi.fn());

vi.mock("@tauri-apps/api/core", () => ({
  invoke: mockInvoke,
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: mockDialogOpen,
  save: mockDialogSave,
}));

function setAndroidUa(enabled: boolean) {
  vi.stubGlobal("navigator", {
    platform: enabled ? "Linux armv8l" : "Linux x86_64",
    userAgent: enabled
      ? "Mozilla/5.0 (Linux; Android 15; Pixel 8) AppleWebKit/537.36"
      : "Mozilla/5.0 (X11; Linux x86_64)",
  });
}

afterEach(() => {
  vi.unstubAllGlobals();
  mockInvoke.mockReset();
  mockDialogOpen.mockReset();
  mockDialogSave.mockReset();
});

describe("platform-picker helpers", () => {
  it("recognizes virtual Android output URIs", () => {
    expect(isVirtualOutputUri(ANDROID_MEDIA_DEFAULT_URI)).toBe(true);
    expect(isVirtualOutputUri("content://com.android.externalstorage.documents/tree/primary%3AMovies")).toBe(true);
    expect(isVirtualOutputUri("/home/user/Downloads")).toBe(false);
    expect(isVirtualOutputUri("")).toBe(false);
  });

  it("formats Android media and SAF URIs for display", () => {
    expect(formatOutputDisplayPath("", "Downloads / LibreGet")).toBe("Downloads / LibreGet");
    expect(formatOutputDisplayPath(ANDROID_MEDIA_DEFAULT_URI, "Downloads / LibreGet")).toBe("Downloads / LibreGet");
    expect(
      formatOutputDisplayPath("content://com.android.externalstorage.documents/tree/primary%3ADownload%2FLibreGet"),
    ).toBe("Download/LibreGet");
    expect(formatOutputDisplayPath("content://com.android.externalstorage.documents/tree/primary%3A")).toBe(
      "Internal storage",
    );
    expect(formatOutputDisplayPath("/tmp/custom")).toBe("/tmp/custom");
  });

  it("flattens extensions and derives default filenames cleanly", () => {
    expect(
      flattenFilterExtensions([
        { name: "Subtitles", extensions: [".SRT", "vtt"] },
        { name: "Extra", extensions: ["vtt", "ass"] },
      ]),
    ).toEqual(["srt", "vtt", "ass"]);
    expect(deriveDefaultFileName("/tmp/cookies.txt")).toBe("cookies.txt");
    expect(deriveDefaultFileName(undefined, [{ name: "Text", extensions: ["srt"] }])).toBe("export.srt");
    expect(deriveDefaultFileName()).toBe("export");
  });

  it("routes Android directory, file, and save pickers through libreget-android plugin", async () => {
    setAndroidUa(true);

    mockInvoke.mockResolvedValueOnce({
      cancelled: false,
      uri: "content://com.android.externalstorage.documents/tree/primary%3ADownload%2FCustom",
      displayName: "Custom",
    });
    expect(await pickDirectory({ title: "Pick folder" })).toBe(
      "content://com.android.externalstorage.documents/tree/primary%3ADownload%2FCustom",
    );
    expect(mockInvoke).toHaveBeenLastCalledWith("plugin:libreget-android|pick_saf_directory");

    mockInvoke.mockResolvedValueOnce({
      cancelled: false,
      files: [{ path: "/data/user/0/com.openselena.libreget/files/imported/1/cookies.txt", displayName: "cookies.txt" }],
    });
    expect(await pickFile({ filters: [{ name: "Cookies", extensions: ["txt"] }] })).toBe(
      "/data/user/0/com.openselena.libreget/files/imported/1/cookies.txt",
    );
    expect(mockInvoke).toHaveBeenLastCalledWith("plugin:libreget-android|import_picked_file", {
      request: { multiple: false, extensions: ["txt"] },
    });

    mockInvoke.mockResolvedValueOnce({
      cancelled: false,
      files: [
        { path: "/data/imported/1/a.mp4", displayName: "a.mp4" },
        { path: "/data/imported/1/b.mp4", displayName: "b.mp4" },
      ],
    });
    expect(await pickFiles()).toEqual(["/data/imported/1/a.mp4", "/data/imported/1/b.mp4"]);

    mockInvoke.mockResolvedValueOnce({
      cancelled: false,
      uri: "content://com.android.externalstorage.documents/document/42",
    });
    expect(await saveFilePath({ defaultPath: "subtitles.srt" })).toBe(
      "content://com.android.externalstorage.documents/document/42",
    );
    expect(mockInvoke).toHaveBeenLastCalledWith("plugin:libreget-android|save_document", {
      request: { defaultName: "subtitles.srt", mimeType: null },
    });
  });

  it("falls back to Tauri dialog plugin on desktop", async () => {
    setAndroidUa(false);
    mockDialogOpen.mockResolvedValueOnce("/home/user/Videos");
    expect(await pickDirectory({ title: "Folder" })).toBe("/home/user/Videos");
    expect(mockDialogOpen).toHaveBeenCalledWith({
      directory: true,
      multiple: false,
      title: "Folder",
      defaultPath: undefined,
    });

    mockDialogSave.mockResolvedValueOnce("/home/user/out.txt");
    expect(await saveFilePath({ defaultPath: "out.txt" })).toBe("/home/user/out.txt");
    expect(mockDialogSave).toHaveBeenCalledWith({
      title: undefined,
      defaultPath: "out.txt",
      filters: undefined,
    });
  });
});
