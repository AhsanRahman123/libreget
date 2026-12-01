use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::StreamExt;
use serde::{Deserialize, Serialize};
use tauri::Manager;
use tauri_plugin_libreget_android::{InstallApkResult, LibreGetAndroidExt};
use tokio::io::AsyncWriteExt;

const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/OpenSelena/libreget/releases/latest";
const MAX_APK_SIZE_BYTES: u64 = 512 * 1024 * 1024;
const ALLOWED_URL_PREFIXES: &[&str] = &[
    "https://github.com/OpenSelena/libreget/",
    "https://objects.githubusercontent.com/",
    "https://release-assets.githubusercontent.com/",
];

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AndroidUpdateInfo {
    pub available: bool,
    pub version: Option<String>,
    pub body: Option<String>,
    pub asset_name: Option<String>,
    pub download_url: Option<String>,
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GitHubReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
struct GitHubReleaseResponse {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GitHubReleaseAsset>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SemverTuple {
    major: u64,
    minor: u64,
    patch: u64,
    is_prerelease: bool,
}

fn parse_semver(raw: &str) -> Option<(SemverTuple, String)> {
    let trimmed = raw.trim().trim_start_matches('v').trim_start_matches('V');
    if trimmed.is_empty() {
        return None;
    }
    let without_build = trimmed.split('+').next()?.trim();
    let (core, is_prerelease) = match without_build.split_once('-') {
        Some((c, pre)) if !pre.is_empty() => (c, true),
        _ => (without_build, false),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((
        SemverTuple {
            major,
            minor,
            patch,
            is_prerelease,
        },
        trimmed.to_string(),
    ))
}

pub fn is_newer_version(current: &str, candidate: &str) -> Option<String> {
    let (cur, _) = parse_semver(current)?;
    let (cand, clean_cand) = parse_semver(candidate)?;
    let cur_nums = (cur.major, cur.minor, cur.patch);
    let cand_nums = (cand.major, cand.minor, cand.patch);
    let graduated = cand_nums == cur_nums && cur.is_prerelease && !cand.is_prerelease;
    if cand_nums > cur_nums || graduated {
        Some(clean_cand)
    } else {
        None
    }
}

pub fn is_allowed_download_url(url: &str) -> bool {
    ALLOWED_URL_PREFIXES
        .iter()
        .any(|prefix| url.starts_with(prefix))
}

pub fn select_apk_asset<'a>(
    assets: &'a [GitHubReleaseAsset],
    supported_abis: &[String],
) -> Option<&'a GitHubReleaseAsset> {
    let apk_assets: Vec<&GitHubReleaseAsset> = assets
        .iter()
        .filter(|asset| {
            asset.name.to_ascii_lowercase().ends_with(".apk")
                && is_allowed_download_url(&asset.browser_download_url)
        })
        .collect();

    if apk_assets.is_empty() {
        return None;
    }

    for abi in supported_abis {
        let needle = abi.trim().to_ascii_lowercase();
        if needle.is_empty() {
            continue;
        }
        if let Some(matched) = apk_assets
            .iter()
            .copied()
            .find(|asset| asset.name.to_ascii_lowercase().contains(&needle))
        {
            return Some(matched);
        }
    }

    if let Some(universal) = apk_assets
        .iter()
        .copied()
        .find(|asset| asset.name.to_ascii_lowercase().contains("universal"))
    {
        return Some(universal);
    }

    const KNOWN_ABIS: &[&str] = &["arm64-v8a", "armeabi-v7a", "x86_64", "x86"];
    apk_assets.into_iter().find(|asset| {
        let lower = asset.name.to_ascii_lowercase();
        !KNOWN_ABIS.iter().any(|known| lower.contains(known))
    })
}

pub fn sanitize_apk_filename(raw: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("libreget-update.apk");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.to_ascii_lowercase().ends_with(".apk") && cleaned.len() > 4 {
        cleaned
    } else {
        "libreget-update.apk".to_string()
    }
}

fn build_http_client(timeout: Duration) -> Result<reqwest::Client, String> {
    libreget_core::core::http_client::apply_global_proxy(reqwest::Client::builder())
        .user_agent(format!("LibreGet/{} (Android)", env!("CARGO_PKG_VERSION")))
        .timeout(timeout)
        .build()
        .map_err(|e| format!("Failed to initialize HTTP client: {}", e))
}

async fn cleanup_stale_apks(dir: &Path, keep_name: &str) {
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str != keep_name {
            let _ = tokio::fs::remove_file(entry.path()).await;
        }
    }
}

