use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::anyhow;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use serde::Serialize;

use crate::core::log_hook;
use crate::models::media::{DownloadResult, FormatInfo};
use crate::models::progress::{ProgressUpdate, StreamInfo};

type ExtCookiePathFn = Box<dyn Fn() -> PathBuf + Send + Sync>;
type GlobalCookieFileFn = Box<dyn Fn() -> Option<String> + Send + Sync>;
type CookiesFromBrowserFn = Box<dyn Fn() -> String + Send + Sync>;
type ManualCookieHeaderFn = Box<dyn Fn() -> String + Send + Sync>;
type ExtRefererFn = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;
type IncludeAutoSubsFn = Box<dyn Fn() -> bool + Send + Sync>;
type CaptionLocaleFn = Box<dyn Fn() -> String + Send + Sync>;
type KeepVttFn = Box<dyn Fn() -> bool + Send + Sync>;
type TranslateMetadataFn = Box<dyn Fn() -> Option<String> + Send + Sync>;
type SponsorBlockFn = Box<dyn Fn() -> bool + Send + Sync>;
type SplitChaptersFn = Box<dyn Fn() -> bool + Send + Sync>;
type EmbedMetadataFn = Box<dyn Fn() -> bool + Send + Sync>;
type EmbedThumbnailFn = Box<dyn Fn() -> bool + Send + Sync>;
type SpeedLimitFn = Box<dyn Fn() -> Option<String> + Send + Sync>;
type LiveFromStartFn = Box<dyn Fn() -> bool + Send + Sync>;
type InsecureTlsFn = Box<dyn Fn() -> bool + Send + Sync>;
type ConcurrentFragmentsFn = Box<dyn Fn() -> u32 + Send + Sync>;
type UserAgentFn = Box<dyn Fn() -> Option<String> + Send + Sync>;
type SponsorBlockModeFn = Box<dyn Fn() -> String + Send + Sync>;
type SponsorBlockCategoriesFn = Box<dyn Fn() -> Vec<String> + Send + Sync>;
type PreferredVideoCodecFn = Box<dyn Fn() -> String + Send + Sync>;
type PerDomainCookieFn = Box<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;
type ManagedCookiesOnlyFn = Box<dyn Fn() -> bool + Send + Sync>;
type ExtraYtdlpFlagsFn = Box<dyn Fn() -> Vec<String> + Send + Sync>;

static EXT_COOKIE_PATH_FN: OnceLock<ExtCookiePathFn> = OnceLock::new();
static GLOBAL_COOKIE_FILE_FN: OnceLock<GlobalCookieFileFn> = OnceLock::new();
static COOKIES_FROM_BROWSER_FN: OnceLock<CookiesFromBrowserFn> = OnceLock::new();
static MANUAL_COOKIE_HEADER_FN: OnceLock<ManualCookieHeaderFn> = OnceLock::new();
static EXT_REFERER_FN: OnceLock<ExtRefererFn> = OnceLock::new();
static INCLUDE_AUTO_SUBS_FN: OnceLock<IncludeAutoSubsFn> = OnceLock::new();
static CAPTION_LOCALE_FN: OnceLock<CaptionLocaleFn> = OnceLock::new();
static KEEP_VTT_FN: OnceLock<KeepVttFn> = OnceLock::new();
static PER_DOMAIN_COOKIE_FN: OnceLock<PerDomainCookieFn> = OnceLock::new();
static MANAGED_COOKIES_ONLY_FN: OnceLock<ManagedCookiesOnlyFn> = OnceLock::new();
static EXTRA_YTDLP_FLAGS_FN: OnceLock<ExtraYtdlpFlagsFn> = OnceLock::new();
static TRANSLATE_METADATA_FN: OnceLock<TranslateMetadataFn> = OnceLock::new();
static SPONSORBLOCK_FN: OnceLock<SponsorBlockFn> = OnceLock::new();
static SPLIT_CHAPTERS_FN: OnceLock<SplitChaptersFn> = OnceLock::new();
static EMBED_METADATA_FN: OnceLock<EmbedMetadataFn> = OnceLock::new();
static EMBED_THUMBNAIL_FN: OnceLock<EmbedThumbnailFn> = OnceLock::new();
static SPEED_LIMIT_FN: OnceLock<SpeedLimitFn> = OnceLock::new();
static LIVE_FROM_START_FN: OnceLock<LiveFromStartFn> = OnceLock::new();
static INSECURE_TLS_FN: OnceLock<InsecureTlsFn> = OnceLock::new();
static CONCURRENT_FRAGMENTS_FN: OnceLock<ConcurrentFragmentsFn> = OnceLock::new();
static USER_AGENT_FN: OnceLock<UserAgentFn> = OnceLock::new();
static SPONSORBLOCK_MODE_FN: OnceLock<SponsorBlockModeFn> = OnceLock::new();
static SPONSORBLOCK_CATEGORIES_FN: OnceLock<SponsorBlockCategoriesFn> = OnceLock::new();
static PREFERRED_VIDEO_CODEC_FN: OnceLock<PreferredVideoCodecFn> = OnceLock::new();

/// Protocolos que podem ser delegados ao aria2c. Manifesto fragmentado
/// (`m3u8*`, `dash_frag_urls`) fica de fora por causa da CVE-2026-50574 — o
/// yt-dlp removeu esse suporte na 2026.06.09 e recomenda `-N` no lugar.
pub(crate) const ARIA2C_ALLOWED_PROTOCOLS: &str = "http,ftp";

/// Ordem de fallback de `player_client` quando o YouTube devolve formato
/// SABR-only.
///
/// O extractor `web` passou a entregar formatos que o caminho normal de
/// download nao consegue puxar. Estes quatro clients ainda servem URL
/// progressiva; a ordem vai do mais confiavel ao mais restrito.
/// `tv_downgraded` vem primeiro porque é o fallback que o próprio yt-dlp usa
/// quando `visionos`/`web` falham (README 2026-08); `android` fica depois de
/// `ios` porque desde 2026-07 o YouTube exige PO token nele de forma
/// intermitente (comentário em `youtube/_base.py`).
pub(crate) const SABR_CLIENT_CASCADE: [&str; 4] = ["tv_downgraded", "ios", "android", "web_safari"];

/// `Some(arg)` quando o stderr indica formato SABR-only e ainda resta client na
/// cascata; `None` quando nao e SABR ou a cascata se esgotou.
///
/// Separado do laco de retry de proposito: e o unico jeito de testar a decisao
/// com stderr real capturado como fixture, sem subir um download.
pub(crate) fn sabr_fallback_client(stderr_lower: &str, attempt: usize) -> Option<String> {
    if is_youtube_reload_error(stderr_lower) {
        return match attempt {
            0 => Some("youtube:player_client=web_safari".to_string()),
            _ => None,
        };
    }
    if !stderr_lower.contains("sabr") {
        return None;
    }
    SABR_CLIENT_CASCADE
        .get(attempt)
        .map(|client| format!("youtube:player_client={client}"))
}

pub(crate) fn is_youtube_reload_error(stderr_lower: &str) -> bool {
    stderr_lower.contains("the page needs to be reloaded")
}

pub(crate) fn strip_cookies_from_base_args(base_args: &mut Vec<String>) {
    if let Some(pos) = base_args.iter().position(|a| a == "--cookies") {
        if pos + 1 < base_args.len() {
            base_args.remove(pos + 1);
        }
        base_args.remove(pos);
    }
}

pub(crate) fn should_retry_info_fetch(stderr_lower: &str) -> bool {
    stderr_lower.contains("requested format")
        || stderr_lower.contains("not available")
        || stderr_lower.contains("http error 403")
        || stderr_lower.contains("nsig")
        || stderr_lower.contains("http error 429")
        || stderr_lower.contains("sabr")
        || is_youtube_reload_error(stderr_lower)
}

pub(crate) fn is_degraded_youtube_360p(formats: &[FormatInfo]) -> bool {
    let mut has_any_video = false;
    let mut max_video_height = 0u32;
    for f in formats {
        if f.has_video {
            has_any_video = true;
            if let Some(h) = f.height {
                if h > max_video_height {
                    max_video_height = h;
                }
            }
        }
    }
    has_any_video && max_video_height > 0 && max_video_height <= 360
}

/// Piso de versão do yt-dlp. 2026.06.09 é a release que corrigiu
/// CVE-2026-50019 (vazamento de cookie no downloader curl), CVE-2026-50023
/// (escrita de `.desktop`/`.url`/`.webloc`) e CVE-2026-50574 (execução
/// arbitrária via manifesto com aria2c).
pub const MIN_YTDLP_VERSION: (u32, u32, u32) = (2026, 6, 9);

/// yt-dlp versiona como `YYYY.MM.DD` com sufixo opcional (`.N`, `-nightly…`).
/// Devolve `None` para qualquer coisa que não case com esse formato.
pub fn parse_ytdlp_version(raw: &str) -> Option<(u32, u32, u32)> {
    let head = raw.split_whitespace().next()?;
    let core = head.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let year: u32 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || year < 2000 {
        return None;
    }
    Some((year, month, day))
}

/// `None` quando a versão não pôde ser lida — nesse caso o chamador não deve
/// afirmar que está desatualizada.
pub fn ytdlp_version_is_supported(raw: &str) -> Option<bool> {
    parse_ytdlp_version(raw).map(|v| v >= MIN_YTDLP_VERSION)
}

/// Argumentos que delegam o download ao aria2c **apenas** para os protocolos
/// de `ARIA2C_ALLOWED_PROTOCOLS`. Manifesto fragmentado continua no downloader
/// nativo (CVE-2026-50574).
///
/// O proxy é validado antes de entrar na string de `--downloader-args`: um
/// espaço ali viraria argumento extra do aria2c.
pub(crate) fn aria2c_downloader_args(
    aria2c_path: &str,
    connections: u32,
    proxy: Option<&str>,
) -> Vec<String> {
    let conns = connections.max(1);
    let proxy_arg = match proxy.map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) if !p.contains(char::is_whitespace) => format!(" --all-proxy={}", p),
        Some(_) => {
            tracing::warn!("[aria2c] proxy com espaço ignorado no --downloader-args");
            String::new()
        }
        None => String::new(),
    };
    vec![
        "--downloader".to_string(),
        format!("{}:{}", ARIA2C_ALLOWED_PROTOCOLS, aria2c_path),
        "--downloader-args".to_string(),
        format!(
            "aria2c:-x {conns} -k 1M -j {conns} --min-split-size=1M \
             --file-allocation=none --optimize-concurrent-downloads=true \
             --auto-file-renaming=false --summary-interval=1 \
             --console-log-level=notice{proxy_arg}"
        ),
    ]
}

/// Argumentos do extractor `youtube` reunidos numa única flag.
///
/// O yt-dlp **substitui** o dicionário de um extractor a cada
/// `--extractor-args youtube:…` repetido (`options.py`,
/// `_dict_from_options_callback` com `append=False`). Antes, o
/// `youtube:lang=` de "traduzir metadados" apagava o `player_client`, e a
/// rotação de client dos retries apagava o `lang`. Agora tudo do YouTube sai
/// de um só lugar; os retries mudam só o campo que importa.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct YoutubeExtractorArgs {
    pub player_client: Option<String>,
    /// `formats=dashy`: transforma formato `https` em DASH fragmentado para o
    /// `-N` valer. Sem isso o `-N` no YouTube não faz nada, porque os formatos
    /// comuns (137/299/140…) descem por uma conexão em pedaços de 10 MB
    /// (estudo 55, benchmark 66).
    pub formats_dashy: bool,
    pub lang: Option<String>,
}

impl YoutubeExtractorArgs {
    /// Aceita `youtube:player_client=ios` ou só `ios`.
    pub(crate) fn set_client_from_flag(&mut self, flag_value: &str) {
        let client = flag_value.rsplit('=').next().unwrap_or(flag_value).trim();
        if !client.is_empty() {
            self.player_client = Some(client.to_string());
        }
    }

    pub(crate) fn to_flags(&self) -> Vec<String> {
        let mut parts: Vec<String> = Vec::new();
        if let Some(c) = &self.player_client {
            parts.push(format!("player_client={c}"));
        }
        if self.formats_dashy {
            parts.push("formats=dashy".to_string());
        }
        if let Some(l) = &self.lang {
            parts.push(format!("lang={l}"));
        }
        if parts.is_empty() {
            return Vec::new();
        }
        vec![
            "--extractor-args".to_string(),
            format!("youtube:{}", parts.join(";")),
        ]
    }
}

/// Registro do último comando rodado para um download: é o que a tela mostra
/// em "Comando" e o que a caixa "editar e tentar de novo" pré-preenche.
#[derive(Debug, Clone, Serialize)]
pub struct CommandRecord {
    pub program: String,
    /// argv já redigido (cookie, senha, proxy com credencial, po_token).
    pub args: Vec<String>,
    /// `programa args…` citado para shell, pronto para copiar ou editar.
    pub display: String,
    pub attempt: u32,
    pub max_attempts: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub player_client: Option<String>,
    /// `-N` efetivo desta tentativa (0 quando o comando veio do usuário).
    pub connections: u32,
    /// `native`, `aria2c` ou `custom`.
    pub engine: String,
    /// `true` quando o argv veio da caixa de edição do usuário.
    pub overridden: bool,
}

static COMMAND_BY_DOWNLOAD: OnceLock<Mutex<HashMap<u64, CommandRecord>>> = OnceLock::new();

fn command_map() -> &'static Mutex<HashMap<u64, CommandRecord>> {
    COMMAND_BY_DOWNLOAD.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn get_command(download_id: u64) -> Option<CommandRecord> {
    command_map().lock().ok()?.get(&download_id).cloned()
}

pub fn clear_command(download_id: u64) {
    if let Ok(mut m) = command_map().lock() {
        m.remove(&download_id);
    }
}

#[allow(clippy::too_many_arguments)]
fn record_command(
    program: &Path,
    args: &[String],
    attempt: u32,
    max_attempts: u32,
    player_client: Option<String>,
    connections: u32,
    engine: &str,
    overridden: bool,
) {
    let Some(id) = log_hook::current_download_id() else {
        return;
    };
    let program_name = program
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .map(|n| n.trim_end_matches(".pyz").to_string())
        .unwrap_or_else(|| "yt-dlp".to_string());
    let redacted = super::shell_words::redact(args);
    let mut display_parts: Vec<String> = Vec::with_capacity(redacted.len() + 1);
    display_parts.push(program_name.clone());
    display_parts.extend(redacted.iter().cloned());
    let display = super::shell_words::join(&display_parts);
    log_hook::emit_log(id, &format!("[libreget] $ {display}"));
    let rec = CommandRecord {
        program: program_name,
        args: redacted,
        display,
        attempt,
        max_attempts,
        player_client,
        connections,
        engine: engine.to_string(),
        overridden,
    };
    if let Ok(mut m) = command_map().lock() {
        m.insert(id, rec);
    }
}

/// `-N` de partida por host. Oito é onde o benchmark (estudo 66) encostou no
/// teto do link; o tuner sobe a partir daí só com ganho medido.
const DEFAULT_START_N: u32 = 8;

/// Teto do YouTube sem 429 na sessão. Dezesseis é o que os mantenedores
/// recomendam com `formats=dashy` (#7987); acima disso o ganho medido é zero
/// e a chance de 429 sobe.
const MAX_N_YOUTUBE: u32 = 16;

static LAST_N_BY_HOST: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();

fn last_n_map() -> &'static Mutex<HashMap<String, u32>> {
    LAST_N_BY_HOST.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Chave de host para o tuner: `googlevideo.com`, `youtu.be` e `youtube.com`
/// são o mesmo limite de taxa, então viram uma chave só.
pub(crate) fn tuner_host_key(url: &str) -> String {
    let host = url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
        .unwrap_or_else(|| "unknown".to_string());
    let host = host.trim_start_matches("www.").to_string();
    if host.contains("youtube.com") || host.contains("youtu.be") || host.contains("googlevideo.com")
    {
        return "youtube".to_string();
    }
    host
}

/// `-N` desta tentativa: parte de `min(8, teto)` e deixa o tuner subir ou
/// descer pelo histórico do host. O número da Config é **teto**, não valor.
async fn tuned_concurrency(host: &str, ceiling: u32) -> u32 {
    let ceiling = ceiling.max(1);
    let current = last_n_map()
        .lock()
        .ok()
        .and_then(|m| m.get(host).copied())
        .unwrap_or_else(|| DEFAULT_START_N.min(ceiling));
    let suggested = super::adaptive_concurrency::global()
        .lock()
        .await
        .suggest(host, current, ceiling);
    suggested.max(1)
}

fn remember_concurrency(host: &str, n: u32) {
    if let Ok(mut m) = last_n_map().lock() {
        m.insert(host.to_string(), n);
    }
}

/// Registra a vazão observada. Só amostras que significam alguma coisa: menos
/// de 3 s ou de 5 MB é ruído de conexão, não capacidade.
async fn record_throughput(host: &str, n: u32, bytes: u64, secs: f64) {
    if secs < 3.0 || bytes < 5 * 1024 * 1024 {
        return;
    }
    let bps = bytes as f64 / secs;
    super::adaptive_concurrency::global()
        .lock()
        .await
        .record(host, n, bps);
    tracing::debug!(
        "[tuner] {} n={} throughput={:.0} B/s ({} bytes em {:.1}s)",
        host,
        n,
        bps,
        bytes,
        secs
    );
}

async fn record_host_rate_limit(host: &str) {
    super::adaptive_concurrency::global()
        .lock()
        .await
        .record_rate_limit(host);
}

/// Template de progresso. Além do progresso, pede `info.*` do formato em
/// download (o yt-dlp avalia o template sobre `{'info': format_dict,
/// 'progress': …}`, `downloader/common.py`), o que dá resolução, codec,
/// container e tamanho de cada stream sem um segundo processo.
pub(crate) const PROGRESS_TEMPLATE: &str = "download:%(progress._percent_str)s|eta:%(progress.eta)s|spd:%(progress.speed)s|dl:%(progress.downloaded_bytes)s|tot:%(progress.total_bytes)s|est:%(progress.total_bytes_estimate)s|fi:%(progress.fragment_index)s|fc:%(progress.fragment_count)s|el:%(progress.elapsed)s|fid:%(info.format_id)s|h:%(info.height)s|w:%(info.width)s|fps:%(info.fps)s|vc:%(info.vcodec)s|ac:%(info.acodec)s|ext:%(info.ext)s|fsz:%(info.filesize,info.filesize_approx)s|note:%(info.format_note)s";

/// Normaliza o argv escrito pelo usuário: tira o nome do programa, garante a
/// instrumentação que a tela precisa (`--newline`, `--progress`, template,
/// `--print after_move:…`, `--no-quiet`), um `-o` quando falta e a URL no
/// fim. Nada mais é alterado: o usuário pediu para rodar *aquele* comando.
pub(crate) fn prepare_override_args(
    argv: Vec<String>,
    url: &str,
    output_dir: &Path,
) -> Vec<String> {
    let mut args = argv;
    if let Some(first) = args.first() {
        let name = Path::new(first)
            .file_name()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if name.starts_with("yt-dlp") || name.starts_with("youtube-dl") {
            args.remove(0);
        }
    }
    let has = |flag: &str, args: &[String]| {
        args.iter()
            .any(|a| a == flag || a.starts_with(&format!("{flag}=")))
    };
    if !has("--newline", &args) {
        args.push("--newline".to_string());
    }
    if !has("--progress", &args) {
        args.push("--progress".to_string());
    }
    if !has("--no-quiet", &args) {
        args.push("--no-quiet".to_string());
    }
    if !has("--progress-template", &args) {
        args.push("--progress-template".to_string());
        args.push(PROGRESS_TEMPLATE.to_string());
    }
    if !args
        .iter()
        .any(|a| a.starts_with("after_move:LIBREGET_FILEPATH"))
    {
        args.push("--print".to_string());
        args.push("after_move:LIBREGET_FILEPATH:%(filepath)s".to_string());
    }
    let has_output = ["-o", "--output", "-P", "--paths"]
        .iter()
        .any(|f| has(f, &args));
    if !has_output {
        args.push("-o".to_string());
        args.push(
            output_dir
                .join("%(title).200s.%(ext)s")
                .to_string_lossy()
                .to_string(),
        );
    }
    if !args.iter().any(|a| a == url) {
        args.push(url.to_string());
    }
    args
}

pub fn set_ext_cookie_path_fn(f: impl Fn() -> PathBuf + Send + Sync + 'static) {
    let _ = EXT_COOKIE_PATH_FN.set(Box::new(f));
}

pub fn set_per_domain_cookie_fn(f: impl Fn(&str) -> Option<PathBuf> + Send + Sync + 'static) {
    let _ = PER_DOMAIN_COOKIE_FN.set(Box::new(f));
}

pub fn set_managed_cookies_only_fn(f: impl Fn() -> bool + Send + Sync + 'static) {
    let _ = MANAGED_COOKIES_ONLY_FN.set(Box::new(f));
}

fn managed_cookies_only() -> bool {
    MANAGED_COOKIES_ONLY_FN.get().map(|f| f()).unwrap_or(true)
}

pub fn set_global_cookie_file_fn(f: impl Fn() -> Option<String> + Send + Sync + 'static) {
    let _ = GLOBAL_COOKIE_FILE_FN.set(Box::new(f));
}

pub fn set_cookies_from_browser_fn(f: impl Fn() -> String + Send + Sync + 'static) {
    let _ = COOKIES_FROM_BROWSER_FN.set(Box::new(f));
}

pub fn set_manual_cookie_header_fn(f: impl Fn() -> String + Send + Sync + 'static) {
    let _ = MANUAL_COOKIE_HEADER_FN.set(Box::new(f));
}

pub fn set_ext_referer_fn(f: impl Fn(&str) -> Option<String> + Send + Sync + 'static) {
    let _ = EXT_REFERER_FN.set(Box::new(f));
}

pub fn set_include_auto_subs_fn(f: impl Fn() -> bool + Send + Sync + 'static) {
    let _ = INCLUDE_AUTO_SUBS_FN.set(Box::new(f));
}

fn include_auto_subs_setting() -> bool {
    INCLUDE_AUTO_SUBS_FN.get().map(|f| f()).unwrap_or(false)
}

pub fn set_caption_locale_fn(f: impl Fn() -> String + Send + Sync + 'static) {
    let _ = CAPTION_LOCALE_FN.set(Box::new(f));
}

fn caption_locale_setting() -> String {
    let lang = CAPTION_LOCALE_FN
        .get()
        .map(|f| f())
        .unwrap_or_else(|| "en".to_string());
    let lang = lang.trim();
    if lang.is_empty() {
        "en".to_string()
    } else {
        lang.to_string()
    }
}

fn requested_caption_locales() -> Vec<String> {
    caption_locale_setting()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}

pub fn set_keep_vtt_fn(f: impl Fn() -> bool + Send + Sync + 'static) {
    let _ = KEEP_VTT_FN.set(Box::new(f));
}

fn keep_vtt_setting() -> bool {
    KEEP_VTT_FN.get().map(|f| f()).unwrap_or(false)
}

pub fn set_translate_metadata_fn(f: impl Fn() -> Option<String> + Send + Sync + 'static) {
    let _ = TRANSLATE_METADATA_FN.set(Box::new(f));
}

fn translate_metadata_lang() -> Option<String> {
    TRANSLATE_METADATA_FN.get().and_then(|f| f())
}

static ACTIVE_PROCESS_PIDS: OnceLock<std::sync::Mutex<HashMap<u64, u32>>> = OnceLock::new();

fn active_process_pids() -> &'static std::sync::Mutex<HashMap<u64, u32>> {
    ACTIVE_PROCESS_PIDS.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

fn register_download_process(download_id: u64, pid: u32) {
    if let Ok(mut pids) = active_process_pids().lock() {
        pids.insert(download_id, pid);
    }
}

fn unregister_download_process(download_id: u64) {
    if let Ok(mut pids) = active_process_pids().lock() {
        pids.remove(&download_id);
    }
}

#[cfg(unix)]
fn signal_process_pid(pid: u32, signal: &str) -> bool {
    // Negative pid = whole process group (workers spawn with
    // process_group(0)); fall back to the single pid.
    let group = std::process::Command::new("kill")
        .arg(signal)
        .arg("--")
        .arg(format!("-{}", pid))
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    group
        || std::process::Command::new("kill")
            .arg(signal)
            .arg(pid.to_string())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
}

#[cfg(unix)]
fn signal_download_process(download_id: u64, signal: &str) -> bool {
    let pid = active_process_pids()
        .lock()
        .ok()
        .and_then(|pids| pids.get(&download_id).copied());
    let Some(pid) = pid else {
        return false;
    };
    signal_process_pid(pid, signal)
}

// Issue #307: pausing on Windows always reported "failed to pause" because
// this arm was a stub returning false. Windows has no SIGSTOP; the equivalent
// is NtSuspendProcess/NtResumeProcess from ntdll (what Process Explorer uses).
// They are undocumented but ABI-stable since XP; resolved via GetProcAddress
// so nothing breaks at link time if they ever disappear.
#[cfg(windows)]
fn signal_process_pid(pid: u32, signal: &str) -> bool {
    use std::ffi::c_void;
    use std::os::raw::{c_char, c_int};

    type Handle = *mut c_void;

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(desired_access: u32, inherit_handle: c_int, process_id: u32) -> Handle;
        fn CloseHandle(handle: Handle) -> c_int;
        fn GetModuleHandleA(module_name: *const c_char) -> Handle;
        fn GetProcAddress(module: Handle, proc_name: *const c_char) -> *mut c_void;
    }

    const PROCESS_SUSPEND_RESUME: u32 = 0x0800;

    let suspend = signal == "-STOP";
    unsafe {
        let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr());
        if ntdll.is_null() {
            return false;
        }
        let proc_name = if suspend {
            c"NtSuspendProcess"
        } else {
            c"NtResumeProcess"
        };
        let addr = GetProcAddress(ntdll, proc_name.as_ptr());
        if addr.is_null() {
            return false;
        }
        let func: extern "system" fn(Handle) -> i32 = std::mem::transmute(addr);
        let handle = OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid);
        if handle.is_null() {
            return false;
        }
        let status = func(handle);
        CloseHandle(handle);
        status >= 0
    }
}

#[cfg(not(any(unix, windows)))]
fn signal_process_pid(_pid: u32, _signal: &str) -> bool {
    false
}

#[cfg(windows)]
fn signal_download_process(download_id: u64, signal: &str) -> bool {
    let pid = active_process_pids()
        .lock()
        .ok()
        .and_then(|pids| pids.get(&download_id).copied());
    let Some(pid) = pid else {
        return false;
    };
    signal_process_pid(pid, signal)
}

#[cfg(not(any(unix, windows)))]
fn signal_download_process(_download_id: u64, _signal: &str) -> bool {
    false
}

/// Suspend/resume an arbitrary worker pid (round 10: Nami profile
/// pulls pause/resume their gallery-dl workers, not just queue
/// downloads). Windows: NtSuspendProcess/NtResumeProcess.
pub fn suspend_process_pid(pid: u32) -> bool {
    signal_process_pid(pid, "-STOP")
}

pub fn resume_process_pid(pid: u32) -> bool {
    signal_process_pid(pid, "-CONT")
}

pub fn pause_download_process(download_id: u64) -> bool {
    signal_download_process(download_id, "-STOP")
}

pub fn resume_download_process(download_id: u64) -> bool {
    signal_download_process(download_id, "-CONT")
}

fn normalize_youtube_lang(lang: &str) -> String {
    match lang.trim() {
        "zh" | "zh-CN" | "zh-cn" | "zh-Hans" | "zh-hans" => "zh-CN".to_string(),
        "zh-TW" | "zh-tw" | "zh-Hant" | "zh-hant" => "zh-TW".to_string(),
        "zh-HK" | "zh-hk" => "zh-HK".to_string(),
        other => other.to_string(),
    }
}

pub fn set_preferred_video_codec_fn(f: impl Fn() -> String + Send + Sync + 'static) {
    let _ = PREFERRED_VIDEO_CODEC_FN.set(Box::new(f));
}

fn preferred_video_codec_setting() -> String {
    PREFERRED_VIDEO_CODEC_FN
        .get()
        .map(|f| f())
        .unwrap_or_else(|| "none".to_string())
}

pub fn set_sponsorblock_fn(f: impl Fn() -> bool + Send + Sync + 'static) {
    let _ = SPONSORBLOCK_FN.set(Box::new(f));
}

fn sponsorblock_enabled() -> bool {
    SPONSORBLOCK_FN.get().map(|f| f()).unwrap_or(false)
}

pub fn set_sponsorblock_mode_fn(f: impl Fn() -> String + Send + Sync + 'static) {
    let _ = SPONSORBLOCK_MODE_FN.set(Box::new(f));
}

fn sponsorblock_mode() -> String {
    SPONSORBLOCK_MODE_FN
        .get()
        .map(|f| f())
        .unwrap_or_else(|| "remove".to_string())
}

pub fn set_sponsorblock_categories_fn(f: impl Fn() -> Vec<String> + Send + Sync + 'static) {
    let _ = SPONSORBLOCK_CATEGORIES_FN.set(Box::new(f));
}

fn sponsorblock_categories() -> Vec<String> {
    SPONSORBLOCK_CATEGORIES_FN
        .get()
        .map(|f| f())
        .unwrap_or_default()
}

pub fn set_split_chapters_fn(f: impl Fn() -> bool + Send + Sync + 'static) {
    let _ = SPLIT_CHAPTERS_FN.set(Box::new(f));
}

fn split_chapters_enabled() -> bool {
    SPLIT_CHAPTERS_FN.get().map(|f| f()).unwrap_or(false)
}

pub fn set_embed_metadata_fn(f: impl Fn() -> bool + Send + Sync + 'static) {
    let _ = EMBED_METADATA_FN.set(Box::new(f));
}

fn embed_metadata_enabled() -> bool {
    EMBED_METADATA_FN.get().map(|f| f()).unwrap_or(true)
}

pub fn set_embed_thumbnail_fn(f: impl Fn() -> bool + Send + Sync + 'static) {
    let _ = EMBED_THUMBNAIL_FN.set(Box::new(f));
}

fn embed_thumbnail_enabled() -> bool {
    EMBED_THUMBNAIL_FN.get().map(|f| f()).unwrap_or(true)
}

pub fn set_speed_limit_fn(f: impl Fn() -> Option<String> + Send + Sync + 'static) {
    let _ = SPEED_LIMIT_FN.set(Box::new(f));
}

fn speed_limit_value() -> Option<String> {
    SPEED_LIMIT_FN.get().and_then(|f| f())
}

pub fn set_insecure_tls_fn(f: impl Fn() -> bool + Send + Sync + 'static) {
    let _ = INSECURE_TLS_FN.set(Box::new(f));
}

/// Verificar certificado é o default. `Vec` vazio quando ligado, para o
/// chamador poder simplesmente estender a lista de argumentos.
pub fn insecure_tls_args() -> Vec<String> {
    if INSECURE_TLS_FN.get().map(|f| f()).unwrap_or(false) {
        vec!["--no-check-certificates".to_string()]
    } else {
        Vec::new()
    }
}

pub fn set_live_from_start_fn(f: impl Fn() -> bool + Send + Sync + 'static) {
    let _ = LIVE_FROM_START_FN.set(Box::new(f));
}

fn live_from_start_enabled() -> bool {
    LIVE_FROM_START_FN.get().map(|f| f()).unwrap_or(false)
}

pub fn set_concurrent_fragments_fn(f: impl Fn() -> u32 + Send + Sync + 'static) {
    let _ = CONCURRENT_FRAGMENTS_FN.set(Box::new(f));
}

fn concurrent_fragments_value() -> u32 {
    CONCURRENT_FRAGMENTS_FN.get().map(|f| f()).unwrap_or(1)
}

pub fn set_user_agent_fn(f: impl Fn() -> Option<String> + Send + Sync + 'static) {
    let _ = USER_AGENT_FN.set(Box::new(f));
}

fn user_agent_setting() -> Option<String> {
    USER_AGENT_FN.get().and_then(|f| f())
}

pub fn set_extra_ytdlp_flags_fn(f: impl Fn() -> Vec<String> + Send + Sync + 'static) {
    let _ = EXTRA_YTDLP_FLAGS_FN.set(Box::new(f));
}

fn extra_ytdlp_flags_setting() -> Vec<String> {
    EXTRA_YTDLP_FLAGS_FN.get().map(|f| f()).unwrap_or_default()
}

pub(crate) fn is_disallowed_ytdlp_flag(flag: &str) -> bool {
    let lower = flag.trim().to_ascii_lowercase();
    let name = lower.split('=').next().unwrap_or(&lower);
    matches!(
        name,
        "--exec"
            | "--exec-before-download"
            | "--external-downloader"
            | "--downloader"
            | "--external-downloader-args"
            | "--downloader-args"
            | "--config-locations"
            | "--config-location"
            | "--alias"
            | "--print-to-file"
    )
}

pub(crate) fn merge_extra_flags(configured: &[String], explicit: &[String]) -> Vec<String> {
    let mut out: Vec<String> = configured
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && !is_disallowed_ytdlp_flag(s))
        .map(String::from)
        .collect();
    for flag in explicit {
        let trimmed = flag.trim();
        if !trimmed.is_empty() && !is_disallowed_ytdlp_flag(trimmed) {
            out.push(trimmed.to_string());
        }
    }
    out
}

