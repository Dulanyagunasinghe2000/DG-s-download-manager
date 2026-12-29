use crate::config::category_extensions;
use md5::Md5;
use regex::Regex;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use url::Url;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const YTDLP_PLATFORM_DOMAINS: &[&str] = &[
    "youtube.com",
    "youtu.be",
    "youtube-nocookie.com",
    "tiktok.com",
    "instagram.com",
    "facebook.com",
    "fb.watch",
    "x.com",
    "twitter.com",
    "fxtwitter.com",
    "vxtwitter.com",
    "reddit.com",
    "v.redd.it",
    "twitch.tv",
    "vimeo.com",
    "dailymotion.com",
    "dai.ly",
    "bilibili.com",
    "b23.tv",
    "rumble.com",
    "kick.com",
    "threads.net",
    "threads.com",
    "pinterest.com",
    "pin.it",
    "streamable.com",
    "loom.com",
    "wistia.com",
    "wistia.net",
    "soundcloud.com",
    "bandcamp.com",
    "mixcloud.com",
    "odysee.com",
    "bitchute.com",
    "vk.com",
    "vkvideo.ru",
    "ok.ru",
    "rutube.ru",
    "coub.com",
    "ted.com",
    "nicovideo.jp",
    "nico.ms",
    "imgur.com",
    "9gag.com",
    "tumblr.com",
    "linkedin.com",
    "snapchat.com",
    "bsky.app",
];

const FEED_ROOT_HOSTS: &[&str] = &[
    "youtube.com",
    "tiktok.com",
    "instagram.com",
    "facebook.com",
    "x.com",
    "twitter.com",
    "reddit.com",
    "twitch.tv",
    "dailymotion.com",
    "vimeo.com",
    "rumble.com",
    "kick.com",
    "bilibili.com",
    "threads.net",
    "threads.com",
    "soundcloud.com",
];

const STATIC_ASSET_EXTS: &[&str] = &[
    ".png", ".jpg", ".jpeg", ".webp", ".gif", ".svg", ".ico", ".css", ".js", ".woff", ".woff2",
];

const DIRECT_MEDIA_OR_FILE_EXTS: &[&str] = &[
    ".mp4", ".mkv", ".webm", ".avi", ".mov", ".flv", ".wmv", ".m4v", ".ts", ".mp3", ".flac",
    ".wav", ".aac", ".ogg", ".opus", ".m4a", ".zip", ".rar", ".7z", ".tar", ".gz", ".iso",
    ".exe", ".msi", ".apk", ".pdf", ".m3u8", ".mpd", ".torrent",
];

pub fn format_bytes(num_bytes: u64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut val = num_bytes as f64;
    for unit in units {
        if val < 1024.0 || unit == "TB" {
            if unit == "B" {
                return format!("{} B", val as u64);
            }
            if val < 10.0 {
                return format!("{val:.2} {unit}");
            }
            return format!("{val:.1} {unit}");
        }
        val /= 1024.0;
    }
    format!("{val:.1} TB")
}

pub fn format_speed(bytes_per_sec: f64) -> String {
    if bytes_per_sec <= 0.0 {
        return "0 B/s".to_string();
    }
    format!("{}/s", format_bytes(bytes_per_sec as u64))
}

pub fn format_eta(seconds: f64) -> String {
    if seconds < 0.0 || seconds > (86400.0 * 30.0) {
        return "--".to_string();
    }
    let sec = seconds as u64;
    if sec < 60 {
        return format!("{sec}s");
    }
    let mins = sec / 60;
    let rem_s = sec % 60;
    if mins < 60 {
        return format!("{mins}m {rem_s:02}s");
    }
    let hours = mins / 60;
    let rem_m = mins % 60;
    if hours < 24 {
        return format!("{hours}h {rem_m:02}m");
    }
    let days = hours / 24;
    let rem_h = hours % 24;
    format!("{days}d {rem_h}h")
}

