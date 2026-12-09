/**
 * Download dispatch plans for the Home page (ITEM E-in-app / ITEM C).
 *
 * "Download both" is not an engine mode: it is two enqueues through the
 * existing `download_from_url` dispatch — one video download at the chosen
 * quality and one audio-only download at the chosen audio format. This
 * module is the pure plan the page (single + batch) executes, so both
 * paths enqueue identically.
 */

export type SingleDownloadMode = "auto" | "audio" | "mute";
export type HomeDownloadMode = SingleDownloadMode | "both";

/** Audio formats offered beside the video choices. Opus is the default. */
export const AUDIO_FORMAT_OPTIONS = [
  { value: "opus", labelKey: "librebox.audio_format_opus" },
  { value: "m4a", labelKey: "librebox.audio_format_aac" },
  { value: "mp3", labelKey: "librebox.audio_format_mp3" },
] as const;

export type AudioFormat = (typeof AUDIO_FORMAT_OPTIONS)[number]["value"];

export const DEFAULT_AUDIO_FORMAT: AudioFormat = "opus";

export function isAudioFormat(value: string): value is AudioFormat {
  return AUDIO_FORMAT_OPTIONS.some((o) => o.value === value);
}

export type PlannedEnqueue = {
  /** Value passed as `downloadMode` to download_from_url (null = video/auto). */
  downloadMode: string | null;
  /** Which half of a "both" pair this is (video half uses the chosen quality). */
  part: "video" | "audio" | "single";
};

/**
 * Expand the chosen mode into the enqueues to dispatch for ONE url.
 *  - auto/mute → one enqueue as-is;
 *  - audio → one audio-only enqueue;
 *  - both → video enqueue (downloadMode null, chosen quality) + audio
 *    enqueue (downloadMode "audio").
 */
export function planEnqueues(mode: HomeDownloadMode): PlannedEnqueue[] {
  switch (mode) {
    case "both":
      return [
        { downloadMode: null, part: "video" },
        { downloadMode: "audio", part: "audio" },
      ];
    case "audio":
      return [{ downloadMode: "audio", part: "audio" }];
    case "mute":
      return [{ downloadMode: "mute", part: "single" }];
    case "auto":
    default:
      return [{ downloadMode: null, part: "single" }];
  }
}

/** Whether a plan includes an audio-only enqueue (audio format applies). */
export function planNeedsAudioFormat(mode: HomeDownloadMode): boolean {
  return planEnqueues(mode).some((p) => p.part === "audio");
}
