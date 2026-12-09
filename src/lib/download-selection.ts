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
