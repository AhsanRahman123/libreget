import test from "node:test";
import assert from "node:assert/strict";

import {
  MAX_MEDIA_PER_PAGE,
  MAX_PENDING_REQUESTS,
  compactMediaEntry,
  filterRequestHeaders,
  isIgnoredResourceType,
  mergeStoredMedia,
  needsStoredCompaction,
  trimPageMedia,
  trimPendingRequests,
} from "../src/media-sniffer.js";

function pendingOfSize(size) {
  const map = new Map();
  for (let i = 0; i < size; i++) map.set(`req-${i}`, { tabId: 1 });
  return map;
}

test("trimPendingRequests leaves a map under the cap untouched", () => {
  const pending = pendingOfSize(10);
  assert.equal(trimPendingRequests(pending, 16), 0);
  assert.equal(pending.size, 10);
});

test("trimPendingRequests drops the oldest half once the cap is exceeded", () => {
  const pending = pendingOfSize(17);
  assert.equal(trimPendingRequests(pending, 16), 8);
  assert.equal(pending.size, 9);
  assert.equal(pending.has("req-0"), false);
  assert.equal(pending.has("req-7"), false);
  assert.equal(pending.has("req-8"), true);
  assert.equal(pending.has("req-16"), true);
});

test("trimPendingRequests keeps a leaking map bounded across many rounds", () => {
  const pending = new Map();
  for (let i = 0; i < 20_000; i++) {
    pending.set(`req-${i}`, { tabId: 1 });
    trimPendingRequests(pending, 64);
    assert.ok(pending.size <= 64);
  }
  assert.ok(pending.has("req-19999"));
});

test("MAX_PENDING_REQUESTS is the documented default", () => {
  assert.equal(MAX_PENDING_REQUESTS, 4096);
  const pending = pendingOfSize(MAX_PENDING_REQUESTS + 1);
  assert.equal(trimPendingRequests(pending), 2048);
});

test("mergeStoredMedia fills an empty page from storage", () => {
  const target = new Map();
  const added = mergeStoredMedia(target, "https://example.com/watch", [
    ["https://cdn.example.com/a.m3u8", { url: "https://cdn.example.com/a.m3u8" }],
    ["https://cdn.example.com/b.mp4", { url: "https://cdn.example.com/b.mp4" }],
  ]);

  assert.equal(added, 2);
  assert.equal(target.get("https://example.com/watch").size, 2);
});

test("mergeStoredMedia never drops a detection that arrived first", () => {
  // The exact shape of a service-worker wake-up: the request that woke the
  // worker is recorded while the storage read is still in flight.
  const live = { url: "https://cdn.example.com/a.m3u8", detectedAt: 2000, live: true };
  const stored = { url: "https://cdn.example.com/a.m3u8", detectedAt: 1000, live: false };
  const target = new Map([["https://example.com/watch", new Map([[live.url, live]])]]);

  const added = mergeStoredMedia(target, "https://example.com/watch", [
    [stored.url, stored],
    ["https://cdn.example.com/old.mp4", { url: "https://cdn.example.com/old.mp4" }],
  ]);

  const page = target.get("https://example.com/watch");
  assert.equal(added, 1);
  assert.equal(page.size, 2);
  // The live entry is the fresher one and must survive the restore.
  assert.equal(page.get(live.url), live);
  assert.equal(page.get(live.url).live, true);
});

test("mergeStoredMedia leaves other pages untouched", () => {
  const other = new Map([["https://cdn.example.com/x.mp4", { url: "x" }]]);
  const target = new Map([["https://other.com/page", other]]);
  mergeStoredMedia(target, "https://example.com/watch", []);

  assert.equal(target.get("https://other.com/page"), other);
  assert.equal(target.size, 2);
});

test("trimPageMedia caps a page map to MAX_MEDIA_PER_PAGE keeping newest", () => {
  assert.equal(MAX_MEDIA_PER_PAGE, 50);
  const page = new Map();
  for (let i = 0; i < 65; i++) page.set(`https://cdn.example.com/v${i}.mp4`, { url: i });

  const dropped = trimPageMedia(page, 50);
  assert.equal(dropped, 15);
  assert.equal(page.size, 50);
  assert.equal(page.has("https://cdn.example.com/v0.mp4"), false);
  assert.equal(page.has("https://cdn.example.com/v14.mp4"), false);
  assert.equal(page.has("https://cdn.example.com/v15.mp4"), true);
  assert.equal(page.has("https://cdn.example.com/v64.mp4"), true);
});

