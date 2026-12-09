import { describe, expect, it } from "vitest";
import {
  estimateCacheKey,
  estimateDisplay,
  estimateFormatSize,
  sumEstimates,
  type EstimableFormat,
} from "./size-estimate";

const fmt = (partial: Partial<EstimableFormat> & { format_id: string }): EstimableFormat => ({
  has_video: false,
  has_audio: false,
  ...partial,
});

const formats: EstimableFormat[] = [
  fmt({ format_id: "v2160-vp9", height: 2160, vcodec: "vp09.00.10.08", acodec: "none", filesize: 900, tbr: 900, has_video: true }),
  fmt({ format_id: "v1080-avc", height: 1080, vcodec: "avc1.640028", acodec: "none", filesize: 500, tbr: 500, has_video: true }),
  fmt({ format_id: "v1080-vp9", height: 1080, vcodec: "vp09.00.10.08", acodec: "none", filesize: 450, tbr: 450, has_video: true }),
  fmt({ format_id: "v720-avc", height: 720, vcodec: "avc1.4d401f", acodec: "none", filesize: 250, tbr: 250, has_video: true }),
  fmt({ format_id: "a-m4a", ext: "m4a", acodec: "mp4a.40.2", filesize: 50, tbr: 128, has_audio: true }),
  fmt({ format_id: "a-opus", ext: "webm", acodec: "opus", filesize: 40, tbr: 160, has_audio: true }),
];

describe("estimateFormatSize", () => {
  it("best quality pairs the top video with the m4a audio", () => {
    expect(estimateFormatSize(formats, { quality: "best", mode: "auto" })).toBe(950);
  });

  it("caps at the requested height and honours the codec preference", () => {
    expect(estimateFormatSize(formats, { quality: "1080p", mode: "auto", preferredCodec: "vp9" })).toBe(500);
    expect(estimateFormatSize(formats, { quality: "1080p", mode: "auto", preferredCodec: "h264" })).toBe(550);
    expect(estimateFormatSize(formats, { quality: "720p", mode: "auto" })).toBe(300);
  });

  it("mute mode counts the video stream only; audio mode counts audio only", () => {
    expect(estimateFormatSize(formats, { quality: "1080p", mode: "mute", preferredCodec: "vp9" })).toBe(450);
    expect(estimateFormatSize(formats, { quality: "audio", mode: "audio" })).toBe(50);
  });

  it("returns null when no format carries a usable size", () => {
    const noSizes = formats.map((f) => ({ ...f, filesize: null }));
    expect(estimateFormatSize(noSizes, { quality: "best", mode: "auto" })).toBeNull();
    expect(estimateFormatSize([], { quality: "best", mode: "auto" })).toBeNull();
  });
});

describe("sumEstimates / estimateCacheKey", () => {
  it("sums known estimates and skips unknown ones", () => {
    expect(sumEstimates([100, null, 250, undefined, 0])).toBe(350);
  });

  it("keys the cache per video + quality + mode + codec", () => {
    const a = estimateCacheKey("https://x/1", { quality: "720p", mode: "auto" });
    const b = estimateCacheKey("https://x/1", { quality: "1080p", mode: "auto" });
    expect(a).not.toBe(b);
    expect(a).toBe(estimateCacheKey("https://x/1", { quality: "720p", mode: "auto" }));
  });
});

describe("estimateDisplay (item 15)", () => {
  it("always shows live progress while a run is in flight — never blank", () => {
    expect(estimateDisplay({ running: true, done: 0, totalCount: 47, total: 0, failures: 0 }))
      .toEqual({ kind: "progress", done: 0, total: 47 });
    expect(estimateDisplay({ running: true, done: 46, totalCount: 47, total: 5, failures: 0 }))
      .toEqual({ kind: "progress", done: 46, total: 47 });
  });

  it("the denominator is whatever the run started with (fixed at fetch time)", () => {
    // A mid-run selection change must not rewrite a running label: the run
    // state carries its own totalCount from start to finish.
    const midRun = { running: true, done: 45, totalCount: 47, total: 10, failures: 0 };
    expect(estimateDisplay(midRun)).toEqual({ kind: "progress", done: 45, total: 47 });
  });

  it("a run where every lookup failed says so instead of vanishing", () => {
    expect(estimateDisplay({ running: false, done: 3, totalCount: 3, total: 0, failures: 3 }))
      .toEqual({ kind: "failed" });
  });

  it("a finished run with a total shows the total", () => {
    expect(estimateDisplay({ running: false, done: 3, totalCount: 3, total: 1234, failures: 1 }))
      .toEqual({ kind: "total", total: 1234 });
  });

  it("nothing to estimate stays hidden", () => {
    expect(estimateDisplay({ running: false, done: 0, totalCount: 0, total: 0, failures: 0 }))
      .toEqual({ kind: "hidden" });
  });
});
