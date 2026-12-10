//! Caixa-preta: os ultimos N eventos do app, redigidos, para anexar a um bug
//! report.
//!
//! O `download_log` que ja existe e por download e some no restart. Isto e
//! global e atravessa downloads, plugins e bootstrap — o que falta quando
//! alguem diz "parou de funcionar" e nao sabe dizer quando comecou.
//!
//! O item aqui e a **redacao**, nao o buffer. Um despejo de log que vaza cookie
//! ou token e pior que nenhum despejo, porque o usuario cola em issue publica
//! achando que e seguro. Por isso a redacao e funcao pura e testada por classe
//! de segredo, e o buffer e so um `VecDeque`.

use std::collections::VecDeque;
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

/// Quantos eventos ficam retidos. Alto o bastante para cobrir uma sessao de
/// download, baixo o bastante para caber num comentario de issue.
pub const CAPACITY: usize = 500;

/// Nome do log da sessao atual dentro do diretorio de dados do app.
pub const LOG_FILE: &str = "flight.log";
/// Nome para onde o log da sessao anterior vai quando ela nao terminou
/// limpa — o rabo dela e exatamente o que explica um crash.
pub const PREV_LOG_FILE: &str = "flight-prev.log";
/// Marcador de "sessao em andamento": criado na abertura do log e apagado
/// so no encerramento limpo (`mark_clean_shutdown`). Se ele existe na
/// abertura seguinte, a sessao anterior morreu sem encerrar.
pub const SESSION_MARKER: &str = "flight.session";

/// Substitui todo segredo conhecido por um marcador estavel.
///
/// Blocklist e o inverso do que se quer para seguranca, mas aqui e inevitavel:
/// a entrada e log arbitrario de yt-dlp, ffmpeg e plugins, e nao existe forma de
/// enumerar o que e seguro. A mitigacao e cobrir por *classe* de segredo e
/// testar cada uma, em vez de por padrao literal.
pub fn redact(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;

    while !rest.is_empty() {
        match next_secret(rest) {
            Some((start, len, replacement)) => {
                out.push_str(&rest[..start]);
                out.push_str(replacement);
                rest = &rest[start + len..];
            }
            None => {
                out.push_str(rest);
                break;
            }
        }
    }

    redact_home_paths(&out)
}

