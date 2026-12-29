#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const UNINSTALL_REG_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\DGDownloadManager";
const RUN_REG_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NATIVE_REG_KEYS: &[&str] = &[
    r"Software\Google\Chrome\NativeMessagingHosts\com.dgdm.host",
    r"Software\Microsoft\Edge\NativeMessagingHosts\com.dgdm.host",
    r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.dgdm.host",
    r"Software\Chromium\NativeMessagingHosts\com.dgdm.host",
];

fn remove_reg_entries() {
    #[cfg(windows)]
    {
        use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        for sub in NATIVE_REG_KEYS {
            let _ = hkcu.delete_subkey(sub);
        }
        let _ = hkcu.delete_subkey(UNINSTALL_REG_KEY);
        if let Ok(run_key) = hkcu.open_subkey_with_flags(RUN_REG_KEY, KEY_SET_VALUE) {
            let _ = run_key.delete_value("DGDownloadManager");
        }
    }
}

fn remove_shortcuts() {
    if let Ok(profile) = env::var("USERPROFILE") {
        let desktop = PathBuf::from(profile)
            .join("Desktop")
            .join("DG Download Manager.lnk");
        let _ = fs::remove_file(desktop);
    }
    if let Ok(appdata) = env::var("APPDATA") {
        let sm_dir = PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("DG Download Manager");
        let _ = fs::remove_dir_all(sm_dir);
    }
}

fn perform_uninstall(install_dir: &Path, remove_user_data: bool) {
    #[cfg(windows)]
    {
        for proc in ["DGDownloadManager.exe", "DGDMNativeHost.exe"] {
            let _ = Command::new("taskkill")
                .args(["/F", "/IM", proc])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .status();
        }
    }
    remove_reg_entries();
    remove_shortcuts();

    if let Ok(local_app) = env::var("LOCALAPPDATA") {
        let data_dir = PathBuf::from(local_app).join("DGDownloadManager");
        if remove_user_data {
            let _ = fs::remove_dir_all(&data_dir);
        } else {
            let _ = fs::remove_file(data_dir.join("com.dgdm.host.json"));
        }
    }

    if install_dir.exists() {
        let self_exe = env::current_exe().ok().and_then(|p| fs::canonicalize(p).ok());
        if let Ok(entries) = fs::read_dir(install_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let (Some(ref se), Ok(cp)) = (&self_exe, fs::canonicalize(&p)) {
                    if *se == cp {
                        continue;
                    }
                }
                if p.is_dir() {
                    let _ = fs::remove_dir_all(&p);
                } else {
                    let _ = fs::remove_file(&p);
                }
            }
        }
        #[cfg(windows)]
        {
            let _ = Command::new("cmd")
                .args([
                    "/c",
                    &format!(
                        "ping -n 2 127.0.0.1 >nul & rmdir /s /q \"{}\"",
                        install_dir.to_string_lossy()
                    ),
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
    }
}

struct UninstallApp {
    install_dir: PathBuf,
    wipe_data: bool,
    done: bool,
    themed: bool,
}

impl eframe::App for UninstallApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.themed {
            self.themed = true;
            let mut visuals = egui::Visuals::dark();
            visuals.window_fill = egui::Color32::from_rgb(0x0D, 0x11, 0x17);
            visuals.panel_fill = egui::Color32::from_rgb(0x0D, 0x11, 0x17);
            ctx.set_visuals(visuals);
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            if self.done {
                ui.heading("Uninstalled");
                ui.add_space(6.0);
                ui.label("DG Download Manager has been uninstalled from your device.");
                ui.add_space(14.0);
                if ui.button("Close").clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                return;
            }
            ui.label(
                egui::RichText::new("Uninstall DG Download Manager?")
                    .strong()
                    .size(16.0),
            );
            ui.add_space(4.0);
            ui.colored_label(
                egui::Color32::from_rgb(0x8B, 0x94, 0x9E),
                format!("Install folder: {}", self.install_dir.display()),
            );
            ui.add_space(10.0);
            ui.checkbox(
                &mut self.wipe_data,
                "Also delete saved download history & settings",
            );
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new("Uninstall").color(egui::Color32::WHITE),
                        )
                        .fill(egui::Color32::from_rgb(0xB9, 0x1C, 0x1C)),
                    )
                    .clicked()
                {
                    perform_uninstall(&self.install_dir, self.wipe_data);
                    self.done = true;
                }
                if ui.button("Cancel").clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
    }
}

fn main() -> eframe::Result<()> {
    let install_dir = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));

    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Uninstall DG Download Manager")
            .with_inner_size([440.0, 200.0])
            .with_resizable(false),
        ..Default::default()
    };

    eframe::run_native(
        "Uninstall DG Download Manager",
        opts,
        Box::new(move |_| {
            Ok(Box::new(UninstallApp {
                install_dir,
                wipe_data: false,
                done: false,
                themed: false,
            }))
        }),
    )
}
