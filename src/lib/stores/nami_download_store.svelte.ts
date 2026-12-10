import {
  cancelDownload,
  listenToDownloadProgress,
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
  registerGenericDownload,
  upsertGenericProgress,
  markGenericComplete,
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
interface NamiRetryParams {
  url: string;
  outputDir: string;
  cookiesFile: string;
  contentType: string;
  creatorMeta?: CreatorMetaSnapshot | null;
}
const retryParamsByQueueId = new Map<number, NamiRetryParams>();

export function hasNamiRetryParams(queueId: number): boolean {
  return retryParamsByQueueId.has(queueId);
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
      stage: "finishing",
    }, { finished: true }).info;
    task.info = finalInfo;

    if (result.cancelled) {
      markGenericComplete(qId, false, "Download cancelled", cleanOutputDir, result.files_count, null, finalInfo);
    } else if (result.success) {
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
      try {
        await cancelDownload(targetId);
      } catch (error) {
        console.error(`Failed to cancel download ${targetId}:`, error);
      }
      return [task.queueId];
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
  cancelling = false;
  return stopped;
}

/**
 * Round 8 (finding 53): resume a failed/cancelled Nami pull from its
 * card — no "Download cannot be retried" dead end. First the
 * backend's resumable retry command; if it cannot take this pull
 * (e.g. a purely frontend-registered citizen), restart the pull here
 * with its original parameters. The per-stage archive makes the
 * restart incremental: already-saved files are skipped.
 * Throws only when neither path can run.
 */
export async function retryNamiPull(
  queueId: number,
): Promise<"backend" | "restarted"> {
  try {
    await retryDownloadCommand(queueId);
    return "backend";
  } catch (backendError) {
    const params = retryParamsByQueueId.get(queueId);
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