#[tauri::command]
pub async fn check_android_update(app: tauri::AppHandle) -> Result<AndroidUpdateInfo, String> {
    let caps = app
        .libreget_android()
        .get_runtime_capabilities()
        .await
        .unwrap_or_default();
    if caps.is_play_store_install {
        return Ok(AndroidUpdateInfo::default());
    }

    let client = build_http_client(Duration::from_secs(15))?;
    let response = client
        .get(GITHUB_LATEST_RELEASE_URL)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("Failed to check updates: {}", e))?;

    if !response.status().is_success() {
        return Err(format!(
            "GitHub release check returned HTTP {}",
            response.status()
        ));
    }

    let release: GitHubReleaseResponse = response
        .json()
        .await
        .map_err(|e| format!("Failed to parse release metadata: {}", e))?;

    if release.draft || release.prerelease {
        return Ok(AndroidUpdateInfo::default());
    }

    let current_ver = env!("CARGO_PKG_VERSION");
    let Some(next_version) = is_newer_version(current_ver, &release.tag_name) else {
        return Ok(AndroidUpdateInfo::default());
    };

    let abis = if caps.supported_abis.is_empty() && !caps.primary_abi.is_empty() {
        vec![caps.primary_abi]
    } else {
        caps.supported_abis
    };

    let Some(asset) = select_apk_asset(&release.assets, &abis) else {
        return Ok(AndroidUpdateInfo::default());
    };

    Ok(AndroidUpdateInfo {
        available: true,
        version: Some(next_version),
        body: release.body.filter(|b| !b.trim().is_empty()),
        asset_name: Some(asset.name.clone()),
        download_url: Some(asset.browser_download_url.clone()),
        size_bytes: asset.size,
    })
}

#[tauri::command]
pub async fn install_android_update(
    app: tauri::AppHandle,
    download_url: String,
    asset_name: Option<String>,
    size_bytes: Option<u64>,
) -> Result<InstallApkResult, String> {
    let caps = app
        .libreget_android()
        .get_runtime_capabilities()
        .await
        .unwrap_or_default();
    if caps.is_play_store_install {
        return Err("In-app APK updates are disabled for Google Play builds.".to_string());
    }

    if !is_allowed_download_url(&download_url) {
        return Err("Refusing update download from untrusted host.".to_string());
    }

    let cache_dir = app
        .path()
        .app_cache_dir()
        .map_err(|e| format!("Failed to resolve Android cache directory: {}", e))?;
    let updates_dir = cache_dir.join("updates");
    tokio::fs::create_dir_all(&updates_dir)
        .await
        .map_err(|e| format!("Failed to create updates directory: {}", e))?;

    let raw_name = asset_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| download_url.rsplit('/').next())
        .unwrap_or("libreget-update.apk");
    let safe_name = sanitize_apk_filename(raw_name);
    let dest_path: PathBuf = updates_dir.join(&safe_name);

    let already_cached = match (tokio::fs::metadata(&dest_path).await, size_bytes) {
        (Ok(meta), Some(expected)) if expected > 0 => meta.is_file() && meta.len() == expected,
        (Ok(meta), None) => meta.is_file() && meta.len() > 1_024 * 1_024,
        _ => false,
    };

    if !already_cached {
        cleanup_stale_apks(&updates_dir, "").await;
        let part_path = updates_dir.join(format!("{}.part", safe_name));
        let client = build_http_client(Duration::from_secs(300))?;
        let response = client
            .get(&download_url)
            .send()
            .await
            .map_err(|e| format!("Failed to download APK update: {}", e))?;

        if !response.status().is_success() {
            return Err(format!(
                "APK download failed with HTTP {}",
                response.status()
            ));
        }

        if let Some(len) = response.content_length() {
            if len > MAX_APK_SIZE_BYTES {
                return Err("APK update exceeds maximum allowed file size.".to_string());
            }
        }

        let mut file = tokio::fs::File::create(&part_path)
            .await
            .map_err(|e| format!("Failed to create temporary APK file: {}", e))?;
        let mut downloaded: u64 = 0;
        let mut stream = response.bytes_stream();

        while let Some(chunk_res) = stream.next().await {
            let chunk = chunk_res.map_err(|e| format!("APK download interrupted: {}", e))?;
            downloaded = downloaded.saturating_add(chunk.len() as u64);
            if downloaded > MAX_APK_SIZE_BYTES {
                drop(file);
                let _ = tokio::fs::remove_file(&part_path).await;
                return Err("APK update exceeds maximum allowed file size.".to_string());
            }
            file.write_all(&chunk)
                .await
                .map_err(|e| format!("Failed to write APK file: {}", e))?;
        }

        file.flush()
            .await
            .map_err(|e| format!("Failed to flush APK file: {}", e))?;
        drop(file);

        if let Some(expected) = size_bytes {
            if expected > 0 && downloaded != expected {
                let _ = tokio::fs::remove_file(&part_path).await;
                return Err(format!(
                    "Downloaded APK size mismatch (expected {} bytes, got {})",
                    expected, downloaded
                ));
            }
        }

        tokio::fs::rename(&part_path, &dest_path)
            .await
            .map_err(|e| format!("Failed to finalize APK file: {}", e))?;
    }

    cleanup_stale_apks(&updates_dir, &safe_name).await;
    let path_str = dest_path.to_string_lossy().to_string();
    app.libreget_android().install_apk(&path_str).await
}

