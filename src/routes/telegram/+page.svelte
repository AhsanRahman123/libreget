<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { pluginInvoke } from "$lib/plugin-invoke";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { open } from "@tauri-apps/plugin-dialog";
  import { showToast } from "$lib/stores/toast-store.svelte";
  import { getSettings, updateSettings } from "$lib/stores/settings-store.svelte";
  import { onBatchFileStatus, type BatchFileStatusPayload } from "$lib/stores/download-listener";
  import ContextHint from "$components/hints/ContextHint.svelte";
  import TelegramChannelDrawer from "$lib/telegram-components/TelegramChannelDrawer.svelte";
  import TelegramPerfPanel from "$lib/telegram-components/TelegramPerfPanel.svelte";
  import TelegramGlobalSearchModal from "$lib/telegram-components/TelegramGlobalSearchModal.svelte";
  import TelegramTransferPanel from "$lib/telegram-components/TelegramTransferPanel.svelte";
  import TelegramCloneWizard from "$lib/telegram-components/TelegramCloneWizard.svelte";
  import TelegramAccountPanel from "$lib/telegram-components/TelegramAccountPanel.svelte";
  import TelegramSyncIndicator from "$lib/telegram-components/TelegramSyncIndicator.svelte";
  import { telegramCreateFolder, isLibregetFolder, telegramListMediaPage, telegramCancelAllTransfers, telegramLogout, telegramPauseTransfer, telegramResumeTransfer, telegramPauseAllTransfers, telegramResumeAllTransfers, type TelegramMediaCounts, type TelegramMediaScanProgress, type TelegramGlobalSearchHit } from "$lib/telegram-bridge";
  import {
    clampPage,
    legacyNameFromSortSpec,
    pagerEntries,
    parsePageInput,
    sortDirectionArrow,
    sortSpecFromLegacy,
    toggleTelegramSort,
    type TelegramSortKey,
    type TelegramSortSpec,
  } from "$lib/telegram-pager";
  import { getTelegramView, updateTelegramView } from "$lib/stores/telegram-view-state.svelte";
  import {
    dismissCancelUndo,
    getCancelUndo,
    performCancelUndo,
    showCancelUndo,
  } from "$lib/stores/cancel-undo.svelte";
  import {
    initTelegramTransfers,
    getTelegramTransfers,
    getTelegramTransferItems,
    getTelegramTransferCounts,
    getTelegramTransferForMessage,
    getTelegramSessionBroken,
    clearTelegramSessionBroken,
    setTelegramTransferPaused,
    pauseAllTelegramTransfers,
    resumeAllTelegramTransfers,
    startTelegramTransfer,
    registerTelegramBatch,
    cancelTelegramTransferLocal,
    cancelAllTelegramTransfersLocal,
    clearTelegramTransferHistory,
    setTelegramCollecting,
    type TelegramTransfer,
  } from "$lib/stores/telegram-transfers.svelte";
  import { onMount } from "svelte";
  import { t } from "$lib/i18n";

  type PluginStatus =
    | "checking_plugin"
    | "ready"
    | "not-installed"
    | "needs-restart"
    | "incompatible"
    | "load-failed";
  type PluginLoadError = {
    message: string;
    kind: string;
    plugin_abi?: number | null;
    expected_abi?: number | null;
  };
  let pluginStatus = $state<PluginStatus>("checking_plugin");
  let loadError = $state<PluginLoadError | null>(null);

  type TelegramChat = {
    id: number;
    title: string;
    chat_type: string;
  };

  type TelegramMediaItem = {
    message_id: number;
    file_name: string;
    file_size: number;
    media_type: string;
    /** MIME type when the backend provides one (document classification). */
    mime_type?: string | null;
    date: number;
  };

  type QrStartResponse = {
    svg: string;
    expires: number;
  };

  type FileStatus =
    | "waiting"
    | "downloading"
    | "paused"
    | "done"
    | "error"
    | "skipped"
    | "cancelled";

  const MEDIA_PAGE_SIZE = 100;

  type View = "checking" | "qr" | "phone" | "code" | "password" | "chats" | "media";

  let view: View = $state("checking");
  let phone = $state("");
  let code = $state("");
  let password = $state("");
  let passwordHint = $state("");
  let sessionPhone = $state("");
  let loading = $state(false);
  let error = $state("");

  let qrSvg = $state("");
  let qrLoading = $state(false);
  let qrError = $state("");
  let qrPollTimer: ReturnType<typeof setInterval> | null = $state(null);
  let qrRefreshTimer: ReturnType<typeof setTimeout> | null = $state(null);

  let chats: TelegramChat[] = $state([]);
  let loadingChats = $state(false);
  let chatsError = $state("");
  let chatSearch = $state("");

  // Round 8: channel/tab/page/sort/scroll are remembered OUTSIDE this
  // component (telegram-view-state store + localStorage), so leaving
  // and returning to Telegram lands exactly where he left it.
  const remembered = getTelegramView();
  let selectedChat: TelegramChat | null = $state(null);
  let mediaItems: TelegramMediaItem[] = $state([]);
  let loadingMedia = $state(false);
  let mediaError = $state("");
  let mediaFilter = $state(remembered.filter || "all");
  let mediaPage = $state(remembered.page || 1);
  let mediaTotalPages = $state(1);
  let mediaCounts = $state<TelegramMediaCounts | null>(null);
  let scanProgress = $state<TelegramMediaScanProgress | null>(null);
  let mediaTotal = $state<number | null>(null);
  let collectingAll = $state(false);
  let collectingFound = $state(0);
  let mediaSearch = $state(remembered.mediaSearch || "");
  let mediaListEl = $state<HTMLDivElement | null>(null);
  let pageInput = $state("");
  let undoBar = $derived(getCancelUndo());
  let searchDebounce: ReturnType<typeof setTimeout> | null = null;
  let isSearching = $state(false);
  let searchInputRef: HTMLInputElement | null = $state(null);

  let batchStatus: Map<number, { status: FileStatus; percent: number }> = $state(new Map());
  let activeBatchId: number | null = $state(null);
  let batchDone = $state(0);
  let batchTotal = $state(0);

  let isBatchActive = $derived(activeBatchId !== null);
  let batchPercent = $derived(batchTotal > 0 ? (batchDone / batchTotal) * 100 : 0);

  // Visible multi-select (ROUND 3, item 1): a Select toggle reveals a real
  // checkbox on every media row; Ctrl+click / Shift+click / Ctrl+A keep
  // working as additional gestures, mirroring TelegramBrowser.
  let selectionMode = $state(false);
  let selectedIds = $state<Set<number>>(new Set());
  let lastSelectedIdx = $state<number | null>(null);

  function clearSelection() {
    selectedIds = new Set();
    lastSelectedIdx = null;
  }

  function toggleSelectionMode() {
    selectionMode = !selectionMode;
    if (!selectionMode) clearSelection();
  }

  function toggleSelect(item: TelegramMediaItem, idx: number, ev: MouseEvent) {
    if (ev.shiftKey && lastSelectedIdx !== null) {
      const a = Math.min(lastSelectedIdx, idx);
      const b = Math.max(lastSelectedIdx, idx);
      const next = new Set(selectedIds);
      for (let i = a; i <= b; i++) {
        const it = sortedMediaItems[i];
        if (it) next.add(it.message_id);
      }
      selectedIds = next;
      return;
    }
    if (ev.ctrlKey || ev.metaKey || selectionMode || selectedIds.size > 0) {
      const next = new Set(selectedIds);
      if (next.has(item.message_id)) next.delete(item.message_id);
      else next.add(item.message_id);
      selectedIds = next;
      lastSelectedIdx = idx;
    }
  }

  function selectAllVisible() {
    selectedIds = new Set(sortedMediaItems.map((it) => it.message_id));
  }

  // Round 8 two-way sort: Date/Name/Size each toggle asc/desc. The
  // backend sorts the WHOLE tab; this page only renders one page.
  let mediaSort = $state<TelegramSortSpec>(
    remembered.sort ?? sortSpecFromLegacy(null),
  );
  function setMediaSortKey(key: TelegramSortKey) {
    mediaSort = toggleTelegramSort(mediaSort, key);
    updateTelegramView({ sort: mediaSort, page: 1 });
    try {
      localStorage.setItem("tg-media-sort", legacyNameFromSortSpec(mediaSort));
    } catch { /* noop */ }
    mediaPage = 1;
    void loadMedia();
  }
  let sortedMediaItems = $derived(mediaItems);
  let downloadingByMessage = $derived.by(() => {
    const m = new Map<string, TelegramTransfer>();
    for (const tr of getTelegramTransfers()) {
      if (tr.messageId !== undefined && tr.chatId !== undefined) {
        m.set(`${tr.chatId}:${tr.messageId}`, tr);
      }
    }
    return m;
  });
  function activeTransferFor(item: TelegramMediaItem): TelegramTransfer | undefined {
    if (!selectedChat) return undefined;
    return downloadingByMessage.get(`${selectedChat.id}:${item.message_id}`)
      ?? getTelegramTransferForMessage(selectedChat.id, item.message_id);
  }

  let chatPhotos: Map<number, string> = $state(new Map());
  let thumbnails: Map<number, string> = $state(new Map());

  let drawerOpen = $state(false);
  let drawerChat: TelegramChat | null = $state(null);
  let perfPanelOpen = $state(false);

  type ChatViewMode = "all" | "drive";
  let chatViewMode = $state<ChatViewMode>(remembered.chatViewMode || "all");
  function setChatViewMode(mode: ChatViewMode) {
    chatViewMode = mode;
    updateTelegramView({ chatViewMode: mode });
  }
  let createFolderOpen = $state(false);
  let createFolderName = $state("");
  let createFolderBusy = $state(false);
  let createFolderError = $state("");
  let globalSearchOpen = $state(false);

  let transferPanelOpen = $state(false);

  // Transfers panel + header badge read ONLY the telegram-transfers
  // store's one per-file model (ROUND 3, item 3), so every surface on this
  // page always agrees regardless of navigation or media tab.
  let transferItems = $derived(getTelegramTransferItems());
  let transferCounts = $derived(getTelegramTransferCounts());
  let transferBadgeCount = $derived(transferCounts.pending);
  let sessionBroken = $derived(getTelegramSessionBroken());

  function clearTransferHistory() {
    clearTelegramTransferHistory();
  }

  async function pauseTransfer(item: TelegramTransfer) {
    setTelegramTransferPaused(item.key, true);
    try {
      const ok = await telegramPauseTransfer(item.key);
      if (!ok) throw new Error($t("common.error") as string);
    } catch (e: any) {
      setTelegramTransferPaused(item.key, false);
      showToast("error", typeof e === "string" ? e : e.message ?? $t("common.error"));
    }
  }

  async function resumeTransfer(item: TelegramTransfer) {
    setTelegramTransferPaused(item.key, false);
    try {
      const ok = await telegramResumeTransfer(item.key);
      if (!ok) throw new Error($t("common.error") as string);
    } catch (e: any) {
      setTelegramTransferPaused(item.key, true);
      showToast("error", typeof e === "string" ? e : e.message ?? $t("common.error"));
    }
  }

  async function pauseAllTransfers() {
    pauseAllTelegramTransfers();
    try {
      await telegramPauseAllTransfers();
    } catch (e: any) {
      resumeAllTelegramTransfers();
      showToast("error", typeof e === "string" ? e : e.message ?? $t("common.error"));
    }
  }

  async function resumeAllTransfers() {
    resumeAllTelegramTransfers();
    try {
      await telegramResumeAllTransfers();
    } catch (e: any) {
      pauseAllTelegramTransfers();
      showToast("error", typeof e === "string" ? e : e.message ?? $t("common.error"));
    }
  }

  /** Session-broken surface (item 5): drop the dead session and restart
   * the normal login flow (checkSession lands on the QR view). */
  async function reloginTelegram() {
    clearTelegramSessionBroken();
    try {
      await telegramLogout();
    } catch {
      /* session may already be gone server-side; login flow re-checks */
    }
    void checkSession();
  }

  // Round 8: ONE concurrency control. This is the app's main
  // simultaneous-downloads setting (advanced.max_concurrent_downloads)
  // — the same number Downloads and Settings show, and the one the
  // Telegram plugin now obeys. The old hidden telegram.concurrent_
  // downloads=3 is ignored; the main setting wins.
  let concurrentDownloads = $derived(
    getSettings()?.advanced.max_concurrent_downloads ?? 3,
  );

  async function changeConcurrentDownloads(e: Event) {
    const value = parseInt((e.currentTarget as HTMLInputElement).value, 10);
    if (isNaN(value)) return;
    const clamped = Math.max(1, Math.min(10, value));
    try {
      await updateSettings({ advanced: { max_concurrent_downloads: clamped } });
      await invoke("update_max_concurrent", { max: clamped }).catch(() => {});
    } catch (err: any) {
      showToast("error", typeof err === "string" ? err : err.message ?? $t("common.error"));
    }
  }

  // Round 8: Cancel all from the Telegram page/panel offers the same
  // shared Undo bar as Downloads — never a one-way door.
  async function cancelAllTransfers() {
    try {
      const cancelled = await telegramCancelAllTransfers();
      const keys = cancelled.map((r) => r.key);
      const local = cancelAllTelegramTransfersLocal(keys);
      const ids: number[] = [];
      const telegramKeys: Record<number, string> = {};
      for (const tr of local) {
        ids.push(tr.genericId);
        telegramKeys[tr.genericId] = tr.key;
      }
      showCancelUndo(ids, telegramKeys);
    } catch (e: any) {
      showToast("error", typeof e === "string" ? e : e.message ?? $t("common.error"));
    }
  }
  let cloneWizardOpen = $state(false);
  let accountPanelOpen = $state(false);

  function onGlobalSearchPick(hit: TelegramGlobalSearchHit) {
    const existing = chats.find((c) => c.id === hit.chat_id);
    if (existing) {
      selectChat(existing);
    } else {
      selectChat({
        id: hit.chat_id,
        title: hit.chat_title,
        chat_type: hit.chat_type,
      } as TelegramChat);
    }
  }

  function openDrawer(chat: TelegramChat, e: Event) {
    e.stopPropagation();
    drawerChat = chat;
    drawerOpen = true;
    if (chat && !chatPhotos.has(chat.id)) {
      getChatPhoto(chat.id, chat.chat_type);
    }
  }

  function onChatRemoved(removedId: number) {
    chats = chats.filter((c) => c.id !== removedId);
    if (selectedChat?.id === removedId) {
      backToChats();
    }
  }

  let thumbGeneration = 0;
  let thumbActive = 0;
  const THUMB_MAX_CONCURRENT = 5;
  const thumbQueue: (() => void)[] = [];

  let filteredChats = $derived(
    (() => {
      let base = chats;
      if (chatViewMode === "drive") {
        base = base.filter((c) => isLibregetFolder(c as any));
      }
      const q = chatSearch.trim().toLowerCase();
      if (q) base = base.filter((c) => c.title.toLowerCase().includes(q));
      return base;
    })()
  );

  async function commitCreateFolder() {
    const name = createFolderName.trim();
    if (!name || createFolderBusy) return;
    createFolderBusy = true;
    createFolderError = "";
    try {
      const folder = await telegramCreateFolder(name);
      chats = [folder as any, ...chats];
      setChatViewMode("drive");
      createFolderOpen = false;
      createFolderName = "";
    } catch (e: any) {
      createFolderError = typeof e === "string" ? e : (e?.message ?? $t("telegram.nav.error_create_folder"));
    } finally {
      createFolderBusy = false;
    }
  }

  function handleKeydown(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && e.key === "f" && view === "media" && searchInputRef) {
      e.preventDefault();
      searchInputRef.focus();
    }
    if ((e.ctrlKey || e.metaKey) && e.key === "k") {
      e.preventDefault();
      globalSearchOpen = true;
    }
    // Ctrl+A in the media view selects all visible files (unless the user
    // is typing in the search box, where it must select text instead).
    if (
      (e.ctrlKey || e.metaKey) &&
      e.key.toLowerCase() === "a" &&
      view === "media" &&
      document.activeElement !== searchInputRef
    ) {
      e.preventDefault();
      selectionMode = true;
      selectAllVisible();
    }
  }

  async function checkPluginStatus() {
    try {
      const plugins = await invoke<{
        id: string;
        enabled: boolean;
        loaded: boolean;
        load_error?: PluginLoadError | null;
      }[]>("list_plugins");
      const plugin = plugins.find((p) => p.id === "telegram");
      if (!plugin || !plugin.enabled) {
        pluginStatus = "not-installed";
        return;
      }
      if (!plugin.loaded) {
        if (plugin.load_error) {
          loadError = plugin.load_error;
          pluginStatus =
            plugin.load_error.kind === "abi_mismatch" ||
            plugin.load_error.kind === "missing_abi_symbol"
              ? "incompatible"
              : "load-failed";
        } else {
          pluginStatus = "needs-restart";
        }
        return;
      }
      loadError = null;
      pluginStatus = "ready";
    } catch {
      pluginStatus = "ready";
    }
  }

  onMount(() => {
    let pluginsUnlisten: UnlistenFn | null = null;
    let destroyed = false;

    checkPluginStatus();
    listen("plugins-changed", () => {
      checkPluginStatus();
    }).then((unlisten) => {
      if (destroyed) {
        unlisten();
      } else {
        pluginsUnlisten = unlisten;
      }
    });

    const handleSyncRefresh = () => {
      if (view === "chats" && !loadingChats) {
        loadChats();
      }
    };
    window.addEventListener("telegram:chats:refresh", handleSyncRefresh);

    return () => {
      destroyed = true;
      pluginsUnlisten?.();
      pluginsUnlisten = null;
      window.removeEventListener("telegram:chats:refresh", handleSyncRefresh);
    };
  });

  $effect(() => {
    if (pluginStatus !== "ready") return;

    checkSession();
    // Store-owned subscription (refcount/init-guarded inside the store):
    // calling it on every mount is a no-op after the first call, and the
    // subscription is intentionally never torn down with this page.
    void initTelegramTransfers();

    onBatchFileStatus(handleBatchFileStatus);
    document.addEventListener("keydown", handleKeydown);
    const onScrollCapture = () => { if (view === "media") onMediaListScroll(); };
    document.addEventListener("scroll", onScrollCapture, true);
    let scanUnlisten: UnlistenFn | null = null;
    void listen<TelegramMediaScanProgress>("telegram-media-scan-progress", (event) => {
      if (selectedChat && event.payload.chat_id === selectedChat.id) {
        scanProgress = event.payload.done ? null : event.payload;
      }
    }).then((un) => { scanUnlisten = un; }).catch(() => {});

    return () => {
      // Remember scroll before the page is destroyed (round 8).
      const scrollEl = mediaScrollEl();
      if (scrollEl) updateTelegramView({ scrollTop: scrollEl.scrollTop });
      scanUnlisten?.();
      stopQrPolling();
      onBatchFileStatus(null);
      resetThumbnails();
      document.removeEventListener("keydown", handleKeydown);
      document.removeEventListener("scroll", onScrollCapture, true);
      if (searchDebounce) clearTimeout(searchDebounce);
      pluginInvoke("telegram", "telegram_clear_thumbnail_cache").catch(() => {});
    };
  });

  function handleBatchFileStatus(payload: BatchFileStatusPayload) {
    if (payload.batch_id !== activeBatchId) return;

    batchStatus.set(payload.message_id, {
      status: payload.status,
      percent: payload.percent,
    });
    batchStatus = new Map(batchStatus);

    let done = 0;
    for (const [, entry] of batchStatus) {
      if (
        entry.status === "done" ||
        entry.status === "error" ||
        entry.status === "skipped" ||
        entry.status === "cancelled"
      ) {
        done++;
      }
    }
    batchDone = done;

    if (done >= batchTotal && batchTotal > 0) {
      activeBatchId = null;
    }
  }

  function stopQrPolling() {
    if (qrPollTimer) {
      clearInterval(qrPollTimer);
      qrPollTimer = null;
    }
    if (qrRefreshTimer) {
      clearTimeout(qrRefreshTimer);
      qrRefreshTimer = null;
    }
  }

  async function checkSession() {
    view = "checking";
    try {
      const result = await pluginInvoke<string>("telegram", "telegram_check_session");
      sessionPhone = result;
      view = "chats";
      loadChats();
    } catch {
      view = "qr";
      startQrLogin();
    }
  }

  async function startQrLogin() {
    qrLoading = true;
    qrError = "";
    qrSvg = "";
    stopQrPolling();

    try {
      const result = await pluginInvoke<QrStartResponse>("telegram", "telegram_qr_start");
      qrSvg = result.svg;
      qrLoading = false;

      const now = Math.floor(Date.now() / 1000);
      const expiresIn = Math.max((result.expires - now) * 1000 - 2000, 5000);
      qrRefreshTimer = setTimeout(() => {
        if (view === "qr") startQrLogin();
      }, expiresIn);

      qrPollTimer = setInterval(pollQrLogin, 1500);
    } catch (e: any) {
      qrLoading = false;
      const msg = typeof e === "string" ? e : e.message ?? "";
      if (msg.includes("already_authenticated")) {
        checkSession();
      } else {
        qrError = msg || $t("telegram.qr_error");
      }
    }
  }

  async function pollQrLogin() {
    try {
      const status = await pluginInvoke<string>("telegram", "telegram_qr_poll");
      if (status === "waiting") return;

      stopQrPolling();

      if (status === "password_required" || status.startsWith("password_required:")) {
        passwordHint = status.startsWith("password_required:")
          ? status.slice("password_required:".length)
          : "";
        view = "password";
      } else if (status.startsWith("success:")) {
        sessionPhone = status.slice("success:".length);
        view = "chats";
        loadChats();
      }
    } catch {
    }
  }

  function switchToPhone() {
    stopQrPolling();
    view = "phone";
  }

  function switchToQr() {
    error = "";
    view = "qr";
    startQrLogin();
  }

  async function handleSendCode() {
    error = "";
    loading = true;
    try {
      await pluginInvoke("telegram", "telegram_send_code", { phone: phone.trim() });
      view = "code";
    } catch (e: any) {
      error = typeof e === "string" ? e : e.message ?? $t("telegram.unknown_error");
    } finally {
      loading = false;
    }
  }

  async function handleVerifyCode() {
    error = "";
    loading = true;
    try {
      const result = await pluginInvoke<string>("telegram", "telegram_verify_code", { code: code.trim() });
      sessionPhone = result;
      view = "chats";
      loadChats();
    } catch (e: any) {
      const msg = typeof e === "string" ? e : e.message ?? "";
      if (msg === "invalid_code") {
        error = $t("telegram.invalid_code");
      } else if (msg.startsWith("password_required:")) {
        passwordHint = msg.slice("password_required:".length);
        view = "password";
      } else {
        error = msg || $t("telegram.unknown_error");
      }
    } finally {
      loading = false;
    }
  }

  async function handleVerifyPassword() {
    error = "";
    loading = true;
    try {
      const result = await pluginInvoke<string>("telegram", "telegram_verify_2fa", { password });
      sessionPhone = result;
      view = "chats";
      loadChats();
    } catch (e: any) {
      const msg = typeof e === "string" ? e : e.message ?? "";
      if (msg === "invalid_password") {
        error = $t("telegram.invalid_password");
      } else {
        error = msg || $t("telegram.unknown_error");
      }
    } finally {
      loading = false;
    }
  }

  async function handleLogout() {
    stopQrPolling();
    try {
      await pluginInvoke("telegram", "telegram_logout");
    } catch {}
    sessionPhone = "";
    chats = [];
    mediaItems = [];
    selectedChat = null;
    chatPhotos = new Map();
    phone = "";
    code = "";
    password = "";
    error = "";
    view = "qr";
    startQrLogin();
  }

  async function loadChats() {
    loadingChats = true;
    chatsError = "";
    try {
      chats = await pluginInvoke<TelegramChat[]>("telegram", "telegram_list_chats");
      // Round 8: return to the remembered channel/tab/page instead of
      // resetting to the chat list every time he leaves Telegram.
      const saved = getTelegramView();
      if (saved.chat && view === "chats" && !selectedChat) {
        const chat = chats.find(
          (c) => c.id === saved.chat!.id && c.chat_type === saved.chat!.chat_type,
        );
        if (chat) {
          await selectChat(chat, { restore: true });
        }
      }
    } catch (e: any) {
      chatsError = typeof e === "string" ? e : e.message ?? $t("telegram.chats_error");
    } finally {
      loadingChats = false;
    }
  }

  async function selectChat(chat: TelegramChat, opts?: { restore?: boolean }) {
    const saved = getTelegramView();
    const restoring = !!opts?.restore && saved.chat?.id === chat.id;
    selectedChat = chat;
    if (!restoring) {
      mediaFilter = "all";
      mediaSearch = "";
      mediaPage = 1;
      updateTelegramView({
        chat: { id: chat.id, title: chat.title, chat_type: chat.chat_type },
        filter: "all",
        page: 1,
        scrollTop: 0,
        mediaSearch: "",
      });
    } else {
      mediaFilter = saved.filter || "all";
      mediaSearch = saved.mediaSearch || "";
      mediaPage = saved.page || 1;
      mediaSort = saved.sort;
    }
    clearSelection();
    selectionMode = false;
    view = "media";
    batchStatus = new Map();
    activeBatchId = null;
    batchDone = 0;
    batchTotal = 0;
    mediaCounts = null;
    mediaTotal = null;
    resetThumbnails();
    await loadMedia();
    if (restoring) {
      const top = saved.scrollTop || 0;
      requestAnimationFrame(() => {
        const el = mediaScrollEl();
        if (el) el.scrollTop = top;
      });
    }
  }

  function backToChats() {
    // Explicit back = forget the channel (two-way: returning to the
    // section without pressing back restores it; pressing back leaves).
    updateTelegramView({ chat: null, page: 1, scrollTop: 0, mediaSearch: "" });
    selectedChat = null;
    clearSelection();
    selectionMode = false;
    mediaItems = [];
    mediaError = "";
    mediaCounts = null;
    mediaTotal = null;
    batchStatus = new Map();
    activeBatchId = null;
    batchDone = 0;
    batchTotal = 0;
    resetThumbnails();
    view = "chats";
  }

  // Round 8: exact page from the backend media index — true total,
  // true counts for every tab, two-way sort over the whole tab, and
  // only this page's items loaded/rendered. While the index counts,
  // scan-progress events drive an honest counting label with real
  // numbers (checked X of Y, found Z so far) — never "100 items+".
  async function fetchMediaPage(page: number) {
    return telegramListMediaPage({
      chatId: selectedChat!.id,
      chatType: selectedChat!.chat_type as any,
      mediaType: mediaFilter === "all" ? null : mediaFilter,
      query: mediaSearch.trim(),
      page,
      pageSize: MEDIA_PAGE_SIZE,
      sortKey: mediaSort.key,
      sortDir: mediaSort.dir,
    });
  }

  async function loadMedia() {
    if (!selectedChat) return;
    loadingMedia = true;
    mediaError = "";
    try {
      const result = await fetchMediaPage(mediaPage);
      mediaItems = result.items as TelegramMediaItem[];
      mediaTotal = result.total_count;
      mediaCounts = result.counts;
      mediaTotalPages = result.total_pages;
      mediaPage = result.page;
      updateTelegramView({ page: mediaPage, filter: mediaFilter, mediaSearch });
    } catch (e: any) {
      mediaError = typeof e === "string" ? e : e.message ?? $t("telegram.media_error");
    } finally {
      loadingMedia = false;
      scanProgress = null;
    }
  }

  async function goToPage(page: number) {
    const target = clampPage(page, mediaTotalPages);
    if (target === mediaPage && mediaItems.length > 0) return;
    mediaPage = target;
    updateTelegramView({ page: target, scrollTop: 0 });
    const scrollEl = mediaScrollEl();
    if (scrollEl) scrollEl.scrollTop = 0;
    clearSelection();
    await loadMedia();
  }

  function goToTypedPage() {
    const target = parsePageInput(pageInput, mediaTotalPages);
    if (target === null) return;
    pageInput = "";
    void goToPage(target);
  }

  // The media list itself does not scroll — the layout shell does.
  // Walk up to the real scrollable ancestor so the remembered
  // position is the one Pranto actually sees.
  function mediaScrollEl(): HTMLElement | null {
    let el: HTMLElement | null = mediaListEl;
    while (el) {
      const style = getComputedStyle(el);
      if ((style.overflowY === "auto" || style.overflowY === "scroll") && el.scrollHeight > el.clientHeight) {
        return el;
      }
      el = el.parentElement;
    }
    return (document.scrollingElement as HTMLElement | null) ?? null;
  }

  function onMediaListScroll() {
    const el = mediaScrollEl();
    if (el) updateTelegramView({ scrollTop: el.scrollTop });
  }

  function tabCount(filter: string): number | null {
    if (!mediaCounts) return null;
    const n = (mediaCounts as any)[filter];
    return typeof n === "number" ? n : null;
  }

  function handleSearchInput() {
    if (searchDebounce) clearTimeout(searchDebounce);
    searchDebounce = setTimeout(() => {
      mediaPage = 1;
      isSearching = !!mediaSearch.trim();
      void loadMedia().finally(() => { isSearching = false; });
    }, 400);
  }

  function changeFilter(filter: string) {
    if (filter === mediaFilter) return;
    mediaFilter = filter;
    mediaPage = 1;
    clearSelection();
    batchStatus = new Map();
    activeBatchId = null;
    batchDone = 0;
    batchTotal = 0;
    updateTelegramView({ filter, page: 1, scrollTop: 0 });
    void loadMedia();
  }

  function formatSize(bytes: number): string {
    if (bytes === 0) return "\u2014";
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  }

  function formatDate(ts: number): string {
    return new Date(ts * 1000).toLocaleDateString();
  }

  function chatTypeLabel(type: string): string {
    const key = `telegram.chat_type_${type}` as const;
    return $t(key);
  }

  async function resolveOutputDir(): Promise<string | null> {
    const appSettings = getSettings();
    if (appSettings?.download.always_ask_path) {
      return (await open({ directory: true, title: $t("telegram.choose_folder") })) as string | null;
    }
    const defaultDir = appSettings?.download.default_output_dir ?? null;
    if (defaultDir) return defaultDir;
    return (await open({ directory: true, title: $t("telegram.choose_folder") })) as string | null;
  }

  async function downloadItem(item: TelegramMediaItem) {
    if (!selectedChat) return;
    if (activeTransferFor(item)) return;

    const outputDir = await resolveOutputDir();
    if (!outputDir) return;

    try {
      const result = await pluginInvoke<{ id: number; file_name: string }>("telegram", "telegram_download_media", {
        chatId: selectedChat.id,
        chatType: selectedChat.chat_type,
        chatTitle: selectedChat.title,
        messageId: item.message_id,
        fileName: item.file_name,
        fileSize: item.file_size,
        outputDir,
      });
      // Track through the shared store: progress/completion events enrich
      // this entry, and it survives leaving/returning to this chat.
      startTelegramTransfer({
        id: result.id,
        fileName: item.file_name,
        sizeBytes: item.file_size > 0 ? item.file_size : undefined,
        chatId: selectedChat.id,
        chatTitle: selectedChat.title,
        messageId: item.message_id,
      });
      showToast("info", $t("toast.download_started", { name: item.file_name }));
    } catch (e: any) {
      const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
      showToast("error", msg);
    }
  }

  async function downloadAll() {
    if (!selectedChat || isBatchActive || collectingAll) return;
    if (mediaTotal !== null && mediaTotal === 0) return;
    // "Download all" = the whole tab. Collect every page from the
    // exact index, showing counts only ("collecting… 100 of 135
    // found") — no percent over a growing denominator (round 8).
    collectingAll = true;
    collectingFound = 0;
    setTelegramCollecting({ found: 0, total: mediaTotal });
    const all: TelegramMediaItem[] = [];
    try {
      let page = 1;
      let totalPages = mediaTotalPages;
      while (page <= totalPages) {
        const result = await fetchMediaPage(page);
        totalPages = result.total_pages;
        mediaCounts = result.counts;
        mediaTotal = result.total_count;
        all.push(...(result.items as TelegramMediaItem[]));
        collectingFound = all.length;
        setTelegramCollecting({ found: all.length, total: result.total_count });
        page++;
      }
    } catch (e: any) {
      const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
      showToast("error", msg);
      collectingAll = false;
      setTelegramCollecting(null);
      return;
    }
    collectingAll = false;
    setTelegramCollecting(null);
    await startBatch(all);
  }

  async function downloadSelected() {
    if (!selectedChat || isBatchActive || selectedIds.size === 0) return;
    const chosen = sortedMediaItems.filter((m) => selectedIds.has(m.message_id));
    if (chosen.length === 0) return;
    await startBatch(chosen);
    clearSelection();
    selectionMode = false;
  }

  async function startBatch(source: TelegramMediaItem[]) {
    if (!selectedChat || isBatchActive || source.length === 0) return;

    const outputDir = await resolveOutputDir();
    if (!outputDir) return;

    const items = source.map((m) => ({
      message_id: m.message_id,
      file_name: m.file_name,
      file_size: m.file_size,
    }));

    batchTotal = items.length;
    batchDone = 0;
    batchStatus = new Map(
      items.map((item) => [item.message_id, { status: "waiting" as FileStatus, percent: 0 }])
    );

    try {
      const batchId = await pluginInvoke<number>("telegram", "telegram_download_batch", {
        chatId: selectedChat.id,
        chatType: selectedChat.chat_type,
        chatTitle: selectedChat.title,
        items,
        outputDir,
      });
      activeBatchId = batchId;
      // "Download all" goes through the same tracked path: the store
      // registers every file so per-file progress lands in the Transfers
      // panel for the whole batch, not just while this chat stays open.
      registerTelegramBatch(
        batchId,
        { chatId: selectedChat.id, chatTitle: selectedChat.title },
        items,
      );
    } catch (e: any) {
      const msg = typeof e === "string" ? e : e.message ?? $t("common.error");
      showToast("error", msg);
      batchStatus = new Map();
      batchTotal = 0;
    }
  }

  async function cancelBatch() {
    if (!activeBatchId) return;
    const batchId = activeBatchId;
    const ids: number[] = [];
    const telegramKeys: Record<number, string> = {};
    for (const tr of getTelegramTransfers()) {
      if (tr.batchId === batchId) {
        cancelTelegramTransferLocal(tr.key);
        ids.push(tr.genericId);
        telegramKeys[tr.genericId] = tr.key;
      }
    }
    try {
      await pluginInvoke("telegram", "telegram_cancel_batch", { batchId });
    } catch {}
    activeBatchId = null;
    // Same shared Undo bar as Downloads (round 8).
    showCancelUndo(ids, telegramKeys);
  }

  function getItemStatus(messageId: number): FileStatus | null {
    return batchStatus.get(messageId)?.status ?? null;
  }

  function getItemPercent(messageId: number): number {
    return batchStatus.get(messageId)?.percent ?? 0;
  }

  function thumbAcquire(): Promise<void> {
    if (thumbActive < THUMB_MAX_CONCURRENT) {
      thumbActive++;
      return Promise.resolve();
    }
    return new Promise((resolve) => {
      thumbQueue.push(() => {
        thumbActive++;
        resolve();
      });
    });
  }

  function thumbRelease() {
    thumbActive--;
    if (thumbQueue.length > 0) {
      thumbQueue.shift()!();
    }
  }

  let pendingThumbs: Array<[number, string]> = [];
  let pendingThumbFlushScheduled = false;

  function flushPendingThumbs() {
    pendingThumbFlushScheduled = false;
    if (pendingThumbs.length === 0) return;
    const next = new Map(thumbnails);
    for (const [id, t] of pendingThumbs) {
      next.set(id, t);
    }
    pendingThumbs = [];
    thumbnails = next;
  }

  function scheduleThumbFlush() {
    if (pendingThumbFlushScheduled) return;
    pendingThumbFlushScheduled = true;
    requestAnimationFrame(flushPendingThumbs);
  }

  async function getThumbnail(chatId: number, chatType: string, messageId: number): Promise<string | null> {
    if (thumbnails.has(messageId)) return thumbnails.get(messageId)!;

    const gen = thumbGeneration;
    await thumbAcquire();
    try {
      if (gen !== thumbGeneration) return null;
      if (thumbnails.has(messageId)) return thumbnails.get(messageId)!;

      const result = await pluginInvoke<string>("telegram", "telegram_get_thumbnail", { chatId, chatType, messageId });
      if (gen !== thumbGeneration) return null;

      pendingThumbs.push([messageId, result]);
      scheduleThumbFlush();
      return result;
    } catch {
      return null;
    } finally {
      thumbRelease();
    }
  }

  function resetThumbnails() {
    thumbnails = new Map();
    thumbGeneration++;
    thumbQueue.length = 0;
  }

  const CHAT_PHOTO_MAX_CONCURRENT = 4;
  let chatPhotoActive = 0;
  const chatPhotoQueue: (() => void)[] = [];
  let pendingPhotos: Array<[number, string]> = [];
  let pendingPhotoFlushScheduled = false;

  function chatPhotoAcquire(): Promise<void> {
    if (chatPhotoActive < CHAT_PHOTO_MAX_CONCURRENT) {
      chatPhotoActive++;
      return Promise.resolve();
    }
    return new Promise((resolve) => {
      chatPhotoQueue.push(() => {
        chatPhotoActive++;
        resolve();
      });
    });
  }

  function chatPhotoRelease() {
    chatPhotoActive--;
    if (chatPhotoQueue.length > 0) {
      chatPhotoQueue.shift()!();
    }
  }

  function flushPendingPhotos() {
    pendingPhotoFlushScheduled = false;
    if (pendingPhotos.length === 0) return;
    const next = new Map(chatPhotos);
    for (const [id, photo] of pendingPhotos) {
      next.set(id, photo);
    }
    pendingPhotos = [];
    chatPhotos = next;
  }

  function schedulePhotoFlush() {
    if (pendingPhotoFlushScheduled) return;
    pendingPhotoFlushScheduled = true;
    requestAnimationFrame(flushPendingPhotos);
  }

  async function getChatPhoto(chatId: number, chatType: string) {
    if (chatPhotos.has(chatId)) return;
    await chatPhotoAcquire();
    try {
      if (chatPhotos.has(chatId)) return;
      const result = await pluginInvoke<string>("telegram", "telegram_get_chat_photo", { chatId, chatType });
      pendingPhotos.push([chatId, result]);
      schedulePhotoFlush();
    } catch {
    } finally {
      chatPhotoRelease();
    }
  }

  function observeChatPhoto(node: HTMLElement, params: { chatId: number; chatType: string }) {
    if (chatPhotos.has(params.chatId)) return;

    const observer = new IntersectionObserver(
      (entries) => {
        if (entries[0].isIntersecting) {
          observer.disconnect();
          getChatPhoto(params.chatId, params.chatType);
        }
      },
      { rootMargin: "200px" }
    );
    observer.observe(node);

    return {
      destroy() {
        observer.disconnect();
      },
    };
  }

  function observeThumbnail(node: HTMLElement, params: { messageId: number; mediaType: string }) {
    if (!selectedChat) return;
    if (params.mediaType !== "photo" && params.mediaType !== "video") return;
    if (thumbnails.has(params.messageId)) return;

    const chatId = selectedChat.id;
    const chatType = selectedChat.chat_type;

    const observer = new IntersectionObserver(
      (entries) => {
        if (entries[0].isIntersecting) {
          observer.disconnect();
          getThumbnail(chatId, chatType, params.messageId);
        }
      },
      { rootMargin: "200px" }
    );
    observer.observe(node);

    return {
      destroy() {
        observer.disconnect();
      },
    };
  }
