import { describe, expect, it } from "vitest";
import {
  allVisibleSelected,
  anyVisibleSelected,
  bulkTargets,
  deselectAllVisible,
  pruneSelection,
  selectAllVisible,
  toggleSelected,
} from "./download-selection";

describe("download-selection (item 7)", () => {
  it("toggle adds and removes a single id without mutating the input", () => {
    const start = new Set<number>([1]);
    const added = toggleSelected(start, 2);
    expect([...added].sort()).toEqual([1, 2]);
    expect([...start]).toEqual([1]);
    expect([...toggleSelected(added, 1)]).toEqual([2]);
  });

  it("select-all ticks exactly the visible (per-section) ids", () => {
    const sel = selectAllVisible(new Set([99]), [3, 1, 2]);
    expect([...sel].sort((a, b) => a - b)).toEqual([1, 2, 3, 99]);
    const cleared = deselectAllVisible(sel, [1, 2, 3]);
    expect([...cleared]).toEqual([99]);
  });

  it("bulk targets are the ticked ids only, in visible order", () => {
    const sel = new Set([3, 1, 77]);
    // 77 is ticked but not visible (another section) — never a target.
    expect(bulkTargets(sel, [1, 2, 3])).toEqual([1, 3]);
    expect(bulkTargets(new Set(), [1, 2])).toEqual([]);
  });

  it("prune drops ticked ids that left the view (no leak across sections)", () => {
    const sel = new Set([1, 2, 3, 4]);
    expect([...pruneSelection(sel, [2, 4, 9])].sort()).toEqual([2, 4]);
    expect(pruneSelection(sel, []).size).toBe(0);
  });

  it("all/any visible helpers reflect the visible list", () => {
    const sel = new Set([1, 2]);
    expect(allVisibleSelected(sel, [1, 2])).toBe(true);
    expect(allVisibleSelected(sel, [1, 2, 3])).toBe(false);
    expect(allVisibleSelected(sel, [])).toBe(false);
    expect(anyVisibleSelected(sel, [3, 2])).toBe(true);
    expect(anyVisibleSelected(sel, [3])).toBe(false);
  });
});
