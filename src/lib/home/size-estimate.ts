/**
 * Per-video download size estimation (ITEM 7 / ITEM 12).
 *
 * Reuses the single-download flow's format data — the `get_media_formats`
 * backend command returns yt-dlp formats whose `filesize` already falls back
 * to `filesize_approx` in the backend parser — and approximates the format
 * selection the real download performs (`build_format_selector` in the Rust
 * core): video stream at/below the requested quality height plus the best
 * m4a audio stream, honouring the settings codec preference the same way
 * yt-dlp's format sort does (preferred codec first).
 * Pure logic, unit-tested in size-estimate.test.ts.
 */

export type EstimableFormat = {
  format_id: string;
  ext?: string;
  height?: number | null;
  vcodec?: string | null;
  acodec?: string | null;
  filesize?: number | null;
  tbr?: number | null;
  has_video: boolean;
  has_audio: boolean;
};

export type EstimateOptions = {
  /** "best" | "1080p" | "720p" | … | "audio" (same values as QualityPicker). */
  quality: string;
  mode: "auto" | "audio" | "mute";
  /** Settings codec preference: "none" | "vp9" | "av1" | "h264". */
  preferredCodec?: string | null;
};

export function qualityHeight(quality: string): number | null {
  if (quality === "audio") return null;
  const m = /^(\d+)p$/.exec(quality.trim());
  return m ? parseInt(m[1], 10) : null;
}

function codecRank(vcodec: string | null | undefined, preferred: string | null | undefined): number {
  if (!preferred || preferred === "none") return 0;
  const v = (vcodec ?? "").toLowerCase();
  switch (preferred) {
    case "vp9":
      return v.startsWith("vp9") || v.startsWith("vp09") ? 0 : 1;
    case "av1":
      return v.startsWith("av01") || v.startsWith("av1") ? 0 : 1;
    case "h264":
      return v.startsWith("avc1") || v.startsWith("avc") ? 0 : 1;
    default:
      return 0;
  }
}

function sizeOf(f: EstimableFormat): number | null {
  return typeof f.filesize === "number" && f.filesize > 0 ? f.filesize : null;
}

/** Best audio stream the download would pair: m4a first, then highest bitrate. */
function bestAudio(formats: readonly EstimableFormat[]): EstimableFormat | null {
  const audios = formats.filter((f) => f.has_audio && !f.has_video);
  if (audios.length === 0) return null;
  return [...audios].sort((a, b) => {
    const m4a = (f: EstimableFormat) => (f.ext === "m4a" ? 0 : 1);
    return m4a(a) - m4a(b) || (b.tbr ?? 0) - (a.tbr ?? 0);
  })[0];
}

/**
 * Estimated bytes for one video at the given quality/mode, or null when the
 * formats carry no usable size (caller skips that entry silently).
 */
export function estimateFormatSize(
  formats: readonly EstimableFormat[],
  opts: EstimateOptions,
): number | null {
  if (opts.mode === "audio" || opts.quality === "audio") {
    const audio = bestAudio(formats) ?? formats.find((f) => f.has_audio) ?? null;
    return audio ? sizeOf(audio) : null;
  }

  const cap = qualityHeight(opts.quality);
  const videos = formats.filter(
    (f) => f.has_video && (cap === null || (f.height ?? Infinity) <= cap),
  );
  if (videos.length === 0) return null;

  const ranked = [...videos].sort((a, b) => {
    const codec = codecRank(a.vcodec, opts.preferredCodec) - codecRank(b.vcodec, opts.preferredCodec);
    if (codec !== 0) return codec;
    const height = (b.height ?? 0) - (a.height ?? 0);
    if (height !== 0) return height;
    return (b.tbr ?? 0) - (a.tbr ?? 0);
  });
  const video = ranked[0];
  const videoSize = sizeOf(video);
  if (videoSize === null) return null;
  if (video.has_audio) return videoSize; // combined stream already includes audio
  if (opts.mode === "mute") return videoSize;
  const audio = bestAudio(formats);
  const audioSize = audio ? sizeOf(audio) : null;
  return audioSize === null ? videoSize : videoSize + audioSize;
}

/** Sum of the known per-entry estimates (entries without an estimate are skipped). */
export function sumEstimates(estimates: Iterable<number | null | undefined>): number {
  let total = 0;
  for (const e of estimates) {
    if (typeof e === "number" && Number.isFinite(e) && e > 0) total += e;
  }
  return total;
}

/** Cache key for one video at one quality/mode/codec combination. */
export function estimateCacheKey(url: string, opts: EstimateOptions): string {
  return `${url}\n${opts.quality}\n${opts.mode}\n${opts.preferredCodec ?? "none"}`;
}

/**
 * Estimate label state (round 4, item 15). The label must never go blank
 * while a run is in flight, and a run where every lookup failed must say
 * so plainly instead of silently disappearing.
 *
 * `totalCount` is fixed when the run starts (computed ONCE from the
 * fetched list) — the denominator never changes mid-run.
 */
export type EstimateRunState = {
  running: boolean;
  done: number;
  totalCount: number;
  total: number;
  /** Lookups that threw/timed out during the last completed run. */
  failures: number;
};

export type EstimateDisplay =
  | { kind: "hidden" }
  | { kind: "progress"; done: number; total: number }
  | { kind: "total"; total: number }
  | { kind: "failed" };

export function estimateDisplay(s: EstimateRunState): EstimateDisplay {
  if (s.running) return { kind: "progress", done: s.done, total: s.totalCount };
  if (s.done > 0 && s.failures >= s.done) return { kind: "failed" };
  if (s.totalCount > 0 && s.total > 0) return { kind: "total", total: s.total };
  return { kind: "hidden" };
}

/** Short plain-words reason for an estimate failure, for the label. */
export function estimateFailureReason(error: unknown): string {
  const msg = error instanceof Error ? error.message : String(error ?? "");
  if (/timeout/i.test(msg)) return "timeout";
  if (/unavailable|not found|private|deleted/i.test(msg)) return "unavailable";
  return "error";
}
