use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

pub trait AppPaths: Send + Sync {
    fn downloads_dir(&self) -> PathBuf;
    fn default_output_dir(&self) -> PathBuf {
        self.downloads_dir()
    }
    fn data_base_dir(&self) -> Option<PathBuf>;
    fn data_dir(&self) -> PathBuf;
    fn cache_dir(&self) -> PathBuf;
    fn bin_dir(&self) -> Option<PathBuf>;
    fn temp_dir(&self) -> PathBuf;
}

pub struct DesktopPaths;

impl AppPaths for DesktopPaths {
    fn downloads_dir(&self) -> PathBuf {
        dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn data_base_dir(&self) -> Option<PathBuf> {
        dirs::data_dir()
    }

    fn data_dir(&self) -> PathBuf {
        if let Ok(dir) = std::env::var("LIBREGET_DATA_DIR") {
            return PathBuf::from(dir);
        }
        dirs::data_dir()
            .map(|d| d.join("com.openselena.libreget"))
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn cache_dir(&self) -> PathBuf {
        if std::env::var("LIBREGET_PORTABLE").is_ok() {
            return self.data_dir().join("cache");
        }
        dirs::cache_dir()
            .map(|d| d.join("com.openselena.libreget"))
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn bin_dir(&self) -> Option<PathBuf> {
        crate::core::paths::app_data_dir().map(|d| d.join("bin"))
    }

    fn temp_dir(&self) -> PathBuf {
        std::env::temp_dir()
    }
}

pub struct AndroidPaths {
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub downloads_dir: PathBuf,
}

impl AndroidPaths {
    pub fn new(data_dir: PathBuf, cache_dir: PathBuf, downloads_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&data_dir);
        let _ = std::fs::create_dir_all(&cache_dir);
        let _ = std::fs::create_dir_all(&downloads_dir);
        Self {
            data_dir,
            cache_dir,
            downloads_dir,
        }
    }
}

impl AppPaths for AndroidPaths {
    fn downloads_dir(&self) -> PathBuf {
        self.downloads_dir.clone()
    }

    fn default_output_dir(&self) -> PathBuf {
        PathBuf::from(ANDROID_MEDIA_DEFAULT_URI)
    }

    fn data_base_dir(&self) -> Option<PathBuf> {
        Some(self.data_dir.clone())
    }

    fn data_dir(&self) -> PathBuf {
        self.data_dir.clone()
    }

    fn cache_dir(&self) -> PathBuf {
        self.cache_dir.clone()
    }

    fn bin_dir(&self) -> Option<PathBuf> {
        Some(self.data_dir.join("bin"))
    }

    fn temp_dir(&self) -> PathBuf {
        let dir = self.cache_dir.join("tmp");
        let _ = std::fs::create_dir_all(&dir);
        dir
    }
}

static CUSTOM_PATHS: OnceLock<Arc<dyn AppPaths>> = OnceLock::new();
static DESKTOP_PATHS: DesktopPaths = DesktopPaths;

pub fn set_app_paths(paths: Arc<dyn AppPaths>) -> Result<(), Arc<dyn AppPaths>> {
    CUSTOM_PATHS.set(paths)
}

pub fn has_custom_paths() -> bool {
    CUSTOM_PATHS.get().is_some()
}

pub fn app_paths() -> &'static dyn AppPaths {
    CUSTOM_PATHS
        .get()
        .map(|p| p.as_ref())
        .unwrap_or(&DESKTOP_PATHS)
}

pub const ANDROID_MEDIA_DEFAULT_URI: &str = "media://Downloads/LibreGet";

pub fn is_virtual_output_uri(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.starts_with("media://") || trimmed.starts_with("content://")
}

/// Resolves virtual Android MediaStore/SAF destinations (`media://...` or
/// `content://...`) to the writable app-sandbox staging directory so native
/// engines write POSIX files before exporting.
pub fn resolve_local_output_dir(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed.is_empty() || is_virtual_output_uri(trimmed) {
        app_paths().downloads_dir()
    } else {
        PathBuf::from(trimmed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_virtual_android_output_uris() {
        assert!(is_virtual_output_uri(ANDROID_MEDIA_DEFAULT_URI));
        assert!(is_virtual_output_uri(
            "content://com.android.externalstorage.documents/tree/primary%3ADownload"
        ));
        assert!(!is_virtual_output_uri("/storage/emulated/0/Download"));
        assert!(!is_virtual_output_uri(""));
    }

    #[test]
    fn android_paths_default_output_is_media_store_uri() {
        let paths = AndroidPaths::new(
            PathBuf::from("/tmp/libreget-test-data"),
            PathBuf::from("/tmp/libreget-test-cache"),
            PathBuf::from("/tmp/libreget-test-dl"),
        );
        assert_eq!(
            paths.default_output_dir(),
            PathBuf::from(ANDROID_MEDIA_DEFAULT_URI)
        );
        let _ = std::fs::remove_dir_all("/tmp/libreget-test-data");
        let _ = std::fs::remove_dir_all("/tmp/libreget-test-cache");
        let _ = std::fs::remove_dir_all("/tmp/libreget-test-dl");
    }

    #[test]
    fn resolve_local_output_dir_keeps_posix_and_maps_virtual_to_staging() {
        assert_eq!(
            resolve_local_output_dir("/tmp/custom-out"),
            PathBuf::from("/tmp/custom-out")
        );
        assert_eq!(
            resolve_local_output_dir(ANDROID_MEDIA_DEFAULT_URI),
            app_paths().downloads_dir()
        );
        assert_eq!(resolve_local_output_dir(""), app_paths().downloads_dir());
    }
}
