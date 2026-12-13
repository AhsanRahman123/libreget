import {
  mergeNamiPullInfo,
  monotonicPercent,
  namiPercent,
  normalizePercent,
  type MaybePercent,
  type NamiProgressPayload,
  type NamiPullInfo,
} from "../download-progress";

export type { MaybePercent, NamiPullInfo };

export type DownloadStatus = "queued" | "downloading" | "paused" | "complete" | "error" | "cancelled" | "seeding";

export type QueueKind =
  | "video"
  | "audio"
  | "image"
  | "pdf"
  | "book"
  | "webpage"
  | "telegram_media"
  | "course_lesson"
  | "generic";

type BaseItem = {
  id: number;
  name: string;
  /**
   * Round 8: percent is null when no true total is known — the card
   * then shows counts and an indeterminate bar, never an invented
   * number (findings 48/50/54).
   */
  percent: MaybePercent;
  status: DownloadStatus;
  error?: string;
  startedAt: number;
  lastUpdateAt: number;
  /** When the item reached a terminal state (complete/error/cancelled), if known. */
  completedAt?: number;
  queueKind?: QueueKind;
  external?: boolean;
};

export type CourseDownloadItem = BaseItem & {
  kind: "course";
  currentModule: string;
  currentPage: string;
  bytesDownloaded: number;
  speed: number;
  totalPages: number;
  completedPages: number;
  totalModules: number;
  currentModuleIndex: number;
};

/** Stream (formato) que o yt-dlp está baixando; vem de `%(info.*)s` no template de progresso. */
export type StreamInfo = {
  format_id: string;
  height?: number;
  width?: number;
  fps?: number;
  vcodec?: string;
  acodec?: string;
  ext?: string;
  filesize?: number;
  format_note?: string;
};

/** Último comando yt-dlp rodado para o item, já redigido no backend. */
export type CommandRecord = {
  program: string;
  args: string[];
  display: string;
  attempt: number;
  max_attempts: number;
  player_client?: string;
  connections: number;
  engine: string;
  overridden: boolean;
};

export type GenericDownloadItem = BaseItem & {
  kind: "generic";
  platform: string;
  speed: number;
  downloadedBytes: number;
  totalBytes: number | null;
  phase: string;
  etaSeconds?: number | null;
  filePath?: string;
  fileCount?: number;
  canPause?: boolean;
  thumbnail_url?: string | null;
  quality?: string | null;
  downloadMode?: string | null;
  author?: string | null;
  durationSeconds?: number | null;
  stream?: StreamInfo | null;
  streamsDone?: StreamInfo[];
  plannedFormats?: string[] | null;
  fragmentIndex?: number | null;
  fragmentCount?: number | null;
  startedAtMs?: number | null;
  command?: CommandRecord | null;
  batchIndex?: number | null;
  batchCount?: number | null;
  batchCurrentTitle?: string | null;
  /** Real on-disk size reported by the backend (file_size_bytes). */
  fileSizeBytes?: number | null;
  /** Round 4: set when a "completed" item was already on disk (a skip). */
  skipReason?: string | null;
  /** Round 4: non-fatal note for the card (e.g. subtitles rate-limited). */
  warning?: string | null;
  /** Round 4 (item 19): where the item came from, e.g. "Playlist: yo new". */
  originLabel?: string | null;
  /** Round 7: control key for external citizens (Telegram transfer key),
   *  so Downloads-page pause/resume/cancel can reach the owning plugin. */
  externalKey?: string | null;
  /** Round 8: true for Nami profile pulls (retry/undo route to Nami). */
  namiPull?: boolean;
  /** Round 8: live/final Nami accounting (posts/files/skipped/failed). */
  nami?: NamiPullInfo | null;
};

export type GenericProgressExtra = {
  stream?: StreamInfo | null;
  fragmentIndex?: number | null;
  fragmentCount?: number | null;
  plannedFormats?: string[] | null;
  fileCount?: number | null;
  /** Round 8: Nami accounting carried on a progress update. */
  nami?: NamiPullInfo | null;
  namiPull?: boolean;
};

