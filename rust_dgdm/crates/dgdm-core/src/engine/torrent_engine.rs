use crate::config::{get_app_data_dir, AppSettings};
use crate::engine::http_engine::EngineUpdateCb;
use crate::models::{now_unix_secs, DownloadItem, DownloadStatus, TorrentFileItem};
use crate::utils::sanitize_filename;
use anyhow::{anyhow, Result};
use librqbit::api::TorrentIdOrHash;
use librqbit::{AddTorrent, AddTorrentOptions, AddTorrentResponse, ManagedTorrent, Session, SessionOptions};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::fs;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct ActiveTorrent {
    handle: Arc<ManagedTorrent>,
    item: DownloadItem,
}

pub struct TorrentEngine {
    settings: Mutex<AppSettings>,
    on_update: EngineUpdateCb,
    session: tokio::sync::Mutex<Option<Arc<Session>>>,
    torrents: Arc<Mutex<HashMap<String, ActiveTorrent>>>,
    poll_started: Mutex<bool>,
    fastresume_dir: PathBuf,
}

impl TorrentEngine {
    pub fn new(settings: AppSettings, on_update: EngineUpdateCb) -> Self {
        Self {
            settings: Mutex::new(settings),
            on_update,
            session: tokio::sync::Mutex::new(None),
            torrents: Arc::new(Mutex::new(HashMap::new())),
            poll_started: Mutex::new(false),
            fastresume_dir: get_app_data_dir().join("fastresume"),
        }
    }

    async fn ensure_session(&self) -> Result<Arc<Session>> {
        let mut guard = self.session.lock().await;
        if let Some(ref s) = *guard {
            return Ok(s.clone());
        }
        let cfg = self.settings.lock().clone();
        fs::create_dir_all(&self.fastresume_dir)?;
        let default_dl_dir = PathBuf::from(&cfg.default_save_dir);
        fs::create_dir_all(&default_dl_dir)?;

        let mut opts = SessionOptions::default();
        opts.disable_dht = !cfg.torrent_enable_dht;
        opts.persistence = Some(librqbit::SessionPersistenceConfig::Json {
            folder: Some(self.fastresume_dir.clone()),
        });
        let port = cfg.torrent_listen_port.max(1024);
        opts.listen_port_range = Some(port..port.saturating_add(10));
        if cfg.torrent_download_limit_kbps > 0 {
            opts.ratelimits.download_bps =
                NonZeroU32::new((cfg.torrent_download_limit_kbps as u32).saturating_mul(1024));
        }
        if cfg.torrent_upload_limit_kbps > 0 {
            opts.ratelimits.upload_bps =
                NonZeroU32::new((cfg.torrent_upload_limit_kbps as u32).saturating_mul(1024));
        }

        let sess = Session::new_with_opts(default_dl_dir, opts).await?;
        *guard = Some(sess.clone());

        let mut started = self.poll_started.lock();
        if !*started {
            *started = true;
            self.spawn_poll_loop(sess.clone());
        }
        Ok(sess)
    }

