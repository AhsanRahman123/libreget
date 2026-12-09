import { describe, expect, it } from "vitest";
import { classifyLogActivity, effectivePhase, showsOriginLine } from "./download-status-label";

describe("classifyLogActivity (item 11)", () => {
  it("recognises JS challenge solving", () => {
    expect(classifyLogActivity("[youtube] Solving JS challenges using node")).toBe("challenge");
    expect(classifyLogActivity("[youtube] Downloading player 9f4c2a")).toBe("challenge");
  });

  it("recognises retry waits", () => {
    expect(classifyLogActivity("Retrying (attempt 2 of 5)")).toBe("retry");
    expect(classifyLogActivity("[download] Sleeping 10 seconds ...")).toBe("retry");
  });

  it("recognises info fetching", () => {
    expect(classifyLogActivity("[youtube] Downloading webpage")).toBe("fetching");
    expect(classifyLogActivity("[info] Fetching formats")).toBe("fetching");
  });

  it("recognises yt-dlp slot waits (round 5)", () => {
    expect(classifyLogActivity("Waiting for a yt-dlp slot…")).toBe("slotwait");
    expect(classifyLogActivity("Still waiting for a yt-dlp slot (12s)")).toBe("slotwait");
    expect(classifyLogActivity("yt-dlp slot acquired after 8s")).toBe("slotwait");
  });

  it("returns null for ordinary progress and empty lines", () => {
    expect(classifyLogActivity("[download]  42.1% of 10.00MiB at 1.2MiB/s")).toBeNull();
    expect(classifyLogActivity("")).toBeNull();
    expect(classifyLogActivity(null)).toBeNull();
    expect(classifyLogActivity(undefined)).toBeNull();
  });
});

describe("effectivePhase (item 11)", () => {
  it("passes non-stalled phases through untouched", () => {
    expect(effectivePhase({ phase: "downloading", attempt: 3, activity: "retry" })).toBe("downloading");
    expect(effectivePhase({ phase: "fetching_info" })).toBe("fetching_info");
    expect(effectivePhase({ phase: "waiting_rate_limit", activity: "challenge" })).toBe("waiting_rate_limit");
  });

  it("a stall during challenge solving is working, not stalled", () => {
    expect(effectivePhase({ phase: "stalled", activity: "challenge" })).toBe("solving_checks");
  });

  it("a stall in a retry wait reads as retrying", () => {
    expect(effectivePhase({ phase: "stalled", activity: "retry" })).toBe("retrying");
    expect(effectivePhase({ phase: "stalled", attempt: 2 })).toBe("retrying");
    expect(effectivePhase({ phase: "stalled", attempt: 4, activity: "challenge" })).toBe("retrying");
  });

  it("a stall during an info fetch reads as fetching info", () => {
    expect(effectivePhase({ phase: "stalled", activity: "fetching" })).toBe("fetching_info");
  });

  it("a slot wait reads as waiting for its turn, from stalled or fetching_info (round 5)", () => {
    expect(effectivePhase({ phase: "stalled", activity: "slotwait" })).toBe("waiting_slot");
    expect(effectivePhase({ phase: "fetching_info", activity: "slotwait" })).toBe("waiting_slot");
  });

  it("a slot wait does not override a phase that is past the info fetch (round 5)", () => {
    expect(effectivePhase({ phase: "downloading", activity: "slotwait" })).toBe("downloading");
    expect(effectivePhase({ phase: "merging", activity: "slotwait" })).toBe("merging");
  });

  it("a stall with no sign of active work stays stalled", () => {
    expect(effectivePhase({ phase: "stalled" })).toBe("stalled");
    expect(effectivePhase({ phase: "stalled", attempt: 1, activity: null })).toBe("stalled");
  });
});

describe("showsOriginLine (item 19)", () => {
  it("shows only for a present, non-empty label", () => {
    expect(showsOriginLine("Playlist: yo new")).toBe(true);
    expect(showsOriginLine("Batch")).toBe(true);
    expect(showsOriginLine(null)).toBe(false);
    expect(showsOriginLine(undefined)).toBe(false);
    expect(showsOriginLine("")).toBe(false);
    expect(showsOriginLine("   ")).toBe(false);
  });
});