</script>

{#if pluginStatus === "checking_plugin"}
  <div class="plugin-guard"><span class="spinner"></span></div>
{:else if pluginStatus === "not-installed"}
  <div class="plugin-guard">
    <svg viewBox="0 0 24 24" width="48" height="48" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
      <path d="M21 5L2 12.5l7 1M21 5l-5.5 15-4.5-7.5M21 5L9 13.5" />
    </svg>
    <h2>{$t("marketplace.plugin_not_installed")}</h2>
    <p>{$t("marketplace.plugin_install_hint")}</p>
    <a href="/marketplace" class="guard-link">{$t("marketplace.go_to_marketplace")}</a>
  </div>
{:else if pluginStatus === "needs-restart"}
  <div class="plugin-guard">
    <h2>{$t("marketplace.restart_required")}</h2>
    <p>{$t("marketplace.plugin_restart_hint")}</p>
  </div>
{:else if pluginStatus === "incompatible"}
  <div class="plugin-guard">
    <h2>{$t("marketplace.plugin_incompatible_title")}</h2>
    <p>{$t("marketplace.plugin_incompatible_hint")}</p>
    <a href="/marketplace" class="guard-link">{$t("marketplace.go_to_marketplace")}</a>
    {#if loadError}
      <p class="guard-detail"><code>{loadError.message}</code></p>
    {/if}
  </div>
{:else if pluginStatus === "load-failed"}
  <div class="plugin-guard">
    <h2>{$t("marketplace.plugin_load_failed_title")}</h2>
    <p>{$t("marketplace.plugin_load_failed_hint")}</p>
    <a href="/marketplace" class="guard-link">{$t("marketplace.go_to_marketplace")}</a>
    {#if loadError}
      <p class="guard-detail"><code>{loadError.message}</code></p>
    {/if}
  </div>
{:else}
{#if view === "checking"}
  <div class="page-center">
    <span class="spinner"></span>
    <span class="spinner-text">{$t("telegram.checking_session")}</span>
  </div>
{:else if view === "qr"}
  <div class="page-center">
    <div class="login-card">
      <div class="telegram-hero-wrap">
        <img src="/telegram/hero.png" alt="" class="telegram-hero-img" width="130" height="90" />
      </div>
      <h2>{$t("telegram.title")} <ContextHint text={$t('hints.telegram')} dismissKey="telegram" /></h2>

      {#if qrLoading}
        <div class="qr-placeholder">
          <span class="spinner"></span>
          <span class="spinner-text">{$t("telegram.qr_loading")}</span>
        </div>
      {:else if qrError}
        <div class="qr-placeholder">
          <p class="error-msg">{qrError}</p>
          <button class="button" onclick={startQrLogin}>{$t("common.retry")}</button>
        </div>
      {:else if qrSvg}
        <div class="qr-container">
          {@html qrSvg}
        </div>
      {/if}

      <div class="qr-text">
        <h3>{$t("telegram.qr_title")}</h3>
        <p class="qr-instruction">{$t("telegram.qr_instruction")}</p>
      </div>

      <div class="or-divider">
        <span class="separator-line"></span>
        <span class="separator-text">{$t("telegram.or_separator")}</span>
        <span class="separator-line"></span>
      </div>

      <button class="button use-phone-btn" onclick={switchToPhone}>
        {$t("telegram.use_phone")}
      </button>
    </div>
  </div>
{:else if view === "phone"}
  <div class="page-center">
    <div class="login-card">
      <div class="telegram-hero-wrap">
        <img src="/telegram/hero.png" alt="" class="telegram-hero-img" width="130" height="90" />
      </div>
      <h2>{$t("telegram.title")}</h2>
      <form class="form" onsubmit={(e) => { e.preventDefault(); handleSendCode(); }}>
        <label class="field">
          <span class="field-label">{$t("telegram.phone_label")}</span>
          <input
            type="tel"
            placeholder={$t("telegram.phone_placeholder")}
            bind:value={phone}
            class="input"
            disabled={loading}
            required
          />
          <span class="field-hint">{$t("telegram.phone_hint")}</span>
        </label>
        {#if error}
          <p class="error-msg">{error}</p>
        {/if}
        <button type="submit" class="button" disabled={loading || !phone.trim()}>
          {loading ? $t("telegram.sending_code") : $t("telegram.send_code")}
        </button>
      </form>
      <button class="button back-to-qr-btn" onclick={switchToQr}>
        {$t("telegram.back_to_qr")}
      </button>
    </div>
  </div>
{:else if view === "code"}
  <div class="page-center">
    <div class="login-card">
      <h2>{$t("telegram.title")}</h2>
      <form class="form" onsubmit={(e) => { e.preventDefault(); handleVerifyCode(); }}>
        <label class="field">
          <span class="field-label">{$t("telegram.code_label")}</span>
          <input
            type="text"
            inputmode="numeric"
            placeholder={$t("telegram.code_placeholder")}
            bind:value={code}
            class="input"
            disabled={loading}
            required
          />
          <span class="field-hint">{$t("telegram.code_hint")}</span>
        </label>
        {#if error}
          <p class="error-msg">{error}</p>
        {/if}
        <button type="submit" class="button" disabled={loading || !code.trim()}>
          {loading ? $t("telegram.verifying") : $t("telegram.verify")}
        </button>
      </form>
    </div>
  </div>
{:else if view === "password"}
  <div class="page-center">
    <div class="login-card">
      <h2>{$t("telegram.title")}</h2>
      <form class="form" onsubmit={(e) => { e.preventDefault(); handleVerifyPassword(); }}>
        <label class="field">
          <span class="field-label">{$t("telegram.password_label")}</span>
          <input
            type="password"
            placeholder={$t("telegram.password_placeholder")}
            bind:value={password}
            class="input"
            disabled={loading}
            required
          />
          {#if passwordHint}
            <span class="field-hint">{$t("telegram.password_hint", { hint: passwordHint })}</span>
          {/if}
        </label>
        {#if error}
          <p class="error-msg">{error}</p>
        {/if}
        <button type="submit" class="button" disabled={loading || !password}>
          {loading ? $t("telegram.password_verifying") : $t("telegram.password_submit")}
        </button>
      </form>
    </div>
  </div>
{:else if view === "chats"}
  <div class="page-logged">
    {#if sessionBroken}
      <div class="session-broken-banner" role="alert">
        <div class="session-broken-text">
          <strong>{$t("telegram.session_relogin_title")}</strong>
          <span>{$t("telegram.session_relogin_body")}</span>
        </div>
        <button class="button session-relogin-btn" onclick={reloginTelegram}>
          {$t("telegram.login")}
        </button>
      </div>
    {/if}
    {#if undoBar}
      <div class="undo-bar" role="status">
        <span>{$t("downloads.cancelled_count", { count: undoBar.count })}</span>
        <button type="button" class="button" onclick={() => void performCancelUndo()}>
          {$t("downloads.undo")}
        </button>
        <button type="button" class="button" aria-label={$t("downloads.cancel_all_keep")} onclick={dismissCancelUndo}>×</button>
      </div>
    {/if}

    <div class="session-bar">
      <span class="session-info">
        {$t("telegram.logged_as", { phone: sessionPhone || "\u2014" })}
      </span>
      <div class="session-actions">
        <label class="concurrency-control" title={$t("telegram.concurrency_main_note")}>
          <span>{$t("settings.advanced.max_concurrent_downloads")}</span>
          <input
            type="number"
            min="1"
            max="10"
            step="1"
            value={concurrentDownloads}
            onchange={changeConcurrentDownloads}
            aria-label={$t("settings.advanced.max_concurrent_downloads")}
          />
        </label>
        <TelegramSyncIndicator />
        <button
          class="button account-btn"
          onclick={() => (accountPanelOpen = true)}
          aria-label={$t("telegram.nav.manage_accounts")}
          title={$t("telegram.nav.manage_accounts")}
        >
          <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
            <path d="M20 21v-2a4 4 0 00-4-4H8a4 4 0 00-4 4v2" />
            <circle cx="12" cy="7" r="4" />
          </svg>
        </button>
        <button
          class="button"
          onclick={() => (cloneWizardOpen = true)}
          aria-label={$t("telegram.nav.clone_channels")}
          title={$t("telegram.nav.clone_channels")}
        >
          <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
            <rect x="9" y="9" width="13" height="13" rx="2" />
            <path d="M5 15H4a2 2 0 01-2-2V4a2 2 0 012-2h9a2 2 0 012 2v1" />
          </svg>
        </button>
        <button
          class="button transfers-btn"
          onclick={() => (transferPanelOpen = true)}
          aria-label={$t("telegram.nav.transfers")}
          title={$t("telegram.nav.transfers")}
        >
          <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
            <path d="M12 5v14M19 12l-7 7-7-7" />
          </svg>
          {#if transferBadgeCount > 0}
            <span class="transfers-badge">{transferBadgeCount}</span>
          {/if}
        </button>
        <button
          class="button"
          onclick={() => (globalSearchOpen = true)}
          aria-label={$t("telegram.nav.global_search")}
          title={$t("telegram.nav.global_search_tip")}
        >
          <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
            <circle cx="11" cy="11" r="8" />
            <line x1="21" y1="21" x2="16.65" y2="16.65" />
          </svg>
        </button>
        <button
          class="button"
          onclick={() => (perfPanelOpen = true)}
          aria-label={$t("telegram.nav.perf_settings")}
          title={$t("telegram.nav.perf_settings_tip")}
        >
          <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
            <circle cx="12" cy="12" r="3" />
            <path d="M19.4 15a1.65 1.65 0 00.33 1.82l.06.06a2 2 0 11-2.83 2.83l-.06-.06a1.65 1.65 0 00-1.82-.33 1.65 1.65 0 00-1 1.51V21a2 2 0 11-4 0v-.09a1.65 1.65 0 00-1-1.51 1.65 1.65 0 00-1.82.33l-.06.06a2 2 0 11-2.83-2.83l.06-.06a1.65 1.65 0 00.33-1.82 1.65 1.65 0 00-1.51-1H3a2 2 0 110-4h.09a1.65 1.65 0 001.51-1 1.65 1.65 0 00-.33-1.82l-.06-.06a2 2 0 112.83-2.83l.06.06a1.65 1.65 0 001.82.33h0a1.65 1.65 0 001-1.51V3a2 2 0 114 0v.09a1.65 1.65 0 001 1.51h0a1.65 1.65 0 001.82-.33l.06-.06a2 2 0 112.83 2.83l-.06.06a1.65 1.65 0 00-.33 1.82v0a1.65 1.65 0 001.51 1H21a2 2 0 110 4h-.09a1.65 1.65 0 00-1.51 1z" />
          </svg>
        </button>
        <button
          class="button"
          onclick={loadChats}
          disabled={loadingChats}
          aria-label={$t("telegram.nav.refresh_chats")}
          title={$t("telegram.nav.refresh_chats")}
        >
          <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class:spinning={loadingChats}>
            <path d="M21 2v6h-6" />
            <path d="M3 12a9 9 0 0115-6.7L21 8" />
            <path d="M3 22v-6h6" />
            <path d="M21 12a9 9 0 01-15 6.7L3 16" />
          </svg>
        </button>
        <button class="button" onclick={handleLogout}>{$t("telegram.logout")}</button>
      </div>
    </div>

    {#if loadingChats}
      <div class="spinner-section">
        <span class="spinner"></span>
        <span class="spinner-text">{$t("telegram.loading_chats")}</span>
      </div>
    {:else if chatsError}
      <div class="error-section">
        <p class="error-msg">{chatsError}</p>
        <button class="button" onclick={loadChats}>{$t("common.retry")}</button>
      </div>
    {:else if chats.length === 0}
      <p class="empty-text">{$t("telegram.no_chats")}</p>
    {:else}
      <div class="chats-header">
        <h2>{$t("telegram.chats_title")}</h2>
        <span class="subtext">
          {chats.length === 1
            ? $t("telegram.chat_count_one", { count: chats.length })
            : $t("telegram.chat_count", { count: chats.length })}
        </span>
      </div>

      <div class="view-mode-row">
        <div class="view-tabs" role="tablist">
          <button
            type="button"
            class="view-tab"
            class:active={chatViewMode === "all"}
            role="tab"
            aria-selected={chatViewMode === "all"}
            onclick={() => setChatViewMode("all")}
          >
            {$t("telegram.nav.tab_all")}
          </button>
          <button
            type="button"
            class="view-tab"
            class:active={chatViewMode === "drive"}
            role="tab"
            aria-selected={chatViewMode === "drive"}
            onclick={() => setChatViewMode("drive")}
          >
            {$t("telegram.nav.tab_drive")}
            <span class="view-tab-count">{chats.filter((c) => isLibregetFolder(c as any)).length}</span>
          </button>
        </div>
        {#if chatViewMode === "drive"}
          <button type="button" class="button create-folder-btn" onclick={() => (createFolderOpen = true)}>
            <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
              <path d="M12 5v14M5 12h14" />
            </svg>
            {$t("telegram.nav.new_folder")}
          </button>
        {/if}
      </div>

      <input
        type="text"
        class="input search-input"
        placeholder={chatViewMode === "drive" ? $t("telegram.nav.search_folders_placeholder") : $t("telegram.nav.search_chats_placeholder")}
        bind:value={chatSearch}
      />

      {#if chatViewMode === "drive" && filteredChats.length === 0 && !chatSearch.trim()}
        <div class="drive-empty">
          <strong>{$t("telegram.drive_empty_title")}</strong>
          <p>{$t("telegram.drive_empty_body")}</p>
        </div>
      {/if}
      <div class="chats-list">
        {#each filteredChats as chat (chat.id)}
          <div class="chat-row">
            <button class="chat-item button" onclick={() => selectChat(chat)}>
              <div class="chat-avatar" class:has-photo={chatPhotos.get(chat.id)} use:observeChatPhoto={{ chatId: chat.id, chatType: chat.chat_type }}>
                {#if chatPhotos.get(chat.id)}
                  <img
                    src="data:image/jpeg;base64,{chatPhotos.get(chat.id)}"
                    alt=""
                    class="chat-photo-img"
                  />
                {:else}
                  {chat.title.charAt(0).toUpperCase()}
                {/if}
              </div>
              <div class="chat-info">
                <span class="chat-title">{chat.title}</span>
                <span class="chat-type">{chatTypeLabel(chat.chat_type)}</span>
              </div>
              <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" class="chat-arrow">
                <path d="M9 6l6 6-6 6" />
              </svg>
            </button>
            <button
              type="button"
              class="chat-info-btn"
              onclick={(e) => openDrawer(chat, e)}
              aria-label={$t("telegram.nav.manage_chat", { title: chat.title }) as string}
              title={$t("telegram.nav.manage") as string}
            >
              <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                <circle cx="12" cy="5" r="1.5" />
                <circle cx="12" cy="12" r="1.5" />
                <circle cx="12" cy="19" r="1.5" />
              </svg>
            </button>
          </div>
        {/each}
      </div>
    {/if}
  </div>
{:else if view === "media" && selectedChat}
  <div class="page-logged">
    {#if sessionBroken}
      <div class="session-broken-banner" role="alert">
        <div class="session-broken-text">
          <strong>{$t("telegram.session_relogin_title")}</strong>
          <span>{$t("telegram.session_relogin_body")}</span>
        </div>
        <button class="button session-relogin-btn" onclick={reloginTelegram}>
          {$t("telegram.login")}
        </button>
      </div>
    {/if}
    <div class="session-bar">
      <button class="button back-btn" onclick={backToChats}>
        <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <path d="M15 18l-6-6 6-6" />
        </svg>
        {$t("telegram.back_to_chats")}
      </button>
      <span class="session-info">{selectedChat.title}</span>
      <button
        type="button"
        class="button manage-btn"
        onclick={(e) => openDrawer(selectedChat!, e)}
        aria-label={$t("telegram.nav.manage_channel") as string}
      >
        <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <circle cx="12" cy="5" r="1.5" />
          <circle cx="12" cy="12" r="1.5" />
          <circle cx="12" cy="19" r="1.5" />
        </svg>
        {$t("telegram.nav.manage")}
      </button>
    </div>

    {#if undoBar}
      <div class="undo-bar" role="status">
        <span>{$t("downloads.cancelled_count", { count: undoBar.count })}</span>
        <button type="button" class="button" onclick={() => void performCancelUndo()}>
          {$t("downloads.undo")}
        </button>
        <button type="button" class="button" aria-label={$t("downloads.cancel_all_keep")} onclick={dismissCancelUndo}>×</button>
      </div>
    {/if}

    <div class="filters">
      {#each [
        { key: "all", label: $t("telegram.filter_all") },
        { key: "photo", label: $t("telegram.filter_photo") },
        { key: "video", label: $t("telegram.filter_video") },
        { key: "document", label: $t("telegram.filter_document") },
        { key: "audio", label: $t("telegram.filter_audio") },
      ] as f}
        <button
          class="button filter-btn"
          class:active={mediaFilter === f.key}
          onclick={() => changeFilter(f.key)}
          disabled={isBatchActive}
        >
          {f.label}
          {#if tabCount(f.key) !== null}
            <span class="filter-count">{tabCount(f.key)}</span>
          {/if}
        </button>
      {/each}
    </div>

    <input
      type="text"
      class="input search-input"
      placeholder={$t("telegram.search_files")}
      bind:value={mediaSearch}
      bind:this={searchInputRef}
      oninput={handleSearchInput}
      disabled={isBatchActive}
    />

    {#if loadingMedia}
      <div class="spinner-section">
        <span class="spinner"></span>
        <span class="spinner-text">
          {#if scanProgress && scanProgress.total_estimate !== null}
            {$t("telegram.counting_media", { scanned: scanProgress.scanned, total: scanProgress.total_estimate, found: scanProgress.found })}
          {:else if scanProgress}
            {$t("telegram.counting_media_no_total", { scanned: scanProgress.scanned, found: scanProgress.found })}
          {:else}
            {isSearching ? $t("telegram.searching") : $t("telegram.loading_media")}
          {/if}
        </span>
      </div>
    {:else if mediaError}
      <div class="error-section">
        <p class="error-msg">{mediaError}</p>
        <button class="button" onclick={loadMedia}>{$t("common.retry")}</button>
      </div>
    {:else if mediaItems.length === 0}
      <p class="empty-text">{$t("telegram.no_media")}</p>
    {:else}
      <div class="media-header">
        <span class="subtext">
          {$t("telegram.file_count", { count: mediaTotal ?? mediaItems.length })}
          · {$t("telegram.pager_page_of", { page: mediaPage, total: mediaTotalPages })}
        </span>
        <div class="media-header-actions">
          <div class="sort-control" role="group" aria-label={$t("study.library.telegram.sort_label")}>
            <span>{$t("study.library.telegram.sort_label")}</span>
            {#each [
              { key: "date" as TelegramSortKey, label: $t("telegram.sort_date") },
              { key: "name" as TelegramSortKey, label: $t("study.library.telegram.sort_name") },
              { key: "size" as TelegramSortKey, label: $t("study.library.telegram.sort_size") },
            ] as opt}
              <button
                type="button"
                class="button sort-toggle-btn"
                class:active={mediaSort.key === opt.key}
                aria-pressed={mediaSort.key === opt.key}
                title={$t("telegram.sort_toggle_hint")}
                onclick={() => setMediaSortKey(opt.key)}
                disabled={isBatchActive}
              >
                {opt.label}{sortDirectionArrow(mediaSort, opt.key) ? ` ${sortDirectionArrow(mediaSort, opt.key)}` : ""}
              </button>
            {/each}
          </div>
          <button
            type="button"
            class="button select-toggle-btn"
            class:active={selectionMode}
            onclick={toggleSelectionMode}
            aria-pressed={selectionMode}
            disabled={isBatchActive}
          >
            ☑ {$t("study.library.telegram.select_mode")}
          </button>
          {#if isBatchActive}
            <button class="button batch-cancel-btn" onclick={cancelBatch}>
              {$t("telegram.cancel_batch")}
            </button>
          {:else}
            <button
              class="button batch-download-btn"
              onclick={downloadAll}
              disabled={(mediaTotal ?? mediaItems.length) === 0 || collectingAll}
            >
              {collectingAll
                ? mediaTotal !== null
                  ? $t("telegram.collecting_media", { found: collectingFound, total: mediaTotal })
                  : $t("telegram.collecting_media_no_total", { found: collectingFound })
                : $t("telegram.download_all")}
            </button>
          {/if}
        </div>
      </div>

      {#if selectionMode || selectedIds.size > 0}
        <div class="selection-bar" role="region" aria-label="bulk actions">
          <span class="selection-count">
            {$t("study.library.telegram.selected", { n: selectedIds.size })}
          </span>
          <button type="button" class="button" onclick={selectAllVisible} disabled={isBatchActive}>
            {$t("study.library.telegram.select_all_visible")}
          </button>
          <button
            type="button"
            class="button selection-download-btn"
            onclick={downloadSelected}
            disabled={isBatchActive || selectedIds.size === 0}
          >
            ↓ {$t("study.library.telegram.bulk_download")}
          </button>
          <button
            type="button"
            class="button"
            onclick={() => { clearSelection(); selectionMode = false; }}
            aria-label={$t("study.library.telegram.clear_selection")}
          >
            ✕
          </button>
        </div>
      {/if}

      {#if batchTotal > 0}
        <div class="batch-progress-section">
          <div class="batch-progress-bar-outer">
            <div
              class="batch-progress-bar-inner"
              style:width="{batchPercent}%"
            ></div>
          </div>
          <span class="subtext">
            {$t("telegram.batch_progress", { done: batchDone, total: batchTotal })}
          </span>
        </div>
      {/if}

      {#snippet pager()}
        {#if mediaTotalPages > 1}
          <nav class="pager" aria-label={$t("telegram.pager_page_of", { page: mediaPage, total: mediaTotalPages })}>
            <button type="button" class="button pager-btn" disabled={mediaPage <= 1 || loadingMedia} onclick={() => goToPage(1)}>{$t("telegram.pager_first")}</button>
            <button type="button" class="button pager-btn" disabled={mediaPage <= 1 || loadingMedia} onclick={() => goToPage(mediaPage - 1)}>{$t("telegram.pager_previous")}</button>
            {#each pagerEntries(mediaPage, mediaTotalPages) as entry, i (i)}
              {#if entry === "ellipsis"}
                <span class="pager-ellipsis" aria-hidden="true">…</span>
              {:else}
                <button
                  type="button"
                  class="button pager-btn pager-num"
                  class:active={entry === mediaPage}
                  aria-current={entry === mediaPage ? "page" : undefined}
                  disabled={loadingMedia}
                  onclick={() => goToPage(entry)}
                >{entry}</button>
              {/if}
            {/each}
            <button type="button" class="button pager-btn" disabled={mediaPage >= mediaTotalPages || loadingMedia} onclick={() => goToPage(mediaPage + 1)}>{$t("telegram.pager_next")}</button>
            <button type="button" class="button pager-btn" disabled={mediaPage >= mediaTotalPages || loadingMedia} onclick={() => goToPage(mediaTotalPages)}>{$t("telegram.pager_last")}</button>
            <span class="pager-of">{$t("telegram.pager_page_of", { page: mediaPage, total: mediaTotalPages })}</span>
            <label class="pager-goto">
              <span>{$t("telegram.pager_go_to_page")}</span>
              <input
                type="number"
                min="1"
                max={mediaTotalPages}
                class="input pager-input"
                bind:value={pageInput}
                onkeydown={(e) => { if (e.key === "Enter") goToTypedPage(); }}
                aria-label={$t("telegram.pager_go_to_page")}
              />
              <button type="button" class="button pager-btn" onclick={goToTypedPage}>{$t("telegram.pager_go")}</button>
            </label>
          </nav>
        {/if}
      {/snippet}
      {@render pager()}

      <div class="media-list" bind:this={mediaListEl} onscroll={onMediaListScroll}>
        {#each sortedMediaItems as item, idx (item.message_id)}
          {@const itemStatus = getItemStatus(item.message_id)}
          {@const itemPercent = getItemPercent(item.message_id)}
          <div
            class="media-item"
            class:selected={selectedIds.has(item.message_id)}
            role={selectionMode ? "button" : undefined}
            onclick={(ev) => { if (selectionMode || ev.ctrlKey || ev.metaKey || ev.shiftKey) toggleSelect(item, idx, ev); }}
            use:observeThumbnail={{ messageId: item.message_id, mediaType: item.media_type }}
          >
            {#if selectionMode}
              <input
                type="checkbox"
                class="media-select-checkbox"
                checked={selectedIds.has(item.message_id)}
                onclick={(ev) => ev.stopPropagation()}
                onchange={() => toggleSelect(item, idx, new MouseEvent("click"))}
                aria-label={item.file_name}
              />
            {/if}
            <div class="media-icon" class:has-thumb={(item.media_type === "photo" || item.media_type === "video") && thumbnails.get(item.message_id)}>
              {#if (item.media_type === "photo" || item.media_type === "video") && thumbnails.get(item.message_id)}
                <img
                  src="data:image/jpeg;base64,{thumbnails.get(item.message_id)}"
                  alt=""
                  class="thumb-img"
                />
              {:else}
                <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
                  {#if item.media_type === "photo"}
                    <rect x="3" y="3" width="18" height="18" rx="2" />
                    <circle cx="8.5" cy="8.5" r="1.5" />
                    <path d="M21 15l-5-5L5 21" />
                  {:else if item.media_type === "video"}
                    <rect x="2" y="5" width="20" height="14" rx="2" />
                    <path d="M10 9l5 3-5 3z" fill="currentColor" stroke="none" />
                  {:else if item.media_type === "audio"}
                    <path d="M9 18V5l12-2v13" />
                    <circle cx="6" cy="18" r="3" />
                    <circle cx="18" cy="16" r="3" />
                  {:else}
                    <path d="M14 2H6a2 2 0 00-2 2v16a2 2 0 002 2h12a2 2 0 002-2V8z" />
                    <path d="M14 2v6h6" />
                  {/if}
                </svg>
              {/if}
            </div>
            <div class="media-info">
              <span class="media-name">{item.file_name}</span>
              <span class="media-meta">
                {formatSize(item.file_size)} &middot; {formatDate(item.date)}
                {#if itemStatus === "downloading"}
                  &middot; {Math.round(itemPercent)}%
                {:else if itemStatus === "done"}
                  &middot; {$t("telegram.downloaded")}
                {:else if itemStatus === "skipped"}
                  &middot; {$t("telegram.status_skipped")}
                {:else if itemStatus === "error"}
                  &middot; {$t("telegram.status_error")}
                {:else if itemStatus === "waiting"}
                  &middot; {$t("telegram.status_waiting")}
                {/if}
              </span>
            </div>
            {#if itemStatus === "downloading"}
              <span class="media-status-icon downloading">
                <span class="spinner small"></span>
              </span>
            {:else if itemStatus === "done"}
              <span class="media-status-icon done">
                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="var(--green)" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round">
                  <path d="M20 6L9 17l-5-5" />
                </svg>
              </span>
            {:else if itemStatus === "skipped"}
              <span class="media-status-icon skipped">
                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="var(--gray)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                  <path d="M13 17l5-5-5-5" />
                  <path d="M6 17l5-5-5-5" />
                </svg>
              </span>
            {:else if itemStatus === "error"}
              <span class="media-status-icon error-icon">
                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="var(--red)" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round">
                  <path d="M18 6L6 18" />
                  <path d="M6 6l12 12" />
                </svg>
              </span>
            {:else if itemStatus === "waiting"}
              <span class="media-status-icon waiting">
                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="var(--gray)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                  <circle cx="12" cy="12" r="10" />
                  <path d="M12 6v6l4 2" />
                </svg>
              </span>
            {:else}
              {@const dlTransfer = activeTransferFor(item)}
              <button
                class="button media-download-btn"
                disabled={!!dlTransfer || isBatchActive}
                onclick={() => downloadItem(item)}
              >
                {#if dlTransfer}
                  {dlTransfer.percent > 0 ? `${Math.round(dlTransfer.percent)}%` : $t("telegram.downloading")}
                {:else}
                  {$t("telegram.download_btn")}
                {/if}
              </button>
            {/if}
          </div>
        {/each}
      </div>

      {@render pager()}
    {/if}
  </div>
{/if}
{/if}

<TelegramChannelDrawer
  bind:open={drawerOpen}
  chat={drawerChat}
  photo={drawerChat ? chatPhotos.get(drawerChat.id) : undefined}
  onChatRemoved={onChatRemoved}
/>

<TelegramPerfPanel bind:open={perfPanelOpen} />

<TelegramGlobalSearchModal
  bind:open={globalSearchOpen}
  onPickResult={onGlobalSearchPick}
/>

<TelegramTransferPanel
  bind:open={transferPanelOpen}
  items={transferItems}
  counts={transferCounts}
  onClearHistory={clearTransferHistory}
  onPause={pauseTransfer}
  onResume={resumeTransfer}
  onPauseAll={pauseAllTransfers}
  onResumeAll={resumeAllTransfers}
  onCancelAll={cancelAllTransfers}
/>

<TelegramCloneWizard bind:open={cloneWizardOpen} chats={chats} />

<TelegramAccountPanel bind:open={accountPanelOpen} sessionPhone={sessionPhone} />

{#if createFolderOpen}
  <div
    class="create-folder-overlay"
    role="presentation"
    onclick={(e) => { if (e.target === e.currentTarget && !createFolderBusy) createFolderOpen = false; }}
    onkeydown={(e) => { if (e.key === "Escape" && !createFolderBusy) createFolderOpen = false; }}
  >
    <div class="create-folder-dialog" role="dialog" aria-modal="true">
      <h3>{$t("telegram.nav.new_folder_modal_title")}</h3>
      <p class="dialog-hint">{$t("telegram.nav.new_folder_modal_desc")}</p>
      <form onsubmit={(e) => { e.preventDefault(); commitCreateFolder(); }}>
        <input
          type="text"
          class="input"
          placeholder={$t("telegram.nav.folder_name_placeholder")}
          bind:value={createFolderName}
          disabled={createFolderBusy}
          autofocus
          required
        />
        {#if createFolderError}
          <p class="dialog-error">{createFolderError}</p>
        {/if}
        <div class="dialog-actions">
          <button type="button" class="button" onclick={() => (createFolderOpen = false)} disabled={createFolderBusy}>{$t("common.cancel")}</button>
          <button type="submit" class="button primary" disabled={createFolderBusy || !createFolderName.trim()}>
            {createFolderBusy ? $t("telegram.nav.creating") : $t("telegram.nav.create_btn")}
          </button>
        </div>
      </form>
    </div>
  </div>
{/if}

<style>
  .plugin-guard { display: flex; flex-direction: column; align-items: center; justify-content: center; min-height: calc(100vh - 140px); gap: calc(var(--padding) * 1.5); text-align: center; color: var(--gray); }
  .plugin-guard h2 { font-size: 18px; color: var(--secondary); }
  .plugin-guard p { font-size: 14px; max-width: 300px; }
  .guard-link { padding: 10px 24px; font-size: 14px; font-weight: 500; background: var(--cta); color: var(--on-cta); border-radius: var(--border-radius); text-decoration: none; }
  .guard-detail { font-size: 12px; color: var(--tertiary); max-width: 480px; margin-top: calc(var(--padding) * 0.5); }
  .guard-detail code { font-family: var(--font-mono, ui-monospace, monospace); font-size: 11px; word-break: break-word; background: var(--surface); padding: 2px 6px; border-radius: 4px; }

  .page-center {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    min-height: calc(100vh - 140px);
    gap: var(--padding);
  }

  .page-logged {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: calc(var(--padding) * 1.5);
    padding: calc(var(--padding) * 1.5);
    width: 100%;
  }

  .page-logged > :global(*) {
    width: 100%;
    max-width: 800px;
  }

  .session-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: calc(var(--padding) / 2);
  }

  .session-info {
    font-size: var(--text-sm);
    font-weight: 500;
    color: var(--gray);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    flex: 1 1 auto;
    min-width: 0;
  }

  .session-actions {
    display: flex;
    gap: calc(var(--padding) / 2);
    flex-wrap: wrap;
  }

  .session-bar :global(.button) {
    padding: calc(var(--padding) / 2) var(--padding);
    font-size: var(--text-sm);
  }

  .spinning {
    animation: spin 0.6s linear infinite;
  }

  .back-btn {
    display: flex;
    align-items: center;
    gap: calc(var(--padding) / 2);
  }

  .login-card {
    width: 100%;
    max-width: 400px;
    background: var(--button-elevated);
    border-radius: var(--border-radius);
    padding: calc(var(--padding) * 2);
    display: flex;
    flex-direction: column;
    gap: calc(var(--padding) * 1.5);
  }

  .login-card h2 {
    margin-block: 0;
  }

  .telegram-hero-wrap {
    display: flex;
    justify-content: center;
    align-items: center;
    margin-bottom: calc(var(--padding) * -0.5);
  }

  .telegram-hero-img {
    width: 130px;
    height: auto;
    object-fit: contain;
    filter: drop-shadow(0 4px 10px rgba(0, 0, 0, 0.12));
  }

  .qr-container {
    display: flex;
    justify-content: center;
    align-items: center;
    background: #ffffff;
    border-radius: var(--border-radius);
    padding: var(--padding);
  }

  .qr-container :global(svg) {
    width: 200px;
    height: 200px;
    display: block;
  }

  .qr-placeholder {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--padding);
    min-height: 200px;
  }

  .qr-text {
    display: flex;
    flex-direction: column;
    gap: calc(var(--padding) / 2);
    text-align: center;
  }

  .qr-text h3 {
    margin-block: 0;
  }

  .qr-instruction {
    font-size: var(--text-sm);
    font-weight: 500;
    color: var(--gray);
    line-height: 1.6;
  }

  .or-divider {
    display: flex;
    align-items: center;
    gap: var(--padding);
  }

  .separator-line {
    flex: 1;
    height: 1px;
    background: var(--input-border);
  }

  .separator-text {
    font-size: var(--text-sm);
    font-weight: 500;
    color: var(--gray);
  }

  .use-phone-btn,
  .back-to-qr-btn {
    width: 100%;
    text-align: center;
    justify-content: center;
  }

  .form {
    display: flex;
    flex-direction: column;
    gap: var(--padding);
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: calc(var(--padding) / 2);
  }

  .field-label {
    font-size: var(--text-sm);
    font-weight: 500;
    color: var(--gray);
  }

  .field-hint {
    font-size: 11px;
    font-weight: 500;
    color: var(--gray);
    opacity: 0.7;
  }

  .input {
    width: 100%;
    padding: var(--padding);
    font-size: var(--text-base);
    background: var(--button);
    border-radius: var(--border-radius);
    color: var(--secondary);
    border: none;
  }

  .input::placeholder {
    color: var(--gray);
  }

  .input:focus-visible {
    border-color: var(--secondary);
    outline: none;
  }

  .input:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .search-input {
    max-width: 800px;
  }

  .error-msg {
    color: var(--red);
    font-size: var(--text-sm);
    font-weight: 500;
  }

  .spinner-section {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--padding);
    padding: calc(var(--padding) * 4) 0;
  }

  .spinner {
    width: 24px;
    height: 24px;
    border: 2px solid var(--input-border);
    border-top-color: var(--blue);
    border-radius: 50%;
    animation: spin 0.6s linear infinite;
  }

  .spinner.small {
    width: 14px;
    height: 14px;
    border-width: 1.5px;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  .spinner-text {
    font-size: var(--text-sm);
    font-weight: 500;
    color: var(--gray);
  }

  .error-section {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--padding);
    padding: calc(var(--padding) * 2) 0;
  }

  .empty-text {
    color: var(--gray);
    font-size: var(--text-base);
    text-align: center;
    padding: calc(var(--padding) * 4) 0;
  }

  .chats-header {
    display: flex;
    align-items: baseline;
    gap: var(--padding);
  }

  .chats-header h2 {
    margin-block: 0;
  }

  .view-mode-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--padding);
  }

  .view-tabs {
    display: flex;
    gap: 4px;
    background: var(--button-elevated);
    padding: 3px;
    border-radius: var(--border-radius);
  }

  .view-tab {
    padding: 6px 14px;
    background: transparent;
    border: none;
    color: var(--gray);
    font-family: inherit;
    font-size: var(--text-sm);
    font-weight: 500;
    cursor: pointer;
    border-radius: calc(var(--border-radius) - 2px);
    display: flex;
    align-items: center;
    gap: 6px;
    transition: background 150ms, color 150ms;
  }

  .view-tab.active {
    background: var(--button);
    color: var(--secondary);
    box-shadow: 0 1px 2px rgba(0, 0, 0, 0.06);
  }

  .view-tab:not(.active):hover {
    color: var(--secondary);
  }

  .view-tab-count {
    font-size: 10.5px;
    background: var(--input-border);
    color: var(--gray);
    padding: 1px 6px;
    border-radius: 8px;
    font-weight: 600;
  }

  .view-tab.active .view-tab-count {
    background: var(--blue);
    color: #fff;
  }

  .create-folder-btn {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: calc(var(--padding) / 2) calc(var(--padding) * 1.25);
    font-size: var(--text-sm);
  }

  .create-folder-overlay {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.6);
    z-index: 200;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: var(--padding);
  }

  .create-folder-dialog {
    width: min(420px, 100%);
    background: var(--surface, var(--button));
    padding: calc(var(--padding) * 1.5);
    border-radius: var(--border-radius);
    display: flex;
    flex-direction: column;
    gap: var(--padding);
    box-shadow: 0 12px 40px rgba(0, 0, 0, 0.3);
  }

  .create-folder-dialog h3 {
    margin: 0;
    font-size: 16px;
    color: var(--secondary);
  }

  .dialog-hint {
    margin: 0;
    font-size: 12px;
    color: var(--gray);
    line-height: 1.5;
  }

  .dialog-hint code {
    font-family: monospace;
    background: var(--button-elevated);
    padding: 1px 4px;
    border-radius: 3px;
    font-size: 11px;
    color: var(--blue);
  }

  .create-folder-dialog form {
    display: flex;
    flex-direction: column;
    gap: var(--padding);
  }

  .dialog-error {
    margin: 0;
    color: var(--red);
    font-size: 12px;
  }

  .dialog-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }

  .button.primary {
    background: var(--blue);
    color: #fff;
  }

  .button.primary:hover:not(:disabled) {
    background: color-mix(in oklab, var(--blue) 90%, #000);
  }

  .subtext {
    font-size: var(--text-sm);
    font-weight: 500;
    color: var(--gray);
  }

  .chats-list {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .chat-row {
    display: flex;
    align-items: stretch;
    gap: 4px;
    position: relative;
  }

  .chat-row > .chat-item {
    flex: 1;
    min-width: 0;
  }

  .chat-info-btn {
    background: transparent;
    border: none;
    color: var(--gray);
    cursor: pointer;
    padding: 0 12px;
    border-radius: var(--border-radius);
    display: flex;
    align-items: center;
    justify-content: center;
    transition: background 150ms, color 150ms;
    flex-shrink: 0;
  }

  .chat-info-btn:hover {
    background: var(--button-elevated);
    color: var(--secondary);
  }

  .manage-btn {
    display: flex;
    align-items: center;
    gap: calc(var(--padding) / 2);
    padding: calc(var(--padding) / 2) var(--padding);
    font-size: var(--text-sm);
  }

  .transfers-btn {
    position: relative;
  }

  .transfers-badge {
    position: absolute;
    top: -4px;
    right: -4px;
    min-width: 16px;
    height: 16px;
    padding: 0 4px;
    background: var(--blue);
    color: #fff;
    border-radius: 8px;
    font-size: 10px;
    font-weight: 600;
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .chat-item {
    display: flex;
    align-items: center;
    gap: var(--padding);
    padding: var(--padding);
    text-align: left;
    width: 100%;
  }

  .chat-avatar {
    width: 36px;
    height: 36px;
    min-width: 36px;
    border-radius: 50%;
    background: var(--blue);
    color: #fff;
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: var(--text-base);
    font-weight: 500;
  }

  .chat-avatar.has-photo {
    background: none;
    overflow: hidden;
  }

  .chat-photo-img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
    pointer-events: none;
  }

  .chat-info {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .chat-title {
    font-size: var(--text-base);
    font-weight: 500;
    color: var(--secondary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .chat-type {
    font-size: 11px;
    font-weight: 500;
    color: var(--gray);
  }

  .chat-arrow {
    color: var(--gray);
    flex-shrink: 0;
  }

  .filters {
    display: flex;
    gap: calc(var(--padding) / 2);
    flex-wrap: wrap;
  }

  .filter-btn {
    padding: calc(var(--padding) / 2) var(--padding);
    font-size: var(--text-sm);
  }

  .media-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .media-header-actions {
    display: flex;
    gap: calc(var(--padding) / 2);
    align-items: center;
  }

  .sort-control {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: var(--text-sm);
    color: var(--gray);
  }


  .batch-download-btn,
  .batch-cancel-btn {
    padding: calc(var(--padding) / 2) var(--padding);
    font-size: var(--text-sm);
  }

  .batch-cancel-btn {
    color: var(--red);
  }

  .batch-progress-section {
    display: flex;
    flex-direction: column;
    gap: calc(var(--padding) / 2);
  }

  .batch-progress-bar-outer {
    width: 100%;
    height: 6px;
    background: var(--button-elevated);
    border-radius: 3px;
    overflow: hidden;
  }

  .batch-progress-bar-inner {
    height: 100%;
    background: var(--blue);
    border-radius: 3px;
    transition: width 0.1s;
  }

  .media-list {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .media-item {
    display: flex;
    align-items: center;
    gap: var(--padding);
    padding: var(--padding);
    background: var(--button);
    border-radius: var(--border-radius);
  }

  .media-item.selected {
    outline: 2px solid var(--blue);
    outline-offset: -2px;
  }

  .media-select-checkbox {
    width: 18px;
    height: 18px;
    flex-shrink: 0;
    cursor: pointer;
    accent-color: var(--blue);
  }

  .selection-bar {
    display: flex;
    align-items: center;
    gap: var(--padding);
    padding: calc(var(--padding) * 0.75) var(--padding);
    background: var(--button);
    border-radius: var(--border-radius);
  }

  .selection-count {
    font-size: 13px;
    font-weight: 500;
    color: var(--secondary);
    margin-right: auto;
  }

  .select-toggle-btn.active {
    background: var(--blue);
    color: #fff;
  }

  .session-broken-banner {
    display: flex;
    align-items: center;
    gap: var(--padding);
    padding: var(--padding);
    background: var(--button);
    border: 1px solid var(--red);
    border-radius: var(--border-radius);
  }

  .session-broken-text {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 13px;
    color: var(--secondary);
  }

  .session-broken-text span {
    font-size: 12px;
    color: var(--gray);
  }

  .concurrency-control {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    color: var(--gray);
  }

  .concurrency-control input {
    width: 52px;
    padding: 4px 6px;
    background: var(--button);
    color: var(--secondary);
    border: 1px solid var(--separator, transparent);
    border-radius: var(--border-radius);
    font-family: inherit;
    font-size: 12px;
  }

  .media-icon {
    width: 48px;
    height: 48px;
    min-width: 48px;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--button-elevated);
    border-radius: calc(var(--border-radius) - 2px);
    color: var(--gray);
    overflow: hidden;
    flex-shrink: 0;
  }

  .media-icon.has-thumb {
    background: none;
  }

  .thumb-img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
    pointer-events: none;
  }

  .media-info {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .media-name {
    font-size: 13px;
    font-weight: 500;
    color: var(--secondary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .media-meta {
    font-size: 11px;
    font-weight: 500;
    color: var(--gray);
  }

  .media-download-btn {
    padding: calc(var(--padding) / 2) var(--padding);
    font-size: var(--text-sm);
    flex-shrink: 0;
  }

  .media-download-btn:disabled {
    opacity: 0.6;
  }

  .media-status-icon {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    flex-shrink: 0;
  }


  @media (max-width: 720px) {
    .page-logged {
      padding: var(--padding);
      gap: var(--padding);
    }

    .session-bar :global(.button) {
      padding: 6px 8px;
      font-size: 12px;
    }

    .manage-btn {
      padding: 6px 10px !important;
    }

    .view-mode-row {
      flex-wrap: wrap;
      gap: 8px;
    }

    .view-tabs {
      flex: 1 1 auto;
    }

    .filters {
      gap: 4px;
    }

    .filter-btn {
      padding: 5px 10px;
      font-size: 11.5px;
    }

    .chat-row {
      gap: 0;
    }

    .chat-info-btn {
      padding: 0 8px;
    }

    .chat-item {
      padding: 10px;
      gap: 10px;
    }

    .chat-avatar {
      width: 32px;
      height: 32px;
      min-width: 32px;
      font-size: 13px;
    }

    .media-item {
      padding: 8px;
      gap: 8px;
    }

    .media-icon {
      width: 40px;
      height: 40px;
      min-width: 40px;
    }

    .media-name {
      font-size: var(--text-sm);
    }

    .media-meta {
      font-size: 10.5px;
    }

    .media-download-btn {
      padding: 5px 10px;
      font-size: 11.5px;
    }

    .media-header {
      flex-wrap: wrap;
      gap: 8px;
    }

    .login-card {
      padding: var(--padding);
    }
  }

  @media (max-width: 480px) {
    .session-info {
      font-size: 11px;
    }

    .chats-header {
      flex-wrap: wrap;
      gap: 6px;
    }

    .chats-header h2 {
      font-size: 16px;
    }

    .view-tab {
      padding: 5px 10px;
      font-size: 11.5px;
    }

    .create-folder-btn {
      padding: 5px 10px;
      font-size: 11.5px;
    }

    .chat-info-btn {
      padding: 0 6px;
    }
  }

  /* Round 8: pager, exact tab counts, sort toggles, undo, drive empty */
  .filter-count {
    margin-left: 6px;
    font-variant-numeric: tabular-nums;
    opacity: 0.75;
  }
  .sort-toggle-btn.active {
    outline: 2px solid var(--blue);
    outline-offset: -2px;
    font-weight: 600;
  }
  .pager {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px;
    padding: 6px 0;
  }
  .pager-btn { padding: 4px 10px; font-size: var(--text-sm); }
  .pager-num.active {
    outline: 2px solid var(--blue);
    outline-offset: -2px;
    font-weight: 700;
  }
  .pager-ellipsis { padding: 0 2px; opacity: 0.7; }
  .pager-of { margin-left: 8px; font-size: var(--text-sm); font-variant-numeric: tabular-nums; }
  .pager-goto {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    margin-left: 8px;
    font-size: var(--text-sm);
  }
  .pager-input { width: 72px; padding: 4px 6px; }
  .undo-bar {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 12px;
    border-radius: var(--border-radius);
    background: var(--button);
  }
  .drive-empty {
    padding: 16px;
    border-radius: var(--border-radius);
    background: var(--button);
  }
  .drive-empty p { margin: 6px 0 0; opacity: 0.85; }
  /* Row title can never overlap actions during live updates: the info
     column shrinks/truncates, actions keep their own space. */
  .media-item { min-width: 0; }
  .media-info { overflow: hidden; }
  .media-name { display: block; }
  .media-download-btn, .media-status-icon { flex-shrink: 0; }
</style>
