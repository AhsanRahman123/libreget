use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

static EMIT_COUNT: AtomicU64 = AtomicU64::new(0);

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn append_download_log(app: &tauri::AppHandle, id: u64, line: impl AsRef<str>) {
    crate::core::download_log::push_line(id, line.as_ref());
    let _ = app.emit(
        "download-log-update",
        serde_json::json!({
            "id": id,
        }),
    );
}

use serde::Serialize;
use tauri::{Emitter, Manager};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

fn shared_http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        crate::core::http_client::apply_global_proxy(reqwest::Client::builder())
            .build()
            .unwrap_or_default()
    })
}

use crate::core::ffmpeg::{self, MetadataEmbed};
use crate::models::media::MediaInfo;
use crate::platforms::traits::PlatformDownloader;
use crate::storage::config;
use libreget_core::core::ytdlp::CommandRecord;
use libreget_core::models::progress::StreamInfo;

struct CachedInfo {
    info: MediaInfo,
    cached_at: std::time::Instant,
}

static INFO_CACHE: OnceLock<tokio::sync::Mutex<HashMap<String, CachedInfo>>> = OnceLock::new();

fn info_cache() -> &'static tokio::sync::Mutex<HashMap<String, CachedInfo>> {
    INFO_CACHE.get_or_init(|| tokio::sync::Mutex::new(HashMap::new()))
}

const INFO_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(600);

static IN_FLIGHT_FETCHES: OnceLock<
    tokio::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
> = OnceLock::new();

fn in_flight_map() -> &'static tokio::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>> {
    IN_FLIGHT_FETCHES.get_or_init(|| tokio::sync::Mutex::new(HashMap::new()))
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaPreviewEvent {
    pub url: String,
    pub title: String,
    pub author: String,
    pub thumbnail_url: Option<String>,
    pub duration_seconds: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueKind {
    Video,
    Audio,
    Image,
    Pdf,
    Book,
    Webpage,
    TelegramMedia,
    CourseLesson,
    Generic,
}

pub fn kind_from_platform(platform: &str) -> QueueKind {
    let p = platform.to_ascii_lowercase();
    match p.as_str() {
        "youtube" | "vimeo" | "twitch" | "bilibili" | "tiktok" | "twitter" | "x" | "instagram"
        | "reddit" | "bluesky" | "facebook" | "generic_ytdlp" => QueueKind::Video,
        "soundcloud" | "spotify" => QueueKind::Audio,
        "pinterest" => QueueKind::Image,
        "magnet" | "p2p" | "torrent" => QueueKind::Generic,
        "telegram" | "telegram_media" => QueueKind::TelegramMedia,
        "courses" | "course_lesson" => QueueKind::CourseLesson,
        "annas_archive" | "book" | "libgen" | "gutendex" => QueueKind::Book,
        "pdf" => QueueKind::Pdf,
        "webpage" | "embed" => QueueKind::Webpage,
        _ => QueueKind::Generic,
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "type", content = "data")]
pub enum QueueStatus {
    Queued,
    Active,
    Paused,
    Seeding,
    Complete {
        success: bool,
    },
    Error {
        message: String,
        retryable: bool,
    },
    /// Terminal state for a user-initiated cancel. Deliberately NOT an
    /// `Error`: the auto-retry path only looks at errors, and a killed
    /// yt-dlp process reporting "Download cancelado" must never overwrite
    /// this state or resurrect the download. Serializes as
    /// `{"type":"Cancelled"}` for the frontend.
    Cancelled,
}

/// Scope for `DownloadQueue::clear_finished`.
/// - `Completed`: only `Complete` items.
/// - `Failed`: only `Error` items.
/// - `All`: every finished item — `Complete`, `Error` and `Cancelled`
///   (Cancelled counts as finished ONLY here, never for `Failed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClearScope {
    Completed,
    Failed,
    All,
}

impl ClearScope {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "completed" | "complete" => Ok(Self::Completed),
            "failed" | "error" | "errors" => Ok(Self::Failed),
            "all" | "finished" => Ok(Self::All),
            other => Err(format!(
                "Invalid clear scope '{}': expected \"completed\", \"failed\" or \"all\"",
                other
            )),
        }
    }

    fn matches(&self, status: &QueueStatus) -> bool {
        match self {
            Self::Completed => matches!(status, QueueStatus::Complete { .. }),
            Self::Failed => matches!(status, QueueStatus::Error { .. }),
            Self::All => matches!(
                status,
                QueueStatus::Complete { .. } | QueueStatus::Error { .. } | QueueStatus::Cancelled
            ),
        }
    }
}

pub fn is_retryable_error_message(message: &str) -> bool {
    let lower = message.to_lowercase();
    if lower.contains("cancel") {
        return false;
    }
    let (category, _) = libreget_core::core::errors::classify_download_error(message);
    // Round 6: a partial file that vanished mid-download is worth an
    // automatic retry — with the folder sweep gone (item 1b) the parts
    // that remain on disk are exactly what the retry resumes from.
    matches!(category, "unknown" | "rate_limited" | "partial_missing")
}

#[derive(Clone, Serialize)]
pub struct QueueItemInfo {
    pub id: u64,
    pub url: String,
    pub platform: String,
    pub title: String,
    pub status: QueueStatus,
    pub percent: Option<f64>,
    pub speed_bytes_per_sec: f64,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub file_path: Option<String>,
    pub file_size_bytes: Option<u64>,
    pub file_count: Option<u32>,
    pub thumbnail_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<QueueKind>,
    #[serde(default)]
    pub external: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eta_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_seconds: Option<f64>,
    /// Fase atual (`fetching_info`, `downloading_video`, `merging`…), a mesma
    /// que vai no evento de progresso, para a tela não depender de ter visto
    /// o evento.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream: Option<StreamInfo>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub streams_done: Vec<StreamInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planned_formats: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fragment_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fragment_count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<u64>,
    /// Último comando yt-dlp desta tentativa (redigido), quando houve um.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<CommandRecord>,
    // ── Batch (playlist) aggregates ──────────────────────────────────────
    /// 1-based index of the entry currently downloading in a batch/playlist
    /// item ("file X of N" = `batch_index` of `batch_count`). Derived from
    /// the item's overall percent and its entry list; `None` for
    /// single-file downloads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batch_index: Option<u32>,
    /// Total entries in the batch. `None` for single-file downloads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batch_count: Option<u32>,
    /// Title of the entry currently downloading in a batch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batch_current_title: Option<String>,
    // ── Round 4 ──────────────────────────────────────────────────────────
    /// Item 2: set when the download turned out to be an honest skip —
    /// the exact file was already in the folder. Plain sentence for the
    /// card; the item still ends Complete, but never as a fake fresh
    /// download.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip_reason: Option<String>,
    /// Item 12: set when the download succeeded but something secondary
    /// did not (e.g. subtitles refused with HTTP 429). Plain sentence;
    /// never an error and never a retry trigger.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// Item 19: where this item came from, in plain text — e.g.
    /// "Playlist: yo new" for an item materialised from a playlist
    /// selection, "Batch" for a batch-picker link. None for a single
    /// direct download (no origin line on the card).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin_label: Option<String>,
}

pub struct QueueItem {
    pub id: u64,
    pub url: String,
    pub platform: String,
    pub title: String,
    pub status: QueueStatus,
    pub cancel_token: CancellationToken,
    pub output_dir: String,
    pub download_mode: Option<String>,
    pub quality: Option<String>,
    pub format_id: Option<String>,
    pub referer: Option<String>,
    pub extra_headers: Option<std::collections::HashMap<String, String>>,
    pub page_url: Option<String>,
    pub user_agent: Option<String>,
    pub percent: Option<f64>,
    pub speed_bytes_per_sec: f64,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub file_path: Option<String>,
    pub file_size_bytes: Option<u64>,
    pub file_count: Option<u32>,
    pub media_info: Option<MediaInfo>,
    pub downloader: Arc<dyn PlatformDownloader>,
    pub ytdlp_path: Option<PathBuf>,
    pub from_hotkey: bool,
    pub torrent_id: Option<usize>,
    pub kind: Option<QueueKind>,
    pub external: bool,
    pub thumbnail_url_override: Option<String>,
    pub retry_count: u32,
    pub max_retries: u32,
    pub resume_state: Option<serde_json::Value>,
    pub concurrent_segments: Option<usize>,
    pub segment_size_bytes: Option<u64>,
    pub eta_seconds: Option<u64>,
    pub cookie_slug: Option<String>,
    pub custom_ytdlp_args: Option<Vec<String>>,
    pub torrent_files: Option<Vec<usize>>,
    pub scheduled_at_ms: Option<u64>,
    pub stop_at_ms: Option<u64>,
    pub phase: Option<String>,
    pub current_stream: Option<StreamInfo>,
    pub streams_done: Vec<StreamInfo>,
    pub planned_formats: Option<Vec<String>>,
    pub fragment_index: Option<u32>,
    pub fragment_count: Option<u32>,
    pub started_at_ms: Option<u64>,
    /// Comando completo escrito pelo usuário em "editar e tentar de novo".
    pub ytdlp_argv_override: Option<Vec<String>>,
    /// Round 4, item 2: honest-skip reason (see QueueItemInfo).
    pub skip_reason: Option<String>,
    /// Round 4, item 12: success-with-warning note (see QueueItemInfo).
    pub warning: Option<String>,
    /// Round 4, item 19: origin label (see QueueItemInfo).
    pub origin_label: Option<String>,
}

/// Batch position for playlist items: (current 1-based index, total
/// entries, current entry title). A playlist is ONE queue item whose
/// downloader walks its entries sequentially and reports OVERALL percent
/// (see `download_playlist` in the YouTube platform), so the current entry
/// is the one the overall percent falls into. Entry titles come from
/// `media_info.available_qualities`, whose labels are `"<n>. <title>"` for
/// playlists. Aggregate speed is the item's `speed_bytes_per_sec` and the
/// aggregate ETA is its `eta_seconds` — both already emitted.
fn batch_position(item: &QueueItem) -> (Option<u32>, Option<u32>, Option<String>) {
    let Some(info) = item.media_info.as_ref() else {
        return (None, None, None);
    };
    if info.media_type != libreget_core::models::media::MediaType::Playlist {
        return (None, None, None);
    }
    let count = info.available_qualities.len() as u32;
    if count <= 1 {
        return (None, None, None);
    }
    let index = if matches!(item.status, QueueStatus::Complete { .. })
        || item.percent.map(|p| p >= 100.0).unwrap_or(false)
    {
        count
    } else {
        ((item.percent.unwrap_or(0.0).clamp(0.0, 99.999) / 100.0) * count as f64).floor() as u32 + 1
    };
    let index = index.clamp(1, count);
    let title = info.available_qualities.get((index - 1) as usize).map(|q| {
        let label = q.label.trim();
        // Strip the "<n>. " prefix the playlist builder puts on labels.
        match label.split_once(". ") {
            Some((n, rest)) if n.chars().all(|c| c.is_ascii_digit()) => rest.to_string(),
            _ => label.to_string(),
        }
    });
    (Some(index), Some(count), title)
}

impl QueueItem {
    pub fn to_info(&self) -> QueueItemInfo {
        let (batch_index, batch_count, batch_current_title) = batch_position(self);
        QueueItemInfo {
            id: self.id,
            url: self.url.clone(),
            platform: self.platform.clone(),
            title: self.title.clone(),
            status: self.status.clone(),
            percent: self.percent,
            speed_bytes_per_sec: self.speed_bytes_per_sec,
            downloaded_bytes: self.downloaded_bytes,
            total_bytes: self.total_bytes,
            file_path: self.file_path.clone(),
            file_size_bytes: self.file_size_bytes,
            file_count: self.file_count,
            thumbnail_url: self.thumbnail_url_override.clone().or_else(|| {
                self.media_info
                    .as_ref()
                    .and_then(|m| m.thumbnail_url.clone())
            }),
            kind: self.kind,
            external: self.external,
            eta_seconds: self.eta_seconds,
            quality: self.quality.clone(),
            download_mode: self.download_mode.clone(),
            author: self
                .media_info
                .as_ref()
                .map(|m| m.author.clone())
                .filter(|a| !a.is_empty() && a != "unknown"),
            duration_seconds: self.media_info.as_ref().and_then(|m| m.duration_seconds),
            phase: self.phase.clone(),
            stream: self.current_stream.clone(),
            streams_done: self.streams_done.clone(),
            planned_formats: self.planned_formats.clone(),
            fragment_index: self.fragment_index,
            fragment_count: self.fragment_count,
            started_at_ms: self.started_at_ms,
            command: libreget_core::core::ytdlp::get_command(self.id),
            batch_index,
            batch_count,
            batch_current_title,
            skip_reason: self.skip_reason.clone(),
            warning: self.warning.clone(),
            origin_label: self.origin_label.clone(),
        }
    }

    fn reset_run_state(&mut self) {
        self.phase = None;
        self.current_stream = None;
        self.streams_done.clear();
        self.planned_formats = None;
        self.fragment_index = None;
        self.fragment_count = None;
        self.started_at_ms = None;
        // A fresh attempt must not inherit the previous attempt's outcome
        // notes; origin_label is identity, not outcome, and stays.
        self.skip_reason = None;
        self.warning = None;
    }
}

pub struct DownloadQueue {
    pub items: Vec<QueueItem>,
    pub max_concurrent: u32,
    pub stagger_delay_ms: u64,
    pub default_max_retries: u32,
    /// Ultimo id entregue por `next_available_id`. Sem ele, dois `download_from_url`
    /// simultaneos (um lote colado na librebox dispara todos de uma vez) pegam o
    /// mesmo timestamp em ms, soltam o lock para resolver o downloader e so depois
    /// enfileiram — os dois entram com o mesmo id. Como todo o resto da fila acha
    /// o item por `find(|i| i.id == id)`, o segundo item some: baixa o primeiro
    /// duas vezes e o resto do lote nunca sai.
    last_issued_id: u64,
    /// Ids the user removed (remove command or clear-finished). The queue is
    /// the ONE source of truth for emitted state: a tombstoned id must never
    /// reappear, even if the history store still has a row for it and
    /// `hydrate_from_history` runs again. Session-scoped on purpose — a
    /// restart may legitimately show history again.
    tombstones: std::collections::HashSet<u64>,
}

fn can_finish_active_item(status: &QueueStatus) -> bool {
    *status == QueueStatus::Active
}

