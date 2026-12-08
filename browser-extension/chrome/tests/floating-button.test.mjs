import test from "node:test";
import assert from "node:assert/strict";

import {
  FLOATING_BUTTON_DISABLED_SITES_KEY,
  FLOATING_BUTTON_ENABLED_KEY,
  FLOATING_BUTTON_MATCHES,
  FLOATING_BUTTON_POSITION_KEY,
  FLOATING_BUTTON_POSITIONS,
  HiddenVideos,
  addDisabledSite,
  buildFloatingButtonMenu,
  floatingButtonCornerStyle,
  isSiteDisabled,
  loadFloatingButtonSettings,
  normalizeDisabledSites,
  normalizeFloatingButtonPosition,
  normalizeFloatingButtonSettings,
  normalizeSiteDomain,
  removeDisabledSite,
  saveFloatingButtonSettings,
  shouldShowFloatingButton,
  videoKeyFor,
} from "../src/floating-button.js";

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
