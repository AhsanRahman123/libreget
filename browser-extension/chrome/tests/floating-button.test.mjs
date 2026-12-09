import test from "node:test";
import assert from "node:assert/strict";

import {
  FLOATING_BUTTON_AUDIO_FORMATS,
  FLOATING_BUTTON_AUDIO_QUALITIES,
  FLOATING_BUTTON_DISABLED_SITES_KEY,
  FLOATING_BUTTON_ENABLED_KEY,
  FLOATING_BUTTON_HIDDEN_VIDEOS_KEY,
  FLOATING_BUTTON_MATCHES,
  FLOATING_BUTTON_POSITION_KEY,
  FLOATING_BUTTON_POSITIONS,
  FLOATING_BUTTON_VIDEO_QUALITIES,
  HiddenVideos,
  addDisabledSite,
  addHiddenVideo,
  buildFloatingButtonDownloadMenu,
  buildFloatingButtonMenu,
  buildFloatingButtonSendMessage,
  buildSendDownload,
  floatingButtonCornerStyle,
  floatingButtonStorageChangeAffectsLists,
  hideVideoPersisted,
  isSiteDisabled,
  isVideoHidden,
  loadFloatingButtonSettings,
  loadHiddenVideos,
  normalizeDisabledSites,
  normalizeDownloadSelection,
  normalizeFloatingButtonPosition,
  normalizeFloatingButtonSettings,
  normalizeHiddenVideos,
  normalizeSendDownload,
  normalizeSiteDomain,
  removeDisabledSite,
  removeHiddenVideo,
  saveFloatingButtonSettings,
  saveHiddenVideos,
  shouldShowFloatingButton,
  unhideVideoPersisted,
  videoKeyFor,
} from "../src/floating-button.js";
import { watchFloatingButtonLists } from "../pages/options.js";

// --- Domain normalisation ---------------------------------------------------

test("normalizeSiteDomain accepts URLs and bare hosts", () => {
  assert.equal(normalizeSiteDomain("https://www.youtube.com/watch?v=abc"), "youtube.com");
  assert.equal(normalizeSiteDomain("https://m.tiktok.com/@a/video/1"), "m.tiktok.com");
  assert.equal(normalizeSiteDomain("WWW.Instagram.com"), "instagram.com");
  assert.equal(normalizeSiteDomain("x.com:443/home"), "x.com");
  assert.equal(normalizeSiteDomain(" facebook.com "), "facebook.com");
});

test("normalizeSiteDomain rejects junk", () => {
  assert.equal(normalizeSiteDomain(""), null);
  assert.equal(normalizeSiteDomain("not a host"), null);
  assert.equal(normalizeSiteDomain("localhost"), null);
  assert.equal(normalizeSiteDomain(null), null);
  assert.equal(normalizeSiteDomain(42), null);
  assert.equal(normalizeSiteDomain("https://"), null);
});

// --- Per-site disable list ----------------------------------------------------

test("disable list: add / check / remove round-trip", () => {
  let list = [];
  list = addDisabledSite(list, "https://www.youtube.com/watch?v=1");
  assert.deepEqual(list, ["youtube.com"]);
  list = addDisabledSite(list, "tiktok.com");
  assert.deepEqual(list, ["tiktok.com", "youtube.com"]);

  assert.equal(isSiteDisabled(list, "https://www.youtube.com/watch?v=2"), true);
  assert.equal(isSiteDisabled(list, "youtube.com"), true);
  assert.equal(isSiteDisabled(list, "instagram.com"), false);

  list = removeDisabledSite(list, "www.youtube.com");
  assert.deepEqual(list, ["tiktok.com"]);
  assert.equal(isSiteDisabled(list, "youtube.com"), false);
});

test("disable list: adding twice or junk changes nothing", () => {
  const list = addDisabledSite(["youtube.com"], "youtube.com");
  assert.deepEqual(list, ["youtube.com"]);
  assert.deepEqual(addDisabledSite(list, "not a host"), ["youtube.com"]);
  assert.deepEqual(removeDisabledSite(list, "vimeo.com"), ["youtube.com"]);
});

test("normalizeDisabledSites dedupes, normalises and sorts stored junk", () => {
  assert.deepEqual(
    normalizeDisabledSites(["WWW.YouTube.com", "youtube.com", 7, "", "x.com", null]),
    ["x.com", "youtube.com"]
  );
  assert.deepEqual(normalizeDisabledSites("youtube.com"), []);
  assert.deepEqual(normalizeDisabledSites(undefined), []);
});

