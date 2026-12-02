use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::anyhow;
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde::Serialize;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{
    plugin::{PluginApi, PluginHandle},
    AppHandle, Emitter, Runtime,
};

use crate::models::{
    AndroidPermissionsStatus, AuthWebViewRequest, AuthWebViewResult, BridgeChannelEvent,
    CancelProcessArgs, ContentUriArgs, ContentUriStatResult, DynamicThemeArgs, DynamicThemePalette,
    ExecuteProcessArgs, ExecuteProcessResult, ForegroundServiceArgs, ImportPickedFileRequest,
    ImportPickedFileResult, InstallApkArgs, InstallApkResult, MediaStoreExportArgs,
    MediaStoreExportResult, PathOrUriArgs, PendingSharesResult, QuickShareArgs, QuickShareStatus,
    ReadContentUriChunkArgs, ReadContentUriChunkResult, RuntimeCapabilities, SafDirectoryResult,
    SaveDocumentRequest, SaveDocumentResult, ToolAvailabilityResult, ToolQueryArgs,
    ToolVersionResult, UdemyApiGetArgs, UdemyApiGetResult, UpdateYtdlpArgs, UpdateYtdlpResult,
    ViewportInsets, WriteContentUriArgs,
};
use libreget_core::core::external_runner::LineCallback;

const PLUGIN_PACKAGE: &str = "com.openselena.libreget.androidbridge";
const PLUGIN_CLASS: &str = "LibreGetAndroidPlugin";

static RUN_SEQUENCE: AtomicU64 = AtomicU64::new(1);
static YTDLP_READY_CACHE: AtomicBool = AtomicBool::new(false);
static FFMPEG_READY_CACHE: AtomicBool = AtomicBool::new(false);
static FFPROBE_READY_CACHE: AtomicBool = AtomicBool::new(false);
static GALLERYDL_READY_CACHE: AtomicBool = AtomicBool::new(false);

struct ProcessStreamSink {
    on_stdout: Option<LineCallback>,
    on_stderr: Option<LineCallback>,
}

type StreamSinkMap = HashMap<String, Arc<Mutex<ProcessStreamSink>>>;
static STREAM_SINKS: OnceLock<Mutex<StreamSinkMap>> = OnceLock::new();

fn stream_sinks() -> &'static Mutex<StreamSinkMap> {
    STREAM_SINKS.get_or_init(|| Mutex::new(HashMap::new()))
}

struct StreamSinkGuard {
    run_id: String,
    active: bool,
}

impl StreamSinkGuard {
    fn register(
        run_id: &str,
        on_stdout: Option<LineCallback>,
        on_stderr: Option<LineCallback>,
    ) -> Self {
        if on_stdout.is_some() || on_stderr.is_some() {
            let sink = Arc::new(Mutex::new(ProcessStreamSink {
                on_stdout,
                on_stderr,
            }));
            if let Ok(mut map) = stream_sinks().lock() {
                map.insert(run_id.to_string(), sink);
            }
            Self {
                run_id: run_id.to_string(),
                active: true,
            }
        } else {
            Self {
                run_id: run_id.to_string(),
                active: false,
            }
        }
    }
}

impl Drop for StreamSinkGuard {
    fn drop(&mut self) {
        if self.active {
            if let Ok(mut map) = stream_sinks().lock() {
                map.remove(&self.run_id);
            }
        }
    }
}

type ShareCallback = Box<dyn Fn(String, Option<String>) + Send + Sync>;
type ServiceActionCallback = Box<dyn Fn(String) + Send + Sync>;

#[derive(Default)]
struct ShareState {
    pending: Vec<(String, Option<String>)>,
    callback: Option<ShareCallback>,
}

#[derive(Default)]
struct ServiceActionState {
    pending: Vec<String>,
    callback: Option<ServiceActionCallback>,
}

#[derive(Serialize)]
struct SetEventHandlerArgs {
    handler: Channel,
}

#[derive(Serialize)]
struct EmptyPayload {}

pub struct LibreGetAndroid<R: Runtime> {
    handle: PluginHandle<R>,
    share_state: Arc<Mutex<ShareState>>,
    service_action_state: Arc<Mutex<ServiceActionState>>,
}

