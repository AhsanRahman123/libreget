import { invoke } from "@tauri-apps/api/core";
import { check } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { isAndroid } from "$lib/platform";
import { storeChangelogForUpdate } from "$lib/stores/changelog-store.svelte";
import { getSettings } from "$lib/stores/settings-store.svelte";

export const ANDROID_INSTALL_PERMISSION_ERROR = "ANDROID_INSTALL_PERMISSION_REQUIRED";

export function getUpdateErrorMessage(
  error: unknown,
  translate: (key: string) => string,
): { level: "info" | "error"; message: string } {
  const msg =
    typeof error === "string"
      ? error
      : error instanceof Error
        ? error.message
        : String(error ?? "");
  if (msg === ANDROID_INSTALL_PERMISSION_ERROR) {
    return { level: "info", message: translate("settings.update_install_permission") };
  }
  return { level: "error", message: msg || translate("common.error") };
}

export interface UpdateInfo {
  available: boolean;
  version?: string;
  body?: string;
}

interface AndroidUpdateResponse {
  available: boolean;
  version?: string | null;
  body?: string | null;
  assetName?: string | null;
  downloadUrl?: string | null;
  sizeBytes?: number | null;
}

interface AndroidInstallResult {
  launched: boolean;
  needsInstallPermission: boolean;
}

let pendingAndroidUpdate: AndroidUpdateResponse | null = null;

function proxyUrl(): string | undefined {
  const proxy = getSettings()?.proxy;
  if (!proxy?.enabled || !proxy.host || !proxy.port) return undefined;
  const scheme =
    proxy.proxy_type === "socks5" || proxy.proxy_type === "https"
      ? proxy.proxy_type
      : "http";
  const auth = proxy.username
    ? `${encodeURIComponent(proxy.username)}:${encodeURIComponent(proxy.password ?? "")}@`
    : "";
  return `${scheme}://${auth}${proxy.host}:${proxy.port}`;
}

export async function checkForUpdate(): Promise<UpdateInfo> {
  if (isAndroid()) {
    try {
      const update = await invoke<AndroidUpdateResponse>("check_android_update");
      if (update?.available && update.version && update.downloadUrl) {
        pendingAndroidUpdate = update;
        return {
          available: true,
          version: update.version,
          body: update.body ?? undefined,
        };
      }
      pendingAndroidUpdate = null;
      return { available: false };
    } catch {
      pendingAndroidUpdate = null;
      return { available: false };
    }
  }
  try {
    const update = await check({ proxy: proxyUrl() });
    if (update) {
      return {
        available: true,
        version: update.version,
        body: update.body ?? undefined,
      };
    }
    return { available: false };
  } catch {
    return { available: false };
  }
}

export async function installUpdate(): Promise<void> {
  if (isAndroid()) {
    const target =
      pendingAndroidUpdate?.downloadUrl
        ? pendingAndroidUpdate
        : await invoke<AndroidUpdateResponse>("check_android_update");
    if (!target?.available || !target.downloadUrl) {
      return;
    }
    pendingAndroidUpdate = target;
    if (target.body && target.version) {
      storeChangelogForUpdate(target.body, target.version);
    }
    const result = await invoke<AndroidInstallResult>("install_android_update", {
      downloadUrl: target.downloadUrl,
      assetName: target.assetName ?? null,
      sizeBytes: target.sizeBytes ?? null,
    });
    if (result?.needsInstallPermission) {
      throw new Error(ANDROID_INSTALL_PERMISSION_ERROR);
    }
    return;
  }

  const update = await check({ proxy: proxyUrl() });
  if (update) {
    if (update.body && update.version) {
      storeChangelogForUpdate(update.body, update.version);
    }
    await update.downloadAndInstall();
    await relaunch();
  }
}
