use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

pub fn now_unix_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn new_short_id(len: usize) -> String {
    let raw = Uuid::new_v4().simple().to_string();
    raw.chars().take(len).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DownloadStatus {
    Queued,
    Probing,
    Downloading,
    Merging,
    Seeding,
    Paused,
    Completed,
    Error,
}

impl DownloadStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Probing => "probing",
            Self::Downloading => "downloading",
            Self::Merging => "merging",
            Self::Seeding => "seeding",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Error => "error",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "queued" => Self::Queued,
            "probing" => Self::Probing,
            "downloading" => Self::Downloading,
            "merging" => Self::Merging,
            "seeding" => Self::Seeding,
            "paused" => Self::Paused,
            "completed" => Self::Completed,
            "error" => Self::Error,
            _ => Self::Paused,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "Queued",
            Self::Probing => "Probing",
            Self::Downloading => "Downloading",
            Self::Merging => "Merging",
            Self::Seeding => "Seeding",
            Self::Paused => "Paused",
            Self::Completed => "Completed",
            Self::Error => "Error",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DownloadType {
    Http,
    Torrent,
    Hls,
    Ytdlp,
}

impl DownloadType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Torrent => "torrent",
            Self::Hls => "hls",
            Self::Ytdlp => "ytdlp",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "torrent" => Self::Torrent,
            "hls" => Self::Hls,
            "ytdlp" => Self::Ytdlp,
            _ => Self::Http,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SegmentState {
    pub index: usize,
    pub start: u64,
    pub end: i64,
    #[serde(default)]
    pub downloaded: u64,
    #[serde(default = "default_seg_status")]
    pub status: String,
}

fn default_seg_status() -> String {
    "pending".to_string()
}

impl SegmentState {
    pub fn current_offset(&self) -> u64 {
        self.start.saturating_add(self.downloaded)
    }

    pub fn total_bytes(&self) -> u64 {
        if self.end < 0 {
            return 0;
        }
        let end_u = self.end as u64;
        if end_u < self.start {
            0
        } else {
            end_u - self.start + 1
        }
    }

    pub fn remaining(&self) -> u64 {
        if self.end < 0 {
            return 0;
        }
        self.total_bytes().saturating_sub(self.downloaded)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorrentFileItem {
    pub index: usize,
    pub path: String,
    pub size: u64,
    #[serde(default)]
    pub downloaded: u64,
    #[serde(default = "default_priority")]
    pub priority: u8,
}

fn default_priority() -> u8 {
    4
}

impl TorrentFileItem {
    pub fn progress(&self) -> f64 {
        if self.size == 0 {
            100.0
        } else {
            ((self.downloaded as f64 / self.size as f64) * 100.0).min(100.0)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadItem {
    pub id: String,
    pub url: String,
    pub final_url: String,
    pub filename: String,
    pub save_dir: String,
    pub category: String,
    pub download_type: DownloadType,
    pub status: DownloadStatus,
    pub total_size: u64,
    pub downloaded_size: u64,
    pub speed: f64,
    pub upload_speed: f64,
    pub eta: f64,
    pub connections: usize,
    pub resume_supported: bool,
    pub etag: String,
    pub last_modified: String,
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
    pub checksum_actual: String,
    pub queue_name: String,
    pub error_message: String,
    pub added_at: f64,
    pub completed_at: f64,
    pub segments: Vec<SegmentState>,
    pub torrent_info_hash: String,
    pub torrent_file_path: String,
    pub torrent_files: Vec<TorrentFileItem>,
    pub torrent_peers: u32,
    pub torrent_seeds: u32,
    pub torrent_ratio: f64,
    pub torrent_sequential: bool,
    pub media_format_id: String,
    pub extra: serde_json::Value,
    #[serde(skip)]
    pub completion_handled: bool,
}

impl Default for DownloadItem {
    fn default() -> Self {
        Self {
            id: new_short_id(12),
            url: String::new(),
            final_url: String::new(),
            filename: "download".to_string(),
            save_dir: String::new(),
            category: "General".to_string(),
            download_type: DownloadType::Http,
            status: DownloadStatus::Queued,
            total_size: 0,
            downloaded_size: 0,
            speed: 0.0,
            upload_speed: 0.0,
            eta: -1.0,
            connections: 8,
            resume_supported: false,
            etag: String::new(),
            last_modified: String::new(),
            headers: HashMap::new(),
            cookies: String::new(),
            referer: String::new(),
            user_agent: String::new(),
            proxy: String::new(),
            auth_user: String::new(),
            auth_pass: String::new(),
            speed_limit_kbps: 0,
            checksum_expected: String::new(),
            checksum_algo: "sha256".to_string(),
            checksum_actual: String::new(),
            queue_name: "Main Queue".to_string(),
            error_message: String::new(),
            added_at: now_unix_secs(),
            completed_at: 0.0,
            segments: Vec::new(),
            torrent_info_hash: String::new(),
            torrent_file_path: String::new(),
            torrent_files: Vec::new(),
            torrent_peers: 0,
            torrent_seeds: 0,
            torrent_ratio: 0.0,
            torrent_sequential: false,
            media_format_id: String::new(),
            extra: serde_json::json!({}),
            completion_handled: false,
        }
    }
}

impl DownloadItem {
    pub fn progress(&self) -> f64 {
        if self.status == DownloadStatus::Completed {
            return 100.0;
        }
        if self.total_size == 0 {
            return 0.0;
        }
        ((self.downloaded_size as f64 / self.total_size as f64) * 100.0).min(100.0)
    }

    pub fn full_path(&self) -> PathBuf {
        PathBuf::from(&self.save_dir).join(&self.filename)
    }

    pub fn to_summary_json(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "url": self.url,
            "filename": self.filename,
            "save_dir": self.save_dir,
            "category": self.category,
            "download_type": self.download_type.as_str(),
            "status": self.status.as_str(),
            "total_size": self.total_size,
            "downloaded_size": self.downloaded_size,
            "progress": (self.progress() * 100.0).round() / 100.0,
            "speed": (self.speed * 10.0).round() / 10.0,
            "upload_speed": (self.upload_speed * 10.0).round() / 10.0,
            "eta": (self.eta * 10.0).round() / 10.0,
            "connections": self.connections,
            "resume_supported": self.resume_supported,
            "queue_name": self.queue_name,
            "error_message": self.error_message,
            "torrent_peers": self.torrent_peers,
            "torrent_seeds": self.torrent_seeds,
            "added_at": self.added_at,
            "completed_at": self.completed_at,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SniffedMedia {
    pub id: String,
    pub url: String,
    pub page_url: String,
    pub page_title: String,
    pub filename: String,
    pub media_type: String,
    pub mime_type: String,
    pub size: u64,
    pub quality: String,
    #[serde(skip_serializing)]
    pub headers: HashMap<String, String>,
    #[serde(skip_serializing)]
    pub cookies: String,
    pub detected_at: f64,
}

impl Default for SniffedMedia {
    fn default() -> Self {
        Self {
            id: new_short_id(10),
            url: String::new(),
            page_url: String::new(),
            page_title: String::new(),
            filename: String::new(),
            media_type: "video".to_string(),
            mime_type: String::new(),
            size: 0,
            quality: String::new(),
            headers: HashMap::new(),
            cookies: String::new(),
            detected_at: now_unix_secs(),
        }
    }
}