// --- Settings -----------------------------------------------------------------

test("normalizeFloatingButtonSettings applies defaults", () => {
  assert.deepEqual(normalizeFloatingButtonSettings({}), {
    enabled: true,
    position: "top-right",
    disabledSites: [],
  });
  assert.deepEqual(
    normalizeFloatingButtonSettings({
      [FLOATING_BUTTON_ENABLED_KEY]: false,
      [FLOATING_BUTTON_POSITION_KEY]: "bottom-left",
      [FLOATING_BUTTON_DISABLED_SITES_KEY]: ["www.x.com"],
    }),
    { enabled: false, position: "bottom-left", disabledSites: ["x.com"] }
  );
  // A bogus stored position falls back instead of breaking positioning.
  assert.equal(
    normalizeFloatingButtonSettings({ [FLOATING_BUTTON_POSITION_KEY]: "middle" }).position,
    "top-right"
  );
});

test("normalizeFloatingButtonPosition only accepts the four corners", () => {
  for (const pos of FLOATING_BUTTON_POSITIONS) {
    assert.equal(normalizeFloatingButtonPosition(pos), pos);
  }
  assert.equal(normalizeFloatingButtonPosition("center"), "top-right");
  assert.equal(normalizeFloatingButtonPosition(undefined), "top-right");
});

function fakeStorage(initial = {}) {
  const data = { ...initial };
  return {
    data,
    get: async (keys) => {
      const out = {};
      for (const key of Array.isArray(keys) ? keys : [keys]) {
        if (key in data) out[key] = data[key];
      }
      return out;
    },
    set: async (patch) => {
      Object.assign(data, patch);
    },
  };
}

test("load/save settings round-trip through storage", async () => {
  const storage = fakeStorage();
  assert.deepEqual(await loadFloatingButtonSettings(storage), {
    enabled: true,
    position: "top-right",
    disabledSites: [],
  });

  const saved = await saveFloatingButtonSettings(
    { enabled: false, position: "bottom-right", disabledSites: ["www.tiktok.com"] },
    storage
  );
  assert.deepEqual(saved, {
    enabled: false,
    position: "bottom-right",
    disabledSites: ["tiktok.com"],
  });
  assert.equal(storage.data[FLOATING_BUTTON_ENABLED_KEY], false);
  assert.equal(storage.data[FLOATING_BUTTON_POSITION_KEY], "bottom-right");
  assert.deepEqual(storage.data[FLOATING_BUTTON_DISABLED_SITES_KEY], ["tiktok.com"]);

  // Partial patches keep the other fields.
  const patched = await saveFloatingButtonSettings({ enabled: true }, storage);
  assert.deepEqual(patched, {
    enabled: true,
    position: "bottom-right",
    disabledSites: ["tiktok.com"],
  });
  assert.deepEqual(await loadFloatingButtonSettings(storage), patched);
});

test("shouldShowFloatingButton honours the global toggle and the site list", () => {
  const base = { enabled: true, position: "top-right", disabledSites: ["tiktok.com"] };
  assert.equal(shouldShowFloatingButton(base, "https://www.youtube.com/watch?v=1"), true);
  assert.equal(shouldShowFloatingButton(base, "https://www.tiktok.com/@a/video/1"), false);
  assert.equal(
    shouldShowFloatingButton({ ...base, enabled: false }, "https://www.youtube.com/watch?v=1"),
    false
  );
  assert.equal(shouldShowFloatingButton(null, "https://www.youtube.com/watch?v=1"), false);
});

// --- Dropdown menu model --------------------------------------------------------

test("buildFloatingButtonMenu lists the four actions with the current domain", () => {
  const menu = buildFloatingButtonMenu("https://www.instagram.com/reel/abc/");
  assert.deepEqual(
    menu.map((item) => item.id),
    ["download", "hide-video", "never-site", "settings"]
  );
  assert.equal(menu[0].label, "Download video");
  assert.equal(menu[1].label, "Hide on this video");
  assert.equal(menu[2].label, "Never on instagram.com");
  assert.equal(menu[3].label, "Button settings...");
});

// --- Hide on this video ---------------------------------------------------------