export type DownloadItem = CourseDownloadItem | GenericDownloadItem;

export type SpeedPoint = { t: number; bps: number };

const SPEED_SMOOTHING = 0.3;
const SPEED_HISTORY_MAX = 60;

let downloads = $state(new Map<number, DownloadItem>());
const speedHistory = new Map<number, SpeedPoint[]>();
const suppressedGenericIds = new Set<number>();
/** Ids the user removed/cleared: queue snapshots must not re-add them. */
const userRemovedGenericIds = new Set<number>();
let flushScheduled = false;

function pushSpeedPoint(id: number, bps: number) {
  let arr = speedHistory.get(id);
  if (!arr) {
    arr = [];
    speedHistory.set(id, arr);
  }
  arr.push({ t: Date.now(), bps });
  if (arr.length > SPEED_HISTORY_MAX) {
    arr.splice(0, arr.length - SPEED_HISTORY_MAX);
  }
}

export function getSpeedHistory(id: number): SpeedPoint[] {
  return speedHistory.get(id) ?? [];
}

function clearSpeedHistory(id: number) {
  speedHistory.delete(id);
}

function scheduleFlush() {
  if (flushScheduled) return;
  flushScheduled = true;
  requestAnimationFrame(() => {
    flushScheduled = false;
    downloads = new Map(downloads);
  });
}

function flushNow() {
  flushScheduled = false;
  downloads = new Map(downloads);
}

export function getDownloads(): Map<number, DownloadItem> {
  return downloads;
}

export type DownloadCounts = {
  active: number;
  queued: number;
  badge: number;
  paused: number;
  finished: number;
};

export function getCounts(): DownloadCounts {
  let active = 0, queued = 0, paused = 0, finished = 0;
  for (const item of downloads.values()) {
    switch (item.status) {
      case "downloading":
      case "seeding": active++; break;
      case "queued": queued++; break;
      case "paused": paused++; break;
      case "complete":
      case "cancelled":
      case "error": finished++; break;
    }
  }
  return { active, queued, badge: active + queued, paused, finished };
}

export function getActiveCount(): number {
  return getCounts().active;
}

export function getQueuedCount(): number {
  return getCounts().queued;
}

export function getBadgeCount(): number {
  return getCounts().badge;
}

export function getPausedCount(): number {
  return getCounts().paused;
}

export function upsertProgress(
  courseId: number,
  courseName: string,
  percent: number,
  currentModule: string,
  currentPage: string,
  downloadedBytes: number,
  totalPages: number,
  completedPages: number,
  totalModules: number,
  currentModuleIndex: number,
) {
  const now = Date.now();
  const existing = downloads.get(courseId);

  let speed = 0;
  if (existing && existing.kind === "course" && existing.bytesDownloaded > 0 && downloadedBytes > existing.bytesDownloaded) {
    const dt = (now - existing.lastUpdateAt) / 1000;
    if (dt > 0.1) {
      const instantSpeed = (downloadedBytes - existing.bytesDownloaded) / dt;
      speed = existing.speed > 0
        ? existing.speed * (1 - SPEED_SMOOTHING) + instantSpeed * SPEED_SMOOTHING
        : instantSpeed;
    } else {
      speed = existing.speed;
    }
  }

  downloads.set(courseId, {
    kind: "course",
    id: courseId,
    name: courseName,
    percent: normalizePercent(percent),
    currentModule,
    currentPage,
    status: "downloading",
    startedAt: existing?.startedAt ?? now,
    bytesDownloaded: downloadedBytes,
    lastUpdateAt: now,
    speed,
    totalPages,
    completedPages,
    totalModules,
    currentModuleIndex,
  });
  pushSpeedPoint(courseId, speed);
  scheduleFlush();
}

export function markComplete(courseName: string, success: boolean, error?: string) {
  for (const [id, item] of downloads) {
    if (item.name === courseName) {
      const base = {
        ...item,
        percent: success ? 100 : item.percent,
        status: (success ? "complete" : "error") as DownloadStatus,
        error,
        lastUpdateAt: Date.now(),
      };
      if (item.kind === "course") {
        downloads.set(id, { ...base, kind: "course", speed: 0 } as CourseDownloadItem);
      } else {
        downloads.set(id, base as GenericDownloadItem);
      }
      clearSpeedHistory(id);
      flushNow();
      break;
    }
  }
}

