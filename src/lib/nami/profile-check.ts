import type { ProfileCheck } from "$lib/api/nami";

/**
 * Pure formatting for the round-9 profile checker panel. Kept free
 * of Tauri/Svelte imports so it is unit-tested directly; the
 * component renders exactly these rows through i18n keys.
 *
 * Honest-numbers rule: a null count is "not known", never 0 and
 * never omitted silently when the user asked for that split — the
 * row stays and says so. Rows whose count does not apply at all
 * (e.g. other_files when the backend never reports it for this
 * platform) are only shown when a value exists.
 */

export type ProfileCheckRow = {
  /** Stable row id (also the each-block key). */
  id: string;
  /** i18n key for the row label. */
  labelKey: string;
  /** The count, or null when it is not known. */
  value: number | null;
};

const PLATFORM_LABELS: Record<string, string> = {
  tiktok: "TikTok",
  instagram: "Instagram",
  facebook: "Facebook",
  x: "X",
  twitter: "X",
  youtube: "YouTube",
};

export function profileCheckPlatformLabel(platform: string | null | undefined): string {
  if (!platform) return "";
  return PLATFORM_LABELS[platform.toLowerCase()] ?? platform;
}

/**
 * Plain-words source label key. 'profile-stats' and 'partial' must
 * never read like a verified enumeration: the split is unavailable
 * in the first, and the second is explicitly NOT the full total.
 */
export function profileCheckSourceKey(
  source: ProfileCheck["source"] | string | null | undefined,
): string {
  switch (source) {
    case "profile-stats":
      return "nami.check_source_profile_stats";
    case "partial":
      return "nami.check_source_partial";
    case "enumeration":
    default:
      return "nami.check_source_enumeration";
  }
}

function count(v: number | null | undefined): number | null {
  return typeof v === "number" && Number.isFinite(v) && v >= 0 ? Math.floor(v) : null;
}

/**
 * Rows for the result panel, in reading order: total, photo split,
 * video split, other files, then already-on-disk vs new. The
 * photo/video rows always show (null = "not known", which is the
 * honest answer for profile-stats); other_files only when present.
 */
export function profileCheckRows(check: ProfileCheck): ProfileCheckRow[] {
  const rows: ProfileCheckRow[] = [
    { id: "total_posts", labelKey: "nami.check_total_posts", value: count(check.total_posts) },
    { id: "photo_posts", labelKey: "nami.check_photo_posts", value: count(check.photo_posts) },
    { id: "photo_files", labelKey: "nami.check_photo_files", value: count(check.photo_files) },
    { id: "video_posts", labelKey: "nami.check_video_posts", value: count(check.video_posts) },
    { id: "video_files", labelKey: "nami.check_video_files", value: count(check.video_files) },
  ];
  const other = count(check.other_files);
  if (other !== null) {
    rows.push({ id: "other_files", labelKey: "nami.check_other_files", value: other });
  }
  rows.push(
    {
      id: "already_on_disk",
      labelKey: "nami.check_already_on_disk",
      value: count(check.already_on_disk),
    },
    { id: "new_posts", labelKey: "nami.check_new_posts", value: count(check.new_posts) },
  );
  return rows;
}

/** Checked-at as a Date, or null when the timestamp is unusable. */
export function profileCheckCheckedAt(check: ProfileCheck): Date | null {
  const secs = check.checked_at;
  if (typeof secs !== "number" || !Number.isFinite(secs) || secs <= 0) return null;
  return new Date(secs * 1000);
}