pub fn init<R: Runtime, C: serde::de::DeserializeOwned>(
    app: &AppHandle<R>,
    api: PluginApi<R, C>,
) -> anyhow::Result<LibreGetAndroid<R>> {
    let handle = api
        .register_android_plugin(PLUGIN_PACKAGE, PLUGIN_CLASS)
        .map_err(|e| anyhow!("Failed to register Android bridge plugin: {}", e))?;

    let share_state = Arc::new(Mutex::new(ShareState::default()));
    let share_state_cb = Arc::clone(&share_state);
    let service_action_state = Arc::new(Mutex::new(ServiceActionState::default()));
    let service_action_cb = Arc::clone(&service_action_state);
    let event_app = app.clone();

    let channel = Channel::new(move |event| {
        if let InvokeResponseBody::Json(payload) = event {
            match serde_json::from_str::<BridgeChannelEvent>(&payload) {
                Ok(BridgeChannelEvent::ProcessOutput {
                    run_id,
                    stream,
                    line,
                }) => {
                    let sink = stream_sinks()
                        .lock()
                        .ok()
                        .and_then(|map| map.get(&run_id).cloned());
                    if let Some(sink) = sink {
                        if let Ok(mut guard) = sink.lock() {
                            if stream == "stdout" {
                                if let Some(ref mut cb) = guard.on_stdout {
                                    cb(&line);
                                }
                            } else if let Some(ref mut cb) = guard.on_stderr {
                                cb(&line);
                            }
                        }
                    }
                }
                Ok(BridgeChannelEvent::Share { url, mode }) => {
                    dispatch_or_buffer_share(&share_state_cb, url, mode);
                }
                Ok(BridgeChannelEvent::ServiceAction { action }) => {
                    dispatch_or_buffer_service_action(&service_action_cb, action);
                }
                Ok(BridgeChannelEvent::RuntimeInitialized(caps)) => {
                    update_capability_cache(&caps);
                    libreget_core::core::ytdlp::reset_ytdlp_cache();
                    libreget_core::core::ytdlp::reset_ffmpeg_location_cache();
                    libreget_core::core::ytdlp::reset_js_runtime_cache();
                    libreget_core::core::ffmpeg::reset_ffmpeg_available_cache();
                    libreget_core::core::dependencies::clear_version_cache();
                    let _ = event_app.emit("deps-status-changed", caps);
                }
                Err(err) => {
                    tracing::debug!("Ignoring unrecognized Android bridge event: {}", err);
                }
            }
        }
        Ok(())
    });

    handle
        .run_mobile_plugin::<()>("setEventHandler", SetEventHandlerArgs { handler: channel })
        .map_err(|e| anyhow!("Failed to set Android bridge event handler: {}", e))?;

    Ok(LibreGetAndroid {
        handle,
        share_state,
        service_action_state,
    })
}

fn dispatch_or_buffer_share(state: &Mutex<ShareState>, value: String, mode: Option<String>) {
    let trimmed = value.trim().to_string();
    if trimmed.is_empty() {
        return;
    }

    let callback_present = {
        let mut guard = match state.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        if guard.callback.is_none() {
            guard.pending.push((trimmed, mode));
            return;
        }
        true
    };

    if callback_present {
        if let Ok(guard) = state.lock() {
            if let Some(ref cb) = guard.callback {
                cb(trimmed, mode);
            }
        }
    }
}

fn dispatch_or_buffer_service_action(state: &Mutex<ServiceActionState>, value: String) {
    let trimmed = value.trim().to_string();
    if trimmed.is_empty() {
        return;
    }

    let callback_present = {
        let mut guard = match state.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        if guard.callback.is_none() {
            guard.pending.push(trimmed);
            return;
        }
        true
    };

    if callback_present {
        if let Ok(guard) = state.lock() {
            if let Some(ref cb) = guard.callback {
                cb(trimmed);
            }
        }
    }
}

fn update_capability_cache(caps: &RuntimeCapabilities) {
    YTDLP_READY_CACHE.store(caps.ytdlp_ready, Ordering::Relaxed);
    FFMPEG_READY_CACHE.store(caps.ffmpeg_ready, Ordering::Relaxed);
    FFPROBE_READY_CACHE.store(caps.ffprobe_ready, Ordering::Relaxed);
    GALLERYDL_READY_CACHE.store(caps.gallerydl_ready, Ordering::Relaxed);
}

