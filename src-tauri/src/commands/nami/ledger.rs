use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

use crate::core::db;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NamiMediaRecord {
    pub id: String,
    pub platform: String,
    pub post_id: String,
    pub author: Option<String>,
    pub url: String,
    pub file_path: String,
    pub file_size: Option<u64>,
    pub sha256: Option<String>,
    pub downloaded_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReconcileResult {
    pub checked: usize,
    pub removed: usize,
}

pub fn init_schema_on(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS nami_media (
            id TEXT PRIMARY KEY,
            platform TEXT NOT NULL,
            post_id TEXT NOT NULL,
            author TEXT,
            url TEXT,
            file_path TEXT NOT NULL,
            file_size INTEGER,
            sha256 TEXT,
            downloaded_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_nami_media_platform ON nami_media(platform);
        CREATE INDEX IF NOT EXISTS idx_nami_media_post_id ON nami_media(platform, post_id);
        CREATE INDEX IF NOT EXISTS idx_nami_media_author ON nami_media(author);",
    )
}

pub fn init() {
    let _ = db::with_conn(|conn| init_schema_on(conn));
}

/// Extract a post ID from a filename stem. yt-dlp's template embeds the
/// ID in brackets (`Best Experience ever  [7692879210150464788]` — note
/// the double space left where an emoji was stripped from the title);
/// the old split-and-take-last logic returned `[7692879210150464788]`
/// WITH the brackets, so ID lookups never matched. gallery-dl names put
/// the bare ID first or last (`7714294876954791169 TikTok video
/// #7714294876954791169`, `7483880608121294087_01 ...`).
pub fn extract_post_id(stem: &str) -> String {
    if let Some(start) = stem.rfind('[') {
        if let Some(end) = stem[start..].find(']') {
            let inner = stem[start + 1..start + end].trim();
            if !inner.is_empty() {
                return inner.to_string();
            }
        }
    }
    let last = stem.split(['_', '-', ' ']).last().unwrap_or(stem);
    last.trim_matches(|c| c == '[' || c == ']').to_string()
}

/// Find a file directly inside `dir` (a stage folder) whose filename
/// carries `post_id` — either bracketed (`[id]`) or as an exact token.
pub fn find_file_by_post_id(dir: &Path, post_id: &str) -> Option<PathBuf> {
    if post_id.is_empty() {
        return None;
    }
    let bracketed = format!("[{}]", post_id);
    let mut matches: Vec<PathBuf> = Vec::new();
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
        if name.contains(&bracketed) || extract_post_id(stem) == post_id {
            matches.push(path);
        }
    }
    matches.sort();
    matches.into_iter().next()
}

/// Resolve a stored history path to a file that actually exists. The
/// stored path wins when it exists (it is the verbatim path the engine
/// reported at download time). When it misses — e.g. an older entry
/// stored a reconstructed name with a single space where the real file
/// has a double space after emoji stripping — fall back to locating the
/// file in the same stage folder by its post ID before giving up.
pub fn resolve_existing_path(file_path: &str, post_id: &str) -> Option<PathBuf> {
    let stored = Path::new(file_path);
    if stored.exists() {
        return Some(stored.to_path_buf());
    }
    let dir = stored.parent()?;
    find_file_by_post_id(dir, post_id)
}

pub fn record_media_on(conn: &Connection, record: &NamiMediaRecord) -> rusqlite::Result<()> {
    init_schema_on(conn)?;
    // file_path is stored VERBATIM as the caller passes it. Callers pass
    // the exact on-disk path the engine reported (gallery-dl's
    // `--exec echo FILE_OK:{_path}` / yt-dlp's `Destination:` line) —
    // never a name reconstructed from title + ID, which loses details
    // like the double space left where an emoji was stripped and made
    // History Open report "does not exist" for a file that was there.
    conn.execute(
        "INSERT OR REPLACE INTO nami_media (id, platform, post_id, author, url, file_path, file_size, sha256, downloaded_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            record.id,
            record.platform.to_lowercase(),
            record.post_id,
            record.author,
            record.url,
            record.file_path,
            record.file_size.map(|s| s as i64),
            record.sha256,
            record.downloaded_at,
        ],
    )?;
    Ok(())
}

pub fn record_media(record: &NamiMediaRecord) -> Result<(), String> {
    db::with_conn(|conn| record_media_on(conn, record))
        .ok_or_else(|| "Failed to access SQLite database".to_string())
}