impl DownloadQueue {
    pub fn new(max_concurrent: u32) -> Self {
        Self {
            items: Vec::new(),
            max_concurrent,
            stagger_delay_ms: 150,
            default_max_retries: 3,
            last_issued_id: 0,
            tombstones: std::collections::HashSet::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn enqueue(
        &mut self,
        id: u64,
        url: String,
        platform: String,
        title: String,
        output_dir: String,
        download_mode: Option<String>,
        quality: Option<String>,
        format_id: Option<String>,
        referer: Option<String>,
        extra_headers: Option<std::collections::HashMap<String, String>>,
        page_url: Option<String>,
        user_agent: Option<String>,
        media_info: Option<MediaInfo>,
        total_bytes: Option<u64>,
        file_count: Option<u32>,
        downloader: Arc<dyn PlatformDownloader>,
        ytdlp_path: Option<PathBuf>,
        from_hotkey: bool,
        cookie_slug: Option<String>,
        custom_ytdlp_args: Option<Vec<String>>,
        torrent_files: Option<Vec<usize>>,
        scheduled_at_ms: Option<u64>,
        stop_at_ms: Option<u64>,
        origin_label: Option<String>,
    ) {
        // Duplicate guard: never hold two entries for the same id, and never
        // a second live (queued/active/paused/seeding) entry for the same
        // URL + output dir. Callers like `download_from_url` check
        // `has_url` first, but other add paths did not, and the user saw
        // duplicate cards for the same link.
        if self.items.iter().any(|i| i.id == id) {
            return;
        }
        if self.items.iter().any(|i| {
            i.url == url
                && i.output_dir == output_dir
                // Round 3 (Home item E): a chave inclui o modo — a mesma
                // URL em modo diferente (vídeo + áudio, "Download both")
                // NÃO é duplicado; mesmo URL + mesmo modo + mesma pasta é.
                && download_mode_key(
                    i.download_mode.as_deref(),
                    i.quality.as_deref(),
                ) == download_mode_key(download_mode.as_deref(), quality.as_deref())
                && matches!(
                    i.status,
                    QueueStatus::Queued
                        | QueueStatus::Active
                        | QueueStatus::Paused
                        | QueueStatus::Seeding
                )
        }) {
            return;
        }
        self.tombstones.remove(&id);
        let computed_kind = if let Some(ref mi) = media_info {
            match mi.media_type {
                libreget_core::models::media::MediaType::Photo
                | libreget_core::models::media::MediaType::Carousel => Some(QueueKind::Image),
                libreget_core::models::media::MediaType::Audio => Some(QueueKind::Audio),
                libreget_core::models::media::MediaType::Video => Some(QueueKind::Video),
                _ => Some(kind_from_platform(&platform)),
            }
        } else {
            Some(kind_from_platform(&platform))
        };
        let item = QueueItem {
            id,
            url,
            platform,
            title,
            status: QueueStatus::Queued,
            cancel_token: CancellationToken::new(),
            output_dir,
            download_mode,
            quality,
            format_id,
            referer,
            extra_headers,
            page_url,
            user_agent,
            percent: None,
            speed_bytes_per_sec: 0.0,
            downloaded_bytes: 0,
            total_bytes,
            file_path: None,
            file_size_bytes: None,
            file_count,
            media_info,
            downloader,
            ytdlp_path,
            from_hotkey,
            torrent_id: None,
            kind: computed_kind,
            external: false,
            thumbnail_url_override: None,
            retry_count: 0,
            max_retries: self.default_max_retries,
            resume_state: None,
            concurrent_segments: None,
            segment_size_bytes: None,
            eta_seconds: None,
            cookie_slug,
            custom_ytdlp_args,
            torrent_files,
            scheduled_at_ms,
            stop_at_ms,
            phase: None,
            current_stream: None,
            streams_done: Vec::new(),
            planned_formats: None,
            fragment_index: None,
            fragment_count: None,
            started_at_ms: None,
            ytdlp_argv_override: None,
            skip_reason: None,
            warning: None,
            origin_label,
        };
        crate::core::recovery::persist(crate::core::recovery::RecoveryItem {
            id: item.id,
            url: item.url.clone(),
            title: item.title.clone(),
            platform: item.platform.clone(),
            output_dir: item.output_dir.clone(),
            download_mode: item.download_mode.clone(),
            quality: item.quality.clone(),
            format_id: item.format_id.clone(),
            referer: item.referer.clone(),
        });
        self.items.push(item);
    }

    pub fn hydrate_from_history(&mut self) {
        let entries = crate::core::queue_history::list();
        if entries.is_empty() {
            return;
        }
        let placeholder: Arc<dyn PlatformDownloader> =
            Arc::new(crate::platforms::noop::NoopDownloader::new());
        for entry in entries.iter().rev() {
            // Cleared from the Downloads list: History keeps the record,
            // the queue must not resurrect the card.
            if entry.cleared_from_queue {
                continue;
            }
            if self.tombstones.contains(&entry.id) {
                continue;
            }
            if self.items.iter().any(|i| i.id == entry.id) {
                continue;
            }
            let status = if entry.success {
                QueueStatus::Complete { success: true }
            } else {
                let msg = entry.error.clone().unwrap_or_default();
                let retryable = is_retryable_error_message(&msg);
                QueueStatus::Error {
                    message: msg,
                    retryable,
                }
            };
            let percent = if entry.success { 100.0 } else { 0.0 };
            let item = QueueItem {
                id: entry.id,
                url: entry.url.clone(),
                platform: entry.platform.clone(),
                title: entry.title.clone(),
                status,
                cancel_token: CancellationToken::new(),
                output_dir: entry
                    .file_path
                    .as_ref()
                    .and_then(|p| {
                        std::path::Path::new(p)
                            .parent()
                            .map(|x| x.to_string_lossy().to_string())
                    })
                    .unwrap_or_default(),
                download_mode: None,
                quality: None,
                format_id: None,
                referer: None,
                extra_headers: None,
                page_url: None,
                user_agent: None,
                percent: Some(percent),
                speed_bytes_per_sec: 0.0,
                downloaded_bytes: entry.file_size_bytes.unwrap_or(0),
                total_bytes: entry.total_bytes,
                file_path: entry.file_path.clone(),
                file_size_bytes: entry.file_size_bytes,
                file_count: None,
                media_info: None,
                downloader: placeholder.clone(),
                ytdlp_path: None,
                from_hotkey: false,
                torrent_id: None,
                kind: entry.kind,
                external: false,
                thumbnail_url_override: entry.thumbnail_url.clone(),
                retry_count: 0,
                max_retries: 0,
                resume_state: None,
                concurrent_segments: None,
                segment_size_bytes: None,
                eta_seconds: None,
                cookie_slug: None,
                custom_ytdlp_args: None,
                torrent_files: None,
                scheduled_at_ms: None,
                stop_at_ms: None,
                phase: None,
                current_stream: None,
                streams_done: Vec::new(),
                planned_formats: None,
                fragment_index: None,
                fragment_count: None,
                started_at_ms: None,
                ytdlp_argv_override: None,
                skip_reason: None,
                warning: None,
                origin_label: None,
            };
            self.items.push(item);
        }
    }

    pub fn active_count(&self) -> u32 {
        self.items
            .iter()
            .filter(|i| i.status == QueueStatus::Active)
            .count() as u32
    }

    pub fn next_queued_ids(&self) -> Vec<u64> {
        let slots = self.max_concurrent.saturating_sub(self.active_count()) as usize;
        let now = now_ms();
        self.items
            .iter()
            .filter(|i| i.status == QueueStatus::Queued)
            .filter(|i| i.scheduled_at_ms.map(|t| now >= t).unwrap_or(true))
            .take(slots)
            .map(|i| i.id)
            .collect()
    }

    /// Reserva um id livre. E `&mut self` de proposito: a reserva precisa
    /// acontecer dentro do mesmo lock da consulta, senao chamadas concorrentes
    /// recebem o mesmo numero.
    pub fn next_available_id(&mut self, preferred: u64) -> u64 {
        let mut id = preferred.max(self.last_issued_id.saturating_add(1));
        while self.items.iter().any(|i| i.id == id) {
            id = id.saturating_add(1);
        }
        self.last_issued_id = id;
        id
    }

    pub fn mark_active(&mut self, id: u64) {
        if let Some(item) = self
            .items
            .iter_mut()
            .find(|i| i.id == id && i.status == QueueStatus::Queued)
        {
            item.status = QueueStatus::Active;
            item.cancel_token = CancellationToken::new();
            item.reset_run_state();
            item.started_at_ms = Some(now_ms());
        }
    }

    /// O portão único de início (round 3, P-core).
    ///
    /// O limite de concorrência vivia nos chamadores: cada caminho de
    /// "adicionar e iniciar" reimplementava `next_queued_ids` +
    /// `mark_active` à mão (downloads.rs duas vezes, external_url.rs uma),
    /// e `spawn_download` em si executava qualquer id que recebesse, sem
    /// olhar status nem limite. Bastava um caminho novo (ou uma corrida
    /// entre dois caminhos) para o limite não valer — foi assim que 11
    /// downloads rodaram com o limite em 2 e o contador de Queued nunca
    /// saiu de 0. Agora o portão é aqui: item já Active (início legítimo
    /// via `try_start_next`) passa; item Queued só passa se estiver entre
    /// os próximos da fila (`next_queued_ids`: ordem de chegada, horário
    /// agendado e limite de concorrência); qualquer outro status não roda.
    pub fn try_mark_active(&mut self, id: u64) -> bool {
        match self.items.iter().find(|i| i.id == id).map(|i| &i.status) {
            Some(QueueStatus::Active) => true,
            Some(QueueStatus::Queued) => {
                if self.next_queued_ids().contains(&id) {
                    self.mark_active(id);
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    /// Round 4 (items 2 + 12): record a successful item's outcome notes
    /// (honest-skip reason and/or success warning) before it completes.
    pub fn set_outcome_notes(
        &mut self,
        id: u64,
        skip_reason: Option<String>,
        warning: Option<String>,
    ) {
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            item.skip_reason = skip_reason;
            item.warning = warning;
        }
    }

    /// Marca um item como vindo de um envio externo (extensão/bridge).
    /// `enqueue` sempre cria com `external: false`; quem enfileira em
    /// nome de um envio externo chama isto em seguida para a origem
    /// ficar registrada (histórico e a notificação de início dependem
    /// dela).
    pub fn set_external(&mut self, id: u64) {
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            item.external = true;
        }
    }

    /// Estado "vivo" do download (stream atual, fragmento, plano, fase). Vem
    /// do forwarder de progresso; separado de `update_progress` para não
    /// engordar a assinatura de números.
    #[allow(clippy::too_many_arguments)]
    pub fn update_run_state(
        &mut self,
        id: u64,
        phase: Option<&str>,
        stream: Option<&StreamInfo>,
        fragment: Option<(u32, u32)>,
        planned: Option<&Vec<String>>,
    ) {
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            if let Some(p) = phase {
                item.phase = Some(p.to_string());
            }
            if let Some(s) = stream {
                let changed = item
                    .current_stream
                    .as_ref()
                    .map(|c| c.format_id != s.format_id)
                    .unwrap_or(true);
                if changed {
                    if let Some(prev) = item.current_stream.take() {
                        if !item
                            .streams_done
                            .iter()
                            .any(|d| d.format_id == prev.format_id)
                        {
                            item.streams_done.push(prev);
                        }
                    }
                    item.current_stream = Some(s.clone());
                }
            }
            if let Some((i, c)) = fragment {
                item.fragment_index = Some(i);
                item.fragment_count = Some(c);
            }
            if let Some(p) = planned {
                item.planned_formats = Some(p.clone());
            }
        }
    }

    pub fn mark_complete(
        &mut self,
        id: u64,
        success: bool,
        error: Option<String>,
        file_path: Option<String>,
        file_size_bytes: Option<u64>,
    ) {
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            if !can_finish_active_item(&item.status) {
                return;
            }
            let error_for_history = error.clone();
            if success {
                item.status = QueueStatus::Complete { success: true };
                item.percent = Some(100.0);
            } else {
                let msg = error.unwrap_or_default();
                let retryable = is_retryable_error_message(&msg);
                item.status = QueueStatus::Error {
                    message: msg,
                    retryable,
                };
            }
            item.file_path = file_path;
            item.file_size_bytes = file_size_bytes;
            item.speed_bytes_per_sec = 0.0;
            item.eta_seconds = None;
            if let Some(ref path) = item.file_path {
                let p = std::path::Path::new(path);
                let ext = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                if matches!(
                    ext.as_str(),
                    "jpg" | "jpeg" | "png" | "webp" | "heic" | "gif"
                ) {
                    item.kind = Some(QueueKind::Image);
                } else if matches!(
                    ext.as_str(),
                    "mp3" | "m4a" | "flac" | "wav" | "opus" | "ogg"
                ) {
                    item.kind = Some(QueueKind::Audio);
                } else if matches!(
                    ext.as_str(),
                    "mp4" | "mkv" | "webm" | "mov" | "avi" | "ts" | "m4v"
                ) {
                    item.kind = Some(QueueKind::Video);
                } else if p.is_dir() {
                    if let Ok(entries) = std::fs::read_dir(p) {
                        let mut has_img = false;
                        let mut has_vid = false;
                        for entry in entries.flatten() {
                            let e_ext = entry
                                .path()
                                .extension()
                                .and_then(|e| e.to_str())
                                .unwrap_or("")
                                .to_lowercase();
                            if matches!(
                                e_ext.as_str(),
                                "jpg" | "jpeg" | "png" | "webp" | "heic" | "gif"
                            ) {
                                has_img = true;
                            } else if matches!(
                                e_ext.as_str(),
                                "mp4" | "mkv" | "webm" | "mov" | "avi"
                            ) {
                                has_vid = true;
                            }
                        }
                        if has_img && !has_vid {
                            item.kind = Some(QueueKind::Image);
                        } else if has_vid {
                            item.kind = Some(QueueKind::Video);
                        }
                    }
                }
            }
            if let Some(ref m) = item.media_info {
                match m.media_type {
                    libreget_core::models::media::MediaType::Photo
                    | libreget_core::models::media::MediaType::Carousel => {
                        item.kind = Some(QueueKind::Image);
                    }
                    libreget_core::models::media::MediaType::Audio => {
                        item.kind = Some(QueueKind::Audio);
                    }
                    _ => {}
                }
            }
            crate::core::recovery::remove(id);

            if !item.external {
                let entry = crate::core::queue_history::HistoryEntry {
                    id: item.id,
                    url: item.url.clone(),
                    platform: item.platform.clone(),
                    title: item.title.clone(),
                    file_path: item.file_path.clone(),
                    file_size_bytes: item.file_size_bytes,
                    total_bytes: item.total_bytes,
                    success,
                    error: if success { None } else { error_for_history },
                    completed_at: crate::core::queue_history::now_unix_seconds(),
                    thumbnail_url: item.thumbnail_url_override.clone().or_else(|| {
                        item.media_info
                            .as_ref()
                            .and_then(|m| m.thumbnail_url.clone())
                    }),
                    kind: item.kind,
                    cleared_from_queue: false,
                };
                crate::core::queue_history::record(entry);
            }
            // Round 12: single downloads log under their creator
            // when platform+profile+media ID are provable from the
            // URL, so a later profile pull skips them. Failed
            // downloads never log.
            // Audio-mode singles never log as video: only the
            // soundtrack was fetched.
            let audio_single = item.download_mode.as_deref() == Some("audio")
                || item.quality.as_deref() == Some("audio")
                || matches!(
                    item.file_path
                        .as_deref()
                        .and_then(|p| std::path::Path::new(p).extension())
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_lowercase()
                        .as_str(),
                    "mp3" | "m4a" | "flac" | "wav" | "opus" | "ogg" | "aac"
                );
            if success && !item.external && !audio_single {
                if let Some((platform, profile, media_id)) =
                    crate::commands::nami::download_log::parse_single_download_identity(&item.url)
                {
                    let format = item
                        .file_path
                        .as_deref()
                        .and_then(|p| std::path::Path::new(p).extension())
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_lowercase();
                    let kind = match format.as_str() {
                        "jpg" | "jpeg" | "png" | "webp" | "heic" | "gif" | "avif" => "photos",
                        _ => "videos",
                    };
                    crate::commands::nami::download_log::record_entries(&[
                        crate::commands::nami::download_log::DownloadLogEntry {
                            media_id,
                            platform,
                            profile,
                            media_kind: kind.to_string(),
                            format,
                            quality: item.quality.clone().unwrap_or_default(),
                            downloaded_at: crate::core::queue_history::now_unix_seconds(),
                            status: "landed".to_string(),
                            source: "single".to_string(),
                        },
                    ]);
                }
            }
        }
    }

    pub fn mark_seeding(
        &mut self,
        id: u64,
        file_path: Option<String>,
        file_size_bytes: Option<u64>,
        torrent_id: Option<usize>,
    ) {
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            if !can_finish_active_item(&item.status) {
                return;
            }
            item.status = QueueStatus::Seeding;
            item.percent = Some(100.0);
            item.file_path = file_path;
            item.file_size_bytes = file_size_bytes;
            item.speed_bytes_per_sec = 0.0;
            item.torrent_id = torrent_id;
            crate::core::recovery::remove(id);
        }
    }

    pub fn update_progress(
        &mut self,
        id: u64,
        percent: Option<f64>,
        speed: f64,
        downloaded: u64,
        total: Option<u64>,
        torrent_id: Option<usize>,
        eta_seconds: Option<u64>,
    ) {
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            if item.status != QueueStatus::Active {
                if torrent_id.is_some() && item.torrent_id.is_none() {
                    item.torrent_id = torrent_id;
                }
                return;
            }
            item.percent = percent;
            item.speed_bytes_per_sec = speed;
            item.downloaded_bytes = downloaded;
            if let Some(t) = total {
                item.total_bytes = Some(t);
            }
            if torrent_id.is_some() && item.torrent_id.is_none() {
                item.torrent_id = torrent_id;
            }
            item.eta_seconds = eta_seconds;
        }
    }

