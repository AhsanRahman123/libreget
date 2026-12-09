// Floating in-page download button (isolated-world content script).
//
// Registered dynamically by src/floating-button.js through chrome.scripting
// on the page hosts the extension already holds host permissions for. It is
// a plain script, not an ES module, so the storage keys and the site list
// logic from src/floating-button.js are duplicated here in miniature — the
// decision logic itself (settings shape, per-site disables, menu model,
// corner maths) lives in that module and is unit-tested there; this file
// only renders, tracks the page's main <video>, and forwards clicks.
//
// A click sends what the context menu sends for a tab: a `sendToLibreGet`
// runtime message carrying the page URL — plus, for the menu's download
// actions, a `download` choice object (mode/quality/audio format) that
// background.js normalises and forwards into the bridge payload.
// background.js routes everything through the one shared send path
// (handleSendToApp — bridge first, libreget:// scheme fallback, "Open app
// when downloading" re-read from storage on every send, #245). There is
// deliberately no second send implementation here, and no openApp field:
// the background re-reads the toggle itself.
(function libregetFloatingButton() {
  "use strict";

  if (typeof chrome === "undefined" || !chrome.runtime || !chrome.storage?.local) return;
  if (!/^https?:$/.test(location.protocol)) return;

  // Keep in sync with src/floating-button.js.
  const ENABLED_KEY = "libreget_floating_button_enabled";
  const POSITION_KEY = "libreget_floating_button_position";
  const DISABLED_SITES_KEY = "libreget_floating_button_disabled_sites";
  const HIDDEN_VIDEOS_KEY = "libreget_floating_button_hidden_videos";
  const POSITIONS = ["top-right", "top-left", "bottom-right", "bottom-left"];
  // Download choices, mirroring FLOATING_BUTTON_VIDEO_QUALITIES /
  // _AUDIO_FORMATS / _AUDIO_QUALITIES in src/floating-button.js (the
  // normalisation and payload shape are decided and tested there).
  const VIDEO_QUALITIES = [
    { id: "best", label: "Best (highest)" },
    { id: "2160p", label: "2160p · 4K" },
    { id: "1440p", label: "1440p · QHD" },
    { id: "1080p", label: "1080p · Full HD" },
    { id: "720p", label: "720p · HD" },
    { id: "480p", label: "480p" },
    { id: "360p", label: "360p" },
  ];
  const AUDIO_FORMATS = [
    { id: "opus", label: "Opus" },
    { id: "aac", label: "AAC" },
    { id: "mp3", label: "MP3" },
  ];
  const AUDIO_QUALITIES = [
    { id: "best", label: "Best" },
    { id: "192k", label: "192 kbps" },
    { id: "128k", label: "128 kbps" },
    { id: "96k", label: "96 kbps" },
  ];
  const HOST_ID = "libreget-floating-button-host";
  const MIN_VIDEO_WIDTH = 160;
  const MIN_VIDEO_HEIGHT = 90;
  const EDGE_MARGIN = 12;
  const REFRESH_DEBOUNCE_MS = 200;

  function normalizeDomain(input) {
    if (typeof input !== "string") return null;
    let host = input.trim().toLowerCase();
    if (!host) return null;
    if (host.includes("://")) {
      try {
        host = new URL(host).hostname.toLowerCase();
      } catch {
        return null;
      }
    } else {
      host = host.split("/")[0].split(":")[0];
    }
    if (host.startsWith("www.")) host = host.slice(4);
    return /^[a-z0-9-]+(\.[a-z0-9-]+)+$/.test(host) ? host : null;
  }

  // Mirrors the platform names in src/detect.js for the sites this script is
  // registered on; anything else goes as "generic", exactly like the
  // context-menu send.
  function platformForHost(hostname) {
    const host = (hostname || "").toLowerCase();
    const matches = (domain) => host === domain || host.endsWith(`.${domain}`);
    if (matches("youtube.com") || matches("youtube-nocookie.com") || host === "youtu.be") return "youtube";
    if (matches("instagram.com") || matches("ddinstagram.com")) return "instagram";
    if (matches("tiktok.com")) return "tiktok";
    if (matches("twitter.com") || matches("x.com") || matches("vxtwitter.com") || matches("fixvx.com")) return "twitter";
    if (matches("reddit.com")) return "reddit";
    if (matches("twitch.tv")) return "twitch";
    if (matches("vimeo.com")) return "vimeo";
    if (matches("bilibili.com")) return "bilibili";
    if (matches("soundcloud.com")) return "soundcloud";
    return "generic";
  }

  function videoKeyFor(video) {
    const src = (video && (video.currentSrc || video.src)) || "";
    return src ? `src:${src}` : `page:${location.href}`;
  }

  const state = {
    enabled: true,
    position: "top-right",
    disabledSites: [],
    hiddenKeys: new Set(),
    // The menu's current download choice for this page session. Defaults
    // are the spec defaults: highest video resolution, Opus audio.
    selection: { quality: "best", audioFormat: "opus", audioQuality: "best" },
    video: null,
    menuOpen: false,
    sending: false,
  };

  let hostEl = null;
  let shadow = null;
  let rootEl = null;
  let mainBtn = null;
  let menuEl = null;
  let refreshTimer = null;

  function siteDisabled() {
    const domain = normalizeDomain(location.hostname);
    return domain !== null && state.disabledSites.includes(domain);
  }

  async function loadSettings() {
    try {
      const raw = await chrome.storage.local.get([
        ENABLED_KEY,
        POSITION_KEY,
        DISABLED_SITES_KEY,
        HIDDEN_VIDEOS_KEY,
      ]);
      state.enabled = raw?.[ENABLED_KEY] !== false;
      state.position = POSITIONS.includes(raw?.[POSITION_KEY]) ? raw[POSITION_KEY] : "top-right";
      const list = Array.isArray(raw?.[DISABLED_SITES_KEY]) ? raw[DISABLED_SITES_KEY] : [];
      state.disabledSites = list.map(normalizeDomain).filter(Boolean);
      // Persisted "Hide on this video" entries: the button consults this
      // set on every refresh, so a hide survives reloads and restarts.
      const hidden = Array.isArray(raw?.[HIDDEN_VIDEOS_KEY]) ? raw[HIDDEN_VIDEOS_KEY] : [];
      state.hiddenKeys = new Set(
        hidden
          .map((entry) => (entry && typeof entry.key === "string" ? entry.key : ""))
          .filter(Boolean)
      );
    } catch {
      // Storage unavailable: fall back to defaults rather than vanish.
    }
  }

  // Persist a hide for `video`: re-read the stored list first so two tabs
  // hiding different videos do not clobber each other, then merge this
  // video's entry in (same entry shape as normalizeHiddenVideos in
  // src/floating-button.js).
  async function persistHiddenVideo(video) {
    const key = videoKeyFor(video);
    state.hiddenKeys.add(key);
    try {
      const raw = await chrome.storage.local.get([HIDDEN_VIDEOS_KEY]);
      const list = Array.isArray(raw?.[HIDDEN_VIDEOS_KEY]) ? raw[HIDDEN_VIDEOS_KEY] : [];
      const entry = {
        key,
        pageUrl: location.href,
        title: document.title || "",
        hiddenAt: Date.now(),
      };
      const next = [entry, ...list.filter((e) => e?.key !== key)].slice(0, 500);
      await chrome.storage.local.set({ [HIDDEN_VIDEOS_KEY]: next });
    } catch {
      // The in-memory set still hides the button for this session.
    }
  }

  function findMainVideo() {
    let best = null;
    let bestArea = 0;
    for (const video of document.querySelectorAll("video")) {
      const rect = video.getBoundingClientRect();
      if (rect.width < MIN_VIDEO_WIDTH || rect.height < MIN_VIDEO_HEIGHT) continue;
      // Off-screen or display:none videos report a zero/parked rect; the
      // area test plus a viewport overlap test keeps only plausible players.
      const visible =
        rect.bottom > 0 && rect.right > 0 && rect.top < innerHeight && rect.left < innerWidth;
      if (!visible) continue;
      const area = rect.width * rect.height;
      // Prefer a playing video on ties of size class: an audible, moving
      // player is the one the user is watching.
      const score = area * (!video.paused && !video.ended ? 1.25 : 1);
      if (score > bestArea) {
        bestArea = score;
        best = video;
      }
    }
    return best;
  }

  function ensureUi() {
    if (hostEl) return;
    hostEl = document.createElement("div");
    hostEl.id = HOST_ID;
    hostEl.style.cssText =
      "position:fixed;z-index:2147483647;top:0;left:0;display:none;margin:0;padding:0;";
    shadow = hostEl.attachShadow({ mode: "closed" });
    shadow.innerHTML = `
      <style>
        .root { display:flex; align-items:stretch; gap:2px; font-family: system-ui, sans-serif; }
        button { cursor:pointer; border:0; color:#fff; background:rgba(20,20,22,.88);
                 font-size:13px; line-height:1; padding:8px 10px; }
        button:hover { background:rgba(50,50,55,.95); }
        .main { border-radius:8px 0 0 8px; display:flex; align-items:center; gap:6px; font-weight:600; }
        .main svg { display:block; }
        .chev { border-radius:0 8px 8px 0; padding:8px 7px; }
        .menu { position:absolute; top:calc(100% + 6px); right:0; min-width:190px;
                background:rgba(24,24,27,.97); border-radius:8px; padding:4px;
                box-shadow:0 8px 24px rgba(0,0,0,.45); display:none; }
        .menu.open { display:block; }
        .menu button { display:block; width:100%; text-align:left; background:transparent;
                       border-radius:5px; padding:8px 10px; font-weight:400; white-space:nowrap; }
        .menu button:hover { background:rgba(255,255,255,.12); }
        .menu { max-height:70vh; overflow-y:auto; }
        .group { padding:2px 4px 6px; border-bottom:1px solid rgba(255,255,255,.09);
                 margin-bottom:2px; }
        .group-label { display:block; color:rgba(255,255,255,.55); font-size:11px;
                       padding:4px 6px 3px; letter-spacing:.02em; }
        .opts { display:flex; flex-wrap:wrap; gap:3px; padding:0 2px; }
        .opts button { display:inline-block; width:auto; padding:4px 8px; font-size:12px;
                       border-radius:20px; background:rgba(255,255,255,.08); white-space:nowrap; }
        .opts button:hover { background:rgba(255,255,255,.18); }
        .opts button.sel { background:#fff; color:#111; font-weight:600; }
        .wrap { position:relative; }
      </style>
      <div class="wrap">
        <div class="root">
          <button class="main" type="button" part="download">
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor"
                 stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/>
              <polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/>
            </svg>
            <span class="label">Download</span>
          </button>
          <button class="chev" type="button" aria-label="More actions" aria-haspopup="menu">▾</button>
        </div>
        <div class="menu" role="menu"></div>
      </div>`;
    rootEl = shadow.querySelector(".wrap");
    mainBtn = shadow.querySelector(".main");
    menuEl = shadow.querySelector(".menu");
    mainBtn.addEventListener("click", (event) => {
      event.stopPropagation();
      // The plain click is the quick path: video at the highest
      // resolution, always — the menu is where a different choice lives.
      void sendDownload("video", { quality: "best", audioFormat: "opus", audioQuality: "best" });
    });
    shadow.querySelector(".chev").addEventListener("click", (event) => {
      event.stopPropagation();
      toggleMenu();
    });
    document.documentElement.appendChild(hostEl);
  }

  function renderMenu() {
    const domain = normalizeDomain(location.hostname) || "this site";
    // Same model as buildFloatingButtonDownloadMenu() in
    // src/floating-button.js: download actions with their option groups
    // first, then Hide / Never / settings exactly as before.
    const sel = state.selection;
    const group = (id, label, options, current) => ({
      id,
      label,
      kind: "options",
      options: options.map((o) => ({ ...o, selected: o.id === current })),
    });
    const items = [
      { id: "download", label: "Download video", kind: "action" },
      group("video-quality", "Video quality", VIDEO_QUALITIES, sel.quality),
      { id: "download-audio", label: "Download audio", kind: "action" },
      group("audio-format", "Audio format", AUDIO_FORMATS, sel.audioFormat),
      group("audio-quality", "Audio quality", AUDIO_QUALITIES, sel.audioQuality),
      { id: "download-both", label: "Download both", kind: "action" },
      { id: "hide-video", label: "Hide on this video", kind: "action" },
      { id: "never-site", label: `Never on ${domain}`, kind: "action" },
      { id: "settings", label: "Button settings...", kind: "action" },
    ];
    menuEl.replaceChildren();
    for (const item of items) {
      if (item.kind === "options") {
        const wrap = document.createElement("div");
        wrap.className = "group";
        const label = document.createElement("span");
        label.className = "group-label";
        label.textContent = item.label;
        const opts = document.createElement("div");
        opts.className = "opts";
        for (const option of item.options) {
          const btn = document.createElement("button");
          btn.type = "button";
          btn.textContent = option.label;
          btn.classList.toggle("sel", option.selected);
          btn.setAttribute("aria-pressed", option.selected ? "true" : "false");
          btn.addEventListener("click", (event) => {
            event.stopPropagation();
            // Picking an option only changes the pending choice; the
            // menu stays open so the user can then hit a Download action.
            state.selection = { ...state.selection, [selectionFieldFor(item.id)]: option.id };
            renderMenu();
          });
          opts.appendChild(btn);
        }
        wrap.append(label, opts);
        menuEl.appendChild(wrap);
        continue;
      }
      const btn = document.createElement("button");
      btn.type = "button";
      btn.textContent = item.label;
      btn.setAttribute("role", "menuitem");
      btn.addEventListener("click", (event) => {
        event.stopPropagation();
        closeMenu();
        void onMenuAction(item.id);
      });
      menuEl.appendChild(btn);
    }
  }

  function selectionFieldFor(groupId) {
    if (groupId === "video-quality") return "quality";
    if (groupId === "audio-format") return "audioFormat";
    return "audioQuality";
  }

  function toggleMenu() {
    state.menuOpen = !state.menuOpen;
    if (state.menuOpen) renderMenu();
    menuEl.classList.toggle("open", state.menuOpen);
  }

  function closeMenu() {
    state.menuOpen = false;
    if (menuEl) menuEl.classList.remove("open");
  }

  function setLabel(text) {
    const label = shadow?.querySelector(".label");
    if (label) label.textContent = text;
  }

  // The one send: identical in shape to the context-menu send for a tab,
  // plus the `download` choice object (mode + quality + audio format)
  // when a mode is given. background.js normalises it and forwards it
  // into the bridge enqueue payload; see buildFloatingButtonSendMessage
  // in src/floating-button.js for the tested shape.
  function sendDownload(mode, selection) {
    if (state.sending) return Promise.resolve();
    state.sending = true;
    setLabel("Sending…");
    const message = {
      type: "sendToLibreGet",
      url: location.href,
      platform: platformForHost(location.hostname),
      referer: location.href,
      title: document.title || "",
    };
    if (mode) {
      const sel = selection || state.selection;
      message.download = {
        mode,
        quality: sel.quality,
        audioFormat: sel.audioFormat,
        audioQuality: sel.audioQuality,
      };
    }
    return new Promise((resolve) => {
      try {
        chrome.runtime.sendMessage(message, (response) => {
          void chrome.runtime.lastError;
          state.sending = false;
          setLabel(response?.ok ? "Sent ✓" : "Failed");
          setTimeout(() => setLabel("Download"), 2000);
          resolve();
        });
      } catch {
        state.sending = false;
        setLabel("Failed");
        setTimeout(() => setLabel("Download"), 2000);
        resolve();
      }
    });
  }

  async function onMenuAction(id) {
    if (id === "download") {
      await sendDownload("video");
      return;
    }
    if (id === "download-audio") {
      await sendDownload("audio");
      return;
    }
    if (id === "download-both") {
      await sendDownload("both");
      return;
    }
    if (id === "hide-video") {
      if (state.video) await persistHiddenVideo(state.video);
      refresh();
      return;
    }
    if (id === "never-site") {
      const domain = normalizeDomain(location.hostname);
      if (domain) {
        const next = [...new Set([...state.disabledSites, domain])].sort();
        state.disabledSites = next;
        try {
          await chrome.storage.local.set({ [DISABLED_SITES_KEY]: next });
        } catch {
          // The in-memory list still hides the button for this session.
        }
      }
      refresh();
      return;
    }
    if (id === "settings") {
      try {
        const sent = chrome.runtime.sendMessage({ type: "openFloatingButtonSettings" });
        if (sent && typeof sent.catch === "function") sent.catch(() => {});
      } catch {
        // Background asleep/gone: nothing sensible to fall back to.
      }
    }
  }

  function positionButton() {
    if (!hostEl || !state.video) return;
    const rect = state.video.getBoundingClientRect();
    if (rect.width < MIN_VIDEO_WIDTH || rect.height < MIN_VIDEO_HEIGHT) {
      hostEl.style.display = "none";
      return;
    }
    const size = rootEl.getBoundingClientRect();
    let left = state.position.endsWith("left")
      ? rect.left + EDGE_MARGIN
      : rect.right - EDGE_MARGIN - size.width;
    let top = state.position.startsWith("bottom")
      ? rect.bottom - EDGE_MARGIN - size.height
      : rect.top + EDGE_MARGIN;
    left = Math.min(Math.max(0, left), Math.max(0, innerWidth - size.width));
    top = Math.min(Math.max(0, top), Math.max(0, innerHeight - size.height));
    hostEl.style.transform = `translate(${Math.round(left)}px, ${Math.round(top)}px)`;
    hostEl.style.display = "block";
  }

  function refresh() {
    if (!state.enabled || siteDisabled()) {
      if (hostEl) hostEl.style.display = "none";
      state.video = null;
      return;
    }
    const video = findMainVideo();
    state.video = video;
    if (!video || state.hiddenKeys.has(videoKeyFor(video))) {
      if (hostEl) hostEl.style.display = "none";
      return;
    }
    ensureUi();
    positionButton();
  }

  function scheduleRefresh() {
    if (refreshTimer !== null) return;
    refreshTimer = setTimeout(() => {
      refreshTimer = null;
      refresh();
    }, REFRESH_DEBOUNCE_MS);
  }

  // SPA navigations and lazily-added players both surface as DOM mutations;
  // a debounced observer plus scroll/resize repositioning covers them
  // without a polling loop.
  const observer = new MutationObserver(scheduleRefresh);
  observer.observe(document.documentElement, { childList: true, subtree: true });
  addEventListener("scroll", positionButton, { capture: true, passive: true });
  addEventListener("resize", positionButton, { passive: true });
  addEventListener("popstate", scheduleRefresh);
  document.addEventListener("loadedmetadata", scheduleRefresh, true);
  document.addEventListener("play", scheduleRefresh, true);
  document.addEventListener("click", (event) => {
    if (hostEl && event.composedPath && !event.composedPath().includes(hostEl)) closeMenu();
  }, true);

  if (chrome.storage?.onChanged) {
    chrome.storage.onChanged.addListener((changes, areaName) => {
      if (areaName !== "local") return;
      if (
        !(ENABLED_KEY in changes) &&
        !(POSITION_KEY in changes) &&
        !(DISABLED_SITES_KEY in changes) &&
        !(HIDDEN_VIDEOS_KEY in changes)
      ) {
        return;
      }
      void loadSettings().then(refresh);
    });
  }

  void loadSettings().then(refresh);
})();
