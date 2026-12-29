#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod dialogs;
mod floating_widget;
mod theme;
mod tray;
mod wallpaper;

use crate::dialogs::{DialogCommand, ModalsState};
use crate::floating_widget::{FloatingAction, FloatingWidgetState};
use crate::theme::{
    apply_theme, apply_windows_titlebar_mode, find_main_window_hwnd, generate_app_icon_rgba,
    win32_hide_window, win32_is_window_iconic, win32_is_window_visible_and_not_iconic,
    win32_restore_and_focus_window, ThemePalette,
};
use crate::tray::{TrayAction, TrayController};
use crate::wallpaper::WallpaperManager;
use dgdm_core::bridge::native_install::register_native_messaging_host;
use dgdm_core::bridge::server::start_bridge_server;
use dgdm_core::config::CATEGORIES_ORDER;
use dgdm_core::database::Database;
use dgdm_core::engine::manager::{DownloadManager, ManagerEvent, PendingPrompt};
use dgdm_core::models::{DownloadItem, DownloadStatus, DownloadType};
use dgdm_core::utils::{
    format_bytes, format_eta, format_speed, open_file_in_os, reveal_in_explorer,
    trigger_power_action,
};
use eframe::egui;
use std::collections::{HashMap, HashSet, VecDeque};
use std::env;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

#[cfg(windows)]
fn acquire_single_instance_mutex() -> bool {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let name: Vec<u16> = "Global\\DGDownloadManagerSingleInstance\0"
        .encode_utf16()
        .collect();
    unsafe {
        let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        let err = GetLastError();
        !handle.is_null() && err != 183
    }
}

#[cfg(not(windows))]
fn acquire_single_instance_mutex() -> bool {
    true
}

fn progress_bar_text(pct: f64) -> String {
    let blocks = 12usize;
    let clamped = pct.clamp(0.0, 100.0);
    let filled = ((clamped / 100.0) * blocks as f64).round() as usize;
    let empty = blocks.saturating_sub(filled);
    format!(
        "{}{} {:5.1}%",
        "█".repeat(filled),
        "░".repeat(empty),
        clamped
    )
}

fn format_unix_hhmm(ts: f64) -> String {
    if ts <= 0.0 {
        return "--".to_string();
    }
    let secs = ts as u64;
    let mins = (secs / 60) % (24 * 60);
    format!("{:02}:{:02}", mins / 60, mins % 60)
}

struct MainWindowApp {
    rt: tokio::runtime::Runtime,
    manager: Arc<DownloadManager>,
    events_rx: broadcast::Receiver<ManagerEvent>,
    bridge_shutdown: CancellationToken,
    tray: TrayController,
    floating: FloatingWidgetState,
    modals: ModalsState,

    selected_category: String,
    search_query: String,
    selected_ids: HashSet<String>,
    speed_history: VecDeque<f64>,
    last_speed_sample: Instant,
    last_clipboard_check: Instant,
    last_clipboard_text: String,
    clipboard: Option<arboard::Clipboard>,
    hidden_to_tray: Arc<AtomicBool>,
    main_hwnd: Arc<AtomicIsize>,
    last_show_at: Arc<std::sync::Mutex<Instant>>,
    last_hide_at: Instant,
    dark_titlebar_applied: bool,
    last_theme_sig: Option<(ThemePalette, bool, u32)>,
    last_titlebar_dark: Option<bool>,
    wallpaper: WallpaperManager,
    pending_delete_confirm: Option<Vec<String>>,
    exiting: bool,
}

impl MainWindowApp {
    fn new(
        rt: tokio::runtime::Runtime,
        manager: Arc<DownloadManager>,
        events_rx: broadcast::Receiver<ManagerEvent>,
        bridge_shutdown: CancellationToken,
        egui_ctx: egui::Context,
        hidden_to_tray: Arc<AtomicBool>,
        main_hwnd: Arc<AtomicIsize>,
        last_show_at: Arc<std::sync::Mutex<Instant>>,
        start_minimized: bool,
        initial_target: String,
    ) -> Self {
        let cfg = manager.settings.read().clone();
        let hwnd_for_tray = main_hwnd.clone();
        let hidden_for_tray = hidden_to_tray.clone();
        let show_at_for_tray = last_show_at.clone();
        let ctx_for_tray = egui_ctx.clone();
        let mgr_for_tray = manager.clone();
        let bs_for_tray = bridge_shutdown.clone();
        let tray = TrayController::start(move |action| {
            match action {
                TrayAction::Show | TrayAction::AddUrl | TrayAction::VideoGrabber => {
                    if let Ok(mut g) = show_at_for_tray.lock() {
                        *g = Instant::now();
                    }
                    hidden_for_tray.store(false, Ordering::SeqCst);
                    #[cfg(windows)]
                    win32_restore_and_focus_window(hwnd_for_tray.load(Ordering::SeqCst));
                    ctx_for_tray.request_repaint();
                }
                TrayAction::PauseAll => {
                    mgr_for_tray.pause_all();
                    ctx_for_tray.request_repaint();
                }
                TrayAction::ResumeAll => {
                    mgr_for_tray.resume_all();
                    ctx_for_tray.request_repaint();
                }
                TrayAction::ToggleLimiter => {
                    mgr_for_tray.toggle_speed_limiter(None);
                    ctx_for_tray.request_repaint();
                }
                TrayAction::Exit => {
                    if hidden_for_tray.load(Ordering::SeqCst) {
                        bs_for_tray.cancel();
                        mgr_for_tray.shutdown();
                        std::process::exit(0);
                    }
                    ctx_for_tray.request_repaint();
                }
                TrayAction::ToggleWidget => {
                    ctx_for_tray.request_repaint();
                }
            }
        });
        let floating = FloatingWidgetState::new(
            cfg.show_floating_widget,
            cfg.floating_x,
            cfg.floating_y,
        );
        hidden_to_tray.store(start_minimized, Ordering::SeqCst);
        let mut app = Self {
            rt,
            manager,
            events_rx,
            bridge_shutdown,
            tray,
            floating,
            modals: ModalsState::default(),
            selected_category: "All Downloads".to_string(),
            search_query: String::new(),
            selected_ids: HashSet::new(),
            speed_history: VecDeque::from(vec![0.0; 48]),
            last_speed_sample: Instant::now(),
            last_clipboard_check: Instant::now(),
            last_clipboard_text: String::new(),
            clipboard: arboard::Clipboard::new().ok(),
            hidden_to_tray,
            main_hwnd,
            last_show_at,
            last_hide_at: Instant::now() - Duration::from_secs(5),
            dark_titlebar_applied: false,
            last_theme_sig: None,
            last_titlebar_dark: None,
            wallpaper: WallpaperManager::default(),
            pending_delete_confirm: None,
            exiting: false,
        };
        if !initial_target.is_empty() {
            app.handle_drop_or_add(&initial_target);
        }
        app
    }

