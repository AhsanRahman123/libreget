// Floating in-page download button: settings, per-site disables, menu model
// and content-script registration.
//
// The button itself lives in src/floating-button-content.js, a plain
// isolated-world script (registered dynamically through chrome.scripting,
// the same mechanism deep search uses) because content scripts cannot be ES
// modules. That file duplicates the storage keys below — keep them in sync.
// All decision logic lives here so it is testable under `node --test`; the
// content script only renders and forwards clicks to the shared send path
// (a `sendToLibreGet` runtime message, handled by background.js).

export const FLOATING_BUTTON_ENABLED_KEY = "libreget_floating_button_enabled";
export const FLOATING_BUTTON_POSITION_KEY = "libreget_floating_button_position";
export const FLOATING_BUTTON_DISABLED_SITES_KEY =
  "libreget_floating_button_disabled_sites";
export const FLOATING_BUTTON_HIDDEN_VIDEOS_KEY =
  "libreget_floating_button_hidden_videos";

export const FLOATING_BUTTON_POSITIONS = Object.freeze([
  "top-right",
  "top-left",
  "bottom-right",
  "bottom-left",
]);
export const DEFAULT_FLOATING_BUTTON_POSITION = "top-right";

export const FLOATING_BUTTON_SCRIPT_ID = "libreget-floating-button";
export const FLOATING_BUTTON_SCRIPT_FILE = "src/floating-button-content.js";

// Page hosts the button may appear on. Every pattern here must be backed by
// a host_permission in both manifests — registerContentScripts refuses
// patterns the extension does not hold. CDN-only hosts from the manifests
// (googlevideo.com, fbcdn.net, ytimg.com, …) are deliberately absent: nobody
// browses them as pages. The generic "<video> on any page" case would need
// the optional *://*/* host permission, which the extension only asks for
// when the user turns the sniffer/deep search on, so it is not part of the
// default registration.
export const FLOATING_BUTTON_MATCHES = Object.freeze([
  "*://*.youtube.com/*",
  "*://*.youtube-nocookie.com/*",
  "*://youtu.be/*",
  "*://*.instagram.com/*",
  "*://*.ddinstagram.com/*",
  "*://*.tiktok.com/*",
  "*://*.facebook.com/*",
  "*://*.twitter.com/*",
  "*://*.x.com/*",
  "*://*.vxtwitter.com/*",
  "*://*.fixvx.com/*",
  "*://*.reddit.com/*",
  "*://v.redd.it/*",
  "*://*.twitch.tv/*",
  "*://pin.it/*",
  "*://*.pinterest.com/*",
  "*://*.pinterest.ca/*",
  "*://*.pinterest.co.uk/*",
  "*://*.pinterest.com.au/*",
  "*://*.pinterest.de/*",
  "*://*.pinterest.fr/*",
  "*://*.pinterest.jp/*",
  "*://*.pinterest.es/*",
  "*://*.pinterest.it/*",
  "*://*.pinterest.mx/*",
  "*://*.pinterest.nz/*",
  "*://*.pinterest.ph/*",
  "*://*.pinterest.pt/*",
  "*://*.pinterest.se/*",
  "*://bsky.app/*",
  "*://*.bsky.app/*",
  "*://t.me/*",
  "*://*.telegram.me/*",
  "*://*.vimeo.com/*",
  "*://*.udemy.com/*",
  "*://*.rocketseat.com.br/*",
  "*://*.bilibili.com/*",
  "*://b23.tv/*",
  "*://*.soundcloud.com/*",
  "*://*.hotmart.com/*",
]);

// Accepts a full URL or a bare hostname and returns the registrable domain
// used in the "Never on this site" list: lowercased, no scheme/path/port,
// one leading "www." stripped so www.youtube.com and youtube.com are the
// same entry. Returns null for anything that is not a plausible hostname.
export function normalizeSiteDomain(input) {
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
  if (!/^[a-z0-9-]+(\.[a-z0-9-]+)+$/.test(host)) return null;
  return host;
}

export function normalizeDisabledSites(list) {
  if (!Array.isArray(list)) return [];
  const out = new Set();
  for (const entry of list) {
    const domain = normalizeSiteDomain(entry);
    if (domain) out.add(domain);
  }
  return [...out].sort();
}

