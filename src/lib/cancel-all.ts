/**
 * Cancel-all flow helpers (round 6, items 3–4).
 *
 * The confirm for Cancel all is an in-app dialog, not the ambient
 * `window.confirm` — on FIXED5 the native confirm did not gate the
 * action on Pranto's PC (everything cancelled the moment the button
 * was pressed, whatever the dialog said). The page therefore splits
 * the flow in two: `requestCancelAll` only OPENS the dialog, and the
 * backend command is invoked solely from the dialog's affirmative
 * button. These helpers carry the pure decisions of that flow.
 */

/** The i18n key naming the counts for the confirm dialog, or null
 *  when there is nothing to cancel (the button stays hidden then). */
export function cancelAllConfirmKey(active: number, queued: number): string | null {
  if (active + queued <= 0) return null;
  if (queued === 0) return "downloads.cancel_all_confirm_active";
  if (active === 0) return "downloads.cancel_all_confirm_queued";
  return "downloads.cancel_all_confirm";
}

/**
 * The Undo snapshot for one cancel action: the exact ids it stopped.
 * Returns null for an empty snapshot (nothing to offer Undo for).
 * The backend restores only ids that are still Cancelled, so a stale
 * snapshot is safe to offer.
 */
export function undoSnapshot(ids: readonly number[]): { ids: number[]; count: number } | null {
  if (ids.length === 0) return null;
  return { ids: [...ids], count: ids.length };
}
