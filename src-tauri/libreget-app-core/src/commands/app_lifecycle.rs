use serde::Serialize;
use tauri::AppHandle;

#[tauri::command]
pub fn force_exit_app(app: AppHandle) {
    app.exit(0);
}

#[derive(Debug, Serialize)]
pub struct DebugInfo {
    pub os: String,
    pub arch: String,
    pub os_family: String,
    pub proxy_enabled: bool,
}

#[tauri::command]
pub fn get_debug_info(app: AppHandle) -> DebugInfo {
    let settings = crate::storage::config::load_settings(&app);
    DebugInfo {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        os_family: std::env::consts::FAMILY.to_string(),
        proxy_enabled: settings.proxy.enabled,
    }
}

#[derive(Debug, Serialize)]
pub struct PortableInfo {
    pub is_portable: bool,
    pub data_dir: Option<String>,
    /// Whether the UI should warn that the WebView is not portable here.
    ///
    /// Only macOS: wry does not read `data_directory` on WKWebView, so the
    /// session data stays under `~/Library` no matter where the app runs from.
    /// Windows and Linux redirect it in `lib.rs`, so there is nothing to warn
    /// about there. See issue #227.
    pub macos_webview_notice: bool,
}

/// Reports what portable mode actually covers on this platform.
///
/// Reads the same environment `main.rs` publishes rather than re-detecting
/// `portable.txt`, so there is a single source of truth for the mode.
#[tauri::command]
pub fn get_portable_info() -> PortableInfo {
    let is_portable = std::env::var("LIBREGET_PORTABLE").ok().as_deref() == Some("1");

    PortableInfo {
        is_portable,
        data_dir: std::env::var("LIBREGET_DATA_DIR").ok(),
        macos_webview_notice: cfg!(target_os = "macos") && is_portable,
    }
}

/// Feature capabilities supported by the current runtime target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppCapabilities {
    pub is_mobile: bool,
    pub ai: bool,
    pub channels: bool,
    pub rpc: bool,
    pub browser_extension: bool,
    pub dedupe: bool,
    pub video_ops: bool,
    pub reencode: bool,
    pub subtitle_workshop: bool,
    pub search_videos: bool,
    pub spicetify: bool,
    pub cookies_from_browser: bool,
    pub system_tray: bool,
    pub hotkeys: bool,
    pub autostart: bool,
    pub nami_ready: bool,
    pub tools_page: bool,
    pub tools_ready: Vec<String>,
}

pub fn app_capabilities_for(is_mobile: bool) -> AppCapabilities {
    let desktop = !is_mobile;
    AppCapabilities {
        is_mobile,
        ai: desktop,
        channels: desktop,
        rpc: desktop,
        browser_extension: desktop,
        dedupe: desktop,
        video_ops: desktop,
        reencode: desktop,
        subtitle_workshop: desktop,
        search_videos: desktop,
        spicetify: desktop,
        cookies_from_browser: desktop,
        system_tray: desktop,
        hotkeys: desktop,
        autostart: desktop,
        nami_ready: desktop,
        tools_page: desktop,
        tools_ready: Vec::new(),
    }
}

/// Reports which desktop and media capabilities are available in this build.
#[tauri::command]
pub fn get_app_capabilities() -> AppCapabilities {
    app_capabilities_for(cfg!(any(feature = "mobile", target_os = "android")))
}

#[cfg(test)]
mod tests {
    use super::app_capabilities_for;

    #[test]
    fn mobile_disables_unported_desktop_capabilities() {
        let caps = app_capabilities_for(true);
        assert!(caps.is_mobile);
        assert!(!caps.ai);
        assert!(!caps.channels);
        assert!(!caps.rpc);
        assert!(!caps.browser_extension);
        assert!(!caps.dedupe);
        assert!(!caps.video_ops);
        assert!(!caps.reencode);
        assert!(!caps.subtitle_workshop);
        assert!(!caps.search_videos);
        assert!(!caps.spicetify);
        assert!(!caps.cookies_from_browser);
        assert!(!caps.system_tray);
        assert!(!caps.hotkeys);
        assert!(!caps.autostart);
        assert!(!caps.nami_ready);
        assert!(!caps.tools_page);
        assert!(caps.tools_ready.is_empty());
    }

    #[test]
    fn desktop_enables_desktop_capabilities() {
        let caps = app_capabilities_for(false);
        assert!(!caps.is_mobile);
        assert!(caps.ai);
        assert!(caps.channels);
        assert!(caps.rpc);
        assert!(caps.browser_extension);
        assert!(caps.dedupe);
        assert!(caps.video_ops);
        assert!(caps.reencode);
        assert!(caps.subtitle_workshop);
        assert!(caps.search_videos);
        assert!(caps.spicetify);
        assert!(caps.cookies_from_browser);
        assert!(caps.system_tray);
        assert!(caps.hotkeys);
        assert!(caps.autostart);
        assert!(caps.nami_ready);
        assert!(caps.tools_page);
    }
}
