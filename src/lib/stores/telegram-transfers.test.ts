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
  for (const id of [...downloads.getDownloads().keys()]) downloads.removeDownload(id);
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

    // The batch aggregate generic progress is a summary only: it must
    // create neither a panel entry nor a Downloads card. Each file is
    // its own citizen under its own generic id.
    store.handleTelegramGenericProgress({
      id: 500, title: "Chat", platform: "telegram", percent: 50, aggregate: true,
    });
    expect(store.getTelegramActiveCount()).toBe(1);
    expect(downloads.getDownloads().get(500)).toBeUndefined();
    const citizens = [...downloads.getDownloads().values()].filter(
      (i) => i.kind === "generic" && i.platform === "telegram",
    );
    expect(citizens).toHaveLength(2);
    expect(citizens.map((i) => i.status).sort()).toEqual(["downloading", "queued"]);

    store.handleTelegramBatchFileStatus({ batch_id: 500, message_id: 1, status: "done", percent: 100, error: null });
    expect(store.getTelegramActiveCount()).toBe(0);
    expect(store.getTelegramTransferHistory()[0]).toMatchObject({ fileName: "one.mp4", status: "done" });

    store.handleTelegramBatchFileStatus({ batch_id: 500, message_id: 2, status: "error", percent: 10, error: "nope" });
    expect(store.getTelegramTransferHistory()[0]).toMatchObject({ fileName: "two.mp4", status: "error", error: "nope" });
  });

  it("ROUND 3: every batch file is a visible queued entry from registration", () => {
    store.registerTelegramBatch(600, { chatId: 7, chatTitle: "Chat" }, [
      { message_id: 1, file_name: "one.mp4", file_size: 100 },
      { message_id: 2, file_name: "two.mp4", file_size: 200 },
      { message_id: 3, file_name: "three.mp4", file_size: 300 },
    ]);
    // Nothing has started, yet all three files exist as queued entries.
    expect(store.getTelegramActiveCount()).toBe(0);
    expect(store.getTelegramTransfers()).toHaveLength(3);
    expect(store.getTelegramTransfers().every((tr) => tr.status === "queued")).toBe(true);
    expect(store.getTelegramTransferCounts()).toMatchObject({
      active: 0, queued: 3, paused: 0, pending: 3, completed: 0, failed: 0, total: 3,
    });

    // A "waiting" engine status keeps the entry queued (never dropped).
    store.handleTelegramBatchFileStatus({ batch_id: 600, message_id: 2, status: "waiting", percent: 0, error: null });
    expect(store.getTelegramTransferCounts()).toMatchObject({ queued: 3, active: 0 });

    // One file starts: counts move queued -> active, total stays stable.
    store.handleTelegramBatchFileStatus({ batch_id: 600, message_id: 1, status: "downloading", percent: 10, error: null });
    expect(store.getTelegramTransferCounts()).toMatchObject({
      active: 1, queued: 2, pending: 3, total: 3,
    });
    expect(store.getTelegramTransfers()[0]).toMatchObject({ fileName: "one.mp4", status: "active" });
  });

  it("ROUND 3: batch aggregate completion sweeps leftover queued files into history as failures", () => {
    store.registerTelegramBatch(700, { chatId: 7, chatTitle: "Chat" }, [
      { message_id: 1, file_name: "one.mp4", file_size: 100 },
      { message_id: 2, file_name: "lost.mp4", file_size: 200 },
    ]);
    store.handleTelegramBatchFileStatus({ batch_id: 700, message_id: 1, status: "done", percent: 100, error: null });
    // File 2 never reports; the aggregate completion must not leave it queued.
    store.handleTelegramGenericComplete({
      id: 700, title: "Chat", platform: "telegram", success: false,
      error: "network died", file_path: null, file_size_bytes: null, file_count: 2,
    });
    expect(store.getTelegramTransferCounts()).toMatchObject({ pending: 0, completed: 1, failed: 1, total: 2 });
    expect(store.getTelegramTransferHistory().find((h) => h.fileName === "lost.mp4"))
      .toMatchObject({ status: "error", error: "network died" });
  });

  it("ROUND 3: pause/resume round-trips through the store and progress cannot resurrect a paused transfer", () => {
    store.startTelegramTransfer({ id: 88, fileName: "big.mkv", sizeBytes: 1000, messageId: 5 });
    store.updateTelegramProgress(88, 40);
    const key = store.getTelegramTransfers()[0]!.key;

    store.setTelegramTransferPaused(key, true);
    expect(store.getTelegramTransfers()[0]).toMatchObject({ status: "paused", percent: 40, speed: 0 });
    expect(store.getTelegramTransferCounts()).toMatchObject({ active: 0, paused: 1, pending: 1 });
    // The main Downloads mirror is paused too, so Resume can live there.
    expect(downloads.getDownloads().get(88)?.status).toBe("paused");

    store.updateTelegramProgress(88, 55);
    expect(store.getTelegramTransfers()[0]).toMatchObject({ status: "paused", percent: 55 });

    store.setTelegramTransferPaused(key, false);
    expect(store.getTelegramTransfers()[0]).toMatchObject({ status: "active", percent: 55 });
    expect(store.getTelegramTransferCounts()).toMatchObject({ active: 1, paused: 0 });
  });

  it("ROUND 3: a queued batch file paused before starting resumes back to queued; engine 'paused' status is honoured", () => {
    store.registerTelegramBatch(800, { chatId: 7, chatTitle: "Chat" }, [
      { message_id: 1, file_name: "one.mp4", file_size: 100 },
    ]);
    const key = store.getTelegramTransfers()[0]!.key;
    store.setTelegramTransferPaused(key, true);
    expect(store.getTelegramTransfers()[0]!.status).toBe("paused");
    store.setTelegramTransferPaused(key, false);
    expect(store.getTelegramTransfers()[0]!.status).toBe("queued");

    store.handleTelegramBatchFileStatus({ batch_id: 800, message_id: 1, status: "paused", percent: 0, error: null });
    expect(store.getTelegramTransfers()[0]!.status).toBe("paused");
    store.handleTelegramBatchFileStatus({ batch_id: 800, message_id: 1, status: "downloading", percent: 5, error: null });
    expect(store.getTelegramTransfers()[0]!.status).toBe("active");
  });

  it("ROUND 3: pause all / resume all move every pending transfer together", () => {
    store.startTelegramTransfer({ id: 91, fileName: "a.mp4", sizeBytes: 10 });
    store.registerTelegramBatch(900, { chatId: 1, chatTitle: "C" }, [
      { message_id: 1, file_name: "b.mp4", file_size: 10 },
      { message_id: 2, file_name: "c.mp4", file_size: 10 },
    ]);
    store.pauseAllTelegramTransfers();
    expect(store.getTelegramTransferCounts()).toMatchObject({ active: 0, queued: 0, paused: 3, pending: 3 });
    store.resumeAllTelegramTransfers();
    expect(store.getTelegramTransferCounts()).toMatchObject({ active: 1, queued: 2, paused: 0, pending: 3 });
  });

  it("ROUND 3: AUTH_BYTES_INVALID failures raise the session-broken surface", () => {
    expect(store.isTelegramSessionError("AUTH_BYTES_INVALID: bad auth bytes")).toBe(true);
    // The plugin wraps session failures as "session_needs_relogin: <reason>"
    // so the kind survives its string-only error/event channels.
    expect(store.isTelegramSessionError("session_needs_relogin: AUTH_BYTES_INVALID")).toBe(true);
    expect(store.isTelegramSessionError("network timeout")).toBe(false);
    expect(store.isTelegramSessionError(null)).toBe(false);
    expect(store.getTelegramSessionBroken()).toBe(false);

    store.startTelegramTransfer({ id: 95, fileName: "x.mp4", sizeBytes: 10 });
    store.handleTelegramGenericComplete({
      id: 95, title: "x.mp4", platform: "telegram", success: false,
      error: "AUTH_BYTES_INVALID", file_path: null, file_size_bytes: 10, file_count: 1,
    });
    expect(store.getTelegramSessionBroken()).toBe(true);
    expect(store.getTelegramSessionError()).toBe("AUTH_BYTES_INVALID");

    store.clearTelegramSessionBroken();
    expect(store.getTelegramSessionBroken()).toBe(false);

    // A plain failure must NOT raise it.
    store.startTelegramTransfer({ id: 96, fileName: "y.mp4", sizeBytes: 10 });
    store.handleTelegramGenericComplete({
      id: 96, title: "y.mp4", platform: "telegram", success: false,
      error: "file reference expired", file_path: null, file_size_bytes: 10, file_count: 1,
    });
    expect(store.getTelegramSessionBroken()).toBe(false);
  });

  it("ROUND 3: one uniform per-file list + batch grouping for the panel", () => {
    store.startTelegramTransfer({ id: 111, fileName: "single.mp4", sizeBytes: 10 });
    store.registerTelegramBatch(1000, { chatId: 3, chatTitle: "Batch Chat" }, [
      { message_id: 1, file_name: "p1.jpg", file_size: 10 },
      { message_id: 2, file_name: "p2.jpg", file_size: 10 },
    ]);
    const items = store.getTelegramTransferItems();
    expect(items).toHaveLength(3);
    expect(items.map((i) => i.fileName).sort()).toEqual(["p1.jpg", "p2.jpg", "single.mp4"]);

    const groups = store.groupTelegramTransfers(items);
    const batch = groups.find((g) => g.batchId === 1000);
    expect(batch?.items).toHaveLength(2);
    expect(batch?.chatTitle).toBe("Batch Chat");
    const singles = groups.filter((g) => g.batchId === undefined);
    expect(singles).toHaveLength(1);
    expect(singles[0]!.items[0]!.fileName).toBe("single.mp4");
  });
  it("ROUND 7: batch files are individual Downloads citizens with true tabs", () => {
    store.registerTelegramBatch(1100, { chatId: 7, chatTitle: "Chat" }, [
      { message_id: 1, file_name: "one.mp4", file_size: 100 },
      { message_id: 2, file_name: "two.mp4", file_size: 200 },
      { message_id: 3, file_name: "three.mp4", file_size: 300 },
    ]);
    const byName = () =>
      new Map(
        [...downloads.getDownloads().values()]
          .filter((i) => i.kind === "generic" && i.platform === "telegram")
          .map((i) => [i.name, i]),
      );
    expect([...byName().values()].map((i) => i.status)).toEqual([
      "queued", "queued", "queued",
    ]);
    // Queue sync must not wipe external citizens.
    downloads.syncQueueState([]);
    expect(byName().size).toBe(3);

    store.handleTelegramBatchFileStatus({
      batch_id: 1100, message_id: 1, status: "downloading", percent: 19, error: null,
      transfer_key: "1100:1", file_name: "one.mp4", file_size: 100,
    });
    expect(byName().get("one.mp4")?.status).toBe("downloading");
    expect(byName().get("one.mp4")?.percent).toBe(19);
    expect(byName().get("two.mp4")?.status).toBe("queued");

    store.handleTelegramBatchFileStatus({
      batch_id: 1100, message_id: 1, status: "done", percent: 100, error: null,
      transfer_key: "1100:1", file_name: "one.mp4", file_size: 100,
      file_path: "/tmp/one.mp4",
    });
    expect(byName().get("one.mp4")?.status).toBe("complete");
    expect(store.getTelegramTransferCounts()).toMatchObject({
      active: 0, queued: 2, completed: 1, pending: 2,
    });
  });

  it("ROUND 7: cancel is permanent — late progress and registration cannot resurrect", () => {
    store.registerTelegramBatch(1200, { chatId: 7, chatTitle: "Chat" }, [
      { message_id: 1, file_name: "one.mp4", file_size: 100 },
      { message_id: 2, file_name: "two.mp4", file_size: 200 },
    ]);
    store.handleTelegramBatchFileStatus({
      batch_id: 1200, message_id: 1, status: "downloading", percent: 30, error: null,
    });
    const cancelled = store.cancelAllTelegramTransfersLocal();
    expect(cancelled.map((t) => t.key).sort()).toEqual(["1200:1", "1200:2"]);
    expect(store.getTelegramTransferCounts()).toMatchObject({
      pending: 0, cancelled: 2, completed: 0, failed: 0,
    });
    const cards = [...downloads.getDownloads().values()].filter(
      (i) => i.kind === "generic" && i.platform === "telegram",
    );
    expect(cards.map((i) => i.status)).toEqual(["cancelled", "cancelled"]);

    // The FIXED6 resurrection paths: late progress, late registration,
    // and a batch aggregate completion.
    store.handleTelegramBatchFileStatus({
      batch_id: 1200, message_id: 1, status: "downloading", percent: 60, error: null,
    });
    store.handleTelegramGenericProgress({
      id: 1200, title: "one.mp4", platform: "telegram", percent: 60,
      transfer_key: "1200:1", batch_id: 1200, message_id: 1, status: "downloading",
    });
    store.registerTelegramBatch(1200, { chatId: 7, chatTitle: "Chat" }, [
      { message_id: 1, file_name: "one.mp4", file_size: 100 },
    ]);
    store.handleTelegramGenericComplete({
      id: 1200, title: "Chat", platform: "telegram", success: false,
      error: "batch cancelled", file_path: null, file_size_bytes: null,
      file_count: 2, aggregate: true, status: "cancelled",
    });
    expect(store.getTelegramTransferCounts()).toMatchObject({ pending: 0, cancelled: 2 });
    expect(
      [...downloads.getDownloads().values()].filter(
        (i) => i.kind === "generic" && i.platform === "telegram" && i.status !== "cancelled",
      ),
    ).toHaveLength(0);

    // Explicit restore (Undo) is the only way back.
    const restored = store.restoreTelegramTransferLocal("1200:1");
    expect(restored?.status).toBe("queued");
    expect(store.getTelegramTransferCounts()).toMatchObject({ queued: 1, cancelled: 1 });
  });

  it("ROUND 7: early batch event before registration creates the right citizen", () => {
    store.handleTelegramBatchFileStatus({
      batch_id: 1300, message_id: 9, status: "downloading", percent: 42, error: null,
      transfer_key: "1300:9", file_name: "early.mp4", file_size: 1000,
      chat_id: 7, chat_title: "Chat",
    });
    expect(store.getTelegramTransfers()).toHaveLength(1);
    expect(store.getTelegramTransfers()[0]).toMatchObject({
      fileName: "early.mp4", status: "active", percent: 42, chatTitle: "Chat",
    });
    const card = [...downloads.getDownloads().values()].find(
      (i) => i.kind === "generic" && i.platform === "telegram",
    );
    expect(card?.status).toBe("downloading");
    expect(card?.kind === "generic" ? card.externalKey : null).toBe("1300:9");
    // Registration afterwards enriches, never duplicates or resets.
    store.registerTelegramBatch(1300, { chatId: 7, chatTitle: "Chat" }, [
      { message_id: 9, file_name: "early.mp4", file_size: 1000 },
      { message_id: 10, file_name: "later.mp4", file_size: 500 },
    ]);
    expect(store.getTelegramTransferCounts()).toMatchObject({ active: 1, queued: 1, pending: 2 });
  });

  it("ROUND 7: cancelled history survives as cancelled, not done", () => {
    store.startTelegramTransfer({ id: 1400, fileName: "x.mp4", sizeBytes: 10 });
    store.cancelTelegramTransferLocal("1400");
    const parsed = JSON.parse(storageData.get("tg-transfer-history")!);
    expect(parsed[0]).toMatchObject({ fileName: "x.mp4", status: "cancelled" });
    expect(downloads.getDownloads().get(1400)?.status).toBe("cancelled");
  });

});