    /// Pause works in EVERY phase. When the download process already exists
    /// it is suspended; when the item is still starting (metadata fetch /
    /// process spawn — no process registered yet, so the old code failed
    /// with "Download cannot be paused") the item is still marked `Paused`
    /// immediately, and the start pipeline checks the status after the info
    /// fetch and before spawning the download, so it parks instead of
    /// proceeding. `pause_all` uses this same path (it previously had its
    /// own, which is why pause-all appeared to work while per-item pause
    /// errored).
    pub fn pause(&mut self, id: u64) -> bool {
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            if matches!(item.status, QueueStatus::Active | QueueStatus::Queued) {
                if item.status == QueueStatus::Active && item.platform != "magnet" {
                    // Best effort: false here means "no process yet"
                    // (starting phase), NOT "cannot pause" — the Paused
                    // status below is what stops the start pipeline.
                    let _ = libreget_core::core::ytdlp::pause_download_process(id);
                }
                item.status = QueueStatus::Paused;
                item.speed_bytes_per_sec = 0.0;
                item.eta_seconds = None;
                return true;
            }
        }
        false
    }

    pub fn resume(&mut self, id: u64) -> bool {
        let mut requeue = false;
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            if item.status == QueueStatus::Paused {
                if item.platform == "magnet" {
                    item.status = QueueStatus::Active;
                    return true;
                }
                if libreget_core::core::ytdlp::resume_download_process(id) {
                    item.status = QueueStatus::Active;
                    return true;
                }
                // No live process to resume: the item was paused during the
                // starting phase (or its process is gone). Re-queue it so
                // `try_start_next` restarts it cleanly.
                item.status = QueueStatus::Queued;
                item.cancel_token = CancellationToken::new();
                item.speed_bytes_per_sec = 0.0;
                requeue = true;
            }
        }
        requeue
    }

    pub fn pause_all(&mut self) -> Vec<(u64, Option<usize>)> {
        let ids: Vec<u64> = self
            .items
            .iter()
            .filter(|i| matches!(i.status, QueueStatus::Active | QueueStatus::Queued))
            .map(|i| i.id)
            .collect();
        let mut paused = Vec::new();
        for id in ids {
            if self.pause(id) {
                let tid = self
                    .items
                    .iter()
                    .find(|i| i.id == id)
                    .and_then(|i| i.torrent_id);
                paused.push((id, tid));
            }
        }
        paused
    }

    pub fn resume_all(&mut self) -> Vec<(u64, Option<usize>)> {
        let ids: Vec<u64> = self
            .items
            .iter()
            .filter(|i| i.status == QueueStatus::Paused)
            .map(|i| i.id)
            .collect();
        let mut resumed = Vec::new();
        for id in ids {
            if self.resume(id) {
                let tid = self
                    .items
                    .iter()
                    .find(|i| i.id == id)
                    .and_then(|i| i.torrent_id);
                resumed.push((id, tid));
            }
        }
        resumed
    }

    /// Cancel every Active, Queued, or Seeding item (round 5, Cancel
    /// all). Paused items are NOT touched — a paused download is a
    /// deliberate park, not something a blanket cancel may end.
    /// Complete/Error/Cancelled items are already terminal. Returns
    /// (id, torrent_id) for each item actually cancelled, mirroring
    /// `pause_all`/`resume_all`; the caller deletes any seeding
    /// torrents from the torrent session.
    pub fn cancel_all(&mut self) -> Vec<(u64, Option<usize>)> {
        let ids: Vec<u64> = self
            .items
            .iter()
            .filter(|i| {
                matches!(
                    i.status,
                    QueueStatus::Active | QueueStatus::Queued | QueueStatus::Seeding
                )
            })
            .map(|i| i.id)
            .collect();
        let mut cancelled = Vec::new();
        for id in ids {
            let (did, tid) = self.cancel_inner(id);
            if did {
                cancelled.push((id, tid));
            }
        }
        cancelled
    }

    pub fn reorder(&mut self, ids_in_order: Vec<u64>) -> bool {
        let mut slots: Vec<Option<QueueItem>> = self.items.drain(..).map(Some).collect();

        let queued_slot_indices: Vec<usize> = slots
            .iter()
            .enumerate()
            .filter_map(|(idx, slot)| {
                slot.as_ref()
                    .filter(|i| i.status == QueueStatus::Queued)
                    .map(|_| idx)
            })
            .collect();

        if queued_slot_indices.is_empty() {
            self.items = slots.into_iter().flatten().collect();
            return false;
        }

        let queued_id_to_slot: std::collections::HashMap<u64, usize> = queued_slot_indices
            .iter()
            .map(|idx| (slots[*idx].as_ref().unwrap().id, *idx))
            .collect();

        let mut new_queued_order: Vec<QueueItem> = Vec::with_capacity(queued_slot_indices.len());
        let mut seen: std::collections::HashSet<u64> = std::collections::HashSet::new();

        for id in &ids_in_order {
            if seen.contains(id) {
                continue;
            }
            if let Some(slot_idx) = queued_id_to_slot.get(id) {
                if let Some(item) = slots[*slot_idx].take() {
                    new_queued_order.push(item);
                    seen.insert(*id);
                }
            }
        }
        for idx in &queued_slot_indices {
            if let Some(item) = slots[*idx].take() {
                new_queued_order.push(item);
            }
        }

        let mut iter = new_queued_order.into_iter();
        let mut rebuilt: Vec<QueueItem> = Vec::with_capacity(slots.len());
        for (idx, slot) in slots.into_iter().enumerate() {
            if queued_slot_indices.contains(&idx) {
                if let Some(item) = iter.next() {
                    rebuilt.push(item);
                }
            } else if let Some(item) = slot {
                rebuilt.push(item);
            }
        }
        rebuilt.extend(iter);
        self.items = rebuilt;
        true
    }

    /// Cancel an item. Returns the torrent_id if the item needs torrent cleanup (caller should delete from session).
    pub fn cancel(&mut self, id: u64) -> (bool, Option<usize>) {
        let result = self.cancel_inner(id);
        if result.0 {
            crate::core::recovery::remove(id);
        }
        result
    }

    fn cancel_inner(&mut self, id: u64) -> (bool, Option<usize>) {
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            match &item.status {
                QueueStatus::Active | QueueStatus::Queued => {
                    item.cancel_token.cancel();
                    item.status = QueueStatus::Cancelled;
                    item.speed_bytes_per_sec = 0.0;
                    item.eta_seconds = None;
                    return (true, None);
                }
                QueueStatus::Seeding => {
                    let tid = item.torrent_id;
                    item.cancel_token.cancel();
                    item.status = QueueStatus::Cancelled;
                    item.speed_bytes_per_sec = 0.0;
                    item.eta_seconds = None;
                    return (true, tid);
                }
                QueueStatus::Paused => {
                    // For magnet downloads, the cancel_token was not cancelled during pause,
                    // so we must cancel it now to stop the background download loop.
                    // Also return the torrent_id for session cleanup.
                    item.cancel_token.cancel();
                    let tid = if item.platform == "magnet" {
                        item.torrent_id
                    } else {
                        None
                    };
                    item.status = QueueStatus::Cancelled;
                    item.speed_bytes_per_sec = 0.0;
                    item.eta_seconds = None;
                    return (true, tid);
                }
                _ => {}
            }
        }
        (false, None)
    }

    /// Mark an Active item Cancelled because its cancel token fired (user
    /// cancel command, scheduled stop time, …). Used by the download
    /// pipeline when the underlying downloader surfaces the kill as a
    /// generic error (e.g. yt-dlp's "Download cancelado"): the cancelled
    /// state wins and the error is dropped, never retried. Returns false
    /// when the item is not Active (already terminal/paused).
    pub fn mark_cancelled(&mut self, id: u64) -> bool {
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            if item.status == QueueStatus::Active {
                item.status = QueueStatus::Cancelled;
                item.speed_bytes_per_sec = 0.0;
                item.eta_seconds = None;
                return true;
            }
        }
        false
    }

    /// True when the item was cancelled by the user (terminal Cancelled
    /// status or a fired cancel token while still Active).
    pub fn is_cancelled(&self, id: u64) -> bool {
        self.items
            .iter()
            .find(|i| i.id == id)
            .map(|i| i.status == QueueStatus::Cancelled || i.cancel_token.is_cancelled())
            .unwrap_or(false)
    }

    /// Round 6 (Undo cancel): restore the items one cancel action
    /// stopped — a Cancel all, a bulk cancel, or a single cancel — back
    /// to the queue. Only ids that are STILL `Cancelled` are restored:
    /// an item the user has since retried, removed, or re-cancelled on
    /// purpose is left exactly as it is. Restoring is the same requeue
    /// a manual retry performs (fresh cancel token, run state reset),
    /// so an undone item re-enters as a full queue citizen under the
    /// concurrency gate, and the engine resumes from the partial files
    /// the cancel left on disk. Returns the ids actually restored.
    pub fn undo_cancel(&mut self, ids: &[u64]) -> Vec<u64> {
        let mut restored = Vec::new();
        for &id in ids {
            let still_cancelled = self
                .items
                .iter()
                .any(|i| i.id == id && i.status == QueueStatus::Cancelled);
            if still_cancelled && self.retry(id) {
                restored.push(id);
            }
        }
        restored
    }

    /// Manual retry only. Auto-retry never touches `Cancelled` items (it
    /// lives in the download pipeline and only re-queues retryable errors);
    /// a user explicitly retrying a cancelled download is their choice.
    pub fn retry(&mut self, id: u64) -> bool {
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            if matches!(
                item.status,
                QueueStatus::Error { .. } | QueueStatus::Cancelled
            ) {
                item.status = QueueStatus::Queued;
                item.cancel_token = CancellationToken::new();
                item.percent = None;
                item.speed_bytes_per_sec = 0.0;
                item.downloaded_bytes = 0;
                item.file_path = None;
                item.file_size_bytes = None;
                item.retry_count = 0;
                item.ytdlp_argv_override = None;
                item.reset_run_state();
                return true;
            }
        }
        false
    }

    /// Re-enfileira com o comando escrito pelo usuário. Só faz sentido para
    /// item que já rodou o yt-dlp (tem `CommandRecord`); para os outros o
    /// override é ignorado pela plataforma, então recusamos aqui.
    pub fn retry_with_command(&mut self, id: u64, argv: Vec<String>) -> Result<(), String> {
        let item = self
            .items
            .iter_mut()
            .find(|i| i.id == id)
            .ok_or_else(|| "Download not found".to_string())?;
        if !matches!(
            item.status,
            QueueStatus::Error { .. } | QueueStatus::Complete { .. } | QueueStatus::Cancelled
        ) {
            return Err("Download is still running".to_string());
        }
        if libreget_core::core::ytdlp::get_command(id).is_none() {
            return Err(
                "This download did not run yt-dlp; there is no command to edit".to_string(),
            );
        }
        item.status = QueueStatus::Queued;
        item.cancel_token = CancellationToken::new();
        item.percent = None;
        item.speed_bytes_per_sec = 0.0;
        item.downloaded_bytes = 0;
        item.file_path = None;
        item.file_size_bytes = None;
        item.retry_count = 0;
        item.max_retries = 0;
        item.ytdlp_argv_override = Some(argv);
        item.reset_run_state();
        Ok(())
    }

    /// Remove an item. Returns the torrent_id if the item needs torrent cleanup (caller should delete from session).
    pub fn remove(&mut self, id: u64) -> Option<Option<usize>> {
        let result = self.remove_inner(id);
        if result.is_some() {
            // Tombstone first: even if a later history hydration runs, this
            // id can never reappear in emitted state this session.
            self.tombstones.insert(id);
            clear_audio_format_override(id);
            crate::core::recovery::remove(id);
            crate::core::queue_history::remove(id);
            libreget_core::core::ytdlp::clear_command(id);
        }
        result
    }

    fn remove_inner(&mut self, id: u64) -> Option<Option<usize>> {
        if let Some(pos) = self.items.iter().position(|i| i.id == id) {
            let item = &self.items[pos];
            if item.status == QueueStatus::Active {
                item.cancel_token.cancel();
            }
            // For paused magnet items, the cancel_token was not cancelled during pause
            if item.status == QueueStatus::Paused && item.platform == "magnet" {
                item.cancel_token.cancel();
            }
            let torrent_id = if item.status == QueueStatus::Seeding
                || (item.status == QueueStatus::Paused && item.platform == "magnet")
            {
                item.torrent_id
            } else {
                None
            };
            self.items.remove(pos);
            return Some(torrent_id);
        }
        None
    }

    /// Remove exactly the finished items matching `scope`, tombstone them
    /// (so history hydration cannot resurrect them), mark their history
    /// rows cleared (History itself is NOT wiped — round 8), and return
    /// how many were removed.
    pub fn clear_finished(&mut self, scope: ClearScope) -> usize {
        let to_remove: Vec<u64> = self
            .items
            .iter()
            .filter(|i| scope.matches(&i.status))
            .map(|i| i.id)
            .collect();
        for id in &to_remove {
            self.tombstones.insert(*id);
            clear_audio_format_override(*id);
            crate::core::recovery::remove(*id);
            libreget_core::core::ytdlp::clear_command(*id);
        }
        crate::core::queue_history::mark_cleared_from_queue(&to_remove);
        self.items.retain(|i| !scope.matches(&i.status));
        to_remove.len()
    }

    /// The one source of truth for emitted queue state: tombstoned ids are
    /// never included and ids are unique (first occurrence wins), no matter
    /// how the internal list got into shape.
    pub fn get_state(&self) -> Vec<QueueItemInfo> {
        let mut seen: std::collections::HashSet<u64> = std::collections::HashSet::new();
        self.items
            .iter()
            .filter(|i| !self.tombstones.contains(&i.id))
            .filter(|i| seen.insert(i.id))
            .map(|i| i.to_info())
            .collect()
    }

    /// Dedupe conservadora: qualquer item vivo com esta URL, em qualquer
    /// modo. Mantida para chamadores que não conhecem o modo pretendido.
    pub fn has_url(&self, url: &str) -> bool {
        self.items.iter().any(|i| {
            i.url == url
                && matches!(
                    i.status,
                    QueueStatus::Queued
                        | QueueStatus::Active
                        | QueueStatus::Paused
                        | QueueStatus::Seeding
                )
        })
    }

    /// Dedupe por URL + modo (round 3, item E do Home): "Download both"
    /// enfileira a mesma URL duas vezes — metade vídeo, metade áudio — e
    /// a dedupe só por URL recusava a segunda metade com "Download
    /// already in progress". Mesmo URL em modo diferente é permitido;
    /// mesmo URL + mesmo modo continua duplicado.
    pub fn has_url_with_mode(&self, url: &str, mode: Option<&str>) -> bool {
        let wanted = download_mode_key(mode, None);
        self.items.iter().any(|i| {
            i.url == url
                && download_mode_key(i.download_mode.as_deref(), i.quality.as_deref()) == wanted
                && matches!(
                    i.status,
                    QueueStatus::Queued
                        | QueueStatus::Active
                        | QueueStatus::Paused
                        | QueueStatus::Seeding
                )
        })
    }
}

/// Chave de modo para dedupe: o que distingue dois downloads da mesma
/// URL. `None`/`"auto"`/desconhecido = vídeo padrão; `"audio"` também
/// pode vir disfarçado no campo quality (a fila converte quality
/// `"audio"` em modo áudio ao iniciar — ver `spawn_download_inner`).
pub(crate) fn download_mode_key(mode: Option<&str>, quality: Option<&str>) -> &'static str {
    match mode.map(|m| m.trim().to_ascii_lowercase()).as_deref() {
        Some("audio") => "audio",
        Some("mute") => "mute",
        _ if quality
            .map(|q| q.trim().eq_ignore_ascii_case("audio"))
            .unwrap_or(false) =>
        {
            "audio"
        }
        _ => "video",
    }
}

pub struct ProgressThrottle {
    last_emit: std::time::Instant,
    min_interval: std::time::Duration,
}

impl ProgressThrottle {
    pub fn new(min_interval_ms: u64) -> Self {
        Self {
            last_emit: std::time::Instant::now() - std::time::Duration::from_secs(10),
            min_interval: std::time::Duration::from_millis(min_interval_ms),
        }
    }

    pub fn should_emit(&mut self) -> bool {
        let now = std::time::Instant::now();
        if now.duration_since(self.last_emit) >= self.min_interval {
            self.last_emit = now;
            true
        } else {
            false
        }
    }
}

#[derive(Clone, Serialize, Default)]
pub struct QueueItemProgress {
    pub id: u64,
    pub title: String,
    pub platform: String,
    pub percent: Option<f64>,
    pub speed_bytes_per_sec: f64,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub phase: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eta_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream: Option<StreamInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fragment_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fragment_count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planned_formats: Option<Vec<String>>,
}

pub fn emit_queue_state_from_state(app: &tauri::AppHandle, state: Vec<QueueItemInfo>) {
    let n = EMIT_COUNT.fetch_add(1, Ordering::Relaxed);
    if n.is_multiple_of(10) {
        tracing::debug!("[perf] emit_queue_state called {} times", n);
    }
    let _ = app.emit("queue-state-update", &state);
    let total = crate::tray::compute_total_active(app);
    crate::tray::update_active_count(app, total);
    crate::core::awake::sync(total > 0);

    let active_items: Vec<_> = state
        .iter()
        .filter(|i| i.status == QueueStatus::Active)
        .collect();
    let known_percents: Vec<f64> = active_items.iter().filter_map(|i| i.percent).collect();
    let avg_percent = if !known_percents.is_empty() {
        known_percents.iter().sum::<f64>() / known_percents.len() as f64 / 100.0
    } else {
        0.0
    };
    let total_speed: f64 = active_items.iter().map(|i| i.speed_bytes_per_sec).sum();
    crate::tray::update_speed_tooltip(app, total, total_speed);
    crate::tray::update_taskbar_badge(app, total, avg_percent);

    if let Some(window) = app.get_webview_window("main") {
        let title = if total > 0 {
            format!("({}) LibreGet", total)
        } else {
            "LibreGet".into()
        };
        let _ = window.set_title(&title);
    }
}