pub(crate) fn configured_extra_flags(explicit: &[String]) -> Vec<String> {
    let configured = extra_ytdlp_flags_setting();
    merge_extra_flags(&configured, explicit)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_attempt_args(
    base_args: &[String],
    is_youtube: bool,
    yt_args: &YoutubeExtractorArgs,
    subtitle_args: &[String],
    cfb_arg: Option<&str>,
    aria2c_args: Option<Vec<String>>,
    retry_extra_args: &[String],
    user_extra_flags: &[String],
    url: &str,
) -> Vec<String> {
    let mut args = base_args.to_vec();
    if is_youtube {
        args.extend(yt_args.to_flags());
    }
    if !subtitle_args.is_empty() {
        args.extend(subtitle_args.iter().cloned());
    }
    if let Some(cfb) = cfb_arg {
        args.push("--cookies-from-browser".to_string());
        args.push(cfb.to_string());
    }
    if let Some(a2) = aria2c_args {
        args.extend(a2);
    }
    args.extend(retry_extra_args.iter().cloned());
    args.extend(user_extra_flags.iter().cloned());
    args.push(url.to_string());
    args
}

static EXT_UA_MAP: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

fn ext_ua_map() -> &'static Mutex<HashMap<String, String>> {
    EXT_UA_MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn register_ext_user_agent(url: String, ua: String) {
    if let Ok(mut map) = ext_ua_map().lock() {
        map.insert(url, ua);
    }
}

pub fn clear_ext_user_agent(url: &str) {
    if let Ok(mut map) = ext_ua_map().lock() {
        map.remove(url);
    }
}

fn ext_user_agent_for_url(url: &str) -> Option<String> {
    ext_ua_map().lock().ok().and_then(|m| m.get(url).cloned())
}

static ETA_BY_DOWNLOAD: OnceLock<Mutex<HashMap<u64, u64>>> = OnceLock::new();

fn eta_map() -> &'static Mutex<HashMap<u64, u64>> {
    ETA_BY_DOWNLOAD.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn record_eta(download_id: u64, eta_seconds: u64) {
    if let Ok(mut m) = eta_map().lock() {
        m.insert(download_id, eta_seconds);
    }
}

pub fn get_eta(download_id: u64) -> Option<u64> {
    eta_map()
        .lock()
        .ok()
        .and_then(|m| m.get(&download_id).copied())
}

pub fn clear_eta(download_id: u64) {
    if let Ok(mut m) = eta_map().lock() {
        m.remove(&download_id);
    }
}

static EXT_HEADERS_MAP: OnceLock<Mutex<HashMap<String, HashMap<String, String>>>> = OnceLock::new();

fn ext_headers_map() -> &'static Mutex<HashMap<String, HashMap<String, String>>> {
    EXT_HEADERS_MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn register_ext_headers(url: String, headers: HashMap<String, String>) {
    if let Ok(mut map) = ext_headers_map().lock() {
        map.insert(url, headers);
    }
}

pub fn clear_ext_headers(url: &str) {
    if let Ok(mut map) = ext_headers_map().lock() {
        map.remove(url);
    }
}

fn ext_headers_for_url(url: &str) -> Option<HashMap<String, String>> {
    ext_headers_map()
        .lock()
        .ok()
        .and_then(|m| m.get(url).cloned())
}

fn ext_referer_for_url(url: &str) -> Option<String> {
    EXT_REFERER_FN.get().and_then(|f| f(url))
}

fn cookies_from_browser_setting() -> String {
    COOKIES_FROM_BROWSER_FN
        .get()
        .map(|f| f())
        .unwrap_or_default()
}

fn manual_cookie_header_setting() -> Option<String> {
    let raw = MANUAL_COOKIE_HEADER_FN
        .get()
        .map(|f| f())
        .unwrap_or_default();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let parsed = crate::core::cookie_parser::parse_cookie_input(trimmed, "");
    if !parsed.cookie_string.trim().is_empty() {
        Some(parsed.cookie_string)
    } else {
        Some(trimmed.to_string())
    }
}

pub fn ext_cookie_path() -> PathBuf {
    EXT_COOKIE_PATH_FN
        .get()
        .map(|f| f())
        .unwrap_or_else(|| PathBuf::from(""))
}

pub fn ext_cookie_path_if_fresh() -> Option<PathBuf> {
    let source = ext_cookie_path();
    if !source.exists() {
        return None;
    }
    let metadata = std::fs::metadata(&source).ok()?;
    let modified = metadata.modified().ok()?;
    if modified.elapsed().unwrap_or_default() >= std::time::Duration::from_secs(604800) {
        return None;
    }
    Some(source)
}

fn global_cookie_file() -> Option<String> {
    GLOBAL_COOKIE_FILE_FN.get().and_then(|f| f())
}

static YTDLP_UPDATING: AtomicBool = AtomicBool::new(false);
static YTDLP_UPDATE_CHECKED: AtomicBool = AtomicBool::new(false);
static YTDLP_PATH_CACHE: std::sync::RwLock<Option<Option<PathBuf>>> = std::sync::RwLock::new(None);
static FFMPEG_LOCATION_CACHE: std::sync::RwLock<Option<Option<String>>> =
    std::sync::RwLock::new(None);
static JS_RUNTIME_CACHE: std::sync::RwLock<Option<String>> = std::sync::RwLock::new(None);
static RATE_LIMIT_429_COUNT: AtomicU64 = AtomicU64::new(0);
static RATE_LIMIT_429_LAST_TS: AtomicU64 = AtomicU64::new(0);
static COOKIE_ERROR_FLAG: AtomicBool = AtomicBool::new(false);

pub fn has_cookie_error() -> bool {
    COOKIE_ERROR_FLAG.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn clear_cookie_error() {
    COOKIE_ERROR_FLAG.store(false, std::sync::atomic::Ordering::Relaxed);
}

fn rate_limit_429_count() -> u64 {
    let last = RATE_LIMIT_429_LAST_TS.load(Ordering::Relaxed);
    if last == 0 {
        return 0;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    if now.saturating_sub(last) > 1800 {
        RATE_LIMIT_429_COUNT.store(0, Ordering::Relaxed);
        RATE_LIMIT_429_LAST_TS.store(0, Ordering::Relaxed);
        return 0;
    }
    RATE_LIMIT_429_COUNT.load(Ordering::Relaxed)
}

fn rate_limit_429_increment() {
    RATE_LIMIT_429_COUNT.fetch_add(1, Ordering::Relaxed);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    RATE_LIMIT_429_LAST_TS.store(now, Ordering::Relaxed);
}

pub fn reset_ytdlp_cache() {
    if let Ok(mut cache) = YTDLP_PATH_CACHE.write() {
        *cache = None;
    }
}

pub fn reset_ffmpeg_location_cache() {
    if let Ok(mut cache) = FFMPEG_LOCATION_CACHE.write() {
        *cache = None;
    }
}

pub fn reset_js_runtime_cache() {
    if let Ok(mut cache) = JS_RUNTIME_CACHE.write() {
        *cache = None;
    }
}

/// Teto de espera das sondas de manutenção que rodam em `spawn_blocking`
/// (round 5). As três sondas seguram um permit de info enquanto o processo
/// roda; sem teto, um processo/pipe pendurado vazava o permit para sempre —
/// dois vazamentos travavam todas as buscas de info sem nenhum processo
/// vivo. Com o timeout, a espera é abandonada, o permit cai junto e o
/// resultado da thread órfã é descartado.
const MAINTENANCE_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Roda `f` em `spawn_blocking` com o teto de `MAINTENANCE_PROBE_TIMEOUT`.
/// `None` em timeout ou em falha da task — o mesmo "sem resultado" que os
/// chamadores já devolvem quando a sonda falha.
async fn bounded_blocking_probe<T, F>(what: &str, f: F) -> Option<T>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    match tokio::time::timeout(MAINTENANCE_PROBE_TIMEOUT, tokio::task::spawn_blocking(f)).await {
        Ok(Ok(value)) => Some(value),
        Ok(Err(e)) => {
            tracing::warn!("[ytdlp] maintenance probe ({}) task failed: {}", what, e);
            None
        }
        Err(_) => {
            tracing::warn!(
                "[ytdlp] maintenance probe ({}) timed out after {}s; releasing its info slot",
                what,
                MAINTENANCE_PROBE_TIMEOUT.as_secs()
            );
            None
        }
    }
}

/// Alvos de `--impersonate` deste binario de yt-dlp, consultados uma vez so.
///
/// A lista nao muda durante a execucao e a consulta custa um processo; sem o
/// cache, todo retry por fingerprint pagaria de novo.
static IMPERSONATE_TARGETS: OnceLock<Option<Vec<super::impersonation::ImpersonateTarget>>> =
    OnceLock::new();

async fn impersonate_targets() -> Option<Vec<super::impersonation::ImpersonateTarget>> {
    if let Some(cached) = IMPERSONATE_TARGETS.get() {
        return cached.clone();
    }

    let bin = ensure_ytdlp().await.ok()?;
    let _slot = acquire_ytdlp_info_slot_bg("impersonate targets").await;
    let output = bounded_blocking_probe("impersonate targets", move || {
        ytdlp_std_command(&bin)
            .arg("--list-impersonate-targets")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
    })
    .await?
    .ok()?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let targets = super::impersonation::parse_targets(&stdout);
    // Lista vazia e ausencia sao a mesma coisa para quem chama: nao ha o que
    // tentar. Guardar `None` evita repetir a consulta num build sem curl_cffi.
    let value = if targets.is_empty() {
        None
    } else {
        Some(targets)
    };
    let _ = IMPERSONATE_TARGETS.set(value.clone());
    value
}

/// URL do provedor de PO token, se o usuario tiver um rodando.
///
/// Fica em variavel de ambiente de proposito: o provedor e um servico externo
/// (Docker ou Node), a maioria dos usuarios nunca vai ter um, e um campo em
/// settings.json custaria migracao para todo mundo por causa de poucos.
/// Sonda o provedor antes de apontar o yt-dlp para ele.
///
/// O `extractor_args` so devolve argumentos para um provedor `Ready`, e essa
/// regra existe por um motivo concreto: um endereco configurado mas morto faz o
/// yt-dlp esperar o timeout em *todo* download, o que e pior do que nao ter
/// provedor. Timeout curto porque isto roda no caminho de um retry.
async fn probe_pot_provider(base_url: &str) -> super::pot_provider::ProviderHealth {
    let client = match super::http_client::apply_global_proxy(reqwest::Client::builder())
        .timeout(std::time::Duration::from_secs(3))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return super::pot_provider::ProviderHealth::Unhealthy {
                detail: e.to_string(),
            };
        }
    };

    match client.get(format!("{base_url}/ping")).send().await {
        Ok(resp) if resp.status().is_success() => {
            super::pot_provider::ProviderHealth::Ready { version: None }
        }
        Ok(resp) => super::pot_provider::ProviderHealth::Unhealthy {
            detail: format!("HTTP {}", resp.status()),
        },
        Err(_) => super::pot_provider::ProviderHealth::Unreachable {
            base_url: base_url.to_string(),
        },
    }
}

fn pot_provider_base_url() -> Option<String> {
    let raw = std::env::var("LIBREGET_POT_PROVIDER_URL").ok()?;
    super::pot_provider::normalize_base_url(&raw)
}

/// Resultado do `--update-to` do boot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateCheck {
    Updated,
    UpToDate,
    /// Havia download rodando: trocar o binário agora quebraria o bootstrap
    /// do PyInstaller (B2). Chamar de novo mais tarde.
    Busy,
    AlreadyChecked,
}

/// `yt-dlp --update-to <canal>` uma vez por sessão, no mesmo canal que
/// `check_ytdlp_freshness` usa (`LIBREGET_YTDLP_CHANNEL`, padrão stable). Antes
/// o boot pedia `nightly` e a freshness pedia `stable`, e um rebaixava o
/// outro (B2).
pub async fn check_ytdlp_update(ytdlp: &Path) -> anyhow::Result<bool> {
    Ok(matches!(
        check_ytdlp_update_detailed(ytdlp).await?,
        UpdateCheck::Updated
    ))
}

pub async fn check_ytdlp_update_detailed(ytdlp: &Path) -> anyhow::Result<UpdateCheck> {
    if YTDLP_UPDATE_CHECKED.load(Ordering::Relaxed) {
        return Ok(UpdateCheck::AlreadyChecked);
    }
    if has_active_ytdlp_processes() {
        return Ok(UpdateCheck::Busy);
    }
    if YTDLP_UPDATE_CHECKED.swap(true, Ordering::Relaxed) {
        return Ok(UpdateCheck::AlreadyChecked);
    }

    let channel = match ytdlp_channel() {
        YtdlpChannel::Stable => "stable",
        YtdlpChannel::Nightly => "nightly",
    };
    let ytdlp = ytdlp.to_path_buf();
    let _slot = acquire_ytdlp_info_slot_bg("update check").await;
    let output = bounded_blocking_probe("update check", move || {
        ytdlp_std_command(&ytdlp)
            .args(["--update-to", channel])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
    })
    .await
    .ok_or_else(|| anyhow!("yt-dlp update check did not complete"))??;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{}{}", stdout, stderr);

    if combined.contains("Updated yt-dlp") || combined.contains("Updating to") {
        tracing::info!("[ytdlp] updated: {}", combined.trim());
        reset_ytdlp_cache();
        Ok(UpdateCheck::Updated)
    } else {
        Ok(UpdateCheck::UpToDate)
    }
}

fn proxy_args() -> Vec<String> {
    match crate::core::http_client::proxy_url() {
        Some(url) => vec!["--proxy".to_string(), url],
        None => Vec::new(),
    }
}

fn redacted_proxy_url(url: &str) -> String {
    if let Some(at) = url.find('@') {
        if let Some(scheme_end) = url.find("://") {
            return format!("{}***{}", &url[..scheme_end + 3], &url[at..]);
        }
    }
    url.to_string()
}

fn proxy_log_label(proxy_url: Option<&str>) -> String {
    match proxy_url {
        Some(url) => format!("proxy={}", redacted_proxy_url(url)),
        None => {
            let proxy = crate::core::http_client::get_proxy_snapshot();
            if proxy.enabled && proxy.host.trim().is_empty() {
                "proxy=system/env fallback (enabled but host is empty)".to_string()
            } else if proxy.enabled {
                "proxy=system/env fallback (invalid proxy settings)".to_string()
            } else {
                "proxy=none (system/env honored if set)".to_string()
            }
        }
    }
}

fn has_explicit_cookie_header(args: &[String]) -> bool {
    args.windows(2).any(|pair| {
        pair[0] == "--add-headers" && pair[1].to_ascii_lowercase().starts_with("cookie:")
    })
}

fn append_cookie_header(args: &mut Vec<String>, cookie_header: &str) {
    args.push("--add-headers".to_string());
    args.push(format!("Cookie:{}", cookie_header));
}

enum MetadataCookieSource {
    PerDomain(PathBuf),
    ManualHeader(String),
    CookieFile(PathBuf),
    Browser(String),
    None,
    ExplicitHeader,
}

fn metadata_cookie_source(url: &str, extra_flags: &[String]) -> MetadataCookieSource {
    if has_explicit_cookie_header(extra_flags) {
        return MetadataCookieSource::ExplicitHeader;
    }

    if let Some(path) = per_domain_cookie_file(url) {
        return MetadataCookieSource::PerDomain(path);
    }

    if let Some(header) = manual_cookie_header_setting() {
        return MetadataCookieSource::ManualHeader(header);
    }

    if let Some(path) = extension_cookie_file() {
        return MetadataCookieSource::CookieFile(path);
    }

    if let Some(path) = global_cookie_file().map(PathBuf::from) {
        return MetadataCookieSource::CookieFile(path);
    }

    let browser = cookies_from_browser_setting();
    if !browser.is_empty() {
        return MetadataCookieSource::Browser(browser);
    }

    MetadataCookieSource::None
}

fn append_metadata_cookie_args(
    args: &mut Vec<String>,
    url: &str,
    extra_flags: &[String],
    context: &str,
) {
    match metadata_cookie_source(url, extra_flags) {
        MetadataCookieSource::PerDomain(path) => {
            args.push("--cookies".to_string());
            args.push(path.to_string_lossy().to_string());
            tracing::debug!("[yt-dlp] using per-domain cookies for {}", context);
        }
        MetadataCookieSource::ManualHeader(header) => {
            append_cookie_header(args, &header);
            tracing::debug!("[yt-dlp] using manual cookie header for {}", context);
        }
        MetadataCookieSource::CookieFile(path) => {
            args.push("--cookies".to_string());
            args.push(path.to_string_lossy().to_string());
        }
        MetadataCookieSource::Browser(browser) => {
            args.push("--cookies-from-browser".to_string());
            args.push(browser);
        }
        MetadataCookieSource::ExplicitHeader => {
            tracing::debug!(
                "[yt-dlp] skipping cookies-from-browser for {} because explicit Cookie header was provided",
                context
            );
        }
        MetadataCookieSource::None => {}
    }
}

struct YtRateLimiter {
    semaphore: tokio::sync::Semaphore,
    last_request_ns: AtomicU64,
}

impl YtRateLimiter {
    async fn acquire(&self) {
        let _permit = self
            .semaphore
            .acquire()
            .await
            .unwrap_or_else(|_| panic!("semaphore closed"));
        let min_interval_ns = 500_000_000u64;
        let now_ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        let last = self.last_request_ns.load(Ordering::Relaxed);
        let elapsed = now_ns.saturating_sub(last);
        if elapsed < min_interval_ns {
            let wait_ns = min_interval_ns - elapsed;
            let wait_duration = std::time::Duration::from_nanos(wait_ns);
            tokio::time::sleep(wait_duration).await;
        }
        self.last_request_ns.store(now_ns, Ordering::Relaxed);
    }
}

static YT_RATE_LIMITER: OnceLock<YtRateLimiter> = OnceLock::new();

/// Processos yt-dlp lançando ao mesmo tempo (B1).
///
/// O binário é PyInstaller onefile: cada lançamento extrai 72 MB para o temp
/// antes de rodar uma linha de Python. Com 6 a 16 processos simultâneos (info
/// de cada URL colada, sonda de legenda, download, `--version` do boot) o
/// bootstrap foi de 1 s para 13 a 94 s e o YouTube caía em "Timeout fetching
/// video info (90 s)". Três permits: processos curtos (info, playlist,
/// versão) seguram o permit até sair; um download segura só o bootstrap,
/// liberando na primeira linha de saída ou depois de `BOOT_SLOT_MAX_HOLD`.
pub const YTDLP_SLOTS: usize = 3;
const BOOT_SLOT_MAX_HOLD: std::time::Duration = std::time::Duration::from_secs(20);

static YTDLP_SLOT_SEMAPHORE: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();

fn ytdlp_slots() -> Arc<tokio::sync::Semaphore> {
    YTDLP_SLOT_SEMAPHORE
        .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(YTDLP_SLOTS)))
        .clone()
}

/// Pool separado para buscas de informação (round 3, D-core).
///
/// Antes havia UM semáforo para tudo: um download segurava o permit só no
/// bootstrap, mas uma busca de info segura o dela até o processo sair —
/// com timeout de até 90 s e até 3 tentativas. Três infos lentas ocupavam
/// os 3 permits e um download novo esperava 24–58 s por uma vaga que não
/// tinha nada a ver com a transferência em si ("slot acquired after Xs").
/// Info e download agora têm pools próprios: info nunca espera atrás de
/// download e download nunca espera atrás de info. O total de bootstraps
/// simultâneos continua limitado (3 + 2), abaixo da faixa de 6–16 que
/// derrubava o bootstrap na B1.
pub const YTDLP_INFO_SLOTS: usize = 2;

static YTDLP_INFO_SLOT_SEMAPHORE: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();

fn ytdlp_info_slots() -> Arc<tokio::sync::Semaphore> {
    YTDLP_INFO_SLOT_SEMAPHORE
        .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(YTDLP_INFO_SLOTS)))
        .clone()
}

/// Via de fundo das buscas de info (round 5).
///
/// Antes UMA fila FIFO servia todo mundo: downloads de verdade, o estimador
/// de tamanho (que dispara uma busca por entrada de playlist e abandona a
/// chamada no timeout — a task Rust continuava na fila, na frente dos
/// downloads), o prefetch do seletor e as sondas de manutenção. Um download
/// esperou 59–66 s por uma vaga atrás de sondas que ninguém queria mais.
/// Agora o trabalho de fundo (sondas de manutenção, listagem incremental de
/// monitoramento, enumeração do Vimeo) tem pool próprio de 1 permit: ele
/// pode esperar, mas nunca ocupa a via prioritária de quem está baixando.
pub const YTDLP_BG_INFO_SLOTS: usize = 1;

static YTDLP_BG_INFO_SLOT_SEMAPHORE: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();

fn ytdlp_bg_info_slots() -> Arc<tokio::sync::Semaphore> {
    YTDLP_BG_INFO_SLOT_SEMAPHORE
        .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(YTDLP_BG_INFO_SLOTS)))
        .clone()
}

/// Prioridade de uma busca de info: `Priority` é a via dos downloads e das
/// buscas que o usuário está olhando; `Background` é a via das sondas e do
/// trabalho que pode esperar sem segurar ninguém.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SlotPriority {
    Priority,
    Background,
}

/// Permits livres agora (para testes e diagnóstico).
pub fn ytdlp_slots_available() -> usize {
    ytdlp_slots().available_permits()
}

/// Permits de info livres agora (para testes e diagnóstico).
pub fn ytdlp_info_slots_available() -> usize {
    ytdlp_info_slots().available_permits()
}

/// Permits de info de fundo livres agora (para testes e diagnóstico).
pub fn ytdlp_bg_info_slots_available() -> usize {
    ytdlp_bg_info_slots().available_permits()
}

/// Espera uma vaga de INFO prioritária para lançar um yt-dlp curto (info,
/// playlist, versão, sondas). Nunca compete com os permits de bootstrap de
/// download nem com a via de fundo.
pub async fn acquire_ytdlp_info_slot(what: &str) -> tokio::sync::OwnedSemaphorePermit {
    acquire_slot_from(ytdlp_info_slots(), what).await
}

/// Espera uma vaga de INFO de fundo. Sondas de manutenção e listagens de
/// monitoramento passam por aqui: esperam o quanto for, sem ocupar a via
/// prioritária.
pub async fn acquire_ytdlp_info_slot_bg(what: &str) -> tokio::sync::OwnedSemaphorePermit {
    acquire_slot_from(ytdlp_bg_info_slots(), what).await
}

async fn acquire_info_slot_for(
    priority: SlotPriority,
    what: &str,
) -> tokio::sync::OwnedSemaphorePermit {
    match priority {
        SlotPriority::Priority => acquire_ytdlp_info_slot(what).await,
        SlotPriority::Background => acquire_ytdlp_info_slot_bg(what).await,
    }
}

/// Espera uma vaga para lançar um yt-dlp. A espera vai para o log do download
/// (`[libreget] waiting for a yt-dlp slot`) para a demora ter explicação.
pub async fn acquire_ytdlp_slot(what: &str) -> tokio::sync::OwnedSemaphorePermit {
    acquire_slot_from(ytdlp_slots(), what).await
}

/// De quanto em quanto tempo uma espera por vaga volta a se anunciar no log.
/// Antes a espera só dizia uma vez que estava esperando e depois ficava
/// muda para sempre — uma espera de 60 s parecia um travamento.
const SLOT_WAIT_REPORT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(20);

async fn acquire_slot_from(
    sem: Arc<tokio::sync::Semaphore>,
    what: &str,
) -> tokio::sync::OwnedSemaphorePermit {
    let dl_id = log_hook::current_download_id();
    let report = move |msg: &str| {
        tracing::info!("{}", msg);
        if let Some(id) = dl_id {
            log_hook::emit_log(id, msg);
        }
    };
    acquire_slot_from_with_reporter(sem, what, SLOT_WAIT_REPORT_INTERVAL, Some(&report)).await
}

/// Núcleo da espera por vaga, com o intervalo de anúncio e o destino dos
/// anúncios parametrizados para os testes poderem encurtar e capturar.
/// Enquanto espera, a cada `report_interval` emite pelo `reporter` (no
/// caminho público: tracing + log do download) a linha "still waiting".
async fn acquire_slot_from_with_reporter(
    sem: Arc<tokio::sync::Semaphore>,
    what: &str,
    report_interval: std::time::Duration,
    reporter: Option<&(dyn Fn(&str) + Send + Sync)>,
) -> tokio::sync::OwnedSemaphorePermit {
    if let Ok(permit) = sem.clone().try_acquire_owned() {
        return permit;
    }
    let started = std::time::Instant::now();
    let dl_id = log_hook::current_download_id();
    tracing::info!("[yt-dlp] waiting for a slot ({})", what);
    if let Some(id) = dl_id {
        log_hook::emit_log(
            id,
            &format!("[libreget] waiting for a yt-dlp slot ({})", what),
        );
    }
    let report_interval = report_interval.max(std::time::Duration::from_millis(1));
    let acquire = sem.acquire_owned();
    tokio::pin!(acquire);
    let permit = loop {
        tokio::select! {
            res = &mut acquire => {
                break res.unwrap_or_else(|_| panic!("yt-dlp slot semaphore closed"));
            }
            _ = tokio::time::sleep(report_interval) => {
                let msg = format!(
                    "[libreget] still waiting for a yt-dlp slot ({}) — {}s so far; other lookups are ahead of this one",
                    what,
                    started.elapsed().as_secs()
                );
                match reporter {
                    Some(report) => report(&msg),
                    None => {
                        tracing::info!("{}", msg);
                        if let Some(id) = dl_id {
                            log_hook::emit_log(id, &msg);
                        }
                    }
                }
            }
        }
    };
    let waited = started.elapsed();
    tracing::info!("[yt-dlp] slot acquired after {:?} ({})", waited, what);
    if let Some(id) = dl_id {
        log_hook::emit_log(
            id,
            &format!(
                "[libreget] yt-dlp slot acquired after {:.1}s",
                waited.as_secs_f64()
            ),
        );
    }
    permit
}

/// Permit de bootstrap de um download, liberável de mais de um lugar (leitor
/// de stdout, leitor de stderr, timer, fim do processo).
type BootSlot = Arc<std::sync::Mutex<Option<tokio::sync::OwnedSemaphorePermit>>>;

async fn hold_boot_slot(what: &str) -> BootSlot {
    let permit = acquire_ytdlp_slot(what).await;
    let slot: BootSlot = Arc::new(std::sync::Mutex::new(Some(permit)));
    let timer_slot = slot.clone();
    tokio::spawn(async move {
        tokio::time::sleep(BOOT_SLOT_MAX_HOLD).await;
        release_boot_slot(&timer_slot);
    });
    slot
}

fn release_boot_slot(slot: &BootSlot) {
    if let Ok(mut guard) = slot.lock() {
        guard.take();
    }
}

/// Apaga as pastas `_MEI*` que o PyInstaller deixou no temp.
///
/// Cada yt-dlp onefile extrai 72 MB para `$TMPDIR/_MEIxxxxxx` e só apaga na
/// saída normal; processo morto (cancelamento, timeout, troca de binário)
/// deixa a pasta. Foram 31 pastas, 2,2 GB. Só pastas com mais de um dia,
/// para nunca tirar o chão de um processo vivo. Devolve quantas apagou.
pub fn cleanup_stale_pyinstaller_dirs() -> usize {
    let temp = std::env::temp_dir();
    let Ok(entries) = std::fs::read_dir(&temp) else {
        return 0;
    };
    let cutoff = std::time::Duration::from_secs(24 * 60 * 60);
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.starts_with("_MEI") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let old_enough = meta
            .modified()
            .ok()
            .and_then(|m| m.elapsed().ok())
            .map(|age| age > cutoff)
            .unwrap_or(false);
        if !old_enough {
            continue;
        }
        if std::fs::remove_dir_all(entry.path()).is_ok() {
            removed += 1;
        }
    }
    if removed > 0 {
        tracing::info!(
            "[yt-dlp] removed {} stale PyInstaller dirs from {}",
            removed,
            temp.display()
        );
    }
    removed
}

/// Há yt-dlp rodando para algum download?
pub fn has_active_ytdlp_processes() -> bool {
    active_process_pids()
        .lock()
        .map(|m| !m.is_empty())
        .unwrap_or(true)
}

fn yt_rate_limiter() -> &'static YtRateLimiter {
    YT_RATE_LIMITER.get_or_init(|| YtRateLimiter {
        semaphore: tokio::sync::Semaphore::new(3),
        last_request_ns: AtomicU64::new(0),
    })
}

const CHROME_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
pub const VIDEO_INFO_PROCESS_TIMEOUT_SECS: u64 = 90;
pub const YOUTUBE_VIDEO_INFO_TOTAL_TIMEOUT_SECS: u64 = 190;
pub const DEFAULT_VIDEO_INFO_TOTAL_TIMEOUT_SECS: u64 = 110;

pub async fn find_ytdlp() -> Option<PathBuf> {
    let _timer_start = std::time::Instant::now();
    let bin_name = if cfg!(target_os = "windows") {
        "yt-dlp.exe"
    } else {
        "yt-dlp"
    };

    #[cfg(target_os = "linux")]
    {
        let flatpak_path = PathBuf::from("/app/bin").join(bin_name);
        if flatpak_path.exists() {
            tracing::debug!("[perf] find_ytdlp took {:?}", _timer_start.elapsed());
            return Some(flatpak_path);
        }
    }

    if let Some(zip) = usable_zipapp().await {
        tracing::debug!("[perf] find_ytdlp took {:?}", _timer_start.elapsed());
        return Some(zip);
    }
    spawn_zipapp_download_if_missing().await;

    // Prefer the managed binary — it bundles yt-dlp-ejs (required for
    // YouTube nsig challenge). System-installed yt-dlp (dnf, apt) often
    // lacks this plugin, causing "Requested format is not available".
    let managed = managed_ytdlp_path()?;
    if managed.exists() {
        tracing::debug!("[perf] find_ytdlp took {:?}", _timer_start.elapsed());
        return Some(managed);
    }

    // Fall back to system PATH. Resolve to an absolute path so the cache
    // check (`path.exists()`) works — a bare "yt-dlp" would always fail.
    let bin_name_owned = bin_name.to_string();
    let found = tokio::task::spawn_blocking(move || {
        crate::core::process::std_command(&bin_name_owned)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .ok()
            .filter(|s| s.success())
    })
    .await
    .ok()
    .flatten();

    if found.is_some() {
        let abs = resolve_absolute_path(bin_name);
        tracing::debug!("[perf] find_ytdlp took {:?}", _timer_start.elapsed());
        return Some(abs);
    }

    tracing::debug!("[perf] find_ytdlp took {:?}", _timer_start.elapsed());
    None
}

/// Resolve a bare binary name to its absolute path via `where` (Windows)
/// or `which` (Unix). Returns the original name as fallback.
fn resolve_absolute_path(bin_name: &str) -> PathBuf {
    let finder = if cfg!(target_os = "windows") {
        "where"
    } else {
        "which"
    };
    if let Ok(output) = crate::core::process::std_command(finder)
        .arg(bin_name)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .output()
    {
        if output.status.success() {
            if let Some(line) = String::from_utf8_lossy(&output.stdout).lines().next() {
                let path = line.trim();
                if !path.is_empty() {
                    return PathBuf::from(path);
                }
            }
        }
    }
    PathBuf::from(bin_name)
}

pub async fn find_ytdlp_cached() -> Option<PathBuf> {
    let _timer_start = std::time::Instant::now();
    if let Ok(cache) = YTDLP_PATH_CACHE.read() {
        if let Some(ref cached) = *cache {
            if let Some(ref path) = cached {
                if path.exists() {
                    tracing::debug!(
                        "[perf] find_ytdlp_cached (hit): {:?}",
                        _timer_start.elapsed()
                    );
                    return cached.clone();
                }
                tracing::warn!("[ytdlp] cached path no longer exists: {}", path.display());
            } else {
                return None;
            }
        }
    }
    let result = find_ytdlp().await;
    if let Ok(mut cache) = YTDLP_PATH_CACHE.write() {
        *cache = Some(result.clone());
    }
    tracing::debug!(
        "[perf] find_ytdlp_cached (miss): {:?}",
        _timer_start.elapsed()
    );
    result
}

/// Where the managed yt-dlp lives. Pure path resolution — it does not check
/// for the file, download it, or start anything. Callers that only need to
/// locate the binary must use this rather than [`ensure_ytdlp`], which spawns
/// a freshness check and a JS-runtime check on every call (#281).
pub fn managed_ytdlp_path() -> Option<PathBuf> {
    // Issue #222: se o usuario apontou um binario proprio, ele ganha do
    // gerenciado. Referenciado no lugar, entao um `apt upgrade` no yt-dlp dele
    // vale imediatamente aqui, sem copia para envelhecer.
    if let Some(custom) = crate::core::binary_overrides::get("yt-dlp") {
        return Some(custom);
    }
    let data = crate::core::paths::app_data_dir()?;
    let bin_name = if cfg!(target_os = "windows") {
        "yt-dlp.exe"
    } else {
        "yt-dlp"
    };
    Some(data.join("bin").join(bin_name))
}

/// Onde fica o zipapp gerido (`yt-dlp.pyz`). `None` quando o usuário apontou
/// um binário próprio: nesse caso o binário dele manda.
pub fn managed_ytdlp_zipapp_path() -> Option<PathBuf> {
    if crate::core::binary_overrides::get("yt-dlp").is_some() {
        return None;
    }
    let data = crate::core::paths::app_data_dir()?;
    Some(data.join("bin").join("yt-dlp.pyz"))
}

pub fn is_ytdlp_zipapp(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("pyz"))
        .unwrap_or(false)
}

/// Versão mínima de Python que o yt-dlp aceita.
const MIN_PYTHON: (u32, u32) = (3, 10);

static PYTHON_CACHE: OnceLock<Option<PathBuf>> = OnceLock::new();

fn parse_python_version(out: &str) -> Option<(u32, u32)> {
    let mut it = out.trim().split('.');
    let major = it.next()?.trim().parse().ok()?;
    let minor = it.next()?.trim().parse().ok()?;
    Some((major, minor))
}

fn python_candidates() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(custom) = std::env::var("LIBREGET_PYTHON") {
        if !custom.trim().is_empty() {
            v.push(PathBuf::from(custom.trim()));
        }
    }
    if cfg!(target_os = "macos") {
        v.push(PathBuf::from("/opt/homebrew/bin/python3"));
        v.push(PathBuf::from("/usr/local/bin/python3"));
    }
    v.push(PathBuf::from("python3"));
    if cfg!(target_os = "windows") {
        v.push(PathBuf::from("python"));
    }
    if cfg!(unix) {
        v.push(PathBuf::from("/usr/bin/python3"));
    }
    v
}

