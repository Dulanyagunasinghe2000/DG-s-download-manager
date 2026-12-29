use crate::theme::{color_to_hex, parse_hex_color, ThemePalette, THEME_PRESETS};
use crate::wallpaper::{copy_wallpaper_to_appdata, WallpaperManager, WALLPAPER_FIT_MODES};
use dgdm_core::bridge::native_install::register_native_messaging_host;
use dgdm_core::config::{AppSettings, CATEGORIES_ORDER};
use dgdm_core::engine::grabber::CrawledLink;
use dgdm_core::engine::http_engine::ProbeResult;
use dgdm_core::engine::manager::{AddDownloadParams, DownloadManager};
use dgdm_core::engine::media_engine::MediaInspection;
use dgdm_core::models::TorrentFileItem;
use dgdm_core::utils::{
    detect_category, expand_wildcard_url, format_bytes, format_eta, format_speed,
    infer_filename_from_url, is_non_video_feed_page, is_ytdlp_url, open_file_in_os,
    reveal_in_explorer,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::time::Instant;

pub enum DialogCommand {
    RequestShutdownConfirm,
}

#[derive(Default)]
pub struct AddDownloadModal {
    pub open: bool,
    pub url: String,
    pub filename: String,
    pub category: String,
    pub save_dir: String,
    pub custom_dir: bool,
    pub connections: usize,
    pub queue_name: String,
    pub speed_limit_kbps: u64,
    pub use_ytdlp: bool,
    pub probe_info: String,
    pub auth_user: String,
    pub auth_pass: String,
    pub referer: String,
    pub cookies: String,
    pub user_agent: String,
    pub headers: HashMap<String, String>,
    pub checksum_algo: String,
    pub checksum_expected: String,
    pub download_type: String,
    pub adv_tab: bool,
    pub probe_rx: Option<mpsc::Receiver<Result<ProbeResult, String>>>,
}

impl AddDownloadModal {
    pub fn open_with(
        &mut self,
        manager: &Arc<DownloadManager>,
        runtime: &tokio::runtime::Handle,
        prefill: Option<serde_json::Value>,
    ) {
        let cfg = manager.settings.read().clone();
        let pf = prefill.unwrap_or_else(|| serde_json::json!({}));
        let url_init = pf.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let mut fname_init = pf.get("filename").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if !url_init.is_empty() && fname_init.is_empty() {
            fname_init = infer_filename_from_url(&url_init, "", "");
        }
        let dl_type = pf
            .get("download_type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let is_yt = dl_type == "ytdlp" || is_ytdlp_url(&url_init);
        let cat_init = if is_yt {
            "Video".to_string()
        } else if !fname_init.is_empty() || !url_init.is_empty() {
            detect_category(&fname_init, &url_init)
        } else {
            "General".to_string()
        };
        let dir_init = cfg.get_category_dir(&cat_init);
        let fsize = pf.get("file_size").and_then(|v| v.as_u64()).unwrap_or(0);

        self.open = true;
        self.url = url_init.clone();
        self.filename = fname_init;
        self.category = cat_init;
        self.save_dir = dir_init;
        self.custom_dir = false;
        self.connections = cfg.max_connections;
        self.queue_name = "Main Queue".to_string();
        self.speed_limit_kbps = 0;
        self.use_ytdlp = is_yt;
        self.probe_info = if fsize > 0 {
            format!("Detected size: {}", format_bytes(fsize))
        } else if is_yt {
            "Video platform URL detected (uses Multi-Platform Video Engine)".to_string()
        } else {
            "Click Probe to check file size & resume support".to_string()
        };
        self.auth_user.clear();
        self.auth_pass.clear();
        self.referer = pf.get("referer").and_then(|v| v.as_str()).unwrap_or("").to_string();
        self.cookies = pf.get("cookies").and_then(|v| v.as_str()).unwrap_or("").to_string();
        self.user_agent = pf
            .get("user_agent")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        self.headers = pf
            .get("headers")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        self.checksum_algo = "sha256".to_string();
        self.checksum_expected.clear();
        self.download_type = dl_type;
        self.adv_tab = false;
        self.probe_rx = None;

        if !url_init.is_empty() && fsize == 0 && !url_init.starts_with("magnet:") && !is_yt {
            self.trigger_probe(manager, runtime);
        }
    }

    pub fn trigger_probe(
        &mut self,
        manager: &Arc<DownloadManager>,
        runtime: &tokio::runtime::Handle,
    ) {
        let u = self.url.trim().to_string();
        if u.is_empty() || u.starts_with("magnet:") {
            return;
        }
        self.probe_info = "Probing server...".to_string();
        let (tx, rx) = mpsc::channel();
        self.probe_rx = Some(rx);
        let mgr = manager.clone();
        let c = self.cookies.clone();
        let r = self.referer.clone();
        let ua = self.user_agent.clone();
        runtime.spawn(async move {
            let res = mgr
                .probe_url_async(&u, &c, &r, &ua)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res);
        });
    }

    pub fn poll(&mut self, manager: &Arc<DownloadManager>) {
        if let Some(rx) = &self.probe_rx {
            if let Ok(res) = rx.try_recv() {
                self.probe_rx = None;
                match res {
                    Ok(pr) => {
                        if !pr.filename.is_empty()
                            && (self.filename.is_empty() || self.filename == "download")
                        {
                            self.filename = pr.filename.clone();
                            self.category = detect_category(&self.filename, &self.url);
                            if !self.custom_dir {
                                self.save_dir =
                                    manager.settings.read().get_category_dir(&self.category);
                            }
                        }
                        let resume_txt = if pr.resume_supported {
                            "Resume: Yes"
                        } else {
                            "Resume: No"
                        };
                        let sz_txt = if pr.total_size > 0 {
                            format_bytes(pr.total_size)
                        } else {
                            "Unknown size".to_string()
                        };
                        self.probe_info =
                            format!("{sz_txt}  •  {resume_txt}  •  HTTP {}", pr.status_code);
                    }
                    Err(e) => {
                        self.probe_info = format!("Probe note: {e}");
                    }
                }
            }
        }
    }

    pub fn build_params(&self, start_now: bool) -> AddDownloadParams {
        let url = self.url.trim().to_string();
        let dl_type = if self.use_ytdlp || (self.download_type.is_empty() && is_ytdlp_url(&url)) {
            "ytdlp".to_string()
        } else {
            self.download_type.clone()
        };
        AddDownloadParams {
            url,
            filename: self.filename.trim().to_string(),
            save_dir: self.save_dir.trim().to_string(),
            category: self.category.trim().to_string(),
            download_type: dl_type,
            connections: self.connections.clamp(1, 32),
            headers: self.headers.clone(),
            cookies: self.cookies.trim().to_string(),
            referer: self.referer.trim().to_string(),
            user_agent: self.user_agent.clone(),
            auth_user: self.auth_user.clone(),
            auth_pass: self.auth_pass.clone(),
            speed_limit_kbps: self.speed_limit_kbps,
            checksum_expected: self.checksum_expected.trim().to_string(),
            checksum_algo: self.checksum_algo.clone(),
            queue_name: self.queue_name.clone(),
            start_now,
            ..Default::default()
        }
    }
}

#[derive(Default)]
pub struct AfterDownloadModal {
    pub open: bool,
    pub choice: String,
    pub pending_params: Option<AddDownloadParams>,
}

#[derive(Default)]
pub struct ShutdownCountdownModal {
    pub open: bool,
    pub reason: String,
    pub started_at: Option<Instant>,
    pub seconds: u64,
}

#[derive(Default)]
pub struct AddTorrentModal {
    pub open: bool,
    pub source: String,
    pub name: String,
    pub save_dir: String,
    pub sequential: bool,
    pub files: Vec<TorrentFileItem>,
    pub checked: Vec<bool>,
    pub load_rx: Option<mpsc::Receiver<Result<(String, Vec<TorrentFileItem>, u64), String>>>,
    pub status_msg: String,
}

impl AddTorrentModal {
    pub fn open_with(
        &mut self,
        manager: &Arc<DownloadManager>,
        runtime: &tokio::runtime::Handle,
        source: String,
    ) {
        self.open = true;
        self.source = source.clone();
        self.name = "Torrent Download".to_string();
        self.save_dir = manager.settings.read().get_category_dir("Torrents");
        self.sequential = false;
        self.files.clear();
        self.checked.clear();
        self.status_msg.clear();
        if !source.trim().is_empty() {
            self.load_source(manager, runtime);
        }
    }

    pub fn load_source(
        &mut self,
        manager: &Arc<DownloadManager>,
        runtime: &tokio::runtime::Handle,
    ) {
        let src = self.source.trim().to_string();
        if src.is_empty() {
            return;
        }
        self.files.clear();
        self.checked.clear();
        if src.starts_with("magnet:") {
            self.name = infer_filename_from_url(&src, "", "");
            self.status_msg = "Magnet link ready — files resolve after peers connect.".to_string();
            return;
        }
        let path = PathBuf::from(&src);
        if path.is_file() {
            self.status_msg = "Inspecting .torrent file...".to_string();
            let (tx, rx) = mpsc::channel();
            self.load_rx = Some(rx);
            let mgr = manager.clone();
            runtime.spawn(async move {
                let res = mgr
                    .inspect_torrent_file(&path)
                    .await
                    .map_err(|e| e.to_string());
                let _ = tx.send(res);
            });
        } else {
            self.status_msg = "Invalid .torrent file path or magnet URI.".to_string();
        }
    }

    pub fn poll(&mut self) {
        if let Some(rx) = &self.load_rx {
            if let Ok(res) = rx.try_recv() {
                self.load_rx = None;
                match res {
                    Ok((name, files, total_sz)) => {
                        self.name = name;
                        self.checked = vec![true; files.len()];
                        self.files = files;
                        self.status_msg = format!(
                            "Loaded {} file(s) • {}",
                            self.files.len(),
                            format_bytes(total_sz)
                        );
                    }
                    Err(e) => {
                        self.status_msg = format!("Error: {e}");
                    }
                }
            }
        }
    }
}

#[derive(Default)]
pub struct VideoGrabberModal {
    pub open: bool,
    pub url: String,
    pub status_msg: String,
    pub inspection: Option<MediaInspection>,
    pub selected_fmt_idx: usize,
    pub inspect_rx: Option<mpsc::Receiver<Result<MediaInspection, String>>>,
}

impl VideoGrabberModal {
    pub fn open_with(&mut self, initial_url: String) {
        self.open = true;
        if !initial_url.is_empty() {
            self.url = initial_url;
        }
        self.status_msg.clear();
    }

    pub fn inspect(&mut self, manager: &Arc<DownloadManager>, runtime: &tokio::runtime::Handle) {
        let u = self.url.trim().to_string();
        if u.is_empty() {
            return;
        }
        self.status_msg = "Inspecting stream/video formats...".to_string();
        let (tx, rx) = mpsc::channel();
        self.inspect_rx = Some(rx);
        let mgr = manager.clone();
        runtime.spawn(async move {
            let res = mgr
                .inspect_media_async(&u, "", "", "")
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res);
        });
    }

    pub fn poll(&mut self) {
        if let Some(rx) = &self.inspect_rx {
            if let Ok(res) = rx.try_recv() {
                self.inspect_rx = None;
                match res {
                    Ok(insp) => {
                        self.status_msg = format!(
                            "{} • {} format(s)",
                            insp.title,
                            insp.formats.len()
                        );
                        self.selected_fmt_idx = 0;
                        self.inspection = Some(insp);
                    }
                    Err(e) => {
                        self.status_msg = format!("Inspect failed: {e}");
                    }
                }
            }
        }
    }
}

