import {
  cancelAllNamiDownloads,
  cancelDownload,
  generateDownloadId,
  listenToDownloadProgress,
  pullCreator,
  retryDownloadCommand,
  type DownloadProgress,
  type DownloadResult,
} from "$lib/api/nami";
import {
  deriveNamiProgress,
  type NamiPullInfo,
} from "$lib/download-progress";
import { parseProfileUrl } from "$lib/utils/nami_parser";
import { dispatchMultiTierDownload } from "$lib/nami/dispatcher";
import {
  getDownloads,
  registerGenericDownload,
  upsertGenericProgress,
  markGenericComplete,
  setGenericStatus,
} from "$lib/stores/download-store.svelte";

export type StatusType = "success" | "error" | "info";

export interface NamiDraft {
  url: string;
  contentType: string;
  selectedProfileUrl: string | null;
}

export interface CreatorMetaSnapshot {
  name: string;
  handle: string;
  avatar?: string;
  platform: string;
  platformName?: string;
}

interface ActiveNamiTask {
  queueId: number;
  downloadId: string;
  title: string;
  platform: string;
  /** Round 8: full honest accounting for the card. */
  info: NamiPullInfo | null;
  lastMessage: string;
  unlisten?: () => void;
}

/**
 * Round 8 (finding 53): everything needed to resume a pull from its
 * card, kept per queue id after the run ends. Card retry first asks
 * the backend's resumable retry command; if that cannot take the
 * pull, the pull restarts here — the archive makes it incremental,
 * so already-saved files are skipped, never re-downloaded.
 */
interface NamiDownloadRetryParams {
  kind: "download";
  url: string;
  outputDir: string;
  cookiesFile: string;
  contentType: string;
  creatorMeta?: CreatorMetaSnapshot | null;
}

/**
 * Round 9 (the @t1sfye retry dead-end): profile pulls started from
 * ProfileManager register a citizen card with a random numeric queue
 * id, but nothing stored how to re-run them — backend retry is keyed
 * by the string download_id, the card sends the numeric qId, and the
 * frontend fallback had no params, so retry said "Download cannot
 * be retried". Profile-pull citizens now remember these params.
 */
export interface ProfilePullRetryParams {
  kind: "profile-pull";
  url: string;
  platform: string;
  username?: string | null;
  fullCheck?: boolean;
}

type NamiRetryParams = NamiDownloadRetryParams | ProfilePullRetryParams;
const retryParamsByQueueId = new Map<number, NamiRetryParams>();

export function hasNamiRetryParams(queueId: number): boolean {
  return retryParamsByQueueId.has(queueId);
}

/**
 * Remember how to re-run a profile pull from its Downloads card.
 * Called by ProfileManager for every pull citizen (single pull and
 * Download-All alike) at registration time.
 */
export function rememberProfilePullRetry(
  queueId: number,
  params: { url: string; platform: string; username?: string | null; fullCheck?: boolean },
): void {
  if (!params.url || !params.platform) return;
  retryParamsByQueueId.set(queueId, {
    kind: "profile-pull",
    url: params.url,
    platform: params.platform,
    username: params.username ?? null,
    fullCheck: params.fullCheck ?? false,
  });
}

let draft = $state<NamiDraft>({
  url: "",
  contentType: "all",
  selectedProfileUrl: null,
});

const activeTasks = new Map<string, ActiveNamiTask>();
let activeCount = $state(0);
let latestFilesDownloaded = $state(0);
let latestPostsChecked = $state(0);
let latestSkippedCount = $state(0);
let latestFailedCount = $state(0);
let latestStage = $state<string | null>(null);
let latestStageIndex = $state<number | null>(null);
let latestStageTotal = $state<number | null>(null);
let latestPostsTotal = $state<number | null>(null);
let latestFilesTotal = $state<number | null>(null);
let latestCurrentFile = $state<string | null>(null);
let latestMessage = $state("");
let status = $state("");
let statusType = $state<StatusType>("info");
let statusDetail = $state("");
let cancelling = $state(false);

export function getDraft(): NamiDraft {
  return draft;
}

export function setDraft(newDraft: Partial<NamiDraft>) {
  if (newDraft.url !== undefined) draft.url = newDraft.url;
  if (newDraft.contentType !== undefined) draft.contentType = newDraft.contentType;
  if (newDraft.selectedProfileUrl !== undefined) draft.selectedProfileUrl = newDraft.selectedProfileUrl;
}

export function isActive(): boolean {
  return activeCount > 0;
}

export function getDownloadId(): string | null {
  const first = activeTasks.keys().next();
  return first.done ? null : first.value;
}