pub fn emit_queue_state(app: &tauri::AppHandle, queue: &DownloadQueue) {
    let state = queue.get_state();
    emit_queue_state_from_state(app, state);
}

/// RAII guard that ensures an Active queue item never leaks a slot.
///
/// If the download future panics or is dropped before reaching `mark_complete`
/// / `mark_seeding`, the Drop impl spawns a task that transitions the item to
/// Error("Download interrupted") and calls `try_start_next`, unblocking the
/// queue.
///
/// When the download reaches a terminal state through the normal paths, the
/// guard sees the item is no longer Active and does nothing (idempotent).
struct ActiveJobSlot {
    app: tauri::AppHandle,
    queue: Arc<tokio::sync::Mutex<DownloadQueue>>,
    item_id: u64,
    armed: bool,
}

impl ActiveJobSlot {
    fn new(
        app: tauri::AppHandle,
        queue: Arc<tokio::sync::Mutex<DownloadQueue>>,
        item_id: u64,
    ) -> Self {
        Self {
            app,
            queue,
            item_id,
            armed: true,
        }
    }

    fn disarm(mut self) {
        self.armed = false;
    }
}

impl Drop for ActiveJobSlot {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let app = self.app.clone();
        let queue = self.queue.clone();
        let item_id = self.item_id;
        tokio::spawn(async move {
            let state = {
                let mut q = queue.lock().await;
                let still_active = q
                    .items
                    .iter()
                    .find(|i| i.id == item_id)
                    .map(|i| i.status == QueueStatus::Active)
                    .unwrap_or(false);
                if !still_active {
                    return;
                }
                tracing::warn!(
                    "[queue] ActiveJobSlot guard firing for {} — download ended without clean release",
                    item_id
                );
                q.mark_complete(
                    item_id,
                    false,
                    Some("Download interrupted".to_string()),
                    None,
                    None,
                );
                q.get_state()
            };
            emit_queue_state_from_state(&app, state);
            try_start_next(app, queue).await;
        });
    }
}

/// Formato de áudio por download (round 3, Home item 2).
///
/// O Home passou a oferecer a escolha por download (Opus/AAC/MP3) e o
/// workaround era escrever a setting global antes de enfileirar —
/// corrida entre dois downloads simultâneos com formatos diferentes.
/// O override mora num mapa lateral indexado pelo id do item (não num
/// campo novo de `QueueItem`, cuja construção literal vive em outros
/// arquivos) e vence a setting quando presente. O comando em
/// downloads.rs chama `set_audio_format_override` logo após enfileirar;
/// a entrada sai do mapa quando o item é removido ou limpo.
static AUDIO_FORMAT_OVERRIDES: OnceLock<std::sync::Mutex<std::collections::HashMap<u64, String>>> =
    OnceLock::new();

fn audio_format_overrides() -> &'static std::sync::Mutex<std::collections::HashMap<u64, String>> {
    AUDIO_FORMAT_OVERRIDES.get_or_init(|| std::sync::Mutex::new(Default::default()))
}

pub fn set_audio_format_override(id: u64, format: Option<String>) {
    if let Ok(mut map) = audio_format_overrides().lock() {
        match format
            .map(|f| f.trim().to_string())
            .filter(|f| !f.is_empty())
        {
            Some(f) => {
                map.insert(id, f);
            }
            None => {
                map.remove(&id);
            }
        }
    }
}

pub fn audio_format_override(id: u64) -> Option<String> {
    audio_format_overrides()
        .lock()
        .ok()
        .and_then(|map| map.get(&id).cloned())
}

pub fn clear_audio_format_override(id: u64) {
    if let Ok(mut map) = audio_format_overrides().lock() {
        map.remove(&id);
    }
}

/// Formato de áudio efetivo: só existe em modo áudio; o override por
/// download vence a setting global; sem override vale a setting.
pub(crate) fn effective_audio_format(
    download_mode: Option<&str>,
    override_format: Option<&str>,
    setting: &str,
) -> Option<String> {
    if download_mode != Some("audio") {
        return None;
    }
    match override_format.map(str::trim).filter(|f| !f.is_empty()) {
        Some(f) => Some(f.to_string()),
        None => Some(setting.to_string()),
    }
}

/// Notificação "Download started" para envios externos (round 3, F).
///
/// O "Done!" confiável vive no frontend (`download-listener.ts`), mas o
/// início de um download externo acontece aqui, onde já se sabe a origem
/// (`item.external`), o título real (pós-info) e o foco da janela. Espelha
/// o padrão de `channel_poller.rs` (`NotificationExt`): só dispara para
/// item de origem externa, só com a janela principal sem foco, e no
/// máximo uma vez por id de download nesta sessão.
static START_NOTIFIED: OnceLock<std::sync::Mutex<std::collections::HashSet<u64>>> = OnceLock::new();

fn start_notified() -> &'static std::sync::Mutex<std::collections::HashSet<u64>> {
    START_NOTIFIED.get_or_init(|| std::sync::Mutex::new(Default::default()))
}

/// Decide se a notificação de início deve disparar. Pura para testar:
/// origem externa, janela sem foco e ainda não notificado.
pub(crate) fn should_notify_started(external: bool, window_focused: bool, already: bool) -> bool {
    external && !window_focused && !already
}

/// Round 4 (item 5) diagnosis, from tracing every external entry path:
///
/// - Every external send path DOES set the flag: the bridge
///   (`local_bridge::enqueue` → `handle_external_url`), the `libreget://`
///   scheme path (same function), the hotkey, MCP and the channel poller
///   all funnel into `queue_url_with_defaults`, which calls
///   `set_external` for every plan it enqueues. In-app
///   `download_from_url` correctly leaves it unset.
/// - Queued external items DO re-enter through here: when a slot frees,
///   `try_start_next` spawns them via `spawn_download` →
///   `spawn_download_inner`, which is the only caller of this function.
/// - The actual gaps were in this function itself: (1) the once-guard was
///   marked BEFORE the notification was shown and the show result was
///   discarded — a single failed or suppressed first attempt (e.g. the
///   notification permission not yet granted in that session, which the
///   frontend's "Done!" path requests explicitly before sending) made
///   every later attempt a no-op, so the notification could never
///   arrive for that download; (2) it was attempted exactly once, at
///   info-fetch time — if the window happened to be focused at that
///   instant (user alt-tabbed to check the send), it was suppressed for
///   good even though the download only truly started later.
///
/// Fix: the guard is marked ONLY after a successful `show()`, failures
/// are logged, and the attempt is repeated when the first real progress
/// flows (see the progress forwarder in `spawn_download_inner`). The
/// decision itself stays the pure `should_notify_started` truth table.
async fn maybe_notify_external_started(
    app: &tauri::AppHandle,
    queue: &Arc<tokio::sync::Mutex<DownloadQueue>>,
    item_id: u64,
    title: &str,
) {
    use tauri_plugin_notification::NotificationExt;

    let external = {
        let q = queue.lock().await;
        q.items
            .iter()
            .find(|i| i.id == item_id)
            .map(|i| i.external)
            .unwrap_or(false)
    };
    // Focus truth: a missing window or an error reading focus counts as
    // NOT focused (a hidden/tray app must still notify); a minimised
    // window reports unfocused on Windows, which is what we want.
    let window_focused = app
        .get_webview_window("main")
        .and_then(|w| w.is_focused().ok())
        .unwrap_or(false);
    let already = start_notified()
        .lock()
        .map(|set| set.contains(&item_id))
        .unwrap_or(true);
    if !should_notify_started(external, window_focused, already) {
        return;
    }
    match app
        .notification()
        .builder()
        .title(format!("Download started — {}", title))
        .show()
    {
        Ok(()) => {
            if let Ok(mut set) = start_notified().lock() {
                set.insert(item_id);
            }
        }
        Err(e) => {
            // NOT marked: a later attempt (first progress, a retry's
            // spawn) may still deliver the one notification owed.
            tracing::warn!(
                "[queue] 'Download started' notification failed for {} (will retry at first progress): {}",
                item_id,
                e
            );
        }
    }
}

/// Instala (uma vez) o provider que diz ao core se o idioma de legenda
/// configurado é fixo. Com idioma fixo, `download_video` pula a viagem
/// extra de info só para escolher a legenda (round 3, D-core). O provider
/// relê as settings a cada chamada, então trocar o idioma nas settings
/// vale sem reiniciar. Idealmente isto viveria no setup do lib.rs junto
/// dos outros `set_*_fn`; fica aqui porque é o primeiro ponto por onde
/// todo download passa.
fn install_caption_locale_fixed_provider() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        libreget_core::core::ytdlp::set_caption_locale_fixed_fn(|| {
            let raw = crate::storage::config::load_settings_standalone()
                .download
                .caption_locale;
            let raw = raw.trim();
            !raw.is_empty() && !raw.eq_ignore_ascii_case("auto")
        });
    });
}

/// Round 4 (items 2 + 12): classify a SUCCESSFUL download's outcome from
/// its own engine log. Returns (skip_reason, warning).
///
/// - skip_reason: yt-dlp said the target file "has already been
///   downloaded". For a single item, any such line naming the produced
///   file (or, when the produced path could not be cross-checked, any
///   skip line at all) means the request was satisfied by the existing
///   file. For a batch/playlist aggregate, ALL entries skipping gives the
///   aggregate reason with the count; a partial skip becomes a warning.
/// - warning: subtitle fetching failed (429 or otherwise) while the media
///   itself succeeded — a note on the card, never a failure.
pub fn classify_completion(
    log_lines: &[String],
    _produced_path: &std::path::Path,
    entry_count: Option<u32>,
) -> (Option<String>, Option<String>) {
    let skip_paths: Vec<std::path::PathBuf> = log_lines
        .iter()
        .filter_map(|l| libreget_core::core::ytdlp::already_downloaded_path(l))
        .collect();
    let mut skip_reason = None;
    let mut warning = libreget_core::core::ytdlp::subtitle_failure_warning(&log_lines.join("\n"));
    let total = entry_count.unwrap_or(1).max(1);
    if total <= 1 {
        // Single item: the engine produced exactly one file, so a skip
        // line in this item's own log can only be about that file.
        if !skip_paths.is_empty() {
            skip_reason =
                Some("Already downloaded — this exact file is already in the folder".to_string());
        }
    } else if !skip_paths.is_empty() {
        if (skip_paths.len() as u32) >= total {
            skip_reason = Some(format!(
                "Already downloaded — all {} files are already in the folder",
                total
            ));
        } else if warning.is_none() {
            warning = Some(format!(
                "{} of {} files were already in the folder and were skipped",
                skip_paths.len(),
                total
            ));
        }
    }
    (skip_reason, warning)
}

/// Real on-disk size of a produced path: the file's own length, or the
/// recursive sum for a batch folder. Round 4 (item 2): a completed card's
/// size comes from the media file(s) on disk — never from a sidecar and
/// never from a downloader's guess when the disk can be asked.
pub fn disk_size_of(path: &std::path::Path) -> Option<u64> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.is_file() {
        return Some(meta.len());
    }
    if !meta.is_dir() {
        return Some(meta.len());
    }
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                } else if let Ok(m) = entry.metadata() {
                    total += m.len();
                }
            }
        }
    }
    Some(total)
}

pub fn spawn_download(
    app: tauri::AppHandle,
    queue: Arc<tokio::sync::Mutex<DownloadQueue>>,
    item_id: u64,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
    Box::pin(async move {
        let _timer_start = std::time::Instant::now();
        // Portão de concorrência (round 3, P-core): nenhum chamador —
        // atual ou futuro — inicia um download fora do limite nem fora
        // da ordem da fila. Item Queued sem vaga continua Queued e será
        // iniciado por `try_start_next` quando uma vaga abrir.
        let may_start = {
            let mut q = queue.lock().await;
            q.try_mark_active(item_id)
        };
        if !may_start {
            let state = {
                let q = queue.lock().await;
                q.get_state()
            };
            emit_queue_state_from_state(&app, state);
            return;
        }
        let slot = ActiveJobSlot::new(app.clone(), queue.clone(), item_id);
        spawn_download_inner(app, queue, item_id).await;
        slot.disarm();
        tracing::debug!(
            "[perf] spawn_download {} took {:?}",
            item_id,
            _timer_start.elapsed()
        );
    })
}

