import { describe, expect, it } from "vitest";
import {
  DOWNLOAD_LOG_PAGE_SIZE,
  downloadLogEntryMeta,
  downloadLogExportFilename,
  formatLogTime,
  hasMoreLogEntries,
  logTimestampToDate,
  resolveLogUsername,
  truncateMiddle,
} from "./download-log";
import type { DownloadLogEntry } from "$lib/api/nami";

describe("resolveLogUsername", () => {
  it("uses the saved username, stripping a leading @", () => {
    expect(resolveLogUsername({ username: "@creator", url: "https://x.com/other" })).toBe("creator");
  });

  it("derives the username from the URL when none is saved", () => {
    expect(
      resolveLogUsername({ username: undefined, url: "https://www.tiktok.com/@t1sfye" }),
    ).toBe("t1sfye");
    expect(
      resolveLogUsername({ username: "  ", url: "https://www.instagram.com/some.one/" }),
    ).toBe("some.one");
  });

  it("returns empty when the username cannot be told", () => {
    expect(resolveLogUsername({ username: undefined, url: "not a profile" })).toBe("");
  });
});

describe("logTimestampToDate / formatLogTime", () => {
  it("reads Unix seconds", () => {
    expect(logTimestampToDate(1765500000)?.getTime()).toBe(1765500000 * 1000);
  });

  it("reads an oversized value as milliseconds instead of year 50000", () => {
    expect(logTimestampToDate(1765500000000)?.getTime()).toBe(1765500000000);
  });

  it("treats null, zero and invalid as never, not epoch", () => {
    expect(logTimestampToDate(null)).toBeNull();
    expect(logTimestampToDate(undefined)).toBeNull();
    expect(logTimestampToDate(0)).toBeNull();
    expect(logTimestampToDate(Number.NaN)).toBeNull();
    expect(formatLogTime(null)).toBeNull();
  });

  it("formats a real timestamp", () => {
    expect(formatLogTime(1765500000, "en-US")).toContain("2025");
  });
});

describe("truncateMiddle", () => {
  it("leaves short values untouched", () => {
    expect(truncateMiddle("abc123")).toBe("abc123");
  });

  it("keeps both ends of a long ID within the limit", () => {
    const id = "7293847561029384756_creator_video_original_1080p";
    const out = truncateMiddle(id, 42);
    expect(out.length).toBe(42);
    expect(out.startsWith(id.slice(0, 10))).toBe(true);
    expect(out.endsWith(id.slice(-10))).toBe(true);
    expect(out).toContain("…");
  });
});

describe("downloadLogEntryMeta", () => {
  const base: DownloadLogEntry = {
    mediaId: "123",
    platform: "tiktok",
    profile: "creator",
    mediaKind: "video",
    format: "mp4",
    quality: "1080p",
    downloadedAt: 1765500000,
    status: "downloaded",
    source: "pull",
  };

  it("joins the parts that exist", () => {
    expect(downloadLogEntryMeta(base)).toBe("video · mp4 · 1080p · downloaded · pull");
  });

  it("skips empty/null parts and repeats without stray separators", () => {
    expect(
      downloadLogEntryMeta({ ...base, format: null, quality: " ", status: "video", source: "" }),
    ).toBe("video");
  });
});

describe("hasMoreLogEntries", () => {
  it("is true while the total says more remain and pages come back full", () => {
    expect(hasMoreLogEntries(50, 120, DOWNLOAD_LOG_PAGE_SIZE)).toBe(true);
  });

  it("is false once everything is loaded", () => {
    expect(hasMoreLogEntries(120, 120, DOWNLOAD_LOG_PAGE_SIZE)).toBe(false);
  });

  it("is false after a short page even if the total claims more", () => {
    expect(hasMoreLogEntries(73, 120, 23)).toBe(false);
  });

  it("falls back to page fullness when the total is unknown", () => {
    expect(hasMoreLogEntries(50, null, DOWNLOAD_LOG_PAGE_SIZE)).toBe(true);
    expect(hasMoreLogEntries(50, undefined, 10)).toBe(false);
  });
});

describe("downloadLogExportFilename", () => {
  it("is a dated json filename", () => {
    expect(downloadLogExportFilename(new Date(2026, 11, 19))).toBe(
      "libreget-download-log-2026-12-19.json",
    );
  });
});