/**
 * Remove only the items a backend clear scope covers, from the local store.
 * The Downloads page clears through the `clear_finished_downloads` backend
 * command (which is authoritative); this mirrors its scope locally for
 * non-queue items (courses) the backend does not track:
 * "completed" → complete only, "failed" → error only (cancelled is NOT
 * failed), "all" → complete + error + cancelled.
 */
export type ClearFinishedScope = "completed" | "failed" | "all";

/**
 * FIXED11 clear scope: ONLY finished cards. Active, paused, queued
 * and seeding are never in scope, whatever the filter says.
 */
export function isClearFinishedStatus(
  status: DownloadStatus,
  scope: ClearFinishedScope = "all",
): boolean {
  if (scope === "completed") return status === "complete";
  if (scope === "failed") return status === "error";
  return status === "complete" || status === "error" || status === "cancelled";
}

export function selectClearFinished<T extends { status: DownloadStatus }>(
  items: readonly T[],
  scope: ClearFinishedScope = "all",
): T[] {
  return items.filter((item) => isClearFinishedStatus(item.status, scope));
}

/**
 * Remove the scoped finished cards locally and return them, so the
 * caller can offer Undo (two-way doors: clear must be reversible).
 */
export function clearFinished(
  scope: ClearFinishedScope = "all",
): DownloadItem[] {
  const removed: DownloadItem[] = [];
  for (const [id, item] of downloads) {
    if (isClearFinishedStatus(item.status, scope)) {
      downloads.delete(id);
      clearSpeedHistory(id);
      // Tombstone: a lagging queue snapshot must not resurrect a
      // card the user just cleared (see syncQueueState).
      if (item.kind === "generic") userRemovedGenericIds.add(id);
      removed.push(item);
    }
  }
  if (removed.length > 0) flushNow();
  return removed;
}

/**
 * Undo a clear: put the exact cleared cards back. Restored generic
 * cards are marked external so a queue snapshot that no longer
 * holds them (the backend clear already ran) cannot wipe them.
 */
export function restoreClearedDownloads(items: readonly DownloadItem[]): number {
  let restored = 0;
  for (const item of items) {
    if (downloads.has(item.id)) continue;
    userRemovedGenericIds.delete(item.id);
    suppressedGenericIds.delete(item.id);
    downloads.set(
      item.id,
      item.kind === "generic" ? { ...item, external: true } : item,
    );
    restored++;
  }
  if (restored > 0) flushNow();
  return restored;
}

export function getFinishedCount(): number {
  let n = 0;
  for (const item of downloads.values()) {
    if (item.status === "complete" || item.status === "error" || item.status === "cancelled") n++;
  }
  return n;
}