/// Acha o proximo segredo: `(offset, comprimento, substituto)`.
fn next_secret(hay: &str) -> Option<(usize, usize, &'static str)> {
    let lower = hay.to_lowercase();
    let mut best: Option<(usize, usize, &'static str)> = None;

    // Chave=valor, em query string, header ou linha de config.
    const KEYED: &[&str] = &[
        "cookie=",
        "cookies=",
        "token=",
        "access_token=",
        "refresh_token=",
        "api_key=",
        "apikey=",
        "key=",
        "password=",
        "passwd=",
        "secret=",
        "authorization=",
        "sessdata=",
        "bili_jct=",
        "auth=",
        "sig=",
        "signature=",
    ];
    for k in KEYED {
        if let Some(i) = lower.find(k) {
            let value_start = i + k.len();
            let value_len = hay[value_start..]
                .find(|c: char| c.is_whitespace() || c == '&' || c == ';' || c == '"' || c == '\'')
                .unwrap_or(hay.len() - value_start);
            if value_len > 0 {
                let cand = (value_start, value_len, "[REDACTED]");
                if best.is_none_or(|(b, _, _)| cand.0 < b) {
                    best = Some(cand);
                }
            }
        }
    }

    // Header `Authorization: Bearer <token>`.
    if let Some(i) = lower.find("bearer ") {
        let value_start = i + "bearer ".len();
        let value_len = hay[value_start..]
            .find(char::is_whitespace)
            .unwrap_or(hay.len() - value_start);
        if value_len > 0 {
            let cand = (value_start, value_len, "[REDACTED]");
            if best.is_none_or(|(b, _, _)| cand.0 < b) {
                best = Some(cand);
            }
        }
    }

    best
}

/// Troca o diretorio pessoal por `~`, nas tres convencoes.
///
/// Nome de usuario num path e identificavel e vaza sozinho — muita gente cola o
/// log sem olhar.
fn redact_home_paths(line: &str) -> String {
    let mut out = line.to_string();
    for prefix in ["/Users/", "/home/", "\\Users\\"] {
        while let Some(i) = out.find(prefix) {
            let after = i + prefix.len();
            let sep = if prefix.contains('\\') { '\\' } else { '/' };
            let end = out[after..]
                .find(|c: char| c == sep || c.is_whitespace())
                .map(|e| after + e)
                .unwrap_or(out.len());
            if end == after {
                break; // prefixo sem nome de usuario depois; nada a redigir
            }
            out.replace_range(i..end, "~");
        }
    }
    out
}

/// Buffer circular, sem estado global.
///
/// Extraido de proposito: com o buffer atras de um `static`, dois testes que
/// gravam eventos disputam a mesma estrutura e um deles falha de forma
/// intermitente. Testar a estrutura direto elimina a corrida em vez de
/// contorna-la com serializacao de teste.
#[derive(Debug)]
pub struct Recorder {
    events: VecDeque<String>,
    capacity: usize,
}

impl Recorder {
    pub fn new(capacity: usize) -> Self {
        Self {
            events: VecDeque::with_capacity(capacity.min(1024)),
            capacity: capacity.max(1),
        }
    }

    /// Grava um evento. A redacao acontece **na entrada**, nao no despejo: um
    /// segredo que entra em claro ja vazou para quem tiver acesso a memoria, e
    /// o despejo pode ser esquecido.
    ///
    /// Devolve a linha ja redigida, para a camada de persistencia gravar
    /// em disco exatamente o que ficou na memoria — nunca o original.
    pub fn record(&mut self, event: &str) -> String {
        if self.events.len() >= self.capacity {
            self.events.pop_front();
        }
        let line = redact(event);
        self.events.push_back(line.clone());
        line
    }

    /// Do mais antigo ao mais recente.
    pub fn dump(&self) -> Vec<String> {
        self.events.iter().cloned().collect()
    }

    pub fn clear(&mut self) {
        self.events.clear();
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}

/// Persistencia continua em disco (round 3, N).
///
/// O buffer em memoria morre junto com o app — justamente nos crashes
/// que o flight recorder existe para explicar. Cada evento gravado e
/// tambem anexado a `flight.log` no diretorio de dados do app e o arquivo
/// e descarregado (flush) na hora: o que o processo escreveu antes de
/// morrer esta no disco, sem depender de um encerramento limpo.
///
/// Sessao: ao abrir, um marcador (`flight.session`) e criado; ele so e
/// apagado por `mark_clean_shutdown`. Se na abertura seguinte o marcador
/// ainda existir, a sessao anterior nao encerrou limpa e o `flight.log`
/// dela e preservado como `flight-prev.log` em vez de ser truncado.
pub struct PersistentLog {
    writer: std::io::BufWriter<std::fs::File>,
}

impl PersistentLog {
    /// Abre (ou cria) o log em `dir`, preservando o da sessao anterior se
    /// ela nao encerrou limpa. Devolve o log e se um encerramento sujo
    /// foi detectado.
    pub fn open(dir: &Path) -> std::io::Result<(Self, bool)> {
        std::fs::create_dir_all(dir)?;
        let unclean = rotate_previous_session(dir);
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(LOG_FILE))?;
        // O marcador nasce depois da rotacao: ele e a prova, na proxima
        // abertura, de que ESTA sessao comecou.
        std::fs::write(
            dir.join(SESSION_MARKER),
            format!("pid {}\n", std::process::id()),
        )?;
        Ok((
            Self {
                writer: std::io::BufWriter::new(file),
            },
            unclean,
        ))
    }

    /// Anexa uma linha (ja redigida) e descarrega na hora.
    pub fn append(&mut self, line: &str) -> std::io::Result<()> {
        self.writer.write_all(line.as_bytes())?;
        self.writer.write_all(b"\n")?;
        self.writer.flush()
    }
}

/// Se o marcador da sessao anterior sobreviveu, ela nao encerrou limpa:
/// preserva o log dela como `flight-prev.log`. Devolve `true` quando um
/// encerramento sujo foi detectado (mesmo que nao houvesse log para
/// preservar).
pub fn rotate_previous_session(dir: &Path) -> bool {
    let marker = dir.join(SESSION_MARKER);
    if !marker.exists() {
        return false;
    }
    let log = dir.join(LOG_FILE);
    if log.exists() {
        let prev = dir.join(PREV_LOG_FILE);
        let _ = std::fs::remove_file(&prev);
        let _ = std::fs::rename(&log, &prev);
    }
    let _ = std::fs::remove_file(&marker);
    true
}

/// Apaga o marcador de sessao: a proxima abertura sabe que esta sessao
/// encerrou limpa e nao precisa preservar o log dela.
pub fn mark_clean_shutdown_in(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(SESSION_MARKER));
}

