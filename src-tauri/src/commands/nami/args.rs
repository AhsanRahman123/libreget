#![allow(clippy::all)]
#![allow(warnings)]

use std::path::Path;
use std::process::Command;

/// Environment every Python engine child (gallery-dl / yt-dlp) must be
/// spawned with. On Windows, Python's default stdio encoding is the
/// legacy locale code page; when a title carries emoji or other
/// characters outside it, gallery-dl dies mid-run with
/// `OSError: [Errno 22] Invalid argument` /
/// "Exception ignored while flushing sys.stdout" (the 2026-12-09 TikTok
/// pull: enumeration completed, then the videos stage died before
/// downloading a single new video). Forcing UTF-8 stdio removes that
/// whole failure class.
pub fn engine_env() -> Vec<(&'static str, &'static str)> {
    vec![("PYTHONUTF8", "1"), ("PYTHONIOENCODING", "utf-8")]
}

/// Apply [`engine_env`] to a child-process command about to run a
/// Python engine (gallery-dl / yt-dlp).
pub fn apply_engine_env(cmd: &mut Command) {
    for (key, value) in engine_env() {
        cmd.env(key, value);
    }
}

pub const GDL_ARCHIVE: &str = "archive_gallery-dl.sqlite3";
pub const YTDLP_ARCHIVE: &str = "archive_yt-dlp.txt";
pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

pub const PHOTO_FILTER: &str =
    "extension in ('jpg','jpeg','png','gif','webp','bmp','jfif','heic','avif','tiff','svg')";
pub const VIDEO_FILTER: &str = "extension in ('mp4','webm','mkv','mov','avi','m4v','flv','wmv','3gp','mpeg','mpg','ts','f4v','mts','m2ts')";

#[derive(Debug, Clone)]
pub struct GalleryDlArgsOptions<'a> {
    pub dest_dir: &'a Path,
    pub content_type: &'a str,
    pub platform: &'a str,
    pub clean_url: &'a str,
    pub username: &'a str,
    pub cookie_path: Option<&'a str>,
    pub browser_cookie_arg: Option<&'a str>,
    pub custom_ua: Option<&'a str>,
    pub proxy: Option<&'a str>,
    pub skip_replies: Option<bool>,
    pub abort_after_duplicates: Option<u32>,
    /// Item IDs the isolation loop has given up on this run; passed
    /// as a --filter exclusion so one poison item cannot kill the
    /// whole stage again on respawn (round 8).
    pub skip_ids: &'a [String],
    /// Enumerate-first pass: --print id lines (NO --simulate), no
    /// downloads, to learn the true posts/files total.
    pub enumerate_only: bool,
    /// Round 12: central app-data archive (download log). When set,
    /// gallery-dl skips logged items even if files moved/deleted.
    pub archive_path: Option<&'a Path>,
}

#[derive(Debug, Clone)]
pub struct YtDlpArgsOptions<'a> {
    pub dest_dir: &'a Path,
    pub platform: &'a str,
    pub clean_url: &'a str,
    pub cookie_path: Option<&'a str>,
    pub browser_cookie_arg: Option<&'a str>,
    pub proxy: Option<&'a str>,
    pub skip_replies: Option<bool>,
    pub break_on_existing: Option<bool>,
    /// Round 12: central app-data archive (download log).
    pub archive_path: Option<&'a Path>,
}

pub fn get_platform_sleep(platform: &str) -> &'static str {
    match platform.to_lowercase().as_str() {
        "tiktok" => "0.6-1.2",
        "instagram" => "2.0-2.8",
        "facebook" => "1.5-2.5",
        _ => "0.8-1.5",
    }
}

