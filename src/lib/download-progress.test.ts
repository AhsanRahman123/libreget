import { describe, expect, it } from "vitest";
import {
  aggregatePercent,
  deriveNamiProgress,
  mergeNamiPullInfo,
  monotonicPercent,
  namiCountingWording,
  namiFinalSummary,
  namiLiveSegments,
  namiPercent,
  namiStageKey,
  normalizePercent,
  progressBarState,
} from "./download-progress";

describe("normalizePercent (round 8: percent may be null)", () => {
  it("missing/null/NaN means unknown, never an invented 0", () => {
    expect(normalizePercent(null)).toBeNull();
    expect(normalizePercent(undefined)).toBeNull();
    expect(normalizePercent(Number.NaN)).toBeNull();
    expect(normalizePercent(Number.POSITIVE_INFINITY)).toBeNull();
  });

  it("real numbers clamp to 0..100, and a true 0 stays 0", () => {
    expect(normalizePercent(0)).toBe(0);
    expect(normalizePercent(42.5)).toBe(42.5);
    expect(normalizePercent(140)).toBe(100);
    expect(normalizePercent(-3)).toBe(0);
  });
});

describe("monotonicPercent (never walks backwards)", () => {
  it("holds the previous value when a smaller one arrives mid-run", () => {
    // Finding 54: 5% → 4 → 3 → 2 → 1 → 0 while skipping already-have.
    let p = monotonicPercent(null, 5, { active: true });
    for (const next of [4, 3, 2, 1, 0]) p = monotonicPercent(p, next, { active: true });
    expect(p).toBe(5);
  });

  it("still climbs, and null (unknown now) stays null", () => {
    expect(monotonicPercent(5, 6, { active: true })).toBe(6);
    expect(monotonicPercent(5, null, { active: true })).toBeNull();
    expect(monotonicPercent(null, null, { active: true })).toBeNull();
  });

  it("a fresh run (prev reset to null) may start low again", () => {
    expect(monotonicPercent(null, 1, { active: true })).toBe(1);
    expect(monotonicPercent(80, 1, { active: false })).toBe(1);
  });
});

describe("progressBarState (null percent rendering logic)", () => {
  it("null percent renders indeterminate with no number", () => {
    expect(progressBarState(null, "downloading")).toEqual({ kind: "indeterminate" });
    expect(progressBarState(null, "paused")).toEqual({ kind: "indeterminate" });
    expect(progressBarState(null, "error")).toEqual({ kind: "indeterminate" });
  });

  it("never labels 100 before the work is at 100", () => {
    expect(progressBarState(99.6, "downloading")).toEqual({
      kind: "determinate",
      percent: 99.6,
      label: "99%",
    });
    expect(progressBarState(100, "downloading").kind).toBe("determinate");
  });

  it("complete is exactly 100 even if the last percent was null", () => {
    expect(progressBarState(null, "complete")).toEqual({
      kind: "determinate",
      percent: 100,
      label: "100%",
    });
  });
});

describe("aggregatePercent (global dock)", () => {
  it("averages only when every total is known", () => {
    expect(aggregatePercent([50, 100])).toBe(75);
    expect(aggregatePercent([50, null])).toBeNull();
    expect(aggregatePercent([])).toBeNull();
  });
});

