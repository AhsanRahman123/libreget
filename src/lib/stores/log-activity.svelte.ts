import { classifyLogActivity, type LogActivity } from "$lib/download-status-label";

/**
 * Latest-log-line activity per download id (round 4, item 11).
 * DownloadLog already tracks each card's newest log line; it publishes the
 * classified activity here so DownloadPhases (a sibling component) can
 * derive a truthful display phase for "stalled" items.
 */
let activityById = $state(new Map<number, LogActivity>());

export function setLogActivity(id: number, line: string | null | undefined) {
  const next = classifyLogActivity(line);
  if ((activityById.get(id) ?? null) === next) return;
  const copy = new Map(activityById);
  if (next === null) copy.delete(id);
  else copy.set(id, next);
  activityById = copy;
}

export function getLogActivity(id: number): LogActivity {
  return activityById.get(id) ?? null;
}
