use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::platforms::telegram::auth::{TelegramSessionHandle, TelegramState};

fn default_max_threads() -> u32 {
    8
}

fn default_sync_interval() -> u32 {
    30
}

fn default_clone_delay_ms() -> u64 {
    2000
}

fn default_clone_batch_size() -> usize {
    50
}

pub fn current_ymd() -> String {
    chrono::Utc::now().format("%Y-%m-%d").to_string()
}

pub fn unix_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelegramDcBucket {
    pub dc_id: i32,
    pub tokens: f64,
    pub last_flood_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelegramPerfState {
    #[serde(default = "default_max_threads")]
    pub max_threads: u32,
    #[serde(default)]
    pub buckets: Vec<TelegramDcBucket>,
}

impl Default for TelegramPerfState {
    fn default() -> Self {
        Self {
            max_threads: 8,
            buckets: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TelegramBandwidthState {
    #[serde(default)]
    pub used_today_bytes: u64,
    #[serde(default)]
    pub total_used_bytes: u64,
    #[serde(default)]
    pub quota_bytes: u64,
    #[serde(default)]
    pub date: String,
}

impl TelegramBandwidthState {
    pub fn normalize_day(&mut self) {
        let today = current_ymd();
        if self.date != today {
            self.used_today_bytes = 0;
            self.date = today;
        }
    }

    pub fn record_bytes(&mut self, bytes: u64) {
        self.normalize_day();
        self.used_today_bytes = self.used_today_bytes.saturating_add(bytes);
        self.total_used_bytes = self.total_used_bytes.saturating_add(bytes);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelegramSyncState {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_sync_interval")]
    pub interval_min: u32,
    #[serde(default)]
    pub last_success_at: u64,
    #[serde(default)]
    pub last_duration_ms: u64,
    #[serde(default)]
    pub last_updated_count: usize,
    #[serde(skip)]
    pub is_syncing: bool,
}

impl Default for TelegramSyncState {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_min: 30,
            last_success_at: 0,
            last_duration_ms: 0,
            last_updated_count: 0,
            is_syncing: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelegramAccountEntry {
    pub id: String,
    pub label: String,
    pub phone_redacted: Option<String>,
    pub user_id: Option<i64>,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelegramCloneOptions {
    #[serde(default = "default_clone_delay_ms")]
    pub delay_ms: u64,
    #[serde(default = "default_clone_batch_size")]
    pub batch_size: usize,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub drop_author: bool,
    #[serde(default)]
    pub drop_captions: bool,
}

impl Default for TelegramCloneOptions {
    fn default() -> Self {
        Self {
            delay_ms: default_clone_delay_ms(),
            batch_size: default_clone_batch_size(),
            limit: None,
            drop_author: false,
            drop_captions: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelegramCloneSession {
    pub id: String,
    pub source_chat_id: i64,
    pub source_chat_type: String,
    pub source_title: String,
    pub dest_chat_id: i64,
    pub dest_chat_type: String,
    pub dest_title: String,
    pub last_message_id: i32,
    pub total_collected: usize,
    pub cloned_count: usize,
    pub failed_count: usize,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    pub options: TelegramCloneOptions,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TelegramPersistentData {
    #[serde(default)]
    pub perf: TelegramPerfState,
    #[serde(default)]
    pub bandwidth: TelegramBandwidthState,
    #[serde(default)]
    pub sync: TelegramSyncState,
    #[serde(default)]
    pub accounts: Vec<TelegramAccountEntry>,
    #[serde(default)]
    pub clones: Vec<TelegramCloneSession>,
    #[serde(default)]
    pub takeout_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelegramStreamInfo {
    pub port: u16,
    pub token: String,
    pub base_url: String,
}

pub fn libreget_data_dir() -> PathBuf {
    let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("libreget")
}

pub fn persistent_state_path() -> PathBuf {
    let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("libreget").join("telegram_plugin_state.json")
}

pub fn accounts_dir() -> PathBuf {
    libreget_data_dir().join("telegram_accounts")
}

pub fn backups_dir() -> PathBuf {
    libreget_data_dir().join("telegram_backups")
}

impl TelegramPersistentData {
    pub fn load() -> Self {
        let path = persistent_state_path();
        let mut data: Self = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        data.bandwidth.normalize_day();
        for clone in &mut data.clones {
            if clone.status == "running" {
                clone.status = "paused".to_string();
            }
        }
        data
    }

    pub fn save(&self) {
        let path = persistent_state_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(&path, json);
        }
    }
}

/// Lifecycle status of one Telegram transfer (single download or one file
/// of a batch). Serialized lowercase so the frontend can switch on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferStatus {
    Queued,
    Active,
    Paused,
    Failed,
    Completed,
    Cancelled,
}

impl TransferStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            TransferStatus::Queued => "queued",
            TransferStatus::Active => "active",
            TransferStatus::Paused => "paused",
            TransferStatus::Failed => "failed",
            TransferStatus::Completed => "completed",
            TransferStatus::Cancelled => "cancelled",
        }
    }

    /// Terminal states are never overwritten by late progress updates.
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            TransferStatus::Failed | TransferStatus::Completed | TransferStatus::Cancelled
        )
    }

    /// Legal forward transitions for the transfer state machine.
    /// Terminal states accept no further transitions.
    pub fn can_transition_to(&self, next: TransferStatus) -> bool {
        use TransferStatus::*;
        if self.is_terminal() {
            return false;
        }
        matches!(
            (self, next),
            (Queued, Active)
                | (Queued, Paused)
                | (Queued, Failed)
                | (Queued, Completed)
                | (Queued, Cancelled)
                | (Active, Paused)
                | (Active, Failed)
                | (Active, Completed)
                | (Active, Cancelled)
                | (Paused, Active)
                | (Paused, Queued)
                | (Paused, Failed)
                | (Paused, Cancelled)
        )
    }
}

/// One transfer as tracked by the plugin from enqueue time. Every file of a
/// "Download all" batch gets its own record (key `"<batch_id>:<message_id>"`);
/// a single download's key is `"<download_id>"`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelegramTransferRecord {
    /// Map key / frontend key: `"<id>"` or `"<batch_id>:<message_id>"`.
    pub key: String,
    /// Plugin download id (the batch id for batch files).
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_id: Option<i32>,
    pub chat_id: i64,
    pub chat_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_title: Option<String>,
    pub file_name: String,
    pub file_size: u64,
    pub status: TransferStatus,
    /// Status to return to when a paused transfer resumes. Internal:
    /// a file paused while waiting must resume as Queued, not pretend
    /// to be Active before it owns a download slot.
    #[serde(skip)]
    pub paused_from: Option<TransferStatus>,
    pub percent: f64,
    /// Human-readable failure reason (status == Failed).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Machine-readable error kind, e.g. `"session_needs_relogin"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_path: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

/// Cooperative pause gate shared between a transfer's control handle (held
/// in the registry) and its download loop. While paused, the loop waits
/// before writing the next chunk, so pausing truly halts engine-side writes;
/// resuming lets the same task continue at its current offset.
#[derive(Debug, Default)]
pub struct PauseGate {
    paused: std::sync::atomic::AtomicBool,
    notify: tokio::sync::Notify,
}

impl PauseGate {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pause(&self) {
        self.paused.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn resume(&self) {
        self.paused
            .store(false, std::sync::atomic::Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Wait until resumed or cancelled. Returns `false` when cancelled
    /// while paused (the caller must abort the transfer).
    pub async fn wait_if_paused(&self, cancel_token: &CancellationToken) -> bool {
        while self.is_paused() {
            tokio::select! {
                _ = self.notify.notified() => {},
                _ = tokio::time::sleep(std::time::Duration::from_millis(25)) => {},
                _ = cancel_token.cancelled() => return false,
            }
        }
        !cancel_token.is_cancelled()
    }
}

/// Engine-side control handle for one live transfer.
#[derive(Clone)]
pub struct TransferControl {
    pub cancel: CancellationToken,
    pub pause_gate: Arc<PauseGate>,
}

impl Default for TransferControl {
    fn default() -> Self {
        Self {
            cancel: CancellationToken::new(),
            pause_gate: Arc::new(PauseGate::new()),
        }
    }
}

/// Semaphore-based concurrency limiter for Telegram downloads. The permit
/// count comes from the main `advanced.max_concurrent_downloads` setting;
/// when the setting changes, the next acquire swaps in a fresh semaphore
/// (in-flight permits on the old semaphore simply drain).
#[derive(Default)]
pub struct DownloadLimiter {
    current: tokio::sync::Mutex<Option<(usize, Arc<tokio::sync::Semaphore>)>>,
}

impl DownloadLimiter {
    pub async fn acquire(&self, limit: usize) -> tokio::sync::OwnedSemaphorePermit {
        let limit = limit.max(1);
        let sem = {
            let mut guard = self.current.lock().await;
            match &*guard {
                Some((current_limit, sem)) if *current_limit == limit => sem.clone(),
                _ => {
                    let sem = Arc::new(tokio::sync::Semaphore::new(limit));
                    *guard = Some((limit, sem.clone()));
                    sem
                }
            }
        };
        // The semaphore is never closed, so acquire cannot fail.
        sem.acquire_owned()
            .await
            .expect("telegram download limiter semaphore is never closed")
    }

    /// Number of permits currently available for `limit` (tests/diagnostics).
    pub async fn available_permits(&self, limit: usize) -> usize {
        let guard = self.current.lock().await;
        match &*guard {
            Some((current_limit, sem)) if *current_limit == limit.max(1) => sem.available_permits(),
            _ => limit.max(1),
        }
    }
}

#[derive(Clone, Default)]
pub struct TransferRegistry {
    /// Every transfer (singles and per-file batch entries) from enqueue time.
    pub records: Arc<tokio::sync::Mutex<HashMap<String, TelegramTransferRecord>>>,
    /// Live engine-side controls (cancel token + pause gate) per transfer key.
    pub controls: Arc<tokio::sync::Mutex<HashMap<String, TransferControl>>>,
    /// Spawned transfer task handles per transfer key, so cancel can
    /// abort/join the task and guarantee no writer survives cancellation.
    pub tasks: Arc<tokio::sync::Mutex<HashMap<String, tokio::task::JoinHandle<()>>>>,
    /// Shared concurrency limiter for all Telegram downloads.
    pub limiter: Arc<DownloadLimiter>,
}

impl TransferRegistry {
    /// Insert (or replace) a transfer record at enqueue time.
    pub async fn register(&self, record: TelegramTransferRecord) {
        let mut map = self.records.lock().await;
        map.insert(record.key.clone(), record);
    }

    /// Apply a status transition if the state machine allows it. Returns
    /// whether the transition was applied.
    pub async fn set_status(
        &self,
        key: &str,
        status: TransferStatus,
        error: Option<String>,
        error_kind: Option<String>,
    ) -> bool {
        let mut map = self.records.lock().await;
        let Some(rec) = map.get_mut(key) else {
            return false;
        };
        if rec.status != status && !rec.status.can_transition_to(status) {
            return false;
        }
        if status == TransferStatus::Paused
            && matches!(rec.status, TransferStatus::Queued | TransferStatus::Active)
        {
            rec.paused_from = Some(rec.status);
        } else if status != TransferStatus::Paused {
            rec.paused_from = None;
        }
        rec.status = status;
        if status == TransferStatus::Failed {
            rec.error = error;
            rec.error_kind = error_kind;
        } else if status == TransferStatus::Active || status == TransferStatus::Completed {
            rec.error = None;
            rec.error_kind = None;
        }
        if status == TransferStatus::Completed {
            rec.percent = 100.0;
        }
        rec.updated_at = unix_now_secs();
        true
    }

    pub async fn set_percent(&self, key: &str, percent: Option<f64>) {
        // Round 8: unknown total => no percent; keep last measured.
        let Some(percent) = percent else { return };
        let mut map = self.records.lock().await;
        if let Some(rec) = map.get_mut(key) {
            if !rec.status.is_terminal() {
                rec.percent = percent.clamp(0.0, 100.0);
                rec.updated_at = unix_now_secs();
            }
        }
    }

    /// Explicit user-initiated reopen (Undo / Retry) of a terminal
    /// transfer. Late engine events still cannot resurrect terminal
    /// records through `set_status`; only this named path can, and
    /// only into Queued with the old failure cleared.
    pub async fn reopen_for_retry(&self, key: &str) -> Option<TelegramTransferRecord> {
        let mut map = self.records.lock().await;
        let rec = map.get_mut(key)?;
        if rec.status == TransferStatus::Completed {
            return None;
        }
        rec.status = TransferStatus::Queued;
        rec.paused_from = None;
        rec.error = None;
        rec.error_kind = None;
        rec.updated_at = unix_now_secs();
        Some(rec.clone())
    }

    /// Snapshot of all transfer records, newest first.
    pub async fn list(&self) -> Vec<TelegramTransferRecord> {
        let map = self.records.lock().await;
        let mut records: Vec<TelegramTransferRecord> = map.values().cloned().collect();
        records.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.key.cmp(&a.key)));
        records
    }

    pub async fn get(&self, key: &str) -> Option<TelegramTransferRecord> {
        self.records.lock().await.get(key).cloned()
    }

    pub async fn register_control(&self, key: &str) -> TransferControl {
        let control = TransferControl::default();
        self.controls
            .lock()
            .await
            .insert(key.to_string(), control.clone());
        control
    }

    pub async fn get_control(&self, key: &str) -> Option<TransferControl> {
        self.controls.lock().await.get(key).cloned()
    }

    pub async fn remove_control(&self, key: &str) {
        self.controls.lock().await.remove(key);
    }

    pub async fn store_task(&self, key: &str, handle: tokio::task::JoinHandle<()>) {
        self.tasks.lock().await.insert(key.to_string(), handle);
    }

    pub async fn take_task(&self, key: &str) -> Option<tokio::task::JoinHandle<()>> {
        self.tasks.lock().await.remove(key)
    }

    /// Cancel a transfer engine-side and PROVE no writer survives: cancel
    /// the token, then abort the task and join it. Returns false when no
    /// live transfer exists under `key`.
    pub async fn cancel_and_join(&self, key: &str) -> bool {
        let control = self.get_control(key).await;
        let task = self.take_task(key).await;
        if control.is_none() && task.is_none() {
            return false;
        }
        if let Some(control) = control {
            control.cancel.cancel();
        }
        if let Some(task) = task {
            task.abort();
            let _ = task.await;
        }
        self.remove_control(key).await;
        true
    }
}

pub struct TelegramPluginState {
    pub telegram_session: TelegramSessionHandle,
    pub active_generic_downloads:
        Arc<tokio::sync::Mutex<HashMap<u64, (String, CancellationToken)>>>,
    pub active_ops: Arc<tokio::sync::Mutex<HashMap<String, CancellationToken>>>,
    pub persistent: Arc<tokio::sync::Mutex<TelegramPersistentData>>,
    pub stream_server: Arc<tokio::sync::Mutex<Option<TelegramStreamInfo>>>,
    /// Transfer state model + engine controls (item K).
    pub registry: TransferRegistry,
}

impl Default for TelegramPluginState {
    fn default() -> Self {
        Self {
            telegram_session: Arc::new(tokio::sync::Mutex::new(TelegramState::new())),
            active_generic_downloads: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            active_ops: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            persistent: Arc::new(tokio::sync::Mutex::new(TelegramPersistentData::load())),
            stream_server: Arc::new(tokio::sync::Mutex::new(None)),
            registry: TransferRegistry::default(),
        }
    }
}

#[cfg(test)]
mod transfer_state_tests {
    use super::*;

    fn record(key: &str, status: TransferStatus) -> TelegramTransferRecord {
        TelegramTransferRecord {
            key: key.to_string(),
            id: 1,
            batch_id: None,
            message_id: None,
            chat_id: 42,
            chat_type: "channel".to_string(),
            chat_title: None,
            file_name: "file.mp4".to_string(),
            file_size: 100,
            status,
            paused_from: None,
            percent: 0.0,
            error: None,
            error_kind: None,
            output_path: None,
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn status_transitions_queued_active_paused() {
        use TransferStatus::*;
        assert!(Queued.can_transition_to(Active));
        assert!(Active.can_transition_to(Paused));
        assert!(Paused.can_transition_to(Active));
        assert!(Active.can_transition_to(Completed));
        assert!(Active.can_transition_to(Failed));
        assert!(Queued.can_transition_to(Cancelled));
        // Terminal states are closed.
        assert!(!Completed.can_transition_to(Active));
        assert!(!Failed.can_transition_to(Active));
        assert!(!Cancelled.can_transition_to(Paused));
        // No backwards jump active -> queued.
        assert!(!Active.can_transition_to(Queued));
    }

    #[tokio::test]
    async fn registry_keeps_terminal_status_and_failure_reason() {
        let state = TelegramPluginState {
            telegram_session: Arc::new(tokio::sync::Mutex::new(TelegramState::new())),
            active_generic_downloads: Default::default(),
            active_ops: Default::default(),
            persistent: Arc::new(tokio::sync::Mutex::new(TelegramPersistentData::default())),
            stream_server: Default::default(),
            registry: TransferRegistry::default(),
        };
        state
            .registry
            .register(record("7", TransferStatus::Queued))
            .await;
        assert!(
            state
                .registry
                .set_status("7", TransferStatus::Active, None, None)
                .await
        );
        assert!(
            state
                .registry
                .set_status(
                    "7",
                    TransferStatus::Failed,
                    Some("boom".to_string()),
                    Some("session_needs_relogin".to_string()),
                )
                .await
        );
        // A late "active" update must not resurrect a failed transfer.
        assert!(
            !state
                .registry
                .set_status("7", TransferStatus::Active, None, None)
                .await
        );
        let rec = state.registry.get("7").await.unwrap();
        assert_eq!(rec.status, TransferStatus::Failed);
        assert_eq!(rec.error.as_deref(), Some("boom"));
        assert_eq!(rec.error_kind.as_deref(), Some("session_needs_relogin"));
    }

    #[tokio::test]
    async fn reopen_for_retry_only_via_explicit_path() {
        let registry = TransferRegistry::default();
        registry.register(record("8", TransferStatus::Queued)).await;
        registry
            .set_status("8", TransferStatus::Active, None, None)
            .await;
        registry
            .set_status("8", TransferStatus::Paused, None, None)
            .await;
        assert_eq!(
            registry.get("8").await.unwrap().paused_from,
            Some(TransferStatus::Active)
        );
        registry
            .set_status("8", TransferStatus::Cancelled, None, None)
            .await;
        assert!(
            !registry
                .set_status("8", TransferStatus::Queued, None, None)
                .await
        );
        let reopened = registry.reopen_for_retry("8").await.unwrap();
        assert_eq!(reopened.status, TransferStatus::Queued);
        assert!(reopened.error.is_none());
        registry
            .set_status("8", TransferStatus::Completed, None, None)
            .await;
        assert!(registry.reopen_for_retry("8").await.is_none());
    }

    #[tokio::test]
    async fn pause_gate_blocks_until_resumed_and_cancel_wakes() {
        let gate = PauseGate::new();
        let token = CancellationToken::new();
        assert!(gate.wait_if_paused(&token).await);
        gate.pause();
        let gate = std::sync::Arc::new(gate);
        let g2 = gate.clone();
        let t2 = token.clone();
        let waiter = tokio::spawn(async move { g2.wait_if_paused(&t2).await });
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert!(
            !waiter.is_finished(),
            "paused gate must keep the waiter waiting"
        );
        gate.resume();
        assert!(waiter.await.unwrap(), "resume must release the waiter");

        gate.pause();
        let g3 = gate.clone();
        let t3 = token.clone();
        let waiter = tokio::spawn(async move { g3.wait_if_paused(&t3).await });
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        token.cancel();
        assert!(!waiter.await.unwrap(), "cancel while paused must abort");
    }

    #[tokio::test]
    async fn limiter_never_exceeds_configured_concurrency() {
        let limiter = DownloadLimiter::default();
        let p1 = limiter.acquire(2).await;
        let p2 = limiter.acquire(2).await;
        assert_eq!(limiter.available_permits(2).await, 0);
        let third = limiter.acquire(2);
        tokio::pin!(third);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(50), &mut third)
                .await
                .is_err(),
            "third acquire must wait while the limit is exhausted"
        );
        drop(p1);
        let _third_permit = tokio::time::timeout(std::time::Duration::from_secs(2), &mut third)
            .await
            .expect("third acquire must proceed once a permit frees");
        drop(p2);
    }
}