fn update_single_tool_cache(tool: &str, available: bool) {
    match tool {
        "yt-dlp" => YTDLP_READY_CACHE.store(available, Ordering::Relaxed),
        "ffmpeg" => FFMPEG_READY_CACHE.store(available, Ordering::Relaxed),
        "ffprobe" => FFPROBE_READY_CACHE.store(available, Ordering::Relaxed),
        "gallery-dl" => GALLERYDL_READY_CACHE.store(available, Ordering::Relaxed),
        _ => {}
    }
}

impl<R: Runtime> LibreGetAndroid<R> {
    pub async fn get_runtime_capabilities(&self) -> Result<RuntimeCapabilities, String> {
        let caps = self
            .handle
            .run_mobile_plugin_async::<RuntimeCapabilities>(
                "getRuntimeCapabilities",
                EmptyPayload {},
            )
            .await
            .map_err(|e| e.to_string())?;
        update_capability_cache(&caps);
        Ok(caps)
    }

    pub async fn is_tool_available(&self, tool: &str) -> bool {
        let res = self
            .handle
            .run_mobile_plugin_async::<ToolAvailabilityResult>(
                "isToolAvailable",
                ToolQueryArgs {
                    tool: tool.to_string(),
                },
            )
            .await;
        match res {
            Ok(r) => {
                update_single_tool_cache(tool, r.available);
                r.available
            }
            Err(e) => {
                tracing::debug!("isToolAvailable('{}') failed: {}", tool, e);
                false
            }
        }
    }

    pub fn is_tool_available_sync(&self, tool: &str) -> bool {
        match tool {
            "yt-dlp" => YTDLP_READY_CACHE.load(Ordering::Relaxed),
            "ffmpeg" => FFMPEG_READY_CACHE.load(Ordering::Relaxed),
            "ffprobe" => FFPROBE_READY_CACHE.load(Ordering::Relaxed),
            "gallery-dl" => GALLERYDL_READY_CACHE.load(Ordering::Relaxed),
            _ => false,
        }
    }

    pub async fn tool_version(&self, tool: &str) -> Option<String> {
        self.handle
            .run_mobile_plugin_async::<ToolVersionResult>(
                "getToolVersion",
                ToolQueryArgs {
                    tool: tool.to_string(),
                },
            )
            .await
            .ok()
            .and_then(|r| r.version)
            .filter(|v| !v.is_empty())
    }

    pub async fn execute_process(
        &self,
        tool: &str,
        args: &[String],
        stream_output: bool,
        on_stdout: Option<LineCallback>,
        on_stderr: Option<LineCallback>,
        cancel: Option<tokio_util::sync::CancellationToken>,
    ) -> anyhow::Result<(bool, Option<i32>, Vec<u8>, Vec<u8>)> {
        let run_id = format!("proc-{}", RUN_SEQUENCE.fetch_add(1, Ordering::Relaxed));
        let _guard = StreamSinkGuard::register(&run_id, on_stdout, on_stderr);

        let payload = ExecuteProcessArgs {
            run_id: run_id.clone(),
            tool: tool.to_string(),
            args: args.to_vec(),
            stream_output,
        };

        let fut = self
            .handle
            .run_mobile_plugin_async::<ExecuteProcessResult>("executeProcess", payload);

        let out = if let Some(token) = cancel {
            tokio::select! {
                res = fut => res.map_err(|e| anyhow!("Android process failed: {}", e))?,
                _ = token.cancelled() => {
                    let _ = self
                        .handle
                        .run_mobile_plugin_async::<()>(
                            "cancelProcess",
                            CancelProcessArgs { run_id },
                        )
                        .await;
                    anyhow::bail!("Process cancelled");
                }
            }
        } else {
            fut.await
                .map_err(|e| anyhow!("Android process failed: {}", e))?
        };

        if out.cancelled {
            anyhow::bail!("Process cancelled");
        }

        Ok((
            out.success,
            out.exit_code,
            out.stdout.into_bytes(),
            out.stderr.into_bytes(),
        ))
    }

