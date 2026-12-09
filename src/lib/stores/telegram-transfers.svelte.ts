import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { get } from "svelte/store";
import { t } from "$lib/i18n";
import { showToast } from "./toast-store.svelte";
import {
  getDownloads,
  markGenericComplete,
  markGenericPaused,
  registerGenericDownload,
  upsertGenericProgress,
} from "./download-store.svelte";

/**
 * App-level tracking for Telegram transfers (ITEM 10).
 *
 * Previously the Telegram page tracked downloads in page-local state and
 * wiped it on every chat navigation (`downloadingIds = new Set()` in both
 * selectChat() and backToChats()), so the Transfers panel went empty while
 * plugin-side downloads kept running. This store lives at module level,
 * subscribes to the plugin's generic download event channel exactly once
 * (guarded), and is the single source the Transfers panel reads from.
 * It also mirrors every transfer into the main Downloads store
 * (platform "telegram") via that store's public API.
 */

/**
 * Transfer lifecycle (ROUND 3): every file of a batch exists in the store
 * from registration time as "queued", moves to "active" when its download
 * actually starts, can be "paused" (and resumed back to its pre-pause
 * state), and ends in history as "done" / "error". Before round 3 only
 * started files existed, so the panel's Queued count was always 0.
 */
export type TelegramTransferStatus = "queued" | "active" | "paused" | "done" | "error";

export type TelegramTransfer = {
  /** Internal map key: `${id}` for single downloads, `${batchId}:${messageId}` for batch files. */
  key: string;
  /** Plugin download id (batch id for batch files). */
  id: number;
  messageId?: number;
  batchId?: number;
  chatId?: number;
  chatTitle?: string;
  fileName: string;
  sizeBytes?: number;
  percent: number;
  /** Bytes per second, estimated from percent deltas when the size is known. */
  speed: number;
  status: TelegramTransferStatus;
  startedAt: number;
  completedAt?: number;
  error?: string;
  path?: string;
};

export type TelegramGenericProgress = {
  id: number;
  title: string;
  platform: string;
  percent: number;
};

export type TelegramGenericComplete = {
  id: number;
  title: string;
  platform: string;
  success: boolean;
  error: string | null;
  file_path: string | null;
  file_size_bytes: number | null;
  file_count: number | null;
};

export type TelegramBatchFileStatus = {
  batch_id: number;
  message_id: number;
  status: "waiting" | "downloading" | "paused" | "done" | "error" | "skipped";
  percent: number;
  error: string | null;
};

const HISTORY_KEY = "tg-transfer-history";
const HISTORY_LIMIT = 50;

let active = $state(new Map<string, TelegramTransfer>());
let history = $state<TelegramTransfer[]>(loadHistory());

/** Status a paused transfer returns to on resume ("queued" | "active"). */
const pausedFrom = new Map<string, "queued" | "active">();

/**
 * Session-broken surface (ROUND 3, item 5): when any transfer fails with
 * the session error kind (AUTH_BYTES_INVALID and its close relatives), the
 * Telegram page shows a re-login prompt instead of leaving the user with
 * silent per-file failures.
 */
let sessionBroken = $state(false);
let sessionError = $state<string | null>(null);

const SESSION_ERROR_MARKERS = [
  // The plugin's machine-readable kind (auth::SESSION_NEEDS_RELOGIN_KIND):
  // session failures are wrapped as "session_needs_relogin: <reason>" so
  // the kind survives the string-only error/event channels.
  "SESSION_NEEDS_RELOGIN",
  "AUTH_BYTES_INVALID",
  "AUTH_KEY_INVALID",
  "AUTH_KEY_UNREGISTERED",
  "SESSION_REVOKED",
  "SESSION_EXPIRED",
] as const;

export function isTelegramSessionError(error: string | null | undefined): boolean {
  if (!error) return false;
  const upper = error.toUpperCase();
  return SESSION_ERROR_MARKERS.some((m) => upper.includes(m));
}

export function getTelegramSessionBroken(): boolean {
  return sessionBroken;
}

export function getTelegramSessionError(): string | null {
  return sessionError;
}

export function clearTelegramSessionBroken(): void {
  sessionBroken = false;
  sessionError = null;
}

function noteSessionError(error: string | null | undefined): void {
  if (!isTelegramSessionError(error)) return;
  sessionBroken = true;
  sessionError = error ?? null;
}