export function getFilesDownloaded(): number {
  return latestFilesDownloaded;
}

export function getPostsChecked(): number {
  return latestPostsChecked;
}

export function getSkippedCount(): number {
  return latestSkippedCount;
}

export function getFailedCount(): number {
  return latestFailedCount;
}

export function getStage(): string | null {
  return latestStage;
}

export function getStageIndex(): number | null {
  return latestStageIndex;
}

export function getStageTotal(): number | null {
  return latestStageTotal;
}

export function getLastMessage(): string {
  return latestMessage;
}

export function getPostsTotal(): number | null {
  return latestPostsTotal;
}

export function getFilesTotal(): number | null {
  return latestFilesTotal;
}

export function getCurrentFile(): string | null {
  return latestCurrentFile;
}

export function getStatus(): string {
  return status;
}

export function getStatusType(): StatusType {
  return statusType;
}

export function getStatusDetail(): string {
  return statusDetail;
}

export function isCancelling(): boolean {
  return cancelling;
}

export function clearStatus() {
  status = "";
  statusType = "info";
  statusDetail = "";
}

export async function startDownload(
  url: string,
  outputDir: string,
  cookiesFile: string,
  contentType: string,
  creatorMeta?: CreatorMetaSnapshot | null,
): Promise<DownloadResult | null> {
  const parsed = parseProfileUrl(url.trim());
  const cleanUrl = parsed.cleanUrl || url.trim();
  const cleanOutputDir = outputDir.trim();
  const cleanCookiesFile = cookiesFile.trim();

  if (!cleanUrl || !cleanOutputDir) {
    status = "Please fill in all required fields";
    statusType = "error";
    statusDetail = "";
    return null;
  }

  const qId = Date.now() + Math.floor(Math.random() * 1000);
  const id = String(qId);
  const currentPlatform = creatorMeta?.platform || parsed.platform || "nami";
  const currentTitle = creatorMeta?.name
    ? `${creatorMeta.name} (${creatorMeta.handle}) - ${creatorMeta.platformName || currentPlatform} Profile Archive`
    : `${cleanUrl} - Profile Archive`;

  retryParamsByQueueId.set(qId, {
    kind: "download",
    url: cleanUrl,
    outputDir: cleanOutputDir,
    cookiesFile: cleanCookiesFile,
    contentType,
    creatorMeta,
  });

  registerGenericDownload(
    qId,
    currentTitle,
    currentPlatform,
    creatorMeta?.avatar || null,
    creatorMeta?.handle || null,
    "image",
    false,
    { status: "downloading", externalKey: id, namiPull: true },
  );

  const task: ActiveNamiTask = {
    queueId: qId,
    downloadId: id,
    title: currentTitle,
    platform: currentPlatform,
    info: null,
    lastMessage: "",
  };

  activeTasks.set(id, task);
  activeCount = activeTasks.size;

  let taskUnlisten: (() => void) | null = null;
  try {
    taskUnlisten = await listenToDownloadProgress(id, (progressData: DownloadProgress) => {
      if (progressData.message && progressData.message.trim()) {
        task.lastMessage = progressData.message.trim();
        latestMessage = task.lastMessage;
      }
      // Round 8 honest progress: percent only with a true total
      // (backend percent or known file total); otherwise null and
      // the card shows counts. The old files/posts-checked formula
      // mixed units, pinned at 99 and walked backwards — gone.
      const derived = deriveNamiProgress(task.info, progressData);
      task.info = derived.info;
      latestFilesDownloaded = derived.info.filesLanded;
      latestPostsChecked = derived.info.postsChecked;
      latestSkippedCount = derived.info.filesSkipped;
      latestFailedCount = derived.info.filesFailed;
      latestStage = derived.info.stage;
      latestStageIndex = derived.info.stageIndex;
      latestStageTotal = derived.info.stageTotal;
      latestPostsTotal = derived.info.postsTotal;
      latestFilesTotal = derived.info.filesTotal;
      latestCurrentFile = derived.info.currentFile;

      const stagePrefix =
        derived.info.stageTotal && derived.info.stageTotal > 1 && derived.info.stageIndex !== null
          ? `[${derived.info.stageIndex}/${derived.info.stageTotal}] `
          : "";

      upsertGenericProgress(
        qId,
        task.title,
        task.platform,
        derived.percent,
        0,
        0,
        null,
        stagePrefix + (derived.info.stage || "checking"),
        null,
        { fileCount: derived.info.filesLanded, nami: derived.info, namiPull: true },
      );
    });
    task.unlisten = taskUnlisten;

    const result = await dispatchMultiTierDownload({
      profile: parsed,
      cleanOutputDir,
      cookiesFile: cleanCookiesFile || null,
      contentType,
      downloadId: id,
      onProgress: (msg) => {
        status = msg;
        task.lastMessage = msg;
        latestMessage = msg;
      },
    });

    // Final accounting for the finished card: posts total vs
    // landed/skipped/failed (with ids), verifiable against the
    // profile's own post count.
    const finalInfo = deriveNamiProgress(task.info, {
      posts_total: result.posts_total,
      posts_checked: result.posts_checked,
      files_total: result.files_total,
      files_landed: result.files_landed ?? result.files_count,
      files_skipped: result.files_skipped,
      files_failed: result.files_failed,
      failed_ids: result.failed_ids,
      total_unverified: result.total_unverified,
      countingState: result.countingState ?? result.counting_state,
      postsTotal: result.postsTotal,
      filesTotal: result.filesTotal,
      checkedNewest: result.checkedNewest ?? result.checked_newest,
      stoppedEarly: result.stoppedEarly ?? result.stopped_early,
      totalOnDisk: result.totalOnDisk ?? result.total_on_disk,
      filesDownloaded: result.filesDownloaded,
      filesSkipped: result.filesSkipped,
      filesFailed: result.filesFailed,
      stage: "finishing",
    }, { finished: true }).info;
    task.info = finalInfo;

    if (result.cancelled) {
      markGenericComplete(qId, false, "Download cancelled", cleanOutputDir, result.files_count, null, finalInfo);
    } else if (
      result.success ||
      (finalInfo.totalUnverified && !result.partial)
    ) {
      // Round 9: files landed but counting was cut short — complete
      // with the plain total-unverified note, never red Error.
      markGenericComplete(qId, true, undefined, cleanOutputDir, result.files_count, null, finalInfo);
    } else {
      const lines = (result.message || "Download failed").split("\n");
      const errHeader = lines[0] || "Download failed";
      markGenericComplete(qId, false, errHeader, cleanOutputDir, result.files_count, null, finalInfo);
    }

    return result;
  } catch (error: unknown) {
    const msg = error instanceof Error ? error.message : String(error);
    markGenericComplete(qId, false, msg, cleanOutputDir, task.info?.filesLanded ?? 0, null, task.info);
    return null;
  } finally {
    if (taskUnlisten) {
      try {
        taskUnlisten();
      } catch {}
    }
    activeTasks.delete(id);
    activeCount = activeTasks.size;
  }
}

