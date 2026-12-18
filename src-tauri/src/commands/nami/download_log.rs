#![allow(clippy::all)]
#![allow(warnings)]

//! Round 12: persistent per-profile download log.
//!
//! The log is the source of truth for "already downloaded", keyed by
//! stable platform post/media ID and stored in the app database
//! (`libreget.db`, app-data folder) — never in the output folder, so
//! moving or deleting downloaded files, changing the output folder,
//! clearing History, or trashing cards cannot erase it. The engines'
//! own archives (gallery-dl sqlite / yt-dlp txt) are materialised
//! from this log into central app-data files (see dispatcher), so a
//! re-pull skips logged items before resolving/downloading them.
//!
//! Entries are written only for items that truly landed (engine
//! archive entries, which engines add after a successful download,
//! or verified on-disk/ledger records during one-time seeding).
//! Failed/cancelled items never enter the log and retry next run.

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::core::db;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DownloadLogEntry {
    pub media_id: String,
    pub platform: String,
    pub profile: String,
    /// "photos" | "videos" | "stories" | "highlights" | "media"
    pub media_kind: String,
    /// File extension/format when known ("mp4", "jpg", ...), else "".
    pub format: String,
    /// Quality label recorded at download time ("best", "1080p", ...).
    pub quality: String,
    pub downloaded_at: i64,
    /// "landed" | "seeded"
    pub status: String,
    /// "gallery-dl" | "yt-dlp" | "disk" | "ledger" | "single" | "import"
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DownloadLogSummary {
    pub platform: String,
    pub username: String,
    pub total: u32,
    pub last_checked_at: Option<i64>,
    pub last_result: Option<String>,
}

pub fn init_schema_on(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS download_log (
            platform TEXT NOT NULL,
            profile TEXT NOT NULL,
            media_id TEXT NOT NULL,
            media_kind TEXT NOT NULL,
            format TEXT NOT NULL DEFAULT '',
            quality TEXT NOT NULL DEFAULT 'best',
            status TEXT NOT NULL DEFAULT 'landed',
            source TEXT NOT NULL DEFAULT '',
            downloaded_at INTEGER NOT NULL,
            PRIMARY KEY (platform, profile, media_id, media_kind)
        );
        CREATE INDEX IF NOT EXISTS idx_download_log_profile
            ON download_log(platform, profile, downloaded_at DESC);
        CREATE TABLE IF NOT EXISTS download_log_seeded (
            platform TEXT NOT NULL,
            profile TEXT NOT NULL,
            stage TEXT NOT NULL,
            seeded_at INTEGER NOT NULL,
            PRIMARY KEY (platform, profile, stage)
        );
        CREATE TABLE IF NOT EXISTS download_log_pending_upgrade (
            platform TEXT NOT NULL,
            profile TEXT NOT NULL,
            media_id TEXT NOT NULL,
            PRIMARY KEY (platform, profile, media_id)
        );
        CREATE TABLE IF NOT EXISTS download_log_meta (
            platform TEXT NOT NULL,
            profile TEXT NOT NULL,
            seeded_at INTEGER,
            last_checked_at INTEGER,
            last_result TEXT,
            PRIMARY KEY (platform, profile)
        );",
    )
}

fn norm(platform: &str, profile: &str) -> (String, String) {
    (
        platform.trim().to_lowercase(),
        profile.trim().trim_start_matches('@').to_lowercase(),
    )
}

/// Rank a quality label so a later higher-quality request can
/// re-download instead of skipping forever. Unknown labels rank as
/// "best" (profile pulls always fetch best; seeded entries came
/// from those pulls) so they never cause a surprise re-download.
pub fn quality_rank(quality: &str) -> u32 {
    let q = quality.trim().to_lowercase();
    if q.is_empty() {
        // Unknown quality (e.g. single download that recorded
        // none): a best-quality pull may re-download it once.
        return 0;
    }
    if q == "best" || q == "original" {
        return u32::MAX;
    }
    let digits: String = q.chars().take_while(|c| c.is_ascii_digit()).collect();
    if let Ok(n) = digits.parse::<u32>() {
        if n > 0 {
            return n;
        }
    }
    // Unrecognised label (e.g. "audio"): never treated as best.
    0
}

pub fn should_redownload(logged_quality: &str, requested_quality: &str) -> bool {
    quality_rank(requested_quality) > quality_rank(logged_quality)
}

