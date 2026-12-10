import { invoke } from "@tauri-apps/api/core";
import { markGenericRestored, removeDownload } from "./download-store.svelte";
import { restoreTelegramTransferLocal } from "./telegram-transfers.svelte";
import { retryNamiPull } from "./nami_download_store.svelte";
import { telegramResumeTransfer } from "$lib/telegram-bridge";
import { performUndoCancel } from "$lib/undo-cancel";
import {
  dismissUndoBar,
  getUndoBar,
  showUndoBar,
  takeUndoBar,
} from "./undo-cancel-store.svelte";

/**
 * Round 8: ONE shared Undo-cancel bar for every source (finding 68).
 *
 * This module is the Telegram-facing adapter over the single undo
 * store (`undo-cancel-store`): whichever page cancels — Downloads,
 * Nami, Telegram page/panel/batch — publishes its snapshot there, and
 * every surface rendering the bar shows the same one. Undo restores
 * each id through its owner: backend queue (`undo_cancel_downloads`),
 * Telegram plugin (restore + resume), or resumable Nami retry.
 */

export type CancelUndoSnapshot = {
  ids: number[];
  count: number;
  telegramKeys: Record<number, string>;
};

export function getCancelUndo(): CancelUndoSnapshot | null {
  const bar = getUndoBar();
  if (!bar) return null;
  return { ids: bar.ids, count: bar.count, telegramKeys: bar.telegramKeys };
}

export function showCancelUndo(
  ids: readonly number[],
  telegramKeys: Record<number, string> = {},
): void {
  showUndoBar(ids, { telegramKeys });
}

export function dismissCancelUndo(): void {
  dismissUndoBar();
}

/** Restore exactly the snapshot's ids. Returns how many came back. */
export async function performCancelUndo(): Promise<number> {
  const bar = takeUndoBar();
  if (!bar) return 0;
  const result = await performUndoCancel(bar, {
    undoBackend: (ids) => invoke<number[]>("undo_cancel_downloads", { ids }),
    restoreTelegram: async (_id, key) => {
      restoreTelegramTransferLocal(key);
      const ok = await telegramResumeTransfer(key);
      if (!ok) throw new Error("telegram resume failed");
    },
    retryNami: async (id) => {
      const how = await retryNamiPull(id);
      if (how === "restarted") removeDownload(id);
    },
    markRestored: (id) => markGenericRestored(id),
  });
  return result.restored.length;
}