/**
 * Stop one pull (by download id) or every active pull. Returns the
 * queue ids stopped, so the caller can offer Undo (round 8: every
 * cancel surface shows the Undo bar).
 */
export async function stopDownload(targetId?: string): Promise<number[]> {
  if (targetId) {
    const task = activeTasks.get(targetId);
    if (task) {
      markGenericComplete(task.queueId, false, "Download cancelled", undefined, task.info?.filesLanded, null, task.info);
    }
    // Round 10 root fix: ALWAYS call the backend, even when the
    // pull is not in activeTasks (ProfileManager citizens never
    // were). The old early return dismissed the card while the
    // workers kept running.
    try {
      await cancelDownload(targetId);
    } catch (error) {
      console.error(`Failed to cancel download ${targetId}:`, error);
    }
    if (task) return [task.queueId];
    for (const item of getDownloads().values()) {
      if (item.kind === "generic" && item.externalKey === targetId) return [item.id];
    }
    return [];
  }

  cancelling = true;
  const stopped: number[] = [];
  for (const [id, task] of activeTasks) {
    markGenericComplete(task.queueId, false, "Download cancelled", undefined, task.info?.filesLanded, null, task.info);
    stopped.push(task.queueId);
    try {
      await cancelDownload(id);
    } catch (error) {
      console.error(`Failed to cancel download ${id}:`, error);
    }
  }
  // Round 10: Cancel all must reach EVERY registered pull worker,
  // including ProfileManager citizens absent from activeTasks.
  try {
    const cancelledKeys = await cancelAllNamiDownloads();
    for (const item of getDownloads().values()) {
      if (
        item.kind === "generic" &&
        item.externalKey &&
        cancelledKeys.includes(item.externalKey) &&
        !stopped.includes(item.id)
      ) {
        stopped.push(item.id);
      }
    }
  } catch (error) {
    console.error("Failed to cancel all Nami downloads:", error);
  }
  cancelling = false;
  return stopped;
}