fn probe_python(candidate: &Path) -> Option<PathBuf> {
    let out = crate::core::process::std_command(candidate)
        .args([
            "-c",
            "import sys; print('%d.%d' % sys.version_info[:2]); print(sys.executable)",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines();
    let version = parse_python_version(lines.next()?)?;
    if version < MIN_PYTHON {
        tracing::debug!(
            "[yt-dlp] python {} is {}.{}, below {}.{}",
            candidate.display(),
            version.0,
            version.1,
            MIN_PYTHON.0,
            MIN_PYTHON.1
        );
        return None;
    }
    let exe = lines.next().map(str::trim).filter(|s| !s.is_empty());
    Some(
        exe.map(PathBuf::from)
            .unwrap_or_else(|| candidate.to_path_buf()),
    )
}

/// Um Python ≥ 3.10 da máquina, se houver, para rodar o zipapp do yt-dlp.
///
/// O onefile do PyInstaller extrai 72 MB e 157 binários por lançamento, e o
/// Gatekeeper reavalia cada um: 12 s por `--version` sozinho, 30 a 90 s com a
/// fila cheia (B1). O zipapp no Python do sistema leva 0,4 s. Só vale com
/// 3.10+, que é o mínimo do yt-dlp; o `/usr/bin/python3` 3.9 do macOS não
/// serve. Consultado uma vez por processo.
pub async fn find_python() -> Option<PathBuf> {
    if let Some(cached) = PYTHON_CACHE.get() {
        return cached.clone();
    }
    tokio::task::spawn_blocking(python_cached)
        .await
        .ok()
        .flatten()
}

/// Versão síncrona (bloqueia só na primeira chamada, ~30 ms por candidato).
fn python_cached() -> Option<PathBuf> {
    PYTHON_CACHE
        .get_or_init(|| {
            let found = python_candidates().iter().find_map(|c| probe_python(c));
            match &found {
                Some(p) => tracing::info!("[yt-dlp] python for zipapp: {}", p.display()),
                None => {
                    tracing::info!("[yt-dlp] no python >= 3.10 found; using the onefile binary")
                }
            }
            found
        })
        .clone()
}

/// Comando para lançar este yt-dlp: o zipapp vai via Python, o binário direto.
pub fn ytdlp_command(ytdlp: &Path) -> tokio::process::Command {
    if is_ytdlp_zipapp(ytdlp) {
        if let Some(py) = python_cached() {
            let mut cmd = crate::core::process::command(py);
            cmd.arg(ytdlp);
            return cmd;
        }
    }
    crate::core::process::command(ytdlp)
}

pub fn ytdlp_std_command(ytdlp: &Path) -> std::process::Command {
    if is_ytdlp_zipapp(ytdlp) {
        if let Some(py) = python_cached() {
            let mut cmd = crate::core::process::std_command(py);
            cmd.arg(ytdlp);
            return cmd;
        }
    }
    crate::core::process::std_command(ytdlp)
}

static ZIPAPP_DOWNLOAD_STARTED: AtomicBool = AtomicBool::new(false);

/// Baixa o zipapp em segundo plano (uma vez por sessão) quando há Python mas
/// o `.pyz` ainda não existe. Quem chamou continua com o onefile agora; o
/// próximo lançamento já pega o zipapp.
async fn spawn_zipapp_download_if_missing() {
    if crate::core::dependencies::is_flatpak() {
        return;
    }
    let Some(zip) = managed_ytdlp_zipapp_path() else {
        return;
    };
    if zip.exists() || find_python().await.is_none() {
        return;
    }
    if ZIPAPP_DOWNLOAD_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::Builder::new()
        .name("ytdlp-zipapp".into())
        .spawn(|| {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("ytdlp-zipapp runtime");
            rt.block_on(async {
                match download_ytdlp_zipapp().await {
                    Ok(p) => {
                        tracing::info!("[ytdlp] zipapp ready at {}", p.display());
                        reset_ytdlp_cache();
                    }
                    Err(e) => tracing::warn!("[ytdlp] zipapp download failed: {}", e),
                }
            });
        })
        .ok();
}

/// Zipapp gerido pronto para uso: existe e há Python para ele.
async fn usable_zipapp() -> Option<PathBuf> {
    let zip = managed_ytdlp_zipapp_path()?;
    if !zip.exists() {
        return None;
    }
    find_python().await.map(|_| zip)
}

pub async fn ensure_ytdlp() -> anyhow::Result<PathBuf> {
    let _timer_start = std::time::Instant::now();

    // Zipapp primeiro: sem bootstrap de 72 MB por processo. Se não há Python
    // ou o download falha, o onefile abaixo continua valendo.
    if !crate::core::dependencies::is_flatpak() {
        if let Some(zip) = managed_ytdlp_zipapp_path() {
            if find_python().await.is_some() && !zip.exists() {
                tracing::info!("[ytdlp] managed zipapp missing, downloading...");
                match download_ytdlp_zipapp().await {
                    Ok(path) => {
                        reset_ytdlp_cache();
                        tracing::debug!("[perf] ensure_ytdlp took {:?}", _timer_start.elapsed());
                        return Ok(path);
                    }
                    Err(e) => tracing::warn!(
                        "[ytdlp] failed to download zipapp, falling back to onefile: {}",
                        e
                    ),
                }
            }
        }
    }

    // Always ensure the managed binary exists — it bundles yt-dlp-ejs and
    // works reliably with --js-runtimes and --ffmpeg-location.
    if !crate::core::dependencies::is_flatpak() && usable_zipapp().await.is_none() {
        let managed = managed_ytdlp_path();
        if managed.as_ref().map_or(true, |p| !p.exists()) {
            tracing::info!("[ytdlp] managed binary missing, downloading...");
            match download_ytdlp_binary().await {
                Ok(path) => {
                    reset_ytdlp_cache();
                    std::thread::Builder::new()
                        .name("js-runtime-check".into())
                        .spawn(|| {
                            let rt = tokio::runtime::Builder::new_current_thread()
                                .enable_all()
                                .build()
                                .expect("js-runtime runtime");
                            rt.block_on(async {
                                crate::core::dependencies::ensure_js_runtime().await;
                            });
                        })
                        .ok();
                    tracing::debug!("[perf] ensure_ytdlp took {:?}", _timer_start.elapsed());
                    return Ok(path);
                }
                Err(e) => {
                    tracing::warn!(
                        "[ytdlp] failed to download managed binary, falling back to system: {}",
                        e
                    );
                }
            }
        }
    }

    if let Some(path) = find_ytdlp_cached().await {
        let path_clone = path.clone();
        std::thread::Builder::new()
            .name("ytdlp-freshness".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("freshness runtime");
                rt.block_on(async move {
                    check_ytdlp_freshness(&path_clone).await;
                });
            })
            .ok();
        std::thread::Builder::new()
            .name("js-runtime-check".into())
            .spawn(|| {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("js-runtime runtime");
                rt.block_on(async {
                    crate::core::dependencies::ensure_js_runtime().await;
                });
            })
            .ok();
        tracing::debug!("[perf] ensure_ytdlp took {:?}", _timer_start.elapsed());
        return Ok(path);
    }

    if crate::core::dependencies::is_flatpak() {
        tracing::debug!("[perf] ensure_ytdlp took {:?}", _timer_start.elapsed());
        return Err(anyhow!("yt-dlp not found in Flatpak sandbox"));
    }

    let path = download_ytdlp_binary().await?;
    reset_ytdlp_cache();
    std::thread::Builder::new()
        .name("js-runtime-check".into())
        .spawn(|| {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("js-runtime runtime");
            rt.block_on(async {
                crate::core::dependencies::ensure_js_runtime().await;
            });
        })
        .ok();
    tracing::debug!("[perf] ensure_ytdlp took {:?}", _timer_start.elapsed());
    Ok(path)
}

pub async fn update_ytdlp() -> anyhow::Result<PathBuf> {
    if crate::core::dependencies::is_flatpak() {
        return Err(anyhow!(
            "yt-dlp is provided by the Flatpak runtime and cannot be updated from inside the app"
        ));
    }
    let path = download_ytdlp_binary().await?;
    reset_ytdlp_cache();
    Ok(path)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YtdlpChannel {
    Stable,
    Nightly,
}

fn ytdlp_channel() -> YtdlpChannel {
    match std::env::var("LIBREGET_YTDLP_CHANNEL") {
        Ok(v) if v.trim().eq_ignore_ascii_case("nightly") => YtdlpChannel::Nightly,
        _ => YtdlpChannel::Stable,
    }
}

fn ytdlp_asset_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "yt-dlp.exe"
    } else if cfg!(target_os = "macos") {
        "yt-dlp_macos"
    } else if cfg!(target_arch = "aarch64") {
        "yt-dlp_linux_aarch64"
    } else {
        "yt-dlp"
    }
}

fn ytdlp_release_base(channel: YtdlpChannel) -> &'static str {
    match channel {
        YtdlpChannel::Stable => "https://github.com/yt-dlp/yt-dlp/releases/latest/download",
        YtdlpChannel::Nightly => {
            "https://github.com/yt-dlp/yt-dlp-nightly-builds/releases/latest/download"
        }
    }
}

use crate::core::dependencies::integrity;

async fn download_ytdlp_binary() -> anyhow::Result<PathBuf> {
    let target =
        managed_ytdlp_path().ok_or_else(|| anyhow!("Could not determine data directory"))?;
    download_ytdlp_asset(ytdlp_asset_name(), target).await
}

/// O asset `yt-dlp` da release é o zipapp universal (Python ≥ 3.10).
const YTDLP_ZIPAPP_ASSET: &str = "yt-dlp";

async fn download_ytdlp_zipapp() -> anyhow::Result<PathBuf> {
    let target =
        managed_ytdlp_zipapp_path().ok_or_else(|| anyhow!("Could not determine data directory"))?;
    download_ytdlp_asset(YTDLP_ZIPAPP_ASSET, target).await
}

async fn download_ytdlp_asset(asset: &str, target: PathBuf) -> anyhow::Result<PathBuf> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let channel = ytdlp_channel();
    let base = ytdlp_release_base(channel);
    let download_url = format!("{}/{}", base, asset);
    let sums_url = format!("{}/SHA2-256SUMS", base);

    let client = crate::core::http_client::apply_global_proxy(reqwest::Client::builder())
        .timeout(std::time::Duration::from_secs(120))
        .build()?;

    let response = client.get(&download_url).send().await?;

    if !response.status().is_success() {
        return Err(anyhow!(
            "Failed to download yt-dlp: HTTP {}",
            response.status()
        ));
    }

    let bytes = response.bytes().await?;

    // Verify against the release's published checksums. Fail closed on a
    // mismatch; fail open only when the sums file itself can't be fetched, so
    // a transient GitHub hiccup doesn't block downloads entirely.
    // Fail-closed. O yt-dlp publica `SHA2-256SUMS` em toda release; não
    // conseguir buscá-lo é indistinguível de alguém suprimindo a verificação,
    // então o binário é descartado em vez de instalado sem conferência.
    let expected = integrity::expected_from_sums_url(&client, &sums_url, asset)
        .await
        .map_err(|e| anyhow!("yt-dlp: verificacao de integridade impossivel — {}", e))?;
    integrity::verify_sha256(&bytes, &expected, &format!("yt-dlp ({:?})", channel))?;

    let temp = target.with_file_name(format!(
        "{}.new",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("yt-dlp")
    ));
    let temp_clone = temp.clone();
    tokio::task::spawn_blocking(move || std::fs::write(&temp_clone, &bytes))
        .await
        .map_err(|e| anyhow!("spawn_blocking failed: {}", e))??;

    crate::core::dependencies::replace_managed_binary(&temp, &target)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&target, perms)?;
    }

    #[cfg(target_os = "macos")]
    {
        let target_mac = target.clone();
        let _ = tokio::task::spawn_blocking(move || {
            crate::core::process::std_command("xattr")
                .args(["-d", "com.apple.quarantine"])
                .arg(&target_mac)
                .output()
        })
        .await;
    }

    Ok(target)
}

/// Versão publicada como `releases/latest` do canal, lida do redirect
/// (`…/releases/tag/2026.08.19`). `None` quando a rede falha: sem informação
/// a regra é não mexer no binário.
async fn latest_channel_version(channel: YtdlpChannel) -> Option<(u32, u32, u32)> {
    let repo = match channel {
        YtdlpChannel::Stable => "yt-dlp/yt-dlp",
        YtdlpChannel::Nightly => "yt-dlp/yt-dlp-nightly-builds",
    };
    let client = crate::core::http_client::apply_global_proxy(reqwest::Client::builder())
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .ok()?;
    let resp = client
        .get(format!("https://github.com/{repo}/releases/latest"))
        .send()
        .await
        .ok()?;
    let tag = resp.url().path().rsplit('/').next()?.to_string();
    parse_ytdlp_version(&tag)
}

async fn local_ytdlp_version(path: &Path) -> Option<(u32, u32, u32)> {
    let p = path.to_path_buf();
    let _slot = acquire_ytdlp_info_slot_bg("local version").await;
    let out = bounded_blocking_probe("local version", move || {
        ytdlp_std_command(&p)
            .arg("--version")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
    })
    .await?
    .ok()?;
    parse_ytdlp_version(&String::from_utf8_lossy(&out.stdout))
}

/// Decide se vale baixar o binário do canal. Só quando a release publicada é
/// **mais nova** que a local: a regra antiga (mtime > 2 dias) rebaixava um
/// nightly 2026.08.30 para o stable 2026.08.19 e ainda trocava o arquivo com
/// downloads em andamento — o PyInstaller lê o próprio executável durante o
/// bootstrap, e um swap nesse instante vira `Traceback … pyiboot01_bootstrap`.
pub(crate) fn newer_release_available(
    local: Option<(u32, u32, u32)>,
    remote: Option<(u32, u32, u32)>,
) -> bool {
    matches!((local, remote), (Some(l), Some(r)) if r > l)
}

async fn check_ytdlp_freshness(path: &Path) {
    let is_managed = managed_ytdlp_path().is_some_and(|m| path == m.as_path())
        || managed_ytdlp_zipapp_path().is_some_and(|z| path == z.as_path());
    if !is_managed {
        return;
    }

    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    let Ok(modified) = meta.modified() else {
        return;
    };
    let Ok(age) = modified.elapsed() else {
        return;
    };
    if age <= std::time::Duration::from_secs(2 * 24 * 60 * 60) {
        return;
    }
    // Nunca trocar o binário com yt-dlp rodando: o próximo lançamento faz a
    // checagem de novo.
    if active_process_pids()
        .lock()
        .map(|m| !m.is_empty())
        .unwrap_or(true)
    {
        return;
    }
    if YTDLP_UPDATING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    let path_owned = path.to_path_buf();
    std::thread::Builder::new()
        .name("ytdlp-update".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("ytdlp-update runtime");
            rt.block_on(async {
                let channel = ytdlp_channel();
                let (local, remote) = tokio::join!(
                    local_ytdlp_version(&path_owned),
                    latest_channel_version(channel)
                );
                if newer_release_available(local, remote) {
                    tracing::info!(
                        "yt-dlp {:?} is older than the {:?} release {:?}, updating in background",
                        local,
                        channel,
                        remote
                    );
                    let result = if is_ytdlp_zipapp(&path_owned) {
                        download_ytdlp_zipapp().await
                    } else {
                        download_ytdlp_binary().await
                    };
                    match result {
                        Ok(_) => tracing::info!("yt-dlp updated successfully"),
                        Err(e) => tracing::warn!("Failed to update yt-dlp: {}", e),
                    }
                } else {
                    tracing::debug!(
                        "yt-dlp {:?} is current for {:?} (release {:?}); not re-downloading",
                        local,
                        channel,
                        remote
                    );
                    // Reinicia a janela de 2 dias sem baixar 37 MB à toa.
                    if let Ok(f) = std::fs::File::open(&path_owned) {
                        let _ = f.set_modified(std::time::SystemTime::now());
                    }
                }
                YTDLP_UPDATING.store(false, Ordering::SeqCst);
            });
        })
        .ok();
}

async fn find_ffmpeg_location() -> Option<String> {
    let _timer_start = std::time::Instant::now();
    let result = if let Some(path) = crate::core::dependencies::find_tool("ffmpeg").await {
        if let Some(dir) = path
            .parent()
            .and_then(|d| d.to_str())
            .filter(|s| !s.is_empty())
        {
            Some(dir.to_string())
        } else {
            let resolved =
                crate::core::dependencies::resolve_absolute_path(path.to_str().unwrap_or("ffmpeg"));
            resolved
                .parent()
                .and_then(|d| d.to_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .or_else(|| resolved.to_str().map(|s| s.to_string()))
        }
    } else {
        None
    };
    tracing::debug!(
        "[perf] find_ffmpeg_location took {:?}",
        _timer_start.elapsed()
    );
    result
}

async fn find_ffmpeg_location_cached() -> Option<String> {
    if let Ok(cache) = FFMPEG_LOCATION_CACHE.read() {
        if let Some(ref cached) = *cache {
            if let Some(ref dir) = cached {
                let check_path =
                    std::path::Path::new(dir).join(crate::core::dependencies::bin_name("ffmpeg"));
                if check_path.exists() {
                    return cached.clone();
                }
                tracing::warn!("[ffmpeg] cached location no longer valid: {}", dir);
            } else {
                return None;
            }
        }
    }
    let result = find_ffmpeg_location().await;
    if let Ok(mut cache) = FFMPEG_LOCATION_CACHE.write() {
        *cache = Some(result.clone());
    }
    result
}

fn per_domain_cookie_file(url: &str) -> Option<std::path::PathBuf> {
    if !managed_cookies_only() {
        return None;
    }
    let source = PER_DOMAIN_COOKIE_FN.get()?(url)?;
    if !source.exists() {
        return None;
    }
    let metadata = std::fs::metadata(&source).ok()?;
    let modified = metadata.modified().ok()?;
    if modified.elapsed().unwrap_or_default() >= std::time::Duration::from_secs(604800 * 4) {
        return None;
    }
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("cookies");
    let copy = source.with_file_name(format!("{}-session.txt", stem));
    std::fs::copy(&source, &copy).ok()?;
    Some(copy)
}

/// Returns a disposable copy of the extension cookie file for yt-dlp.
///
/// yt-dlp rewrites `--cookies` files after every run, which corrupts the
/// original cookies written by the Chrome extension. We copy the source
/// file to a sibling temp file so yt-dlp mutates the copy, not the original.
fn extension_cookie_file() -> Option<std::path::PathBuf> {
    let source = ext_cookie_path();
    if !source.exists() {
        return None;
    }
    let metadata = std::fs::metadata(&source).ok()?;
    let modified = metadata.modified().ok()?;
    if modified.elapsed().unwrap_or_default() >= std::time::Duration::from_secs(604800) {
        return None;
    }
    let copy = source.with_file_name("chrome-extension-cookies-session.txt");
    std::fs::copy(&source, &copy).ok()?;
    Some(copy)
}

/// Detect a JavaScript runtime for yt-dlp's nsig challenge solver.
/// yt-dlp standalone binaries cannot discover runtimes from PATH on their
/// own, so we locate the binary and pass it via `--js-runtimes runtime:path`.
fn detect_js_runtime() -> Option<String> {
    let runtimes: &[(&str, &str)] = if cfg!(target_os = "windows") {
        &[
            ("node", "node.exe"),
            ("deno", "deno.exe"),
            ("bun", "bun.exe"),
        ]
    } else {
        &[("node", "node"), ("deno", "deno"), ("bun", "bun")]
    };

    // Try system PATH via `where` (Windows) or `which` (Unix).
    for &(runtime, bin) in runtimes {
        let finder = if cfg!(target_os = "windows") {
            "where"
        } else {
            "which"
        };
        if let Ok(output) = crate::core::process::std_command(finder)
            .arg(bin)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .output()
        {
            if output.status.success() {
                if let Some(line) = String::from_utf8_lossy(&output.stdout).lines().next() {
                    let path = line.trim();
                    if !path.is_empty() && std::path::Path::new(path).exists() {
                        return Some(format!("{}:{}", runtime, path));
                    }
                }
            }
        }
    }

    // Check managed bin dir (Deno auto-downloaded alongside yt-dlp).
    if let Some(bin_dir) = crate::core::paths::app_data_dir().map(|d| d.join("bin")) {
        for &(runtime, bin) in runtimes {
            let managed = bin_dir.join(bin);
            if managed.exists() {
                return Some(format!("{}:{}", runtime, managed.display()));
            }
        }
    }

    // Fallback: well-known install locations on Windows.
    #[cfg(target_os = "windows")]
    {
        if let Some((runtime, path)) = find_windows_js_runtime() {
            return Some(format!("{}:{}", runtime, path.display()));
        }
    }

    None
}

#[cfg(target_os = "windows")]
pub(crate) fn find_windows_js_runtime() -> Option<(&'static str, PathBuf)> {
    let local_app_data = std::env::var("LOCALAPPDATA").ok();
    let user_profile = std::env::var("USERPROFILE").ok();
    windows_js_runtime_candidates(local_app_data.as_deref(), user_profile.as_deref())
        .into_iter()
        .find(|(_, path)| path.exists())
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn windows_js_runtime_candidates(
    local_app_data: Option<&str>,
    user_profile: Option<&str>,
) -> Vec<(&'static str, PathBuf)> {
    let mut out = Vec::new();
    if let Some(lad) = local_app_data.map(str::trim).filter(|s| !s.is_empty()) {
        out.push((
            "node",
            PathBuf::from(format!(r"{}\Programs\nodejs\node.exe", lad)),
        ));
        out.push((
            "node",
            PathBuf::from(format!(r"{}\Volta\bin\node.exe", lad)),
        ));
        out.push((
            "node",
            PathBuf::from(format!(r"{}\fnm_multishells\default\node.exe", lad)),
        ));
        out.push((
            "node",
            PathBuf::from(format!(r"{}\nvm\default\node.exe", lad)),
        ));
    }
    if let Ok(nvm_symlink) = std::env::var("NVM_SYMLINK") {
        let trimmed = nvm_symlink.trim();
        if !trimmed.is_empty() {
            out.push(("node", PathBuf::from(trimmed).join("node.exe")));
        }
    }
    if let Some(up) = user_profile.map(str::trim).filter(|s| !s.is_empty()) {
        out.push((
            "node",
            PathBuf::from(format!(r"{}\AppData\Roaming\nvm\node.exe", up)),
        ));
        out.push(("deno", PathBuf::from(format!(r"{}\.deno\bin\deno.exe", up))));
        out.push(("bun", PathBuf::from(format!(r"{}\.bun\bin\bun.exe", up))));
    }
    out.push(("node", PathBuf::from(r"C:\Program Files\nodejs\node.exe")));
    out.push((
        "node",
        PathBuf::from(r"C:\Program Files (x86)\nodejs\node.exe"),
    ));
    out
}

pub(crate) fn cache_js_runtime_result(val: Option<String>) {
    if let Some(rt) = val {
        tracing::info!("[yt-dlp] detected JS runtime: {}", rt);
        if let Ok(mut cache) = JS_RUNTIME_CACHE.write() {
            *cache = Some(rt);
        }
    }
}

fn js_runtime_args() -> Vec<String> {
    let cached = JS_RUNTIME_CACHE.read().ok().and_then(|cache| cache.clone());

    let runtime = match cached {
        Some(val) => Some(val),
        None => {
            let val = detect_js_runtime();
            cache_js_runtime_result(val.clone());
            val
        }
    };

    match runtime {
        Some(rt) => vec!["--js-runtimes".to_string(), rt],
        None => vec![],
    }
}

fn is_youtube_url(url: &str) -> bool {
    let lower = url.to_lowercase();
    lower.contains("youtube.com") || lower.contains("youtu.be")
}

/// Extracts the most meaningful error line from yt-dlp stderr output.
/// Prefers lines starting with "ERROR:", falls back to "WARNING:", then raw trimmed output.
fn extract_error_message(stderr: &str) -> String {
    let error_line = stderr
        .lines()
        .find(|l| l.to_uppercase().contains("ERROR:"))
        .map(|l| l.trim().to_string());

    if let Some(msg) = error_line {
        return msg;
    }

    let warning_line = stderr
        .lines()
        .find(|l| l.to_uppercase().contains("WARNING:"))
        .map(|l| l.trim().to_string());

    if let Some(msg) = warning_line {
        return msg;
    }

    stderr.trim().to_string()
}

/// Cache curto do JSON de info, por URL + flags (round 3, D-core).
///
/// Antes, um único download fazia a viagem completa do yt-dlp várias
/// vezes: o prefetch da fila, a busca de info ao iniciar e — dentro de
/// `download_video` — OUTRA busca só para escolher o idioma da legenda
/// (`select_available_subtitle_lang`). Como todas passam por
/// `get_video_info`, cachear o JSON aqui por 120 s faz uma única viagem
/// servir a todas. Só sucessos entram; a chave inclui as flags efetivas
/// para um chamador com cookies/flags diferentes nunca receber o JSON de
/// outro.
const VIDEO_INFO_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(120);

static VIDEO_INFO_CACHE: OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, (std::time::Instant, serde_json::Value)>>,
> = OnceLock::new();

fn video_info_cache_key(url: &str, effective_extra_flags: &[String]) -> String {
    format!("{}\n{}", url, effective_extra_flags.join(" "))
}

fn cached_video_info(key: &str) -> Option<serde_json::Value> {
    let cache = VIDEO_INFO_CACHE.get_or_init(|| std::sync::Mutex::new(Default::default()));
    let mut guard = cache.lock().ok()?;
    match guard.get(key) {
        Some((at, json)) if at.elapsed() < VIDEO_INFO_CACHE_TTL => Some(json.clone()),
        Some(_) => {
            guard.remove(key);
            None
        }
        None => None,
    }
}

fn store_video_info(key: &str, json: &serde_json::Value) {
    let cache = VIDEO_INFO_CACHE.get_or_init(|| std::sync::Mutex::new(Default::default()));
    if let Ok(mut guard) = cache.lock() {
        guard.insert(key.to_string(), (std::time::Instant::now(), json.clone()));
        if guard.len() > 100 {
            guard.retain(|_, (at, _)| at.elapsed() < VIDEO_INFO_CACHE_TTL);
        }
    }
}

pub async fn get_video_info(
    ytdlp: &Path,
    url: &str,
    extra_flags: &[String],
) -> anyhow::Result<serde_json::Value> {
    get_video_info_with_priority(ytdlp, url, extra_flags, SlotPriority::Priority).await
}

pub async fn get_video_info_with_priority(
    ytdlp: &Path,
    url: &str,
    extra_flags: &[String],
    priority: SlotPriority,
) -> anyhow::Result<serde_json::Value> {
    let _timer_start = std::time::Instant::now();
    let effective_extra_flags = configured_extra_flags(extra_flags);
    let cache_key = video_info_cache_key(url, &effective_extra_flags);
    if let Some(json) = cached_video_info(&cache_key) {
        tracing::debug!("[perf] get_video_info: cache hit (round-3 info cache)");
        return Ok(json);
    }

    if is_youtube_url(url) {
        yt_rate_limiter().acquire().await;
    }

    let is_yt = is_youtube_url(url);
    let attempts: &[(Option<&str>, bool)] = if is_yt {
        &[
            (None, true),
            (Some("youtube:player_client=default,web_safari,mweb"), true),
            (None, false),
        ]
    } else {
        &[(None, true)]
    };

    let mut last_error = String::new();
    let mut fallback_degraded_json: Option<serde_json::Value> = None;

    for (attempt, &(client, use_cookies)) in attempts.iter().enumerate() {
        tracing::info!(
            "[yt-dlp] info fetch attempt {}/{} for URL",
            attempt + 1,
            attempts.len()
        );

        let mut args = vec![
            "--dump-single-json".to_string(),
            "--no-warnings".to_string(),
            "--no-playlist".to_string(),
            "--encoding".to_string(),
            "utf-8".to_string(),
            "--socket-timeout".to_string(),
            "15".to_string(),
            "--retries".to_string(),
            "1".to_string(),
            "--extractor-retries".to_string(),
            "2".to_string(),
            "--retry-sleep".to_string(),
            "exp=1:30".to_string(),
            "--user-agent".to_string(),
            CHROME_UA.to_string(),
            "--skip-download".to_string(),
        ];
        args.extend(js_runtime_args());

        if let Some(extractor_args) = client {
            args.push("--extractor-args".to_string());
            args.push(extractor_args.to_string());
        }

        if use_cookies {
            append_metadata_cookie_args(&mut args, url, &effective_extra_flags, "video info");
        }

        let proxy = crate::core::http_client::proxy_url();
        if attempt == 0 {
            if let Some(dl_id) = log_hook::current_download_id() {
                let line = format!(
                    "[network] yt-dlp metadata {}",
                    proxy_log_label(proxy.as_deref())
                );
                log_hook::emit_log(dl_id, &line);
            }
        }
        if let Some(proxy_url) = proxy {
            args.push("--proxy".to_string());
            args.push(proxy_url);
        }
        args.extend(effective_extra_flags.iter().cloned());
        args.push(url.to_string());

        let _slot = acquire_info_slot_for(priority, "video info").await;
        let child = ytdlp_command(ytdlp)
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| anyhow!("Failed to run yt-dlp: {}", e))?;
        tracing::debug!(
            "[perf] get_video_info: yt-dlp process spawned at {:?} (attempt {})",
            _timer_start.elapsed(),
            attempt + 1
        );

        let result = tokio::time::timeout(
            std::time::Duration::from_secs(VIDEO_INFO_PROCESS_TIMEOUT_SECS),
            child.wait_with_output(),
        )
        .await
        .map_err(|_| {
            tracing::debug!("[perf] get_video_info took {:?}", _timer_start.elapsed());
            anyhow!(
                "Timeout fetching video info ({}s)",
                VIDEO_INFO_PROCESS_TIMEOUT_SECS
            )
        })?
        .map_err(|e| {
            tracing::debug!("[perf] get_video_info took {:?}", _timer_start.elapsed());
            anyhow!("Failed to run yt-dlp: {}", e)
        })?;

        tracing::debug!(
            "[perf] get_video_info: yt-dlp process exited at {:?} (attempt {})",
            _timer_start.elapsed(),
            attempt + 1
        );

        if result.status.success() {
            let json: serde_json::Value = serde_json::from_slice(&result.stdout)
                .map_err(|e| anyhow!("yt-dlp returned invalid JSON: {}", e))?;
            let used_cookies = use_cookies
                && args
                    .iter()
                    .any(|a| a == "--cookies" || a == "--cookies-from-browser");
            if is_yt
                && used_cookies
                && attempt < attempts.len() - 1
                && is_degraded_youtube_360p(&parse_formats(&json))
            {
                tracing::warn!(
                    "[yt-dlp] YouTube info fetch attempt {} with cookies returned only <=360p formats; retrying fallback",
                    attempt + 1
                );
                fallback_degraded_json = Some(json);
                continue;
            }
            tracing::debug!("[perf] get_video_info took {:?}", _timer_start.elapsed());
            store_video_info(&cache_key, &json);
            return Ok(json);
        }

        let stderr = String::from_utf8_lossy(&result.stderr).to_string();
        tracing::debug!(
            "[yt-dlp info] stderr ({} bytes): {}",
            stderr.len(),
            stderr.trim()
        );
        let stderr_lower = stderr.to_lowercase();
        if stderr_lower.contains("http error 429") {
            rate_limit_429_increment();
            let sanitized_url = sanitize_log_line(url);
            tracing::warn!(
                "[yt-429] rate limit in get_video_info: url={} attempt={}/{}",
                sanitized_url,
                attempt + 1,
                attempts.len()
            );
        }

        let is_retryable =
            is_yt && attempt < attempts.len() - 1 && should_retry_info_fetch(&stderr_lower);

        if is_retryable {
            tracing::warn!(
                "[yt-dlp] info fetch attempt {} failed, retrying with fallback player_client: {}",
                attempt + 1,
                stderr.trim().lines().last().unwrap_or("")
            );
            if stderr_lower.contains("http error 429") {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
            last_error = stderr;
            continue;
        }

        if let Some(degraded) = fallback_degraded_json {
            return Ok(degraded);
        }
        tracing::debug!("[perf] get_video_info took {:?}", _timer_start.elapsed());
        return Err(translate_ytdlp_error(&stderr));
    }

    if let Some(degraded) = fallback_degraded_json {
        return Ok(degraded);
    }
    tracing::debug!("[perf] get_video_info took {:?}", _timer_start.elapsed());
    Err(translate_ytdlp_error(&last_error))
}

/// O idioma de legenda configurado é FIXO (não "auto")? (round 3, D-core)
///
/// Quando o usuário escolheu um idioma fixo, a viagem extra de info só
/// para "confirmar disponibilidade" não compra nada: o yt-dlp recebe o
/// idioma direto em `--sub-lang` (que casa por prefixo, ex. `en` casa
/// `en-US`) e simplesmente não baixa legenda se ela não existir. Quem
/// resolve "auto" para o idioma da interface é a camada de settings;
/// este provider só responde se a escolha crua era fixa. Sem provider
/// instalado, o comportamento antigo (buscar info) é preservado.
static CAPTION_LOCALE_FIXED_FN: OnceLock<Box<dyn Fn() -> bool + Send + Sync>> = OnceLock::new();

pub fn set_caption_locale_fixed_fn(f: impl Fn() -> bool + Send + Sync + 'static) {
    let _ = CAPTION_LOCALE_FIXED_FN.set(Box::new(f));
}

fn caption_locale_is_fixed() -> bool {
    CAPTION_LOCALE_FIXED_FN.get().map(|f| f()).unwrap_or(false)
}

/// Escolha pura do idioma de legenda a partir de um JSON de info já
/// obtido: devolve o primeiro idioma pedido que casa com um disponível
/// (manuais primeiro; automáticos só entram se `include_auto`).
pub(crate) fn pick_subtitle_lang(
    json: &serde_json::Value,
    requested: &[String],
    include_auto: bool,
) -> Option<String> {
    let (manual, auto) = subtitle_languages_from_json(json);
    let available: Vec<String> = if include_auto {
        manual.iter().chain(auto.iter()).cloned().collect()
    } else {
        manual.clone()
    };
    requested
        .iter()
        .find_map(|lang| matching_subtitle_lang(lang, &available))
}

async fn select_available_subtitle_lang(
    ytdlp: &Path,
    url: &str,
    extra_flags: &[String],
    include_auto: bool,
) -> anyhow::Result<Option<String>> {
    let requested = requested_caption_locales();
    let json = get_video_info(ytdlp, url, extra_flags).await?;
    let (manual, auto) = subtitle_languages_from_json(&json);

    let selected = pick_subtitle_lang(&json, &requested, include_auto);
    if selected.is_some() {
        return Ok(selected);
    }

    let requested_label = if requested.is_empty() {
        "(empty)".to_string()
    } else {
        requested.join(", ")
    };
    let manual_label = format_lang_list(&manual);
    let auto_label = format_lang_list(&auto);
    let line = if manual.is_empty() && auto.is_empty() {
        format!(
            "[subtitles] 没有可下载字幕；继续下载视频，不下载字幕。您选择的字幕语言: {}",
            requested_label
        )
    } else if manual.is_empty() && !auto.is_empty() && !include_auto {
        format!(
            "[subtitles] 没有手工字幕；自动字幕可用但未启用。继续下载视频，不下载字幕。您选择: {}; 自动字幕: {}",
            requested_label, auto_label
        )
    } else {
        format!(
            "[subtitles] 没有您选择的字幕；继续下载视频，不下载字幕。您选择: {}; 可用手工字幕: {}; 可用自动字幕: {}",
            requested_label, manual_label, auto_label
        )
    };
    tracing::warn!("{}", line);
    if let Some(dl_id) = log_hook::current_download_id() {
        log_hook::emit_log(dl_id, &line);
    }

    Ok(None)
}

fn subtitle_languages_from_json(json: &serde_json::Value) -> (Vec<String>, Vec<String>) {
    fn collect(map: Option<&serde_json::Value>) -> Vec<String> {
        let mut langs = Vec::new();
        if let Some(obj) = map.and_then(|v| v.as_object()) {
            for (lang, formats) in obj {
                if lang == "live_chat" {
                    continue;
                }
                if formats.as_array().map(|a| !a.is_empty()).unwrap_or(false) {
                    langs.push(lang.clone());
                }
            }
        }
        langs.sort_by_key(|s| s.to_ascii_lowercase());
        langs.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        langs
    }

    (
        collect(json.get("subtitles")),
        collect(json.get("automatic_captions")),
    )
}

fn matching_subtitle_lang(requested: &str, available: &[String]) -> Option<String> {
    available
        .iter()
        .find(|lang| normalize_lang_token(lang) == normalize_lang_token(requested))
        .cloned()
        .or_else(|| {
            available
                .iter()
                .find(|lang| subtitle_lang_matches(requested, lang))
                .cloned()
        })
}

fn subtitle_lang_matches(requested: &str, available: &str) -> bool {
    let requested = normalize_lang_token(requested);
    let available = normalize_lang_token(available);
    if requested.is_empty() || available.is_empty() {
        return false;
    }
    if requested == available {
        return true;
    }

    let req_base = requested.split('-').next().unwrap_or("");
    let avail_base = available.split('-').next().unwrap_or("");
    if req_base != avail_base {
        return false;
    }

    if req_base == "zh" {
        return zh_subtitle_group(&requested) == zh_subtitle_group(&available)
            || requested == "zh"
            || available == "zh";
    }

    requested == req_base || available == avail_base
}

fn normalize_lang_token(lang: &str) -> String {
    lang.trim().replace('_', "-").to_ascii_lowercase()
}

fn zh_subtitle_group(lang: &str) -> &'static str {
    match lang {
        "zh-tw" | "zh-hant" | "zh-hk" | "zh-mo" => "traditional",
        _ => "simplified",
    }
}

fn format_lang_list(langs: &[String]) -> String {
    if langs.is_empty() {
        "none".to_string()
    } else {
        langs.join(", ")
    }
}

pub async fn get_playlist_info(
    ytdlp: &Path,
    url: &str,
    extra_flags: &[String],
) -> anyhow::Result<(String, Vec<PlaylistEntry>)> {
    get_playlist_info_with_priority(ytdlp, url, extra_flags, SlotPriority::Priority).await
}

pub async fn get_playlist_info_with_priority(
    ytdlp: &Path,
    url: &str,
    extra_flags: &[String],
    priority: SlotPriority,
) -> anyhow::Result<(String, Vec<PlaylistEntry>)> {
    let effective_extra_flags = configured_extra_flags(extra_flags);
    if is_youtube_url(url) {
        yt_rate_limiter().acquire().await;
    }

    let mut args = vec![
        "--flat-playlist".to_string(),
        "--dump-json".to_string(),
        "--no-warnings".to_string(),
        "--encoding".to_string(),
        "utf-8".to_string(),
        "--socket-timeout".to_string(),
        "30".to_string(),
        "--retries".to_string(),
        "3".to_string(),
        "--extractor-retries".to_string(),
        "3".to_string(),
        "--retry-sleep".to_string(),
        "exp=1:15".to_string(),
        "--user-agent".to_string(),
        CHROME_UA.to_string(),
    ];
    args.extend(js_runtime_args());

    if is_youtube_url(url) {
        args.push("--extractor-args".to_string());
        args.push("youtube:player_client=default".to_string());
    }

    append_metadata_cookie_args(&mut args, url, &effective_extra_flags, "playlist info");

    args.extend(proxy_args());
    args.extend(effective_extra_flags.iter().cloned());
    args.push(url.to_string());

    let _slot = acquire_info_slot_for(priority, "playlist info").await;
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(120),
        ytdlp_command(ytdlp)
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output(),
    )
    .await
    .map_err(|_| anyhow!("Timeout fetching playlist (120s)"))?
    .map_err(|e| anyhow!("Failed to run yt-dlp: {}", e))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr_lower = stderr.to_lowercase();
        if stderr_lower.contains("http error 429") {
            rate_limit_429_increment();
            let sanitized_url = sanitize_log_line(url);
            let player_client = if is_youtube_url(url) {
                "default"
            } else {
                "n/a"
            };
            tracing::warn!(
                "[yt-429] rate limit in get_playlist_info: url={} player_client={} retries=3",
                sanitized_url,
                player_client
            );
        }
        return Err(anyhow!(
            "yt-dlp playlist failed: {}",
            extract_error_message(&stderr)
        ));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(parse_playlist_dump(&stdout, url))
}

