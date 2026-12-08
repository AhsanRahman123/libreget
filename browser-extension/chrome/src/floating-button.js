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
// otherwise the page it sits on. Page-session scope only — nothing here is
// persisted.
export function videoKeyFor({ src, pageUrl } = {}) {
  const source = typeof src === "string" ? src.trim() : "";
  if (source) return `src:${source}`;
  const page = typeof pageUrl === "string" ? pageUrl.trim() : "";
  return `page:${page}`;
}

export class HiddenVideos {
  #keys = new Set();

  hide(key) {
    if (typeof key === "string" && key) this.#keys.add(key);
  }

  isHidden(key) {
    return this.#keys.has(key);
  }

  clear() {
    this.#keys.clear();
  }

  get size() {
    return this.#keys.size;
  }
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