async fn spawn_download_inner(
    app: tauri::AppHandle,
    queue: Arc<tokio::sync::Mutex<DownloadQueue>>,
    item_id: u64,
) {
    tracing::info!("[queue] download {} started", item_id);
    install_caption_locale_fixed_provider();

    let _ = app.emit(
        "queue-item-progress",
        &QueueItemProgress {
            id: item_id,
            title: "".to_string(),
            platform: "".to_string(),
            percent: None,
            speed_bytes_per_sec: 0.0,
            downloaded_bytes: 0,
            total_bytes: None,
            phase: "preparing".to_string(),
            eta_seconds: None,
            ..Default::default()
        },
    );

    let host_key = {
        let q = queue.lock().await;
        q.items
            .iter()
            .find(|i| i.id == item_id)
            .map(|i| crate::core::host_limiter::host_key_for_url(&i.url))
    };
    let _host_lease = match host_key {
        Some(key) => Some(crate::core::host_limiter::acquire(&key).await),
        None => None,
    };

    let (
        url,
        output_dir,
        download_mode,
        quality,
        format_id,
        referer,
        extra_headers,
        page_url,
        user_agent,
        cancel_token,
        media_info,
        platform_name,
        downloader,
        ytdlp_path,
        from_hotkey,
        cookie_slug,
        custom_ytdlp_args,
        torrent_files,
        argv_override,
    ) = {
        let q = queue.lock().await;
        let item = match q.items.iter().find(|i| i.id == item_id) {
            Some(i) => i,
            None => return,
        };
        (
            item.url.clone(),
            item.output_dir.clone(),
            item.download_mode.clone(),
            item.quality.clone(),
            item.format_id.clone(),
            item.referer.clone(),
            item.extra_headers.clone(),
            item.page_url.clone(),
            item.user_agent.clone(),
            item.cancel_token.clone(),
            item.media_info.clone(),
            item.platform.clone(),
            item.downloader.clone(),
            item.ytdlp_path.clone(),
            item.from_hotkey,
            item.cookie_slug.clone(),
            item.custom_ytdlp_args.clone(),
            item.torrent_files.clone(),
            item.ytdlp_argv_override.clone(),
        )
    };

    {
        let settings = crate::storage::config::load_settings(&app);
        let proxy = settings.proxy.clone();
        crate::core::http_client::init_proxy(proxy.clone());
        let proxy_status = if !proxy.enabled {
            "disabled; system/env proxy honored if set".to_string()
        } else if proxy.host.trim().is_empty() {
            "enabled but host is empty; falling back to system/env proxy".to_string()
        } else {
            format!(
                "enabled; {}://{}:{}",
                proxy.proxy_type, proxy.host, proxy.port
            )
        };
        append_download_log(
            &app,
            item_id,
            format!("[network] proxy setting: {}", proxy_status),
        );
    }

    let info_start = std::time::Instant::now();
    let info = match media_info {
        Some(i) if !i.available_qualities.is_empty() => {
            tracing::info!(
                "[queue] info for {} from cache/pre-fetched in {:?}",
                item_id,
                info_start.elapsed()
            );
            append_download_log(
                &app,
                item_id,
                format!(
                    "[libreget] using cached video info: platform={} title=\"{}\"",
                    platform_name, i.title
                ),
            );
            i
        }
        _ => {
            tracing::debug!(
                "[perf] spawn_download_inner {}: media_info is None, fetching info",
                item_id
            );
            append_download_log(
                &app,
                item_id,
                format!(
                    "[libreget] fetching video info: platform={} url={}",
                    platform_name, url
                ),
            );
            if let Some(slug) = cookie_slug.as_deref() {
                append_download_log(
                    &app,
                    item_id,
                    format!("[cookies] selected managed cookie account: {}", slug),
                );
            }
            let _ = app.emit(
                "queue-item-progress",
                &QueueItemProgress {
                    id: item_id,
                    title: url.clone(),
                    platform: platform_name.clone(),
                    percent: None,
                    speed_bytes_per_sec: 0.0,
                    downloaded_bytes: 0,
                    total_bytes: None,
                    phase: "fetching_info".to_string(),
                    eta_seconds: None,
                    ..Default::default()
                },
            );

            let info_future =
                fetch_and_cache_info(&url, &*downloader, &platform_name, ytdlp_path.as_deref());
            let scoped_info_future = libreget_core::core::log_hook::CURRENT_COOKIE_SLUG.scope(
                cookie_slug.clone(),
                libreget_core::core::log_hook::CURRENT_DOWNLOAD_ID.scope(item_id, info_future),
            );
            let info_timeout_secs = if platform_name == "youtube"
                || url.to_ascii_lowercase().contains("youtube.com")
                || url.to_ascii_lowercase().contains("youtu.be")
            {
                libreget_core::core::ytdlp::YOUTUBE_VIDEO_INFO_TOTAL_TIMEOUT_SECS
            } else if platform_name == "douyin" {
                30
            } else {
                libreget_core::core::ytdlp::DEFAULT_VIDEO_INFO_TOTAL_TIMEOUT_SECS
            };
            let timed_fetch = tokio::time::timeout(
                std::time::Duration::from_secs(info_timeout_secs),
                scoped_info_future,
            );
            // Round 5: the fetch races the item's cancel token, so a
            // cancel that lands while this item is still waiting for an
            // info slot frees it immediately instead of after the fetch.
            let info_result = match race_info_fetch(timed_fetch, cancel_token.clone()).await {
                InfoFetchOutcome::Fetched(r) => r,
                InfoFetchOutcome::Cancelled => {
                    append_download_log(
                        &app,
                        item_id,
                        "[libreget] cancelled while fetching video info",
                    );
                    // Same exit as the starting-phase gate below: the
                    // item stays/lands in Cancelled, state is emitted,
                    // and the freed slot starts the next queued item.
                    let state = {
                        let mut q = queue.lock().await;
                        q.mark_cancelled(item_id);
                        q.get_state()
                    };
                    emit_queue_state_from_state(&app, state);
                    try_start_next(app, queue).await;
                    return;
                }
            };

            match info_result {
                Ok(Ok(i)) => {
                    append_download_log(
                        &app,
                        item_id,
                        format!(
                            "[libreget] video info fetched in {:.1}s: title=\"{}\"",
                            info_start.elapsed().as_secs_f64(),
                            i.title
                        ),
                    );
                    i
                }
                Ok(Err(e)) => {
                    append_download_log(
                        &app,
                        item_id,
                        format!(
                            "[libreget] failed fetching video info after {:.1}s: {}",
                            info_start.elapsed().as_secs_f64(),
                            e
                        ),
                    );
                    let state = {
                        let mut q = queue.lock().await;
                        q.mark_complete(item_id, false, Some(e.to_string()), None, None);
                        q.get_state()
                    };
                    emit_queue_state_from_state(&app, state);
                    try_start_next(app, queue).await;
                    return;
                }
                Err(_) => {
                    tracing::warn!(
                        "[queue] info fetch timed out for {} after {}s",
                        item_id,
                        info_timeout_secs
                    );
                    append_download_log(
                        &app,
                        item_id,
                        format!(
                            "[libreget] video info timed out after {}s",
                            info_timeout_secs
                        ),
                    );
                    let state = {
                        let mut q = queue.lock().await;
                        q.mark_complete(
                            item_id,
                            false,
                            Some("Timed out fetching video info".to_string()),
                            None,
                            None,
                        );
                        q.get_state()
                    };
                    emit_queue_state_from_state(&app, state);
                    try_start_next(app, queue).await;
                    return;
                }
            }
        }
    };
    tracing::info!(
        "[queue] info fetch for {} took {:?}",
        item_id,
        info_start.elapsed()
    );

    let mut info = info;
    if is_generic_title(&info.title) {
        let pokemon = libreget_core::core::pokemon_names::random_pokemon_name();
        info.title = format!("video_{}", pokemon);
    }

    let state = {
        let mut q = queue.lock().await;
        if let Some(item) = q.items.iter_mut().find(|i| i.id == item_id) {
            item.title = info.title.clone();
            item.total_bytes = info.file_size_bytes;
            let fc = if info.media_type == crate::models::media::MediaType::Carousel
                || info.media_type == crate::models::media::MediaType::Playlist
            {
                info.available_qualities.len() as u32
            } else {
                1
            };
            item.file_count = Some(fc);
            item.media_info = Some(info.clone());
            match info.media_type {
                libreget_core::models::media::MediaType::Photo
                | libreget_core::models::media::MediaType::Carousel => {
                    item.kind = Some(QueueKind::Image);
                }
                libreget_core::models::media::MediaType::Audio => {
                    item.kind = Some(QueueKind::Audio);
                }
                libreget_core::models::media::MediaType::Video => {
                    item.kind = Some(QueueKind::Video);
                }
                _ => {}
            }
        }
        q.get_state()
    };
    emit_queue_state_from_state(&app, state);

    // Starting-phase gate: a pause or cancel that landed while the info was
    // being fetched (no process existed to suspend/kill yet) parks or ends
    // the item here, before any download process is spawned.
    let parked_or_cancelled = {
        let q = queue.lock().await;
        let gate = q
            .items
            .iter()
            .find(|i| i.id == item_id)
            .map(|i| i.status.clone());
        matches!(
            gate,
            Some(QueueStatus::Paused) | Some(QueueStatus::Cancelled)
        )
    };
    if parked_or_cancelled {
        try_start_next(app, queue).await;
        return;
    }

    maybe_notify_external_started(&app, &queue, item_id, &info.title).await;

    let _ = app.emit(
        "queue-item-progress",
        &QueueItemProgress {
            id: item_id,
            title: info.title.clone(),
            platform: platform_name.clone(),
            percent: Some(0.5),
            speed_bytes_per_sec: 0.0,
            downloaded_bytes: 0,
            total_bytes: info.file_size_bytes,
            phase: "starting".to_string(),
            eta_seconds: None,
            ..Default::default()
        },
    );

    let settings = config::load_settings(&app);
    let template_platform = if platform_name == "generic" {
        crate::platforms::Platform::from_url(&url)
            .map(|p| p.to_string())
            .unwrap_or_else(|| platform_name.clone())
    } else {
        platform_name.clone()
    };
    let tmpl = settings.download.filename_template_for(&template_platform);
    let mut final_output_dir = std::path::PathBuf::from(&output_dir);
    if settings.download.organize_by_platform {
        final_output_dir = final_output_dir.join(&platform_name);
    }
    let torrent_id_slot = Arc::new(tokio::sync::Mutex::new(None));
    let raw_quality = quality.or_else(|| Some(settings.download.video_quality.clone()));
    let (effective_quality, download_mode) = if raw_quality.as_deref() == Some("audio") {
        (
            Some("best".to_string()),
            download_mode.or_else(|| Some("audio".to_string())),
        )
    } else {
        (raw_quality, download_mode)
    };
    let audio_format = effective_audio_format(
        download_mode.as_deref(),
        audio_format_override(item_id).as_deref(),
        &settings.download.music_audio_format,
    );
    let custom_ytdlp_args = {
        let mut args = custom_ytdlp_args.clone();
        if settings.download.skip_existing {
            let flags = args.get_or_insert_with(Vec::new);
            if !flags.iter().any(|f| f == "--no-overwrites") {
                flags.push("--no-overwrites".to_string());
            }
        }
        args
    };
    let opts = crate::models::media::DownloadOptions {
        quality: effective_quality,
        output_dir: final_output_dir,
        filename_template: Some(tmpl),
        download_subtitles: settings.download.download_subtitles,
        include_auto_subtitles: settings.download.include_auto_subtitles,
        download_mode,
        audio_format,
        format_id,
        referer,
        extra_headers,
        page_url,
        user_agent,
        cancel_token: cancel_token.clone(),
        concurrent_fragments: settings.advanced.concurrent_fragments,
        ytdlp_path,
        torrent_listen_port: Some(settings.advanced.torrent_listen_port),
        torrent_id_slot: Some(torrent_id_slot.clone()),
        custom_ytdlp_args: custom_ytdlp_args.clone(),
        torrent_files: torrent_files.clone(),
        torrent_auto_trackers: settings.advanced.torrent_auto_trackers,
        torrent_upnp: settings.advanced.torrent_upnp,
    };

    let total_bytes = info.file_size_bytes;
    let item_title = info.title.clone();
    let log_title = item_title.clone();
    let item_platform = platform_name.clone();
    let (tx, mut rx) = mpsc::channel::<libreget_core::models::progress::ProgressUpdate>(32);

    let app_progress = app.clone();
    let queue_progress = queue.clone();
    let torrent_id_slot_progress = torrent_id_slot.clone();
    let progress_forwarder = tokio::spawn(async move {
        const STALL_AFTER: std::time::Duration = std::time::Duration::from_secs(6);

        let started = std::time::Instant::now();
        let mut last_bytes: u64 = 0;
        let mut throttle = ProgressThrottle::new(250);
        let mut current_speed: f64 = 0.0;
        // Round 8: percent is Option end-to-end. None = no counted
        // total; the card shows counts + indeterminate bar.
        let mut last_percent: Option<f64> = None;
        let mut last_advance = std::time::Instant::now();
        let mut stalled = false;
        let mut current_stream: Option<StreamInfo> = None;
        let mut current_fragment: Option<(u32, u32)> = None;
        let mut current_phase: Option<String> = None;
        // Speed from real byte advance over real time (EMA), never
        // the raw yt-dlp burst figure.
        let mut speed_tracker = libreget_core::models::progress::SpeedTracker::new();
        let mut started_notify_progress_attempted = false;

        // Phases where no byte advance is expected: never "Stalled".
        fn is_transition_phase(phase: Option<&str>) -> bool {
            matches!(
                phase,
                Some(
                    "merging"
                        | "finalizing"
                        | "postprocessing"
                        | "connecting"
                        | "starting"
                        | "fetching_info"
                        | "embedding_thumbnail"
                        | "embedding_metadata"
                        | "converting"
                )
            )
        }

        loop {
            let update = tokio::select! {
                msg = rx.recv() => match msg {
                    Some(u) => u,
                    None => break,
                },
                _ = tokio::time::sleep(std::time::Duration::from_secs(2)) => {
                    if is_transition_phase(current_phase.as_deref()) {
                        // Merge/finalize/connect: silence is expected.
                        last_advance = std::time::Instant::now();
                    } else if !stalled && last_advance.elapsed() >= STALL_AFTER {
                        stalled = true;
                        current_speed = 0.0;
                        {
                            let mut q = queue_progress.lock().await;
                            let tid = { *torrent_id_slot_progress.lock().await };
                            q.update_progress(
                                item_id, last_percent, 0.0, last_bytes, total_bytes, tid, None,
                            );
                        }
                        let _ = app_progress.emit(
                            "queue-item-progress",
                            &QueueItemProgress {
                                id: item_id,
                                title: item_title.clone(),
                                platform: item_platform.clone(),
                                percent: last_percent,
                                speed_bytes_per_sec: 0.0,
                                downloaded_bytes: last_bytes,
                                total_bytes,
                                phase: "stalled".to_string(),
                                eta_seconds: None,
                                ..Default::default()
                            },
                        );
                    }
                    continue;
                }
            };

            let percent = update.percent;
            if !throttle.should_emit()
                && percent.map(|p| p < 100.0).unwrap_or(true)
                && !update.has_real_metrics()
                && !update.is_structural()
            {
                continue;
            }
            if let Some(s) = update.stream.as_ref() {
                let changed = current_stream
                    .as_ref()
                    .map(|c: &StreamInfo| c.format_id != s.format_id)
                    .unwrap_or(true);
                if changed {
                    current_stream = Some(s.clone());
                    // Stream switch is a phase transition, not a stall.
                    last_advance = std::time::Instant::now();
                    stalled = false;
                }
            }
            if let (Some(i), Some(c)) = (update.fragment_index, update.fragment_count) {
                current_fragment = Some((i, c));
            }
            if update.phase.is_some() {
                current_phase = update.phase.clone();
                last_advance = std::time::Instant::now();
                stalled = false;
            }

            let now = std::time::Instant::now();
            let fragments_outstanding = current_fragment
                .map(|(index, count)| count > 1 && index < count)
                .unwrap_or(false);
            let resolved_total = update.total_bytes.or(total_bytes);

            // Negative sentinels are phase signals, not percents.
            let sentinel_phase = match percent {
                Some(p) if p < -1.5 => Some("connecting"),
                Some(p) if p < -0.5 => Some("starting"),
                _ => None,
            };
            let mut clamped: Option<f64> = match percent {
                Some(p) if p >= 0.0 => Some(p.clamp(0.0, 100.0)),
                _ => None,
            };
            if let Some(p) = clamped {
                let prev = last_percent.unwrap_or(0.0);
                let mut value = p;
                if p < 100.0 || (fragments_outstanding && update.phase.is_none()) {
                    let metric_percent = update.downloaded_bytes.and_then(|downloaded| {
                        resolved_total.filter(|total| *total > 0).map(|total| {
                            (downloaded as f64 / total as f64 * 100.0).clamp(0.0, 100.0)
                        })
                    });
                    if let Some(metric) = metric_percent {
                        // Byte-derived: anti-spike ceiling, but an
                        // honest dip is allowed when the total grows
                        // (audio stream joins bv+ba) — no monotonic
                        // lock pinning a fiction.
                        let metric_ceiling = (metric + 15.0).max(prev);
                        if value > metric_ceiling {
                            value = metric_ceiling;
                        }
                    } else {
                        let max_step = if update.has_real_metrics() { 12.0 } else { 6.0 };
                        let ceiling = (prev + max_step).min(99.0);
                        if value > ceiling {
                            value = ceiling;
                        }
                        if value < prev && update.phase.is_none() {
                            value = prev;
                        }
                    }
                }
                clamped = Some(value);
            }

            let mut downloaded_bytes =
                update
                    .downloaded_bytes
                    .unwrap_or_else(|| match (clamped, resolved_total) {
                        (Some(p), Some(total)) => (p / 100.0 * total as f64) as u64,
                        _ => last_bytes,
                    });
            if downloaded_bytes < last_bytes && percent.map(|p| p < 100.0).unwrap_or(true) {
                downloaded_bytes = last_bytes;
            }

            // Speed: byte delta over time, EMA-smoothed. Raw engine
            // speed_bps is a per-fragment burst figure and is never
            // forwarded as-is when byte counts exist.
            if update.downloaded_bytes.is_some() {
                if let Some(s) =
                    speed_tracker.sample(downloaded_bytes, started.elapsed().as_secs_f64())
                {
                    current_speed = s;
                }
            } else if let Some(raw) = update.speed_bps {
                // No byte counts at all (rare producers): smooth the
                // raw figure the same way instead of forwarding it.
                current_speed = if current_speed > 0.0 {
                    current_speed * 0.7 + raw * 0.3
                } else {
                    raw
                };
            }

            let percent_advanced = match (clamped, last_percent) {
                (Some(p), Some(prev)) => p > prev,
                (Some(_), None) => true,
                _ => false,
            };
            if downloaded_bytes > last_bytes || percent_advanced {
                last_advance = now;
                stalled = false;
            }
            last_bytes = downloaded_bytes;
            if clamped.is_some() {
                last_percent = clamped;
            }

            let stream_phase = match current_stream.as_ref() {
                Some(s) if s.has_video() => "downloading_video",
                Some(s) if s.has_audio() => "downloading_audio",
                _ => "downloading",
            };
            let phase: &str = if let Some(ref custom_phase) = update.phase {
                custom_phase.as_str()
            } else if let Some(sentinel) = sentinel_phase {
                sentinel
            } else {
                match clamped {
                    Some(p) if p > 99.5 && !fragments_outstanding => "finalizing",
                    Some(p) if p > 0.0 => stream_phase,
                    _ if downloaded_bytes > 0 => stream_phase,
                    _ => "starting",
                }
            };
            current_phase = Some(phase.to_string());

            let eta_seconds = if current_speed > 0.0 {
                resolved_total.and_then(|total| {
                    (total > downloaded_bytes)
                        .then(|| ((total - downloaded_bytes) as f64 / current_speed) as u64)
                })
            } else {
                None
            }
            .or(update.eta_seconds);

            {
                let mut q = queue_progress.lock().await;
                let tid = { *torrent_id_slot_progress.lock().await };
                q.update_progress(
                    item_id,
                    clamped,
                    current_speed,
                    downloaded_bytes,
                    resolved_total,
                    tid,
                    eta_seconds,
                );
                q.update_run_state(
                    item_id,
                    Some(phase),
                    update.stream.as_ref(),
                    current_fragment,
                    update.planned_formats.as_ref(),
                );
            }

            let _ = app_progress.emit(
                "queue-item-progress",
                &QueueItemProgress {
                    id: item_id,
                    title: item_title.clone(),
                    platform: item_platform.clone(),
                    percent: clamped,
                    speed_bytes_per_sec: current_speed,
                    downloaded_bytes,
                    total_bytes: resolved_total,
                    phase: phase.to_string(),
                    eta_seconds,
                    stream: current_stream.clone(),
                    fragment_index: current_fragment.map(|f| f.0),
                    fragment_count: current_fragment.map(|f| f.1),
                    planned_formats: update.planned_formats.clone(),
                },
            );

            if !started_notify_progress_attempted
                && (clamped.map(|p| p > 0.0).unwrap_or(false) || downloaded_bytes > 0)
            {
                started_notify_progress_attempted = true;
                maybe_notify_external_started(&app_progress, &queue_progress, item_id, &item_title)
                    .await;
            }
        }
        libreget_core::core::ytdlp::clear_eta(item_id);
    });

    if let Some(ua) = opts.user_agent.clone() {
        libreget_core::core::ytdlp::register_ext_user_agent(url.clone(), ua);
    }
    if let Some(hdrs) = opts.extra_headers.clone() {
        libreget_core::core::ytdlp::register_ext_headers(url.clone(), hdrs);
    }

    let dl_start = std::time::Instant::now();
    append_download_log(
        &app,
        item_id,
        format!(
            "[libreget] starting download: platform={} title=\"{}\" url={}",
            platform_name, log_title, url
        ),
    );
    let dl_future = async {
        tokio::select! {
            r = downloader.download(&info, &opts, tx) => r,
            _ = cancel_token.cancelled() => {
                Err(anyhow::anyhow!("Download cancelado"))
            }
        }
    };
    if let Some(argv) = argv_override.as_ref() {
        append_download_log(
            &app,
            item_id,
            format!(
                "[libreget] running user-edited command ({} args), single attempt",
                argv.len()
            ),
        );
    }
    let result = libreget_core::core::log_hook::CURRENT_ARGV_OVERRIDE
        .scope(
            argv_override.clone(),
            libreget_core::core::log_hook::CURRENT_COOKIE_SLUG.scope(
                cookie_slug.clone(),
                libreget_core::core::log_hook::CURRENT_DOWNLOAD_ID.scope(item_id, dl_future),
            ),
        )
        .await;
    libreget_core::core::ytdlp::clear_ext_user_agent(&url);
    libreget_core::core::ytdlp::clear_ext_headers(&url);
    tracing::info!(
        "[queue] download {} completed in {:?}",
        item_id,
        dl_start.elapsed()
    );

    let _ = progress_forwarder.await;

    let was_paused = {
        let q = queue.lock().await;
        q.items
            .iter()
            .find(|i| i.id == item_id)
            .map(|i| i.status == QueueStatus::Paused)
            .unwrap_or(false)
    };

    if was_paused {
        let state = {
            let q = queue.lock().await;
            q.get_state()
        };
        emit_queue_state_from_state(&app, state);
        try_start_next(app, queue).await;
        return;
    }

    match result {
        Ok(dl) => {
            append_download_log(
                &app,
                item_id,
                format!(
                    "[libreget] download finished: path={} size={} bytes",
                    dl.file_path.to_string_lossy(),
                    dl.file_size_bytes
                ),
            );
            let is_seeding = platform_name == "magnet" && dl.torrent_id.is_some();
            if !is_seeding {
                if let Err(msg) = validate_download_output(&dl.file_path).await {
                    tracing::error!(
                        "[queue] download {} reported success but output is missing or empty: {:?}",
                        item_id,
                        dl.file_path
                    );
                    append_download_log(
                        &app,
                        item_id,
                        format!(
                            "[libreget] download reported success but output missing or empty: {}",
                            dl.file_path.to_string_lossy()
                        ),
                    );
                    let state = {
                        let mut q = queue.lock().await;
                        q.mark_complete(item_id, false, Some(msg), None, None);
                        q.get_state()
                    };
                    emit_queue_state_from_state(&app, state);
                    try_start_next(app, queue).await;
                    return;
                }
            }

            if settings.download.embed_metadata
                && platform_name != "magnet"
                && ffmpeg::is_ffmpeg_available().await
            {
                let metadata = MetadataEmbed {
                    title: Some(info.title.clone()),
                    artist: Some(info.author.clone()),
                    thumbnail_url: info.thumbnail_url.clone(),
                    ..Default::default()
                };
                if let Err(e) = ffmpeg::embed_metadata(
                    &dl.file_path,
                    &metadata,
                    settings.download.embed_thumbnail,
                    shared_http_client(),
                )
                .await
                {
                    tracing::warn!("Metadata embed failed for '{}': {}", info.title, e);
                }
            }

            if settings.download.write_nfo_sidecar
                && !is_seeding
                && crate::core::nfo_sidecar::applies(&info)
            {
                match crate::core::nfo_sidecar::write(&dl.file_path, &info, &url).await {
                    Ok(path) => append_download_log(
                        &app,
                        item_id,
                        format!("[libreget] wrote NFO sidecar: {}", path.to_string_lossy()),
                    ),
                    Err(e) => tracing::warn!("NFO sidecar failed for '{}': {}", info.title, e),
                }
            }

            if from_hotkey && settings.download.copy_to_clipboard_on_hotkey {
                #[cfg(not(target_os = "android"))]
                {
                    match crate::core::clipboard::copy_file_to_clipboard(&dl.file_path).await {
                        Ok(()) => {
                            let _ = app.emit(
                                "file-copied-to-clipboard",
                                serde_json::json!({
                                    "path": dl.file_path.to_string_lossy(),
                                }),
                            );
                        }
                        Err(e) => {
                            tracing::warn!("[clipboard] failed to copy file: {}", e);
                        }
                    }
                }
            }

            // Round 4 (items 2 + 12): classify the outcome from the
            // item's own engine log before completing it — an
            // already-downloaded skip gets its plain reason and the REAL
            // on-disk size of the media file; a subtitle-only failure
            // becomes a warning on a successful card, never an error.
            let entry_count = {
                let q = queue.lock().await;
                q.items
                    .iter()
                    .find(|i| i.id == item_id)
                    .and_then(|i| i.file_count)
            };
            let log_lines = crate::core::download_log::get(item_id);
            let (skip_reason, warning) =
                classify_completion(&log_lines, &dl.file_path, entry_count);
            // For an honest skip the downloader's reported size is not
            // trusted (it has pointed at sidecars before): the size is
            // the media file's real size on disk. Fresh downloads keep
            // the downloader's figure, which the disk check only backs
            // up when the file cannot be measured.
            let real_size = if skip_reason.is_some() {
                disk_size_of(&dl.file_path).unwrap_or(dl.file_size_bytes)
            } else {
                dl.file_size_bytes
            };
            if skip_reason.is_some() {
                append_download_log(
                    &app,
                    item_id,
                    format!("[libreget] {}", skip_reason.clone().unwrap_or_default()),
                );
            }
            let state = {
                let mut q = queue.lock().await;
                if platform_name == "magnet" && dl.torrent_id.is_some() {
                    q.mark_seeding(
                        item_id,
                        Some(dl.file_path.to_string_lossy().to_string()),
                        Some(real_size),
                        dl.torrent_id,
                    );
                } else {
                    q.set_outcome_notes(item_id, skip_reason, warning);
                    q.mark_complete(
                        item_id,
                        true,
                        None,
                        Some(dl.file_path.to_string_lossy().to_string()),
                        Some(real_size),
                    );
                }
                q.get_state()
            };
            emit_queue_state_from_state(&app, state);
        }
        Err(e) => {
            let raw_err = e.to_string();
            append_download_log(
                &app,
                item_id,
                format!("[libreget] download failed: {}", raw_err),
            );
            let (category, hint) = libreget_core::core::errors::classify_download_error(&raw_err);
            let user_msg = if category != "unknown" {
                format!("{} ({})", hint, raw_err)
            } else {
                raw_err.clone()
            };
            tracing::error!(
                "Download error '{}' [{}]: {}",
                platform_name,
                category,
                raw_err
            );

            // User cancel is terminal: the downloader surfaces the kill as
            // a generic error ("Download cancelado" from the yt-dlp select,
            // or a killed-process message). If the cancel token fired or
            // the item is already Cancelled, that error must NOT flow into
            // auto-retry or overwrite the state as a failure.
            let was_cancelled = {
                let mut q = queue.lock().await;
                if q.is_cancelled(item_id) {
                    q.mark_cancelled(item_id);
                    true
                } else {
                    false
                }
            };
            if was_cancelled {
                let state = {
                    let q = queue.lock().await;
                    q.get_state()
                };
                emit_queue_state_from_state(&app, state);
                try_start_next(app, queue).await;
                return;
            }

            let retry_decision = {
                let mut q = queue.lock().await;
                match q.items.iter_mut().find(|i| i.id == item_id) {
                    // Paused/cancelled/finished while the error was in
                    // flight: never auto-retry a non-active item.
                    Some(item) if item.status != QueueStatus::Active => None,
                    Some(item) => {
                        if item.downloaded_bytes > 5 * 1024 * 1024 {
                            item.retry_count = 0;
                        }
                        let retryable = is_retryable_category(category);
                        let attempt = item.retry_count;
                        let max = item.max_retries;
                        if retryable && attempt < max {
                            item.retry_count = attempt + 1;
                            Some((attempt + 1, max))
                        } else {
                            None
                        }
                    }
                    None => None,
                }
            };

            if let Some((next_attempt, max)) = retry_decision {
                let delay_secs = (1u64 << (next_attempt - 1).min(5)).min(30);
                tracing::warn!(
                    "[queue] retry {}/{} for {} in {}s (category={})",
                    next_attempt,
                    max,
                    item_id,
                    delay_secs,
                    category
                );
                let state = {
                    let mut q = queue.lock().await;
                    if let Some(item) = q.items.iter_mut().find(|i| i.id == item_id) {
                        item.status = QueueStatus::Queued;
                        item.cancel_token = CancellationToken::new();
                        item.percent = None;
                        item.speed_bytes_per_sec = 0.0;
                        item.downloaded_bytes = 0;
                    }
                    q.get_state()
                };
                emit_queue_state_from_state(&app, state);
                let app_for_retry = app.clone();
                let queue_for_retry = queue.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_secs(delay_secs)).await;
                    try_start_next(app_for_retry, queue_for_retry).await;
                });
                return;
            }

            let state = {
                let mut q = queue.lock().await;
                q.mark_complete(item_id, false, Some(user_msg), None, None);
                q.get_state()
            };
            emit_queue_state_from_state(&app, state);
        }
    }

    try_start_next(app, queue).await;
}

