/**
 * Truthful status label for download cards (round 4, item 11).
 *
 * The backend progress forwarder flips an item's phase to "stalled" after
 * ~6 s without byte progress — but during those seconds yt-dlp is often
 * busy: solving YouTube's JS challenges, downloading the player, or sitting
 * in a retry wait. Showing "Stalled — waiting for data" then is a lie.
 *
 * This module derives the DISPLAY phase from the signals the card already
 * has: the raw phase, the current attempt number (command record), and the
 * activity classified from the item's latest log line. "stalled" is kept
 * only when nothing indicates active work.
 */

export type LogActivity = "challenge" | "retry" | "fetching" | "slotwait" | null;

const SLOTWAIT_PATTERNS = [
  /waiting for a yt-dlp slot/i,
  /still waiting for a yt-dlp slot/i,
  /yt-dlp slot acquired after/i,
];

const CHALLENGE_PATTERNS = [
  /solving .*challenge/i,
  /js challenge/i,
  /downloading player/i,
  /challenge solver/i,
];

const RETRY_PATTERNS = [
  /\bretry(ing)?\b/i,
  /attempt \d+ of \d+/i,
  /sleeping \d/i,
  /waiting \d+(\.\d+)?\s*(seconds?|s)\b/i,
];

const FETCHING_PATTERNS = [
  /downloading (webpage|api page|m3u8 information|player)/i,
  /extracting (url|information)/i,
  /fetching/i,
];

/** Classify what the engine is doing from its latest log line. */
export function classifyLogActivity(line: string | null | undefined): LogActivity {
  if (!line) return null;
  if (SLOTWAIT_PATTERNS.some((p) => p.test(line))) return "slotwait";
  if (CHALLENGE_PATTERNS.some((p) => p.test(line))) return "challenge";
  if (RETRY_PATTERNS.some((p) => p.test(line))) return "retry";
  if (FETCHING_PATTERNS.some((p) => p.test(line))) return "fetching";
  return null;
}

export type EffectivePhaseInput = {
  /** The item's raw phase from the backend. */
  phase: string;
  /** Current attempt from the item's command record (1-based). */
  attempt?: number | null;
  /** Activity classified from the item's latest log line. */
  activity?: LogActivity;
};

/**
 * The phase the card should DISPLAY. Any non-"stalled" phase passes
 * through untouched, with one exception (round 5): an item whose latest
 * log line says it is waiting for a yt-dlp slot shows "waiting_slot"
 * while its raw phase is "stalled" OR "fetching_info" — it is queued
 * behind other info fetches, not stalled and not yet fetching. For
 * "stalled": a retry in progress (attempt > 1 or a retry log line)
 * shows "retrying"; active challenge solving shows "solving_checks";
 * an info fetch shows "fetching_info". Only a stall with no sign of
 * active work stays "stalled".
 */
export function effectivePhase(input: EffectivePhaseInput): string {
  if (
    input.activity === "slotwait" &&
    (input.phase === "stalled" || input.phase === "fetching_info")
  ) {
    return "waiting_slot";
  }
  if (input.phase !== "stalled") return input.phase;
  if ((input.attempt ?? 1) > 1) return "retrying";
  switch (input.activity) {
    case "retry":
      return "retrying";
    case "challenge":
      return "solving_checks";
    case "fetching":
      return "fetching_info";
    default:
      return "stalled";
  }
}

/**
 * Whether a card shows its origin line (round 4, item 19): the backend
 * tags items that came from a playlist selection or the batch picker with
 * `origin_label` (e.g. "Playlist: yo new"); ordinary single downloads
 * carry null and show no line.
 */
export function showsOriginLine(originLabel: string | null | undefined): boolean {
  return typeof originLabel === "string" && originLabel.trim().length > 0;
}