/// Upsert entries in ONE transaction: a crash mid-write loses the
/// whole batch or none of it, never a torn log. Existing entries
/// keep their earliest downloaded_at; quality only ever rises.
pub fn record_entries_on(
    conn: &Connection,
    entries: &[DownloadLogEntry],
) -> rusqlite::Result<usize> {
    init_schema_on(conn)?;
    let tx = conn.unchecked_transaction()?;
    let mut written = 0usize;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO download_log
                (platform, profile, media_id, media_kind, format, quality, status, source, downloaded_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(platform, profile, media_id, media_kind) DO UPDATE SET
                format = CASE WHEN excluded.format <> '' THEN excluded.format ELSE download_log.format END,
                quality = excluded.quality,
                status = excluded.status,
                source = excluded.source,
                downloaded_at = MIN(download_log.downloaded_at, excluded.downloaded_at)",
        )?;
        for e in entries {
            if e.media_id.trim().is_empty() {
                continue;
            }
            let (platform, profile) = norm(&e.platform, &e.profile);
            // Quality rises only: never downgrade a recorded quality.
            let existing: Option<String> = tx
                .query_row(
                    "SELECT quality FROM download_log
                     WHERE platform=?1 AND profile=?2 AND media_id=?3 AND media_kind=?4",
                    params![platform, profile, e.media_id, e.media_kind],
                    |r| r.get(0),
                )
                .ok();
            let quality = match &existing {
                Some(old) if quality_rank(old) >= quality_rank(&e.quality) => old.clone(),
                _ => e.quality.clone(),
            };
            written += stmt.execute(params![
                platform,
                profile,
                e.media_id,
                e.media_kind,
                e.format,
                quality,
                e.status,
                e.source,
                e.downloaded_at,
            ])?;
        }
    }
    tx.commit()?;
    Ok(written)
}

pub fn record_entries(entries: &[DownloadLogEntry]) -> usize {
    db::with_conn(|conn| record_entries_on(conn, entries)).unwrap_or(0)
}

pub fn try_record_entries(entries: &[DownloadLogEntry]) -> Result<usize, String> {
    db::with_conn(|conn| record_entries_on(conn, entries))
        .ok_or_else(|| "Download log database unavailable".to_string())
}

/// Existing (media_id, media_kind) -> quality, for prepare-time
/// sync that must neither falsify quality nor re-upsert everything.
pub fn existing_quality_map_on(
    conn: &Connection,
    platform: &str,
    profile: &str,
) -> rusqlite::Result<std::collections::HashMap<(String, String), String>> {
    init_schema_on(conn)?;
    let (platform, profile) = norm(platform, profile);
    let mut stmt = conn.prepare(
        "SELECT media_id, media_kind, quality FROM download_log
         WHERE platform=?1 AND profile=?2",
    )?;
    let rows = stmt.query_map(params![platform, profile], |r| {
        Ok((
            (r.get::<_, String>(0)?, r.get::<_, String>(1)?),
            r.get::<_, String>(2)?,
        ))
    })?;
    rows.collect()
}

pub fn existing_quality_map(
    platform: &str,
    profile: &str,
) -> std::collections::HashMap<(String, String), String> {
    db::with_conn(|conn| existing_quality_map_on(conn, platform, profile)).unwrap_or_default()
}

