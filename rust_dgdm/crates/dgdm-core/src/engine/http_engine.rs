use crate::config::DEFAULT_USER_AGENT;
use crate::engine::limiter::TokenBucketLimiter;
use crate::models::{now_unix_secs, DownloadItem, DownloadStatus, SegmentState};
use crate::utils::{compute_file_checksum, detect_category, infer_filename_from_url};
use anyhow::{anyhow, Result};
use futures_util::StreamExt;
use parking_lot::Mutex;
use regex::Regex;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, ACCEPT_ENCODING, COOKIE, RANGE, REFERER, USER_AGENT};
use reqwest::Proxy;
use std::fs::{self, File, OpenOptions};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

#[cfg(windows)]
use std::os::windows::fs::FileExt;

const MIN_SEGMENT_SIZE: u64 = 256 * 1024;
const MIN_STEAL_REMAINING: u64 = 512 * 1024;

#[derive(Debug, Clone)]
pub struct ProbeResult {
    pub final_url: String,
    pub total_size: u64,
    pub resume_supported: bool,
    pub filename: String,
    pub content_type: String,
    pub etag: String,
    pub last_modified: String,
    pub status_code: u16,
}

pub type EngineUpdateCb = Arc<dyn Fn(DownloadItem, bool) + Send + Sync>;

fn build_headers(item: &DownloadItem, extra: Option<(&str, &str)>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    let ua = if item.user_agent.is_empty() {
        DEFAULT_USER_AGENT
    } else {
        item.user_agent.as_str()
    };
    if let Ok(v) = HeaderValue::from_str(ua) {
        headers.insert(USER_AGENT, v);
    }
    headers.insert(ACCEPT, HeaderValue::from_static("*/*"));
    headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("identity"));

    for (k, v) in &item.headers {
        let lower = k.to_lowercase();
        if matches!(lower.as_str(), "host" | "content-length" | "range") {
            continue;
        }
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            headers.insert(hn, hv);
        }
    }
    if !item.referer.is_empty() {
        if let Ok(v) = HeaderValue::from_str(&item.referer) {
            headers.insert(REFERER, v);
        }
    }
    if !item.cookies.is_empty() {
        if let Ok(v) = HeaderValue::from_str(&item.cookies) {
            headers.insert(COOKIE, v);
        }
    }
    if let Some((ek, ev)) = extra {
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(ek.as_bytes()),
            HeaderValue::from_str(ev),
        ) {
            headers.insert(hn, hv);
        }
    }
    headers
}

fn parse_content_range_total(header_val: &str) -> u64 {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?i)bytes\s+\d+-\d+/(\d+)").unwrap());
    re.captures(header_val)
        .and_then(|c| c[1].parse::<u64>().ok())
        .unwrap_or(0)
}

fn client_for_proxy(default_client: &reqwest::Client, proxy_url: &str) -> Result<reqwest::Client> {
    if proxy_url.trim().is_empty() {
        return Ok(default_client.clone());
    }
    let proxy = Proxy::all(proxy_url.trim())?;
    Ok(reqwest::Client::builder()
        .proxy(proxy)
        .connect_timeout(Duration::from_secs(20))
        .build()?)
}

fn write_at_offset(file: &File, offset: u64, data: &[u8]) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let mut written = 0usize;
        while written < data.len() {
            let n = file.seek_write(&data[written..], offset + written as u64)?;
            if n == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WriteZero,
                    "seek_write returned 0",
                ));
            }
            written += n;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        use std::io::{Seek, SeekFrom, Write};
        let mut f = file;
        f.seek(SeekFrom::Start(offset))?;
        f.write_all(data)
    }
}

pub struct HttpDownloadEngine {
    pub client: reqwest::Client,
    pub global_limiter: Arc<TokenBucketLimiter>,
    pub on_update: EngineUpdateCb,
    pub max_retries: usize,
}

impl HttpDownloadEngine {
    pub fn new(
        client: reqwest::Client,
        global_limiter: Arc<TokenBucketLimiter>,
        on_update: EngineUpdateCb,
        max_retries: usize,
    ) -> Self {
        Self {
            client,
            global_limiter,
            on_update,
            max_retries,
        }
    }