test("videoKeyFor prefers the video source over the page URL", () => {
  assert.equal(
    videoKeyFor({ src: "https://cdn.example.com/v.mp4", pageUrl: "https://example.com/watch" }),
    "src:https://cdn.example.com/v.mp4"
  );
  assert.equal(
    videoKeyFor({ src: "", pageUrl: "https://example.com/watch" }),
    "page:https://example.com/watch"
  );
  assert.equal(videoKeyFor({}), "page:");
});

test("HiddenVideos tracks hidden keys for the page session", () => {
  const hidden = new HiddenVideos();
  const key = videoKeyFor({ src: "https://cdn.example.com/v.mp4", pageUrl: "https://example.com/" });
  assert.equal(hidden.isHidden(key), false);
  hidden.hide(key);
  assert.equal(hidden.isHidden(key), true);
  assert.equal(hidden.size, 1);
  hidden.hide(key);
  assert.equal(hidden.size, 1);
  hidden.hide("");
  assert.equal(hidden.size, 1);
  hidden.clear();
  assert.equal(hidden.isHidden(key), false);
});

// --- Corner positioning ---------------------------------------------------------

const RECT = { top: 100, left: 200, right: 1000, bottom: 550 };
const SIZE = { width: 130, height: 34 };
const VIEW = { width: 1280, height: 800 };

test("floatingButtonCornerStyle pins the button inside the requested corner", () => {
  assert.deepEqual(floatingButtonCornerStyle("top-right", RECT, SIZE, VIEW), {
    top: "112px",
    left: "858px",
  });
  assert.deepEqual(floatingButtonCornerStyle("top-left", RECT, SIZE, VIEW), {
    top: "112px",
    left: "212px",
  });
  assert.deepEqual(floatingButtonCornerStyle("bottom-right", RECT, SIZE, VIEW), {
    top: "504px",
    left: "858px",
  });
  assert.deepEqual(floatingButtonCornerStyle("bottom-left", RECT, SIZE, VIEW), {
    top: "504px",
    left: "212px",
  });
});

test("floatingButtonCornerStyle clamps to the viewport and defaults bad positions", () => {
  const offscreen = { top: -50, left: -80, right: 5000, bottom: 4000 };
  const style = floatingButtonCornerStyle("nowhere", offscreen, SIZE, VIEW);
  assert.equal(style.top, "0px");
  assert.equal(style.left, `${1280 - 130}px`);
});

// --- Registration matches --------------------------------------------------------

test("FLOATING_BUTTON_MATCHES covers the five named sites and stays host-scoped", () => {
  for (const pattern of [
    "*://*.youtube.com/*",
    "*://*.tiktok.com/*",
    "*://*.instagram.com/*",
    "*://*.facebook.com/*",
    "*://*.x.com/*",
  ]) {
    assert.ok(FLOATING_BUTTON_MATCHES.includes(pattern), `missing ${pattern}`);
  }
  assert.ok(!FLOATING_BUTTON_MATCHES.includes("*://*/*"));
  assert.ok(!FLOATING_BUTTON_MATCHES.includes("<all_urls>"));
});

// --- Hidden-video persistence -------------------------------------------------

test("normalizeHiddenVideos drops junk, dedupes by key and sorts newest first", () => {
  const out = normalizeHiddenVideos([
    { key: "page:https://example.com/a", hiddenAt: 100 },
    { key: "src:https://cdn.example.com/v.mp4", hiddenAt: 300, title: "Clip" },
    { key: "page:https://example.com/a", hiddenAt: 200 },
    { key: "bogus", hiddenAt: 999 },
    { key: "src:", hiddenAt: 999 },
    "src:https://cdn.example.com/other.mp4",
    null,
    42,
  ]);
  assert.deepEqual(
    out.map((e) => e.key),
    ["src:https://cdn.example.com/v.mp4", "page:https://example.com/a"]
  );
  // The later entry for the same key wins.
  assert.equal(out[1].hiddenAt, 200);
  // url defaults to the key without its prefix.
  assert.equal(out[0].url, "https://cdn.example.com/v.mp4");
  assert.equal(out[0].title, "Clip");
  assert.deepEqual(normalizeHiddenVideos("nope"), []);
  assert.deepEqual(normalizeHiddenVideos(undefined), []);
});

