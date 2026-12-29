use crate::config::DEFAULT_USER_AGENT;
use crate::engine::http_engine::EngineUpdateCb;
use crate::engine::limiter::TokenBucketLimiter;
use crate::models::{now_unix_secs, DownloadItem, DownloadStatus, SegmentState};
use crate::utils::{is_non_video_feed_page, sanitize_filename};
use anyhow::{anyhow, Result};
use futures_util::StreamExt;
use parking_lot::Mutex;
use regex::Regex;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, COOKIE, REFERER, USER_AGENT};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use url::Url;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const GENERIC_YTDLP_NAMES: &[&str] = &[
    "download",
    "watch",
    "shorts",
    "live",
    "reel",
    "reels",
    "video",
    "videos",
    "status",
    "foryou",
    "www.youtube.com",
    "youtube.com",
    "m.youtube.com",
    "music.youtube.com",
    "youtu.be",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaFormatOption {
    pub format_id: String,
    pub label: String,
    pub ext: String,
    pub filesize: u64,
    pub resolution: String,
    pub fps: u32,
    pub vcodec: String,
    pub acodec: String,
    pub is_audio_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaInspection {
    pub url: String,
    pub title: String,
    pub duration: f64,
    pub uploader: String,
    pub formats: Vec<MediaFormatOption>,
    pub is_hls: bool,
}

fn find_in_path(exe_name: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let cand = dir.join(exe_name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

fn exe_dir() -> Option<PathBuf> {
    env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()))
}

fn candidate_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(cwd) = env::current_dir() {
        roots.push(cwd.clone());
        if let Some(p) = cwd.parent() {
            roots.push(p.to_path_buf());
        }
    }
    if let Some(mut dir) = exe_dir() {
        for _ in 0..4 {
            roots.push(dir.clone());
            let Some(p) = dir.parent() else {
                break;
            };
            dir = p.to_path_buf();
        }
    }
    roots
}

pub fn get_ffmpeg_executable() -> Option<PathBuf> {
    if let Some(dir) = exe_dir() {
        for cand in [dir.join("ffmpeg.exe"), dir.join("bin").join("ffmpeg.exe")] {
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    if let Some(p) = find_in_path("ffmpeg.exe") {
        return Some(p);
    }
    for base in candidate_roots() {
        let bin_dir = base
            .join(".venv")
            .join("Lib")
            .join("site-packages")
            .join("imageio_ffmpeg")
            .join("binaries");
        if let Ok(entries) = fs::read_dir(bin_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| n.starts_with("ffmpeg") && n.ends_with(".exe"))
                        .unwrap_or(false)
                {
                    return Some(p);
                }
            }
        }
    }
    None
}

pub fn has_ffmpeg() -> bool {
    get_ffmpeg_executable().is_some()
}

pub fn get_deno_executable() -> Option<PathBuf> {
    if let Some(dir) = exe_dir() {
        for cand in [dir.join("deno.exe"), dir.join("_internal").join("deno.exe")] {
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    if let Some(p) = find_in_path("deno.exe") {
        return Some(p);
    }
    for base in candidate_roots() {
        let cand = base.join(".venv").join("Scripts").join("deno.exe");
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

pub fn get_ytdlp_command() -> Option<(PathBuf, Vec<String>)> {
    if let Some(dir) = exe_dir() {
        for cand in [dir.join("yt-dlp.exe"), dir.join("bin").join("yt-dlp.exe")] {
            if cand.is_file() {
                return Some((cand, Vec::new()));
            }
        }
    }
    if let Some(p) = find_in_path("yt-dlp.exe") {
        return Some((p, Vec::new()));
    }
    for base in candidate_roots() {
        let cand = base.join(".venv").join("Scripts").join("yt-dlp.exe");
        if cand.is_file() {
            return Some((cand, Vec::new()));
        }
        let py = base.join(".venv").join("Scripts").join("python.exe");
        if py.is_file() {
            return Some((py, vec!["-m".to_string(), "yt_dlp".to_string()]));
        }
    }
    None
}

fn cookie_domain_for_url(url_str: &str) -> String {
    let host = Url::parse(url_str)
        .ok()
        .and_then(|u| u.host_str().map(|s| s.trim().to_lowercase()))
        .unwrap_or_default();
    if host.is_empty() {
        return ".youtube.com".to_string();
    }
    for prefix in ["www.", "m.", "mobile.", "music.", "old.", "new.", "np."] {
        if host.starts_with(prefix) && host.len() > prefix.len() {
            return format!(".{}", &host[prefix.len()..]);
        }
    }
    if host.contains('.') {
        format!(".{host}")
    } else {
        host
    }
}

fn write_temp_cookiefile(cookies_str: &str, url: &str) -> Option<PathBuf> {
    let raw = cookies_str.trim();
    if raw.is_empty() {
        return None;
    }
    let content = if raw.contains("# Netscape") || raw.contains("# HTTP Cookie File") {
        if raw.ends_with('\n') {
            raw.to_string()
        } else {
            format!("{raw}\n")
        }
    } else {
        let domain = cookie_domain_for_url(url);
        let mut lines = vec!["# Netscape HTTP Cookie File\n".to_string()];
        for pair in raw.split(';') {
            let pair = pair.trim();
            if let Some((name, val)) = pair.split_once('=') {
                let n = name.trim();
                let v = val.trim();
                if !n.is_empty() {
                    lines.push(format!("{domain}\tTRUE\t/\tTRUE\t0\t{n}\t{v}\n"));
                }
            }
        }
        if lines.len() <= 1 {
            return None;
        }
        lines.concat()
    };

    let tmp_path = env::temp_dir().join(format!(
        "dgdm_cookies_{}_{}.txt",
        std::process::id(),
        now_unix_secs().to_bits()
    ));
    if fs::write(&tmp_path, content).is_ok() {
        Some(tmp_path)
    } else {
        None
    }
}

fn build_headers(
    cookies: &str,
    user_agent: &str,
    referer: &str,
    extra: Option<&HashMap<String, String>>,
) -> HeaderMap {
    let mut headers = HeaderMap::new();
    let ua = if user_agent.is_empty() {
        DEFAULT_USER_AGENT
    } else {
        user_agent
    };
    if let Ok(v) = HeaderValue::from_str(ua) {
        headers.insert(USER_AGENT, v);
    }
    if let Some(map) = extra {
        for (k, v) in map {
            if let (Ok(hn), Ok(hv)) = (
                HeaderName::from_bytes(k.as_bytes()),
                HeaderValue::from_str(v),
            ) {
                headers.insert(hn, hv);
            }
        }
    }
    if !cookies.is_empty() {
        if let Ok(v) = HeaderValue::from_str(cookies) {
            headers.insert(COOKIE, v);
        }
    }
    if !referer.is_empty() {
        if let Ok(v) = HeaderValue::from_str(referer) {
            headers.insert(REFERER, v);
        }
    }
    headers
}

struct HlsVariant {
    bandwidth: u64,
    resolution: String,
    url: String,
}

fn parse_master_playlist(text: &str, base_url: &str) -> Vec<HlsVariant> {
    static BW_RE: OnceLock<Regex> = OnceLock::new();
    static RES_RE: OnceLock<Regex> = OnceLock::new();
    let bw_re = BW_RE.get_or_init(|| Regex::new(r"BANDWIDTH=(\d+)").unwrap());
    let res_re = RES_RE.get_or_init(|| Regex::new(r"RESOLUTION=([^\s,]+)").unwrap());

    let Ok(base) = Url::parse(base_url) else {
        return Vec::new();
    };
    let lines: Vec<&str> = text
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect();
    let mut variants = Vec::new();
    for i in 0..lines.len() {
        let line = lines[i];
        if line.starts_with("#EXT-X-STREAM-INF:") && i + 1 < lines.len() && !lines[i + 1].starts_with('#') {
            let bandwidth = bw_re
                .captures(line)
                .and_then(|c| c[1].parse::<u64>().ok())
                .unwrap_or(0);
            let resolution = res_re
                .captures(line)
                .map(|c| c[1].to_string())
                .unwrap_or_default();
            if let Ok(joined) = base.join(lines[i + 1]) {
                variants.push(HlsVariant {
                    bandwidth,
                    resolution,
                    url: joined.to_string(),
                });
            }
        }
    }
    variants.sort_by(|a, b| b.bandwidth.cmp(&a.bandwidth));
    variants
}

fn parse_media_playlist(text: &str, base_url: &str) -> (Vec<String>, Option<String>) {
    static MAP_RE: OnceLock<Regex> = OnceLock::new();
    let map_re = MAP_RE.get_or_init(|| Regex::new(r#"URI="([^"]+)""#).unwrap());
    let Ok(base) = Url::parse(base_url) else {
        return (Vec::new(), None);
    };
    let mut seg_urls = Vec::new();
    let mut init_url = None;
    for raw in text.lines() {
        let s = raw.trim();
        if s.is_empty() {
            continue;
        }
        if s.starts_with("#EXT-X-MAP:") {
            if let Some(caps) = map_re.captures(s) {
                if let Ok(u) = base.join(&caps[1]) {
                    init_url = Some(u.to_string());
                }
            }
        } else if !s.starts_with('#') {
            if let Ok(u) = base.join(s) {
                seg_urls.push(u.to_string());
            }
        }
    }
    (seg_urls, init_url)
}

fn build_ytdlp_common_args(
    url: &str,
    cookies: &str,
    user_agent: &str,
    referer: &str,
    proxy: &str,
) -> (Vec<String>, Option<PathBuf>) {
    let mut args = vec![
        "--no-warnings".to_string(),
        "--no-playlist".to_string(),
        "--playlist-end".to_string(),
        "1".to_string(),
        "--socket-timeout".to_string(),
        "25".to_string(),
        "--retries".to_string(),
        "5".to_string(),
        "--fragment-retries".to_string(),
        "5".to_string(),
        "--windows-filenames".to_string(),
        "--trim-filenames".to_string(),
        "160".to_string(),
        "--merge-output-format".to_string(),
        "mp4".to_string(),
        "--user-agent".to_string(),
        if user_agent.is_empty() {
            DEFAULT_USER_AGENT.to_string()
        } else {
            user_agent.to_string()
        },
    ];
    if !referer.is_empty() {
        args.push("--referer".to_string());
        args.push(referer.to_string());
    }
    if let Some(ff) = get_ffmpeg_executable() {
        args.push("--ffmpeg-location".to_string());
        args.push(ff.to_string_lossy().to_string());
    }
    if let Some(deno) = get_deno_executable() {
        args.push("--js-runtimes".to_string());
        args.push(format!("deno:{}", deno.to_string_lossy()));
    } else {
        args.push("--js-runtimes".to_string());
        args.push("deno".to_string());
    }
    let cookiefile = write_temp_cookiefile(cookies, url);
    if let Some(ref cf) = cookiefile {
        args.push("--cookies".to_string());
        args.push(cf.to_string_lossy().to_string());
    }
    if !proxy.is_empty() {
        args.push("--proxy".to_string());
        args.push(proxy.to_string());
    }
    (args, cookiefile)
}

fn should_retry_with_impersonate(err_text: &str) -> bool {
    let lower = err_text.to_lowercase();
    lower.contains("impersonat")
        || lower.contains("http error 403")
        || lower.contains("403: forbidden")
        || lower.contains("cloudflare")
}

pub struct MediaEngine {
    pub client: reqwest::Client,
    pub global_limiter: Arc<TokenBucketLimiter>,
    pub on_update: EngineUpdateCb,
}

impl MediaEngine {
    pub fn new(
        client: reqwest::Client,
        global_limiter: Arc<TokenBucketLimiter>,
        on_update: EngineUpdateCb,
    ) -> Self {
        Self {
            client,
            global_limiter,
            on_update,
        }
    }

    pub async fn inspect_url(
        &self,
        url: &str,
        cookies: &str,
        user_agent: &str,
        referer: &str,
    ) -> Result<MediaInspection> {
        let lower = url.split('?').next().unwrap_or("").to_lowercase();
        if lower.ends_with(".m3u8") {
            return self.inspect_hls(url, cookies, user_agent, referer).await;
        }
        let u = url.to_string();
        let c = cookies.to_string();
        let ua = user_agent.to_string();
        let r = referer.to_string();
        tokio::task::spawn_blocking(move || inspect_ytdlp_sync(&u, &c, &ua, &r)).await?
    }

    async fn inspect_hls(
        &self,
        url: &str,
        cookies: &str,
        user_agent: &str,
        referer: &str,
    ) -> Result<MediaInspection> {
        let headers = build_headers(cookies, user_agent, referer, None);
        let resp = self
            .client
            .get(url)
            .headers(headers)
            .timeout(Duration::from_secs(20))
            .send()
            .await?;
        let status = resp.status();
        if status.as_u16() >= 400 {
            return Err(anyhow!("HLS playlist returned HTTP {}", status.as_u16()));
        }
        let base_url = resp.url().to_string();
        let text = resp.text().await?;

        let variants = parse_master_playlist(&text, &base_url);
        let ffmpeg_ok = has_ffmpeg();
        let ext = if ffmpeg_ok { "mp4" } else { "ts" };
        let mut formats = Vec::new();
        if !variants.is_empty() {
            for v in variants {
                let res = if v.resolution.is_empty() {
                    "Stream".to_string()
                } else {
                    v.resolution.clone()
                };
                let bw_str = if v.bandwidth > 0 {
                    format!("{} kbps", v.bandwidth / 1000)
                } else {
                    String::new()
                };
                formats.push(MediaFormatOption {
                    format_id: v.url,
                    label: format!("{res} {bw_str} (HLS)").trim().to_string(),
                    ext: ext.to_string(),
                    filesize: 0,
                    resolution: res,
                    fps: 0,
                    vcodec: String::new(),
                    acodec: String::new(),
                    is_audio_only: false,
                });
            }
        } else {
            formats.push(MediaFormatOption {
                format_id: base_url.clone(),
                label: "Default Quality (HLS)".to_string(),
                ext: ext.to_string(),
                filesize: 0,
                resolution: "Auto".to_string(),
                fps: 0,
                vcodec: String::new(),
                acodec: String::new(),
                is_audio_only: false,
            });
        }

        let stem = Path::new(url.split('?').next().unwrap_or("hls_video"))
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("hls_video");
        Ok(MediaInspection {
            url: base_url,
            title: sanitize_filename(stem, "hls_video"),
            duration: 0.0,
            uploader: "HLS Stream".to_string(),
            formats,
            is_hls: true,
        })
    }

    pub async fn download_hls(
        &self,
        mut item: DownloadItem,
        cancel_token: CancellationToken,
    ) -> Result<()> {
        item.status = DownloadStatus::Probing;
        item.error_message.clear();
        (self.on_update)(item.clone(), true);

        let headers = build_headers(&item.cookies, &item.user_agent, &item.referer, Some(&item.headers));
        let mut playlist_url = if item.media_format_id.starts_with("http") {
            item.media_format_id.clone()
        } else {
            item.url.clone()
        };

        let resp = self
            .client
            .get(&playlist_url)
            .headers(headers.clone())
            .timeout(Duration::from_secs(20))
            .send()
            .await?;
        if resp.status().as_u16() >= 400 {
            return Err(anyhow!("HLS request failed with HTTP {}", resp.status().as_u16()));
        }
        playlist_url = resp.url().to_string();
        let mut text = resp.text().await?;

        let variants = parse_master_playlist(&text, &playlist_url);
        if let Some(first) = variants.first() {
            playlist_url = first.url.clone();
            let resp2 = self
                .client
                .get(&playlist_url)
                .headers(headers.clone())
                .timeout(Duration::from_secs(20))
                .send()
                .await?;
            if resp2.status().as_u16() >= 400 {
                return Err(anyhow!("HLS variant failed with HTTP {}", resp2.status().as_u16()));
            }
            playlist_url = resp2.url().to_string();
            text = resp2.text().await?;
        }

        let (mut seg_urls, init_url) = parse_media_playlist(&text, &playlist_url);
        if seg_urls.is_empty() {
            return Err(anyhow!("No media segments found in HLS playlist"));
        }
        if let Some(init) = init_url {
            seg_urls.insert(0, init);
        }

        fs::create_dir_all(&item.save_dir)?;
        let seg_dir = Path::new(&item.save_dir).join(format!(".dg_hls_{}", item.id));
        fs::create_dir_all(&seg_dir)?;

        let total_segs = seg_urls.len();
        item.total_size = total_segs as u64;
        item.segments = (0..total_segs)
            .map(|i| SegmentState {
                index: i,
                start: i as u64,
                end: i as i64,
                downloaded: 0,
                status: "pending".to_string(),
            })
            .collect();
        item.status = DownloadStatus::Downloading;
        (self.on_update)(item.clone(), true);

        let mut pending = Vec::new();
        let mut pre_done = 0usize;
        let mut pre_bytes = 0u64;
        for (idx, s_url) in seg_urls.into_iter().enumerate() {
            let part_file = seg_dir.join(format!("{idx:06}.seg"));
            if let Ok(meta) = fs::metadata(&part_file) {
                if meta.len() > 0 {
                    item.segments[idx].downloaded = 1;
                    item.segments[idx].status = "done".to_string();
                    pre_done += 1;
                    pre_bytes += meta.len();
                    continue;
                }
            }
            pending.push((idx, s_url));
        }

        let queue = Arc::new(Mutex::new(std::collections::VecDeque::from(pending)));
        let completed_segs = Arc::new(AtomicUsize::new(pre_done));
        let bytes_downloaded = Arc::new(AtomicU64::new(pre_bytes));
        let speed_window = Arc::new(AtomicU64::new(0));
        let segs_state = Arc::new(Mutex::new(item.segments.clone()));
        let per_item_limiter = Arc::new(TokenBucketLimiter::new(item.speed_limit_kbps));
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));

        let ticker_cancel = cancel_token.child_token();
        let ticker_cancel_task = ticker_cancel.clone();
        let ticker_cb = self.on_update.clone();
        let mut ticker_item = item.clone();
        let t_done = completed_segs.clone();
        let t_bytes = bytes_downloaded.clone();
        let t_win = speed_window.clone();
        let t_segs = segs_state.clone();

        let ticker_handle = tokio::spawn(async move {
            let mut last = Instant::now();
            let mut ema = 0.0f64;
            loop {
                tokio::select! {
                    _ = ticker_cancel_task.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_millis(350)) => {}
                }
                let now = Instant::now();
                let dt = now.duration_since(last).as_secs_f64().max(0.05);
                let win = t_win.swap(0, Ordering::Relaxed);
                let inst = win as f64 / dt;
                ema = if ema == 0.0 { inst } else { 0.45 * inst + 0.55 * ema };
                last = now;

                let done_c = t_done.load(Ordering::Relaxed);
                let total_b = t_bytes.load(Ordering::Relaxed);
                ticker_item.downloaded_size = done_c as u64;
                ticker_item.speed = ema;
                ticker_item.eta = if done_c > 0 && done_c < total_segs {
                    let avg = total_b as f64 / done_c as f64;
                    let rem = (total_segs - done_c) as f64 * avg;
                    rem / ema.max(1.0)
                } else {
                    -1.0
                };
                ticker_item.segments = t_segs.lock().clone();
                (ticker_cb)(ticker_item.clone(), false);
            }
        });

        let worker_count = item.connections.max(1).min(queue.lock().len().max(1));
        let mut workers = Vec::with_capacity(worker_count);
        for _ in 0..worker_count {
            let q = queue.clone();
            let c = self.client.clone();
            let hdrs = headers.clone();
            let s_dir = seg_dir.clone();
            let tok = cancel_token.clone();
            let p_lim = per_item_limiter.clone();
            let g_lim = self.global_limiter.clone();
            let done_c = completed_segs.clone();
            let bytes_c = bytes_downloaded.clone();
            let win_c = speed_window.clone();
            let segs_c = segs_state.clone();
            let errs_c = errors.clone();
            workers.push(tokio::spawn(async move {
                while !tok.is_cancelled() {
                    let next = { q.lock().pop_front() };
                    let Some((idx, s_url)) = next else {
                        return;
                    };
                    segs_c.lock()[idx].status = "active".to_string();
                    let out_path = s_dir.join(format!("{idx:06}.seg"));
                    let tmp_path = s_dir.join(format!("{idx:06}.tmp"));

                    let res: Result<()> = async {
                        let resp = c
                            .get(&s_url)
                            .headers(hdrs.clone())
                            .timeout(Duration::from_secs(30))
                            .send()
                            .await?;
                        if resp.status().as_u16() >= 400 {
                            return Err(anyhow!("Segment {idx} returned HTTP {}", resp.status().as_u16()));
                        }
                        let mut fh = File::create(&tmp_path)?;
                        let mut stream = resp.bytes_stream();
                        while let Some(chunk_res) = stream.next().await {
                            if tok.is_cancelled() {
                                return Ok(());
                            }
                            let chunk = chunk_res?;
                            p_lim.acquire(chunk.len()).await;
                            g_lim.acquire(chunk.len()).await;
                            fh.write_all(&chunk)?;
                            let len = chunk.len() as u64;
                            win_c.fetch_add(len, Ordering::Relaxed);
                            bytes_c.fetch_add(len, Ordering::Relaxed);
                        }
                        drop(fh);
                        if out_path.exists() {
                            let _ = fs::remove_file(&out_path);
                        }
                        fs::rename(&tmp_path, &out_path)?;
                        Ok(())
                    }
                    .await;

                    if tok.is_cancelled() {
                        segs_c.lock()[idx].status = "pending".to_string();
                        return;
                    }
                    match res {
                        Ok(()) => {
                            segs_c.lock()[idx].downloaded = 1;
                            segs_c.lock()[idx].status = "done".to_string();
                            done_c.fetch_add(1, Ordering::Relaxed);
                        }
                        Err(exc) => {
                            segs_c.lock()[idx].status = "error".to_string();
                            errs_c.lock().push(exc.to_string());
                            tok.cancel();
                            return;
                        }
                    }
                }
            }));
        }
        for w in workers {
            let _ = w.await;
        }
        ticker_cancel.cancel();
        let _ = ticker_handle.await;

        item.segments = segs_state.lock().clone();
        item.downloaded_size = completed_segs.load(Ordering::Relaxed) as u64;
        item.speed = 0.0;
        item.eta = -1.0;

        if let Some(first_err) = errors.lock().first().cloned() {
            return Err(anyhow!(first_err));
        }

        if (item.downloaded_size as usize) < total_segs {
            item.status = DownloadStatus::Paused;
            (self.on_update)(item, true);
            return Ok(());
        }

        item.status = DownloadStatus::Merging;
        (self.on_update)(item.clone(), true);

        let dest_path = item.full_path();
        let s_dir_clone = seg_dir.clone();
        let dest_clone = dest_path.clone();
        tokio::task::spawn_blocking(move || merge_hls_segments(&s_dir_clone, total_segs, &dest_clone))
            .await??;
        let _ = fs::remove_dir_all(&seg_dir);

        let final_bytes = fs::metadata(&dest_path)
            .map(|m| m.len())
            .unwrap_or_else(|_| bytes_downloaded.load(Ordering::Relaxed));
        item.total_size = final_bytes;
        item.downloaded_size = final_bytes;
        item.status = DownloadStatus::Completed;
        item.completed_at = now_unix_secs();
        item.eta = 0.0;
        (self.on_update)(item, true);
        Ok(())
    }

    pub async fn download_ytdlp(
        &self,
        mut item: DownloadItem,
        cancel_token: CancellationToken,
    ) -> Result<()> {
        if is_non_video_feed_page(&item.url) {
            return Err(anyhow!(
                "This URL points to a homepage/feed instead of a video. Open a specific video or post and try again."
            ));
        }

        item.status = DownloadStatus::Probing;
        item.error_message.clear();
        (self.on_update)(item.clone(), true);

        fs::create_dir_all(&item.save_dir)?;
        let item_arc = Arc::new(Mutex::new(item.clone()));
        let item_for_task = item_arc.clone();
        let on_update = self.on_update.clone();
        let tok = cancel_token.clone();

        let res = tokio::task::spawn_blocking(move || {
            run_ytdlp_download_sync(item_for_task, on_update, tok)
        })
        .await?;

        let mut latest = item_arc.lock().clone();
        match res {
            Ok(Some(final_file)) => {
                if !final_file.exists() || fs::metadata(&final_file).map(|m| m.len()).unwrap_or(0) == 0 {
                    return Err(anyhow!(
                        "No media file was downloaded. Check the URL or try selecting a format in Video Grabber."
                    ));
                }
                latest.filename = final_file
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&latest.filename)
                    .to_string();
                let sz = fs::metadata(&final_file).map(|m| m.len()).unwrap_or(0);
                latest.total_size = sz;
                latest.downloaded_size = sz;
                latest.speed = 0.0;
                latest.eta = 0.0;
                latest.status = DownloadStatus::Completed;
                latest.completed_at = now_unix_secs();
                (self.on_update)(latest, true);
                Ok(())
            }
            Ok(None) => {
                latest.speed = 0.0;
                latest.eta = -1.0;
                latest.status = DownloadStatus::Paused;
                (self.on_update)(latest, true);
                Ok(())
            }
            Err(e) => Err(e),
        }
    }
}

fn merge_hls_segments(seg_dir: &Path, total_segs: usize, dest_path: &Path) -> Result<()> {
    let concat_raw = seg_dir.join("joined.ts");
    {
        let mut out = File::create(&concat_raw)?;
        let mut buf = vec![0u8; 1024 * 1024];
        for i in 0..total_segs {
            let seg_path = seg_dir.join(format!("{i:06}.seg"));
            if seg_path.exists() {
                let mut src = File::open(&seg_path)?;
                loop {
                    let n = src.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    out.write_all(&buf[..n])?;
                }
            }
        }
    }

    let is_mp4 = dest_path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.eq_ignore_ascii_case("mp4"))
        .unwrap_or(false);
    if is_mp4 {
        if let Some(ffmpeg_exe) = get_ffmpeg_executable() {
            let mut cmd = Command::new(&ffmpeg_exe);
            cmd.args([
                "-y",
                "-i",
                &concat_raw.to_string_lossy(),
                "-c",
                "copy",
                "-bsf:a",
                "aac_adtstoasc",
                &dest_path.to_string_lossy(),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
            #[cfg(windows)]
            cmd.creation_flags(CREATE_NO_WINDOW);
            if let Ok(status) = cmd.status() {
                if status.success() && dest_path.exists() {
                    return Ok(());
                }
            }
        }
    }

    if dest_path.exists() {
        let _ = fs::remove_file(dest_path);
    }
    fs::rename(&concat_raw, dest_path)?;
    Ok(())
}

fn inspect_ytdlp_sync(
    url: &str,
    cookies: &str,
    user_agent: &str,
    referer: &str,
) -> Result<MediaInspection> {
    if is_non_video_feed_page(url) {
        return Err(anyhow!(
            "This URL points to a homepage/feed instead of a video. Open a specific video or post and try again."
        ));
    }
    let Some((bin, prefix_args)) = get_ytdlp_command() else {
        return Err(anyhow!(
            "yt-dlp executable was not found. Place yt-dlp.exe next to DGDownloadManager.exe or on PATH."
        ));
    };

    let (base_args, cookiefile) = build_ytdlp_common_args(url, cookies, user_agent, referer, "");
    let exec_inspect = |use_impersonate: bool| -> Result<serde_json::Value> {
        let mut cmd = Command::new(&bin);
        cmd.args(&prefix_args);
        cmd.args(&base_args);
        cmd.args(["--dump-single-json", "--skip-download"]);
        if use_impersonate {
            cmd.args(["--impersonate", "chrome"]);
        }
        cmd.arg(url);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let out = cmd.output()?;
        if !out.status.success() {
            let err_s = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(anyhow!(if err_s.is_empty() {
                "yt-dlp inspection failed".to_string()
            } else {
                err_s
            }));
        }
        let val: serde_json::Value = serde_json::from_slice(&out.stdout)?;
        Ok(val)
    };

    let info_res = match exec_inspect(false) {
        Ok(v) => Ok(v),
        Err(e) => {
            if should_retry_with_impersonate(&e.to_string()) {
                exec_inspect(true)
            } else {
                Err(e)
            }
        }
    };
    if let Some(cf) = cookiefile {
        let _ = fs::remove_file(cf);
    }

    let mut info = info_res?;
    if info.get("_type").and_then(|v| v.as_str()) == Some("playlist") {
        let first = info
            .get("entries")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.iter().find(|e| !e.is_null()).cloned())
            .ok_or_else(|| {
                anyhow!(
                    "No downloadable video was found at this URL. Open a specific video page and try again."
                )
            })?;
        info = first;
    }

    let mut formats = vec![
        MediaFormatOption {
            format_id: "bv*+ba/b".to_string(),
            label: "Best Video + Audio (Auto)".to_string(),
            ext: "mp4".to_string(),
            filesize: 0,
            resolution: "Best".to_string(),
            fps: 0,
            vcodec: String::new(),
            acodec: String::new(),
            is_audio_only: false,
        },
        MediaFormatOption {
            format_id: "bv*[height<=1080]+ba/b[height<=1080]/bv*+ba/b".to_string(),
            label: "Up to 1080p Full HD".to_string(),
            ext: "mp4".to_string(),
            filesize: 0,
            resolution: "1080p".to_string(),
            fps: 0,
            vcodec: String::new(),
            acodec: String::new(),
            is_audio_only: false,
        },
        MediaFormatOption {
            format_id: "bv*[height<=720]+ba/b[height<=720]/bv*+ba/b".to_string(),
            label: "Up to 720p HD".to_string(),
            ext: "mp4".to_string(),
            filesize: 0,
            resolution: "720p".to_string(),
            fps: 0,
            vcodec: String::new(),
            acodec: String::new(),
            is_audio_only: false,
        },
        MediaFormatOption {
            format_id: "ba/b".to_string(),
            label: "Audio Only (Best)".to_string(),
            ext: "m4a".to_string(),
            filesize: 0,
            resolution: String::new(),
            fps: 0,
            vcodec: String::new(),
            acodec: String::new(),
            is_audio_only: true,
        },
    ];

    let mut seen: std::collections::HashSet<String> =
        formats.iter().map(|f| f.format_id.clone()).collect();
    if let Some(raw_formats) = info.get("formats").and_then(|v| v.as_array()) {
        for rf in raw_formats.iter().rev() {
            let fid = rf.get("format_id").and_then(|v| v.as_str()).unwrap_or("");
            if fid.is_empty() || seen.contains(fid) {
                continue;
            }
            let vcodec = rf.get("vcodec").and_then(|v| v.as_str()).unwrap_or("none");
            let acodec = rf.get("acodec").and_then(|v| v.as_str()).unwrap_or("none");
            if vcodec == "none" && acodec == "none" {
                continue;
            }
            let ext = rf.get("ext").and_then(|v| v.as_str()).unwrap_or("mp4");
            let height = rf.get("height").and_then(|v| v.as_u64());
            let res = if let Some(h) = height {
                format!("{h}p")
            } else {
                rf.get("resolution")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| if vcodec == "none" { "Audio" } else { "Video" }.to_string())
            };
            let fps = rf.get("fps").and_then(|v| v.as_f64()).unwrap_or(0.0) as u32;
            let size = rf
                .get("filesize")
                .or_else(|| rf.get("filesize_approx"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let note = rf.get("format_note").and_then(|v| v.as_str()).unwrap_or("");
            let is_audio = vcodec == "none";
            let tag = if is_audio {
                "Audio"
            } else if acodec != "none" {
                "Video+Audio"
            } else {
                "Video-only"
            };
            let selected_fid = if is_audio || acodec != "none" {
                fid.to_string()
            } else {
                format!("{fid}+ba/{fid}")
            };
            if seen.contains(&selected_fid) {
                continue;
            }
            let label = if note.is_empty() {
                format!("{res} {} [{tag}]", ext.to_uppercase())
            } else {
                format!("{res} {} [{tag}] ({note})", ext.to_uppercase())
            };
            formats.push(MediaFormatOption {
                format_id: selected_fid.clone(),
                label,
                ext: if !is_audio && acodec == "none" {
                    "mp4".to_string()
                } else {
                    ext.to_string()
                },
                filesize: size,
                resolution: res,
                fps,
                vcodec: vcodec.to_string(),
                acodec: acodec.to_string(),
                is_audio_only: is_audio,
            });
            seen.insert(selected_fid);
            if formats.len() >= 24 {
                break;
            }
        }
    }

    let title = sanitize_filename(
        info.get("title").and_then(|v| v.as_str()).unwrap_or("video"),
        "video",
    );
    let duration = info.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let uploader = info
        .get("uploader")
        .or_else(|| info.get("extractor_key"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    Ok(MediaInspection {
        url: url.to_string(),
        title,
        duration,
        uploader,
        formats,
        is_hls: false,
    })
}

fn run_ytdlp_download_sync(
    item_arc: Arc<Mutex<DownloadItem>>,
    on_update: EngineUpdateCb,
    cancel_token: CancellationToken,
) -> Result<Option<PathBuf>> {
    let Some((bin, prefix_args)) = get_ytdlp_command() else {
        return Err(anyhow!(
            "yt-dlp executable was not found. Place yt-dlp.exe next to DGDownloadManager.exe or on PATH."
        ));
    };

    let item_snap = item_arc.lock().clone();
    let mut requested_fmt = item_snap.media_format_id.trim().to_string();
    if requested_fmt.is_empty() || requested_fmt == "bestvideo+bestaudio/best" {
        requested_fmt = "bv*+ba/b".to_string();
    }

    let raw_stem = Path::new(&item_snap.filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let raw_ext = Path::new(&item_snap.filename)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| format!(".{}", s.to_lowercase()))
        .unwrap_or_default();
    let is_media_ext = matches!(
        raw_ext.as_str(),
        ".mp4" | ".mkv" | ".webm" | ".avi" | ".mov" | ".flv" | ".wmv" | ".m4v" | ".ts"
            | ".mp3" | ".flac" | ".wav" | ".aac" | ".ogg" | ".opus" | ".m4a"
    );
    let stem = if item_snap.filename.is_empty()
        || GENERIC_YTDLP_NAMES.contains(&item_snap.filename.to_lowercase().as_str())
        || GENERIC_YTDLP_NAMES.contains(&raw_stem.to_lowercase().as_str())
        || !is_media_ext
    {
        "%(title)s"
    } else {
        raw_stem
    };
    let outtmpl = Path::new(&item_snap.save_dir)
        .join(format!("{stem}.%(ext)s"))
        .to_string_lossy()
        .to_string();

    let (base_args, cookiefile) = build_ytdlp_common_args(
        &item_snap.url,
        &item_snap.cookies,
        &item_snap.user_agent,
        &item_snap.referer,
        &item_snap.proxy,
    );

    let run_once = |fmt: &str, use_impersonate: bool| -> Result<Option<PathBuf>> {
        let mut cmd = Command::new(&bin);
        cmd.args(&prefix_args);
        cmd.args(&base_args);
        cmd.args([
            "-f",
            fmt,
            "-o",
            &outtmpl,
            "--continue",
            "--concurrent-fragments",
            &item_snap.connections.clamp(1, 4).to_string(),
            "--newline",
            "--progress",
            "--progress-template",
            "download:DGDM_PROG:%(progress.downloaded_bytes|0)s|%(progress.total_bytes|0)s|%(progress.total_bytes_estimate|0)s|%(progress.speed|0)s|%(progress.eta|-1)s|%(info.title|)s",
            "--print",
            "after_move:DGDM_FILE:%(filepath)s",
        ]);
        if item_snap.speed_limit_kbps > 0 {
            cmd.args(["-r", &format!("{}K", item_snap.speed_limit_kbps)]);
        }
        if use_impersonate {
            cmd.args(["--impersonate", "chrome"]);
        }
        cmd.arg(&item_snap.url);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd.spawn()?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let err_buf = Arc::new(Mutex::new(String::new()));
        let err_clone = err_buf.clone();
        let err_thread = std::thread::spawn(move || {
            if let Some(se) = stderr {
                let reader = BufReader::new(se);
                for line in reader.lines().map_while(Result::ok) {
                    let mut buf = err_clone.lock();
                    if buf.len() < 4096 {
                        if !buf.is_empty() {
                            buf.push('\n');
                        }
                        buf.push_str(&line);
                    }
                }
            }
        });

        let mut final_file: Option<PathBuf> = None;
        let mut last_push = Instant::now();

        if let Some(so) = stdout {
            let reader = BufReader::new(so);
            for line in reader.lines().map_while(Result::ok) {
                if cancel_token.is_cancelled() {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = err_thread.join();
                    return Ok(None);
                }
                if let Some(rest) = line.strip_prefix("DGDM_PROG:") {
                    let parts: Vec<&str> = rest.splitn(6, '|').collect();
                    if parts.len() >= 5 {
                        let dl = parts[0].parse::<f64>().unwrap_or(0.0).max(0.0) as u64;
                        let tot = parts[1].parse::<f64>().unwrap_or(0.0).max(0.0) as u64;
                        let est = parts[2].parse::<f64>().unwrap_or(0.0).max(0.0) as u64;
                        let spd = parts[3].parse::<f64>().unwrap_or(0.0).max(0.0);
                        let eta = parts[4].parse::<f64>().unwrap_or(-1.0);

                        let mut item_guard = item_arc.lock();
                        item_guard.status = DownloadStatus::Downloading;
                        if tot > 0 || est > 0 {
                            item_guard.total_size = if tot > 0 { tot } else { est };
                        }
                        item_guard.downloaded_size = dl;
                        item_guard.speed = spd;
                        item_guard.eta = eta;
                        if let Some(title) = parts.get(5) {
                            let t = title.trim();
                            if !t.is_empty()
                                && GENERIC_YTDLP_NAMES
                                    .contains(&item_guard.filename.to_lowercase().as_str())
                            {
                                item_guard.filename = format!("{}.mp4", sanitize_filename(t, "video"));
                            }
                        }
                        if last_push.elapsed() >= Duration::from_millis(350) {
                            last_push = Instant::now();
                            on_update(item_guard.clone(), false);
                        }
                    }
                } else if let Some(fpath) = line.strip_prefix("DGDM_FILE:") {
                    let trimmed = fpath.trim();
                    if !trimmed.is_empty() {
                        final_file = Some(PathBuf::from(trimmed));
                    }
                } else if line.contains("[Merger]") || line.contains("[ExtractAudio]") {
                    let mut item_guard = item_arc.lock();
                    item_guard.status = DownloadStatus::Merging;
                    on_update(item_guard.clone(), false);
                }
            }
        }

        if cancel_token.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            let _ = err_thread.join();
            return Ok(None);
        }

        let status = child.wait()?;
        let _ = err_thread.join();
        if !status.success() {
            let err_s = err_buf.lock().trim().to_string();
            return Err(anyhow!(if err_s.is_empty() {
                format!("yt-dlp exited with status {}", status)
            } else {
                err_s
            }));
        }
        Ok(final_file)
    };

    let res = match run_once(&requested_fmt, false) {
        Ok(v) => Ok(v),
        Err(exc) => {
            let msg = exc.to_string();
            let fallback_fmt = "bv*+ba/b/best";
            if msg.contains("Requested format is not available") && requested_fmt != fallback_fmt {
                run_once(fallback_fmt, false)
            } else if should_retry_with_impersonate(&msg) {
                run_once(&requested_fmt, true)
            } else {
                Err(exc)
            }
        }
    };

    if let Some(cf) = cookiefile {
        let _ = fs::remove_file(cf);
    }
    res
}