type QueueItemInfo = {
  id: number;
  url: string;
  platform: string;
  title: string;
  status: { type: string; data?: unknown };
  /** Round 8 backend contract: null when no true total is known. */
  percent: number | null;
  speed_bytes_per_sec: number;
  downloaded_bytes: number;
  total_bytes: number | null;
  file_path: string | null;
  file_size_bytes: number | null;
  file_count: number | null;
  thumbnail_url: string | null;
  kind?: QueueKind;
  external?: boolean;
  eta_seconds?: number | null;
  quality?: string | null;
  download_mode?: string | null;
  author?: string | null;
  duration_seconds?: number | null;
  phase?: string | null;
  stream?: StreamInfo | null;
  streams_done?: StreamInfo[];
  planned_formats?: string[] | null;
  fragment_index?: number | null;
  fragment_count?: number | null;
  started_at_ms?: number | null;
  command?: CommandRecord | null;
  batch_index?: number | null;
  batch_count?: number | null;
  batch_current_title?: string | null;
  skip_reason?: string | null;
  warning?: string | null;
  origin_label?: string | null;
  /** Round 8: Nami pull accounting, when this item is a profile pull.
   *  Defensive: flat fields and/or a nested payload are both read. */
  nami_pull?: boolean | null;
  nami?: NamiProgressPayload | null;
  stage?: string | null;
  posts_total?: number | null;
  posts_checked?: number | null;
  files_total?: number | null;
  files_landed?: number | null;
  files_skipped?: number | null;
  files_failed?: number | null;
  failed_ids?: readonly (string | number)[] | null;
  current_file?: string | null;
  /** Round 9: counting was cut short; totals unverified. */
  total_unverified?: boolean | null;
  /** FIXED11 counting contract (camelCase, all optional). */
  countingState?: string | null;
  counting_state?: string | null;
  postsTotal?: number | null;
  filesTotal?: number | null;
  checkedNewest?: number | null;
  checked_newest?: number | null;
  stoppedEarly?: boolean | null;
  stopped_early?: boolean | null;
  totalOnDisk?: number | null;
  total_on_disk?: number | null;
  filesDownloaded?: number | null;
  filesSkipped?: number | null;
  filesFailed?: number | null;
  external_key?: string | null;
  externalKey?: string | null;
};

/** Extract Nami accounting from a queue item, if it carries any. */
function namiInfoFromQueueItem(
  qi: QueueItemInfo,
  prev: NamiPullInfo | null | undefined,
): NamiPullInfo | null {
  const flat: NamiProgressPayload = {
    stage: qi.stage,
    posts_total: qi.posts_total,
    posts_checked: qi.posts_checked,
    files_total: qi.files_total,
    files_landed: qi.files_landed ?? qi.file_count,
    files_skipped: qi.files_skipped,
    files_failed: qi.files_failed,
    failed_ids: qi.failed_ids,
    current_file: qi.current_file,
    total_unverified: qi.total_unverified,
    percent: qi.percent,
    countingState: qi.countingState ?? qi.counting_state,
    postsTotal: qi.postsTotal,
    filesTotal: qi.filesTotal,
    checkedNewest: qi.checkedNewest ?? qi.checked_newest,
    stoppedEarly: qi.stoppedEarly ?? qi.stopped_early,
    totalOnDisk: qi.totalOnDisk ?? qi.total_on_disk,
    filesDownloaded: qi.filesDownloaded,
    filesSkipped: qi.filesSkipped,
    filesFailed: qi.filesFailed,
  };
  const hasFlat = [
    qi.stage, qi.posts_total, qi.posts_checked, qi.files_total,
    qi.files_landed, qi.files_skipped, qi.files_failed, qi.current_file,
    qi.total_unverified, qi.countingState, qi.counting_state,
    qi.checkedNewest, qi.totalOnDisk,
  ].some((v) => v !== null && v !== undefined);
  if (!qi.nami && !hasFlat && !qi.nami_pull) return prev ?? null;
  return mergeNamiPullInfo(prev, { ...flat, ...(qi.nami ?? {}) });
}

function queueStatusToDownloadStatus(status: { type: string; data?: unknown }): DownloadStatus {
  switch (status.type) {
    case "Queued": return "queued";
    case "Active": return "downloading";
    case "Paused": return "paused";
    case "Seeding": return "seeding";
    case "Complete": return "complete";
    case "Error": return "error";
    case "Cancelled": return "cancelled";
    default: return "queued";
  }
}

/**
 * Terminal-status precedence for merges: Cancelled is terminal — once an
 * item is cancelled (optimistically or by the backend), a stale event must
 * never flip it to Error (or resurrect it to an active state).
 */
export function isTerminalStatus(status: DownloadStatus): boolean {
  return status === "complete" || status === "error" || status === "cancelled";
}

export function mergeStatus(existing: DownloadStatus | undefined, incoming: DownloadStatus): DownloadStatus {
  if (existing === "cancelled") return "cancelled";
  return incoming;
}

function extractError(status: { type: string; data?: unknown }): string | undefined {
  if (status.type === "Error" && status.data && typeof status.data === "object" && "message" in (status.data as Record<string, unknown>)) {
    return (status.data as { message: string }).message;
  }
  if (status.type === "Error" && typeof status.data === "string") {
    return status.data;
  }
  return undefined;
}

