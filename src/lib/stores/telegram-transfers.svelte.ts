import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { get } from "svelte/store";
import { t } from "$lib/i18n";
import { showToast } from "./toast-store.svelte";
import {
  getDownloads,
  markGenericComplete,
  markGenericPaused,
  registerGenericDownload,
  removeDownload,
  setGenericStatus,
  upsertGenericProgress,
  type DownloadStatus,
} from "./download-store.svelte";

/**
 * App-level tracking for Telegram transfers.
 *
 * Round 7 citizenship: every Telegram file is its own citizen in the
 * main Downloads list. The old model mirrored a whole batch under one
 * id with status hardcoded "downloading": one Active card, Queued 0,
 * finished files never reached Completed, and the queue sync wiped
 * the card only for the next progress event to resurrect it — even
 * after Cancel all. Now each transfer key owns a unique generic id,
 * carries its true status (queued/active/paused/done/error/cancelled),
 * and terminal transfers are tombstoned so late events or a late batch
 * registration can never resurrect them. Only an explicit restore
 * (Undo / Retry) clears a tombstone.
 */

export type TelegramTransferStatus =
  | "queued"
  | "active"
  | "paused"
  | "done"
  | "error"
  | "cancelled";

export type TelegramTransfer = {
  key: string;
  id: number;
  genericId: number;
  messageId?: number;
  batchId?: number;
  chatId?: number;
  chatTitle?: string;
  fileName: string;
  sizeBytes?: number;
  percent: number;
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
  transfer_key?: string | null;
  batch_id?: number | null;
  message_id?: number | null;
  status?: string | null;
  file_name?: string | null;
  file_size_bytes?: number | null;
  chat_title?: string | null;
  aggregate?: boolean;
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
  transfer_key?: string | null;
  batch_id?: number | null;
  message_id?: number | null;
  status?: string | null;
  file_name?: string | null;
  chat_title?: string | null;
  aggregate?: boolean;
};

export type TelegramBatchFileStatus = {
  batch_id: number;
  message_id: number;
  status: "waiting" | "downloading" | "paused" | "done" | "error" | "skipped" | "cancelled";
  percent: number;
  error: string | null;
  transfer_key?: string | null;
  file_name?: string | null;
  file_size?: number | null;
  chat_id?: number | null;
  chat_title?: string | null;
  file_path?: string | null;
};

const HISTORY_KEY = "tg-transfer-history";
const HISTORY_LIMIT = 50;

let active = $state(new Map<string, TelegramTransfer>());
let history = $state<TelegramTransfer[]>(loadHistory());

const pausedFrom = new Map<string, "queued" | "active">();
const lastSample = new Map<string, { t: number; bytes: number }>();
const knownBatchIds = new Set<number>();
type BatchItemMeta = { fileName: string; sizeBytes?: number; chatId?: number; chatTitle?: string };
const pendingBatchItems = new Map<number, Map<number, BatchItemMeta>>();
const tombstones = new Set<string>();
const genericIds = new Map<string, number>();
let genericSeq = 0;

/**
 * Round 8: "collecting" state for Download-all. While the full tab set
 * is being gathered, aggregate surfaces show counts only
 * ("collecting… 100 of 135 found") and NO percent — a percent over a
 * still-growing denominator swings and lies. `total` is the exact tab
 * count when known, null while still counting.
 */
export type TelegramCollecting = { found: number; total: number | null };
let collecting = $state<TelegramCollecting | null>(null);

export function getTelegramCollecting(): TelegramCollecting | null {
  return collecting;
}

export function setTelegramCollecting(next: TelegramCollecting | null): void {
  collecting = next;
}

let sessionBroken = $state(false);
let sessionError = $state<string | null>(null);