pub fn build_gallery_dl_args(options: &GalleryDlArgsOptions) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "-D".to_string(),
        options.dest_dir.to_string_lossy().to_string(),
        "-o".to_string(),
        format!("user-agent={}", options.custom_ua.unwrap_or(UA)),
        "-o".to_string(),
        "cookies-update=false".to_string(),
        "-o".to_string(),
        "headers.sec-ch-ua=\"Google Chrome\";v=\"131\", \"Chromium\";v=\"131\", \"Not_A Brand\";v=\"24\"".to_string(),
        "-o".to_string(),
        "headers.sec-ch-ua-mobile=?0".to_string(),
        "-o".to_string(),
        "headers.sec-ch-ua-platform=\"Windows\"".to_string(),
        // (archive added below, except in enumerate mode)
        "--retries".to_string(),
        "3".to_string(),
        "--sleep-429".to_string(),
        "10".to_string(),
        // Round 8: NO --exec shell marker. `echo FILE_OK:{_path}` ran
        // through cmd.exe, which wrote the description-bearing path
        // in the OEM codepage into our pipe; the reader died on the
        // invalid UTF-8, the pipe closed, and gallery-dl's next
        // print raised Errno 22, killing the stage (TikTok videos
        // died at 7/~190). Landed files are counted from
        // gallery-dl's own success lines + directory diff instead.
        // ID-first filename with a short title cap + Windows-safe
        // characters, so no description can make an invalid or
        // over-long component. Archive keys are id-based, so
        // incremental skipping is unaffected.
        "--windows-filenames".to_string(),
    ];
    if options.platform.eq_ignore_ascii_case("tiktok") {
        // TikTok's title is the post description (Bengali/emoji/
        // metacharacters); ID-first + 80-byte cap keeps the whole
        // path well inside Windows limits. Other extractors keep
        // their own filename fields (title may not exist there).
        args.push("-f".to_string());
        args.push("{id} {title[b:80]}.{extension}".to_string());
    }
    if !options.enumerate_only {
        // Enumeration must count the TRUE total, including
        // already-archived files, so no archive there.
        args.push("--download-archive".to_string());
        args.push(
            options
                .archive_path
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| options.dest_dir.join(GDL_ARCHIVE))
                .to_string_lossy()
                .to_string(),
        );
    }
    if options.enumerate_only {
        // Round 10 ROOT FIX: --print alone prints instead of
        // downloading. Adding --simulate switches gallery-dl to a
        // SimulationJob that never fires the print event, so every
        // counting walk printed ZERO lines while paging the whole
        // profile — enumeration always came back empty, the checker
        // showed "not known", and pulls ended Error. Proven live
        // 2026-12-12: same walk with --simulate printed 0 lines,
        // without it printed 54 posts. Never re-add --simulate here.
        args.push("--print".to_string());
        args.push("id:{id}|{extension}".to_string());
        // Existing files must not suppress print lines.
        args.push("--no-skip".to_string());
    }
    if !options.skip_ids.is_empty() {
        // IDs are interpolated into a Python filter expression:
        // only plain ID characters may pass, ever.
        let ids = options
            .skip_ids
            .iter()
            .filter(|id| {
                !id.is_empty()
                    && id
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            })
            .map(|id| format!("'{id}'"))
            .collect::<Vec<_>>()
            .join(",");
        if !ids.is_empty() {
            args.push("--filter".to_string());
            args.push(format!("str(id) not in ({ids})"));
        }
    }

    // --abort N makes gallery-dl stop after N consecutive already-archived
    // items. It must ONLY be emitted when a caller explicitly asks for it
    // (Some). Full profile pulls pass None: on a re-pull the newest items
    // are already archived, so an abort threshold makes gallery-dl exit 0
    // after the first few skips and never reach older un-downloaded items
    // further down the profile — a self-locking wall (and the exit-0 ending
    // made the stage look like a complete success).
    if let Some(threshold) = options.abort_after_duplicates {
        if threshold > 0 {
            args.push("--abort".to_string());
            args.push(threshold.to_string());
        }
    }

    if let Some(proxy) = options.proxy {
        if !proxy.trim().is_empty() {
            args.push("--proxy".to_string());
            args.push(proxy.to_string());
        }
    }

    let sleep_delay = get_platform_sleep(options.platform);
    let mut target_url = options.clean_url.to_string();

    match options.content_type {
        "photos" => {
            args.push("--filter".to_string());
            args.push(PHOTO_FILTER.to_string());
            if options.platform.eq_ignore_ascii_case("tiktok") {
                args.push("-o".to_string());
                args.push("videos=false".to_string());
                args.push("-o".to_string());
                args.push("audio=false".to_string());
            } else if options.platform.eq_ignore_ascii_case("instagram") {
                args.push("-o".to_string());
                args.push("videos=false".to_string());
                // NOTE on the gallery-dl KeyError
                // 'PolarisProfilePostsTabContentQuery_connection' /
                // 'PolarisProfileReelsTabContentQuery_connection':
                // gallery-dl's Instagram extractor has exactly one way to
                // list profile posts/reels — the GraphQL Polaris queries
                // above (user_feed / user_reels in extractor/instagram.py).
                // The KeyError is raised inside gallery-dl when the GraphQL
                // response has no such connection key, which is what
                // Instagram returns when the request carries no valid
                // session (cookies missing/not applied). There is no
                // extractor option that selects a different query path, so
                // no config change here can avoid it; the fixable cause on
                // our side is cookie resolution (see cookies.rs
                // resolve_profile_cookie_arg). Confirming any remaining
                // occurrence needs a live logged-in session, which is out
                // of scope for automated testing.
                args.push("-o".to_string());
                args.push("include=posts,reels".to_string());
            }
            args.push("--sleep-request".to_string());
            args.push(sleep_delay.to_string());
        }
        "videos" => {
            if options.platform.eq_ignore_ascii_case("tiktok") {
                // Round 7: mirror the photos stage. The old videos stage
                // relied purely on an extension filter; if a video item
                // carries no/different `extension` metadata at filter
                // time (direct playAddr URL, ytdl-delegated item), every
                // video is silently filtered out. `audio=false` stops
                // photo-post soundtracks, and the filter now also
                // passes extension-less items (photo/audio items still
                // carry their real extensions and stay filtered out).
                args.push("--filter".to_string());
                args.push(format!("{} or not extension", VIDEO_FILTER));
                args.push("-o".to_string());
                args.push("audio=false".to_string());
                args.push("-o".to_string());
                args.push("format=best".to_string());
            } else {
                args.push("--filter".to_string());
                args.push(VIDEO_FILTER.to_string());
            }
            if options.platform.eq_ignore_ascii_case("instagram") {
                args.push("-o".to_string());
                args.push("include=posts,reels".to_string());
            }
            args.push("--sleep-request".to_string());
            args.push(sleep_delay.to_string());
        }
        "stories" => {
            if options.platform.eq_ignore_ascii_case("instagram") {
                args.push("-o".to_string());
                args.push("include=stories".to_string());
                args.push("--sleep-request".to_string());
                args.push("2.0-3.0".to_string());
                if !options.username.is_empty() {
                    target_url = format!("https://www.instagram.com/stories/{}/", options.username);
                }
            }
        }
        "highlights" => {
            if options.platform.eq_ignore_ascii_case("instagram") {
                args.push("-o".to_string());
                args.push("include=highlights".to_string());
                args.push("--sleep-request".to_string());
                args.push("2.0-3.0".to_string());
                if !options.username.is_empty() {
                    target_url =
                        format!("https://www.instagram.com/{}/highlights/", options.username);
                }
            }
        }
        _ => {
            if options.platform.eq_ignore_ascii_case("tiktok") {
                args.push("-o".to_string());
                args.push("format=best".to_string());
                // Round 9: the shared enumeration / profile checker
                // walks "all"; photo-post soundtracks must not
                // inflate the counts the stages will never download.
                args.push("-o".to_string());
                args.push("audio=false".to_string());
            }
            args.push("--sleep-request".to_string());
            args.push(sleep_delay.to_string());
        }
    }

    if let Some(cookie_path) = options.cookie_path {
        if !cookie_path.trim().is_empty() {
            args.push("--cookies".to_string());
            args.push(cookie_path.to_string());
        }
    } else if let Some(browser_cookie) = options.browser_cookie_arg {
        if !browser_cookie.trim().is_empty() {
            args.push("--cookies-from-browser".to_string());
            args.push(browser_cookie.to_string());
        }
    }

    if options.platform.eq_ignore_ascii_case("x") && options.skip_replies == Some(true) {
        args.push("--filter".to_string());
        args.push("not reply or in_reply_to_user_id == user_id".to_string());
    }

    // Guard against CLI argument injection
    args.push("--".to_string());
    args.push(target_url);

    args
}