const lastSample = new Map<string, { t: number; bytes: number }>();
const knownBatchIds = new Set<number>();
type BatchItemMeta = { fileName: string; sizeBytes?: number; chatId?: number; chatTitle?: string };
const pendingBatchItems = new Map<number, Map<number, BatchItemMeta>>();

let subscribed = false;
let unlisteners: UnlistenFn[] = [];

function keyFor(id: number, messageId?: number): string {
  return messageId === undefined ? `${id}` : `${id}:${messageId}`;
}

function loadHistory(): TelegramTransfer[] {
  if (typeof localStorage === "undefined") return [];
  try {
    const raw = localStorage.getItem(HISTORY_KEY);
    if (!raw) return [];
    const arr = JSON.parse(raw);
    if (!Array.isArray(arr)) return [];
    return arr.slice(0, HISTORY_LIMIT).map((r: Record<string, unknown>) => ({
      key: typeof r.key === "string" ? r.key : keyFor(Number(r.id ?? 0)),
      id: Number(r.id ?? 0),
      messageId: typeof r.messageId === "number" ? r.messageId : undefined,
      batchId: typeof r.batchId === "number" ? r.batchId : undefined,
      chatId: typeof r.chatId === "number" ? r.chatId : undefined,
      chatTitle: typeof r.chatTitle === "string" ? r.chatTitle : undefined,
      fileName: typeof r.fileName === "string" ? r.fileName : `file ${r.id ?? ""}`,
      sizeBytes: typeof r.sizeBytes === "number" ? r.sizeBytes : undefined,
      percent: typeof r.percent === "number" ? r.percent : 100,
      speed: 0,
      status: r.status === "error" ? ("error" as const) : ("done" as const),
      startedAt: typeof r.startedAt === "number" ? r.startedAt : (typeof r.completedAt === "number" ? r.completedAt : Date.now()),
      completedAt: typeof r.completedAt === "number" ? r.completedAt : undefined,
      error: typeof r.error === "string" ? r.error : undefined,
      path: typeof r.path === "string" ? r.path : undefined,
    }));
  } catch {
    return [];
  }
}

function saveHistory() {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(HISTORY_KEY, JSON.stringify(history.slice(0, HISTORY_LIMIT)));
  } catch {
    /* noop */
  }
}

function pushHistory(rec: TelegramTransfer) {
  history = [rec, ...history].slice(0, HISTORY_LIMIT);
  saveHistory();
}

function touch() {
  active = new Map(active);
}

function estimateSpeed(key: string, sizeBytes: number | undefined, percent: number, prevSpeed: number): number {
  if (!sizeBytes || sizeBytes <= 0) return 0;
  const now = Date.now();
  const bytes = (percent / 100) * sizeBytes;
  const prev = lastSample.get(key);
  lastSample.set(key, { t: now, bytes });
  if (!prev) return 0;
  const dt = (now - prev.t) / 1000;
  if (dt < 0.05 || bytes <= prev.bytes) return prevSpeed;
  const instant = (bytes - prev.bytes) / dt;
  return prevSpeed > 0 ? prevSpeed * 0.7 + instant * 0.3 : instant;
}

/** Mirror a transfer into the main Downloads store (platform "telegram"). */
function mirrorProgress(tr: TelegramTransfer) {
  if (!getDownloads().has(tr.id)) {
    registerGenericDownload(tr.id, tr.fileName, "telegram", null, tr.chatTitle ?? null, "telegram_media", false);
  }
  upsertGenericProgress(
    tr.id,
    tr.fileName,
    "telegram",
    tr.percent,
    tr.speed,
    tr.sizeBytes ? Math.round((tr.percent / 100) * tr.sizeBytes) : 0,
    tr.sizeBytes ?? null,
    "downloading",
  );
}

function mirrorComplete(tr: TelegramTransfer, success: boolean) {
  if (!getDownloads().has(tr.id)) {
    registerGenericDownload(tr.id, tr.fileName, "telegram", null, tr.chatTitle ?? null, "telegram_media", false);
  }
  markGenericComplete(tr.id, success, tr.error, tr.path, undefined, tr.sizeBytes ?? null);
}

const STATUS_RANK: Record<TelegramTransferStatus, number> = {
  active: 0,
  paused: 1,
  queued: 2,
  done: 3,
  error: 3,
};

