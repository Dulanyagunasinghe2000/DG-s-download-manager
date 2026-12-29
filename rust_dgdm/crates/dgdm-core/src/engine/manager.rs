use crate::config::AppSettings;
use crate::database::Database;
use crate::engine::grabber::{crawl_page_links, CrawledLink};
use crate::engine::http_engine::{EngineUpdateCb, HttpDownloadEngine, ProbeResult};
use crate::engine::limiter::TokenBucketLimiter;
use crate::engine::media_engine::{MediaEngine, MediaInspection};
use crate::engine::torrent_engine::TorrentEngine;
use crate::models::{
    now_unix_secs, DownloadItem, DownloadStatus, DownloadType, SniffedMedia, TorrentFileItem,
};
use crate::utils::{
    detect_category, infer_filename_from_url, is_ytdlp_url, resolve_unique_path, sanitize_filename,
    trigger_power_action,
};
use anyhow::Result;
use parking_lot::{Mutex, RwLock};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub enum PendingPrompt {
    Download(serde_json::Value),
    Batch(Vec<serde_json::Value>),
}

#[derive(Debug, Clone)]
pub enum ManagerEvent {
    ItemAdded(DownloadItem),
    ItemUpdated(DownloadItem),
    ItemDeleted(String),
    ItemsCleared(Vec<String>),
    SettingsUpdated(AppSettings),
    MediaSniffed(SniffedMedia),
    MediaDeleted(Vec<String>),
    MediaCleared,
    AutoExitUpdated(bool),
    AutoShutdownUpdated(bool),
    Notification { title: String, message: String },
    RequestShutdown(String),
    RequestExit(String),
    PromptDownload(serde_json::Value),
    PromptBatch(Vec<serde_json::Value>),
}

#[derive(Debug, Clone, Default)]
pub struct AddDownloadParams {
    pub url: String,
    pub filename: String,
    pub save_dir: String,
    pub category: String,
    pub download_type: String,
    pub connections: usize,
    pub headers: HashMap<String, String>,
    pub cookies: String,
    pub referer: String,
    pub user_agent: String,
    pub proxy: String,
    pub auth_user: String,
    pub auth_pass: String,
    pub speed_limit_kbps: u64,
    pub checksum_expected: String,
    pub checksum_algo: String,
    pub queue_name: String,
    pub start_now: bool,
    pub torrent_file_path: String,
    pub torrent_files: Vec<TorrentFileItem>,
    pub torrent_sequential: bool,
    pub media_format_id: String,
}

pub struct DownloadManager {
    pub db: Arc<Database>,
    pub settings: RwLock<AppSettings>,
    pub items: RwLock<HashMap<String, DownloadItem>>,
    pub sniffed_media: RwLock<VecDeque<SniffedMedia>>,
    pub auto_exit_when_done: AtomicBool,
    pub auto_shutdown_when_done: AtomicBool,
    queue_running: RwLock<HashMap<String, bool>>,
    cancel_tokens: RwLock<HashMap<String, CancellationToken>>,
    client: reqwest::Client,
    global_limiter: Arc<TokenBucketLimiter>,
    http_engine: RwLock<Arc<HttpDownloadEngine>>,
    media_engine: Arc<MediaEngine>,
    torrent_engine: Arc<TorrentEngine>,
    events_tx: broadcast::Sender<ManagerEvent>,
    pending_prompts: Mutex<VecDeque<PendingPrompt>>,
    ui_wake_cb: Mutex<Option<Arc<dyn Fn(bool) + Send + Sync>>>,
    scheduler_last_minute: RwLock<String>,
    runtime: tokio::runtime::Handle,
    self_weak: Weak<Self>,
}

impl DownloadManager {
    pub fn new(db: Database, runtime: tokio::runtime::Handle) -> Result<Arc<Self>> {
        let db = Arc::new(db);
        let settings = db.load_settings()?;
        let rate = if settings.speed_limiter_enabled {
            settings.global_speed_limit_kbps
        } else {
            0
        };
        let global_limiter = Arc::new(TokenBucketLimiter::new(rate));
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(settings.connect_timeout_sec.max(5)))
            .pool_max_idle_per_host(32)
            .build()?;