#[derive(Default)]
pub struct BatchGrabberModal {
    pub open: bool,
    pub wildcard_pattern: String,
    pub crawl_url: String,
    pub links: Vec<CrawledLink>,
    pub checked: Vec<bool>,
    pub status_msg: String,
    pub crawl_rx: Option<mpsc::Receiver<Result<Vec<CrawledLink>, String>>>,
}

impl BatchGrabberModal {
    pub fn open_with(&mut self, prefill_links: Option<Vec<serde_json::Value>>) {
        self.open = true;
        self.status_msg.clear();
        if let Some(arr) = prefill_links {
            self.links.clear();
            for entry in arr {
                let (url, filename) = if let Some(obj) = entry.as_object() {
                    (
                        obj.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                        obj.get("filename")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                    )
                } else if let Some(s) = entry.as_str() {
                    (s.to_string(), String::new())
                } else {
                    continue;
                };
                if url.is_empty() {
                    continue;
                }
                let fname = if filename.is_empty() {
                    infer_filename_from_url(&url, "", "")
                } else {
                    filename
                };
                let cat = detect_category(&fname, &url);
                self.links.push(CrawledLink {
                    url,
                    filename: fname,
                    category: cat,
                    kind: "link".to_string(),
                });
            }
            self.checked = vec![true; self.links.len()];
            self.status_msg = format!("Loaded {} links from browser.", self.links.len());
        }
    }

    pub fn poll(&mut self) {
        if let Some(rx) = &self.crawl_rx {
            if let Ok(res) = rx.try_recv() {
                self.crawl_rx = None;
                match res {
                    Ok(items) => {
                        self.status_msg = format!("Found {} links.", items.len());
                        self.checked = vec![true; items.len()];
                        self.links = items;
                    }
                    Err(e) => {
                        self.status_msg = format!("Crawl failed: {e}");
                    }
                }
            }
        }
    }
}

#[derive(Default)]
pub struct PropertiesModal {
    pub open: bool,
    pub item_id: String,
    pub refresh_url_input: String,
}

pub struct SettingsModal {
    pub open: bool,
    pub draft: AppSettings,
    pub status_msg: String,
    pub tab: usize,
    pub copy_wallpaper_to_appdata: bool,
}

impl Default for SettingsModal {
    fn default() -> Self {
        Self {
            open: false,
            draft: AppSettings::default(),
            status_msg: String::new(),
            tab: 0,
            copy_wallpaper_to_appdata: true,
        }
    }
}

#[derive(Default)]
pub struct SchedulerModal {
    pub open: bool,
    pub enabled: bool,
    pub start_time: String,
    pub stop_enabled: bool,
    pub stop_time: String,
    pub on_complete: String,
}