/// Logged IDs newest-first (filter-cap slots go to recent items).
pub fn logged_ids_by_recency(platform: &str, profile: &str) -> Vec<(String, String)> {
    db::with_conn(|conn| {
        init_schema_on(conn)?;
        let (platform, profile) = norm(platform, profile);
        let mut stmt = conn.prepare(
            "SELECT media_id, media_kind FROM download_log
             WHERE platform=?1 AND profile=?2
             ORDER BY downloaded_at DESC",
        )?;
        let rows = stmt.query_map(params![platform, profile], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        rows.collect::<Result<Vec<_>, _>>()
    })
    .unwrap_or_default()
}

pub fn summary_on(
    conn: &Connection,
    platform: &str,
    profile: &str,
) -> rusqlite::Result<DownloadLogSummary> {
    init_schema_on(conn)?;
    let (platform, profile) = norm(platform, profile);
    let total: i64 = conn.query_row(
        "SELECT COUNT(*) FROM download_log WHERE platform=?1 AND profile=?2",
        params![platform, profile],
        |r| r.get(0),
    )?;
    let meta: Option<(Option<i64>, Option<String>)> = conn
        .query_row(
            "SELECT last_checked_at, last_result FROM download_log_meta
             WHERE platform=?1 AND profile=?2",
            params![platform, profile],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    Ok(DownloadLogSummary {
        platform,
        username: profile,
        total: total.max(0) as u32,
        last_checked_at: meta.as_ref().and_then(|m| m.0),
        last_result: meta.and_then(|m| m.1),
    })
}

pub fn summary(platform: &str, profile: &str) -> DownloadLogSummary {
    db::with_conn(|conn| summary_on(conn, platform, profile)).unwrap_or_else(|| {
        let (platform, profile) = norm(platform, profile);
        DownloadLogSummary {
            platform,
            username: profile,
            ..Default::default()
        }
    })
}

pub fn entries_on(
    conn: &Connection,
    platform: &str,
    profile: &str,
    limit: u32,
    offset: u32,
) -> rusqlite::Result<Vec<DownloadLogEntry>> {
    init_schema_on(conn)?;
    let (platform, profile) = norm(platform, profile);
    let mut stmt = conn.prepare(
        "SELECT media_id, platform, profile, media_kind, format, quality,
                downloaded_at, status, source
         FROM download_log WHERE platform=?1 AND profile=?2
         ORDER BY downloaded_at DESC, media_id DESC
         LIMIT ?3 OFFSET ?4",
    )?;
    let rows = stmt.query_map(params![platform, profile, limit, offset], |r| {
        Ok(DownloadLogEntry {
            media_id: r.get(0)?,
            platform: r.get(1)?,
            profile: r.get(2)?,
            media_kind: r.get(3)?,
            format: r.get(4)?,
            quality: r.get(5)?,
            downloaded_at: r.get(6)?,
            status: r.get(7)?,
            source: r.get(8)?,
        })
    })?;
    rows.collect()
}

pub fn entries(platform: &str, profile: &str, limit: u32, offset: u32) -> Vec<DownloadLogEntry> {
    db::with_conn(|conn| entries_on(conn, platform, profile, limit, offset)).unwrap_or_default()
}

/// All logged media IDs for a profile (any kind).
pub fn logged_ids_on(
    conn: &Connection,
    platform: &str,
    profile: &str,
) -> rusqlite::Result<HashSet<String>> {
    init_schema_on(conn)?;
    let (platform, profile) = norm(platform, profile);
    let mut stmt = conn
        .prepare("SELECT DISTINCT media_id FROM download_log WHERE platform=?1 AND profile=?2")?;
    let rows = stmt.query_map(params![platform, profile], |r| r.get::<_, String>(0))?;
    rows.collect()
}

pub fn logged_ids(platform: &str, profile: &str) -> HashSet<String> {
    db::with_conn(|conn| logged_ids_on(conn, platform, profile)).unwrap_or_default()
}

/// Entries whose recorded quality is below `requested` — these must
/// be purged from engine archives so the pull re-downloads them.
pub fn below_quality_ids_on(
    conn: &Connection,
    platform: &str,
    profile: &str,
    requested_quality: &str,
) -> rusqlite::Result<HashSet<String>> {
    init_schema_on(conn)?;
    let (platform, profile) = norm(platform, profile);
    let mut stmt = conn
        .prepare("SELECT media_id, quality FROM download_log WHERE platform=?1 AND profile=?2")?;
    let rows = stmt.query_map(params![platform, profile], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut out = HashSet::new();
    for row in rows {
        let (id, quality) = row?;
        if should_redownload(&quality, requested_quality) {
            out.insert(id);
        }
    }
    Ok(out)
}

pub fn below_quality_ids(platform: &str, profile: &str, requested: &str) -> HashSet<String> {
    db::with_conn(|conn| below_quality_ids_on(conn, platform, profile, requested))
        .unwrap_or_default()
}

/// IDs purged from archives for a quality upgrade, awaiting the
/// re-download landing. Only these may have quality raised by an
/// archive sync — that is what stops the upgrade looping forever
/// without falsifying never-upgraded entries.
pub fn mark_pending_upgrade(platform: &str, profile: &str, ids: &HashSet<String>) {
    let _ = db::with_conn(|conn| {
        init_schema_on(conn)?;
        let (platform, profile) = norm(platform, profile);
        let tx = conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO download_log_pending_upgrade
                 (platform, profile, media_id) VALUES (?1, ?2, ?3)",
            )?;
            for id in ids {
                stmt.execute(params![platform, profile, id])?;
            }
        }
        tx.commit()?;
        Ok(())
    });
}

pub fn pending_upgrade_ids(platform: &str, profile: &str) -> HashSet<String> {
    db::with_conn(|conn| {
        init_schema_on(conn)?;
        let (platform, profile) = norm(platform, profile);
        let mut stmt = conn.prepare(
            "SELECT media_id FROM download_log_pending_upgrade
             WHERE platform=?1 AND profile=?2",
        )?;
        let rows = stmt.query_map(params![platform, profile], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<HashSet<_>, _>>()
    })
    .unwrap_or_default()
}

pub fn clear_pending_upgrade(platform: &str, profile: &str, ids: &HashSet<String>) {
    let _ = db::with_conn(|conn| {
        init_schema_on(conn)?;
        let (platform, profile) = norm(platform, profile);
        let tx = conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare(
                "DELETE FROM download_log_pending_upgrade
                 WHERE platform=?1 AND profile=?2 AND media_id=?3",
            )?;
            for id in ids {
                stmt.execute(params![platform, profile, id])?;
            }
        }
        tx.commit()?;
        Ok(())
    });
}

/// Clear one profile's log. Files and other profiles are untouched.
/// The seeded marker stays, so the next pull does not silently
/// re-seed from legacy archives/disk and defeat the clear.
pub fn clear_on(conn: &Connection, platform: &str, profile: &str) -> rusqlite::Result<usize> {
    init_schema_on(conn)?;
    let (platform, profile) = norm(platform, profile);
    let tx = conn.unchecked_transaction()?;
    let removed = tx.execute(
        "DELETE FROM download_log WHERE platform=?1 AND profile=?2",
        params![platform, profile],
    )?;
    tx.execute(
        "DELETE FROM download_log_pending_upgrade WHERE platform=?1 AND profile=?2",
        params![platform, profile],
    )?;
    for stage in ["photos", "videos", "stories", "highlights"] {
        tx.execute(
            "INSERT OR IGNORE INTO download_log_seeded (platform, profile, stage, seeded_at)
             VALUES (?1, ?2, ?3, strftime('%s','now'))",
            params![platform, profile, stage],
        )?;
    }
    tx.execute(
        "INSERT INTO download_log_meta (platform, profile, seeded_at, last_checked_at, last_result)
         VALUES (?1, ?2, strftime('%s','now'), NULL, NULL)
         ON CONFLICT(platform, profile) DO UPDATE SET
            seeded_at = COALESCE(download_log_meta.seeded_at, excluded.seeded_at),
            last_checked_at = NULL, last_result = NULL",
        params![platform, profile],
    )?;
    tx.commit()?;
    Ok(removed)
}

pub fn clear(platform: &str, profile: &str) -> usize {
    db::with_conn(|conn| clear_on(conn, platform, profile)).unwrap_or(0)
}

pub fn try_clear(platform: &str, profile: &str) -> Result<usize, String> {
    db::with_conn(|conn| clear_on(conn, platform, profile))
        .ok_or_else(|| "Download log database unavailable".to_string())
}

pub fn try_summary(platform: &str, profile: &str) -> Result<DownloadLogSummary, String> {
    db::with_conn(|conn| summary_on(conn, platform, profile))
        .ok_or_else(|| "Download log database unavailable".to_string())
}

pub fn try_entries(
    platform: &str,
    profile: &str,
    limit: u32,
    offset: u32,
) -> Result<Vec<DownloadLogEntry>, String> {
    db::with_conn(|conn| entries_on(conn, platform, profile, limit, offset))
        .ok_or_else(|| "Download log database unavailable".to_string())
}

pub fn is_seeded_on(conn: &Connection, platform: &str, profile: &str) -> rusqlite::Result<bool> {
    init_schema_on(conn)?;
    let (platform, profile) = norm(platform, profile);
    let seeded: Option<Option<i64>> = conn
        .query_row(
            "SELECT seeded_at FROM download_log_meta WHERE platform=?1 AND profile=?2",
            params![platform, profile],
            |r| r.get(0),
        )
        .ok();
    Ok(seeded.flatten().is_some())
}

pub fn is_seeded(platform: &str, profile: &str) -> bool {
    db::with_conn(|conn| is_seeded_on(conn, platform, profile)).unwrap_or(false)
}

pub fn mark_seeded_on(
    conn: &Connection,
    platform: &str,
    profile: &str,
    at: i64,
) -> rusqlite::Result<()> {
    init_schema_on(conn)?;
    let (platform, profile) = norm(platform, profile);
    conn.execute(
        "INSERT INTO download_log_meta (platform, profile, seeded_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(platform, profile) DO UPDATE SET
            seeded_at = COALESCE(download_log_meta.seeded_at, excluded.seeded_at)",
        params![platform, profile, at],
    )?;
    Ok(())
}

pub fn mark_seeded(platform: &str, profile: &str, at: i64) {
    let _ = db::with_conn(|conn| mark_seeded_on(conn, platform, profile, at));
}

pub fn is_stage_seeded(platform: &str, profile: &str, stage: &str) -> bool {
    db::with_conn(|conn| {
        init_schema_on(conn)?;
        let (platform, profile) = norm(platform, profile);
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM download_log_seeded
             WHERE platform=?1 AND profile=?2 AND stage=?3",
            params![platform, profile, stage],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    })
    .unwrap_or(false)
}

pub fn mark_stage_seeded(platform: &str, profile: &str, stage: &str, at: i64) {
    let _ = db::with_conn(|conn| {
        init_schema_on(conn)?;
        let (platform, profile) = norm(platform, profile);
        conn.execute(
            "INSERT OR IGNORE INTO download_log_seeded (platform, profile, stage, seeded_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![platform, profile, stage, at],
        )?;
        Ok(())
    });
}

pub fn record_check_on(
    conn: &Connection,
    platform: &str,
    profile: &str,
    at: i64,
    result: &str,
) -> rusqlite::Result<()> {
    init_schema_on(conn)?;
    let (platform, profile) = norm(platform, profile);
    conn.execute(
        "INSERT INTO download_log_meta (platform, profile, last_checked_at, last_result)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(platform, profile) DO UPDATE SET
            last_checked_at = excluded.last_checked_at,
            last_result = excluded.last_result",
        params![platform, profile, at, result],
    )?;
    Ok(())
}

pub fn record_check(platform: &str, profile: &str, at: i64, result: &str) {
    let _ = db::with_conn(|conn| record_check_on(conn, platform, profile, at, result));
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveEntryExport {
    pub platform: String,
    pub profile: String,
    pub stage: String,
    /// "gallery-dl" | "yt-dlp"
    pub engine: String,
    /// Raw archive entry, exact engine format preserved.
    pub entry: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct ExportFile {
    version: u32,
    exported_at: i64,
    entries: Vec<DownloadLogEntry>,
    #[serde(default)]
    archives: Vec<ArchiveEntryExport>,
}

pub fn export_json_on(conn: &Connection, exported_at: i64) -> rusqlite::Result<String> {
    init_schema_on(conn)?;
    let mut stmt = conn.prepare(
        "SELECT media_id, platform, profile, media_kind, format, quality,
                downloaded_at, status, source
         FROM download_log ORDER BY platform, profile, downloaded_at",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(DownloadLogEntry {
            media_id: r.get(0)?,
            platform: r.get(1)?,
            profile: r.get(2)?,
            media_kind: r.get(3)?,
            format: r.get(4)?,
            quality: r.get(5)?,
            downloaded_at: r.get(6)?,
            status: r.get(7)?,
            source: r.get(8)?,
        })
    })?;
    let entries: Vec<DownloadLogEntry> = rows.collect::<Result<_, _>>()?;
    let file = ExportFile {
        version: 1,
        exported_at,
        entries,
        archives: Vec::new(),
    };
    Ok(serde_json::to_string_pretty(&file).unwrap_or_else(|_| "{}".to_string()))
}

