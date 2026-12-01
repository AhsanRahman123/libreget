#![allow(clippy::all)]

use std::fs;
use std::path::{Path, PathBuf};

pub const YTDLP_RELEASE_BASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
pub const GALLERYDL_GITHUB_FALLBACK: &str =
    "https://github.com/mikf/gallery-dl/releases/latest/download";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct EngineStatus {
    pub gallery_dl_path: Option<PathBuf>,
    pub gallery_dl_version: Option<String>,
    pub yt_dlp_path: Option<PathBuf>,
    pub yt_dlp_version: Option<String>,
    pub ready: bool,
}

pub fn get_nami_bin_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("nami").join("bin")
}

pub fn gallery_dl_asset_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "gallery-dl.exe"
    } else {
        "gallery-dl.bin"
    }
}

pub fn yt_dlp_asset_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "yt-dlp.exe"
    } else if cfg!(target_os = "macos") {
        "yt-dlp_macos"
    } else if cfg!(target_arch = "aarch64") {
        "yt-dlp_linux_aarch64"
    } else {
        "yt-dlp_linux"
    }
}

#[cfg(feature = "desktop")]
pub fn get_binary_version(executable_path: &Path) -> Option<String> {
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(executable_path);
    cmd.arg("--version");
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::null());

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }

    match cmd.output() {
        Ok(out) if out.status.success() => {
            let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
            (!v.is_empty()).then_some(v)
        }
        _ => None,
    }
}

#[cfg(feature = "desktop")]
fn resolve_desktop_tool(app_data_dir: &Path, tool: &str) -> Option<PathBuf> {
    let bin_dir = get_nami_bin_dir(app_data_dir);
    let bin_file = if cfg!(target_os = "windows") {
        format!("{tool}.exe")
    } else {
        tool.to_string()
    };
    let local = bin_dir.join(&bin_file);
    if local.exists() {
        return Some(local);
    }

    if let Ok(p) = which::which(tool) {
        return Some(p);
    }

    #[cfg(unix)]
    {
        let common = [
            PathBuf::from("/home/linuxbrew/.linuxbrew/bin").join(tool),
            PathBuf::from("/usr/local/bin").join(tool),
            PathBuf::from("/usr/bin").join(tool),
        ];
        for p in &common {
            if p.exists() {
                return Some(p.clone());
            }
        }
        if let Some(h) = dirs::home_dir() {
            let user_bins = [
                h.join(".linuxbrew/bin").join(tool),
                h.join(".local/bin").join(tool),
            ];
            for p in &user_bins {
                if p.exists() {
                    return Some(p.clone());
                }
            }
        }
    }

    None
}

pub async fn resolve_gallery_dl(app_data_dir: &Path) -> Option<PathBuf> {
    if let Some(runner) = libreget_core::core::external_runner::external_runner() {
        if runner.is_available("gallery-dl").await {
            return Some(PathBuf::from("gallery-dl"));
        }
        #[cfg(not(feature = "desktop"))]
        return None;
    }

    #[cfg(feature = "desktop")]
    {
        if let Some(p) = resolve_desktop_tool(app_data_dir, "gallery-dl") {
            return Some(p);
        }
        libreget_core::core::dependencies::find_tool("gallery-dl").await
    }

    #[cfg(not(feature = "desktop"))]
    {
        let _ = app_data_dir;
        None
    }
}

pub async fn resolve_yt_dlp(app_data_dir: &Path) -> Option<PathBuf> {
    if let Some(runner) = libreget_core::core::external_runner::external_runner() {
        if runner.is_available("yt-dlp").await {
            return Some(PathBuf::from("yt-dlp"));
        }
        #[cfg(not(feature = "desktop"))]
        return None;
    }

    #[cfg(feature = "desktop")]
    {
        if let Some(p) = resolve_desktop_tool(app_data_dir, "yt-dlp") {
            return Some(p);
        }
        libreget_core::core::dependencies::find_tool("yt-dlp").await
    }

    #[cfg(not(feature = "desktop"))]
    {
        let _ = app_data_dir;
        None
    }
}

pub async fn check_engines_status(app_data_dir: &Path) -> EngineStatus {
    if let Some(runner) = libreget_core::core::external_runner::external_runner() {
        let g_ready = runner.is_available("gallery-dl").await;
        let g_ver = if g_ready {
            runner.version("gallery-dl").await
        } else {
            None
        };
        let yt_ready = runner.is_available("yt-dlp").await;
        let yt_ver = if yt_ready {
            runner.version("yt-dlp").await
        } else {
            None
        };
        return EngineStatus {
            gallery_dl_path: g_ready.then(|| PathBuf::from("gallery-dl")),
            gallery_dl_version: g_ver.clone(),
            yt_dlp_path: yt_ready.then(|| PathBuf::from("yt-dlp")),
            yt_dlp_version: yt_ver,
            ready: g_ready && g_ver.is_some(),
        };
    }

    #[cfg(feature = "desktop")]
    {
        let g_path = resolve_gallery_dl(app_data_dir).await;
        let g_ver = match g_path.clone() {
            Some(p) => tokio::task::spawn_blocking(move || get_binary_version(&p))
                .await
                .ok()
                .flatten(),
            None => None,
        };
        let yt_path = resolve_yt_dlp(app_data_dir).await;
        let yt_ver = match yt_path.clone() {
            Some(p) => tokio::task::spawn_blocking(move || get_binary_version(&p))
                .await
                .ok()
                .flatten(),
            None => None,
        };
        let ready = g_ver.is_some();
        return EngineStatus {
            gallery_dl_path: g_path,
            gallery_dl_version: g_ver,
            yt_dlp_path: yt_path,
            yt_dlp_version: yt_ver,
            ready,
        };
    }

    #[cfg(not(feature = "desktop"))]
    {
        let _ = app_data_dir;
        EngineStatus {
            gallery_dl_path: None,
            gallery_dl_version: None,
            yt_dlp_path: None,
            yt_dlp_version: None,
            ready: false,
        }
    }
}

