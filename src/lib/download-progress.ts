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
 * FIXED11 counting contract. "failed" is the ONLY state that may
 * show the counting-cut note; "skipped_fast_recheck" means counting
 * was skipped by design (newest posts already on disk, stopped
 * early) and "verified" means the totals were counted in full.
 */
export type CountingState =
  | "verified"
  | "failed"
  | "skipped_fast_recheck"
  | "running"
  | "not_run";

export function normalizeCountingState(raw: unknown): CountingState | null {
  return raw === "verified" || raw === "failed" ||
    raw === "skipped_fast_recheck" || raw === "running" || raw === "not_run"
    ? raw
    : null;
}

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
  /** FIXED11 counting contract (null = backend did not say). */
  countingState: CountingState | null;
  /** Fast recheck: newest posts checked before stopping early. */
  checkedNewest: number | null;
  stoppedEarly: boolean;
  /** Files for this profile already on disk, when known. */
  totalOnDisk: number | null;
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
  /** FIXED11 contract, camelCase (snake_case aliases also read). */
  countingState?: CountingState | string | null;
  counting_state?: CountingState | string | null;
  postsTotal?: number | null;
  filesTotal?: number | null;
  checkedNewest?: number | null;
  checked_newest?: number | null;
  stoppedEarly?: boolean | null;
  stopped_early?: boolean | null;
  totalOnDisk?: number | null;
  total_on_disk?: number | null;
  filesDownloaded?: number | null;
  filesSkipped?: number | null;
  filesFailed?: number | null;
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
    countOrZero(payload.files_landed ?? payload.files_downloaded ?? payload.filesDownloaded),
  );
  const skipped = Math.max(
    prev?.filesSkipped ?? 0,
    countOrZero(payload.files_skipped ?? payload.skipped_count ?? payload.filesSkipped),
  );
  const failedIds = payload.failed_ids
    ? payload.failed_ids.map((id) => String(id))
    : (prev?.failedIds ?? []);
  const failed = Math.max(
    prev?.filesFailed ?? 0,
    countOrZero(payload.files_failed ?? payload.failed_count ?? payload.filesFailed),
    failedIds.length,
  );
  // FIXED11: an explicit countingState is authoritative. Only
  // "failed" is unverified — a verified count or a by-design fast
  // recheck must never inherit the old sticky total_unverified flag
  // (that flag produced the false "cut the counting step" note on
  // verified and fast-recheck cards). Without a countingState the
  // legacy sticky flag still applies (round 9 contradiction guard:
  // a cut-short count's "total" was only the partial count, so both
  // totals drop rather than contradict the files on disk).
  const countingState =
    normalizeCountingState(payload.countingState ?? payload.counting_state) ??
    prev?.countingState ??
    null;
  const totalUnverified =
    countingState !== null
      ? countingState === "failed"
      : (prev?.totalUnverified ?? false) || payload.total_unverified === true;
  return {
    stage: payload.stage ?? prev?.stage ?? null,
    stageIndex: countOrNull(payload.stage_index) ?? prev?.stageIndex ?? null,
    stageTotal: countOrNull(payload.stage_total) ?? prev?.stageTotal ?? null,
    postsTotal: totalUnverified
      ? null
      : (countOrNull(payload.posts_total ?? payload.postsTotal) ?? prev?.postsTotal ?? null),
    postsChecked: Math.max(prev?.postsChecked ?? 0, countOrZero(payload.posts_checked)),
    filesTotal: totalUnverified
      ? null
      : (countOrNull(payload.files_total ?? payload.filesTotal) ?? prev?.filesTotal ?? null),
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
    countingState,
    checkedNewest: (() => {
      const n = countOrNull(payload.checkedNewest ?? payload.checked_newest);
      return n === null ? (prev?.checkedNewest ?? null) : Math.max(prev?.checkedNewest ?? 0, n);
    })(),
    stoppedEarly:
      (payload.stoppedEarly ?? payload.stopped_early) === true ||
      (prev?.stoppedEarly ?? false),
    totalOnDisk:
      countOrNull(payload.totalOnDisk ?? payload.total_on_disk) ??
      prev?.totalOnDisk ??
      null,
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
  if (info.countingState === "running") {
    const countedNow = Math.max(info.postsCounted, info.postsChecked);
    seg.push(
      countedNow > 0
        ? `Counting posts: ${countedNow} counted so far`
        : "Counting posts",
    );
  }
  const counted = Math.max(info.postsCounted, info.postsChecked);
  if (info.postsTotal !== null && info.countingState !== "running") {
    seg.push(`${counted} of ${info.postsTotal} posts checked`);
    const left = Math.max(0, info.postsTotal - counted);
    if (left > 0) seg.push(`${left} left`);
  } else if (counted > 0 && info.countingState !== "running") {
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
 * The one honest pull percent: files accounted for (landed +
 * already-downloaded + failed) over a filesTotal that verified
 * counting produced. Null in every other case.
 */
export function namiPercent(info: NamiPullInfo | null | undefined): MaybePercent {
  if (!info || info.totalUnverified) return null;
  if (info.countingState !== null && info.countingState !== "verified") return null;
  if (info.filesTotal === null || info.filesTotal <= 0) return null;
  const accounted = info.filesLanded + info.filesSkipped + info.filesFailed;
  const raw = (accounted / info.filesTotal) * 100;
  return accounted >= info.filesTotal ? 100 : Math.min(99, Math.max(0, raw));
}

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

  // FIXED11 percent truth: accounted files / known filesTotal, and
  // ONLY when that total comes from verified counting (legacy
  // payloads without countingState keep the old filesTotal trust).
  // The backend's own percent is never used for a pull — it was the
  // posts-checked share (66% with 2 of 140 files landed). Unknown,
  // running, failed or fast-recheck counting: no percent, counts
  // only + indeterminate bar.
  let percent: MaybePercent = namiPercent(info);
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
  countingState: CountingState | null;
  filesTotal: number | null;
  checkedNewest: number | null;
  stoppedEarly: boolean;
  totalOnDisk: number | null;
  /** True ONLY for failed counting (or the legacy unverified flag). */
  showCountingCutNote: boolean;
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
    countingState: info.countingState,
    filesTotal: info.totalUnverified ? null : info.filesTotal,
    checkedNewest: info.checkedNewest,
    stoppedEarly: info.stoppedEarly,
    totalOnDisk: info.totalOnDisk,
    showCountingCutNote:
      info.countingState === "failed" ||
      (info.countingState === null && info.totalUnverified),
  };
}