pub fn export_json(exported_at: i64) -> Result<String, String> {
    db::with_conn(|conn| export_json_on(conn, exported_at))
        .ok_or_else(|| "Download log database unavailable".to_string())
}

/// Merge-import an exported log. A malformed file changes nothing
/// (parse fully first, then one transaction).
pub fn import_json_on(conn: &Connection, json: &str) -> Result<usize, String> {
    let file: ExportFile =
        serde_json::from_str(json).map_err(|e| format!("Not a download-log export: {e}"))?;
    if file.version != 1 {
        return Err(format!("Unsupported download-log version {}", file.version));
    }
    // IDs are interpolated into a gallery-dl filter expression;
    // only plain ID characters may ever enter the log.
    for e in &file.entries {
        if e.media_id.is_empty()
            || !e
                .media_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(format!("Invalid media ID in import: {:?}", e.media_id));
        }
    }
    for a in &file.archives {
        if a.entry.contains('\n') || a.entry.contains('\r') {
            return Err("Invalid archive entry in import".to_string());
        }
        if !["photos", "videos", "stories", "highlights"].contains(&a.stage.as_str()) {
            return Err(format!("Invalid archive stage in import: {:?}", a.stage));
        }
    }
    let mut entries = file.entries;
    for e in entries.iter_mut() {
        e.source = "import".to_string();
        if e.status.is_empty() {
            e.status = "landed".to_string();
        }
    }
    let profiles: HashSet<(String, String)> = entries
        .iter()
        .map(|e| norm(&e.platform, &e.profile))
        .collect();
    let written = record_entries_on(conn, &entries).map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp();
    for (platform, profile) in &profiles {
        let _ = mark_seeded_on(conn, platform, profile, now);
    }
    // Imported kinds count as seeded per stage, so a first pull
    // does not gain unrequested disk/legacy entries.
    for e in &entries {
        let (platform, profile) = norm(&e.platform, &e.profile);
        let _ = conn.execute(
            "INSERT OR IGNORE INTO download_log_seeded
             (platform, profile, stage, seeded_at) VALUES (?1, ?2, ?3, ?4)",
            params![platform, profile, e.media_kind, now],
        );
    }
    Ok(written)
}

