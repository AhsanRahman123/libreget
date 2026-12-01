use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use libreget_core::models::settings::AppSettings;
use libreget_core::platforms::bilibili::{BilibiliAuthCookie, BilibiliRuntimeProvider};
use libreget_core::platforms::cookie_provider::CookieProvider;

pub struct SharedCookieProvider;

impl CookieProvider for SharedCookieProvider {
    fn cookie_path_for(&self, domain: &str) -> Option<std::path::PathBuf> {
        let root = crate::cookies::root_domain_of(domain);
        if root.is_empty() {
            return None;
        }

        let slug = libreget_core::core::log_hook::current_cookie_slug();
        let path = crate::cookies::account_path_for_consumer(&root, slug.as_deref())
            .or_else(|| crate::cookies::account_path_for_consumer(&root, None))?;
        crate::cookies::touch_last_used(&root, slug.as_deref().unwrap_or("_default"));
        Some(path)
    }

    fn cookie_path_for_account(&self, domain: &str, slug: &str) -> Option<std::path::PathBuf> {
        let root = crate::cookies::root_domain_of(domain);
        if root.is_empty() {
            return None;
        }
        let path = crate::cookies::account_path_for_consumer(&root, Some(slug))?;
        crate::cookies::touch_last_used(&root, slug);
        Some(path)
    }

    fn manual_cookie_header(&self, domain: &str) -> Option<String> {
        let root = crate::cookies::root_domain_of(domain);
        if root != "x.com" && root != "twitter.com" {
            return None;
        }

        let raw = crate::storage::config::load_settings_standalone()
            .advanced
            .twitter_manual_cookie;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }

        let parsed = libreget_core::core::cookie_parser::parse_cookie_input(trimmed, "");
        if !parsed.cookie_string.trim().is_empty() {
            Some(parsed.cookie_string)
        } else {
            Some(trimmed.to_string())
        }
    }
}

pub struct SharedBilibiliRuntimeProvider;

impl BilibiliRuntimeProvider for SharedBilibiliRuntimeProvider {
    fn active_account_slug(&self) -> Option<String> {
        let registry = crate::cookies::load_registry();
        let bucket = registry.buckets.get("bilibili.com")?;

        if let Some(selected) = libreget_core::core::log_hook::current_cookie_slug() {
            if bucket
                .accounts
                .iter()
                .any(|a| a.slug == selected && a.slug != "_anonymous" && a.cookie_count > 0)
            {
                return Some(selected);
            }
        }

        let native = bucket
            .accounts
            .iter()
            .filter(|a| a.slug != "_anonymous" && a.slug != "_default" && a.cookie_count > 0)
            .max_by_key(|a| a.last_used_at_ms.unwrap_or(a.captured_at_ms))
            .map(|a| a.slug.clone());
        if native.is_some() {
            return native;
        }

        bucket
            .accounts
            .iter()
            .filter(|a| a.slug == "_default" && a.cookie_count > 0)
            .find(|a| bilibili_slug_has_session_cookie(&a.slug))
            .map(|a| a.slug.clone())
    }

    fn settings(&self) -> libreget_core::models::settings::AppSettings {
        crate::storage::config::load_settings_standalone()
    }