pub fn build_yt_dlp_args(options: &YtDlpArgsOptions) -> Vec<String> {
    let out_template = options
        .dest_dir
        .join("%(title).150B [%(id)s].%(ext)s")
        .to_string_lossy()
        .to_string();
    let mut args: Vec<String> = vec![
        "-o".to_string(),
        out_template,
        "--windows-filenames".to_string(),
        "--newline".to_string(),
        "--ignore-errors".to_string(),
        "--no-overwrites".to_string(),
        "--user-agent".to_string(),
        UA.to_string(),
        "--download-archive".to_string(),
        options
            .archive_path
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| options.dest_dir.join(YTDLP_ARCHIVE))
            .to_string_lossy()
            .to_string(),
        "--concurrent-fragments".to_string(),
        "4".to_string(),
        "--retries".to_string(),
        "3".to_string(),
        "--fragment-retries".to_string(),
        "5".to_string(),
        "--impersonate".to_string(),
        "chrome".to_string(),
    ];

    if options.break_on_existing.unwrap_or(false) {
        args.push("--break-on-existing".to_string());
    }

    // yt-dlp's --sleep-requests accepts a single float only; passing a range
    // such as "0.5:1.2" makes yt-dlp abort with "invalid floating-point value"
    // before downloading anything (issue #247). Use the midpoint of each
    // platform's former range as a single value.
    let plat_lower = options.platform.to_lowercase();
    let sleep_requests: Option<&str> = match plat_lower.as_str() {
        "tiktok" => Some("0.85"),
        "instagram" => Some("1.5"),
        "x" => Some("1.3"),
        _ => None,
    };
    if let Some(seconds) = sleep_requests {
        args.push("--sleep-requests".to_string());
        args.push(seconds.to_string());
        args.push("--retry-sleep".to_string());
        // yt-dlp's --retry-sleep takes a sleep TYPE prefix, not an HTTP
        // status code: "429:exp=5:30" is rejected instantly with
        // "invalid http retry sleep expression". The valid form is
        // "http:exp=5:30" (exponential backoff for HTTP retries, which
        // includes 429 responses). Verified against yt-dlp 2026.12.06:
        // `python3 -m yt_dlp --retry-sleep http:exp=5:30 --simulate <url>`
        // parses, while the 429: form errors out before any download.
        args.push("http:exp=5:30".to_string());
    }

    if let Some(proxy) = options.proxy {
        if !proxy.trim().is_empty() {
            args.push("--proxy".to_string());
            args.push(proxy.to_string());
        }
    }

    if let Some(cookie_path) = options.cookie_path {
        if !cookie_path.trim().is_empty() {
            args.push("--cookies".to_string());
            args.push(cookie_path.to_string());
        }
    } else if let Some(browser_cookie) = options.browser_cookie_arg {
        if !browser_cookie.trim().is_empty() {
            args.push("--cookies-from-browser".to_string());
            args.push(browser_cookie.to_string());
        }
    }

    // Guard against CLI argument injection
    args.push("--".to_string());
    args.push(options.clean_url.to_string());

    args
}