export function syncQueueState(items: QueueItemInfo[]) {
  const now = Date.now();
  const queueIds = new Set(items.map(i => i.id));

  for (const [id, item] of downloads) {
    // Round 7: external citizens (Telegram transfers, Nami pulls) are
    // not in the backend queue snapshot by design. Deleting them here
    // was the wipe half of the Telegram flicker/reappear loop: card
    // deleted + suppressed on any queue sync, then re-registered by
    // the next progress event.
    if (item.kind === "generic" && !item.external && !queueIds.has(id)) {
      downloads.delete(id);
      clearSpeedHistory(id);
      suppressedGenericIds.add(id);
    }
  }

  for (const qi of items) {
    // A card the user removed/cleared stays removed even if a
    // lagging snapshot still carries it.
    if (userRemovedGenericIds.has(qi.id)) continue;
    suppressedGenericIds.delete(qi.id);
    const existing = downloads.get(qi.id);
    const prevGeneric = existing?.kind === "generic" ? existing : undefined;
    // Cancelled is terminal in the merge: a stale Error/Active event for an
    // item the user already cancelled must not flip it (ITEM 13ii).
    const dlStatus = mergeStatus(prevGeneric?.status, queueStatusToDownloadStatus(qi.status));

    let speed = qi.speed_bytes_per_sec;
    if (existing && existing.kind === "generic" && existing.speed > 0 && speed > 0) {
      speed = existing.speed * (1 - SPEED_SMOOTHING) + qi.speed_bytes_per_sec * SPEED_SMOOTHING;
    }

    const effectiveSpeed = (dlStatus === "downloading" || dlStatus === "seeding") ? speed : 0;

    // Recency (ITEM 6): do NOT stamp every item with the sync time — that
    // made newest-first ordering follow backend list order instead of real
    // finish times. Keep the previous stamp unless the item actually
    // changed; restored items fall back to their backend start time.
    const changed =
      !prevGeneric ||
      prevGeneric.status !== dlStatus ||
      prevGeneric.percent !== normalizePercent(qi.percent) ||
      prevGeneric.downloadedBytes !== qi.downloaded_bytes;
    const lastUpdateAt = prevGeneric
      ? changed
        ? now
        : prevGeneric.lastUpdateAt
      : (qi.started_at_ms ?? now);
    const completedAt = isTerminalStatus(dlStatus)
      ? (prevGeneric && isTerminalStatus(prevGeneric.status) ? prevGeneric.completedAt : lastUpdateAt)
      : undefined;

    const namiInfo = namiInfoFromQueueItem(qi, prevGeneric?.nami);
    const isNamiPull = qi.nami_pull ?? prevGeneric?.namiPull ?? !!namiInfo;
    downloads.set(qi.id, {
      kind: "generic",
      id: qi.id,
      name: qi.title,
      platform: qi.platform,
      percent:
        dlStatus === "cancelled" && prevGeneric
          ? prevGeneric.percent
          : dlStatus === "complete"
            ? 100
            : isNamiPull
              ? // FIXED11: pull percent is files accounted / verified
                // filesTotal only — never the backend percent (it was
                // the posts-checked share: 66% at 2 of 140 files).
                namiPercent(namiInfo)
              : monotonicPercent(prevGeneric?.percent ?? null, normalizePercent(qi.percent), {
                // Never walk backwards mid-run; a restored/retry item
                // (was terminal, now running) starts fresh.
                active:
                  dlStatus === "downloading" &&
                  !!prevGeneric &&
                  !isTerminalStatus(prevGeneric.status),
              }),
      speed: effectiveSpeed,
      downloadedBytes: qi.downloaded_bytes,
      totalBytes: qi.total_bytes,
      phase: qi.phase ?? (existing?.kind === "generic" ? existing.phase : undefined) ?? "queued",
      etaSeconds: qi.eta_seconds ?? null,
      status: dlStatus,
      error: dlStatus === "cancelled" ? undefined : extractError(qi.status),
      startedAt: existing?.startedAt ?? qi.started_at_ms ?? now,
      lastUpdateAt,
      completedAt,
      filePath: qi.file_path ?? undefined,
      fileCount: qi.file_count ?? undefined,
      thumbnail_url: qi.thumbnail_url,
      queueKind: qi.kind,
      external: qi.external,
      quality: qi.quality ?? null,
      downloadMode: qi.download_mode ?? null,
      author: qi.author ?? null,
      durationSeconds: qi.duration_seconds ?? null,
      stream: qi.stream ?? (existing?.kind === "generic" ? existing.stream : null) ?? null,
      streamsDone: qi.streams_done ?? (existing?.kind === "generic" ? existing.streamsDone : undefined) ?? [],
      plannedFormats: qi.planned_formats ?? (existing?.kind === "generic" ? existing.plannedFormats : null) ?? null,
      fragmentIndex: qi.fragment_index ?? null,
      fragmentCount: qi.fragment_count ?? null,
      startedAtMs: qi.started_at_ms ?? null,
      command: qi.command ?? null,
      batchIndex: qi.batch_index ?? null,
      batchCount: qi.batch_count ?? null,
      batchCurrentTitle: qi.batch_current_title ?? null,
      fileSizeBytes: qi.file_size_bytes ?? null,
      skipReason: qi.skip_reason ?? null,
      warning: qi.warning ?? null,
      originLabel: qi.origin_label ?? null,
      namiPull: isNamiPull,
      nami: namiInfo,
      // Preserve the citizen control key across snapshots: losing it
      // routed Nami resume to the generic queue command, which
      // cannot reach the pull worker.
      externalKey:
        qi.externalKey ?? qi.external_key ?? prevGeneric?.externalKey ?? null,
      canPause: prevGeneric?.canPause,
    });

    if (dlStatus === "downloading" || dlStatus === "seeding") {
      pushSpeedPoint(qi.id, effectiveSpeed);
    } else if (dlStatus === "complete" || dlStatus === "error" || dlStatus === "cancelled") {
      clearSpeedHistory(qi.id);
    }
  }

  flushNow();
}