fn parse_playlist_dump(stdout: &str, source_url: &str) -> (String, Vec<PlaylistEntry>) {
    let mut entries = Vec::new();
    let mut playlist_title = String::new();
    let source_is_youtube = is_youtube_url(source_url);

    for line in stdout.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(line) {
            if playlist_title.is_empty() {
                playlist_title = json
                    .get("playlist_title")
                    .or_else(|| json.get("playlist"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("playlist")
                    .to_string();
            }

            let id = json
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let title = json
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string();
            // Flat-playlist entries usually carry a top-level "url"; some
            // extractors (e.g. Bilibili cheese seasons) emit full info dicts
            // that only have "webpage_url".
            let url = json
                .get("url")
                .or_else(|| json.get("webpage_url"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let url = match url {
                Some(u) => u,
                None => {
                    // Only fabricate a youtube.com/watch URL when the entry is
                    // actually a YouTube video; otherwise skip the entry rather
                    // than produce a bogus URL (issue #157).
                    let entry_is_youtube = json
                        .get("ie_key")
                        .or_else(|| json.get("extractor_key"))
                        .and_then(|v| v.as_str())
                        .map(|k| k.eq_ignore_ascii_case("youtube"))
                        .unwrap_or(source_is_youtube);
                    if entry_is_youtube && !id.is_empty() {
                        format!("https://www.youtube.com/watch?v={}", id)
                    } else {
                        tracing::warn!(
                            "[ytdlp] skipping playlist entry without url/webpage_url: id={}",
                            id
                        );
                        continue;
                    }
                }
            };
            let duration = json.get("duration").and_then(|v| v.as_f64());

            if !id.is_empty() {
                entries.push(PlaylistEntry {
                    id,
                    title,
                    url,
                    duration,
                });
            }
        }
    }

    (playlist_title, entries)
}

pub struct PlaylistEntry {
    pub id: String,
    pub title: String,
    pub url: String,
    pub duration: Option<f64>,
}

/// yt-dlp `--download-archive` line prefix for a channel URL, or `None` when
/// the platform's archive id format is not known well enough to rely on
/// `--break-on-existing`. Callers that get `None` should fall back to a full
/// (non-incremental) listing and dedupe in their own seen-set.
pub fn archive_extractor_prefix(url: &str) -> Option<&'static str> {
    let host = url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_lowercase()))?;
    if host.contains("youtube.com") || host.contains("youtu.be") {
        Some("youtube")
    } else {
        // Other platforms' archive id formats are not stable enough across
        // yt-dlp versions to rely on --break-on-existing; callers fall back to
        // a full listing + seen-set dedupe, which stays correct either way.
        None
    }
}

/// Incremental playlist listing for channel polling. Writes a temporary
/// yt-dlp archive built from `seen_ids` and passes `--break-on-existing` so
/// yt-dlp stops enumerating as soon as it reaches a video that was already
/// seen. Tolerates the non-zero exit yt-dlp returns when it breaks early and
/// still parses whatever entries were emitted before the stop.
pub async fn get_playlist_info_incremental(
    ytdlp: &Path,
    url: &str,
    seen_ids: &[String],
    extractor_prefix: &str,
    playlist_end: u32,
) -> anyhow::Result<(String, Vec<PlaylistEntry>)> {
    if is_youtube_url(url) {
        yt_rate_limiter().acquire().await;
    }

    let archive_path =
        std::env::temp_dir().join(format!("libreget-chan-archive-{}.txt", std::process::id()));
    {
        let mut content = String::with_capacity(seen_ids.len() * 24);
        for id in seen_ids {
            if !id.is_empty() {
                content.push_str(extractor_prefix);
                content.push(' ');
                content.push_str(id);
                content.push('\n');
            }
        }
        std::fs::write(&archive_path, content)?;
    }

    let mut args = vec![
        "--flat-playlist".to_string(),
        "--dump-json".to_string(),
        "--no-warnings".to_string(),
        "--encoding".to_string(),
        "utf-8".to_string(),
        "--socket-timeout".to_string(),
        "30".to_string(),
        "--retries".to_string(),
        "3".to_string(),
        "--extractor-retries".to_string(),
        "3".to_string(),
        "--user-agent".to_string(),
        CHROME_UA.to_string(),
        "--lazy-playlist".to_string(),
        "--break-on-existing".to_string(),
        "--download-archive".to_string(),
        archive_path.to_string_lossy().to_string(),
        "--playlist-end".to_string(),
        playlist_end.to_string(),
    ];
    args.extend(js_runtime_args());
    if is_youtube_url(url) {
        args.push("--extractor-args".to_string());
        args.push("youtube:player_client=default".to_string());
    }
    args.extend(proxy_args());
    args.extend(configured_extra_flags(&[]));
    args.push(url.to_string());

    let _slot = acquire_ytdlp_info_slot_bg("playlist info").await;
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(120),
        ytdlp_command(ytdlp)
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output(),
    )
    .await;

    let _ = std::fs::remove_file(&archive_path);

    let output = output
        .map_err(|_| anyhow!("Timeout fetching playlist (120s)"))?
        .map_err(|e| anyhow!("Failed to run yt-dlp: {}", e))?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let (title, entries) = parse_playlist_dump(&stdout, url);

    if !output.status.success() && entries.is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr_lower = stderr.to_lowercase();
        // An empty result with a clean "stopped due to --break-on-existing"
        // is the normal "no new videos" case, not a failure.
        if stderr_lower.contains("--break-on-existing")
            || stderr_lower.contains("already been recorded")
            || stderr_lower.contains("stopping further")
        {
            return Ok((title, entries));
        }
        if stderr_lower.contains("http error 429") {
            rate_limit_429_increment();
        }
        return Err(anyhow!(
            "yt-dlp playlist failed: {}",
            extract_error_message(&stderr)
        ));
    }

    Ok((title, entries))
}

fn parse_destination_line(line: &str) -> Option<String> {
    let line = line.trim();

    if let Some(rest) = line.strip_prefix("[download] Destination:") {
        let path = rest.trim();
        if !path.is_empty() {
            return Some(path.to_string());
        }
    }

    if let Some(rest) = line.strip_prefix("[Merger] Merging formats into \"") {
        let path = rest.trim_end_matches('"');
        if !path.is_empty() {
            return Some(path.to_string());
        }
    }

    None
}

/// bv+ba percent composed by BYTES, not 50/50 phases (round 8):
/// (finished streams' real bytes + current bytes) / (finished +
/// current stream's extrapolated total). When the audio stream
/// starts and the total grows, the percent may dip slightly — an
/// honest dip beats a pinned fiction. No counted total => None.
fn byte_composed_percent(
    prev_streams_bytes: u64,
    current_stream_bytes: u64,
    current_total_estimate: Option<u64>,
    planned_count: usize,
    effective_pct: f64,
) -> Option<f64> {
    if planned_count <= 1 {
        return Some(effective_pct);
    }
    let current_total = current_total_estimate?;
    let total = prev_streams_bytes + current_total.max(current_stream_bytes);
    if total == 0 {
        return None;
    }
    Some(
        ((prev_streams_bytes + current_stream_bytes) as f64 / total as f64 * 100.0)
            .clamp(0.0, 99.9),
    )
}

/// True when every 429 in the output is a subtitle 429: the media
/// itself is fine and must never be re-downloaded for subtitles.
pub fn is_subtitle_only_429(output: &str) -> bool {
    let mut saw = false;
    for line in output.lines() {
        let ll = line.to_lowercase();
        if ll.contains("429") {
            if !ll.contains("subtitle") {
                return false;
            }
            saw = true;
        }
    }
    saw
}

pub async fn write_netscape_cookie_file(
    cookies: &[(String, String)],
    domain: &str,
    path: &Path,
) -> anyhow::Result<()> {
    let mut content = String::from("# Netscape HTTP Cookie File\n");
    for (name, value) in cookies {
        content.push_str(&format!(
            "{}\tTRUE\t/\tTRUE\t0\t{}\t{}\n",
            domain, name, value
        ));
    }
    std::fs::write(path, content)?;
    Ok(())
}

pub(crate) fn build_format_selector(
    format_id: Option<&str>,
    quality_height: Option<u32>,
    mode: &str,
    ffmpeg_available: bool,
) -> String {
    if let Some(fid) = format_id {
        match mode {
            "audio" => format!("{fid}/ba/b"),
            "mute" => {
                if let Some(h) = quality_height.filter(|h| *h > 0) {
                    format!("{fid}/bv*[height<={h}]/bv*/b")
                } else {
                    format!("{fid}/bv*/b")
                }
            }
            _ => {
                if ffmpeg_available {
                    if let Some(h) = quality_height.filter(|h| *h > 0) {
                        let fallback = format!(
                            "bv*[height<={h}]+ba[ext=m4a]/bv*[height<={h}]+ba/b[height<={h}]/b"
                        );
                        format!("{fid}+ba[ext=m4a]/{fid}+ba/{fid}/{fallback}")
                    } else {
                        format!("{fid}+ba[ext=m4a]/{fid}+ba/{fid}")
                    }
                } else if let Some(h) = quality_height.filter(|h| *h > 0) {
                    format!("{fid}/b[height<={h}]/b")
                } else {
                    format!("{fid}/b")
                }
            }
        }
    } else {
        match mode {
            "audio" => "ba/b".to_string(),
            "mute" => match quality_height {
                Some(h) if h > 0 => format!("bv*[height<={h}]/bv*/b"),
                _ => "bv*/b".to_string(),
            },
            _ => {
                if ffmpeg_available {
                    match quality_height {
                        Some(h) if h > 0 => format!(
                            "bv*[height<={h}]+ba[ext=m4a]/bv*[height<={h}]+ba/b[height<={h}]/b"
                        ),
                        _ => "bv*+ba[ext=m4a]/bv*+ba/b".to_string(),
                    }
                } else {
                    tracing::warn!(
                        "[yt-dlp] ffmpeg not available, using combined-stream fallback (best with audio)"
                    );
                    match quality_height {
                        Some(h) if h > 0 => format!("b[height<={h}]/b"),
                        _ => "b".to_string(),
                    }
                }
            }
        }
    }
}

fn build_download_format_args(
    url: &str,
    format_id: Option<&str>,
    quality_height: Option<u32>,
    mode: &str,
    ffmpeg_available: bool,
    preferred_codec: &str,
) -> Vec<String> {
    // Xiaohongshu labels vertical video by its short edge. Filtering only
    // height would exclude 2160×3840 when the user selects 2160p.
    let short_edge = quality_height.filter(|height| {
        *height > 0
            && mode != "audio"
            && format_id.is_none()
            && matches!(
                crate::platforms::Platform::from_url(url),
                Some(crate::platforms::Platform::Other(platform)) if platform == "xiaohongshu"
            )
    });
    let selector = build_format_selector(
        format_id,
        quality_height.filter(|_| short_edge.is_none()),
        mode,
        ffmpeg_available,
    );
    let mut args = vec!["-f".to_string(), selector];
    // Preferred video codec (#244): YouTube only, and an explicit
    // per-download format pick or audio mode always wins over the setting.
    //
    // Round-3 rule (user, binding): quality/resolution is the PRIMARY
    // constraint; the codec preference applies only WITHIN the chosen
    // quality. The old code emitted `-S vcodec:vp9` alone, and because
    // yt-dlp puts user sort fields before its defaults, the codec became
    // the first sort key — on videos whose VP9 ladder stops at 360p
    // (older uploads) that acted as a hard wall: the download landed at
    // 360p while 720p/1080p existed in avc1. So the sort is now
    // resolution-first (`res` before any codec term), and the codec term
    // is emitted only where it may act as a within-quality tiebreak:
    // at 2K/4K (target height >= 1440) or when the target is uncapped
    // ("best"). At 1080p and below the codec term is dropped and a bare
    // `res` sort is emitted instead, so yt-dlp's default within-resolution
    // ordering picks the best stream at that quality, whatever its codec.
    let codec_sort = match preferred_codec.trim() {
        "vp9" => Some("vcodec:vp9"),
        "av1" => Some("vcodec:av1"),
        "h264" => Some("vcodec:h264"),
        _ => None,
    }
    .filter(|_| mode != "audio" && format_id.is_none() && is_youtube_url(url));
    let codec_applies = codec_sort.is_some() && codec_preference_applies(quality_height);
    let mut sorts: Vec<String> = Vec::new();
    if let Some(short_edge) = short_edge {
        sorts.push(format!("res:{short_edge}"));
    } else if codec_sort.is_some() {
        // A codec preference was configured for this download: pin
        // resolution as the first sort key whether or not the codec term
        // itself survives, so the preference can never demote resolution.
        sorts.push("res".to_string());
    }
    if codec_applies {
        if let Some(codec_sort) = codec_sort {
            sorts.push(codec_sort.to_string());
        }
    }
    if !sorts.is_empty() {
        args.extend(["-S".to_string(), sorts.join(",")]);
    }
    args
}

/// Whether a codec preference may influence selection at `quality_height`.
///
/// Only at 2K/4K (height >= 1440) or with no cap ("best"): there the codec
/// is a within-quality tiebreak. At 1080p and below it must not influence
/// selection at all — see the rule in `build_download_format_args`.
pub(crate) fn codec_preference_applies(quality_height: Option<u32>) -> bool {
    quality_height.map(|h| h >= 1440).unwrap_or(true)
}

/// One downloadable video format, reduced to what the selection policy
/// uses. Exists so the policy can be unit-tested against real format
/// ladders without spawning yt-dlp. `pick_format_by_policy` is the
/// executable statement of the rule that `build_download_format_args`
/// encodes into yt-dlp arguments; it is exercised by the proof-sample
/// tests rather than by the download path itself.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FormatChoice {
    pub height: u32,
    pub vcodec: String,
}

#[allow(dead_code)]
fn codec_family_matches(vcodec: &str, preferred_codec: &str) -> bool {
    let v = vcodec.to_ascii_lowercase();
    match preferred_codec.trim() {
        "vp9" => v.starts_with("vp9") || v.starts_with("vp09"),
        "av1" => v.starts_with("av01") || v.starts_with("av1"),
        "h264" => v.starts_with("avc1") || v.starts_with("avc"),
        _ => false,
    }
}

/// The selection policy behind `build_download_format_args`, as a pure
/// function over a format ladder: highest height at or under the target
/// wins; the codec preference only breaks ties within that height, and
/// only where `codec_preference_applies` allows it. Within a height with
/// no applicable codec preference, the first-listed format wins (the
/// caller's ladder is in yt-dlp's default order, i.e. best first).
#[allow(dead_code)]
pub(crate) fn pick_format_by_policy(
    formats: &[FormatChoice],
    quality_height: Option<u32>,
    preferred_codec: &str,
) -> Option<FormatChoice> {
    let best_height = formats
        .iter()
        .filter(|f| f.height > 0)
        .filter(|f| quality_height.map(|h| f.height <= h).unwrap_or(true))
        .map(|f| f.height)
        .max()?;
    let winners: Vec<&FormatChoice> = formats.iter().filter(|f| f.height == best_height).collect();
    if codec_preference_applies(quality_height) {
        if let Some(hit) = winners
            .iter()
            .find(|f| codec_family_matches(&f.vcodec, preferred_codec))
        {
            return Some((*hit).clone());
        }
    }
    winners.first().map(|f| (*f).clone())
}

// ── Round 4 (item 1): quality identity in the output filename ──────────
//
// The default filename template carries a quality marker — resolution +
// codec, plus frame rate when it is above 30 — e.g. "Title [2160p VP9].mp4",
// "Title [2160p60 VP9].mp4", "Title [720p AV1].mp4", "Title [1080p H.264].mp4".
// Same video + same quality/codec/fps maps to the same name (an honest
// already-downloaded skip); ANY different quality/codec/fps maps to a
// different name (a real download). Audio downloads get a codec-only marker
// (e.g. "Title [OPUS].opus") so audio formats cannot collide either.
//
// Custom templates (the round-1 per-platform template feature, whose token
// syntax is yt-dlp's `%(field)s`) gain three LibreGet tokens, substituted
// here BEFORE the template reaches yt-dlp:
//   %(quality_marker)s — the full marker, e.g. "2160p60 VP9" / "OPUS"
//   %(quality)s        — just the resolution part, e.g. "2160p60"
//   %(codec)s          — just the display codec, e.g. "VP9" / "OPUS"
// The marker is resolved from the format the app's own selector will pick
// (same policy as `build_download_format_args`), using the cached video
// info when present and one info fetch otherwise. When no info can be
// obtained at all, the tokens degrade to yt-dlp's own native fields
// (%(height)s / %(vcodec)s / %(acodec)s) so the name still carries the
// ACTUAL height/codec the engine picked — never a guessed marker.

/// Display name for a raw yt-dlp codec string ("vp09.00.51.08" → "VP9").
/// `None` for missing/"none"/unknown codecs so callers can degrade.
pub fn codec_display_name(raw: &str) -> Option<String> {
    let v = raw.trim().to_ascii_lowercase();
    if v.is_empty() || v == "none" {
        return None;
    }
    let name = if v.starts_with("vp9") || v.starts_with("vp09") {
        "VP9"
    } else if v.starts_with("av01") || v.starts_with("av1") {
        "AV1"
    } else if v.starts_with("avc1") || v.starts_with("avc") || v.starts_with("h264") {
        "H.264"
    } else if v.starts_with("hev1") || v.starts_with("hvc1") || v.starts_with("h265") {
        "H.265"
    } else if v.starts_with("opus") {
        "OPUS"
    } else if v.starts_with("mp4a") || v.starts_with("aac") {
        "AAC"
    } else if v.starts_with("mp3") {
        "MP3"
    } else if v.starts_with("vorbis") {
        "VORBIS"
    } else if v.starts_with("flac") {
        "FLAC"
    } else {
        return None;
    };
    Some(name.to_string())
}

/// The resolution part of the marker: "2160p", or "2160p60" when the frame
/// rate is above 30. `None` when the height is unknown/zero.
pub fn quality_label(height: Option<u32>, fps: Option<f64>) -> Option<String> {
    let h = height.filter(|h| *h > 0)?;
    match fps {
        Some(f) if f > 30.0 => Some(format!("{}p{}", h, f.round() as u32)),
        _ => Some(format!("{}p", h)),
    }
}

/// Full quality marker for a video format: "<quality> <CODEC>", either
/// part alone when the other is unknown, `None` when both are.
pub fn quality_marker(
    height: Option<u32>,
    vcodec: Option<&str>,
    fps: Option<f64>,
) -> Option<String> {
    let q = quality_label(height, fps);
    let c = vcodec.and_then(codec_display_name);
    match (q, c) {
        (Some(q), Some(c)) => Some(format!("{} {}", q, c)),
        (Some(q), None) => Some(q),
        (None, Some(c)) => Some(c),
        (None, None) => None,
    }
}

/// Marker for an audio download: just the codec ("OPUS", "AAC", …),
/// resolved from the format's acodec or the requested audio format.
pub fn audio_marker(acodec: Option<&str>, target_format: Option<&str>) -> Option<String> {
    acodec
        .and_then(codec_display_name)
        .or_else(|| target_format.and_then(codec_display_name))
}

/// The three template-token values for one download.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MarkerParts {
    pub quality: Option<String>,
    pub codec: Option<String>,
    pub marker: Option<String>,
}