fn percent_decode_lossy(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

pub fn sanitize_filename(name: &str, fallback: &str) -> String {
    static INVALID_RE: OnceLock<Regex> = OnceLock::new();
    static WS_RE: OnceLock<Regex> = OnceLock::new();
    let invalid_re = INVALID_RE.get_or_init(|| Regex::new(r#"[<>:"/\\|?*\x00-\x1f]"#).unwrap());
    let ws_re = WS_RE.get_or_init(|| Regex::new(r"\s+").unwrap());

    let decoded = percent_decode_lossy(name);
    let trimmed = decoded.trim().trim_matches('.');
    let replaced = invalid_re.replace_all(trimmed, "_");
    let collapsed = ws_re.replace_all(&replaced, " ").trim().to_string();
    if collapsed.is_empty() {
        return fallback.to_string();
    }

    let stem_upper = Path::new(&collapsed)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_uppercase();
    let is_reserved = matches!(stem_upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem_upper.starts_with("COM")
            && stem_upper.len() == 4
            && stem_upper.as_bytes()[3].is_ascii_digit()
            && stem_upper.as_bytes()[3] != b'0')
        || (stem_upper.starts_with("LPT")
            && stem_upper.len() == 4
            && stem_upper.as_bytes()[3].is_ascii_digit()
            && stem_upper.as_bytes()[3] != b'0');

    let final_name = if is_reserved {
        format!("_{collapsed}")
    } else {
        collapsed
    };
    final_name.chars().take(220).collect()
}

pub fn infer_filename_from_url(url: &str, content_disposition: &str, content_type: &str) -> String {
    if !content_disposition.is_empty() {
        static UTF8_RE: OnceLock<Regex> = OnceLock::new();
        static STD_RE: OnceLock<Regex> = OnceLock::new();
        let utf8_re = UTF8_RE
            .get_or_init(|| Regex::new(r"(?i)filename\*\s*=\s*UTF-8''([^;\r\n]+)").unwrap());
        if let Some(caps) = utf8_re.captures(content_disposition) {
            let raw = caps[1].trim_matches(|c| matches!(c, ' ' | '"' | '\''));
            return sanitize_filename(raw, "download");
        }
        let std_re =
            STD_RE.get_or_init(|| Regex::new(r#"(?i)filename\s*=\s*"?([^";\r\n]+)"?"#).unwrap());
        if let Some(caps) = std_re.captures(content_disposition) {
            return sanitize_filename(&caps[1], "download");
        }
    }

    if url.starts_with("magnet:") {
        static DN_RE: OnceLock<Regex> = OnceLock::new();
        let dn_re = DN_RE.get_or_init(|| Regex::new(r"[?&]dn=([^&]+)").unwrap());
        if let Some(caps) = dn_re.captures(url) {
            let replaced = caps[1].replace('+', " ");
            return sanitize_filename(&replaced, "magnet_torrent");
        }
        return "magnet_torrent".to_string();
    }

    let mut base = if let Ok(parsed) = Url::parse(url) {
        let seg = parsed
            .path_segments()
            .and_then(|mut s| s.rfind(|part| !part.is_empty()))
            .unwrap_or("");
        if !seg.is_empty() {
            sanitize_filename(seg, "download")
        } else {
            sanitize_filename(parsed.host_str().unwrap_or("download"), "download")
        }
    } else {
        "download".to_string()
    };

    if !base.contains('.') && !content_type.is_empty() {
        let mime = content_type.split(';').next().unwrap_or("").trim().to_lowercase();
        let ext = match mime.as_str() {
            "video/mp4" => Some(".mp4"),
            "video/webm" => Some(".webm"),
            "video/x-matroska" => Some(".mkv"),
            "audio/mpeg" => Some(".mp3"),
            "audio/mp4" => Some(".m4a"),
            "application/pdf" => Some(".pdf"),
            "application/zip" => Some(".zip"),
            "application/x-bittorrent" => Some(".torrent"),
            "application/vnd.apple.mpegurl" | "application/x-mpegurl" => Some(".m3u8"),
            "image/jpeg" => Some(".jpg"),
            "image/png" => Some(".png"),
            "text/html" => Some(".html"),
            _ => None,
        };
        if let Some(e) = ext {
            base.push_str(e);
        }
    }
    base
}

fn host_matches_domain(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{domain}"))
}

pub fn is_ytdlp_url(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url.trim()) else {
        return false;
    };
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return false;
    }
    let host = parsed.host_str().unwrap_or("").to_lowercase();
    if !YTDLP_PLATFORM_DOMAINS
        .iter()
        .any(|d| host_matches_domain(&host, d))
    {
        return false;
    }
    let path = parsed.path().trim_end_matches('/');
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| format!(".{}", s.to_lowercase()))
        .unwrap_or_default();
    if DIRECT_MEDIA_OR_FILE_EXTS.contains(&ext.as_str())
        || STATIC_ASSET_EXTS.contains(&ext.as_str())
    {
        return false;
    }
    true
}

pub fn is_non_video_feed_page(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url.trim()) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or("").to_lowercase();
    let Some(matched) = FEED_ROOT_HOSTS
        .iter()
        .copied()
        .find(|d| host_matches_domain(&host, d))
    else {
        return false;
    };
    let path = parsed.path().trim_matches('/');
    if path.is_empty() {
        return true;
    }
    let first = path.split('/').next().unwrap_or("").to_lowercase();
    let lower_path = path.to_lowercase();
    match matched {
        "youtube.com" => matches!(
            first.as_str(),
            "feed" | "results" | "explore" | "gaming" | "podcasts" | "shopping"
        ),
        "x.com" | "twitter.com" => matches!(
            first.as_str(),
            "home" | "explore" | "notifications" | "messages" | "search"
        ),
        "tiktok.com" => matches!(first.as_str(), "foryou" | "following" | "explore" | "live"),
        "instagram.com" => matches!(lower_path.as_str(), "explore" | "reels"),
        "reddit.com" => matches!(lower_path.as_str(), "r/popular" | "r/all"),
        _ => false,
    }
}

pub fn detect_category(filename: &str, url: &str) -> String {
    if url.starts_with("magnet:") {
        return "Torrents".to_string();
    }
    let ext = Path::new(filename)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| format!(".{}", s.to_lowercase()))
        .unwrap_or_default();
    for (category, exts) in category_extensions() {
        if exts.contains(&ext.as_str()) {
            return category.to_string();
        }
    }
    if is_ytdlp_url(url) {
        return "Video".to_string();
    }
    "General".to_string()
}