static BUFFER: OnceLock<Mutex<Recorder>> = OnceLock::new();

fn buffer() -> &'static Mutex<Recorder> {
    BUFFER.get_or_init(|| Mutex::new(Recorder::new(CAPACITY)))
}

static SINK: OnceLock<Mutex<Option<PersistentLog>>> = OnceLock::new();

fn sink() -> &'static Mutex<Option<PersistentLog>> {
    SINK.get_or_init(|| Mutex::new(None))
}

/// Abre a persistencia num diretorio explicito. Chamavel uma vez; as
/// chamadas seguintes nao trocam o destino. O caminho padrao
/// (`crate::core::paths::app_data_dir`) e resolvido preguiçosamente no
/// primeiro `record`, entao a persistencia funciona mesmo sem um ponto
/// de setup dedicado — `init` existe para quem quer abrir cedo (e
/// detectar o encerramento sujo cedo).
fn lock_recover<'a, T>(m: &'a Mutex<T>) -> std::sync::MutexGuard<'a, T> {
    // A panic while holding a flight lock must not poison every later
    // record: the recorder exists to explain crashes, so it recovers.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn init_at(dir: &Path) {
    {
        let mut slot = lock_recover(sink());
        if slot.is_none() {
            match PersistentLog::open(dir) {
                Ok((log, unclean)) => {
                    *slot = Some(log);
                    drop(slot);
                    if unclean {
                        record(
                            "[flight] previous session did not shut down cleanly; its log was preserved as flight-prev.log",
                        );
                    }
                }
                Err(e) => {
                    tracing::warn!(
                        "[flight] could not open persistent log in {}: {}",
                        dir.display(),
                        e
                    );
                }
            }
        }
    }
}

/// Abre a persistencia no diretorio de dados do app.
pub fn init() {
    if let Some(dir) = crate::core::paths::app_data_dir() {
        init_at(&dir);
    }
}

fn ensure_sink() {
    let needs_init = lock_recover(sink()).is_none();
    if needs_init {
        init();
    }
}

/// Registra o encerramento limpo da sessao atual (apaga o marcador).
/// Precisa ser chamado do caminho de saida graciosa do app (lib.rs);
/// sem essa chamada, toda saida parece suja e o log anterior e
/// preservado — conservador, nunca perde o rabo de um crash real.
pub fn mark_clean_shutdown() {
    if let Some(dir) = crate::core::paths::app_data_dir() {
        mark_clean_shutdown_in(&dir);
    }
}

pub fn record(event: &str) {
    let line = lock_recover(buffer()).record(event);
    ensure_sink();
    let mut slot = lock_recover(sink());
    if let Some(log) = slot.as_mut() {
        let _ = log.append(&line);
    }
}

/// Format one panic for the flight log. Pure, so it is unit-tested.
pub fn format_panic(thread: &str, location: Option<&str>, payload: &str) -> String {
    match location {
        Some(loc) => format!("[panic] thread '{thread}' at {loc}: {payload}"),
        None => format!("[panic] thread '{thread}': {payload}"),
    }
}

