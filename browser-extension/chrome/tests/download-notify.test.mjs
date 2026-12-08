import test from "node:test";
import assert from "node:assert/strict";

import {
  DOWNLOAD_STARTED_NOTIFICATION_ID,
  DOWNLOAD_STARTED_TITLE,
  buildDownloadStartedNotification,
  notifyDownloadStarted,
  shouldNotifyDownloadStarted,
} from "../src/download-notify.js";

test("shouldNotifyDownloadStarted fires only on success with the Open-app toggle OFF", () => {
  assert.equal(shouldNotifyDownloadStarted({ ok: true, openApp: false }), true);
  // Toggle ON: the app window opening is the signal — no notification.
  assert.equal(shouldNotifyDownloadStarted({ ok: true, openApp: true }), false);
  // Failed sends never notify, whatever the toggle says.
  assert.equal(shouldNotifyDownloadStarted({ ok: false, openApp: false }), false);
  assert.equal(shouldNotifyDownloadStarted({ ok: false, openApp: true }), false);
  // Unknown toggle state is not "OFF".
  assert.equal(shouldNotifyDownloadStarted({ ok: true, openApp: undefined }), false);
  assert.equal(shouldNotifyDownloadStarted({}), false);
  assert.equal(shouldNotifyDownloadStarted(), false);
});

test("buildDownloadStartedNotification uses the page title, falling back to the URL", () => {
  const withTitle = buildDownloadStartedNotification({
    title: "  Some Video — YouTube ",
    url: "https://www.youtube.com/watch?v=abc",
    iconUrl: "chrome-extension://id/icons/active-128.png",
  });
  assert.equal(withTitle.type, "basic");
  assert.equal(withTitle.title, DOWNLOAD_STARTED_TITLE);
  assert.equal(withTitle.message, "Some Video — YouTube");
  assert.equal(withTitle.iconUrl, "chrome-extension://id/icons/active-128.png");

  const noTitle = buildDownloadStartedNotification({
    title: "   ",
    url: "https://www.tiktok.com/@a/video/1",
  });
  assert.equal(noTitle.message, "https://www.tiktok.com/@a/video/1");

  const nothing = buildDownloadStartedNotification({});
  assert.equal(nothing.message, DOWNLOAD_STARTED_TITLE);
});

function fakeNotifications() {
  const calls = [];
  return {
    calls,
    create: async (id, options) => {
      calls.push({ id, options });
      return id;
    },
  };
}

test("notifyDownloadStarted creates a notification when the toggle is OFF", async () => {
  const notifications = fakeNotifications();
  const result = await notifyDownloadStarted({
    ok: true,
    openApp: false,
    title: "A video",
    url: "https://www.youtube.com/watch?v=abc",
    iconUrl: "icon.png",
    notifications,
  });
  assert.deepEqual(result, { notified: true });
  assert.equal(notifications.calls.length, 1);
  assert.equal(notifications.calls[0].id, DOWNLOAD_STARTED_NOTIFICATION_ID);
  assert.equal(notifications.calls[0].options.title, "Download started");
  assert.equal(notifications.calls[0].options.message, "A video");
});

test("notifyDownloadStarted stays silent when the toggle is ON", async () => {
  const notifications = fakeNotifications();
  const result = await notifyDownloadStarted({
    ok: true,
    openApp: true,
    title: "A video",
    url: "https://www.youtube.com/watch?v=abc",
    notifications,
  });
  assert.deepEqual(result, { notified: false, reason: "open-app-on" });
  assert.equal(notifications.calls.length, 0);
});

test("notifyDownloadStarted stays silent for a failed send", async () => {
  const notifications = fakeNotifications();
  const result = await notifyDownloadStarted({
    ok: false,
    openApp: false,
    title: "A video",
    url: "https://www.youtube.com/watch?v=abc",
    notifications,
  });
  assert.deepEqual(result, { notified: false, reason: "send-failed" });
  assert.equal(notifications.calls.length, 0);
});

test("notifyDownloadStarted tolerates a missing notifications API", async () => {
  const result = await notifyDownloadStarted({
    ok: true,
    openApp: false,
    title: "A video",
    url: "https://example.com/v",
    notifications: null,
  });
  // Under node --test there is no chrome/browser global either.
  assert.deepEqual(result, { notified: false, reason: "notifications-api-unavailable" });
});

test("notifyDownloadStarted never throws when create() rejects", async () => {
  const notifications = {
    create: async () => {
      throw new Error("denied");
    },
  };
  const result = await notifyDownloadStarted({
    ok: true,
    openApp: false,
    title: "A video",
    url: "https://example.com/v",
    notifications,
  });
  assert.deepEqual(result, { notified: false, reason: "create-failed" });
});