        let (events_tx, _) = broadcast::channel(512);
        let mut queue_running = HashMap::new();
        queue_running.insert("Main Queue".to_string(), true);
        queue_running.insert("Secondary Queue".to_string(), false);

        let mgr = Arc::new_cyclic(|weak: &Weak<Self>| {
            let weak_cb = weak.clone();
            let on_update: EngineUpdateCb = Arc::new(move |item, persist| {
                if let Some(strong) = weak_cb.upgrade() {
                    strong.handle_engine_update(item, persist);
                }
            });

            let http_engine = Arc::new(HttpDownloadEngine::new(
                client.clone(),
                global_limiter.clone(),
                on_update.clone(),
                settings.max_retries,
            ));
            let media_engine = Arc::new(MediaEngine::new(
                client.clone(),
                global_limiter.clone(),
                on_update.clone(),
            ));
            let torrent_engine = Arc::new(TorrentEngine::new(settings.clone(), on_update));

            Self {
                db,
                settings: RwLock::new(settings),
                items: RwLock::new(HashMap::new()),
                sniffed_media: RwLock::new(VecDeque::with_capacity(150)),
                auto_exit_when_done: AtomicBool::new(false),
                auto_shutdown_when_done: AtomicBool::new(false),
                queue_running: RwLock::new(queue_running),
                cancel_tokens: RwLock::new(HashMap::new()),
                client,
                global_limiter,
                http_engine: RwLock::new(http_engine),
                media_engine,
                torrent_engine,
                events_tx,
                pending_prompts: Mutex::new(VecDeque::new()),
                ui_wake_cb: Mutex::new(None),
                scheduler_last_minute: RwLock::new(String::new()),
                runtime,
                self_weak: weak.clone(),
            }
        });