export function getTelegramTransfers(): TelegramTransfer[] {
  return [...active.values()].sort(
    (a, b) => STATUS_RANK[a.status] - STATUS_RANK[b.status] || b.startedAt - a.startedAt,
  );
}

export function getTelegramTransferHistory(): TelegramTransfer[] {
  return history;
}

/** Transfers that still need attention: downloading, paused or waiting. */
export function getTelegramPendingTransfers(): TelegramTransfer[] {
  return getTelegramTransfers();
}

/**
 * ONE consistent model for every surface (ROUND 3, item 3): a uniform
 * per-file list — pending transfers (queued/active/paused) first, then
 * history (done/error) — for every batch regardless of which media tab
 * started it. The Telegram page, the Transfers panel and the header badge
 * all read counts from this list / getTelegramTransferCounts() only.
 */
export function getTelegramTransferItems(): TelegramTransfer[] {
  return [...getTelegramTransfers(), ...history];
}

export type TelegramTransferCounts = {
  active: number;
  queued: number;
  paused: number;
  /** active + queued + paused — everything not finished yet. */
  pending: number;
  completed: number;
  failed: number;
  total: number;
};

export function getTelegramTransferCounts(): TelegramTransferCounts {
  let activeCount = 0;
  let queued = 0;
  let paused = 0;
  for (const tr of active.values()) {
    if (tr.status === "active") activeCount++;
    else if (tr.status === "queued") queued++;
    else if (tr.status === "paused") paused++;
  }
  let completed = 0;
  let failed = 0;
  for (const h of history) {
    if (h.status === "done") completed++;
    else if (h.status === "error") failed++;
  }
  const pending = activeCount + queued + paused;
  return {
    active: activeCount,
    queued,
    paused,
    pending,
    completed,
    failed,
    total: pending + completed + failed,
  };
}

/** Number of transfers actually downloading right now. */
export function getTelegramActiveCount(): number {
  let n = 0;
  for (const tr of active.values()) if (tr.status === "active") n++;
  return n;
}

export type TelegramTransferGroup = {
  key: string;
  batchId?: number;
  chatTitle?: string;
  items: TelegramTransfer[];
};

/**
 * Group a per-file list for display: files sharing a batchId collapse into
 * one batch card (with every file as a row inside it); everything else is
 * a standalone card. Order follows first appearance in the input.
 */
export function groupTelegramTransfers(items: TelegramTransfer[]): TelegramTransferGroup[] {
  const groups: TelegramTransferGroup[] = [];
  const byBatch = new Map<number, TelegramTransferGroup>();
  for (const tr of items) {
    if (tr.batchId !== undefined) {
      let g = byBatch.get(tr.batchId);
      if (!g) {
        g = { key: `batch:${tr.batchId}`, batchId: tr.batchId, chatTitle: tr.chatTitle, items: [] };
        byBatch.set(tr.batchId, g);
        groups.push(g);
      }
      g.items.push(tr);
    } else {
      groups.push({ key: `single:${tr.key}`, items: [tr] });
    }
  }
  return groups;
}

/**
 * Local pause/resume state (ROUND 3, item 2). The caller pairs this with
 * the engine command (telegramPauseTransfer / telegramResumeTransfer in
 * telegram-bridge) and reverts by calling with the opposite flag when the
 * command fails. The paused state lives here — not in any page — so the
 * main Downloads page can offer Resume for a stopped Telegram transfer
 * from the same store data.
 */
export function setTelegramTransferPaused(key: string, paused: boolean): void {
  const tr = active.get(key);
  if (!tr) return;
  if (paused) {
    if (tr.status !== "active" && tr.status !== "queued") return;
    pausedFrom.set(key, tr.status);
    active.set(key, { ...tr, status: "paused", speed: 0 });
    if (tr.batchId === undefined) markGenericPaused(tr.id);
  } else {
    if (tr.status !== "paused") return;
    const back = pausedFrom.get(key) ?? (tr.percent > 0 ? "active" : "queued");
    pausedFrom.delete(key);
    active.set(key, { ...tr, status: back });
    if (back === "active") mirrorProgress(active.get(key)!);
  }
  touch();
}

export function pauseAllTelegramTransfers(): void {
  for (const key of [...active.keys()]) setTelegramTransferPaused(key, true);
}

export function resumeAllTelegramTransfers(): void {
  for (const key of [...active.keys()]) setTelegramTransferPaused(key, false);
}

