/// O stream (formato) que o yt-dlp está baixando neste instante.
///
/// Vem de `%(info.*)s` no `--progress-template`: em `bv+ba` cada stream chega
/// com o próprio dict, então dá para dizer "1080p60 · avc1" e depois
/// "áudio · mp4a" sem um segundo processo.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StreamInfo {
    pub format_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vcodec: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acodec: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filesize: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format_note: Option<String>,
}

impl StreamInfo {
    pub fn has_video(&self) -> bool {
        self.vcodec.as_deref().is_some_and(|v| v != "none")
    }

    pub fn has_audio(&self) -> bool {
        self.acodec.as_deref().is_some_and(|a| a != "none")
    }

    /// Nome curto do codec sem o perfil (`avc1.64002a` → `avc1`).
    pub fn short_vcodec(&self) -> Option<String> {
        self.vcodec
            .as_deref()
            .filter(|v| *v != "none")
            .map(|v| v.split('.').next().unwrap_or(v).to_string())
    }

    pub fn short_acodec(&self) -> Option<String> {
        self.acodec
            .as_deref()
            .filter(|a| *a != "none")
            .map(|a| a.split('.').next().unwrap_or(a).to_string())
    }
}

/// Honest percent: counted done / counted total, same unit. `None`
/// when either side is not counted — producers must never invent a
/// denominator (round 8). Negative sentinels (-1 starting, -2
/// connecting) are internal phase signals, mapped to `None` before
/// serialization by the queue.
pub fn honest_percent(done: u64, total: Option<u64>) -> Option<f64> {
    match total {
        Some(t) if t > 0 => Some((done as f64 / t as f64 * 100.0).clamp(0.0, 100.0)),
        _ => None,
    }
}

/// Speed from real byte advance over real time, EMA-smoothed.
/// Raw engine burst figures (yt-dlp `spd:`) must never reach the
/// card as-is: a fragment landing in one tick read 32.5 MB/s while
/// true throughput was ~2.1 MB/s (2026-12-11).
#[derive(Debug, Clone, Default)]
pub struct SpeedTracker {
    last_bytes: Option<u64>,
    last_secs: f64,
    ema_bps: Option<f64>,
}

