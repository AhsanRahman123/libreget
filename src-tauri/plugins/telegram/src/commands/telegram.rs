use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use base64::Engine;
use libreget_plugin_sdk::PluginHost;

use crate::platforms::telegram::api::{
    self, TelegramChat, TelegramMediaPage, TelegramMediaPageResult,
};
use crate::platforms::telegram::auth::{self, QrPollStatus, VerifyError};
use crate::platforms::telegram::thumbnail_cache;
use crate::settings_helper;
use crate::state::{TelegramPluginState, TelegramTransferRecord, TransferStatus};

/// Machine-readable error kind for a transfer failure, when one applies.
/// Session failures carry `"session_needs_relogin"` (item L) so the
/// frontend can prompt a re-login instead of showing a raw RPC error.
pub fn transfer_error_kind(err_str: &str) -> Option<String> {
    if auth::is_session_needs_relogin(err_str) {
        Some(auth::SESSION_NEEDS_RELOGIN_KIND.to_string())
    } else {
        None
    }
}

/// Transfer key for a single download / a batch file, matching the
/// frontend transfers store key format (`"<id>"` / `"<batch_id>:<message_id>"`).
pub fn transfer_key(id: u64, batch_id: Option<u64>, message_id: Option<i32>) -> String {
    match (batch_id, message_id) {
        (Some(b), Some(m)) => format!("{}:{}", b, m),
        _ => format!("{}", id),
    }
}

fn emit_event<T: Serialize>(host: &Option<Arc<dyn PluginHost>>, name: &str, payload: &T) {
    if let Some(h) = host {
        if let Ok(val) = serde_json::to_value(payload) {
            let _ = h.emit_event(name, val);
        }
    }
}

#[derive(Clone, Serialize)]
struct GenericDownloadProgress {
    id: u64,
    title: String,
    platform: String,
    percent: f64,
    /// Round 7 citizenship: every per-file event names its transfer,
    /// so the frontend can give each file its own Downloads card.
    /// Batch aggregate events carry `aggregate: true` and no key, and
    /// must never become a Downloads card themselves.
    #[serde(skip_serializing_if = "Option::is_none")]
    transfer_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    batch_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message_id: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat_title: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    aggregate: bool,
}

#[derive(Clone, Serialize)]
struct GenericDownloadComplete {
    id: u64,
    title: String,
    platform: String,
    success: bool,
    error: Option<String>,
    file_path: Option<String>,
    file_size_bytes: Option<u64>,
    file_count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    transfer_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    batch_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message_id: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat_title: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    aggregate: bool,
}

fn frontend_status(status: TransferStatus) -> &'static str {
    match status {
        TransferStatus::Queued => "queued",
        TransferStatus::Active => "downloading",
        TransferStatus::Paused => "paused",
        TransferStatus::Failed => "error",
        TransferStatus::Completed => "done",
        TransferStatus::Cancelled => "cancelled",
    }
}

fn batch_status_name(status: TransferStatus) -> &'static str {
    match status {
        TransferStatus::Queued => "waiting",
        TransferStatus::Active => "downloading",
        TransferStatus::Paused => "paused",
        TransferStatus::Failed => "error",
        TransferStatus::Completed => "done",
        TransferStatus::Cancelled => "cancelled",
    }
}

/// Emit one per-file transfer event with full identity. Batch files
/// use the batch-file-status channel; singles use the generic
/// channels. Either way the frontend can create the correct
/// Downloads citizen from the event alone, even if it arrives before
/// the page registers the batch.
fn emit_transfer_event(
    host: &Option<Arc<dyn PluginHost>>,
    rec: &TelegramTransferRecord,
    status: TransferStatus,
    percent: f64,
    error: Option<String>,
    file_path: Option<String>,
) {
    if let (Some(batch_id), Some(message_id)) = (rec.batch_id, rec.message_id) {
        emit_event(
            host,
            "telegram-batch-file-status",
            &BatchFileStatus {
                batch_id,
                message_id,
                status: batch_status_name(status).to_string(),
                percent,
                error,
                transfer_key: Some(rec.key.clone()),
                file_name: Some(rec.file_name.clone()),
                file_size: Some(rec.file_size),
                chat_id: Some(rec.chat_id),
                chat_title: rec.chat_title.clone(),
                file_path,
            },
        );
        return;
    }
    if status.is_terminal() {
        emit_event(
            host,
            "generic-download-complete",
            &GenericDownloadComplete {
                id: rec.id,
                title: rec.file_name.clone(),
                platform: "telegram".to_string(),
                success: status == TransferStatus::Completed,
                error,
                file_path: file_path.or_else(|| rec.output_path.clone()),
                file_size_bytes: (rec.file_size > 0).then_some(rec.file_size),
                file_count: Some(1),
                transfer_key: Some(rec.key.clone()),
                batch_id: rec.batch_id,
                message_id: rec.message_id,
                status: Some(frontend_status(status).to_string()),
                file_name: Some(rec.file_name.clone()),
                chat_title: rec.chat_title.clone(),
                aggregate: false,
            },
        );
    } else {
        emit_event(
            host,
            "generic-download-progress",
            &GenericDownloadProgress {
                id: rec.id,
                title: rec.file_name.clone(),
                platform: "telegram".to_string(),
                percent,
                transfer_key: Some(rec.key.clone()),
                batch_id: rec.batch_id,
                message_id: rec.message_id,
                status: Some(frontend_status(status).to_string()),
                file_name: Some(rec.file_name.clone()),
                file_size_bytes: (rec.file_size > 0).then_some(rec.file_size),
                chat_title: rec.chat_title.clone(),
                aggregate: false,
            },
        );
    }
}

async fn emit_record_status(
    host: &Option<Arc<dyn PluginHost>>,
    registry: &crate::state::TransferRegistry,
    key: &str,
    status: TransferStatus,
    error: Option<String>,
    file_path: Option<String>,
) {
    if let Some(rec) = registry.get(key).await {
        let percent = if status == TransferStatus::Completed {
            100.0
        } else {
            rec.percent
        };
        emit_transfer_event(host, &rec, status, percent, error, file_path);
    }
}

/// True only for a local cancellation. A network drop displays as
/// "dropped (cancelled)" in grammers; substring-matching "cancelled"
/// recorded network failures as Cancelled and deleted partials.
fn is_local_cancel(cancel_token: &CancellationToken, err_str: &str) -> bool {
    cancel_token.is_cancelled() || err_str == "Download cancelled"
}

#[derive(Clone, Serialize)]
pub struct TelegramDownloadStarted {
    pub id: u64,
    pub file_name: String,
}

pub async fn telegram_check_session(state: &TelegramPluginState) -> Result<String, String> {
    auth::check_session(&state.telegram_session)
        .await
        .map_err(|e| e.to_string())
}

#[derive(Clone, Serialize)]
pub struct QrStartResponse {
    pub svg: String,
    pub expires: i32,
}

pub async fn telegram_qr_start(state: &TelegramPluginState) -> Result<QrStartResponse, String> {
    let result = auth::qr_login_start(&state.telegram_session)
        .await
        .map_err(|e| e.to_string())?;
    Ok(QrStartResponse {
        svg: result.qr_svg,
        expires: result.expires,
    })
}

pub async fn telegram_qr_poll(state: &TelegramPluginState) -> Result<String, String> {
    match auth::qr_login_poll(&state.telegram_session).await {
        Ok(QrPollStatus::Waiting) => Ok("waiting".to_string()),
        Ok(QrPollStatus::Success { phone }) => Ok(format!("success:{}", phone)),
        Ok(QrPollStatus::PasswordRequired { hint }) => {
            if hint.is_empty() {
                Ok("password_required".to_string())
            } else {
                Ok(format!("password_required:{}", hint))
            }
        }
        Err(e) => Err(e.to_string()),
    }
}

pub async fn telegram_send_code(state: &TelegramPluginState, phone: String) -> Result<(), String> {
    auth::send_code(&state.telegram_session, &phone)
        .await
        .map_err(|e| e.to_string())
}