    fn show_window(&mut self, ctx: &egui::Context) {
        self.hidden_to_tray.store(false, Ordering::SeqCst);
        if let Ok(mut g) = self.last_show_at.lock() {
            *g = Instant::now();
        }
        #[cfg(windows)]
        {
            if self.main_hwnd.load(Ordering::SeqCst) == 0 {
                self.main_hwnd
                    .store(find_main_window_hwnd(), Ordering::SeqCst);
            }
            win32_restore_and_focus_window(self.main_hwnd.load(Ordering::SeqCst));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }

    fn hide_to_tray(&mut self, ctx: &egui::Context) {
        self.hidden_to_tray.store(true, Ordering::SeqCst);
        self.last_hide_at = Instant::now();
        #[cfg(windows)]
        {
            let hwnd = self.main_hwnd.load(Ordering::SeqCst);
            if hwnd != 0 {
                win32_hide_window(hwnd);
                return;
            }
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }

    fn handle_drop_or_add(&mut self, target: &str) {
        let t = target.trim();
        let lower = t.to_lowercase();
        if (lower.ends_with(".torrent") && Path::new(t).exists()) || lower.starts_with("magnet:") {
            self.modals
                .add_torrent
                .open_with(&self.manager, self.rt.handle(), t.to_string());
        } else if !t.is_empty() {
            self.modals.add_download.open_with(
                &self.manager,
                self.rt.handle(),
                Some(serde_json::json!({ "url": t })),
            );
        } else {
            self.modals
                .add_download
                .open_with(&self.manager, self.rt.handle(), None);
        }
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        for prompt in self.manager.drain_prompts() {
            match prompt {
                PendingPrompt::Download(payload) => {
                    self.show_window(ctx);
                    self.modals.add_download.open_with(
                        &self.manager,
                        self.rt.handle(),
                        Some(payload),
                    );
                }
                PendingPrompt::Batch(links) => {
                    self.show_window(ctx);
                    self.modals.batch_grabber.open_with(Some(links));
                }
            }
        }

        loop {
            match self.events_rx.try_recv() {
                Ok(ev) => match ev {
                    ManagerEvent::SettingsUpdated(cfg) => {
                        self.floating.visible = cfg.show_floating_widget;
                    }
                    ManagerEvent::PromptDownload(_) | ManagerEvent::PromptBatch(_) => {}
                    ManagerEvent::RequestShutdown(reason) => {
                        if !self.exiting && !self.modals.shutdown_countdown.open {
                            self.show_window(ctx);
                            self.modals.shutdown_countdown.open = true;
                            self.modals.shutdown_countdown.reason = if reason.is_empty() {
                                "All downloads finished.".to_string()
                            } else {
                                reason
                            };
                            self.modals.shutdown_countdown.started_at = Some(Instant::now());
                            self.modals.shutdown_countdown.seconds = 15;
                        }
                    }
                    ManagerEvent::RequestExit(_) => {
                        self.quit_app(ctx);
                    }
                    _ => {}
                },
                Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
                Err(broadcast::error::TryRecvError::Empty)
                | Err(broadcast::error::TryRecvError::Closed) => break,
            }
        }
    }

    fn poll_tray(&mut self, ctx: &egui::Context) {
        for action in self.tray.poll_actions() {
            match action {
                TrayAction::Show => self.show_window(ctx),
                TrayAction::AddUrl => {
                    self.show_window(ctx);
                    self.modals
                        .add_download
                        .open_with(&self.manager, self.rt.handle(), None);
                }
                TrayAction::VideoGrabber => {
                    self.show_window(ctx);
                    self.modals.video_grabber.open_with(String::new());
                }
                TrayAction::ToggleWidget => {
                    self.floating.visible = !self.floating.visible;
                    let mut cfg = self.manager.settings.read().clone();
                    cfg.show_floating_widget = self.floating.visible;
                    self.manager.update_settings(cfg);
                }
                TrayAction::PauseAll => self.manager.pause_all(),
                TrayAction::ResumeAll => self.manager.resume_all(),
                TrayAction::ToggleLimiter => {
                    self.manager.toggle_speed_limiter(None);
                }
                TrayAction::Exit => self.quit_app(ctx),
            }
        }
    }

    fn poll_clipboard(&mut self, ctx: &egui::Context) {
        if self.last_clipboard_check.elapsed() < Duration::from_millis(1200) {
            return;
        }
        self.last_clipboard_check = Instant::now();
        if !self.manager.settings.read().clipboard_monitor {
            return;
        }
        let Some(cb) = &mut self.clipboard else {
            return;
        };
        let Ok(raw) = cb.get_text() else {
            return;
        };
        let clip = raw.trim().to_string();
        if clip.is_empty() || clip == self.last_clipboard_text {
            return;
        }
        self.last_clipboard_text = clip.clone();
        let lower = clip.to_lowercase();
        if (lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("magnet:"))
            && !clip.contains(' ')
            && clip.len() < 2048
        {
            let base = lower.split('?').next().unwrap_or("");
            let is_match = lower.starts_with("magnet:")
                || [
                    ".zip", ".rar", ".7z", ".exe", ".msi", ".iso", ".mp4", ".mkv", ".mp3", ".pdf",
                    ".torrent", ".m3u8",
                ]
                .iter()
                .any(|ext| base.ends_with(ext));
            if is_match {
                self.show_window(ctx);
                self.handle_drop_or_add(&clip);
            }
        }
    }

    fn matches_filter(&self, item: &DownloadItem) -> bool {
        match self.selected_category.as_str() {
            "Active" => {
                if !matches!(
                    item.status,
                    DownloadStatus::Downloading
                        | DownloadStatus::Probing
                        | DownloadStatus::Merging
                        | DownloadStatus::Queued
                        | DownloadStatus::Seeding
                ) {
                    return false;
                }
            }
            "Unfinished" => {
                if item.status == DownloadStatus::Completed {
                    return false;
                }
            }
            "Finished" => {
                if item.status != DownloadStatus::Completed {
                    return false;
                }
            }
            "All Downloads" => {}
            cat => {
                if item.category != cat {
                    return false;
                }
            }
        }
        let q = self.search_query.trim().to_lowercase();
        if !q.is_empty()
            && !item.filename.to_lowercase().contains(&q)
            && !item.url.to_lowercase().contains(&q)
        {
            return false;
        }
        true
    }

    fn quit_app(&mut self, ctx: &egui::Context) {
        if self.exiting {
            return;
        }
        self.exiting = true;
        self.bridge_shutdown.cancel();
        self.manager.shutdown();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

impl eframe::App for MainWindowApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let active_cfg = if self.modals.settings.open {
            self.modals.settings.draft.clone()
        } else {
            self.manager.settings.read().clone()
        };
        let palette = ThemePalette::from_settings(&active_cfg);
        self.wallpaper
            .ensure_loaded(ctx, &active_cfg.wallpaper_path, active_cfg.wallpaper_blur);
        let wp_active = self.wallpaper.is_active(&active_cfg);
        let pop = active_cfg.wallpaper_panel_opacity.clamp(0.15, 1.0);
        let theme_sig = (palette, wp_active, (pop * 1000.0).round() as u32);

        if !self.dark_titlebar_applied {
            self.dark_titlebar_applied = true;
            apply_theme(ctx, &palette, wp_active, pop);
            self.last_theme_sig = Some(theme_sig);
            #[cfg(windows)]
            {
                let hwnd = find_main_window_hwnd();
                if hwnd != 0 {
                    self.main_hwnd.store(hwnd, Ordering::SeqCst);
                }
                apply_windows_titlebar_mode(hwnd, palette.is_dark);
                self.last_titlebar_dark = Some(palette.is_dark);
            }
            if self.hidden_to_tray.load(Ordering::SeqCst) {
                self.hide_to_tray(ctx);
            }
        } else {
            if self.main_hwnd.load(Ordering::SeqCst) == 0 {
                #[cfg(windows)]
                {
                    let hwnd = find_main_window_hwnd();
                    if hwnd != 0 {
                        self.main_hwnd.store(hwnd, Ordering::SeqCst);
                    }
                }
            }
            if self.last_theme_sig != Some(theme_sig) {
                apply_theme(ctx, &palette, wp_active, pop);
                self.last_theme_sig = Some(theme_sig);
            }
            #[cfg(windows)]
            if self.last_titlebar_dark != Some(palette.is_dark) {
                apply_windows_titlebar_mode(self.main_hwnd.load(Ordering::SeqCst), palette.is_dark);
                self.last_titlebar_dark = Some(palette.is_dark);
            }
        }

        // If user clicked the taskbar button to un-minimize, keep state synced
        if self.hidden_to_tray.load(Ordering::SeqCst)
            && self.last_hide_at.elapsed() > Duration::from_millis(400)
        {
            #[cfg(windows)]
            {
                if win32_is_window_visible_and_not_iconic(self.main_hwnd.load(Ordering::SeqCst)) {
                    self.hidden_to_tray.store(false, Ordering::SeqCst);
                }
            }
        }

        if ctx.input(|i| i.viewport().close_requested()) && !self.exiting {
            if self.manager.settings.read().close_to_tray {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.hide_to_tray(ctx);
            } else {
                self.quit_app(ctx);
                return;
            }
        }

        let show_elapsed = self
            .last_show_at
            .lock()
            .map(|g| g.elapsed())
            .unwrap_or_else(|_| Duration::from_secs(5));
        if !self.hidden_to_tray.load(Ordering::SeqCst)
            && show_elapsed > Duration::from_millis(700)
            && self.manager.settings.read().minimize_to_tray
        {
            let is_min = ctx.input(|i| i.viewport().minimized == Some(true)) || {
                #[cfg(windows)]
                {
                    win32_is_window_iconic(self.main_hwnd.load(Ordering::SeqCst))
                }
                #[cfg(not(windows))]
                {
                    false
                }
            };
            if is_min {
                self.hide_to_tray(ctx);
            }
        }

        let dropped: Vec<String> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.as_ref().map(|p| p.to_string_lossy().to_string()))
                .collect()
        });
        for path in dropped {
            if path.to_lowercase().ends_with(".torrent") {
                self.handle_drop_or_add(&path);
            }
        }

