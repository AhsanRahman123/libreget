import { describe, expect, it } from "vitest";
import {
  AUDIO_FORMAT_OPTIONS,
  DEFAULT_AUDIO_FORMAT,
  isAudioFormat,
  planEnqueues,
  planNeedsAudioFormat,
} from "./download-plan";

describe("planEnqueues (Download both / ITEM E-in-app)", () => {
  it("expands 'both' into a video enqueue plus an audio enqueue", () => {
    expect(planEnqueues("both")).toEqual([
      { downloadMode: null, part: "video" },
      { downloadMode: "audio", part: "audio" },
    ]);
  });

  it("keeps the single modes as exactly one enqueue", () => {
    expect(planEnqueues("auto")).toEqual([{ downloadMode: null, part: "single" }]);
    expect(planEnqueues("mute")).toEqual([{ downloadMode: "mute", part: "single" }]);
    expect(planEnqueues("audio")).toEqual([{ downloadMode: "audio", part: "audio" }]);
  });

  it("flags only plans with an audio half as needing an audio format", () => {
    expect(planNeedsAudioFormat("both")).toBe(true);
    expect(planNeedsAudioFormat("audio")).toBe(true);
    expect(planNeedsAudioFormat("auto")).toBe(false);
    expect(planNeedsAudioFormat("mute")).toBe(false);
  });
});

describe("audio format options (ITEM E-in-app)", () => {
  it("defaults to Opus and offers AAC (m4a) and MP3", () => {
    expect(DEFAULT_AUDIO_FORMAT).toBe("opus");
    expect(AUDIO_FORMAT_OPTIONS.map((o) => o.value)).toEqual(["opus", "m4a", "mp3"]);
    expect(isAudioFormat("opus")).toBe(true);
    expect(isAudioFormat("m4a")).toBe(true);
    expect(isAudioFormat("mp3")).toBe(true);
    expect(isAudioFormat("flac")).toBe(false);
  });
});
