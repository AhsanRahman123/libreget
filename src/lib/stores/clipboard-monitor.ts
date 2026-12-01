import { readText } from "@tauri-apps/plugin-clipboard-manager";
import { isAndroid } from "$lib/platform";

const POLL_INTERVAL = 2000;
const URL_PATTERN = /^(https?:\/\/|magnet:\?|p2p:).+/;

type ClipboardCallback = (url: string) => void;

let lastDetectedUrl = "";
let intervalId: ReturnType<typeof setInterval> | null = null;
let callback: ClipboardCallback | null = null;
let enabled = false;

export function onClipboardUrl(cb: ClipboardCallback | null) {
  callback = cb;
}

export function startClipboardMonitor() {
  // Android 12+ surfaces a system banner whenever an app reads clipboard on focus,
  // and URLs arrive via the Share Sheet (`ACTION_SEND`) or explicit Paste instead.
  if (intervalId || isAndroid()) return;
  enabled = true;

  intervalId = setInterval(async () => {
    if (!enabled || !document.hasFocus()) return;

    try {
      const text = await readText();
      const trimmed = text.trim().split(/[\s\n]/)[0];

      if (
        trimmed &&
        URL_PATTERN.test(trimmed) &&
        trimmed !== lastDetectedUrl
      ) {
        lastDetectedUrl = trimmed;
        callback?.(trimmed);
      }
    } catch {}
  }, POLL_INTERVAL);
}

export function stopClipboardMonitor() {
  enabled = false;
  if (intervalId) {
    clearInterval(intervalId);
    intervalId = null;
  }
}

export function resetLastDetected() {
  lastDetectedUrl = "";
}
