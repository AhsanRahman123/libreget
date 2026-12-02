const COMMANDS: &[&str] = &[
    "get_runtime_capabilities",
    "check_permissions",
    "request_notification_permission",
    "request_storage_permission",
    "open_app_settings",
    "pick_saf_directory",
    "import_picked_file",
    "save_document",
    "open_path_default",
    "reveal_file",
    "write_content_uri",
    "get_viewport_insets",
    "get_dynamic_theme_palette",
    "get_quick_share_enabled",
    "set_quick_share_enabled",
];

fn main() {
    tauri_plugin::Builder::new(COMMANDS)
        .android_path("android")
        .build();
}