/// Pick the format the download selector will land on, for marker
/// purposes: an explicit format id wins; audio mode takes the best
/// audio-only format; video takes the best height at/under the target,
/// with the codec preference as a within-quality tiebreak exactly where
/// `codec_preference_applies` allows it.
pub fn select_marker_format(
    formats: &[FormatInfo],
    quality_height: Option<u32>,
    preferred_codec: &str,
    format_id: Option<&str>,
    is_audio_only: bool,
) -> Option<FormatInfo> {
    if let Some(id) = format_id.filter(|s| !s.is_empty()) {
        if let Some(f) = formats.iter().find(|f| f.format_id == id) {
            return Some(f.clone());
        }
    }
    if is_audio_only {
        return formats
            .iter()
            .filter(|f| f.has_audio && !f.has_video)
            .max_by(|a, b| {
                a.tbr
                    .unwrap_or(0.0)
                    .partial_cmp(&b.tbr.unwrap_or(0.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .cloned();
    }
    let mut candidates: Vec<&FormatInfo> = formats
        .iter()
        .filter(|f| f.has_video)
        .filter(|f| match (quality_height, f.height) {
            (Some(cap), Some(h)) => h <= cap,
            _ => true,
        })
        .collect();
    if candidates.is_empty() {
        candidates = formats.iter().filter(|f| f.has_video).collect();
    }
    let best_height = candidates.iter().filter_map(|f| f.height).max()?;
    let mut winners: Vec<&FormatInfo> = candidates
        .into_iter()
        .filter(|f| f.height == Some(best_height))
        .collect();
    if codec_preference_applies(quality_height) {
        if let Some(pos) = winners.iter().position(|f| {
            f.vcodec
                .as_deref()
                .map(|v| codec_family_matches(v, preferred_codec))
                .unwrap_or(false)
        }) {
            return Some(winners[pos].clone());
        }
    }
    // Within one height prefer the highest frame rate, then bitrate — the
    // same "best stream at this quality" the engine's sort lands on.
    winners.sort_by(|a, b| {
        b.fps
            .unwrap_or(0.0)
            .partial_cmp(&a.fps.unwrap_or(0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                b.tbr
                    .unwrap_or(0.0)
                    .partial_cmp(&a.tbr.unwrap_or(0.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });
    winners.into_iter().next().cloned()
}

/// Marker parts from a video-info JSON (the `formats` ladder, or the
/// top-level single-format fields when there is no ladder).
pub fn marker_parts_from_info(
    json: &serde_json::Value,
    quality_height: Option<u32>,
    preferred_codec: &str,
    format_id: Option<&str>,
    is_audio_only: bool,
    audio_format: Option<&str>,
) -> MarkerParts {
    let mut formats = parse_formats(json);
    if formats.is_empty() {
        // Single-format extractors put the format fields at the top level.
        let vcodec = json
            .get("vcodec")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let acodec = json
            .get("acodec")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let has_video = vcodec.as_deref().map(|v| v != "none").unwrap_or(false);
        let has_audio = acodec.as_deref().map(|v| v != "none").unwrap_or(false);
        if has_video || has_audio {
            formats.push(FormatInfo {
                format_id: json
                    .get("format_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                ext: json
                    .get("ext")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                resolution: None,
                width: json.get("width").and_then(|v| v.as_u64()).map(|v| v as u32),
                height: json
                    .get("height")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as u32),
                fps: json.get("fps").and_then(|v| v.as_f64()),
                vcodec,
                acodec,
                filesize: None,
                tbr: json.get("tbr").and_then(|v| v.as_f64()),
                has_video,
                has_audio,
                format_note: None,
            });
        }
    }
    let chosen = select_marker_format(
        &formats,
        quality_height,
        preferred_codec,
        format_id,
        is_audio_only,
    );
    match chosen {
        Some(f) if is_audio_only => {
            let codec = audio_marker(f.acodec.as_deref(), audio_format);
            MarkerParts {
                quality: None,
                marker: codec.clone(),
                codec,
            }
        }
        Some(f) => MarkerParts {
            quality: quality_label(f.height, f.fps),
            codec: f.vcodec.as_deref().and_then(codec_display_name),
            marker: quality_marker(f.height, f.vcodec.as_deref(), f.fps),
        },
        None if is_audio_only => {
            let codec = audio_marker(None, audio_format);
            MarkerParts {
                quality: None,
                marker: codec.clone(),
                codec,
            }
        }
        None => MarkerParts::default(),
    }
}

/// Substitute the LibreGet template tokens in `template`. With resolved
/// `parts`, the tokens become the marker text; without them they degrade
/// to yt-dlp native fields so the engine fills in the actual values. A
/// bracketed marker that resolves to nothing is removed whole, brackets
/// included — never a broken " []" in the filename.
pub fn resolve_output_template(
    template: &str,
    parts: Option<&MarkerParts>,
    is_audio_only: bool,
) -> String {
    let (marker, quality, codec) = match parts {
        Some(p) => (p.marker.clone(), p.quality.clone(), p.codec.clone()),
        None => (None, None, None),
    };
    let mut out = template.to_string();
    // Bracketed forms first, so an empty value takes the brackets with it.
    for (token, value) in [
        ("%(quality_marker)s", marker.as_deref()),
        ("%(quality)s", quality.as_deref()),
        ("%(codec)s", codec.as_deref()),
    ] {
        let bracketed = format!(" [{}]", token);
        if out.contains(&bracketed) {
            match value {
                Some(v) => out = out.replace(&bracketed, &format!(" [{}]", v)),
                None => {
                    let native = if token == "%(codec)s" {
                        if is_audio_only {
                            "%(acodec)s"
                        } else {
                            "%(vcodec)s"
                        }
                    } else if token == "%(quality)s" {
                        "%(height)sp"
                    } else if is_audio_only {
                        "%(acodec)s"
                    } else {
                        "%(height)sp %(vcodec)s"
                    };
                    out = out.replace(&bracketed, &format!(" [{}]", native));
                }
            }
        }
    }
    for (token, value, native) in [
        (
            "%(quality_marker)s",
            marker,
            if is_audio_only {
                "%(acodec)s"
            } else {
                "%(height)sp %(vcodec)s"
            },
        ),
        ("%(quality)s", quality, "%(height)sp"),
        (
            "%(codec)s",
            codec,
            if is_audio_only {
                "%(acodec)s"
            } else {
                "%(vcodec)s"
            },
        ),
    ] {
        if out.contains(token) {
            out = out.replace(token, value.as_deref().unwrap_or(native));
        }
    }
    out
}

/// Whether subtitles may be fetched for this download at all. Round 4
/// (item 10): an audio-only download NEVER fetches subtitles — no subtitle
/// flags, no subtitle pre-fetch — on any path, because every path funnels
/// through `download_video`'s shared argument construction.
pub fn should_fetch_subtitles(is_audio_only: bool, download_subtitles: bool) -> bool {
    download_subtitles && !is_audio_only
}

/// The subtitle argument set for one download. Empty for audio mode (and
/// whenever subtitles are off), so no `--write-subs` / `--write-auto-subs`
/// / `--sub-lang` / `--sub-format` can leak into an audio command.
pub fn subtitle_args_for(
    is_audio_only: bool,
    download_subtitles: bool,
    include_auto_subs: bool,
    lang: &str,
    keep_vtt: bool,
) -> Vec<String> {
    if !should_fetch_subtitles(is_audio_only, download_subtitles) {
        return Vec::new();
    }
    let mut args = vec!["--write-sub".to_string()];
    if include_auto_subs {
        args.push("--write-auto-sub".to_string());
    }
    args.extend([
        "--sub-lang".to_string(),
        lang.to_string(),
        "--sub-format".to_string(),
        "best".to_string(),
    ]);
    if !keep_vtt {
        args.extend(["--convert-subs".to_string(), "srt".to_string()]);
    }
    args
}

/// Parse a yt-dlp "already downloaded" line into the existing file's path:
/// `[download] /path/to/file.mp4 has already been downloaded`.
/// Round 4 (item 2): this line — not a glob guess — is the truth about
/// which file satisfied the request.
pub fn already_downloaded_path(line: &str) -> Option<std::path::PathBuf> {
    let t = line.trim();
    let rest = t.strip_prefix("[download]")?.trim_start();
    let path = rest.strip_suffix("has already been downloaded")?.trim();
    if path.is_empty() {
        None
    } else {
        Some(std::path::PathBuf::from(path))
    }
}

/// Round 4 (item 12): plain-language warning when the MEDIA succeeded but
/// subtitle fetching was refused (HTTP 429) or otherwise failed. Returns
/// `None` when the output carries no subtitle-only failure. The sentence
/// is user-facing: it says subtitles are missing and why, and the download
/// itself is a success — never an error, never a retry trigger.
pub fn subtitle_failure_warning(output: &str) -> Option<String> {
    let mut saw_429 = false;
    let mut saw_failure = false;
    for line in output.lines() {
        let l = line.to_lowercase();
        if !l.contains("subtitle") {
            continue;
        }
        if l.contains("429") || l.contains("too many requests") {
            saw_429 = true;
            saw_failure = true;
        } else if l.contains("unable to download subtitles")
            || l.contains("failed to download subtitles")
        {
            saw_failure = true;
        }
    }
    if saw_429 {
        Some(
            "Subtitles were not downloaded — YouTube is rate-limiting subtitle requests right now"
                .to_string(),
        )
    } else if saw_failure {
        Some("Subtitles were not downloaded — the subtitle request failed".to_string())
    } else {
        None
    }
}

/// Quiet subtitle-only retry with backoff after a subtitle 429.
/// --skip-download: the media is never touched. Failure is a plain
/// note, never an error.
async fn retry_subtitles_quietly(
    ytdlp: &Path,
    url: &str,
    output_dir: &Path,
    subtitle_args: &[String],
    download_args: &[String],
    cancel_token: &tokio_util::sync::CancellationToken,
) {
    if subtitle_args.is_empty() {
        return;
    }
    // Reuse the download's output template + cookie args so the
    // subtitle lands next to the media with the same auth.
    let mut base: Vec<String> = vec![
        "--ignore-config".to_string(),
        "--skip-download".to_string(),
        "--no-playlist".to_string(),
        "--encoding".to_string(),
        "utf-8".to_string(),
    ];
    let mut i = 0;
    while i < download_args.len() {
        let a = &download_args[i];
        if (a == "-o" || a == "--cookies" || a == "--cookies-from-browser")
            && i + 1 < download_args.len()
        {
            base.push(a.clone());
            base.push(download_args[i + 1].clone());
            i += 2;
        } else {
            i += 1;
        }
    }
    if !base.iter().any(|a| a == "-o") {
        base.push("-o".to_string());
        base.push(
            output_dir
                .join("%(title)s [%(id)s].%(ext)s")
                .to_string_lossy()
                .to_string(),
        );
    }
    base.extend(subtitle_args.iter().cloned());
    base.push("--".to_string());
    base.push(url.to_string());
    for (attempt, wait_secs) in [(1u32, 5u64), (2, 15)] {
        if cancel_token.is_cancelled() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_secs(wait_secs)).await;
        let mut cmd = ytdlp_command(ytdlp);
        cmd.args(&base)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        match cmd.status().await {
            Ok(status) if status.success() => {
                tracing::info!("[subtitles] quiet retry {attempt} succeeded");
                if let Some(id) = log_hook::current_download_id() {
                    log_hook::emit_log(id, "[subtitles] subtitles downloaded on retry");
                }
                return;
            }
            _ => {
                tracing::warn!("[subtitles] quiet retry {attempt} did not succeed");
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn download_video(
    ytdlp: &Path,
    url: &str,
    output_dir: &Path,
    quality_height: Option<u32>,
    progress: mpsc::Sender<ProgressUpdate>,
    download_mode: Option<&str>,
    format_id: Option<&str>,
    filename_template: Option<&str>,
    referer: Option<&str>,
    cancel_token: CancellationToken,
    cookie_file: Option<&Path>,
    concurrent_fragments: u32,
    download_subtitles: bool,
    extra_flags: &[String],
    audio_format: Option<&str>,
) -> anyhow::Result<DownloadResult> {
    let _timer_start = std::time::Instant::now();

    if is_youtube_url(url) {
        yt_rate_limiter().acquire().await;
    }

    let _ = progress.send(ProgressUpdate::percent(-1.0)).await;
    let download_started_at = std::time::SystemTime::now();
    // Conta para o orçamento global de conexões (adaptive_concurrency).
    let _active = crate::core::adaptive_concurrency::ActiveDownloadGuard::new();

    let mode = download_mode.unwrap_or("auto");
    let is_audio_only = mode == "audio";
    let tuner_host = tuner_host_key(url);

    if let Some(argv) = log_hook::current_argv_override() {
        return run_override_command(
            ytdlp,
            url,
            output_dir,
            argv,
            progress,
            cancel_token,
            is_audio_only,
            download_started_at,
            should_fetch_subtitles(is_audio_only, download_subtitles),
        )
        .await;
    }

    let (ffmpeg_res, aria2c_path) = tokio::join!(
        crate::core::dependencies::ensure_ffmpeg(),
        crate::core::dependencies::ensure_aria2c(),
    );
    let ffmpeg_available = ffmpeg_res.is_ok() || crate::core::ffmpeg::is_ffmpeg_available().await;
    let ffmpeg_location = find_ffmpeg_location_cached().await;

    let dir_len = output_dir.to_string_lossy().len();
    let max_name = if cfg!(target_os = "windows") {
        250_usize.saturating_sub(dir_len).min(200)
    } else {
        200
    };
    let effective_extra_flags = configured_extra_flags(extra_flags);
    // Round 4 (item 1): resolve the quality marker from the info the app
    // already fetched for this URL (the round-3 info cache makes this
    // free on the normal paths); only a cache miss pays one info fetch,
    // and any failure degrades to yt-dlp's native template fields.
    let raw_template = filename_template
        .map(|t| t.to_string())
        .unwrap_or_else(|| format!("%(title).{}s [%(quality_marker)s].%(ext)s", max_name));
    let marker_parts = if raw_template.contains("%(quality_marker)s")
        || raw_template.contains("%(quality)s")
        || raw_template.contains("%(codec)s")
    {
        let cache_key = video_info_cache_key(url, &effective_extra_flags);
        let info_json = match cached_video_info(&cache_key) {
            Some(json) => Some(json),
            None => get_video_info(ytdlp, url, extra_flags).await.ok(),
        };
        info_json.map(|json| {
            marker_parts_from_info(
                &json,
                quality_height,
                &preferred_video_codec_setting(),
                format_id,
                is_audio_only,
                audio_format,
            )
        })
    } else {
        None
    };
    let template = resolve_output_template(&raw_template, marker_parts.as_ref(), is_audio_only);
    let output_template = output_dir.join(&template).to_string_lossy().to_string();

    std::fs::create_dir_all(output_dir)?;
    let explicit_cookie_header = has_explicit_cookie_header(&effective_extra_flags);
    let per_domain_cookies = if explicit_cookie_header || cookie_file.is_some() {
        None
    } else {
        per_domain_cookie_file(url)
    };
    let managed_only = managed_cookies_only();
    let allow_fallback = !managed_only
        && !explicit_cookie_header
        && cookie_file.is_none()
        && per_domain_cookies.is_none();

    let manual_cookie_header = if allow_fallback {
        manual_cookie_header_setting()
    } else {
        None
    };
    let manual_cookie_enabled = manual_cookie_header.is_some();
    let global_cookie_file = if allow_fallback && !manual_cookie_enabled {
        global_cookie_file()
    } else {
        None
    };

    let ext_cookies = if allow_fallback && !manual_cookie_enabled && global_cookie_file.is_none() {
        extension_cookie_file()
    } else {
        None
    };

    let had_global_cookie_file = global_cookie_file.is_some();
    let global_cookie_name = global_cookie_file
        .as_deref()
        .and_then(|p| std::path::Path::new(p).file_name())
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let had_ext_cookies = ext_cookies.is_some();

    let effective_cookie_file = cookie_file
        .map(|p| p.to_path_buf())
        .or_else(|| per_domain_cookies.clone())
        .or_else(|| global_cookie_file.map(std::path::PathBuf::from))
        .or(ext_cookies);

    let cfb_setting = if !allow_fallback
        || manual_cookie_enabled
        || explicit_cookie_header
        || effective_cookie_file.is_some()
    {
        String::new()
    } else {
        cookies_from_browser_setting()
    };

    if let Some(dl_id) = log_hook::current_download_id() {
        let host = url::Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(|s| s.to_string()))
            .unwrap_or_else(|| url.to_string());
        let slug = log_hook::current_cookie_slug();
        let line = if explicit_cookie_header {
            "[cookies] using explicit Cookie header from extra flags".to_string()
        } else if cookie_file.is_some() {
            format!(
                "[cookies] using caller-supplied cookie file {}",
                cookie_file
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default()
            )
        } else if let Some(ref p) = per_domain_cookies {
            let slug_label = slug.as_deref().unwrap_or("_default");
            format!(
                "[cookies] using managed cookie for {} (account: {}) → {}",
                host,
                slug_label,
                p.file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default()
            )
        } else if manual_cookie_enabled {
            format!(
                "[cookies] no managed cookie for {}; using manual Cookie header from settings",
                host
            )
        } else if had_global_cookie_file {
            format!(
                "[cookies] no managed cookie for {}; using global cookie file from settings ({})",
                host, global_cookie_name
            )
        } else if had_ext_cookies {
            format!(
                "[cookies] no managed cookie for {}; using browser-extension cookies",
                host
            )
        } else if !cfb_setting.is_empty() {
            format!(
                "[cookies] no managed cookie for {}; using --cookies-from-browser {}",
                host, cfb_setting
            )
        } else {
            format!(
                "[cookies] no cookies available for {} — downloading without auth",
                host
            )
        };
        log_hook::emit_log(dl_id, &line);
    }

    let mut base_args = build_download_format_args(
        url,
        format_id,
        quality_height,
        mode,
        ffmpeg_available,
        &preferred_video_codec_setting(),
    );
    base_args.extend([
        // Um `yt-dlp.conf` do usuário não pode mudar o comportamento do app por
        // baixo dos panos; quem quer flags extras tem `extra_ytdlp_flags`.
        "--ignore-config".to_string(),
        "--no-embed-info-json".to_string(),
        "--encoding".to_string(),
        "utf-8".to_string(),
        // NOTE: `after_move` is the only print stage where yt-dlp populates
        // %(filepath)s (it is NA at `after_video`). Any --print implies
        // --quiet (and therefore noprogress), which would starve our stdout
        // parsing of progress / Destination / Merger lines — so explicitly
        // restore verbose output and progress below.
        "--print".to_string(),
        "after_move:LIBREGET_FILEPATH:%(filepath)s".to_string(),
        "--no-quiet".to_string(),
        "--progress".to_string(),
    ]);
    base_args.extend(js_runtime_args());

    if mode == "audio" {
        let target_fmt = audio_format.unwrap_or("m4a");
        if format_id.is_none() && target_fmt == "m4a" {
            base_args.push("-S".to_string());
            base_args.push("+codec:aac:m4a".to_string());
        } else {
            base_args.push("-x".to_string());
            base_args.push("--audio-format".to_string());
            base_args.push(target_fmt.to_string());
        }
    }

    if mode != "audio" && ffmpeg_available {
        base_args.push("--merge-output-format".to_string());
        base_args.push("mp4".to_string());
    }

    if ffmpeg_available {
        // `-threads 0` lets ffmpeg pick the thread count from the CPU
        // count itself (auto-scaling) instead of the old hardcoded cap of
        // 2, which throttled merges/conversions on multi-core machines.
        base_args.push("--postprocessor-args".to_string());
        base_args.push("ffmpeg:-threads 0".to_string());
    }

    if let Some(ref_url) = referer {
        base_args.push("--referer".to_string());
        base_args.push(ref_url.to_string());
        base_args.push("--add-headers".to_string());
        base_args.push(format!("Referer:{}", ref_url));
    }

    if let Some(ext_headers) = ext_headers_for_url(url) {
        for (name, value) in ext_headers {
            let lower = name.to_lowercase();
            if lower == "referer" || lower == "cookie" || lower == "user-agent" {
                continue;
            }
            base_args.push("--add-headers".to_string());
            base_args.push(format!("{}:{}", name, value));
        }
    }

    if let Some(ref cf) = effective_cookie_file {
        base_args.push("--cookies".to_string());
        base_args.push(cf.to_string_lossy().to_string());
    }
    if let Some(ref cookie_header) = manual_cookie_header {
        append_cookie_header(&mut base_args, cookie_header);
    }

    if let Some(ref loc) = ffmpeg_location {
        base_args.push("--ffmpeg-location".to_string());
        base_args.push(loc.clone());
    }

    // `-N` e `--concurrent-fragments` são a mesma opção do yt-dlp. Empurrar as
    // duas fazia a segunda vencer no argparse e anular o freio de 429 abaixo.
    let requested_fragments = if concurrent_fragments == 0 {
        concurrent_fragments_value()
    } else {
        concurrent_fragments
    };
    // O número da Config é o teto; o valor usado vem do tuner por host, que
    // sobe devagar com ganho medido e cai pela metade a cada 429.
    let tuned_fragments = tuned_concurrency(&tuner_host, requested_fragments).await;
    let effective_fragments = if is_youtube_url(url) {
        let rate_limit_count = rate_limit_429_count();
        let max_frags = if rate_limit_count >= 2 {
            2
        } else if rate_limit_count > 0 {
            4
        } else {
            MAX_N_YOUTUBE
        };
        tuned_fragments.min(max_frags)
    } else {
        tuned_fragments
    };
    let effective_fragments = effective_fragments.clamp(1, 4);
    remember_concurrency(&tuner_host, effective_fragments);
    base_args.push("-N".to_string());
    base_args.push(effective_fragments.to_string());

    let is_youtube = is_youtube_url(url);
    let mut yt_args = YoutubeExtractorArgs::default();
    if is_youtube {
        yt_args.player_client = Some(if effective_cookie_file.is_some() {
            "default,web_safari".to_string()
        } else {
            "default".to_string()
        });
        yt_args.formats_dashy = effective_fragments > 1;
        yt_args.lang = translate_metadata_lang().map(|l| normalize_youtube_lang(&l));

        base_args.push("--throttled-rate".to_string());
        base_args.push("100K".to_string());

        // Round 4 (item 10): audio downloads never touch subtitles, not
        // even the pacing flag for them.
        if !is_audio_only {
            base_args.push("--sleep-subtitles".to_string());
            base_args.push("5".to_string());
        }

        // Depois do primeiro 429 da sessão, espaçar as requisições de
        // metadata (são elas que gastam a cota, não os bytes de vídeo). Custa
        // segundos por vídeo; um 429 de verdade custa minutos.
        if rate_limit_429_count() > 0 {
            base_args.extend([
                "--sleep-requests".to_string(),
                "1".to_string(),
                "--sleep-interval".to_string(),
                "2".to_string(),
                "--max-sleep-interval".to_string(),
                "5".to_string(),
            ]);
        }
    }

    base_args.extend(["--buffer-size".to_string(), "16M".to_string()]);
    if !is_youtube_url(url) {
        base_args.extend(["--http-chunk-size".to_string(), "10M".to_string()]);
    }

    let mut use_aria2c = aria2c_path.is_some()
        && mode != "audio"
        && effective_cookie_file.is_none()
        && cfb_setting.is_empty()
        && !manual_cookie_enabled
        && !explicit_cookie_header;

    let effective_ua = ext_user_agent_for_url(url)
        .or_else(user_agent_setting)
        .unwrap_or_else(|| CHROME_UA.to_string());
    base_args.extend(insecure_tls_args());
    base_args.extend([
        "--no-warnings".to_string(),
        "--no-mtime".to_string(),
        "--user-agent".to_string(),
        effective_ua,
        "--socket-timeout".to_string(),
        "30".to_string(),
        "--retries".to_string(),
        "5".to_string(),
        "--fragment-retries".to_string(),
        "5".to_string(),
        "--extractor-retries".to_string(),
        "3".to_string(),
        "--file-access-retries".to_string(),
        "3".to_string(),
        "--retry-sleep".to_string(),
        "exp=1:30".to_string(),
        "--trim-filenames".to_string(),
        max_name.to_string(),
        "--no-playlist".to_string(),
        "--newline".to_string(),
        "--progress-delta".to_string(),
        "0.5".to_string(),
        "--progress-template".to_string(),
        PROGRESS_TEMPLATE.to_string(),
        "-o".to_string(),
        output_template,
        "--skip-unavailable-fragments".to_string(),
    ]);

    base_args.extend(proxy_args());

    if sponsorblock_enabled() && is_youtube_url(url) {
        let cats = sponsorblock_categories();
        let cat_arg = if cats.is_empty() {
            "default".to_string()
        } else {
            cats.join(",")
        };
        let flag = if sponsorblock_mode() == "mark" {
            "--sponsorblock-mark"
        } else {
            "--sponsorblock-remove"
        };
        base_args.push(flag.to_string());
        base_args.push(cat_arg);
    }

    if split_chapters_enabled() {
        base_args.push("--split-chapters".to_string());
    }

    if embed_metadata_enabled() {
        base_args.push("--embed-metadata".to_string());
    }

    if embed_thumbnail_enabled() {
        base_args.push("--embed-thumbnail".to_string());
        base_args.push("--convert-thumbnails".to_string());
        base_args.push("jpg".to_string());
    }

    if let Some(rate) = speed_limit_value() {
        base_args.push("--limit-rate".to_string());
        base_args.push(rate);
    }

    if live_from_start_enabled() {
        base_args.push("--live-from-start".to_string());
        base_args.push("--no-part".to_string());
    }

    if cfg!(target_os = "windows") {
        base_args.push("--windows-filenames".to_string());
    }

    let include_auto_subs = include_auto_subs_setting();
    let mut selected_subtitle_lang: Option<String> = None;
    // Round 4 (item 10): audio mode short-circuits the whole subtitle
    // pipeline — no pre-fetch trip, no flags — via should_fetch_subtitles.
    let mut should_download_subs =
        should_fetch_subtitles(is_audio_only, download_subtitles) && rate_limit_429_count() < 2;
    if should_download_subs && caption_locale_is_fixed() {
        // Round 3 (D-core): idioma fixo dispensa a viagem de info — o
        // idioma vai direto para o `--sub-lang` mais abaixo.
        let lang = caption_locale_setting();
        if let Some(dl_id) = log_hook::current_download_id() {
            log_hook::emit_log(
                dl_id,
                &format!(
                    "[subtitles] using configured subtitle language: {} (fixed; availability check skipped)",
                    lang
                ),
            );
        }
        selected_subtitle_lang = Some(lang);
    } else if should_download_subs {
        match select_available_subtitle_lang(ytdlp, url, &effective_extra_flags, include_auto_subs)
            .await
        {
            Ok(Some(lang)) => {
                if let Some(dl_id) = log_hook::current_download_id() {
                    log_hook::emit_log(
                        dl_id,
                        &format!("[subtitles] using selected subtitle language: {}", lang),
                    );
                }
                selected_subtitle_lang = Some(lang);
            }
            Ok(None) => {
                should_download_subs = false;
            }
            Err(err) => {
                should_download_subs = false;
                let line = format!(
                    "[subtitles] could not check subtitles; continuing without subtitles: {}",
                    err
                );
                tracing::warn!("{}", line);
                if let Some(dl_id) = log_hook::current_download_id() {
                    log_hook::emit_log(dl_id, &line);
                }
            }
        }
    }
    let subtitle_args = if should_download_subs {
        subtitle_args_for(
            is_audio_only,
            true,
            include_auto_subs,
            &selected_subtitle_lang.unwrap_or_else(caption_locale_setting),
            keep_vtt_setting(),
        )
    } else {
        Vec::new()
    };

    let max_attempts: usize = 3;
    let mut extra_args: Vec<String> = Vec::new();
    let mut last_error = String::new();
    let mut use_subtitles = should_download_subs;
    let mut use_cfb = !cfb_setting.is_empty() && !explicit_cookie_header && !manual_cookie_enabled;
    let mut format_already_simplified = false;
    let mut last_was_429 = false;

    for attempt in 0..max_attempts {
        tracing::info!("[yt-dlp] download attempt {}/{}", attempt + 1, max_attempts);
        if cancel_token.is_cancelled() {
            tracing::debug!("[perf] download_video took {:?}", _timer_start.elapsed());
            anyhow::bail!("Download cancelled");
        }

        if attempt > 0 {
            let wait: u64 = if last_was_429 {
                match attempt {
                    1 => 3,
                    2 => 8,
                    _ => 15,
                }
            } else {
                1
            };
            tracing::info!(
                "[yt-dlp] retry {}/{} after {}s (429={})",
                attempt,
                max_attempts - 1,
                wait,
                last_was_429
            );
            tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
            // Round 6 (item 1b): NO partial cleanup before a retry. The
            // .part / .ytdl / .part-FragN files in the output folder are
            // yt-dlp's resume state — this download's own AND every
            // other concurrent download's, since they all share the
            // folder. The old directory-wide sweep deleted them all
            // before every retry: the retry then restarted from zero,
            // and a neighbour's live yt-dlp lost fragment files out
            // from under its append step ("[Errno 2] No such file or
            // directory: '...f313.webm.part-Frag24'" — Pink Venom,
            // 2026-12-10). Partials are now only ever removed by the
            // explicit per-download delete-partials action, which is
            // scoped to that download's own destinations.
        }

        let aria2c_args = if use_aria2c && !use_cfb {
            aria2c_path.as_ref().map(|a2_path| {
                let conns = if is_youtube_url(url) {
                    effective_fragments.max(1)
                } else {
                    effective_fragments.clamp(8, 16)
                };
                // CVE-2026-50574: entregar manifesto (m3u8/dash) ao aria2c
                // permite escrita arbitrária de arquivo. O yt-dlp 2026.06.09
                // removeu o suporte; aqui o downloader externo fica restrito a
                // http/ftp e fragmento vai pelo nativo com `-N`.
                aria2c_downloader_args(
                    &a2_path.to_string_lossy(),
                    conns,
                    crate::core::http_client::proxy_url().as_deref(),
                )
            })
        } else {
            None
        };

        let args = build_attempt_args(
            &base_args,
            is_youtube,
            &yt_args,
            if use_subtitles { &subtitle_args } else { &[] },
            if use_cfb {
                Some(cfb_setting.as_str())
            } else {
                None
            },
            aria2c_args,
            &extra_args,
            &effective_extra_flags,
            url,
        );

        let engine = if use_aria2c && !use_cfb && aria2c_path.is_some() {
            "aria2c"
        } else {
            "native"
        };
        record_command(
            ytdlp,
            &args,
            attempt as u32 + 1,
            max_attempts as u32,
            yt_args.player_client.clone().filter(|_| is_youtube),
            effective_fragments,
            engine,
            false,
        );
        let attempt_started = std::time::Instant::now();

        let boot_slot = hold_boot_slot("download").await;
        let mut cmd = ytdlp_command(ytdlp);
        cmd.args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd
            .spawn()
            .map_err(|e| anyhow!("Failed to start yt-dlp: {}", e))?;
        let registered_download_id = log_hook::current_download_id();
        if let (Some(download_id), Some(pid)) = (registered_download_id, child.id()) {
            register_download_process(download_id, pid);
        }
        tracing::debug!(
            "[perf] download_video: yt-dlp process spawned at {:?} (attempt {})",
            _timer_start.elapsed(),
            attempt + 1
        );

        let _ = progress.send(ProgressUpdate::percent(-2.0)).await;

        let stdout = child.stdout.take().ok_or_else(|| anyhow!("No stdout"))?;
        let stderr_pipe = child.stderr.take().ok_or_else(|| anyhow!("No stderr"))?;

        let lines = BufReader::new(stdout);

        let wants_above_360p = is_youtube
            && !is_audio_only
            && quality_height.map(|h| h > 360).unwrap_or(true)
            && format_id != Some("18");
        let has_cookie_args =
            base_args.iter().any(|a| a == "--cookies") || use_cfb || explicit_cookie_header;
        let degraded_360p = Arc::new(AtomicBool::new(false));
        let degraded_360p_detector = if wants_above_360p && has_cookie_args {
            Some(degraded_360p.clone())
        } else {
            None
        };

        let captured_path: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));
        let line_reader = spawn_stdout_reader(
            lines,
            progress.clone(),
            captured_path.clone(),
            log_hook::current_download_id(),
            is_audio_only,
            _timer_start,
            Some(boot_slot.clone()),
            degraded_360p_detector,
        );

        let stderr_log_id = log_hook::current_download_id();
        let stderr_boot_slot = boot_slot.clone();
        let stderr_reader = tokio::spawn(async move {
            let mut buf = String::new();
            let mut stderr_buf = BufReader::new(stderr_pipe);
            let mut first = true;
            while let Some(line) = next_lossy_line(&mut stderr_buf).await {
                if first {
                    first = false;
                    release_boot_slot(&stderr_boot_slot);
                }
                if let Some(id) = stderr_log_id {
                    log_hook::emit_log(id, &line);
                }
                buf.push_str(&line);
                buf.push('\n');
            }
            buf
        });

        let status = tokio::select! {
            s = child.wait() => s.map_err(|e| anyhow!("yt-dlp process failed: {}", e))?,
            _ = cancel_token.cancelled() => {
                let _ = child.kill().await;
                if let Some(download_id) = registered_download_id {
                    unregister_download_process(download_id);
                }
                let _ = line_reader.await;
                let _ = stderr_reader.await;
                // Round 6 (item 1b/4): a cancel no longer sweeps the
                // output folder's partials — the sweep deleted OTHER
                // downloads' resume state too, and this download's own
                // partials are exactly what an Undo cancel resumes
                // from. They stay on disk for the leftovers flow.
                tracing::debug!("[perf] download_video took {:?}", _timer_start.elapsed());
                anyhow::bail!("Download cancelled");
            }
        };

        if let Some(download_id) = registered_download_id {
            unregister_download_process(download_id);
        }
        release_boot_slot(&boot_slot);

        let _ = line_reader.await;
        let stderr_content = stderr_reader.await.unwrap_or_default();

        // Subtitle-only 429 with the media file on disk: the
        // download is a success. Subtitles are retried quietly on
        // their own (below); the whole finishing step never re-runs
        // and the card never sits at 99% retrying the video.
        let subtitle_only_429 = !status.success()
            && use_subtitles
            && is_subtitle_only_429(&stderr_content)
            && captured_path
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .map(|p| p.exists())
                .unwrap_or(false);
        if status.success() || subtitle_only_429 {
            if subtitle_only_429 {
                let note = subtitle_failure_warning(&stderr_content).unwrap_or_else(|| {
                    "Subtitles were not downloaded — YouTube is rate-limiting subtitle requests right now"
                        .to_string()
                });
                if let Some(id) = log_hook::current_download_id() {
                    log_hook::emit_log(id, &format!("[subtitles] {note}"));
                }
                tracing::warn!(
                    "[yt-dlp] subtitle-only 429; media kept, retrying subtitles quietly"
                );
                retry_subtitles_quietly(
                    ytdlp,
                    url,
                    output_dir,
                    &subtitle_args,
                    &args,
                    &cancel_token,
                )
                .await;
            }
            if degraded_360p.load(Ordering::Relaxed)
                && attempt < max_attempts - 1
                && (base_args.iter().any(|a| a == "--cookies") || use_cfb)
            {
                if let Some(p) = captured_path.lock().ok().and_then(|g| g.clone()) {
                    let _ = std::fs::remove_file(&p);
                }
                strip_cookies_from_base_args(&mut base_args);
                use_cfb = false;
                yt_args.set_client_from_flag("default");
                tracing::warn!(
                    "[yt-dlp] authenticated YouTube download degraded to <=360p (format 18) on attempt {}; retrying without cookies",
                    attempt + 1
                );
                continue;
            }

            let _ = progress.send(ProgressUpdate::percent(100.0)).await;

            let file_path = {
                let guard = captured_path.lock().unwrap();
                guard.clone()
            };

            let file_path = match file_path {
                Some(p) if p.exists() => {
                    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
                    let is_audio_ext = matches!(
                        ext.to_lowercase().as_str(),
                        "m4a" | "mp3" | "ogg" | "opus" | "flac" | "aac" | "wav"
                    );
                    if is_audio_ext && !is_audio_only {
                        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                        let mp4_candidate = p.with_file_name(format!("{}.mp4", stem));
                        if mp4_candidate.exists() {
                            mp4_candidate
                        } else {
                            tracing::warn!(
                                "[yt-dlp] captured path {} has an audio extension for a video download and no .mp4 sibling; falling back to output-dir glob scan",
                                p.display()
                            );
                            find_downloaded_file(output_dir, url).await.unwrap_or(p)
                        }
                    } else {
                        p
                    }
                }
                _ => {
                    tracing::warn!(
                        "[yt-dlp] no output path captured from yt-dlp stdout (LIBREGET_FILEPATH / Destination / Merger); falling back to output-dir glob scan"
                    );
                    find_downloaded_file(output_dir, url).await?
                }
            };
            if should_fetch_subtitles(is_audio_only, download_subtitles) {
                let moved = ensure_subtitles_next_to_media(
                    output_dir,
                    &file_path,
                    download_started_at,
                    url,
                );
                if moved > 0 {
                    tracing::info!(
                        "[yt-dlp] moved {} subtitle file(s) next to {}",
                        moved,
                        file_path.display()
                    );
                }
            }

            if use_subtitles && keep_vtt_setting() {
                convert_vtt_sidecars_to_srt(&file_path).await;
            }

            let meta = std::fs::metadata(&file_path)?;
            record_throughput(
                &tuner_host,
                effective_fragments,
                meta.len(),
                attempt_started.elapsed().as_secs_f64(),
            )
            .await;
            tracing::debug!("[perf] download_video took {:?}", _timer_start.elapsed());
            return Ok(DownloadResult {
                file_path,
                file_size_bytes: meta.len(),
                duration_seconds: 0.0,
                torrent_id: None,
            });
        }

        last_error = stderr_content;
        let stderr_lower = last_error.to_lowercase();

        if is_terminal_ytdlp_error(&stderr_lower) {
            let last_line = last_error.lines().last().unwrap_or("unknown error").trim();
            tracing::warn!(
                "[yt-dlp] source is gone, not retrying: {}",
                sanitize_log_line(last_line)
            );
            if let Some(id) = log_hook::current_download_id() {
                log_hook::emit_log(
                    id,
                    "[libreget] the source is missing or broken; not retrying",
                );
            }
            break;
        }

        if attempt < max_attempts - 1 {
            if use_aria2c
                && (stderr_lower.contains("aria2") || stderr_lower.contains("external downloader"))
            {
                use_aria2c = false;
                tracing::warn!("[yt-dlp] aria2c failed, retrying with native downloader");
            }

            last_was_429 = stderr_lower.contains("http error 429");

            if last_was_429 {
                let is_subtitle_only_429 = last_error.lines().all(|line| {
                    let ll = line.to_lowercase();
                    !ll.contains("429") || ll.contains("subtitle")
                });

                if use_subtitles {
                    use_subtitles = false;
                    tracing::warn!(
                        "[yt-dlp] 429 detected, disabling subtitle download for remaining retries"
                    );
                }

                if is_subtitle_only_429 {
                    // Media not on disk yet: one more attempt without
                    // subtitles so the video itself can land.
                    tracing::warn!(
                        "[yt-dlp] subtitle-only 429 before media landed, retrying without subtitles"
                    );
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                } else {
                    rate_limit_429_increment();
                    record_host_rate_limit(&tuner_host).await;
                    let sanitized_url = sanitize_log_line(url);
                    let player_client = if is_youtube_url(url) {
                        "default"
                    } else {
                        "n/a"
                    };
                    let cookies_enabled = use_cfb || effective_cookie_file.is_some();
                    tracing::warn!(
                        "[yt-429] rate limit in download_video: url={} attempt={}/{} player_client={} cookies={} aria2c={}",
                        sanitized_url,
                        attempt + 1,
                        max_attempts,
                        player_client,
                        cookies_enabled,
                        use_aria2c
                    );
                    let base_secs = 10u64 * 2u64.pow(attempt as u32);
                    let jitter_secs = (attempt as u64 * 7 + url.len() as u64) % 5;
                    let wait_secs = base_secs + jitter_secs;
                    tracing::warn!(
                        "[yt-dlp] rate limited (429), waiting {}s (base={}s + jitter={}s)",
                        wait_secs,
                        base_secs,
                        jitter_secs
                    );
                    tokio::time::sleep(std::time::Duration::from_secs(wait_secs)).await;

                    if is_youtube {
                        let client = match attempt {
                            0 => "mweb",
                            _ => "ios",
                        };
                        yt_args.set_client_from_flag(client);
                        tracing::warn!(
                            "[yt-dlp] 429 detected, rotating player_client to {}",
                            client
                        );
                    }
                }
            }

            if stderr_lower.contains("nsig") && is_youtube {
                let client = if attempt == 0 { "ios" } else { "mweb" };
                yt_args.set_client_from_flag(client);
                tracing::warn!("[yt-dlp] nsig error, switching to {}", client);
            }

            if is_youtube_url(url) {
                if let Some(client) = sabr_fallback_client(&stderr_lower, attempt) {
                    yt_args.set_client_from_flag(&client);
                    tracing::warn!(
                        "[yt-dlp] SABR/reload fallback triggered, switching player_client to {}",
                        client
                    );
                } else if is_youtube_reload_error(&stderr_lower) {
                    strip_cookies_from_base_args(&mut base_args);
                    use_cfb = false;
                    yt_args.set_client_from_flag("default");
                    tracing::warn!(
                        "[yt-dlp] YouTube reload error persisted, retrying without cookies"
                    );
                }
            }

            if (stderr_lower.contains("http error 403") || stderr_lower.contains("forbidden"))
                && !extra_args.contains(&"--force-ipv4".to_string())
            {
                extra_args.push("--force-ipv4".to_string());
                tracing::warn!("[yt-dlp] 403 forbidden, adding --force-ipv4");
            }

            // B43: quando o site bloqueia por fingerprint de TLS, nenhuma troca
            // de player_client resolve — o que muda o resultado e o yt-dlp se
            // apresentar como um navegador de verdade. O binario empacotado ja
            // traz curl_cffi, entao o caso comum e ter alvo disponivel.
            if super::impersonation::stderr_indicates_fingerprint_block(&stderr_lower)
                && !extra_args.iter().any(|a| a == "--impersonate")
            {
                match impersonate_targets().await {
                    Some(targets) => {
                        if let Some(target) = super::impersonation::preferred_target(&targets) {
                            let flag = target.as_flag_value();
                            extra_args.push("--impersonate".to_string());
                            extra_args.push(flag.clone());
                            tracing::warn!(
                                "[yt-dlp] bloqueio por fingerprint detectado, tentando --impersonate {}",
                                flag
                            );
                        }
                    }
                    None => {
                        tracing::warn!(
                            "[yt-dlp] bloqueio por fingerprint, mas este build nao tem alvos de impersonation"
                        );
                    }
                }
            }

            // B42: PO token ausente. O provedor nao e embarcado (roda como
            // Docker ou servidor Node separado), entao so agimos se o usuario
            // tiver configurado um — caso contrario o erro fica visivel, que e
            // o que o painel de causa raiz traduz.
            if super::pot_provider::stderr_indicates_missing_token(&stderr_lower) {
                match pot_provider_base_url() {
                    Some(base) => {
                        let health = probe_pot_provider(&base).await;
                        let args = super::pot_provider::extractor_args(&health, &base);
                        if args.is_empty() {
                            // Apontar para um provedor morto e pior do que nao
                            // apontar: o yt-dlp espera o timeout em todo
                            // download seguinte.
                            tracing::warn!(
                                "[yt-dlp] provedor de PO token em {} nao respondeu; seguindo sem ele",
                                base
                            );
                        } else if !extra_args.iter().any(|a| a.contains("youtubepot")) {
                            tracing::warn!(
                                "[yt-dlp] PO token exigido, usando provedor configurado em {}",
                                base
                            );
                            extra_args.extend(args);
                        }
                    }
                    None => {
                        tracing::warn!(
                            "[yt-dlp] PO token exigido e nenhum provedor configurado — ver LIBREGET_POT_PROVIDER_URL"
                        );
                    }
                }
            }

            if stderr_lower.contains("subtitle") && use_subtitles && !last_was_429 {
                tracing::warn!("[yt-dlp] subtitle error detected, disabling subtitles for retry");
                use_subtitles = false;
            }

            if stderr_lower.contains("timed out") || stderr_lower.contains("timeout") {
                tracing::warn!("[yt-dlp] socket timeout on attempt {}", attempt + 1);
            }

            if stderr_lower.contains("certificate") || stderr_lower.contains("ssl") {
                tracing::warn!("[yt-dlp] SSL/certificate error on attempt {}", attempt + 1);
            }

            if (stderr_lower.contains("invalid argument") || stderr_lower.contains("errno 22"))
                && !extra_args.contains(&"--restrict-filenames".to_string())
            {
                extra_args.push("--restrict-filenames".to_string());
                tracing::warn!("[yt-dlp] Errno 22, adding --restrict-filenames");
            }

            if (stderr_lower.contains("403") || stderr_lower.contains("forbidden"))
                && referer.is_none()
                && !extra_args.contains(&"--referer".to_string())
            {
                let fallback = ext_referer_for_url(url).or_else(|| {
                    url::Url::parse(url).ok().and_then(|parsed| {
                        let host = parsed.host_str()?;
                        Some(format!("{}://{}/", parsed.scheme(), host))
                    })
                });
                if let Some(ref_url) = fallback {
                    tracing::info!("[yt-dlp] 403, adding fallback referer: {}", ref_url);
                    extra_args.push("--referer".to_string());
                    extra_args.push(ref_url.clone());
                    extra_args.push("--add-headers".to_string());
                    extra_args.push(format!("Referer:{}", ref_url));
                }
            }

            if ((stderr_lower.contains("could not") && stderr_lower.contains("cookie"))
                || stderr_lower.contains("cookies-from-browser")
                || stderr_lower.contains("failed to decrypt")
                || stderr_lower.contains("keyring")
                || stderr_lower.contains("permission denied"))
                && use_cfb
            {
                use_cfb = false;
                tracing::warn!(
                    "[yt-dlp] cookies-from-browser failed. Use the browser extension or set a cookie file in Settings."
                );
                COOKIE_ERROR_FLAG.store(true, std::sync::atomic::Ordering::Relaxed);
            }

            if (stderr_lower.contains("sign in") || stderr_lower.contains("login required"))
                && !use_cfb
                && effective_cookie_file.is_none()
            {
                tracing::warn!(
                    "[yt-dlp] login required. Install the browser extension and visit the site while logged in."
                );
            }

            if stderr_lower.contains("requested format") && stderr_lower.contains("not available")
                || stderr_lower.contains("ffmpeg") && stderr_lower.contains("not found")
                || stderr_lower.contains("postprocessing")
            {
                if format_already_simplified {
                    tracing::warn!(
                        "[yt-dlp] format/postprocessing error after simplification, giving up"
                    );
                    break;
                }

                yt_args.player_client = None;
                base_args.retain(|a| a != "--merge-output-format" && a != "mp4");

                if let Some(pos) = base_args.iter().position(|a| a == "-f") {
                    base_args.remove(pos + 1);
                    base_args.remove(pos);
                }
                tracing::warn!(
                    "[yt-dlp] format/postprocessing error on attempt {}, removed -f and player_client to use yt-dlp defaults",
                    attempt + 1
                );
                format_already_simplified = true;
            }

            let last_line = last_error.lines().last().unwrap_or("unknown error").trim();
            let sanitized = sanitize_log_line(last_line);
            tracing::warn!(
                "[yt-dlp] attempt {}/{} failed: {}",
                attempt + 1,
                max_attempts,
                sanitized
            );
            continue;
        }
    }

    tracing::debug!("[perf] download_video took {:?}", _timer_start.elapsed());
    Err(translate_ytdlp_error(&last_error))
}

/// Lê o stdout do yt-dlp e converte em `ProgressUpdate`. Extraído do laço de
/// tentativas para o caminho "comando editado pelo usuário" usar o mesmo
/// parser — a tela não pode se comportar diferente só porque o comando veio
/// da caixa de edição.
#[allow(clippy::too_many_arguments)]
/// Byte-wise lossy async line reader: drains to EOF, never dies on
/// invalid UTF-8 (the pipe-close Errno 22 class, round 8).
async fn next_lossy_line<R: tokio::io::AsyncBufRead + Unpin>(reader: &mut R) -> Option<String> {
    let mut buf: Vec<u8> = Vec::new();
    match reader.read_until(b'\n', &mut buf).await {
        Ok(0) => None,
        Ok(_) => {
            let mut line = String::from_utf8_lossy(&buf).into_owned();
            while line.ends_with('\n') || line.ends_with('\r') {
                line.pop();
            }
            Some(line)
        }
        Err(_) => None,
    }
}

fn spawn_stdout_reader(
    mut lines: BufReader<tokio::process::ChildStdout>,
    progress_tx: mpsc::Sender<ProgressUpdate>,
    captured_path_writer: Arc<Mutex<Option<PathBuf>>>,
    log_id: Option<u64>,
    is_audio_only: bool,
    _timer_start: std::time::Instant,
    boot_slot: Option<BootSlot>,
    degraded_360p_detector: Option<Arc<AtomicBool>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut boot_slot = boot_slot;
        let mut last_reported: Option<f64> = None;
        let reader_started = std::time::Instant::now();
        let mut speed_tracker = crate::models::progress::SpeedTracker::new();
        let mut first_line_logged = false;
        let mut first_progress_logged = false;
        let mut authoritative_capture = false;
        let mut last_send = std::time::Instant::now();
        let throttle = std::time::Duration::from_millis(250);
        // Round 6 (item 1a): what the last update we SENT carried — a
        // byte or fragment advance must be able to trigger a send on its
        // own, even when the percent has not moved.
        let mut last_sent_bytes: u64 = 0;
        let mut last_sent_fragment_idx: Option<u32> = None;
        let mut last_stream_id: Option<String> = None;
        // Bytes reais: o `dl:` do template é do stream atual; somando os
        // streams já terminados a tela mostra "123 MB" de verdade em vez
        // de zero até o merge (o total continua desconhecido em bv+ba
        // porque o tamanho do áudio só aparece quando ele começa).
        let mut prev_streams_bytes: u64 = 0;
        let mut current_stream_bytes: u64 = 0;
        let mut planned_count: usize = 0;
        while let Some(line) = next_lossy_line(&mut lines).await {
            // Primeira linha: o Python já está de pé, o bootstrap acabou.
            if let Some(slot) = boot_slot.take() {
                release_boot_slot(&slot);
            }
            if let Some(id) = log_id {
                log_hook::emit_log(id, &line);
            }
            if let Some(plan) = parse_planned_formats(&line) {
                planned_count = plan.len();
                if !is_audio_only && plan.len() == 1 && plan[0] == "18" {
                    if let Some(ref flag) = degraded_360p_detector {
                        if !flag.swap(true, Ordering::Relaxed) {
                            let warn_line = "[yt-dlp] warning: YouTube resolved only 360p (format 18); login cookies or missing JS runtime may be restricting HD formats";
                            tracing::warn!("{}", warn_line);
                            if let Some(id) = log_id {
                                log_hook::emit_log(id, warn_line);
                            }
                        }
                    }
                }
                let _ = progress_tx
                    .send(ProgressUpdate {
                        percent: last_reported,
                        planned_formats: Some(plan),
                        ..Default::default()
                    })
                    .await;
                continue;
            }
            if let Some(pp) = postprocess_phase(&line) {
                // Phase word only, no clamped 98-99 percent.
                let _ = progress_tx
                    .send(ProgressUpdate::phase_indeterminate(pp))
                    .await;
                last_send = std::time::Instant::now();
                continue;
            }
            if !first_line_logged {
                first_line_logged = true;
                tracing::debug!(
                    "[perf] download_video first_byte_time: {:?}",
                    _timer_start.elapsed()
                );
            }
            if let Some(rest) = line.strip_prefix("LIBREGET_FILEPATH:") {
                let final_path = rest.trim();
                if !final_path.is_empty() && final_path != "NA" {
                    authoritative_capture = true;
                    let mut guard = captured_path_writer.lock().unwrap();
                    *guard = Some(PathBuf::from(final_path));
                }
                continue;
            }
            // Round 4 (item 2): an already-downloaded skip names the REAL
            // media file that satisfied the request. Capture it as the
            // authoritative path so the result's size is that file's size —
            // never a sidecar's (the FIXED3 "Complete · 4.2 KB" lie came
            // from the glob fallback picking the just-rewritten subtitle).
            if let Some(existing) = already_downloaded_path(&line) {
                authoritative_capture = true;
                let mut guard = captured_path_writer.lock().unwrap();
                *guard = Some(existing);
                continue;
            }
            if let Some(dest) = parse_destination_line(&line) {
                let dest_path = PathBuf::from(&dest);
                if let Some(id) = crate::core::log_hook::current_download_id() {
                    crate::core::leftovers::note_task_destination(id, &dest_path);
                }
                let ext = dest_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                let is_subtitle =
                    matches!(ext.as_str(), "vtt" | "srt" | "ass" | "ssa" | "sub" | "lrc");
                if !is_subtitle && !authoritative_capture {
                    let mut guard = captured_path_writer.lock().unwrap();
                    *guard = Some(dest_path);
                }
            }
            if line.contains("[Merger]")
                || line.contains("[FixupM3u8]")
                || line.contains("[VideoConvertor]")
                || (line.contains("[ffmpeg]") && line.to_lowercase().contains("merg"))
            {
                let _ = progress_tx
                    .send(ProgressUpdate::phase_indeterminate("merging"))
                    .await;
                last_send = std::time::Instant::now();
                continue;
            }
            if let Some(pct) = parse_progress_line(&line) {
                if !first_progress_logged && pct > 0.0 {
                    first_progress_logged = true;
                    tracing::debug!(
                        "[perf] download_video: first_progress > 0% at {:?}",
                        _timer_start.elapsed()
                    );
                }
                let eta = parse_eta_line(&line);
                let speed = parse_speed_line(&line);
                if let (Some(id), Some(e)) = (log_id, eta) {
                    record_eta(id, e);
                }
                let stream = parse_stream_info(&line);
                if let (Some(ref flag), Some(ref s)) = (&degraded_360p_detector, &stream) {
                    if !is_audio_only
                        && s.has_video()
                        && (s.format_id == "18"
                            || (planned_count <= 1 && s.height.map(|h| h <= 360).unwrap_or(false)))
                        && !flag.swap(true, Ordering::Relaxed)
                    {
                        let warn_line = "[yt-dlp] warning: YouTube resolved only 360p (format 18); login cookies or missing JS runtime may be restricting HD formats";
                        tracing::warn!("{}", warn_line);
                        if let Some(id) = log_id {
                            log_hook::emit_log(id, warn_line);
                        }
                    }
                }
                let fragment = parse_fragment_progress(&line);
                // Round 6 (item 1a): for a fragmented stream the raw
                // template percent is per-fragment bookkeeping and must
                // never drive the card; the byte-true stream percent
                // takes its place everywhere below.
                let effective_pct = fragment_effective_percent(
                    fragment,
                    parse_downloaded_bytes_line(&line),
                    parse_real_total_bytes_line(&line),
                    pct,
                );
                let stream_id = stream.as_ref().map(|s| s.format_id.clone());
                let stream_changed = stream_id.is_some() && stream_id != last_stream_id;
                if stream_changed {
                    last_stream_id = stream_id;
                    prev_streams_bytes += current_stream_bytes;
                    current_stream_bytes = 0;
                }
                if let Some(dl) = parse_downloaded_bytes_line(&line) {
                    current_stream_bytes = current_stream_bytes.max(dl);
                }
                let overall_bytes = Some(prev_streams_bytes + current_stream_bytes);
                // Speed from byte advance over time (EMA); raw spd:
                // burst figure never forwarded as-is.
                let speed = speed_tracker
                    .sample(
                        prev_streams_bytes + current_stream_bytes,
                        reader_started.elapsed().as_secs_f64(),
                    )
                    .or(speed);
                // Round 7: carry a truthful total estimate for every
                // plan shape (round 6 threw it away for bv+ba, and the
                // card fell back to summing bogus `fsz:` values — the
                // "≈3.1 MB" beside a 2160p file). Finished streams
                // contribute their real bytes; the current stream
                // contributes its extrapolated/estimated total.
                let single_total = stream_total_estimate(
                    fragment,
                    Some(current_stream_bytes),
                    parse_real_total_bytes_line(&line),
                    parse_total_bytes_line(&line),
                )
                .map(|current_total| prev_streams_bytes + current_total);
                let attach = |mut u: ProgressUpdate| {
                    u.stream = stream.clone();
                    u.fragment_index = fragment.map(|f| f.0);
                    u.fragment_count = fragment.map(|f| f.1);
                    u
                };
                if is_audio_only {
                    if stream_changed || effective_pct >= 99.0 || last_send.elapsed() >= throttle {
                        let dl = parse_downloaded_bytes_line(&line);
                        let tot = stream_total_estimate(
                            fragment,
                            dl,
                            parse_real_total_bytes_line(&line),
                            parse_total_bytes_line(&line),
                        );
                        let _ = progress_tx
                            .send(attach(ProgressUpdate::rich_opt(
                                Some(effective_pct),
                                dl,
                                tot,
                                speed,
                                eta,
                            )))
                            .await;
                        last_send = std::time::Instant::now();
                    }
                } else {
                    let current_total = stream_total_estimate(
                        fragment,
                        Some(current_stream_bytes),
                        parse_real_total_bytes_line(&line),
                        parse_total_bytes_line(&line),
                    );
                    let adjusted = byte_composed_percent(
                        prev_streams_bytes,
                        current_stream_bytes,
                        current_total,
                        planned_count,
                        effective_pct,
                    );
                    let bytes_advanced = overall_bytes.is_some_and(|b| b > last_sent_bytes);
                    let fragment_advanced = match (fragment, last_sent_fragment_idx) {
                        (Some((idx, _)), Some(prev)) => idx > prev,
                        (Some(_), None) => true,
                        _ => false,
                    };
                    let percent_advanced = match (adjusted, last_reported) {
                        (Some(p), Some(prev)) => (p - prev).abs() > 0.01,
                        (Some(_), None) => true,
                        _ => false,
                    };
                    if stream_changed
                        || (percent_advanced
                            && (adjusted.map(|p| p >= 99.0).unwrap_or(false)
                                || last_send.elapsed() >= throttle))
                        || ((bytes_advanced || fragment_advanced)
                            && last_send.elapsed() >= throttle)
                    {
                        if adjusted.is_some() {
                            last_reported = adjusted;
                        }
                        let _ = progress_tx
                            .send(attach(ProgressUpdate::rich_opt(
                                adjusted,
                                overall_bytes,
                                single_total,
                                speed,
                                eta,
                            )))
                            .await;
                        last_send = std::time::Instant::now();
                        if let Some(b) = overall_bytes {
                            last_sent_bytes = b;
                        }
                        if let Some((idx, _)) = fragment {
                            last_sent_fragment_idx = Some(idx);
                        }
                    }
                }
            } else if line.trim_start().starts_with("download:") || line.contains("[download]") {
                let dl = parse_downloaded_bytes_line(&line)
                    .or_else(|| parse_default_download_line(&line).map(|(d, _)| d as u64));
                let speed = parse_speed_line(&line)
                    .or_else(|| parse_default_download_line(&line).map(|(_, s)| s));
                if (dl.is_some() || speed.is_some()) && last_send.elapsed() >= throttle {
                    let _ = progress_tx
                        .send(ProgressUpdate::rich_opt(None, dl, None, speed, None))
                        .await;
                    last_send = std::time::Instant::now();
                }
            }
        }
    })
}

/// Roda o comando editado pelo usuário como está. Uma tentativa só: quem edita
/// o comando quer ver o resultado *daquele* comando, não da cascata de retries.
#[allow(clippy::too_many_arguments)]
async fn run_override_command(
    ytdlp: &Path,
    url: &str,
    output_dir: &Path,
    argv: Vec<String>,
    progress: mpsc::Sender<ProgressUpdate>,
    cancel_token: CancellationToken,
    is_audio_only: bool,
    download_started_at: std::time::SystemTime,
    download_subtitles: bool,
) -> anyhow::Result<DownloadResult> {
    let timer_start = std::time::Instant::now();
    std::fs::create_dir_all(output_dir)?;
    let args = prepare_override_args(argv, url, output_dir);
    record_command(ytdlp, &args, 1, 1, None, 0, "custom", true);

    let boot_slot = hold_boot_slot("download (custom command)").await;
    let mut cmd = ytdlp_command(ytdlp);
    cmd.args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow!("Failed to start yt-dlp: {}", e))?;
    let registered_download_id = log_hook::current_download_id();
    if let (Some(download_id), Some(pid)) = (registered_download_id, child.id()) {
        register_download_process(download_id, pid);
    }
    let _ = progress.send(ProgressUpdate::percent(-2.0)).await;

    let stdout = child.stdout.take().ok_or_else(|| anyhow!("No stdout"))?;
    let stderr_pipe = child.stderr.take().ok_or_else(|| anyhow!("No stderr"))?;
    let captured_path: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));
    let line_reader = spawn_stdout_reader(
        BufReader::new(stdout),
        progress.clone(),
        captured_path.clone(),
        registered_download_id,
        is_audio_only,
        timer_start,
        Some(boot_slot.clone()),
        None,
    );
    let stderr_boot_slot = boot_slot.clone();
    let stderr_reader = tokio::spawn(async move {
        let mut buf = String::new();
        let mut stderr_buf = BufReader::new(stderr_pipe);
        let mut first = true;
        while let Some(line) = next_lossy_line(&mut stderr_buf).await {
            if first {
                first = false;
                release_boot_slot(&stderr_boot_slot);
            }
            if let Some(id) = registered_download_id {
                log_hook::emit_log(id, &line);
            }
            buf.push_str(&line);
            buf.push('\n');
        }
        buf
    });

    let status = tokio::select! {
        s = child.wait() => s.map_err(|e| anyhow!("yt-dlp process failed: {}", e))?,
        _ = cancel_token.cancelled() => {
            let _ = child.kill().await;
            if let Some(download_id) = registered_download_id {
                unregister_download_process(download_id);
            }
            let _ = line_reader.await;
            let _ = stderr_reader.await;
            // Round 6 (item 1b): no folder-wide partial sweep on
            // cancel — see the download_video cancel path.
            anyhow::bail!("Download cancelled");
        }
    };
    if let Some(download_id) = registered_download_id {
        unregister_download_process(download_id);
    }
    release_boot_slot(&boot_slot);
    let _ = line_reader.await;
    let stderr_content = stderr_reader.await.unwrap_or_default();

    if !status.success() {
        return Err(translate_ytdlp_error(&stderr_content));
    }
    let _ = progress.send(ProgressUpdate::percent(100.0)).await;
    let file_path = {
        let guard = captured_path.lock().unwrap();
        guard.clone()
    };
    let file_path = match file_path {
        Some(p) if p.exists() => p,
        _ => find_downloaded_file(output_dir, url).await?,
    };
    if download_subtitles {
        ensure_subtitles_next_to_media(output_dir, &file_path, download_started_at, url);
    }
    let meta = std::fs::metadata(&file_path)?;
    Ok(DownloadResult {
        file_path,
        file_size_bytes: meta.len(),
        duration_seconds: 0.0,
        torrent_id: None,
    })
}

async fn convert_vtt_sidecars_to_srt(video_path: &Path) {
    let dir = match video_path.parent() {
        Some(d) => d.to_path_buf(),
        None => return,
    };
    let stem = match video_path.file_stem().and_then(|s| s.to_str()) {
        Some(s) => s.to_string(),
        None => return,
    };
    let ffmpeg = match crate::core::dependencies::find_tool("ffmpeg").await {
        Some(p) => p,
        None => return,
    };
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with(&stem) || !name.to_lowercase().ends_with(".vtt") {
            continue;
        }
        let vtt_path = entry.path();
        let srt_path = vtt_path.with_extension("srt");
        if srt_path.exists() {
            continue;
        }
        let result = crate::core::process::command(&ffmpeg)
            .arg("-y")
            .arg("-i")
            .arg(&vtt_path)
            .arg(&srt_path)
            .output()
            .await;
        match result {
            Ok(out) if out.status.success() => {
                tracing::info!(
                    "[yt-dlp] converted subtitle sidecar {} to srt (vtt kept)",
                    name
                );
            }
            _ => {
                tracing::warn!(
                    "[yt-dlp] failed to convert subtitle sidecar {} to srt",
                    name
                );
                let _ = std::fs::remove_file(&srt_path);
            }
        }
    }
}

fn ensure_subtitles_next_to_media(
    output_dir: &Path,
    media_path: &Path,
    started_at: std::time::SystemTime,
    url: &str,
) -> usize {
    let Some(media_dir) = media_path.parent() else {
        return 0;
    };
    let Some(media_stem) = media_path.file_stem().and_then(|s| s.to_str()) else {
        return 0;
    };
    let media_stem = media_stem.to_string();
    let video_id = extract_id_from_url(url).unwrap_or_default();
    let cutoff = started_at
        .checked_sub(std::time::Duration::from_secs(5))
        .unwrap_or(started_at);
    let mut candidates = Vec::new();
    collect_subtitle_candidates(output_dir, cutoff, &mut candidates, 0);

    let mut moved = 0usize;
    for path in candidates {
        if path.parent() == Some(media_dir) {
            continue;
        }
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let matches_media = stem.starts_with(&media_stem)
            || media_stem.starts_with(stem)
            || (!video_id.is_empty() && name.contains(&video_id));
        if !matches_media {
            continue;
        }
        let Some(file_name) = path.file_name() else {
            continue;
        };
        let dest = unique_sidecar_path(media_dir.join(file_name));
        if move_file_best_effort(&path, &dest) {
            moved += 1;
        }
    }
    moved
}

fn collect_subtitle_candidates(
    dir: &Path,
    cutoff: std::time::SystemTime,
    out: &mut Vec<PathBuf>,
    depth: usize,
) {
    if depth > 3 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_subtitle_candidates(&path, cutoff, out, depth + 1);
            continue;
        }
        if !path.is_file() || !is_subtitle_path(&path) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.len() == 0 {
            continue;
        }
        if meta.modified().map(|m| m >= cutoff).unwrap_or(false) {
            out.push(path);
        }
    }
}

