/**
 * Honest progress derivation (round 8, findings 48/50/54/55/57).
 *
 * Pranto's rule: a percent is shown ONLY when the total is truly
 * known. When the total is not known the card shows the true counts
 * climbing — files landed, posts checked, MB so far — with NO
 * invented denominator, never pinned at 99 while work remains, and
 * never walking backwards.
 *
 * The backend contract (round 8) therefore allows `percent: null`.
 * Everything in this module is pure and unit-tested in
 * download-progress.test.ts; stores and components render exactly
 * what these helpers derive.
 */

/** A percent that may honestly not exist yet. */
export type MaybePercent = number | null;

/**
 * Normalise a raw percent from any payload: missing / null / NaN /
 * non-finite means "total not known" → null (indeterminate), never 0
 * dressed up as knowledge. Real numbers clamp to 0..100.
 */
export function normalizePercent(raw: number | null | undefined): MaybePercent {
  if (typeof raw !== "number" || !Number.isFinite(raw)) return null;
  return Math.min(100, Math.max(0, raw));
}

/**
 * Percent must never walk backwards within one run (finding 54: the
 * moving-denominator formula fell 5% → 0% while skipping). While an
 * item is actively downloading, a smaller incoming number is held at
 * the previous value; a null incoming value stays null (unknown now
 * is honest — showing a stale number would be inventing). Callers
 * reset by passing `prev: null` on a fresh run / retry / restore.
 */
export function monotonicPercent(
  prev: MaybePercent,
  next: MaybePercent,
  opts: { active: boolean },
): MaybePercent {
  if (next === null) return null;
  if (opts.active && prev !== null && next < prev) return prev;
  return next;
}

export type ProgressBarState =
  | { kind: "indeterminate" }
  | { kind: "determinate"; percent: number; label: string };

/**
 * What a progress bar renders. Null percent → indeterminate bar and
 * NO number. A determinate label never reads 100 before the work is
 * actually at 100 (99.6% must not round up into a finished lie), and
 * a finished item reads exactly 100.
 */
export function progressBarState(
  percent: MaybePercent,
  status: string,
): ProgressBarState {
  if (status === "complete") {
    return { kind: "determinate", percent: 100, label: "100%" };
  }
  const p = normalizePercent(percent);
  if (p === null) return { kind: "indeterminate" };
  const shown = p >= 100 ? 100 : Math.min(99, Math.floor(p));
  return { kind: "determinate", percent: p, label: `${shown}%` };
}

/**
 * Aggregate percent for the global dock: only when EVERY active item
 * has a known percent. One unknown total makes the average invented,
 * so the dock goes indeterminate and shows counts/bytes instead.
 */
export function aggregatePercent(percents: readonly MaybePercent[]): MaybePercent {
  if (percents.length === 0) return null;
  let sum = 0;
  for (const p of percents) {
    const n = normalizePercent(p);
    if (n === null) return null;
    sum += n;
  }
  return sum / percents.length;
}

/* ── Nami profile pulls ─────────────────────────────────────────────── */

/**
 * The live/final accounting of one Nami profile pull, as carried on
 * the download card. Every field is defensive: the backend may omit
 * totals it does not know yet, and the card then shows counts only.
 */
export type NamiPullInfo = {
  /** Raw stage string from the backend (e.g. "videos", "checking"). */
  stage: string | null;
  stageIndex: number | null;
  stageTotal: number | null;
  /** Total posts on the profile, once enumeration knows it. */
  postsTotal: number | null;
  postsChecked: number;
  /** Total files expected, once known. */
  filesTotal: number | null;
  filesLanded: number;
  filesSkipped: number;
  filesFailed: number;
  /** Post/file ids that failed, when the backend names them. */
  failedIds: string[];
  /** File being downloaded right now, when named. */
  currentFile: string | null;
  /** Latest plain-words message from the engine, if any. */
  message: string | null;
  /**
   * Round 9: enumeration was cut short (e.g. TikTok JS challenge),
   * so no post/file total was verified. Sticky once true within a
   * run; totals are dropped (see merge) so no renderer can show a
   * partial count as the total, and a successful pull with this set
   * is complete-with-a-note, never Error.
   */
  totalUnverified: boolean;
  /** Round 10 live counting detail. */
  stageKey: string | null;
  page: number | null;
  attempt: number | null;
  attemptTotal: number | null;
  postsCounted: number;
  filesFound: number;
};