test("mergeStoredMedia respects max cap while preserving existing live detections", () => {
  const live = { url: "https://cdn.example.com/live.mp4", live: true };
  const target = new Map([["https://example.com/", new Map([[live.url, live]])]]);
  const stored = Array.from({ length: 10 }, (_, i) => [
    `https://cdn.example.com/old-${i}.mp4`,
    { url: `https://cdn.example.com/old-${i}.mp4` },
  ]);

  const added = mergeStoredMedia(target, "https://example.com/", stored, 4);
  const page = target.get("https://example.com/");
  assert.equal(added, 3);
  assert.equal(page.size, 4);
  assert.equal(page.get(live.url), live);
});

test("filterRequestHeaders retains only allowlisted download headers", () => {
  const kept = filterRequestHeaders([
    { name: "User-Agent", value: "Mozilla/5.0" },
    { name: "Accept-Language", value: "en-US" },
    { name: "Referer", value: "https://www.instagram.com/" },
    { name: "Cookie", value: "sessionid=123" },
    { name: "Sec-Fetch-Mode", value: "cors" },
    { name: "X-Auth-Token", value: "tok" },
    { name: "X-Requested-With", value: "XMLHttpRequest" },
  ]);

  assert.deepEqual(kept, [
    { name: "Referer", value: "https://www.instagram.com/" },
    { name: "Cookie", value: "sessionid=123" },
    { name: "X-Auth-Token", value: "tok" },
  ]);
  assert.deepEqual(filterRequestHeaders(null), []);
});

test("mergeStoredMedia keeps newest entries when stored exceeds cap and strips legacy headers", () => {
  const live = { url: "https://cdn.example.com/live.mp4", live: true };
  const target = new Map([["https://example.com/", new Map([[live.url, live]])]]);
  const stored = Array.from({ length: 10 }, (_, i) => [
    `https://cdn.example.com/old-${i}.mp4`,
    {
      url: `https://cdn.example.com/old-${i}.mp4`,
      requestHeaders: [
        { name: "User-Agent", value: "ua" },
        { name: "Referer", value: "https://example.com/" },
      ],
      responseHeaders: [{ name: "Server", value: "nginx" }],
    },
  ]);

  const added = mergeStoredMedia(target, "https://example.com/", stored, 4);
  const page = target.get("https://example.com/");
  assert.equal(added, 3);
  assert.deepEqual([...page.keys()], [
    "https://cdn.example.com/old-7.mp4",
    "https://cdn.example.com/old-8.mp4",
    "https://cdn.example.com/old-9.mp4",
    "https://cdn.example.com/live.mp4",
  ]);
  assert.equal(page.get(live.url), live);
  assert.deepEqual(page.get("https://cdn.example.com/old-9.mp4").responseHeaders, []);
  assert.deepEqual(page.get("https://cdn.example.com/old-9.mp4").requestHeaders, [
    { name: "Referer", value: "https://example.com/" },
  ]);
});

test("compactMediaEntry returns same reference when already clean and strips legacy bloat", () => {
  const clean = {
    url: "https://cdn.example.com/a.mp4",
    requestHeaders: [{ name: "Referer", value: "https://example.com/" }],
    responseHeaders: [],
  };
  assert.equal(compactMediaEntry(clean), clean);

  const dirty = {
    url: "https://cdn.example.com/b.mp4",
    requestHeaders: [
      { name: "Sec-Fetch-Site", value: "same-site" },
      { name: "Cookie", value: "c=1" },
    ],
    responseHeaders: [{ name: "ETag", value: "abc" }],
  };
  const compacted = compactMediaEntry(dirty);
  assert.notEqual(compacted, dirty);
  assert.deepEqual(compacted.requestHeaders, [{ name: "Cookie", value: "c=1" }]);
  assert.deepEqual(compacted.responseHeaders, []);
});

test("needsStoredCompaction detects oversized pages and legacy unstripped headers", () => {
  const cleanEntries = Array.from({ length: 3 }, (_, i) => [
    `https://cdn.example.com/${i}.mp4`,
    { url: `https://cdn.example.com/${i}.mp4`, requestHeaders: [], responseHeaders: [] },
  ]);
  assert.equal(needsStoredCompaction(cleanEntries, 5), false);
  assert.equal(needsStoredCompaction(cleanEntries, 2), true);
  assert.equal(
    needsStoredCompaction(
      [
        [
          "https://cdn.example.com/0.mp4",
          { url: "https://cdn.example.com/0.mp4", responseHeaders: [{ name: "Age", value: "1" }] },
        ],
      ],
      5
    ),
    true
  );
});