test("hidden videos: add / check / remove round-trip on plain lists", () => {
  let list = [];
  list = addHiddenVideo(list, {
    key: videoKeyFor({ src: "https://cdn.example.com/v.mp4", pageUrl: "https://example.com/" }),
    pageUrl: "https://example.com/",
    hiddenAt: 10,
  });
  assert.equal(list.length, 1);
  assert.equal(isVideoHidden(list, "src:https://cdn.example.com/v.mp4"), true);
  assert.equal(isVideoHidden(list, "src:https://cdn.example.com/other.mp4"), false);
  // Re-hiding the same video updates instead of duplicating.
  list = addHiddenVideo(list, { key: "src:https://cdn.example.com/v.mp4", hiddenAt: 20 });
  assert.equal(list.length, 1);
  assert.equal(list[0].hiddenAt, 20);
  list = removeHiddenVideo(list, "src:https://cdn.example.com/v.mp4");
  assert.deepEqual(list, []);
});

test("hidden videos survive a storage round-trip (hide persists across reloads)", async () => {
  const storage = fakeStorage();
  const stored = await hideVideoPersisted(
    {
      src: "https://cdn.example.com/v.mp4",
      pageUrl: "https://www.youtube.com/watch?v=abc",
      title: "Some video",
      hiddenAt: 1234,
    },
    storage
  );
  assert.equal(stored.length, 1);
  // The raw stored value is the normalised entry list under its own key.
  assert.deepEqual(storage.data[FLOATING_BUTTON_HIDDEN_VIDEOS_KEY], stored);
  assert.equal(stored[0].key, "src:https://cdn.example.com/v.mp4");
  assert.equal(stored[0].pageUrl, "https://www.youtube.com/watch?v=abc");

  // A fresh load (what a reloaded page's button consults) still hides it.
  const reloaded = await loadHiddenVideos(storage);
  assert.deepEqual(reloaded, stored);
  assert.equal(isVideoHidden(reloaded, "src:https://cdn.example.com/v.mp4"), true);
  const hidden = new HiddenVideos(reloaded.map((e) => e.key));
  assert.equal(hidden.isHidden("src:https://cdn.example.com/v.mp4"), true);

  // A src-less video keys by page and also persists.
  await hideVideoPersisted(
    { src: "", pageUrl: "https://example.com/watch/1", hiddenAt: 2000 },
    storage
  );
  const after = await loadHiddenVideos(storage);
  assert.equal(after.length, 2);
  assert.equal(isVideoHidden(after, "page:https://example.com/watch/1"), true);

  // Unhide removes exactly that entry from storage.
  const afterUnhide = await unhideVideoPersisted("src:https://cdn.example.com/v.mp4", storage);
  assert.equal(afterUnhide.length, 1);
  assert.equal(isVideoHidden(await loadHiddenVideos(storage), "page:https://example.com/watch/1"), true);
});

test("saveHiddenVideos writes the normalised list and nothing else", async () => {
  const storage = fakeStorage();
  const saved = await saveHiddenVideos(
    [{ key: "page:https://example.com/x", hiddenAt: 5 }, { key: "junk" }],
    storage
  );
  assert.equal(saved.length, 1);
  assert.deepEqual(Object.keys(storage.data), [FLOATING_BUTTON_HIDDEN_VIDEOS_KEY]);
});

// --- Download choices and send payload -----------------------------------------

test("normalizeDownloadSelection defaults to best video / Opus / best audio", () => {
  assert.deepEqual(normalizeDownloadSelection(undefined), {
    quality: "best",
    audioFormat: "opus",
    audioQuality: "best",
  });
  assert.deepEqual(normalizeDownloadSelection({}), {
    quality: "best",
    audioFormat: "opus",
    audioQuality: "best",
  });
  assert.deepEqual(
    normalizeDownloadSelection({ quality: "720p", audioFormat: "mp3", audioQuality: "128k" }),
    { quality: "720p", audioFormat: "mp3", audioQuality: "128k" }
  );
  // Unknown values fall back per-field instead of travelling to the app.
  assert.deepEqual(
    normalizeDownloadSelection({ quality: "8k", audioFormat: "flac", audioQuality: "999k" }),
    { quality: "best", audioFormat: "opus", audioQuality: "best" }
  );
});

test("the offered qualities and formats are the sensible sets", () => {
  assert.deepEqual(
    FLOATING_BUTTON_VIDEO_QUALITIES.map((q) => q.id),
    ["best", "2160p", "1440p", "1080p", "720p", "480p", "360p"]
  );
  assert.deepEqual(
    FLOATING_BUTTON_AUDIO_FORMATS.map((f) => f.id),
    ["opus", "aac", "mp3"]
  );
  assert.equal(FLOATING_BUTTON_AUDIO_FORMATS[0].id, "opus");
  assert.deepEqual(
    FLOATING_BUTTON_AUDIO_QUALITIES.map((q) => q.id),
    ["best", "192k", "128k", "96k"]
  );
});