fn is_retryable_category(category: &str) -> bool {
    matches!(category, "unknown" | "rate_limited")
}

const OUTPUT_MISSING_ERROR: &str = "Download reported success but the file is missing or empty. Check disk space and antivirus exclusions, then retry.";

async fn validate_download_output(path: &std::path::Path) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err(OUTPUT_MISSING_ERROR.to_string());
    }
    let meta = match tokio::fs::metadata(path).await {
        Ok(m) => m,
        Err(_) => return Err(OUTPUT_MISSING_ERROR.to_string()),
    };
    if meta.is_dir() {
        let mut entries = match tokio::fs::read_dir(path).await {
            Ok(e) => e,
            Err(_) => return Err(OUTPUT_MISSING_ERROR.to_string()),
        };
        match entries.next_entry().await {
            Ok(Some(_)) => Ok(()),
            _ => Err(OUTPUT_MISSING_ERROR.to_string()),
        }
    } else if meta.len() > 0 {
        Ok(())
    } else {
        Err(OUTPUT_MISSING_ERROR.to_string())
    }
}

/// Outcome of racing the starting-phase info fetch against the item's
/// cancel token (round 5). Before this, the fetch only observed its
/// timeout: a cancelled item kept waiting for a yt-dlp info slot (the
/// estimator's background fetches included) and only stopped at the
/// starting-phase gate after the fetch finished.
enum InfoFetchOutcome<T> {
    Fetched(T),
    Cancelled,
}

/// Race `fut` against `token` being cancelled. `biased` polling checks
/// the token first, so a cancel that fired before (or while) the future
/// completes always wins — the fetch result is dropped, never used.
async fn race_info_fetch<F>(fut: F, token: CancellationToken) -> InfoFetchOutcome<F::Output>
where
    F: std::future::Future,
{
    tokio::select! {
        biased;
        _ = token.cancelled() => InfoFetchOutcome::Cancelled,
        out = fut => InfoFetchOutcome::Fetched(out),
    }
}

async fn fetch_and_cache_info(
    url: &str,
    downloader: &dyn PlatformDownloader,
    platform: &str,
    ytdlp_path: Option<&std::path::Path>,
) -> anyhow::Result<MediaInfo> {
    {
        let cache = info_cache().lock().await;
        if let Some(entry) = cache.get(url) {
            if entry.cached_at.elapsed() < INFO_CACHE_TTL {
                tracing::debug!("[perf] fetch_and_cache_info: cache hit for {}", platform);
                return Ok(entry.info.clone());
            }
        }
    }

    let url_lock = {
        let mut map = in_flight_map().lock().await;
        map.entry(url.to_string())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    };
    let _guard = url_lock.lock().await;

    {
        let cache = info_cache().lock().await;
        if let Some(entry) = cache.get(url) {
            if entry.cached_at.elapsed() < INFO_CACHE_TTL {
                tracing::debug!(
                    "[perf] fetch_and_cache_info: dedup cache hit for {}",
                    platform
                );
                return Ok(entry.info.clone());
            }
        }
    }

    tracing::debug!("[perf] fetch_and_cache_info: fetching for {}", platform);
    let info = if let Some(ytdlp) = ytdlp_path {
        match platform {
            "youtube" => {
                libreget_core::platforms::YouTubeDownloader::fetch_with_ytdlp(url, ytdlp).await?
            }
            "generic" => {
                if crate::platforms::generic_ytdlp::is_direct_media_url(url).is_some() {
                    downloader.get_media_info(url).await?
                } else {
                    let json = crate::core::ytdlp::get_video_info(ytdlp, url, &[]).await?;
                    crate::platforms::generic_ytdlp::GenericYtdlpDownloader::parse_video_info(
                        &json,
                    )?
                }
            }
            _ => downloader.get_media_info(url).await?,
        }
    } else {
        downloader.get_media_info(url).await?
    };

    let mut cache = info_cache().lock().await;
    cache.insert(
        url.to_string(),
        CachedInfo {
            info: info.clone(),
            cached_at: std::time::Instant::now(),
        },
    );
    if cache.len() > 50 {
        cache.retain(|_, v| v.cached_at.elapsed() < INFO_CACHE_TTL);
    }
    Ok(info)
}

pub async fn try_get_cached_info(url: &str) -> Option<MediaInfo> {
    let cache = info_cache().lock().await;
    cache
        .get(url)
        .filter(|entry| entry.cached_at.elapsed() < INFO_CACHE_TTL)
        .map(|entry| entry.info.clone())
}

pub async fn prefetch_info(
    url: &str,
    downloader: &dyn PlatformDownloader,
    platform: &str,
    ytdlp_path: Option<&std::path::Path>,
) {
    prefetch_info_with_emit(url, downloader, platform, ytdlp_path, None).await;
}

/// Pré-buscas de info ao mesmo tempo. Cada uma é um yt-dlp inteiro; colar
/// uma lista de URLs disparava uma por linha e a tempestade de bootstrap
/// (B1) derrubava o download que já estava rodando. Duas por vez; o resto
/// espera na fila e ainda cabe no timeout, ou cai fora sem prejuízo — o
/// download busca a info de novo quando começa.
fn prefetch_slots() -> &'static tokio::sync::Semaphore {
    static SLOTS: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    SLOTS.get_or_init(|| tokio::sync::Semaphore::new(2))
}

pub async fn prefetch_info_with_emit(
    url: &str,
    downloader: &dyn PlatformDownloader,
    platform: &str,
    ytdlp_path: Option<&std::path::Path>,
    app: Option<tauri::AppHandle>,
) {
    let _timer_start = std::time::Instant::now();
    tracing::debug!("[perf] prefetch_info: started");
    let _slot = match tokio::time::timeout(
        std::time::Duration::from_secs(20),
        prefetch_slots().acquire(),
    )
    .await
    {
        Ok(Ok(permit)) => permit,
        _ => {
            tracing::debug!("[perf] prefetch_info: skipped, too many prefetches in flight");
            return;
        }
    };
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        fetch_and_cache_info(url, downloader, platform, ytdlp_path),
    )
    .await;
    match result {
        Ok(Ok(info)) => {
            tracing::debug!(
                "[perf] prefetch_info: completed in {:?} — {}",
                _timer_start.elapsed(),
                info.title
            );
            if let Some(app) = app {
                let preview = MediaPreviewEvent {
                    url: url.to_string(),
                    title: info.title.clone(),
                    author: info.author.clone(),
                    thumbnail_url: info.thumbnail_url.clone(),
                    duration_seconds: info.duration_seconds,
                };
                let _ = app.emit("media-info-preview", preview);
            }
        }
        Ok(Err(e)) => tracing::warn!(
            "[perf] prefetch_info: failed in {:?} — {}",
            _timer_start.elapsed(),
            e
        ),
        Err(_) => tracing::warn!(
            "[perf] prefetch_info: timed out after {:?}",
            _timer_start.elapsed()
        ),
    }
}

