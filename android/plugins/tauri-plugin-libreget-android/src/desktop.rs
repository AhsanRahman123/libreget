use std::sync::Mutex;

use anyhow::anyhow;
use tauri::{plugin::PluginApi, AppHandle, Runtime};

use crate::models::{
    AuthWebViewRequest, AuthWebViewResult, InstallApkResult, MediaStoreExportResult,
    RuntimeCapabilities, UpdateYtdlpResult,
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
    ) -> Result<(), String> {
        Ok(())
    }

    pub async fn export_to_media_store(
        &self,
        _source_path: &str,
        _title: &str,
        _platform: &str,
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

    pub async fn activate_share_handler<F>(&self, _on_share: F)
    where
        F: Fn(String) + Send + Sync + 'static,
    {
        if let Ok(mut guard) = self.share_dispatcher.lock() {
            *guard = Some(self.app.clone());
        }
    }
}
