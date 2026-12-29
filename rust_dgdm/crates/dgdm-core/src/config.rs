use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

pub const DEFAULT_EXTENSION_ID: &str = "eicdekmmklbcccaaocoajdckhkbpkamj";
pub const NATIVE_HOST_NAME: &str = "com.dgdm.host";

pub const CATEGORIES_ORDER: &[&str] = &[
    "All Downloads",
    "Active",
    "Unfinished",
    "Finished",
    "Torrents",
    "Programs",
    "Video",
    "Music",
    "Documents",
    "Compressed",
    "General",
];

pub fn category_extensions() -> [(&'static str, &'static [&'static str]); 6] {
    [
        (
            "Compressed",
            &[
                ".zip", ".rar", ".7z", ".tar", ".gz", ".bz2", ".xz", ".zst", ".iso", ".cab",
            ],
        ),
        (
            "Documents",
            &[
                ".pdf", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".txt", ".rtf",
                ".csv", ".epub", ".md", ".odt", ".ods",
            ],
        ),
        (
            "Music",
            &[
                ".mp3", ".flac", ".wav", ".aac", ".ogg", ".opus", ".m4a", ".wma", ".alac",
            ],
        ),
        (
            "Programs",
            &[
                ".exe", ".msi", ".msix", ".appx", ".bat", ".cmd", ".apk", ".dmg", ".deb",
                ".rpm", ".appimage",
            ],
        ),
        (
            "Video",
            &[
                ".mp4", ".mkv", ".webm", ".avi", ".mov", ".flv", ".wmv", ".m4v", ".ts",
                ".m3u8", ".mpd", ".3gp",
            ],
        ),
        ("Torrents", &[".torrent"]),
    ]
}

pub fn get_app_data_dir() -> PathBuf {
    if let Ok(override_dir) = env::var("DGDM_DATA_DIR") {
        if !override_dir.trim().is_empty() {
            let p = PathBuf::from(override_dir);
            let _ = fs::create_dir_all(&p);
            return p;
        }
    }
    let base = env::var("LOCALAPPDATA")
        .or_else(|_| env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".to_string());
    let path = PathBuf::from(base).join("DGDownloadManager");
    if fs::create_dir_all(&path).is_ok() {
        return path;
    }
    let fallback = env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(".dgdm_data");
    let _ = fs::create_dir_all(&fallback);
    fallback
}

pub fn get_default_downloads_dir() -> PathBuf {
    if let Ok(override_dir) = env::var("DGDM_DOWNLOADS_DIR") {
        if !override_dir.trim().is_empty() {
            return PathBuf::from(override_dir);
        }
    }
    let home = env::var("USERPROFILE")
        .or_else(|_| env::var("HOME"))
        .unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join("Downloads").join("DGDM")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub default_save_dir: String,
    pub temp_dir: String,
    pub categorize_folders: bool,
    pub max_connections: usize,
    pub max_concurrent_downloads: usize,
    pub global_speed_limit_kbps: u64,
    pub speed_limiter_enabled: bool,
    pub bridge_port: u16,
    pub bridge_token: String,
    pub extension_id: String,
    pub clipboard_monitor: bool,
    pub confirm_before_download: bool,
    pub minimize_to_tray: bool,
    pub close_to_tray: bool,
    pub show_floating_widget: bool,
    pub floating_x: i32,
    pub floating_y: i32,
    pub duplicate_action: String,
    pub proxy_url: String,
    pub user_agent: String,
    pub max_retries: usize,
    pub connect_timeout_sec: u64,
    pub torrent_download_limit_kbps: u64,
    pub torrent_upload_limit_kbps: u64,
    pub torrent_listen_port: u16,
    pub torrent_stop_on_complete: bool,
    pub torrent_seed_ratio: f64,
    pub torrent_enable_dht: bool,
    pub scheduler_enabled: bool,
    pub scheduler_start_time: String,
    pub scheduler_stop_time: String,
    pub scheduler_stop_enabled: bool,
    pub scheduler_daily: bool,
    pub scheduler_on_complete: String,
    pub theme_preset: String,
    pub accent_color_hex: String,
    pub wallpaper_enabled: bool,
    pub wallpaper_path: String,
    pub wallpaper_fit: String,
    pub wallpaper_opacity: f64,
    pub wallpaper_dim: f64,
    pub wallpaper_panel_opacity: f64,
    pub wallpaper_blur: usize,
    pub theme_apply_to_widget: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            default_save_dir: get_default_downloads_dir().to_string_lossy().to_string(),
            temp_dir: get_app_data_dir().join("temp").to_string_lossy().to_string(),
            categorize_folders: true,
            max_connections: 8,
            max_concurrent_downloads: 3,
            global_speed_limit_kbps: 0,
            speed_limiter_enabled: false,
            bridge_port: 49675,
            bridge_token: String::new(),
            extension_id: DEFAULT_EXTENSION_ID.to_string(),
            clipboard_monitor: false,
            confirm_before_download: true,
            minimize_to_tray: true,
            close_to_tray: true,
            show_floating_widget: true,
            floating_x: -1,
            floating_y: -1,
            duplicate_action: "rename".to_string(),
            proxy_url: String::new(),
            user_agent: DEFAULT_USER_AGENT.to_string(),
            max_retries: 4,
            connect_timeout_sec: 20,
            torrent_download_limit_kbps: 0,
            torrent_upload_limit_kbps: 0,
            torrent_listen_port: 6881,
            torrent_stop_on_complete: false,
            torrent_seed_ratio: 1.5,
            torrent_enable_dht: true,
            scheduler_enabled: false,
            scheduler_start_time: "01:00".to_string(),
            scheduler_stop_time: "07:00".to_string(),
            scheduler_stop_enabled: false,
            scheduler_daily: true,
            scheduler_on_complete: "none".to_string(),
            theme_preset: "midnight".to_string(),
            accent_color_hex: String::new(),
            wallpaper_enabled: false,
            wallpaper_path: String::new(),
            wallpaper_fit: "cover".to_string(),
            wallpaper_opacity: 0.60,
            wallpaper_dim: 0.35,
            wallpaper_panel_opacity: 0.72,
            wallpaper_blur: 0,
            theme_apply_to_widget: true,
        }
    }
}

impl AppSettings {
    pub fn get_category_dir(&self, category: &str) -> String {
        let base = Path::new(&self.default_save_dir);
        let target = if self.categorize_folders
            && !category.is_empty()
            && category != "General"
            && category != "All Downloads"
        {
            base.join(category)
        } else {
            base.to_path_buf()
        };
        let _ = fs::create_dir_all(&target);
        target.to_string_lossy().to_string()
    }

    pub fn from_kv_map(raw: &HashMap<String, serde_json::Value>) -> Self {
        let defaults = Self::default();
        let mut obj = serde_json::to_value(&defaults)
            .and_then(|v| serde_json::from_value::<serde_json::Map<String, serde_json::Value>>(v))
            .unwrap_or_default();

        for (k, v) in raw {
            if let Some(default_val) = obj.get(k).cloned() {
                let coerced = match (&default_val, v) {
                    (serde_json::Value::Bool(_), serde_json::Value::String(s)) => {
                        let lower = s.to_lowercase();
                        serde_json::Value::Bool(matches!(lower.as_str(), "1" | "true" | "yes"))
                    }
                    (serde_json::Value::Bool(_), serde_json::Value::Bool(b)) => {
                        serde_json::Value::Bool(*b)
                    }
                    (serde_json::Value::Number(_), serde_json::Value::String(s)) => {
                        if default_val.is_f64() {
                            s.parse::<f64>()
                                .ok()
                                .and_then(serde_json::Number::from_f64)
                                .map(serde_json::Value::Number)
                                .unwrap_or(default_val)
                        } else if default_val.is_i64() {
                            s.parse::<i64>()
                                .map(|n| serde_json::Value::Number(n.into()))
                                .unwrap_or(default_val)
                        } else {
                            s.parse::<u64>()
                                .map(|n| serde_json::Value::Number(n.into()))
                                .unwrap_or(default_val)
                        }
                    }
                    (serde_json::Value::String(_), _) => {
                        if let Some(s) = v.as_str() {
                            serde_json::Value::String(s.to_string())
                        } else {
                            serde_json::Value::String(v.to_string())
                        }
                    }
                    _ => v.clone(),
                };
                obj.insert(k.clone(), coerced);
            }
        }
        serde_json::from_value(serde_json::Value::Object(obj)).unwrap_or(defaults)
    }
}