/** Downloading/paused transfer for a chat message, if one is tracked. */
export function getTelegramTransferForMessage(chatId: number | undefined, messageId: number): TelegramTransfer | undefined {
  for (const tr of active.values()) {
    if (tr.status !== "active" && tr.status !== "paused") continue;
    if (tr.messageId !== messageId) continue;
    if (chatId !== undefined && tr.chatId !== undefined && tr.chatId !== chatId) continue;
    return tr;
  }
  return undefined;
}

export function isTelegramMessageDownloading(chatId: number | undefined, messageId: number): boolean {
  return getTelegramTransferForMessage(chatId, messageId) !== undefined;
}

export function startTelegramTransfer(input: {
  id: number;
  fileName: string;
  sizeBytes?: number;
  chatId?: number;
  chatTitle?: string;
  messageId?: number;
  batchId?: number;
}): TelegramTransfer {
  const key = keyFor(input.id, input.batchId !== undefined ? input.messageId : undefined);
  const existing = active.get(key);
  const tr: TelegramTransfer = {
    key,
    id: input.id,
    messageId: input.messageId ?? existing?.messageId,
    batchId: input.batchId ?? existing?.batchId,
    chatId: input.chatId ?? existing?.chatId,
    chatTitle: input.chatTitle ?? existing?.chatTitle,
    fileName: input.fileName || existing?.fileName || "",
    sizeBytes: input.sizeBytes ?? existing?.sizeBytes,
    percent: existing?.percent ?? 0,
    speed: existing?.speed ?? 0,
    // A paused transfer stays paused until an explicit resume — a stray
    // start/progress event must not silently unpause it.
    status: existing?.status === "paused" ? "paused" : "active",
    startedAt: existing?.startedAt ?? Date.now(),
  };
  active.set(key, tr);
  touch();
  if (tr.status === "paused") {
    if (tr.batchId === undefined) markGenericPaused(tr.id);
  } else {
    mirrorProgress(tr);
  }
  return tr;
}

export function updateTelegramProgress(id: number, percent: number, messageId?: number, batchId?: number): void {
  const key = keyFor(batchId !== undefined ? batchId : id, batchId !== undefined ? messageId : undefined);
  const tr = active.get(key);
  if (!tr) return;
  const clamped = Math.max(0, Math.min(100, percent));
  if (tr.status === "paused") {
    // Paused: record where it stopped, but never resurrect it to active.
    active.set(key, { ...tr, percent: clamped, speed: 0 });
    touch();
    return;
  }
  const speed = estimateSpeed(key, tr.sizeBytes, clamped, tr.speed);
  // Progress means the engine is actually moving bytes: a queued entry
  // that reports progress has started.
  active.set(key, { ...tr, percent: clamped, speed, status: tr.status === "queued" ? "active" : tr.status });
  touch();
  mirrorProgress(active.get(key)!);
}

export function completeTelegramTransfer(
  id: number,
  opts: { success: boolean; error?: string; path?: string; sizeBytes?: number; fileName?: string },
  messageId?: number,
  batchId?: number,
): void {
  const key = keyFor(batchId !== undefined ? batchId : id, batchId !== undefined ? messageId : undefined);
  const tr = active.get(key);
  lastSample.delete(key);
  pausedFrom.delete(key);
  if (!opts.success) noteSessionError(opts.error);
  const done: TelegramTransfer = {
    key,
    id,
    messageId: messageId ?? tr?.messageId,
    batchId: batchId ?? tr?.batchId,
    chatId: tr?.chatId,
    chatTitle: tr?.chatTitle,
    fileName: opts.fileName ?? tr?.fileName ?? "",
    sizeBytes: opts.sizeBytes ?? tr?.sizeBytes,
    percent: opts.success ? 100 : (tr?.percent ?? 0),
    speed: 0,
    status: opts.success ? "done" : "error",
    startedAt: tr?.startedAt ?? Date.now(),
    completedAt: Date.now(),
    error: opts.error,
    path: opts.path,
  };
  if (tr) {
    active.delete(key);
    touch();
  }
  pushHistory(done);
  // Batch files are represented in the main Downloads list by their batch
  // aggregate entry; only single downloads (and batch aggregates) mirror a
  // completion there.
  if (batchId === undefined) {
    mirrorComplete(done, opts.success);
  }
}

