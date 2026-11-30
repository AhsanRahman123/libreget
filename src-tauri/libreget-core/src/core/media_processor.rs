use crate::core::hls_downloader::HlsDownloadResult;
use tokio_util::sync::CancellationToken;

pub struct MediaProcessor;

impl MediaProcessor {
    #[allow(clippy::too_many_arguments)]
    pub async fn download_hls(
        m3u8_url: &str,
        output: &str,
        referer: &str,
        bytes_tx: Option<tokio::sync::mpsc::UnboundedSender<u64>>,
        cancel_token: CancellationToken,
        max_concurrent: u32,
        max_retries: u32,
        client: Option<reqwest::Client>,
    ) -> anyhow::Result<HlsDownloadResult> {
        let downloader = match client {
            Some(c) => crate::core::hls_downloader::HlsDownloader::with_client(c),
            None => crate::core::hls_downloader::HlsDownloader::new(),
        };
        downloader
            .download(
                m3u8_url,
                output,
                referer,
                bytes_tx,
                cancel_token,
                max_concurrent,
                max_retries,
            )
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_hls_with_quality(
        m3u8_url: &str,
        output: &str,
        referer: &str,
        bytes_tx: Option<tokio::sync::mpsc::UnboundedSender<u64>>,
        cancel_token: CancellationToken,
        max_concurrent: u32,
        max_retries: u32,
        client: Option<reqwest::Client>,
        max_height: Option<u32>,
    ) -> anyhow::Result<HlsDownloadResult> {
        let downloader = match client {
            Some(c) => crate::core::hls_downloader::HlsDownloader::with_client(c),
            None => crate::core::hls_downloader::HlsDownloader::new(),
        };
        downloader
            .download_with_quality(
                m3u8_url,
                output,
                referer,
                bytes_tx,
                cancel_token,
                max_concurrent,
                max_retries,
                max_height,
            )
            .await
    }

    pub async fn remux(input: &str, output: &str) -> anyhow::Result<()> {
        let args = vec![
            "-y".to_string(),
            "-i".to_string(),
            input.to_string(),
            "-c".to_string(),
            "copy".to_string(),
            output.to_string(),
        ];
        if let Some(runner) = crate::core::external_runner::external_runner() {
            let out = runner.run("ffmpeg", &args, None).await?;
            if !out.success {
                anyhow::bail!(
                    "FFmpeg remux falhou com status {}",
                    out.exit_code.unwrap_or(-1)
                );
            }
            return Ok(());
        }

        let status = crate::core::process::command("ffmpeg")
            .args(&args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .status()
            .await?;

        if !status.success() {
            anyhow::bail!("FFmpeg remux falhou com status {}", status);
        }

        Ok(())
    }

    pub async fn merge_audio_video(video: &str, audio: &str, output: &str) -> anyhow::Result<()> {
        let args = vec![
            "-y".to_string(),
            "-i".to_string(),
            video.to_string(),
            "-i".to_string(),
            audio.to_string(),
            "-map".to_string(),
            "0:v".to_string(),
            "-map".to_string(),
            "1:a".to_string(),
            "-c".to_string(),
            "copy".to_string(),
            output.to_string(),
        ];
        if let Some(runner) = crate::core::external_runner::external_runner() {
            let out = runner.run("ffmpeg", &args, None).await?;
            if !out.success {
                anyhow::bail!(
                    "FFmpeg merge falhou com status {}",
                    out.exit_code.unwrap_or(-1)
                );
            }
            return Ok(());
        }

        let status = crate::core::process::command("ffmpeg")
            .args(&args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .status()
            .await?;

        if !status.success() {
            anyhow::bail!("FFmpeg merge falhou com status {}", status);
        }

        Ok(())
    }

    pub async fn download_direct(
        url: &str,
        output: &str,
        headers: &[(&str, &str)],
    ) -> anyhow::Result<()> {
        let mut args = vec!["-y".to_string()];

        if !headers.is_empty() {
            let header_str: String = headers
                .iter()
                .map(|(k, v)| format!("{}: {}\r\n", k, v))
                .collect();
            args.extend(["-headers".to_string(), header_str]);
        }

        args.extend([
            "-i".to_string(),
            url.to_string(),
            "-c".to_string(),
            "copy".to_string(),
            output.to_string(),
        ]);

        if let Some(runner) = crate::core::external_runner::external_runner() {
            let out = runner.run("ffmpeg", &args, None).await?;
            if !out.success {
                anyhow::bail!(
                    "FFmpeg download_direct falhou com status {}",
                    out.exit_code.unwrap_or(-1)
                );
            }
            return Ok(());
        }

        let status = crate::core::process::command("ffmpeg")
            .args(&args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .status()
            .await?;

        if !status.success() {
            anyhow::bail!("FFmpeg download_direct falhou com status {}", status);
        }

        Ok(())
    }
}

pub fn check_ffmpeg() -> bool {
    if let Some(runner) = crate::core::external_runner::external_runner() {
        return runner.is_available_sync("ffmpeg");
    }
    crate::core::process::std_command("ffmpeg")
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn check_ytdlp() -> bool {
    if let Some(runner) = crate::core::external_runner::external_runner() {
        return runner.is_available_sync("yt-dlp");
    }
    crate::core::process::std_command("yt-dlp")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn check_dependencies() -> Vec<String> {
    let mut missing = Vec::new();
    if !check_ytdlp() {
        missing.push("yt-dlp".into());
    }
    if !check_ffmpeg() {
        missing.push("ffmpeg".into());
    }
    missing
}
