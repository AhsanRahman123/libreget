/**
 * Downloads-page sorting + section-wise clear helpers (ITEM 6 / ITEM 13).
 * Pure logic, unit-tested in download-sort.test.ts.
 */

export type DownloadSortMode = "newest" | "oldest" | "name" | "size" | "platform";

/**
 * Sort direction (round 8 two-way doors, finding 66): every sort key
 * works both ways — Size big-first AND small-first, Name A→Z and
 * Z→A. Clicking the active sort flips its direction; choosing a new
 * key starts at that key's natural direction.
 */
export type SortDirection = "asc" | "desc";

export type DownloadSortState = { mode: DownloadSortMode; direction: SortDirection };

export const DOWNLOAD_SORT_KEY = "libreget-download-sort";
export const DOWNLOAD_SORT_DIRECTION_KEY = "libreget-download-sort-direction";
export const DOWNLOAD_SORT_MODES: DownloadSortMode[] = [
  "newest",
  "oldest",
  "name",
  "size",
  "platform",
];

/** The direction a key starts in when first chosen. */
export function defaultSortDirection(mode: DownloadSortMode): SortDirection {
  switch (mode) {
    case "newest":
    case "size":
      return "desc";
    default:
      return "asc";
  }
}

export function flipSortDirection(direction: SortDirection): SortDirection {
  return direction === "asc" ? "desc" : "asc";
}

/**
 * The state after clicking a sort option: clicking the ACTIVE key
 * flips its direction (the two-way door); clicking a different key
 * switches to it at its natural direction.
 */
export function nextSortState(
  current: DownloadSortState,
  clicked: DownloadSortMode,
): DownloadSortState {
  if (clicked === current.mode) {
    return { mode: clicked, direction: flipSortDirection(current.direction) };
  }
  return { mode: clicked, direction: defaultSortDirection(clicked) };
}

export function loadDownloadSort(): DownloadSortMode {
  if (typeof localStorage === "undefined") return "newest";
  try {
    const raw = localStorage.getItem(DOWNLOAD_SORT_KEY);
    if (raw === "oldest" || raw === "name" || raw === "size" || raw === "platform" || raw === "newest") {
      return raw;
    }
  } catch {
    /* localStorage unavailable — fall through to default */
  }
  return "newest";
}

export function saveDownloadSort(sort: DownloadSortMode): void {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(DOWNLOAD_SORT_KEY, sort);
  } catch {
    /* localStorage unavailable — in-memory choice still applies */
  }
}

export function loadDownloadSortState(): DownloadSortState {
  const mode = loadDownloadSort();
  if (typeof localStorage === "undefined") {
    return { mode, direction: defaultSortDirection(mode) };
  }
  try {
    const raw = localStorage.getItem(DOWNLOAD_SORT_DIRECTION_KEY);
    if (raw === "asc" || raw === "desc") return { mode, direction: raw };
  } catch {
    /* localStorage unavailable — fall through to default */
  }
  return { mode, direction: defaultSortDirection(mode) };
}

export function saveDownloadSortState(state: DownloadSortState): void {
  saveDownloadSort(state.mode);
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(DOWNLOAD_SORT_DIRECTION_KEY, state.direction);
  } catch {
    /* localStorage unavailable — in-memory choice still applies */
  }
}

export type SortableDownload = {
  id: number;
  name: string;
  platform?: string;
  /** Size used for the "size" sort: announced total, else bytes on disk so far. */
  totalBytes?: number | null;
  downloadedBytes?: number;
  startedAt?: number;
  startedAtMs?: number | null;
  lastUpdateAt?: number;
  completedAt?: number;
  finishedAt?: number;
};

function positiveFinite(v: number | null | undefined): number | null {
  return typeof v === "number" && Number.isFinite(v) && v > 0 ? v : null;
}

/**
 * Best "when did this finish / last change" timestamp for recency ordering.
 * Restored/history items may lack `lastUpdateAt`, so fall back robustly:
 * lastUpdateAt → completedAt/finishedAt → startedAt → startedAtMs → id
 * (ids are allocated monotonically, so a larger id is the newer item).
 */
export function recencyTimestamp(item: SortableDownload): number {
  return (
    positiveFinite(item.lastUpdateAt) ??
    positiveFinite(item.completedAt) ??
    positiveFinite(item.finishedAt) ??
    positiveFinite(item.startedAt) ??
    positiveFinite(item.startedAtMs) ??
    item.id
  );
}

export function downloadSize(item: SortableDownload): number {
  return positiveFinite(item.totalBytes) ?? positiveFinite(item.downloadedBytes) ?? 0;
}

/**
 * Base comparison in each key's NATURAL direction (newest = newest
 * first, size = biggest first, name/platform = A→Z, oldest = oldest
 * first). `compareDownloads` flips it when the chosen direction is
 * the reverse of natural, so every key truly works both ways.
 */
function compareDownloadsNatural(
  a: SortableDownload,
  b: SortableDownload,
  mode: DownloadSortMode,
): number {
  switch (mode) {
    case "oldest":
      return recencyTimestamp(a) - recencyTimestamp(b) || a.id - b.id;
    case "name":
      return a.name.localeCompare(b.name) || recencyTimestamp(b) - recencyTimestamp(a);
    case "size":
      return downloadSize(b) - downloadSize(a) || recencyTimestamp(b) - recencyTimestamp(a);
    case "platform":
      return (
        (a.platform ?? "").localeCompare(b.platform ?? "") ||
        recencyTimestamp(b) - recencyTimestamp(a)
      );
    case "newest":
    default:
      return recencyTimestamp(b) - recencyTimestamp(a) || b.id - a.id;
  }
}

export function compareDownloads(
  a: SortableDownload,
  b: SortableDownload,
  mode: DownloadSortMode,
  direction: SortDirection = defaultSortDirection(mode),
): number {
  const base = compareDownloadsNatural(a, b, mode);
  return direction === defaultSortDirection(mode) ? base : -base;
}

export function sortDownloads<T extends SortableDownload>(
  items: readonly T[],
  mode: DownloadSortMode,
  direction: SortDirection = defaultSortDirection(mode),
): T[] {
  return [...items].sort((a, b) => compareDownloads(a, b, mode, direction));
}

/* ── Section-wise clear (ITEM 13) ─────────────────────────────────────── */

export type ClearScope = "completed" | "failed" | "all";

/** The backend scope matching the Downloads page's active status filter. */
export function clearScopeForFilter(filter: string): ClearScope {
  if (filter === "failed") return "failed";
  if (filter === "completed") return "completed";
  return "all";
}

/**
 * Exact number of items a clear with `scope` will remove, counted from the
 * current store list. Mirrors the backend contract:
 * "completed" → Complete only, "failed" → Error only (Cancelled is NOT
 * failed), "all" → Complete + Error + Cancelled.
 */
export function countForClearScope(
  items: readonly { status: string }[],
  scope: ClearScope,
): number {
  let n = 0;
  for (const item of items) {
    if (scope === "completed" && item.status === "complete") n++;
    else if (scope === "failed" && item.status === "error") n++;
    else if (
      scope === "all" &&
      (item.status === "complete" || item.status === "error" || item.status === "cancelled")
    ) {
      n++;
    }
  }
  return n;
}
