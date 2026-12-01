pub mod app_lifecycle;
pub mod bilibili_auth;
pub mod dependencies;
pub mod diagnostics;
pub mod downloads;
pub mod integration;
pub mod media_history;
pub mod p2p;
pub mod plugins;
pub mod rules;
pub mod settings;
pub mod smart_speed;
pub mod torrent_playback;
pub mod yt_templates;

#[inline]
pub fn dispatch_invoke<R: tauri::Runtime, F: FnOnce(tauri::ipc::Invoke<R>) -> bool>(
    invoke: tauri::ipc::Invoke<R>,
    handler: F,
) -> bool {
    handler(invoke)
}

macro_rules! shared_commands {
    ($( $path:path => $name:literal ),* $(,)?) => {
        pub fn is_shared_command(command: &str) -> bool {
            matches!(command, $( $name )|*)
        }

        pub fn handle_shared_invoke(invoke: tauri::ipc::Invoke<tauri::Wry>) -> bool {
            $crate::commands::dispatch_invoke(invoke, tauri::generate_handler![$( $path ),*])
        }
    };
}

shared_commands! {
    crate::local_bridge::media_stream_url => "media_stream_url",
    bilibili_auth::bilibili_qr_generate => "bilibili_qr_generate",
    bilibili_auth::bilibili_qr_poll => "bilibili_qr_poll",
    bilibili_auth::bilibili_captcha_challenge => "bilibili_captcha_challenge",
    bilibili_auth::bilibili_sms_send => "bilibili_sms_send",
    bilibili_auth::bilibili_sms_verify => "bilibili_sms_verify",
    bilibili_auth::bilibili_preview_info => "bilibili_preview_info",
    bilibili_auth::bilibili_import_watch_later => "bilibili_import_watch_later",
    bilibili_auth::bilibili_import_history => "bilibili_import_history",
    bilibili_auth::bilibili_account_status => "bilibili_account_status",
    bilibili_auth::bilibili_webview_login => "bilibili_webview_login",
    diagnostics::get_hwaccel_info => "get_hwaccel_info",
    diagnostics::diagnose_download_error => "diagnose_download_error",
    diagnostics::flight_recorder_dump => "flight_recorder_dump",
    diagnostics::flight_recorder_clear => "flight_recorder_clear",
    diagnostics::preflight_batch => "preflight_batch",
    downloads::check_cookie_error => "check_cookie_error",
    downloads::validate_output_path => "validate_output_path",
    downloads::detect_platform => "detect_platform",
    downloads::get_media_formats => "get_media_formats",
    downloads::prefetch_media_info => "prefetch_media_info",
    downloads::torrent_contents => "torrent_contents",
    downloads::metadata_fetch => "metadata_fetch",
    downloads::thumbnails_list => "thumbnails_list",
    downloads::thumbnail_save => "thumbnail_save",
    downloads::subtitles_list => "subtitles_list",
    downloads::subtitles_save => "subtitles_save",
    downloads::subtitles_merge => "subtitles_merge",
    downloads::comments_fetch => "comments_fetch",
    downloads::chapters_fetch => "chapters_fetch",
    downloads::tools_save_text => "tools_save_text",
    downloads::livechat_fetch => "livechat_fetch",
    downloads::playlist_entries => "playlist_entries",
    downloads::download_from_url => "download_from_url",
    downloads::download_with_custom_args => "download_with_custom_args",
    downloads::cancel_generic_download => "cancel_generic_download",
    downloads::pause_download => "pause_download",
    downloads::resume_download => "resume_download",
    downloads::retry_download => "retry_download",
    downloads::failed_download_leftovers => "failed_download_leftovers",
    downloads::remove_download => "remove_download",
    downloads::get_download_command => "get_download_command",
    downloads::retry_download_with_command => "retry_download_with_command",
    downloads::get_download_log => "get_download_log",
    downloads::get_recovery_items => "get_recovery_items",
    downloads::get_download_history => "get_download_history",
    downloads::clear_download_history => "clear_download_history",
    downloads::discard_recovery => "discard_recovery",
    downloads::restore_recovery => "restore_recovery",
    downloads::parse_batch_file => "parse_batch_file",
    downloads::update_max_concurrent => "update_max_concurrent",
    downloads::pause_all_downloads => "pause_all_downloads",
    downloads::resume_all_downloads => "resume_all_downloads",
    downloads::reorder_queue => "reorder_queue",
    downloads::clear_finished_downloads => "clear_finished_downloads",
    downloads::reveal_file => "reveal_file",
    downloads::open_path_default => "open_path_default",
    yt_templates::yt_templates_list => "yt_templates_list",
    yt_templates::yt_templates_save => "yt_templates_save",
    yt_templates::yt_templates_delete => "yt_templates_delete",
    torrent_playback::torrent_playback_readiness => "torrent_playback_readiness",
    media_history::check_media_changed => "check_media_changed",
    media_history::record_media_snapshot => "record_media_snapshot",
    rules::list_rules => "list_rules",
    rules::save_rules => "save_rules",
    rules::preview_rule_match => "preview_rule_match",
    smart_speed::compute_silence_map => "compute_silence_map",
    smart_speed::silence_skip_target => "silence_skip_target",
    smart_speed::forget_silence_map => "forget_silence_map",
    settings::get_settings => "get_settings",
    settings::update_settings => "update_settings",
    settings::reset_settings => "reset_settings",
    settings::mark_onboarding_complete => "mark_onboarding_complete",
    settings::mark_legal_acknowledged => "mark_legal_acknowledged",
    settings::get_bridge_info => "get_bridge_info",
    settings::rotate_bridge_token => "rotate_bridge_token",
    settings::bridge_open_pairing => "bridge_open_pairing",
    crate::cookies::commands::cookies_list => "cookies_list",
    crate::cookies::commands::cookies_read => "cookies_read",
    crate::cookies::commands::cookies_import => "cookies_import",
    crate::cookies::commands::cookies_clear => "cookies_clear",
    crate::cookies::commands::cookies_clear_batch => "cookies_clear_batch",
    crate::cookies::commands::cookies_rename => "cookies_rename",
    crate::cookies::commands::cookies_accounts_for_url => "cookies_accounts_for_url",
    crate::cookies::commands::cookies_read_as_json => "cookies_read_as_json",
    crate::cookies::commands::cookies_import_file => "cookies_import_file",
    crate::cookies::commands::cookies_export_to => "cookies_export_to",
    crate::cookies::commands::cookies_add_account => "cookies_add_account",
    crate::cookies::commands::cookies_set_bucket_enabled => "cookies_set_bucket_enabled",
    crate::cookies::commands::cookies_health => "cookies_health",
    crate::cookies::commands::cookies_test => "cookies_test",
    dependencies::check_dependencies => "check_dependencies",
    dependencies::check_ytdlp_available => "check_ytdlp_available",
    dependencies::install_dependency => "install_dependency",
    dependencies::dependency_archived_versions => "dependency_archived_versions",
    dependencies::rollback_dependency => "rollback_dependency",
    dependencies::dependency_variants => "dependency_variants",
    dependencies::dependency_install_dir => "dependency_install_dir",
    dependencies::set_dependency_path => "set_dependency_path",
    dependencies::clear_dependency_path => "clear_dependency_path",
    dependencies::dependency_custom_path => "dependency_custom_path",
    plugins::list_plugins => "list_plugins",
    plugins::get_plugin_frontend_path => "get_plugin_frontend_path",
    plugins::set_plugin_enabled => "set_plugin_enabled",
    plugins::uninstall_plugin => "uninstall_plugin",
    plugins::get_loaded_plugin_manifests => "get_loaded_plugin_manifests",
    plugins::get_plugin_i18n => "get_plugin_i18n",
    plugins::plugin_command => "plugin_command",
    plugins::fetch_marketplace_registry => "fetch_marketplace_registry",
    plugins::install_plugin_from_registry => "install_plugin_from_registry",
    plugins::check_plugin_updates => "check_plugin_updates",
    plugins::update_plugin => "update_plugin",
    integration::register_external_frontend => "register_external_frontend",
    p2p::p2p_send_file => "p2p_send_file",
    p2p::p2p_cancel_send => "p2p_cancel_send",
    p2p::p2p_pause_send => "p2p_pause_send",
    p2p::p2p_resume_send => "p2p_resume_send",
    app_lifecycle::force_exit_app => "force_exit_app",
    app_lifecycle::get_debug_info => "get_debug_info",
    app_lifecycle::get_portable_info => "get_portable_info",
    app_lifecycle::get_app_capabilities => "get_app_capabilities",
}