/** Loose payload shape: new round-8 fields plus the legacy names. */
export type NamiProgressPayload = {
  stage?: string | null;
  stage_index?: number | null;
  stage_total?: number | null;
  posts_total?: number | null;
  posts_checked?: number | null;
  files_total?: number | null;
  files_landed?: number | null;
  files_downloaded?: number | null;
  files_skipped?: number | null;
  skipped_count?: number | null;
  files_failed?: number | null;
  failed_count?: number | null;
  failed_ids?: readonly (string | number)[] | null;
  current_file?: string | null;
  percent?: number | null;
  message?: string | null;
  total_unverified?: boolean | null;
  stage_key?: string | null;
  page?: number | null;
  attempt?: number | null;
  attempt_total?: number | null;
  posts_counted?: number | null;
  files_found?: number | null;
};

function countOrNull(v: number | null | undefined): number | null {
  return typeof v === "number" && Number.isFinite(v) && v >= 0 ? Math.floor(v) : null;
}

function countOrZero(v: number | null | undefined): number {
  return countOrNull(v) ?? 0;
}

/**
 * Merge one progress payload into the pull's accounting. Counts only
 * ever climb within a run (a stale event must not rewind them);
 * totals, once known, are kept unless a newer payload replaces them.
 */
export function mergeNamiPullInfo(
  prev: NamiPullInfo | null | undefined,
  payload: NamiProgressPayload,
): NamiPullInfo {
  const landed = Math.max(
    prev?.filesLanded ?? 0,
    countOrZero(payload.files_landed ?? payload.files_downloaded),
  );
  const skipped = Math.max(
    prev?.filesSkipped ?? 0,
    countOrZero(payload.files_skipped ?? payload.skipped_count),
  );
  const failedIds = payload.failed_ids
    ? payload.failed_ids.map((id) => String(id))
    : (prev?.failedIds ?? []);
  const failed = Math.max(
    prev?.filesFailed ?? 0,
    countOrZero(payload.files_failed ?? payload.failed_count),
    failedIds.length,
  );
  // Round 9 contradiction guard: once counting is known to have been
  // cut short, any "total" seen so far was only the partial count
  // (43 posts checked, then 56 files landed). Drop both totals so
  // percent / posts-left / files-left go back to honestly unknown
  // instead of contradicting the files on disk.
  const totalUnverified =
    (prev?.totalUnverified ?? false) || payload.total_unverified === true;
  return {
    stage: payload.stage ?? prev?.stage ?? null,
    stageIndex: countOrNull(payload.stage_index) ?? prev?.stageIndex ?? null,
    stageTotal: countOrNull(payload.stage_total) ?? prev?.stageTotal ?? null,
    postsTotal: totalUnverified
      ? null
      : (countOrNull(payload.posts_total) ?? prev?.postsTotal ?? null),
    postsChecked: Math.max(prev?.postsChecked ?? 0, countOrZero(payload.posts_checked)),
    filesTotal: totalUnverified
      ? null
      : (countOrNull(payload.files_total) ?? prev?.filesTotal ?? null),
    filesLanded: landed,
    filesSkipped: skipped,
    filesFailed: failed,
    failedIds,
    currentFile: payload.current_file ?? prev?.currentFile ?? null,
    message:
      typeof payload.message === "string" && payload.message.trim()
        ? payload.message.trim()
        : (prev?.message ?? null),
    totalUnverified,
    stageKey: payload.stage_key ?? prev?.stageKey ?? null,
    // Page resets when a new counting attempt starts.
    page:
      countOrNull(payload.attempt) !== null &&
      countOrNull(payload.attempt) !== (prev?.attempt ?? null) &&
      countOrNull(payload.page) === null
        ? null
        : (countOrNull(payload.page) ?? prev?.page ?? null),
    attempt: countOrNull(payload.attempt) ?? prev?.attempt ?? null,
    attemptTotal: countOrNull(payload.attempt_total) ?? prev?.attemptTotal ?? null,
    postsCounted: Math.max(prev?.postsCounted ?? 0, countOrZero(payload.posts_counted)),
    filesFound: Math.max(prev?.filesFound ?? 0, countOrZero(payload.files_found)),
  };
}