describe("deriveNamiProgress (honest counts, no invented denominator)", () => {
  it("no totals known → percent is null, counts still climb", () => {
    const d = deriveNamiProgress(null, {
      stage: "photos",
      posts_checked: 278,
      files_downloaded: 278,
      skipped_count: 0,
    });
    // Finding 48: 278 files read "70%" of the post count. Now: no percent.
    expect(d.percent).toBeNull();
    expect(d.info.filesLanded).toBe(278);
    expect(d.postsLeft).toBeNull();
    expect(d.filesLeft).toBeNull();
  });

  it("posts total alone never becomes a file percent", () => {
    const d = deriveNamiProgress(null, {
      posts_total: 397,
      posts_checked: 278,
      files_landed: 459,
    });
    expect(d.percent).toBeNull();
    expect(d.postsLeft).toBe(119);
  });

  it("known file total → accounted share, capped at 99 while work remains", () => {
    const d = deriveNamiProgress(null, {
      files_total: 1467,
      files_landed: 556,
      files_skipped: 0,
      files_failed: 0,
    });
    // Finding 50: 556 files pinned at 99%. Honest share is ~38%.
    expect(d.percent).toBeCloseTo((556 / 1467) * 100, 5);
    expect(d.filesLeft).toBe(1467 - 556);

    const almost = deriveNamiProgress(null, {
      files_total: 100,
      files_landed: 99,
      files_skipped: 0,
      files_failed: 0,
    });
    expect(almost.percent).toBe(99);

    const done = deriveNamiProgress(null, {
      files_total: 100,
      files_landed: 90,
      files_skipped: 8,
      files_failed: 2,
    });
    expect(done.percent).toBe(100);
    expect(done.filesLeft).toBe(0);
  });

  it("backend percent is never trusted for a pull (FIXED11: it was the posts-checked share)", () => {
    const d = deriveNamiProgress(null, { percent: 99.9, files_landed: 10 });
    expect(d.percent).toBeNull();
    const fin = deriveNamiProgress(null, { percent: 100, files_landed: 10 }, { finished: true });
    expect(fin.percent).toBeNull();
  });

  it("counts never rewind on a stale event; totals are kept once known", () => {
    const first = deriveNamiProgress(null, {
      posts_total: 397,
      posts_checked: 300,
      files_total: 1467,
      files_landed: 500,
      skipped_count: 20,
      failed_count: 1,
      failed_ids: ["abc"],
      current_file: "photo.jpg",
    });
    const stale = deriveNamiProgress(first.info, {
      posts_checked: 120,
      files_landed: 200,
      skipped_count: 0,
    });
    expect(stale.info.postsChecked).toBe(300);
    expect(stale.info.filesLanded).toBe(500);
    expect(stale.info.filesSkipped).toBe(20);
    expect(stale.info.postsTotal).toBe(397);
    expect(stale.info.filesTotal).toBe(1467);
    expect(stale.info.failedIds).toEqual(["abc"]);
    expect(stale.info.currentFile).toBe("photo.jpg");
  });

  it("legacy field names still work (files_downloaded/skipped_count/failed_count)", () => {
    const info = mergeNamiPullInfo(null, {
      files_downloaded: 12,
      skipped_count: 3,
      failed_count: 2,
    });
    expect(info.filesLanded).toBe(12);
    expect(info.filesSkipped).toBe(3);
    expect(info.filesFailed).toBe(2);
  });
});

describe("namiStageKey (plain words for the stage)", () => {
  it("maps engine stages to plain-words keys", () => {
    expect(namiStageKey(null)).toBe("nami.stage_checking_profile");
    expect(namiStageKey("checking")).toBe("nami.stage_checking_profile");
    expect(namiStageKey("rechecking")).toBe("nami.stage_rechecking");
    expect(namiStageKey("videos")).toBe("nami.stage_downloading_videos");
    expect(namiStageKey("photos")).toBe("nami.stage_downloading_photos");
    expect(namiStageKey("stories")).toBe("nami.stage_downloading_stories");
    expect(namiStageKey("highlights")).toBe("nami.stage_downloading_highlights");
    expect(namiStageKey("finishing")).toBe("nami.stage_finishing");
  });

  it("unknown stages fall back to the raw words, not a bare 'Downloading'", () => {
    expect(namiStageKey("some-new-stage")).toBeNull();
  });
});

describe("namiFinalSummary", () => {
  it("carries posts total vs landed/skipped/failed with ids", () => {
    const { info } = deriveNamiProgress(null, {
      posts_total: 397,
      posts_checked: 397,
      files_landed: 1281,
      files_skipped: 5,
      files_failed: 2,
      failed_ids: ["111", "222"],
    });
    expect(namiFinalSummary(info)).toEqual({
      postsTotal: 397,
      postsChecked: 397,
      totalUnverified: false,
      filesLanded: 1281,
      filesSkipped: 5,
      filesFailed: 2,
      failedIds: ["111", "222"],
      countingState: null,
      filesTotal: null,
      checkedNewest: null,
      stoppedEarly: false,
      totalOnDisk: null,
      showCountingCutNote: false,
    });
    expect(namiFinalSummary(null)).toBeNull();
  });
});

