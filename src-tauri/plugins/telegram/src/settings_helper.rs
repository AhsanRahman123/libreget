use libreget_core::models::settings::AppSettings;

pub fn load_settings() -> AppSettings {
    if let Some(data_dir) = dirs::data_dir() {
        let path = data_dir
            .join("com.openselena.libreget")
            .join("settings.json");
        if let Ok(content) = std::fs::read_to_string(path) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&content) {
                if let Some(app_settings) = val.get("app_settings") {
                    if let Ok(settings) =
                        serde_json::from_value::<AppSettings>(app_settings.clone())
                    {
                        return settings;
                    }
                }
            }
        }
    }
    AppSettings::default()
}

/// Default download concurrency when the main setting is missing or 0.
pub const DEFAULT_TELEGRAM_DOWNLOAD_CONCURRENCY: u32 = 3;

/// Hard ceiling for Telegram download concurrency, whatever the setting says.
pub const MAX_TELEGRAM_DOWNLOAD_CONCURRENCY: u32 = 16;

/// Normalize the main `advanced.max_concurrent_downloads` value into the
/// permit count for the download limiter: 0 means "unset" and falls back to
/// the default; the result is always in `1..=MAX`.
pub fn effective_telegram_concurrency(raw: u32) -> usize {
    let value = if raw == 0 {
        DEFAULT_TELEGRAM_DOWNLOAD_CONCURRENCY
    } else {
        raw
    };
    value.clamp(1, MAX_TELEGRAM_DOWNLOAD_CONCURRENCY) as usize
}

/// Round 8: ONE concurrency control. Telegram downloads obey the app's
/// main simultaneous-downloads setting (`advanced.max_concurrent_downloads`,
/// the same number Downloads and Settings show). The old hidden
/// `telegram.concurrent_downloads=3` default is ignored — the main
/// setting wins, so raising Downloads to 10 raises Telegram too.
pub fn telegram_download_concurrency() -> usize {
    effective_telegram_concurrency(load_settings().advanced.max_concurrent_downloads)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrency_defaults_and_clamps() {
        assert_eq!(
            effective_telegram_concurrency(0),
            3,
            "0 = unset -> default 3"
        );
        assert_eq!(effective_telegram_concurrency(1), 1);
        assert_eq!(effective_telegram_concurrency(3), 3);
        assert_eq!(effective_telegram_concurrency(8), 8);
        assert_eq!(
            effective_telegram_concurrency(10_000),
            MAX_TELEGRAM_DOWNLOAD_CONCURRENCY as usize,
            "absurd persisted values are clamped"
        );
    }
}