#[cfg(test)]
mod tests {
    use super::{
        is_allowed_download_url, is_newer_version, sanitize_apk_filename, select_apk_asset,
        GitHubReleaseAsset,
    };

    fn asset(name: &str) -> GitHubReleaseAsset {
        GitHubReleaseAsset {
            name: name.to_string(),
            browser_download_url: format!(
                "https://github.com/OpenSelena/libreget/releases/download/v1.1.0/{}",
                name
            ),
            size: Some(42_000_000),
        }
    }

    #[test]
    fn compares_semver_versions_correctly() {
        let beta = Some("1.0.1-beta.1".to_string());
        assert_eq!(
            is_newer_version("1.0.0", "v1.0.1"),
            Some("1.0.1".to_string())
        );
        assert_eq!(
            is_newer_version("1.0.0-rc.1", "v1.0.0"),
            Some("1.0.0".to_string())
        );
        assert_eq!(is_newer_version("1.0.0", "v1.0.0"), None);
        assert_eq!(is_newer_version("1.2.0", "v1.1.9"), None);
        assert_eq!(is_newer_version("1.0.0", "v1.0.1-beta.1"), beta);
    }

    #[test]
    fn selects_matching_abi_then_universal_apk() {
        let assets = vec![
            asset("LibreGet_1.1.0_android-armeabi-v7a.apk"),
            asset("LibreGet_1.1.0_android-arm64-v8a.apk"),
            asset("LibreGet_1.1.0_android-universal.apk"),
            asset("LibreGet_1.1.0_android.aab"),
        ];

        let abis = vec!["arm64-v8a".to_string(), "armeabi-v7a".to_string()];
        let arm64 = select_apk_asset(&assets, &abis);
        assert_eq!(arm64.unwrap().name, "LibreGet_1.1.0_android-arm64-v8a.apk");

        let x86 = select_apk_asset(&assets, &["x86_64".to_string()]);
        assert_eq!(x86.unwrap().name, "LibreGet_1.1.0_android-universal.apk");
    }

    #[test]
    fn rejects_untrusted_urls_and_sanitizes_filenames() {
        assert!(is_allowed_download_url(
            "https://github.com/OpenSelena/libreget/releases/download/v1.0.1/app.apk"
        ));
        assert!(!is_allowed_download_url(
            "https://evil.example.com/LibreGet.apk"
        ));
        assert_eq!(
            sanitize_apk_filename("../../evil/LibreGet 1.1.apk"),
            "LibreGet_1.1.apk"
        );
        assert_eq!(
            sanitize_apk_filename("not-an-apk.txt"),
            "libreget-update.apk"
        );
    }
}
