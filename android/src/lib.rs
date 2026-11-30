use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AndroidRuntimeStatus {
    pub platform: &'static str,
    pub version: &'static str,
    pub phase: u8,
}

#[tauri::command]
fn android_runtime_status() -> AndroidRuntimeStatus {
    AndroidRuntimeStatus {
        platform: "android",
        version: env!("CARGO_PKG_VERSION"),
        phase: 1,
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt().try_init();

    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_store::Builder::default().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_deep_link::init())
        .invoke_handler(tauri::generate_handler![android_runtime_status])
        .run(tauri::generate_context!())
        .expect("error while running LibreGet Android application");
}