impl SpeedTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed cumulative downloaded bytes at `now_secs` (monotonic).
    /// Returns smoothed bytes/sec, or None before two samples.
    pub fn sample(&mut self, downloaded_bytes: u64, now_secs: f64) -> Option<f64> {
        if let Some(prev) = self.last_bytes {
            let dt = now_secs - self.last_secs;
            if dt >= 0.05 && downloaded_bytes >= prev {
                let instant = (downloaded_bytes - prev) as f64 / dt;
                self.ema_bps = Some(match self.ema_bps {
                    // alpha 0.3: a one-tick burst moves the shown
                    // speed only part-way toward the spike.
                    Some(ema) => ema * 0.7 + instant * 0.3,
                    None => instant,
                });
                self.last_bytes = Some(downloaded_bytes);
                self.last_secs = now_secs;
            } else if downloaded_bytes < prev {
                // New stream / restart: re-anchor, keep EMA.
                self.last_bytes = Some(downloaded_bytes);
                self.last_secs = now_secs;
            }
        } else {
            self.last_bytes = Some(downloaded_bytes);
            self.last_secs = now_secs;
        }
        self.ema_bps
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[derive(Debug, Clone, Default)]
pub struct ProgressUpdate {
    pub percent: Option<f64>,
    pub downloaded_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub speed_bps: Option<f64>,
    pub eta_seconds: Option<u64>,
    pub phase: Option<String>,
    /// Stream em download agora (só o yt-dlp preenche).
    pub stream: Option<StreamInfo>,
    pub fragment_index: Option<u32>,
    pub fragment_count: Option<u32>,
    /// Formatos que o yt-dlp anunciou que vai baixar (`Downloading 2 format(s): 299+140`).
    pub planned_formats: Option<Vec<String>>,
}

impl ProgressUpdate {
    pub fn percent(percent: f64) -> Self {
        Self {
            percent: Some(percent),
            ..Default::default()
        }
    }

    /// Indeterminate: work is happening, no counted total exists.
    pub fn indeterminate() -> Self {
        Self::default()
    }

    pub fn phase(phase: &str, percent: f64) -> Self {
        Self {
            percent: Some(percent),
            phase: Some(phase.to_string()),
            ..Default::default()
        }
    }

    /// Phase word only (merging/finalizing): no percent at all,
    /// never a clamped 95-99 fiction.
    pub fn phase_indeterminate(phase: &str) -> Self {
        Self {
            percent: None,
            phase: Some(phase.to_string()),
            ..Default::default()
        }
    }

    pub fn rich(
        percent: f64,
        downloaded_bytes: Option<u64>,
        total_bytes: Option<u64>,
        speed_bps: Option<f64>,
        eta_seconds: Option<u64>,
    ) -> Self {
        Self {
            percent: Some(percent),
            downloaded_bytes,
            total_bytes,
            speed_bps,
            eta_seconds,
            ..Default::default()
        }
    }

    pub fn rich_opt(
        percent: Option<f64>,
        downloaded_bytes: Option<u64>,
        total_bytes: Option<u64>,
        speed_bps: Option<f64>,
        eta_seconds: Option<u64>,
    ) -> Self {
        Self {
            percent,
            downloaded_bytes,
            total_bytes,
            speed_bps,
            eta_seconds,
            ..Default::default()
        }
    }

    pub fn has_real_metrics(&self) -> bool {
        self.downloaded_bytes.is_some() || self.speed_bps.is_some() || self.eta_seconds.is_some()
    }

    /// Muda o *estado* mostrado (fase, stream, plano de formatos, fragmento),
    /// não só o número. Nunca pode cair no throttle de 250 ms: perder um
    /// "trocou para o áudio" deixa a tela mentindo até o próximo tick.
    pub fn is_structural(&self) -> bool {
        self.phase.is_some()
            || self.stream.is_some()
            || self.planned_formats.is_some()
            || self.fragment_index.is_some()
    }
}

impl From<f64> for ProgressUpdate {
    fn from(percent: f64) -> Self {
        Self::percent(percent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_total_means_no_percent() {
        assert_eq!(honest_percent(500_000, None), None);
        assert_eq!(honest_percent(500_000, Some(0)), None);
        assert_eq!(honest_percent(50, Some(200)), Some(25.0));
        assert_eq!(ProgressUpdate::indeterminate().percent, None);
        assert_eq!(ProgressUpdate::phase_indeterminate("merging").percent, None);
    }

    #[test]
    fn speed_from_bytes_damps_burst_spike() {
        // Steady 2 MB/s for 4 s, then a 32 MB burst in one 0.25 s
        // tick (the yt-dlp fragment-landing shape), then steady again.
        let mut t = SpeedTracker::new();
        let mb = 1_000_000u64;
        assert_eq!(t.sample(0, 0.0), None);
        let mut speed = 0.0;
        for i in 1..=16 {
            speed = t.sample(i * mb / 2, i as f64 * 0.25).unwrap();
        }
        assert!((speed - 2.0 * mb as f64).abs() < 1.0, "steady: {speed}");
        // Burst tick: +32 MB in 0.25 s = 128 MB/s instant.
        let burst = t.sample(8 * mb + 32 * mb, 4.25).unwrap();
        assert!(
            burst < 45.0 * mb as f64,
            "spike must be damped, got {burst}"
        );
        assert!(burst > 2.0 * mb as f64);
        // Back to steady: EMA settles toward 2 MB/s, never jumps raw.
        let mut s2 = burst;
        let mut bytes = 40 * mb;
        for i in 1..=40 {
            bytes += mb / 2;
            s2 = t.sample(bytes, 4.25 + i as f64 * 0.25).unwrap();
        }
        assert!(s2 < 3.0 * mb as f64, "settled: {s2}");
    }
}
