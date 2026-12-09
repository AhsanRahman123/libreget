/**
 * Playlist / batch picker row identity and availability (round 4,
 * items 14, 15, 17, 19a). Pure logic, unit-tested in
 * picker-identity.test.ts.
 */

export type PlaylistEntryLike = {
  index: number;
  title: string;
  url: string;
  /** Backend flag (round 4 contract); absent on older payloads. */
  unavailable?: boolean;
  thumbnail_url?: string | null;
  duration_seconds?: number | null;
  uploader?: string | null;
};

const UNAVAILABLE_TITLES = new Set(["[Deleted video]", "[Private video]"]);

/**
 * An entry is unavailable when the backend says so; when the flag is
 * absent, yt-dlp's placeholder titles are the fallback signal.
 */
export function isEntryUnavailable(entry: PlaylistEntryLike): boolean {
  if (entry.unavailable === true) return true;
  return UNAVAILABLE_TITLES.has((entry.title ?? "").trim());
}

export function availableEntries<T extends PlaylistEntryLike>(entries: readonly T[]): T[] {
  return entries.filter((e) => !isEntryUnavailable(e));
}

/**
 * Default picker selection (item 17): only available entries start
 * ticked. Deleted/private entries start unticked and are excluded from
 * the selected count entirely.
 */
export function defaultPlaylistSelection(entries: readonly PlaylistEntryLike[]): Set<number> {
  return new Set(availableEntries(entries).map((e) => e.index));
}

/** Select-all ticks only available entries (item 17). */
export function selectAllAvailable(entries: readonly PlaylistEntryLike[]): Set<number> {
  return defaultPlaylistSelection(entries);
}

/** "N of M selected" — M counts only available entries (item 17). */
export function pickerCounts(
  entries: readonly PlaylistEntryLike[],
  selected: ReadonlySet<number>,
): { selected: number; availableTotal: number } {
  const avail = availableEntries(entries);
  const availIdx = new Set(avail.map((e) => e.index));
  let n = 0;
  for (const idx of selected) if (availIdx.has(idx)) n++;
  return { selected: n, availableTotal: avail.length };
}

/** Seconds → "3:45" / "1:02:03"; null for missing/invalid input. */
export function formatDuration(totalSeconds: number | null | undefined): string | null {
  if (typeof totalSeconds !== "number" || !Number.isFinite(totalSeconds) || totalSeconds < 0) return null;
  const s = Math.round(totalSeconds);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  const mm = h > 0 ? String(m).padStart(2, "0") : String(m);
  const ss = String(sec).padStart(2, "0");
  return h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`;
}

/** Identity resolved for one batch-picker row (item 14). */
export type RowIdentity =
  | { kind: "pending" }
  | {
      kind: "ok";
      title: string;
      author?: string | null;
      thumbnailUrl?: string | null;
      durationSeconds?: number | null;
    }
  | { kind: "failed" };

export type PreviewPayload = {
  url: string;
  title: string;
  author?: string | null;
  thumbnail_url?: string | null;
  duration_seconds?: number | null;
};

/** Map a `media-info-preview` event payload to a row identity. */
export function identityFromPreview(payload: PreviewPayload): RowIdentity {
  if (!payload.title || !payload.title.trim()) return { kind: "failed" };
  return {
    kind: "ok",
    title: payload.title,
    author: payload.author ?? null,
    thumbnailUrl: payload.thumbnail_url ?? null,
    durationSeconds: payload.duration_seconds ?? null,
  };
}

/**
 * Source-type label for a picker/card header (item 19b), driven by the
 * round-3 link classification: a true playlist URL is a playlist; a watch
 * URL whose list is an auto-generated mix is a radio; a watch URL with a
 * real list is a playlist-in-waiting; anything else is a single video.
 */
export type SourceKind = "single" | "playlist" | "radio" | "links";

export function sourceKindForLink(classification: {
  kind: string;
  isMix: boolean;
}): SourceKind {
  if (classification.kind === "playlist") return classification.isMix ? "radio" : "playlist";
  if (classification.kind === "watch-with-list") return classification.isMix ? "radio" : "playlist";
  return "single";
}