fn is_subtitle_path(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "vtt" | "srt" | "ass" | "ssa" | "sub" | "lrc" | "ttml"
    )
}

fn unique_sidecar_path(path: PathBuf) -> PathBuf {
    if !path.exists() {
        return path;
    }
    let parent = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("subtitle");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
    for idx in 1..1000 {
        let file_name = if ext.is_empty() {
            format!("{} ({})", stem, idx)
        } else {
            format!("{} ({}).{}", stem, idx, ext)
        };
        let candidate = parent.join(file_name);
        if !candidate.exists() {
            return candidate;
        }
    }
    path
}

fn move_file_best_effort(from: &Path, to: &Path) -> bool {
    if std::fs::rename(from, to).is_ok() {
        return true;
    }
    if std::fs::copy(from, to).is_ok() {
        let _ = std::fs::remove_file(from);
        return true;
    }
    false
}

fn sanitize_log_line(line: &str) -> String {
    let mut result = String::with_capacity(line.len());
    let mut remaining = line;
    loop {
        let found = remaining
            .find("https://")
            .or_else(|| remaining.find("http://"));
        match found {
            Some(start) => {
                result.push_str(&remaining[..start]);
                let url_part = &remaining[start..];
                let url_end = url_part
                    .find(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == '>')
                    .unwrap_or(url_part.len());
                let url = &url_part[..url_end];
                if let Some(q) = url.find('?') {
                    result.push_str(&url[..q]);
                } else {
                    result.push_str(url);
                }
                remaining = &url_part[url_end..];
            }
            None => {
                result.push_str(remaining);
                break;
            }
        }
    }
    result
}

/// Erros que outra tentativa não resolve (B5): a fonte sumiu ou está
/// quebrada. O Reddit de 2017 custava 3 tentativas de ~60 s para fragmentos
/// HLS 404. Só o que o yt-dlp já desistiu depois dos próprios retries conta;
/// 429 e rede nunca entram aqui.
pub(crate) fn is_terminal_ytdlp_error(stderr_lower: &str) -> bool {
    if stderr_lower.contains("http error 429") {
        return false;
    }
    const PATTERNS: &[&str] = &[
        "not found, unable to continue",
        "the downloaded file is empty",
        "conflicting range",
        "video unavailable",
        "this video is not available",
        "video has been removed",
        "has been removed by the uploader",
        "this video is private",
        "video is private",
        "no video formats found",
        "unsupported url",
        "is not a valid url",
        "http error 404",
        "http error 410",
    ];
    PATTERNS.iter().any(|p| stderr_lower.contains(p))
}

fn translate_ytdlp_error(stderr: &str) -> anyhow::Error {
    let lower = stderr.to_lowercase();

    if lower.contains("errno 22")
        && (lower.contains("textiowrapper")
            || lower.contains("encoding=")
            || lower.contains("exception ignored"))
    {
        return anyhow!(
            "Console encoding error (non-UTF-8 locale). Update yt-dlp in Settings → Dependencies, or run `chcp 65001` in a terminal and reopen the app."
        );
    }

    if lower.contains("http error 429") {
        return anyhow!("Server returned error 429 (too many requests). Try again later.");
    }
    if lower.contains("http error 403") || lower.contains("forbidden") {
        return anyhow!("Access denied (403). The video may be private or region-restricted.");
    }
    if lower.contains("sign in to confirm")
        || lower.contains("login required")
        || stderr.contains("请先登录")
        || stderr.contains("需要登录")
        || stderr.contains("登录后可")
        || stderr.contains("仅登录用户")
        || lower.contains("this video is only available") && lower.contains("members")
    {
        return anyhow!(
            "This video requires login. Import cookies for this site in Settings → Cookies, then retry."
        );
    }
    if lower.contains("invalid data found when processing input") {
        return anyhow!(
            "Downloaded streams are DRM-protected and cannot be merged. This content is not supported."
        );
    }
    if lower.contains("nsig extraction failed") || lower.contains("nsig") {
        return anyhow!("Video extraction failed. Update yt-dlp or try again.");
    }
    if lower.contains("cannot parse data")
        || lower.contains("please report this issue")
        || (lower.contains("confirm you are on the latest version") && lower.contains("yt-dlp"))
    {
        return anyhow!(
            "yt-dlp extractor is broken for this site. Update yt-dlp in Settings → Dependencies, then retry."
        );
    }
    if lower.contains("requested format") && lower.contains("not available") {
        return anyhow!(
            "Requested format is not available. The download will retry with a compatible format."
        );
    }
    if lower.contains("video unavailable") || lower.contains("not available") {
        return anyhow!("Video unavailable or removed.");
    }
    if lower.contains("private video") {
        return anyhow!("This video is private.");
    }
    if lower.contains("copyright") {
        return anyhow!("Video blocked due to copyright.");
    }
    if lower.contains("geo") && lower.contains("block") {
        return anyhow!("Video restricted in your region.");
    }
    if lower.contains("timed out") || lower.contains("timeout") {
        return anyhow!("Connection timed out. Check your internet and try again.");
    }
    if lower.contains("ffmpeg") && (lower.contains("not found") || lower.contains("no such file")) {
        return anyhow!("FFmpeg not found. Install FFmpeg to download this format.");
    }
    if lower.contains("unsupported url") || lower.contains("no suitable infojson") {
        return anyhow!("Unsupported URL. Check that the link is correct.");
    }
    if lower.contains("unable to download") && lower.contains("webpage") {
        return anyhow!("Failed to access the page. Check the link and your connection.");
    }
    if lower.contains("is not a valid url") || lower.contains("no video formats") {
        return anyhow!("No video formats found for this link.");
    }

    let last_error_line = stderr
        .lines()
        .rev()
        .find(|l| {
            let t = l.trim().to_lowercase();
            t.starts_with("error:") || t.starts_with("error ")
        })
        .unwrap_or("")
        .trim();

    let msg = if !last_error_line.is_empty() {
        last_error_line
            .strip_prefix("ERROR: ")
            .or_else(|| last_error_line.strip_prefix("ERROR:"))
            .or_else(|| last_error_line.strip_prefix("error: "))
            .unwrap_or(last_error_line)
    } else {
        let trimmed = stderr.trim();
        if trimmed.len() > 300 {
            &trimmed[..300]
        } else {
            trimmed
        }
    };

    anyhow!("yt-dlp: {}", msg)
}

pub fn get_rate_limit_stats() -> serde_json::Value {
    serde_json::json!({
        "rate_limit_429_count": RATE_LIMIT_429_COUNT.load(Ordering::Relaxed)
    })
}

/// Corpo de uma linha do nosso `--progress-template`.
///
/// O `download:` no início do template é consumido pelo yt-dlp como o *tipo*
/// da template (`[TYPES:]TEMPLATE`), então a linha impressa começa direto
/// pelo percentual: `  0.5%|eta:NA|spd:…`. Reconhecemos a linha pelos campos
/// que só o nosso template tem (`|eta:` e `|spd:`), com o prefixo opcional
/// para o caso de o yt-dlp mudar de ideia.
fn template_body(line: &str) -> Option<&str> {
    let t = line.trim();
    if let Some(rest) = t.strip_prefix("download:") {
        return Some(rest);
    }
    if t.contains("|eta:") && t.contains("|spd:") {
        return Some(t);
    }
    None
}

fn parse_progress_line(line: &str) -> Option<f64> {
    let line = line.trim();

    if let Some(pct) = parse_aria2c_progress(line) {
        return Some(pct);
    }

    let body = if let Some(rest) = template_body(line) {
        rest
    } else if line.ends_with('%') {
        line
    } else {
        return None;
    };

    let pct_part = body.split('|').next()?.trim().trim_end_matches('%');
    let pct_str = pct_part.split_whitespace().last()?;
    pct_str.parse::<f64>().ok()
}

fn parse_aria2c_progress(line: &str) -> Option<f64> {
    if !line.starts_with("[#") {
        return None;
    }
    let open = line.find('(')?;
    let after = &line[open + 1..];
    let close = after.find("%)")?;
    after[..close].trim().parse::<f64>().ok()
}

fn template_field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let body = template_body(line)?;
    for part in body.split('|') {
        let part = part.trim();
        if let Some(rest) = part.strip_prefix(key) {
            let rest = rest.trim();
            if rest.is_empty() || rest.eq_ignore_ascii_case("na") {
                return None;
            }
            return Some(rest);
        }
    }
    None
}

fn parse_eta_line(line: &str) -> Option<u64> {
    let raw = template_field(line, "eta:")?;
    raw.parse::<u64>()
        .ok()
        .or_else(|| raw.parse::<f64>().ok().map(|f| f.max(0.0) as u64))
}

fn parse_speed_line(line: &str) -> Option<f64> {
    let raw = template_field(line, "spd:")?;
    raw.parse::<f64>().ok().filter(|s| *s > 0.0)
}

fn parse_total_bytes_line(line: &str) -> Option<u64> {
    template_field(line, "tot:")
        .and_then(|v| v.parse::<f64>().ok())
        .or_else(|| template_field(line, "est:").and_then(|v| v.parse::<f64>().ok()))
        .filter(|v| *v > 0.0)
        .map(|v| v as u64)
}

fn parse_downloaded_bytes_line(line: &str) -> Option<u64> {
    template_field(line, "dl:")
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| *v >= 0.0)
        .map(|v| v as u64)
}

/// `fid:…|h:…|…` do template → stream em download. `None` fora de linha de
/// progresso ou quando o yt-dlp não preencheu `format_id`.
fn parse_stream_info(line: &str) -> Option<StreamInfo> {
    let format_id = template_field(line, "fid:")?.to_string();
    let num = |key: &str| template_field(line, key).and_then(|v| v.parse::<f64>().ok());
    let text = |key: &str| template_field(line, key).map(|v| v.to_string());
    Some(StreamInfo {
        format_id,
        height: num("h:").map(|v| v as u32).filter(|v| *v > 0),
        width: num("w:").map(|v| v as u32).filter(|v| *v > 0),
        fps: num("fps:").filter(|v| *v > 0.0),
        vcodec: text("vc:"),
        acodec: text("ac:"),
        ext: text("ext:"),
        filesize: num("fsz:").filter(|v| *v > 0.0).map(|v| v as u64),
        format_note: text("note:"),
    })
}

/// The percent that tells the truth for one progress line.
///
/// Round 6 divided cumulative `dl:` by `fsz:` — and round 7's evidence
/// (Pranto's flight log, 2026-12-10) falsified that denominator: for a
/// 2160p VP9 stream `fsz:` read 5,874,053 (≈5.6 MiB, the
/// `filesize_approx` of something else entirely) while the real file
/// was ~365 MB and `tot:` was NA. The percent saturated at 100 within
/// seconds and stayed there at fragment 23/38. `est:` was no better
/// (~44 MB, fluctuating).
///
/// The one truthful share on a fragmented line is the fragment tuple
/// itself: piece 23 of 38 is ~60% done. Byte truth is used only when
/// yt-dlp reports a real `tot:` that covers the bytes already down.
/// Non-fragment lines keep the template percent (it is a real percent
/// there). A fragmented stream never reads 100 before its last piece.
fn fragment_effective_percent(
    fragment: Option<(u32, u32)>,
    downloaded: Option<u64>,
    real_total: Option<u64>,
    raw_percent: f64,
) -> f64 {
    if let Some((index, count)) = fragment {
        if count > 1 {
            return (index as f64 / count as f64 * 100.0).clamp(0.0, 99.0);
        }
    }
    if let (Some(total), Some(dl)) = (real_total, downloaded) {
        if total > 0 && dl <= total {
            return (dl as f64 / total as f64 * 100.0).clamp(0.0, 100.0);
        }
    }
    raw_percent
}

/// A total-size figure that never lies below the bytes already on disk.
/// Real `tot:` wins; on fragmented lines the total is extrapolated from
/// the fragment share (`dl` at piece i of n ⇒ ≈ dl·n/i), which converges
/// to the true size; otherwise yt-dlp's `est:` — floored at `dl`.
/// `fsz:` is never used: round 7 proved it can be ~60× too small.
fn stream_total_estimate(
    fragment: Option<(u32, u32)>,
    downloaded: Option<u64>,
    real_total: Option<u64>,
    estimate: Option<u64>,
) -> Option<u64> {
    let dl = downloaded.unwrap_or(0);
    if let Some(total) = real_total {
        if total >= dl && total > 0 {
            return Some(total);
        }
    }
    if let (Some((index, count)), Some(dl)) = (fragment, downloaded) {
        if count > 1 && index > 0 && dl > 0 {
            let extrapolated = (dl as f64 * count as f64 / index as f64) as u64;
            return Some(extrapolated.max(dl));
        }
    }
    estimate.map(|est| est.max(dl)).filter(|v| *v > 0)
}

fn parse_real_total_bytes_line(line: &str) -> Option<u64> {
    template_field(line, "tot:")
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| *v > 0.0)
        .map(|v| v as u64)
}

/// `(índice, total)` de fragmentos, só para formato fragmentado.
fn parse_fragment_progress(line: &str) -> Option<(u32, u32)> {
    let idx = template_field(line, "fi:")?.parse::<f64>().ok()? as u32;
    let count = template_field(line, "fc:")?.parse::<f64>().ok()? as u32;
    if count == 0 {
        return None;
    }
    Some((idx, count))
}

/// `[info] abc: Downloading 2 format(s): 299+140` → `["299", "140"]`.
fn parse_planned_formats(line: &str) -> Option<Vec<String>> {
    if !line.contains("[info]") {
        return None;
    }
    let (_, rest) = line.split_once("format(s): ")?;
    let ids: Vec<String> = rest
        .trim()
        .split('+')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if ids.is_empty() {
        None
    } else {
        Some(ids)
    }
}

/// Pós-processadores do yt-dlp que aparecem no stdout como `[Nome]`. O
/// `[Merger]` fica fora porque já vira a fase `merging` no leitor.
fn postprocess_phase(line: &str) -> Option<&'static str> {
    let t = line.trim_start();
    if t.starts_with("[ExtractAudio]") {
        return Some("extracting_audio");
    }
    if t.starts_with("[EmbedSubtitle]") {
        return Some("embedding_subtitles");
    }
    const POST: &[&str] = &[
        "[Metadata]",
        "[EmbedThumbnail]",
        "[SubtitlesConvertor]",
        "[ThumbnailsConvertor]",
        "[SponsorBlock]",
        "[ModifyChapters]",
        "[SplitChapters]",
        "[VideoRemuxer]",
        "[FixupM4a]",
        "[FixupStretched]",
        "[FixupDuplicateMoov]",
        "[FixupDurationMismatch]",
        "[MoveFiles]",
    ];
    if POST.iter().any(|p| t.starts_with(p)) {
        return Some("postprocessing");
    }
    None
}

fn parse_size_token(token: &str) -> Option<f64> {
    let t = token.trim().trim_end_matches("/s").trim();
    let split = t.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(t.len());
    let (num, unit) = t.split_at(split);
    let value: f64 = num.trim().parse().ok()?;
    let mult = match unit.trim() {
        "" | "B" => 1.0,
        "KiB" => 1024.0,
        "MiB" => 1024.0 * 1024.0,
        "GiB" => 1024.0 * 1024.0 * 1024.0,
        "TiB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        "KB" | "kB" | "K" => 1000.0,
        "MB" | "M" => 1_000_000.0,
        "GB" | "G" => 1_000_000_000.0,
        "TB" | "T" => 1_000_000_000_000.0,
        _ => return None,
    };
    Some(value * mult)
}

/// Parse the default (non-template) yt-dlp download line used for live /
/// size-unknown streams, e.g. `[download]  2.87MiB at  506.63KiB/s (00:00:07)`.
/// Returns (downloaded_bytes, speed_bytes_per_sec).
fn parse_default_download_line(line: &str) -> Option<(f64, f64)> {
    let body = line.split("[download]").nth(1)?.trim();
    if body.contains('%') {
        return None;
    }
    let (size_part, rest) = body.split_once(" at ")?;
    let size = parse_size_token(size_part.trim())?;
    let speed_token = rest.trim().split_whitespace().next()?;
    let speed = parse_size_token(speed_token)?;
    Some((size, speed))
}

async fn find_downloaded_file(output_dir: &Path, url: &str) -> anyhow::Result<PathBuf> {
    let video_id = extract_id_from_url(url).unwrap_or_default();
    let media_extensions: &[&str] = &[
        "mp4", "mkv", "webm", "m4a", "mp3", "ogg", "opus", "flac", "avi", "mov", "ts", "m4v",
        "3gp", "aac", "wav",
    ];
    let now = std::time::SystemTime::now();
    let recency_limit = std::time::Duration::from_secs(1800);

    std::fs::create_dir_all(output_dir)?;
    let read_dir = std::fs::read_dir(output_dir)?;
    let mut candidates: Vec<(PathBuf, std::time::SystemTime, bool)> = Vec::new();

    for entry in read_dir.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }

        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.ends_with(".part") || name.ends_with(".ytdl") || name.starts_with('.') {
            continue;
        }

        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let is_media = media_extensions
            .iter()
            .any(|&e| ext.eq_ignore_ascii_case(e));
        if !is_media {
            continue;
        }

        if let Ok(meta) = entry.metadata() {
            if meta.len() == 0 {
                continue;
            }
            if let Ok(modified) = meta.modified() {
                let is_recent = now.duration_since(modified).unwrap_or_default() < recency_limit;
                let matches_id = !video_id.is_empty() && name.contains(&video_id);

                if matches_id || is_recent {
                    candidates.push((path, modified, matches_id));
                }
            }
        }
    }

    candidates.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.1.cmp(&a.1)));

    if let Some((p, _, _)) = candidates.into_iter().next() {
        return Ok(p);
    }

    let fallback_limit = std::time::Duration::from_secs(120);
    let mut newest: Option<(PathBuf, std::time::SystemTime)> = None;
    if let Ok(entries) = std::fs::read_dir(output_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.ends_with(".part") || name.ends_with(".ytdl") || name.starts_with('.') {
                continue;
            }
            // Round 4 (item 2): the last-resort fallback must ALSO stay
            // media-only. It previously accepted ANY newest file, so a
            // just-rewritten subtitle (.srt, a few KB) became the
            // "downloaded file" — and its size the card's size.
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if !media_extensions
                .iter()
                .any(|&e| ext.eq_ignore_ascii_case(e))
            {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                if meta.len() == 0 {
                    continue;
                }
                if let Ok(modified) = meta.modified() {
                    if now.duration_since(modified).unwrap_or_default() < fallback_limit {
                        if newest.as_ref().map_or(true, |(_, t)| modified > *t) {
                            newest = Some((path, modified));
                        }
                    }
                }
            }
        }
    }

    newest
        .map(|(p, _)| p)
        .ok_or_else(|| anyhow!(
            "Download reported success but no matching file appeared in {:?}. \
             This can happen on Windows with a non-UTF-8 console locale when the title contains non-Latin characters. \
             Try `chcp 65001` in a terminal before launching the app, or update yt-dlp in Settings → Dependencies.",
            output_dir
        ))
}

