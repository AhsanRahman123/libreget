use std::sync::Mutex;

use anyhow::anyhow;
use tauri::{plugin::PluginApi, AppHandle, Runtime};

use crate::models::{
    AndroidPermissionsStatus, AuthWebViewRequest, AuthWebViewResult, DynamicThemePalette,
    ImportPickedFileRequest, ImportPickedFileResult, InstallApkResult, MediaStoreExportResult,
    QuickShareStatus, RuntimeCapabilities, SafDirectoryResult, SaveDocumentRequest,
    SaveDocumentResult, UpdateYtdlpResult, ViewportInsets,
};
use libreget_core::core::external_runner::LineCallback;

pub struct LibreGetAndroid<R: Runtime> {
    #[allow(dead_code)]
    app: AppHandle<R>,
    #[allow(dead_code)]
    share_dispatcher: Mutex<Option<AppHandle<R>>>,
}

pub fn init<R: Runtime, C: serde::de::DeserializeOwned>(
    app: &AppHandle<R>,
    _api: PluginApi<R, C>,
) -> anyhow::Result<LibreGetAndroid<R>> {
    Ok(LibreGetAndroid {
        app: app.clone(),
        share_dispatcher: Mutex::new(None),
    })
}

impl<R: Runtime> LibreGetAndroid<R> {
    pub async fn get_runtime_capabilities(&self) -> Result<RuntimeCapabilities, String> {
        Ok(RuntimeCapabilities::default())
    }

    pub async fn is_tool_available(&self, _tool: &str) -> bool {
        false
    }

    pub fn is_tool_available_sync(&self, _tool: &str) -> bool {
        false
    }

    pub async fn tool_version(&self, _tool: &str) -> Option<String> {
        None
    }

    pub async fn execute_process(
        &self,
        _tool: &str,
        _args: &[String],
        _stream_output: bool,
        _on_stdout: Option<LineCallback>,
        _on_stderr: Option<LineCallback>,
        _cancel: Option<tokio_util::sync::CancellationToken>,
    ) -> anyhow::Result<(bool, Option<i32>, Vec<u8>, Vec<u8>)> {
        Err(anyhow!(
            "Android native process bridge is only available on Android"
        ))
    }

    pub async fn update_foreground_service(
        &self,
        _active_count: u32,
        _avg_percent: f64,
        _total_speed_bytes_per_sec: f64,
        _active_title: Option<String>,
        _prevent_sleep: bool,
    ) -> Result<(), String> {
        Ok(())
    }

    pub async fn export_to_media_store(
        &self,
        _source_path: &str,
        _title: &str,
        _platform: &str,
        _destination_uri: Option<&str>,
        _organize_by_platform: bool,
    ) -> Result<MediaStoreExportResult, String> {
        Ok(MediaStoreExportResult::default())
    }

    pub async fn open_auth_webview(
        &self,
        _request: AuthWebViewRequest,
    ) -> Result<AuthWebViewResult, String> {
        Err("Android auth webview is only available on Android".to_string())
    }

    pub async fn udemy_api_get(&self, _portal_name: &str, _url: &str) -> anyhow::Result<String> {
        Err(anyhow!(
            "Android udemy API webview is only available on Android"
        ))
    }

    pub async fn install_apk(&self, _apk_path: &str) -> Result<InstallApkResult, String> {
        Err("Android APK installer is only available on Android".to_string())
    }

    pub async fn update_ytdlp(&self, _channel: Option<&str>) -> Result<UpdateYtdlpResult, String> {
        Err("Android yt-dlp updater is only available on Android".to_string())
    }

    pub async fn update_gallery_dl(&self) -> Result<UpdateYtdlpResult, String> {
        Err("Android gallery-dl provisioner is only available on Android".to_string())
    }

    pub async fn check_permissions(&self) -> Result<AndroidPermissionsStatus, String> {
        Ok(AndroidPermissionsStatus {
            notifications: "granted".to_string(),
            legacy_storage: "granted".to_string(),
            needs_notifications_permission: false,
            needs_legacy_storage: false,
            notifications_enabled: true,
        })
    }

    pub async fn request_notification_permission(
        &self,
    ) -> Result<AndroidPermissionsStatus, String> {
        self.check_permissions().await
    }

    pub async fn request_storage_permission(&self) -> Result<AndroidPermissionsStatus, String> {
        self.check_permissions().await
    }

    pub async fn open_app_settings(&self) -> Result<(), String> {
        Err("Android app settings deep link is only available on Android".to_string())
    }

    pub async fn pick_saf_directory(&self) -> Result<SafDirectoryResult, String> {
        Ok(SafDirectoryResult {
            cancelled: true,
            uri: None,
            display_name: None,
        })
    }

    pub async fn import_picked_file(
        &self,
        _request: ImportPickedFileRequest,
    ) -> Result<ImportPickedFileResult, String> {
        Ok(ImportPickedFileResult {
            cancelled: true,
            files: Vec::new(),
        })
    }

    pub async fn save_document(
        &self,
        _request: SaveDocumentRequest,
    ) -> Result<SaveDocumentResult, String> {
        Ok(SaveDocumentResult {
            cancelled: true,
            uri: None,
        })
    }

    pub async fn open_path_default(&self, _path: &str) -> Result<(), String> {
        Err("Android file opener is only available on Android".to_string())
    }

    pub async fn reveal_file(&self, _path: &str) -> Result<(), String> {
        Err("Android share/reveal is only available on Android".to_string())
    }

    pub async fn write_content_uri(&self, _uri: &str, _data: &[u8]) -> Result<(), String> {
        Err("Android content URI writer is only available on Android".to_string())
    }

    pub fn stat_content_uri(&self, _uri: &str) -> Option<(u64, String)> {
        None
    }

    pub fn read_content_uri_chunk(&self, _uri: &str, _offset: u64, _len: usize) -> Option<Vec<u8>> {
        None
    }

    pub async fn get_viewport_insets(&self) -> Result<ViewportInsets, String> {
        Ok(ViewportInsets::default())
    }

    pub async fn get_dynamic_theme_palette(
        &self,
        _dark: Option<bool>,
    ) -> Result<DynamicThemePalette, String> {
        Ok(DynamicThemePalette::default())
    }

    pub async fn get_quick_share_enabled(&self) -> Result<QuickShareStatus, String> {
        Ok(QuickShareStatus::default())
    }

    pub async fn set_quick_share_enabled(
        &self,
        _enabled: bool,
    ) -> Result<QuickShareStatus, String> {
        Ok(QuickShareStatus::default())
    }

    pub async fn activate_share_handler<F>(&self, _on_share: F)
    where
        F: Fn(String, Option<String>) + Send + Sync + 'static,
    {
        if let Ok(mut guard) = self.share_dispatcher.lock() {
            *guard = Some(self.app.clone());
        }
    }

    pub fn activate_service_action_handler<F>(&self, _on_action: F)
    where
        F: Fn(String) + Send + Sync + 'static,
    {
    }
}