export function removeDownload(id: number) {
  const item = downloads.get(id);
  if (item) {
    downloads.delete(id);
    clearSpeedHistory(id);
    if (item.kind === "generic") {
      suppressedGenericIds.add(id);
      userRemovedGenericIds.add(id);
    }
    flushNow();
  }
}

/**
 * Optimistic acknowledgement (ITEM 13ii): pause/cancel clicks update the
 * local item in the same tick, before the backend round-trip resolves.
 * A cancelled item is terminal — see mergeStatus.
 */
export function markGenericPaused(id: number) {
  const item = downloads.get(id);
  if (!item || item.kind !== "generic") return;
  if (item.status === "cancelled" || item.status === "complete" || item.status === "error") return;
  downloads.set(id, { ...item, status: "paused", speed: 0, lastUpdateAt: Date.now() });
  flushNow();
}

export function markGenericCancelled(id: number) {
  const item = downloads.get(id);
  if (!item || item.kind !== "generic") return;
  if (item.status === "complete") return;
  const now = Date.now();
  downloads.set(id, {
    ...item,
    status: "cancelled",
    error: undefined,
    speed: 0,
    lastUpdateAt: now,
    completedAt: now,
  });
  clearSpeedHistory(id);
  flushNow();
}

/**
 * Round 7 (undo-restored truth): the cancelled-is-terminal latch above
 * has no un-cancel path, so an undone download ghosted as "Cancelled"
 * in the All tab while it actually ran — absent from Active/Queued/
 * Completed, and Cancel all never returned. A user-initiated restore
 * (Undo, manual retry) explicitly un-latches exactly the restored ids;
 * the authoritative sync + progress events then flow normally. Stale
 * events still cannot resurrect a card the user merely cancelled.
 */
