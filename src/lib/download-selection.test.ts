import { describe, expect, it } from "vitest";
import {
  allVisibleSelected,
  clickSelection,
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

describe("clickSelection (round 7 card-body selection)", () => {
  const visible = [1, 2, 3, 4, 5];
  const plain = { ctrlOrMeta: false, shift: false };
  const ctrl = { ctrlOrMeta: true, shift: false };
  const shift = { ctrlOrMeta: false, shift: true };
  const ctrlShift = { ctrlOrMeta: true, shift: true };

  it("plain click selects only that card and anchors there", () => {
    const r = clickSelection(new Set([1, 2]), visible, 1, 4, plain);
    expect([...r.selected]).toEqual([4]);
    expect(r.anchorId).toBe(4);
  });

  it("ctrl+click adds/removes without clearing others", () => {
    const added = clickSelection(new Set([1]), visible, 1, 3, ctrl);
    expect([...added.selected].sort()).toEqual([1, 3]);
    expect(added.anchorId).toBe(3);
    const removed = clickSelection(added.selected, visible, 3, 1, ctrl);
    expect([...removed.selected]).toEqual([3]);
  });

  it("shift+click selects the range from the anchor, either direction", () => {
    const fwd = clickSelection(new Set([2]), visible, 2, 5, shift);
    expect([...fwd.selected].sort()).toEqual([2, 3, 4, 5]);
    expect(fwd.anchorId).toBe(2);
    const back = clickSelection(new Set([5]), visible, 5, 2, shift);
    expect([...back.selected].sort()).toEqual([2, 3, 4, 5]);
  });

  it("ctrl+shift+click adds the range to the existing selection", () => {
    const r = clickSelection(new Set([1]), visible, 3, 5, ctrlShift);
    expect([...r.selected].sort()).toEqual([1, 3, 4, 5]);
  });

  it("shift+click with no anchor behaves as a plain click", () => {
    const r = clickSelection(new Set([1]), visible, null, 3, shift);
    expect([...r.selected]).toEqual([3]);
    expect(r.anchorId).toBe(3);
  });

  // Round 8 two-way doors (findings 47/49): click-again unselects,
  // on the plain gesture and on the shortcuts alike.
  it("plain click again on the one selected card unselects it", () => {
    const first = clickSelection(new Set(), visible, null, 3, plain);
    expect([...first.selected]).toEqual([3]);
    const second = clickSelection(first.selected, visible, first.anchorId, 3, plain);
    expect(second.selected.size).toBe(0);
    // And the same door selects it again.
    const third = clickSelection(second.selected, visible, second.anchorId, 3, plain);
    expect([...third.selected]).toEqual([3]);
  });

  it("plain click on one card of a multi-selection narrows, then clears", () => {
    const narrowed = clickSelection(new Set([1, 2, 3]), visible, 1, 2, plain);
    expect([...narrowed.selected]).toEqual([2]);
    const cleared = clickSelection(narrowed.selected, visible, narrowed.anchorId, 2, plain);
    expect(cleared.selected.size).toBe(0);
  });

  it("ctrl+click again unselects without clearing the rest", () => {
    const added = clickSelection(new Set([1]), visible, 1, 3, ctrl);
    expect([...added.selected].sort()).toEqual([1, 3]);
    const removed = clickSelection(added.selected, visible, added.anchorId, 3, ctrl);
    expect([...removed.selected]).toEqual([1]);
  });

  it("ctrl+shift+click again unselects the whole range", () => {
    const added = clickSelection(new Set([1]), visible, 3, 5, ctrlShift);
    expect([...added.selected].sort()).toEqual([1, 3, 4, 5]);
    const removed = clickSelection(added.selected, visible, 3, 5, ctrlShift);
    expect([...removed.selected]).toEqual([1]);
  });
});