    pub async fn probe(&self, item: &DownloadItem, timeout_sec: u64) -> Result<ProbeResult> {
        let client = client_for_proxy(&self.client, &item.proxy)?;
        let timeout = Duration::from_secs(timeout_sec.max(5));
        let headers = build_headers(item, None);

        let mut final_url = item.url.clone();
        let mut total_size = 0u64;
        let mut resume_supported = false;
        let mut content_disp = String::new();
        let mut content_type = String::new();
        let mut etag = String::new();
        let mut last_modified = String::new();
        let mut status_code = 0u16;

        let mut req = client.head(&item.url).headers(headers).timeout(timeout);
        if !item.auth_user.is_empty() {
            req = req.basic_auth(&item.auth_user, Some(&item.auth_pass));
        }
        if let Ok(resp) = req.send().await {
            status_code = resp.status().as_u16();
            final_url = resp.url().to_string();
            if status_code < 400 {
                total_size = resp
                    .headers()
                    .get("content-length")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                let accept_ranges = resp
                    .headers()
                    .get("accept-ranges")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_lowercase();
                resume_supported = accept_ranges.contains("bytes") && total_size > 0;
                content_disp = resp
                    .headers()
                    .get("content-disposition")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                content_type = resp
                    .headers()
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                etag = resp
                    .headers()
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                last_modified = resp
                    .headers()
                    .get("last-modified")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
            }
        }

        if !resume_supported || total_size == 0 {
            let range_headers = build_headers(item, Some((RANGE.as_str(), "bytes=0-0")));
            let mut req2 = client
                .get(&final_url)
                .headers(range_headers)
                .timeout(timeout);
            if !item.auth_user.is_empty() {
                req2 = req2.basic_auth(&item.auth_user, Some(&item.auth_pass));
            }
            match req2.send().await {
                Ok(resp) => {
                    status_code = resp.status().as_u16();
                    final_url = resp.url().to_string();
                    if let Some(v) = resp.headers().get("content-disposition").and_then(|v| v.to_str().ok()) {
                        content_disp = v.to_string();
                    }
                    if let Some(v) = resp.headers().get("content-type").and_then(|v| v.to_str().ok()) {
                        content_type = v.to_string();
                    }
                    if let Some(v) = resp.headers().get("etag").and_then(|v| v.to_str().ok()) {
                        etag = v.to_string();
                    }
                    if let Some(v) = resp.headers().get("last-modified").and_then(|v| v.to_str().ok()) {
                        last_modified = v.to_string();
                    }
                    if status_code == 206 {
                        let cr = resp
                            .headers()
                            .get("content-range")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("");
                        let parsed_total = parse_content_range_total(cr);
                        if parsed_total > 0 {
                            total_size = parsed_total;
                        }
                        resume_supported = true;
                    } else if status_code < 400 && total_size == 0 {
                        total_size = resp
                            .headers()
                            .get("content-length")
                            .and_then(|v| v.to_str().ok())
                            .and_then(|s| s.parse::<u64>().ok())
                            .unwrap_or(0);
                    }
                }
                Err(exc) => {
                    if status_code == 0 {
                        return Err(anyhow!("Probe failed: {exc}"));
                    }
                }
            }
        }

        let filename = infer_filename_from_url(&final_url, &content_disp, &content_type);
        Ok(ProbeResult {
            final_url,
            total_size,
            resume_supported,
            filename,
            content_type,
            etag,
            last_modified,
            status_code,
        })
    }

