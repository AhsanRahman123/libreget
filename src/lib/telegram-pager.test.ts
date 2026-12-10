import { describe, expect, it } from "vitest";
import {
  clampPage,
  loadTelegramView,
  pagerEntries,
  parsePageInput,
  sanitizeTelegramView,
  saveTelegramView,
  sortDirectionArrow,
  sortSpecFromLegacy,
  toggleTelegramSort,
  totalPagesFor,
} from "./telegram-pager";
import { sortTelegramMediaSpec } from "./telegram-bridge";

describe("pager math (round 8)", () => {
  it("total pages from the true total", () => {
    expect(totalPagesFor(0, 100)).toBe(1);
    expect(totalPagesFor(135, 100)).toBe(2);
    expect(totalPagesFor(4700, 100)).toBe(47);
    expect(totalPagesFor(4701, 100)).toBe(48);
  });

  it("clamps pages into range", () => {
    expect(clampPage(0, 47)).toBe(1);
    expect(clampPage(99, 47)).toBe(47);
    expect(clampPage(3, 47)).toBe(3);
    expect(clampPage(Number.NaN, 47)).toBe(1);
  });

  it("type-a-page parses and clamps, rejects junk", () => {
    expect(parsePageInput("42", 47)).toBe(42);
    expect(parsePageInput(" 99 ", 47)).toBe(47);
    expect(parsePageInput("0", 47)).toBeNull();
    expect(parsePageInput("abc", 47)).toBeNull();
    expect(parsePageInput("", 47)).toBeNull();
  });

  it("page strip with ellipsis (Pranto's website pager)", () => {
    expect(pagerEntries(1, 1)).toEqual([1]);
    expect(pagerEntries(3, 5)).toEqual([1, 2, 3, 4, 5]);
    expect(pagerEntries(3, 47)).toEqual([1, 2, 3, 4, "ellipsis", 46, 47]);
    expect(pagerEntries(42, 47)).toEqual([1, 2, "ellipsis", 41, 42, 43, "ellipsis", 46, 47]);
    expect(pagerEntries(47, 47)).toEqual([1, 2, "ellipsis", 46, 47]);
    expect(pagerEntries(1, 47)).toEqual([1, 2, "ellipsis", 46, 47]);
  });
});

describe("two-way sort (round 8)", () => {
  it("clicking the active key flips direction, another key selects it", () => {
    let spec: import("./telegram-pager").TelegramSortSpec = { key: "date", dir: "desc" };
    spec = toggleTelegramSort(spec, "date");
    expect(spec).toEqual({ key: "date", dir: "asc" });
    spec = toggleTelegramSort(spec, "size");
    expect(spec).toEqual({ key: "size", dir: "desc" });
    spec = toggleTelegramSort(spec, "size");
    expect(spec).toEqual({ key: "size", dir: "asc" });
    spec = toggleTelegramSort(spec, "name");
    expect(spec).toEqual({ key: "name", dir: "asc" });
    spec = toggleTelegramSort(spec, "name");
    expect(spec).toEqual({ key: "name", dir: "desc" });
  });

  it("direction arrow only on the active key", () => {
    const spec = { key: "size", dir: "asc" } as const;
    expect(sortDirectionArrow(spec, "size")).toBe("↑");
    expect(sortDirectionArrow(spec, "date")).toBe("");
    expect(sortDirectionArrow({ key: "size", dir: "desc" }, "size")).toBe("↓");
  });

  it("legacy sort names map to specs", () => {
    expect(sortSpecFromLegacy("newest")).toEqual({ key: "date", dir: "desc" });
    expect(sortSpecFromLegacy("oldest")).toEqual({ key: "date", dir: "asc" });
    expect(sortSpecFromLegacy("size")).toEqual({ key: "size", dir: "desc" });
    expect(sortSpecFromLegacy(null)).toEqual({ key: "date", dir: "desc" });
  });

  it("sorts both directions for every key", () => {
    const items = [
      { file_name: "b.mp4", file_size: 30, date: 300, message_id: 3 },
      { file_name: "a.mp4", file_size: 10, date: 100, message_id: 1 },
      { file_name: "c.mp4", file_size: 20, date: 200, message_id: 2 },
    ];
    const ids = (key: "date" | "name" | "size", dir: "asc" | "desc") =>
      sortTelegramMediaSpec(items, { key, dir }).map((i) => i.message_id);
    expect(ids("date", "desc")).toEqual([3, 2, 1]);
    expect(ids("date", "asc")).toEqual([1, 2, 3]);
    expect(ids("name", "asc")).toEqual([1, 3, 2]);
    expect(ids("name", "desc")).toEqual([2, 3, 1]);
    expect(ids("size", "desc")).toEqual([3, 2, 1]);
    expect(ids("size", "asc")).toEqual([1, 2, 3]);
  });
});

describe("remembered view state (round 8)", () => {
  it("round-trips channel/tab/page/sort/scroll through storage", () => {
    const data = new Map<string, string>();
    const storage = {
      getItem: (k: string) => data.get(k) ?? null,
      setItem: (k: string, v: string) => void data.set(k, v),
    };
    saveTelegramView(
      {
        chat: { id: 42, title: "TeleDrive", chat_type: "channel" },
        filter: "audio",
        page: 3,
        sort: { key: "size", dir: "asc" },
        scrollTop: 1234,
        chatViewMode: "drive",
        mediaSearch: "",
      },
      storage,
    );
    expect(loadTelegramView(storage)).toEqual({
      chat: { id: 42, title: "TeleDrive", chat_type: "channel" },
      filter: "audio",
      page: 3,
      sort: { key: "size", dir: "asc" },
      scrollTop: 1234,
      chatViewMode: "drive",
      mediaSearch: "",
    });
  });

  it("sanitizes junk back to defaults", () => {
    expect(sanitizeTelegramView(null).chat).toBeNull();
    expect(sanitizeTelegramView({ page: -5, sort: { key: "nope", dir: "up" } })).toMatchObject({
      page: 1,
      sort: { key: "date", dir: "desc" },
    });
    expect(loadTelegramView({ getItem: () => "{broken" }).filter).toBe("all");
  });
});
