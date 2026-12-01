import { invoke } from "@tauri-apps/api/core";
import { isAndroid } from "./platform";

export type PickerFilter = { name: string; extensions: string[] };

export interface AndroidPermissionsStatus {
  notifications: "granted" | "denied" | "prompt" | "prompt-with-rationale";
  legacyStorage: "granted" | "denied" | "prompt" | "prompt-with-rationale";
  needsNotificationsPermission: boolean;
  needsLegacyStorage: boolean;
  notificationsEnabled: boolean;
}

export interface SafDirectoryResult {
  cancelled: boolean;
  uri?: string | null;
  displayName?: string | null;
}

interface ImportPickedFileResult {
  cancelled: boolean;
  files: { path: string; displayName: string }[];
}

interface SaveDocumentResult {
  cancelled: boolean;
  uri?: string | null;
}

export const ANDROID_MEDIA_DEFAULT_URI = "media://Downloads/LibreGet";

export function isVirtualOutputUri(raw: string | null | undefined): boolean {
  const trimmed = raw?.trim() ?? "";
  return trimmed.startsWith("media://") || trimmed.startsWith("content://");
}

export function flattenFilterExtensions(filters?: PickerFilter[]): string[] {
  if (!filters || filters.length === 0) return [];
  const exts: string[] = [];
  for (const f of filters) {
    for (const ext of f.extensions) {
      const cleaned = ext.trim().replace(/^\./, "").toLowerCase();
      if (cleaned && !exts.includes(cleaned)) {
        exts.push(cleaned);
      }
    }
  }
  return exts;
}

export function deriveDefaultFileName(
  defaultPath?: string,
  filters?: PickerFilter[],
): string {
  const trimmed = defaultPath?.trim() ?? "";
  if (trimmed) {
    const base = trimmed.split(/[\\/]/).pop()?.trim() ?? "";
    if (base) return base;
  }
  const exts = flattenFilterExtensions(filters);
  const firstExt = exts.find((ext) => ext !== "*");
  return firstExt ? `export.${firstExt}` : "export";
}

export function formatOutputDisplayPath(
  raw: string | null | undefined,
  mediaDefaultLabel = "Downloads / LibreGet",
): string {
  const trimmed = raw?.trim() ?? "";
  if (!trimmed || trimmed === ANDROID_MEDIA_DEFAULT_URI) {
    return mediaDefaultLabel;
  }
  if (trimmed.startsWith("media://")) {
    const rest = trimmed.slice("media://".length).replace(/^\/+/, "");
    return rest ? rest.split("/").join(" / ") : mediaDefaultLabel;
  }
  if (trimmed.startsWith("content://")) {
    const treeIdx = trimmed.indexOf("/tree/");
    if (treeIdx >= 0) {
      const treeSeg = trimmed.slice(treeIdx + "/tree/".length);
      const beforeDoc = treeSeg.split("/document/")[0] ?? treeSeg;
      let decoded = beforeDoc;
      try {
        decoded = decodeURIComponent(beforeDoc);
      } catch {
        // leave raw value if provider gave malformed percent escapes
      }
      const colonIdx = decoded.indexOf(":");
      const rel = colonIdx >= 0 ? decoded.slice(colonIdx + 1).replace(/^\/+|\/+$/g, "") : decoded;
      if (rel) return rel;
      if (decoded.endsWith(":")) return "Internal storage";
    }
    return "Selected folder";
  }
  return trimmed;
}

export async function pickSafDirectoryDetails(): Promise<SafDirectoryResult> {
  if (!isAndroid()) {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const r = await open({ directory: true, multiple: false });
    if (typeof r === "string" && r.length > 0) {
      return { cancelled: false, uri: r, displayName: r };
    }
    return { cancelled: true, uri: null, displayName: null };
  }
  return invoke<SafDirectoryResult>("plugin:libreget-android|pick_saf_directory");
}

export async function pickDirectory(opts?: {
  title?: string;
  defaultPath?: string;
}): Promise<string | null> {
  if (isAndroid()) {
    const res = await invoke<SafDirectoryResult>(
      "plugin:libreget-android|pick_saf_directory",
    );
    return res.cancelled ? null : (res.uri ?? null);
  }
  const { open } = await import("@tauri-apps/plugin-dialog");
  const selected = await open({
    directory: true,
    multiple: false,
    title: opts?.title,
    defaultPath: opts?.defaultPath,
  });
  return typeof selected === "string" ? selected : null;
}

export async function pickFile(opts?: {
  title?: string;
  defaultPath?: string;
  filters?: PickerFilter[];
}): Promise<string | null> {
  if (isAndroid()) {
    const res = await invoke<ImportPickedFileResult>(
      "plugin:libreget-android|import_picked_file",
      {
        request: {
          multiple: false,
          extensions: flattenFilterExtensions(opts?.filters),
        },
      },
    );
    return res.cancelled ? null : (res.files[0]?.path ?? null);
  }
  const { open } = await import("@tauri-apps/plugin-dialog");
  const selected = await open({
    directory: false,
    multiple: false,
    title: opts?.title,
    defaultPath: opts?.defaultPath,
    filters: opts?.filters,
  });
  return typeof selected === "string" ? selected : null;
}

export async function pickFiles(opts?: {
  title?: string;
  defaultPath?: string;
  filters?: PickerFilter[];
}): Promise<string[]> {
  if (isAndroid()) {
    const res = await invoke<ImportPickedFileResult>(
      "plugin:libreget-android|import_picked_file",
      {
        request: {
          multiple: true,
          extensions: flattenFilterExtensions(opts?.filters),
        },
      },
    );
    return res.cancelled ? [] : res.files.map((f) => f.path);
  }
  const { open } = await import("@tauri-apps/plugin-dialog");
  const selected = await open({
    directory: false,
    multiple: true,
    title: opts?.title,
    defaultPath: opts?.defaultPath,
    filters: opts?.filters,
  });
  if (Array.isArray(selected)) return selected;
  return typeof selected === "string" ? [selected] : [];
}

export async function saveFilePath(opts?: {
  title?: string;
  defaultPath?: string;
  filters?: PickerFilter[];
  mimeType?: string;
}): Promise<string | null> {
  if (isAndroid()) {
    const res = await invoke<SaveDocumentResult>(
      "plugin:libreget-android|save_document",
      {
        request: {
          defaultName: deriveDefaultFileName(opts?.defaultPath, opts?.filters),
          mimeType: opts?.mimeType ?? null,
        },
      },
    );
    return res.cancelled ? null : (res.uri ?? null);
  }
  const { save } = await import("@tauri-apps/plugin-dialog");
  const selected = await save({
    title: opts?.title,
    defaultPath: opts?.defaultPath,
    filters: opts?.filters,
  });
  return typeof selected === "string" ? selected : null;
}

export async function checkAndroidPermissions(): Promise<AndroidPermissionsStatus> {
  return invoke<AndroidPermissionsStatus>("plugin:libreget-android|check_permissions");
}

export async function requestAndroidNotificationPermission(): Promise<AndroidPermissionsStatus> {
  return invoke<AndroidPermissionsStatus>(
    "plugin:libreget-android|request_notification_permission",
  );
}

export async function requestAndroidStoragePermission(): Promise<AndroidPermissionsStatus> {
  return invoke<AndroidPermissionsStatus>(
    "plugin:libreget-android|request_storage_permission",
  );
}

export async function openAndroidAppSettings(): Promise<void> {
  await invoke("plugin:libreget-android|open_app_settings");
}