    pub fn create_segments(total_size: u64, connections: usize) -> Vec<SegmentState> {
        if total_size == 0 || connections <= 1 {
            return vec![SegmentState {
                index: 0,
                start: 0,
                end: if total_size > 0 {
                    (total_size - 1) as i64
                } else {
                    -1
                },
                downloaded: 0,
                status: "pending".to_string(),
            }];
        }
        let max_segs = connections.min((total_size / MIN_SEGMENT_SIZE).max(1) as usize).max(1);
        let chunk = total_size / max_segs as u64;
        let mut segments = Vec::with_capacity(max_segs);
        let mut offset = 0u64;
        for i in 0..max_segs {
            let end = if i == max_segs - 1 {
                total_size - 1
            } else {
                offset + chunk - 1
            };
            segments.push(SegmentState {
                index: i,
                start: offset,
                end: end as i64,
                downloaded: 0,
                status: "pending".to_string(),
            });
            offset = end + 1;
        }
        segments
    }

    fn acquire_next_segment(segments: &mut Vec<SegmentState>) -> Option<usize> {
        for (idx, seg) in segments.iter_mut().enumerate() {
            if matches!(seg.status.as_str(), "pending" | "error") && seg.remaining() > 0 {
                seg.status = "active".to_string();
                return Some(idx);
            }
        }
        let mut best_idx = None;
        let mut best_rem = 0u64;
        for (idx, seg) in segments.iter().enumerate() {
            let rem = seg.remaining();
            if seg.status == "active" && rem >= MIN_STEAL_REMAINING && rem > best_rem {
                best_rem = rem;
                best_idx = Some(idx);
            }
        }
        let b_idx = best_idx?;
        let mid = segments[b_idx].current_offset() + (segments[b_idx].remaining() / 2);
        let old_end = segments[b_idx].end;
        segments[b_idx].end = mid as i64;
        let new_idx = segments.len();
        segments.push(SegmentState {
            index: new_idx,
            start: mid + 1,
            end: old_end,
            downloaded: 0,
            status: "active".to_string(),
        });
        Some(new_idx)
    }

    pub async fn download(
        &self,
        mut item: DownloadItem,
        cancel_token: CancellationToken,
    ) -> Result<()> {
        item.status = DownloadStatus::Probing;
        item.error_message.clear();
        (self.on_update)(item.clone(), true);

        fs::create_dir_all(&item.save_dir)?;
        let mut part_path = Path::new(&item.save_dir).join(format!("{}.dgpart", item.filename));

        let probe = self.probe(&item, 20).await?;
        if probe.status_code >= 400 {
            return Err(anyhow!("Server returned HTTP {}", probe.status_code));
        }
        item.final_url = probe.final_url;
        if (item.filename == "download" || item.filename.is_empty()) && !probe.filename.is_empty() {
            item.filename = probe.filename;
            if item.category == "General" {
                item.category = detect_category(&item.filename, &item.url);
            }
            part_path = Path::new(&item.save_dir).join(format!("{}.dgpart", item.filename));
        }

        let can_reuse = !item.segments.is_empty()
            && part_path.exists()
            && probe.resume_supported
            && item.total_size == probe.total_size
            && probe.total_size > 0
            && (item.etag.is_empty() || probe.etag.is_empty() || item.etag == probe.etag)
            && (item.last_modified.is_empty()
                || probe.last_modified.is_empty()
                || item.last_modified == probe.last_modified);

        item.total_size = probe.total_size;
        item.resume_supported = probe.resume_supported;
        item.etag = probe.etag;
        item.last_modified = probe.last_modified;

        if can_reuse {
            for seg in &mut item.segments {
                if seg.status != "done" {
                    seg.status = "pending".to_string();
                }
            }
            item.downloaded_size = item.segments.iter().map(|s| s.downloaded).sum();
        } else {
            item.downloaded_size = 0;
            let conns = if item.resume_supported {
                item.connections.max(1)
            } else {
                1
            };
            item.segments = Self::create_segments(item.total_size, conns);
            let f = File::create(&part_path)?;
            if item.total_size > 0 {
                f.set_len(item.total_size)?;
            }
        }

        if cancel_token.is_cancelled() {
            return Ok(());
        }

        item.status = DownloadStatus::Downloading;
        (self.on_update)(item.clone(), true);

        let client = client_for_proxy(&self.client, &item.proxy)?;
        let shared_file = Arc::new(
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(&part_path)?,
        );
        let per_item_limiter = Arc::new(TokenBucketLimiter::new(item.speed_limit_kbps));
        let downloaded_atomic = Arc::new(AtomicU64::new(item.downloaded_size));
        let speed_window = Arc::new(AtomicU64::new(0));
        let segments_state = Arc::new(Mutex::new(item.segments.clone()));
        let errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let item_arc = Arc::new(item.clone());

        let ticker_cancel = cancel_token.child_token();
        let ticker_cancel_task = ticker_cancel.clone();
        let ticker_item = item.clone();
        let ticker_dl = downloaded_atomic.clone();
        let ticker_win = speed_window.clone();
        let ticker_segs = segments_state.clone();
        let ticker_cb = self.on_update.clone();

        let ticker_handle = tokio::spawn(async move {
            let mut last_tick = Instant::now();
            let mut last_persist = last_tick;
            let mut ema_speed = 0.0f64;
            let mut snap = ticker_item;
            loop {
                tokio::select! {
                    _ = ticker_cancel_task.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_millis(350)) => {}
                }
                let now = Instant::now();
                let dt = now.duration_since(last_tick).as_secs_f64().max(0.05);
                let bytes_win = ticker_win.swap(0, Ordering::Relaxed);
                let inst_speed = bytes_win as f64 / dt;
                ema_speed = if ema_speed == 0.0 {
                    inst_speed
                } else {
                    0.45 * inst_speed + 0.55 * ema_speed
                };
                last_tick = now;

                snap.downloaded_size = ticker_dl.load(Ordering::Relaxed);
                snap.speed = ema_speed;
                snap.eta = if snap.total_size > 0 && ema_speed > 1.0 {
                    snap.total_size.saturating_sub(snap.downloaded_size) as f64 / ema_speed
                } else {
                    -1.0
                };
                snap.segments = ticker_segs.lock().clone();

                let should_persist = now.duration_since(last_persist).as_secs_f64() >= 1.5;
                if should_persist {
                    last_persist = now;
                }
                (ticker_cb)(snap.clone(), should_persist);
            }
        });