pub fn resolve_unique_path(save_dir: &str, filename: &str, mode: &str) -> PathBuf {
    let dir = Path::new(save_dir);
    let _ = fs::create_dir_all(dir);
    let mut candidate = dir.join(filename);
    if mode == "overwrite" || !candidate.exists() {
        return candidate;
    }
    let stem = candidate
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("download")
        .to_string();
    let ext = candidate
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| format!(".{s}"))
        .unwrap_or_default();
    let mut counter = 1u32;
    while candidate.exists() {
        candidate = dir.join(format!("{stem} ({counter}){ext}"));
        counter += 1;
    }
    candidate
}

pub fn expand_wildcard_url(pattern: &str, limit: usize) -> Vec<String> {
    static NUM_RE: OnceLock<Regex> = OnceLock::new();
    static ALPHA_RE: OnceLock<Regex> = OnceLock::new();
    let pattern = pattern.trim();
    if pattern.is_empty() || limit == 0 {
        return Vec::new();
    }

    let num_re = NUM_RE.get_or_init(|| Regex::new(r"\[(\d+)-(\d+)\]").unwrap());
    if let Some(m) = num_re.captures(pattern) {
        let full = m.get(0).unwrap();
        let s_str = &m[1];
        let e_str = &m[2];
        if let (Ok(start), Ok(end)) = (s_str.parse::<i64>(), e_str.parse::<i64>()) {
            let width = if s_str.starts_with('0') && s_str.len() > 1 {
                s_str.len()
            } else {
                0
            };
            let step: i64 = if start <= end { 1 } else { -1 };
            let mut results = Vec::new();
            let mut idx = start;
            loop {
                let token = if width > 0 {
                    format!("{idx:0width$}")
                } else {
                    idx.to_string()
                };
                let expanded = format!(
                    "{}{}{}",
                    &pattern[..full.start()],
                    token,
                    &pattern[full.end()..]
                );
                let rem = limit.saturating_sub(results.len());
                if rem == 0 {
                    break;
                }
                results.extend(expand_wildcard_url(&expanded, rem));
                if results.len() >= limit || idx == end {
                    break;
                }
                idx += step;
            }
            results.truncate(limit);
            return results;
        }
    }

    let alpha_re = ALPHA_RE.get_or_init(|| Regex::new(r"\[([a-zA-Z])-([a-zA-Z])\]").unwrap());
    if let Some(m) = alpha_re.captures(pattern) {
        let full = m.get(0).unwrap();
        let c1 = m[1].as_bytes()[0] as i32;
        let c2 = m[2].as_bytes()[0] as i32;
        let step = if c1 <= c2 { 1 } else { -1 };
        let mut results = Vec::new();
        let mut code = c1;
        loop {
            let ch = (code as u8) as char;
            let expanded = format!(
                "{}{}{}",
                &pattern[..full.start()],
                ch,
                &pattern[full.end()..]
            );
            let rem = limit.saturating_sub(results.len());
            if rem == 0 {
                break;
            }
            results.extend(expand_wildcard_url(&expanded, rem));
            if results.len() >= limit || code == c2 {
                break;
            }
            code += step;
        }
        results.truncate(limit);
        return results;
    }

    vec![pattern.to_string()]
}