pub fn has_media_on(conn: &Connection, platform: &str, post_id: &str) -> rusqlite::Result<bool> {
    init_schema_on(conn)?;
    let mut stmt = conn
        .prepare_cached("SELECT 1 FROM nami_media WHERE platform = ?1 AND post_id = ?2 LIMIT 1")?;
    let exists = stmt.exists(params![platform.to_lowercase(), post_id])?;
    Ok(exists)
}

pub fn has_media(platform: &str, post_id: &str) -> bool {
    db::with_conn(|conn| has_media_on(conn, platform, post_id)).unwrap_or(false)
}

pub fn get_history_on(
    conn: &Connection,
    platform: Option<&str>,
    limit: u32,
    offset: u32,
) -> rusqlite::Result<Vec<NamiMediaRecord>> {
    init_schema_on(conn)?;
    let mut records = Vec::new();

    if let Some(p) = platform {
        let mut stmt = conn.prepare_cached(
            "SELECT id, platform, post_id, author, url, file_path, file_size, sha256, downloaded_at
             FROM nami_media
             WHERE platform = ?1
             ORDER BY downloaded_at DESC
             LIMIT ?2 OFFSET ?3",
        )?;
        let rows = stmt.query_map(params![p.to_lowercase(), limit, offset], row_to_record)?;
        for row in rows {
            records.push(row?);
        }
    } else {
        let mut stmt = conn.prepare_cached(
            "SELECT id, platform, post_id, author, url, file_path, file_size, sha256, downloaded_at
             FROM nami_media
             ORDER BY downloaded_at DESC
             LIMIT ?1 OFFSET ?2",
        )?;
        let rows = stmt.query_map(params![limit, offset], row_to_record)?;
        for row in rows {
            records.push(row?);
        }
    }

    // History Open/Folder feed the returned file_path straight to the OS
    // opener, so every record must resolve to a file that exists. When
    // the stored path misses, locate the file in its stage folder by
    // post ID and repair the stored row so the fix sticks.
    for record in records.iter_mut() {
        if !Path::new(&record.file_path).exists() {
            if let Some(found) = resolve_existing_path(&record.file_path, &record.post_id) {
                let found_str = found.to_string_lossy().to_string();
                let _ = conn.execute(
                    "UPDATE nami_media SET file_path = ?1 WHERE id = ?2",
                    params![found_str, record.id],
                );
                record.file_path = found_str;
            }
        }
    }

    Ok(records)
}

pub fn get_history(
    platform: Option<&str>,
    limit: u32,
    offset: u32,
) -> Result<Vec<NamiMediaRecord>, String> {
    db::with_conn(|conn| get_history_on(conn, platform, limit, offset))
        .ok_or_else(|| "Failed to query history from database".to_string())
}

pub fn delete_record_on(conn: &Connection, id: &str) -> rusqlite::Result<bool> {
    init_schema_on(conn)?;
    let rows = conn.execute("DELETE FROM nami_media WHERE id = ?1", params![id])?;
    Ok(rows > 0)
}

pub fn delete_record(id: &str) -> Result<bool, String> {
    db::with_conn(|conn| delete_record_on(conn, id))
        .ok_or_else(|| "Failed to delete record from database".to_string())
}

