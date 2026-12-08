import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";

type DownloadStore = typeof import("./download-store.svelte");

let store: DownloadStore;

const queueItem = (id: number) => ({
  id,
  url: "https://example.com/video",
  platform: "youtube",
  title: "Example video",
  status: { type: "Active" as const },
  percent: 0,
  speed_bytes_per_sec: 0,
  downloaded_bytes: 0,
  total_bytes: 100,
  file_path: null,
  file_size_bytes: null,
  file_count: null,
  thumbnail_url: null,
});

beforeAll(async () => {
  vi.stubGlobal("$state", <T>(value: T) => value);
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
    callback(0);
    return 0;
  });
  store = await import("./download-store.svelte");
});

afterEach(() => {
  store.syncQueueState([]);
});

afterAll(() => {
  vi.unstubAllGlobals();
});

describe("cancelled status (ITEM 13)", () => {
  const cancelledItem = (id: number) => ({ ...queueItem(id), status: { type: "Cancelled" as const } });
  const errorItem = (id: number) => ({
    ...queueItem(id),
    status: { type: "Error" as const, data: { message: "boom" } },
  });

  it("maps the backend Cancelled status to frontend 'cancelled'", () => {
    const id = 910;
    store.syncQueueState([cancelledItem(id)]);
    expect(store.getDownloads().get(id)?.status).toBe("cancelled");
    expect(store.getCounts().finished).toBe(1);
  });

  it("cancelled is terminal: a stale Error event never flips it", () => {
    const id = 911;
    store.syncQueueState([queueItem(id)]);
    store.markGenericCancelled(id);
    expect(store.getDownloads().get(id)?.status).toBe("cancelled");

    store.syncQueueState([errorItem(id)]);
    expect(store.getDownloads().get(id)?.status).toBe("cancelled");
    expect(store.getDownloads().get(id)?.error).toBeUndefined();

    store.upsertGenericProgress(id, "Example video", "youtube", 80, 10, 80, 100, "downloading");
    expect(store.getDownloads().get(id)?.status).toBe("cancelled");

    store.markGenericComplete(id, false, "late error");
    expect(store.getDownloads().get(id)?.status).toBe("cancelled");
  });

  it("optimistic pause updates the local item immediately", () => {
    const id = 912;
    store.syncQueueState([queueItem(id)]);
    store.markGenericPaused(id);
    expect(store.getDownloads().get(id)?.status).toBe("paused");
  });

  it("clearFinished honours scope; cancelled is not failed", () => {
    store.syncQueueState([
      { ...queueItem(920), status: { type: "Complete" as const } },
      errorItem(921),
      cancelledItem(922),
    ]);
    store.clearFinished("failed");
    expect(store.getDownloads().has(921)).toBe(false);
    expect(store.getDownloads().has(920)).toBe(true);
    expect(store.getDownloads().has(922)).toBe(true);
    store.clearFinished("completed");
    expect(store.getDownloads().has(920)).toBe(false);
    expect(store.getDownloads().has(922)).toBe(true);
    store.clearFinished("all");
    expect(store.getDownloads().has(922)).toBe(false);
  });
});

describe("generic download progress", () => {
  it("does not recreate an item removed by an authoritative queue update", () => {
    const id = 901;
    store.syncQueueState([queueItem(id)]);
    store.syncQueueState([]);

    store.upsertGenericProgress(id, "Example video", "youtube", 50, 10, 50, 100, "downloading");

    expect(store.getDownloads().has(id)).toBe(false);
  });

  it("accepts progress again after the queue restores the same item", () => {
    const id = 902;
    store.syncQueueState([queueItem(id)]);
    store.syncQueueState([]);
    store.syncQueueState([queueItem(id)]);

    store.upsertGenericProgress(id, "Example video", "youtube", 50, 10, 50, 100, "downloading");

    expect(store.getDownloads().get(id)).toMatchObject({
      kind: "generic",
      percent: 50,
      downloadedBytes: 50,
      status: "downloading",
    });
  });
});
