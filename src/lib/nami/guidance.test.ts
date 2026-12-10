import { describe, expect, it } from "vitest";
import {
  cleanNamiStoredPath,
  historyFolderPath,
  isPartialResult,
  partialReasonAdvisesWait,
  partialReasonMessage,
  sortHistoryRecords,
} from "./guidance";
import type { NamiMediaRecord } from "$lib/api/nami";

describe("partial reason guidance", () => {
  it("translates every known reason to plain language", () => {
    expect(partialReasonMessage("rate-limit")).toContain("site slowed the app down");
    expect(partialReasonMessage("timeout")).toBe("the connection timed out");
    expect(partialReasonMessage("aborted-early")).toBe("the run stopped early");
    expect(partialReasonMessage("engine-error")).toBe("the download engine reported an error");
    expect(partialReasonMessage(null)).toBeNull();
    expect(partialReasonMessage("something-else")).toBeNull();
  });

  it("advises waiting only for rate limits", () => {
    expect(partialReasonAdvisesWait("rate-limit")).toBe(true);
    expect(partialReasonAdvisesWait("timeout")).toBe(false);
    expect(partialReasonAdvisesWait(null)).toBe(false);
  });

  it("detects partial results from either flag", () => {
    expect(isPartialResult({ partial: true })).toBe(true);
    expect(isPartialResult({ resume_recommended: true })).toBe(true);
    expect(isPartialResult({ partial: false, resume_recommended: false })).toBe(false);
    expect(isPartialResult({})).toBe(false);
  });
});

describe("history path repair", () => {
  it("keeps clean absolute paths unchanged", () => {
    expect(cleanNamiStoredPath("/downloads/Nami/TikTok/creator/video.mp4")).toBe(
      "/downloads/Nami/TikTok/creator/video.mp4",
    );
  });

  it("repairs the quoted-absolute-path corruption", () => {
    const corrupted = 'C:\\Users\\x\\Downloads\\Nami\\Instagram\\creator\\photos\\"C:\\Users\\x\\Downloads\\Nami\\Instagram\\creator\\photos\\file.jpg';
    expect(cleanNamiStoredPath(corrupted)).toBe(
      "C:\\Users\\x\\Downloads\\Nami\\Instagram\\creator\\photos\\file.jpg",
    );
  });

  it("derives the containing folder from the record path itself", () => {
    expect(historyFolderPath("/downloads/Nami/TikTok/creator/video.mp4")).toBe(
      "/downloads/Nami/TikTok/creator",
    );
    expect(historyFolderPath('C:\\dl\\photos\\"C:\\dl\\photos\\a.jpg')).toBe("C:\\dl\\photos");
  });
});

function rec(partial: Partial<NamiMediaRecord>): NamiMediaRecord {
  return {
    id: "id",
    platform: "tiktok",
    post_id: "1",
    url: "https://example.com/1",
    file_path: "/dl/file.mp4",
    downloaded_at: 0,
    ...partial,
  };
}

describe("sortHistoryRecords", () => {
  const records = [
    rec({ id: "a", author: "zeta", platform: "tiktok", file_size: 100, downloaded_at: 10 }),
    rec({ id: "b", author: "Alpha", platform: "instagram", file_size: 500, downloaded_at: 30 }),
    rec({ id: "c", author: null, platform: "x", file_size: null, downloaded_at: 20, file_path: "/dl/mid.mp4" }),
  ];
  const ids = (list: NamiMediaRecord[]) => list.map((r) => r.id);

  it("sorts newest and oldest by downloaded_at", () => {
    expect(ids(sortHistoryRecords(records, "newest"))).toEqual(["b", "c", "a"]);
    expect(ids(sortHistoryRecords(records, "oldest"))).toEqual(["a", "c", "b"]);
  });

  it("sorts by name using author, falling back to filename", () => {
    expect(ids(sortHistoryRecords(records, "name"))).toEqual(["b", "c", "a"]);
  });

  it("sorts by size largest-first with unknown sizes last", () => {
    expect(ids(sortHistoryRecords(records, "size"))).toEqual(["b", "a", "c"]);
  });

  it("sorts by platform alphabetically", () => {
    expect(ids(sortHistoryRecords(records, "platform"))).toEqual(["b", "a", "c"]);
  });

  it("every key sorts both ways (round 8 direction toggle)", () => {
    expect(ids(sortHistoryRecords(records, "size", "asc"))).toEqual(["c", "a", "b"]);
    expect(ids(sortHistoryRecords(records, "name", "desc"))).toEqual(["a", "c", "b"]);
    expect(ids(sortHistoryRecords(records, "newest", "asc"))).toEqual(["a", "c", "b"]);
    expect(ids(sortHistoryRecords(records, "platform", "desc"))).toEqual(["c", "a", "b"]);
  });

  it("does not mutate the input array", () => {
    const before = ids(records);
    sortHistoryRecords(records, "size");
    expect(ids(records)).toEqual(before);
  });
});
