import { describe, expect, it } from "vitest";
import {
  availableEntries,
  defaultPlaylistSelection,
  formatDuration,
  identityFromPreview,
  isEntryUnavailable,
  pickerCounts,
  selectAllAvailable,
  sourceKindForLink,
  type PlaylistEntryLike,
} from "./picker-identity";

const entries: PlaylistEntryLike[] = [
  { index: 1, title: "Song A", url: "https://youtu.be/a" },
  { index: 2, title: "[Deleted video]", url: "https://youtu.be/b" },
  { index: 3, title: "Song C", url: "https://youtu.be/c", unavailable: true },
  { index: 4, title: "[Private video]", url: "https://youtu.be/d" },
  { index: 5, title: "Song E", url: "https://youtu.be/e", unavailable: false },
];

describe("isEntryUnavailable (item 17)", () => {
  it("honours the backend flag first", () => {
    expect(isEntryUnavailable(entries[2])).toBe(true);
    expect(isEntryUnavailable(entries[4])).toBe(false);
  });

  it("falls back to placeholder titles when the flag is absent", () => {
    expect(isEntryUnavailable(entries[1])).toBe(true);
    expect(isEntryUnavailable(entries[3])).toBe(true);
    expect(isEntryUnavailable(entries[0])).toBe(false);
  });
});

describe("playlist selection defaults (item 17)", () => {
  it("unavailable entries start unticked", () => {
    expect([...defaultPlaylistSelection(entries)].sort()).toEqual([1, 5]);
  });

  it("select-all ticks only available entries", () => {
    expect([...selectAllAvailable(entries)].sort()).toEqual([1, 5]);
    expect(availableEntries(entries).map((e) => e.index)).toEqual([1, 5]);
  });

  it("selected count excludes unavailable entries from both numbers", () => {
    const counts = pickerCounts(entries, new Set([1, 2, 5]));
    expect(counts).toEqual({ selected: 2, availableTotal: 2 });
  });
});

describe("formatDuration", () => {
  it("formats m:ss and h:mm:ss", () => {
    expect(formatDuration(225)).toBe("3:45");
    expect(formatDuration(3723)).toBe("1:02:03");
    expect(formatDuration(9)).toBe("0:09");
    expect(formatDuration(null)).toBeNull();
    expect(formatDuration(-3)).toBeNull();
  });
});

describe("identityFromPreview (item 14)", () => {
  it("maps a preview payload to an ok identity", () => {
    const id = identityFromPreview({
      url: "https://youtu.be/a",
      title: "Real Title",
      author: "Some Channel",
      thumbnail_url: "https://i.ytimg.com/x.jpg",
      duration_seconds: 187,
    });
    expect(id).toEqual({
      kind: "ok",
      title: "Real Title",
      author: "Some Channel",
      thumbnailUrl: "https://i.ytimg.com/x.jpg",
      durationSeconds: 187,
    });
  });

  it("an empty title is a failed identification, never a bare ok", () => {
    expect(identityFromPreview({ url: "u", title: "  " }).kind).toBe("failed");
  });
});

describe("sourceKindForLink (item 19b)", () => {
  it("classifies playlist, radio and single links", () => {
    expect(sourceKindForLink({ kind: "playlist", isMix: false })).toBe("playlist");
    expect(sourceKindForLink({ kind: "playlist", isMix: true })).toBe("radio");
    expect(sourceKindForLink({ kind: "watch-with-list", isMix: true })).toBe("radio");
    expect(sourceKindForLink({ kind: "watch-with-list", isMix: false })).toBe("playlist");
    expect(sourceKindForLink({ kind: "watch", isMix: false })).toBe("single");
    expect(sourceKindForLink({ kind: "other", isMix: false })).toBe("single");
  });
});