        if !item.resume_supported || item.total_size == 0 {
            let res = run_single_stream(
                &client,
                &item_arc,
                &shared_file,
                &segments_state,
                &per_item_limiter,
                &self.global_limiter,
                &downloaded_atomic,
                &speed_window,
                &cancel_token,
            )
            .await;
            if let Err(e) = res {
                errors.lock().push(e.to_string());
            }
        } else {
            let worker_count = item.connections.max(1).min(segments_state.lock().len().max(1));
            let mut handles = Vec::with_capacity(worker_count);
            for _ in 0..worker_count {
                let c = client.clone();
                let it = item_arc.clone();
                let f = shared_file.clone();
                let segs = segments_state.clone();
                let p_lim = per_item_limiter.clone();
                let g_lim = self.global_limiter.clone();
                let dl_a = downloaded_atomic.clone();
                let sp_w = speed_window.clone();
                let tok = cancel_token.clone();
                let errs = errors.clone();
                let max_retries = self.max_retries;
                handles.push(tokio::spawn(async move {
                    run_segment_worker(
                        c,
                        it,
                        f,
                        segs,
                        p_lim,
                        g_lim,
                        dl_a,
                        sp_w,
                        tok,
                        errs,
                        max_retries,
                    )
                    .await;
                }));
            }
            for h in handles {
                let _ = h.await;
            }
        }

        ticker_cancel.cancel();
        let _ = ticker_handle.await;

        drop(shared_file);
        item.segments = segments_state.lock().clone();
        item.downloaded_size = downloaded_atomic.load(Ordering::Relaxed);
        item.speed = 0.0;
        item.eta = -1.0;

        if let Some(first_err) = errors.lock().first().cloned() {
            return Err(anyhow!(first_err));
        }

        let all_done = item.segments.iter().all(|s| s.status == "done");
        if !all_done {
            item.status = DownloadStatus::Paused;
            (self.on_update)(item, true);
            return Ok(());
        }