pub fn compute_file_checksum(file_path: &Path, algo: &str) -> std::io::Result<String> {
    let file = File::open(file_path)?;
    let mut reader = BufReader::with_capacity(1024 * 1024, file);
    let mut buf = vec![0u8; 1024 * 1024];

    match algo.to_lowercase().as_str() {
        "md5" => {
            let mut h = Md5::new();
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(hex::encode(h.finalize()))
        }
        "sha1" => {
            let mut h = Sha1::new();
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(hex::encode(h.finalize()))
        }
        "sha512" => {
            let mut h = Sha512::new();
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(hex::encode(h.finalize()))
        }
        _ => {
            let mut h = Sha256::new();
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(hex::encode(h.finalize()))
        }
    }
}

pub fn open_file_in_os(file_path: &Path) {
    if !file_path.exists() {
        return;
    }
    #[cfg(windows)]
    {
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "start", "", &file_path.to_string_lossy()]);
        cmd.creation_flags(CREATE_NO_WINDOW);
        let _ = cmd.spawn();
    }
}

pub fn reveal_in_explorer(file_path: &Path) {
    #[cfg(windows)]
    {
        if file_path.exists() {
            let _ = Command::new("explorer")
                .args(["/select,", &file_path.to_string_lossy()])
                .spawn();
        } else if let Some(parent) = file_path.parent() {
            if parent.exists() {
                let _ = Command::new("explorer").arg(parent).spawn();
            }
        }
    }
}

pub fn trigger_power_action(action: &str, delay_sec: u32) {
    #[cfg(windows)]
    {
        let mut cmd = if action == "sleep" {
            let mut c = Command::new("rundll32.exe");
            c.args(["powrprof.dll,SetSuspendState", "0,1,0"]);
            c
        } else if action == "shutdown" {
            let mut c = Command::new("shutdown");
            c.args([
                "/s",
                "/t",
                &delay_sec.to_string(),
                "/c",
                "DG Download Manager: all downloads finished.",
            ]);
            c
        } else {
            return;
        };
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        let _ = cmd.spawn();
    }
}