    pub async fn update_foreground_service(
        &self,
        active_count: u32,
        avg_percent: f64,
        total_speed_bytes_per_sec: f64,
        active_title: Option<String>,
        prevent_sleep: bool,
    ) -> Result<(), String> {
        self.handle
            .run_mobile_plugin_async::<()>(
                "updateForegroundService",
                ForegroundServiceArgs {
                    active_count,
                    avg_percent,
                    total_speed_bytes_per_sec,
                    active_title,
                    prevent_sleep,
                },
            )
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn export_to_media_store(
        &self,
        source_path: &str,
        title: &str,
        platform: &str,
        destination_uri: Option<&str>,
        organize_by_platform: bool,
    ) -> Result<MediaStoreExportResult, String> {
        self.handle
            .run_mobile_plugin_async::<MediaStoreExportResult>(
                "exportToMediaStore",
                MediaStoreExportArgs {
                    source_path: source_path.to_string(),
                    title: title.to_string(),
                    platform: platform.to_string(),
                    destination_uri: destination_uri.map(str::to_string),
                    organize_by_platform,
                },
            )
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn open_auth_webview(
        &self,
        request: AuthWebViewRequest,
    ) -> Result<AuthWebViewResult, String> {
        self.handle
            .run_mobile_plugin_async::<AuthWebViewResult>("openAuthWebView", request)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn udemy_api_get(&self, portal_name: &str, url: &str) -> anyhow::Result<String> {
        let res = self
            .handle
            .run_mobile_plugin_async::<UdemyApiGetResult>(
                "udemyApiGet",
                UdemyApiGetArgs {
                    portal_name: portal_name.to_string(),
                    url: url.to_string(),
                },
            )
            .await
            .map_err(|e| anyhow!("Android Udemy WebView API failed: {}", e))?;
        Ok(res.body)
    }

    pub async fn install_apk(&self, apk_path: &str) -> Result<InstallApkResult, String> {
        self.handle
            .run_mobile_plugin_async::<InstallApkResult>(
                "installApk",
                InstallApkArgs {
                    apk_path: apk_path.to_string(),
                },
            )
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn update_ytdlp(&self, channel: Option<&str>) -> Result<UpdateYtdlpResult, String> {
        self.handle
            .run_mobile_plugin_async::<UpdateYtdlpResult>(
                "updateYtdlp",
                UpdateYtdlpArgs {
                    channel: channel.map(str::to_string),
                },
            )
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn update_gallery_dl(&self) -> Result<UpdateYtdlpResult, String> {
        self.handle
            .run_mobile_plugin_async::<UpdateYtdlpResult>("updateGalleryDl", EmptyPayload {})
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn check_permissions(&self) -> Result<AndroidPermissionsStatus, String> {
        self.handle
            .run_mobile_plugin_async::<AndroidPermissionsStatus>(
                "getAppPermissions",
                EmptyPayload {},
            )
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn request_notification_permission(
        &self,
    ) -> Result<AndroidPermissionsStatus, String> {
        self.handle
            .run_mobile_plugin_async::<AndroidPermissionsStatus>(
                "requestNotificationPermission",
                EmptyPayload {},
            )
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn request_storage_permission(&self) -> Result<AndroidPermissionsStatus, String> {
        self.handle
            .run_mobile_plugin_async::<AndroidPermissionsStatus>(
                "requestStoragePermission",
                EmptyPayload {},
            )
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn open_app_settings(&self) -> Result<(), String> {
        self.handle
            .run_mobile_plugin_async::<()>("openAppSettings", EmptyPayload {})
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn pick_saf_directory(&self) -> Result<SafDirectoryResult, String> {
        self.handle
            .run_mobile_plugin_async::<SafDirectoryResult>("pickSafDirectory", EmptyPayload {})
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn import_picked_file(
        &self,
        request: ImportPickedFileRequest,
    ) -> Result<ImportPickedFileResult, String> {
        self.handle
            .run_mobile_plugin_async::<ImportPickedFileResult>("importPickedFile", request)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn save_document(
        &self,
        request: SaveDocumentRequest,
    ) -> Result<SaveDocumentResult, String> {
        self.handle
            .run_mobile_plugin_async::<SaveDocumentResult>("saveDocument", request)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn open_path_default(&self, path: &str) -> Result<(), String> {
        self.handle
            .run_mobile_plugin_async::<()>(
                "openPathDefault",
                PathOrUriArgs {
                    path: path.to_string(),
                },
            )
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn reveal_file(&self, path: &str) -> Result<(), String> {
        self.handle
            .run_mobile_plugin_async::<()>(
                "revealFile",
                PathOrUriArgs {
                    path: path.to_string(),
                },
            )
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn write_content_uri(&self, uri: &str, data: &[u8]) -> Result<(), String> {
        self.handle
            .run_mobile_plugin_async::<()>(
                "writeContentUri",
                WriteContentUriArgs {
                    uri: uri.to_string(),
                    data_base64: STANDARD.encode(data),
                },
            )
            .await
            .map_err(|e| e.to_string())
    }

    pub fn stat_content_uri(&self, uri: &str) -> Option<(u64, String)> {
        let res = self
            .handle
            .run_mobile_plugin::<ContentUriStatResult>(
                "statContentUri",
                ContentUriArgs {
                    uri: uri.to_string(),
                },
            )
            .ok()?;
        res.found.then_some((res.size, res.mime_type))
    }

    pub fn read_content_uri_chunk(&self, uri: &str, offset: u64, len: usize) -> Option<Vec<u8>> {
        let res = self
            .handle
            .run_mobile_plugin::<ReadContentUriChunkResult>(
                "readContentUriChunk",
                ReadContentUriChunkArgs {
                    uri: uri.to_string(),
                    offset,
                    length: len,
                },
            )
            .ok()?;
        if !res.ok {
            return None;
        }
        STANDARD.decode(&res.data_base64).ok()
    }

    pub async fn get_viewport_insets(&self) -> Result<ViewportInsets, String> {
        self.handle
            .run_mobile_plugin_async::<ViewportInsets>("getViewportInsets", EmptyPayload {})
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn get_dynamic_theme_palette(
        &self,
        dark: Option<bool>,
    ) -> Result<DynamicThemePalette, String> {
        self.handle
            .run_mobile_plugin_async::<DynamicThemePalette>(
                "getDynamicThemePalette",
                DynamicThemeArgs { dark },
            )
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn get_quick_share_enabled(&self) -> Result<QuickShareStatus, String> {
        self.handle
            .run_mobile_plugin_async::<QuickShareStatus>("getQuickShareEnabled", EmptyPayload {})
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn set_quick_share_enabled(&self, enabled: bool) -> Result<QuickShareStatus, String> {
        self.handle
            .run_mobile_plugin_async::<QuickShareStatus>(
                "setQuickShareEnabled",
                QuickShareArgs { enabled },
            )
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn activate_share_handler<F>(&self, on_share: F)
    where
        F: Fn(String, Option<String>) + Send + Sync + 'static,
    {
        let cb: ShareCallback = Box::new(on_share);
        let mut buffered = {
            let mut guard = match self.share_state.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            let existing = std::mem::take(&mut guard.pending);
            guard.callback = Some(cb);
            existing
        };

        if let Ok(kotlin_pending) = self
            .handle
            .run_mobile_plugin_async::<PendingSharesResult>("drainPendingShares", EmptyPayload {})
            .await
        {
            if !kotlin_pending.items.is_empty() {
                for item in kotlin_pending.items {
                    buffered.push((item.url, item.mode));
                }
            } else {
                for url in kotlin_pending.urls {
                    buffered.push((url, None));
                }
            }
        }

        for (url, mode) in buffered {
            if let Ok(guard) = self.share_state.lock() {
                if let Some(ref cb) = guard.callback {
                    cb(url, mode);
                }
            }
        }
    }

    pub fn activate_service_action_handler<F>(&self, on_action: F)
    where
        F: Fn(String) + Send + Sync + 'static,
    {
        let cb: ServiceActionCallback = Box::new(on_action);
        let buffered = {
            let mut guard = match self.service_action_state.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            let existing = std::mem::take(&mut guard.pending);
            guard.callback = Some(cb);
            existing
        };

        for action in buffered {
            if let Ok(guard) = self.service_action_state.lock() {
                if let Some(ref cb) = guard.callback {
                    cb(action);
                }
            }
        }
    }
}