pub fn parse_formats(json: &serde_json::Value) -> Vec<FormatInfo> {
    let formats = match json.get("formats").and_then(|v| v.as_array()) {
        Some(f) => f,
        None => return Vec::new(),
    };

    let mut result = Vec::new();
    for f in formats {
        let format_id = match f.get("format_id").and_then(|v| v.as_str()) {
            Some(id) => id.to_string(),
            None => continue,
        };

        let ext = f
            .get("ext")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let width = f.get("width").and_then(|v| v.as_u64()).map(|v| v as u32);
        let height = f.get("height").and_then(|v| v.as_u64()).map(|v| v as u32);
        let fps = f.get("fps").and_then(|v| v.as_f64());
        let vcodec = f
            .get("vcodec")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let acodec = f
            .get("acodec")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let filesize = f
            .get("filesize")
            .or_else(|| f.get("filesize_approx"))
            .and_then(|v| v.as_u64());
        let tbr = f.get("tbr").and_then(|v| v.as_f64());
        let format_note = f
            .get("format_note")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let has_video = vcodec.as_deref().map(|v| v != "none").unwrap_or(false);
        let has_audio = acodec.as_deref().map(|v| v != "none").unwrap_or(false);

        if !has_video && !has_audio {
            continue;
        }

        let resolution = match (width, height) {
            (Some(w), Some(h)) if w > 0 && h > 0 => Some(format!("{}x{}", w, h)),
            _ => f
                .get("resolution")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
        };

        result.push(FormatInfo {
            format_id,
            ext,
            resolution,
            width,
            height,
            fps,
            vcodec,
            acodec,
            filesize,
            tbr,
            has_video,
            has_audio,
            format_note,
        });
    }

    result
}