/**
 * Register the files of a "Download all" / bulk batch before its per-file
 * status events arrive, so every file is tracked individually in the panel.
 */
export function registerTelegramBatch(
  batchId: number,
  chat: { chatId?: number; chatTitle?: string },
  items: { message_id: number; file_name: string; file_size: number }[],
): void {
  knownBatchIds.add(batchId);
  // A generic progress event for the batch may have created an aggregate
  // panel entry before registration; per-file entries replace it.
  if (active.has(keyFor(batchId))) {
    active.delete(keyFor(batchId));
    touch();
  }
  const meta = new Map<number, BatchItemMeta>();
  for (const it of items) {
    meta.set(it.message_id, {
      fileName: it.file_name,
      sizeBytes: it.file_size > 0 ? it.file_size : undefined,
      chatId: chat.chatId,
      chatTitle: chat.chatTitle,
    });
  }
  pendingBatchItems.set(batchId, meta);
  // ROUND 3 (item 2): every file of the batch is visible in the panel from
  // the start as a queued entry — previously only files that had already
  // started existed, so "Queued" always showed 0.
  let created = false;
  for (const it of items) {
    const key = keyFor(batchId, it.message_id);
    if (active.has(key)) continue;
    const m = meta.get(it.message_id)!;
    active.set(key, {
      key,
      id: batchId,
      messageId: it.message_id,
      batchId,
      chatId: m.chatId,
      chatTitle: m.chatTitle,
      fileName: m.fileName,
      sizeBytes: m.sizeBytes,
      percent: 0,
      speed: 0,
      status: "queued",
      startedAt: Date.now(),
    });
    created = true;
  }
  if (created) touch();
}

/** Create (or fetch) the queued entry for one batch file from its meta. */
function ensureBatchEntry(batchId: number, messageId: number, meta: BatchItemMeta): TelegramTransfer {
  const key = keyFor(batchId, messageId);
  const existing = active.get(key);
  if (existing) return existing;
  const tr: TelegramTransfer = {
    key,
    id: batchId,
    messageId,
    batchId,
    chatId: meta.chatId,
    chatTitle: meta.chatTitle,
    fileName: meta.fileName,
    sizeBytes: meta.sizeBytes,
    percent: 0,
    speed: 0,
    status: "queued",
    startedAt: Date.now(),
  };
  active.set(key, tr);
  touch();
  return tr;
}

export function handleTelegramBatchFileStatus(payload: TelegramBatchFileStatus): void {
  const meta = pendingBatchItems.get(payload.batch_id)?.get(payload.message_id);
  if (!meta) return;
  if (payload.status === "waiting") {
    // The file is pending in the engine queue: it must be visible as a
    // queued entry, not dropped (the old "Queued shows 0" bug).
    ensureBatchEntry(payload.batch_id, payload.message_id, meta);
    return;
  }
  if (payload.status === "paused") {
    ensureBatchEntry(payload.batch_id, payload.message_id, meta);
    setTelegramTransferPaused(keyFor(payload.batch_id, payload.message_id), true);
    return;
  }
  if (payload.status === "downloading") {
    const key = keyFor(payload.batch_id, payload.message_id);
    // Engine resumed a paused file: follow it back to active.
    if (active.get(key)?.status === "paused") {
      setTelegramTransferPaused(key, false);
    }
    if (!active.has(key)) {
      startTelegramTransfer({
        id: payload.batch_id,
        fileName: meta.fileName,
        sizeBytes: meta.sizeBytes,
        chatId: meta.chatId,
        chatTitle: meta.chatTitle,
        messageId: payload.message_id,
        batchId: payload.batch_id,
      });
    }
    updateTelegramProgress(payload.batch_id, payload.percent, payload.message_id, payload.batch_id);
    return;
  }
  // done | error | skipped
  completeTelegramTransfer(
    payload.batch_id,
    {
      success: payload.status !== "error",
      error: payload.error ?? undefined,
      sizeBytes: meta.sizeBytes,
      fileName: meta.fileName,
    },
    payload.message_id,
    payload.batch_id,
  );
  const batch = pendingBatchItems.get(payload.batch_id);
  if (batch) {
    batch.delete(payload.message_id);
    if (batch.size === 0) pendingBatchItems.delete(payload.batch_id);
  }
}

