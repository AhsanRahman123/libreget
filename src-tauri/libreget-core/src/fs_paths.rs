use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

pub trait AppPaths: Send + Sync {
    fn downloads_dir(&self) -> PathBuf;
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