        let final_dest = item.full_path();
        if final_dest.exists() {
            let _ = fs::remove_file(&final_dest);
        }
        fs::rename(&part_path, &final_dest)?;

        if !item.checksum_expected.trim().is_empty() {
            let dest_clone = final_dest.clone();
            let algo_clone = item.checksum_algo.clone();
            let actual = tokio::task::spawn_blocking(move || {
                compute_file_checksum(&dest_clone, &algo_clone)
            })
            .await??;
            item.checksum_actual = actual.clone();
            if actual.to_lowercase() != item.checksum_expected.trim().to_lowercase() {
                item.status = DownloadStatus::Error;
                item.error_message = format!(
                    "Checksum mismatch ({}): expected {}, got {}",
                    item.checksum_algo, item.checksum_expected, actual
                );
                (self.on_update)(item, true);
                return Ok(());
            }
        }

        if item.total_size == 0 {
            item.total_size = item.downloaded_size;
        }
        item.status = DownloadStatus::Completed;
        item.completed_at = now_unix_secs();
        item.eta = 0.0;
        (self.on_update)(item, true);
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_segment_worker(
    client: reqwest::Client,
    item: Arc<DownloadItem>,
    file: Arc<File>,
    segments_state: Arc<Mutex<Vec<SegmentState>>>,
    per_item_limiter: Arc<TokenBucketLimiter>,
    global_limiter: Arc<TokenBucketLimiter>,
    downloaded_atomic: Arc<AtomicU64>,
    speed_window: Arc<AtomicU64>,
    cancel_token: CancellationToken,
    errors: Arc<Mutex<Vec<String>>>,
    max_retries: usize,
) {
    let target_url = if item.final_url.is_empty() {
        item.url.as_str()
    } else {
        item.final_url.as_str()
    };

    while !cancel_token.is_cancelled() {
        let seg_idx = {
            let mut segs = segments_state.lock();
            HttpDownloadEngine::acquire_next_segment(&mut segs)
        };
        let Some(idx) = seg_idx else {
            return;
        };

        let mut attempt = 0usize;
        while attempt <= max_retries && !cancel_token.is_cancelled() {
            let (req_start, req_end, remaining) = {
                let segs = segments_state.lock();
                let s = &segs[idx];
                (s.current_offset(), s.end, s.remaining())
            };
            if remaining == 0 || req_end < 0 {
                segments_state.lock()[idx].status = "done".to_string();
                break;
            }

            let range_val = format!("bytes={req_start}-{req_end}");
            let headers = build_headers(&item, Some((RANGE.as_str(), &range_val)));
            let mut req = client
                .get(target_url)
                .headers(headers)
                .timeout(Duration::from_secs(300));
            if !item.auth_user.is_empty() {
                req = req.basic_auth(&item.auth_user, Some(&item.auth_pass));
            }

            let step_res: Result<()> = async {
                let resp = req.send().await?;
                let code = resp.status().as_u16();
                if code != 200 && code != 206 {
                    return Err(anyhow!("HTTP {code} for range {req_start}-{req_end}"));
                }
                if code == 200 && req_start > 0 {
                    return Err(anyhow!("Server ignored Range header during resume"));
                }

                let mut stream = resp.bytes_stream();
                while let Some(chunk_res) = stream.next().await {
                    if cancel_token.is_cancelled() {
                        segments_state.lock()[idx].status = "pending".to_string();
                        return Ok(());
                    }
                    let mut chunk = chunk_res?;
                    let (cur_off, cur_end) = {
                        let segs = segments_state.lock();
                        let s = &segs[idx];
                        (s.current_offset(), s.end as u64)
                    };
                    if cur_off > cur_end {
                        break;
                    }
                    let allowed = (cur_end - cur_off + 1) as usize;
                    if chunk.len() > allowed {
                        chunk = chunk.slice(..allowed);
                    }

                    per_item_limiter.acquire(chunk.len()).await;
                    global_limiter.acquire(chunk.len()).await;

                    let (cur_off2, cur_end2) = {
                        let segs = segments_state.lock();
                        let s = &segs[idx];
                        (s.current_offset(), s.end as u64)
                    };
                    if cur_off2 > cur_end2 {
                        break;
                    }
                    let allowed2 = (cur_end2 - cur_off2 + 1) as usize;
                    let slice = if chunk.len() > allowed2 {
                        &chunk[..allowed2]
                    } else {
                        &chunk[..]
                    };
                    write_at_offset(&file, cur_off2, slice)?;
                    let len = slice.len() as u64;
                    segments_state.lock()[idx].downloaded += len;
                    downloaded_atomic.fetch_add(len, Ordering::Relaxed);
                    speed_window.fetch_add(len, Ordering::Relaxed);

                    if cur_off2 + len > cur_end2 {
                        break;
                    }
                }
                Ok(())
            }
            .await;

            if cancel_token.is_cancelled() {
                segments_state.lock()[idx].status = "pending".to_string();
                return;
            }

            match step_res {
                Ok(()) => {
                    let rem_after = segments_state.lock()[idx].remaining();
                    if rem_after == 0 {
                        segments_state.lock()[idx].status = "done".to_string();
                        break;
                    }
                    attempt += 1;
                    if attempt > max_retries {
                        segments_state.lock()[idx].status = "error".to_string();
                        errors
                            .lock()
                            .push("Stream ended prematurely before segment end".to_string());
                        cancel_token.cancel();
                        return;
                    }
                    let backoff = (0.75 * (2f64.powi((attempt - 1) as i32))).min(8.0);
                    tokio::time::sleep(Duration::from_secs_f64(backoff)).await;
                }
                Err(exc) => {
                    attempt += 1;
                    if attempt > max_retries {
                        segments_state.lock()[idx].status = "error".to_string();
                        errors.lock().push(exc.to_string());
                        cancel_token.cancel();
                        return;
                    }
                    let backoff = (0.75 * (2f64.powi((attempt - 1) as i32))).min(8.0);
                    tokio::time::sleep(Duration::from_secs_f64(backoff)).await;
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_single_stream(
    client: &reqwest::Client,
    item: &Arc<DownloadItem>,
    file: &Arc<File>,
    segments_state: &Arc<Mutex<Vec<SegmentState>>>,
    per_item_limiter: &Arc<TokenBucketLimiter>,
    global_limiter: &Arc<TokenBucketLimiter>,
    downloaded_atomic: &Arc<AtomicU64>,
    speed_window: &Arc<AtomicU64>,
    cancel_token: &CancellationToken,
) -> Result<()> {
    let target_url = if item.final_url.is_empty() {
        item.url.as_str()
    } else {
        item.final_url.as_str()
    };
    let headers = build_headers(item, None);
    let mut req = client
        .get(target_url)
        .headers(headers)
        .timeout(Duration::from_secs(600));
    if !item.auth_user.is_empty() {
        req = req.basic_auth(&item.auth_user, Some(&item.auth_pass));
    }

    {
        let mut segs = segments_state.lock();
        segs[0].status = "active".to_string();
        segs[0].downloaded = 0;
    }
    downloaded_atomic.store(0, Ordering::Relaxed);

    let resp = req.send().await?;
    let code = resp.status().as_u16();
    if code >= 400 {
        return Err(anyhow!("HTTP {code}"));
    }

    let mut offset = 0u64;
    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        if cancel_token.is_cancelled() {
            segments_state.lock()[0].status = "pending".to_string();
            return Ok(());
        }
        let chunk = chunk_res?;
        per_item_limiter.acquire(chunk.len()).await;
        global_limiter.acquire(chunk.len()).await;
        write_at_offset(file, offset, &chunk)?;
        let len = chunk.len() as u64;
        offset += len;
        segments_state.lock()[0].downloaded += len;
        downloaded_atomic.fetch_add(len, Ordering::Relaxed);
        speed_window.fetch_add(len, Ordering::Relaxed);
    }
    segments_state.lock()[0].status = "done".to_string();
    Ok(())
}