pub async fn try_start_next(app: tauri::AppHandle, queue: Arc<tokio::sync::Mutex<DownloadQueue>>) {
    let _timer_start = std::time::Instant::now();
    let (next_ids, stagger, state_to_emit) = {
        let mut q = queue.lock().await;
        let ids = q.next_queued_ids();
        for nid in &ids {
            q.mark_active(*nid);
        }
        let state = if !ids.is_empty() {
            Some(q.get_state())
        } else {
            None
        };
        (ids, q.stagger_delay_ms, state)
    };

    if let Some(state) = state_to_emit {
        emit_queue_state_from_state(&app, state);
    }

    let batch_size = next_ids.len();
    for (i, nid) in next_ids.into_iter().enumerate() {
        let _ = app.emit(
            "queue-item-progress",
            &QueueItemProgress {
                id: nid,
                title: String::new(),
                platform: String::new(),
                percent: None,
                speed_bytes_per_sec: 0.0,
                downloaded_bytes: 0,
                total_bytes: None,
                phase: "queued_starting".to_string(),
                eta_seconds: None,
                ..Default::default()
            },
        );

        if i > 0 {
            let item_platform = {
                let q = queue.lock().await;
                q.items
                    .iter()
                    .find(|item| item.id == nid)
                    .map(|item| item.platform.clone())
            };
            let delay_ms = if item_platform.as_deref() == Some("youtube") {
                2000
            } else if batch_size > 3 {
                stagger.max(1000)
            } else {
                stagger
            };
            if delay_ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            }
        }
        let app_c = app.clone();
        let queue_c = queue.clone();
        tokio::spawn(async move {
            spawn_download(app_c, queue_c, nid).await;
        });
    }
    tracing::debug!("[perf] try_start_next took {:?}", _timer_start.elapsed());
}

// Periodic tick so a future-scheduled download still starts when its time
// arrives even if the queue is otherwise idle, and so a download with a
// stop time is cancelled when that time passes.
pub fn start_scheduler(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(15)).await;
        loop {
            let state = app.state::<crate::AppState>();
            let queue = state.download_queue.clone();
            let (has_due, stopped_any) = {
                let q = queue.lock().await;
                let now = now_ms();
                let mut stopped = false;
                for item in &q.items {
                    if item.status == QueueStatus::Active {
                        if let Some(stop) = item.stop_at_ms {
                            if now >= stop {
                                item.cancel_token.cancel();
                                stopped = true;
                            }
                        }
                    }
                }
                let due = q.items.iter().any(|i| {
                    i.status == QueueStatus::Queued
                        && i.scheduled_at_ms.map(|t| now >= t).unwrap_or(false)
                });
                (due, stopped)
            };
            if has_due || stopped_any {
                try_start_next(app.clone(), queue.clone()).await;
            }
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
        }
    });
}

fn is_generic_title(title: &str) -> bool {
    let t = title.to_lowercase();
    let t = t.trim();
    t.is_empty()
        || t == "video"
        || t == "media"
        || t == "untitled"
        || t == "unknown"
        || t.starts_with("video [video]")
        || t.starts_with("media [media]")
}

#[cfg(test)]
mod kind_tests {
    use super::{can_finish_active_item, kind_from_platform, QueueKind, QueueStatus};

    #[test]
    fn only_active_items_can_finish() {
        assert!(can_finish_active_item(&QueueStatus::Active));
        assert!(!can_finish_active_item(&QueueStatus::Queued));
        assert!(!can_finish_active_item(&QueueStatus::Paused));
        assert!(!can_finish_active_item(&QueueStatus::Error {
            message: "Cancelled".to_string(),
            retryable: false,
        }));
    }

    #[test]
    fn youtube_and_video_platforms_map_to_video() {
        assert_eq!(kind_from_platform("youtube"), QueueKind::Video);
        assert_eq!(kind_from_platform("vimeo"), QueueKind::Video);
        assert_eq!(kind_from_platform("twitch"), QueueKind::Video);
        assert_eq!(kind_from_platform("bilibili"), QueueKind::Video);
        assert_eq!(kind_from_platform("tiktok"), QueueKind::Video);
        assert_eq!(kind_from_platform("instagram"), QueueKind::Video);
        assert_eq!(kind_from_platform("reddit"), QueueKind::Video);
        assert_eq!(kind_from_platform("bluesky"), QueueKind::Video);
        assert_eq!(kind_from_platform("generic_ytdlp"), QueueKind::Video);
    }

    #[test]
    fn audio_platforms() {
        assert_eq!(kind_from_platform("soundcloud"), QueueKind::Audio);
        assert_eq!(kind_from_platform("spotify"), QueueKind::Audio);
    }

    #[test]
    fn pinterest_is_image() {
        assert_eq!(kind_from_platform("pinterest"), QueueKind::Image);
    }

    #[test]
    fn pdf_kind() {
        assert_eq!(kind_from_platform("pdf"), QueueKind::Pdf);
    }

    #[test]
    fn book_platforms() {
        assert_eq!(kind_from_platform("annas_archive"), QueueKind::Book);
        assert_eq!(kind_from_platform("libgen"), QueueKind::Book);
        assert_eq!(kind_from_platform("gutendex"), QueueKind::Book);
        assert_eq!(kind_from_platform("book"), QueueKind::Book);
    }

    #[test]
    fn webpage_kind() {
        assert_eq!(kind_from_platform("webpage"), QueueKind::Webpage);
        assert_eq!(kind_from_platform("embed"), QueueKind::Webpage);
    }

    #[test]
    fn telegram_kind() {
        assert_eq!(kind_from_platform("telegram"), QueueKind::TelegramMedia);
        assert_eq!(
            kind_from_platform("telegram_media"),
            QueueKind::TelegramMedia
        );
    }

    #[test]
    fn course_lesson_kind() {
        assert_eq!(kind_from_platform("courses"), QueueKind::CourseLesson);
        assert_eq!(kind_from_platform("course_lesson"), QueueKind::CourseLesson);
    }

    #[test]
    fn generic_for_torrents_and_p2p() {
        assert_eq!(kind_from_platform("magnet"), QueueKind::Generic);
        assert_eq!(kind_from_platform("p2p"), QueueKind::Generic);
        assert_eq!(kind_from_platform("torrent"), QueueKind::Generic);
    }

    #[test]
    fn unknown_platform_falls_back_to_generic() {
        assert_eq!(kind_from_platform(""), QueueKind::Generic);
        assert_eq!(kind_from_platform("totally-unknown"), QueueKind::Generic);
        assert_eq!(kind_from_platform("xyz123"), QueueKind::Generic);
    }

    #[test]
    fn case_insensitive() {
        assert_eq!(kind_from_platform("YouTube"), QueueKind::Video);
        assert_eq!(kind_from_platform("TELEGRAM"), QueueKind::TelegramMedia);
    }
}

#[cfg(test)]
mod id_tests {
    use super::DownloadQueue;

    // Regressao do lote: duas chamadas seguidas dentro do mesmo milissegundo
    // pediam o mesmo `preferred` e recebiam o mesmo id, porque a fila ainda
    // estava vazia nas duas consultas. O id precisa avancar mesmo assim.
    #[test]
    fn ids_never_repeat_for_the_same_preferred_value() {
        let mut q = DownloadQueue::new(3);
        let a = q.next_available_id(1_700_000_000_000);
        let b = q.next_available_id(1_700_000_000_000);
        let c = q.next_available_id(1_700_000_000_000);
        assert_eq!(a, 1_700_000_000_000);
        assert_eq!(b, a + 1);
        assert_eq!(c, b + 1);
    }

    #[test]
    fn a_later_timestamp_still_wins() {
        let mut q = DownloadQueue::new(3);
        let a = q.next_available_id(1_700_000_000_000);
        let b = q.next_available_id(1_700_000_005_000);
        assert_eq!(a, 1_700_000_000_000);
        assert_eq!(b, 1_700_000_005_000);
    }
}

#[cfg(test)]
mod fork_round2_tests {
    use super::{ClearScope, DownloadQueue, QueueItem, QueueStatus};
    use std::sync::Arc;
    use tokio_util::sync::CancellationToken;

    fn item(id: u64, status: QueueStatus) -> QueueItem {
        QueueItem {
            id,
            url: format!("https://example.test/v{}", id),
            platform: "youtube".to_string(),
            title: format!("Video {}", id),
            status,
            cancel_token: CancellationToken::new(),
            output_dir: "/tmp".to_string(),
            download_mode: None,
            quality: None,
            format_id: None,
            referer: None,
            extra_headers: None,
            page_url: None,
            user_agent: None,
            percent: None,
            speed_bytes_per_sec: 0.0,
            downloaded_bytes: 0,
            total_bytes: None,
            file_path: None,
            file_size_bytes: None,
            file_count: None,
            media_info: None,
            downloader: Arc::new(crate::platforms::noop::NoopDownloader::new()),
            ytdlp_path: None,
            from_hotkey: false,
            torrent_id: None,
            kind: None,
            external: true,
            thumbnail_url_override: None,
            retry_count: 0,
            max_retries: 3,
            resume_state: None,
            concurrent_segments: None,
            segment_size_bytes: None,
            eta_seconds: None,
            cookie_slug: None,
            custom_ytdlp_args: None,
            torrent_files: None,
            scheduled_at_ms: None,
            stop_at_ms: None,
            phase: None,
            current_stream: None,
            streams_done: Vec::new(),
            planned_formats: None,
            fragment_index: None,
            fragment_count: None,
            started_at_ms: None,
            ytdlp_argv_override: None,
            skip_reason: None,
            warning: None,
            origin_label: None,
        }
    }

    fn queue_with(statuses: Vec<QueueStatus>) -> DownloadQueue {
        let mut q = DownloadQueue::new(3);
        for (i, s) in statuses.into_iter().enumerate() {
            q.items.push(item(9_100_000 + i as u64, s));
        }
        q
    }

    #[test]
    fn user_cancel_is_terminal_cancelled_not_error() {
        let mut q = queue_with(vec![QueueStatus::Active]);
        let id = q.items[0].id;
        let (cancelled, _) = q.cancel(id);
        assert!(cancelled);
        assert_eq!(q.items[0].status, QueueStatus::Cancelled);
        // Not an Error, so the error auto-retry path has nothing to pick
        // up, and it is not queued/active either.
        assert!(q.next_queued_ids().is_empty());
        assert_eq!(q.active_count(), 0);
    }

    #[test]
    fn cancelled_item_cannot_be_completed_by_killed_process_error() {
        // The downloader returns Err("Download cancelado") after the kill;
        // the pipeline calls mark_complete, which must not overwrite the
        // Cancelled state (mark_complete only finishes Active items).
        let mut q = queue_with(vec![QueueStatus::Active]);
        let id = q.items[0].id;
        q.cancel(id);
        q.mark_complete(
            id,
            false,
            Some("[libreget] download failed: Download cancelado".to_string()),
            None,
            None,
        );
        assert_eq!(q.items[0].status, QueueStatus::Cancelled);
        // mark_cancelled on an already-cancelled item is a no-op success
        // path for the pipeline guard: is_cancelled reports it.
        assert!(q.is_cancelled(id));
    }

    #[test]
    fn removed_item_is_tombstoned_and_never_reemitted() {
        let mut q = queue_with(vec![QueueStatus::Complete { success: true }]);
        let id = q.items[0].id;
        assert!(q.remove(id).is_some());
        assert!(q.get_state().iter().all(|i| i.id != id));
        // Even if the item somehow lands back in the internal list (e.g. a
        // stale history row), the tombstone keeps it out of emitted state.
        q.items
            .push(item(id, QueueStatus::Complete { success: true }));
        assert!(q.get_state().iter().all(|i| i.id != id));
    }

    #[test]
    fn get_state_never_emits_duplicate_ids() {
        let mut q = queue_with(vec![QueueStatus::Queued]);
        let dup = item(q.items[0].id, QueueStatus::Queued);
        q.items.push(dup);
        let state = q.get_state();
        assert_eq!(state.len(), 1);
    }

    #[test]
    fn clear_finished_scopes_remove_only_matching_and_count() {
        let mut q = queue_with(vec![
            QueueStatus::Complete { success: true },
            QueueStatus::Error {
                message: "boom".to_string(),
                retryable: true,
            },
            QueueStatus::Cancelled,
            QueueStatus::Active,
        ]);
        // completed: only Complete
        assert_eq!(q.clear_finished(ClearScope::Completed), 1);
        assert_eq!(q.items.len(), 3);
        // failed: only Error (Cancelled is NOT failed)
        assert_eq!(q.clear_finished(ClearScope::Failed), 1);
        assert_eq!(q.items.len(), 2);
        assert!(q.items.iter().any(|i| i.status == QueueStatus::Cancelled));
        // all: Cancelled counts as finished here; Active survives.
        assert_eq!(q.clear_finished(ClearScope::All), 1);
        assert_eq!(q.items.len(), 1);
        assert_eq!(q.items[0].status, QueueStatus::Active);
        assert!(q
            .get_state()
            .iter()
            .all(|i| i.status == QueueStatus::Active));
    }

    #[test]
    fn clear_scope_parse_rejects_garbage() {
        assert_eq!(
            ClearScope::parse("completed").unwrap(),
            ClearScope::Completed
        );
        assert_eq!(ClearScope::parse("failed").unwrap(), ClearScope::Failed);
        assert_eq!(ClearScope::parse("all").unwrap(), ClearScope::All);
        assert!(ClearScope::parse("everything-else").is_err());
    }

    #[test]
    fn pause_during_starting_phase_parks_item_as_paused() {
        // Active but no yt-dlp process registered (metadata fetch / spawn
        // phase): pause_download_process has nothing to suspend, yet the
        // pause must still be recorded immediately as Paused.
        let mut q = queue_with(vec![QueueStatus::Active]);
        let id = q.items[0].id;
        assert!(q.pause(id), "pause in starting phase must succeed");
        assert_eq!(q.items[0].status, QueueStatus::Paused);
        // Paused items are never picked up by the starter.
        assert!(q.next_queued_ids().is_empty());
        // Resume with no live process re-queues it for a clean restart.
        assert!(q.resume(id));
        assert_eq!(q.items[0].status, QueueStatus::Queued);
        assert_eq!(q.next_queued_ids(), vec![id]);
    }

    #[test]
    fn pause_all_uses_same_starting_phase_behaviour() {
        let mut q = queue_with(vec![QueueStatus::Active, QueueStatus::Active]);
        let paused = q.pause_all();
        assert_eq!(paused.len(), 2);
        assert!(q.items.iter().all(|i| i.status == QueueStatus::Paused));
    }
}

#[cfg(test)]
mod fork_round3_tests {
    use super::{
        effective_audio_format, set_audio_format_override, should_notify_started, DownloadQueue,
        QueueItem, QueueStatus,
    };
    use std::sync::Arc;
    use tokio_util::sync::CancellationToken;

    fn item(id: u64, status: QueueStatus) -> QueueItem {
        QueueItem {
            id,
            url: format!("https://example.test/v{}", id),
            platform: "youtube".to_string(),
            title: format!("Video {}", id),
            status,
            cancel_token: CancellationToken::new(),
            output_dir: "/tmp".to_string(),
            download_mode: None,
            quality: None,
            format_id: None,
            referer: None,
            extra_headers: None,
            page_url: None,
            user_agent: None,
            percent: None,
            speed_bytes_per_sec: 0.0,
            downloaded_bytes: 0,
            total_bytes: None,
            file_path: None,
            file_size_bytes: None,
            file_count: None,
            media_info: None,
            downloader: Arc::new(crate::platforms::noop::NoopDownloader::new()),
            ytdlp_path: None,
            from_hotkey: false,
            torrent_id: None,
            kind: None,
            external: false,
            thumbnail_url_override: None,
            retry_count: 0,
            max_retries: 3,
            resume_state: None,
            concurrent_segments: None,
            segment_size_bytes: None,
            eta_seconds: None,
            cookie_slug: None,
            custom_ytdlp_args: None,
            torrent_files: None,
            scheduled_at_ms: None,
            stop_at_ms: None,
            phase: None,
            current_stream: None,
            streams_done: Vec::new(),
            planned_formats: None,
            fragment_index: None,
            fragment_count: None,
            started_at_ms: None,
            ytdlp_argv_override: None,
            skip_reason: None,
            warning: None,
            origin_label: None,
        }
    }

