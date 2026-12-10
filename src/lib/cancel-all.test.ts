import { describe, expect, it } from "vitest";
import { cancelAllConfirmKey, undoSnapshot } from "./cancel-all";

describe("cancelAllConfirmKey (round 6)", () => {
  it("is null when nothing can be cancelled", () => {
    expect(cancelAllConfirmKey(0, 0)).toBeNull();
  });

  it("names only the side that exists", () => {
    expect(cancelAllConfirmKey(2, 0)).toBe("downloads.cancel_all_confirm_active");
    expect(cancelAllConfirmKey(0, 3)).toBe("downloads.cancel_all_confirm_queued");
    expect(cancelAllConfirmKey(2, 3)).toBe("downloads.cancel_all_confirm");
  });
});

describe("undoSnapshot (round 6)", () => {
  it("is null for an empty cancel", () => {
    expect(undoSnapshot([])).toBeNull();
  });

  it("carries a copy of the cancelled ids and their count", () => {
    const ids = [11, 22, 33];
    const snap = undoSnapshot(ids);
    expect(snap).toEqual({ ids: [11, 22, 33], count: 3 });
    ids.push(44);
    expect(snap?.ids).toEqual([11, 22, 33]);
  });
});
