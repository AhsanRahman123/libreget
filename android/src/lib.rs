use std::collections::HashMap;
use std::sync::Arc;

use libreget_core::core::registry::PlatformRegistry;
use libreget_plugin_sdk::{LibregetPlugin, PluginHost, PluginManifest};
use serde::Serialize;
use tauri::{Emitter, Manager};

pub struct AndroidEmbeddedPlugin {
    pub manifest: PluginManifest,
    pub instance: Arc<dyn LibregetPlugin>,
}

pub struct AndroidState {
    pub registry: PlatformRegistry,
    pub download_queue: Arc<tokio::sync::Mutex<libreget_app_core::core::queue::DownloadQueue>>,
    pub torrent_session: Arc<tokio::sync::Mutex<Option<Arc<librqbit::Session>>>>,
    pub plugins: Arc<tokio::sync::RwLock<HashMap<String, AndroidEmbeddedPlugin>>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AndroidRuntimeStatus {
    pub platform: &'static str,
    pub version: &'static str,
    pub phase: u8,
    pub paths_initialized: bool,
    pub registered_platforms: Vec<String>,
    pub embedded_plugins: Vec<String>,
}

#[tauri::command]
async fn android_runtime_status(
    state: tauri::State<'_, AndroidState>,
) -> Result<AndroidRuntimeStatus, String> {
    let mut embedded_plugins: Vec<String> = state.plugins.read().await.keys().cloned().collect();
    embedded_plugins.sort();
    let names = state.registry.names();
    let registered_platforms: Vec<String> = names.into_iter().map(str::to_string).collect();
    Ok(AndroidRuntimeStatus {
        platform: "android",
        version: env!("CARGO_PKG_VERSION"),
        phase: 2,
        paths_initialized: libreget_core::fs_paths::has_custom_paths(),
        registered_platforms,
        embedded_plugins,
    })
}

#[tauri::command]
async fn invoke_embedded_plugin(
    state: tauri::State<'_, AndroidState>,
    plugin_id: String,
    command: String,
    args: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let instance = {
        let plugins = state.plugins.read().await;
        plugins
            .get(&plugin_id)
            .map(|entry| Arc::clone(&entry.instance))
            .ok_or_else(|| format!("Embedded plugin '{}' is not loaded", plugin_id))?
    };
    instance.handle_command(command, args).await
}

fn build_mobile_registry(
    torrent_session: Arc<tokio::sync::Mutex<Option<Arc<librqbit::Session>>>>,
) -> PlatformRegistry {
    let mut registry = PlatformRegistry::new();
    registry.register(Arc::new(
        libreget_core::platforms::InstagramDownloader::new(),
    ));
    registry.register(Arc::new(libreget_core::platforms::ThreadsDownloader::new()));
    registry.register(Arc::new(
        libreget_core::platforms::PinterestDownloader::new(),
    ));
    registry.register(Arc::new(libreget_core::platforms::TikTokDownloader::new()));
    registry.register(Arc::new(libreget_core::platforms::TwitterDownloader::new()));
    registry.register(Arc::new(
        libreget_core::platforms::TwitchClipsDownloader::new(),
    ));
    registry.register(Arc::new(libreget_core::platforms::BlueskyDownloader::new()));
    registry.register(Arc::new(libreget_core::platforms::RedditDownloader::new()));
    registry.register(Arc::new(libreget_core::platforms::YouTubeDownloader::new()));
    registry.register(Arc::new(libreget_core::platforms::VimeoDownloader::new()));
    registry.register(Arc::new(libreget_core::platforms::BilibiliDownloader::new()));
    registry.register(Arc::new(libreget_core::platforms::DouyinDownloader::new()));
    registry.register(Arc::new(
        libreget_app_core::platforms::MagnetDownloader::new(torrent_session),
    ));
    registry.register(Arc::new(libreget_core::platforms::P2pDownloader::new()));
    registry.register(Arc::new(libreget_core::platforms::GdocsDownloader::new()));
    registry.register(Arc::new(
        libreget_core::platforms::DirectFileDownloader::new(),
    ));
    registry
}

fn init_embedded_plugins(
    app_handle: &tauri::AppHandle,
    host: &Arc<dyn PluginHost>,
) -> anyhow::Result<HashMap<String, AndroidEmbeddedPlugin>> {
    let mut map = HashMap::new();

    let mut convert = libreget_plugin_convert::ConvertPlugin::new();
    convert.initialize(Arc::clone(host))?;
    map.insert(
        convert.id().to_string(),
        AndroidEmbeddedPlugin {
            manifest: libreget_plugin_convert::manifest(),
            instance: Arc::new(convert),
        },
    );

    let mut telegram = libreget_plugin_telegram::TelegramPlugin::new();
    telegram.initialize(Arc::clone(host))?;
    map.insert(
        telegram.id().to_string(),
        AndroidEmbeddedPlugin {
            manifest: libreget_plugin_telegram::manifest(),
            instance: Arc::new(telegram),
        },
    );

    let mut courses = libreget_plugin_courses::CoursesPlugin::new().with_app(app_handle.clone());
    courses.initialize(Arc::clone(host))?;
    map.insert(
        courses.id().to_string(),
        AndroidEmbeddedPlugin {
            manifest: libreget_plugin_courses::manifest(),
            instance: Arc::new(courses),
        },
    );

    Ok(map)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt().try_init();

    let torrent_session: Arc<tokio::sync::Mutex<Option<Arc<librqbit::Session>>>> =
        Arc::new(tokio::sync::Mutex::new(None));
    let registry = build_mobile_registry(Arc::clone(&torrent_session));
    let download_queue = Arc::new(tokio::sync::Mutex::new(
        libreget_app_core::core::queue::DownloadQueue::new(2),
    ));

    let state = AndroidState {
        registry,
        download_queue,
        torrent_session,
        plugins: Arc::new(tokio::sync::RwLock::new(HashMap::new())),
    };

    tauri::Builder::default()
        .manage(state)
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_store::Builder::default().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_deep_link::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let cache_dir = app.path().app_cache_dir()?;
            let downloads_dir = app
                .path()
                .download_dir()
                .unwrap_or_else(|_| data_dir.join("downloads"));

            let _ = libreget_core::fs_paths::set_app_paths(Arc::new(
                libreget_core::fs_paths::AndroidPaths::new(
                    data_dir.clone(),
                    cache_dir,
                    downloads_dir,
                ),
            ));

            libreget_app_core::providers::install_default_core_providers();

            {
                let handle = app.handle().clone();
                libreget_core::platforms::bilibili::notify::set_emitter(Box::new(
                    move |event: &str, payload: serde_json::Value| {
                        let _ = handle.emit(event, payload);
                    },
                ));
            }

            {
                let app_handle = app.handle().clone();
                libreget_core::core::log_hook::set_log_sink(Arc::new(move |id, line| {
                    libreget_app_core::core::flight_recorder::record(line);
                    if libreget_app_core::core::download_log::push_line(id, line) {
                        let _ = app_handle.emit(
                            "download-log-update",
                            serde_json::json!({ "id": id, "line": line }),
                        );
                    }
                }));
            }

            let settings = libreget_app_core::storage::config::load_settings(app.handle());
            libreget_core::core::http_client::init_proxy(settings.proxy.clone());
            libreget_core::core::http_fetcher::set_global_max_concurrent_segments(
                settings.advanced.max_concurrent_segments as usize,
            );

            libreget_app_core::core::recovery::init_from_disk();
            libreget_app_core::core::queue_history::init_from_disk();

            let state = app.state::<AndroidState>();
            let queue = Arc::clone(&state.download_queue);
            libreget_app_core::core::queue::start_scheduler(
                app.handle().clone(),
                Arc::clone(&queue),
            );

            {
                let app_handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let snapshot = {
                        let mut q = queue.lock().await;
                        q.hydrate_from_history();
                        q.get_state()
                    };
                    if !snapshot.is_empty() {
                        libreget_app_core::core::queue::emit_queue_state_from_state(
                            &app_handle,
                            snapshot,
                        );
                    }
                });
            }

            let plugins_dir = data_dir.join("plugins");
            let host: Arc<dyn PluginHost> =
                Arc::new(libreget_app_core::plugin_host::PluginHostImpl::new(
                    app.handle().clone(),
                    plugins_dir,
                ));
            let loaded_plugins = init_embedded_plugins(app.handle(), &host)
                .map_err(|e| std::io::Error::other(e.to_string()))?;
            if let Ok(mut guard) = state.plugins.try_write() {
                *guard = loaded_plugins;
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            android_runtime_status,
            invoke_embedded_plugin
        ])
        .run(tauri::generate_context!())
        .expect("error while running LibreGet Android application");
}
