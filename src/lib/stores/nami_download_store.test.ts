import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  pullCreator: vi.fn(),
  retryDownloadCommand: vi.fn(),
  listenToDownloadProgress: vi.fn(),
  generateDownloadId: vi.fn(() => "dl_retry_test"),
  cancelDownload: vi.fn(async () => "ok"),
  dispatchMultiTierDownload: vi.fn(),
  registerGenericDownload: vi.fn(),
  upsertGenericProgress: vi.fn(),
  markGenericComplete: vi.fn(),
  setGenericStatus: vi.fn(),
}));

vi.mock("$lib/api/nami", () => ({
  pullCreator: mocks.pullCreator,
  retryDownloadCommand: mocks.retryDownloadCommand,
  listenToDownloadProgress: mocks.listenToDownloadProgress,
  generateDownloadId: mocks.generateDownloadId,
  cancelDownload: mocks.cancelDownload,
}));

vi.mock("$lib/nami/dispatcher", () => ({
  dispatchMultiTierDownload: mocks.dispatchMultiTierDownload,
}));

vi.mock("$lib/stores/download-store.svelte", () => ({
  registerGenericDownload: mocks.registerGenericDownload,
  upsertGenericProgress: mocks.upsertGenericProgress,
  markGenericComplete: mocks.markGenericComplete,
  setGenericStatus: mocks.setGenericStatus,
}));

type NamiStore = typeof import("./nami_download_store.svelte");

let store: NamiStore;

beforeAll(async () => {
  vi.stubGlobal("$state", <T>(value: T) => value);
  store = await import("./nami_download_store.svelte");
});

afterAll(() => {
  vi.unstubAllGlobals();
});

beforeEach(() => {
  vi.clearAllMocks();
  mocks.generateDownloadId.mockReturnValue("dl_retry_test");
  mocks.listenToDownloadProgress.mockResolvedValue(() => {});
  mocks.retryDownloadCommand.mockRejectedValue(
    new Error("Download cannot be retried"),
  );
});

describe("nami_download_store", () => {
  it("updates draft properties via setDraft without resetting others", () => {
    store.setDraft({ url: "https://instagram.com/test", contentType: "photos" });
    expect(store.getDraft().url).toBe("https://instagram.com/test");
    expect(store.getDraft().contentType).toBe("photos");

    store.setDraft({ selectedProfileUrl: "https://instagram.com/selected" });
    expect(store.getDraft().url).toBe("https://instagram.com/test");
    expect(store.getDraft().selectedProfileUrl).toBe("https://instagram.com/selected");
  });

  it("handles empty draft resets cleanly", () => {
    store.setDraft({ url: "", selectedProfileUrl: null });
    expect(store.getDraft().url).toBe("");
    expect(store.getDraft().selectedProfileUrl).toBeNull();
  });
});

describe("profile-pull retry (round 9: no 'cannot be retried' dead end)", () => {
  it("remembered profile pull restarts via pullCreator with a fresh citizen card", async () => {
    mocks.pullCreator.mockResolvedValue({
      success: true,
      profile_url: "https://www.tiktok.com/@t1sfye",
      platform: "tiktok",
      username: "t1sfye",
      files_downloaded: 56,
      message: "Successfully downloaded 56 files",
      early_exited: false,
      total_unverified: true,
    });
    store.rememberProfilePullRetry(111001, {
      url: "https://www.tiktok.com/@t1sfye",
      platform: "tiktok",
      username: "t1sfye",
    });
    expect(store.hasNamiRetryParams(111001)).toBe(true);

    const how = await store.retryNamiPull(111001);

    expect(how).toBe("restarted");
    // Backend retry (keyed by download_id, not this qId) is not even
    // asked — it only ever produced "Download cannot be retried".
    expect(mocks.retryDownloadCommand).not.toHaveBeenCalled();
    expect(mocks.pullCreator).toHaveBeenCalledWith(
      "https://www.tiktok.com/@t1sfye",
      "tiktok",
      "all",
      undefined,
      "dl_retry_test",
      false,
    );
    // Fresh citizen card registered, finished complete (not Error)
    // even though the total is unverified, carrying the flag.
    expect(mocks.registerGenericDownload).toHaveBeenCalledTimes(1);
    const finish = mocks.markGenericComplete.mock.calls.at(-1);
    expect(finish?.[1]).toBe(true);
    expect(finish?.[4]).toBe(56);
    expect(finish?.[6]?.totalUnverified).toBe(true);
    expect(finish?.[6]?.postsTotal).toBeNull();
    // The new card remembers its own retry params (two-way door).
    const newQId = mocks.registerGenericDownload.mock.calls[0][0] as number;
    expect(store.hasNamiRetryParams(newQId)).toBe(true);
  });

  it("a failing restart lands on the new card instead of throwing", async () => {
    mocks.pullCreator.mockRejectedValue(new Error("network gone"));
    store.rememberProfilePullRetry(111002, {
      url: "https://www.tiktok.com/@someone",
      platform: "tiktok",
      username: "someone",
    });
    await expect(store.retryNamiPull(111002)).resolves.toBe("restarted");
    const finish = mocks.markGenericComplete.mock.calls.at(-1);
    expect(finish?.[1]).toBe(false);
    expect(finish?.[2]).toBe("network gone");
  });

  it("unknown queue id still surfaces the backend error", async () => {
    await expect(store.retryNamiPull(999999)).rejects.toThrow(
      "Download cannot be retried",
    );
  });

  it("download-kind params still fall back to startDownload after backend refusal", async () => {
    mocks.dispatchMultiTierDownload.mockResolvedValue({
      success: false,
      cancelled: false,
      message: "engine failed",
      files_count: 0,
    });
    await store.startDownload(
      "https://instagram.com/creator",
      "/downloads",
      "",
      "all",
      null,
    );
    const qId = mocks.registerGenericDownload.mock.calls.at(-1)?.[0] as number;
    expect(store.hasNamiRetryParams(qId)).toBe(true);

    const how = await store.retryNamiPull(qId);
    expect(how).toBe("restarted");
    expect(mocks.retryDownloadCommand).toHaveBeenCalledWith(qId);
    expect(mocks.dispatchMultiTierDownload).toHaveBeenCalledTimes(2);
  });
});
