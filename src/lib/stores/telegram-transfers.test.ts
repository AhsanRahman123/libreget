import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const listenMock = vi.fn(async () => () => {});

vi.mock("@tauri-apps/api/event", () => ({
  listen: listenMock,
}));

vi.mock("./toast-store.svelte", () => ({
  showToast: vi.fn(),
}));

vi.mock("$lib/i18n", async () => {
  const { writable } = await import("svelte/store");
  return { t: writable((key: string) => key) };
});

type TransfersStore = typeof import("./telegram-transfers.svelte");
type DownloadStore = typeof import("./download-store.svelte");

let store: TransfersStore;
let downloads: DownloadStore;

const storageData = new Map<string, string>();

beforeAll(async () => {
  vi.stubGlobal("$state", <T>(value: T) => value);
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
    callback(0);
    return 0;
  });
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => storageData.get(k) ?? null,
    setItem: (k: string, v: string) => storageData.set(k, v),
    removeItem: (k: string) => storageData.delete(k),
    clear: () => storageData.clear(),
  });
  store = await import("./telegram-transfers.svelte");
  downloads = await import("./download-store.svelte");
});

beforeEach(() => {
  store.__resetTelegramTransfersForTest();
  downloads.syncQueueState([]);
  storageData.clear();
  listenMock.mockClear();
});

afterEach(() => {
  store.__resetTelegramTransfersForTest();
});

afterAll(() => {
  vi.unstubAllGlobals();
});

