import { invoke } from "@tauri-apps/api/core";
import { isAndroid } from "$lib/platform";

export type AppCapabilities = {
  isMobile: boolean;
  ai: boolean;
  channels: boolean;
  rpc: boolean;
  browserExtension: boolean;
  dedupe: boolean;
  videoOps: boolean;
  reencode: boolean;
  subtitleWorkshop: boolean;
  searchVideos: boolean;
  spicetify: boolean;
  cookiesFromBrowser: boolean;
  systemTray: boolean;
  hotkeys: boolean;
  autostart: boolean;
  namiReady: boolean;
  toolsPage: boolean;
  toolsReady: string[];
};

export function defaultCapabilities(isMobile: boolean): AppCapabilities {
  const desktop = !isMobile;
  return {
    isMobile,
    ai: desktop,
    channels: desktop,
    rpc: desktop,
    browserExtension: desktop,
    dedupe: desktop,
    videoOps: desktop,
    reencode: desktop,
    subtitleWorkshop: desktop,
    searchVideos: desktop,
    spicetify: desktop,
    cookiesFromBrowser: desktop,
    systemTray: desktop,
    hotkeys: desktop,
    autostart: desktop,
    namiReady: desktop,
    toolsPage: desktop,
    toolsReady: [],
  };
}

let capabilities = $state<AppCapabilities>(defaultCapabilities(isAndroid()));
let loaded = $state(false);
let pendingLoad: Promise<AppCapabilities> | null = null;

export function getCapabilities(): AppCapabilities {
  return capabilities;
}

export function isCapabilitiesLoaded(): boolean {
  return loaded;
}

export function isToolReady(toolId: string): boolean {
  return capabilities.toolsPage || capabilities.toolsReady.includes(toolId);
}

export async function loadCapabilities(force = false): Promise<AppCapabilities> {
  if (loaded && !force) {
    return capabilities;
  }
  if (pendingLoad && !force) {
    return pendingLoad;
  }

  pendingLoad = (async () => {
    const mobileFallback = isAndroid();
    try {
      const res = await invoke<Partial<AppCapabilities>>("get_app_capabilities");
      const base = defaultCapabilities(Boolean(res?.isMobile ?? mobileFallback));
      capabilities = {
        ...base,
        ...(res ?? {}),
        toolsReady: Array.isArray(res?.toolsReady) ? res.toolsReady : base.toolsReady,
      };
    } catch {
      capabilities = defaultCapabilities(mobileFallback);
    } finally {
      loaded = true;
      pendingLoad = null;
    }
    return capabilities;
  })();

  return pendingLoad;
}

export function _setCapabilitiesForTest(next: AppCapabilities, markLoaded = true): void {
  capabilities = next;
  loaded = markLoaded;
  pendingLoad = null;
}
