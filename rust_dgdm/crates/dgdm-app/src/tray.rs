use crate::theme::generate_app_icon_rgba;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    Show,
    AddUrl,
    VideoGrabber,
    ToggleWidget,
    PauseAll,
    ResumeAll,
    ToggleLimiter,
    Exit,
}

pub struct TrayController {
    _tray: Option<TrayIcon>,
    pending_actions: Arc<Mutex<VecDeque<TrayAction>>>,
}

impl TrayController {
    pub fn start<F>(on_wake: F) -> Self
    where
        F: Fn(TrayAction) + Send + Sync + 'static,
    {
        let rgba = generate_app_icon_rgba(32);
        let icon = Icon::from_rgba(rgba, 32, 32).ok();

        let item_show = MenuItem::new("Show DG Download Manager", true, None);
        let item_add = MenuItem::new("Add URL / Magnet...", true, None);
        let item_video = MenuItem::new("Video & Stream Grabber...", true, None);
        let item_widget = MenuItem::new("Toggle Floating Speed Widget", true, None);
        let item_pause_all = MenuItem::new("Pause All", true, None);
        let item_resume_all = MenuItem::new("Resume All", true, None);
        let item_limiter = MenuItem::new("Toggle Speed Limiter", true, None);
        let item_exit = MenuItem::new("Exit", true, None);

        let id_show: MenuId = item_show.id().clone();
        let id_add: MenuId = item_add.id().clone();
        let id_video: MenuId = item_video.id().clone();
        let id_widget: MenuId = item_widget.id().clone();
        let id_pause_all: MenuId = item_pause_all.id().clone();
        let id_resume_all: MenuId = item_resume_all.id().clone();
        let id_limiter: MenuId = item_limiter.id().clone();
        let id_exit: MenuId = item_exit.id().clone();

        let tray = if let Some(ic) = icon {
            let menu = Menu::new();
            let _ = menu.append_items(&[
                &item_show,
                &item_add,
                &item_video,
                &PredefinedMenuItem::separator(),
                &item_widget,
                &item_pause_all,
                &item_resume_all,
                &item_limiter,
                &PredefinedMenuItem::separator(),
                &item_exit,
            ]);
            TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_tooltip("DG Download Manager")
                .with_icon(ic)
                .build()
                .ok()
        } else {
            None
        };

        let pending_actions = Arc::new(Mutex::new(VecDeque::new()));
        let queue_clone = pending_actions.clone();
        let wake_cb = Arc::new(on_wake);

        std::thread::spawn(move || {
            let menu_rx = MenuEvent::receiver();
            let tray_rx = TrayIconEvent::receiver();
            loop {
                let mut dispatched = false;
                while let Ok(ev) = menu_rx.try_recv() {
                    let act = if ev.id == id_show {
                        Some(TrayAction::Show)
                    } else if ev.id == id_add {
                        Some(TrayAction::AddUrl)
                    } else if ev.id == id_video {
                        Some(TrayAction::VideoGrabber)
                    } else if ev.id == id_widget {
                        Some(TrayAction::ToggleWidget)
                    } else if ev.id == id_pause_all {
                        Some(TrayAction::PauseAll)
                    } else if ev.id == id_resume_all {
                        Some(TrayAction::ResumeAll)
                    } else if ev.id == id_limiter {
                        Some(TrayAction::ToggleLimiter)
                    } else if ev.id == id_exit {
                        Some(TrayAction::Exit)
                    } else {
                        None
                    };
                    if let Some(a) = act {
                        if let Ok(mut q) = queue_clone.lock() {
                            q.push_back(a);
                        }
                        wake_cb(a);
                        dispatched = true;
                    }
                }
                while let Ok(ev) = tray_rx.try_recv() {
                    if let TrayIconEvent::DoubleClick {
                        button: MouseButton::Left,
                        ..
                    } = ev
                    {
                        if let Ok(mut q) = queue_clone.lock() {
                            q.push_back(TrayAction::Show);
                        }
                        wake_cb(TrayAction::Show);
                        dispatched = true;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(if dispatched { 20 } else { 60 }));
            }
        });

        Self {
            _tray: tray,
            pending_actions,
        }
    }

    pub fn poll_actions(&self) -> Vec<TrayAction> {
        if let Ok(mut q) = self.pending_actions.lock() {
            q.drain(..).collect()
        } else {
            Vec::new()
        }
    }
}
