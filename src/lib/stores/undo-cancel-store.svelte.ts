import {
  undoCancelSnapshot,
  type UndoCancelSnapshot,
} from "$lib/undo-cancel";

/**
 * The one Undo bar state for the whole app (round 8, finding 68).
 *
 * Every cancel surface — Downloads Cancel all, bulk cancel,
 * single-card cancel, Nami stop — publishes its snapshot here, and
 * every surface that renders <UndoCancelBar> shows it. A cancel made
 * on one page is therefore undoable from another, and no cancel path
 * can forget the bar. The bar stays until Undo is pressed or it is
 * closed: a cancel the user might want back does not expire.
 */

let undoBar = $state<UndoCancelSnapshot | null>(null);

export function getUndoBar(): UndoCancelSnapshot | null {
  return undoBar;
}

export function showUndoBar(
  ids: readonly number[],
  opts: {
    telegramKeys?: Record<number, string>;
    namiIds?: readonly number[];
  } = {},
): void {
  const snap = undoCancelSnapshot(ids, opts);
  if (!snap) return;
  undoBar = snap;
}

export function dismissUndoBar(): void {
  undoBar = null;
}

/** Take the current snapshot (and clear the bar) for an Undo press. */
export function takeUndoBar(): UndoCancelSnapshot | null {
  const bar = undoBar;
  undoBar = null;
  return bar;
}