pub async fn telegram_verify_code(
    state: &TelegramPluginState,
    code: String,
) -> Result<String, String> {
    match auth::verify_code(&state.telegram_session, &code).await {
        Ok(phone) => Ok(phone),
        Err(VerifyError::InvalidCode) => Err("invalid_code".to_string()),
        Err(VerifyError::PasswordRequired { hint }) => Err(format!("password_required:{}", hint)),
        Err(VerifyError::NoSession) => Err("no_session".to_string()),
        Err(VerifyError::Other(msg)) => Err(msg),
    }
}

pub async fn telegram_verify_2fa(
    state: &TelegramPluginState,
    password: String,
) -> Result<String, String> {
    auth::verify_password(&state.telegram_session, &password)
        .await
        .map_err(|e| e.to_string())
}

pub async fn telegram_logout(state: &TelegramPluginState) -> Result<(), String> {
    thumbnail_cache::clear_cache().await;
    auth::logout(&state.telegram_session)
        .await
        .map_err(|e| e.to_string())
}

pub async fn telegram_list_chats(state: &TelegramPluginState) -> Result<Vec<TelegramChat>, String> {
    api::list_chats(&state.telegram_session)
        .await
        .map_err(|e| e.to_string())
}

pub async fn telegram_list_media(
    state: &TelegramPluginState,
    chat_id: i64,
    chat_type: String,
    media_type: Option<String>,
    cursor: Option<String>,
    limit: u32,
) -> Result<TelegramMediaPage, String> {
    let fix_extensions = settings_helper::load_settings()
        .telegram
        .fix_file_extensions;
    api::list_media(
        &state.telegram_session,
        chat_id,
        &chat_type,
        media_type.as_deref(),
        cursor.as_deref(),
        limit,
        fix_extensions,
    )
    .await
    .map_err(|e| e.to_string())
}

/// Round 8: one exact page of a media tab with true totals/counts.
/// Counting progress is emitted as `telegram-media-scan-progress`
/// events so the page can say what it is doing with real numbers.
#[allow(clippy::too_many_arguments)]
pub async fn telegram_list_media_page(
    host: Option<Arc<dyn PluginHost>>,
    state: &TelegramPluginState,
    chat_id: i64,
    chat_type: String,
    media_type: Option<String>,
    query: String,
    page: u32,
    page_size: u32,
    sort_key: String,
    sort_dir: String,
    refresh: bool,
) -> Result<TelegramMediaPageResult, String> {
    let fix_extensions = settings_helper::load_settings()
        .telegram
        .fix_file_extensions;
    let progress = |p: api::MediaScanProgress| {
        emit_event(&host, "telegram-media-scan-progress", &p);
    };
    api::list_media_page(
        &state.telegram_session,
        chat_id,
        &chat_type,
        media_type.as_deref(),
        &query,
        page,
        page_size,
        &sort_key,
        &sort_dir,
        refresh,
        fix_extensions,
        &progress,
    )
    .await
    .map_err(|e| e.to_string())
}

