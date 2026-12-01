use async_trait::async_trait;

use libreget_core::models::media::{DownloadOptions, DownloadResult, MediaInfo};
use libreget_core::platforms::traits::PlatformDownloader;

pub struct NoopDownloader;

impl NoopDownloader {
    pub fn new() -> Self {
        Self
    }
}

impl Default for NoopDownloader {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl PlatformDownloader for NoopDownloader {
    fn name(&self) -> &str {
        "external"
    }

    fn can_handle(&self, _url: &str) -> bool {
        false
    }

    async fn get_media_info(&self, _url: &str) -> anyhow::Result<MediaInfo> {
        Err(anyhow::anyhow!(
            "NoopDownloader cannot fetch media info; this item is driven by an external plugin"
        ))
    }

    async fn download(
        &self,
        _info: &MediaInfo,
        _opts: &DownloadOptions,
        _progress: tokio::sync::mpsc::Sender<libreget_core::models::progress::ProgressUpdate>,
    ) -> anyhow::Result<DownloadResult> {
        Err(anyhow::anyhow!(
            "NoopDownloader cannot drive download; this item is driven by an external plugin"
        ))
    }
}