        self.drain_events(ctx);
        self.poll_tray(ctx);
        self.poll_clipboard(ctx);

        let (dl_bps, ul_bps, active_count) = self.manager.get_total_speeds();
        if self.last_speed_sample.elapsed() >= Duration::from_millis(300) {
            self.last_speed_sample = Instant::now();
            if self.speed_history.len() >= 48 {
                self.speed_history.pop_front();
            }
            self.speed_history.push_back(dl_bps);
            self.floating.push_speed(dl_bps);
        }

        let widget_palette = if active_cfg.theme_apply_to_widget {
            palette
        } else {
            ThemePalette::default()
        };
        match self.floating.render(ctx, dl_bps, ul_bps, active_count, &widget_palette) {
            FloatingAction::RestoreMain => self.show_window(ctx),
            FloatingAction::OpenAddUrl => {
                self.show_window(ctx);
                self.modals
                    .add_download
                    .open_with(&self.manager, self.rt.handle(), None);
            }
            FloatingAction::TogglePauseAll => {
                if active_count > 0 {
                    self.manager.pause_all();
                } else {
                    self.manager.resume_all();
                }
            }
            FloatingAction::HideWidget => {
                self.floating.visible = false;
                let mut cfg = self.manager.settings.read().clone();
                cfg.show_floating_widget = false;
                self.manager.update_settings(cfg);
            }
            FloatingAction::DroppedFile(path) => {
                self.show_window(ctx);
                self.handle_drop_or_add(&path);
            }
            FloatingAction::None => {}
        }