export function isSiteDisabled(disabledSites, input) {
  const domain = normalizeSiteDomain(input);
  if (!domain) return false;
  return normalizeDisabledSites(disabledSites).includes(domain);
}

export function addDisabledSite(disabledSites, input) {
  const domain = normalizeSiteDomain(input);
  const list = normalizeDisabledSites(disabledSites);
  if (!domain || list.includes(domain)) return list;
  return [...list, domain].sort();
}

export function removeDisabledSite(disabledSites, input) {
  const domain = normalizeSiteDomain(input);
  return normalizeDisabledSites(disabledSites).filter((d) => d !== domain);
}

export function normalizeFloatingButtonPosition(value) {
  return FLOATING_BUTTON_POSITIONS.includes(value)
    ? value
    : DEFAULT_FLOATING_BUTTON_POSITION;
}

export function normalizeFloatingButtonSettings(raw) {
  const source = raw && typeof raw === "object" ? raw : {};
  return {
    enabled: source[FLOATING_BUTTON_ENABLED_KEY] !== false,
    position: normalizeFloatingButtonPosition(source[FLOATING_BUTTON_POSITION_KEY]),
    disabledSites: normalizeDisabledSites(source[FLOATING_BUTTON_DISABLED_SITES_KEY]),
  };
}

function resolveStorage(explicit) {
  if (explicit) return explicit;
  return typeof chrome !== "undefined" ? chrome.storage?.local : undefined;
}

export async function loadFloatingButtonSettings(storage) {
  const store = resolveStorage(storage);
  if (!store?.get) return normalizeFloatingButtonSettings({});
  const raw = await store.get([
    FLOATING_BUTTON_ENABLED_KEY,
    FLOATING_BUTTON_POSITION_KEY,
    FLOATING_BUTTON_DISABLED_SITES_KEY,
  ]);
  return normalizeFloatingButtonSettings(raw);
}

export async function saveFloatingButtonSettings(patch, storage) {
  const store = resolveStorage(storage);
  const current = await loadFloatingButtonSettings(store);
  const next = {
    enabled: patch?.enabled !== undefined ? patch.enabled === true : current.enabled,
    position:
      patch?.position !== undefined
        ? normalizeFloatingButtonPosition(patch.position)
        : current.position,
    disabledSites:
      patch?.disabledSites !== undefined
        ? normalizeDisabledSites(patch.disabledSites)
        : current.disabledSites,
  };
  if (store?.set) {
    await store.set({
      [FLOATING_BUTTON_ENABLED_KEY]: next.enabled,
      [FLOATING_BUTTON_POSITION_KEY]: next.position,
      [FLOATING_BUTTON_DISABLED_SITES_KEY]: next.disabledSites,
    });
  }
  return next;
}

export function shouldShowFloatingButton(settings, pageUrl) {
  if (!settings || settings.enabled !== true) return false;
  return !isSiteDisabled(settings.disabledSites, pageUrl);
}

// The dropdown menu, as data. The content script renders exactly this model
// so the wording and order are decided (and tested) in one place.
export function buildFloatingButtonMenu(domain) {
  const site = normalizeSiteDomain(domain) || "this site";
  return [
    { id: "download", label: "Download video" },
    { id: "hide-video", label: "Hide on this video" },
    { id: "never-site", label: `Never on ${site}` },
    { id: "settings", label: "Button settings..." },
  ];
}

// Identity of a video for "Hide on this video": its source when it has one,
// otherwise the page it sits on. The key is what gets persisted (below), so
// a hide survives page reloads and browser restarts.
export function videoKeyFor({ src, pageUrl } = {}) {
  const source = typeof src === "string" ? src.trim() : "";
  if (source) return `src:${source}`;
  const page = typeof pageUrl === "string" ? pageUrl.trim() : "";
  return `page:${page}`;
}

export class HiddenVideos {
  #keys = new Set();

  constructor(keys) {
    if (keys) {
      for (const key of keys) this.hide(key);
    }
  }

  hide(key) {
    if (typeof key === "string" && key) this.#keys.add(key);
  }

  isHidden(key) {
    return this.#keys.has(key);
  }

  clear() {
    this.#keys.clear();
  }

