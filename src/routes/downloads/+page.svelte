<script lang="ts">
  import { onMount } from "svelte";
  import { goto } from "$app/navigation";
  import { invoke } from "@tauri-apps/api/core";
  import { pluginInvoke } from "$lib/plugin-invoke";
  import { t } from "$lib/i18n";
  import { setToolbar, type ToolbarAction } from "$lib/stores/toolbar-store.svelte";
  import { showToast } from "$lib/stores/toast-store.svelte";
  import {
    getDownloads,
    formatBytes,
    formatSpeed,
    formatEta,
    getFinishedCount,
    getSpeedHistory,
    removeDownload,
    clearFinished as clearFinishedLocal,
    markGenericPaused,
    markGenericCancelled,
    markGenericRestored,
    markGenericResumed,
    restoreClearedDownloads,
    selectClearFinished,
    type DownloadItem,
    type CourseDownloadItem,
    type GenericDownloadItem,
    type QueueKind,
    type StreamInfo,
  } from "$lib/stores/download-store.svelte";
  import { getDownloadStats } from "$lib/stores/download-stats.svelte";
  import {
    clearScopeForFilter,
    loadDownloadSortState,
    nextSortState,
    saveDownloadSortState,
    sortDownloads,
    type DownloadSortMode,
    type SortDirection,
  } from "$lib/download-sort";
  import SortControl from "$components/downloads/SortControl.svelte";
  import UndoCancelBar from "$components/downloads/UndoCancelBar.svelte";
  import {
    progressBarState,
    namiCountingWording,
    namiFinalSummary,
    namiLiveSegments,
    namiStageKey,
  } from "$lib/download-progress";
  import {
    pauseAllNamiDownloads,
    pauseNamiDownload,
    resumeAllNamiDownloads,
    resumeNamiDownload,
  } from "$lib/api/nami";
  import { profileCheckPlatformLabel } from "$lib/nami/profile-check";
  import { bulkErrorSummary, performUndoCancel } from "$lib/undo-cancel";
  import {
    showUndoBar,
    takeUndoBar,
  } from "$lib/stores/undo-cancel-store.svelte";
  import BatchSummary from "$components/downloads/BatchSummary.svelte";
  import PlatformIcon from "$components/icons/PlatformIcon.svelte";
  import QueueKindBadge from "$components/common/QueueKindBadge.svelte";
  import Mascot from "$components/mascot/Mascot.svelte";
  import RootCauseHint from "$components/downloads/RootCauseHint.svelte";
  import DownloadSpeedGraph from "$components/download/DownloadSpeedGraph.svelte";
  import DownloadLog from "$components/download/DownloadLog.svelte";
  import DownloadPoster from "$components/download/DownloadPoster.svelte";
  import DownloadPhases from "$components/download/DownloadPhases.svelte";
  import DownloadCommand from "$components/download/DownloadCommand.svelte";
  import FailedLeftoversDialog, { type LeftoverFile } from "$components/downloads/FailedLeftoversDialog.svelte";
  import ReencodeDialog from "$components/dialog/ReencodeDialog.svelte";
  import ToolsPanel from "$components/downloads/ToolsPanel.svelte";
  import VideoOpsOverlay from "$components/downloads/VideoOpsOverlay.svelte";
  import { getSettings, updateSettings } from "$lib/stores/settings-store.svelte";
  import {
    allVisibleSelected,
    bulkTargets,
    clickSelection,
    deselectAllVisible,
    pruneSelection,
    selectAllVisible,
    toggleSelected,
  } from "$lib/download-selection";
  import { showsOriginLine } from "$lib/download-status-label";
  import { cancelAllConfirmKey } from "$lib/cancel-all";
  import { getLogActivity } from "$lib/stores/log-activity.svelte";
  import { locale as i18nLocale } from "$lib/i18n";
  import { get } from "svelte/store";
  import timeAgo from "$lib/time-ago";
  import {
    retryNamiPull,
    stopDownload as stopNamiDownload,
  } from "$lib/stores/nami_download_store.svelte";
  import {
    cancelAllTelegramTransfersLocal,
    cancelTelegramTransferLocal,
    getTelegramTransferByKey,
    pauseAllTelegramTransfers,
    restoreTelegramTransferLocal,
    resumeAllTelegramTransfers,
    setTelegramTransferPaused,
  } from "$lib/stores/telegram-transfers.svelte";
  import {
    telegramCancelAllTransfers,
    telegramCancelTransfer,
    telegramPauseAllTransfers,
    telegramPauseTransfer,
    telegramResumeAllTransfers,
    telegramResumeTransfer,
  } from "$lib/telegram-bridge";



  const VIDEO_EXTENSIONS = new Set([
    "mp4", "mkv", "webm", "mov", "avi", "ts", "m4v", "flv", "wmv", "mpg", "mpeg", "3gp", "ogv", "m2ts", "mts",
  ]);

  function fileExtension(path: string): string | null {
    const name = path.replace(/\\/g, "/").split("/").pop() ?? "";
    const dot = name.lastIndexOf(".");
    if (dot <= 0 || dot === name.length - 1) return null;
    return name.slice(dot + 1).toLowerCase();
  }

  function isVideoItem(item: GenericDownloadItem): boolean {
    if (item.filePath && (item.fileCount ?? 1) <= 1) {
      const ext = fileExtension(item.filePath);
      if (ext) return VIDEO_EXTENSIONS.has(ext);
    }
    if (item.downloadMode === "video") return true;
    return item.queueKind === "video";
  }

  function qualityChip(item: GenericDownloadItem): string | null {
    if (item.downloadMode === "audio") return $t('librebox.quality_audio') as string;
    if (!item.quality) return null;
    const q = item.quality.toLowerCase();
    if (q === "audio") return $t('librebox.quality_audio') as string;
    if (!isVideoItem(item)) return null;
    if (q === "best" || q === "highest") return $t('librebox.quality_best_short') as string;
    return item.quality;
  }

  function platformLabel(platform: string): string {
    if (!platform) return "";
    if (platform === "generic" || platform === "generic_ytdlp") return "Web";
    return platform.charAt(0).toUpperCase() + platform.slice(1);
  }

  // Rótulo do stream real ("1080p60 · mp4 · avc1"), montado do `info.*` que o
  // yt-dlp manda no template de progresso — é o que está descendo, não o que
  // foi pedido.
  function streamLabel(s: StreamInfo): string {
    const parts: string[] = [];
    const v = s.vcodec && s.vcodec !== "none" ? s.vcodec.split(".")[0] : null;
    const a = s.acodec && s.acodec !== "none" ? s.acodec.split(".")[0] : null;
    if (v && s.height) parts.push(`${s.height}p${s.fps && s.fps >= 48 ? Math.round(s.fps) : ""}`);
    else if (v) parts.push(s.format_note ?? s.format_id);
    else if (a) parts.push($t('librebox.quality_audio') as string);
    if (s.ext) parts.push(s.ext);
    if (v) parts.push(v);
    else if (a) parts.push(a);
    return parts.join(" · ");
  }

  function formatChip(item: GenericDownloadItem): string | null {
    const all: StreamInfo[] = [...(item.streamsDone ?? []), ...(item.stream ? [item.stream] : [])];
    if (!all.length) return null;
    const video = all.find((s) => s.vcodec && s.vcodec !== "none");
    const audio = all.find((s) => s.acodec && s.acodec !== "none");
    if (video) {
      let label = streamLabel(video);
      if (audio && audio !== video) {
        const a = audio.acodec?.split(".")[0];
        if (a) label += ` + ${a}`;
      }
      return label;
    }
    return audio ? streamLabel(audio) : streamLabel(all[all.length - 1]);
  }

  // Round 7: no planned-size sum here. It added up stream `filesize`
  // values that proved bogus (~60x too small on 2160p VP9 — the
  // "≈3.1 MB" chip). The backend now carries a truthful total
  // estimate on every progress update; the chip shows that.

  const NON_TRANSFER_PHASES = new Set([
    "preparing", "fetching_info", "starting", "connecting", "queued_starting",
    "waiting_rate_limit", "merging", "extracting_audio", "embedding_subtitles", "postprocessing",
  ]);

  function isTransferPhase(phase: string | undefined): boolean {
    return !phase || !NON_TRANSFER_PHASES.has(phase);
  }

  let clock = $state(Date.now());

  function elapsedLabel(item: GenericDownloadItem): string | null {
    if (!item.startedAtMs) return null;
    const s = Math.max(0, Math.floor((clock - item.startedAtMs) / 1000));
    if (s < 1) return null;
    const m = Math.floor(s / 60);
    const h = Math.floor(m / 60);
    const time = h > 0
      ? `${h}:${String(m % 60).padStart(2, "0")}:${String(s % 60).padStart(2, "0")}`
      : `${m}:${String(s % 60).padStart(2, "0")}`;
    return $t('downloads.detail.elapsed', { time }) as string;
  }



  let downloads = $derived(getDownloads());
  let courseList = $derived(
    [...downloads.values()].filter((d): d is CourseDownloadItem => d.kind === "course")
  );
  let genericList = $derived(
    [...downloads.values()].filter((d): d is GenericDownloadItem => d.kind === "generic")
  );

  // One sort control for every section/tab (ITEM 6), persisted.
  // Round 8 two-way doors (finding 66): clicking the active sort
  // flips ascending/descending; the arrow shows the direction.
  let sortState = $state(loadDownloadSortState());
  let downloadSort = $derived(sortState.mode);
  let sortDirection = $derived<SortDirection>(sortState.direction);

  function setDownloadSort(mode: DownloadSortMode) {
    sortState = nextSortState(sortState, mode);
    saveDownloadSortState(sortState);
  }

  let grouped = $derived.by(() => {
    const active: GenericDownloadItem[] = [];
    const paused: GenericDownloadItem[] = [];
    const queued: GenericDownloadItem[] = [];
    const finished: GenericDownloadItem[] = [];
    const errored: GenericDownloadItem[] = [];
    const completed: GenericDownloadItem[] = [];
    for (const d of genericList) {
      if (d.status === "downloading" || d.status === "seeding") active.push(d);
      else if (d.status === "paused") paused.push(d);
      else if (d.status === "queued") queued.push(d);
      else {
        finished.push(d);
        if (d.status === "error") errored.push(d);
        // Round 8: cancelled is finished (shows in All with its badge)
        // but NEVER counted/listed as Completed, and never as Failed.
        else if (d.status === "complete") completed.push(d);
      }
    }

    return {
      active: sortDownloads(active, downloadSort, sortDirection),
      paused: sortDownloads(paused, downloadSort, sortDirection),
      // P-ui (round 3): the Queued section is the engine's real waiting
      // line — it renders in queue (start) order, exactly as the store
      // received it from queue-state sync. The sort control must NOT
      // reorder it: drag-reorder computes the new order from this list,
      // and the engine starts items in this order.
      queued,
      finished: sortDownloads(finished, downloadSort, sortDirection),
      errored: sortDownloads(errored, downloadSort, sortDirection),
      completed: sortDownloads(completed, downloadSort, sortDirection),
    };
  });

  type StatusFilter = "all" | "active" | "queued" | "completed" | "failed";
  let statusFilter = $state<StatusFilter>("all");

  // Round 8 truthful counts: paused is NOT active (Pause-all used to
  // read Active 130 / Queued 0), cancelled is NOT completed.
  let filterCounts = $derived({
    all: genericList.length,
    active: grouped.active.length,
    paused: grouped.paused.length,
    queued: grouped.queued.length,
    completed: grouped.completed.length,
    failed: grouped.errored.length,
  });

  // ── Round 5: Cancel all ────────────────────────────────────────────
  // Status-based counts across ALL items (not the current filter):
  // "active" = a status that is transferring right now (downloading /
  // seeding, the same statuses the Active group holds), "queued" = the
  // waiting line. Paused items are neither — they are already stopped,
  // so Cancel all has nothing to cancel in them.
  let cancelCounts = $derived.by(() => {
    let active = 0;
    let queued = 0;
    for (const item of genericList) {
      if (item.status === "downloading" || item.status === "seeding") active++;
      else if (item.status === "queued") queued++;
    }
    return { active, queued };
  });
  let hasCancellable = $derived(cancelCounts.active + cancelCounts.queued > 0);

  let showSection = $derived({
    active: statusFilter === "all" || statusFilter === "active",
    queued: statusFilter === "all" || statusFilter === "queued",
    completed: statusFilter === "all" || statusFilter === "completed",
    failed: statusFilter === "all" || statusFilter === "failed",
  });

  let finishedFiltered = $derived.by(() => {
    if (statusFilter === "completed") return grouped.completed;
    if (statusFilter === "failed") return grouped.errored;
    return grouped.finished;
  });

  // ITEM 6: the old 20-item paging hid just-finished downloads behind a
  // "show more" button; the finished list renders in full, sorted.
  let visibleFinished = $derived(finishedFiltered);

  // ── ITEM 7 (round 4): manual selection ─────────────────────────────
  // One selection set for the page. SAFETY RULE: whenever the visible
  // section changes, the selection is pruned to the ids still visible —
  // ticks never leak across sections, and a bulk action only ever acts
  // on items the user can see ticked right now.
  let selectedIds = $state<Set<number>>(new Set());

  let visibleGenericItems = $derived.by(() => {
    const out: GenericDownloadItem[] = [];
    if (showSection.active) out.push(...grouped.active, ...grouped.paused);
    if (showSection.queued) out.push(...grouped.queued);
    if (showSection.completed || showSection.failed) out.push(...visibleFinished);
    return out;
  });
  let visibleIds = $derived(visibleGenericItems.map((i) => i.id));
  let bulkIds = $derived(bulkTargets(selectedIds, visibleIds));

  $effect(() => {
    const pruned = pruneSelection(selectedIds, visibleIds);
    if (pruned.size !== selectedIds.size) selectedIds = pruned;
    if (selectionAnchor !== null && !visibleIds.includes(selectionAnchor)) {
      selectionAnchor = null;
    }
  });

  // Round 7: file-manager card selection. The anchor is the last
  // plain/Ctrl-clicked (or ticked) card; Shift+click ranges from it.
  let selectionAnchor = $state<number | null>(null);

  function toggleItemSelected(id: number) {
    selectedIds = toggleSelected(selectedIds, id);
    selectionAnchor = id;
  }

  function onCardClick(event: MouseEvent, id: number) {
    // Working controls stay buttons: any click that lands on a button,
    // input, link or editable field is theirs, never selection's.
    const target = event.target as HTMLElement | null;
    if (target?.closest("button, input, select, textarea, a, [contenteditable]")) return;
    // Don't fight text copying, and ignore the click that ends a
    // queue drag-reorder.
    if (window.getSelection()?.toString()) return;
    if (dragId !== null) return;
    const next = clickSelection(selectedIds, visibleIds, selectionAnchor, id, {
      ctrlOrMeta: event.ctrlKey || event.metaKey,
      shift: event.shiftKey,
    });
    selectedIds = next.selected;
    selectionAnchor = next.anchorId;
  }

  function toggleSelectAllVisible() {
    selectedIds = allVisibleSelected(selectedIds, visibleIds)
      ? deselectAllVisible(selectedIds, visibleIds)
      : selectAllVisible(selectedIds, visibleIds);
  }

  // Bulk actions report ONE summary toast, never one error per item
  // (finding 67.6: bulk Resume on cancelled items spammed toasts).
  function toastBulkErrors(errors: string[], actionKey: string) {
    const summary = bulkErrorSummary(errors);
    if (!summary) return;
    showToast(
      "error",
      `${$t(actionKey, { count: summary.count })} — ${summary.first}`,
    );
  }

  // Round 8: bulk actions on finished items are a silent skip, and
  // failures collapse into ONE summary toast — never per-item spam.
  async function bulkPause() {
    let done = 0, skipped = 0, failed = 0;
    for (const id of [...bulkIds]) {
      const item = getDownloads().get(id);
      if (!item || (item.status !== "downloading" && item.status !== "queued" && item.status !== "seeding")) {
        skipped++;
        continue;
      }
      if (await pauseDownload(id, true)) done++; else failed++;
    }
    if (failed > 0 || skipped > 0) {
      showToast(failed > 0 ? "error" : "info", $t("downloads.bulk_summary", { done, skipped, failed }));
    }
  }

  async function bulkResume() {
    let done = 0, skipped = 0, failed = 0;
    for (const id of [...bulkIds]) {
      const item = getDownloads().get(id);
      if (!item || item.status !== "paused") {
        skipped++;
        continue;
      }
      if (await resumeDownload(id, true)) done++; else failed++;
    }
    if (failed > 0 || skipped > 0) {
      showToast(failed > 0 ? "error" : "info", $t("downloads.bulk_summary", { done, skipped, failed }));
    }
  }

  function telegramKeyFor(id: number): string | null {
    const item = getDownloads().get(id);
    return item?.kind === "generic" && item.platform === "telegram" && item.externalKey
      ? item.externalKey
      : null;
  }

  function namiIdsFor(ids: readonly number[]): number[] {
    return ids.filter((id) => {
      const item = getDownloads().get(id);
      return item?.kind === "generic" && !!item.namiPull;
    });
  }

  async function bulkCancel() {
    const ids = [...bulkIds];
    const telegramKeys: Record<number, string> = {};
    for (const id of ids) {
      const key = telegramKeyFor(id);
      if (key) telegramKeys[id] = key;
    }
    const namiIds = namiIdsFor(ids);
    for (const id of ids) await cancelGenericDownload(id, false);
    showUndoBar(ids, { telegramKeys, namiIds });
  }

  async function bulkDeleteWithFiles() {
    const targets = visibleGenericItems.filter((i) => bulkIds.includes(i.id));
    if (targets.length === 0) return;
    if (!confirm($t("downloads.bulk_delete_confirm", { count: targets.length }) as string)) return;
    let done = 0, failed = 0;
    for (const item of targets) {
      try {
        await invoke("delete_queue_download_with_file", { downloadId: item.id });
        removeDownload(item.id);
        done++;
      } catch {
        failed++;
      }
    }
    if (failed > 0) {
      showToast("error", $t("downloads.bulk_summary", { done, skipped: 0, failed }));
    }
    selectedIds = new Set();
  }

  // ── ITEM 18 (round 4): header concurrency control ──────────────────
  // Bound to the SAME settings value as Settings → Advanced
  // (advanced.max_concurrent_downloads). Changing it here persists via
  // the settings store AND pokes the engine via update_max_concurrent
  // (the same order Settings itself uses), so both places stay in sync
  // and it survives restart. Lowering never cancels running downloads —
  // the engine gate simply stops starting new ones.
  let maxConcurrent = $derived(getSettings()?.advanced.max_concurrent_downloads ?? 3);

  async function setMaxConcurrent(value: number) {
    const v = Math.min(10, Math.max(1, Math.floor(value) || 1));
    await updateSettings({ advanced: { max_concurrent_downloads: v } });
    try {
      await invoke("update_max_concurrent", { max: v });
    } catch {
      // The settings value is saved; the engine picks it up on next start.
    }
  }

  let hasDownloads = $derived(courseList.length > 0 || genericList.length > 0);
  let finishedCount = $derived(getFinishedCount());
  let dlStats = $derived(getDownloadStats());

  async function cancelDownload(courseId: number) {
    try {
      await pluginInvoke("courses", "cancel_course_download", { courseId });
    } catch (e: any) {
      const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
      showToast("error", msg);
    }
  }

  async function cancelGenericDownload(id: number, offerUndo = true) {
    const tgKey = telegramKeyFor(id);
    if (tgKey) {
      // Telegram citizen: stop the plugin transfer itself, permanently.
      // The local tombstone stops any late progress resurrecting it.
      cancelTelegramTransferLocal(tgKey);
      markGenericCancelled(id);
      try {
        await telegramCancelTransfer(tgKey);
      } catch {
        // Local state already truthful; plugin may be absent.
      }
      if (offerUndo) showUndoBar([id], { telegramKeys: { [id]: tgKey } });
      return;
    }
    const item = getDownloads().get(id);
    const isNami = item?.kind === "generic" && !!item.namiPull;
    // Optimistic ack (ITEM 13ii): the item shows Cancelled in the same tick;
    // the store treats Cancelled as terminal, so the killed process's late
    // error can never flip it to Error afterwards.
    markGenericCancelled(id);
    try {
      await invoke("cancel_generic_download", { downloadId: id });
    } catch {
      // Marked locally
    }
    try {
      // The Nami task key is the citizen's external key (profile pulls
      // register under their download id, not the queue id).
      const namiKey =
        item?.kind === "generic" && item.externalKey ? item.externalKey : String(id);
      await stopNamiDownload(namiKey);
    } catch {
      // Ignore if not a nami task
    }
    // Round 6 (item 4) + round 8 (finding 68): every individual
    // cancel offers its Undo, Nami pulls included.
    if (offerUndo) showUndoBar([id], { namiIds: isNami ? [id] : [] });
  }

  async function pauseDownload(id: number, quiet = false): Promise<boolean> {
    const tgKey = telegramKeyFor(id);
    if (tgKey) {
      setTelegramTransferPaused(tgKey, true);
      markGenericPaused(id);
      try {
        const ok = await telegramPauseTransfer(tgKey);
        if (!ok) throw new Error($t("common.error") as string);
        return true;
      } catch (e: any) {
        setTelegramTransferPaused(tgKey, false);
        markGenericResumed(id);
        if (!quiet) {
          const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
          showToast("error", msg);
        }
        return false;
      }
    }
    const item = getDownloads().get(id);
    if (item?.kind === "generic" && item.namiPull && item.externalKey) {
      // Round 10: pause the actual pull worker, not the queue.
      // Optimistic: card says Paused in the same tick; a backend
      // error puts it back to Downloading with a toast (truth, not
      // a stuck label either way).
      markGenericPaused(id);
      try {
        await pauseNamiDownload(item.externalKey);
        return true;
      } catch (e: any) {
        markGenericResumed(id);
        if (!quiet) {
          const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
          showToast("error", msg);
        }
        return false;
      }
    }
    markGenericPaused(id);
    try {
      await invoke("pause_download", { downloadId: id });
      return true;
    } catch (e: any) {
      markGenericResumed(id);
      if (!quiet) {
        const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
        showToast("error", msg);
      }
      return false;
    }
  }

  async function resumeDownload(id: number, quiet = false): Promise<boolean> {
    const tgKey = telegramKeyFor(id);
    if (tgKey) {
      setTelegramTransferPaused(tgKey, false);
      markGenericResumed(id);
      try {
        const ok = await telegramResumeTransfer(tgKey);
        if (!ok) throw new Error($t("common.error") as string);
        return true;
      } catch (e: any) {
        setTelegramTransferPaused(tgKey, true);
        markGenericPaused(id);
        if (!quiet) {
          const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
          showToast("error", msg);
        }
        return false;
      }
    }
    const item = getDownloads().get(id);
    if (item?.kind === "generic" && item.namiPull && item.externalKey) {
      // FIXED11: card returns to Downloading in the same tick as
      // the click (it used to stay Paused forever: the restore
      // helper ignored paused cards and progress upserts keep a
      // paused status). Backend error -> back to Paused + toast.
      markGenericResumed(id);
      try {
        await resumeNamiDownload(item.externalKey);
        return true;
      } catch (e: any) {
        markGenericPaused(id);
        if (!quiet) {
          const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
          showToast("error", msg);
        }
        return false;
      }
    }
    markGenericResumed(id);
    try {
      await invoke("resume_download", { downloadId: id });
      return true;
    } catch (e: any) {
      markGenericPaused(id);
      if (!quiet) {
        const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
        showToast("error", msg);
      }
      return false;
    }
  }

  async function retryDownload(id: number) {
    const tgKey = telegramKeyFor(id);
    if (tgKey) {
      restoreTelegramTransferLocal(tgKey);
      markGenericRestored(id);
      try {
        const ok = await telegramResumeTransfer(tgKey);
        if (!ok) throw new Error($t("common.error") as string);
      } catch (e: any) {
        const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
        showToast("error", msg);
      }
      return;
    }
    const item = getDownloads().get(id);
    if (item?.kind === "generic" && item.namiPull) {
      // Round 8 (finding 53): a failed Nami pull resumes from its
      // card — backend resumable retry first, incremental restart
      // as the fallback. Never "Download cannot be retried".
      try {
        const how = await retryNamiPull(id);
        if (how === "restarted") removeDownload(id);
        else markGenericRestored(id);
      } catch (e: any) {
        const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
        showToast("error", msg);
      }
      return;
    }
    try {
      await invoke("retry_download", { downloadId: id });
      markGenericRestored(id);
    } catch (e: any) {
      const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
      showToast("error", msg);
    }
  }

  let pendingRemove = $state<number | null>(null);
  let pendingRemoveTimer = $state<ReturnType<typeof setTimeout> | null>(null);
  let leftoversOpen = $state(false);
  let leftoverFiles = $state<LeftoverFile[]>([]);
  let leftoversId = $state<number | null>(null);

  async function removeOfferingLeftovers(id: number) {
    let files: LeftoverFile[] = [];
    try {
      files = await invoke<LeftoverFile[]>("failed_download_leftovers", { downloadId: id });
    } catch {
      files = [];
    }
    if (files.length > 0) {
      leftoverFiles = files;
      leftoversId = id;
      leftoversOpen = true;
      return;
    }
    await finishRemove(id, false);
  }

  async function finishRemove(id: number, deletePartials: boolean) {
    try {
      await invoke("remove_download", { downloadId: id, deletePartials });
    } catch {
      // Generic / client-side item not tracked in backend download_queue
    } finally {
      removeDownload(id);
    }
  }

  function removeItem(id: number) {
    if (pendingRemove === id) {
      if (pendingRemoveTimer) clearTimeout(pendingRemoveTimer);
      pendingRemove = null;
      pendingRemoveTimer = null;
      void removeOfferingLeftovers(id);
    } else {
      if (pendingRemoveTimer) clearTimeout(pendingRemoveTimer);
      pendingRemove = id;
      pendingRemoveTimer = setTimeout(() => {
        pendingRemove = null;
        pendingRemoveTimer = null;
      }, 3000);
    }
  }

  type DeleteWithFileResult = {
    file_status: "deleted" | "already_missing" | "no_file_recorded" | "refused_path";
    file_name: string | null;
  };

  type DeletePreview = {
    target_path: string;
    is_folder: boolean;
    file_count: number;
    total_size_bytes: number;
    files: string[];
  };

  function isBatchItem(item: GenericDownloadItem): boolean {
    if ((item.fileCount ?? 1) > 1 || (item.batchCount ?? 1) > 1) return true;
    // A completed item whose path has no file extension is most likely a
    // folder (playlist/gallery download). Previewing is safe either way:
    // confirmBatchDelete falls back to the single-file confirm when the
    // preview says it is one file.
    return !!item.filePath && fileExtension(item.filePath) === null;
  }

  // ITEM 8 (round 4): before a batch/folder delete, ask the backend
  // exactly what will be removed and say it in plain words. If the
  // preview cannot be produced, fail closed — nothing is deleted.
  async function confirmBatchDelete(item: GenericDownloadItem): Promise<boolean> {
    let preview: DeletePreview;
    try {
      preview = await invoke<DeletePreview>("preview_queue_delete", { itemId: item.id });
    } catch {
      showToast("error", $t("downloads.delete_preview_failed") as string);
      return false;
    }
    if (preview.is_folder || preview.file_count > 1) {
      return confirm(
        $t("downloads.delete_batch_confirm", {
          path: preview.target_path,
          count: preview.file_count,
          size: formatBytes(preview.total_size_bytes),
        }) as string,
      );
    }
    return confirmDeleteFile(fileDisplayName(preview.target_path, item.name));
  }

  function fileDisplayName(path: string | null | undefined, fallback: string): string {
    if (!path) return fallback;
    const name = path.replace(/\\/g, "/").split("/").pop() ?? "";
    return name || fallback;
  }

  // ITEM H confirm: NAMES the file and says the file itself will be
  // deleted — deliberately different wording from the ✕ remove-from-list
  // confirm, which never touches the disk.
  function confirmDeleteFile(name: string): boolean {
    return confirm(
      `${$t("downloads.delete_file")}: "${name}"\n${$t("downloads.delete_file_confirm")}`,
    );
  }

  async function removeItemWithFile(item: GenericDownloadItem) {
    const name = fileDisplayName(item.filePath, item.name);
    // Batch/playlist cards preview first (ITEM 8); single files keep the
    // round-3 confirm that names the file.
    if (isBatchItem(item)) {
      if (!(await confirmBatchDelete(item))) return;
    } else if (!confirmDeleteFile(name)) return;
    try {
      const result = await invoke<DeleteWithFileResult>("delete_queue_download_with_file", {
        downloadId: item.id,
      });
      // The backend emits fresh queue state; mirror the removal locally so
      // the card leaves in the same tick (the id is tombstoned backend-side,
      // so it cannot resurrect on the next sync).
      removeDownload(item.id);
      if (result.file_status === "already_missing") {
        showToast("info", `"${result.file_name ?? name}" — ${$t("downloads.delete_file")}: already gone`);
      }
    } catch (e: any) {
      const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
      showToast("error", msg);
    }
  }

  async function deleteHistoryEntryWithFile(entry: HistoryEntry) {
    const name = fileDisplayName(entry.file_path, entry.title || entry.url);
    if (!confirmDeleteFile(name)) return;
    try {
      const result = await invoke<DeleteWithFileResult>("delete_history_entry_with_file", {
        entryId: entry.id,
      });
      historyEntries = historyEntries.filter((e) => e.id !== entry.id);
      if (result.file_status === "already_missing") {
        showToast("info", `"${result.file_name ?? name}" — ${$t("downloads.delete_file")}: already gone`);
      }
    } catch (e: any) {
      const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
      showToast("error", msg);
    }
  }

  // FIXED11 clear-undo snapshot: the exact cards the trash removed,
  // restorable until dismissed (two-way doors).
  let clearedSnapshot = $state<DownloadItem[]>([]);

  async function clearFinished() {
    // Trash = clear FINISHED only (complete/failed/cancelled in the
    // active section's scope). Active, paused and queued cards are
    // never selected, History is never touched by this button, and
    // the confirm names the exact count before anything happens.
    const scope = clearScopeForFilter(statusFilter);
    const targets = selectClearFinished([...getDownloads().values()], scope);
    const count = targets.length;
    if (count === 0) return;
    const confirmKey =
      scope === "failed"
        ? "downloads.clear_confirm_failed"
        : scope === "completed"
          ? "downloads.clear_confirm_completed"
          : "downloads.clear_confirm_all";
    if (!confirm($t(confirmKey, { count }))) return;
    // Remove locally first and snapshot the exact cards: the
    // backend's post-clear queue sync would otherwise delete them
    // before Undo could remember them. Tombstones in the store
    // stop any lagging snapshot resurrecting them.
    const removed = clearFinishedLocal(scope);
    try {
      await invoke("clear_finished_downloads", { scope });
    } catch (e: any) {
      restoreClearedDownloads(removed);
      const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
      showToast("error", msg);
      return;
    }
    clearedSnapshot = removed;
  }

  function undoClearFinished() {
    if (clearedSnapshot.length === 0) return;
    restoreClearedDownloads(clearedSnapshot);
    clearedSnapshot = [];
  }

  async function pauseAll() {
    const wasActiveItems = [...getDownloads().values()].filter(
      (i) => i.status === "downloading" || i.status === "seeding",
    );
    const wasActive = wasActiveItems.map((i) => i.id);
    const wasActiveGeneric = wasActiveItems
      .filter((i) => i.kind === "generic" && !i.namiPull && i.platform !== "telegram")
      .map((i) => i.id);
    for (const id of wasActive) markGenericPaused(id);
    try {
      const keys = await pauseAllNamiDownloads();
      for (const item of getDownloads().values()) {
        if (item.kind === "generic" && item.externalKey && keys.includes(item.externalKey)) {
          markGenericPaused(item.id);
        }
      }
    } catch {
      // No Nami pull running.
    }
    pauseAllTelegramTransfers();
    try {
      await telegramPauseAllTransfers();
    } catch {
      // Telegram plugin absent: nothing to pause there.
    }
    try {
      await invoke("pause_all_downloads");
    } catch (e: any) {
      for (const id of wasActiveGeneric) markGenericResumed(id);
      const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
      showToast("error", msg);
    }
  }

  async function resumeAll() {
    // Every paused card returns to Downloading in the same tick;
    // a backend failure puts them back to Paused with a toast.
    const wasPausedItems = [...getDownloads().values()].filter(
      (i) => i.status === "paused",
    );
    const wasPaused = wasPausedItems.map((i) => i.id);
    const wasPausedGeneric = wasPausedItems
      .filter((i) => i.kind === "generic" && !i.namiPull && i.platform !== "telegram")
      .map((i) => i.id);
    for (const id of wasPaused) markGenericResumed(id);
    try {
      await resumeAllNamiDownloads();
    } catch {
      // No Nami pull paused.
    }
    resumeAllTelegramTransfers();
    try {
      await telegramResumeAllTransfers();
    } catch {
      // Telegram plugin absent: nothing to resume there.
    }
    try {
      await invoke("resume_all_downloads");
    } catch (e: any) {
      for (const id of wasPausedGeneric) markGenericPaused(id);
      const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
      showToast("error", msg);
    }
  }

  // Round 6 (items 3–4): Cancel all, in two steps that cannot be
  // confused. `requestCancelAll` ONLY opens the in-app confirm dialog
  // — on FIXED5 the ambient window.confirm did not gate the action
  // (everything cancelled the moment the button was pressed, whatever
  // the dialog's answer). The backend command runs solely from
  // `confirmCancelAll`, the dialog's affirmative button. A successful
  // cancel offers Undo with the exact ids it stopped.
  let cancelAllConfirmOpen = $state(false);
  let cancelAllKey = $derived(
    cancelAllConfirmKey(cancelCounts.active, cancelCounts.queued),
  );

  function requestCancelAll() {
    if (!cancelAllKey) return;
    cancelAllConfirmOpen = true;
  }

  async function confirmCancelAll() {
    cancelAllConfirmOpen = false;
    const ids: number[] = [];
    const telegramKeys: Record<number, string> = {};
    try {
      const res = await invoke<{
        active: number;
        queued: number;
        cancelled_ids: number[];
      }>("cancel_all_downloads");
      ids.push(...(res?.cancelled_ids ?? []));
    } catch (e: any) {
      const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
      showToast("error", msg);
    }
    // Telegram transfers are citizens too: Cancel all stops them in
    // the plugin, permanently — on FIXED6 they kept running and
    // reappeared after every cancel.
    try {
      const cancelled = await telegramCancelAllTransfers();
      const keys = cancelled.map((r) => r.key);
      for (const tr of cancelAllTelegramTransfersLocal(keys)) {
        ids.push(tr.genericId);
        telegramKeys[tr.genericId] = tr.key;
        markGenericCancelled(tr.genericId);
      }
      // Any key the local store did not know still maps for Undo.
      for (const key of keys) {
        const tr = getTelegramTransferByKey(key);
        if (tr && !(tr.genericId in telegramKeys)) {
          ids.push(tr.genericId);
          telegramKeys[tr.genericId] = key;
        }
      }
    } catch {
      // Telegram plugin absent: backend cancel already done.
    }
    // Nami profile pulls are citizens too: Cancel all stops them,
    // and they join the same Undo snapshot.
    let namiIds: number[] = [];
    try {
      namiIds = await stopNamiDownload();
      for (const id of namiIds) {
        if (!ids.includes(id)) ids.push(id);
        markGenericCancelled(id);
      }
    } catch {
      // No active Nami pull.
    }
    // Round 8 (finding 68): the Undo bar appears after EVERY Cancel
    // all, including when the cancelled set holds Telegram or Nami
    // items. State is shared (undo-cancel-store) so the bar also
    // shows for cancels made on other pages.
    if (ids.length > 0) showUndoBar(ids, { telegramKeys, namiIds });
  }

  // ── Round 6 (item 4) + round 8 (finding 68): Undo cancel ────────
  // One shared undo bar serves Cancel all, bulk cancel, single
  // cancels and Nami stops. Undo restores exactly the snapshot's
  // ids, each through its owner: backend queue, Telegram plugin, or
  // resumable Nami retry. Failures summarise into one toast.
  async function undoCancel() {
    const bar = takeUndoBar();
    if (!bar) return;
    // Fill in Telegram keys the snapshot may not carry (cancel made
    // before the citizen registered its key).
    const telegramKeys = { ...bar.telegramKeys };
    for (const id of bar.ids) {
      if (!(id in telegramKeys)) {
        const key = telegramKeyFor(id);
        if (key) telegramKeys[id] = key;
      }
    }
    const result = await performUndoCancel(
      { ...bar, telegramKeys },
      {
        undoBackend: (ids) =>
          invoke<number[]>("undo_cancel_downloads", { ids }),
        restoreTelegram: async (_id, key) => {
          restoreTelegramTransferLocal(key);
          const ok = await telegramResumeTransfer(key);
          if (!ok) throw new Error($t("common.error") as string);
        },
        retryNami: async (id) => {
          const how = await retryNamiPull(id);
          if (how === "restarted") removeDownload(id);
        },
        // Un-latch exactly the restored cards so they show their
        // true status instead of ghosting as "Cancelled".
        markRestored: (id) => markGenericRestored(id),
      },
    );
    toastBulkErrors(result.errors, "downloads.bulk_undo_failed");
  }

  async function revealFile(path: string) {
    try {
      await invoke("reveal_file", { path });
    } catch (e: any) {
      const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
      showToast("error", msg);
    }
  }

  // Play/Open (ITEM 14): opens the file itself with the OS default app,
  // reusing the existing `open_path_default` backend command (the same one
  // Settings and the Nami history store use), beside the folder reveal.
  async function openFile(path: string) {
    try {
      await invoke("open_path_default", { path });
    } catch (e: any) {
      const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
      showToast("error", msg);
    }
  }

  let reencodePath = $state<string | null>(null);

  function openReencode(path: string) {
    reencodePath = path;
  }

  let vopPath = $state<string | null>(null);

  type HistoryEntry = {
    id: number;
    url: string;
    platform: string;
    title: string;
    file_path: string | null;
    file_size_bytes: number | null;
    total_bytes: number | null;
    success: boolean;
    error: string | null;
    completed_at: number;
    thumbnail_url: string | null;
    kind: QueueKind | null;
  };

  let viewMode = $state<"active" | "history" | "tools">("active");

  // The toolbar acts on the list beneath it: view switcher in the centre,
  // bulk actions trailing. Registered here so the shell renders them.
  $effect(() => {
    const actions: ToolbarAction[] = [];
    if (viewMode === "active") {
      if (grouped.active.length > 0) {
        actions.push({ id: "pause-all", label: $t("downloads.pause_all") as string, icon: "M8 5v14M16 5v14", onClick: pauseAll });
      }
      if (grouped.paused.length > 0) {
        actions.push({ id: "resume-all", label: $t("downloads.resume_all") as string, icon: "M7 4l13 8-13 8z", onClick: resumeAll });
      }
      if (finishedCount > 0) {
        actions.push({ id: "clear-finished", label: $t("downloads.clear_finished") as string, icon: "M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3", onClick: clearFinished });
      }
    } else if (viewMode === "history" && historyEntries.length > 0) {
      actions.push({ id: "clear-history", label: $t("downloads.history_clear") as string, icon: "M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3", onClick: clearHistory });
    }
    return setToolbar({
      segments: [
        { id: "active", label: $t("downloads.view_queue") as string, count: filterCounts.active },
        { id: "history", label: $t("downloads.view_history") as string },
        { id: "tools", label: $t("downloads.view_tools") as string },
      ],
      activeSegment: viewMode,
      onSegment: (id) => {
        if (id === "history") { if (viewMode !== "history") toggleHistoryView(); }
        else if (id === "tools") { if (viewMode !== "tools") toggleToolsView(); }
        else viewMode = "active";
      },
      actions,
    });
  });
  let historyEntries = $state<HistoryEntry[]>([]);
  let historyLoading = $state(false);

  // The same sort control applies to the History tab (ITEM 6): history
  // entries adapt to the shared comparator (completed_at → recency).
  let sortedHistory = $derived(
    sortDownloads(
      historyEntries.map((e) => ({
        ...e,
        name: e.title || e.url,
        totalBytes: e.file_size_bytes ?? e.total_bytes,
        downloadedBytes: e.file_size_bytes ?? 0,
        completedAt: e.completed_at * 1000,
        lastUpdateAt: e.completed_at * 1000,
      })),
      downloadSort,
      sortDirection,
    ),
  );

  async function openFileFolder(filePath: string) {
    try {
      await invoke("reveal_file", { path: filePath });
    } catch {
      try {
        await invoke("open_path_default", { path: filePath });
      } catch {}
    }
  }

  async function loadHistory() {
    historyLoading = true;
    try {
      historyEntries = await invoke<HistoryEntry[]>("get_download_history");
    } catch (e: any) {
      const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
      showToast("error", msg);
    } finally {
      historyLoading = false;
    }
  }

  async function clearHistory() {
    if (!confirm($t("downloads.history_clear_confirm") as string)) return;
    try {
      await invoke("clear_download_history");
      historyEntries = [];
    } catch (e: any) {
      const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
      showToast("error", msg);
    }
  }

  function toggleHistoryView() {
    if (viewMode === "history") {
      viewMode = "active";
    } else {
      viewMode = "history";
      loadHistory();
    }
  }

  function toggleToolsView() {
    viewMode = viewMode === "tools" ? "active" : "tools";
  }

  async function historyRetry(url: string, platform: string) {
    try {
      const settings = (await import("$lib/stores/settings-store.svelte")).getSettings();
      const outputDir = settings?.download.default_output_dir ?? "";
      if (!outputDir) {
        showToast("error", $t("common.error") as string);
        return;
      }
      await invoke("download_from_url", {
        url,
        outputDir,
        downloadMode: null,
        quality: settings?.download.video_quality ?? "best",
        formatId: null,
        referer: null,
      });
      viewMode = "active";
      showToast("info", $t("downloads.history_requeued") as string);
    } catch (e: any) {
      const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
      showToast("error", msg);
    }
  }

  function fmtHistoryTime(unixSec: number): string {
    const ms = unixSec * 1000;
    const loc = get(i18nLocale) || "en";
    const lookup = loc.startsWith("pt") ? "pt" : "en";
    return timeAgo(ms, lookup);
  }



  let dragId = $state<number | null>(null);
  let dropTargetId = $state<number | null>(null);
  let dropPosition = $state<"before" | "after">("before");

  function onDragStart(e: DragEvent, id: number) {
    dragId = id;
    if (e.dataTransfer) {
      e.dataTransfer.effectAllowed = "move";
      e.dataTransfer.setData("text/plain", String(id));
    }
  }

  function onDragOver(e: DragEvent, id: number) {
    if (dragId === null || dragId === id) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = "move";
    const target = e.currentTarget as HTMLElement;
    const rect = target.getBoundingClientRect();
    const midpoint = rect.top + rect.height / 2;
    dropPosition = e.clientY < midpoint ? "before" : "after";
    dropTargetId = id;
  }

  function onDragLeave(e: DragEvent, id: number) {
    if (dropTargetId === id) {
      dropTargetId = null;
    }
  }

  async function onDrop(e: DragEvent, targetId: number) {
    e.preventDefault();
    const movingId = dragId;
    const position = dropPosition;
    dragId = null;
    dropTargetId = null;
    if (movingId === null || movingId === targetId) return;

    const order = grouped.queued.map((q) => q.id);
    const fromIdx = order.indexOf(movingId);
    if (fromIdx === -1) return;
    order.splice(fromIdx, 1);
    let targetIdx = order.indexOf(targetId);
    if (targetIdx === -1) return;
    if (position === "after") targetIdx += 1;
    order.splice(targetIdx, 0, movingId);

    try {
      await invoke<boolean>("reorder_queue", { ids: order });
    } catch (e: any) {
      const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
      showToast("error", msg);
    }
  }

  function onDragEnd() {
    dragId = null;
    dropTargetId = null;
  }

  function onKeydown(e: KeyboardEvent) {
    const target = e.target as HTMLElement | null;
    const tag = target?.tagName?.toLowerCase();
    const isEditable =
      tag === "input" ||
      tag === "textarea" ||
      tag === "select" ||
      target?.isContentEditable;
    if (isEditable) return;
    if (e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey && (e.key === "h" || e.key === "H")) {
      e.preventDefault();
      toggleHistoryView();
    }
  }

  onMount(() => {
    window.addEventListener("keydown", onKeydown);
    const tick = setInterval(() => { clock = Date.now(); }, 1000);
    return () => {
      window.removeEventListener("keydown", onKeydown);
      clearInterval(tick);
    };
  });

