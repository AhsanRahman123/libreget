use std::path::PathBuf;

pub fn app_data_dir() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("LIBREGET_DATA_DIR") {
        return Some(PathBuf::from(dir));
    }

    if crate::fs_paths::has_custom_paths() {
        let path = crate::fs_paths::app_paths().data_dir();
        let _ = std::fs::create_dir_all(&path);
        return Some(path);
    }

    let base = dirs::data_dir()?;
    let new_path = base.join("com.openselena.libreget");
    let _ = std::fs::create_dir_all(&new_path);
    Some(new_path)
}

pub fn app_data_base_dir() -> Option<PathBuf> {
    if crate::fs_paths::has_custom_paths() {
        let base = crate::fs_paths::app_paths().data_base_dir()?;
        let _ = std::fs::create_dir_all(&base);
        return Some(base);
    }
    dirs::data_dir()
}

pub fn default_downloads_dir() -> PathBuf {
    crate::fs_paths::app_paths().downloads_dir()
}

pub fn default_user_output_dir() -> PathBuf {
    crate::fs_paths::app_paths().default_output_dir()
}

pub fn app_cache_dir() -> Option<PathBuf> {
    if crate::fs_paths::has_custom_paths() {
        let dir = crate::fs_paths::app_paths().cache_dir();
        let _ = std::fs::create_dir_all(&dir);
        return Some(dir);
    }
    if std::env::var("LIBREGET_PORTABLE").is_ok() {
        return app_data_dir().map(|d| d.join("cache"));
    }
    dirs::cache_dir().map(|d| d.join("com.openselena.libreget"))
}

pub fn app_temp_dir() -> PathBuf {
    crate::fs_paths::app_paths().temp_dir()
}