/**
 * FIXED11 resume: a paused card returns to Downloading in the same
 * tick as the click, keeping its counts and percent so live detail
 * continues where it left off. (Root cause of the stuck-Paused
 * card: resume called markGenericRestored, which only un-cancelled
 * and silently ignored paused cards, while progress upserts keep a
 * paused status — so nothing ever flipped the card back.)
 */
export function markGenericResumed(id: number) {
  const item = downloads.get(id);
  if (!item || item.kind !== "generic") return;
  if (item.status !== "paused" && item.status !== "queued") return;
  downloads.set(id, {
    ...item,
    status: "downloading",
    error: undefined,
    completedAt: undefined,
    lastUpdateAt: Date.now(),
  });
  flushNow();
}

export function markGenericRestored(id: number) {
  const item = downloads.get(id);
  if (!item || item.kind !== "generic") return;
  if (item.status === "paused") {
    markGenericResumed(id);
    return;
  }
  if (item.status !== "cancelled") return;
  downloads.set(id, {
    ...item,
    status: "queued",
    // Fresh run: no percent is known yet — indeterminate, not 0%.
    percent: null,
    speed: 0,
    error: undefined,
    completedAt: undefined,
    lastUpdateAt: Date.now(),
  });
  flushNow();
}

/**
 * Round 7: explicit status for external citizens (Telegram), whose
 * owning plugin is the authority. Unlike progress upserts this may
 * move an item into or out of any status (queued/paused/cancelled/
 * downloading) exactly as the plugin reports it.
 */
export function setGenericStatus(id: number, status: DownloadStatus) {
  const item = downloads.get(id);
  if (!item || item.kind !== "generic") return;
  if (item.status === status) return;
  const now = Date.now();
  downloads.set(id, {
    ...item,
    status,
    speed: status === "downloading" ? item.speed : 0,
    percent: status === "complete" ? 100 : item.percent,
    completedAt: isTerminalStatus(status) ? now : undefined,
    lastUpdateAt: now,
  });
  if (isTerminalStatus(status)) clearSpeedHistory(id);
  flushNow();
}

export function markGenericComplete(
  id: number,
  success: boolean,
  error?: string,
  filePath?: string,
  fileCount?: number,
  totalBytes?: number | null,
  nami?: NamiPullInfo | null,
) {
  const item = downloads.get(id);
  if (!item || item.kind !== "generic") return;
  // Cancelled is terminal: a late completion/error event must not overwrite it.
  if (item.status === "cancelled") return;

  const now = Date.now();
  downloads.set(id, {
    ...item,
    percent: success ? 100 : item.percent,
    status: (success ? "complete" : "error") as DownloadStatus,
    error,
    filePath,
    fileCount,
    totalBytes: totalBytes ?? item.totalBytes,
    nami: nami ?? item.nami ?? null,
    namiPull: item.namiPull ?? (nami ? true : undefined),
    speed: 0,
    lastUpdateAt: now,
    completedAt: now,
  });
  clearSpeedHistory(id);
  flushNow();
}

export function registerGenericDownload(
  id: number,
  title: string,
  platform: string,
  thumbnail_url?: string | null,
  author?: string | null,
  queueKind?: QueueKind,
  canPause?: boolean,
  opts?: {
    status?: DownloadStatus;
    externalKey?: string | null;
    totalBytes?: number | null;
    namiPull?: boolean;
    nami?: NamiPullInfo | null;
  },
) {
  const now = Date.now();
  // An explicit registration is a new citizen, not a stale event: it
  // clears any suppression left by an earlier removal of the same id.
  suppressedGenericIds.delete(id);
  userRemovedGenericIds.delete(id);
  downloads.set(id, {
    kind: "generic",
    id,
    name: title,
    platform,
    percent: null,
    speed: 0,
    downloadedBytes: 0,
    totalBytes: opts?.totalBytes ?? null,
    phase: "archiving",
    status: opts?.status ?? "downloading",
    startedAt: now,
    lastUpdateAt: now,
    thumbnail_url: thumbnail_url ?? null,
    author: author ?? null,
    queueKind: queueKind ?? "image",
    canPause: canPause ?? (queueKind !== "image" && queueKind !== "generic"),
    // Every caller of this path is an external citizen (Telegram,
    // Nami): the backend queue snapshot must never wipe it.
    external: true,
    externalKey: opts?.externalKey ?? null,
    namiPull: opts?.namiPull ?? false,
    nami: opts?.nami ?? null,
  });
  flushNow();
}

