import { describe, expect, it } from "vitest";
import {
  clearScopeForFilter,
  countForClearScope,
  recencyTimestamp,
  sortDownloads,
  type SortableDownload,
} from "./download-sort";

const item = (partial: Partial<SortableDownload> & { id: number }): SortableDownload => ({
  name: `item-${partial.id}`,
  ...partial,
});

describe("recencyTimestamp fallback", () => {
  it("prefers lastUpdateAt, then completedAt/finishedAt, then startedAt, then id", () => {
    expect(recencyTimestamp(item({ id: 1, lastUpdateAt: 500, completedAt: 400, startedAt: 300 }))).toBe(500);
    expect(recencyTimestamp(item({ id: 1, completedAt: 400, startedAt: 300 }))).toBe(400);
    expect(recencyTimestamp(item({ id: 1, finishedAt: 350, startedAt: 300 }))).toBe(350);
    expect(recencyTimestamp(item({ id: 1, startedAt: 300 }))).toBe(300);
    expect(recencyTimestamp(item({ id: 7 }))).toBe(7);
  });

  it("ignores zero/missing timestamps (restored items)", () => {
    expect(recencyTimestamp(item({ id: 3, lastUpdateAt: 0, startedAt: 900 }))).toBe(900);
  });
});

describe("sortDownloads", () => {
  const items = [
    item({ id: 1, name: "bravo", platform: "youtube", totalBytes: 300, lastUpdateAt: 100 }),
    item({ id: 2, name: "alpha", platform: "vimeo", totalBytes: 900, lastUpdateAt: 300 }),
    // Restored item: no lastUpdateAt, finished earlier than id 2 by startedAt.
    item({ id: 3, name: "charlie", platform: "youtube", totalBytes: 100, startedAt: 200 }),
  ];

  it("newest-first is truly newest-first even for restored items", () => {
    expect(sortDownloads(items, "newest").map((i) => i.id)).toEqual([2, 3, 1]);
    expect(sortDownloads(items, "oldest").map((i) => i.id)).toEqual([1, 3, 2]);
  });

  it("sorts by name, size and platform", () => {
    expect(sortDownloads(items, "name").map((i) => i.id)).toEqual([2, 1, 3]);
    expect(sortDownloads(items, "size").map((i) => i.id)).toEqual([2, 1, 3]);
    expect(sortDownloads(items, "platform").map((i) => i.id)).toEqual([2, 3, 1]);
  });

  it("does not mutate the input", () => {
    const copy = [...items];
    sortDownloads(items, "name");
    expect(items).toEqual(copy);
  });
});

describe("clear scope (ITEM 13)", () => {
  it("maps the active filter to the backend scope", () => {
    expect(clearScopeForFilter("failed")).toBe("failed");
    expect(clearScopeForFilter("completed")).toBe("completed");
    expect(clearScopeForFilter("all")).toBe("all");
    expect(clearScopeForFilter("active")).toBe("all");
    expect(clearScopeForFilter("queued")).toBe("all");
  });

  it("counts exactly what each scope removes; cancelled is not failed", () => {
    const list = [
      { status: "complete" },
      { status: "complete" },
      { status: "error" },
      { status: "cancelled" },
      { status: "downloading" },
    ];
    expect(countForClearScope(list, "completed")).toBe(2);
    expect(countForClearScope(list, "failed")).toBe(1);
    expect(countForClearScope(list, "all")).toBe(4);
  });
});