</script>

{#if hasDownloads || viewMode !== "active"}
  <div class="downloads-page downloads-mac">
    {#if viewMode === "active"}
    <!-- Round 6 (item 2): Pranto's final header shape. The page is a
         two-column grid: the main column (filter pills, selection row,
         bulk bar, card list) and a RIGHT RAIL whose column is reserved
         by the grid itself. The rail holds the controls as a VERTICAL
         stack in its own box and sticks in place while the list
         scrolls — no card, selection row or bulk bar can ever flow
         into its column, so nothing can overlap it in any tab state.
         (Rounds 4–5 put the controls in a horizontal zone inside the
         list's own flow; content kept sliding over it.) -->
    <div class="downloads-layout">
      <div class="downloads-main">
    <div class="downloads-header">
      <div class="header-zone header-zone-left">
        <div class="filter-pills segmented" role="tablist" aria-label={$t('downloads.filter_label')}>
          {#each [
            { value: 'all', labelKey: 'downloads.filter.all', count: filterCounts.all },
            { value: 'active', labelKey: 'downloads.filter.active', count: filterCounts.active },
            { value: 'queued', labelKey: 'downloads.filter.queued', count: filterCounts.queued },
            { value: 'completed', labelKey: 'downloads.filter.completed', count: filterCounts.completed },
            { value: 'failed', labelKey: 'downloads.filter.failed', count: filterCounts.failed },
          ] as pill}
            <button
              type="button"
              class="filter-pill segmented-btn"
              class:active={statusFilter === pill.value}
              role="tab"
              aria-selected={statusFilter === pill.value}
              onclick={() => { statusFilter = pill.value as StatusFilter; }}
            >
              <span>{$t(pill.labelKey)}</span>
              <span class="filter-count">{pill.count}</span>
              {#if pill.value === 'active' && filterCounts.paused > 0}
                <span class="filter-count">· {$t('downloads.paused_count', { count: filterCounts.paused })}</span>
              {/if}
            </button>
          {/each}
        </div>
      </div>
    </div>

    <!-- ITEM 7 (round 4): per-section select-all + bulk action bar. -->
    {#if visibleGenericItems.length > 0}
      <div class="selection-row">
        <label class="selection-all">
          <input
            type="checkbox"
            checked={allVisibleSelected(selectedIds, visibleIds)}
            onchange={toggleSelectAllVisible}
          />
          <span>{$t('downloads.select_all_view')}</span>
        </label>
        {#if bulkIds.length > 0}
          <span class="selection-count">{$t('downloads.selected_count', { count: bulkIds.length })}</span>
        {/if}
      </div>
    {/if}
    {#if bulkIds.length > 0}
      <div class="bulk-bar" role="toolbar" aria-label={$t('downloads.selected_count', { count: bulkIds.length })}>
        <span class="selection-count">{$t('downloads.selected_count', { count: bulkIds.length })}</span>
        <button type="button" class="bulk-btn danger" onclick={bulkDeleteWithFiles}>{$t('downloads.bulk_delete')}</button>
        <button type="button" class="bulk-btn" onclick={bulkPause}>{$t('downloads.pause')}</button>
        <button type="button" class="bulk-btn" onclick={bulkResume}>{$t('downloads.resume')}</button>
        <button type="button" class="bulk-btn" onclick={bulkCancel}>{$t('downloads.cancel')}</button>
      </div>
    {/if}

    <!-- Round 6 (item 4) + round 8 (finding 68): the shared Undo
         bar for the most recent cancel, wherever it was made. -->
    <UndoCancelBar onUndo={undoCancel} />
    {#if clearedSnapshot.length > 0}
      <div class="undo-bar" role="status">
        <span class="undo-bar-text">Removed {clearedSnapshot.length} finished {clearedSnapshot.length === 1 ? 'download' : 'downloads'}. Active, paused, queued and History were not touched.</span>
        <button type="button" class="bulk-btn" onclick={undoClearFinished}>{$t('downloads.undo')}</button>
        <button type="button" class="undo-bar-close" aria-label={$t('downloads.cancel_all_keep')} onclick={() => (clearedSnapshot = [])}>×</button>
      </div>
    {/if}

    <div class="download-list">
      {#if showSection.active}
        {#each grouped.active as item (item.id)}
          {@render genericItem(item)}
        {/each}

        {#each grouped.paused as item (item.id)}
          {@render genericItem(item)}
        {/each}

        {#each courseList as item (item.id)}
          {@render courseItem(item)}
        {/each}
      {/if}

      {#if showSection.queued && grouped.queued.length > 0}
        <h5 class="section-label">
          {$t('downloads.section_queued')}
          {#if grouped.queued.length > 1}
            <span class="queue-reorder-hint">{$t('downloads.reorder_hint')}</span>
          {/if}
        </h5>
        {#each grouped.queued as item (item.id)}
          <div
            class="queue-drop-zone"
            class:drop-before={dropTargetId === item.id && dropPosition === "before"}
            class:drop-after={dropTargetId === item.id && dropPosition === "after"}
            class:dragging={dragId === item.id}
            draggable="true"
            role="listitem"
            ondragstart={(e) => onDragStart(e, item.id)}
            ondragover={(e) => onDragOver(e, item.id)}
            ondragleave={(e) => onDragLeave(e, item.id)}
            ondrop={(e) => onDrop(e, item.id)}
            ondragend={onDragEnd}
          >
            {@render genericItem(item)}
          </div>
        {/each}
      {/if}

      {#if (showSection.completed || showSection.failed) && finishedFiltered.length > 0}
        <h5 class="section-label">{$t('downloads.section_finished')}</h5>
        {#each visibleFinished as item (item.id)}
          {@render genericItem(item)}
        {/each}
      {/if}
    </div>
      </div><!-- .downloads-main -->

      <!-- Round 6 (item 2): the controls rail — a VERTICAL stack in a
           fixed box on the right. Its grid column is always reserved,
           whether or not Cancel all is currently offered. -->
      <aside class="controls-rail">
        <div class="controls-stack">
          <SortControl
            label={$t('downloads.sort_label') as string}
            options={[
              { value: 'newest', label: $t('downloads.sort.newest') as string },
              { value: 'oldest', label: $t('downloads.sort.oldest') as string },
              { value: 'name', label: $t('downloads.sort.name') as string },
              { value: 'size', label: $t('downloads.sort.size') as string },
              { value: 'platform', label: $t('downloads.sort.platform') as string },
            ]}
            value={downloadSort}
            direction={sortDirection}
            onSelect={setDownloadSort}
          />
          {#if dlStats.totalDownloads > 0}
            <span class="downloads-stats">{$t('downloads.stats_line', { count: String(dlStats.totalDownloads), size: formatBytes(dlStats.totalBytes) })}</span>
          {/if}
          <label class="speed-limit-field">
            <span class="speed-limit-label">{$t('settings.advanced.max_concurrent_downloads')}</span>
            <select
              class="speed-limit-selector"
              value={maxConcurrent}
              onchange={(e) => void setMaxConcurrent(parseInt(e.currentTarget.value, 10))}
              aria-label={$t('settings.advanced.max_concurrent_downloads')}
            >
              {#each [1, 2, 3, 4, 5, 6, 7, 8, 9, 10] as n (n)}
                <option value={n}>{n}</option>
              {/each}
            </select>
          </label>
          {#if hasCancellable}
            <button type="button" class="cancel-all-btn" onclick={requestCancelAll}>{$t('downloads.cancel_all')}</button>
          {/if}
        </div>
      </aside>
    </div><!-- .downloads-layout -->

    <!-- Round 6 (item 3): the Cancel-all confirm is an in-app dialog.
         It is the ONLY path to the cancel_all_downloads command:
         nothing runs until "Cancel downloads" is pressed. -->
    {#if cancelAllConfirmOpen && cancelAllKey}
      <div
        class="cancel-all-backdrop"
        role="presentation"
        onclick={(e) => { if (e.target === e.currentTarget) cancelAllConfirmOpen = false; }}
      >
        <div class="cancel-all-dialog" role="alertdialog" aria-modal="true" aria-label={$t('downloads.cancel_all')}>
          <p class="cancel-all-message">{$t(cancelAllKey, { active: cancelCounts.active, queued: cancelCounts.queued })}</p>
          <div class="cancel-all-actions">
            <button type="button" class="bulk-btn" onclick={() => (cancelAllConfirmOpen = false)}>{$t('downloads.cancel_all_keep')}</button>
            <button type="button" class="bulk-btn danger" onclick={confirmCancelAll}>{$t('downloads.cancel_all_do')}</button>
          </div>
        </div>
      </div>
    {/if}
    {:else if viewMode === "history"}
      <div class="history-view">
        <div class="history-hero-head">
          <img src="/icons/history-64.png" alt="" class="downloads-head-icon" width="32" height="32" draggable="false" />
          <div class="history-hero-text">
            <h2 class="history-hero-title">{$t('downloads.view_history')}</h2>
          </div>
          <SortControl
            label={$t('downloads.sort_label') as string}
            options={[
              { value: 'newest', label: $t('downloads.sort.newest') as string },
              { value: 'oldest', label: $t('downloads.sort.oldest') as string },
              { value: 'name', label: $t('downloads.sort.name') as string },
              { value: 'size', label: $t('downloads.sort.size') as string },
              { value: 'platform', label: $t('downloads.sort.platform') as string },
            ]}
            value={downloadSort}
            direction={sortDirection}
            onSelect={setDownloadSort}
          />
        </div>
        {#if historyLoading}
          <p class="history-empty">{$t('downloads.history_loading')}</p>
        {:else if historyEntries.length === 0}
          <div class="history-empty-state">
            <img class="empty-state-art" src="/icons/history-64.png" alt="" width="72" height="72" draggable="false" />
            <p class="history-empty-text">{$t('downloads.history_empty')}</p>
          </div>
        {:else}
          <ul class="history-list">
            {#each sortedHistory as entry (entry.id)}
              <li class="history-item" data-success={entry.success}>
                <div class="history-item-head">
                  {#if entry.thumbnail_url}
                    <img
                      src={entry.thumbnail_url}
                      alt=""
                      class="queue-thumb"
                      loading="lazy"
                      onerror={(e) => { (e.target as HTMLImageElement).style.display = 'none'; }}
                    />
                  {/if}
                  <PlatformIcon platform={entry.platform} size={16} />
                  {#if entry.kind}
                    <QueueKindBadge kind={entry.kind} size={14} />
                  {/if}
                  <span class="history-title">{entry.title || entry.url}</span>
                  <span class="history-time">{fmtHistoryTime(entry.completed_at)}</span>
                </div>
                <div class="history-item-meta">
                  {#if entry.success && entry.file_size_bytes}
                    <span class="history-meta-chip">{formatBytes(entry.file_size_bytes)}</span>
                  {/if}
                  {#if !entry.success && entry.error}
                    <span class="history-meta-chip history-meta-error">{entry.error}</span>
                  {/if}
                </div>
                <div class="history-item-actions">

                  {#if entry.success && entry.file_path}
                    <button
                      class="action-icon-btn"
                      onclick={() => openFile(entry.file_path!)}
                      aria-label={$t('downloads.open_file')}
                      title={$t('downloads.open_file')}
                    >
                      <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                        <polygon points="6 3 20 12 6 21 6 3" />
                      </svg>
                    </button>
                    <button
                      class="action-icon-btn"
                      onclick={() => revealFile(entry.file_path!)}
                      aria-label={$t('downloads.open_folder')}
                      title={$t('downloads.open_folder')}
                    >
                      <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                        <path d="M22 19a2 2 0 01-2 2H4a2 2 0 01-2-2V5a2 2 0 012-2h5l2 3h9a2 2 0 012 2z" />
                      </svg>
                    </button>
                  {/if}
                  {#if entry.success && entry.file_path && entry.kind === "video"}
                    <button
                      class="action-icon-btn"
                      onclick={() => openReencode(entry.file_path!)}
                      aria-label={$t('reencode.action_label')}
                      title={$t('reencode.action_label')}
                    >
                      <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                        <polyline points="4 14 10 14 10 20" />
                        <polyline points="20 10 14 10 14 4" />
                        <line x1="14" y1="10" x2="21" y2="3" />
                        <line x1="3" y1="21" x2="10" y2="14" />
                      </svg>
                    </button>
                  {/if}
                  <button
                    class="action-icon-btn"
                    onclick={() => historyRetry(entry.url, entry.platform)}
                    aria-label={$t('downloads.history_redownload')}
                    title={$t('downloads.history_redownload')}
                  >
                    <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                      <polyline points="23 4 23 10 17 10" />
                      <path d="M20.49 15a9 9 0 11-2.12-9.36L23 10" />
                    </svg>
                  </button>
                  {#if entry.file_path}
                    <button
                      class="action-icon-btn delete-file-btn"
                      onclick={() => deleteHistoryEntryWithFile(entry)}
                      aria-label={$t('downloads.delete_file')}
                      title={$t('downloads.delete_file')}
                    >
                      <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                        <polyline points="3 6 5 6 21 6" />
                        <path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6m3 0V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2" />
                        <line x1="10" y1="11" x2="10" y2="17" />
                        <line x1="14" y1="11" x2="14" y2="17" />
                      </svg>
                    </button>
                  {/if}
                </div>
              </li>
            {/each}
          </ul>
        {/if}
      </div>
    {:else}
      <ToolsPanel />
    {/if}
  </div>
{:else}
  <div class="downloads-empty downloads-mac-empty">
    <Mascot emotion="idle" />
    <div class="empty-copy">
      <p class="empty-text">{$t('downloads.empty')}</p>
      <p class="empty-hint">{$t('downloads.empty_hint')}</p>
    </div>
    <a href="/" class="btn btn-primary btn-lg">{$t('downloads.empty_cta')}</a>
    {#if dlStats.totalDownloads > 0}
      <p class="empty-value">{$t('downloads.stats_line', { count: String(dlStats.totalDownloads), size: formatBytes(dlStats.totalBytes) })}</p>
    {/if}
    <div class="empty-links">
      <button class="history-link" onclick={toggleHistoryView}>
        <svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <circle cx="12" cy="12" r="9" />
          <polyline points="12 7 12 12 15 14" />
        </svg>
        {$t('downloads.history_view_link')}
      </button>
      <button class="history-link" onclick={toggleToolsView}>
        <svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M14.7 6.3a4 4 0 0 0-5.4 5.4L3 18l3 3 6.3-6.3a4 4 0 0 0 5.4-5.4l-2.6 2.6-2.4-2.4z" />
        </svg>
        {$t('tools.tab')}
      </button>
    </div>
  </div>
{/if}

<ReencodeDialog bind:inputPath={reencodePath} />

<FailedLeftoversDialog
  bind:open={leftoversOpen}
  files={leftoverFiles}
  onRemove={(deletePartials) => {
    if (leftoversId !== null) void finishRemove(leftoversId, deletePartials);
  }}
/>

{#if vopPath}
  <VideoOpsOverlay filePath={vopPath} onClose={() => (vopPath = null)} />
{/if}

{#snippet genericItem(item: GenericDownloadItem)}
  <div
    class="download-item"
    class:selected={selectedIds.has(item.id)}
    data-status={item.status}
    data-phase={item.phase}
    onclick={(event) => onCardClick(event, item.id)}
    role="presentation"
  >
    <div class="item-row">
      <input
        type="checkbox"
        class="item-select"
        checked={selectedIds.has(item.id)}
        onchange={() => toggleItemSelected(item.id)}
        aria-label={item.name}
      />
      <DownloadPoster
        src={item.thumbnail_url}
        kind={item.queueKind}
        loading={item.status === "downloading" && (item.phase === "fetching_info" || item.phase === "preparing" || item.phase === "queued_starting")}
        durationSeconds={item.durationSeconds}
        size={item.status === "downloading" || item.status === "paused" || item.status === "seeding" ? "md" : "sm"}
      />
      <div class="item-body">
        <div class="item-header">
          <div class="item-header-left">
            <span class="item-name" title={item.name}>{item.name}</span>
          </div>
          <div class="item-header-actions">
            {#if item.status === "downloading"}
              {#if item.namiPull || (item.canPause !== false && item.queueKind !== "image")}
                <button
                  class="action-icon-btn"
                  onclick={() => pauseDownload(item.id)}
                  aria-label={$t('downloads.pause')}
                  title={$t('downloads.pause')}
                >
                  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <rect x="6" y="4" width="4" height="16" />
                    <rect x="14" y="4" width="4" height="16" />
                  </svg>
                </button>
              {/if}
              <button
                class="action-icon-btn"
                onclick={() => cancelGenericDownload(item.id)}
                aria-label={$t('downloads.cancel')}
                title={$t('downloads.cancel')}
              >
                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                  <path d="M18 6L6 18M6 6l12 12" />
                </svg>
              </button>
            {:else if item.status === "seeding"}
              {#if item.filePath}
                <button
                  class="action-icon-btn"
                  onclick={() => revealFile(item.filePath!)}
                  aria-label={$t('downloads.open_folder')}
                  title={$t('downloads.open_folder')}
                >
                  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M22 19a2 2 0 01-2 2H4a2 2 0 01-2-2V5a2 2 0 012-2h5l2 3h9a2 2 0 012 2z" />
                  </svg>
                </button>
              {/if}
              <button
                class="action-icon-btn"
                onclick={() => removeItem(item.id)}
                aria-label={$t('downloads.stop')}
                title={$t('downloads.stop')}
              >
                <svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor">
                  <rect x="6" y="6" width="12" height="12" />
                </svg>
              </button>
            {:else if item.status === "paused"}
              <button
                class="action-icon-btn"
                onclick={() => resumeDownload(item.id)}
                aria-label={$t('downloads.resume')}
              >
                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                  <polygon points="5 3 19 12 5 21 5 3" />
                </svg>
              </button>
              <button
                class="action-icon-btn"
                onclick={() => cancelGenericDownload(item.id)}
                aria-label={$t('downloads.cancel')}
              >
                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                  <path d="M18 6L6 18M6 6l12 12" />
                </svg>
              </button>
            {:else if item.status === "error"}
              <button
                class="action-icon-btn"
                onclick={() => retryDownload(item.id)}
                aria-label={$t('downloads.retry')}
              >
                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                  <polyline points="23 4 23 10 17 10" />
                  <path d="M20.49 15a9 9 0 11-2.12-9.36L23 10" />
                </svg>
              </button>
              <button
                class="action-icon-btn"
                class:confirm-remove={pendingRemove === item.id}
                onclick={() => removeItem(item.id)}
                aria-label={pendingRemove === item.id ? $t('downloads.confirm_remove') : $t('common.close')}
                title={pendingRemove === item.id ? $t('downloads.confirm_remove') : undefined}
              >
                {#if pendingRemove === item.id}
                  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M5 12l5 5L20 7" />
                  </svg>
                {:else}
                  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M18 6L6 18M6 6l12 12" />
                  </svg>
                {/if}
              </button>
            {:else if item.status === "cancelled"}
              <!-- Two-way door: a cancelled card can be retried from
                   the card itself, Nami pulls included (finding 53). -->
              <button
                class="action-icon-btn"
                onclick={() => retryDownload(item.id)}
                aria-label={$t('downloads.retry')}
                title={$t('downloads.retry')}
              >
                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                  <polyline points="23 4 23 10 17 10" />
                  <path d="M20.49 15a9 9 0 11-2.12-9.36L23 10" />
                </svg>
              </button>
              <button
                class="action-icon-btn"
                class:confirm-remove={pendingRemove === item.id}
                onclick={() => removeItem(item.id)}
                aria-label={pendingRemove === item.id ? $t('downloads.confirm_remove') : $t('common.close')}
                title={pendingRemove === item.id ? $t('downloads.confirm_remove') : undefined}
              >
                {#if pendingRemove === item.id}
                  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M5 12l5 5L20 7" />
                  </svg>
                {:else}
                  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M18 6L6 18M6 6l12 12" />
                  </svg>
                {/if}
              </button>
            {:else if item.status === "complete" && item.filePath}

              <button
                class="action-icon-btn"
                onclick={() => openFile(item.filePath!)}
                aria-label={$t('downloads.open_file')}
                title={$t('downloads.open_file')}
              >
                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                  <polygon points="6 3 20 12 6 21 6 3" />
                </svg>
              </button>
              <button
                class="action-icon-btn"
                onclick={() => revealFile(item.filePath!)}
                aria-label={$t('downloads.open_folder')}
                title={$t('downloads.open_folder')}
              >
                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                  <path d="M22 19a2 2 0 01-2 2H4a2 2 0 01-2-2V5a2 2 0 012-2h5l2 3h9a2 2 0 012 2z" />
                </svg>
              </button>
              {#if item.queueKind === "video"}
                <button
                  class="action-icon-btn"
                  onclick={() => openReencode(item.filePath!)}
                  aria-label={$t('reencode.action_label')}
                  title={$t('reencode.action_label')}
                >
                  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <polyline points="4 14 10 14 10 20" />
                    <polyline points="20 10 14 10 14 4" />
                    <line x1="14" y1="10" x2="21" y2="3" />
                    <line x1="3" y1="21" x2="10" y2="14" />
                  </svg>
                </button>
              {/if}
              <button
                class="action-icon-btn delete-file-btn"
                onclick={() => removeItemWithFile(item)}
                aria-label={$t('downloads.delete_file')}
                title={$t('downloads.delete_file')}
              >
                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                  <polyline points="3 6 5 6 21 6" />
                  <path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6m3 0V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2" />
                  <line x1="10" y1="11" x2="10" y2="17" />
                  <line x1="14" y1="11" x2="14" y2="17" />
                </svg>
              </button>
              <button
                class="action-icon-btn"
                class:confirm-remove={pendingRemove === item.id}
                onclick={() => removeItem(item.id)}
                aria-label={pendingRemove === item.id ? $t('downloads.confirm_remove') : $t('common.close')}
                title={pendingRemove === item.id ? $t('downloads.confirm_remove') : undefined}
              >
                {#if pendingRemove === item.id}
                  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M5 12l5 5L20 7" />
                  </svg>
                {:else}
                  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M18 6L6 18M6 6l12 12" />
                  </svg>
                {/if}
              </button>
            {:else if item.status === "complete"}
              {#if item.filePath}
                <button
                  class="action-icon-btn"
                  onclick={() => openFile(item.filePath!)}
                  aria-label={$t('downloads.open_file')}
                  title={$t('downloads.open_file')}
                >
                  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <polygon points="6 3 20 12 6 21 6 3" />
                  </svg>
                </button>
                <button
                  class="action-icon-btn"
                  onclick={() => openFileFolder(item.filePath!)}
                  aria-label={$t('downloads.open_folder')}
                  title={$t('downloads.open_folder')}
                >
                  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z" />
                  </svg>
                </button>
              {/if}
              {#if item.filePath && item.queueKind === "video"}
                <button
                  class="action-icon-btn"
                  onclick={() => (vopPath = item.filePath!)}
                  aria-label={$t('downloads.vop.action_label')}
                  title={$t('downloads.vop.action_label')}
                >
                  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M12 2 2 7l10 5 10-5-10-5Z" />
                    <path d="m2 17 10 5 10-5M2 12l10 5 10-5" />
                  </svg>
                </button>
              {/if}
              {#if item.filePath}
                <button
                  class="action-icon-btn delete-file-btn"
                  onclick={() => removeItemWithFile(item)}
                  aria-label={$t('downloads.delete_file')}
                  title={$t('downloads.delete_file')}
                >
                  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <polyline points="3 6 5 6 21 6" />
                    <path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6m3 0V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2" />
                    <line x1="10" y1="11" x2="10" y2="17" />
                    <line x1="14" y1="11" x2="14" y2="17" />
                  </svg>
                </button>
              {/if}
              <button
                class="action-icon-btn"
                class:confirm-remove={pendingRemove === item.id}
                onclick={() => removeItem(item.id)}
                aria-label={pendingRemove === item.id ? $t('downloads.confirm_remove') : $t('common.close')}
                title={pendingRemove === item.id ? $t('downloads.confirm_remove') : undefined}
              >
                {#if pendingRemove === item.id}
                  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M5 12l5 5L20 7" />
                  </svg>
                {:else}
                  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M18 6L6 18M6 6l12 12" />
                  </svg>
                {/if}
              </button>
            {:else if item.status === "queued"}
              <button
                class="action-icon-btn"
                onclick={() => pauseDownload(item.id)}
                aria-label={$t('downloads.pause')}
                title={$t('downloads.pause')}
              >
                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                  <rect x="6" y="4" width="4" height="16" />
                  <rect x="14" y="4" width="4" height="16" />
                </svg>
              </button>
              <button
                class="action-icon-btn"
                onclick={() => cancelGenericDownload(item.id)}
                aria-label={$t('downloads.cancel')}
              >
                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                  <path d="M18 6L6 18M6 6l12 12" />
                </svg>
              </button>
              <button
                class="action-icon-btn"
                class:confirm-remove={pendingRemove === item.id}
                onclick={() => removeItem(item.id)}
                aria-label={pendingRemove === item.id ? $t('downloads.confirm_remove') : $t('downloads.confirm_remove')}
                title={$t('downloads.confirm_remove')}
              >
                {#if pendingRemove === item.id}
                  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M5 12l5 5L20 7" />
                  </svg>
                {:else}
                  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <line x1="5" y1="12" x2="19" y2="12" />
                  </svg>
                {/if}
              </button>
            {/if}
            {#if item.status === "complete" && item.skipReason}
              <span class="item-status item-status-skip" data-status={item.status}>
                {$t('downloads.already_on_disk')}
              </span>
            {:else}
              <span class="item-status" data-status={item.status}>
                {$t(`downloads.status.${item.status}`)}
              </span>
            {/if}
          </div>
        </div>

        {#if showsOriginLine(item.originLabel)}
          <div class="item-origin" title={item.originLabel}>{item.originLabel}</div>
        {/if}
        {#if item.status === "complete" && item.skipReason}
          <div class="item-skip-reason">{item.skipReason}</div>
        {/if}

        <div class="item-meta">
          <PlatformIcon platform={item.platform} size={14} />
          <span class="meta-text">{platformLabel(item.platform)}</span>
          {#if item.author}
            <span class="meta-sep" aria-hidden="true">·</span>
            <span class="meta-text meta-author" title={item.author}>{item.author}</span>
          {/if}
          <QueueKindBadge kind={item.queueKind} size={13} />
          {#if formatChip(item)}
            <span class="format-chip" title={$t('downloads.quality_hint')}>{formatChip(item)}</span>
          {:else if qualityChip(item)}
            <span class="quality-chip" title={$t('downloads.quality_hint')}>{qualityChip(item)}</span>
          {/if}
          {#if item.status === "complete"}
            {#if item.totalBytes || item.fileSizeBytes || item.downloadedBytes}
              <span class="meta-sep" aria-hidden="true">·</span>
              <span class="meta-text">{formatBytes(item.totalBytes ?? item.fileSizeBytes ?? item.downloadedBytes)}</span>
            {:else if (item.fileCount ?? 0) > 0}
              <span class="meta-sep" aria-hidden="true">·</span>
              <span class="meta-text">{item.fileCount} {item.fileCount === 1 ? 'file' : 'files'}</span>
            {/if}
          {:else if item.status === "downloading" && item.totalBytes}
            <span class="meta-sep" aria-hidden="true">·</span>
            <span class="meta-text">≈ {formatBytes(Math.max(item.totalBytes, item.downloadedBytes))}</span>
          {/if}
        </div>

        {#if item.warning}
          <p class="item-warning">{item.warning}</p>
        {/if}

        {#if item.status === "complete" && (item.batchCount ?? 0) > 1}
          <BatchSummary id={item.id} fileCount={item.fileCount} batchCount={item.batchCount} />
        {/if}

        <!-- Round 8 (finding 55): every card says what it is doing —
             stage in plain words, MB so far / total (or MB so far
             when no total is known), speed, ETA, fragments. Nami
             pulls show posts checked X of Y, landed/skipped/failed,
             left, and the current file. Percent exists only with a
             true total; otherwise counts + indeterminate bar. -->
        {#if item.namiPull}
          {@const nami = item.nami}
          {@const stageKey = namiStageKey(nami?.stage ?? item.phase, nami?.stageKey)}
          <div class="nami-live" role="status">
            <span class="nami-stage">
              {stageKey ? $t(stageKey) : (nami?.stage ?? item.phase)}
              {#if nami?.stageTotal && nami.stageTotal > 1 && nami.stageIndex !== null}
                <span class="stats-sep">&middot;</span>
                {$t('nami.live_stage_index', { index: nami.stageIndex, total: nami.stageTotal })}
              {/if}
            </span>
            <div class="item-stats nami-counts">
              {#if !nami?.totalUnverified && nami?.postsTotal !== null && nami?.postsTotal !== undefined}
                <span>{$t('nami.live_checked_of', { checked: nami.postsChecked, total: nami.postsTotal })}</span>
                <span class="stats-sep">&middot;</span>
                <span>{$t('nami.live_posts_left', { count: Math.max(0, nami.postsTotal - nami.postsChecked) })}</span>
                <span class="stats-sep">&middot;</span>
              {:else if (nami?.postsChecked ?? 0) > 0 && item.status === "downloading"}
                <span>{$t('nami.live_checked', { count: nami?.postsChecked ?? 0 })}</span>
                <span class="stats-sep">&middot;</span>
              {/if}
              <span>{$t('nami.live_landed', { count: nami?.filesLanded ?? item.fileCount ?? 0 })}</span>
              {#if (nami?.filesSkipped ?? 0) > 0}
                <span class="stats-sep">&middot;</span>
                <span>{$t('nami.live_skipped', { count: nami?.filesSkipped ?? 0 })}</span>
              {/if}
              {#if (nami?.filesFailed ?? 0) > 0}
                <span class="stats-sep">&middot;</span>
                <span>{$t('nami.live_failed', { count: nami?.filesFailed ?? 0 })}</span>
              {/if}
              {#if !nami?.totalUnverified && nami?.filesTotal !== null && nami?.filesTotal !== undefined}
                <span class="stats-sep">&middot;</span>
                <span>{$t('nami.live_files_left', { count: Math.max(0, nami.filesTotal - (nami.filesLanded + nami.filesSkipped + nami.filesFailed)) })}</span>
              {/if}
              {#if item.speed > 0}
                <span class="stats-sep">&middot;</span>
                <span class="stat-speed">{formatSpeed(item.speed)}</span>
              {/if}
              {#if formatEta(item.etaSeconds)}
                <span class="stats-sep">&middot;</span>
                <span class="eta-pill">ETA {formatEta(item.etaSeconds)}</span>
              {/if}
            </div>
            {#if (item.status === "downloading" || item.status === "paused") && nami}
              <div class="nami-current" role="status">
                {item.status === "paused" ? "Paused — " : ""}{namiLiveSegments(nami).join(" · ")}
              </div>
            {/if}
            {#if nami?.currentFile && item.status === "downloading"}
              <div class="nami-current" title={nami.currentFile}>
                {$t('nami.live_current_file', { file: nami.currentFile })}
              </div>
            {/if}
            {#if item.status === "complete" || item.status === "error" || item.status === "cancelled"}
              {@const summary = namiFinalSummary(nami)}
              {@const wording = namiCountingWording(nami, profileCheckPlatformLabel(item.platform) || platformLabel(item.platform))}
              {#if summary}
                <div class="nami-final">
                  {#if wording?.kind === "fast_recheck"}
                    <!-- Fast recheck: say what happened; the early-stop
                         count is NOT the already-downloaded total. -->
                    <div class="nami-total-unverified" role="note">{wording.text}</div>
                  {:else}
                    {#if summary.postsTotal !== null}
                      <span>{$t('nami.final_posts', { total: summary.postsTotal })}</span>
                      <span class="stats-sep">&middot;</span>
                    {:else if summary.postsChecked !== null}
                      <span>{$t('nami.live_checked', { count: summary.postsChecked })}</span>
                      <span class="stats-sep">&middot;</span>
                    {/if}
                    {#if summary.filesTotal !== null}
                      <span>{summary.filesTotal} files in total</span>
                      <span class="stats-sep">&middot;</span>
                    {/if}
                    <span>{$t('nami.live_landed', { count: summary.filesLanded })}</span>
                    <span class="stats-sep">&middot;</span>
                    <span>{$t('nami.live_skipped', { count: summary.filesSkipped })}</span>
                    <span class="stats-sep">&middot;</span>
                    <span>{$t('nami.live_failed', { count: summary.filesFailed })}</span>
                    {#if summary.failedIds.length > 0}
                      <div class="nami-failed-ids" title={summary.failedIds.join(', ')}>
                        {$t('nami.final_failed_ids', { ids: summary.failedIds.join(', ') })}
                      </div>
                    {/if}
                    {#if wording?.kind === "verified"}
                      <div class="nami-total-unverified" role="note">{wording.text}</div>
                    {:else if summary.showCountingCutNote && item.status === "complete"}
                      <!-- Counting-cut note ONLY when counting failed. -->
                      <div class="nami-total-unverified" role="note">
                        {$t('nami.total_unverified_note', { platform: profileCheckPlatformLabel(item.platform) || platformLabel(item.platform) })}
                      </div>
                    {/if}
                  {/if}
                </div>
              {/if}
            {/if}
          </div>
        {:else if item.status === "downloading"}
          <DownloadPhases
            phase={item.phase}
            plannedFormats={item.plannedFormats}
            stream={item.stream}
            streamsDone={item.streamsDone}
            fragmentIndex={item.fragmentIndex}
            fragmentCount={item.fragmentCount}
            command={item.command}
            downloadMode={item.downloadMode}
            activity={getLogActivity(item.id)}
          />
          {#if (item.batchCount ?? 0) > 1}
            <div class="item-stats">
              <span>{$t('downloads.batch.progress', { current: item.batchIndex ?? 1, total: item.batchCount })}</span>
              {#if item.batchCurrentTitle}
                <span class="stats-sep">&middot;</span>
                <span class="stats-truncate" title={item.batchCurrentTitle}>{item.batchCurrentTitle}</span>
              {/if}
            </div>
          {/if}
          <div class="item-stats">
            {#if item.totalBytes && item.totalBytes > 0}
              <span>{$t('downloads.bytes_of_total', { done: formatBytes(item.downloadedBytes), total: formatBytes(Math.max(item.totalBytes, item.downloadedBytes)) })}</span>
            {:else if item.downloadedBytes > 0}
              <span>{$t('downloads.bytes_so_far', { done: formatBytes(item.downloadedBytes) })}</span>
            {:else if (item.fileCount ?? 0) > 0}
              <span>{$t('nami.live_files_so_far', { count: item.fileCount ?? 0 })}</span>
            {/if}
            {#if item.fragmentCount && item.fragmentCount > 1}
              <span class="stats-sep">&middot;</span>
              <span>{$t('downloads.detail.fragments', { index: String(item.fragmentIndex ?? 0), count: String(item.fragmentCount) })}</span>
            {/if}
            {#if item.speed > 0}
              <span class="stats-sep">&middot;</span>
              <span class="stat-speed">{formatSpeed(item.speed)}</span>
            {/if}
            {#if formatEta(item.etaSeconds)}
              <span class="stats-sep">&middot;</span>
              <span class="eta-pill">ETA {formatEta(item.etaSeconds)}</span>
            {/if}
            {#if elapsedLabel(item)}
              <span class="stats-sep">&middot;</span>
              <span>{elapsedLabel(item)}</span>
            {/if}
            {#if item.speed > 0}
              <DownloadSpeedGraph points={getSpeedHistory(item.id)} />
            {/if}
          </div>
        {:else if item.status === "seeding"}
          <div class="item-stats">
            {#if item.totalBytes}
              <span>{formatBytes(item.totalBytes)}</span>
              <span class="stats-sep">&middot;</span>
            {/if}
            {#if item.speed > 0}
              <span>{formatSpeed(item.speed)}</span>
              <DownloadSpeedGraph points={getSpeedHistory(item.id)} />
            {/if}
          </div>
        {:else if item.status === "paused" || item.status === "cancelled" || item.status === "error"}
          {#if item.downloadedBytes > 0}
            <div class="item-stats">
              {#if item.totalBytes && item.totalBytes > 0}
                <span>{$t('downloads.bytes_of_total', { done: formatBytes(item.downloadedBytes), total: formatBytes(Math.max(item.totalBytes, item.downloadedBytes)) })}</span>
              {:else}
                <span>{$t('downloads.bytes_so_far', { done: formatBytes(item.downloadedBytes) })}</span>
              {/if}
              {#if item.fragmentCount && item.fragmentCount > 1}
                <span class="stats-sep">&middot;</span>
                <span>{$t('downloads.detail.fragments', { index: String(item.fragmentIndex ?? 0), count: String(item.fragmentCount) })}</span>
              {/if}
            </div>
          {/if}
        {/if}

        {#if item.status === "error" && item.error}
          <RootCauseHint error={item.error} onRetry={() => retryDownload(item.id)} />
        {/if}

        {#if item.status !== "queued" && item.status !== "complete"}
          {@const bar = progressBarState(item.percent, item.status)}
          <div class="progress-row">
            <div class="progress-track">
              <div
                class="progress-fill"
                data-status={item.status}
                class:indeterminate={bar.kind === "indeterminate" && item.status === "downloading"}
                class:indeterminate-static={bar.kind === "indeterminate" && item.status !== "downloading"}
                style:width="{bar.kind === 'determinate' ? bar.percent.toFixed(1) : 30}%"
              ></div>
            </div>
            {#if bar.kind === "indeterminate"}
              <span class="item-percent indeterminate-glyph" title={$t('downloads.percent_unknown')}>&hellip;</span>
            {:else}
              <span class="item-percent">{bar.label}</span>
            {/if}
          </div>
        {/if}

        {#if item.status !== "queued"}
          <DownloadLog id={item.id} status={item.status} suppressRawStatus={(item.batchCount ?? 0) > 1} />
          <DownloadCommand id={item.id} command={item.command} status={item.status} />
        {/if}
      </div>
    </div>
  </div>
{/snippet}

{#snippet courseItem(item: CourseDownloadItem)}
  {@const courseBar = progressBarState(item.percent, item.status)}
  <div class="download-item" data-status={item.status}>
    <div class="item-header">
      <span class="item-name">{item.name}</span>
      <div class="item-header-actions">
        {#if item.status === "downloading"}
          <button
            class="action-icon-btn"
            onclick={() => cancelDownload(item.id)}
            aria-label={$t('downloads.cancel')}
          >
            <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
              <path d="M18 6L6 18M6 6l12 12" />
            </svg>
          </button>
        {/if}
        <span class="item-status" data-status={item.status}>
          {$t(`downloads.status.${item.status}`)}
        </span>
      </div>
    </div>

    {#if item.status === "downloading"}
      {#if item.currentModule}
        <span class="item-detail">
          {item.currentModule} &middot; {item.currentPage}
        </span>
      {/if}

      <div class="item-stats">
        {#if item.totalPages > 0}
          <span>{$t('downloads.page_progress', { current: item.completedPages, total: item.totalPages })}</span>
          <span class="stats-sep">&middot;</span>
          <span>{$t('downloads.module_progress', { current: item.currentModuleIndex, total: item.totalModules })}</span>
        {/if}
        {#if item.bytesDownloaded > 0}
          <span class="stats-sep">&middot;</span>
          <span>{formatBytes(item.bytesDownloaded)}</span>
        {/if}
      </div>

      <div class="item-stats">
        <span>{formatSpeed(item.speed)}</span>
        {#if item.speed > 0}
          <DownloadSpeedGraph points={getSpeedHistory(item.id)} />
        {/if}
      </div>
    {/if}

    {#if item.status === "complete" && item.bytesDownloaded > 0}
      <span class="item-detail">{formatBytes(item.bytesDownloaded)}</span>
    {/if}

    {#if item.status === "error" && item.error}
      <RootCauseHint error={item.error} />
    {/if}

    <div class="progress-track">
      <div
        class="progress-fill"
        data-status={item.status}
        class:indeterminate={courseBar.kind === "indeterminate" && item.status === "downloading"}
        style:width="{courseBar.kind === 'determinate' ? courseBar.percent.toFixed(1) : 30}%"
      ></div>
    </div>

    <span class="item-percent">{courseBar.kind === "determinate" ? courseBar.label : "…"}</span>

    {#if item.status !== "queued"}
      <DownloadLog id={item.id} />
    {/if}
  </div>
{/snippet}

<style>
  /* ---------- Empty state ---------- */

  .downloads-empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    flex: 1;
    min-height: 0;
    gap: var(--space-4);
    color: var(--text-dim);
  }

  .empty-copy {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--space-1);
    text-align: center;
  }

  .empty-text {
    margin: 0;
    font-family: var(--font-display);
    font-size: var(--text-lg);
    font-weight: 600;
    letter-spacing: var(--track-snug);
    color: var(--text);
  }

  .empty-hint {
    margin: 0;
    max-width: 380px;
    font-size: var(--text-base);
    line-height: var(--leading-base);
    color: var(--text-dim);
  }

  .empty-value {
    margin: 0;
    font-size: var(--text-sm);
    color: var(--text-dim);
    font-variant-numeric: tabular-nums;
  }

  .empty-links {
    display: flex;
    gap: var(--space-2);
    margin-top: var(--space-2);
  }

  .history-link {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 26px;
    padding: 0 var(--space-3);
    border: none;
    border-radius: var(--radius-full);
    background: transparent;
    color: var(--text-muted);
    font-size: var(--text-sm);
    font-weight: 500;
    cursor: pointer;
  }

  @media (hover: hover) {
    .history-link:hover {
      background: var(--fill-1);
      color: var(--text);
    }
  }

  /* ---------- Page ---------- */

  .downloads-page {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    padding: var(--space-4) var(--space-5) var(--space-6);
    /* Round 6: widened 880 → 1180 so the controls rail gets its own
       reserved column beside the list (the list keeps ~880px). */
    max-width: 1180px;
    margin: 0 auto;
    width: 100%;
    overflow-y: auto;
    flex: 1;
    min-height: 0;
  }

  .downloads-header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    min-height: 28px;
  }

  .history-hero-head {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    padding: var(--space-2) 0 var(--space-3);
    margin-bottom: var(--space-2);
    border-bottom: var(--hairline) solid var(--separator);
  }

  .history-hero-title {
    font-family: var(--font-display);
    font-size: var(--text-lg);
    font-weight: 700;
    margin: 0;
    color: var(--text);
  }


  .downloads-stats {
    font-size: var(--text-sm);
    color: var(--text-dim);
    font-variant-numeric: tabular-nums;
  }

  /* Round 6 — header layout (Pranto's final design, superseding the
     round-5 two-zone row). The active view is a GRID with two columns:
     the main column (pills box, selection row, bulk bar, card list)
     and a 248px right rail. The grid reserves the rail's column
     permanently — the list physically cannot flow into it — and the
     rail is sticky, so the controls box never moves while the list
     scrolls, whatever arrives. Inside the box the controls form a
     VERTICAL stack: each field full-width, label over its select,
     even gaps, one matching control height. The page widened from
     880px to 1180px so the rail's column comes out of the window
     width that was already there; the card list keeps its old
     measure. Only below 1100px does the layout collapse to one
     column, with the rail's box docked above the list, still its own
     reserved space. */
  .downloads-page .downloads-header {
    flex-wrap: wrap;
    justify-content: space-between;
    row-gap: var(--space-2);
  }

  .downloads-page .header-zone {
    display: flex;
    align-items: center;
    gap: var(--space-2) var(--space-3);
    flex: 0 1 auto;
    min-width: max-content;
    max-width: 100%;
    padding: var(--space-2) var(--space-3);
    background: var(--surface);
    border: var(--hairline) solid var(--content-border);
    border-radius: var(--radius-md);
  }

  .downloads-page .filter-pills {
    flex-wrap: nowrap;
    min-width: 0;
    flex: 0 1 auto;
  }

  .downloads-layout {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 248px;
    gap: var(--space-4);
    align-items: start;
  }

  .downloads-main {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    min-width: 0;
  }

  .controls-rail {
    position: sticky;
    top: 0;
    min-width: 0;
  }

  .controls-stack {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    padding: var(--space-3);
    background: var(--surface);
    border: var(--hairline) solid var(--content-border);
    border-radius: var(--radius-md);
  }

  .controls-stack .speed-limit-field {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: var(--space-1);
  }

  .controls-stack .speed-limit-selector {
    width: 100%;
    height: var(--control-h);
  }

  .controls-stack .downloads-stats {
    white-space: normal;
  }

  /* Cancel all (round 5, moved into the rail in round 6): full-width
     at the bottom of the stack, danger-tinted like .bulk-btn.danger. */
  .cancel-all-btn {
    height: var(--control-h);
    width: 100%;
    padding: 0 var(--space-3);
    border: none;
    border-radius: var(--radius-sm);
    background: var(--fill-2);
    color: var(--error);
    font-size: var(--text-sm);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
  }

  @media (hover: hover) {
    .cancel-all-btn:hover {
      background: var(--fill-3);
    }
  }

  /* Round 6 (item 3): the Cancel-all confirm dialog. */
  .cancel-all-backdrop {
    position: fixed;
    inset: 0;
    z-index: 60;
    display: flex;
    align-items: center;
    justify-content: center;
    background: rgba(0, 0, 0, 0.35);
  }

  .cancel-all-dialog {
    width: min(420px, calc(100vw - 48px));
    padding: var(--space-4);
    border-radius: var(--radius-md);
    background: var(--surface);
    border: var(--hairline) solid var(--content-border);
    box-shadow: var(--shadow-lg, 0 12px 32px rgba(0, 0, 0, 0.25));
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
  }

  .cancel-all-message {
    margin: 0;
    font-size: var(--text-md);
    color: var(--text);
  }

  .cancel-all-actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--space-2);
  }

  .downloads-page .history-hero-head {
    flex-wrap: wrap;
    row-gap: var(--space-2);
  }

  @media (max-width: 1100px) {
    .downloads-layout {
      grid-template-columns: minmax(0, 1fr);
    }

    .controls-rail {
      position: static;
      order: -1;
    }

    .downloads-page .downloads-header {
      flex-direction: column;
      align-items: stretch;
    }

    .downloads-page .header-zone {
      width: 100%;
      min-width: 0;
    }
  }

  /* ITEM 7 (round 4): selection row + bulk action bar. */
  .selection-row {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    flex-wrap: wrap;
  }

  .selection-all {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
    font-size: var(--text-sm);
    color: var(--text-dim);
    cursor: pointer;
  }

  .selection-count {
    font-size: var(--text-sm);
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .bulk-bar {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
    padding: var(--space-2);
    border-radius: var(--radius-md);
    background: var(--fill-1);
  }

  .bulk-btn {
    height: 26px;
    padding: 0 var(--space-3);
    border: none;
    border-radius: var(--radius-full);
    background: var(--fill-2);
    color: var(--text);
    font-size: var(--text-sm);
    font-weight: 500;
    cursor: pointer;
  }

  .bulk-btn.danger {
    color: var(--error);
  }

  .item-select {
    flex: 0 0 auto;
    align-self: flex-start;
    margin-top: 4px;
    width: 16px;
    height: 16px;
    cursor: pointer;
  }

  /* ITEM 19 (round 4): origin line under the card title — its own block
     line, truncated, so it can never crowd the title or the actions. */
  .item-origin {
    font-size: var(--text-sm);
    color: var(--text-dim);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    min-width: 0;
  }

  .item-skip-reason {
    font-size: var(--text-sm);
    color: var(--text-dim);
  }

  .item-status-skip {
    color: var(--text-dim);
  }

  /* Non-fatal note (e.g. subtitles rate-limited) — visibly a note, not
     an error: no red, own line, wraps freely. */
  .item-warning {
    margin: 0;
    font-size: var(--text-sm);
    color: var(--warning);
    overflow-wrap: anywhere;
  }

  .speed-limit-field {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
  }

  .speed-limit-label {
    font-size: var(--text-sm);
    color: var(--text-dim);
  }

  .speed-limit-selector {
    height: var(--control-h);
    font-size: var(--text-sm);
    padding-left: var(--space-2);
    border-radius: var(--radius-sm);
  }

  .section-label {
    display: flex;
    align-items: baseline;
    gap: var(--space-2);
    margin: var(--space-3) 0 0;
    padding: 0 var(--space-1);
    font-size: var(--text-sm);
    font-weight: 600;
    letter-spacing: 0;
    text-transform: none;
    color: var(--text-dim);
  }

  .section-label:first-child {
    margin-top: 0;
  }

  .queue-reorder-hint {
    font-size: var(--text-xs);
    font-weight: 400;
    color: var(--text-faint);
  }

  .filter-pills {
    align-self: flex-start;
  }

  .filter-pill {
    gap: 6px;
  }

  .filter-count {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 16px;
    height: 16px;
    padding: 0 4px;
    font-size: var(--text-caption);
    font-weight: 600;
    line-height: 1;
    border-radius: var(--radius-full);
    background: var(--fill-2);
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .filter-pill.active .filter-count {
    background: var(--accent-soft);
    color: var(--accent-hi);
  }

  /* ---------- List (grouped rows) ---------- */

  .download-list {
    display: flex;
    flex-direction: column;
    gap: 0;
  }

  /* One row of title + actions, then one wrapped meta line (platform · size · speed),
     then the progress bar. Everything that is not the header flows inline. */
  .download-item {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    column-gap: 6px;
    row-gap: var(--space-2);
    padding: var(--space-3) var(--space-3);
    background: var(--surface);
    box-shadow: inset 0 0 0 var(--hairline) var(--content-border);
    border-radius: var(--radius-lg);
    transition: background var(--duration-fast) var(--ease-out);
    contain: content;
  }

  .download-item + .download-item,
  .queue-drop-zone + .queue-drop-zone .download-item,
  .queue-drop-zone + .download-item,
  .download-item + .queue-drop-zone .download-item {
    margin-top: var(--space-2);
  }

  @media (hover: hover) {
    .download-item:hover {
      background: var(--surface-hi);
    }
  }

  .download-item.selected {
    background: var(--surface-hi);
    box-shadow: inset 0 0 0 2px var(--accent, var(--content-border));
  }

  .download-item[data-status="queued"] .item-name {
    color: var(--text-muted);
  }

  .item-header {
    flex-basis: 100%;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    min-height: 24px;
  }

  .item-detail + .item-detail::before,
  .item-detail + .item-stats::before,
  .item-stats + .item-detail::before {
    content: "·";
    color: var(--text-faint);
    margin-right: 6px;
  }

  .download-item > :global(.root-cause),
  .download-item > :global(.download-log) {
    flex-basis: 100%;
  }

  .download-item > :global(.download-log) {
    margin-top: 0;
  }

  .download-item[data-status="complete"] .progress-track {
    display: none;
  }

  .item-header-actions {
    display: flex;
    align-items: center;
    gap: 2px;
    flex-shrink: 0;
  }

  .item-header-left {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    min-width: 0;
    flex: 1 1 auto;
    overflow: hidden;
  }

  .queue-thumb {
    width: 44px;
    height: 28px;
    object-fit: cover;
    border-radius: 5px;
    flex-shrink: 0;
    background: var(--fill-2);
    box-shadow: inset 0 0 0 var(--hairline) var(--content-border);
  }

  .item-name {
    font-size: var(--text-base);
    font-weight: 500;
    color: var(--text);
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .action-icon-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
    padding: 0;
    transition: background var(--duration-fast) var(--ease-out), color var(--duration-fast) var(--ease-out);
  }

  @media (hover: hover) {
    .action-icon-btn:hover {
      background: var(--fill-2);
      color: var(--text);
    }
  }

  .action-icon-btn:active {
    background: var(--fill-3);
  }

  .action-icon-btn:focus-visible {
    outline: var(--focus-ring);
    outline-offset: 1px;
  }

  .action-icon-btn svg {
    pointer-events: none;
    width: 15px;
    height: 15px;
  }

  .action-icon-btn.confirm-remove {
    background: var(--danger);
    color: var(--on-status);
    animation: confirm-pulse var(--duration-slow) var(--ease-out);
  }

  /* ITEM H: delete-file is destructive in a way remove-from-list is not —
     it wears the danger colour at rest, not only on hover. */
  .action-icon-btn.delete-file-btn {
    color: var(--danger);
  }

  @media (hover: hover) {
    .action-icon-btn.delete-file-btn:hover {
      background: color-mix(in srgb, var(--danger) 12%, transparent);
      color: var(--danger);
    }
  }

  @keyframes confirm-pulse {
    from { transform: scale(0.9); }
    to { transform: scale(1); }
  }

  .item-status {
    display: inline-flex;
    align-items: center;
    height: 20px;
    padding: 0 var(--space-2);
    margin-left: var(--space-1);
    font-size: var(--text-xs);
    font-weight: 600;
    border-radius: var(--radius-full);
    background: var(--fill-1);
    color: var(--text-muted);
    white-space: nowrap;
  }

  .item-status[data-status="downloading"] {
    background: var(--accent-soft);
    color: var(--accent-hi);
  }

  .item-status[data-status="complete"] {
    background: color-mix(in srgb, var(--success) 14%, transparent);
    color: var(--success);
  }

  .item-status[data-status="error"] {
    background: color-mix(in srgb, var(--danger) 14%, transparent);
    color: var(--danger);
  }

  .item-status[data-status="queued"] {
    background: var(--fill-1);
    color: var(--text-dim);
  }

  .item-status[data-status="paused"] {
    background: color-mix(in srgb, var(--warning) 14%, transparent);
    color: var(--warning);
  }

  .item-detail {
    font-size: var(--text-sm);
    color: var(--text-dim);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .item-stats {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    font-size: var(--text-sm);
    color: var(--text-dim);
    font-variant-numeric: tabular-nums;
  }

  .stats-sep {
    opacity: 0.5;
  }

  .phase-merging-badge {
    color: var(--accent-hi);
    font-weight: 500;
  }

  .eta-pill {
    display: inline-flex;
    align-items: center;
    height: 18px;
    padding: 0 6px;
    border-radius: var(--radius-full);
    background: var(--fill-1);
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-weight: 500;
  }

  .progress-track {
    flex: 1 1 200px;
    min-width: 120px;
    height: 4px;
    border-radius: var(--radius-full);
    background: var(--fill-2);
    overflow: hidden;
    margin-top: 2px;
  }

  .download-item[data-status="complete"] .item-percent {
    display: none;
  }

  .progress-fill {
    height: 100%;
    border-radius: var(--radius-full);
    background: var(--accent);
    transition: width var(--duration-base) var(--ease-out);
  }

  .progress-fill[data-status="downloading"] {
    background: var(--accent);
  }

  .progress-fill[data-status="seeding"] {
    background: var(--info);
  }

  .progress-fill[data-status="complete"] {
    background: var(--success);
  }

  .progress-fill[data-status="error"] {
    background: var(--danger);
  }

  .progress-fill[data-status="paused"] {
    background: var(--text-dim);
  }

  .item-percent {
    font-size: var(--text-sm);
    color: var(--text-dim);
    font-variant-numeric: tabular-nums;
    min-width: 32px;
    text-align: right;
  }

  .quality-chip {
    display: inline-flex;
    align-items: center;
    height: 18px;
    padding: 0 6px;
    border-radius: 4px;
    background: var(--fill-1);
    color: var(--text-dim);
    font-size: var(--text-caption);
    font-weight: 600;
    flex-shrink: 0;
    letter-spacing: 0.02em;
  }

  .show-more-btn {
    align-self: center;
    margin-top: var(--space-2);
  }

  /* ---------- History ---------- */

  .history-view {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
  }

  .history-empty {
    color: var(--text-dim);
    font-size: var(--text-base);
    text-align: center;
    padding: var(--space-6) 0;
  }

  .history-empty-state {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--space-2);
    padding: var(--space-8) var(--space-4);
    color: var(--text-faint);
    text-align: center;
  }

  .history-empty-text {
    margin: 0;
    max-width: 380px;
    font-size: var(--text-base);
    line-height: var(--leading-base);
    color: var(--text-dim);
  }

  .history-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    background: var(--surface);
    border-radius: var(--radius-lg);
    box-shadow: inset 0 0 0 var(--hairline) var(--content-border);
    overflow: hidden;
  }

  .history-item {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: var(--space-2) var(--space-3);
    min-height: var(--row-base);
    position: relative;
    transition: background var(--duration-fast) var(--ease-out);
  }

  .history-item + .history-item::before {
    content: "";
    position: absolute;
    top: 0;
    left: var(--space-3);
    right: 0;
    height: var(--hairline);
    background: var(--separator);
  }

  @media (hover: hover) {
    .history-item:hover {
      background: var(--fill-1);
    }
  }

  .history-item[data-success="false"] .history-title {
    color: var(--text-muted);
  }

  .history-item-head {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    min-width: 0;
  }

  .history-title {
    flex: 1;
    min-width: 0;
    font-size: var(--text-base);
    font-weight: 500;
    color: var(--text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .history-time {
    flex-shrink: 0;
    font-size: var(--text-sm);
    color: var(--text-dim);
    font-variant-numeric: tabular-nums;
  }

  .history-item-meta {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    min-height: 0;
  }

  .history-item-meta:empty {
    display: none;
  }

  .history-meta-chip {
    font-size: var(--text-sm);
    color: var(--text-dim);
    font-variant-numeric: tabular-nums;
  }

  .history-meta-error {
    color: var(--danger);
  }

  .history-item-actions {
    display: flex;
    align-items: center;
    gap: 2px;
    margin-left: auto;
  }

  /* ---------- Drag reorder ---------- */

  .queue-drop-zone {
    position: relative;
    border-radius: var(--radius-lg);
  }

  .queue-drop-zone:active {
    cursor: grabbing;
  }

  .queue-drop-zone.dragging {
    opacity: 0.4;
  }

  .queue-drop-zone.drop-before::before,
  .queue-drop-zone.drop-after::after {
    content: "";
    position: absolute;
    left: var(--space-2);
    right: var(--space-2);
    height: 2px;
    border-radius: 1px;
    background: var(--accent);
    pointer-events: none;
  }

  .queue-drop-zone.drop-before::before {
    top: -5px;
  }

  .queue-drop-zone.drop-after::after {
    bottom: -5px;
  }

  @media (prefers-reduced-motion: reduce) {
    .download-item,
    .action-icon-btn.confirm-remove {
      transition: none;
      animation: none;
    }
  }

  /* ---------- Card do item (poster + corpo) ---------- */
  .download-item {
    display: block;
    padding: var(--space-3);
  }

  .item-row {
    display: flex;
    align-items: flex-start;
    gap: var(--space-3);
    min-width: 0;
    /* Round 8: the row always owns the card's full width so a long
       title truncates instead of sliding under the actions/status
       during live updates. */
    flex: 1 1 100%;
    width: 100%;
  }

  .item-body {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .item-body .item-header {
    flex-basis: auto;
    min-height: 26px;
  }

  .item-meta {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    min-width: 0;
    font-size: var(--text-sm);
    color: var(--text-dim);
  }

  .meta-text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .meta-author {
    max-width: 220px;
    color: var(--text-muted);
  }

  .meta-sep {
    color: var(--text-faint);
  }

  .format-chip {
    display: inline-flex;
    align-items: center;
    height: 18px;
    padding: 0 6px;
    border-radius: 4px;
    background: var(--accent-soft);
    color: var(--accent-hi);
    font-size: var(--text-caption);
    font-weight: 600;
    letter-spacing: 0.02em;
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }

  .stat-speed {
    color: var(--text);
    font-weight: 500;
  }

  .progress-row {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .progress-row .progress-track {
    flex: 1;
    margin-top: 0;
  }

  .progress-fill.indeterminate {
    width: 30% !important;
    animation: progress-indeterminate 1.4s ease-in-out infinite;
  }

  @keyframes progress-indeterminate {
    0% { transform: translateX(-100%); }
    100% { transform: translateX(340%); }
  }

  @media (prefers-reduced-motion: reduce) {
    .progress-fill.indeterminate { animation: none; width: 8% !important; }
  }

  .download-item[data-status="error"] .item-name {
    color: var(--text);
  }

  @media (max-width: 640px) {
    .item-row { gap: var(--space-2); }
    .item-row :global(.poster) { width: 84px; }
    .item-body :global(.phase-rail) { display: none; }
    .meta-author { max-width: 120px; }
  }

  /* Round 8: card detail lines live in normal flow under the title —
     long titles, file names and counts truncate or wrap inside
     their own line and can never paint over the title or meta
     (finding 67.8, title overlap during live updates). */
  .item-body {
    overflow: hidden;
  }

  .item-meta,
  .item-stats {
    min-width: 0;
  }

  .item-stats > span {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .stats-truncate {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 320px;
  }

  .nami-live {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .nami-stage {
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .nami-current,
  .nami-failed-ids {
    font-size: var(--text-sm);
    color: var(--text-dim);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
  }

  .nami-final {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    font-size: var(--text-sm);
    color: var(--text-dim);
    font-variant-numeric: tabular-nums;
    min-width: 0;
  }

  .nami-failed-ids {
    flex-basis: 100%;
  }

  /* Round 9: plain note, normal text colour — not error styling. */
  .nami-total-unverified {
    flex-basis: 100%;
    font-size: var(--text-sm);
    color: var(--text-dim);
  }

  /* Null percent on a stopped card: indeterminate shape, no motion —
     nothing is running, so nothing pretends to move. */
  .progress-fill.indeterminate-static {
    width: 30% !important;
    opacity: 0.45;
  }

  .undo-bar {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    padding: var(--space-3);
    border-radius: var(--radius-md);
    background: var(--fill-1);
    box-shadow: inset 0 0 0 2px var(--accent, var(--content-border));
  }
  .undo-bar-text {
    font-size: var(--text-sm);
    color: var(--text-dim);
  }
  .undo-bar-close {
    margin-left: auto;
    border: none;
    background: transparent;
    color: var(--text-muted);
    font-size: var(--text-md);
    line-height: 1;
    cursor: pointer;
    padding: 0 var(--space-1);
  }
</style>
