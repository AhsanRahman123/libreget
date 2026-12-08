// "Download started" notification for sends that leave no other trace.
//
// When the user's "Open app when downloading" toggle is ON (#245), the
// LibreGet window opening *is* the confirmation. When it is OFF, the send
// succeeds silently — the bridge/scheme hand-off happens entirely in the
// background — so without this the user cannot tell a click did anything.
// The rule lives here, in one pure function, and background.js applies it in
// the shared send path (handleSendToApp) so the context menu, the popup,
// the keyboard shortcut and the floating in-page button all behave alike.

export const DOWNLOAD_STARTED_TITLE = "Download started";
export const DOWNLOAD_STARTED_NOTIFICATION_ID = "libreget-download-started";

export function shouldNotifyDownloadStarted({ ok, openApp } = {}) {
  return ok === true && openApp === false;
}

export function buildDownloadStartedNotification({ title, url, iconUrl } = {}) {
  const trimmedTitle = typeof title === "string" ? title.trim() : "";
  const trimmedUrl = typeof url === "string" ? url.trim() : "";
  return {
    type: "basic",
    iconUrl: typeof iconUrl === "string" && iconUrl ? iconUrl : undefined,
    title: DOWNLOAD_STARTED_TITLE,
    // The page/video title is what the user recognises; fall back to the URL
    // so the notification is never an empty "Download started".
    message: trimmedTitle || trimmedUrl || DOWNLOAD_STARTED_TITLE,
  };
}

function resolveNotificationsApi(explicit) {
  if (explicit) return explicit;
  const api = globalThis.browser?.notifications || globalThis.chrome?.notifications;
  return api && typeof api.create === "function" ? api : null;
}

// Fire-and-report: never throws. A missing notifications API (or a denied
// permission) must not turn a successful send into a failed one.
export async function notifyDownloadStarted({
  ok,
  openApp,
  title,
  url,
  iconUrl,
  notifications,
} = {}) {
  if (!shouldNotifyDownloadStarted({ ok, openApp })) {
    return { notified: false, reason: ok ? "open-app-on" : "send-failed" };
  }
  const api = resolveNotificationsApi(notifications);
  if (!api) {
    return { notified: false, reason: "notifications-api-unavailable" };
  }
  try {
    // A fixed id: a second send replaces the previous notification instead
    // of stacking a new one on top of it.
    const created = api.create(
      DOWNLOAD_STARTED_NOTIFICATION_ID,
      buildDownloadStartedNotification({ title, url, iconUrl })
    );
    if (created && typeof created.catch === "function") {
      await created;
    }
    return { notified: true };
  } catch {
    return { notified: false, reason: "create-failed" };
  }
}