pub async fn download_binary(url: &str, target_path: &Path) -> Result<PathBuf, String> {
    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed to create binary dir: {}", e))?;
    }

    let client = libreget_core::core::http_client::apply_global_proxy(
        reqwest::Client::builder().user_agent("libreget-nami/1.0"),
    )
    .build()
    .map_err(|e| format!("Client builder error: {}", e))?;

    let response = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Download request error from {}: {}", url, e))?;

    if !response.status().is_success() {
        return Err(format!(
            "Download failed with HTTP status {}",
            response.status()
        ));
    }

    let bytes = response
        .bytes()
        .await
        .map_err(|e| format!("Failed reading response bytes: {}", e))?;

    let temp_download = target_path.with_extension("download");
    fs::write(&temp_download, bytes).map_err(|e| format!("Failed writing temp binary: {}", e))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::Permissions::from_mode(0o755);
        let _ = fs::set_permissions(&temp_download, perms);
    }

    fs::rename(&temp_download, target_path)
        .map_err(|e| format!("Failed to finalize binary rename: {}", e))?;

    Ok(target_path.to_path_buf())
}

pub async fn ensure_latest_gallery_dl(app_data_dir: &Path) -> Result<PathBuf, String> {
    if let Some(runner) = libreget_core::core::external_runner::external_runner() {
        if runner.is_available("gallery-dl").await {
            return Ok(PathBuf::from("gallery-dl"));
        }
        runner
            .update_tool("gallery-dl", None)
            .await
            .map_err(|e| format!("Failed to provision gallery-dl on Android: {}", e))?;
        return Ok(PathBuf::from("gallery-dl"));
    }

    #[cfg(feature = "desktop")]
    {
        if let Some(existing) = resolve_gallery_dl(app_data_dir).await {
            let probe = existing.clone();
            let valid = tokio::task::spawn_blocking(move || get_binary_version(&probe).is_some())
                .await
                .unwrap_or(false);
            if valid {
                return Ok(existing);
            }
        }

        let bin_dir = get_nami_bin_dir(app_data_dir);
        let target = bin_dir.join(if cfg!(target_os = "windows") {
            "gallery-dl.exe"
        } else {
            "gallery-dl"
        });
        let url = format!("{}/{}", GALLERYDL_GITHUB_FALLBACK, gallery_dl_asset_name());
        return download_binary(&url, &target).await;
    }

    #[cfg(not(feature = "desktop"))]
    {
        let _ = app_data_dir;
        Err("gallery-dl runtime is unavailable".to_string())
    }
}

pub async fn ensure_latest_yt_dlp(app_data_dir: &Path) -> Result<PathBuf, String> {
    if let Some(runner) = libreget_core::core::external_runner::external_runner() {
        if runner.is_available("yt-dlp").await {
            return Ok(PathBuf::from("yt-dlp"));
        }
        runner
            .update_tool("yt-dlp", None)
            .await
            .map_err(|e| format!("Failed to provision yt-dlp on Android: {}", e))?;
        return Ok(PathBuf::from("yt-dlp"));
    }

    #[cfg(feature = "desktop")]
    {
        if let Some(existing) = resolve_yt_dlp(app_data_dir).await {
            let probe = existing.clone();
            let valid = tokio::task::spawn_blocking(move || get_binary_version(&probe).is_some())
                .await
                .unwrap_or(false);
            if valid {
                return Ok(existing);
            }
        }

        let bin_dir = get_nami_bin_dir(app_data_dir);
        let target = bin_dir.join(if cfg!(target_os = "windows") {
            "yt-dlp.exe"
        } else {
            "yt-dlp"
        });
        let url = format!("{}/{}", YTDLP_RELEASE_BASE, yt_dlp_asset_name());
        return download_binary(&url, &target).await;
    }

    #[cfg(not(feature = "desktop"))]
    {
        let _ = app_data_dir;
        Err("yt-dlp runtime is unavailable".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_asset_names() {
        let g_asset = gallery_dl_asset_name();
        let yt_asset = yt_dlp_asset_name();
        assert!(!g_asset.is_empty());
        assert!(!yt_asset.is_empty());
    }
}