test("isIgnoredResourceType skips non-media page assets while preserving media and XHR", () => {
  for (const type of ["image", "imageset", "stylesheet", "font", "ping", "beacon", "csp_report", "websocket"]) {
    assert.equal(isIgnoredResourceType(type), true);
  }
  for (const type of ["media", "xmlhttprequest", "other", "main_frame", "sub_frame", "object", undefined]) {
    assert.equal(isIgnoredResourceType(type), false);
  }
});

test("recordDetectedMedia, onSuspend flush, and restoreMedia keep storage bounded and compacted", async () => {
  const storageBacking = {
    "media_page:https://www.instagram.com/": {
      savedAt: Date.now(),
      media: Array.from({ length: MAX_MEDIA_PER_PAGE + 15 }, (_, i) => [
        `https://scontent.cdninstagram.com/v${i}.mp4`,
        {
          url: `https://scontent.cdninstagram.com/v${i}.mp4`,
          detectedAt: 1000 + i,
          requestHeaders: [
            { name: "User-Agent", value: "Mozilla/5.0" },
            { name: "Referer", value: "https://www.instagram.com/" },
          ],
          responseHeaders: [{ name: "X-FB-Debug", value: "huge" }],
        },
      ]),
    },
  };
  let setCalls = 0;
  let suspendHandler = null;
  const previousChrome = globalThis.chrome;
  try {
    globalThis.chrome = {
      storage: {
        local: {
          get: async (key) => (typeof key === "string" ? { [key]: storageBacking[key] } : { ...storageBacking }),
          set: async (obj) => {
            setCalls++;
            Object.assign(storageBacking, obj);
          },
          remove: async (keys) => {
            const list = Array.isArray(keys) ? keys : [keys];
            for (const k of list) delete storageBacking[k];
          },
        },
      },
      tabs: {
        get: async (tabId) => ({ id: tabId, url: "https://x.com/home?foo=bar" }),
        onRemoved: { addListener: () => {} },
        onUpdated: { addListener: () => {} },
      },
      webRequest: {
        onSendHeaders: { addListener: () => {} },
        onHeadersReceived: { addListener: () => {} },
        onErrorOccurred: { addListener: () => {} },
      },
      runtime: {
        onSuspend: { addListener: (fn) => { suspendHandler = fn; } },
      },
    };

    const url = new URL("../src/media-sniffer.js", import.meta.url);
    url.searchParams.set("_t", String(Math.random()));
    const mod = await import(url.href);

    mod.registerSnifferListeners(() => {});
    assert.equal(typeof suspendHandler, "function");

    await mod.restoreMedia();
    for (let i = 0; i < MAX_MEDIA_PER_PAGE + 12; i++) {
      const ok = await mod.recordDetectedMedia(7, {
        url: `https://video.twimg.com/v${i}.mp4`,
        detectedAt: 5000 + i,
        requestHeaders: [],
        responseHeaders: [],
      });
      assert.equal(ok, true);
    }

    assert.equal(setCalls, 0);
    suspendHandler();
    assert.equal(setCalls, 2);

    const igStored = storageBacking["media_page:https://www.instagram.com/"];
    assert.equal(igStored.media.length, MAX_MEDIA_PER_PAGE);
    assert.equal(igStored.media[0][0], "https://scontent.cdninstagram.com/v15.mp4");
    assert.deepEqual(igStored.media[0][1].responseHeaders, []);
    assert.deepEqual(igStored.media[0][1].requestHeaders, [
      { name: "Referer", value: "https://www.instagram.com/" },
    ]);

    const xStored = storageBacking["media_page:https://x.com/home"];
    assert.equal(xStored.media.length, MAX_MEDIA_PER_PAGE);
    assert.equal(xStored.media[0][0], "https://video.twimg.com/v12.mp4");
    assert.equal(xStored.media[MAX_MEDIA_PER_PAGE - 1][0], `https://video.twimg.com/v${MAX_MEDIA_PER_PAGE + 11}.mp4`);
  } finally {
    if (previousChrome === undefined) delete globalThis.chrome;
    else globalThis.chrome = previousChrome;
  }
});
