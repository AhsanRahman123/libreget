import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { get } from "svelte/store";
import { t } from "$lib/i18n";
import { showToast } from "./toast-store.svelte";
import {
  getDownloads,
  markGenericComplete,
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

export type TelegramTransferStatus = "active" | "done" | "error";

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
  status: "waiting" | "downloading" | "done" | "error" | "skipped";
  percent: number;
  error: string | null;
};

const HISTORY_KEY = "tg-transfer-history";
const HISTORY_LIMIT = 50;

let active = $state(new Map<string, TelegramTransfer>());
let history = $state<TelegramTransfer[]>(loadHistory());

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

export function getTelegramTransfers(): TelegramTransfer[] {
  return [...active.values()].sort((a, b) => b.startedAt - a.startedAt);
}

export function getTelegramTransferHistory(): TelegramTransfer[] {
  return history;
}

export function getTelegramActiveCount(): number {
  return active.size;
}

/** Active transfer for a chat message, if one is being tracked. */
export function getTelegramTransferForMessage(chatId: number | undefined, messageId: number): TelegramTransfer | undefined {
  for (const tr of active.values()) {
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
    status: "active",
    startedAt: existing?.startedAt ?? Date.now(),
  };
  active.set(key, tr);
  touch();
  mirrorProgress(tr);
  return tr;
}

export function updateTelegramProgress(id: number, percent: number, messageId?: number, batchId?: number): void {
  const key = keyFor(batchId !== undefined ? batchId : id, batchId !== undefined ? messageId : undefined);
  const tr = active.get(key);
  if (!tr) return;
  const speed = estimateSpeed(key, tr.sizeBytes, percent, tr.speed);
  active.set(key, { ...tr, percent: Math.max(0, Math.min(100, percent)), speed });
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
}

export function handleTelegramBatchFileStatus(payload: TelegramBatchFileStatus): void {
  const meta = pendingBatchItems.get(payload.batch_id)?.get(payload.message_id);
  if (!meta) return;
  if (payload.status === "waiting") return;
  if (payload.status === "downloading") {
    const key = keyFor(payload.batch_id, payload.message_id);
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
  for (const un of unlisteners) {
    try { un(); } catch { /* noop */ }
  }
  unlisteners = [];
  subscribed = false;
}
