/// Categorias que não adianta tentar de novo: a fonte está quebrada ou o
/// pós-processamento falhou por falta de dados, não por azar de rede.
pub fn is_terminal_category(category: &str) -> bool {
    matches!(
        category,
        "not_found" | "broken_source" | "postprocess_failed" | "restricted" | "auth_required"
    )
}

pub fn classify_download_error(error: &str) -> (&str, &str) {
    let lower = error.to_lowercase();

    // Antes de tudo que casa com "yt-dlp"/"ffmpeg": a mensagem do Reddit era
    // "yt-dlp: Preprocessing: Conversion failed!" e caía em `ytdlp_needed`,
    // que mandava instalar o yt-dlp que já estava instalado.
    if lower.contains("fragment") && (lower.contains("not found") || lower.contains("404"))
        || lower.contains("downloaded file is empty")
        || lower.contains("conflicting range")
        || lower.contains("unable to download video data")
        || lower.contains("no video formats found")
    {
        return (
            "broken_source",
            "The source served incomplete or missing media (fragments not found). The content is probably gone.",
        );
    }

    if lower.contains("conversion failed")
        || lower.contains("postprocessing:") && lower.contains("error")
    {
        return (
            "postprocess_failed",
            "Post-processing failed: the downloaded streams are incomplete or unsupported.",
        );
    }

    if lower.contains("cookie")
        || lower.contains("login")
        || lower.contains("sign in")
        || lower.contains("authentication")
        || lower.contains("403")
    {
        return ("auth_required", "This content requires login. Install the browser extension and visit the site while logged in.");
    }

    if lower.contains("captcha")
        || lower.contains("blocking")
        || lower.contains("rate limit")
        || lower.contains("429")
        || lower.contains("too many")
    {
        return (
            "rate_limited",
            "Too many requests. Try again in a few minutes.",
        );
    }

    if lower.contains("private") || lower.contains("restricted") || lower.contains("age") {
        return ("restricted", "This content is private or age-restricted.");
    }

    if lower.contains("downloaded file") && lower.contains("not found") {
        return (
            "file_missing",
            "Downloaded file could not be located in the output folder.",
        );
    }

    // Round 6 (item 1c): genuine yt-dlp absence is checked BEFORE the
    // generic "not found" bucket — the bare platform error "yt-dlp not
    // found" would otherwise be swallowed by it. This bucket fires ONLY
    // when yt-dlp is genuinely absent or cannot be started; it used to
    // match any message merely CONTAINING "yt-dlp", and since every
    // engine failure is prefixed "yt-dlp: …" by the error translator,
    // every failure wore the "install yt-dlp" headline over its real
    // reason (Pink Venom, 2026-12-10).
    if lower.contains("failed to start yt-dlp")
        || lower.contains("yt-dlp not found")
        || lower.contains("no downloader")
    {
        return (
            "ytdlp_needed",
            "yt-dlp is required. Install it from Settings.",
        );
    }

    if lower.contains("not found")
        || lower.contains("404")
        || lower.contains("unavailable")
        || lower.contains("deleted")
    {
        return ("not_found", "Content not found or has been deleted.");
    }

    // Round 6 (item 1c): a partial file that vanished mid-download must
    // say so — and must be checked BEFORE the yt-dlp bucket below,
    // because the raw message ("yt-dlp: Unable to download video:
    // [Errno 2] No such file or directory: '...f313.webm.part-Frag24'")
    // names a fragment temp file, not a missing binary.
    if (lower.contains("no such file or directory") || lower.contains("errno 2"))
        && (lower.contains(".part-frag") || lower.contains(".part") || lower.contains(".ytdl"))
    {
        return (
            "partial_missing",
            "A partial download file went missing mid-download, so the engine could not continue. Retrying resumes from the parts that are still on disk.",
        );
    }

    if lower.contains("ffmpeg") || lower.contains("mux") || lower.contains("merge") {
        return (
            "ffmpeg_needed",
            "FFmpeg is required for this download. Install it from Settings.",
        );
    }

    if lower.contains("nsig") || lower.contains("signature") || lower.contains("cipher") {
        return (
            "ytdlp_outdated",
            "yt-dlp needs updating. Restart the app to auto-update.",
        );
    }

    ("unknown", error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dead_source_is_terminal_not_unknown() {
        for msg in [
            "yt-dlp: Preprocessing: Conversion failed!",
            "ERROR: fragment 1 not found, unable to continue",
            "ERROR: The downloaded file is empty",
            "ERROR: Conflicting range for fragment",
            "ERROR: unable to download video data: HTTP Error 404",
        ] {
            let (cat, _) = classify_download_error(msg);
            assert!(is_terminal_category(cat), "{msg} → {cat}");
            assert_ne!(cat, "unknown");
            assert_ne!(cat, "ytdlp_needed");
        }
    }

    #[test]
    fn missing_partial_is_partial_missing_not_ytdlp_needed() {
        // Pink Venom (2026-12-10): the failure that wore the
        // "yt-dlp is required" headline over its real reason.
        let (cat, hint) = classify_download_error(
            "yt-dlp: Unable to download video: [Errno 2] No such file or directory: 'D:\\\\Libreget Downloads\\\\YT - BLACKPINK - Pink Venom [2160p VP9].f313.webm.part-Frag24'",
        );
        assert_eq!(cat, "partial_missing");
        assert!(hint.contains("partial download file went missing"));
        assert!(!is_terminal_category(cat));
    }

    #[test]
    fn ytdlp_needed_only_when_the_binary_is_really_missing() {
        assert_eq!(
            classify_download_error(
                "Failed to start yt-dlp: No such file or directory (os error 2)"
            )
            .0,
            "ytdlp_needed"
        );
        assert_eq!(
            classify_download_error("yt-dlp not found").0,
            "ytdlp_needed"
        );
        // A failure that merely CARRIES the "yt-dlp:" prefix must not be
        // told to install the yt-dlp that just ran.
        assert_ne!(
            classify_download_error("yt-dlp: HTTP Error 500: Internal Server Error").0,
            "ytdlp_needed"
        );
        assert_ne!(
            classify_download_error("yt-dlp: Unable to download video: HTTP Error 404: Not Found")
                .0,
            "ytdlp_needed"
        );
    }

    #[test]
    fn network_and_rate_limit_still_retry() {
        assert!(!is_terminal_category(
            classify_download_error("HTTP Error 429").0
        ));
        assert!(!is_terminal_category(
            classify_download_error("connection reset").0
        ));
    }
}