test("buildFloatingButtonSendMessage: video choice payload", () => {
  const msg = buildFloatingButtonSendMessage({
    url: "https://www.youtube.com/watch?v=abc",
    platform: "youtube",
    referer: "https://www.youtube.com/watch?v=abc",
    title: "Some video",
    mode: "video",
    selection: { quality: "1080p" },
  });
  assert.deepEqual(msg, {
    type: "sendToLibreGet",
    url: "https://www.youtube.com/watch?v=abc",
    platform: "youtube",
    referer: "https://www.youtube.com/watch?v=abc",
    title: "Some video",
    download: { mode: "video", quality: "1080p", audioFormat: "opus", audioQuality: "best" },
  });
});

test("buildFloatingButtonSendMessage: audio and both payloads", () => {
  const base = { url: "https://example.com/v", platform: "generic", referer: "", title: "" };
  const audio = buildFloatingButtonSendMessage({
    ...base,
    mode: "audio",
    selection: { audioFormat: "mp3", audioQuality: "192k" },
  });
  assert.deepEqual(audio.download, {
    mode: "audio",
    quality: "best",
    audioFormat: "mp3",
    audioQuality: "192k",
  });

  const both = buildFloatingButtonSendMessage({
    ...base,
    mode: "both",
    selection: { quality: "720p", audioFormat: "aac", audioQuality: "128k" },
  });
  assert.deepEqual(both.download, {
    mode: "both",
    quality: "720p",
    audioFormat: "aac",
    audioQuality: "128k",
  });
});

test("buildFloatingButtonSendMessage: no mode keeps the legacy message shape", () => {
  const msg = buildFloatingButtonSendMessage({
    url: "https://example.com/v",
    platform: "generic",
    referer: "https://example.com/v",
    title: "t",
  });
  assert.deepEqual(msg, {
    type: "sendToLibreGet",
    url: "https://example.com/v",
    platform: "generic",
    referer: "https://example.com/v",
    title: "t",
  });
  assert.ok(!("download" in msg));
});

test("normalizeSendDownload rejects non-floating-button sends", () => {
  assert.equal(normalizeSendDownload(undefined), null);
  assert.equal(normalizeSendDownload(null), null);
  assert.equal(normalizeSendDownload("video"), null);
  assert.equal(normalizeSendDownload({}), null);
  assert.equal(normalizeSendDownload({ mode: "everything" }), null);
  assert.deepEqual(buildSendDownload("both", { quality: "480p" }), {
    mode: "both",
    quality: "480p",
    audioFormat: "opus",
    audioQuality: "best",
  });
  assert.equal(buildSendDownload("nope", {}), null);
});

// --- Upgraded menu model ---------------------------------------------------------

test("buildFloatingButtonDownloadMenu: actions, option groups, then the original items", () => {
  const menu = buildFloatingButtonDownloadMenu("https://www.youtube.com/watch?v=1", {
    quality: "720p",
    audioFormat: "mp3",
    audioQuality: "best",
  });
  assert.deepEqual(
    menu.map((item) => item.id),
    [
      "download",
      "video-quality",
      "download-audio",
      "audio-format",
      "audio-quality",
      "download-both",
      "hide-video",
      "never-site",
      "settings",
    ]
  );
  assert.equal(menu[0].label, "Download video");
  assert.equal(menu[2].label, "Download audio");
  assert.equal(menu[5].label, "Download both");
  // The pre-existing items keep their ids, labels and order.
  assert.equal(menu[6].label, "Hide on this video");
  assert.equal(menu[7].label, "Never on youtube.com");
  assert.equal(menu[8].label, "Button settings...");

  const quality = menu[1];
  assert.equal(quality.kind, "options");
  assert.deepEqual(
    quality.options.filter((o) => o.selected).map((o) => o.id),
    ["720p"]
  );
  const format = menu[3];
  assert.deepEqual(
    format.options.filter((o) => o.selected).map((o) => o.id),
    ["mp3"]
  );
});