const SESSION_ERROR_MARKERS = [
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

let subscribed = false;
let unlisteners: UnlistenFn[] = [];

function keyFor(id: number, messageId?: number): string {
  return messageId === undefined ? `${id}` : `${id}:${messageId}`;
}

function genericIdFor(key: string, pluginId: number, batchId?: number): number {
  const existing = genericIds.get(key);
  if (existing !== undefined) return existing;
  const id =
    batchId === undefined
      ? pluginId
      : -(Date.now() * 1000 + (genericSeq++ % 1000));
  genericIds.set(key, id);
  return id;
}

function loadHistory(): TelegramTransfer[] {
  if (typeof localStorage === "undefined") return [];
  try {
    const raw = localStorage.getItem(HISTORY_KEY);
    if (!raw) return [];
    const arr = JSON.parse(raw);
    if (!Array.isArray(arr)) return [];
    return arr.slice(0, HISTORY_LIMIT).map((r: Record<string, unknown>) => {
      const key = typeof r.key === "string" ? r.key : keyFor(Number(r.id ?? 0));
      const batchId = typeof r.batchId === "number" ? r.batchId : undefined;
      const status =
        r.status === "error"
          ? ("error" as const)
          : r.status === "cancelled"
            ? ("cancelled" as const)
            : ("done" as const);
      return {
        key,
        id: Number(r.id ?? 0),
        genericId:
          typeof r.genericId === "number"
            ? r.genericId
            : genericIdFor(key, Number(r.id ?? 0), batchId),
        messageId: typeof r.messageId === "number" ? r.messageId : undefined,
        batchId,
        chatId: typeof r.chatId === "number" ? r.chatId : undefined,
        chatTitle: typeof r.chatTitle === "string" ? r.chatTitle : undefined,
        fileName: typeof r.fileName === "string" ? r.fileName : `file ${r.id ?? ""}`,
        sizeBytes: typeof r.sizeBytes === "number" ? r.sizeBytes : undefined,
        percent: typeof r.percent === "number" ? r.percent : 100,
        speed: 0,
        status,
        startedAt:
          typeof r.startedAt === "number"
            ? r.startedAt
            : typeof r.completedAt === "number"
              ? r.completedAt
              : Date.now(),
        completedAt: typeof r.completedAt === "number" ? r.completedAt : undefined,
        error: typeof r.error === "string" ? r.error : undefined,
        path: typeof r.path === "string" ? r.path : undefined,
      };
    });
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
  history = [rec, ...history.filter((h) => h.key !== rec.key)].slice(0, HISTORY_LIMIT);
  saveHistory();
}

function touch() {
  active = new Map(active);
}

function estimateSpeed(
  key: string,
  sizeBytes: number | undefined,
  percent: number,
  prevSpeed: number,
): number {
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

function downloadStatus(status: TelegramTransferStatus): DownloadStatus {
  switch (status) {
    case "queued":
      return "queued";
    case "active":
      return "downloading";
    case "paused":
      return "paused";
    case "done":
      return "complete";
    case "error":
      return "error";
    case "cancelled":
      return "cancelled";
  }
}

function mirror(tr: TelegramTransfer) {
  const existing = getDownloads().get(tr.genericId);
  if (!existing || existing.kind !== "generic" || existing.externalKey !== tr.key) {
    registerGenericDownload(
      tr.genericId,
      tr.fileName,
      "telegram",
      null,
      tr.chatTitle ?? null,
      "telegram_media",
      true,
      {
        status: downloadStatus(tr.status),
        externalKey: tr.key,
        totalBytes: tr.sizeBytes ?? null,
      },
    );
  }
  if (tr.status === "active" || tr.status === "paused") {
    upsertGenericProgress(
      tr.genericId,
      tr.fileName,
      "telegram",
      tr.percent,
      tr.status === "active" ? tr.speed : 0,
      tr.sizeBytes ? Math.round((tr.percent / 100) * tr.sizeBytes) : 0,
      tr.sizeBytes ?? null,
      tr.status === "paused" ? "paused" : "downloading",
    );
    if (tr.status === "paused") markGenericPaused(tr.genericId);
    else setGenericStatus(tr.genericId, "downloading");
  } else if (tr.status === "done" || tr.status === "error") {
    const current = getDownloads().get(tr.genericId);
    if (current?.kind === "generic" && current.status === "cancelled" && tr.status === "error") {
      setGenericStatus(tr.genericId, "cancelled");
    } else {
      markGenericComplete(
        tr.genericId,
        tr.status === "done",
        tr.error,
        tr.path,
        undefined,
        tr.sizeBytes ?? null,
      );
      const after = getDownloads().get(tr.genericId);
      if (after?.kind === "generic" && after.status !== downloadStatus(tr.status)) {
        setGenericStatus(tr.genericId, downloadStatus(tr.status));
      }
    }
  } else {
    setGenericStatus(tr.genericId, downloadStatus(tr.status));
  }
}

const STATUS_RANK: Record<TelegramTransferStatus, number> = {
  active: 0,
  paused: 1,
  queued: 2,
  done: 3,
  error: 3,
  cancelled: 3,
};

export function getTelegramTransfers(): TelegramTransfer[] {
  return [...active.values()].sort(
    (a, b) => STATUS_RANK[a.status] - STATUS_RANK[b.status] || b.startedAt - a.startedAt,
  );
}

export function getTelegramTransferHistory(): TelegramTransfer[] {
  return history;
}

export function getTelegramPendingTransfers(): TelegramTransfer[] {
  return getTelegramTransfers();
}

export function getTelegramTransferItems(): TelegramTransfer[] {
  return [...getTelegramTransfers(), ...history];
}

export type TelegramTransferCounts = {
  active: number;
  queued: number;
  paused: number;
  pending: number;
  completed: number;
  failed: number;
  cancelled: number;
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
  let cancelled = 0;
  for (const h of history) {
    if (h.status === "done") completed++;
    else if (h.status === "error") failed++;
    else if (h.status === "cancelled") cancelled++;
  }
  const pending = activeCount + queued + paused;
  return {
    active: activeCount,
    queued,
    paused,
    pending,
    completed,
    failed,
    cancelled,
    total: pending + completed + failed + cancelled,
  };
}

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

export function setTelegramTransferPaused(key: string, paused: boolean): void {
  const tr = active.get(key);
  if (!tr) return;
  if (paused) {
    if (tr.status !== "active" && tr.status !== "queued") return;
    pausedFrom.set(key, tr.status);
    const next = { ...tr, status: "paused" as const, speed: 0 };
    active.set(key, next);
    mirror(next);
  } else {
    if (tr.status !== "paused") return;
    const back = pausedFrom.get(key) ?? (tr.percent > 0 ? "active" : "queued");
    pausedFrom.delete(key);
    const next = { ...tr, status: back };
    active.set(key, next);
    mirror(next);
  }
  touch();
}

export function pauseAllTelegramTransfers(): void {
  for (const key of [...active.keys()]) setTelegramTransferPaused(key, true);
}

export function resumeAllTelegramTransfers(): void {
  for (const key of [...active.keys()]) setTelegramTransferPaused(key, false);
}

export function getTelegramTransferForMessage(
  chatId: number | undefined,
  messageId: number,
): TelegramTransfer | undefined {
  for (const tr of active.values()) {
    if (tr.status !== "active" && tr.status !== "paused" && tr.status !== "queued") continue;
    if (tr.messageId !== messageId) continue;
    if (chatId !== undefined && tr.chatId !== undefined && tr.chatId !== chatId) continue;
    return tr;
  }
  return undefined;
}

export function isTelegramMessageDownloading(
  chatId: number | undefined,
  messageId: number,
): boolean {
  return getTelegramTransferForMessage(chatId, messageId) !== undefined;
}

export function getTelegramTransferByKey(key: string): TelegramTransfer | undefined {
  return active.get(key) ?? history.find((h) => h.key === key);
}

export function startTelegramTransfer(input: {
  id: number;
  fileName: string;
  sizeBytes?: number;
  chatId?: number;
  chatTitle?: string;
  messageId?: number;
  batchId?: number;
  status?: "queued" | "active";
}): TelegramTransfer {
  const key = keyFor(input.id, input.batchId !== undefined ? input.messageId : undefined);
  const existing = active.get(key);
  if (!existing && tombstones.has(key)) {
    const done = history.find((h) => h.key === key);
    if (done) return done;
  }
  const tr: TelegramTransfer = {
    key,
    id: input.id,
    genericId: genericIdFor(key, input.id, input.batchId),
    messageId: input.messageId ?? existing?.messageId,
    batchId: input.batchId ?? existing?.batchId,
    chatId: input.chatId ?? existing?.chatId,
    chatTitle: input.chatTitle ?? existing?.chatTitle,
    fileName: input.fileName || existing?.fileName || "",
    sizeBytes: input.sizeBytes ?? existing?.sizeBytes,
    percent: existing?.percent ?? 0,
    speed: existing?.speed ?? 0,
    status:
      existing?.status === "paused"
        ? "paused"
        : existing && existing.status !== "queued"
          ? existing.status
          : (input.status ?? existing?.status ?? "active"),
    startedAt: existing?.startedAt ?? Date.now(),
  };
  active.set(key, tr);
  touch();
  mirror(tr);
  return tr;
}

export function updateTelegramProgress(
  id: number,
  percent: number,
  messageId?: number,
  batchId?: number,
): void {
  const key = keyFor(batchId !== undefined ? batchId : id, batchId !== undefined ? messageId : undefined);
  const tr = active.get(key);
  if (!tr || tombstones.has(key)) return;
  const clamped = Math.max(0, Math.min(100, percent));
  if (tr.status === "paused") {
    const next = { ...tr, percent: clamped, speed: 0 };
    active.set(key, next);
    touch();
    mirror(next);
    return;
  }
  const speed = estimateSpeed(key, tr.sizeBytes, clamped, tr.speed);
  const next = {
    ...tr,
    percent: clamped,
    speed,
    status: tr.status === "queued" ? ("active" as const) : tr.status,
  };
  active.set(key, next);
  touch();
  mirror(next);
}

export function completeTelegramTransfer(
  id: number,
  opts: {
    success: boolean;
    error?: string;
    path?: string;
    sizeBytes?: number;
    fileName?: string;
    status?: "done" | "error" | "cancelled";
    chatId?: number;
    chatTitle?: string;
  },
  messageId?: number,
  batchId?: number,
): void {
  const key = keyFor(batchId !== undefined ? batchId : id, batchId !== undefined ? messageId : undefined);
  const tr = active.get(key);
  const status = opts.status ?? (opts.success ? "done" : "error");
  if (!tr && tombstones.has(key)) return;
  lastSample.delete(key);
  pausedFrom.delete(key);
  if (status === "error") noteSessionError(opts.error);
  const done: TelegramTransfer = {
    key,
    id,
    genericId: tr?.genericId ?? genericIdFor(key, id, batchId),
    messageId: messageId ?? tr?.messageId,
    batchId: batchId ?? tr?.batchId,
    chatId: opts.chatId ?? tr?.chatId,
    chatTitle: opts.chatTitle ?? tr?.chatTitle,
    fileName: opts.fileName ?? tr?.fileName ?? "",
    sizeBytes: opts.sizeBytes ?? tr?.sizeBytes,
    percent: status === "done" ? 100 : (tr?.percent ?? 0),
    speed: 0,
    status,
    startedAt: tr?.startedAt ?? Date.now(),
    completedAt: Date.now(),
    error: status === "cancelled" ? undefined : opts.error,
    path: opts.path ?? tr?.path,
  };
  if (tr) {
    active.delete(key);
    touch();
  }
  tombstones.add(key);
  pushHistory(done);
  mirror(done);
}

export function cancelTelegramTransferLocal(key: string): TelegramTransfer | undefined {
  const tr = active.get(key);
  if (!tr) return history.find((h) => h.key === key && h.status === "cancelled");
  completeTelegramTransfer(
    tr.id,
    { success: false, status: "cancelled", fileName: tr.fileName, sizeBytes: tr.sizeBytes },
    tr.messageId,
    tr.batchId,
  );
  return history.find((h) => h.key === key);
}

export function cancelAllTelegramTransfersLocal(
  onlyKeys?: readonly string[],
): TelegramTransfer[] {
  const wanted = onlyKeys ? new Set(onlyKeys) : null;
  const targets = [...active.values()].filter(
    (tr) =>
      (tr.status === "active" || tr.status === "queued") &&
      (!wanted || wanted.has(tr.key)),
  );
  const out: TelegramTransfer[] = [];
  for (const tr of targets) {
    const done = cancelTelegramTransferLocal(tr.key);
    if (done) out.push(done);
  }
  return out;
}

export function restoreTelegramTransferLocal(key: string): TelegramTransfer | undefined {
  const existing = active.get(key);
  if (existing) return existing;
  const rec = history.find((h) => h.key === key);
  if (!rec || rec.status === "done") return undefined;
  tombstones.delete(key);
  history = history.filter((h) => h.key !== key);
  saveHistory();
  const next: TelegramTransfer = {
    ...rec,
    status: "queued",
    speed: 0,
    error: undefined,
    completedAt: undefined,
    startedAt: Date.now(),
  };
  active.set(key, next);
  touch();
  mirror(next);
  return next;
}

export function registerTelegramBatch(
  batchId: number,
  chat: { chatId?: number; chatTitle?: string },
  items: { message_id: number; file_name: string; file_size: number }[],
): void {
  knownBatchIds.add(batchId);
  if (active.has(keyFor(batchId))) {
    active.delete(keyFor(batchId));
    touch();
  }
  const aggregate = getDownloads().get(batchId);
  if (
    aggregate?.kind === "generic" &&
    aggregate.platform === "telegram" &&
    !aggregate.externalKey
  ) {
    removeDownload(batchId);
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
  let created = false;
  for (const it of items) {
    const key = keyFor(batchId, it.message_id);
    if (tombstones.has(key)) continue;
    const existing = active.get(key);
    if (existing) {
      mirror(existing);
      continue;
    }
    const m = meta.get(it.message_id)!;
    const tr: TelegramTransfer = {
      key,
      id: batchId,
      genericId: genericIdFor(key, batchId, batchId),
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
    };
    active.set(key, tr);
    mirror(tr);
    created = true;
  }
  if (created) touch();
}

function ensureBatchEntry(
  batchId: number,
  messageId: number,
  meta: BatchItemMeta,
): TelegramTransfer | undefined {
  const key = keyFor(batchId, messageId);
  if (tombstones.has(key)) return undefined;
  const existing = active.get(key);
  if (existing) return existing;
  const tr: TelegramTransfer = {
    key,
    id: batchId,
    genericId: genericIdFor(key, batchId, batchId),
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
  mirror(tr);
  return tr;
}

export function handleTelegramBatchFileStatus(payload: TelegramBatchFileStatus): void {
  knownBatchIds.add(payload.batch_id);
  const key = payload.transfer_key ?? keyFor(payload.batch_id, payload.message_id);
  const pending = pendingBatchItems.get(payload.batch_id)?.get(payload.message_id);
  const meta: BatchItemMeta = {
    fileName: payload.file_name ?? pending?.fileName ?? `file ${payload.message_id}`,
    sizeBytes: payload.file_size ?? pending?.sizeBytes,
    chatId: payload.chat_id ?? pending?.chatId,
    chatTitle: payload.chat_title ?? pending?.chatTitle,
  };
  if (payload.status === "waiting") {
    const tr = ensureBatchEntry(payload.batch_id, payload.message_id, meta);
    if (tr && tr.status !== "paused" && tr.status !== "active") mirror(tr);
    return;
  }
  if (payload.status === "paused") {
    ensureBatchEntry(payload.batch_id, payload.message_id, meta);
    setTelegramTransferPaused(key, true);
    return;
  }
  if (payload.status === "downloading") {
    if (tombstones.has(key)) return;
    if (!active.has(key)) {
      startTelegramTransfer({
        id: payload.batch_id,
        fileName: meta.fileName,
        sizeBytes: meta.sizeBytes,
        chatId: meta.chatId,
        chatTitle: meta.chatTitle,
        messageId: payload.message_id,
        batchId: payload.batch_id,
        status: "active",
      });
    } else if (active.get(key)?.status === "paused") {
      pausedFrom.delete(key);
      const tr = active.get(key)!;
      const next = { ...tr, status: "active" as const };
      active.set(key, next);
      touch();
    }
    updateTelegramProgress(payload.batch_id, payload.percent, payload.message_id, payload.batch_id);
    return;
  }
  const status =
    payload.status === "error"
      ? "error"
      : payload.status === "cancelled"
        ? "cancelled"
        : "done";
  completeTelegramTransfer(
    payload.batch_id,
    {
      success: status === "done",
      status,
      error: payload.error ?? undefined,
      path: payload.file_path ?? undefined,
      sizeBytes: meta.sizeBytes,
      fileName: meta.fileName,
      chatId: meta.chatId,
      chatTitle: meta.chatTitle,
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

function statusFromEvent(raw: string | null | undefined): TelegramTransferStatus | undefined {
  switch (raw) {
    case "queued":
    case "waiting":
      return "queued";
    case "downloading":
    case "active":
      return "active";
    case "paused":
      return "paused";
    case "done":
    case "complete":
    case "completed":
      return "done";
    case "error":
    case "failed":
      return "error";
    case "cancelled":
      return "cancelled";
    default:
      return undefined;
  }
}

export function handleTelegramGenericProgress(d: TelegramGenericProgress): void {
  if (d.platform !== "telegram") return;
  if (d.aggregate || (!d.transfer_key && knownBatchIds.has(d.id))) return;
  const batchId = d.batch_id ?? undefined;
  const messageId = d.message_id ?? undefined;
  const key = d.transfer_key ?? keyFor(d.id, batchId !== undefined ? messageId : undefined);
  if (tombstones.has(key)) return;
  const status = statusFromEvent(d.status);
  if (status === "paused") {
    if (!active.has(key)) {
      startTelegramTransfer({
        id: d.id,
        fileName: d.file_name ?? d.title,
        sizeBytes: d.file_size_bytes ?? undefined,
        chatTitle: d.chat_title ?? undefined,
        messageId,
        batchId,
        status: "queued",
      });
    }
    setTelegramTransferPaused(key, true);
    return;
  }
  if (!active.has(key)) {
    startTelegramTransfer({
      id: d.id,
      fileName: d.file_name ?? d.title,
      sizeBytes: d.file_size_bytes ?? undefined,
      chatTitle: d.chat_title ?? undefined,
      messageId,
      batchId,
      status: status === "queued" ? "queued" : "active",
    });
    if (status === "queued") return;
  }
  updateTelegramProgress(d.id, d.percent, messageId, batchId);
}

export function handleTelegramGenericComplete(d: TelegramGenericComplete): void {
  if (d.platform !== "telegram") return;
  const isAggregate = d.aggregate || (!d.transfer_key && knownBatchIds.has(d.id));
  if (!isAggregate) {
    const batchId = d.batch_id ?? undefined;
    const messageId = d.message_id ?? undefined;
    const status =
      statusFromEvent(d.status) ?? (d.success ? "done" : "error");
    completeTelegramTransfer(
      d.id,
      {
        success: d.success,
        status: status === "done" || status === "error" || status === "cancelled" ? status : d.success ? "done" : "error",
        error: d.error ?? undefined,
        path: d.file_path ?? undefined,
        sizeBytes: d.file_size_bytes ?? undefined,
        fileName: d.file_name ?? d.title,
        chatTitle: d.chat_title ?? undefined,
      },
      messageId,
      batchId,
    );
  } else {
    knownBatchIds.delete(d.id);
    if (active.has(keyFor(d.id))) {
      active.delete(keyFor(d.id));
      touch();
    }
    const aggregate = getDownloads().get(d.id);
    if (
      aggregate?.kind === "generic" &&
      aggregate.platform === "telegram" &&
      !aggregate.externalKey
    ) {
      removeDownload(d.id);
    }
    if (!d.success) noteSessionError(d.error);
    const cancelled =
      statusFromEvent(d.status) === "cancelled" ||
      (d.error ?? "").toLowerCase().includes("batch cancelled");
    for (const tr of [...active.values()]) {
      if (tr.batchId !== d.id) continue;
      completeTelegramTransfer(
        d.id,
        {
          success: false,
          status: cancelled ? "cancelled" : "error",
          error: cancelled ? undefined : (d.error ?? "Batch ended before this file reported a result"),
          sizeBytes: tr.sizeBytes,
          fileName: tr.fileName,
        },
        tr.messageId,
        d.id,
      );
    }
    pendingBatchItems.delete(d.id);
  }
  try {
    const tr = get(t);
    if (d.success) {
      showToast("success", tr("toast.download_complete", { name: d.title }) as string);
    } else if (statusFromEvent(d.status) !== "cancelled") {
      showToast("error", (d.error ?? tr("common.error")) as string);
    }
  } catch {
    /* toast/i18n unavailable (tests, early boot) */
  }
}

export function clearTelegramTransferHistory(): void {
  for (const h of history) tombstones.delete(h.key);
  history = [];
  saveHistory();
}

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

export function __resetTelegramTransfersForTest(): void {
  active = new Map();
  history = [];
  lastSample.clear();
  knownBatchIds.clear();
  pendingBatchItems.clear();
  pausedFrom.clear();
  tombstones.clear();
  genericIds.clear();
  genericSeq = 0;
  sessionBroken = false;
  sessionError = null;
  collecting = null;
  for (const un of unlisteners) {
    try {
      un();
    } catch {
      /* noop */
    }
  }
  unlisteners = [];
  subscribed = false;
}