fn scan_and_index_nami_dir(conn: &Connection, base_dir: &Path) -> rusqlite::Result<usize> {
    if !base_dir.exists() {
        return Ok(0);
    }

    let mut added = 0;
    let mut exists_stmt =
        conn.prepare_cached("SELECT 1 FROM nami_media WHERE file_path = ?1 LIMIT 1")?;
    let mut insert_stmt = conn.prepare_cached(
        "INSERT OR IGNORE INTO nami_media (id, platform, post_id, author, url, file_path, file_size, sha256, downloaded_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )?;

    let mut stack = vec![(base_dir.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > 4 {
            continue;
        }
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push((path, depth + 1));
            } else if path.is_file() {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                // Audio extensions (m4a/mp3/...) must be included:
                // TikTok photo posts download as audio tracks, and the
                // old image/video-only list meant Reconcile Disk could
                // never re-index them — a deleted-on-mismatch .m4a entry
                // was gone for good even though the file was on disk.
                if matches!(
                    ext.as_str(),
                    "jpg"
                        | "jpeg"
                        | "png"
                        | "webp"
                        | "gif"
                        | "bmp"
                        | "jfif"
                        | "heic"
                        | "avif"
                        | "tiff"
                        | "mp4"
                        | "mov"
                        | "webm"
                        | "mkv"
                        | "avi"
                        | "m4v"
                        | "ts"
                        | "m4a"
                        | "mp3"
                        | "aac"
                        | "opus"
                        | "ogg"
                ) {
                    let path_str = path.to_string_lossy().to_string();
                    if !exists_stmt.exists(params![&path_str])? {
                        let meta = fs::metadata(&path).ok();
                        let size = meta.as_ref().map(|m| m.len() as i64);
                        let downloaded_at = meta
                            .as_ref()
                            .and_then(|m| m.modified().ok())
                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|d| d.as_secs() as i64)
                            .unwrap_or_else(|| chrono::Utc::now().timestamp());

                        let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                        let stem = path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or(file_name);
                        let post_id = extract_post_id(stem);

                        let mut platform = "nami".to_string();
                        let mut author = None;

                        if let Ok(rel) = path.strip_prefix(base_dir) {
                            let comps: Vec<_> = rel
                                .components()
                                .map(|c| c.as_os_str().to_string_lossy().to_string())
                                .collect();
                            if comps.len() >= 2 {
                                platform = comps[0].clone();
                                author = Some(comps[1].clone());
                            } else if comps.len() == 1 {
                                platform = comps[0].clone();
                            }
                        }

                        let id = format!("{}_{}", platform.to_lowercase(), stem);
                        insert_stmt.execute(params![
                            id,
                            platform.to_lowercase(),
                            post_id,
                            author,
                            "",
                            path_str,
                            size,
                            Option::<String>::None,
                            downloaded_at,
                        ])?;
                        added += 1;
                    }
                }
            }
        }
    }

    Ok(added)
}

/// Repair a stored file_path corrupted by the old exec-output parsing
/// bug, which produced values like
/// `C:\...\photos\"C:\...\photos\file.jpg` (a quoted absolute path joined
/// onto the stage folder). If the value contains a quote followed by
/// something that looks like an absolute path, keep only that absolute
/// tail; also strip stray surrounding quotes. Clean paths pass through
/// unchanged.
pub fn clean_stored_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(qpos) = trimmed.rfind('"') {
        let tail = trimmed[qpos + 1..].trim();
        let looks_absolute = Path::new(tail).is_absolute()
            || tail.starts_with('/')
            || tail.starts_with('\\')
            || (tail.len() > 2 && tail.as_bytes()[1] == b':' && tail.as_bytes()[2] == b'\\');
        if looks_absolute {
            return tail.trim_end_matches('"').to_string();
        }
    }
    trimmed.trim_matches('"').to_string()
}

pub fn reconcile_disk_on(
    conn: &Connection,
    scan_root: Option<&Path>,
) -> rusqlite::Result<ReconcileResult> {
    init_schema_on(conn)?;
    let mut stmt = conn.prepare_cached("SELECT id, post_id, file_path FROM nami_media")?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;

    let mut to_delete = Vec::new();
    let mut to_repair: Vec<(String, String)> = Vec::new();
    let mut checked = 0;

    for row in rows {
        let (id, post_id, file_path) = row?;
        checked += 1;
        let p = Path::new(&file_path);
        if !p.exists() {
            // Before declaring the file gone, try the post-ID fallback:
            // a stored name that differs from the real on-disk name
            // (e.g. single space vs the double space left by emoji
            // stripping) must be repaired, not deleted — deleting it is
            // why Reconcile Disk never fixed the "does not exist" entry.
            match resolve_existing_path(&file_path, &post_id) {
                Some(found) => to_repair.push((id, found.to_string_lossy().to_string())),
                None => to_delete.push(id),
            }
        }
    }

    for (id, found) in to_repair {
        conn.execute(
            "UPDATE nami_media SET file_path = ?1 WHERE id = ?2",
            params![found, id],
        )?;
    }

    let removed = to_delete.len();
    for id in to_delete {
        conn.execute("DELETE FROM nami_media WHERE id = ?1", params![id])?;
    }

    // Rescan ONLY the Nami root under the currently configured
    // output_directory. The previous hardcoded candidate list
    // (download_dir\Nami, %USERPROFILE%\Downloads\Nami) scanned stale
    // locations after the user changed the output folder and missed the
    // real one; it is gone entirely.
    if let Some(root) = scan_root {
        if root.exists() {
            checked += scan_and_index_nami_dir(conn, root)?;
        }
    }

    Ok(ReconcileResult { checked, removed })
}