    fn spawn_poll_loop(&self, sess: Arc<Session>) {
        let torrents = self.torrents.clone();
        let on_update = self.on_update.clone();
        let stop_on_complete_fn = self.settings.lock().clone();
        let _ = stop_on_complete_fn;
        let settings_ref = Arc::new(self.settings.lock().clone());
        let _ = settings_ref;

        tokio::spawn(async move {
            let mut last_persist = Instant::now();
            loop {
                let has_active = !torrents.lock().is_empty();
                let do_persist = last_persist.elapsed() >= Duration::from_secs(3);
                if do_persist {
                    last_persist = Instant::now();
                }

                let keys: Vec<String> = torrents.lock().keys().cloned().collect();
                for id in keys {
                    let entry = {
                        let guard = torrents.lock();
                        guard
                            .get(&id)
                            .map(|t| (t.handle.clone(), t.item.clone()))
                    };
                    let Some((handle, mut item)) = entry else {
                        continue;
                    };

                    let stats = handle.stats();
                    if let Some(err) = stats.error.as_ref() {
                        item.status = DownloadStatus::Error;
                        item.error_message = err.clone();
                        item.speed = 0.0;
                        item.upload_speed = 0.0;
                        torrents.lock().get_mut(&id).map(|t| t.item = item.clone());
                        (on_update)(item, true);
                        continue;
                    }

                    if handle.is_paused() {
                        continue;
                    }

                    item.total_size = stats.total_bytes;
                    item.downloaded_size = stats.progress_bytes;
                    if let Some(live) = stats.live.as_ref() {
                        item.speed = live.download_speed.mbps * 1_000_000.0 / 8.0;
                        item.upload_speed = live.upload_speed.mbps * 1_000_000.0 / 8.0;
                        item.torrent_peers = live.snapshot.peer_stats.live as u32;
                    }
                    if item.downloaded_size > 0 {
                        item.torrent_ratio =
                            ((stats.uploaded_bytes as f64 / item.downloaded_size as f64) * 100.0)
                                .round()
                                / 100.0;
                    }
                    item.eta = if item.total_size > 0 && item.speed > 1.0 {
                        item.total_size.saturating_sub(item.downloaded_size) as f64 / item.speed
                    } else {
                        -1.0
                    };

                    if let Ok(meta) = handle.metadata.load_full().ok_or(()) {
                        if let Some(name) = meta.name.as_deref() {
                            if matches!(
                                item.filename.as_str(),
                                "magnet_torrent" | "download" | ""
                            ) {
                                item.filename = sanitize_filename(name, "torrent");
                            }
                        }
                        item.torrent_info_hash = handle.info_hash().as_string();
                        let mut t_files = Vec::with_capacity(meta.file_infos.len());
                        for (idx, fi) in meta.file_infos.iter().enumerate() {
                            let dl_b = stats.file_progress.get(idx).copied().unwrap_or(0);
                            t_files.push(TorrentFileItem {
                                index: idx,
                                path: fi.relative_filename.to_string_lossy().to_string(),
                                size: fi.len,
                                downloaded: dl_b,
                                priority: 4,
                            });
                        }
                        item.torrent_files = t_files;
                    }

                    if stats.finished {
                        item.status = DownloadStatus::Completed;
                        if item.completed_at <= 0.0 {
                            item.completed_at = now_unix_secs();
                        }
                        item.speed = 0.0;
                        item.eta = 0.0;
                        let _ = sess.pause(&handle).await;
                        torrents.lock().get_mut(&id).map(|t| t.item = item.clone());
                        (on_update)(item, true);
                    } else {
                        item.status = DownloadStatus::Downloading;
                        torrents.lock().get_mut(&id).map(|t| t.item = item.clone());
                        (on_update)(item, do_persist);
                    }
                }

                tokio::time::sleep(Duration::from_millis(if has_active { 600 } else { 1500 }))
                    .await;
            }
        });
    }

    pub fn apply_settings(&self, settings: AppSettings) {
        *self.settings.lock() = settings;
    }

    pub async fn inspect_torrent_file(
        &self,
        torrent_path: &Path,
    ) -> Result<(String, Vec<TorrentFileItem>, u64)> {
        let bytes = fs::read(torrent_path)?;
        let parsed = librqbit::torrent_from_bytes::<librqbit::ByteBufOwned>(&bytes)?;
        let name = parsed
            .info
            .name
            .as_ref()
            .map(|b| String::from_utf8_lossy(b.as_ref()).to_string())
            .unwrap_or_else(|| {
                torrent_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("torrent")
                    .to_string()
            });
        let mut files = Vec::new();
        let mut total_size = 0u64;
        for (idx, details) in parsed.info.iter_file_details()?.enumerate() {
            let p = details
                .filename
                .iter_components()
                .filter_map(|c| c.ok().map(|s| s.to_string()))
                .collect::<Vec<_>>()
                .join("/");
            total_size += details.len;
            files.push(TorrentFileItem {
                index: idx,
                path: p,
                size: details.len,
                downloaded: 0,
                priority: 4,
            });
        }
        Ok((sanitize_filename(&name, "torrent"), files, total_size))
    }

