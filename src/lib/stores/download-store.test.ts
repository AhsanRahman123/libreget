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

describe("undo-restored truth (round 7)", () => {
  const queuedItem = (id: number) => ({ ...queueItem(id), status: { type: "Queued" as const } });

  it("cancel -> restore -> sync/progress shows true running status", () => {
    const id = 930;
    store.syncQueueState([queueItem(id)]);
    store.markGenericCancelled(id);
    expect(store.getDownloads().get(id)?.status).toBe("cancelled");

    // Undo: backend restored it; the page un-latches the returned id.
    store.markGenericRestored(id);
    expect(store.getDownloads().get(id)?.status).toBe("queued");

    store.syncQueueState([queuedItem(id)]);
    expect(store.getDownloads().get(id)?.status).toBe("queued");

    store.upsertGenericProgress(id, "Example video", "youtube", 40, 10, 40, 100, "downloading");
    expect(store.getDownloads().get(id)).toMatchObject({ status: "downloading", percent: 40 });

    store.syncQueueState([{ ...queueItem(id), status: { type: "Complete" as const }, percent: 100 }]);
    expect(store.getDownloads().get(id)?.status).toBe("complete");
  });

  it("restore only un-latches cancelled items", () => {
    const id = 931;
    store.syncQueueState([queueItem(id)]);
    store.markGenericRestored(id);
    expect(store.getDownloads().get(id)?.status).toBe("downloading");
  });

  it("external citizens survive queue syncs and keep their status", () => {
    const id = 932;
    store.registerGenericDownload(id, "clip.mp4", "telegram", null, "Chan", "telegram_media", true, {
      status: "queued",
      externalKey: "batch1:42",
      totalBytes: 1000,
    });
    expect(store.getDownloads().get(id)).toMatchObject({ status: "queued", external: true });

    // A backend queue sync that knows nothing about it must not wipe it.
    store.syncQueueState([queueItem(933)]);
    expect(store.getDownloads().get(id)?.status).toBe("queued");

    store.setGenericStatus(id, "downloading");
    store.upsertGenericProgress(id, "clip.mp4", "telegram", 19, 10, 190, 1000, "downloading");
    expect(store.getDownloads().get(id)).toMatchObject({ status: "downloading", percent: 19 });

    store.setGenericStatus(id, "cancelled");
    // Late progress must not resurrect a cancelled external citizen.
    store.upsertGenericProgress(id, "clip.mp4", "telegram", 50, 10, 500, 1000, "downloading");
    expect(store.getDownloads().get(id)?.status).toBe("cancelled");

    store.removeDownload(id);
  });
});

describe("FIXED11 resume restores the live card", () => {
  it("pause -> resume -> pause is two-way and progress flows after resume", () => {
    const id = 930;
    store.registerGenericDownload(id, "@tylee.2k — tiktok profile", "tiktok", null, "tylee.2k", "image", false, {
      status: "downloading",
      externalKey: "pull-930",
      namiPull: true,
    });
    store.markGenericPaused(id);
    expect(store.getDownloads().get(id)?.status).toBe("paused");
    // Stale progress while paused must not flip the card back.
    store.upsertGenericProgress(id, "@tylee.2k", "tiktok", 66, 0, 0, null, "videos", null, {
      namiPull: true,
      nami: undefined,
    });
    expect(store.getDownloads().get(id)?.status).toBe("paused");

    store.markGenericResumed(id);
    expect(store.getDownloads().get(id)?.status).toBe("downloading");

    store.markGenericPaused(id);
    expect(store.getDownloads().get(id)?.status).toBe("paused");
    // The old resume path (markGenericRestored) also un-pauses now.
    store.markGenericRestored(id);
    expect(store.getDownloads().get(id)?.status).toBe("downloading");
    store.removeDownload(id);
  });

  it("sync snapshot keeps externalKey and derives pull percent from files, not backend percent", () => {
    const id = 931;
    store.registerGenericDownload(id, "@rrr54964 — tiktok profile", "tiktok", null, null, "image", false, {
      status: "paused",
      externalKey: "pull-931",
      namiPull: true,
    });
    store.syncQueueState([
      {
        ...queueItem(id),
        status: { type: "Paused" as const },
        percent: 66,
        nami_pull: true,
        countingState: "verified",
        postsTotal: 138,
        filesTotal: 140,
        filesDownloaded: 2,
      } as never,
    ]);
    const item = store.getDownloads().get(id);
    expect(item?.status).toBe("paused");
    expect(item?.percent).toBeCloseTo((2 / 140) * 100, 5);
    expect(item?.kind === "generic" ? item.externalKey : null).toBe("pull-931");
    store.markGenericResumed(id);
    expect(store.getDownloads().get(id)?.status).toBe("downloading");
    store.removeDownload(id);
  });
});

describe("FIXED11 trash clears finished only, with Undo", () => {
  it("selection never includes active, paused, queued or seeding", () => {
    const items = [
      { status: "downloading" as const },
      { status: "paused" as const },
      { status: "queued" as const },
      { status: "seeding" as const },
      { status: "complete" as const },
      { status: "error" as const },
      { status: "cancelled" as const },
    ];
    expect(store.selectClearFinished(items, "all").map((i) => i.status)).toEqual([
      "complete",
      "error",
      "cancelled",
    ]);
    expect(store.selectClearFinished(items, "completed")).toHaveLength(1);
    expect(store.selectClearFinished(items, "failed")).toHaveLength(1);
  });

  it("clear removes only finished, snapshot restores them, snapshot cannot resurrect before Undo", () => {
    const mk = (id: number, status: string) =>
      ({ ...queueItem(id), status: { type: status } }) as never;
    store.syncQueueState([
      mk(940, "Active"),
      mk(941, "Paused"),
      mk(942, "Queued"),
      mk(943, "Complete"),
      mk(944, "Error"),
    ]);
    const removed = store.clearFinished("all");
    expect(removed.map((i) => i.id).sort()).toEqual([943, 944]);
    expect([...store.getDownloads().keys()].sort()).toEqual([940, 941, 942]);

    // A lagging backend snapshot still carrying the cleared cards
    // must not bring them back before Undo is pressed.
    store.syncQueueState([mk(940, "Active"), mk(941, "Paused"), mk(942, "Queued"), mk(943, "Complete"), mk(944, "Error")]);
    expect(store.getDownloads().has(943)).toBe(false);
    expect(store.getDownloads().has(944)).toBe(false);

    expect(store.restoreClearedDownloads(removed)).toBe(2);
    expect(store.getDownloads().get(943)?.status).toBe("complete");
    expect(store.getDownloads().get(944)?.status).toBe("error");
    // Restored cards survive a queue snapshot that no longer holds them.
    store.syncQueueState([mk(940, "Active"), mk(941, "Paused"), mk(942, "Queued")]);
    expect(store.getDownloads().has(943)).toBe(true);
    store.removeDownload(943);
    store.removeDownload(944);
  });
});
