#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use std::env;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const DETACHED_PROCESS: u32 = 0x0000_0008;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

const APP_NAME: &str = "DG Download Manager";
const APP_VERSION: &str = "1.0.0";
const PUBLISHER: &str = "DG Software";
const EXTENSION_ID: &str = "eicdekmmklbcccaaocoajdckhkbpkamj";
const NATIVE_HOST_NAME: &str = "com.dgdm.host";
const MAGIC: &[u8; 8] = b"DGDMZIP1";

const UNINSTALL_REG_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\DGDownloadManager";
const RUN_REG_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NATIVE_REG_KEYS: &[&str] = &[
    r"Software\Google\Chrome\NativeMessagingHosts\com.dgdm.host",
    r"Software\Microsoft\Edge\NativeMessagingHosts\com.dgdm.host",
    r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.dgdm.host",
    r"Software\Chromium\NativeMessagingHosts\com.dgdm.host",
];

fn default_install_dir() -> PathBuf {
    let local_app = env::var("LOCALAPPDATA")
        .or_else(|_| env::var("USERPROFILE").map(|u| format!("{u}\\AppData\\Local")))
        .unwrap_or_else(|_| ".".to_string());
    PathBuf::from(local_app)
        .join("Programs")
        .join("DGDownloadManager")
}

fn extract_embedded_zip_to_temp() -> Result<PathBuf, String> {
    let self_exe = env::current_exe().map_err(|e| e.to_string())?;
    let mut f = File::open(&self_exe).map_err(|e| e.to_string())?;
    let total = f.metadata().map_err(|e| e.to_string())?.len();
    if total < 16 {
        return Err("Installer payload trailer missing.".to_string());
    }
    f.seek(SeekFrom::End(-16)).map_err(|e| e.to_string())?;
    let mut trailer = [0u8; 16];
    f.read_exact(&mut trailer).map_err(|e| e.to_string())?;
    if &trailer[8..16] != MAGIC {
        return Err("Embedded setup payload not found in executable.".to_string());
    }
    let zip_len = u64::from_le_bytes(trailer[0..8].try_into().unwrap());
    if zip_len == 0 || zip_len + 16 > total {
        return Err("Corrupt embedded setup payload length.".to_string());
    }
    f.seek(SeekFrom::End(-(16 + zip_len as i64)))
        .map_err(|e| e.to_string())?;

    let out_zip = env::temp_dir().join(format!("dgdm_setup_payload_{}.zip", std::process::id()));
    let mut out = File::create(&out_zip).map_err(|e| e.to_string())?;
    let mut remaining = zip_len;
    let mut buf = vec![0u8; 1024 * 512];
    while remaining > 0 {
        let to_read = remaining.min(buf.len() as u64) as usize;
        f.read_exact(&mut buf[..to_read])
            .map_err(|e| e.to_string())?;
        out.write_all(&buf[..to_read]).map_err(|e| e.to_string())?;
        remaining -= to_read as u64;
    }
    Ok(out_zip)
}