pub struct ModalsState {
    pub add_download: AddDownloadModal,
    pub after_download: AfterDownloadModal,
    pub shutdown_countdown: ShutdownCountdownModal,
    pub add_torrent: AddTorrentModal,
    pub video_grabber: VideoGrabberModal,
    pub batch_grabber: BatchGrabberModal,
    pub properties: PropertiesModal,
    pub settings: SettingsModal,
    pub scheduler: SchedulerModal,
    pub alert_msg: Option<(String, String)>,
}

impl Default for ModalsState {
    fn default() -> Self {
        Self {
            add_download: AddDownloadModal::default(),
            after_download: AfterDownloadModal::default(),
            shutdown_countdown: ShutdownCountdownModal::default(),
            add_torrent: AddTorrentModal::default(),
            video_grabber: VideoGrabberModal::default(),
            batch_grabber: BatchGrabberModal::default(),
            properties: PropertiesModal::default(),
            settings: SettingsModal::default(),
            scheduler: SchedulerModal::default(),
            alert_msg: None,
        }
    }
}

impl ModalsState {
    pub fn render_all(
        &mut self,
        ctx: &egui::Context,
        manager: &Arc<DownloadManager>,
        runtime: &tokio::runtime::Handle,
        palette: &ThemePalette,
        wallpaper: &mut WallpaperManager,
        out_cmds: &mut Vec<DialogCommand>,
    ) {
        self.add_download.poll(manager);
        self.add_torrent.poll();
        self.video_grabber.poll();
        self.batch_grabber.poll();

        self.render_add_download(ctx, manager, runtime, palette);
        self.render_after_download(ctx, manager, palette);
        self.render_shutdown_countdown(ctx, manager, palette, out_cmds);
        self.render_add_torrent(ctx, manager, runtime, palette);
        self.render_video_grabber(ctx, manager, runtime, palette);
        self.render_batch_grabber(ctx, manager, runtime, palette);
        self.render_properties(ctx, manager, palette);
        self.render_settings(ctx, manager, palette, wallpaper);
        self.render_scheduler(ctx, manager, palette);
        self.render_alert(ctx);
    }