/**
 * Round 10 live segments: what the app is doing right now, in
 * plain words — stage, attempt, page, counted/checked, landed/
 * skipped/failed, left (only with a verified total), current
 * file, latest message. Shared by pull card and checker so no
 * surface ever shows a bare spinner again.
 */
export function namiLiveSegments(info: NamiPullInfo | null | undefined): string[] {
  if (!info) return [];
  const seg: string[] = [];
  if (info.stageIndex !== null && info.stageTotal !== null && info.stageTotal > 1) {
    seg.push(`Stage ${info.stageIndex} of ${info.stageTotal}`);
  }
  if (info.attempt !== null && info.attemptTotal !== null && info.attemptTotal > 1) {
    seg.push(`attempt ${info.attempt} of ${info.attemptTotal}`);
  }
  if (info.page !== null) seg.push(`page ${info.page}`);
  const counted = Math.max(info.postsCounted, info.postsChecked);
  if (info.postsTotal !== null) {
    seg.push(`${counted} of ${info.postsTotal} posts checked`);
    const left = Math.max(0, info.postsTotal - counted);
    if (left > 0) seg.push(`${left} left`);
  } else if (counted > 0) {
    seg.push(`${counted} posts counted so far`);
  }
  if (info.filesFound > 0) seg.push(`${info.filesFound} files found`);
  if (info.filesLanded > 0) seg.push(`${info.filesLanded} downloaded`);
  if (info.filesSkipped > 0) seg.push(`${info.filesSkipped} already downloaded`);
  if (info.filesFailed > 0) seg.push(`${info.filesFailed} failed`);
  if (info.currentFile) seg.push(`Now: ${info.currentFile}`);
  if (info.message && !seg.some((x) => info.message!.includes(x))) {
    seg.push(info.message);
  }
  return seg;
}

export type NamiDerived = {
  info: NamiPullInfo;
  /** Percent only with a true total; otherwise null (counts only). */
  percent: MaybePercent;
  /** Posts still to check, when the post total is known. */
  postsLeft: number | null;
  /** Files still to account for, when the file total is known. */
  filesLeft: number | null;
  /** landed + skipped + failed — everything accounted for so far. */
  filesAccounted: number;
};

/**
 * Derive the honest percent for a Nami pull.
 *
 * The old formula divided files by posts-checked-so-far: two units in
 * one line (finding 48), pinned at 99 while files climbed (50), and
 * walking backwards while skipping (54). It is gone. A percent now
 * comes only from (a) the backend's own percent, or (b) files
 * accounted for ÷ a truly known file total. Posts-checked is shown
 * as a count ("checked X of Y posts"), never dressed as a percent of
 * files. While work remains the percent caps at 99; it reaches 100
 * only when every known file is accounted for.
 */