pub fn import_json(json: &str) -> Result<usize, String> {
    // Parse before touching the DB so a bad file changes nothing
    // even when the database is unavailable.
    let _: ExportFile =
        serde_json::from_str(json).map_err(|e| format!("Not a download-log export: {e}"))?;
    db::with_conn(|conn| match import_json_on(conn, json) {
        Ok(n) => Ok(n),
        Err(e) => Err(rusqlite::Error::InvalidParameterName(e)),
    })
    .ok_or_else(|| "Download log import failed".to_string())
}

/// Export including raw central archive entries, so an import on
/// another install skips exactly (archive entry formats are
/// extractor-specific; reconstructing them from IDs would guess).
pub fn export_json_with_archives(app_data_dir: &Path, exported_at: i64) -> Result<String, String> {
    let base = export_json(exported_at)?;
    let mut file: ExportFile = serde_json::from_str(&base).map_err(|e| e.to_string())?;
    let dir = central_archive_dir(app_data_dir);
    if let Ok(read) = fs::read_dir(&dir) {
        for item in read.flatten() {
            let path = item.path();
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            // {platform}-{profile}-{stage}.sqlite3|.txt
            let stem = name
                .strip_suffix(".sqlite3")
                .or_else(|| name.strip_suffix(".txt"))
                .unwrap_or("");
            let mut parts = stem.splitn(2, '-');
            let (Some(platform), Some(rest)) = (parts.next(), parts.next()) else {
                continue;
            };
            let Some((profile, stage)) = rest.rsplit_once('-') else {
                continue;
            };
            let (engine, entries) = if name.ends_with(".sqlite3") {
                ("gallery-dl", read_gdl_archive_entries(&path))
            } else {
                ("yt-dlp", read_ytdlp_archive_entries(&path))
            };
            for entry in entries {
                file.archives.push(ArchiveEntryExport {
                    platform: platform.to_string(),
                    profile: profile.to_string(),
                    stage: stage.to_string(),
                    engine: engine.to_string(),
                    entry,
                });
            }
        }
    }
    serde_json::to_string_pretty(&file).map_err(|e| e.to_string())
}