fn create_shortcut(lnk_path: &Path, target_exe: &Path, icon_path: &Path) {
    if let Some(parent) = lnk_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    #[cfg(windows)]
    {
        let ps_script = format!(
            "$ws = New-Object -ComObject WScript.Shell; $s = $ws.CreateShortcut(\"{}\"); $s.TargetPath = \"{}\"; $s.WorkingDirectory = \"{}\"; $s.IconLocation = \"{}\"; $s.Description = \"{}\"; $s.Save()",
            lnk_path.to_string_lossy(),
            target_exe.to_string_lossy(),
            target_exe
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default(),
            icon_path.to_string_lossy(),
            APP_NAME
        );
        let _ = Command::new("powershell")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                &ps_script,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
}

fn register_installed_app(
    install_dir: &Path,
    total_kb: u32,
    register_native: bool,
    autostart: bool,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};
        use winreg::RegKey;

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let exe_path = install_dir.join("DGDownloadManager.exe");
        let uninstall_exe = install_dir.join("Uninstall.exe");
        let nested_host = install_dir.join("DGDMNativeHost").join("DGDMNativeHost.exe");
        let host_exe = if nested_host.is_file() {
            nested_host
        } else {
            install_dir.join("DGDMNativeHost.exe")
        };

        let (k, _) = hkcu
            .create_subkey_with_flags(UNINSTALL_REG_KEY, KEY_SET_VALUE)
            .map_err(|e| e.to_string())?;
        let _ = k.set_value("DisplayName", &APP_NAME);
        let _ = k.set_value("DisplayVersion", &APP_VERSION);
        let _ = k.set_value("Publisher", &PUBLISHER);
        let _ = k.set_value("InstallLocation", &install_dir.to_string_lossy().to_string());
        let _ = k.set_value("DisplayIcon", &exe_path.to_string_lossy().to_string());
        let _ = k.set_value(
            "UninstallString",
            &format!("\"{}\"", uninstall_exe.to_string_lossy()),
        );
        let _ = k.set_value("EstimatedSize", &total_kb.max(1024));
        let _ = k.set_value("NoModify", &1u32);
        let _ = k.set_value("NoRepair", &1u32);

        if register_native {
            let local_app = env::var("LOCALAPPDATA")
                .or_else(|_| env::var("USERPROFILE").map(|u| format!("{u}\\AppData\\Local")))
                .unwrap_or_else(|_| ".".to_string());
            let data_dir = PathBuf::from(local_app).join("DGDownloadManager");
            fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
            let manifest = serde_json::json!({
                "name": NATIVE_HOST_NAME,
                "description": "DG Download Manager Auto-Launch Native Messaging Host",
                "path": host_exe.to_string_lossy(),
                "type": "stdio",
                "allowed_origins": [format!("chrome-extension://{EXTENSION_ID}/")],
            });
            let manifest_path = data_dir.join(format!("{NATIVE_HOST_NAME}.json"));
            fs::write(
                &manifest_path,
                serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;

            let m_str = manifest_path.to_string_lossy().to_string();
            for subkey in NATIVE_REG_KEYS {
                let (nk, _) = hkcu
                    .create_subkey_with_flags(subkey, KEY_SET_VALUE)
                    .map_err(|e| e.to_string())?;
                let _ = nk.set_value("", &m_str);
            }
        }

        let (rk, _) = hkcu
            .create_subkey_with_flags(RUN_REG_KEY, KEY_SET_VALUE)
            .map_err(|e| e.to_string())?;
        if autostart {
            let _ = rk.set_value(
                "DGDownloadManager",
                &format!("\"{}\" --minimized", exe_path.to_string_lossy()),
            );
        } else {
            let _ = rk.delete_value("DGDownloadManager");
        }
    }
    Ok(())
}

fn dir_size_kb(dir: &Path) -> u32 {
    fn walk(p: &Path, total: &mut u64) {
        if let Ok(entries) = fs::read_dir(p) {
            for e in entries.flatten() {
                let ep = e.path();
                if ep.is_dir() {
                    walk(&ep, total);
                } else if let Ok(m) = fs::metadata(&ep) {
                    *total += m.len();
                }
            }
        }
    }
    let mut bytes = 0u64;
    walk(dir, &mut bytes);
    (bytes / 1024) as u32
}