    fn render_add_download(
        &mut self,
        ctx: &egui::Context,
        manager: &Arc<DownloadManager>,
        runtime: &tokio::runtime::Handle,
        palette: &ThemePalette,
    ) {
        if !self.add_download.open {
            return;
        }
        let mut open = true;
        let mut close_now = false;
        egui::Window::new("New Download — DG Download Manager")
            .open(&mut open)
            .collapsible(false)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .default_width(600.0)
            .show(ctx, |ui| {
                ui.label("Download URL (HTTP / HTTPS / Magnet / .m3u8):");
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.add_download.url)
                            .desired_width(470.0),
                    );
                    if resp.lost_focus() && !self.add_download.url.trim().is_empty() {
                        let yt = is_ytdlp_url(&self.add_download.url);
                        if yt {
                            self.add_download.use_ytdlp = true;
                        }
                        if self.add_download.filename.is_empty()
                            || self.add_download.filename == "download"
                        {
                            self.add_download.filename =
                                infer_filename_from_url(&self.add_download.url, "", "");
                            self.add_download.category = if yt || self.add_download.use_ytdlp {
                                "Video".to_string()
                            } else {
                                detect_category(&self.add_download.filename, &self.add_download.url)
                            };
                            if !self.add_download.custom_dir {
                                self.add_download.save_dir = manager
                                    .settings
                                    .read()
                                    .get_category_dir(&self.add_download.category);
                            }
                        }
                    }
                    if ui.button("Probe").clicked() {
                        self.add_download.trigger_probe(manager, runtime);
                    }
                });
                ui.colored_label(palette.text_secondary, &self.add_download.probe_info);
                ui.separator();

                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.add_download.adv_tab, false, "General");
                    ui.selectable_value(
                        &mut self.add_download.adv_tab,
                        true,
                        "Auth, Headers & Checksum",
                    );
                });
                ui.add_space(4.0);

                if !self.add_download.adv_tab {
                    egui::Grid::new("add_dl_grid")
                        .num_columns(3)
                        .spacing([8.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("File Name:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.add_download.filename)
                                    .desired_width(360.0),
                            );
                            ui.label("");
                            ui.end_row();

                            ui.label("Category:");
                            egui::ComboBox::from_id_salt("add_dl_cat")
                                .selected_text(&self.add_download.category)
                                .show_ui(ui, |ui| {
                                    for c in CATEGORIES_ORDER.iter().filter(|c| {
                                        !matches!(
                                            **c,
                                            "All Downloads" | "Active" | "Unfinished" | "Finished"
                                        )
                                    }) {
                                        if ui
                                            .selectable_value(
                                                &mut self.add_download.category,
                                                c.to_string(),
                                                *c,
                                            )
                                            .changed()
                                            && !self.add_download.custom_dir
                                        {
                                            self.add_download.save_dir = manager
                                                .settings
                                                .read()
                                                .get_category_dir(&self.add_download.category);
                                        }
                                    }
                                });
                            ui.label("");
                            ui.end_row();

                            ui.label("Save To:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.add_download.save_dir)
                                    .desired_width(360.0),
                            );
                            if ui.button("Browse...").clicked() {
                                if let Some(dir) = rfd::FileDialog::new()
                                    .set_directory(&self.add_download.save_dir)
                                    .pick_folder()
                                {
                                    self.add_download.custom_dir = true;
                                    self.add_download.save_dir = dir.to_string_lossy().to_string();
                                }
                            }
                            ui.end_row();

                            ui.label("Connections (1-32):");
                            ui.add(egui::DragValue::new(&mut self.add_download.connections).range(1..=32));
                            ui.label("");
                            ui.end_row();

                            ui.label("Queue:");
                            egui::ComboBox::from_id_salt("add_dl_q")
                                .selected_text(&self.add_download.queue_name)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut self.add_download.queue_name,
                                        "Main Queue".to_string(),
                                        "Main Queue",
                                    );
                                    ui.selectable_value(
                                        &mut self.add_download.queue_name,
                                        "Secondary Queue".to_string(),
                                        "Secondary Queue",
                                    );
                                });
                            ui.label("");
                            ui.end_row();

                            ui.label("Speed Limit (KB/s, 0=max):");
                            ui.add(
                                egui::DragValue::new(&mut self.add_download.speed_limit_kbps)
                                    .range(0..=1_000_000),
                            );
                            ui.label("");
                            ui.end_row();
                        });

                    if ui
                        .checkbox(
                            &mut self.add_download.use_ytdlp,
                            "Extract Video / Audio via Video Engine (YouTube, TikTok, IG, X, Vimeo, 1000+ sites)",
                        )
                        .changed()
                        && self.add_download.use_ytdlp
                    {
                        self.add_download.category = "Video".to_string();
                        if !self.add_download.custom_dir {
                            self.add_download.save_dir =
                                manager.settings.read().get_category_dir("Video");
                        }
                    }
                } else {
                    egui::Grid::new("add_dl_adv_grid")
                        .num_columns(2)
                        .spacing([8.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("HTTP Auth Username:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.add_download.auth_user)
                                    .desired_width(340.0),
                            );
                            ui.end_row();
                            ui.label("HTTP Auth Password:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.add_download.auth_pass)
                                    .password(true)
                                    .desired_width(340.0),
                            );
                            ui.end_row();
                            ui.label("Referer:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.add_download.referer)
                                    .desired_width(340.0),
                            );
                            ui.end_row();
                            ui.label("Cookies:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.add_download.cookies)
                                    .desired_width(340.0),
                            );
                            ui.end_row();
                            ui.label("Checksum Algorithm:");
                            egui::ComboBox::from_id_salt("add_dl_algo")
                                .selected_text(&self.add_download.checksum_algo)
                                .show_ui(ui, |ui| {
                                    for a in ["sha256", "sha1", "md5", "sha512"] {
                                        ui.selectable_value(
                                            &mut self.add_download.checksum_algo,
                                            a.to_string(),
                                            a,
                                        );
                                    }
                                });
                            ui.end_row();
                            ui.label("Expected Checksum:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.add_download.checksum_expected)
                                    .desired_width(340.0),
                            );
                            ui.end_row();
                        });
                }

                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("Download Now").color(egui::Color32::WHITE))
                                .fill(palette.accent_dark),
                        )
                        .clicked()
                    {
                        let u = self.add_download.url.trim();
                        if u.is_empty() {
                            self.alert_msg = Some((
                                "Missing URL".to_string(),
                                "Please enter a valid download URL.".to_string(),
                            ));
                        } else if is_non_video_feed_page(u) {
                            self.alert_msg = Some((
                                "Open a Video First".to_string(),
                                "This URL points to a homepage/feed instead of a video. Open a specific video or post and try again.".to_string(),
                            ));
                        } else {
                            let params = self.add_download.build_params(true);
                            let initial = if manager
                                .auto_shutdown_when_done
                                .load(std::sync::atomic::Ordering::Relaxed)
                            {
                                "shutdown"
                            } else if manager
                                .auto_exit_when_done
                                .load(std::sync::atomic::Ordering::Relaxed)
                            {
                                "exit"
                            } else {
                                "standby"
                            };
                            self.after_download.choice = initial.to_string();
                            self.after_download.pending_params = Some(params);
                            self.after_download.open = true;
                            close_now = true;
                        }
                    }
                    if ui.button("Download Later (Queue)").clicked() {
                        let u = self.add_download.url.trim();
                        if !u.is_empty() && !is_non_video_feed_page(u) {
                            manager.add_download(self.add_download.build_params(false));
                            close_now = true;
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        close_now = true;
                    }
                });
            });
        if !open || close_now {
            self.add_download.open = false;
        }
    }

    fn render_after_download(
        &mut self,
        ctx: &egui::Context,
        manager: &Arc<DownloadManager>,
        palette: &ThemePalette,
    ) {
        if !self.after_download.open {
            return;
        }
        let mut open = true;
        let mut close_now = false;
        egui::Window::new("After Download Finishes — DG Download Manager")
            .open(&mut open)
            .collapsible(false)
            .default_width(440.0)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new("What should DG Download Manager do when downloads finish?")
                        .strong(),
                );
                ui.add_space(6.0);
                ui.radio_value(
                    &mut self.after_download.choice,
                    "standby".to_string(),
                    "Keep software open (Standby — Default)",
                );
                ui.radio_value(
                    &mut self.after_download.choice,
                    "exit".to_string(),
                    "Close the app after download finishes",
                );
                ui.radio_value(
                    &mut self.after_download.choice,
                    "shutdown".to_string(),
                    "Close the app and shut down the device",
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("Start Download").color(egui::Color32::WHITE))
                                .fill(palette.accent_dark),
                        )
                        .clicked()
                    {
                        match self.after_download.choice.as_str() {
                            "shutdown" => {
                                manager.set_auto_exit_when_done(false);
                                manager.set_auto_shutdown_when_done(true);
                            }
                            "exit" => {
                                manager.set_auto_shutdown_when_done(false);
                                manager.set_auto_exit_when_done(true);
                            }
                            _ => {
                                manager.set_auto_exit_when_done(false);
                                manager.set_auto_shutdown_when_done(false);
                            }
                        }
                        if let Some(params) = self.after_download.pending_params.take() {
                            manager.add_download(params);
                        }
                        close_now = true;
                    }
                    if ui.button("Cancel").clicked() {
                        self.after_download.pending_params = None;
                        close_now = true;
                    }
                });
            });
        if !open || close_now {
            self.after_download.open = false;
        }
    }

    fn render_shutdown_countdown(
        &mut self,
        ctx: &egui::Context,
        manager: &Arc<DownloadManager>,
        palette: &ThemePalette,
        out_cmds: &mut Vec<DialogCommand>,
    ) {
        if !self.shutdown_countdown.open {
            return;
        }
        let elapsed = self
            .shutdown_countdown
            .started_at
            .map(|s| s.elapsed().as_secs())
            .unwrap_or(0);
        let rem = self.shutdown_countdown.seconds.saturating_sub(elapsed);
        if rem == 0 {
            self.shutdown_countdown.open = false;
            out_cmds.push(DialogCommand::RequestShutdownConfirm);
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(500));

        let mut open = true;
        let mut cancel_clicked = false;
        let mut now_clicked = false;
        egui::Window::new("Downloads Complete — Shutting Down")
            .open(&mut open)
            .collapsible(false)
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label(egui::RichText::new(&self.shutdown_countdown.reason).strong());
                ui.colored_label(
                    palette.warning,
                    format!("DG Download Manager will close completely and shut down this device in {rem}s..."),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("Shut Down Now").color(egui::Color32::WHITE))
                                .fill(palette.accent_dark),
                        )
                        .clicked()
                    {
                        now_clicked = true;
                    }
                    if ui.button("Cancel Shutdown").clicked() {
                        cancel_clicked = true;
                    }
                });
            });
        if !open || cancel_clicked {
            self.shutdown_countdown.open = false;
            manager.set_auto_shutdown_when_done(false);
        } else if now_clicked {
            self.shutdown_countdown.open = false;
            out_cmds.push(DialogCommand::RequestShutdownConfirm);
        }
    }

    fn render_add_torrent(
        &mut self,
        ctx: &egui::Context,
        manager: &Arc<DownloadManager>,
        runtime: &tokio::runtime::Handle,
        palette: &ThemePalette,
    ) {
        if !self.add_torrent.open {
            return;
        }
        let mut open = true;
        let mut close_now = false;
        egui::Window::new("Add Torrent / Magnet — DGDM")
            .open(&mut open)
            .collapsible(false)
            .default_width(620.0)
            .show(ctx, |ui| {
                ui.label("Torrent File (.torrent) or Magnet URI:");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.add_torrent.source)
                            .desired_width(410.0),
                    );
                    if ui.button("Browse .torrent").clicked() {
                        if let Some(file) = rfd::FileDialog::new()
                            .add_filter("Torrent", &["torrent"])
                            .pick_file()
                        {
                            self.add_torrent.source = file.to_string_lossy().to_string();
                            self.add_torrent.load_source(manager, runtime);
                        }
                    }
                    if ui.button("Load").clicked() {
                        self.add_torrent.load_source(manager, runtime);
                    }
                });
                if !self.add_torrent.status_msg.is_empty() {
                    ui.colored_label(palette.text_secondary, &self.add_torrent.status_msg);
                }
                ui.horizontal(|ui| {
                    ui.label("Name:");
                    ui.add(egui::TextEdit::singleline(&mut self.add_torrent.name).desired_width(220.0));
                    ui.label("Save To:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.add_torrent.save_dir)
                            .desired_width(200.0),
                    );
                    if ui.button("...").clicked() {
                        if let Some(dir) = rfd::FileDialog::new()
                            .set_directory(&self.add_torrent.save_dir)
                            .pick_folder()
                        {
                            self.add_torrent.save_dir = dir.to_string_lossy().to_string();
                        }
                    }
                });

                ui.horizontal(|ui| {
                    ui.label("Files inside Torrent:");
                    if ui.button("Select All").clicked() {
                        for b in &mut self.add_torrent.checked {
                            *b = true;
                        }
                    }
                    if ui.button("Deselect All").clicked() {
                        for b in &mut self.add_torrent.checked {
                            *b = false;
                        }
                    }
                });

                egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
                    for (idx, tf) in self.add_torrent.files.iter().enumerate() {
                        if let Some(chk) = self.add_torrent.checked.get_mut(idx) {
                            ui.horizontal(|ui| {
                                ui.checkbox(chk, &tf.path);
                                ui.colored_label(palette.text_secondary, format_bytes(tf.size));
                            });
                        }
                    }
                });

                ui.checkbox(
                    &mut self.add_torrent.sequential,
                    "Sequential download (stream media files in order while downloading)",
                );
                ui.separator();
                ui.horizontal(|ui| {
                    for (label, start_now, accent) in [
                        ("Start Torrent", true, true),
                        ("Add Paused", false, false),
                    ] {
                        let btn = if accent {
                            egui::Button::new(egui::RichText::new(label).color(egui::Color32::WHITE))
                                .fill(palette.accent_dark)
                        } else {
                            egui::Button::new(label)
                        };
                        if ui.add(btn).clicked() {
                            let src = self.add_torrent.source.trim().to_string();
                            if !src.is_empty() {
                                let mut files = self.add_torrent.files.clone();
                                for (idx, f) in files.iter_mut().enumerate() {
                                    let on = *self.add_torrent.checked.get(idx).unwrap_or(&true);
                                    f.priority = if on { 4 } else { 0 };
                                }
                                let is_file = PathBuf::from(&src).is_file();
                                manager.add_download(AddDownloadParams {
                                    url: src.clone(),
                                    filename: self.add_torrent.name.clone(),
                                    save_dir: self.add_torrent.save_dir.clone(),
                                    category: "Torrents".to_string(),
                                    download_type: "torrent".to_string(),
                                    start_now,
                                    torrent_file_path: if is_file { src } else { String::new() },
                                    torrent_files: files,
                                    torrent_sequential: self.add_torrent.sequential,
                                    ..Default::default()
                                });
                                close_now = true;
                            }
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        close_now = true;
                    }
                });
            });
        if !open || close_now {
            self.add_torrent.open = false;
        }
    }

    fn render_video_grabber(
        &mut self,
        ctx: &egui::Context,
        manager: &Arc<DownloadManager>,
        runtime: &tokio::runtime::Handle,
        palette: &ThemePalette,
    ) {
        if !self.video_grabber.open {
            return;
        }
        let mut open = true;
        let mut close_now = false;
        egui::Window::new("Video & Stream Grabber (yt-dlp + HLS + Sniffer)")
            .open(&mut open)
            .collapsible(false)
            .default_width(680.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Video / HLS URL:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.video_grabber.url)
                            .desired_width(410.0),
                    );
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("Inspect").color(egui::Color32::WHITE))
                                .fill(palette.accent_dark),
                        )
                        .clicked()
                    {
                        self.video_grabber.inspect(manager, runtime);
                    }
                });
                if !self.video_grabber.status_msg.is_empty() {
                    ui.colored_label(palette.text_secondary, &self.video_grabber.status_msg);
                }

                if let Some(insp) = &self.video_grabber.inspection {
                    ui.separator();
                    ui.label(
                        egui::RichText::new(format!("{} ({})", insp.title, insp.uploader)).strong(),
                    );
                    egui::ScrollArea::vertical()
                        .id_salt("vg_fmts")
                        .max_height(170.0)
                        .show(ui, |ui| {
                            for (idx, f) in insp.formats.iter().enumerate() {
                                let sz = if f.filesize > 0 {
                                    format_bytes(f.filesize)
                                } else {
                                    "Auto".to_string()
                                };
                                ui.radio_value(
                                    &mut self.video_grabber.selected_fmt_idx,
                                    idx,
                                    format!("{} [{}] ({sz})", f.label, f.ext),
                                );
                            }
                        });
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("Download Selected Format").color(egui::Color32::WHITE))
                                .fill(palette.accent_dark),
                        )
                        .clicked()
                    {
                        if let Some(fmt) = insp.formats.get(self.video_grabber.selected_fmt_idx) {
                            let fname = format!("{}.{}", insp.title, fmt.ext);
                            let dl_type = if insp.is_hls { "hls" } else { "ytdlp" };
                            manager.add_download(AddDownloadParams {
                                url: insp.url.clone(),
                                filename: fname,
                                category: "Video".to_string(),
                                download_type: dl_type.to_string(),
                                media_format_id: fmt.format_id.clone(),
                                start_now: true,
                                ..Default::default()
                            });
                            close_now = true;
                        }
                    }
                }

                ui.separator();
                let sniffed = manager.list_sniffed_media("");
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "Browser Sniffed Streams ({}):",
                            sniffed.len()
                        ))
                        .strong(),
                    );
                    if ui.small_button("Clear All").clicked() {
                        manager.clear_sniffed_media();
                    }
                });
                egui::ScrollArea::vertical()
                    .id_salt("vg_sniffed")
                    .max_height(140.0)
                    .show(ui, |ui| {
                        for m in sniffed.iter().take(30) {
                            ui.horizontal(|ui| {
                                ui.label(format!(
                                    "[{}] {}",
                                    m.media_type.to_uppercase(),
                                    m.filename
                                ));
                                if ui.small_button("Download").clicked() {
                                    manager.add_download(AddDownloadParams {
                                        url: m.url.clone(),
                                        filename: m.filename.clone(),
                                        category: "Video".to_string(),
                                        cookies: m.cookies.clone(),
                                        referer: m.page_url.clone(),
                                        start_now: true,
                                        ..Default::default()
                                    });
                                }
                                if ui.small_button("×").clicked() {
                                    manager.delete_sniffed_media(&[m.id.clone()]);
                                }
                            });
                        }
                    });
            });
        if !open || close_now {
            self.video_grabber.open = false;
        }
    }

    fn render_batch_grabber(
        &mut self,
        ctx: &egui::Context,
        manager: &Arc<DownloadManager>,
        runtime: &tokio::runtime::Handle,
        palette: &ThemePalette,
    ) {
        if !self.batch_grabber.open {
            return;
        }
        let mut open = true;
        let mut close_now = false;
        egui::Window::new("Batch & Site Link Grabber")
            .open(&mut open)
            .collapsible(false)
            .default_width(660.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Wildcard URL:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.batch_grabber.wildcard_pattern)
                            .hint_text("https://example.com/file_[01-20].zip")
                            .desired_width(400.0),
                    );
                    if ui.button("Expand").clicked() {
                        let urls = expand_wildcard_url(&self.batch_grabber.wildcard_pattern, 500);
                        self.batch_grabber.links = urls
                            .into_iter()
                            .map(|u| {
                                let fname = infer_filename_from_url(&u, "", "");
                                let cat = detect_category(&fname, &u);
                                CrawledLink {
                                    url: u,
                                    filename: fname,
                                    category: cat,
                                    kind: "wildcard".to_string(),
                                }
                            })
                            .collect();
                        self.batch_grabber.checked = vec![true; self.batch_grabber.links.len()];
                        self.batch_grabber.status_msg = format!(
                            "Expanded {} URLs.",
                            self.batch_grabber.links.len()
                        );
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Crawl Page URL:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.batch_grabber.crawl_url)
                            .desired_width(390.0),
                    );
                    if ui.button("Crawl").clicked() {
                        let u = self.batch_grabber.crawl_url.trim().to_string();
                        if !u.is_empty() {
                            self.batch_grabber.status_msg = "Crawling page...".to_string();
                            let (tx, rx) = mpsc::channel();
                            self.batch_grabber.crawl_rx = Some(rx);
                            let mgr = manager.clone();
                            runtime.spawn(async move {
                                let res = mgr
                                    .crawl_page_async(&u, "")
                                    .await
                                    .map_err(|e| e.to_string());
                                let _ = tx.send(res);
                            });
                        }
                    }
                });

                if !self.batch_grabber.status_msg.is_empty() {
                    ui.colored_label(palette.text_secondary, &self.batch_grabber.status_msg);
                }

                ui.horizontal(|ui| {
                    if ui.small_button("Select All").clicked() {
                        for b in &mut self.batch_grabber.checked {
                            *b = true;
                        }
                    }
                    if ui.small_button("Select None").clicked() {
                        for b in &mut self.batch_grabber.checked {
                            *b = false;
                        }
                    }
                });

                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    for (idx, link) in self.batch_grabber.links.iter().enumerate() {
                        if let Some(chk) = self.batch_grabber.checked.get_mut(idx) {
                            ui.checkbox(
                                chk,
                                format!("[{}] {} — {}", link.category, link.filename, link.url),
                            );
                        }
                    }
                });

                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("Download Selected").color(egui::Color32::WHITE))
                                .fill(palette.accent_dark),
                        )
                        .clicked()
                    {
                        for (idx, link) in self.batch_grabber.links.iter().enumerate() {
                            if *self.batch_grabber.checked.get(idx).unwrap_or(&false) {
                                manager.add_download(AddDownloadParams {
                                    url: link.url.clone(),
                                    filename: link.filename.clone(),
                                    category: link.category.clone(),
                                    start_now: true,
                                    ..Default::default()
                                });
                            }
                        }
                        close_now = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close_now = true;
                    }
                });
            });
        if !open || close_now {
            self.batch_grabber.open = false;
        }
    }

    fn render_properties(
        &mut self,
        ctx: &egui::Context,
        manager: &Arc<DownloadManager>,
        palette: &ThemePalette,
    ) {
        if !self.properties.open {
            return;
        }
        let item_opt = manager.items.read().get(&self.properties.item_id).cloned();
        let Some(item) = item_opt else {
            self.properties.open = false;
            return;
        };
        let mut open = true;
        let mut close_now = false;
        egui::Window::new(format!("Properties — {}", item.filename))
            .open(&mut open)
            .collapsible(false)
            .default_width(540.0)
            .show(ctx, |ui| {
                ui.label(format!("URL: {}", item.url));
                ui.label(format!("Save To: {}", item.full_path().to_string_lossy()));
                ui.label(format!(
                    "Status: {} • {:.1}% • {} / {} • {} • ETA: {}",
                    item.status.label(),
                    item.progress(),
                    format_bytes(item.downloaded_size),
                    format_bytes(item.total_size),
                    format_speed(item.speed),
                    format_eta(item.eta)
                ));
                if !item.error_message.is_empty() {
                    ui.colored_label(palette.error, format!("Error: {}", item.error_message));
                }
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("Refresh URL:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.properties.refresh_url_input)
                            .desired_width(320.0),
                    );
                    if ui.button("Apply & Resume").clicked() {
                        let new_u = self.properties.refresh_url_input.trim().to_string();
                        if !new_u.is_empty() {
                            manager.refresh_download_url(&item.id, &new_u);
                        }
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Open File").clicked() {
                        open_file_in_os(&item.full_path());
                    }
                    if ui.button("Open Folder").clicked() {
                        reveal_in_explorer(&item.full_path());
                    }
                    if ui.button("Close").clicked() {
                        close_now = true;
                    }
                });
            });
        if !open || close_now {
            self.properties.open = false;
        }
    }

    fn render_settings(
        &mut self,
        ctx: &egui::Context,
        manager: &Arc<DownloadManager>,
        palette: &ThemePalette,
        wallpaper: &mut WallpaperManager,
    ) {
        if !self.settings.open {
            return;
        }
        let mut open = true;
        let mut close_now = false;
        egui::Window::new("Settings — DG Download Manager")
            .open(&mut open)
            .collapsible(false)
            .default_width(640.0)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (idx, name) in [
                        "General",
                        "Connections & Limits",
                        "Browser & Integration",
                        "BitTorrent",
                        "Theme & Wallpaper",
                    ]
                    .iter()
                    .enumerate()
                    {
                        ui.selectable_value(&mut self.settings.tab, idx, *name);
                    }
                });
                ui.separator();
                let d = &mut self.settings.draft;
                match self.settings.tab {
                    0 => {
                        ui.horizontal(|ui| {
                            ui.label("Default Save Dir:");
                            ui.add(
                                egui::TextEdit::singleline(&mut d.default_save_dir)
                                    .desired_width(320.0),
                            );
                            if ui.button("Browse...").clicked() {
                                if let Some(p) = rfd::FileDialog::new()
                                    .set_directory(&d.default_save_dir)
                                    .pick_folder()
                                {
                                    d.default_save_dir = p.to_string_lossy().to_string();
                                }
                            }
                        });
                        ui.checkbox(&mut d.categorize_folders, "Organize downloads into category folders");
                        ui.checkbox(&mut d.confirm_before_download, "Show confirmation dialog for browser downloads");
                        ui.checkbox(&mut d.minimize_to_tray, "Minimize to system tray");
                        ui.checkbox(&mut d.close_to_tray, "Close button sends to tray");
                        ui.checkbox(&mut d.show_floating_widget, "Show always-on-top floating speed widget");
                        ui.checkbox(&mut d.clipboard_monitor, "Monitor clipboard for download links");
                    }
                    1 => {
                        egui::Grid::new("settings_conn")
                            .num_columns(2)
                            .spacing([10.0, 6.0])
                            .show(ui, |ui| {
                                ui.label("Default Connections (1-32):");
                                ui.add(egui::DragValue::new(&mut d.max_connections).range(1..=32));
                                ui.end_row();
                                ui.label("Max Concurrent Downloads:");
                                ui.add(egui::DragValue::new(&mut d.max_concurrent_downloads).range(1..=16));
                                ui.end_row();
                                ui.label("Global Speed Limit (KB/s):");
                                ui.add(egui::DragValue::new(&mut d.global_speed_limit_kbps).range(0..=1_000_000));
                                ui.end_row();
                                ui.label("Proxy URL:");
                                ui.add(egui::TextEdit::singleline(&mut d.proxy_url).desired_width(280.0));
                                ui.end_row();
                                ui.label("User-Agent:");
                                ui.add(egui::TextEdit::singleline(&mut d.user_agent).desired_width(280.0));
                                ui.end_row();
                            });
                        ui.checkbox(&mut d.speed_limiter_enabled, "Enable Global Speed Limiter");
                    }
                    2 => {
                        ui.horizontal(|ui| {
                            ui.label("Local Bridge Port:");
                            ui.add(egui::DragValue::new(&mut d.bridge_port).range(1024..=65535));
                        });
                        ui.horizontal(|ui| {
                            ui.label("Chrome Extension ID:");
                            ui.add(egui::TextEdit::singleline(&mut d.extension_id).desired_width(300.0));
                        });
                        if ui.button("Re-register Native Messaging Host").clicked() {
                            match register_native_messaging_host(&d.extension_id) {
                                Ok(p) => {
                                    self.settings.status_msg = format!("Registered: {}", p.display());
                                }
                                Err(e) => {
                                    self.settings.status_msg = format!("Error: {e}");
                                }
                            }
                        }
                        if !self.settings.status_msg.is_empty() {
                            ui.colored_label(palette.success, &self.settings.status_msg);
                        }
                    }
                    3 => {
                        ui.horizontal(|ui| {
                            ui.label("Torrent Listen Port:");
                            ui.add(egui::DragValue::new(&mut d.torrent_listen_port).range(1024..=65535));
                        });
                        ui.horizontal(|ui| {
                            ui.label("Download Limit (KB/s, 0=max):");
                            ui.add(egui::DragValue::new(&mut d.torrent_download_limit_kbps).range(0..=1_000_000));
                        });
                        ui.horizontal(|ui| {
                            ui.label("Upload Limit (KB/s, 0=max):");
                            ui.add(egui::DragValue::new(&mut d.torrent_upload_limit_kbps).range(0..=1_000_000));
                        });
                        ui.checkbox(&mut d.torrent_enable_dht, "Enable DHT");
                        ui.checkbox(&mut d.torrent_stop_on_complete, "Stop seeding when download finishes");
                    }
                    _ => {
                        egui::ScrollArea::vertical()
                            .id_salt("settings_theme_scroll")
                            .max_height(420.0)
                            .show(ui, |ui| {
                                ui.label(egui::RichText::new("Color Theme Preset").strong());
                                ui.add_space(3.0);
                                ui.horizontal_wrapped(|ui| {
                                    for (id, label) in THEME_PRESETS {
                                        let preset_p = ThemePalette::preset(id);
                                        let selected = d.theme_preset.eq_ignore_ascii_case(id);
                                        let (rect, resp) = ui.allocate_exact_size(
                                            egui::vec2(94.0, 28.0),
                                            egui::Sense::click(),
                                        );
                                        let bg = if selected {
                                            palette.selection_bg
                                        } else if resp.hovered() {
                                            palette.bg_hover
                                        } else {
                                            palette.bg_elevated
                                        };
                                        let stroke_col = if selected {
                                            palette.accent
                                        } else {
                                            palette.border
                                        };
                                        let painter = ui.painter();
                                        painter.rect_filled(rect, 4.0, bg);
                                        painter.rect_stroke(
                                            rect,
                                            4.0,
                                            egui::Stroke::new(
                                                if selected { 1.5_f32 } else { 1.0_f32 },
                                                stroke_col,
                                            ),
                                            egui::StrokeKind::Inside,
                                        );
                                        let swatch_center = egui::pos2(rect.left() + 13.0, rect.center().y);
                                        painter.circle_filled(swatch_center, 6.0, preset_p.accent);
                                        painter.circle_stroke(
                                            swatch_center,
                                            6.0,
                                            egui::Stroke::new(1.0_f32, preset_p.bg_main),
                                        );
                                        painter.text(
                                            egui::pos2(rect.left() + 24.0, rect.center().y),
                                            egui::Align2::LEFT_CENTER,
                                            *label,
                                            egui::FontId::proportional(12.5),
                                            palette.text_primary,
                                        );
                                        if resp.clicked() {
                                            d.theme_preset = (*id).to_string();
                                        }
                                    }
                                });

                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.label("Accent Color:");
                                    let base_accent = ThemePalette::preset(&d.theme_preset).accent;
                                    let mut col = parse_hex_color(&d.accent_color_hex).unwrap_or(base_accent);
                                    if ui.color_edit_button_srgba(&mut col).changed() {
                                        d.accent_color_hex = color_to_hex(col);
                                    }
                                    ui.add(
                                        egui::TextEdit::singleline(&mut d.accent_color_hex)
                                            .hint_text("Preset default (#RRGGBB)")
                                            .desired_width(140.0),
                                    );
                                    if !d.accent_color_hex.is_empty() && ui.small_button("Use Preset").clicked() {
                                        d.accent_color_hex.clear();
                                    }
                                });

                                ui.checkbox(
                                    &mut d.theme_apply_to_widget,
                                    "Apply theme colors to floating speed widget",
                                );

                                ui.add_space(6.0);
                                ui.separator();
                                ui.add_space(4.0);

                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new("Background Wallpaper").strong());
                                    ui.colored_label(
                                        palette.text_muted,
                                        "(live preview — click Save to keep)",
                                    );
                                });
                                ui.add_space(2.0);
                                ui.checkbox(&mut d.wallpaper_enabled, "Enable custom wallpaper background");

                                ui.horizontal(|ui| {
                                    ui.label("Image:");
                                    ui.add(
                                        egui::TextEdit::singleline(&mut d.wallpaper_path)
                                            .hint_text("Choose a PNG, JPG, BMP, TIFF, WebP, or GIF image...")
                                            .desired_width(340.0),
                                    );
                                    if ui.button("Browse...").clicked() {
                                        if let Some(file) = rfd::FileDialog::new()
                                            .add_filter(
                                                "Images",
                                                &["png", "jpg", "jpeg", "bmp", "tif", "tiff", "webp", "gif"],
                                            )
                                            .pick_file()
                                        {
                                            let chosen = if self.settings.copy_wallpaper_to_appdata {
                                                match copy_wallpaper_to_appdata(&file) {
                                                    Ok(copied) => {
                                                        self.settings.status_msg = format!(
                                                            "Wallpaper copied to app data folder."
                                                        );
                                                        copied
                                                    }
                                                    Err(e) => {
                                                        self.settings.status_msg = format!(
                                                            "Using original path (copy failed: {e})"
                                                        );
                                                        file
                                                    }
                                                }
                                            } else {
                                                file
                                            };
                                            d.wallpaper_path = chosen.to_string_lossy().to_string();
                                            d.wallpaper_enabled = true;
                                            wallpaper.force_reload();
                                        }
                                    }
                                    if ui.button("Clear").clicked() {
                                        d.wallpaper_path.clear();
                                        d.wallpaper_enabled = false;
                                        self.settings.status_msg.clear();
                                        wallpaper.clear();
                                    }
                                });

                                ui.checkbox(
                                    &mut self.settings.copy_wallpaper_to_appdata,
                                    "Copy selected image into app data folder (safe if original moves)",
                                );

                                // Status / resolution / error feedback
                                if let Some(ref err) = wallpaper.error_msg {
                                    ui.colored_label(palette.error, err);
                                } else if let Some([w, h]) = wallpaper.image_size() {
                                    ui.colored_label(
                                        palette.success,
                                        format!("Loaded: {w} × {h} px"),
                                    );
                                } else if !self.settings.status_msg.is_empty() {
                                    ui.colored_label(palette.text_secondary, &self.settings.status_msg);
                                }

                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        let preview_palette = ThemePalette::from_settings(d);
                                        wallpaper.render_thumbnail_preview(
                                            ui,
                                            egui::vec2(210.0, 128.0),
                                            d,
                                            &preview_palette,
                                        );
                                    });
                                    ui.add_space(10.0);
                                    ui.vertical(|ui| {
                                        egui::Grid::new("wp_controls_grid")
                                            .num_columns(2)
                                            .spacing([10.0, 6.0])
                                            .show(ui, |ui| {
                                                ui.label("Fit Mode:");
                                                let current_label = WALLPAPER_FIT_MODES
                                                    .iter()
                                                    .find(|(id, _)| *id == d.wallpaper_fit)
                                                    .map(|(_, l)| *l)
                                                    .unwrap_or("Fill (Cover)");
                                                egui::ComboBox::from_id_salt("wp_fit_combo")
                                                    .selected_text(current_label)
                                                    .width(150.0)
                                                    .show_ui(ui, |ui| {
                                                        for (id, label) in WALLPAPER_FIT_MODES {
                                                            ui.selectable_value(
                                                                &mut d.wallpaper_fit,
                                                                (*id).to_string(),
                                                                *label,
                                                            );
                                                        }
                                                    });
                                                ui.end_row();

                                                ui.label("Wallpaper Opacity:");
                                                let mut op = (d.wallpaper_opacity as f32 * 100.0).clamp(5.0, 100.0);
                                                if ui
                                                    .add(egui::Slider::new(&mut op, 5.0..=100.0).suffix("%"))
                                                    .changed()
                                                {
                                                    d.wallpaper_opacity = (op / 100.0) as f64;
                                                }
                                                ui.end_row();

                                                ui.label("Background Dim:");
                                                let mut dim = (d.wallpaper_dim as f32 * 100.0).clamp(0.0, 90.0);
                                                if ui
                                                    .add(egui::Slider::new(&mut dim, 0.0..=90.0).suffix("%"))
                                                    .changed()
                                                {
                                                    d.wallpaper_dim = (dim / 100.0) as f64;
                                                }
                                                ui.end_row();

                                                ui.label("Panel Opacity:");
                                                let mut pop = (d.wallpaper_panel_opacity as f32 * 100.0).clamp(15.0, 100.0);
                                                if ui
                                                    .add(egui::Slider::new(&mut pop, 15.0..=100.0).suffix("%"))
                                                    .changed()
                                                {
                                                    d.wallpaper_panel_opacity = (pop / 100.0) as f64;
                                                }
                                                ui.end_row();

                                                ui.label("Blur (Frosted):");
                                                let mut blur = d.wallpaper_blur as u32;
                                                if ui
                                                    .add(egui::Slider::new(&mut blur, 0..=12).suffix(" px"))
                                                    .changed()
                                                {
                                                    d.wallpaper_blur = blur as usize;
                                                }
                                                ui.end_row();
                                            });
                                    });
                                });

                                ui.add_space(6.0);
                                if ui.button("Reset Theme & Wallpaper to Default").clicked() {
                                    let def = AppSettings::default();
                                    d.theme_preset = def.theme_preset;
                                    d.accent_color_hex = def.accent_color_hex;
                                    d.wallpaper_enabled = def.wallpaper_enabled;
                                    d.wallpaper_path = def.wallpaper_path;
                                    d.wallpaper_fit = def.wallpaper_fit;
                                    d.wallpaper_opacity = def.wallpaper_opacity;
                                    d.wallpaper_dim = def.wallpaper_dim;
                                    d.wallpaper_panel_opacity = def.wallpaper_panel_opacity;
                                    d.wallpaper_blur = def.wallpaper_blur;
                                    d.theme_apply_to_widget = def.theme_apply_to_widget;
                                    self.settings.status_msg = "Reset to default theme.".to_string();
                                    wallpaper.clear();
                                }
                            });
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("Save Settings").color(egui::Color32::WHITE))
                                .fill(palette.accent_dark),
                        )
                        .clicked()
                    {
                        manager.update_settings(self.settings.draft.clone());
                        let _ = register_native_messaging_host(&self.settings.draft.extension_id);
                        close_now = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close_now = true;
                    }
                });
            });
        if !open || close_now {
            self.settings.open = false;
        }
    }

    fn render_scheduler(
        &mut self,
        ctx: &egui::Context,
        manager: &Arc<DownloadManager>,
        palette: &ThemePalette,
    ) {
        if !self.scheduler.open {
            return;
        }
        let mut open = true;
        let mut close_now = false;
        egui::Window::new("Download Scheduler & Queue Control")
            .open(&mut open)
            .collapsible(false)
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.checkbox(&mut self.scheduler.enabled, "Enable scheduled start/stop");
                ui.horizontal(|ui| {
                    ui.label("Start Time (HH:MM):");
                    ui.add(egui::TextEdit::singleline(&mut self.scheduler.start_time).desired_width(80.0));
                });
                ui.checkbox(&mut self.scheduler.stop_enabled, "Stop Queue at (HH:MM):");
                if self.scheduler.stop_enabled {
                    ui.add(egui::TextEdit::singleline(&mut self.scheduler.stop_time).desired_width(80.0));
                }
                ui.horizontal(|ui| {
                    ui.label("On Queue Complete:");
                    egui::ComboBox::from_id_salt("sched_on_comp")
                        .selected_text(&self.scheduler.on_complete)
                        .show_ui(ui, |ui| {
                            for opt in ["none", "notify", "sleep", "shutdown", "exit"] {
                                ui.selectable_value(&mut self.scheduler.on_complete, opt.to_string(), opt);
                            }
                        });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("Save Schedule").color(egui::Color32::WHITE))
                                .fill(palette.accent_dark),
                        )
                        .clicked()
                    {
                        let mut s = manager.settings.read().clone();
                        s.scheduler_enabled = self.scheduler.enabled;
                        s.scheduler_start_time = self.scheduler.start_time.clone();
                        s.scheduler_stop_enabled = self.scheduler.stop_enabled;
                        s.scheduler_stop_time = self.scheduler.stop_time.clone();
                        s.scheduler_on_complete = self.scheduler.on_complete.clone();
                        manager.update_settings(s);
                        close_now = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close_now = true;
                    }
                });
            });
        if !open || close_now {
            self.scheduler.open = false;
        }
    }

    fn render_alert(&mut self, ctx: &egui::Context) {
        let Some((title, msg)) = self.alert_msg.clone() else {
            return;
        };
        let mut open = true;
        let mut close_now = false;
        egui::Window::new(&title)
            .open(&mut open)
            .collapsible(false)
            .default_width(380.0)
            .show(ctx, |ui| {
                ui.label(&msg);
                ui.add_space(8.0);
                if ui.button("OK").clicked() {
                    close_now = true;
                }
            });
        if !open || close_now {
            self.alert_msg = None;
        }
    }
}