describe("telegram transfer store (ITEM 10)", () => {
  it("tracks start → progress → complete and lands in history", () => {
    store.startTelegramTransfer({
      id: 42,
      fileName: "movie.mp4",
      sizeBytes: 1000,
      chatId: 7,
      chatTitle: "My Chat",
      messageId: 99,
    });
    expect(store.getTelegramActiveCount()).toBe(1);
    expect(store.getTelegramTransfers()[0]).toMatchObject({
      id: 42,
      fileName: "movie.mp4",
      sizeBytes: 1000,
      chatId: 7,
      chatTitle: "My Chat",
      messageId: 99,
      percent: 0,
      status: "active",
    });
    expect(store.isTelegramMessageDownloading(7, 99)).toBe(true);

    store.updateTelegramProgress(42, 50);
    expect(store.getTelegramTransfers()[0]!.percent).toBe(50);

    store.handleTelegramGenericProgress({ id: 42, title: "movie.mp4", platform: "telegram", percent: 80 });
    expect(store.getTelegramTransfers()[0]!.percent).toBe(80);

    store.handleTelegramGenericComplete({
      id: 42,
      title: "movie.mp4",
      platform: "telegram",
      success: true,
      error: null,
      file_path: "/tmp/movie.mp4",
      file_size_bytes: 1000,
      file_count: 1,
    });
    expect(store.getTelegramActiveCount()).toBe(0);
    const hist = store.getTelegramTransferHistory();
    expect(hist).toHaveLength(1);
    expect(hist[0]).toMatchObject({ fileName: "movie.mp4", status: "done", percent: 100, path: "/tmp/movie.mp4" });
    expect(store.isTelegramMessageDownloading(7, 99)).toBe(false);
  });

  it("persists completion history to localStorage", () => {
    store.startTelegramTransfer({ id: 5, fileName: "a.bin", sizeBytes: 10 });
    store.handleTelegramGenericComplete({
      id: 5, title: "a.bin", platform: "telegram", success: false,
      error: "boom", file_path: null, file_size_bytes: 10, file_count: null,
    });
    const raw = storageData.get("tg-transfer-history");
    expect(raw).toBeTruthy();
    const parsed = JSON.parse(raw!);
    expect(parsed[0]).toMatchObject({ fileName: "a.bin", status: "error", error: "boom" });
  });

  it("is navigation-independent: state lives in the module, subscription is guarded", async () => {
    store.startTelegramTransfer({ id: 9, fileName: "keep.mp4", sizeBytes: 100, chatId: 1, messageId: 2 });
    // Simulates leaving and re-entering the Telegram page repeatedly:
    // init must be a no-op after the first call and must not reset state.
    await store.initTelegramTransfers();
    await store.initTelegramTransfers();
    await store.initTelegramTransfers();
    expect(listenMock).toHaveBeenCalledTimes(3); // 3 channels, once
    expect(store.getTelegramActiveCount()).toBe(1);
    expect(store.getTelegramTransfers()[0]!.fileName).toBe("keep.mp4");
  });

  it("creates a tracked transfer from a plugin progress event for an unknown id", () => {
    store.handleTelegramGenericProgress({ id: 77, title: "started-elsewhere.mp4", platform: "telegram", percent: 0 });
    expect(store.getTelegramActiveCount()).toBe(1);
    expect(store.getTelegramTransfers()[0]!.fileName).toBe("started-elsewhere.mp4");
    // Later registration (e.g. the page catching up) enriches the same entry.
    store.startTelegramTransfer({ id: 77, fileName: "started-elsewhere.mp4", sizeBytes: 2048, chatId: 3, messageId: 8 });
    expect(store.getTelegramActiveCount()).toBe(1);
    expect(store.getTelegramTransfers()[0]).toMatchObject({ sizeBytes: 2048, chatId: 3, messageId: 8 });
  });

  it("ignores non-telegram generic events", () => {
    store.handleTelegramGenericProgress({ id: 1, title: "x", platform: "youtube", percent: 10 });
    store.handleTelegramGenericComplete({
      id: 1, title: "x", platform: "youtube", success: true,
      error: null, file_path: null, file_size_bytes: null, file_count: null,
    });
    expect(store.getTelegramActiveCount()).toBe(0);
    expect(store.getTelegramTransferHistory()).toHaveLength(0);
  });

  it("mirrors telegram transfers into the main Downloads store", () => {
    store.startTelegramTransfer({ id: 4242, fileName: "movie.mp4", sizeBytes: 1000, chatTitle: "Chat" });
    store.updateTelegramProgress(4242, 25);
    const item = downloads.getDownloads().get(4242);
    expect(item?.kind).toBe("generic");
    if (item?.kind === "generic") {
      expect(item.platform).toBe("telegram");
      expect(item.percent).toBe(25);
      expect(item.totalBytes).toBe(1000);
      expect(item.status).toBe("downloading");
    }
    store.handleTelegramGenericComplete({
      id: 4242, title: "movie.mp4", platform: "telegram", success: true,
      error: null, file_path: "/tmp/movie.mp4", file_size_bytes: 1000, file_count: 1,
    });
    expect(downloads.getDownloads().get(4242)?.status).toBe("complete");
  });

  it("tracks batch (Download all) files individually through batch-file-status", () => {
    store.registerTelegramBatch(500, { chatId: 7, chatTitle: "Chat" }, [
      { message_id: 1, file_name: "one.mp4", file_size: 100 },
      { message_id: 2, file_name: "two.mp4", file_size: 200 },
    ]);
    store.handleTelegramBatchFileStatus({ batch_id: 500, message_id: 1, status: "downloading", percent: 40, error: null });
    expect(store.getTelegramActiveCount()).toBe(1);
    expect(store.getTelegramTransfers()[0]).toMatchObject({ fileName: "one.mp4", percent: 40, batchId: 500, messageId: 1 });

    // The batch aggregate generic progress must not create a duplicate
    // panel entry, but must mirror into the main Downloads store.
    store.handleTelegramGenericProgress({ id: 500, title: "Chat", platform: "telegram", percent: 50 });
    expect(store.getTelegramActiveCount()).toBe(1);
    expect(downloads.getDownloads().get(500)?.kind).toBe("generic");

    store.handleTelegramBatchFileStatus({ batch_id: 500, message_id: 1, status: "done", percent: 100, error: null });
    expect(store.getTelegramActiveCount()).toBe(0);
    expect(store.getTelegramTransferHistory()[0]).toMatchObject({ fileName: "one.mp4", status: "done" });

    store.handleTelegramBatchFileStatus({ batch_id: 500, message_id: 2, status: "error", percent: 10, error: "nope" });
    expect(store.getTelegramTransferHistory()[0]).toMatchObject({ fileName: "two.mp4", status: "error", error: "nope" });
  });
});