        if self.hidden_to_tray.load(Ordering::SeqCst) {
            ctx.request_repaint_after(Duration::from_millis(250));
            return;
        }

        let mut all_items: Vec<DownloadItem> =
            self.manager.items.read().values().cloned().collect();
        all_items.sort_by(|a, b| b.added_at.total_cmp(&a.added_at));

        // Paint background color + wallpaper behind all panels
        self.wallpaper.render_background(ctx, &active_cfg, &palette);

        let toolbar_fill = palette.panel_fill(palette.bg_surface, wp_active, pop);
        let sidebar_fill = palette.panel_fill(palette.bg_sidebar, wp_active, (pop * 0.96).clamp(0.10, 1.0));
        let inspector_fill = palette.panel_fill(palette.bg_surface, wp_active, pop);
        let status_fill = palette.panel_fill(palette.bg_sidebar, wp_active, (pop + 0.08).clamp(0.15, 1.0));
        let central_fill = palette.panel_fill(palette.bg_main, wp_active, (pop * 0.55).clamp(0.05, 0.95));
        let chart_fill = palette.panel_fill(palette.bg_main, wp_active, (pop * 0.80).clamp(0.15, 0.98));

        // Top toolbar & filter bar
        egui::TopBottomPanel::top("toolbar_panel")
            .frame(egui::Frame::NONE.fill(toolbar_fill).inner_margin(8.0))
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("+ Add URL").color(egui::Color32::WHITE))
                                .fill(palette.accent_dark),
                        )
                        .clicked()
                    {
                        self.modals
                            .add_download
                            .open_with(&self.manager, self.rt.handle(), None);
                    }
                    if ui.button("🧲 Torrent").clicked() {
                        self.modals
                            .add_torrent
                            .open_with(&self.manager, self.rt.handle(), String::new());
                    }
                    if ui.button("🎬 Video").clicked() {
                        self.modals.video_grabber.open_with(String::new());
                    }
                    if ui.button("🕸 Site/Batch").clicked() {
                        self.modals.batch_grabber.open_with(None);
                    }
                    if ui.button("▶ Resume").clicked() {
                        let ids: Vec<String> = self.selected_ids.iter().cloned().collect();
                        for id in ids {
                            self.manager.start_download(&id, true);
                        }
                    }
                    if ui.button("⏸ Pause").clicked() {
                        let ids: Vec<String> = self.selected_ids.iter().cloned().collect();
                        for id in ids {
                            self.manager.pause_download(&id);
                        }
                    }
                    if ui.button("⏹ Pause All").clicked() {
                        self.manager.pause_all();
                    }
                    if ui.button("🗑 Delete").clicked() {
                        let ids: Vec<String> = self.selected_ids.iter().cloned().collect();
                        for id in ids {
                            self.manager.delete_download(&id, false);
                        }
                        self.selected_ids.clear();
                    }
                    if ui.button("🧹 Clear").clicked() {
                        self.manager.clear_completed();
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("⏻ Exit").clicked() {
                            self.quit_app(ctx);
                        }
                        if ui.button("⚙ Settings").clicked() {
                            self.modals.settings.draft = self.manager.settings.read().clone();
                            self.modals.settings.status_msg.clear();
                            self.modals.settings.open = true;
                        }
                        if ui.button("🎨 Theme").clicked() {
                            self.modals.settings.draft = self.manager.settings.read().clone();
                            self.modals.settings.status_msg.clear();
                            self.modals.settings.tab = 4;
                            self.modals.settings.open = true;
                        }
                    });
                });

                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(palette.text_secondary, "Filter:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.search_query).desired_width(150.0),
                    );
                    if ui.button("▶ Start Queue").clicked() {
                        self.manager.start_queue("Main Queue");
                    }
                    if ui.button("⏹ Stop Queue").clicked() {
                        self.manager.stop_queue("Main Queue");
                    }

                    let mut auto_exit = self.manager.auto_exit_when_done.load(Ordering::Relaxed);
                    if ui.checkbox(&mut auto_exit, "Exit when done").changed() {
                        self.manager.set_auto_exit_when_done(auto_exit);
                    }
                    let mut auto_shut = self.manager.auto_shutdown_when_done.load(Ordering::Relaxed);
                    if ui.checkbox(&mut auto_shut, "Shutdown PC when done").changed() {
                        self.manager.set_auto_shutdown_when_done(auto_shut);
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("⏰ Scheduler").clicked() {
                            let s = self.manager.settings.read().clone();
                            self.modals.scheduler.enabled = s.scheduler_enabled;
                            self.modals.scheduler.start_time = s.scheduler_start_time;
                            self.modals.scheduler.stop_enabled = s.scheduler_stop_enabled;
                            self.modals.scheduler.stop_time = s.scheduler_stop_time;
                            self.modals.scheduler.on_complete = s.scheduler_on_complete;
                            self.modals.scheduler.open = true;
                        }
                        let cfg = self.manager.settings.read().clone();
                        let lim_txt = if cfg.speed_limiter_enabled && cfg.global_speed_limit_kbps > 0 {
                            format!("⚡ Limiter: {} KB/s", cfg.global_speed_limit_kbps)
                        } else if cfg.speed_limiter_enabled {
                            "⚡ Limiter: ON (0)".to_string()
                        } else {
                            "⚡ Limiter: OFF".to_string()
                        };
                        if ui.button(lim_txt).clicked() {
                            self.manager.toggle_speed_limiter(None);
                        }
                    });
                });
            });

        // Bottom Status Bar
        egui::TopBottomPanel::bottom("status_bar")
            .frame(egui::Frame::NONE.fill(status_fill).inner_margin(6.0))
            .show(ctx, |ui| {
                let port = self.manager.settings.read().bridge_port;
                ui.horizontal(|ui| {
                    ui.colored_label(
                        palette.text_secondary,
                        format!("Total: {}  •  Active: {}", all_items.len(), active_count),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "↓ {}  •  ↑ {}",
                                format_speed(dl_bps),
                                format_speed(ul_bps)
                            ))
                            .monospace()
                            .strong()
                            .color(palette.accent),
                        );
                        ui.colored_label(palette.text_muted, format!("Bridge :{port}"));
                    });
                });
            });

        // Category Sidebar
        egui::SidePanel::left("sidebar")
            .exact_width(190.0)
            .frame(egui::Frame::NONE.fill(sidebar_fill).inner_margin(8.0))
            .show(ctx, |ui| {
                ui.colored_label(palette.text_muted, "CATEGORIES");
                ui.add_space(4.0);

                let mut counts: HashMap<&str, usize> = HashMap::new();
                counts.insert("All Downloads", all_items.len());
                for item in &all_items {
                    if matches!(
                        item.status,
                        DownloadStatus::Downloading
                            | DownloadStatus::Probing
                            | DownloadStatus::Merging
                            | DownloadStatus::Queued
                            | DownloadStatus::Seeding
                    ) {
                        *counts.entry("Active").or_insert(0) += 1;
                    }
                    if item.status == DownloadStatus::Completed {
                        *counts.entry("Finished").or_insert(0) += 1;
                    } else {
                        *counts.entry("Unfinished").or_insert(0) += 1;
                    }
                    *counts.entry(item.category.as_str()).or_insert(0) += 1;
                }

                for cat in CATEGORIES_ORDER {
                    let c = counts.get(*cat).copied().unwrap_or(0);
                    let label = if c > 0 {
                        format!("{cat} ({c})")
                    } else {
                        (*cat).to_string()
                    };
                    let selected = self.selected_category == *cat;
                    let text = egui::RichText::new(label).color(if selected {
                        palette.accent
                    } else {
                        palette.text_secondary
                    });
                    if ui.selectable_label(selected, text).clicked() {
                        self.selected_category = (*cat).to_string();
                    }
                }
            });

        // Bottom Inspector Panel (Segments + Speed Graph)
        egui::TopBottomPanel::bottom("inspector_panel")
            .exact_height(155.0)
            .frame(egui::Frame::NONE.fill(inspector_fill).inner_margin(8.0))
            .show(ctx, |ui| {
                let first_sel = self
                    .selected_ids
                    .iter()
                    .next()
                    .and_then(|id| self.manager.items.read().get(id).cloned());

                ui.columns(2, |cols| {
                    // Left: Segment / Swarm / Error Map
                    cols[0].vertical(|ui| {
                        if let Some(ref item) = first_sel {
                            if item.status == DownloadStatus::Error && !item.error_message.is_empty() {
                                ui.colored_label(
                                    palette.text_secondary,
                                    format!("Error Details — {}", item.filename),
                                );
                                ui.colored_label(
                                    palette.error,
                                    format!(
                                        "Error: {}\n\nTip: Open Properties to refresh the download address if the link expired.",
                                        item.error_message
                                    ),
                                );
                            } else if item.download_type == DownloadType::Torrent {
                                ui.colored_label(
                                    palette.text_secondary,
                                    format!(
                                        "Torrent Swarm — {}  •  Seeds: {}  Peers: {}  Ratio: {:.2}",
                                        item.filename,
                                        item.torrent_seeds,
                                        item.torrent_peers,
                                        item.torrent_ratio
                                    ),
                                );
                                for tf in item.torrent_files.iter().take(5) {
                                    ui.horizontal(|ui| {
                                        ui.label(format!("{} ({:.0}%)", tf.path, tf.progress()));
                                    });
                                }
                            } else {
                                ui.colored_label(
                                    palette.text_secondary,
                                    format!(
                                        "Segments ({}) — {}  •  {:.1}%",
                                        item.segments.len(),
                                        item.filename,
                                        item.progress()
                                    ),
                                );
                                let avail = ui.available_size();
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(avail.x.max(120.0), avail.y.max(70.0)),
                                    egui::Sense::hover(),
                                );
                                let painter = ui.painter_at(rect);
                                painter.rect_filled(rect, 3.0, chart_fill);
                                painter.rect_stroke(
                                    rect,
                                    3.0,
                                    egui::Stroke::new(1.0_f32, palette.border),
                                    egui::StrokeKind::Inside,
                                );
                                let segs = &item.segments;
                                if segs.is_empty() {
                                    let bar = egui::Rect::from_min_max(
                                        egui::pos2(rect.left() + 10.0, rect.top() + 20.0),
                                        egui::pos2(rect.right() - 10.0, rect.top() + 42.0),
                                    );
                                    painter.rect_filled(bar, 2.0, palette.bg_elevated);
                                    let fw = bar.width() * (item.progress() as f32 / 100.0);
                                    if fw > 0.0 {
                                        let fill_r = egui::Rect::from_min_size(
                                            bar.min,
                                            egui::vec2(fw, bar.height()),
                                        );
                                        painter.rect_filled(fill_r, 2.0, palette.accent);
                                    }
                                } else {
                                    let cols_n = segs.len().min(16).max(1);
                                    let rows_n = (segs.len() + cols_n - 1) / cols_n;
                                    let gap = 4.0;
                                    let pad = 8.0;
                                    let cw = ((rect.width() - 2.0 * pad - (cols_n - 1) as f32 * gap)
                                        / cols_n as f32)
                                        .max(8.0);
                                    let ch = ((rect.height() - 2.0 * pad - (rows_n - 1) as f32 * gap)
                                        / rows_n.max(1) as f32)
                                        .clamp(12.0, 28.0);
                                    for (idx, seg) in segs.iter().take(64).enumerate() {
                                        let r = idx / cols_n;
                                        let c = idx % cols_n;
                                        let x = rect.left() + pad + c as f32 * (cw + gap);
                                        let y = rect.top() + pad + r as f32 * (ch + gap);
                                        let cell = egui::Rect::from_min_size(
                                            egui::pos2(x, y),
                                            egui::vec2(cw, ch),
                                        );
                                        painter.rect_filled(cell, 2.0, palette.bg_elevated);
                                        let (pct, col) = if seg.status == "done" {
                                            (1.0, palette.success)
                                        } else if seg.total_bytes() > 0 {
                                            (
                                                (seg.downloaded as f32 / seg.total_bytes() as f32)
                                                    .min(1.0),
                                                if seg.status == "active" {
                                                    palette.accent
                                                } else {
                                                    palette.warning
                                                },
                                            )
                                        } else {
                                            (
                                                if item.status == DownloadStatus::Completed {
                                                    1.0
                                                } else {
                                                    0.5
                                                },
                                                palette.accent,
                                            )
                                        };
                                        if pct > 0.0 {
                                            let fill = egui::Rect::from_min_size(
                                                cell.min,
                                                egui::vec2(cw * pct, ch),
                                            );
                                            painter.rect_filled(fill, 2.0, col);
                                        }
                                    }
                                }
                            }
                        } else {
                            ui.colored_label(
                                palette.text_secondary,
                                "Segment & Connection Map (select a download)",
                            );
                            ui.colored_label(
                                palette.text_muted,
                                "Select a download to inspect live segments, torrent swarm, or error details.",
                            );
                        }
                    });

                    // Right: Live Speed Graph
                    cols[1].vertical(|ui| {
                        let peak = self
                            .speed_history
                            .iter()
                            .copied()
                            .fold(10240.0f64, f64::max);
                        ui.colored_label(
                            palette.text_secondary,
                            format!("Live Speed Graph  •  Peak: {}", format_speed(peak)),
                        );
                        let avail = ui.available_size();
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(avail.x.max(120.0), avail.y.max(70.0)),
                            egui::Sense::hover(),
                        );
                        let painter = ui.painter_at(rect);
                        painter.rect_filled(rect, 3.0, chart_fill);
                        painter.rect_stroke(
                            rect,
                            3.0,
                            egui::Stroke::new(1.0_f32, palette.border),
                            egui::StrokeKind::Inside,
                        );
                        let n = self.speed_history.len().max(2);
                        let mut pts = Vec::with_capacity(n);
                        for (idx, val) in self.speed_history.iter().enumerate() {
                            let x = rect.left() + 4.0 + (idx as f32 / (n - 1) as f32) * (rect.width() - 8.0);
                            let y = rect.bottom() - 4.0 - ((*val / peak) as f32 * (rect.height() - 10.0));
                            pts.push(egui::pos2(x, y));
                        }
                        if pts.len() >= 2 {
                            painter.line(pts, egui::Stroke::new(2.0_f32, palette.accent));
                        }
                    });
                });
            });

        // Main Downloads Table
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(central_fill).inner_margin(6.0))
            .show(ctx, |ui| {
                let filtered: Vec<DownloadItem> = all_items
                    .iter()
                    .filter(|i| self.matches_filter(i))
                    .cloned()
                    .collect();

                egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                    egui::Grid::new("downloads_table")
                        .striped(true)
                        .num_columns(9)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            for hdr in [
                                "File Name",
                                "Category",
                                "Size",
                                "Progress",
                                "Status",
                                "Speed",
                                "Time Left",
                                "Conns / Peers",
                                "Added",
                            ] {
                                ui.colored_label(palette.text_secondary, egui::RichText::new(hdr).strong());
                            }
                            ui.end_row();

                            for item in &filtered {
                                let is_sel = self.selected_ids.contains(&item.id);
                                let status_color = match item.status {
                                    DownloadStatus::Downloading
                                    | DownloadStatus::Probing
                                    | DownloadStatus::Merging => palette.accent,
                                    DownloadStatus::Completed => palette.success,
                                    DownloadStatus::Seeding => palette.purple,
                                    DownloadStatus::Error => palette.error,
                                    DownloadStatus::Paused => palette.warning,
                                    DownloadStatus::Queued => palette.text_secondary,
                                };

                                let resp = ui.selectable_label(is_sel, &item.filename);
                                if resp.clicked() {
                                    let ctrl = ctx.input(|i| i.modifiers.ctrl);
                                    if !ctrl {
                                        self.selected_ids.clear();
                                    }
                                    if is_sel && ctrl {
                                        self.selected_ids.remove(&item.id);
                                    } else {
                                        self.selected_ids.insert(item.id.clone());
                                    }
                                }
                                if resp.double_clicked() {
                                    if item.status == DownloadStatus::Completed
                                        && item.full_path().exists()
                                    {
                                        open_file_in_os(&item.full_path());
                                    } else {
                                        self.modals.properties.item_id = item.id.clone();
                                        self.modals.properties.refresh_url_input = item.url.clone();
                                        self.modals.properties.open = true;
                                    }
                                }
                                resp.context_menu(|ui| {
                                    if ui.button("Open File").clicked() {
                                        if item.full_path().exists() {
                                            open_file_in_os(&item.full_path());
                                        } else {
                                            reveal_in_explorer(Path::new(&item.save_dir));
                                        }
                                        ui.close_menu();
                                    }
                                    if ui.button("Open Containing Folder").clicked() {
                                        reveal_in_explorer(&item.full_path());
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    if ui.button("Resume / Start").clicked() {
                                        self.manager.start_download(&item.id, true);
                                        ui.close_menu();
                                    }
                                    if ui.button("Pause").clicked() {
                                        self.manager.pause_download(&item.id);
                                        ui.close_menu();
                                    }
                                    if ui.button("Properties & Refresh URL...").clicked() {
                                        self.modals.properties.item_id = item.id.clone();
                                        self.modals.properties.refresh_url_input = item.url.clone();
                                        self.modals.properties.open = true;
                                        ui.close_menu();
                                    }
                                    if ui.button("Copy URL").clicked() {
                                        if let Some(cb) = &mut self.clipboard {
                                            let _ = cb.set_text(item.url.clone());
                                        }
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    if ui.button("Remove from List").clicked() {
                                        self.manager.delete_download(&item.id, false);
                                        ui.close_menu();
                                    }
                                    if ui.button("Delete with File on Disk").clicked() {
                                        self.pending_delete_confirm = Some(vec![item.id.clone()]);
                                        ui.close_menu();
                                    }
                                });

                                ui.label(&item.category);
                                let sz_txt = if item.download_type == DownloadType::Hls
                                    && item.status != DownloadStatus::Completed
                                    && item.total_size > 0
                                {
                                    format!("{}/{} segs", item.downloaded_size, item.total_size)
                                } else if item.total_size > 0 {
                                    format_bytes(item.total_size)
                                } else {
                                    format_bytes(item.downloaded_size)
                                };
                                ui.label(sz_txt);
                                ui.label(egui::RichText::new(progress_bar_text(item.progress())).monospace());
                                ui.colored_label(status_color, item.status.label());
                                let spd_txt = if item.speed > 0.0 {
                                    format_speed(item.speed)
                                } else if item.upload_speed > 0.0 {
                                    format!("↑ {}", format_speed(item.upload_speed))
                                } else {
                                    "--".to_string()
                                };
                                ui.label(spd_txt);
                                let eta_txt = if item.status == DownloadStatus::Downloading {
                                    format_eta(item.eta)
                                } else {
                                    "--".to_string()
                                };
                                ui.label(eta_txt);
                                let conn_txt = if item.download_type == DownloadType::Torrent {
                                    format!("{}S / {}P", item.torrent_seeds, item.torrent_peers)
                                } else if item.status == DownloadStatus::Downloading {
                                    let active_s = item
                                        .segments
                                        .iter()
                                        .filter(|s| s.status == "active")
                                        .count();
                                    format!("{active_s}/{}", item.connections)
                                } else {
                                    item.connections.to_string()
                                };
                                ui.label(conn_txt);
                                ui.label(format_unix_hhmm(item.added_at));
                                ui.end_row();
                            }
                        });
                });
            });

        // Confirm delete with files dialog
        if let Some(ids) = self.pending_delete_confirm.clone() {
            let mut open = true;
            let mut clear = false;
            egui::Window::new("Delete Files")
                .open(&mut open)
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.label(format!(
                        "Delete {} selected download(s) AND their files from disk?",
                        ids.len()
                    ));
                    ui.horizontal(|ui| {
                        if ui.button("Yes, Delete").clicked() {
                            for id in &ids {
                                self.manager.delete_download(id, true);
                            }
                            self.selected_ids.clear();
                            clear = true;
                        }
                        if ui.button("Cancel").clicked() {
                            clear = true;
                        }
                    });
                });
            if !open || clear {
                self.pending_delete_confirm = None;
            }
        }

        let mut dialog_cmds = Vec::new();
        self.modals.render_all(
            ctx,
            &self.manager,
            self.rt.handle(),
            &palette,
            &mut self.wallpaper,
            &mut dialog_cmds,
        );
        for cmd in dialog_cmds {
            match cmd {
                DialogCommand::RequestShutdownConfirm => {
                    self.manager.set_auto_shutdown_when_done(false);
                    trigger_power_action("shutdown", 5);
                    self.quit_app(ctx);
                }
            }
        }

        if active_count > 0 {
            ctx.request_repaint_after(Duration::from_millis(120));
        } else {
            ctx.request_repaint_after(Duration::from_millis(350));
        }
    }
}