pub fn sanitize_folder_name(name: &str) -> String {
    let forbidden = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
    let cleaned: String = name
        .chars()
        .map(|c| {
            if forbidden.contains(&c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();

    let trimmed = cleaned.trim().trim_matches('.').trim();
    if trimmed.is_empty() {
        return "Telegram Media".to_string();
    }

    let upper = trimmed.to_ascii_uppercase();
    let is_reserved = matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );

    if is_reserved {
        format!("{}_channel", trimmed)
    } else if trimmed.chars().count() > 100 {
        trimmed.chars().take(100).collect()
    } else {
        trimmed.to_string()
    }
}

pub fn resolve_telegram_download_dir(
    base_dir: &str,
    chat_title: Option<&str>,
) -> std::path::PathBuf {
    let base = std::path::PathBuf::from(base_dir);
    let is_already_folder = base
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.eq_ignore_ascii_case("LibreGram"))
        .unwrap_or(false);

    let libregram_root = if is_already_folder {
        base
    } else {
        base.join("LibreGram")
    };

    match chat_title {
        Some(title) if !title.trim().is_empty() => {
            let clean = sanitize_folder_name(title);
            libregram_root.join(clean)
        }
        _ => libregram_root,
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn telegram_download_media(
    host: Option<Arc<dyn PluginHost>>,
    state: &TelegramPluginState,
    chat_id: i64,
    chat_type: String,
    chat_title: Option<String>,
    message_id: i32,
    file_name: String,
    file_size: u64,
    output_dir: String,
) -> Result<TelegramDownloadStarted, String> {
    tracing::info!(
        "[tg-cmd] telegram_download_media: chat_id={}, chat_type={}, chat_title={:?}, message_id={}, file_name={}",
        chat_id,
        chat_type,
        chat_title,
        message_id,
        file_name
    );

    let download_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;

    let key = transfer_key(download_id, None, None);
    let control = state.registry.register_control(&key).await;
    let cancel_token = control.cancel.clone();

    {
        let mut active = state.active_generic_downloads.lock().await;
        let dedup_key = format!("tg:{}:{}", chat_id, message_id);
        if active.values().any(|(u, _)| u == &dedup_key) {
            state.registry.remove_control(&key).await;
            return Err("Download already in progress for this media".to_string());
        }
        active.insert(download_id, (dedup_key, cancel_token.clone()));
    }

    let target_dir = resolve_telegram_download_dir(&output_dir, chat_title.as_deref());
    let output_path = target_dir.join(&file_name);

    // The transfer exists in plugin state from enqueue time (item K.4).
    state
        .registry
        .register(TelegramTransferRecord {
            key: key.clone(),
            id: download_id,
            batch_id: None,
            message_id: Some(message_id),
            chat_id,
            chat_type: chat_type.clone(),
            chat_title: chat_title.clone(),
            file_name: file_name.clone(),
            file_size,
            status: TransferStatus::Queued,
            paused_from: None,
            percent: 0.0,
            error: None,
            error_kind: None,
            output_path: Some(output_path.to_string_lossy().to_string()),
            created_at: crate::state::unix_now_secs(),
            updated_at: crate::state::unix_now_secs(),
        })
        .await;

    let session = state.telegram_session.clone();
    let active_downloads = state.active_generic_downloads.clone();
    let persistent = state.persistent.clone();
    let registry = state.registry.clone();
    let task_key = key.clone();

    let handle = tokio::spawn(async move {
        if let Err(e) = tokio::fs::create_dir_all(&target_dir).await {
            tracing::warn!(
                "[tg-cmd] Failed to create target directory {:?}: {}",
                target_dir,
                e
            );
        }

        emit_record_status(
            &host,
            &registry,
            &task_key,
            TransferStatus::Queued,
            None,
            None,
        )
        .await;

        // Concurrency limiter (item K.2): wait for a permit as `queued`
        // instead of every transfer starting at once.
        let limit = settings_helper::telegram_download_concurrency();
        let _permit = tokio::select! {
            p = registry.limiter.acquire(limit) => p,
            _ = cancel_token.cancelled() => {
                registry.set_status(&task_key, TransferStatus::Cancelled, None, None).await;
                emit_record_status(&host, &registry, &task_key, TransferStatus::Cancelled, None, None).await;
                active_downloads.lock().await.remove(&download_id);
                registry.remove_control(&task_key).await;
                return;
            }
        };
        if cancel_token.is_cancelled() {
            registry
                .set_status(&task_key, TransferStatus::Cancelled, None, None)
                .await;
            emit_record_status(
                &host,
                &registry,
                &task_key,
                TransferStatus::Cancelled,
                None,
                None,
            )
            .await;
            active_downloads.lock().await.remove(&download_id);
            registry.remove_control(&task_key).await;
            return;
        }
        // A transfer paused while queued stays Paused until resumed;
        // only an unpaused queued transfer becomes Active.
        let current = registry.get(&task_key).await.map(|r| r.status);
        if current == Some(TransferStatus::Queued) {
            registry
                .set_status(&task_key, TransferStatus::Active, None, None)
                .await;
            emit_record_status(
                &host,
                &registry,
                &task_key,
                TransferStatus::Active,
                None,
                None,
            )
            .await;
        }

        let (tx, mut rx) = mpsc::channel::<libreget_core::models::progress::ProgressUpdate>(32);

        let host_progress = host.clone();
        let registry_progress = registry.clone();
        let task_key_progress = task_key.clone();
        let progress_forwarder = tokio::spawn(async move {
            while let Some(update) = rx.recv().await {
                registry_progress
                    .set_percent(&task_key_progress, update.percent)
                    .await;
                if let Some(rec) = registry_progress.get(&task_key_progress).await {
                    let status = if rec.status == TransferStatus::Paused {
                        TransferStatus::Paused
                    } else {
                        TransferStatus::Active
                    };
                    emit_transfer_event(
                        &host_progress,
                        &rec,
                        status,
                        update.percent.unwrap_or(rec.percent),
                        None,
                        None,
                    );
                }
            }
        });

        let result = api::download_media_with_retry(
            &session,
            chat_id,
            &chat_type,
            message_id,
            &output_path,
            tx,
            &cancel_token,
            Some(control.pause_gate.clone()),
        )
        .await;

        let _ = progress_forwarder.await;

        {
            active_downloads.lock().await.remove(&download_id);
        }
        registry.remove_control(&task_key).await;

        match result {
            Ok(size) => {
                registry
                    .set_status(&task_key, TransferStatus::Completed, None, None)
                    .await;
                {
                    let mut p = persistent.lock().await;
                    p.bandwidth.record_bytes(size);
                    p.save();
                }
                if let Some(mut rec) = registry.get(&task_key).await {
                    rec.file_size = size;
                    emit_transfer_event(
                        &host,
                        &rec,
                        TransferStatus::Completed,
                        100.0,
                        None,
                        Some(output_path.to_string_lossy().to_string()),
                    );
                }
            }
            Err(e) => {
                let err_str = e.to_string();
                let cancelled = is_local_cancel(&cancel_token, &err_str);
                if cancelled {
                    registry
                        .set_status(&task_key, TransferStatus::Cancelled, None, None)
                        .await;
                } else {
                    let kind = transfer_error_kind(&err_str);
                    registry
                        .set_status(
                            &task_key,
                            TransferStatus::Failed,
                            Some(err_str.clone()),
                            kind,
                        )
                        .await;
                }
                emit_record_status(
                    &host,
                    &registry,
                    &task_key,
                    if cancelled {
                        TransferStatus::Cancelled
                    } else {
                        TransferStatus::Failed
                    },
                    if cancelled { None } else { Some(err_str) },
                    None,
                )
                .await;
            }
        }
    });

    state.registry.store_task(&key, handle).await;

    Ok(TelegramDownloadStarted {
        id: download_id,
        file_name,
    })
}

#[derive(Clone, Deserialize)]
pub struct BatchItem {
    pub message_id: i32,
    pub file_name: String,
    pub file_size: u64,
}

#[derive(Clone, Serialize)]
struct BatchFileStatus {
    batch_id: u64,
    message_id: i32,
    status: String, // waiting|downloading|paused|done|error|skipped|cancelled
    percent: f64,
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    transfer_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_path: Option<String>,
}

pub async fn telegram_download_batch(
    host: Option<Arc<dyn PluginHost>>,
    state: &TelegramPluginState,
    chat_id: i64,
    chat_type: String,
    chat_title: String,
    items: Vec<BatchItem>,
    output_dir: String,
) -> Result<u64, String> {
    tracing::info!(
        "[tg-cmd] telegram_download_batch: chat_id={}, chat_type={}, items={}, output_dir={}",
        chat_id,
        chat_type,
        items.len(),
        output_dir
    );

    let batch_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;

    let cancel_token = CancellationToken::new();

    {
        let mut active = state.active_generic_downloads.lock().await;
        let key = format!("tg-batch:{}", batch_id);
        active.insert(batch_id, (key, cancel_token.clone()));
    }

    let session = state.telegram_session.clone();
    let active_downloads = state.active_generic_downloads.clone();
    let persistent = state.persistent.clone();
    let total_files = items.len() as u32;

    // Item K.2: the concurrency limit is the user-set persisted setting
    // (`telegram.concurrent_downloads`, default 3). The old formula took
    // `max(setting, perf.max_threads)` and silently overrode a user's "3"
    // with 8-10, so a Download-all started nearly everything at once.
    let concurrent = settings_helper::telegram_download_concurrency();
    let registry = state.registry.clone();

    // Aggregate progress is for the batch summary only; it is marked
    // aggregate so it never becomes a Downloads card (each file is
    // its own citizen via batch-file-status).
    emit_event(
        &host,
        "generic-download-progress",
        &GenericDownloadProgress {
            id: batch_id,
            title: chat_title.clone(),
            platform: "telegram".to_string(),
            percent: 0.0,
            transfer_key: None,
            batch_id: Some(batch_id),
            message_id: None,
            status: Some("downloading".to_string()),
            file_name: None,
            file_size_bytes: None,
            chat_title: Some(chat_title.clone()),
            aggregate: true,
        },
    );

    let target_dir = resolve_telegram_download_dir(&output_dir, Some(&chat_title));
    if let Err(e) = tokio::fs::create_dir_all(&target_dir).await {
        tracing::warn!(
            "[tg-cmd] Failed to create target directory {:?}: {}",
            target_dir,
            e
        );
    }
    let target_dir_str = target_dir.to_string_lossy().to_string();

    // Every pending file exists in plugin state from enqueue time (K.4),
    // with its own control (pause gate + cancel token) (K.1/K.3).
    for item in &items {
        let file_key = transfer_key(batch_id, Some(batch_id), Some(item.message_id));
        registry.register_control(&file_key).await;
        registry
            .register(TelegramTransferRecord {
                key: file_key.clone(),
                id: batch_id,
                batch_id: Some(batch_id),
                message_id: Some(item.message_id),
                chat_id,
                chat_type: chat_type.clone(),
                chat_title: Some(chat_title.clone()),
                file_name: item.file_name.clone(),
                file_size: item.file_size,
                status: TransferStatus::Queued,
                paused_from: None,
                percent: 0.0,
                error: None,
                error_kind: None,
                output_path: Some(
                    target_dir
                        .join(&item.file_name)
                        .to_string_lossy()
                        .to_string(),
                ),
                created_at: crate::state::unix_now_secs(),
                updated_at: crate::state::unix_now_secs(),
            })
            .await;
        emit_record_status(
            &host,
            &registry,
            &file_key,
            TransferStatus::Queued,
            None,
            None,
        )
        .await;
    }

    let batch_handle = tokio::spawn(async move {
        let completed = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let failed = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let skipped = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let cancelled_count = Arc::new(std::sync::atomic::AtomicU32::new(0));

        let mut handles = Vec::new();

        for item in items {
            let registry_file = registry.clone();
            let session = session.clone();
            let persistent = persistent.clone();
            let host = host.clone();
            let chat_type = chat_type.clone();
            let chat_title = chat_title.clone();
            let target_dir_str = target_dir_str.clone();
            let cancel = cancel_token.clone();
            let completed = completed.clone();
            let failed = failed.clone();
            let skipped = skipped.clone();
            let cancelled_count = cancelled_count.clone();

            let file_key = transfer_key(batch_id, Some(batch_id), Some(item.message_id));
            let file_key_for_task = file_key.clone();
            let handle = tokio::spawn(async move {
                let file_key = file_key_for_task;
                // Per-file control: batch cancel propagates into the file's
                // own token; pause/resume act on the file's gate (K.1/K.3).
                let file_control = registry_file
                    .get_control(&file_key)
                    .await
                    .unwrap_or_default();
                {
                    let batch_cancel = cancel.clone();
                    let file_cancel = file_control.cancel.clone();
                    tokio::spawn(async move {
                        batch_cancel.cancelled().await;
                        file_cancel.cancel();
                    });
                }
                let cancel = file_control.cancel.clone();

                // Check cancellation before acquiring permit
                if cancel.is_cancelled() {
                    registry_file
                        .set_status(&file_key, TransferStatus::Cancelled, None, None)
                        .await;
                    emit_record_status(
                        &host,
                        &registry_file,
                        &file_key,
                        TransferStatus::Cancelled,
                        None,
                        None,
                    )
                    .await;
                    cancelled_count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    registry_file.remove_control(&file_key).await;
                    return;
                }

                let output_path = std::path::PathBuf::from(&target_dir_str).join(&item.file_name);

                // Skip existing files
                if let Ok(true) = tokio::fs::try_exists(&output_path).await {
                    if let Ok(meta) = tokio::fs::metadata(&output_path).await {
                        if meta.len() > 0 {
                            registry_file
                                .set_status(&file_key, TransferStatus::Completed, None, None)
                                .await;
                            registry_file.remove_control(&file_key).await;
                            skipped.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let done = completed.load(std::sync::atomic::Ordering::Relaxed)
                                + failed.load(std::sync::atomic::Ordering::Relaxed)
                                + skipped.load(std::sync::atomic::Ordering::Relaxed)
                                + cancelled_count.load(std::sync::atomic::Ordering::Relaxed);
                            let percent = (done as f64 / total_files as f64) * 100.0;

                            emit_record_status(
                                &host,
                                &registry_file,
                                &file_key,
                                TransferStatus::Completed,
                                None,
                                Some(output_path.to_string_lossy().to_string()),
                            )
                            .await;
                            emit_event(
                                &host,
                                "generic-download-progress",
                                &GenericDownloadProgress {
                                    id: batch_id,
                                    title: chat_title,
                                    platform: "telegram".to_string(),
                                    percent,
                                    transfer_key: None,
                                    batch_id: Some(batch_id),
                                    message_id: None,
                                    status: Some("downloading".to_string()),
                                    file_name: None,
                                    file_size_bytes: None,
                                    chat_title: None,
                                    aggregate: true,
                                },
                            );
                            return;
                        }
                    }
                }

                // Acquire a permit from the shared download limiter: this
                // file stays `queued` in plugin state until a slot frees.
                let _permit = tokio::select! {
                    p = registry_file.limiter.acquire(concurrent) => p,
                    _ = cancel.cancelled() => {
                        registry_file.set_status(&file_key, TransferStatus::Cancelled, None, None).await;
                        emit_record_status(&host, &registry_file, &file_key, TransferStatus::Cancelled, None, None).await;
                        cancelled_count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        registry_file.remove_control(&file_key).await;
                        return;
                    },
                };

                if cancel.is_cancelled() {
                    registry_file
                        .set_status(&file_key, TransferStatus::Cancelled, None, None)
                        .await;
                    emit_record_status(
                        &host,
                        &registry_file,
                        &file_key,
                        TransferStatus::Cancelled,
                        None,
                        None,
                    )
                    .await;
                    cancelled_count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    registry_file.remove_control(&file_key).await;
                    return;
                }
                if registry_file.get(&file_key).await.map(|r| r.status)
                    == Some(TransferStatus::Queued)
                {
                    registry_file
                        .set_status(&file_key, TransferStatus::Active, None, None)
                        .await;
                    emit_record_status(
                        &host,
                        &registry_file,
                        &file_key,
                        TransferStatus::Active,
                        None,
                        None,
                    )
                    .await;
                }

                let (tx, mut rx) =
                    mpsc::channel::<libreget_core::models::progress::ProgressUpdate>(32);

                let host_progress = host.clone();
                let registry_progress = registry_file.clone();
                let file_key_progress = file_key.clone();
                let progress_forwarder = tokio::spawn(async move {
                    while let Some(update) = rx.recv().await {
                        registry_progress
                            .set_percent(&file_key_progress, update.percent)
                            .await;
                        if let Some(rec) = registry_progress.get(&file_key_progress).await {
                            let status = if rec.status == TransferStatus::Paused {
                                TransferStatus::Paused
                            } else {
                                TransferStatus::Active
                            };
                            emit_transfer_event(
                                &host_progress,
                                &rec,
                                status,
                                update.percent.unwrap_or(rec.percent),
                                None,
                                None,
                            );
                        }
                    }
                });

                let result = api::download_media_with_retry(
                    &session,
                    chat_id,
                    &chat_type,
                    item.message_id,
                    &output_path,
                    tx,
                    &cancel,
                    Some(file_control.pause_gate.clone()),
                )
                .await;

                let _ = progress_forwarder.await;
                registry_file.remove_control(&file_key).await;

                match result {
                    Ok(size) => {
                        registry_file
                            .set_status(&file_key, TransferStatus::Completed, None, None)
                            .await;
                        {
                            let mut p = persistent.lock().await;
                            p.bandwidth.record_bytes(size);
                            p.save();
                        }
                        completed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        emit_record_status(
                            &host,
                            &registry_file,
                            &file_key,
                            TransferStatus::Completed,
                            None,
                            Some(output_path.to_string_lossy().to_string()),
                        )
                        .await;
                    }
                    Err(e) => {
                        let err_str = e.to_string();
                        if is_local_cancel(&cancel, &err_str) {
                            registry_file
                                .set_status(&file_key, TransferStatus::Cancelled, None, None)
                                .await;
                            emit_record_status(
                                &host,
                                &registry_file,
                                &file_key,
                                TransferStatus::Cancelled,
                                None,
                                None,
                            )
                            .await;
                            cancelled_count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        } else {
                            let kind = transfer_error_kind(&err_str);
                            registry_file
                                .set_status(
                                    &file_key,
                                    TransferStatus::Failed,
                                    Some(err_str.clone()),
                                    kind,
                                )
                                .await;
                            failed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            emit_record_status(
                                &host,
                                &registry_file,
                                &file_key,
                                TransferStatus::Failed,
                                Some(err_str),
                                None,
                            )
                            .await;
                        }
                    }
                }

                let done = completed.load(std::sync::atomic::Ordering::Relaxed)
                    + failed.load(std::sync::atomic::Ordering::Relaxed)
                    + skipped.load(std::sync::atomic::Ordering::Relaxed)
                    + cancelled_count.load(std::sync::atomic::Ordering::Relaxed);
                let percent = (done as f64 / total_files as f64) * 100.0;

                emit_event(
                    &host,
                    "generic-download-progress",
                    &GenericDownloadProgress {
                        id: batch_id,
                        title: chat_title,
                        platform: "telegram".to_string(),
                        percent,
                        transfer_key: None,
                        batch_id: Some(batch_id),
                        message_id: None,
                        status: Some("downloading".to_string()),
                        file_name: None,
                        file_size_bytes: None,
                        chat_title: None,
                        aggregate: true,
                    },
                );
            });

            registry.store_task(&file_key, handle).await;
            // The orchestrator no longer joins handles itself: completion
            // is tracked via the counters below, and the registry owns the
            // handles so telegram_cancel_batch / telegram_cancel_transfer
            // can abort+join a writer (K.3).
            handles.push(());
        }

        // Wait until every file reached a terminal registry state.
        loop {
            let records = registry.list().await;
            let pending = records
                .iter()
                .filter(|r| r.batch_id == Some(batch_id) && !r.status.is_terminal())
                .count();
            if pending == 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
        let _ = handles;

        // Clean up active download entry
        {
            active_downloads.lock().await.remove(&batch_id);
        }

        let done_count = completed.load(std::sync::atomic::Ordering::Relaxed);
        let fail_count = failed.load(std::sync::atomic::Ordering::Relaxed);
        let skip_count = skipped.load(std::sync::atomic::Ordering::Relaxed);
        let cancelled_total = cancelled_count.load(std::sync::atomic::Ordering::Relaxed);
        let success = fail_count == 0 && cancelled_total == 0 && !cancel_token.is_cancelled();

        // Item L: if any file died on a dead session, the batch aggregate
        // carries the machine-readable session error — never a silent or
        // generic-only failure.
        let session_error = {
            let records = registry.list().await;
            records
                .iter()
                .find(|r| {
                    r.batch_id == Some(batch_id)
                        && r.error_kind.as_deref() == Some(auth::SESSION_NEEDS_RELOGIN_KIND)
                })
                .and_then(|r| r.error.clone())
        };

        emit_event(
            &host,
            "generic-download-complete",
            &GenericDownloadComplete {
                id: batch_id,
                title: chat_title.clone(),
                platform: "telegram".to_string(),
                success,
                error: if cancel_token.is_cancelled() || cancelled_total > 0 {
                    Some("Batch cancelled".to_string())
                } else if let Some(session_err) = session_error {
                    Some(session_err)
                } else if fail_count > 0 {
                    Some(format!("{} files failed", fail_count))
                } else {
                    None
                },
                file_path: Some(target_dir_str),
                file_size_bytes: None,
                file_count: Some(done_count + skip_count),
                transfer_key: None,
                batch_id: Some(batch_id),
                message_id: None,
                status: Some(if success {
                    "done".to_string()
                } else if cancelled_total > 0 {
                    "cancelled".to_string()
                } else {
                    "error".to_string()
                }),
                file_name: None,
                chat_title: Some(chat_title.clone()),
                aggregate: true,
            },
        );
    });

    state
        .registry
        .store_task(&format!("batch:{}", batch_id), batch_handle)
        .await;

    Ok(batch_id)
}

pub async fn telegram_cancel_batch(
    host: Option<Arc<dyn PluginHost>>,
    state: &TelegramPluginState,
    batch_id: u64,
) -> Result<(), String> {
    let mut found = false;
    {
        let active = state.active_generic_downloads.lock().await;
        if let Some((key, token)) = active.get(&batch_id) {
            if key.starts_with("tg-batch:") {
                token.cancel();
                found = true;
            }
        }
    }
    // Item K.3: abort+join every per-file writer task so no transfer keeps
    // writing after cancellation (e.g. into a folder the user then deletes).
    let records = state.registry.list().await;
    for rec in records.iter().filter(|r| r.batch_id == Some(batch_id)) {
        if !rec.status.is_terminal() {
            state.registry.cancel_and_join(&rec.key).await;
            state
                .registry
                .set_status(&rec.key, TransferStatus::Cancelled, None, None)
                .await;
            emit_record_status(
                &host,
                &state.registry,
                &rec.key,
                TransferStatus::Cancelled,
                None,
                None,
            )
            .await;
            found = true;
        }
    }
    state
        .active_generic_downloads
        .lock()
        .await
        .remove(&batch_id);
    if let Some(task) = state
        .registry
        .take_task(&format!("batch:{}", batch_id))
        .await
    {
        task.abort();
        let _ = task.await;
    }
    if found {
        Ok(())
    } else {
        Err("Batch not found".to_string())
    }
}

/// All transfers known to the plugin (item K.4), newest first.
pub async fn telegram_list_transfers(
    state: &TelegramPluginState,
) -> Result<Vec<TelegramTransferRecord>, String> {
    Ok(state.registry.list().await)
}

/// Pause ONE transfer engine-side (item K.1): its download loop stops
/// before the next chunk write and waits on the pause gate.
pub async fn telegram_pause_transfer(
    host: Option<Arc<dyn PluginHost>>,
    state: &TelegramPluginState,
    key: &str,
) -> Result<bool, String> {
    let Some(rec) = state.registry.get(key).await else {
        return Ok(false);
    };
    if rec.status.is_terminal() || rec.status == TransferStatus::Paused {
        return Ok(rec.status == TransferStatus::Paused);
    }
    let Some(control) = state.registry.get_control(key).await else {
        return Ok(false);
    };
    control.pause_gate.pause();
    let changed = state
        .registry
        .set_status(key, TransferStatus::Paused, None, None)
        .await;
    if changed {
        emit_record_status(
            &host,
            &state.registry,
            key,
            TransferStatus::Paused,
            None,
            None,
        )
        .await;
    }
    Ok(changed)
}

/// Resume ONE transfer (item K.1). If its task is still alive (the normal
/// pause case), the gate opens and the task continues at its current
/// upload.getFile offset. If the task is gone (failed, or the app was
/// restarted), a fresh task is spawned for the same record; the engine
/// resumes from the `.tmp` partial where one exists, otherwise it restarts
/// that one file cleanly.
pub async fn telegram_resume_transfer(
    host: Option<Arc<dyn PluginHost>>,
    state: &TelegramPluginState,
    key: &str,
) -> Result<bool, String> {
    if let Some(control) = state.registry.get_control(key).await {
        let Some(rec) = state.registry.get(key).await else {
            return Ok(false);
        };
        if rec.status.is_terminal() {
            return Ok(false);
        }
        control.pause_gate.resume();
        if rec.status == TransferStatus::Paused {
            // Resume to the truthful pre-pause state: a file paused
            // while waiting is Queued again, not Active.
            let back = rec.paused_from.unwrap_or(TransferStatus::Queued);
            state.registry.set_status(key, back, None, None).await;
            emit_record_status(&host, &state.registry, key, back, None, None).await;
        }
        return Ok(true);
    }

    // No live task: respawn singles AND batch files alike (Undo after
    // Cancel all must restore batch files too). The registry reopen
    // is the explicit user-initiated path out of a terminal state.
    let Some(existing) = state.registry.get(key).await else {
        return Ok(false);
    };
    if existing.status == TransferStatus::Completed {
        return Ok(false);
    }
    let (Some(message_id), Some(output_path)) = (existing.message_id, existing.output_path.clone())
    else {
        return Ok(false);
    };
    let Some(rec) = state.registry.reopen_for_retry(key).await else {
        return Ok(false);
    };
    let control = state.registry.register_control(key).await;
    emit_record_status(
        &host,
        &state.registry,
        key,
        TransferStatus::Queued,
        None,
        None,
    )
    .await;

    let session = state.telegram_session.clone();
    let persistent = state.persistent.clone();
    let registry = state.registry.clone();
    let key_owned = key.to_string();
    let handle = tokio::spawn(async move {
        let output = std::path::PathBuf::from(&output_path);
        // Already on disk (e.g. Undo after a skip): complete truthfully
        // instead of downloading it again.
        if let Ok(meta) = tokio::fs::metadata(&output).await {
            if meta.len() > 0 {
                registry
                    .set_status(&key_owned, TransferStatus::Completed, None, None)
                    .await;
                emit_record_status(
                    &host,
                    &registry,
                    &key_owned,
                    TransferStatus::Completed,
                    None,
                    Some(output_path.clone()),
                )
                .await;
                registry.remove_control(&key_owned).await;
                return;
            }
        }
        let limit = settings_helper::telegram_download_concurrency();
        let _permit = tokio::select! {
            p = registry.limiter.acquire(limit) => p,
            _ = control.cancel.cancelled() => {
                registry.set_status(&key_owned, TransferStatus::Cancelled, None, None).await;
                emit_record_status(&host, &registry, &key_owned, TransferStatus::Cancelled, None, None).await;
                registry.remove_control(&key_owned).await;
                return;
            }
        };
        if control.cancel.is_cancelled() {
            registry
                .set_status(&key_owned, TransferStatus::Cancelled, None, None)
                .await;
            emit_record_status(
                &host,
                &registry,
                &key_owned,
                TransferStatus::Cancelled,
                None,
                None,
            )
            .await;
            registry.remove_control(&key_owned).await;
            return;
        }
        if registry.get(&key_owned).await.map(|r| r.status) == Some(TransferStatus::Queued) {
            registry
                .set_status(&key_owned, TransferStatus::Active, None, None)
                .await;
            emit_record_status(
                &host,
                &registry,
                &key_owned,
                TransferStatus::Active,
                None,
                None,
            )
            .await;
        }
        let (tx, mut rx) = mpsc::channel::<libreget_core::models::progress::ProgressUpdate>(32);
        let host_progress = host.clone();
        let registry_progress = registry.clone();
        let key_progress = key_owned.clone();
        let progress_forwarder = tokio::spawn(async move {
            while let Some(update) = rx.recv().await {
                registry_progress
                    .set_percent(&key_progress, update.percent)
                    .await;
                if let Some(rec) = registry_progress.get(&key_progress).await {
                    let status = if rec.status == TransferStatus::Paused {
                        TransferStatus::Paused
                    } else {
                        TransferStatus::Active
                    };
                    emit_transfer_event(
                        &host_progress,
                        &rec,
                        status,
                        update.percent.unwrap_or(rec.percent),
                        None,
                        None,
                    );
                }
            }
        });
        let result = api::download_media_with_retry(
            &session,
            rec.chat_id,
            &rec.chat_type,
            message_id,
            &output,
            tx,
            &control.cancel,
            Some(control.pause_gate.clone()),
        )
        .await;
        let _ = progress_forwarder.await;
        registry.remove_control(&key_owned).await;
        match result {
            Ok(size) => {
                registry
                    .set_status(&key_owned, TransferStatus::Completed, None, None)
                    .await;
                {
                    let mut p = persistent.lock().await;
                    p.bandwidth.record_bytes(size);
                    p.save();
                }
                if let Some(mut done) = registry.get(&key_owned).await {
                    done.file_size = size;
                    emit_transfer_event(
                        &host,
                        &done,
                        TransferStatus::Completed,
                        100.0,
                        None,
                        Some(output_path),
                    );
                }
            }
            Err(e) => {
                let err_str = e.to_string();
                let cancelled = is_local_cancel(&control.cancel, &err_str);
                if cancelled {
                    registry
                        .set_status(&key_owned, TransferStatus::Cancelled, None, None)
                        .await;
                } else {
                    let kind = transfer_error_kind(&err_str);
                    registry
                        .set_status(
                            &key_owned,
                            TransferStatus::Failed,
                            Some(err_str.clone()),
                            kind,
                        )
                        .await;
                }
                emit_record_status(
                    &host,
                    &registry,
                    &key_owned,
                    if cancelled {
                        TransferStatus::Cancelled
                    } else {
                        TransferStatus::Failed
                    },
                    if cancelled { None } else { Some(err_str) },
                    None,
                )
                .await;
            }
        }
    });
    state.registry.store_task(key, handle).await;
    Ok(true)
}

/// Cancel ONE transfer (item K.3): cancel its token, abort its task and
/// join it — after this returns, no writer for the transfer survives.
pub async fn telegram_cancel_transfer(
    host: Option<Arc<dyn PluginHost>>,
    state: &TelegramPluginState,
    key: &str,
) -> Result<bool, String> {
    let Some(rec) = state.registry.get(key).await else {
        return Ok(false);
    };
    if rec.status.is_terminal() {
        return Ok(rec.status == TransferStatus::Cancelled);
    }
    // Abort+join first: after this returns no writer survives, so a
    // cancelled transfer can never reappear or keep writing.
    state.registry.cancel_and_join(key).await;
    state
        .registry
        .set_status(key, TransferStatus::Cancelled, None, None)
        .await;
    emit_record_status(
        &host,
        &state.registry,
        key,
        TransferStatus::Cancelled,
        None,
        None,
    )
    .await;
    if rec.batch_id.is_none() {
        state.active_generic_downloads.lock().await.remove(&rec.id);
    }
    Ok(true)
}

/// Cancel every running/waiting transfer permanently and return the
/// cancelled records (for Undo). Paused transfers are already stopped
/// and are left paused, matching the Downloads Cancel-all counts.
pub async fn telegram_cancel_all_transfers(
    host: Option<Arc<dyn PluginHost>>,
    state: &TelegramPluginState,
) -> Result<Vec<TelegramTransferRecord>, String> {
    let records = state.registry.list().await;
    let targets: Vec<_> = records
        .into_iter()
        .filter(|r| matches!(r.status, TransferStatus::Active | TransferStatus::Queued))
        .collect();
    let mut cancelled = Vec::new();
    let mut batch_ids = std::collections::HashSet::new();
    for rec in &targets {
        if let Some(batch_id) = rec.batch_id {
            batch_ids.insert(batch_id);
        }
        state.registry.cancel_and_join(&rec.key).await;
        state
            .registry
            .set_status(&rec.key, TransferStatus::Cancelled, None, None)
            .await;
        emit_record_status(
            &host,
            &state.registry,
            &rec.key,
            TransferStatus::Cancelled,
            None,
            None,
        )
        .await;
        if let Some(done) = state.registry.get(&rec.key).await {
            cancelled.push(done);
        }
        if rec.batch_id.is_none() {
            state.active_generic_downloads.lock().await.remove(&rec.id);
        }
    }
    // Stop batch orchestrators whose files are all terminal now, so
    // no aggregate completion can sweep/resurrect anything afterwards.
    // A batch with a paused file keeps its orchestrator and token.
    for batch_id in batch_ids {
        let remaining = state
            .registry
            .list()
            .await
            .into_iter()
            .any(|r| r.batch_id == Some(batch_id) && !r.status.is_terminal());
        if !remaining {
            state
                .active_generic_downloads
                .lock()
                .await
                .remove(&batch_id);
            if let Some(task) = state
                .registry
                .take_task(&format!("batch:{}", batch_id))
                .await
            {
                task.abort();
                let _ = task.await;
            }
        }
    }
    Ok(cancelled)
}

/// Pause every live transfer (item K.1).
pub async fn telegram_pause_all_transfers(
    host: Option<Arc<dyn PluginHost>>,
    state: &TelegramPluginState,
) -> Result<u32, String> {
    let records = state.registry.list().await;
    let mut count = 0u32;
    for rec in records {
        if matches!(rec.status, TransferStatus::Active | TransferStatus::Queued) {
            if telegram_pause_transfer(host.clone(), state, &rec.key).await? {
                count += 1;
            }
        }
    }
    Ok(count)
}

/// Resume every paused transfer whose task is still alive (item K.1).
pub async fn telegram_resume_all_transfers(
    host: Option<Arc<dyn PluginHost>>,
    state: &TelegramPluginState,
) -> Result<u32, String> {
    let records = state.registry.list().await;
    let mut count = 0u32;
    for rec in records {
        if rec.status == TransferStatus::Paused
            && state.registry.get_control(&rec.key).await.is_some()
            && telegram_resume_transfer(host.clone(), state, &rec.key).await?
        {
            count += 1;
        }
    }
    Ok(count)
}

pub async fn telegram_get_thumbnail(
    state: &TelegramPluginState,
    chat_id: i64,
    chat_type: String,
    message_id: i32,
) -> Result<String, String> {
    let data =
        thumbnail_cache::get_thumbnail(&state.telegram_session, chat_id, &chat_type, message_id)
            .await
            .map_err(|e| e.to_string())?;

    Ok(base64::engine::general_purpose::STANDARD.encode(&data))
}

pub async fn telegram_search_media(
    state: &TelegramPluginState,
    chat_id: i64,
    chat_type: String,
    query: String,
    media_type: Option<String>,
    cursor: Option<String>,
    limit: u32,
) -> Result<TelegramMediaPage, String> {
    let fix_extensions = settings_helper::load_settings()
        .telegram
        .fix_file_extensions;
    api::search_media(
        &state.telegram_session,
        chat_id,
        &chat_type,
        &query,
        media_type.as_deref(),
        cursor.as_deref(),
        limit,
        fix_extensions,
    )
    .await
    .map_err(|e| e.to_string())
}

pub async fn telegram_get_chat_photo(
    state: &TelegramPluginState,
    chat_id: i64,
    chat_type: String,
) -> Result<String, String> {
    let data = thumbnail_cache::get_chat_photo(&state.telegram_session, chat_id, &chat_type)
        .await
        .map_err(|e| e.to_string())?;

    Ok(base64::engine::general_purpose::STANDARD.encode(&data))
}

pub async fn telegram_clear_thumbnail_cache() -> Result<(), String> {
    thumbnail_cache::clear_cache().await;
    Ok(())
}

pub async fn telegram_upload_media(
    host: Option<Arc<dyn PluginHost>>,
    state: &TelegramPluginState,
    chat_id: i64,
    chat_type: String,
    file_path: String,
    caption: Option<String>,
) -> Result<TelegramDownloadStarted, String> {
    let upload_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;

    let path_buf = std::path::PathBuf::from(&file_path);
    let file_name = path_buf
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("upload.bin")
        .to_string();

    let cancel_token = CancellationToken::new();
    {
        let mut active = state.active_generic_downloads.lock().await;
        active.insert(
            upload_id,
            (format!("tg-up:{}", upload_id), cancel_token.clone()),
        );
    }

    let session = state.telegram_session.clone();
    let active_downloads = state.active_generic_downloads.clone();
    let persistent = state.persistent.clone();
    let file_name_clone = file_name.clone();
    let caption_str = caption.unwrap_or_default();

    tokio::spawn(async move {
        let access_hash = {
            let guard = session.lock().await;
            guard.peer_hashes.get(&chat_id).copied().unwrap_or(0)
        };
        let peer = api::make_input_peer(chat_id, &chat_type, access_hash);

        let (tx, mut rx) = mpsc::channel::<(u64, u64)>(32);
        let host_progress = host.clone();
        let progress_forwarder = tokio::spawn(async move {
            while let Some((uploaded, total)) = rx.recv().await {
                let percent = if total > 0 {
                    (uploaded as f64 / total as f64) * 100.0
                } else {
                    0.0
                };
                emit_event(
                    &host_progress,
                    "generic-upload-progress",
                    &serde_json::json!({
                        "id": upload_id,
                        "percent": percent,
                        "uploaded_bytes": uploaded,
                        "total_bytes": total,
                    }),
                );
            }
        });

        let res =
            api::upload_file_to_peer(&session, peer, &path_buf, &caption_str, tx, &cancel_token)
                .await;

        let _ = progress_forwarder.await;
        active_downloads.lock().await.remove(&upload_id);

        match res {
            Ok(size) => {
                {
                    let mut p = persistent.lock().await;
                    p.bandwidth.record_bytes(size);
                    p.save();
                }
                emit_event(
                    &host,
                    "generic-upload-complete",
                    &serde_json::json!({
                        "id": upload_id,
                        "success": true,
                        "file_name": file_name_clone,
                        "file_size_bytes": size,
                    }),
                );
            }
            Err(e) => {
                emit_event(
                    &host,
                    "generic-upload-complete",
                    &serde_json::json!({
                        "id": upload_id,
                        "success": false,
                        "error": e.to_string(),
                    }),
                );
            }
        }
    });

    Ok(TelegramDownloadStarted {
        id: upload_id,
        file_name,
    })
}

pub async fn telegram_user_upload_file(
    host: Option<Arc<dyn PluginHost>>,
    state: &TelegramPluginState,
    file_path: String,
    destination: String,
    caption: String,
) -> Result<serde_json::Value, String> {
    let path_buf = std::path::PathBuf::from(&file_path);
    let peer = api::resolve_destination_peer(&state.telegram_session, &destination)
        .await
        .map_err(|e| e.to_string())?;

    let cancel_token = CancellationToken::new();
    {
        state
            .active_ops
            .lock()
            .await
            .insert("upload".to_string(), cancel_token.clone());
    }

    let (tx, mut rx) = mpsc::channel::<(u64, u64)>(32);
    let host_progress = host.clone();
    let progress_forwarder = tokio::spawn(async move {
        while let Some((uploaded, total)) = rx.recv().await {
            let percent = if total > 0 {
                (uploaded as f64 / total as f64) * 100.0
            } else {
                0.0
            };
            emit_event(
                &host_progress,
                "telegram-upload-progress",
                &serde_json::json!({
                    "percent": percent,
                    "uploaded_bytes": uploaded,
                    "total_bytes": total,
                }),
            );
        }
    });

    let res = api::upload_file_to_peer(
        &state.telegram_session,
        peer,
        &path_buf,
        &caption,
        tx,
        &cancel_token,
    )
    .await;

    let _ = progress_forwarder.await;
    state.active_ops.lock().await.remove("upload");

    match res {
        Ok(size) => {
            {
                let mut p = state.persistent.lock().await;
                p.bandwidth.record_bytes(size);
                p.save();
            }
            Ok(serde_json::json!({
                "success": true,
                "message": "Uploaded via Telegram MTProto"
            }))
        }
        Err(e) => Ok(serde_json::json!({
            "success": false,
            "message": e.to_string()
        })),
    }
}

pub async fn telegram_bot_upload_file(
    host: Option<Arc<dyn PluginHost>>,
    file_path: String,
    bot_token: String,
    chat_id: String,
    caption: String,
) -> Result<serde_json::Value, String> {
    let path_buf = std::path::PathBuf::from(&file_path);
    let bytes = tokio::fs::read(&path_buf)
        .await
        .map_err(|e| format!("Failed to read file: {}", e))?;
    let total = bytes.len() as u64;
    let file_name = path_buf
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("upload.bin")
        .to_string();

    emit_event(
        &host,
        "telegram-upload-progress",
        &serde_json::json!({
            "percent": 15.0,
            "uploaded_bytes": 0,
            "total_bytes": total,
        }),
    );

    let part = reqwest::multipart::Part::bytes(bytes).file_name(file_name);
    let form = reqwest::multipart::Form::new()
        .text("chat_id", chat_id)
        .text("caption", caption)
        .part("document", part);

    let url = format!(
        "https://api.telegram.org/bot{}/sendDocument",
        bot_token.trim()
    );
    let client = reqwest::Client::new();
    let resp = client
        .post(&url)
        .multipart(form)
        .send()
        .await
        .map_err(|e| format!("Bot upload request failed: {}", e))?;

    let status = resp.status();
    let body: serde_json::Value = resp.json().await.unwrap_or_default();

    emit_event(
        &host,
        "telegram-upload-progress",
        &serde_json::json!({
            "percent": 100.0,
            "uploaded_bytes": total,
            "total_bytes": total,
        }),
    );

    if status.is_success() && body.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
        Ok(serde_json::json!({
            "success": true,
            "message": "Uploaded via Bot API"
        }))
    } else {
        let desc = body
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("Bot API upload failed");
        Ok(serde_json::json!({
            "success": false,
            "message": desc
        }))
    }
}

pub fn redact_phone(phone: &str) -> Option<String> {
    let trimmed = phone.trim();
    if trimmed.is_empty() {
        return None;
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 4 {
        return Some(trimmed.to_string());
    }
    let prefix: String = chars.iter().take(3).collect();
    let suffix: String = chars[chars.len() - 2..].iter().collect();
    Some(format!("{}***{}", prefix, suffix))
}

#[allow(clippy::too_many_arguments)]
pub async fn telegram_clone_start(
    host: Option<Arc<dyn PluginHost>>,
    state: &TelegramPluginState,
    source_id: i64,
    source_type: String,
    source_title: Option<String>,
    dest_id: Option<i64>,
    dest_type: Option<String>,
    dest_title: Option<String>,
    options: crate::state::TelegramCloneOptions,
) -> Result<serde_json::Value, String> {
    let src_title = source_title
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("Chat {}", source_id));

    let (resolved_dest_id, resolved_dest_type, resolved_dest_title) = match dest_id {
        Some(did) if did != 0 => (
            did,
            dest_type.unwrap_or_else(|| "channel".to_string()),
            dest_title.unwrap_or_else(|| format!("Chat {}", did)),
        ),
        _ => {
            let new_title = dest_title
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format!("{} (Clone)", src_title));
            let created = api::create_channel_or_folder(
                &state.telegram_session,
                &new_title,
                "Cloned with LibreGet",
                false,
            )
            .await
            .map_err(|e| e.to_string())?;
            (created.id, created.chat_type, created.title)
        }
    };

    let now = crate::state::unix_now_secs();
    let session_id = format!(
        "clone_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
    );

    let clone_session = crate::state::TelegramCloneSession {
        id: session_id.clone(),
        source_chat_id: source_id,
        source_chat_type: source_type.clone(),
        source_title: src_title,
        dest_chat_id: resolved_dest_id,
        dest_chat_type: resolved_dest_type.clone(),
        dest_title: resolved_dest_title.clone(),
        last_message_id: 0,
        total_collected: 0,
        cloned_count: 0,
        failed_count: 0,
        status: "running".to_string(),
        last_error: None,
        options: options.clone(),
        created_at: now,
        updated_at: now,
    };

    {
        let mut p = state.persistent.lock().await;
        p.clones.push(clone_session);
        p.save();
    }

    let cancel_token = CancellationToken::new();
    {
        state
            .active_ops
            .lock()
            .await
            .insert(session_id.clone(), cancel_token.clone());
    }

    let tg_session = state.telegram_session.clone();
    let persistent = state.persistent.clone();
    let active_ops = state.active_ops.clone();
    let sid = session_id.clone();
    let resolved_dest_type_for_task = resolved_dest_type.clone();

    tokio::spawn(async move {
        let max_items = options.limit.unwrap_or(500).clamp(1, 5000) as u32;
        // Page the full history until the clone limit is collected:
        // one page is not the channel.
        let media_items = async {
            let mut collected = Vec::new();
            let mut cursor: Option<String> = None;
            while (collected.len() as u32) < max_items {
                let remaining = max_items - collected.len() as u32;
                let page = api::list_media(
                    &tg_session,
                    source_id,
                    &source_type,
                    None,
                    cursor.as_deref(),
                    remaining.min(100),
                    true,
                )
                .await?;
                collected.extend(page.items);
                if !page.has_more {
                    break;
                }
                cursor = page.next_cursor;
                if cursor.is_none() {
                    break;
                }
            }
            Ok::<_, anyhow::Error>(collected)
        }
        .await;

        let mut msg_ids: Vec<i32> = match media_items {
            Ok(items) => items.into_iter().map(|i| i.message_id).collect(),
            Err(e) => {
                let mut p = persistent.lock().await;
                if let Some(c) = p.clones.iter_mut().find(|c| c.id == sid) {
                    c.status = "failed".to_string();
                    c.last_error = Some(e.to_string());
                    c.updated_at = crate::state::unix_now_secs();
                }
                p.save();
                active_ops.lock().await.remove(&sid);
                return;
            }
        };

        msg_ids.sort_unstable();
        msg_ids.dedup();
        let total = msg_ids.len();

        {
            let mut p = persistent.lock().await;
            if let Some(c) = p.clones.iter_mut().find(|c| c.id == sid) {
                c.total_collected = total;
                c.updated_at = crate::state::unix_now_secs();
            }
            p.save();
        }

        emit_event(
            &host,
            "telegram:clone:progress",
            &serde_json::json!({
                "session_id": sid,
                "phase": "cloning",
                "stage": "cloning",
                "cloned": 0,
                "current": 0,
                "failed": 0,
                "total": total,
                "last_message_id": 0,
            }),
        );

        let batch_size = options.batch_size.clamp(1, 100);
        let delay_ms = options.delay_ms.clamp(200, 60_000);
        let mut cloned = 0usize;
        let mut failed = 0usize;
        let mut last_id = 0i32;

        for chunk in msg_ids.chunks(batch_size) {
            if cancel_token.is_cancelled() {
                break;
            }
            last_id = *chunk.last().unwrap_or(&last_id);
            match api::forward_messages(
                &tg_session,
                source_id,
                &source_type,
                resolved_dest_id,
                &resolved_dest_type_for_task,
                chunk.to_vec(),
                options.drop_author,
                options.drop_captions,
            )
            .await
            {
                Ok(()) => {
                    cloned += chunk.len();
                }
                Err(e) => {
                    failed += chunk.len();
                    let mut p = persistent.lock().await;
                    if let Some(c) = p.clones.iter_mut().find(|c| c.id == sid) {
                        c.last_error = Some(e.to_string());
                    }
                }
            }

            {
                let mut p = persistent.lock().await;
                if let Some(c) = p.clones.iter_mut().find(|c| c.id == sid) {
                    c.cloned_count = cloned;
                    c.failed_count = failed;
                    c.last_message_id = last_id;
                    c.updated_at = crate::state::unix_now_secs();
                }
                p.save();
            }

            emit_event(
                &host,
                "telegram:clone:progress",
                &serde_json::json!({
                    "session_id": sid,
                    "phase": "cloning",
                    "stage": "cloning",
                    "cloned": cloned,
                    "current": cloned,
                    "failed": failed,
                    "total": total,
                    "last_message_id": last_id,
                }),
            );

            tokio::select! {
                _ = tokio::time::sleep( std::time::Duration::from_millis(delay_ms) ) => {},
                _ = cancel_token.cancelled() => break,
            }
        }

        {
            let mut p = persistent.lock().await;
            if let Some(c) = p.clones.iter_mut().find(|c| c.id == sid) {
                if c.status == "running" {
                    c.status = if cancel_token.is_cancelled() {
                        "paused".to_string()
                    } else {
                        "completed".to_string()
                    };
                }
                c.updated_at = crate::state::unix_now_secs();
            }
            p.save();
        }

        let final_stage = if cancel_token.is_cancelled() {
            "paused"
        } else {
            "completed"
        };
        active_ops.lock().await.remove(&sid);
        emit_event(
            &host,
            "telegram:clone:progress",
            &serde_json::json!({
                "session_id": sid,
                "phase": "done",
                "stage": final_stage,
                "cloned": cloned,
                "current": cloned,
                "failed": failed,
                "total": total,
                "last_message_id": last_id,
            }),
        );
    });

    Ok(serde_json::json!({
        "session_id": session_id,
        "dest_chat_id": resolved_dest_id,
        "dest_chat_type": resolved_dest_type,
        "dest_title": resolved_dest_title,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn test_transfer_key_formats_match_frontend_store() {
        assert_eq!(transfer_key(123, None, None), "123");
        assert_eq!(transfer_key(55, Some(55), Some(9)), "55:9");
    }

    #[test]
    fn test_transfer_error_kind_session_mapping() {
        let err = "session_needs_relogin: Telegram session could not be repaired on DC 1 \
                   (authorization import rejected twice): ImportAuthorization on DC 1: \
                   rpc error 400: AUTH_BYTES_INVALID caused by authImportAuthorization";
        assert_eq!(
            transfer_error_kind(err).as_deref(),
            Some("session_needs_relogin")
        );
        assert_eq!(transfer_error_kind("network timed out"), None);
    }

    #[test]
    fn test_sanitize_folder_name_forbidden_characters() {
        assert_eq!(
            sanitize_folder_name("My:Channel/Name?*"),
            "My_Channel_Name__"
        );
        assert_eq!(sanitize_folder_name("<Test>|Pipe\""), "_Test__Pipe_");
    }

    #[test]
    fn test_sanitize_folder_name_reserved_windows_names() {
        assert_eq!(sanitize_folder_name("CON"), "CON_channel");
        assert_eq!(sanitize_folder_name("prn"), "prn_channel");
        assert_eq!(sanitize_folder_name("aux"), "aux_channel");
        assert_eq!(sanitize_folder_name("NUL"), "NUL_channel");
        assert_eq!(sanitize_folder_name("COM1"), "COM1_channel");
        assert_eq!(sanitize_folder_name("lpt3"), "lpt3_channel");
    }

    #[test]
    fn test_sanitize_folder_name_empty_or_whitespace() {
        assert_eq!(sanitize_folder_name(""), "Telegram Media");
        assert_eq!(sanitize_folder_name("   "), "Telegram Media");
        assert_eq!(sanitize_folder_name("..."), "Telegram Media");
    }

    #[test]
    fn test_resolve_telegram_download_dir_creates_libregram_and_channel_folder() {
        let base = "C:/Users/mint/Downloads";
        let dir = resolve_telegram_download_dir(base, Some("Evelina Ava"));
        assert_eq!(
            dir,
            PathBuf::from("C:/Users/mint/Downloads")
                .join("LibreGram")
                .join("Evelina Ava")
        );

        let dir2 = resolve_telegram_download_dir(base, Some("Ivana"));
        assert_eq!(
            dir2,
            PathBuf::from("C:/Users/mint/Downloads")
                .join("LibreGram")
                .join("Ivana")
        );
    }

    #[test]
    fn test_resolve_telegram_download_dir_when_base_already_libregram() {
        let base = "C:/Users/mint/Downloads/LibreGram";
        let dir = resolve_telegram_download_dir(base, Some("Evelina Ava"));
        assert_eq!(
            dir,
            PathBuf::from("C:/Users/mint/Downloads/LibreGram").join("Evelina Ava")
        );
    }

    #[test]
    fn test_resolve_telegram_download_dir_with_none_or_empty_title() {
        let base = "C:/Users/mint/Downloads";
        let dir = resolve_telegram_download_dir(base, None);
        assert_eq!(
            dir,
            PathBuf::from("C:/Users/mint/Downloads").join("LibreGram")
        );

        let dir2 = resolve_telegram_download_dir(base, Some("   "));
        assert_eq!(
            dir2,
            PathBuf::from("C:/Users/mint/Downloads").join("LibreGram")
        );
    }
}