export function handleTelegramGenericProgress(d: TelegramGenericProgress): void {
  if (d.platform !== "telegram") return;
  if (knownBatchIds.has(d.id)) {
    // Batch aggregate: mirror to the main Downloads list only; the panel
    // shows the individual files registered via registerTelegramBatch().
    if (!getDownloads().has(d.id)) {
      registerGenericDownload(d.id, d.title, "telegram", null, null, "telegram_media", false);
    }
    upsertGenericProgress(d.id, d.title, "telegram", d.percent, 0, 0, null, "downloading");
    return;
  }
  const key = keyFor(d.id);
  if (!active.has(key)) {
    startTelegramTransfer({ id: d.id, fileName: d.title });
  }
  updateTelegramProgress(d.id, d.percent);
}

export function handleTelegramGenericComplete(d: TelegramGenericComplete): void {
  if (d.platform !== "telegram") return;
  const isBatchAggregate = knownBatchIds.has(d.id);
  if (!isBatchAggregate) {
    completeTelegramTransfer(d.id, {
      success: d.success,
      error: d.error ?? undefined,
      path: d.file_path ?? undefined,
      sizeBytes: d.file_size_bytes ?? undefined,
      fileName: d.title,
    });
  }
  if (isBatchAggregate) {
    knownBatchIds.delete(d.id);
    // Batch aggregate: per-file history entries were already recorded via
    // telegram-batch-file-status; only mirror the aggregate completion
    // into the main Downloads list.
    if (active.has(keyFor(d.id))) {
      active.delete(keyFor(d.id));
      touch();
    }
    if (!d.success) noteSessionError(d.error);
    // Sweep: any file of this batch that never reported a terminal status
    // must not stay "queued" forever now that the batch is over — record
    // it as failed with the batch's error (or a plain explanation).
    for (const tr of [...active.values()]) {
      if (tr.batchId !== d.id) continue;
      completeTelegramTransfer(
        d.id,
        {
          success: false,
          error: d.error ?? "Batch ended before this file reported a result",
          sizeBytes: tr.sizeBytes,
          fileName: tr.fileName,
        },
        tr.messageId,
        d.id,
      );
    }
    pendingBatchItems.delete(d.id);
    const rec: TelegramTransfer = {
      key: keyFor(d.id),
      id: d.id,
      fileName: d.title,
      sizeBytes: d.file_size_bytes ?? undefined,
      percent: d.success ? 100 : 0,
      speed: 0,
      status: d.success ? "done" : "error",
      startedAt: Date.now(),
      error: d.error ?? undefined,
      path: d.file_path ?? undefined,
    };
    mirrorComplete(rec, d.success);
  }
  try {
    const tr = get(t);
    if (d.success) {
      showToast("success", tr("toast.download_complete", { name: d.title }) as string);
    } else {
      showToast("error", (d.error ?? tr("common.error")) as string);
    }
  } catch {
    /* toast/i18n unavailable (tests, early boot) — tracking already done */
  }
}

export function clearTelegramTransferHistory(): void {
  history = [];
  saveHistory();
}

/**
 * Subscribe to the plugin's download event channel exactly once for the
 * whole app lifetime. Safe to call from every mount of every Telegram
 * surface: repeat calls are no-ops, so navigation never resets tracking.
 */
export async function initTelegramTransfers(): Promise<void> {
  if (subscribed) return;
  subscribed = true;
  try {
    const unProgress = await listen<TelegramGenericProgress>("generic-download-progress", (event) => {
      handleTelegramGenericProgress(event.payload);
    });
    const unComplete = await listen<TelegramGenericComplete>("generic-download-complete", (event) => {
      handleTelegramGenericComplete(event.payload);
    });
    const unBatch = await listen<TelegramBatchFileStatus>("telegram-batch-file-status", (event) => {
      handleTelegramBatchFileStatus(event.payload);
    });
    unlisteners = [unProgress, unComplete, unBatch];
  } catch {
    subscribed = false;
    unlisteners = [];
  }
}

/** Test-only reset of all module state. */
export function __resetTelegramTransfersForTest(): void {
  active = new Map();
  history = [];
  lastSample.clear();
  knownBatchIds.clear();
  pendingBatchItems.clear();
  pausedFrom.clear();
  sessionBroken = false;
  sessionError = null;
  for (const un of unlisteners) {
    try { un(); } catch { /* noop */ }
  }
  unlisteners = [];
  subscribed = false;
}
