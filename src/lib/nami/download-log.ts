import type { DownloadLogEntry, Profile } from "$lib/api/nami";
import { parseProfileUrl } from "$lib/utils/nami_parser";

/**
 * Pure helpers for the FIXED12 per-profile download log panel.
 * Kept free of Tauri/Svelte imports so they are unit-tested
 * directly; the component renders exactly what these return.
 */

/** Entries fetched per page (first load and each "Load more"). */
export const DOWNLOAD_LOG_PAGE_SIZE = 50;

/**
 * The username the backend keys the log by. Saved profiles usually
 * carry one; when they do not, derive it from the profile URL the
 * same way the rest of Nami does. Empty string means "cannot tell"
 * — the panel says so plainly instead of querying a wrong log.
 */
export function resolveLogUsername(profile: Pick<Profile, "username" | "url">): string {
  const direct = (profile.username ?? "").trim().replace(/^@/, "");
  if (direct) return direct;
  return parseProfileUrl(profile.url).username;
}

/**
 * Log timestamps are Unix seconds (the convention everywhere else
 * in Nami). A value far too large for seconds is read as
 * milliseconds, so a backend unit slip shows a true date instead
 * of a year-50000 one. Null/0/invalid means "never" — not epoch.
 */
export function logTimestampToDate(timestamp: number | null | undefined): Date | null {
  if (typeof timestamp !== "number" || !Number.isFinite(timestamp) || timestamp <= 0) {
    return null;
  }
  const ms = timestamp > 1e11 ? timestamp : timestamp * 1000;
  const date = new Date(ms);
  return Number.isNaN(date.getTime()) ? null : date;
}

/** Locale date+time for a log timestamp, or null when there is none. */
export function formatLogTime(
  timestamp: number | null | undefined,
  locale?: string,
): string | null {
  const date = logTimestampToDate(timestamp);
  if (!date) return null;
  return date.toLocaleString(locale, {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
  });
}

/**
 * Shorten a long media ID/title from the middle, keeping both ends
 * (IDs differ at either end). The full value stays available via
 * the element's title attribute in the panel.
 */
export function truncateMiddle(value: string, maxLength = 42): string {
  if (value.length <= maxLength) return value;
  if (maxLength < 5) return value.slice(0, maxLength);
  const keep = maxLength - 1; // room for the ellipsis
  const head = Math.ceil(keep / 2);
  const tail = Math.floor(keep / 2);
  return `${value.slice(0, head)}…${value.slice(value.length - tail)}`;
}

/**
 * One plain meta line for an entry: only the parts that exist, in
 * a fixed order, never an empty separator or a repeated word.
 */
export function downloadLogEntryMeta(entry: DownloadLogEntry): string {
  const parts = [entry.mediaKind, entry.format, entry.quality, entry.status, entry.source]
    .map((part) => (part ?? "").trim())
    .filter((part, index, all) => part.length > 0 && all.indexOf(part) === index);
  return parts.join(" · ");
}

/**
 * Whether another page exists. True only when the summary total
 * says more remain AND the last page came back full — a short page
 * is the end even if the total moved under us (e.g. a clear in
 * another window), so "Load more" never pages into emptiness.
 */
export function hasMoreLogEntries(
  loadedCount: number,
  total: number | null | undefined,
  lastPageSize: number,
  pageSize = DOWNLOAD_LOG_PAGE_SIZE,
): boolean {
  if (lastPageSize < pageSize) return false;
  if (typeof total !== "number" || !Number.isFinite(total)) return lastPageSize >= pageSize;
  return loadedCount < total;
}

/** Dated filename for an exported log, e.g. libreget-download-log-2026-12-19.json */
export function downloadLogExportFilename(now = new Date()): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  const day = `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
  return `libreget-download-log-${day}.json`;
}