    fn persist_account(
        &self,
        cookies: &[BilibiliAuthCookie],
        uname: &str,
        source_label: &str,
    ) -> Result<String, String> {
        let slug = libreget_core::platforms::bilibili::auth::slug_from_uname(uname);
        let entries: Vec<crate::extension_storage::ExtensionCookie> = cookies
            .iter()
            .map(|cookie| crate::extension_storage::ExtensionCookie {
                domain: cookie.domain.clone(),
                http_only: cookie.http_only,
                path: cookie.path.clone(),
                secure: cookie.secure,
                expires: cookie.expires,
                name: cookie.name.clone(),
                value: cookie.value.clone(),
                host_only: cookie.host_only,
                same_site: cookie.same_site.clone(),
            })
            .collect();

        crate::cookies::storage::write_account_file("bilibili.com", &slug, &entries)
            .map_err(|e| e.to_string())?;

        let mut registry = crate::cookies::storage::load_registry();
        let now_ms = crate::cookies::storage::current_unix_ms();
        let bucket = registry
            .buckets
            .entry("bilibili.com".to_string())
            .or_insert_with(|| crate::cookies::storage::BucketEntry {
                platform_kind: "bilibili".to_string(),
                enabled: true,
                accounts: Vec::new(),
            });
        bucket.platform_kind = "bilibili".to_string();

        let alias = format!("{} · {}", uname, source_label);
        if let Some(existing) = bucket.accounts.iter_mut().find(|a| a.slug == slug) {
            existing.captured_at_ms = now_ms;
            existing.cookie_count = entries.len();
            existing.source_label = Some(source_label.to_string());
            existing.alias = alias;
        } else {
            bucket.accounts.push(crate::cookies::storage::AccountEntry {
                slug: slug.clone(),
                alias,
                source_url: Some("https://www.bilibili.com".to_string()),
                source_label: Some(source_label.to_string()),
                captured_at_ms: now_ms,
                cookie_count: entries.len(),
                last_used_at_ms: Some(now_ms),
            });
        }

        crate::cookies::storage::save_registry(&registry).map_err(|e| e.to_string())?;
        Ok(slug)
    }
}

fn bilibili_slug_has_session_cookie(slug: &str) -> bool {
    let path = match crate::cookies::account_path_for_consumer("bilibili.com", Some(slug)) {
        Some(p) => p,
        None => return false,
    };
    let content = match std::fs::read_to_string(&path) {
        Ok(c) => c,
        Err(_) => return false,
    };
    content.lines().any(|line| {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return false;
        }
        line.split('\t').nth(5) == Some("SESSDATA")
    })
}

pub fn install_default_core_providers() {
    libreget_core::platforms::cookie_provider::set_cookie_provider(Arc::new(SharedCookieProvider));
    libreget_core::platforms::bilibili::set_runtime_provider(Arc::new(
        SharedBilibiliRuntimeProvider,
    ));
}

#[async_trait]
pub trait AppHooks: Send + Sync {
    fn show_window(&self, _app: &tauri::AppHandle) {}

    fn on_settings_updated(
        &self,
        _app: &tauri::AppHandle,
        _previous: &AppSettings,
        _current: &AppSettings,
    ) -> Result<(), String> {
        Ok(())
    }

    fn on_settings_reset(&self, _app: &tauri::AppHandle, _defaults: &AppSettings) {}

    fn cancel_fallback_download(&self, _download_id: u64) -> bool {
        false
    }

    fn mcp_enabled(&self) -> bool {
        false
    }

    async fn mcp_handle_body(
        &self,
        _app: &tauri::AppHandle,
        _body: &serde_json::Value,
    ) -> Option<serde_json::Value> {
        None
    }

    async fn bilibili_webview_auth(
        &self,
        _app: &tauri::AppHandle,
    ) -> Result<Vec<(String, String)>, String> {
        Err("errors.bilibili.webview_unsupported".to_string())
    }

    async fn post_download_export(
        &self,
        _app: &tauri::AppHandle,
        _file_path: &std::path::Path,
        _title: &str,
        _platform: &str,
    ) -> Option<std::path::PathBuf> {
        None
    }
}

struct NoopAppHooks;

#[async_trait]
impl AppHooks for NoopAppHooks {}

static APP_HOOKS: OnceLock<Arc<dyn AppHooks>> = OnceLock::new();
static NOOP_APP_HOOKS: NoopAppHooks = NoopAppHooks;

pub fn set_app_hooks(hooks: Arc<dyn AppHooks>) {
    let _ = APP_HOOKS.set(hooks);
}

pub fn app_hooks() -> &'static dyn AppHooks {
    match APP_HOOKS.get() {
        Some(hooks) => hooks.as_ref(),
        None => &NOOP_APP_HOOKS,
    }
}