pub fn import_json_with_archives(app_data_dir: &Path, json: &str) -> Result<usize, String> {
    let file: ExportFile =
        serde_json::from_str(json).map_err(|e| format!("Not a download-log export: {e}"))?;
    let written = import_json(json)?;
    // Group by archive file: one merge per file, not per entry.
    let mut groups: std::collections::HashMap<(String, String, String, String), Vec<String>> =
        std::collections::HashMap::new();
    for a in &file.archives {
        groups
            .entry((
                a.platform.clone(),
                a.profile.clone(),
                a.stage.clone(),
                a.engine.clone(),
            ))
            .or_default()
            .push(a.entry.clone());
    }
    for ((platform, profile, stage, engine), entries) in groups {
        let path = if engine == "gallery-dl" {
            merge_gdl_archive_entries(
                &central_gdl_archive(app_data_dir, &platform, &profile, &stage),
                &entries,
            );
            central_gdl_archive(app_data_dir, &platform, &profile, &stage)
        } else {
            merge_ytdlp_archive_entries(
                &central_ytdlp_archive(app_data_dir, &platform, &profile, &stage),
                &entries,
            );
            central_ytdlp_archive(app_data_dir, &platform, &profile, &stage)
        };
        if !entries.is_empty() && !path.exists() {
            return Err(format!(
                "Imported log entries, but writing the {engine} archive for {platform}/{profile} failed"
            ));
        }
    }
    Ok(written)
}

// ── Central engine archives ─────────────────────────────────────
// gallery-dl / yt-dlp skip items recorded in their archive files
// before downloading. Pointing those archives at app-data (instead
// of the output stage folder) is what makes the log survive file
// moves/deletes and output-folder changes: the engines themselves
// do the skipping, in their exact native archive format.

pub fn central_archive_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("download-archives")
}

fn archive_stem(platform: &str, profile: &str, stage: &str) -> String {
    let (platform, profile) = norm(platform, profile);
    let clean = |s: &str| {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                    c
                } else {
                    '_'
                }
            })
            .collect::<String>()
    };
    format!("{}-{}-{}", clean(&platform), clean(&profile), clean(stage))
}

pub fn central_gdl_archive(
    app_data_dir: &Path,
    platform: &str,
    profile: &str,
    stage: &str,
) -> PathBuf {
    central_archive_dir(app_data_dir).join(format!(
        "{}.sqlite3",
        archive_stem(platform, profile, stage)
    ))
}

pub fn central_ytdlp_archive(
    app_data_dir: &Path,
    platform: &str,
    profile: &str,
    stage: &str,
) -> PathBuf {
    central_archive_dir(app_data_dir)
        .join(format!("{}.txt", archive_stem(platform, profile, stage)))
}

/// Read gallery-dl archive entries (raw strings) from a sqlite archive.
pub fn read_gdl_archive_entries(path: &Path) -> Vec<String> {
    if !path.exists() {
        return Vec::new();
    }
    let Ok(conn) = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
    else {
        return Vec::new();
    };
    let Ok(mut stmt) = conn.prepare("SELECT entry FROM archive") else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) else {
        return Vec::new();
    };
    rows.flatten().collect()
}