        mgr.load_persisted_items()?;
        mgr.spawn_scheduler_tick();
        Ok(mgr)
    }

    fn load_persisted_items(&self) -> Result<()> {
        let loaded = self.db.load_downloads()?;
        let mut map = self.items.write();
        for mut item in loaded {
            if matches!(
                item.status,
                DownloadStatus::Downloading
                    | DownloadStatus::Probing
                    | DownloadStatus::Merging
                    | DownloadStatus::Seeding
            ) {
                item.status = DownloadStatus::Paused;
                item.speed = 0.0;
                item.upload_speed = 0.0;
                item.eta = -1.0;
            }
            map.insert(item.id.clone(), item);
        }
        Ok(())
    }

    pub fn set_ui_wake_callback(&self, cb: Arc<dyn Fn(bool) + Send + Sync>) {
        *self.ui_wake_cb.lock() = Some(cb);
    }

    pub fn wake_ui(&self, bring_to_front: bool) {
        if let Some(cb) = self.ui_wake_cb.lock().as_ref() {
            cb(bring_to_front);
        }
    }

    pub fn queue_prompt_download(&self, payload: serde_json::Value) {
        self.pending_prompts
            .lock()
            .push_back(PendingPrompt::Download(payload.clone()));
        let _ = self.events_tx.send(ManagerEvent::PromptDownload(payload));
        self.wake_ui(true);
    }

    pub fn queue_prompt_batch(&self, links: Vec<serde_json::Value>) {
        self.pending_prompts
            .lock()
            .push_back(PendingPrompt::Batch(links.clone()));
        let _ = self.events_tx.send(ManagerEvent::PromptBatch(links));
        self.wake_ui(true);
    }

    pub fn drain_prompts(&self) -> Vec<PendingPrompt> {
        let mut guard = self.pending_prompts.lock();
        guard.drain(..).collect()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ManagerEvent> {
        self.events_tx.subscribe()
    }

    pub fn emit(&self, ev: ManagerEvent) {
        let bring = matches!(
            ev,
            ManagerEvent::RequestShutdown(_) | ManagerEvent::RequestExit(_)
        );
        let _ = self.events_tx.send(ev);
        self.wake_ui(bring);
    }

    pub fn set_auto_exit_when_done(&self, enabled: bool) {
        self.auto_exit_when_done.store(enabled, Ordering::Relaxed);
        self.emit(ManagerEvent::AutoExitUpdated(enabled));
    }

    pub fn set_auto_shutdown_when_done(&self, enabled: bool) {
        self.auto_shutdown_when_done.store(enabled, Ordering::Relaxed);
        self.emit(ManagerEvent::AutoShutdownUpdated(enabled));
    }

    pub fn handle_engine_update(&self, mut item: DownloadItem, persist: bool) {
        if let Some(existing) = self.items.write().get_mut(&item.id) {
            item.completion_handled = existing.completion_handled;
            *existing = item.clone();
        }
        if persist {
            let _ = self.db.upsert_download(&item);
        }

        let mut just_finished = false;
        if let Some(stored) = self.items.write().get_mut(&item.id) {
            if stored.status == DownloadStatus::Completed && !stored.completion_handled {
                stored.completion_handled = true;
                item.completion_handled = true;
                just_finished = true;
            } else if stored.status == DownloadStatus::Seeding
                && stored.completed_at > 0.0
                && !stored.completion_handled
            {
                stored.completion_handled = true;
                item.completion_handled = true;
                just_finished = true;
            }
        }

        self.emit(ManagerEvent::ItemUpdated(item.clone()));

        if just_finished {
            self.schedule_pump();
            self.check_queue_completion(&item.queue_name);
            self.check_all_downloads_finished();
        }
    }

    pub fn update_settings(&self, new_settings: AppSettings) {
        *self.settings.write() = new_settings.clone();
        let _ = self.db.save_settings(&new_settings);
        let rate = if new_settings.speed_limiter_enabled {
            new_settings.global_speed_limit_kbps
        } else {
            0
        };
        self.global_limiter.set_rate_kbps(rate);
        let on_update = self.http_engine.read().on_update.clone();
        *self.http_engine.write() = Arc::new(HttpDownloadEngine::new(
            self.client.clone(),
            self.global_limiter.clone(),
            on_update,
            new_settings.max_retries,
        ));
        self.torrent_engine.apply_settings(new_settings.clone());
        self.emit(ManagerEvent::SettingsUpdated(new_settings));
    }

    pub fn toggle_speed_limiter(&self, enabled: Option<bool>) -> bool {
        let mut s = self.settings.read().clone();
        s.speed_limiter_enabled = enabled.unwrap_or(!s.speed_limiter_enabled);
        let res = s.speed_limiter_enabled;
        self.update_settings(s);
        res
    }

    pub fn get_total_speeds(&self) -> (f64, f64, usize) {
        let mut dl = 0.0;
        let mut ul = 0.0;
        let mut active = 0usize;
        for item in self.items.read().values() {
            if matches!(
                item.status,
                DownloadStatus::Downloading
                    | DownloadStatus::Probing
                    | DownloadStatus::Merging
                    | DownloadStatus::Seeding
            ) {
                dl += item.speed;
                ul += item.upload_speed;
                if item.status != DownloadStatus::Seeding {
                    active += 1;
                }
            }
        }
        (dl, ul, active)
    }

    pub fn add_download(&self, params: AddDownloadParams) -> DownloadItem {
        let url = params.url.trim().to_string();
        let cfg = self.settings.read().clone();

        let dl_type = if params.download_type.is_empty() {
            let lower = url.split('?').next().unwrap_or("").to_lowercase();
            if url.starts_with("magnet:")
                || !params.torrent_file_path.is_empty()
                || lower.ends_with(".torrent")
            {
                DownloadType::Torrent
            } else if lower.ends_with(".m3u8") {
                DownloadType::Hls
            } else if is_ytdlp_url(&url) {
                DownloadType::Ytdlp
            } else {
                DownloadType::Http
            }
        } else {
            DownloadType::from_str_lossy(&params.download_type)
        };

        let raw_name = if params.filename.trim().is_empty() {
            infer_filename_from_url(&url, "", "")
        } else {
            params.filename.clone()
        };
        let mut inferred_name = sanitize_filename(&raw_name, "download");

        let category = if params.category.trim().is_empty() {
            match dl_type {
                DownloadType::Torrent => "Torrents".to_string(),
                DownloadType::Hls | DownloadType::Ytdlp => "Video".to_string(),
                DownloadType::Http => detect_category(&inferred_name, &url),
            }
        } else {
            params.category.clone()
        };

        let mut resolved_dir = if params.save_dir.trim().is_empty() {
            cfg.get_category_dir(&category)
        } else {
            params.save_dir.clone()
        };

        if dl_type != DownloadType::Torrent {
            let dest = resolve_unique_path(&resolved_dir, &inferred_name, &cfg.duplicate_action);
            inferred_name = dest
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&inferred_name)
                .to_string();
            resolved_dir = dest
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or(resolved_dir);
        }

        let item = DownloadItem {
            url,
            filename: inferred_name,
            save_dir: resolved_dir,
            category,
            download_type: dl_type,
            status: if params.start_now {
                DownloadStatus::Queued
            } else {
                DownloadStatus::Paused
            },
            connections: if params.connections > 0 {
                params.connections
            } else {
                cfg.max_connections
            },
            headers: params.headers,
            cookies: params.cookies,
            referer: params.referer,
            user_agent: if params.user_agent.is_empty() {
                cfg.user_agent
            } else {
                params.user_agent
            },
            proxy: if params.proxy.is_empty() {
                cfg.proxy_url
            } else {
                params.proxy
            },
            auth_user: params.auth_user,
            auth_pass: params.auth_pass,
            speed_limit_kbps: params.speed_limit_kbps,
            checksum_expected: params.checksum_expected,
            checksum_algo: if params.checksum_algo.is_empty() {
                "sha256".to_string()
            } else {
                params.checksum_algo
            },
            queue_name: if params.queue_name.is_empty() {
                "Main Queue".to_string()
            } else {
                params.queue_name
            },
            added_at: now_unix_secs(),
            torrent_file_path: params.torrent_file_path,
            torrent_files: params.torrent_files,
            torrent_sequential: params.torrent_sequential,
            media_format_id: params.media_format_id,
            ..Default::default()
        };

        self.items.write().insert(item.id.clone(), item.clone());
        let _ = self.db.upsert_download(&item);
        self.emit(ManagerEvent::ItemAdded(item.clone()));

        if params.start_now {
            self.queue_running
                .write()
                .insert(item.queue_name.clone(), true);
            self.start_download(&item.id, false);
        }
        item
    }

    pub fn start_download(&self, item_id: &str, force: bool) {
        let mut item = {
            let guard = self.items.read();
            let Some(it) = guard.get(item_id) else {
                return;
            };
            it.clone()
        };

        if item.status == DownloadStatus::Completed && !force {
            return;
        }

        if item.download_type == DownloadType::Torrent {
            let priorities = if item.torrent_files.is_empty() {
                None
            } else {
                Some(item.torrent_files.iter().map(|f| f.priority).collect::<Vec<_>>())
            };
            let te = self.torrent_engine.clone();
            let Some(mgr) = self.self_weak.upgrade() else {
                return;
            };
            self.runtime.spawn(async move {
                if let Err(exc) = te.start_torrent(item.clone(), priorities).await {
                    item.status = DownloadStatus::Error;
                    item.error_message = exc.to_string();
                    mgr.handle_engine_update(item, true);
                }
            });
            return;
        }

        if self.cancel_tokens.read().contains_key(item_id) {
            return;
        }

        if !force && !self.can_start_in_queue(&item.queue_name) {
            item.status = DownloadStatus::Queued;
            if let Some(it) = self.items.write().get_mut(item_id) {
                it.status = DownloadStatus::Queued;
            }
            let _ = self.db.upsert_download(&item);
            self.emit(ManagerEvent::ItemUpdated(item));
            return;
        }

        item.status = DownloadStatus::Probing;
        if let Some(it) = self.items.write().get_mut(item_id) {
            it.status = DownloadStatus::Probing;
        }
        let _ = self.db.upsert_download(&item);
        self.emit(ManagerEvent::ItemUpdated(item.clone()));

        let token = CancellationToken::new();
        self.cancel_tokens
            .write()
            .insert(item_id.to_string(), token.clone());

        let Some(mgr) = self.self_weak.upgrade() else {
            return;
        };
        let http_eng = self.http_engine.read().clone();
        let media_eng = self.media_engine.clone();

        self.runtime.spawn(async move {
            let res = match item.download_type {
                DownloadType::Hls => media_eng.download_hls(item.clone(), token.clone()).await,
                DownloadType::Ytdlp => media_eng.download_ytdlp(item.clone(), token.clone()).await,
                _ => http_eng.download(item.clone(), token.clone()).await,
            };

            if let Err(exc) = res {
                let mut failed = mgr
                    .items
                    .read()
                    .get(&item.id)
                    .cloned()
                    .unwrap_or(item.clone());
                failed.status = DownloadStatus::Error;
                failed.error_message = exc.to_string();
                failed.speed = 0.0;
                failed.eta = -1.0;
                mgr.handle_engine_update(failed, true);
            }

            mgr.cancel_tokens.write().remove(&item.id);
            mgr.schedule_pump();
        });
    }

    pub fn pause_download(&self, item_id: &str) {
        let item_opt = self.items.read().get(item_id).cloned();
        let Some(mut item) = item_opt else {
            return;
        };
        if item.download_type == DownloadType::Torrent {
            let te = self.torrent_engine.clone();
            let id = item_id.to_string();
            self.runtime.spawn(async move {
                te.pause_torrent(&id).await;
            });
            return;
        }

        if let Some(tok) = self.cancel_tokens.write().remove(item_id) {
            tok.cancel();
        }
        item.status = DownloadStatus::Paused;
        item.speed = 0.0;
        item.eta = -1.0;
        if let Some(it) = self.items.write().get_mut(item_id) {
            *it = item.clone();
        }
        let _ = self.db.upsert_download(&item);
        self.emit(ManagerEvent::ItemUpdated(item));
    }

    pub fn pause_all(&self) {
        for v in self.queue_running.write().values_mut() {
            *v = false;
        }
        let ids: Vec<String> = self
            .items
            .read()
            .values()
            .filter(|i| {
                matches!(
                    i.status,
                    DownloadStatus::Downloading
                        | DownloadStatus::Probing
                        | DownloadStatus::Queued
                        | DownloadStatus::Seeding
                )
            })
            .map(|i| i.id.clone())
            .collect();
        for id in ids {
            self.pause_download(&id);
        }
    }

    pub fn resume_all(&self) {
        self.start_queue("Main Queue");
    }

    pub fn start_queue(&self, queue_name: &str) {
        self.queue_running
            .write()
            .insert(queue_name.to_string(), true);
        let to_queue: Vec<DownloadItem> = {
            let mut guard = self.items.write();
            let mut changed = Vec::new();
            for item in guard.values_mut() {
                if item.queue_name == queue_name
                    && matches!(item.status, DownloadStatus::Paused | DownloadStatus::Error)
                {
                    item.status = DownloadStatus::Queued;
                    changed.push(item.clone());
                }
            }
            changed
        };
        for it in to_queue {
            let _ = self.db.upsert_download(&it);
            self.emit(ManagerEvent::ItemUpdated(it));
        }
        self.pump_queue(queue_name);
    }

    pub fn stop_queue(&self, queue_name: &str) {
        self.queue_running
            .write()
            .insert(queue_name.to_string(), false);
        let ids: Vec<String> = self
            .items
            .read()
            .values()
            .filter(|i| {
                i.queue_name == queue_name
                    && matches!(
                        i.status,
                        DownloadStatus::Downloading
                            | DownloadStatus::Probing
                            | DownloadStatus::Queued
                    )
            })
            .map(|i| i.id.clone())
            .collect();
        for id in ids {
            self.pause_download(&id);
        }
    }

    fn can_start_in_queue(&self, queue_name: &str) -> bool {
        let limit = self.settings.read().max_concurrent_downloads.max(1);
        let active = self
            .items
            .read()
            .values()
            .filter(|i| {
                i.queue_name == queue_name
                    && i.download_type != DownloadType::Torrent
                    && matches!(
                        i.status,
                        DownloadStatus::Downloading
                            | DownloadStatus::Probing
                            | DownloadStatus::Merging
                    )
            })
            .count();
        active < limit
    }

    fn schedule_pump(&self) {
        let Some(mgr) = self.self_weak.upgrade() else {
            return;
        };
        self.runtime.spawn(async move {
            mgr.pump_all_queues();
        });
    }

    fn pump_all_queues(&self) {
        let queues: Vec<String> = self
            .queue_running
            .read()
            .iter()
            .filter_map(|(k, v)| if *v { Some(k.clone()) } else { None })
            .collect();
        for q in queues {
            self.pump_queue(&q);
        }
    }

    fn pump_queue(&self, queue_name: &str) {
        let mut candidates: Vec<DownloadItem> = self
            .items
            .read()
            .values()
            .filter(|i| i.queue_name == queue_name && i.status == DownloadStatus::Queued)
            .cloned()
            .collect();
        candidates.sort_by(|a, b| a.added_at.total_cmp(&b.added_at));
        for item in candidates {
            if !self.can_start_in_queue(queue_name) {
                break;
            }
            self.start_download(&item.id, false);
        }
    }

    pub fn delete_download(&self, item_id: &str, delete_files: bool) {
        self.pause_download(item_id);
        let removed = self.items.write().remove(item_id);
        let Some(item) = removed else {
            return;
        };
        if item.download_type == DownloadType::Torrent {
            let te = self.torrent_engine.clone();
            let id = item_id.to_string();
            self.runtime.spawn(async move {
                te.remove_torrent(&id, delete_files).await;
            });
        } else if delete_files {
            let full = item.full_path();
            let part = Path::new(&item.save_dir).join(format!("{}.dgpart", item.filename));
            for path in [full, part] {
                if path.exists() {
                    let _ = fs::remove_file(path);
                }
            }
        }
        let _ = self.db.delete_download(item_id);
        self.emit(ManagerEvent::ItemDeleted(item_id.to_string()));
    }

    pub fn clear_completed(&self) {
        let done_ids: Vec<String> = {
            let mut guard = self.items.write();
            let ids: Vec<String> = guard
                .values()
                .filter(|i| i.status == DownloadStatus::Completed)
                .map(|i| i.id.clone())
                .collect();
            for id in &ids {
                guard.remove(id);
            }
            ids
        };
        let _ = self.db.clear_completed();
        self.emit(ManagerEvent::ItemsCleared(done_ids));
    }

    pub fn refresh_download_url(&self, item_id: &str, new_url: &str) {
        let clean = new_url.trim().to_string();
        if clean.is_empty() {
            return;
        }
        self.pause_download(item_id);
        let updated = {
            let mut guard = self.items.write();
            let Some(item) = guard.get_mut(item_id) else {
                return;
            };
            item.url = clean;
            item.final_url.clear();
            item.error_message.clear();
            item.clone()
        };
        let _ = self.db.upsert_download(&updated);
        self.emit(ManagerEvent::ItemUpdated(updated));
        self.start_download(item_id, true);
    }

    pub async fn inspect_torrent_file(
        &self,
        path: &Path,
    ) -> Result<(String, Vec<TorrentFileItem>, u64)> {
        self.torrent_engine.inspect_torrent_file(path).await
    }

    pub fn set_torrent_sequential(&self, item_id: &str, enabled: bool) {
        self.torrent_engine.set_sequential(item_id, enabled);
        if let Some(item) = self.items.write().get_mut(item_id) {
            item.torrent_sequential = enabled;
            let snap = item.clone();
            let _ = self.db.upsert_download(&snap);
            self.emit(ManagerEvent::ItemUpdated(snap));
        }
    }

    pub fn set_torrent_file_priority(&self, item_id: &str, file_index: usize, priority: u8) {
        let te = self.torrent_engine.clone();
        let id = item_id.to_string();
        self.runtime.spawn(async move {
            te.set_file_priority(&id, file_index, priority).await;
        });
    }

    pub async fn probe_url_async(
        &self,
        url: &str,
        cookies: &str,
        referer: &str,
        user_agent: &str,
    ) -> Result<ProbeResult> {
        let eng = self.http_engine.read().clone();
        let temp = DownloadItem {
            url: url.to_string(),
            cookies: cookies.to_string(),
            referer: referer.to_string(),
            user_agent: user_agent.to_string(),
            ..Default::default()
        };
        eng.probe(&temp, 20).await
    }

    pub async fn inspect_media_async(
        &self,
        url: &str,
        cookies: &str,
        user_agent: &str,
        referer: &str,
    ) -> Result<MediaInspection> {
        self.media_engine
            .inspect_url(url, cookies, user_agent, referer)
            .await
    }

    pub async fn crawl_page_async(&self, url: &str, cookies: &str) -> Result<Vec<CrawledLink>> {
        let ua = self.settings.read().user_agent.clone();
        crawl_page_links(&self.client, url, &ua, cookies).await
    }

    pub fn register_sniffed_media(&self, mut media: SniffedMedia) -> SniffedMedia {
        let mut guard = self.sniffed_media.write();
        for existing in guard.iter_mut() {
            if existing.url == media.url {
                existing.detected_at = now_unix_secs();
                return existing.clone();
            }
        }
        if guard.len() >= 150 {
            guard.pop_back();
        }
        media.detected_at = now_unix_secs();
        guard.push_front(media.clone());
        drop(guard);
        self.emit(ManagerEvent::MediaSniffed(media.clone()));
        media
    }

    pub fn list_sniffed_media(&self, page_url: &str) -> Vec<SniffedMedia> {
        let items: Vec<SniffedMedia> = self.sniffed_media.read().iter().cloned().collect();
        if !page_url.is_empty() {
            let filtered: Vec<SniffedMedia> = items
                .iter()
                .filter(|m| m.page_url == page_url)
                .cloned()
                .collect();
            if !filtered.is_empty() {
                return filtered;
            }
        }
        items
    }

    pub fn delete_sniffed_media(&self, media_ids: &[String]) -> usize {
        let targets: std::collections::HashSet<&str> = media_ids
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| s.as_str())
            .collect();
        if targets.is_empty() {
            return 0;
        }
        let removed;
        {
            let mut guard = self.sniffed_media.write();
            let before = guard.len();
            guard.retain(|m| !targets.contains(m.id.as_str()));
            removed = before - guard.len();
        }
        if removed > 0 {
            self.emit(ManagerEvent::MediaDeleted(media_ids.to_vec()));
        }
        removed
    }

    pub fn clear_sniffed_media(&self) -> usize {
        let mut guard = self.sniffed_media.write();
        let removed = guard.len();
        guard.clear();
        drop(guard);
        if removed > 0 {
            self.emit(ManagerEvent::MediaCleared);
        }
        removed
    }

    fn spawn_scheduler_tick(&self) {
        let weak = self.self_weak.clone();
        self.runtime.spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(15)).await;
                let Some(mgr) = weak.upgrade() else {
                    break;
                };
                let cfg = mgr.settings.read().clone();
                if !cfg.scheduler_enabled {
                    continue;
                }
                let hhmm = local_hhmm();
                {
                    let mut last = mgr.scheduler_last_minute.write();
                    if *last == hhmm {
                        continue;
                    }
                    *last = hhmm.clone();
                }
                if hhmm == cfg.scheduler_start_time {
                    mgr.start_queue("Main Queue");
                    mgr.emit(ManagerEvent::Notification {
                        title: "Scheduler Started".to_string(),
                        message: "Main Queue started on schedule.".to_string(),
                    });
                } else if cfg.scheduler_stop_enabled && hhmm == cfg.scheduler_stop_time {
                    mgr.stop_queue("Main Queue");
                    mgr.emit(ManagerEvent::Notification {
                        title: "Scheduler Stopped".to_string(),
                        message: "Main Queue stopped on schedule.".to_string(),
                    });
                }
            }
        });
    }

    fn check_queue_completion(&self, queue_name: &str) {
        let action = self.settings.read().scheduler_on_complete.clone();
        if action == "none" {
            return;
        }
        let has_remaining = self.items.read().values().any(|i| {
            i.queue_name == queue_name
                && matches!(
                    i.status,
                    DownloadStatus::Queued
                        | DownloadStatus::Probing
                        | DownloadStatus::Downloading
                        | DownloadStatus::Merging
                )
        });
        if has_remaining {
            return;
        }
        match action.as_str() {
            "notify" => self.emit(ManagerEvent::Notification {
                title: "Queue Finished".to_string(),
                message: format!("{queue_name} has completed all downloads."),
            }),
            "sleep" => {
                self.emit(ManagerEvent::Notification {
                    title: "Queue Finished".to_string(),
                    message: "Triggering Windows sleep...".to_string(),
                });
                trigger_power_action("sleep", 5);
            }
            "shutdown" => {
                self.emit(ManagerEvent::RequestShutdown(format!(
                    "{queue_name} completed"
                )));
            }
            "exit" => {
                self.emit(ManagerEvent::RequestExit(format!("{queue_name} completed")));
            }
            _ => {}
        }
    }

    fn check_all_downloads_finished(&self) {
        let auto_exit = self.auto_exit_when_done.load(Ordering::Relaxed);
        let auto_shutdown = self.auto_shutdown_when_done.load(Ordering::Relaxed);
        if !auto_exit && !auto_shutdown {
            return;
        }
        let has_remaining = self.items.read().values().any(|i| {
            matches!(
                i.status,
                DownloadStatus::Queued
                    | DownloadStatus::Probing
                    | DownloadStatus::Downloading
                    | DownloadStatus::Merging
            )
        });
        if !has_remaining {
            if auto_shutdown {
                self.emit(ManagerEvent::RequestShutdown(
                    "All downloads finished".to_string(),
                ));
            } else if auto_exit {
                self.emit(ManagerEvent::RequestExit(
                    "All downloads finished".to_string(),
                ));
            }
        }
    }

    pub fn shutdown(&self) {
        self.pause_all();
        let te = self.torrent_engine.clone();
        self.runtime.block_on(async move {
            te.shutdown().await;
        });
    }
}

fn local_hhmm() -> String {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct SystemTimeWin {
            year: u16,
            month: u16,
            day_of_week: u16,
            day: u16,
            hour: u16,
            minute: u16,
            second: u16,
            milliseconds: u16,
        }
        extern "system" {
            fn GetLocalTime(lpSystemTime: *mut SystemTimeWin);
        }
        let mut st = SystemTimeWin {
            year: 0,
            month: 0,
            day_of_week: 0,
            day: 0,
            hour: 0,
            minute: 0,
            second: 0,
            milliseconds: 0,
        };
        unsafe { GetLocalTime(&mut st) };
        return format!("{:02}:{:02}", st.hour, st.minute);
    }
    #[cfg(not(windows))]
    {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mins = (secs / 60) % (24 * 60);
        format!("{:02}:{:02}", mins / 60, mins % 60)
    }
}