/**
 * Re-run a profile pull as a fresh Downloads citizen, mirroring
 * ProfileManager's startPullCitizen: register card, live progress
 * listener, finish handling. The new card remembers its own retry
 * params too (two-way doors: retrying the retry also works). The
 * per-profile archive makes the re-pull incremental — files already
 * saved are skipped, never downloaded again.
 */
async function restartProfilePull(params: ProfilePullRetryParams): Promise<void> {
  const qId = Date.now() + Math.floor(Math.random() * 100000);
  const downloadId = generateDownloadId();
  const title = `${params.username || params.url} — ${params.platform} profile`;
  rememberProfilePullRetry(qId, params);
  registerGenericDownload(qId, title, params.platform, null, params.username ?? null, "image", false, {
    status: "downloading",
    externalKey: downloadId,
    namiPull: true,
  });
  let info: NamiPullInfo | null = null;
  let unlisten: (() => void) | undefined;
  try {
    unlisten = await listenToDownloadProgress(downloadId, (progressData) => {
      const derived = deriveNamiProgress(info, progressData);
      info = derived.info;
      upsertGenericProgress(
        qId,
        title,
        params.platform,
        derived.percent,
        0,
        0,
        null,
        derived.info.stage || "checking",
        null,
        { fileCount: derived.info.filesLanded, nami: derived.info, namiPull: true },
      );
    });
  } catch {
    // Live progress is best-effort; the pull itself still runs.
  }
  try {
    const res = await pullCreator(params.url, params.platform, "all", undefined, downloadId, params.fullCheck ?? false);
    const finalInfo = deriveNamiProgress(info, {
      files_landed: res.files_downloaded,
      files_skipped: res.files_skipped,
      files_failed: res.files_failed,
      total_unverified: res.total_unverified,
      countingState: res.countingState ?? res.counting_state,
      postsTotal: res.postsTotal,
      filesTotal: res.filesTotal,
      checkedNewest: res.checkedNewest ?? res.checked_newest,
      stoppedEarly: res.stoppedEarly ?? res.stopped_early,
      totalOnDisk: res.totalOnDisk ?? res.total_on_disk,
      filesDownloaded: res.filesDownloaded,
      filesSkipped: res.filesSkipped,
      filesFailed: res.filesFailed,
      stage: "finishing",
    }, { finished: true }).info;
    info = finalInfo;
    if (res.success || (finalInfo.totalUnverified && !res.partial)) {
      // Round 9: downloaded, counting cut short — complete + note.
      markGenericComplete(qId, true, undefined, undefined, res.files_downloaded, null, finalInfo);
    } else if ((res.message || "").toLowerCase().includes("cancelled")) {
      markGenericComplete(qId, false, res.message, undefined, res.files_downloaded, null, finalInfo);
      setGenericStatus(qId, "cancelled");
    } else {
      markGenericComplete(
        qId,
        false,
        (res.message || "Download failed").split("\n")[0],
        undefined,
        res.files_downloaded,
        null,
        finalInfo,
      );
    }
  } catch (error: unknown) {
    const msg = error instanceof Error ? error.message : String(error);
    // The failure lands on the new card (which can be retried
    // again); throwing here would leave the old card behind as a
    // duplicate and report "cannot be retried" all over again.
    markGenericComplete(qId, false, msg, undefined, info?.filesLanded ?? 0, null, info);
  } finally {
    try {
      unlisten?.();
    } catch {}
  }
}

/**
 * Round 8 (finding 53) + round 9: resume a failed/cancelled Nami
 * pull from its card — no "Download cannot be retried" dead end.
 * First the backend's resumable retry command; if it cannot take
 * this pull (profile-pull citizens are frontend-registered with a
 * numeric qId the backend never knew), restart it here from the
 * remembered params. Throws only when no params exist at all.
 */
export async function retryNamiPull(
  queueId: number,
): Promise<"backend" | "restarted"> {
  const params = retryParamsByQueueId.get(queueId);
  // Profile-pull citizens were never backend queue items: asking the
  // backend first only produces the "cannot be retried" error, so go
  // straight to the restart when we know how to re-run the pull.
  if (params?.kind === "profile-pull") {
    await restartProfilePull(params);
    return "restarted";
  }
  try {
    await retryDownloadCommand(queueId);
    return "backend";
  } catch (backendError) {
    if (!params) throw backendError;
    const result = await startDownload(
      params.url,
      params.outputDir,
      params.cookiesFile,
      params.contentType,
      params.creatorMeta,
    );
    if (result === null) {
      throw backendError;
    }
    // The restart registered a fresh card; caller removes the old one.
    return "restarted";
  }
}