  keys() {
    return [...this.#keys];
  }

  get size() {
    return this.#keys.size;
  }
}

// --- "Hide on this video" persistence ---------------------------------------
// Hidden videos live in chrome.storage.local under their own key, mirroring
// how disabled sites are stored: one normalised array the content script,
// the background and the options page all read and write. An entry is
//   { key, url, pageUrl, title, hiddenAt }
// where `key` is a videoKeyFor() identity ("src:…" or "page:…"), `url` is
// the key without its prefix (what the options page shows), `pageUrl` is
// the page the video was hidden on, `title` the page title at hide time and
// `hiddenAt` a unix-ms timestamp. The list is capped so a user who hides a
// video a day cannot grow storage without bound; the oldest hides fall off.

export const MAX_HIDDEN_VIDEOS = 500;

export function normalizeHiddenVideoEntry(entry) {
  if (!entry || typeof entry !== "object") return null;
  const key = typeof entry.key === "string" ? entry.key.trim() : "";
  if (!key.startsWith("src:") && !key.startsWith("page:")) return null;
  const bare = key.slice(key.indexOf(":") + 1).trim();
  if (!bare) return null;
  return {
    key,
    url: typeof entry.url === "string" && entry.url.trim() ? entry.url.trim() : bare,
    pageUrl: typeof entry.pageUrl === "string" ? entry.pageUrl.trim() : "",
    title: typeof entry.title === "string" ? entry.title.trim() : "",
    hiddenAt: Number.isFinite(entry.hiddenAt) ? entry.hiddenAt : 0,
  };
}

export function normalizeHiddenVideos(list) {
  if (!Array.isArray(list)) return [];
  const byKey = new Map();
  for (const raw of list) {
    const entry = normalizeHiddenVideoEntry(raw);
    if (entry) byKey.set(entry.key, entry);
  }
  return [...byKey.values()]
    .sort((a, b) => b.hiddenAt - a.hiddenAt || (a.key < b.key ? -1 : a.key > b.key ? 1 : 0))
    .slice(0, MAX_HIDDEN_VIDEOS);
}

export function isVideoHidden(hiddenVideos, key) {
  if (typeof key !== "string" || !key) return false;
  return normalizeHiddenVideos(hiddenVideos).some((entry) => entry.key === key);
}

export function addHiddenVideo(hiddenVideos, entry) {
  const normalised = normalizeHiddenVideoEntry(entry);
  const list = normalizeHiddenVideos(hiddenVideos);
  if (!normalised) return list;
  return normalizeHiddenVideos([normalised, ...list.filter((e) => e.key !== normalised.key)]);
}

export function removeHiddenVideo(hiddenVideos, key) {
  return normalizeHiddenVideos(hiddenVideos).filter((entry) => entry.key !== key);
}

export async function loadHiddenVideos(storage) {
  const store = resolveStorage(storage);
  if (!store?.get) return [];
  const raw = await store.get([FLOATING_BUTTON_HIDDEN_VIDEOS_KEY]);
  return normalizeHiddenVideos(raw?.[FLOATING_BUTTON_HIDDEN_VIDEOS_KEY]);
}

export async function saveHiddenVideos(hiddenVideos, storage) {
  const store = resolveStorage(storage);
  const next = normalizeHiddenVideos(hiddenVideos);
  if (store?.set) {
    await store.set({ [FLOATING_BUTTON_HIDDEN_VIDEOS_KEY]: next });
  }
  return next;
}

// Hide one video and persist it in one step: builds the key from the
// video's src/page, merges into the stored list (re-read first, so two
// tabs hiding different videos do not clobber each other) and returns the
// stored list.
export async function hideVideoPersisted({ src, pageUrl, title, hiddenAt } = {}, storage) {
  const key = videoKeyFor({ src, pageUrl });
  const current = await loadHiddenVideos(storage);
  return saveHiddenVideos(
    addHiddenVideo(current, {
      key,
      pageUrl: typeof pageUrl === "string" ? pageUrl : "",
      title: typeof title === "string" ? title : "",
      hiddenAt: Number.isFinite(hiddenAt) ? hiddenAt : Date.now(),
    }),
    storage
  );
}

export async function unhideVideoPersisted(key, storage) {
  const current = await loadHiddenVideos(storage);
  return saveHiddenVideos(removeHiddenVideo(current, key), storage);
}

// True when a chrome.storage.onChanged payload touches one of the two
// floating-button lists (blocked sites, hidden videos). The options page
// uses this to decide when its rendered lists must be re-read.
export function floatingButtonStorageChangeAffectsLists(changes, areaName) {
  if (areaName !== "local" || !changes || typeof changes !== "object") return false;
  return (
    FLOATING_BUTTON_DISABLED_SITES_KEY in changes ||
    FLOATING_BUTTON_HIDDEN_VIDEOS_KEY in changes
  );
}

// --- Download choices: quality / audio / both -------------------------------
// What the floating button's menu can ask the app for. "Download video"
// defaults to the highest resolution ("best"); the menu also offers fixed
// heights. Audio defaults to Opus, with AAC/MP3 as alternatives and a
// bitrate choice where the format has one worth picking. The choice is
// normalised here and travels in the send payload (see
// buildFloatingButtonSendMessage) — senders that never set it (context
// menu, popup, keyboard command) keep sending exactly what they sent
// before.

export const FLOATING_BUTTON_VIDEO_QUALITIES = Object.freeze([
  Object.freeze({ id: "best", label: "Best (highest)" }),
  Object.freeze({ id: "2160p", label: "2160p · 4K" }),
  Object.freeze({ id: "1440p", label: "1440p · QHD" }),
  Object.freeze({ id: "1080p", label: "1080p · Full HD" }),
  Object.freeze({ id: "720p", label: "720p · HD" }),
  Object.freeze({ id: "480p", label: "480p" }),
  Object.freeze({ id: "360p", label: "360p" }),
]);

export const FLOATING_BUTTON_AUDIO_FORMATS = Object.freeze([
  Object.freeze({ id: "opus", label: "Opus" }),
  Object.freeze({ id: "aac", label: "AAC" }),
  Object.freeze({ id: "mp3", label: "MP3" }),
]);

export const FLOATING_BUTTON_AUDIO_QUALITIES = Object.freeze([
  Object.freeze({ id: "best", label: "Best" }),
  Object.freeze({ id: "192k", label: "192 kbps" }),
  Object.freeze({ id: "128k", label: "128 kbps" }),
  Object.freeze({ id: "96k", label: "96 kbps" }),
]);

export const FLOATING_BUTTON_DOWNLOAD_MODES = Object.freeze(["video", "audio", "both"]);

export const DEFAULT_DOWNLOAD_SELECTION = Object.freeze({
  quality: "best",
  audioFormat: "opus",
  audioQuality: "best",
});

function pickOptionId(options, value, fallback) {
  return options.some((option) => option.id === value) ? value : fallback;
}

export function normalizeDownloadSelection(raw) {
  const source = raw && typeof raw === "object" ? raw : {};
  return {
    quality: pickOptionId(
      FLOATING_BUTTON_VIDEO_QUALITIES,
      source.quality,
      DEFAULT_DOWNLOAD_SELECTION.quality
    ),
    audioFormat: pickOptionId(
      FLOATING_BUTTON_AUDIO_FORMATS,
      source.audioFormat,
      DEFAULT_DOWNLOAD_SELECTION.audioFormat
    ),
    audioQuality: pickOptionId(
      FLOATING_BUTTON_AUDIO_QUALITIES,
      source.audioQuality,
      DEFAULT_DOWNLOAD_SELECTION.audioQuality
    ),
  };
}

// The `download` object carried by a sendToLibreGet message and forwarded
// verbatim into the bridge enqueue payload. Returns null for anything that
// is not a floating-button download choice, so other send paths stay
// byte-identical to before.
export function normalizeSendDownload(raw) {
  if (!raw || typeof raw !== "object") return null;
  if (!FLOATING_BUTTON_DOWNLOAD_MODES.includes(raw.mode)) return null;
  return { mode: raw.mode, ...normalizeDownloadSelection(raw) };
}

export function buildSendDownload(mode, selection) {
  return normalizeSendDownload({ mode, ...normalizeDownloadSelection(selection) });
}

// The full runtime message the content script sends for a floating-button
// download. With no `mode`, this is exactly the legacy message (no
// `download` field) — the main button's plain click keeps that shape only
// when a caller asks for it; the menu actions always pass a mode.
export function buildFloatingButtonSendMessage({ url, platform, referer, title, mode, selection } = {}) {
  const message = {
    type: "sendToLibreGet",
    url,
    platform: platform || "generic",
    referer: referer || "",
    title: title || "",
  };
  const download = buildSendDownload(mode, selection);
  if (download) message.download = download;
  return message;
}

// The full dropdown model: the download actions with their option groups
// first, then the original items (Hide / Never / settings) untouched.
// Option groups are data, like the rest of the menu — the content script
// renders them as selectable rows and marks the current choice.
export function buildFloatingButtonDownloadMenu(domain, selection) {
  const sel = normalizeDownloadSelection(selection);
  const options = (list, current) =>
    list.map((option) => ({ id: option.id, label: option.label, selected: option.id === current }));
  const [, ...rest] = buildFloatingButtonMenu(domain);
  return [
    { id: "download", label: "Download video", kind: "action" },
    {
      id: "video-quality",
      label: "Video quality",
      kind: "options",
      options: options(FLOATING_BUTTON_VIDEO_QUALITIES, sel.quality),
    },
    { id: "download-audio", label: "Download audio", kind: "action" },
    {
      id: "audio-format",
      label: "Audio format",
      kind: "options",
      options: options(FLOATING_BUTTON_AUDIO_FORMATS, sel.audioFormat),
    },
    {
      id: "audio-quality",
      label: "Audio quality",
      kind: "options",
      options: options(FLOATING_BUTTON_AUDIO_QUALITIES, sel.audioQuality),
    },
    { id: "download-both", label: "Download both", kind: "action" },
    ...rest.map((item) => ({ ...item, kind: "action" })),
  ];
}

// Fixed-position coordinates that pin a button of `buttonSize` to the
// requested corner of a video's bounding rect, `margin` px inside it,
// clamped so the button never leaves the viewport.
export function floatingButtonCornerStyle(position, rect, buttonSize, viewport, margin = 12) {
  const corner = normalizeFloatingButtonPosition(position);
  const width = Math.max(0, buttonSize?.width || 0);
  const height = Math.max(0, buttonSize?.height || 0);
  let left = corner.endsWith("left")
    ? rect.left + margin
    : rect.right - margin - width;
  let top = corner.startsWith("bottom")
    ? rect.bottom - margin - height
    : rect.top + margin;
  const maxLeft = Math.max(0, (viewport?.width || 0) - width);
  const maxTop = Math.max(0, (viewport?.height || 0) - height);
  left = Math.min(Math.max(0, left), maxLeft);
  top = Math.min(Math.max(0, top), maxTop);
  return { top: `${Math.round(top)}px`, left: `${Math.round(left)}px` };
}

// --- Content-script registration (background/service-worker side) ---------

let currentSettings = normalizeFloatingButtonSettings({});

export function getFloatingButtonSettings() {
  return currentSettings;
}

export async function unregisterFloatingButtonScript() {
  if (typeof chrome === "undefined" || !chrome.scripting?.unregisterContentScripts) {
    return false;
  }
  try {
    await chrome.scripting.unregisterContentScripts({
      ids: [FLOATING_BUTTON_SCRIPT_ID],
    });
  } catch {
    // Unregistering an id that was never registered throws; that is still
    // the state we wanted.
  }
  return true;
}

export async function registerFloatingButtonScript() {
  if (typeof chrome === "undefined" || !chrome.scripting?.registerContentScripts) {
    return false;
  }
  await unregisterFloatingButtonScript();
  try {
    await chrome.scripting.registerContentScripts([
      {
        id: FLOATING_BUTTON_SCRIPT_ID,
        js: [FLOATING_BUTTON_SCRIPT_FILE],
        matches: [...FLOATING_BUTTON_MATCHES],
        runAt: "document_idle",
        persistAcrossSessions: true,
      },
    ]);
    return true;
  } catch {
    return false;
  }
}

export async function applyFloatingButtonRegistration(settings) {
  currentSettings = settings;
  if (settings.enabled) {
    return registerFloatingButtonScript();
  }
  return unregisterFloatingButtonScript();
}

// Boot path for background.js: read the stored settings and make the
// registration match them. Registration is persistent across sessions, but
// re-applying on every service-worker wake keeps a toggle flipped while the
// worker was asleep from being missed.
export async function loadFloatingButtonState() {
  let settings;
  try {
    settings = await loadFloatingButtonSettings();
  } catch {
    settings = normalizeFloatingButtonSettings({});
  }
  await applyFloatingButtonRegistration(settings);
  return settings;
}
