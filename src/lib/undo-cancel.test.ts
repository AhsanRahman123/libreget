import { describe, expect, it, vi } from "vitest";
import {
  bulkErrorSummary,
  performUndoCancel,
  undoCancelSnapshot,
} from "./undo-cancel";

describe("undoCancelSnapshot (round 8, finding 68)", () => {
  it("is null for an empty cancel and dedupes ids", () => {
    expect(undoCancelSnapshot([])).toBeNull();
    const snap = undoCancelSnapshot([1, 2, 2, 3]);
    expect(snap?.ids).toEqual([1, 2, 3]);
    expect(snap?.count).toBe(3);
  });

  it("records Telegram keys and Nami ids only for ids in the set", () => {
    const snap = undoCancelSnapshot([1, 2, 3], {
      telegramKeys: { 2: "tg-2", 99: "tg-99" },
      namiIds: [3, 2],
    });
    expect(snap?.telegramKeys).toEqual({ 2: "tg-2" });
    // An id owned by Telegram is not also a Nami restore.
    expect(snap?.namiIds).toEqual([3]);
  });
});

describe("performUndoCancel", () => {
  it("restores backend, Telegram and Nami ids each through their owner", async () => {
    const snap = undoCancelSnapshot([1, 2, 3, 4], {
      telegramKeys: { 3: "tg-3" },
      namiIds: [4],
    })!;
    const deps = {
      undoBackend: vi.fn(async (ids: number[]) => ids),
      restoreTelegram: vi.fn(async () => {}),
      retryNami: vi.fn(async () => {}),
      markRestored: vi.fn(),
    };
    const result = await performUndoCancel(snap, deps);
    expect(deps.undoBackend).toHaveBeenCalledWith([1, 2]);
    expect(deps.restoreTelegram).toHaveBeenCalledWith(3, "tg-3");
    expect(deps.retryNami).toHaveBeenCalledWith(4);
    expect(result.restored.sort()).toEqual([1, 2, 3, 4]);
    expect(result.errors).toEqual([]);
    expect(deps.markRestored).toHaveBeenCalledTimes(4);
  });

  it("collects failures instead of throwing per item", async () => {
    const snap = undoCancelSnapshot([1, 2], { telegramKeys: { 2: "tg-2" } })!;
    const result = await performUndoCancel(snap, {
      undoBackend: async () => {
        throw new Error("backend gone");
      },
      restoreTelegram: async () => {
        throw "plugin absent";
      },
      retryNami: async () => {},
      markRestored: vi.fn(),
    });
    expect(result.restored).toEqual([]);
    expect(result.errors).toEqual(["backend gone", "plugin absent"]);
  });
});

describe("bulkErrorSummary (one toast, not per-item spam)", () => {
  it("is null when nothing failed", () => {
    expect(bulkErrorSummary([])).toBeNull();
    expect(bulkErrorSummary(["", "  "])).toBeNull();
  });

  it("counts failures and keeps the first reason", () => {
    expect(bulkErrorSummary(["a", "b", "c"])).toEqual({ count: 3, first: "a" });
  });
});
