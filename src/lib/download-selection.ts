/**
 * Manual selection on the Downloads page (round 4, item 7).
 *
 * Pure logic over a Set of download ids, unit-tested in
 * download-selection.test.ts. The page keeps ONE selection set; when the
 * section/filter changes, the page prunes the selection to the newly
 * visible ids (see pruneSelection) so ticks never leak across sections —
 * a bulk action therefore only ever acts on ids the user can see ticked
 * in the section they are looking at.
 */

export function toggleSelected(selected: ReadonlySet<number>, id: number): Set<number> {
  const next = new Set(selected);
  if (next.has(id)) next.delete(id);
  else next.add(id);
  return next;
}

/** Tick every id in the given (currently visible) list. */
export function selectAllVisible(selected: ReadonlySet<number>, visibleIds: readonly number[]): Set<number> {
  const next = new Set(selected);
  for (const id of visibleIds) next.add(id);
  return next;
}

/** Untick every id in the given (currently visible) list. */
export function deselectAllVisible(selected: ReadonlySet<number>, visibleIds: readonly number[]): Set<number> {
  const next = new Set(selected);
  for (const id of visibleIds) next.delete(id);
  return next;
}

/** Drop ticked ids that are not in the visible list (section switch). */
export function pruneSelection(selected: ReadonlySet<number>, visibleIds: readonly number[]): Set<number> {
  const visible = new Set(visibleIds);
  const next = new Set<number>();
  for (const id of selected) if (visible.has(id)) next.add(id);
  return next;
}

/**
 * The ids a bulk action must act on: exactly the ticked ids that are
 * currently visible, in visible (render) order. Nothing else — a bulk
 * action can never touch an item the user is not looking at.
 */
export function bulkTargets(selected: ReadonlySet<number>, visibleIds: readonly number[]): number[] {
  return visibleIds.filter((id) => selected.has(id));
}

export function allVisibleSelected(selected: ReadonlySet<number>, visibleIds: readonly number[]): boolean {
  return visibleIds.length > 0 && visibleIds.every((id) => selected.has(id));
}

export function anyVisibleSelected(selected: ReadonlySet<number>, visibleIds: readonly number[]): boolean {
  return visibleIds.some((id) => selected.has(id));
}

/**
 * Card-body click selection (round 7, Pranto's file-manager spec;
 * round 8 two-way doors): clicking a card's empty space selects like
 * a file manager — plain click selects only that card, Ctrl/Cmd+click
 * adds/removes without clearing the rest, Shift+click selects the
 * whole range between the anchor card and the clicked card,
 * Ctrl+Shift+click adds that range. The anchor is the last
 * plain/Ctrl-clicked card; Shift-clicks leave it where it is,
 * exactly like Explorer/Finder.
 *
 * Two-way doors (finding 47/49): every selecting gesture unselects
 * on repeat. Plain-clicking the one selected card clears the
 * selection; Ctrl+clicking a selected card removes it (shortcut
 * included); Ctrl+Shift+clicking a range that is already fully
 * selected removes that range. A plain click on one card of a
 * multi-selection still narrows to that card first — clicking it
 * once more then clears, so the way back is always the same door.
 */
export function clickSelection(
  selected: ReadonlySet<number>,
  visibleIds: readonly number[],
  anchorId: number | null,
  id: number,
  mods: { ctrlOrMeta: boolean; shift: boolean },
): { selected: Set<number>; anchorId: number | null } {
  if (mods.shift && anchorId !== null && visibleIds.includes(anchorId) && visibleIds.includes(id)) {
    const a = visibleIds.indexOf(anchorId);
    const b = visibleIds.indexOf(id);
    const [lo, hi] = a <= b ? [a, b] : [b, a];
    const range = visibleIds.slice(lo, hi + 1);
    if (mods.ctrlOrMeta && range.every((rid) => selected.has(rid))) {
      // Repeat of the same Ctrl+Shift gesture: unselect the range.
      const next = new Set(selected);
      for (const rid of range) next.delete(rid);
      return { selected: next, anchorId };
    }
    const next = mods.ctrlOrMeta ? new Set(selected) : new Set<number>();
    for (const rid of range) next.add(rid);
    return { selected: next, anchorId };
  }
  if (mods.ctrlOrMeta) {
    return { selected: toggleSelected(selected, id), anchorId: id };
  }
  if (selected.size === 1 && selected.has(id)) {
    return { selected: new Set<number>(), anchorId: id };
  }
  return { selected: new Set([id]), anchorId: id };
}
