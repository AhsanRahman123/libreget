import { invoke } from "@tauri-apps/api/core";
import { markGenericRestored } from "./download-store.svelte";
import { restoreTelegramTransferLocal } from "./telegram-transfers.svelte";
import { telegramResumeTransfer } from "$lib/telegram-bridge";

/**
 * Round 8: ONE shared Undo-cancel bar for every source.
 *
 * Before, the undo bar lived inside the Downloads page, so cancelling
 * Telegram downloads (from the Telegram page, its transfer panel, or a
 * batch) offered no Undo at all — a one-way door. Now the snapshot
 * lives here: whichever page cancels registers the exact ids it
 * stopped, and the bar renders on both Downloads and Telegram (and
 * survives navigating between them). Undo hands backend ids to
 * `undo_cancel_downloads` and resumes Telegram transfers by key.
 */

export type CancelUndoSnapshot = {
  ids: number[];
  count: number;
  telegramKeys: Record<number, string>;
};

let undoBar = $state<CancelUndoSnapshot | null>(null);

export function getCancelUndo(): CancelUndoSnapshot | null {
  return undoBar;
}

export function showCancelUndo(
  ids: readonly number[],
  telegramKeys: Record<number, string> = {},
): void {
  const unique = [...new Set(ids)];
  if (unique.length === 0) return;
  undoBar = { ids: unique, count: unique.length, telegramKeys };
}

export function dismissCancelUndo(): void {
  undoBar = null;
}

/** Restore exactly the snapshot's ids. Returns how many came back. */
export async function performCancelUndo(): Promise<number> {
  const bar = undoBar;
  if (!bar) return 0;
  dismissCancelUndo();
  const backendIds: number[] = [];
  const telegramIds: { id: number; key: string }[] = [];
  for (const id of bar.ids) {
    const key = bar.telegramKeys[id];
    if (key) telegramIds.push({ id, key });
    else backendIds.push(id);
  }
  let restored = 0;
  if (backendIds.length > 0) {
    const back = await invoke<number[]>("undo_cancel_downloads", { ids: backendIds });
    for (const id of back ?? []) {
      markGenericRestored(id);
      restored++;
    }
  }
  for (const { id, key } of telegramIds) {
    if (restoreTelegramTransferLocal(key)) restored++;
    markGenericRestored(id);
    try {
      await telegramResumeTransfer(key);
    } catch {
      /* local state restored; plugin resume is best-effort */
    }
  }
  return restored;
}
