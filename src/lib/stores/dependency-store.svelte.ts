import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

let ytdlpAvailable: boolean = $state(false);
let checked: boolean = $state(false);
let listenerStarted = false;

export function isYtdlpAvailable(): boolean {
  return ytdlpAvailable;
}

export function isDepsChecked(): boolean {
  return checked;
}

function ensureDepsEventListener(): void {
  if (listenerStarted || typeof window === "undefined") return;
  listenerStarted = true;
  void listen<{ ytdlpReady?: boolean }>("deps-status-changed", (event) => {
    if (typeof event.payload?.ytdlpReady === "boolean") {
      ytdlpAvailable = event.payload.ytdlpReady;
      checked = true;
    } else {
      void refreshYtdlpStatus();
    }
  }).catch(() => {
    listenerStarted = false;
  });
}

export async function refreshYtdlpStatus(): Promise<void> {
  ensureDepsEventListener();
  try {
    ytdlpAvailable = await invoke<boolean>("check_ytdlp_available");
  } catch {
    ytdlpAvailable = false;
  }
  checked = true;
}