fn install_all(
    install_dir: &Path,
    create_desktop: bool,
    create_start_menu: bool,
    register_native: bool,
    autostart: bool,
) -> Result<(), String> {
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

    let zip_path = extract_embedded_zip_to_temp()?;
    fs::create_dir_all(install_dir).map_err(|e| e.to_string())?;
    let ext_dir = install_dir.join("chrome_extension");
    if ext_dir.exists() {
        let _ = fs::remove_dir_all(&ext_dir);
    }

    let status = Command::new("tar")
        .args([
            "-xf",
            &zip_path.to_string_lossy(),
            "-C",
            &install_dir.to_string_lossy(),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    let _ = fs::remove_file(&zip_path);

    if !status.status.success() {
        let err = String::from_utf8_lossy(&status.stderr);
        return Err(format!("Failed to extract setup payload: {err}"));
    }

    let ext_manifest = ext_dir.join("manifest.json");
    if !ext_manifest.is_file() {
        return Err(format!(
            "Setup payload did not install chrome_extension/manifest.json into {}",
            ext_dir.display()
        ));
    }

    let exe_path = install_dir.join("DGDownloadManager.exe");
    let uninstall_exe = install_dir.join("Uninstall.exe");

    if create_desktop {
        if let Ok(profile) = env::var("USERPROFILE") {
            create_shortcut(
                &PathBuf::from(profile)
                    .join("Desktop")
                    .join(format!("{APP_NAME}.lnk")),
                &exe_path,
                &exe_path,
            );
        }
    }

    if create_start_menu {
        if let Ok(appdata) = env::var("APPDATA") {
            let sm_dir = PathBuf::from(appdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
                .join(APP_NAME);
            create_shortcut(&sm_dir.join(format!("{APP_NAME}.lnk")), &exe_path, &exe_path);
            create_shortcut(
                &sm_dir.join(format!("Uninstall {APP_NAME}.lnk")),
                &uninstall_exe,
                &uninstall_exe,
            );
        }
    }

    let total_kb = dir_size_kb(install_dir);
    register_installed_app(install_dir, total_kb, register_native, autostart)?;
    Ok(())
}

#[derive(PartialEq, Eq)]
enum Page {
    Welcome,
    Installing,
    Finished,
}

struct SetupApp {
    page: Page,
    install_dir: String,
    create_desktop: bool,
    create_start_menu: bool,
    register_native: bool,
    autostart: bool,
    launch_now: bool,
    error_msg: String,
    done_rx: Option<mpsc::Receiver<Result<(), String>>>,
    themed: bool,
}

impl eframe::App for SetupApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.themed {
            self.themed = true;
            let mut visuals = egui::Visuals::dark();
            visuals.window_fill = egui::Color32::from_rgb(0x0D, 0x11, 0x17);
            visuals.panel_fill = egui::Color32::from_rgb(0x0D, 0x11, 0x17);
            ctx.set_visuals(visuals);
        }

        if let Some(rx) = &self.done_rx {
            if let Ok(res) = rx.try_recv() {
                self.done_rx = None;
                match res {
                    Ok(()) => self.page = Page::Finished,
                    Err(e) => {
                        self.error_msg = e;
                        self.page = Page::Welcome;
                    }
                }
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }

        egui::CentralPanel::default().show(ctx, |ui| match self.page {
            Page::Welcome => {
                ui.label(
                    egui::RichText::new(format!("Install {APP_NAME}"))
                        .strong()
                        .size(20.0)
                        .color(egui::Color32::from_rgb(0x38, 0xBD, 0xF8)),
                );
                ui.colored_label(
                    egui::Color32::from_rgb(0x8B, 0x94, 0x9E),
                    format!("Version {APP_VERSION} (Rust Native) • Segmented Downloader, BitTorrent, Video Grabber & Browser Extension"),
                );
                ui.add_space(10.0);

                egui::Frame::NONE
                    .fill(egui::Color32::from_rgb(0x16, 0x1B, 0x22))
                    .inner_margin(10.0)
                    .corner_radius(egui::CornerRadius::same(4))
                    .show(ui, |ui| {
                        for line in [
                            "• Native Rust speed with instant cold start & multi-connection HTTP/HTTPS",
                            "• Built-in BitTorrent & Magnet downloader + selective file picking",
                            "• Video & HLS (.m3u8) grabber with bundled yt-dlp, deno & ffmpeg",
                            "• Browser extension auto-capture & auto-launch integration",
                        ] {
                            ui.label(line);
                        }
                    });

                ui.add_space(10.0);
                ui.label("Destination Folder:");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.install_dir).desired_width(420.0));
                    if ui.button("Browse...").clicked() {
                        if let Some(dir) = rfd::FileDialog::new()
                            .set_directory(&self.install_dir)
                            .pick_folder()
                        {
                            let mut p = dir;
                            if p.file_name()
                                .and_then(|n| n.to_str())
                                .map(|n| !n.eq_ignore_ascii_case("dgdownloadmanager"))
                                .unwrap_or(true)
                            {
                                p = p.join("DGDownloadManager");
                            }
                            self.install_dir = p.to_string_lossy().to_string();
                        }
                    }
                });

                ui.add_space(6.0);
                ui.checkbox(&mut self.create_desktop, "Create Desktop shortcut");
                ui.checkbox(&mut self.create_start_menu, "Create Start Menu shortcuts");
                ui.checkbox(
                    &mut self.register_native,
                    "Register Chrome / Brave / Edge auto-launch (Native Messaging)",
                );
                ui.checkbox(&mut self.autostart, "Start minimized when Windows starts");

                if !self.error_msg.is_empty() {
                    ui.colored_label(egui::Color32::from_rgb(0xEF, 0x44, 0x44), &self.error_msg);
                }

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new("Install").color(egui::Color32::WHITE),
                            )
                            .fill(egui::Color32::from_rgb(0x02, 0x84, 0xC7)),
                        )
                        .clicked()
                    {
                        self.error_msg.clear();
                        self.page = Page::Installing;
                        let dir = PathBuf::from(self.install_dir.trim());
                        let cd = self.create_desktop;
                        let csm = self.create_start_menu;
                        let rn = self.register_native;
                        let auto = self.autostart;
                        let (tx, rx) = mpsc::channel();
                        self.done_rx = Some(rx);
                        std::thread::spawn(move || {
                            let _ = tx.send(install_all(&dir, cd, csm, rn, auto));
                        });
                    }
                    if ui.button("Cancel").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            }
            Page::Installing => {
                ui.label(
                    egui::RichText::new(format!("Installing {APP_NAME}..."))
                        .strong()
                        .size(18.0)
                        .color(egui::Color32::from_rgb(0x38, 0xBD, 0xF8)),
                );
                ui.add_space(10.0);
                ui.label("Extracting binaries and configuring Windows integration...");
                ui.add(egui::Spinner::new());
            }
            Page::Finished => {
                ui.label(
                    egui::RichText::new("Installation Complete!")
                        .strong()
                        .size(20.0)
                        .color(egui::Color32::from_rgb(0x22, 0xC5, 0x5E)),
                );
                ui.add_space(6.0);
                ui.label(format!("{APP_NAME} has been installed to:\n{}", self.install_dir));
                ui.add_space(10.0);
                egui::Frame::NONE
                    .fill(egui::Color32::from_rgb(0x16, 0x1B, 0x22))
                    .inner_margin(10.0)
                    .corner_radius(egui::CornerRadius::same(4))
                    .show(ui, |ui| {
                        ui.label(format!(
                            "Browser Extension Setup (1-time, permanent folder):\nOpen chrome://extensions (or brave://extensions), turn on Developer mode, click 'Load unpacked', and select:\n{}\\chrome_extension\nPinned Extension ID: {EXTENSION_ID}",
                            self.install_dir
                        ));
                    });
                ui.add_space(8.0);
                ui.checkbox(&mut self.launch_now, format!("Launch {APP_NAME} now"));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Open Extension Folder").clicked() {
                        let ext = PathBuf::from(&self.install_dir).join("chrome_extension");
                        let _ = Command::new("explorer").arg(ext).spawn();
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new("Finish").color(egui::Color32::WHITE),
                            )
                            .fill(egui::Color32::from_rgb(0x02, 0x84, 0xC7)),
                        )
                        .clicked()
                    {
                        if self.launch_now {
                            let exe = PathBuf::from(&self.install_dir).join("DGDownloadManager.exe");
                            if exe.is_file() {
                                let mut cmd = Command::new(&exe);
                                cmd.current_dir(&self.install_dir);
                                #[cfg(windows)]
                                cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
                                let _ = cmd.spawn();
                            }
                        }
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            }
        });
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = env::args().collect();
    if args.iter().any(|a| a.eq_ignore_ascii_case("--silent") || a.eq_ignore_ascii_case("/S")) {
        let install_dir = default_install_dir();
        if let Err(e) = install_all(&install_dir, true, true, true, false) {
            eprintln!("Silent install failed: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("{APP_NAME} Setup v{APP_VERSION}"))
            .with_inner_size([560.0, 420.0])
            .with_resizable(false),
        ..Default::default()
    };

    eframe::run_native(
        "DGDownloadManagerSetup",
        opts,
        Box::new(|_| {
            Ok(Box::new(SetupApp {
                page: Page::Welcome,
                install_dir: default_install_dir().to_string_lossy().to_string(),
                create_desktop: true,
                create_start_menu: true,
                register_native: true,
                autostart: false,
                launch_now: true,
                error_msg: String::new(),
                done_rx: None,
                themed: false,
            }))
        }),
    )
}