test("buildFloatingButtonDownloadMenu defaults mark best / Opus / best selected", () => {
  const menu = buildFloatingButtonDownloadMenu("youtube.com");
  const selectedOf = (id) =>
    menu.find((i) => i.id === id).options.filter((o) => o.selected).map((o) => o.id);
  assert.deepEqual(selectedOf("video-quality"), ["best"]);
  assert.deepEqual(selectedOf("audio-format"), ["opus"]);
  assert.deepEqual(selectedOf("audio-quality"), ["best"]);
});

// --- Options-page freshness -------------------------------------------------------

test("floatingButtonStorageChangeAffectsLists only fires for the two list keys, local area", () => {
  assert.equal(
    floatingButtonStorageChangeAffectsLists(
      { [FLOATING_BUTTON_DISABLED_SITES_KEY]: { newValue: ["youtube.com"] } },
      "local"
    ),
    true
  );
  assert.equal(
    floatingButtonStorageChangeAffectsLists(
      { [FLOATING_BUTTON_HIDDEN_VIDEOS_KEY]: { newValue: [] } },
      "local"
    ),
    true
  );
  assert.equal(
    floatingButtonStorageChangeAffectsLists(
      { [FLOATING_BUTTON_ENABLED_KEY]: { newValue: false } },
      "local"
    ),
    false
  );
  assert.equal(
    floatingButtonStorageChangeAffectsLists(
      { [FLOATING_BUTTON_DISABLED_SITES_KEY]: { newValue: [] } },
      "sync"
    ),
    false
  );
  assert.equal(floatingButtonStorageChangeAffectsLists(null, "local"), false);
  assert.equal(floatingButtonStorageChangeAffectsLists(undefined, "local"), false);
});

class FakeEventTarget {
  #listeners = new Map();
  addEventListener(type, fn) {
    if (!this.#listeners.has(type)) this.#listeners.set(type, new Set());
    this.#listeners.get(type).add(fn);
  }
  removeEventListener(type, fn) {
    this.#listeners.get(type)?.delete(fn);
  }
  dispatch(type) {
    for (const fn of this.#listeners.get(type) ?? []) fn();
  }
}

function fakeStorageEvents() {
  const listeners = new Set();
  return {
    onChanged: {
      addListener: (fn) => listeners.add(fn),
      removeListener: (fn) => listeners.delete(fn),
    },
    fire(changes, areaName) {
      for (const fn of listeners) fn(changes, areaName);
    },
    get size() {
      return listeners.size;
    },
  };
}

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

test("options lists re-read on storage change, focus and visibility — and only then", async () => {
  const storageEvents = fakeStorageEvents();
  const windowTarget = new FakeEventTarget();
  const documentTarget = new FakeEventTarget();
  documentTarget.visibilityState = "hidden";
  let refreshes = 0;
  const unwatch = watchFloatingButtonLists({
    storage: storageEvents,
    windowTarget,
    documentTarget,
    refresh: async () => {
      refreshes++;
    },
  });

  // A blocked site written from the page's button menu refreshes the list.
  storageEvents.fire({ [FLOATING_BUTTON_DISABLED_SITES_KEY]: { newValue: ["youtube.com"] } }, "local");
  await tick();
  assert.equal(refreshes, 1);

  // A hidden video written elsewhere refreshes too.
  storageEvents.fire({ [FLOATING_BUTTON_HIDDEN_VIDEOS_KEY]: { newValue: [] } }, "local");
  await tick();
  assert.equal(refreshes, 2);

  // Unrelated keys and other storage areas do not.
  storageEvents.fire({ [FLOATING_BUTTON_ENABLED_KEY]: { newValue: true } }, "local");
  storageEvents.fire({ [FLOATING_BUTTON_DISABLED_SITES_KEY]: { newValue: [] } }, "sync");
  await tick();
  assert.equal(refreshes, 2);

  // Regaining focus re-reads.
  windowTarget.dispatch("focus");
  await tick();
  assert.equal(refreshes, 3);

  // Becoming visible re-reads; becoming hidden does not.
  documentTarget.dispatch("visibilitychange");
  await tick();
  assert.equal(refreshes, 3);
  documentTarget.visibilityState = "visible";
  documentTarget.dispatch("visibilitychange");
  await tick();
  assert.equal(refreshes, 4);

  // After unwatch, nothing fires.
  unwatch();
  assert.equal(storageEvents.size, 0);
  storageEvents.fire({ [FLOATING_BUTTON_DISABLED_SITES_KEY]: { newValue: [] } }, "local");
  windowTarget.dispatch("focus");
  await tick();
  assert.equal(refreshes, 4);
});