/// Record every panic to the flight log before the previous hook runs.
/// On FIXED6 a network-loss crash left no marker at all: panics went to
/// stderr, invisible in the GUI build. The hook itself must never
/// panic or deadlock, so recording is wrapped in catch_unwind.
pub fn install_panic_hook() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = info.payload().downcast_ref::<String>() {
                s.clone()
            } else {
                "non-string panic payload".to_string()
            };
            let location = info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()));
            let thread = std::thread::current()
                .name()
                .unwrap_or("<unnamed>")
                .to_string();
            let line = format_panic(&thread, location.as_deref(), &payload);
            let _ = std::panic::catch_unwind(|| record(&line));
            previous(info);
        }));
    });
}

/// tracing writer: warn/error events land in the flight log, so plugin
/// failures (Telegram sender death, network drops) are on disk instead
/// of stderr nobody can see in the GUI build.
pub struct FlightMakeWriter;

pub struct FlightWriter {
    buf: Vec<u8>,
}

impl std::io::Write for FlightWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for FlightWriter {
    fn drop(&mut self) {
        let text = String::from_utf8_lossy(&self.buf);
        for line in text.lines() {
            let line = line.trim();
            if !line.is_empty() {
                let _ = std::panic::catch_unwind(|| record(line));
            }
        }
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for FlightMakeWriter {
    type Writer = FlightWriter;
    fn make_writer(&'a self) -> Self::Writer {
        FlightWriter { buf: Vec::new() }
    }
}

pub fn dump() -> Vec<String> {
    lock_recover(buffer()).dump()
}

pub fn clear() {
    lock_recover(buffer()).clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redige_cookie_em_query_string() {
        let s = redact("GET /video?id=42&cookie=abc123def&x=1");
        assert!(!s.contains("abc123def"), "{s}");
        assert!(s.contains("cookie=[REDACTED]"), "{s}");
        // O resto da linha precisa sobreviver, senao o log perde utilidade.
        assert!(s.contains("id=42"), "{s}");
        assert!(s.contains("x=1"), "{s}");
    }

    #[test]
    fn redige_cada_classe_de_segredo() {
        let casos = [
            ("SESSDATA=deadbeef", "deadbeef"),
            ("bili_jct=abc99", "abc99"),
            ("Authorization: Bearer eyJhbGciOi", "eyJhbGciOi"),
            ("--api_key=sk-live-1234", "sk-live-1234"),
            ("password=hunter2", "hunter2"),
            ("access_token=ya29.a0Af", "ya29.a0Af"),
            ("?sig=9f8e7d6c", "9f8e7d6c"),
        ];
        for (entrada, segredo) in casos {
            let s = redact(entrada);
            assert!(!s.contains(segredo), "vazou {segredo:?} em {s:?}");
            assert!(s.contains("[REDACTED]"), "{s}");
        }
    }

    #[test]
    fn redige_o_nome_de_usuario_do_caminho() {
        // Path pessoal identifica a pessoa sozinho, e e o que mais aparece em
        // log colado em issue publica.
        for (entrada, proibido) in [
            ("/Users/openselena/Downloads/x.mp4", "openselena"),
            ("/home/maria/videos", "maria"),
            ("C:\\Users\\Joao\\AppData", "Joao"),
        ] {
            let s = redact(entrada);
            assert!(!s.contains(proibido), "vazou usuario em {s:?}");
            assert!(s.contains('~'), "{s}");
        }
    }

    #[test]
    fn linha_sem_segredo_atravessa_intacta() {
        // Redacao agressiva demais destroi o valor do log.
        let limpa = "[ytdlp] merging formats 137+140 into out.mp4";
        assert_eq!(redact(limpa), limpa);
    }

    #[test]
    fn multiplos_segredos_na_mesma_linha() {
        let s = redact("cookie=aaa&token=bbb&keep=ok");
        assert!(!s.contains("aaa") && !s.contains("bbb"), "{s}");
        assert!(s.contains("keep=ok"), "{s}");
        assert_eq!(s.matches("[REDACTED]").count(), 2, "{s}");
    }

    #[test]
    fn o_buffer_descarta_o_mais_antigo_e_preserva_a_ordem() {
        let mut r = Recorder::new(5);
        for i in 0..15 {
            r.record(&format!("evento {i}"));
        }
        let d = r.dump();
        assert_eq!(d.len(), 5);
        assert_eq!(d.first().unwrap(), "evento 10");
        assert_eq!(d.last().unwrap(), "evento 14");
    }

    #[test]
    fn o_buffer_guarda_redigido_e_nao_o_original() {
        // Redigir so no despejo deixaria o segredo em memoria e dependeria de
        // ninguem esquecer de chamar a redacao no caminho de saida.
        let mut r = Recorder::new(4);
        r.record("cookie=segredo_absoluto");
        assert!(!r.dump()[0].contains("segredo_absoluto"), "{:?}", r.dump());
    }

    fn temp_session_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "libreget-flight-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn entradas_persistem_no_arquivo_e_sobrevivem_ao_buffer() {
        // Round 3 (N): o que foi gravado esta no disco, linha a linha,
        // sem depender de encerramento limpo.
        let dir = temp_session_dir("append");
        let (mut log, unclean) = PersistentLog::open(&dir).expect("open");
        assert!(!unclean, "primeira sessao nao pode ser suja");
        log.append("primeiro evento").expect("append");
        log.append("segundo evento").expect("append");
        drop(log);
        let content = std::fs::read_to_string(dir.join(LOG_FILE)).expect("read log");
        assert!(content.contains("primeiro evento"), "{content}");
        assert!(content.contains("segundo evento"), "{content}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sessao_suja_preserva_o_log_anterior_como_prev() {
        // Round 3 (N): sessao que morre sem `mark_clean_shutdown` tem o
        // rabo do log preservado em flight-prev.log na abertura seguinte.
        let dir = temp_session_dir("crash");
        {
            let (mut log, _) = PersistentLog::open(&dir).expect("open 1");
            log.append("ultima coisa antes do crash").expect("append");
            // Sem mark_clean_shutdown: simula a morte do processo.
        }
        let (mut log2, unclean) = PersistentLog::open(&dir).expect("open 2");
        assert!(unclean, "o marcador sobrevivente denuncia a sessao suja");
        let prev = std::fs::read_to_string(dir.join(PREV_LOG_FILE)).expect("prev log");
        assert!(prev.contains("ultima coisa antes do crash"), "{prev}");
        // A sessao nova escreve no flight.log novo, sem tocar no prev.
        log2.append("sessao nova").expect("append 2");
        drop(log2);
        let current = std::fs::read_to_string(dir.join(LOG_FILE)).expect("current log");
        assert!(current.contains("sessao nova"), "{current}");
        assert!(
            !current.contains("ultima coisa antes do crash"),
            "{current}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sessao_limpa_nao_preserva_prev() {
        // Encerramento limpo apaga o marcador: a abertura seguinte nao
        // rotaciona nada e nao acusa sessao suja.
        let dir = temp_session_dir("clean");
        {
            let (mut log, _) = PersistentLog::open(&dir).expect("open 1");
            log.append("evento qualquer").expect("append");
        }
        mark_clean_shutdown_in(&dir);
        let (_, unclean) = PersistentLog::open(&dir).expect("open 2");
        assert!(!unclean);
        assert!(!dir.join(PREV_LOG_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn capacidade_zero_nao_vira_buffer_que_engole_tudo() {
        let mut r = Recorder::new(0);
        r.record("a");
        r.record("b");
        assert_eq!(r.len(), 1);
        assert_eq!(r.dump(), vec!["b"]);
    }
    #[test]
    fn format_panic_names_thread_location_payload() {
        assert_eq!(
            format_panic("main", Some("src/x.rs:1:2"), "boom"),
            "[panic] thread 'main' at src/x.rs:1:2: boom"
        );
        assert_eq!(
            format_panic("io", None, "drop"),
            "[panic] thread 'io': drop"
        );
    }
}