export function upsertGenericProgress(
  id: number,
  title: string,
  platform: string,
  percent: MaybePercent,
  speedBytesPerSec: number,
  downloadedBytes: number,
  totalBytes: number | null,
  phase: string,
  etaSeconds?: number | null,
  extra?: GenericProgressExtra,
) {
  const now = Date.now();
  if (suppressedGenericIds.has(id) || userRemovedGenericIds.has(id)) return;
  const existing = downloads.get(id);
  const prev = existing?.kind === "generic" ? existing : undefined;

  let speed = speedBytesPerSec;
  if (existing && existing.kind === "generic" && existing.speed > 0 && speedBytesPerSec > 0) {
    speed = existing.speed * (1 - SPEED_SMOOTHING) + speedBytesPerSec * SPEED_SMOOTHING;
  }

  // Preserve non-downloading statuses (paused, seeding, complete, error,
  // cancelled) to avoid race conditions with queue-state-update events.
  // Cancelled in particular is terminal: a stale progress event from the
  // killed process must never flip a cancelled item to downloading/error.
  const keepStatus = existing?.kind === "generic"
    && (existing.status === "paused" || existing.status === "seeding" || existing.status === "complete" || existing.status === "error" || existing.status === "cancelled");
  const resolvedStatus: DownloadStatus = keepStatus ? existing!.status : "downloading";

  const effectiveSpeed = resolvedStatus === "downloading" ? speed : 0;

  // Evento de progresso é um patch por cima do item, não uma substituição:
  // thumbnail, tipo, comando e afins só chegam pelo `queue-state-update`.
  const nextStream = extra?.stream ?? prev?.stream ?? null;
  let streamsDone = prev?.streamsDone ?? [];
  if (nextStream && prev?.stream && prev.stream.format_id !== nextStream.format_id) {
    if (!streamsDone.some((s) => s.format_id === prev.stream!.format_id)) {
      streamsDone = [...streamsDone, prev.stream];
    }
  }
  downloads.set(id, {
    ...(prev ?? {}),
    kind: "generic",
    id,
    name: title || prev?.name || "",
    platform: platform || prev?.platform || "",
    percent:
      extra?.nami || extra?.namiPull || prev?.namiPull
        ? // Pull percent truth lives in namiPercent; a caller-supplied
          // percent for a pull is never trusted (posts-checked share).
          namiPercent(extra?.nami ?? prev?.nami)
        : monotonicPercent(prev?.percent ?? null, normalizePercent(percent), {
            active: resolvedStatus === "downloading" && !!prev && !isTerminalStatus(prev.status),
          }),
    speed: effectiveSpeed,
    downloadedBytes,
    totalBytes: totalBytes ?? prev?.totalBytes ?? null,
    phase,
    etaSeconds: etaSeconds ?? null,
    status: resolvedStatus,
    startedAt: existing?.startedAt ?? now,
    lastUpdateAt: now,
    quality: prev?.quality,
    downloadMode: prev?.downloadMode,
    stream: nextStream,
    streamsDone,
    fragmentIndex: extra?.fragmentIndex ?? prev?.fragmentIndex ?? null,
    fragmentCount: extra?.fragmentCount ?? prev?.fragmentCount ?? null,
    plannedFormats: extra?.plannedFormats ?? prev?.plannedFormats ?? null,
    fileCount: extra?.fileCount !== undefined ? (extra.fileCount ?? undefined) : prev?.fileCount,
    namiPull: extra?.namiPull ?? prev?.namiPull ?? false,
    nami: extra?.nami ?? prev?.nami ?? null,
  });

  if (resolvedStatus === "downloading") {
    pushSpeedPoint(id, effectiveSpeed);
  }

  scheduleFlush();
}

export { formatBytes, formatSpeed, formatEta } from "../download-format";