    pub async fn start_torrent(
        &self,
        mut item: DownloadItem,
        file_priorities: Option<Vec<u8>>,
    ) -> Result<()> {
        let sess = self.ensure_session().await?;
        fs::create_dir_all(&item.save_dir)?;

        let existing = self.torrents.lock().get(&item.id).map(|t| t.handle.clone());
        if let Some(handle) = existing {
            if let Some(prios) = file_priorities {
                let only_files: Vec<usize> = prios
                    .iter()
                    .enumerate()
                    .filter_map(|(i, p)| if *p > 0 { Some(i) } else { None })
                    .collect();
                let _ = sess
                    .update_only_files(&handle, &only_files.into_iter().collect())
                    .await;
            }
            let _ = sess.unpause(&handle).await;
            item.status = DownloadStatus::Downloading;
            self.torrents
                .lock()
                .insert(item.id.clone(), ActiveTorrent { handle, item: item.clone() });
            (self.on_update)(item, true);
            return Ok(());
        }

        let only_files = file_priorities.map(|prios| {
            prios
                .iter()
                .enumerate()
                .filter_map(|(i, p)| if *p > 0 { Some(i) } else { None })
                .collect::<Vec<usize>>()
        });
        let opts = AddTorrentOptions {
            overwrite: true,
            only_files,
            output_folder: Some(item.save_dir.clone()),
            ..Default::default()
        };

        let add = if !item.torrent_file_path.is_empty() && Path::new(&item.torrent_file_path).exists() {
            let bytes = fs::read(&item.torrent_file_path)?;
            AddTorrent::from_bytes(bytes)
        } else if item.url.starts_with("magnet:") || item.url.starts_with("http") {
            AddTorrent::from_url(&item.url)
        } else {
            return Err(anyhow!("Invalid torrent source"));
        };

        let resp = sess.add_torrent(add, Some(opts)).await?;
        let handle = match resp {
            AddTorrentResponse::Added(_, h) => h,
            AddTorrentResponse::AlreadyManaged(_, h) => {
                let _ = sess.unpause(&h).await;
                h
            }
            AddTorrentResponse::ListOnly(_) => return Err(anyhow!("Torrent added in list-only mode")),
        };

        item.status = DownloadStatus::Downloading;
        self.torrents.lock().insert(
            item.id.clone(),
            ActiveTorrent {
                handle,
                item: item.clone(),
            },
        );
        (self.on_update)(item, true);
        Ok(())
    }

    pub async fn pause_torrent(&self, item_id: &str) {
        let entry = self
            .torrents
            .lock()
            .get(item_id)
            .map(|t| (t.handle.clone(), t.item.clone()));
        if let Some((handle, mut item)) = entry {
            if let Some(sess) = self.session.lock().await.as_ref() {
                let _ = sess.pause(&handle).await;
            }
            item.status = DownloadStatus::Paused;
            item.speed = 0.0;
            item.upload_speed = 0.0;
            item.eta = -1.0;
            if let Some(t) = self.torrents.lock().get_mut(item_id) {
                t.item = item.clone();
            }
            (self.on_update)(item, true);
        }
    }

    pub fn set_sequential(&self, item_id: &str, enabled: bool) {
        if let Some(t) = self.torrents.lock().get_mut(item_id) {
            t.item.torrent_sequential = enabled;
        }
    }

    pub async fn set_file_priority(&self, item_id: &str, file_index: usize, priority: u8) {
        let handle_and_files = {
            let mut guard = self.torrents.lock();
            if let Some(t) = guard.get_mut(item_id) {
                if let Some(tf) = t.item.torrent_files.get_mut(file_index) {
                    tf.priority = priority;
                }
                let set: std::collections::HashSet<usize> = t
                    .item
                    .torrent_files
                    .iter()
                    .filter(|f| f.priority > 0)
                    .map(|f| f.index)
                    .collect();
                Some((t.handle.clone(), set))
            } else {
                None
            }
        };
        if let Some((handle, set)) = handle_and_files {
            if let Some(sess) = self.session.lock().await.as_ref() {
                let _ = sess.update_only_files(&handle, &set).await;
            }
        }
    }

    pub async fn remove_torrent(&self, item_id: &str, delete_files: bool) {
        let removed = self.torrents.lock().remove(item_id);
        if let Some(entry) = removed {
            if let Some(sess) = self.session.lock().await.as_ref() {
                let info_hash = entry.handle.info_hash();
                let _ = sess
                    .delete(TorrentIdOrHash::Hash(info_hash), delete_files)
                    .await;
            }
        }
    }

    pub async fn shutdown(&self) {
        if let Some(sess) = self.session.lock().await.take() {
            sess.stop().await;
        }
        self.torrents.lock().clear();
    }
}