    fn enqueue(q: &mut DownloadQueue, id: u64, url: &str, mode: Option<&str>) {
        q.enqueue(
            id,
            url.to_string(),
            "youtube".to_string(),
            format!("Video {}", id),
            "/tmp".to_string(),
            mode.map(str::to_string),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Arc::new(crate::platforms::noop::NoopDownloader::new()),
            None,
            false,
            None,
            None,
            None,
            None,
            None,
            None,
        );
    }

    #[test]
    fn concurrency_limit_binds_and_starts_in_order() {
        // P-core: limit 2, 5 enqueued — exactly 2 active, 3 queued, in
        // arrival order; freeing a slot starts the next in order.
        let mut q = DownloadQueue::new(2);
        for i in 0..5u64 {
            q.items.push(item(9_200_000 + i, QueueStatus::Queued));
        }
        let ids: Vec<u64> = q.items.iter().map(|i| i.id).collect();

        assert_eq!(q.next_queued_ids(), vec![ids[0], ids[1]]);
        assert!(q.try_mark_active(ids[0]));
        assert!(q.try_mark_active(ids[1]));
        assert_eq!(q.active_count(), 2);
        // Beyond the limit: stays Queued, gate refuses.
        assert!(!q.try_mark_active(ids[2]));
        assert_eq!(q.items[2].status, QueueStatus::Queued);
        assert!(q.next_queued_ids().is_empty());
        let queued: Vec<u64> = q
            .items
            .iter()
            .filter(|i| i.status == QueueStatus::Queued)
            .map(|i| i.id)
            .collect();
        assert_eq!(queued, vec![ids[2], ids[3], ids[4]]);

        // Freeing a slot starts the NEXT in order, not a later one.
        q.mark_complete(ids[0], true, None, None, None);
        assert_eq!(q.next_queued_ids(), vec![ids[2]]);
        assert!(q.try_mark_active(ids[2]));
        assert_eq!(q.active_count(), 2);
        assert!(!q.try_mark_active(ids[4]), "fora da ordem nao inicia");
    }

    #[test]
    fn spawn_gate_refuses_paused_and_unknown_items() {
        let mut q = DownloadQueue::new(2);
        q.items.push(item(9_210_000, QueueStatus::Paused));
        assert!(!q.try_mark_active(9_210_000));
        assert!(!q.try_mark_active(9_219_999), "id inexistente nao inicia");
        assert_eq!(q.items[0].status, QueueStatus::Paused);
    }

    #[test]
    fn reorder_changes_who_starts_next() {
        // Pause/remove/reorder of not-yet-started items: reorder exists
        // and the gate follows the new order.
        let mut q = DownloadQueue::new(1);
        for i in 0..3u64 {
            q.items.push(item(9_220_000 + i, QueueStatus::Queued));
        }
        let ids: Vec<u64> = q.items.iter().map(|i| i.id).collect();
        assert!(q.reorder(vec![ids[2], ids[1], ids[0]]));
        assert_eq!(q.next_queued_ids(), vec![ids[2]]);
        // Removing a queued item drops it from the order entirely.
        assert!(q.remove(ids[2]).is_some());
        assert_eq!(q.next_queued_ids(), vec![ids[1]]);
    }

    #[test]
    fn dedupe_key_includes_download_mode() {
        // Home item E ("Download both"): same URL, video then audio —
        // both halves must be admitted; a true duplicate (same URL +
        // same mode) is still refused.
        let mut q = DownloadQueue::new(2);
        let url = "https://example.test/watch?v=both";
        enqueue(&mut q, 9_230_001, url, None);
        assert_eq!(q.items.len(), 1);
        assert!(q.has_url_with_mode(url, None));
        assert!(!q.has_url_with_mode(url, Some("audio")));

        enqueue(&mut q, 9_230_002, url, Some("audio"));
        assert_eq!(q.items.len(), 2, "a metade audio nao e duplicado");
        assert!(q.has_url_with_mode(url, Some("audio")));

        // True duplicates are still refused by enqueue's own guard.
        enqueue(&mut q, 9_230_003, url, Some("audio"));
        enqueue(&mut q, 9_230_004, url, None);
        assert_eq!(q.items.len(), 2);
        // The conservative any-mode check still sees the URL.
        assert!(q.has_url(url));
    }

    #[test]
    fn audio_format_override_wins_over_setting() {
        // Home item 2: per-download format beats the global setting, and
        // only exists in audio mode.
        assert_eq!(
            effective_audio_format(Some("audio"), Some("opus"), "m4a"),
            Some("opus".to_string())
        );
        assert_eq!(
            effective_audio_format(Some("audio"), None, "m4a"),
            Some("m4a".to_string())
        );
        assert_eq!(
            effective_audio_format(Some("audio"), Some("  "), "mp3"),
            Some("mp3".to_string()),
            "override vazio cai para a setting"
        );
        assert_eq!(effective_audio_format(None, Some("opus"), "m4a"), None);
        assert_eq!(
            effective_audio_format(Some("mute"), Some("opus"), "m4a"),
            None
        );

        // The side map round-trips and clears.
        let id = 9_240_001u64;
        set_audio_format_override(id, Some("aac".to_string()));
        assert_eq!(super::audio_format_override(id), Some("aac".to_string()));
        set_audio_format_override(id, None);
        assert_eq!(super::audio_format_override(id), None);
    }

    #[test]
    fn started_notification_only_for_external_unfocused_once() {
        // F: external origin + window not focused + not yet notified.
        assert!(should_notify_started(true, false, false));
        assert!(
            !should_notify_started(false, false, false),
            "origem interna"
        );
        assert!(!should_notify_started(true, true, false), "janela em foco");
        assert!(!should_notify_started(true, false, true), "ja notificado");
    }

    // ── Round 4 ─────────────────────────────────────────────────────────

    #[test]
    fn completion_classification_marks_honest_skip_and_subtitle_warning() {
        // Item 2: the FIXED3 case — yt-dlp skipped the target, only the
        // subtitle was rewritten. The log's skip line names the media
        // file; classification must call it a skip, in plain words.
        let log = vec![
            "[info] Downloading 1 format(s): 313+140".to_string(),
            "[download] /dl/YT - Rick Astley [2160p VP9].mp4 has already been downloaded"
                .to_string(),
        ];
        let produced = std::path::Path::new("/dl/YT - Rick Astley [2160p VP9].mp4");
        let (skip, warn) = super::classify_completion(&log, produced, Some(1));
        assert_eq!(
            skip.as_deref(),
            Some("Already downloaded — this exact file is already in the folder")
        );
        assert!(warn.is_none());
        // A fresh download classifies as neither.
        let (skip, warn) = super::classify_completion(
            &["[download] Destination: /dl/x.mp4".to_string()],
            std::path::Path::new("/dl/x.mp4"),
            Some(1),
        );
        assert!(skip.is_none() && warn.is_none());
        // Item 12: subtitle 429 + media success → warning only.
        let log = vec![
            "[youtube] Unable to download subtitles for 'en': HTTP Error 429: Too Many Requests"
                .to_string(),
        ];
        let (skip, warn) = super::classify_completion(&log, produced, Some(1));
        assert!(skip.is_none());
        assert!(warn.expect("warning").contains("rate-limiting"));
        // Aggregate: all entries skipped → aggregate reason with count.
        let log = vec![
            "[download] /dl/pl/a.mp4 has already been downloaded".to_string(),
            "[download] /dl/pl/b.mp4 has already been downloaded".to_string(),
        ];
        let (skip, _) = super::classify_completion(&log, std::path::Path::new("/dl/pl"), Some(2));
        assert_eq!(
            skip.as_deref(),
            Some("Already downloaded — all 2 files are already in the folder")
        );
    }

    #[test]
    fn disk_size_of_measures_files_and_folders() {
        let dir = std::env::temp_dir().join(format!("libreget-size-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).expect("mkdir");
        std::fs::write(dir.join("a.mp4"), b"1234").expect("write");
        std::fs::write(dir.join("sub/b.mp4"), b"123456").expect("write");
        assert_eq!(super::disk_size_of(&dir.join("a.mp4")), Some(4));
        assert_eq!(super::disk_size_of(&dir), Some(10));
        assert_eq!(super::disk_size_of(&dir.join("missing")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn outcome_notes_flow_into_queue_item_info() {
        // Items 2 + 12 + 19 contracts: skip_reason / warning /
        // origin_label live on the item and surface in its info.
        let mut q = DownloadQueue::new(2);
        enqueue(&mut q, 9_250_001, "https://example.test/v1", None);
        if let Some(item) = q.items.iter_mut().find(|i| i.id == 9_250_001) {
            item.origin_label = Some("Playlist: yo new".to_string());
        }
        q.set_outcome_notes(
            9_250_001,
            Some("Already downloaded — this exact file is already in the folder".to_string()),
            None,
        );
        let info = q.items[0].to_info();
        assert_eq!(
            info.skip_reason.as_deref(),
            Some("Already downloaded — this exact file is already in the folder")
        );
        assert_eq!(info.origin_label.as_deref(), Some("Playlist: yo new"));
        // Serialised wire format carries the snake_case fields, and
        // omits them when unset.
        let json = serde_json::to_string(&info).expect("serialize");
        assert!(json.contains("\"skip_reason\""), "got: {json}");
        assert!(json.contains("\"origin_label\""), "got: {json}");
        assert!(
            !json.contains("\"warning\""),
            "unset warning is omitted: {json}"
        );
    }
}

#[cfg(test)]
mod fork_round5_tests {
    use super::{race_info_fetch, DownloadQueue, InfoFetchOutcome, QueueItem, QueueStatus};
    use std::sync::Arc;
    use tokio_util::sync::CancellationToken;

    fn item(id: u64, status: QueueStatus) -> QueueItem {
        QueueItem {
            id,
            url: format!("https://example.test/v{}", id),
            platform: "youtube".to_string(),
            title: format!("Video {}", id),
            status,
            cancel_token: CancellationToken::new(),
            output_dir: "/tmp".to_string(),
            download_mode: None,
            quality: None,
            format_id: None,
            referer: None,
            extra_headers: None,
            page_url: None,
            user_agent: None,
            percent: None,
            speed_bytes_per_sec: 0.0,
            downloaded_bytes: 0,
            total_bytes: None,
            file_path: None,
            file_size_bytes: None,
            file_count: None,
            media_info: None,
            downloader: Arc::new(crate::platforms::noop::NoopDownloader::new()),
            ytdlp_path: None,
            from_hotkey: false,
            torrent_id: None,
            kind: None,
            external: false,
            thumbnail_url_override: None,
            retry_count: 0,
            max_retries: 3,
            resume_state: None,
            concurrent_segments: None,
            segment_size_bytes: None,
            eta_seconds: None,
            cookie_slug: None,
            custom_ytdlp_args: None,
            torrent_files: None,
            scheduled_at_ms: None,
            stop_at_ms: None,
            phase: None,
            current_stream: None,
            streams_done: Vec::new(),
            planned_formats: None,
            fragment_index: None,
            fragment_count: None,
            started_at_ms: None,
            ytdlp_argv_override: None,
            skip_reason: None,
            warning: None,
            origin_label: None,
        }
    }

    fn queue_with(statuses: Vec<QueueStatus>) -> DownloadQueue {
        let mut q = DownloadQueue::new(3);
        for (i, s) in statuses.into_iter().enumerate() {
            q.items.push(item(9_500_000 + i as u64, s));
        }
        q
    }

    #[test]
    fn cancel_all_cancels_only_active_queued_and_seeding() {
        let mut q = queue_with(vec![
            QueueStatus::Active,
            QueueStatus::Queued,
            QueueStatus::Seeding,
            QueueStatus::Paused,
            QueueStatus::Complete { success: true },
            QueueStatus::Error {
                message: "boom".to_string(),
                retryable: true,
            },
        ]);
        // The seeding item carries a torrent the caller must delete.
        q.items[2].torrent_id = Some(77);
        let tokens: Vec<CancellationToken> =
            q.items.iter().map(|i| i.cancel_token.clone()).collect();

        let cancelled = q.cancel_all();

        // Exactly the Active/Queued/Seeding ids come back, in queue
        // order, with the seeding torrent id attached.
        let ids: Vec<u64> = q.items.iter().map(|i| i.id).collect();
        assert_eq!(
            cancelled,
            vec![(ids[0], None), (ids[1], None), (ids[2], Some(77))]
        );
        // The three cancelled items are Cancelled with fired tokens.
        for idx in 0..3 {
            assert_eq!(q.items[idx].status, QueueStatus::Cancelled);
            assert!(tokens[idx].is_cancelled());
        }
        // Paused/Complete/Error are untouched, tokens unfired.
        assert_eq!(q.items[3].status, QueueStatus::Paused);
        assert_eq!(q.items[4].status, QueueStatus::Complete { success: true });
        assert!(matches!(q.items[5].status, QueueStatus::Error { .. }));
        for idx in 3..6 {
            assert!(!tokens[idx].is_cancelled());
        }
        // Nothing left for the starter, and a second call is a no-op.
        assert!(q.next_queued_ids().is_empty());
        assert_eq!(q.active_count(), 0);
        assert!(q.cancel_all().is_empty());
    }

    #[test]
    fn undo_cancel_restores_exactly_the_cancelled_ids() {
        // Round 6 (item 4): cancel a mixed queue with cancel_all, then
        // undo — the Active/Queued/Seeding items come back as Queued
        // citizens with FRESH tokens; Paused/Complete/Error never move.
        let mut q = queue_with(vec![
            QueueStatus::Active,
            QueueStatus::Queued,
            QueueStatus::Seeding,
            QueueStatus::Paused,
            QueueStatus::Complete { success: true },
            QueueStatus::Error {
                message: "boom".to_string(),
                retryable: true,
            },
        ]);
        let ids: Vec<u64> = q.items.iter().map(|i| i.id).collect();
        let cancelled: Vec<u64> = q.cancel_all().into_iter().map(|(id, _)| id).collect();
        assert_eq!(cancelled, vec![ids[0], ids[1], ids[2]]);

        let restored = q.undo_cancel(&cancelled);
        assert_eq!(restored, cancelled);
        for idx in 0..3 {
            assert_eq!(q.items[idx].status, QueueStatus::Queued);
            assert!(!q.items[idx].cancel_token.is_cancelled());
        }
        // The restored items are visible to the starter again.
        assert_eq!(q.next_queued_ids(), restored);
        // Untouched statuses stay untouched.
        assert_eq!(q.items[3].status, QueueStatus::Paused);
        assert_eq!(q.items[4].status, QueueStatus::Complete { success: true });
        assert!(matches!(q.items[5].status, QueueStatus::Error { .. }));
    }

    #[test]
    fn undo_cancel_leaves_repurposed_items_alone() {
        // An id that is no longer Cancelled (retried already, or an
        // Error the snapshot never covered) is not restored; an id
        // that does not exist is skipped silently.
        let mut q = queue_with(vec![QueueStatus::Cancelled, QueueStatus::Cancelled]);
        let ids: Vec<u64> = q.items.iter().map(|i| i.id).collect();
        assert!(q.retry(ids[0])); // user retried the first one already
        let restored = q.undo_cancel(&[ids[0], ids[1], 424_242]);
        assert_eq!(restored, vec![ids[1]]);
        assert_eq!(q.items[0].status, QueueStatus::Queued);
        assert_eq!(q.items[1].status, QueueStatus::Queued);
        // A second undo of the same snapshot restores nothing.
        assert!(q.undo_cancel(&[ids[0], ids[1]]).is_empty());
    }

    #[tokio::test]
    async fn info_fetch_race_cancel_mid_wait_wins_promptly() {
        // The fetch cancels the token itself, then never completes:
        // the race must still return Cancelled instead of hanging.
        let token = CancellationToken::new();
        let canceller = token.clone();
        let fetch = async move {
            canceller.cancel();
            std::future::pending::<()>().await;
            unreachable!()
        };
        let outcome = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            race_info_fetch(fetch, token),
        )
        .await
        .expect("race must resolve promptly once the token fires");
        assert!(matches!(outcome, InfoFetchOutcome::Cancelled));
    }

    #[tokio::test]
    async fn info_fetch_race_ready_future_returns_fetched() {
        let token = CancellationToken::new();
        let outcome = race_info_fetch(async { 42u32 }, token).await;
        match outcome {
            InfoFetchOutcome::Fetched(v) => assert_eq!(v, 42),
            InfoFetchOutcome::Cancelled => panic!("ready future must win over a live token"),
        }
    }

    #[tokio::test]
    async fn info_fetch_race_cancel_fired_first_beats_ready_future() {
        // Token already cancelled before the race starts: even a
        // future that is ready immediately must yield Cancelled
        // (biased polling checks the token first — deterministic).
        let token = CancellationToken::new();
        token.cancel();
        let outcome = race_info_fetch(async { 42u32 }, token).await;
        assert!(matches!(outcome, InfoFetchOutcome::Cancelled));
    }
}