describe("total_unverified (round 9: counting cut short, e.g. @t1sfye)", () => {
  it("merge keeps the flag sticky and drops both totals", () => {
    const counted = deriveNamiProgress(null, {
      posts_total: 43,
      posts_checked: 43,
      files_total: 43,
      files_landed: 20,
    });
    expect(counted.info.postsTotal).toBe(43);
    const cut = deriveNamiProgress(counted.info, {
      total_unverified: true,
      files_landed: 56,
    });
    expect(cut.info.totalUnverified).toBe(true);
    // 43 was only the partial count — never shown as the total.
    expect(cut.info.postsTotal).toBeNull();
    expect(cut.info.filesTotal).toBeNull();
    expect(cut.postsLeft).toBeNull();
    expect(cut.filesLeft).toBeNull();
    // Live checked count stays true while counting.
    expect(cut.info.postsChecked).toBe(43);
    expect(cut.info.filesLanded).toBe(56);
    // Sticky: a later payload without the flag does not un-cut it.
    const later = deriveNamiProgress(cut.info, { files_landed: 56 });
    expect(later.info.totalUnverified).toBe(true);
    expect(later.info.postsTotal).toBeNull();
  });

  it("no percent is derived against an unverified total", () => {
    const d = deriveNamiProgress(null, {
      total_unverified: true,
      posts_total: 43,
      files_total: 43,
      files_landed: 56,
      percent: 100,
    });
    expect(d.percent).toBeNull();
  });

  it("final summary hides the cut-short checked count (43 vs 56 files)", () => {
    const { info } = deriveNamiProgress(
      null,
      {
        posts_checked: 43,
        files_landed: 56,
        total_unverified: true,
        stage: "finishing",
      },
      { finished: true },
    );
    expect(namiFinalSummary(info)).toEqual({
      postsTotal: null,
      postsChecked: null,
      totalUnverified: true,
      filesLanded: 56,
      filesSkipped: 0,
      filesFailed: 0,
      failedIds: [],
      countingState: null,
      filesTotal: null,
      checkedNewest: null,
      stoppedEarly: false,
      totalOnDisk: null,
      showCountingCutNote: true,
    });
  });
});

describe("round 10 live counting detail", () => {
  it("segments show attempt, page, counted, files found", () => {
    const { info } = deriveNamiProgress(null, {
      stage_key: "checking_posts",
      page: 4,
      attempt: 2,
      attempt_total: 3,
      posts_counted: 42,
      files_found: 45,
      message: "Counting posts... page 4 (42 posts seen so far)",
    });
    const seg = namiLiveSegments(info).join(" · ");
    expect(seg).toContain("attempt 2 of 3");
    expect(seg).toContain("page 4");
    expect(seg).toContain("42 posts counted so far");
    expect(seg).toContain("45 files found");
    expect(namiStageKey(null, "checking_posts")).toBe("nami.stage_checking_profile");
    expect(namiStageKey(null, "downloading_videos")).toBe("nami.stage_downloading_videos");
  });

  it("page resets on a new attempt", () => {
    const first = deriveNamiProgress(null, { attempt: 1, attempt_total: 3, page: 9 });
    const second = deriveNamiProgress(first.info, { attempt: 2, attempt_total: 3 });
    expect(second.info.page).toBeNull();
    expect(second.info.attempt).toBe(2);
  });
});