pub fn reconcile_disk() -> Result<ReconcileResult, String> {
    let scan_root = super::nami_load_app_settings()
        .ok()
        .and_then(|s| s.output_directory)
        .filter(|d| !d.trim().is_empty())
        .map(|d| PathBuf::from(d).join("Nami"));
    db::with_conn(|conn| reconcile_disk_on(conn, scan_root.as_deref()))
        .ok_or_else(|| "Failed to reconcile disk with database".to_string())
}

fn row_to_record(row: &rusqlite::Row) -> rusqlite::Result<NamiMediaRecord> {
    let size_raw: Option<i64> = row.get(6)?;
    let raw_path: String = row.get(5)?;
    Ok(NamiMediaRecord {
        id: row.get(0)?,
        platform: row.get(1)?,
        post_id: row.get(2)?,
        author: row.get(3)?,
        url: row.get(4)?,
        // History entries must resolve to the item's true on-disk folder;
        // repair values corrupted by the old quoted-path bug on read.
        file_path: clean_stored_path(&raw_path),
        file_size: size_raw.map(|s| s as u64),
        sha256: row.get(7)?,
        downloaded_at: row.get(8)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_record_and_has_media() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema_on(&conn).unwrap();

        let record = NamiMediaRecord {
            id: "tiktok_123456789".to_string(),
            platform: "tiktok".to_string(),
            post_id: "123456789".to_string(),
            author: Some("creator".to_string()),
            url: "https://www.tiktok.com/@creator/video/123456789".to_string(),
            file_path: "/downloads/Nami/TikTok/creator/video.mp4".to_string(),
            file_size: Some(10485760),
            sha256: Some("abcdef123456".to_string()),
            downloaded_at: 1731280000,
        };

        assert!(!has_media_on(&conn, "tiktok", "123456789").unwrap());
        record_media_on(&conn, &record).unwrap();
        assert!(has_media_on(&conn, "tiktok", "123456789").unwrap());
        assert!(has_media_on(&conn, "TikTok", "123456789").unwrap());
        assert!(!has_media_on(&conn, "instagram", "123456789").unwrap());
    }

    #[test]
    fn test_get_history_pagination_and_filter() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema_on(&conn).unwrap();

        for i in 1..=5 {
            let record = NamiMediaRecord {
                id: format!("instagram_{}", i),
                platform: "instagram".to_string(),
                post_id: format!("{}", i),
                author: Some("ig_creator".to_string()),
                url: format!("https://instagram.com/p/{}", i),
                file_path: format!("/downloads/{}.jpg", i),
                file_size: Some(5000),
                sha256: None,
                downloaded_at: 1731280000 + i,
            };
            record_media_on(&conn, &record).unwrap();
        }

        let history = get_history_on(&conn, Some("instagram"), 3, 0).unwrap();
        assert_eq!(history.len(), 3);
        assert_eq!(history[0].id, "instagram_5");
        assert_eq!(history[1].id, "instagram_4");
        assert_eq!(history[2].id, "instagram_3");

        let paged = get_history_on(&conn, Some("instagram"), 3, 3).unwrap();
        assert_eq!(paged.len(), 2);
        assert_eq!(paged[0].id, "instagram_2");
        assert_eq!(paged[1].id, "instagram_1");
    }

    #[test]
    fn test_clean_stored_path_repairs_concatenated_paths() {
        // The exact corruption shape: stage folder + stray quote + the
        // full absolute path appended to itself.
        let bad = "C:\\Users\\x\\Downloads\\Nami\\TikTok\\creator\\photos\\\"C:\\Users\\x\\Downloads\\Nami\\TikTok\\creator\\photos\\a.jpg";
        assert_eq!(
            clean_stored_path(bad),
            "C:\\Users\\x\\Downloads\\Nami\\TikTok\\creator\\photos\\a.jpg"
        );
        // Unix-style corrupted value.
        let bad_unix = "/dl/Nami/TikTok/creator/photos\"/dl/Nami/TikTok/creator/photos/a.jpg";
        assert_eq!(
            clean_stored_path(bad_unix),
            "/dl/Nami/TikTok/creator/photos/a.jpg"
        );
        // Clean paths pass through untouched.
        assert_eq!(
            clean_stored_path("/dl/Nami/TikTok/creator/photos/a.jpg"),
            "/dl/Nami/TikTok/creator/photos/a.jpg"
        );
        assert_eq!(
            clean_stored_path("C:\\dl\\Nami\\a.jpg"),
            "C:\\dl\\Nami\\a.jpg"
        );
    }

    #[test]
    fn test_reconcile_scans_only_configured_base() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema_on(&conn).unwrap();

        let root = std::env::temp_dir().join(format!(
            "nami_scan_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let media_dir = root.join("TikTok").join("creator").join("photos");
        std::fs::create_dir_all(&media_dir).unwrap();
        std::fs::write(media_dir.join("pic_123.jpg"), b"x").unwrap();

        // Scanning the configured Nami root indexes the file with the
        // platform/author taken from the Nami/<Platform>/<user> shape.
        let res = reconcile_disk_on(&conn, Some(&root)).unwrap();
        assert_eq!(res.checked, 1);
        assert!(has_media_on(&conn, "tiktok", "123").unwrap());

        // With no configured root, nothing is scanned (no hardcoded
        // fallback locations).
        let conn2 = Connection::open_in_memory().unwrap();
        init_schema_on(&conn2).unwrap();
        let res2 = reconcile_disk_on(&conn2, None).unwrap();
        assert_eq!(res2.checked, 0);

        let _ = std::fs::remove_dir_all(&root);
    }

    fn temp_stage_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "nami_ledger_{}_{}",
            tag,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_extract_post_id_strips_brackets() {
        // yt-dlp template name: the ID is bracketed; the old extraction
        // kept the brackets so no ID lookup ever matched.
        assert_eq!(
            extract_post_id("Best Experience ever  [7692879210150464788]"),
            "7692879210150464788"
        );
        assert_eq!(extract_post_id("pic_123"), "123");
        assert_eq!(
            extract_post_id("7714294876954791169 TikTok video #7714294876954791169"),
            "#7714294876954791169"
        );
    }

    #[test]
    fn test_recorded_reported_path_with_double_space_resolves() {
        // The proven failure: title "Best Experience ever ❤️" — the
        // engine stripped the emoji and left a DOUBLE space in the real
        // on-disk name. A ledger entry recorded from the reported path
        // verbatim must come back from history with that exact path,
        // and the path must exist.
        let dir = temp_stage_dir("verbatim");
        let real_name = "Best Experience ever  [7692879210150464788].m4a";
        let real_path = dir.join(real_name);
        std::fs::write(&real_path, b"audio").unwrap();

        let conn = Connection::open_in_memory().unwrap();
        init_schema_on(&conn).unwrap();
        let record = NamiMediaRecord {
            id: "tiktok_7692879210150464788".to_string(),
            platform: "tiktok".to_string(),
            post_id: extract_post_id("Best Experience ever  [7692879210150464788]"),
            author: Some("mumtahinaaaaa".to_string()),
            url: "https://www.tiktok.com/@mumtahinaaaaa".to_string(),
            file_path: real_path.to_string_lossy().to_string(),
            file_size: Some(5),
            sha256: None,
            downloaded_at: 1731280000,
        };
        record_media_on(&conn, &record).unwrap();

        let history = get_history_on(&conn, Some("tiktok"), 10, 0).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(
            history[0].file_path,
            real_path.to_string_lossy().to_string()
        );
        assert!(Path::new(&history[0].file_path).exists());
        assert_eq!(history[0].post_id, "7692879210150464788");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_history_resolution_falls_back_to_post_id() {
        // Stored name is WRONG (single space, the old reconstruction);
        // the real file in the same stage folder has the double space.
        // Resolution must find it by post ID instead of handing the
        // frontend a path that "does not exist".
        let dir = temp_stage_dir("fallback");
        let real_path = dir.join("Best Experience ever  [7692879210150464788].m4a");
        std::fs::write(&real_path, b"audio").unwrap();
        let wrong_path = dir.join("Best Experience ever [7692879210150464788].m4a");
        assert!(!wrong_path.exists());

        // Direct resolver check.
        let resolved = resolve_existing_path(&wrong_path.to_string_lossy(), "7692879210150464788")
            .expect("post-ID fallback must locate the real file");
        assert_eq!(resolved, real_path);

        // End to end through history: the returned (and repaired) path
        // is the real one.
        let conn = Connection::open_in_memory().unwrap();
        init_schema_on(&conn).unwrap();
        let record = NamiMediaRecord {
            id: "tiktok_7692879210150464788".to_string(),
            platform: "tiktok".to_string(),
            post_id: "7692879210150464788".to_string(),
            author: Some("mumtahinaaaaa".to_string()),
            url: "https://www.tiktok.com/@mumtahinaaaaa".to_string(),
            file_path: wrong_path.to_string_lossy().to_string(),
            file_size: Some(5),
            sha256: None,
            downloaded_at: 1731280000,
        };
        record_media_on(&conn, &record).unwrap();
        let history = get_history_on(&conn, Some("tiktok"), 10, 0).unwrap();
        assert_eq!(
            history[0].file_path,
            real_path.to_string_lossy().to_string()
        );
        assert!(Path::new(&history[0].file_path).exists());

        // Reconcile must repair the same mismatch instead of deleting
        // the record (the old behaviour behind "even after Reconcile
        // Disk it still says does not exist").
        let conn2 = Connection::open_in_memory().unwrap();
        init_schema_on(&conn2).unwrap();
        record_media_on(&conn2, &record).unwrap();
        let res = reconcile_disk_on(&conn2, None).unwrap();
        assert_eq!(res.removed, 0);
        assert!(has_media_on(&conn2, "tiktok", "7692879210150464788").unwrap());
        let history2 = get_history_on(&conn2, Some("tiktok"), 10, 0).unwrap();
        assert_eq!(
            history2[0].file_path,
            real_path.to_string_lossy().to_string()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_reconcile_indexes_audio_files_by_post_id() {
        // The .m4a of a TikTok photo post must be indexable by the disk
        // scan, with the bracketed post ID extracted cleanly.
        let conn = Connection::open_in_memory().unwrap();
        init_schema_on(&conn).unwrap();
        let root = temp_stage_dir("scanroot");
        let media_dir = root.join("TikTok").join("mumtahinaaaaa").join("videos");
        std::fs::create_dir_all(&media_dir).unwrap();
        std::fs::write(
            media_dir.join("Best Experience ever  [7692879210150464788].m4a"),
            b"audio",
        )
        .unwrap();

        let res = reconcile_disk_on(&conn, Some(&root)).unwrap();
        assert_eq!(res.checked, 1);
        assert!(has_media_on(&conn, "tiktok", "7692879210150464788").unwrap());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_delete_record() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema_on(&conn).unwrap();

        let record = NamiMediaRecord {
            id: "x_100".to_string(),
            platform: "x".to_string(),
            post_id: "100".to_string(),
            author: Some("user".to_string()),
            url: "https://x.com/user/status/100".to_string(),
            file_path: "/downloads/100.mp4".to_string(),
            file_size: None,
            sha256: None,
            downloaded_at: 1731280000,
        };

        record_media_on(&conn, &record).unwrap();
        assert!(has_media_on(&conn, "x", "100").unwrap());

        assert!(delete_record_on(&conn, "x_100").unwrap());
        assert!(!has_media_on(&conn, "x", "100").unwrap());
        assert!(!delete_record_on(&conn, "x_100").unwrap());
    }

    #[test]
    fn test_reconcile_disk_removes_missing_files() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema_on(&conn).unwrap();

        let temp_dir = std::env::temp_dir().join(format!(
            "nami_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let existing_file = temp_dir.join("present.mp4");
        std::fs::write(&existing_file, "content").unwrap();
        let missing_file = temp_dir.join("missing.mp4");

        let rec_present = NamiMediaRecord {
            id: "rec_1".to_string(),
            platform: "tiktok".to_string(),
            post_id: "p1".to_string(),
            author: None,
            url: "https://tiktok.com/1".to_string(),
            file_path: existing_file.to_string_lossy().to_string(),
            file_size: Some(7),
            sha256: None,
            downloaded_at: 100,
        };
        let rec_missing = NamiMediaRecord {
            id: "rec_2".to_string(),
            platform: "tiktok".to_string(),
            post_id: "p2".to_string(),
            author: None,
            url: "https://tiktok.com/2".to_string(),
            file_path: missing_file.to_string_lossy().to_string(),
            file_size: Some(10),
            sha256: None,
            downloaded_at: 200,
        };

        record_media_on(&conn, &rec_present).unwrap();
        record_media_on(&conn, &rec_missing).unwrap();

        let res = reconcile_disk_on(&conn, None).unwrap();
        assert_eq!(res.checked, 2);
        assert_eq!(res.removed, 1);

        assert!(has_media_on(&conn, "tiktok", "p1").unwrap());
        assert!(!has_media_on(&conn, "tiktok", "p2").unwrap());

        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
