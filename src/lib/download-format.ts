export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

export function formatSpeed(bytesPerSec: number): string {
  if (bytesPerSec <= 0) return "0 KB/s";
  if (bytesPerSec < 1024 * 1024) return `${(bytesPerSec / 1024).toFixed(0)} KB/s`;
  return `${(bytesPerSec / (1024 * 1024)).toFixed(1)} MB/s`;
}

/* ── Batch / playlist items (ITEM 8) ──────────────────────────────────── */

/** True for raw yt-dlp segment status text that must never be shown as a status line. */
export function isRawSegmentStatusText(text: string | null | undefined): boolean {
  if (!text) return false;
  return /dashsegments/i.test(text) || /^\s*\[dash/i.test(text);
}

export type BatchSummary = {
  downloaded: number;
  total: number;
  missing: number;
  /** Names/positions of failed or unavailable entries, only when the source lines actually identify them. */
  unavailable: string[];
};

const UNAVAILABLE_LINE =
  /unavailable|not available|private video|deleted video|failed to download|error downloading/i;

/**
 * Extract the entries a batch log identifies as failed/unavailable.
 * Returns the cleaned line text (position/title/ID as written) — never invents names.
 */
export function extractUnavailableEntries(lines: readonly string[]): string[] {
  const out: string[] = [];
  for (const raw of lines) {
    if (!UNAVAILABLE_LINE.test(raw)) continue;
    const cleaned = raw.replace(/^\s*\[[^\]]*\]\s*/, "").trim().slice(0, 160);
    if (cleaned && !out.includes(cleaned)) out.push(cleaned);
  }
  return out;
}

/**
 * Per-item outcome summary for a completed batch parent:
 * downloaded = file_count, total = batch_count. `unavailable` is populated
 * only from `lines` (the item's log/error text) when they identify entries.
 */
export function batchSummary(
  item: { fileCount?: number | null; batchCount?: number | null; error?: string | null },
  lines: readonly string[] = [],
): BatchSummary | null {
  const total = item.batchCount ?? null;
  if (!total || total <= 1) return null;
  const downloaded = Math.min(item.fileCount ?? 0, total);
  const source = item.error ? [...lines, item.error] : lines;
  return {
    downloaded,
    total,
    missing: Math.max(0, total - downloaded),
    unavailable: extractUnavailableEntries(source),
  };
}

export function formatEta(seconds: number | null | undefined): string {
  if (seconds == null || seconds <= 0 || !Number.isFinite(seconds)) return "";
  if (seconds < 60) return `${Math.round(seconds)}s`;
  if (seconds < 3600) {
    const m = Math.floor(seconds / 60);
    const s = Math.round(seconds % 60);
    return s > 0 ? `${m}m ${s}s` : `${m}m`;
  }
  const h = Math.floor(seconds / 3600);
  const m = Math.round((seconds % 3600) / 60);
  return m > 0 ? `${h}h ${m}m` : `${h}h`;
}