/// Mirror of what the TikTok template + --windows-filenames produce,
/// for the filename fixture: ID first, title capped at 80 BYTES on a
/// char boundary, Windows-invalid characters replaced, trailing
/// dots/spaces stripped, reserved device names defused. gallery-dl
/// does the real naming; this pins the budget the template promises
/// (prefix + name + ".part" stays <= ~240 chars).
pub fn tiktok_filename(id: &str, title: &str, extension: &str) -> String {
    let mut capped = String::new();
    for c in title.chars() {
        if capped.len() + c.len_utf8() > 80 {
            break;
        }
        capped.push(c);
    }
    let cleaned: String = capped
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                || (c as u32) < 0x20
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches(['.', ' ']).trim();
    let stem = if cleaned.is_empty() {
        id.to_string()
    } else {
        format!("{id} {cleaned}")
    };
    let stem = stem.trim_end_matches(['.', ' ']).to_string();
    const RESERVED: &[&str] = &[
        "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
        "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
    ];
    let stem = if RESERVED.contains(&stem.to_ascii_lowercase().as_str()) {
        format!("_{stem}")
    } else {
        stem
    };
    if extension.is_empty() {
        stem
    } else {
        format!("{stem}.{extension}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn test_gallery_dl_args_anti_bot_and_injection_guard() {
        let dest = PathBuf::from("C:/downloads/Nami/instagram/test/photos");
        let opts = GalleryDlArgsOptions {
            dest_dir: &dest,
            archive_path: None,
            content_type: "photos",
            platform: "instagram",
            clean_url: "https://www.instagram.com/test/",
            username: "test",
            cookie_path: Some("C:/cookies/ig.txt"),
            browser_cookie_arg: None,
            custom_ua: None,
            proxy: None,
            skip_replies: None,
            abort_after_duplicates: None,
            skip_ids: &[],
            enumerate_only: false,
        };

        let args = build_gallery_dl_args(&opts);

        assert!(args.contains(&"cookies-update=false".to_string()));
        assert!(args.contains(&"--sleep-429".to_string()));
        assert!(args.contains(&"--cookies".to_string()));
        assert!(args.contains(&"C:/cookies/ig.txt".to_string()));

        let dash_dash_pos = args.iter().position(|r| r == "--").unwrap();
        assert_eq!(dash_dash_pos, args.len() - 2);
        assert_eq!(args[args.len() - 1], "https://www.instagram.com/test/");
    }

    #[test]
    fn test_gallery_dl_args_x_skip_replies() {
        let dest = PathBuf::from("C:/downloads/Nami/x/test/photos");
        let opts = GalleryDlArgsOptions {
            dest_dir: &dest,
            archive_path: None,
            content_type: "photos",
            platform: "x",
            clean_url: "https://x.com/test",
            username: "test",
            cookie_path: None,
            browser_cookie_arg: None,
            custom_ua: None,
            proxy: None,
            skip_replies: Some(true),
            abort_after_duplicates: None,
            skip_ids: &[],
            enumerate_only: false,
        };

        let args = build_gallery_dl_args(&opts);
        assert!(args.contains(&"--filter".to_string()));
        assert!(args.contains(&"not reply or in_reply_to_user_id == user_id".to_string()));
    }

    #[test]
    fn test_yt_dlp_args_impersonate_and_backoff() {
        let dest = PathBuf::from("C:/downloads/Nami/tiktok/creator/videos");
        let opts = YtDlpArgsOptions {
            dest_dir: &dest,
            archive_path: None,
            platform: "tiktok",
            clean_url: "https://www.tiktok.com/@creator",
            cookie_path: None,
            browser_cookie_arg: None,
            proxy: None,
            skip_replies: None,
            break_on_existing: None,
        };

        let args = build_yt_dlp_args(&opts);

        assert!(args.contains(&"--impersonate".to_string()));
        assert!(args.contains(&"chrome".to_string()));
        assert!(args.contains(&"--retry-sleep".to_string()));
        assert!(args.contains(&"http:exp=5:30".to_string()));
        assert!(
            !args.iter().any(|a| a.starts_with("429:")),
            "yt-dlp rejects a status-code prefix in --retry-sleep"
        );

        let dash_dash_pos = args.iter().position(|r| r == "--").unwrap();
        assert_eq!(dash_dash_pos, args.len() - 2);
        assert_eq!(args[args.len() - 1], "https://www.tiktok.com/@creator");
    }

    #[test]
    fn test_gallery_dl_args_tiktok_format_best_safeguard() {
        let dest = PathBuf::from("C:/downloads/Nami/tiktok/creator/videos");
        let opts = GalleryDlArgsOptions {
            dest_dir: &dest,
            archive_path: None,
            content_type: "videos",
            platform: "tiktok",
            clean_url: "https://www.tiktok.com/@creator",
            username: "creator",
            cookie_path: None,
            browser_cookie_arg: None,
            custom_ua: None,
            proxy: None,
            skip_replies: None,
            abort_after_duplicates: None,
            skip_ids: &[],
            enumerate_only: false,
        };

        let args = build_gallery_dl_args(&opts);
        let format_pos = args.iter().position(|r| r == "format=best");
        assert!(
            format_pos.is_some(),
            "gallery-dl must include format=best for TikTok to prevent silent DASH streams"
        );
        assert_eq!(args[format_pos.unwrap() - 1], "-o");
        // Round 7: no photo-post audio, and extension-less video items
        // must not be silently filtered out of the videos stage.
        assert!(args.contains(&"audio=false".to_string()));
        assert!(
            args.iter().any(|a| a.contains("or not extension")),
            "TikTok videos filter must pass extension-less items: {args:?}"
        );
    }

    #[test]
    fn test_gallery_dl_args_no_abort_without_explicit_threshold() {
        // Profile pulls pass None: no --abort may be emitted, otherwise a
        // re-pull stops at the already-archived newest items and never
        // reaches older un-downloaded ones.
        let dest = PathBuf::from("C:/downloads/Nami/tiktok/creator/videos");
        let opts = GalleryDlArgsOptions {
            dest_dir: &dest,
            archive_path: None,
            content_type: "videos",
            platform: "tiktok",
            clean_url: "https://www.tiktok.com/@creator",
            username: "creator",
            cookie_path: None,
            browser_cookie_arg: None,
            custom_ua: None,
            proxy: None,
            skip_replies: None,
            abort_after_duplicates: None,
            skip_ids: &[],
            enumerate_only: false,
        };
        let args = build_gallery_dl_args(&opts);
        assert!(
            !args.contains(&"--abort".to_string()),
            "profile pulls must not emit --abort"
        );
    }

    #[test]
    fn test_gallery_dl_args_abort_after_duplicates() {
        let dest = PathBuf::from("C:/downloads/Nami/instagram/creator/all");
        let opts = GalleryDlArgsOptions {
            dest_dir: &dest,
            archive_path: None,
            content_type: "all",
            platform: "instagram",
            clean_url: "https://www.instagram.com/creator/",
            username: "creator",
            cookie_path: None,
            browser_cookie_arg: None,
            custom_ua: None,
            proxy: None,
            skip_replies: None,
            abort_after_duplicates: Some(5),
            skip_ids: &[],
            enumerate_only: false,
        };

        let args = build_gallery_dl_args(&opts);
        let abort_pos = args.iter().position(|r| r == "--abort");
        assert!(abort_pos.is_some(), "gallery-dl must include --abort flag");
        assert_eq!(args[abort_pos.unwrap() + 1], "5");
    }

    #[test]
    fn test_yt_dlp_args_sleep_requests_is_single_float() {
        // Regression test for issue #247: --sleep-requests must be one float,
        // never a "a:b" range, or yt-dlp aborts before downloading.
        for (platform, expected) in [("tiktok", "0.85"), ("instagram", "1.5"), ("x", "1.3")] {
            let dest = PathBuf::from("C:/downloads/Nami/x/creator/videos");
            let opts = YtDlpArgsOptions {
                dest_dir: &dest,
                platform,
                clean_url: "https://example.com/@creator",
                cookie_path: None,
                browser_cookie_arg: None,
                proxy: None,
                skip_replies: None,
                break_on_existing: None,
                archive_path: None,
            };
            let args = build_yt_dlp_args(&opts);
            let pos = args
                .iter()
                .position(|r| r == "--sleep-requests")
                .unwrap_or_else(|| panic!("{platform} must set --sleep-requests"));
            let value = &args[pos + 1];
            assert_eq!(value, expected, "{platform} sleep-requests value");
            assert!(
                value.parse::<f64>().is_ok(),
                "{platform} sleep-requests must parse as a single float, got {value}"
            );
        }
    }

    #[test]
    fn test_yt_dlp_args_break_on_existing() {
        let dest = PathBuf::from("C:/downloads/Nami/tiktok/creator/videos");
        let opts = YtDlpArgsOptions {
            dest_dir: &dest,
            archive_path: None,
            platform: "tiktok",
            clean_url: "https://www.tiktok.com/@creator",
            cookie_path: None,
            browser_cookie_arg: None,
            proxy: None,
            skip_replies: None,
            break_on_existing: Some(true),
        };

        let args = build_yt_dlp_args(&opts);
        assert!(args.contains(&"--break-on-existing".to_string()));
    }

    #[test]
    fn test_gallery_dl_args_cookies_from_browser() {
        let dest = PathBuf::from("C:/downloads/Nami/instagram/creator/all");
        let opts = GalleryDlArgsOptions {
            dest_dir: &dest,
            archive_path: None,
            content_type: "all",
            platform: "instagram",
            clean_url: "https://www.instagram.com/creator/",
            username: "creator",
            cookie_path: None,
            browser_cookie_arg: Some("chrome"),
            custom_ua: None,
            proxy: None,
            skip_replies: None,
            abort_after_duplicates: None,
            skip_ids: &[],
            enumerate_only: false,
        };

        let args = build_gallery_dl_args(&opts);
        let browser_cookie_pos = args.iter().position(|r| r == "--cookies-from-browser");
        assert!(browser_cookie_pos.is_some());
        assert_eq!(args[browser_cookie_pos.unwrap() + 1], "chrome");
    }

    #[test]
    fn test_engine_env_includes_utf8_stdio() {
        // The env construction used for every gallery-dl / yt-dlp spawn
        // must force UTF-8 stdio, or Windows kills the engine with
        // Errno 22 when a title carries emoji/special characters.
        let env = engine_env();
        assert!(env.contains(&("PYTHONUTF8", "1")));
        assert!(env.contains(&("PYTHONIOENCODING", "utf-8")));

        let mut cmd = Command::new("gallery-dl");
        apply_engine_env(&mut cmd);
        let applied: Vec<(String, Option<String>)> = cmd
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().to_string(),
                    v.map(|v| v.to_string_lossy().to_string()),
                )
            })
            .collect();
        assert!(applied.contains(&("PYTHONUTF8".to_string(), Some("1".to_string()))));
        assert!(applied.contains(&("PYTHONIOENCODING".to_string(), Some("utf-8".to_string()))));
    }

    #[test]
    fn test_yt_dlp_args_cookies_from_browser() {
        let dest = PathBuf::from("C:/downloads/Nami/tiktok/creator/videos");
        let opts = YtDlpArgsOptions {
            dest_dir: &dest,
            archive_path: None,
            platform: "tiktok",
            clean_url: "https://www.tiktok.com/@creator",
            cookie_path: None,
            browser_cookie_arg: Some("firefox:/profiles/default"),
            proxy: None,
            skip_replies: None,
            break_on_existing: None,
        };

        let args = build_yt_dlp_args(&opts);
        let browser_cookie_pos = args.iter().position(|r| r == "--cookies-from-browser");
        assert!(browser_cookie_pos.is_some());
        assert_eq!(
            args[browser_cookie_pos.unwrap() + 1],
            "firefox:/profiles/default"
        );
    }

    #[test]
    fn test_gallery_dl_args_no_shell_exec_and_safe_tiktok_template() {
        let dest = PathBuf::from("D:/Libreget Downloads/Nami Downloads/Nami/TikTok/creator/videos");
        let skip = vec!["111".to_string(), "222".to_string()];
        let opts = GalleryDlArgsOptions {
            dest_dir: &dest,
            archive_path: None,
            content_type: "videos",
            platform: "tiktok",
            clean_url: "https://www.tiktok.com/@creator",
            username: "creator",
            cookie_path: None,
            browser_cookie_arg: None,
            custom_ua: None,
            proxy: None,
            skip_replies: None,
            abort_after_duplicates: None,
            skip_ids: &skip,
            enumerate_only: false,
        };
        let args = build_gallery_dl_args(&opts);
        assert!(
            !args.contains(&"--exec".to_string()),
            "no shell marker: {args:?}"
        );
        assert!(!args.iter().any(|a| a.contains("FILE_OK")));
        assert!(args.contains(&"--windows-filenames".to_string()));
        assert!(args.contains(&"{id} {title[b:80]}.{extension}".to_string()));
        assert!(args.iter().any(|a| a == "str(id) not in ('111','222')"));
    }

    #[test]
    fn test_gallery_dl_enumerate_args() {
        let dest = PathBuf::from("C:/dl/videos");
        let opts = GalleryDlArgsOptions {
            dest_dir: &dest,
            archive_path: None,
            content_type: "videos",
            platform: "tiktok",
            clean_url: "https://www.tiktok.com/@creator",
            username: "creator",
            cookie_path: None,
            browser_cookie_arg: None,
            custom_ua: None,
            proxy: None,
            skip_replies: None,
            abort_after_duplicates: None,
            skip_ids: &[],
            enumerate_only: true,
        };
        let args = build_gallery_dl_args(&opts);
        // --simulate suppresses --print output entirely (round 10
        // root cause): enumeration must never emit it.
        assert!(!args.contains(&"--simulate".to_string()));
        assert!(args.contains(&"--print".to_string()));
        assert!(args.contains(&"id:{id}|{extension}".to_string()));
    }

    #[test]
    fn test_tiktok_filename_fixture() {
        let prefix =
            "D:\\Libreget Downloads\\Nami Downloads\\Nami\\TikTok\\mumtahinaaaaa\\videos\\";
        let cases = [
            "ভালোবাসা 💖💖 অনেক অনেক ভালোবাসা তোমার জন্য প্রতিদিন নতুন ভিডিও দেখতে ফলো করো প্লিজ বন্ধুরা সবাই",
            "a & b %PATH% ^ | \"quoted\" <tag> : * ? / \\ done...",
            "CON",
            "trailing dots and spaces...   ",
            "emoji 😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀",
            "line\nbreak\ttab",
            "",
        ];
        for title in cases {
            let name = tiktok_filename("7681355655264931080", title, "mp4");
            assert!(name.starts_with("7681355655264931080"), "{name}");
            assert!(name.ends_with(".mp4"), "{name}");
            assert!(
                !name.chars().any(|c| matches!(
                    c,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                ) || (c as u32) < 0x20),
                "invalid char in {name:?}"
            );
            let stem = name.trim_end_matches(".mp4");
            assert!(!stem.ends_with('.') && !stem.ends_with(' '), "{name:?}");
            assert!(
                name.len() <= 19 + 1 + 80 + 4,
                "component budget: {} {name}",
                name.len()
            );
            assert!(
                prefix.len() + name.len() + ".part".len() <= 240,
                "path budget: {}",
                prefix.len() + name.len()
            );
        }
        assert_eq!(tiktok_filename("123", "", "mp4"), "123.mp4");
    }
}
