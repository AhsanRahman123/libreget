/**
 * Shared Undo-cancel (round 8, finding 68).
 *
 * The Undo bar must appear after EVERY cancel-all / cancel action in
 * the UI — Downloads page, bulk cancel, single-card cancel, Nami
 * stop — including when the cancelled set contains Telegram items.
 * The snapshot therefore records, per id, which owner must restore
 * it: the backend queue (`undo_cancel_downloads`), the Telegram
 * plugin (restore + resume transfer), or a Nami pull (resumable
 * retry). `performUndoCancel` is the one restore path every surface
 * calls; dependencies are injected so it is unit-testable and so the
 * Telegram-owned modules stay behind their existing exports.
 */

export type UndoCancelSnapshot = {
  ids: number[];
  count: number;
  /** genericId → Telegram transfer key, for Telegram citizens. */
  telegramKeys: Record<number, string>;
  /** Ids that are Nami profile pulls (restored by resumable retry). */
  namiIds: number[];
};

export function undoCancelSnapshot(
  ids: readonly number[],
  opts: {
    telegramKeys?: Record<number, string>;
    namiIds?: readonly number[];
  } = {},
): UndoCancelSnapshot | null {
  const unique = [...new Set(ids)];
  if (unique.length === 0) return null;
  const telegramKeys: Record<number, string> = {};
  for (const id of unique) {
    const key = opts.telegramKeys?.[id];
    if (key) telegramKeys[id] = key;
  }
  const namiIds = unique.filter(
    (id) => (opts.namiIds ?? []).includes(id) && !(id in telegramKeys),
  );
  return { ids: unique, count: unique.length, telegramKeys, namiIds };
}

export type UndoCancelDeps = {
  /** Backend queue restore; resolves with the ids actually restored. */
  undoBackend: (ids: number[]) => Promise<number[]>;
  /** Telegram citizen restore (local un-tombstone + plugin resume). */
  restoreTelegram: (id: number, key: string) => Promise<void>;
  /** Nami pull restore (resumable retry). */
  retryNami: (id: number) => Promise<void>;
  /** Un-latch a restored card so it shows its true status. */
  markRestored: (id: number) => void;
};

export type UndoCancelResult = {
  restored: number[];
  /** One entry per failed restore — caller shows ONE summary toast. */
  errors: string[];
};

function errorText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  return String(e);
}

/**
 * Restore exactly the snapshot's ids, each through its owner.
 * Backend ids go in one call; Telegram and Nami ids restore one by
 * one but their failures are collected, never toasted per item.
 */
export async function performUndoCancel(
  snapshot: UndoCancelSnapshot,
  deps: UndoCancelDeps,
): Promise<UndoCancelResult> {
  const restored: number[] = [];
  const errors: string[] = [];
  const nami = new Set(snapshot.namiIds);
  const backendIds = snapshot.ids.filter(
    (id) => !(id in snapshot.telegramKeys) && !nami.has(id),
  );

  if (backendIds.length > 0) {
    try {
      const ids = await deps.undoBackend(backendIds);
      for (const id of ids ?? []) {
        deps.markRestored(id);
        restored.push(id);
      }
    } catch (e) {
      errors.push(errorText(e));
    }
  }

  for (const id of snapshot.ids) {
    const key = snapshot.telegramKeys[id];
    if (!key) continue;
    try {
      await deps.restoreTelegram(id, key);
      deps.markRestored(id);
      restored.push(id);
    } catch (e) {
      errors.push(errorText(e));
    }
  }

  for (const id of snapshot.namiIds) {
    try {
      await deps.retryNami(id);
      deps.markRestored(id);
      restored.push(id);
    } catch (e) {
      errors.push(errorText(e));
    }
  }

  return { restored, errors };
}

/**
 * One summary for a bulk action's failures (finding 67.6: bulk
 * Resume/Pause on cancelled items spammed one error toast per item).
 * Returns null when nothing failed; otherwise the count and the
 * first message, for a single toast like "12 could not be resumed —
 * <first reason>".
 */
export function bulkErrorSummary(
  errors: readonly string[],
): { count: number; first: string } | null {
  const real = errors.filter((e) => e && e.trim().length > 0);
  if (real.length === 0) return null;
  return { count: real.length, first: real[0] };
}