export type NamiWording = {
  kind: "counting_failed" | "fast_recheck" | "verified" | "counting_running";
  text: string;
};

/**
 * Plain-words counting line for a pull card (FIXED11 wording table).
 * The counting-cut note exists ONLY for failed counting; a fast
 * recheck says what it actually did (newest checked, stopped early,
 * download-log total, new files) instead of dressing the early-stop
 * count up as the already-downloaded total. FIXED12: totalOnDisk is
 * the download-log total — logged files may have
 * been moved or deleted, so the wording says "In download log",
 * never "on disk".
 */
export function namiCountingWording(
  info: NamiPullInfo | null | undefined,
  platformLabel = "The site",
): NamiWording | null {
  if (!info) return null;
  switch (info.countingState) {
    case "failed":
      return {
        kind: "counting_failed",
        text: `Downloaded — ${platformLabel} cut the counting step, so the total could not be verified. Click Download again to recheck.`,
      };
    case "skipped_fast_recheck": {
      const checked =
        info.checkedNewest !== null
          ? `Checked newest ${info.checkedNewest} posts`
          : "Checked the newest posts";
      const parts = [
        `${checked} — all already downloaded${info.stoppedEarly ? ", stopped early" : ""}.`,
      ];
      if (info.totalOnDisk !== null) parts.push(`In download log: ${info.totalOnDisk}.`);
      parts.push(info.filesLanded > 0 ? `${info.filesLanded} new.` : "0 new.");
      return { kind: "fast_recheck", text: parts.join(" ") };
    }
    case "verified": {
      const bits: string[] = [];
      if (info.postsTotal !== null) bits.push(`${info.postsTotal} posts`);
      if (info.filesTotal !== null) bits.push(`${info.filesTotal} files`);
      if (bits.length === 0) return null;
      return { kind: "verified", text: `Counting verified: ${bits.join(", ")}.` };
    }
    case "running": {
      const counted = Math.max(info.postsCounted, info.postsChecked);
      const page = info.page !== null ? `page ${info.page}, ` : "";
      const countedText = counted > 0 ? `${counted} posts counted so far` : "counting posts";
      return {
        kind: "counting_running",
        text: `Counting (${page}${countedText}) while files download: ${info.filesLanded} downloaded, ${info.filesSkipped} already downloaded, ${info.filesFailed} failed.`,
      };
    }
    default:
      // Legacy payload: only the old unverified flag may speak.
      if (info.totalUnverified) {
        return {
          kind: "counting_failed",
          text: `Downloaded — ${platformLabel} cut the counting step, so the total could not be verified. Click Download again to recheck.`,
        };
      }
      return null;
  }
}
