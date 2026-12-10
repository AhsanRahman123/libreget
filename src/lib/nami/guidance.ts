import type { NamiMediaRecord, PartialReason, StageResult } from "$lib/api/nami";

/**
 * Pure helpers for the Nami guided second-run UI, History folder
 * resolution and History sorting. Kept free of Tauri/Svelte imports so
 * they can be unit-tested directly.
 */

/** Plain-language explanation of a stage's partial reason. */
export function partialReasonMessage(reason: PartialReason | string | null | undefined): string | null {
  switch (reason) {
    case "rate-limit":
      return "the site slowed the app down — waiting before resuming is advised";
    case "timeout":
      return "the connection timed out";
    case "aborted-early":
      return "the run stopped early";
    case "engine-error":
      return "the download engine reported an error";
    default:
      return null;
  }
}

/** Waiting before resuming is only specifically advised for rate limits. */
export function partialReasonAdvisesWait(reason: PartialReason | string | null | undefined): boolean {
  return reason === "rate-limit";
}

/** Suggested pause (seconds) to mention when a stage was rate-limited. */
export const RATE_LIMIT_SUGGESTED_PAUSE_SECONDS = 60;

export function stageStatusLabel(status: StageResult["status"] | string): string {
  switch (status) {
    case "complete":
      return "Complete";
    case "partial":
      return "Finished partly";
    case "failed":
      return "Failed";
    default:
      return status;
  }
}

export function isPartialResult(result: {
  partial?: boolean | null;
  resume_recommended?: boolean | null;
}): boolean {
  return result.partial === true || result.resume_recommended === true;
}

/** True when any stage of a result asks for a resume. */
export function anyStageAdvisesWait(stages: StageResult[] | undefined | null): boolean {
  return (stages ?? []).some((s) => s.resume_recommended && partialReasonAdvisesWait(s.partial_reason));
}

/**
 * Repair a stored history path corrupted by the old backend parsing bug,
 * which produced values like `...\photos\"C:\...\photos\file.jpg` (a quoted
 * absolute path joined onto a folder). The backend now repairs these on
 * read as well; this mirrors that repair so the UI never concatenates or
 * opens the corrupted form. Clean paths pass through unchanged, and a
 * relative path is never glued onto a base directory here.
 */
export function cleanNamiStoredPath(raw: string): string {
  const trimmed = (raw ?? "").trim();
  const qpos = trimmed.lastIndexOf('"');
  if (qpos >= 0) {
    const tail = trimmed.slice(qpos + 1).trim();
    const looksAbsolute =
      tail.startsWith("/") ||
      tail.startsWith("\\\\") ||
      (tail.length > 2 && tail[1] === ":" && (tail[2] === "\\" || tail[2] === "/"));
    if (looksAbsolute) {
      return tail.replace(/"+$/, "");
    }
  }
  return trimmed.replace(/^"+|"+$/g, "");
}

/** The true on-disk file path for a history record. */
export function resolveHistoryFilePath(filePath: string): string {
  return cleanNamiStoredPath(filePath);
}

/**
 * The true containing folder for a history record: the parent directory
 * of the record's own (repaired) absolute file path. Never builds a path
 * by concatenating an output-directory base with record parts.
 */
export function historyFolderPath(filePath: string): string {
  const clean = cleanNamiStoredPath(filePath);
  const lastSlash = Math.max(clean.lastIndexOf("/"), clean.lastIndexOf("\\"));
  return lastSlash > 0 ? clean.substring(0, lastSlash) : clean;
}

export type HistorySortKey = "newest" | "oldest" | "name" | "size" | "platform";

export const HISTORY_SORT_KEYS: HistorySortKey[] = ["newest", "oldest", "name", "size", "platform"];

export function isHistorySortKey(value: unknown): value is HistorySortKey {
  return typeof value === "string" && (HISTORY_SORT_KEYS as string[]).includes(value);
}

function recordName(r: NamiMediaRecord): string {
  if (r.author) return r.author.toLowerCase();
  const clean = cleanNamiStoredPath(r.file_path);
  const base = clean.split(/[\\/]/).pop();
  return (base || r.post_id || "").toLowerCase();
}

/**
 * Sort history records. Supported by the record data: `downloaded_at`
 * (newest/oldest), author-or-filename (name), `file_size` (size, largest
 * first, unknown sizes last) and `platform` (alphabetical). Ties fall
 * back to newest-first so ordering stays stable and predictable.
 */
export function sortHistoryRecords(
  records: NamiMediaRecord[],
  sort: HistorySortKey,
  direction?: "asc" | "desc",
): NamiMediaRecord[] {
  const byNewest = (a: NamiMediaRecord, b: NamiMediaRecord) => b.downloaded_at - a.downloaded_at;
  const sorted = [...records];
  switch (sort) {
    case "oldest":
      sorted.sort((a, b) => a.downloaded_at - b.downloaded_at);
      break;
    case "name":
      sorted.sort((a, b) => recordName(a).localeCompare(recordName(b)) || byNewest(a, b));
      break;
    case "size":
      sorted.sort(
        (a, b) => (b.file_size ?? -1) - (a.file_size ?? -1) || byNewest(a, b),
      );
      break;
    case "platform":
      sorted.sort(
        (a, b) => a.platform.toLowerCase().localeCompare(b.platform.toLowerCase()) || byNewest(a, b),
      );
      break;
    case "newest":
    default:
      sorted.sort(byNewest);
      break;
  }
  // Round 8 two-way doors: the reverse direction is the exact
  // reverse order. Natural directions: newest/size = desc,
  // oldest/name/platform = asc.
  const natural = sort === "newest" || sort === "size" ? "desc" : "asc";
  if (direction && direction !== natural) sorted.reverse();
  return sorted;
}