export function deriveNamiProgress(
  prev: NamiPullInfo | null | undefined,
  payload: NamiProgressPayload,
  opts: { finished?: boolean } = {},
): NamiDerived {
  const info = mergeNamiPullInfo(prev, payload);
  const filesAccounted = info.filesLanded + info.filesSkipped + info.filesFailed;

  // A percent computed against an unverified total is invented —
  // counts only until a recheck verifies the total.
  let percent: MaybePercent = info.totalUnverified
    ? null
    : normalizePercent(payload.percent);
  if (percent === null && info.filesTotal !== null && info.filesTotal > 0) {
    percent = (filesAccounted / info.filesTotal) * 100;
  }
  if (percent !== null) {
    const allAccounted =
      info.filesTotal !== null && info.filesTotal > 0 && filesAccounted >= info.filesTotal;
    if (!opts.finished && !allAccounted) percent = Math.min(percent, 99);
    percent = Math.min(100, Math.max(0, percent));
  }

  return {
    info,
    percent,
    postsLeft:
      info.postsTotal !== null ? Math.max(0, info.postsTotal - info.postsChecked) : null,
    filesLeft:
      info.filesTotal !== null ? Math.max(0, info.filesTotal - filesAccounted) : null,
    filesAccounted,
  };
}

/**
 * Plain-words stage for a Nami pull (finding 55: "checking profile /
 * rechecking already-have / downloading videos…", never a bare
 * "Downloading"). Returns an i18n key, or null when the raw stage
 * text itself should be shown (unknown stage — say what it is).
 */
export function namiStageKey(
  stage: string | null | undefined,
  stageKey?: string | null,
): string | null {
  // Round 10: backend stage_key is authoritative; regex is fallback.
  switch (stageKey) {
    case "checking_posts":
      return "nami.stage_checking_profile";
    case "downloading_photos":
      return "nami.stage_downloading_photos";
    case "downloading_videos":
      return "nami.stage_downloading_videos";
    case "downloading_stories":
      return "nami.stage_downloading_stories";
    case "downloading_highlights":
      return "nami.stage_downloading_highlights";
    case "retrying_stage":
      return "nami.stage_rechecking";
    case "finishing":
      return "nami.stage_finishing";
  }
  if (!stage) return "nami.stage_checking_profile";
  const s = stage.toLowerCase();
  if (/recheck|skip|already|archive|existing/.test(s)) {
    return "nami.stage_rechecking";
  }
  if (/check|enumerat|scan|listing|setup|fetch.*profile|profile/.test(s)) {
    return "nami.stage_checking_profile";
  }
  if (/video/.test(s)) return "nami.stage_downloading_videos";
  if (/photo|image|picture/.test(s)) return "nami.stage_downloading_photos";
  if (/stor/.test(s)) return "nami.stage_downloading_stories";
  if (/highlight/.test(s)) return "nami.stage_downloading_highlights";
  if (/finish|final|merge|complete|done/.test(s)) return "nami.stage_finishing";
  if (/download/.test(s)) return "nami.stage_downloading_files";
  return null;
}

/**
 * Final accounting line data for a finished pull, so the numbers can
 * be verified against the profile's own post count: posts total vs
 * landed / skipped / failed (with ids). Null fields stay null — the
 * card omits what was never known instead of inventing it.
 */
export function namiFinalSummary(info: NamiPullInfo | null | undefined): {
  postsTotal: number | null;
  /**
   * Null when the total is unverified: the checked count was cut
   * short (43) while more files landed (56), so printing it in the
   * final summary would contradict the files on disk. The live
   * "checking… N checked" count stays — it was true while counting.
   */
  postsChecked: number | null;
  totalUnverified: boolean;
  filesLanded: number;
  filesSkipped: number;
  filesFailed: number;
  failedIds: string[];
} | null {
  if (!info) return null;
  return {
    postsTotal: info.totalUnverified ? null : info.postsTotal,
    postsChecked: info.totalUnverified ? null : info.postsChecked,
    totalUnverified: info.totalUnverified,
    filesLanded: info.filesLanded,
    filesSkipped: info.filesSkipped,
    filesFailed: info.filesFailed,
    failedIds: info.failedIds,
  };
}
