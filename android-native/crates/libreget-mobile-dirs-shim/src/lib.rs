use std::path::PathBuf;
use std::sync::RwLock;

static DATA_DIR: RwLock<Option<PathBuf>> = RwLock::new(None);

pub fn set_data_dir(dir: PathBuf) {
    *DATA_DIR.write().unwrap() = Some(dir);
}

pub fn data_dir() -> Option<PathBuf> {
    DATA_DIR
        .read()
        .unwrap()
        .clone()
        .or_else(|| std::env::var_os("XDG_DATA_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .or_else(|| Some(std::env::temp_dir()))
}