fn extract_id_from_url(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_lowercase();

    if host.contains("youtu.be") {
        let segments: Vec<&str> = parsed.path().split('/').filter(|s| !s.is_empty()).collect();
        return segments.first().map(|s| s.to_string());
    }

    if host.contains("youtube.com") && parsed.path().starts_with("/embed/") {
        let segments: Vec<&str> = parsed.path().split('/').filter(|s| !s.is_empty()).collect();
        return segments.last().map(|s| s.to_string());
    }

    if host.contains("youtube.com") {
        let segments: Vec<&str> = parsed.path().split('/').filter(|s| !s.is_empty()).collect();
        if segments.first() == Some(&"shorts") {
            return segments.get(1).map(|s| s.to_string());
        }
        return parsed
            .query_pairs()
            .find(|(k, _)| k == "v")
            .map(|(_, v)| v.to_string());
    }

    if host.contains("bilibili.com") || host == "b23.tv" {
        for seg in parsed.path().split('/').filter(|s| !s.is_empty()) {
            if (seg.starts_with("BV") && seg.len() >= 10)
                || (seg.starts_with("av") && seg.len() > 2)
            {
                return Some(seg.trim_end_matches('/').to_string());
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn python_version_parsing_and_minimum() {
        assert_eq!(parse_python_version("3.14\n"), Some((3, 14)));
        assert_eq!(parse_python_version("3.9"), Some((3, 9)));
        assert!(parse_python_version("3.9").unwrap() < MIN_PYTHON);
        assert!(parse_python_version("3.10").unwrap() >= MIN_PYTHON);
        assert_eq!(parse_python_version("garbage"), None);
    }

    #[test]
    fn zipapp_is_recognised_by_extension() {
        assert!(is_ytdlp_zipapp(Path::new("/x/bin/yt-dlp.pyz")));
        assert!(!is_ytdlp_zipapp(Path::new("/x/bin/yt-dlp")));
        assert!(!is_ytdlp_zipapp(Path::new("/x/bin/yt-dlp.exe")));
    }

    #[test]
    fn dead_source_is_terminal_but_429_is_not() {
        assert!(is_terminal_ytdlp_error(
            "error: fragment 1 not found, unable to continue"
        ));
        assert!(is_terminal_ytdlp_error(
            "error: the downloaded file is empty"
        ));
        assert!(is_terminal_ytdlp_error(
            "error: [youtube] abc: video unavailable"
        ));
        assert!(is_terminal_ytdlp_error(
            "error: unable to download webpage: http error 404: not found"
        ));
        assert!(!is_terminal_ytdlp_error(
            "error: http error 429: too many requests"
        ));
        assert!(!is_terminal_ytdlp_error(
            "error: requested format is not available"
        ));
        assert!(!is_terminal_ytdlp_error("error: connection reset by peer"));
    }

    #[tokio::test]
    async fn slots_cap_simultaneous_ytdlp_processes() {
        let p1 = acquire_ytdlp_slot("t1").await;
        let p2 = acquire_ytdlp_slot("t2").await;
        let p3 = acquire_ytdlp_slot("t3").await;
        assert_eq!(ytdlp_slots_available(), 0);
        let fourth = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            acquire_ytdlp_slot("t4"),
        )
        .await;
        assert!(fourth.is_err(), "a quarta espera pela vaga");
        drop(p1);
        let boot = hold_boot_slot("download").await;
        assert_eq!(ytdlp_slots_available(), 0);
        release_boot_slot(&boot);
        assert_eq!(ytdlp_slots_available(), 1);
        drop(p2);
        drop(p3);
        assert_eq!(ytdlp_slots_available(), YTDLP_SLOTS);
    }

    #[tokio::test]
    async fn info_slots_are_a_separate_pool_from_download_slots() {
        // Round 3 (D-core): info fetches must not queue behind downloads.
        // The info pool caps at YTDLP_INFO_SLOTS on its own, and holding
        // info permits does not consume download permits.
        use super::{acquire_ytdlp_info_slot, ytdlp_info_slots_available, YTDLP_INFO_SLOTS};
        let held: Vec<_> = {
            let mut v = Vec::new();
            for _ in 0..YTDLP_INFO_SLOTS {
                v.push(acquire_ytdlp_info_slot("info-test").await);
            }
            v
        };
        assert_eq!(ytdlp_info_slots_available(), 0);
        let extra = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            acquire_ytdlp_info_slot("info-test-extra"),
        )
        .await;
        assert!(extra.is_err(), "info além do pool espera pela vaga de info");
        drop(held);
        assert_eq!(ytdlp_info_slots_available(), YTDLP_INFO_SLOTS);
    }

    /// Espera (com teto) até `available()` voltar a `full`. Os testes de
    /// pool global rodam em paralelo com outros testes que usam o mesmo
    /// pool, então a contagem pode demorar um pouco a assentar — mas tem
    /// que assentar: permit que não volta é vazamento.
    #[cfg(test)]
    async fn wait_until_permits_back(available: fn() -> usize, full: usize) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while available() != full {
            assert!(
                std::time::Instant::now() < deadline,
                "permits não voltaram a {full} (ficaram {})",
                available()
            );
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    }

    #[tokio::test]
    async fn background_lane_is_independent_and_permits_return_on_error() {
        // Round 5: a via de fundo tem pool próprio. Esgotar uma via não
        // trava a outra, e um escopo que sai com erro devolve os permits
        // das duas vias.
        use super::{
            acquire_ytdlp_info_slot, acquire_ytdlp_info_slot_bg, ytdlp_bg_info_slots_available,
            ytdlp_info_slots_available, YTDLP_BG_INFO_SLOTS, YTDLP_INFO_SLOTS,
        };

        // Escopo que pega um permit de cada via e sai com erro: ao final,
        // os dois pools voltam ao total.
        async fn failing_scope() -> anyhow::Result<()> {
            let _prio = acquire_ytdlp_info_slot("lane-test-scope").await;
            let _bg = acquire_ytdlp_info_slot_bg("lane-test-scope").await;
            Err(anyhow::anyhow!("falha simulada"))
        }
        assert!(failing_scope().await.is_err());
        wait_until_permits_back(ytdlp_bg_info_slots_available, YTDLP_BG_INFO_SLOTS).await;
        wait_until_permits_back(ytdlp_info_slots_available, YTDLP_INFO_SLOTS).await;

        // Esgota a via de fundo: a prioritária continua andando.
        let mut bg_held = Vec::new();
        for _ in 0..YTDLP_BG_INFO_SLOTS {
            bg_held.push(acquire_ytdlp_info_slot_bg("lane-test-bg").await);
        }
        assert_eq!(ytdlp_bg_info_slots_available(), 0);
        let prio = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            acquire_ytdlp_info_slot("lane-test-prio"),
        )
        .await;
        assert!(
            prio.is_ok(),
            "via prioritária não pode esperar atrás da via de fundo esgotada"
        );
        drop(prio);
        drop(bg_held);
        wait_until_permits_back(ytdlp_bg_info_slots_available, YTDLP_BG_INFO_SLOTS).await;

        // Esgota a prioritária: a de fundo continua andando. Os permits
        // prioritários são pegos um a um com `try_acquire` + retry, sem
        // segurar permit enquanto espera — assim um teste vizinho usando
        // o mesmo pool termina o seu ciclo em vez de travar com este.
        let sem = super::ytdlp_info_slots();
        let mut prio_held = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while prio_held.len() < YTDLP_INFO_SLOTS {
            match sem.clone().try_acquire_owned() {
                Ok(p) => prio_held.push(p),
                Err(_) => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "não consegui esgotar a via prioritária para o teste"
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                }
            }
        }
        let bg = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            acquire_ytdlp_info_slot_bg("lane-test-bg-2"),
        )
        .await;
        assert!(
            bg.is_ok(),
            "via de fundo não pode esperar atrás da via prioritária esgotada"
        );
        drop(bg);
        drop(prio_held);
        wait_until_permits_back(ytdlp_info_slots_available, YTDLP_INFO_SLOTS).await;
        wait_until_permits_back(ytdlp_bg_info_slots_available, YTDLP_BG_INFO_SLOTS).await;
    }

    #[tokio::test]
    async fn waiter_cancellation_frees_the_queue_place() {
        // Round 5: uma espera cancelada (a chamada que a tela abandonou no
        // timeout) não pode ficar na fila segurando a vez dos outros.
        // Pool local de 1 permit para o teste não tocar nos pools globais.
        use super::acquire_slot_from;
        use std::sync::Arc;
        let sem = Arc::new(tokio::sync::Semaphore::new(1));
        let held = acquire_slot_from(sem.clone(), "cancel-test").await;
        let waiter_sem = sem.clone();
        let waiter =
            tokio::spawn(async move { acquire_slot_from(waiter_sem, "cancel-test-waiter").await });
        // Dá tempo de o waiter entrar na fila, depois cancela a espera.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        waiter.abort();
        let _ = waiter.await;
        drop(held);
        let fresh = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            acquire_slot_from(sem.clone(), "cancel-test-fresh"),
        )
        .await;
        assert!(
            fresh.is_ok(),
            "uma aquisição nova tem que completar depois do cancelamento do waiter"
        );
    }

    #[tokio::test]
    async fn still_waiting_reporter_fires_while_pool_is_exhausted() {
        // Round 5: espera longa não fica muda — o repórter de "still
        // waiting" dispara a cada intervalo enquanto não há vaga.
        use super::acquire_slot_from_with_reporter;
        use std::sync::{Arc, Mutex};
        let sem = Arc::new(tokio::sync::Semaphore::new(1));
        let _held = acquire_slot_from_with_reporter(
            sem.clone(),
            "reporter-test",
            std::time::Duration::from_millis(10),
            None,
        )
        .await;
        let reports: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let captured = reports.clone();
        let reporter = move |msg: &str| {
            if let Ok(mut v) = captured.lock() {
                v.push(msg.to_string());
            }
        };
        let waiting = tokio::time::timeout(
            std::time::Duration::from_millis(250),
            acquire_slot_from_with_reporter(
                sem.clone(),
                "reporter-test",
                std::time::Duration::from_millis(20),
                Some(&reporter),
            ),
        )
        .await;
        assert!(waiting.is_err(), "sem vaga, a aquisição continua esperando");
        let msgs = reports.lock().unwrap();
        assert!(
            msgs.iter()
                .any(|m| m.contains("still waiting for a yt-dlp slot (reporter-test)")),
            "o repórter tinha que anunciar a espera ao menos uma vez; veio: {msgs:?}"
        );
    }

    use super::{
        build_download_format_args, build_format_selector, byte_composed_percent,
        fragment_effective_percent, is_subtitle_only_429, parse_fragment_progress,
        parse_planned_formats, parse_stream_info, postprocess_phase, prepare_override_args,
        stream_total_estimate, tuner_host_key, YoutubeExtractorArgs, PROGRESS_TEMPLATE,
    };
    use crate::models::progress::StreamInfo;

    #[test]
    fn xiaohongshu_format_args_use_short_edge_and_keep_explicit_formats() {
        let note = "https://www.xiaohongshu.com/explore/0123456789abcdef01234567";
        assert_eq!(
            build_download_format_args(note, None, Some(2160), "auto", true, "none"),
            ["-f", "bv*+ba[ext=m4a]/bv*+ba/b", "-S", "res:2160"]
        );
        assert_eq!(
            build_download_format_args(note, Some("native-4k"), Some(2160), "auto", false, "none"),
            ["-f", "native-4k/b[height<=2160]/b"]
        );
        assert_eq!(
            build_download_format_args(note, None, Some(2160), "audio", true, "none"),
            ["-f", "ba/b"]
        );
        assert_eq!(
            build_download_format_args(
                "https://example.org/watch",
                None,
                Some(2160),
                "auto",
                false,
                "none"
            ),
            ["-f", "b[height<=2160]/b"]
        );
    }

    #[test]
    fn preferred_video_codec_sorts_youtube_formats_only() {
        let yt = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
        // Round-3 rule: at 1080p the codec term must NOT appear (it acted
        // as a hard wall demoting resolution); only the resolution-first
        // sort is emitted. This assertion replaces the round-2 expectation
        // of `-S vcodec:h264` at 1080p, which encoded the buggy behaviour.
        let args = build_download_format_args(yt, None, Some(1080), "auto", true, "h264");
        assert!(
            args.windows(2).any(|w| w[0] == "-S" && w[1] == "res"),
            "expected -S res in {args:?}"
        );
        assert!(
            !args.iter().any(|a| a.contains("vcodec")),
            "codec term must not appear at 1080p in {args:?}"
        );
        // At 2160p the codec preference survives, but only AFTER `res`.
        let args = build_download_format_args(yt, None, Some(2160), "auto", true, "vp9");
        assert!(
            args.windows(2)
                .any(|w| w[0] == "-S" && w[1] == "res,vcodec:vp9"),
            "expected -S res,vcodec:vp9 in {args:?}"
        );
        // Uncapped ("best") also keeps the codec as a within-quality tiebreak.
        let args = build_download_format_args(yt, None, None, "auto", true, "vp9");
        assert!(
            args.windows(2)
                .any(|w| w[0] == "-S" && w[1] == "res,vcodec:vp9"),
            "expected -S res,vcodec:vp9 in {args:?}"
        );
        // "none" -> no -S at all.
        let args = build_download_format_args(yt, None, Some(1080), "auto", true, "none");
        assert!(!args.iter().any(|a| a == "-S"), "unexpected -S in {args:?}");
        // Explicit format_id -> no codec -S.
        let args = build_download_format_args(yt, Some("137"), Some(1080), "auto", true, "vp9");
        assert!(!args.iter().any(|a| a == "-S"), "unexpected -S in {args:?}");
        // Audio mode -> no codec -S.
        let args = build_download_format_args(yt, None, Some(1080), "audio", true, "av1");
        assert!(!args.iter().any(|a| a == "-S"), "unexpected -S in {args:?}");
        // Non-YouTube URL -> no codec -S.
        let args = build_download_format_args(
            "https://vimeo.com/123456",
            None,
            Some(1080),
            "auto",
            true,
            "vp9",
        );
        assert!(!args.iter().any(|a| a == "-S"), "unexpected -S in {args:?}");
    }

    fn ladder(spec: &[(u32, &str)]) -> Vec<super::FormatChoice> {
        spec.iter()
            .map(|(h, vc)| super::FormatChoice {
                height: *h,
                vcodec: vc.to_string(),
            })
            .collect()
    }

    #[test]
    fn policy_never_lands_on_360p_while_better_exists_in_any_codec() {
        // "Bad Liar" (LmDT2eRe2gA): the VP9 ladder stops at 360p; 720p and
        // 1080p exist only in avc1. The old `-S vcodec:vp9` picked 360p.
        let formats = ladder(&[
            (360, "avc1.64001F"),
            (360, "vp9"),
            (720, "avc1.64001F"),
            (1080, "avc1.640028"),
        ]);
        let picked = super::pick_format_by_policy(&formats, Some(1080), "vp9")
            .expect("a format must be picked");
        assert_eq!(picked.height, 1080);
        assert!(picked.vcodec.starts_with("avc1"), "{picked:?}");
        // Uncapped "best" must also land on 1080 avc1, not 360 vp9: the
        // best height wins first, and no VP9 exists at that height.
        let picked =
            super::pick_format_by_policy(&formats, None, "vp9").expect("a format must be picked");
        assert_eq!(picked.height, 1080);
        assert!(picked.vcodec.starts_with("avc1"), "{picked:?}");
    }

    #[test]
    fn policy_blue_bird_picks_720_avc1_over_360_vp9() {
        // "Blue Bird" (gvP8MxtzyAc): 360 avc1, 360 vp9, 720 avc1.
        let formats = ladder(&[(360, "avc1.64001F"), (360, "vp9"), (720, "avc1.64001F")]);
        for target in [Some(720), None] {
            let picked = super::pick_format_by_policy(&formats, target, "vp9")
                .expect("a format must be picked");
            assert_eq!(picked.height, 720, "target {target:?}");
            assert!(picked.vcodec.starts_with("avc1"), "{picked:?}");
        }
    }

    #[test]
    fn policy_full_vp9_ladder_stays_on_2160_vp9_for_best() {
        // "Aaja Sohniya": full VP9 ladder up to 2160p. At 2K/4K the codec
        // preference is a within-quality tiebreak, so best stays VP9.
        let formats = ladder(&[
            (360, "avc1.64001F"),
            (360, "vp9"),
            (720, "vp09.00.40.08"),
            (1080, "vp09.00.40.08"),
            (1440, "vp09.00.50.08"),
            (2160, "vp09.00.50.08"),
        ]);
        let picked =
            super::pick_format_by_policy(&formats, None, "vp9").expect("a format must be picked");
        assert_eq!(picked.height, 2160);
        assert!(picked.vcodec.starts_with("vp09"), "{picked:?}");
        let picked = super::pick_format_by_policy(&formats, Some(2160), "vp9")
            .expect("a format must be picked");
        assert_eq!(picked.height, 2160);
        assert!(picked.vcodec.starts_with("vp09"), "{picked:?}");
    }

    #[test]
    fn policy_codec_tiebreak_only_within_quality_at_1440_plus() {
        // Same height offered in two codecs at 1440p: preference decides.
        let formats = ladder(&[(1440, "avc1.640028"), (1440, "vp09.00.50.08")]);
        let picked = super::pick_format_by_policy(&formats, Some(1440), "vp9")
            .expect("a format must be picked");
        assert!(picked.vcodec.starts_with("vp09"), "{picked:?}");
        // At 1080p the same ladder shape must ignore the codec preference
        // and take the first-listed (yt-dlp default best) at that height.
        let formats = ladder(&[(1080, "avc1.640028"), (1080, "vp09.00.40.08")]);
        let picked = super::pick_format_by_policy(&formats, Some(1080), "vp9")
            .expect("a format must be picked");
        assert!(picked.vcodec.starts_with("avc1"), "{picked:?}");
    }

    #[test]
    fn pick_subtitle_lang_uses_one_info_json_for_manual_and_auto() {
        // Round 3 (D-core): a escolha da legenda sai do MESMO JSON de
        // info do prefetch — manual casa por prefixo; automatico so
        // entra com include_auto.
        let json = serde_json::json!({
            "subtitles": { "en-US": [{ "ext": "vtt" }], "pt-BR": [{ "ext": "vtt" }] },
            "automatic_captions": { "bn": [{ "ext": "vtt" }] }
        });
        let requested = vec!["en".to_string()];
        assert_eq!(
            super::pick_subtitle_lang(&json, &requested, false),
            Some("en-US".to_string())
        );
        let requested = vec!["bn".to_string()];
        assert_eq!(super::pick_subtitle_lang(&json, &requested, false), None);
        assert_eq!(
            super::pick_subtitle_lang(&json, &requested, true),
            Some("bn".to_string())
        );
    }

    #[test]
    fn video_info_cache_round_trips_by_url_and_flags() {
        // Round 3 (D-core): uma viagem de info serve prefetch e legenda.
        let url = "https://example.test/cache-round-trip";
        let key = super::video_info_cache_key(url, &[]);
        assert!(super::cached_video_info(&key).is_none());
        let json = serde_json::json!({ "id": "cache-round-trip" });
        super::store_video_info(&key, &json);
        assert_eq!(super::cached_video_info(&key), Some(json));
        // Flags diferentes = chave diferente (nunca reutiliza o JSON de
        // outro chamador).
        let other = super::video_info_cache_key(url, &["--cookies".to_string(), "x".to_string()]);
        assert!(super::cached_video_info(&other).is_none());
    }

    #[test]
    fn format_selector_pairs_video_stream_with_audio_when_ffmpeg_available() {
        let sel = build_format_selector(Some("270"), Some(1080), "auto", true);
        assert_eq!(
            sel,
            "270+ba[ext=m4a]/270+ba/270/bv*[height<=1080]+ba[ext=m4a]/bv*[height<=1080]+ba/b[height<=1080]/b"
        );

        let sel_noh = build_format_selector(Some("270"), None, "auto", true);
        assert_eq!(sel_noh, "270+ba[ext=m4a]/270+ba/270");
    }

    #[test]
    fn format_selector_respects_mute_and_audio_modes() {
        let sel_mute = build_format_selector(Some("270"), Some(1080), "mute", true);
        assert_eq!(sel_mute, "270/bv*[height<=1080]/bv*/b");

        let sel_audio = build_format_selector(Some("140"), None, "audio", true);
        assert_eq!(sel_audio, "140/ba/b");
    }

    #[test]
    fn format_selector_without_ffmpeg_uses_combined_streams() {
        let sel = build_format_selector(None, Some(1080), "auto", false);
        assert_eq!(sel, "b[height<=1080]/b");

        let sel_fid = build_format_selector(Some("270"), Some(1080), "auto", false);
        assert_eq!(sel_fid, "270/b[height<=1080]/b");
    }

    #[test]
    fn youtube_args_saem_numa_flag_so() {
        // `--extractor-args youtube:` repetido substitui o anterior no yt-dlp;
        // três flags separadas seriam duas flags perdidas.
        let mut a = YoutubeExtractorArgs {
            player_client: Some("default".into()),
            formats_dashy: true,
            lang: Some("pt".into()),
        };
        assert_eq!(
            a.to_flags(),
            vec![
                "--extractor-args".to_string(),
                "youtube:player_client=default;formats=dashy;lang=pt".to_string()
            ]
        );
        a.set_client_from_flag("youtube:player_client=ios");
        assert_eq!(a.player_client.as_deref(), Some("ios"));
        a.set_client_from_flag("mweb");
        assert_eq!(a.player_client.as_deref(), Some("mweb"));
        a.player_client = None;
        a.formats_dashy = false;
        a.lang = None;
        assert!(a.to_flags().is_empty());
    }

    #[test]
    fn fragment_effective_percent_is_the_fragment_share() {
        // Round 7. Pranto's flight log (2026-12-10): a 2160p VP9 stream
        // with tot:NA, est:~44MB and fsz:5874053 for a ~365MB file.
        // Round 6 divided dl by that bogus fsz and pinned the card at
        // 100% from fragment ~2 of 38. The fragment share is the truth:
        // piece 23 of 38 reads ~60%, never 100 early.
        assert_eq!(
            fragment_effective_percent(Some((23, 38)), Some(200_000_000), None, 100.0),
            23.0 / 38.0 * 100.0
        );
        // First fragment: raw spikes to 100, truth is near zero.
        assert_eq!(
            fragment_effective_percent(Some((0, 36)), Some(712), None, 100.0),
            0.0
        );
        // Last piece still never reads 100 before the stream ends.
        assert_eq!(
            fragment_effective_percent(Some((38, 38)), Some(365_000_000), None, 100.0),
            99.0
        );
        // A real tot: that covers the bytes is byte truth (non-fragment).
        assert_eq!(
            fragment_effective_percent(None, Some(100_000_000), Some(400_000_000), 2.8),
            25.0
        );
        // A tot: already exceeded by dl is bogus — raw percent stands.
        assert_eq!(
            fragment_effective_percent(None, Some(450_000_000), Some(400_000_000), 68.8),
            68.8
        );
        // Non-fragment lines keep the raw percent.
        assert_eq!(
            fragment_effective_percent(None, Some(100), None, 42.0),
            42.0
        );
        // Single-fragment lines keep the raw percent too.
        assert_eq!(
            fragment_effective_percent(Some((0, 1)), Some(100), None, 12.0),
            12.0
        );
    }

    #[test]
    fn stream_total_estimate_never_lies_below_downloaded() {
        // Fragment extrapolation: 200MB at piece 23/38 => ~330MB total.
        assert_eq!(
            stream_total_estimate(Some((23, 38)), Some(200_000_000), None, Some(44_000_000)),
            Some((200_000_000f64 * 38.0 / 23.0) as u64)
        );
        // Real total wins when it covers the bytes.
        assert_eq!(
            stream_total_estimate(None, Some(100), Some(400), Some(44)),
            Some(400)
        );
        // Estimate is floored at downloaded bytes.
        assert_eq!(
            stream_total_estimate(None, Some(500), None, Some(44)),
            Some(500)
        );
        // Nothing known => no total, never an invented one.
        assert_eq!(stream_total_estimate(None, Some(500), None, None), None);
    }

    #[test]
    fn bv_ba_percent_composed_by_bytes_not_halves() {
        // Single format: its own percent.
        assert_eq!(byte_composed_percent(0, 60, Some(100), 1, 60.0), Some(60.0));
        // Video 300MB done, audio 10MB of ~20MB: (300+10)/(300+20).
        let p = byte_composed_percent(300_000_000, 10_000_000, Some(20_000_000), 2, 50.0).unwrap();
        assert!((p - 96.875).abs() < 0.01, "{p}");
        // Not the old 50/50 phase split (which read 75 here).
        assert!(p > 90.0);
        // Unknown current total: no percent, counts only.
        assert_eq!(byte_composed_percent(300, 10, None, 2, 50.0), None);
    }

    #[test]
    fn subtitle_only_429_detection() {
        assert!(is_subtitle_only_429(
            "WARNING: Unable to download subtitles for 'en': HTTP Error 429: Too Many Requests"
        ));
        assert!(!is_subtitle_only_429(
            "ERROR: Unable to download video data: HTTP Error 429"
        ));
        assert!(!is_subtitle_only_429("all good"));
    }

    #[test]
    fn template_de_progresso_traz_o_formato_e_o_fragmento() {
        let line = "download:  42.0%|eta:12|spd:4500000.0|dl:1000|tot:2000|est:NA|fi:12|fc:25|el:3.5|fid:299|h:1080|w:1920|fps:60.0|vc:avc1.64002a|ac:none|ext:mp4|fsz:257619653|note:1080p60";
        let s = parse_stream_info(line).expect("stream");
        assert_eq!(s.format_id, "299");
        assert_eq!(s.height, Some(1080));
        assert_eq!(s.fps, Some(60.0));
        assert_eq!(s.short_vcodec().as_deref(), Some("avc1"));
        assert!(s.has_video() && !s.has_audio());
        assert_eq!(s.filesize, Some(257_619_653));
        assert_eq!(parse_fragment_progress(line), Some((12, 25)));
        assert_eq!(super::parse_progress_line(line), Some(42.0));
        assert_eq!(super::parse_speed_line(line), Some(4_500_000.0));
        // O template real precisa conter cada chave que o parser procura.
        for key in [
            "fi:", "fc:", "fid:", "h:", "vc:", "ac:", "ext:", "fsz:", "note:",
        ] {
            assert!(PROGRESS_TEMPLATE.contains(&format!("|{key}")), "{key}");
        }
    }

    #[test]
    fn linha_real_do_yt_dlp_vem_sem_o_prefixo_download() {
        // Saída real do yt-dlp 2026.08.30: o `download:` do template é
        // consumido como tipo e a linha começa pelo percentual.
        let line = "  0.5%|eta:NA|spd:5144.701683851067|dl:1024|tot:NA|est:223779.0|fi:0|fc:1|el:0|fid:395|h:240|w:320|fps:15|vc:av01.0.00M.08.0.110.05.01.06.0|ac:none|ext:mp4|fsz:223779|note:240p";
        assert_eq!(super::parse_progress_line(line), Some(0.5));
        assert_eq!(super::parse_speed_line(line), Some(5144.701683851067));
        assert_eq!(super::parse_downloaded_bytes_line(line), Some(1024));
        assert_eq!(super::parse_total_bytes_line(line), Some(223779));
        assert_eq!(parse_fragment_progress(line), Some((0, 1)));
        let s = parse_stream_info(line).unwrap();
        assert_eq!(s.format_id, "395");
        assert_eq!(s.short_vcodec().as_deref(), Some("av01"));
        assert_eq!(s.format_note.as_deref(), Some("240p"));
        let audio = "100.0%|eta:NA|spd:2748686.0|dl:309288|tot:309288|est:NA|fi:NA|fc:NA|el:0.11|fid:140|h:NA|w:NA|fps:NA|vc:none|ac:mp4a.40.2|ext:m4a|fsz:309288|note:medium";
        let a = parse_stream_info(audio).unwrap();
        assert!(!a.has_video() && a.has_audio());
        assert_eq!(a.height, None);
        assert_eq!(parse_fragment_progress(audio), None);
    }

    #[test]
    fn linha_sem_formato_nao_vira_stream() {
        assert!(
            parse_stream_info("download:  1.0%|eta:NA|spd:NA|dl:0|tot:NA|est:NA|fi:NA|fc:NA")
                .is_none()
        );
        assert_eq!(parse_fragment_progress("download: 1%|fi:NA|fc:NA"), None);
        assert_eq!(parse_fragment_progress("download: 1%|fi:0|fc:0"), None);
    }

    #[test]
    fn plano_de_formatos_e_fases_de_pos() {
        assert_eq!(
            parse_planned_formats("[info] abc: Downloading 2 format(s): 299+140"),
            Some(vec!["299".to_string(), "140".to_string()])
        );
        assert_eq!(
            parse_planned_formats("[info] abc: Downloading 1 format(s): 18"),
            Some(vec!["18".to_string()])
        );
        assert_eq!(parse_planned_formats("[download] Destination: x.mp4"), None);
        assert_eq!(
            postprocess_phase("[Metadata] Adding metadata to \"x.mp4\""),
            Some("postprocessing")
        );
        assert_eq!(
            postprocess_phase("[ExtractAudio] Destination: x.m4a"),
            Some("extracting_audio")
        );
        assert_eq!(
            postprocess_phase("[EmbedSubtitle] Embedding subtitles"),
            Some("embedding_subtitles")
        );
        assert_eq!(
            postprocess_phase("[Merger] Merging formats into \"x.mp4\""),
            None
        );
        assert_eq!(postprocess_phase("[download]  10%"), None);
    }

    #[test]
    fn comando_editado_recebe_so_a_instrumentacao_que_falta() {
        let out = std::path::Path::new("/tmp/out");
        let url = "https://www.youtube.com/watch?v=abc";
        let argv: Vec<String> = ["yt-dlp", "-f", "18", "--newline", url]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let args = prepare_override_args(argv, url, out);
        assert_eq!(args[0], "-f", "o nome do programa sai");
        assert_eq!(args.iter().filter(|a| *a == "--newline").count(), 1);
        assert!(args.contains(&"--progress".to_string()));
        assert!(args.contains(&"--no-quiet".to_string()));
        assert!(args.contains(&PROGRESS_TEMPLATE.to_string()));
        assert!(args
            .iter()
            .any(|a| a.starts_with("after_move:LIBREGET_FILEPATH")));
        assert!(args.contains(&"-o".to_string()), "sem -o, recebe o padrão");
        assert_eq!(
            args.iter().filter(|a| *a == url).count(),
            1,
            "URL fica uma vez, no lugar do usuário"
        );
        // Com -P próprio, não recebe -o.
        let argv2: Vec<String> = ["-P", "/x", "--output=%(id)s.%(ext)s"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let args2 = prepare_override_args(argv2, url, out);
        assert!(!args2.contains(&"-o".to_string()));
        assert_eq!(
            args2.last().map(String::as_str),
            Some(url),
            "URL entra no fim quando falta"
        );
    }

    #[test]
    fn so_baixa_yt_dlp_quando_a_release_e_mais_nova() {
        use super::newer_release_available as newer;
        // nightly local mais novo que o stable publicado: nunca rebaixar
        assert!(!newer(Some((2026, 8, 30)), Some((2026, 8, 19))));
        assert!(
            !newer(Some((2026, 8, 19)), Some((2026, 8, 19))),
            "mesma versão não re-baixa"
        );
        assert!(newer(Some((2026, 8, 19)), Some((2026, 9, 2))));
        // sem informação, não mexe
        assert!(!newer(None, Some((2026, 9, 2))));
        assert!(!newer(Some((2026, 8, 19)), None));
        assert_eq!(
            super::parse_ytdlp_version("2026.09.04.232832"),
            Some((2026, 9, 4))
        );
    }

    #[test]
    fn host_do_tuner_junta_as_variantes_do_youtube() {
        assert_eq!(
            tuner_host_key("https://www.youtube.com/watch?v=x"),
            "youtube"
        );
        assert_eq!(tuner_host_key("https://youtu.be/x"), "youtube");
        assert_eq!(
            tuner_host_key("https://rr1---sn-x.googlevideo.com/videoplayback"),
            "youtube"
        );
        assert_eq!(tuner_host_key("https://www.vimeo.com/1"), "vimeo.com");
        assert_eq!(tuner_host_key("nope"), "unknown");
    }

    use super::*;

    #[test]
    fn playlist_dump_uses_top_level_url() {
        let dump = r#"{"id":"abc","title":"Video A","url":"https://example.com/video/abc","playlist_title":"My List"}"#;
        let (title, entries) = parse_playlist_dump(dump, "https://example.com/playlist/1");
        assert_eq!(title, "My List");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].url, "https://example.com/video/abc");
    }

    #[test]
    fn playlist_dump_falls_back_to_webpage_url() {
        // Bilibili cheese season entries are full info dicts with webpage_url
        // but no top-level "url" (issue #157).
        let dump = r#"{"id":"12345","title":"Lesson 1","webpage_url":"https://www.bilibili.com/cheese/play/ep12345","extractor_key":"BiliBiliCheese"}"#;
        let (_, entries) = parse_playlist_dump(dump, "https://www.bilibili.com/cheese/play/ss999");
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].url,
            "https://www.bilibili.com/cheese/play/ep12345"
        );
    }

    #[test]
    fn playlist_dump_fabricates_youtube_url_only_for_youtube_entries() {
        let dump = r#"{"id":"dQw4w9WgXcQ","title":"YT Video","ie_key":"Youtube"}"#;
        let (_, entries) = parse_playlist_dump(dump, "https://example.com/playlist");
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].url,
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        );
    }

    #[test]
    fn playlist_dump_fabricates_youtube_url_for_youtube_source() {
        let dump = r#"{"id":"dQw4w9WgXcQ","title":"YT Video"}"#;
        let (_, entries) = parse_playlist_dump(dump, "https://www.youtube.com/playlist?list=PL123");
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].url,
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        );
    }

    #[test]
    fn playlist_dump_skips_non_youtube_entry_without_url() {
        let dump = r#"{"id":"12345","title":"Lesson 1","extractor_key":"BiliBiliCheese"}"#;
        let (_, entries) = parse_playlist_dump(dump, "https://www.bilibili.com/cheese/play/ss999");
        assert!(entries.is_empty());
    }

    #[test]
    fn parse_progress_download_prefix() {
        assert_eq!(parse_progress_line("download:  45.2%"), Some(45.2));
    }

    #[test]
    fn parse_progress_100_percent() {
        assert_eq!(parse_progress_line("download:100.0%"), Some(100.0));
    }

    #[test]
    fn parse_progress_bare_percent() {
        assert_eq!(parse_progress_line("  92.5%"), Some(92.5));
    }

    #[test]
    fn parse_progress_integer() {
        assert_eq!(parse_progress_line("download:100%"), Some(100.0));
    }

    #[test]
    fn sha256sums_parsing() {
        let sums = "abc  not-ours\n\
e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  yt-dlp.exe\n\
1111111111111111111111111111111111111111111111111111111111111111  yt-dlp_macos\n";
        assert_eq!(
            integrity::parse_sha256sums(sums, "yt-dlp.exe").as_deref(),
            Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
        assert_eq!(
            integrity::parse_sha256sums(sums, "yt-dlp_macos").as_deref(),
            Some("1111111111111111111111111111111111111111111111111111111111111111")
        );
        assert_eq!(integrity::parse_sha256sums(sums, "yt-dlp_missing"), None);
        assert_eq!(integrity::parse_sha256sums("garbage line", "yt-dlp"), None);
    }

    #[test]
    fn sha256_hex_known_vector() {
        // SHA-256 of the empty input.
        assert_eq!(
            integrity::sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn ytdlp_release_base_per_channel() {
        assert!(ytdlp_release_base(YtdlpChannel::Stable).contains("yt-dlp/yt-dlp/releases"));
        assert!(ytdlp_release_base(YtdlpChannel::Nightly).contains("yt-dlp-nightly-builds"));
    }

    #[test]
    fn archive_prefix_youtube_only() {
        assert_eq!(
            archive_extractor_prefix("https://www.youtube.com/@chan/videos"),
            Some("youtube")
        );
        assert_eq!(
            archive_extractor_prefix("https://youtu.be/abc"),
            Some("youtube")
        );
        assert_eq!(
            archive_extractor_prefix("https://space.bilibili.com/123"),
            None
        );
        assert_eq!(archive_extractor_prefix("not a url"), None);
    }

    #[test]
    fn parse_speed_from_template() {
        let line = "download:  45.2%|eta:30|spd:1572864.0|dl:5242880|tot:11534336|est:NA";
        assert_eq!(parse_speed_line(line), Some(1572864.0));
        assert_eq!(parse_downloaded_bytes_line(line), Some(5242880));
        assert_eq!(parse_total_bytes_line(line), Some(11534336));
        assert_eq!(parse_eta_line(line), Some(30));
    }

    #[test]
    fn parse_total_falls_back_to_estimate() {
        let line = "download:  10.0%|eta:NA|spd:NA|dl:1000|tot:NA|est:9999.0";
        assert_eq!(parse_total_bytes_line(line), Some(9999));
        assert_eq!(parse_speed_line(line), None);
    }

    #[test]
    fn live_template_line_has_no_numeric_percent() {
        let line = "download:  N/A%|eta:NA|spd:518542.0|dl:3010560|tot:NA|est:NA";
        assert_eq!(parse_progress_line(line), None);
        assert_eq!(parse_downloaded_bytes_line(line), Some(3010560));
        assert_eq!(parse_speed_line(line), Some(518542.0));
    }

    #[test]
    fn parse_size_token_units() {
        assert_eq!(parse_size_token("1B"), Some(1.0));
        assert_eq!(parse_size_token("2KiB"), Some(2048.0));
        assert_eq!(parse_size_token("2.87MiB"), Some(2.87 * 1024.0 * 1024.0));
        assert_eq!(parse_size_token("506.63KiB/s"), Some(506.63 * 1024.0));
        assert_eq!(parse_size_token("garbage"), None);
    }

    #[test]
    fn parse_default_live_download_line() {
        let line = "[download]    2.87MiB at  506.63KiB/s (00:00:07) (frag 91/2097)";
        let (dl, spd) = parse_default_download_line(line).unwrap();
        assert!((dl - 2.87 * 1024.0 * 1024.0).abs() < 1.0);
        assert!((spd - 506.63 * 1024.0).abs() < 1.0);
    }

    #[test]
    fn parse_default_download_line_ignores_percent_and_destination() {
        assert_eq!(
            parse_default_download_line("[download]  45.2% of 10.00MiB at 1.00MiB/s"),
            None
        );
        assert_eq!(
            parse_default_download_line("[download] Destination: video.mp4"),
            None
        );
    }

    #[test]
    fn parse_progress_with_eta_field() {
        assert_eq!(parse_progress_line("download:  45.2%|eta:30"), Some(45.2));
    }

    #[test]
    fn parse_eta_extracts_seconds() {
        assert_eq!(parse_eta_line("download:  45.2%|eta:30"), Some(30));
    }

    #[test]
    fn parse_eta_na_returns_none() {
        assert_eq!(parse_eta_line("download:  45.2%|eta:NA"), None);
    }

    #[test]
    fn parse_eta_missing_returns_none() {
        assert_eq!(parse_eta_line("download:  45.2%"), None);
    }

    #[test]
    fn parse_eta_no_prefix_returns_none() {
        assert_eq!(parse_eta_line("  45.2%|eta:30"), None);
    }

    #[test]
    fn parse_progress_garbage_returns_none() {
        assert_eq!(parse_progress_line("[info] Writing video subtitles"), None);
    }

    #[test]
    fn parse_progress_aria2c_summary() {
        assert_eq!(
            parse_progress_line("[#1ce85c 35MiB/68MiB(50%) CN:8 DL:1.5MiB ETA:21s]"),
            Some(50.0)
        );
    }

    #[test]
    fn parse_progress_aria2c_decimal() {
        assert_eq!(
            parse_progress_line("[#abc 100MiB/200MiB(50.5%) CN:5 DL:2MiB]"),
            Some(50.5)
        );
    }

    #[test]
    fn parse_progress_aria2c_no_paren_returns_none() {
        assert_eq!(parse_progress_line("[#abc NOTICE]"), None);
    }

    #[test]
    fn parse_progress_empty_returns_none() {
        assert_eq!(parse_progress_line(""), None);
    }

    #[test]
    fn parse_destination_standard() {
        assert_eq!(
            parse_destination_line("[download] Destination: /tmp/video.mp4"),
            Some("/tmp/video.mp4".to_string())
        );
    }

    #[test]
    fn parse_destination_merger() {
        assert_eq!(
            parse_destination_line("[Merger] Merging formats into \"/tmp/video.mp4\""),
            Some("/tmp/video.mp4".to_string())
        );
    }

    #[test]
    fn parse_destination_no_match() {
        assert_eq!(parse_destination_line("[download] 100% of 50.0MiB"), None);
    }

    #[test]
    fn parse_destination_empty_path_returns_none() {
        assert_eq!(parse_destination_line("[download] Destination:"), None);
    }

    #[test]
    fn is_youtube_url_standard() {
        assert!(is_youtube_url(
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        ));
    }

    #[test]
    fn is_youtube_url_short() {
        assert!(is_youtube_url("https://youtu.be/dQw4w9WgXcQ"));
    }

    #[test]
    fn is_youtube_url_case_insensitive() {
        assert!(is_youtube_url("https://www.YouTube.com/watch?v=test"));
    }

    #[test]
    fn is_youtube_url_other_site() {
        assert!(!is_youtube_url("https://vimeo.com/123456"));
    }

    #[test]
    fn sanitize_strips_query_params() {
        let input = "Error downloading https://example.com/video?token=secret&key=123 failed";
        let result = sanitize_log_line(input);
        assert_eq!(result, "Error downloading https://example.com/video failed");
    }

    #[test]
    fn sanitize_preserves_url_without_query() {
        let input = "Error downloading https://example.com/video failed";
        let result = sanitize_log_line(input);
        assert_eq!(result, input);
    }

    #[test]
    fn sanitize_multiple_urls() {
        let input = "from https://a.com/x?s=1 to https://b.com/y?t=2 done";
        let result = sanitize_log_line(input);
        assert_eq!(result, "from https://a.com/x to https://b.com/y done");
    }

    #[test]
    fn sanitize_no_urls() {
        let input = "plain error message";
        let result = sanitize_log_line(input);
        assert_eq!(result, input);
    }

    #[test]
    fn extract_id_youtube_standard() {
        assert_eq!(
            extract_id_from_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ"),
            Some("dQw4w9WgXcQ".to_string())
        );
    }

    #[test]
    fn extract_id_youtu_be() {
        assert_eq!(
            extract_id_from_url("https://youtu.be/dQw4w9WgXcQ"),
            Some("dQw4w9WgXcQ".to_string())
        );
    }

    #[test]
    fn extract_id_youtube_embed() {
        assert_eq!(
            extract_id_from_url("https://www.youtube.com/embed/dQw4w9WgXcQ"),
            Some("dQw4w9WgXcQ".to_string())
        );
    }

    #[test]
    fn extract_id_shorts() {
        assert_eq!(
            extract_id_from_url("https://www.youtube.com/shorts/abc123"),
            Some("abc123".to_string())
        );
    }

    #[test]
    fn extract_id_non_youtube() {
        assert_eq!(extract_id_from_url("https://vimeo.com/123456"), None);
    }

    #[test]
    fn translate_error_429() {
        let err = translate_ytdlp_error("HTTP Error 429: Too Many Requests");
        assert!(err.to_string().contains("429"));
    }

    #[test]
    fn translate_error_403() {
        let err = translate_ytdlp_error("HTTP Error 403: Forbidden");
        assert!(err.to_string().contains("403"));
    }

    #[test]
    fn translate_error_nsig() {
        let err = translate_ytdlp_error("nsig extraction failed");
        assert!(err.to_string().contains("extraction"));
    }

    #[test]
    fn translate_error_unavailable() {
        let err = translate_ytdlp_error("Video unavailable");
        assert!(err.to_string().contains("unavailable"));
    }

    #[test]
    fn translate_error_requested_format() {
        let err = translate_ytdlp_error(
            "ERROR: Requested format is not available. Use --list-formats for a list of available formats",
        );
        assert!(err.to_string().contains("Requested format"), "Got: {}", err);
        assert!(
            !err.to_string().contains("Video unavailable"),
            "Should not contain 'Video unavailable', got: {}",
            err
        );
    }

    #[test]
    fn translate_error_private() {
        let err = translate_ytdlp_error("This is a private video");
        assert!(err.to_string().contains("private"));
    }

    #[test]
    fn translate_error_timeout() {
        let err = translate_ytdlp_error("Connection timed out");
        assert!(err.to_string().contains("timed out"));
    }

    #[test]
    fn translate_error_unknown_falls_through() {
        let err = translate_ytdlp_error("ERROR: some unknown thing happened");
        assert!(err.to_string().contains("yt-dlp"));
    }

    #[test]
    fn parse_formats_empty_json() {
        let json = serde_json::json!({});
        assert!(parse_formats(&json).is_empty());
    }

    #[test]
    fn parse_formats_extracts_fields() {
        let json = serde_json::json!({
            "formats": [
                {
                    "format_id": "22",
                    "ext": "mp4",
                    "width": 1280,
                    "height": 720,
                    "fps": 30.0,
                    "vcodec": "avc1.64001F",
                    "acodec": "mp4a.40.2",
                    "filesize": 50_000_000u64,
                    "tbr": 2500.0,
                    "format_note": "720p"
                }
            ]
        });
        let formats = parse_formats(&json);
        assert_eq!(formats.len(), 1);
        assert_eq!(formats[0].format_id, "22");
        assert_eq!(formats[0].height, Some(720));
        assert!(formats[0].has_video);
        assert!(formats[0].has_audio);
        assert_eq!(formats[0].resolution, Some("1280x720".to_string()));
    }

    #[test]
    fn parse_formats_video_only() {
        let json = serde_json::json!({
            "formats": [
                {
                    "format_id": "137",
                    "ext": "mp4",
                    "width": 1920,
                    "height": 1080,
                    "vcodec": "avc1.640028",
                    "acodec": "none"
                }
            ]
        });
        let formats = parse_formats(&json);
        assert_eq!(formats.len(), 1);
        assert!(formats[0].has_video);
        assert!(!formats[0].has_audio);
    }

    // --- Regressao de seguranca: CVE-2026-50574 (aria2c + manifesto) ---

    #[test]
    fn aria2c_nunca_recebe_manifesto_fragmentado() {
        let args = aria2c_downloader_args("/opt/bin/aria2c", 8, None);
        let downloader = &args[1];
        assert!(downloader.starts_with("http,ftp:"), "{downloader}");
        for proto in ["m3u8", "m3u8_native", "m3u8_frag_urls", "dash_frag_urls"] {
            assert!(
                !downloader.contains(proto),
                "protocolo {proto} nao pode ir ao aria2c"
            );
        }
        assert_eq!(downloader, "http,ftp:/opt/bin/aria2c");
        // A chave de --downloader-args e o NOME do downloader, nao o protocolo.
        assert!(args[3].starts_with("aria2c:"), "{}", args[3]);
    }

    #[test]
    fn aria2c_downloader_args_rejeita_proxy_com_espaco() {
        let limpo = aria2c_downloader_args("/bin/aria2c", 2, Some("http://127.0.0.1:8080"));
        assert!(
            limpo[3].ends_with("--all-proxy=http://127.0.0.1:8080"),
            "{}",
            limpo[3]
        );
        let sujo = aria2c_downloader_args("/bin/aria2c", 2, Some("http://h:1 --seed-ratio=0"));
        assert!(!sujo[3].contains("--all-proxy"), "{}", sujo[3]);
        assert!(!sujo[3].contains("--seed-ratio"));
    }

    #[test]
    fn aria2c_nunca_zera_conexoes() {
        let args = aria2c_downloader_args("/bin/aria2c", 0, None);
        assert!(
            args[3].contains("-x 1") && args[3].contains("-j 1"),
            "{}",
            args[3]
        );
    }

    // --- Piso de versao do yt-dlp ---

    #[test]
    fn parse_ytdlp_version_le_os_formatos_reais() {
        assert_eq!(parse_ytdlp_version("2026.06.09"), Some((2026, 6, 9)));
        assert_eq!(
            parse_ytdlp_version("2025.12.31.232815"),
            Some((2025, 12, 31))
        );
        assert_eq!(
            parse_ytdlp_version("2026.06.10.232815-nightly"),
            Some((2026, 6, 10))
        );
        for lixo in ["", "unknown", "1.2", "2026.13.01", "2026.06.99"] {
            assert_eq!(parse_ytdlp_version(lixo), None, "aceitou {lixo:?}");
        }
    }

    #[test]
    fn piso_de_versao_cobre_as_cves_de_2026_06_09() {
        assert_eq!(ytdlp_version_is_supported("2026.06.09"), Some(true));
        assert_eq!(ytdlp_version_is_supported("2026.07.04"), Some(true));
        assert_eq!(ytdlp_version_is_supported("2026.06.08"), Some(false));
        // Versao ilegivel nao pode ser reportada como desatualizada.
        assert_eq!(ytdlp_version_is_supported("sei la"), None);
    }

    // --- B41: cascata de client acionada por SABR ---

    /// stderr real do yt-dlp quando o cliente `web` devolve formato SABR-only.
    const SABR_STDERR: &str = "WARNING: [youtube] abc123: Some web client https formats have been \
skipped as they are missing a url. YouTube is forcing SABR streaming for this client. \
See  https://github.com/yt-dlp/yt-dlp/issues/12482  for more details\n\
ERROR: [youtube] abc123: Requested format is not available";

    #[test]
    fn sabr_no_stderr_dispara_a_cascata_na_ordem() {
        let lower = SABR_STDERR.to_lowercase();
        assert_eq!(
            sabr_fallback_client(&lower, 0).as_deref(),
            Some("youtube:player_client=tv_downgraded")
        );
        assert_eq!(
            sabr_fallback_client(&lower, 1).as_deref(),
            Some("youtube:player_client=ios")
        );
        assert_eq!(
            sabr_fallback_client(&lower, 2).as_deref(),
            Some("youtube:player_client=android")
        );
        assert_eq!(
            sabr_fallback_client(&lower, 3).as_deref(),
            Some("youtube:player_client=web_safari")
        );
    }

    #[test]
    fn cascata_esgotada_devolve_none_em_vez_de_repetir() {
        let lower = SABR_STDERR.to_lowercase();
        assert_eq!(sabr_fallback_client(&lower, 4), None);
        assert_eq!(sabr_fallback_client(&lower, 99), None);
    }

    #[test]
    fn erro_que_nao_e_sabr_nao_troca_de_client() {
        // Regressao: trocar de client em qualquer falha mascararia a causa real
        // e gastaria as tentativas de retry a toa.
        for stderr in [
            "error: [youtube] abc: video unavailable",
            "error: http error 429: too many requests",
            "error: [youtube] abc: nsig extraction failed",
            "error: unable to download webpage: timed out",
            "",
        ] {
            assert_eq!(
                sabr_fallback_client(stderr, 0),
                None,
                "trocou de client sem SABR: {stderr:?}"
            );
        }
    }

    #[test]
    fn a_cascata_nao_contem_o_client_que_causa_o_problema() {
        // `web` e `default` sao justamente os que devolvem SABR-only.
        assert!(!SABR_CLIENT_CASCADE.contains(&"web"));
        assert!(!SABR_CLIENT_CASCADE.contains(&"default"));
        assert_eq!(SABR_CLIENT_CASCADE.len(), 4);
    }

    #[test]
    fn sem_variavel_nao_ha_provedor_de_pot_token() {
        let restore_libreget = std::env::var("LIBREGET_POT_PROVIDER_URL").ok();

        std::env::remove_var("LIBREGET_POT_PROVIDER_URL");
        assert_eq!(pot_provider_base_url(), None, "sem env nao ha provedor");

        std::env::set_var("LIBREGET_POT_PROVIDER_URL", "   ");
        assert_eq!(
            pot_provider_base_url(),
            None,
            "espaco em branco viraria argumento quebrado no yt-dlp"
        );

        std::env::set_var("LIBREGET_POT_PROVIDER_URL", "localhost:4416/");
        assert_eq!(
            pot_provider_base_url(),
            Some("http://localhost:4416".to_string()),
            "o que o usuario digita tem que virar URL valida"
        );

        match restore_libreget {
            Some(v) => std::env::set_var("LIBREGET_POT_PROVIDER_URL", v),
            None => std::env::remove_var("LIBREGET_POT_PROVIDER_URL"),
        }
    }

    #[tokio::test]
    async fn provedor_morto_nao_gera_argumento() {
        // A porta 1 nao tem nada escutando. E exatamente o caso que o modulo
        // avisa ser pior que nao ter provedor: apontar o yt-dlp para um
        // endereco morto custa o timeout em todo download seguinte.
        let health = probe_pot_provider("http://127.0.0.1:1").await;
        assert!(
            !health.is_usable(),
            "endereco morto nao pode ser considerado utilizavel"
        );
        assert!(
            super::super::pot_provider::extractor_args(&health, "http://127.0.0.1:1").is_empty(),
            "provedor inalcancavel nao pode virar --extractor-args"
        );
    }

    #[test]
    fn extra_flags_merge_global_and_appear_after_youtube_extractor_args() {
        let merged = merge_extra_flags(
            &[
                "--js-runtimes".to_string(),
                "node:C:\\node.exe".to_string(),
                "--extractor-args".to_string(),
                "youtube:player_client=web_safari".to_string(),
            ],
            &["--no-overwrites".to_string()],
        );
        assert_eq!(
            merged,
            vec![
                "--js-runtimes".to_string(),
                "node:C:\\node.exe".to_string(),
                "--extractor-args".to_string(),
                "youtube:player_client=web_safari".to_string(),
                "--no-overwrites".to_string(),
            ]
        );

        let base_args = vec![
            "--ignore-config".to_string(),
            "-f".to_string(),
            "bv*+ba/b".to_string(),
        ];
        let yt_args = YoutubeExtractorArgs {
            player_client: Some("default".to_string()),
            formats_dashy: true,
            lang: None,
        };
        let url = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
        let attempt_args = build_attempt_args(
            &base_args,
            true,
            &yt_args,
            &[],
            None,
            None,
            &[],
            &merged,
            url,
        );

        let default_idx = attempt_args
            .iter()
            .position(|a| a == "youtube:player_client=default;formats=dashy")
            .expect("built-in youtube extractor args present");
        let user_idx = attempt_args
            .iter()
            .position(|a| a == "youtube:player_client=web_safari")
            .expect("user extractor args present");
        assert!(
            user_idx > default_idx,
            "user extra_flags must come AFTER built-in yt_args so user --extractor-args wins"
        );
        assert_eq!(attempt_args.last().map(String::as_str), Some(url));
    }

    #[test]
    fn youtube_reload_error_and_360p_degradation_are_detected() {
        let reload_err = "warning: [youtube] dqw4w9wgxcq: youtube is forcing sabr streaming\nerror: [youtube] dqw4w9wgxcq: the page needs to be reloaded.";
        assert!(should_retry_info_fetch(reload_err));
        assert!(is_youtube_reload_error(reload_err));
        assert_eq!(
            sabr_fallback_client(reload_err, 0).as_deref(),
            Some("youtube:player_client=web_safari"),
            "reload error must select web_safari on attempt 0 even when SABR warning is present"
        );
        assert_eq!(
            sabr_fallback_client(reload_err, 1),
            None,
            "reload error on attempt >= 1 must return None so download_video falls back to cookie-less retry"
        );
        assert!(!is_youtube_reload_error("error: video unavailable"));

        let mut sample_args = vec![
            "-f".to_string(),
            "bv*+ba/b".to_string(),
            "--cookies".to_string(),
            "C:\\cookies.txt".to_string(),
            "--no-playlist".to_string(),
        ];
        strip_cookies_from_base_args(&mut sample_args);
        assert!(!sample_args.contains(&"--cookies".to_string()));
        assert!(!sample_args.contains(&"C:\\cookies.txt".to_string()));

        let only_360p = serde_json::json!({
            "formats": [
                {
                    "format_id": "18",
                    "ext": "mp4",
                    "width": 640,
                    "height": 360,
                    "vcodec": "avc1.42001E",
                    "acodec": "mp4a.40.2"
                },
                {
                    "format_id": "140",
                    "ext": "m4a",
                    "vcodec": "none",
                    "acodec": "mp4a.40.2"
                }
            ]
        });
        assert!(is_degraded_youtube_360p(&parse_formats(&only_360p)));

        let with_1080p = serde_json::json!({
            "formats": [
                {
                    "format_id": "18",
                    "ext": "mp4",
                    "width": 640,
                    "height": 360,
                    "vcodec": "avc1.42001E",
                    "acodec": "mp4a.40.2"
                },
                {
                    "format_id": "399",
                    "ext": "mp4",
                    "width": 1920,
                    "height": 1080,
                    "vcodec": "av01.0.08M.08",
                    "acodec": "none"
                }
            ]
        });
        assert!(!is_degraded_youtube_360p(&parse_formats(&with_1080p)));
    }

    #[test]
    fn windows_js_runtime_candidates_include_localappdata_nodejs_and_user_tools() {
        let candidates = windows_js_runtime_candidates(
            Some(r"C:\Users\alice\AppData\Local"),
            Some(r"C:\Users\alice"),
        );
        assert!(
            candidates.iter().any(|(rt, p)| *rt == "node"
                && p == &PathBuf::from(r"C:\Users\alice\AppData\Local\Programs\nodejs\node.exe")),
            "must include %LOCALAPPDATA%\\Programs\\nodejs\\node.exe: {:?}",
            candidates
        );
        assert!(
            candidates.iter().any(|(rt, p)| *rt == "node"
                && p == &PathBuf::from(r"C:\Users\alice\AppData\Roaming\nvm\node.exe")),
            "must include %USERPROFILE%\\AppData\\Roaming\\nvm\\node.exe"
        );
        assert!(
            candidates.iter().any(|(rt, p)| *rt == "deno"
                && p == &PathBuf::from(r"C:\Users\alice\.deno\bin\deno.exe")),
            "must include %USERPROFILE%\\.deno\\bin\\deno.exe"
        );
        assert!(
            candidates
                .iter()
                .any(|(rt, p)| *rt == "bun"
                    && p == &PathBuf::from(r"C:\Users\alice\.bun\bin\bun.exe")),
            "must include %USERPROFILE%\\.bun\\bin\\bun.exe"
        );
        assert!(
            candidates
                .iter()
                .any(|(rt, p)| *rt == "node"
                    && p == &PathBuf::from(r"C:\Program Files\nodejs\node.exe")),
            "must include C:\\Program Files\\nodejs\\node.exe"
        );

        reset_js_runtime_cache();
        cache_js_runtime_result(None);
        assert!(
            JS_RUNTIME_CACHE.read().unwrap().is_none(),
            "None must not be cached permanently in JS_RUNTIME_CACHE"
        );
        cache_js_runtime_result(Some("node:C:\\node.exe".to_string()));
        assert_eq!(
            JS_RUNTIME_CACHE.read().unwrap().clone(),
            Some("node:C:\\node.exe".to_string())
        );
        reset_js_runtime_cache();
    }
}

/// Teste de ponta a ponta contra o yt-dlp gerido, ignorado por padrão porque
/// depende de rede e do binário local. Rodar com:
/// `LIBREGET_YTDLP=~/Library/Application\ Support/com.openselena.libreget/bin/yt-dlp cargo test -p libreget-core --features desktop -- --ignored e2e_download_reports_streams --nocapture`
#[cfg(test)]
mod e2e {
    #[tokio::test]
    #[ignore]
    async fn e2e_download_reports_streams() {
        let ytdlp = match std::env::var("LIBREGET_YTDLP") {
            Ok(p) => std::path::PathBuf::from(p),
            Err(_) => return,
        };
        let out = std::env::temp_dir().join(format!("libreget-e2e-{}", std::process::id()));
        std::fs::create_dir_all(&out).unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::channel(256);
        let url = std::env::var("LIBREGET_E2E_URL")
            .unwrap_or_else(|_| "https://www.youtube.com/watch?v=jNQXAC9IVRw".to_string());
        let collector = tokio::spawn(async move {
            let mut seen = Vec::new();
            while let Some(u) = rx.recv().await {
                seen.push(u);
            }
            seen
        });
        let lines: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
        let sink_lines = lines.clone();
        super::log_hook::set_log_sink(std::sync::Arc::new(move |_, line| {
            sink_lines.lock().unwrap().push(line.to_string());
        }));
        let fut = super::download_video(
            &ytdlp,
            &url,
            &out,
            None,
            tx,
            None,
            None,
            None,
            Some("https://www.youtube.com/"),
            tokio_util::sync::CancellationToken::new(),
            None,
            8,
            false,
            &[],
            None,
        );
        let result = super::log_hook::CURRENT_DOWNLOAD_ID.scope(42, fut).await;
        let updates = collector.await.unwrap();
        let log = lines.lock().unwrap().clone();
        println!("--- log lines: {}", log.len());
        for l in log.iter().filter(|l| {
            l.starts_with("[libreget] $")
                || l.contains("format(s)")
                || l.contains("Total fragments")
                || l.contains("Destination")
                || l.starts_with("ERROR")
                || l.starts_with("WARNING")
        }) {
            println!("{l}");
        }
        let cmd = super::get_command(42).expect("command recorded");
        println!(
            "--- command: engine={} n={} client={:?} attempt={}/{}",
            cmd.engine, cmd.connections, cmd.player_client, cmd.attempt, cmd.max_attempts
        );
        assert!(cmd.display.contains("formats=dashy"), "{}", cmd.display);
        assert!(cmd.display.contains("--ignore-config"));
        let planned: Vec<_> = updates
            .iter()
            .filter_map(|u| u.planned_formats.clone())
            .collect();
        let streams: Vec<_> = updates
            .iter()
            .filter_map(|u| u.stream.clone())
            .map(|s| (s.format_id, s.height, s.vcodec, s.acodec, s.ext, s.filesize))
            .collect();
        let mut uniq = streams.clone();
        uniq.dedup();
        println!("--- planned: {:?}", planned);
        println!("--- streams seen (dedup): {:?}", uniq);
        println!(
            "--- phases: {:?}",
            updates
                .iter()
                .filter_map(|u| u.phase.clone())
                .collect::<Vec<_>>()
        );
        println!(
            "--- fragments max: {:?}",
            updates.iter().filter_map(|u| u.fragment_count).max()
        );
        println!(
            "--- bytes max: {:?}",
            updates.iter().filter_map(|u| u.downloaded_bytes).max()
        );
        println!(
            "--- result: {:?}",
            result
                .as_ref()
                .map(|r| (r.file_path.clone(), r.file_size_bytes))
        );
        assert!(result.is_ok(), "{:?}", result.err());
        assert!(!planned.is_empty(), "planned formats parsed");
        assert!(!uniq.is_empty(), "stream info parsed");
        let _ = std::fs::remove_dir_all(&out);
    }

    // ── Round 4, item 1: quality marker builder ─────────────────────────

    #[test]
    fn quality_marker_matches_prantos_examples() {
        assert_eq!(
            super::quality_marker(Some(2160), Some("vp09.00.51.08"), Some(30.0)).as_deref(),
            Some("2160p VP9")
        );
        assert_eq!(
            super::quality_marker(Some(2160), Some("vp9"), Some(60.0)).as_deref(),
            Some("2160p60 VP9")
        );
        assert_eq!(
            super::quality_marker(Some(720), Some("av01.0.08M.08"), Some(30.0)).as_deref(),
            Some("720p AV1")
        );
        assert_eq!(
            super::quality_marker(Some(1080), Some("avc1.640028"), Some(30.0)).as_deref(),
            Some("1080p H.264")
        );
        // fps at or under 30 adds nothing.
        assert_eq!(
            super::quality_marker(Some(1080), Some("avc1"), Some(24.0)).as_deref(),
            Some("1080p H.264")
        );
        assert_eq!(
            super::quality_marker(Some(1080), Some("avc1"), None).as_deref(),
            Some("1080p H.264")
        );
        // Unknown height/codec degrade gracefully — partial marker or none.
        assert_eq!(
            super::quality_marker(None, Some("vp9"), None).as_deref(),
            Some("VP9")
        );
        assert_eq!(
            super::quality_marker(Some(720), Some("none"), None).as_deref(),
            Some("720p")
        );
        assert_eq!(super::quality_marker(None, None, None), None);
        assert_eq!(super::quality_marker(Some(0), Some(""), None), None);
        // Audio marker.
        assert_eq!(
            super::audio_marker(Some("opus"), None).as_deref(),
            Some("OPUS")
        );
        assert_eq!(
            super::audio_marker(None, Some("mp3")).as_deref(),
            Some("MP3")
        );
        assert_eq!(
            super::audio_marker(Some("mp4a.40.2"), None).as_deref(),
            Some("AAC")
        );
    }

    #[test]
    fn template_tokens_resolve_and_degrade() {
        let parts = super::MarkerParts {
            quality: Some("2160p60".to_string()),
            codec: Some("VP9".to_string()),
            marker: Some("2160p60 VP9".to_string()),
        };
        let out = super::resolve_output_template(
            "%(title).200s [%(quality_marker)s].%(ext)s",
            Some(&parts),
            false,
        );
        assert_eq!(out, "%(title).200s [2160p60 VP9].%(ext)s");
        let out = super::resolve_output_template(
            "%(title)s [%(quality)s] [%(codec)s].%(ext)s",
            Some(&parts),
            false,
        );
        assert_eq!(out, "%(title)s [2160p60] [VP9].%(ext)s");
        // No info: tokens degrade to yt-dlp native fields, still truthful.
        let out = super::resolve_output_template(
            "%(title).200s [%(quality_marker)s].%(ext)s",
            None,
            false,
        );
        assert_eq!(out, "%(title).200s [%(height)sp %(vcodec)s].%(ext)s");
        // Template without tokens passes through untouched.
        let out = super::resolve_output_template("%(title)s.%(ext)s", Some(&parts), false);
        assert_eq!(out, "%(title)s.%(ext)s");
    }

    #[test]
    fn marker_selection_follows_selector_policy() {
        let json = serde_json::json!({
            "formats": [
                {"format_id": "243", "ext": "webm", "height": 360, "vcodec": "vp9", "acodec": "none", "fps": 30.0, "tbr": 500.0},
                {"format_id": "137", "ext": "mp4", "height": 1080, "vcodec": "avc1.640028", "acodec": "none", "fps": 30.0, "tbr": 4000.0},
                {"format_id": "140", "ext": "m4a", "vcodec": "none", "acodec": "mp4a.40.2", "tbr": 128.0}
            ]
        });
        // Bad Liar's ladder: best is 1080p avc1, NOT 360p vp9.
        let parts = super::marker_parts_from_info(&json, None, "vp9", None, false, None);
        assert_eq!(parts.marker.as_deref(), Some("1080p H.264"));
        // Audio mode: the audio format's codec.
        let parts = super::marker_parts_from_info(&json, None, "vp9", None, true, Some("opus"));
        assert_eq!(parts.marker.as_deref(), Some("AAC"));
    }

    // ── Round 4, item 10: audio never fetches subtitles ─────────────────

    #[test]
    fn audio_mode_builds_no_subtitle_args() {
        let args = super::subtitle_args_for(true, true, true, "en", false);
        assert!(
            args.is_empty(),
            "audio mode must emit no subtitle flags: {args:?}"
        );
        assert!(!super::should_fetch_subtitles(true, true));
        assert!(super::should_fetch_subtitles(false, true));
        assert!(!super::should_fetch_subtitles(false, false));
        let video = super::subtitle_args_for(false, true, true, "en", false);
        assert!(video.contains(&"--write-sub".to_string()));
        assert!(video.contains(&"--write-auto-sub".to_string()));
        assert!(video.contains(&"--sub-lang".to_string()));
        assert!(video.contains(&"--sub-format".to_string()));
    }

    // ── Round 4, items 2 + 12: skip line and subtitle-429 classification ─

    #[test]
    fn already_downloaded_line_yields_the_media_path() {
        let p = super::already_downloaded_path(
            "[download] D:\\Libreget Downloads\\YT - Rick Astley.mp4 has already been downloaded",
        )
        .expect("skip line parses");
        assert!(p.to_string_lossy().ends_with("Rick Astley.mp4"));
        assert!(super::already_downloaded_path("[download] Destination: x.mp4").is_none());
        assert!(
            super::already_downloaded_path("[info] Downloading 1 format(s): 137+140").is_none()
        );
    }

    #[test]
    fn subtitle_429_is_a_warning_not_a_failure() {
        let out =
            "[youtube] Unable to download subtitles for 'en': HTTP Error 429: Too Many Requests";
        let w = super::subtitle_failure_warning(out).expect("429 subtitle warning");
        assert!(w.contains("rate-limiting"), "got: {w}");
        // A media 429 without subtitles is NOT classified as subtitle-only.
        assert!(super::subtitle_failure_warning("ERROR: HTTP Error 429").is_none());
        assert!(super::subtitle_failure_warning("[download] 100% done").is_none());
        let w2 = super::subtitle_failure_warning("Unable to download subtitles for 'en'")
            .expect("generic subtitle failure warning");
        assert!(w2.contains("Subtitles were not downloaded"));
    }
}