fn main() -> anyhow::Result<()> {
    if !acquire_single_instance_mutex() {
        return Ok(());
    }

    let mut start_minimized = false;
    let mut target = String::new();
    for arg in env::args().skip(1) {
        if arg == "--minimized" {
            start_minimized = true;
        } else if target.is_empty() {
            target = arg;
        }
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let db = Database::open(None)?;
    let manager = DownloadManager::new(db, rt.handle().clone())?;
    let events_rx = manager.subscribe();
    let port = manager.settings.read().bridge_port;
    let ext_id = manager.settings.read().extension_id.clone();

    let bridge_shutdown = CancellationToken::new();
    let mgr_bridge = manager.clone();
    let tok_bridge = bridge_shutdown.clone();
    rt.block_on(async move {
        let _ = start_bridge_server(mgr_bridge, "127.0.0.1", port, tok_bridge).await;
    });

    std::thread::spawn(move || {
        let _ = register_native_messaging_host(&ext_id);
    });

    let icon_rgba = generate_app_icon_rgba(64);
    let icon = egui::IconData {
        rgba: icon_rgba,
        width: 64,
        height: 64,
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("DG Download Manager")
            .with_inner_size([1180.0, 720.0])
            .with_min_inner_size([820.0, 520.0])
            .with_icon(Arc::new(icon)),
        ..Default::default()
    };

    let main_hwnd = Arc::new(AtomicIsize::new(0));
    let hidden_to_tray = Arc::new(AtomicBool::new(start_minimized));
    let last_show_at = Arc::new(std::sync::Mutex::new(
        Instant::now() - Duration::from_secs(5),
    ));

    eframe::run_native(
        "DG Download Manager",
        options,
        Box::new(move |cc| {
            let egui_ctx = cc.egui_ctx.clone();
            let wake_ctx = egui_ctx.clone();
            let wake_hwnd = main_hwnd.clone();
            let wake_hidden = hidden_to_tray.clone();
            let wake_show_at = last_show_at.clone();
            manager.set_ui_wake_callback(Arc::new(move |bring_to_front| {
                if bring_to_front {
                    if let Ok(mut g) = wake_show_at.lock() {
                        *g = Instant::now();
                    }
                    wake_hidden.store(false, Ordering::SeqCst);
                    #[cfg(windows)]
                    win32_restore_and_focus_window(wake_hwnd.load(Ordering::SeqCst));
                }
                wake_ctx.request_repaint();
            }));
            Ok(Box::new(MainWindowApp::new(
                rt,
                manager,
                events_rx,
                bridge_shutdown,
                egui_ctx,
                hidden_to_tray,
                main_hwnd,
                last_show_at,
                start_minimized,
                target,
            )))
        }),
    )
    .map_err(|e| anyhow::anyhow!("eframe error: {e}"))?;

    Ok(())
}