/// Merge archive entries into a gallery-dl sqlite archive
/// (creating it in gallery-dl's exact schema when missing).
pub fn merge_gdl_archive_entries(path: &Path, entries: &[String]) -> usize {
    if entries.is_empty() {
        return 0;
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let Ok(conn) = Connection::open(path) else {
        return 0;
    };
    if conn
        .execute_batch("CREATE TABLE IF NOT EXISTS archive (entry TEXT PRIMARY KEY) WITHOUT ROWID;")
        .is_err()
    {
        return 0;
    }
    let Ok(tx) = conn.unchecked_transaction() else {
        return 0;
    };
    let mut added = 0usize;
    {
        let Ok(mut stmt) = tx.prepare("INSERT OR IGNORE INTO archive (entry) VALUES (?1)") else {
            return 0;
        };
        for e in entries {
            if let Ok(n) = stmt.execute([e]) {
                added += n;
            }
        }
    }
    let _ = tx.commit();
    added
}

/// Remove archive entries whose extracted media ID is in `ids`
/// (quality-upgrade / clear path). Returns rows removed.
pub fn purge_gdl_archive_ids(
    path: &Path,
    ids: &HashSet<String>,
    extract: impl Fn(&str) -> Option<String>,
) -> usize {
    if ids.is_empty() || !path.exists() {
        return 0;
    }
    let entries = read_gdl_archive_entries(path);
    let doomed: Vec<String> = entries
        .into_iter()
        .filter(|e| extract(e).map(|id| ids.contains(&id)).unwrap_or(false))
        .collect();
    if doomed.is_empty() {
        return 0;
    }
    let Ok(conn) = Connection::open(path) else {
        return 0;
    };
    let Ok(tx) = conn.unchecked_transaction() else {
        return 0;
    };
    let mut removed = 0usize;
    {
        let Ok(mut stmt) = tx.prepare("DELETE FROM archive WHERE entry = ?1") else {
            return 0;
        };
        for e in &doomed {
            if let Ok(n) = stmt.execute([e]) {
                removed += n;
            }
        }
    }
    let _ = tx.commit();
    removed
}

pub fn read_ytdlp_archive_entries(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .map(|c| {
            c.lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .collect()
        })
        .unwrap_or_default()
}

pub fn merge_ytdlp_archive_entries(path: &Path, entries: &[String]) -> usize {
    if entries.is_empty() {
        return 0;
    }
    let mut all: Vec<String> = read_ytdlp_archive_entries(path);
    let before = all.len();
    let mut seen: HashSet<String> = all.iter().cloned().collect();
    for e in entries {
        if seen.insert(e.clone()) {
            all.push(e.clone());
        }
    }
    if all.len() == before {
        return 0;
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let body = all.iter().map(|e| format!("{e}\n")).collect::<String>();
    // Atomic replace so a crash cannot tear the archive.
    let tmp = path.with_extension("txt.tmp");
    if fs::write(&tmp, body).is_ok() && fs::rename(&tmp, path).is_ok() {
        all.len() - before
    } else {
        0
    }
}

pub fn purge_ytdlp_archive_ids(
    path: &Path,
    ids: &HashSet<String>,
    extract: impl Fn(&str) -> Option<String>,
) -> usize {
    if ids.is_empty() || !path.exists() {
        return 0;
    }
    let entries = read_ytdlp_archive_entries(path);
    let kept: Vec<String> = entries
        .iter()
        .filter(|e| !extract(e).map(|id| ids.contains(&id)).unwrap_or(false))
        .cloned()
        .collect();
    let removed = entries.len() - kept.len();
    if removed == 0 {
        return 0;
    }
    let body = kept.iter().map(|e| format!("{e}\n")).collect::<String>();
    let tmp = path.with_extension("txt.tmp");
    if fs::write(&tmp, body).is_ok() {
        let _ = fs::rename(&tmp, path);
    }
    removed
}

/// Parse a single-download URL into (platform, profile, media_id)
/// when all three are provable from the URL itself. Used to log
/// single downloads under their creator. Returns None when the
/// creator or ID cannot be proven — never guess.
pub fn parse_single_download_identity(url: &str) -> Option<(String, String, String)> {
    let lower = url.to_lowercase();
    // Path from the ORIGINAL url: Instagram shortcodes are
    // case-sensitive IDs and must not be lowercased.
    let path = url
        .split("://")
        .nth(1)
        .map(|rest| rest.splitn(2, '/').nth(1).unwrap_or(""))
        .unwrap_or("");
    let segs: Vec<&str> = path
        .split(['/', '?', '#'])
        .filter(|s| !s.is_empty())
        .collect();
    let host = lower
        .split("://")
        .nth(1)
        .map(|rest| rest.split('/').next().unwrap_or(""))
        .unwrap_or("");
    let host_is = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
    if host_is("tiktok.com") {
        // /@user/video/123 or /@user/photo/123
        if segs.len() >= 3 && segs[0].starts_with('@') && (segs[1] == "video" || segs[1] == "photo")
        {
            let id = segs[2];
            if id.chars().all(|c| c.is_ascii_digit()) && id.len() >= 6 {
                return Some((
                    "tiktok".into(),
                    segs[0].trim_start_matches('@').to_lowercase(),
                    id.into(),
                ));
            }
        }
        return None;
    }
    if host_is("x.com") || host_is("twitter.com") {
        // /user/status/123
        if segs.len() >= 3 && segs[1] == "status" {
            let id = segs[2];
            if id.chars().all(|c| c.is_ascii_digit()) && id.len() >= 6 {
                return Some(("x".into(), segs[0].to_lowercase(), id.into()));
            }
        }
        return None;
    }
    if host_is("instagram.com") {
        // Instagram URL shortcodes are NOT the numeric media IDs
        // profile pulls log by; logging them would never match
        // and could skip nothing. Do not log IG singles.
        return None;
    }
    if host_is("facebook.com") {
        // /user/videos/123 or /user/posts/123
        if segs.len() >= 3 && (segs[1] == "videos" || segs[1] == "posts") {
            let id = segs[2];
            if id.chars().all(|c| c.is_ascii_digit()) && id.len() >= 6 {
                return Some(("facebook".into(), segs[0].to_lowercase(), id.into()));
            }
        }
        return None;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        init_schema_on(&conn).unwrap();
        conn
    }

    fn entry(id: &str, quality: &str, at: i64) -> DownloadLogEntry {
        DownloadLogEntry {
            media_id: id.into(),
            platform: "TikTok".into(),
            profile: "@Creator".into(),
            media_kind: "videos".into(),
            format: "mp4".into(),
            quality: quality.into(),
            downloaded_at: at,
            status: "landed".into(),
            source: "gallery-dl".into(),
        }
    }

    #[test]
    fn log_compare_only_new_and_clear_is_scoped() {
        let conn = mem();
        record_entries_on(
            &conn,
            &[entry("111111", "best", 100), entry("222222", "best", 200)],
        )
        .unwrap();
        // Re-record same + one new: total grows by exactly one.
        record_entries_on(
            &conn,
            &[entry("111111", "best", 300), entry("333333", "best", 300)],
        )
        .unwrap();
        let s = summary_on(&conn, "tiktok", "creator").unwrap();
        assert_eq!(s.total, 3);
        // Earliest downloaded_at kept.
        let es = entries_on(&conn, "tiktok", "creator", 10, 0).unwrap();
        assert_eq!(es[0].media_id, "333333");
        assert_eq!(
            es.iter()
                .find(|e| e.media_id == "111111")
                .unwrap()
                .downloaded_at,
            100
        );
        // Other profile untouched by clear.
        let mut other = entry("999999", "best", 100);
        other.profile = "someoneelse".into();
        record_entries_on(&conn, &[other]).unwrap();
        assert_eq!(clear_on(&conn, "tiktok", "creator").unwrap(), 3);
        assert_eq!(summary_on(&conn, "tiktok", "creator").unwrap().total, 0);
        assert_eq!(summary_on(&conn, "tiktok", "someoneelse").unwrap().total, 1);
        // Clear leaves seeded marker so legacy seeding cannot resurrect.
        assert!(is_seeded_on(&conn, "tiktok", "creator").unwrap());
    }

    #[test]
    fn quality_upgrade_redownloads_same_or_lower_skips() {
        assert!(should_redownload("720p", "1080p"));
        assert!(should_redownload("720p", "best"));
        assert!(!should_redownload("1080p", "1080p"));
        assert!(!should_redownload("best", "1080p"));
        assert!(should_redownload("", "best"));
        let conn = mem();
        record_entries_on(&conn, &[entry("111111", "720p", 100)]).unwrap();
        // Quality only rises on re-record.
        record_entries_on(&conn, &[entry("111111", "360p", 200)]).unwrap();
        let es = entries_on(&conn, "tiktok", "creator", 10, 0).unwrap();
        assert_eq!(es[0].quality, "720p");
        let below = below_quality_ids_on(&conn, "tiktok", "creator", "best").unwrap();
        assert!(below.contains("111111"));
    }

    #[test]
    fn export_import_roundtrip_and_bad_file_changes_nothing() {
        let conn = mem();
        record_entries_on(&conn, &[entry("111111", "best", 100)]).unwrap();
        let json = export_json_on(&conn, 999).unwrap();
        let conn2 = mem();
        assert_eq!(import_json_on(&conn2, &json).unwrap(), 1);
        assert_eq!(summary_on(&conn2, "tiktok", "creator").unwrap().total, 1);
        assert!(import_json_on(&conn2, "{not json").is_err());
        assert_eq!(summary_on(&conn2, "tiktok", "creator").unwrap().total, 1);
    }

    #[test]
    fn central_archive_merge_and_purge() {
        let dir = std::env::temp_dir().join(format!(
            "dl_log_test_{}",
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let gdl = dir.join("a.sqlite3");
        assert_eq!(
            merge_gdl_archive_entries(&gdl, &["tiktok 111111".into(), "tiktok 222222".into()]),
            2
        );
        // Idempotent merge (seeding twice adds nothing).
        assert_eq!(
            merge_gdl_archive_entries(&gdl, &["tiktok 111111".into()]),
            0
        );
        let ids: HashSet<String> = ["111111".to_string()].into_iter().collect();
        let extract = |e: &str| e.split_whitespace().last().map(|s| s.to_string());
        assert_eq!(purge_gdl_archive_ids(&gdl, &ids, extract), 1);
        assert_eq!(read_gdl_archive_entries(&gdl), vec!["tiktok 222222"]);
        let txt = dir.join("a.txt");
        assert_eq!(
            merge_ytdlp_archive_entries(&txt, &["tiktok 111111".into()]),
            1
        );
        assert_eq!(
            merge_ytdlp_archive_entries(&txt, &["tiktok 111111".into()]),
            0
        );
        assert_eq!(purge_ytdlp_archive_ids(&txt, &ids, extract), 1);
        assert!(read_ytdlp_archive_entries(&txt).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_rejects_injection_and_bad_stage() {
        let conn = mem();
        let bad_id = r#"{"version":1,"exported_at":1,"entries":[{"mediaId":"1' or True or '","platform":"tiktok","profile":"c","mediaKind":"videos","format":"mp4","quality":"best","downloadedAt":1,"status":"landed","source":"import"}],"archives":[]}"#;
        assert!(import_json_on(&conn, bad_id).is_err());
        let bad_stage = r#"{"version":1,"exported_at":1,"entries":[],"archives":[{"platform":"tiktok","profile":"c","stage":"all","engine":"gallery-dl","entry":"tiktok1"}]}"#;
        assert!(import_json_on(&conn, bad_stage).is_err());
        assert_eq!(summary_on(&conn, "tiktok", "c").unwrap().total, 0);
        // Audio/unknown quality never ranks as best.
        assert_eq!(quality_rank("audio"), 0);
        assert!(should_redownload("audio", "best"));
    }

    #[test]
    fn single_download_identity_provable_only() {
        assert_eq!(
            parse_single_download_identity(
                "https://www.tiktok.com/@Creator/video/7345678901234567890"
            ),
            Some((
                "tiktok".into(),
                "creator".into(),
                "7345678901234567890".into()
            ))
        );
        assert_eq!(
            parse_single_download_identity("https://x.com/someone/status/1234567890123456789"),
            Some(("x".into(), "someone".into(), "1234567890123456789".into()))
        );
        // IG shortcodes are not numeric media IDs: never logged.
        assert_eq!(
            parse_single_download_identity("https://www.instagram.com/creator/reel/ABC123/"),
            None
        );
        // Lookalike hosts never match.
        assert_eq!(
            parse_single_download_identity("https://max.com/someone/status/1234567890123456789"),
            None
        );
        // Bare reel: creator not provable, never guess.
        assert_eq!(
            parse_single_download_identity("https://www.instagram.com/reel/ABC123/"),
            None
        );
        assert_eq!(
            parse_single_download_identity("https://www.youtube.com/watch?v=abc"),
            None
        );
    }
}
