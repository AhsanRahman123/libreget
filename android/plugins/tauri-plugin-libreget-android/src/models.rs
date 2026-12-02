use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeCapabilities {
    pub ytdlp_ready: bool,
    pub ffmpeg_ready: bool,
    pub ffprobe_ready: bool,
    #[serde(default)]
    pub quickjs_ready: bool,
    #[serde(default)]
    pub gallerydl_ready: bool,
    pub extract_native_libs: bool,
    pub api_level: u32,
    #[serde(default)]
    pub primary_abi: String,
    #[serde(default)]
    pub supported_abis: Vec<String>,
    #[serde(default)]
    pub is_play_store_install: bool,
    #[serde(default)]
    pub ytdlp_error: Option<String>,
    #[serde(default)]
    pub ffmpeg_error: Option<String>,
    #[serde(default)]
    pub gallerydl_error: Option<String>,
    #[serde(default)]
    pub ytdlp_version: Option<String>,
    #[serde(default)]
    pub ffmpeg_version: Option<String>,
    #[serde(default)]
    pub gallerydl_version: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateYtdlpArgs {
    pub channel: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateYtdlpResult {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub updated: bool,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallApkArgs {
    pub apk_path: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallApkResult {
    #[serde(default)]
    pub launched: bool,
    #[serde(default)]
    pub needs_install_permission: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolQueryArgs {
    pub tool: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolAvailabilityResult {
    pub available: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolVersionResult {
    pub version: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecuteProcessArgs {
    pub run_id: String,
    pub tool: String,
    pub args: Vec<String>,
    pub stream_output: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecuteProcessResult {
    pub success: bool,
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub stdout: String,
    #[serde(default)]
    pub stderr: String,
    #[serde(default)]
    pub cancelled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelProcessArgs {
    pub run_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForegroundServiceArgs {
    pub active_count: u32,
    pub avg_percent: f64,
    pub total_speed_bytes_per_sec: f64,
    pub active_title: Option<String>,
    pub prevent_sleep: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaStoreExportArgs {
    pub source_path: String,
    pub title: String,
    pub platform: String,
    pub destination_uri: Option<String>,
    pub organize_by_platform: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaStoreExportResult {
    pub exported_path: Option<String>,
    pub content_uri: Option<String>,
    pub mime_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthWebViewRequest {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub cookie_domains: Vec<String>,
    pub success_url_contains: Option<String>,
    pub wait_for_cookie: Option<String>,
    pub initialization_script: Option<String>,
    pub user_agent: Option<String>,
    pub timeout_secs: Option<u64>,
    #[serde(default)]
    pub incognito: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthCookieEntry {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub http_only: bool,
    pub secure: bool,
    #[serde(default)]
    pub expires: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthWebViewResult {
    #[serde(default)]
    pub cookies: Vec<AuthCookieEntry>,
    #[serde(default)]
    pub final_url: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UdemyApiGetArgs {
    pub portal_name: String,
    pub url: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UdemyApiGetResult {
    #[serde(default)]
    pub body: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingShareItem {
    pub url: String,
    #[serde(default)]
    pub mode: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingSharesResult {
    #[serde(default)]
    pub urls: Vec<String>,
    #[serde(default)]
    pub items: Vec<PendingShareItem>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicThemeArgs {
    pub dark: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicThemePalette {
    #[serde(default)]
    pub supported: bool,
    #[serde(default)]
    pub dark: bool,
    #[serde(default)]
    pub palette: std::collections::HashMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickShareStatus {
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickShareArgs {
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AndroidPermissionsStatus {
    #[serde(default)]
    pub notifications: String,
    #[serde(default)]
    pub legacy_storage: String,
    #[serde(default)]
    pub needs_notifications_permission: bool,
    #[serde(default)]
    pub needs_legacy_storage: bool,
    #[serde(default)]
    pub notifications_enabled: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafDirectoryResult {
    #[serde(default)]
    pub cancelled: bool,
    #[serde(default)]
    pub uri: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPickedFileRequest {
    #[serde(default)]
    pub multiple: bool,
    #[serde(default)]
    pub extensions: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedFileEntry {
    pub path: String,
    pub display_name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPickedFileResult {
    #[serde(default)]
    pub cancelled: bool,
    #[serde(default)]
    pub files: Vec<ImportedFileEntry>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveDocumentRequest {
    pub default_name: String,
    #[serde(default)]
    pub mime_type: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveDocumentResult {
    #[serde(default)]
    pub cancelled: bool,
    #[serde(default)]
    pub uri: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathOrUriArgs {
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteContentUriArgs {
    pub uri: String,
    pub data_base64: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentUriArgs {
    pub uri: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentUriStatResult {
    #[serde(default)]
    pub found: bool,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub mime_type: String,
    #[serde(default)]
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadContentUriChunkArgs {
    pub uri: String,
    pub offset: u64,
    pub length: usize,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadContentUriChunkResult {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub data_base64: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewportInsets {
    pub top: f64,
    pub bottom: f64,
    pub ime_bottom: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum BridgeChannelEvent {
    #[serde(rename_all = "camelCase")]
    ProcessOutput {
        run_id: String,
        stream: String,
        line: String,
    },
    #[serde(rename_all = "camelCase")]
    Share {
        url: String,
        #[serde(default)]
        mode: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    ServiceAction {
        action: String,
    },
    RuntimeInitialized(RuntimeCapabilities),
}

#[cfg(test)]
mod tests {
    use super::BridgeChannelEvent;

    #[test]
    fn parses_runtime_initialized_event_payload() {
        let json = r#"{
            "type": "runtimeInitialized",
            "ytdlpReady": true,
            "ffmpegReady": true,
            "ffprobeReady": true,
            "quickjsReady": true,
            "extractNativeLibs": true,
            "apiLevel": 35,
            "primaryAbi": "arm64-v8a",
            "supportedAbis": ["arm64-v8a"],
            "isPlayStoreInstall": false,
            "ytdlpVersion": "2026.03.17"
        }"#;
        let parsed: BridgeChannelEvent = serde_json::from_str(json).expect("valid payload");
        match parsed {
            BridgeChannelEvent::RuntimeInitialized(caps) => {
                assert!(caps.ytdlp_ready);
                assert!(caps.ffmpeg_ready);
                assert!(caps.quickjs_ready);
                let version = caps.ytdlp_version.as_deref();
                assert_eq!(version, Some("2026.03.17"));
            }
            _ => panic!("expected RuntimeInitialized variant"),
        }
    }
}