describe("FIXED11 percent truth", () => {
  it("2 of 140 files reads ~1%, never the 66% posts-checked share", () => {
    const d = deriveNamiProgress(null, {
      countingState: "verified",
      postsTotal: 138,
      filesTotal: 140,
      filesDownloaded: 2,
      percent: 66,
    });
    expect(d.percent).toBeCloseTo((2 / 140) * 100, 5);
    expect(progressBarState(d.percent, "downloading").kind).toBe("determinate");
  });

  it("accounted = landed + already + failed", () => {
    const d = deriveNamiProgress(null, {
      countingState: "verified",
      filesTotal: 140,
      filesDownloaded: 100,
      filesSkipped: 30,
      filesFailed: 10,
    });
    expect(d.percent).toBe(100);
    expect(d.filesLeft).toBe(0);
  });

  it("unknown / running / failed / fast-recheck counting: no percent", () => {
    for (const countingState of ["running", "failed", "skipped_fast_recheck", "not_run"]) {
      const d = deriveNamiProgress(null, {
        countingState,
        filesTotal: 140,
        filesDownloaded: 70,
        percent: 50,
      });
      expect(d.percent, countingState).toBeNull();
      expect(progressBarState(d.percent, "downloading")).toEqual({ kind: "indeterminate" });
    }
    expect(deriveNamiProgress(null, { filesDownloaded: 70, percent: 50 }).percent).toBeNull();
    expect(namiPercent(null)).toBeNull();
  });
});

describe("FIXED11 counting wording table", () => {
  const wording = (payload: Parameters<typeof deriveNamiProgress>[1]) =>
    namiCountingWording(deriveNamiProgress(null, payload).info, "TikTok");

  it("cut note ONLY when counting failed", () => {
    expect(wording({ countingState: "failed", total_unverified: true })?.kind).toBe("counting_failed");
    // Legacy flag alone still speaks (old backend).
    expect(wording({ total_unverified: true })?.kind).toBe("counting_failed");
    // Explicit verified / fast-recheck overrides the legacy flag.
    expect(wording({ countingState: "verified", total_unverified: true, postsTotal: 198, filesTotal: 198 })?.kind).toBe("verified");
    expect(wording({ countingState: "skipped_fast_recheck", total_unverified: true })?.kind).toBe("fast_recheck");
    expect(wording({ countingState: "not_run" })).toBeNull();
    expect(wording({})).toBeNull();
  });

  it("verified shows posts/files totals, no cut note", () => {
    const w = wording({ countingState: "verified", postsTotal: 198, filesTotal: 198, total_unverified: true });
    expect(w?.text).toBe("Counting verified: 198 posts, 198 files.");
    expect(w?.text).not.toContain("cut the counting");
    const { info } = deriveNamiProgress(null, { countingState: "verified", postsTotal: 198, total_unverified: true });
    expect(info.totalUnverified).toBe(false);
    expect(info.postsTotal).toBe(198);
    expect(namiFinalSummary(info)?.showCountingCutNote).toBe(false);
  });

  it("fast recheck: newest checked, stopped early, in download log, 0 new", () => {
    const w = wording({
      countingState: "skipped_fast_recheck",
      checkedNewest: 31,
      stoppedEarly: true,
      totalOnDisk: 198,
      filesDownloaded: 0,
      total_unverified: true,
    });
    expect(w?.text).toBe(
      "Checked newest 31 posts — all already downloaded, stopped early. In download log: 198. 0 new.",
    );
  });

  it("fast recheck falls back gracefully without optional fields", () => {
    expect(wording({ countingState: "skipped_fast_recheck" })?.text).toBe(
      "Checked the newest posts — all already downloaded. 0 new.",
    );
    expect(
      wording({ countingState: "skipped_fast_recheck", checkedNewest: 5, filesDownloaded: 2 })?.text,
    ).toContain("2 new.");
  });

  it("counting + downloading overlap shows both", () => {
    const { info } = deriveNamiProgress(null, {
      countingState: "running",
      page: 4,
      posts_counted: 92,
      filesDownloaded: 12,
      filesSkipped: 3,
    });
    const seg = namiLiveSegments(info).join(" · ");
    expect(seg).toContain("Counting posts: 92 counted so far");
    expect(seg).toContain("page 4");
    expect(seg).toContain("12 downloaded");
    expect(namiCountingWording(info)?.text).toContain("while files download");
  });
});
