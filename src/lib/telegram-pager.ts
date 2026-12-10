/**
 * Round 8 Telegram pager + sort + remembered view state (pure logic).
 *
 * The pager is the website-style one Pranto asked for: First / Previous /
 * page numbers with ellipsis / Next / Last, "Page 3 of 47", and a
 * type-a-page box. Sort is two-way for every key (Date/Name/Size toggle
 * ascending/descending). View state (channel, tab, page, sort, scroll)
 * lives outside the page component so leaving and returning to the
 * Telegram section lands exactly where he left it.
 */

export type TelegramSortKey = "date" | "name" | "size";
export type TelegramSortDir = "asc" | "desc";
export type TelegramSortSpec = { key: TelegramSortKey; dir: TelegramSortDir };

export const DEFAULT_TELEGRAM_SORT: TelegramSortSpec = { key: "date", dir: "desc" };

export function defaultDirFor(key: TelegramSortKey): TelegramSortDir {
  return key === "name" ? "asc" : "desc";
}

/** Clicking the active key flips direction; another key selects it. */
export function toggleTelegramSort(
  current: TelegramSortSpec,
  key: TelegramSortKey,
): TelegramSortSpec {
  if (current.key === key) {
    return { key, dir: current.dir === "asc" ? "desc" : "asc" };
  }
  return { key, dir: defaultDirFor(key) };
}

export function sortDirectionArrow(spec: TelegramSortSpec, key: TelegramSortKey): string {
  if (spec.key !== key) return "";
  return spec.dir === "asc" ? "↑" : "↓";
}

export function sortSpecFromLegacy(name: string | null | undefined): TelegramSortSpec {
  switch (name) {
    case "oldest":
      return { key: "date", dir: "asc" };
    case "name":
      return { key: "name", dir: "asc" };
    case "size":
      return { key: "size", dir: "desc" };
    case "newest":
    default:
      return { key: "date", dir: "desc" };
  }
}

export function legacyNameFromSortSpec(spec: TelegramSortSpec): string {
  if (spec.key === "date") return spec.dir === "asc" ? "oldest" : "newest";
  return spec.key;
}

export function isValidSortSpec(v: unknown): v is TelegramSortSpec {
  if (!v || typeof v !== "object") return false;
  const o = v as Record<string, unknown>;
  return (
    (o.key === "date" || o.key === "name" || o.key === "size") &&
    (o.dir === "asc" || o.dir === "desc")
  );
}

export function totalPagesFor(total: number, pageSize: number): number {
  if (total <= 0 || pageSize <= 0) return 1;
  return Math.ceil(total / pageSize);
}

export function clampPage(page: number, totalPages: number): number {
  if (!Number.isFinite(page)) return 1;
  return Math.min(Math.max(1, Math.floor(page)), Math.max(1, totalPages));
}

export function parsePageInput(raw: string, totalPages: number): number | null {
  const n = Number.parseInt(raw.trim(), 10);
  if (!Number.isFinite(n) || n < 1) return null;
  return clampPage(n, totalPages);
}

export type PagerEntry = number | "ellipsis";

/** Page-number strip with ellipsis: first, last, current ± neighbours. */
export function pagerEntries(current: number, totalPages: number): PagerEntry[] {
  const total = Math.max(1, totalPages);
  const cur = clampPage(current, total);
  if (total <= 7) {
    return Array.from({ length: total }, (_, i) => i + 1);
  }
  const wanted = new Set([1, 2, cur - 1, cur, cur + 1, total - 1, total]);
  const pages = [...wanted].filter((p) => p >= 1 && p <= total).sort((a, b) => a - b);
  const out: PagerEntry[] = [];
  let prev = 0;
  for (const p of pages) {
    if (prev && p - prev > 1) out.push("ellipsis");
    out.push(p);
    prev = p;
  }
  return out;
}

// ── Remembered Telegram view state ─────────────────────────────────────

export type TelegramViewChat = { id: number; title: string; chat_type: string };

export type TelegramViewState = {
  chat: TelegramViewChat | null;
  filter: string;
  page: number;
  sort: TelegramSortSpec;
  scrollTop: number;
  chatViewMode: "all" | "drive";
  mediaSearch: string;
};

export const DEFAULT_TELEGRAM_VIEW: TelegramViewState = {
  chat: null,
  filter: "all",
  page: 1,
  sort: { ...DEFAULT_TELEGRAM_SORT },
  scrollTop: 0,
  chatViewMode: "all",
  mediaSearch: "",
};

export const TELEGRAM_VIEW_KEY = "tg-view-state-v1";

export function sanitizeTelegramView(raw: unknown): TelegramViewState {
  const base: TelegramViewState = {
    ...DEFAULT_TELEGRAM_VIEW,
    sort: { ...DEFAULT_TELEGRAM_SORT },
  };
  if (!raw || typeof raw !== "object") return base;
  const o = raw as Record<string, unknown>;
  const chat = o.chat as Record<string, unknown> | null | undefined;
  if (
    chat &&
    typeof chat.id === "number" &&
    typeof chat.title === "string" &&
    typeof chat.chat_type === "string"
  ) {
    base.chat = { id: chat.id, title: chat.title, chat_type: chat.chat_type };
  }
  if (typeof o.filter === "string" && o.filter) base.filter = o.filter;
  if (typeof o.page === "number" && o.page >= 1) base.page = Math.floor(o.page);
  if (isValidSortSpec(o.sort)) base.sort = { key: o.sort.key, dir: o.sort.dir };
  if (typeof o.scrollTop === "number" && o.scrollTop >= 0) base.scrollTop = o.scrollTop;
  if (o.chatViewMode === "drive" || o.chatViewMode === "all") {
    base.chatViewMode = o.chatViewMode;
  }
  if (typeof o.mediaSearch === "string") base.mediaSearch = o.mediaSearch;
  return base;
}

export function loadTelegramView(
  storage: Pick<Storage, "getItem"> | undefined =
    typeof localStorage !== "undefined" ? localStorage : undefined,
): TelegramViewState {
  if (!storage) return sanitizeTelegramView(null);
  try {
    const raw = storage.getItem(TELEGRAM_VIEW_KEY);
    return sanitizeTelegramView(raw ? JSON.parse(raw) : null);
  } catch {
    return sanitizeTelegramView(null);
  }
}

export function saveTelegramView(
  view: TelegramViewState,
  storage: Pick<Storage, "setItem"> | undefined =
    typeof localStorage !== "undefined" ? localStorage : undefined,
): void {
  if (!storage) return;
  try {
    storage.setItem(TELEGRAM_VIEW_KEY, JSON.stringify(view));
  } catch {
    /* module state still remembers for the session */
  }
}
