use crate::config::{get_app_data_dir, AppSettings};
use crate::models::{DownloadItem, DownloadStatus, DownloadType, SegmentState, TorrentFileItem};
use anyhow::Result;
use parking_lot::Mutex;
use rusqlite::{params, Connection};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

pub struct Database {
    pub db_path: PathBuf,
    conn: Mutex<Connection>,
}

impl Database {
    pub fn open(db_path: Option<PathBuf>) -> Result<Self> {
        let path = db_path.unwrap_or_else(|| get_app_data_dir().join("dgdm.db"));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(&path)?;
        conn.busy_timeout(Duration::from_secs(15))?;
        let db = Self {
            db_path: path,
            conn: Mutex::new(conn),
        };
        db.init_schema()?;
        Ok(db)
    }

    fn init_schema(&self) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute_batch(
            "
            PRAGMA journal_mode=WAL;
            PRAGMA synchronous=NORMAL;
            CREATE TABLE IF NOT EXISTS downloads (
                id TEXT PRIMARY KEY,
                url TEXT NOT NULL,
                final_url TEXT DEFAULT '',
                filename TEXT NOT NULL,
                save_dir TEXT NOT NULL,
                category TEXT DEFAULT 'General',
                download_type TEXT DEFAULT 'http',
                status TEXT DEFAULT 'queued',
                total_size INTEGER DEFAULT 0,
                downloaded_size INTEGER DEFAULT 0,
                connections INTEGER DEFAULT 8,
                resume_supported INTEGER DEFAULT 0,
                etag TEXT DEFAULT '',
                last_modified TEXT DEFAULT '',
                headers_json TEXT DEFAULT '{}',
                cookies TEXT DEFAULT '',
                referer TEXT DEFAULT '',
                user_agent TEXT DEFAULT '',
                proxy TEXT DEFAULT '',
                auth_user TEXT DEFAULT '',
                auth_pass TEXT DEFAULT '',
                speed_limit_kbps INTEGER DEFAULT 0,
                checksum_expected TEXT DEFAULT '',
                checksum_algo TEXT DEFAULT 'sha256',
                checksum_actual TEXT DEFAULT '',
                queue_name TEXT DEFAULT 'Main Queue',
                error_message TEXT DEFAULT '',
                added_at REAL DEFAULT 0,
                completed_at REAL DEFAULT 0,
                segments_json TEXT DEFAULT '[]',
                torrent_info_hash TEXT DEFAULT '',
                torrent_file_path TEXT DEFAULT '',
                torrent_sequential INTEGER DEFAULT 0,
                media_format_id TEXT DEFAULT '',
                extra_json TEXT DEFAULT '{}'
            );
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS queues (
                name TEXT PRIMARY KEY,
                max_concurrent INTEGER DEFAULT 3
            );
            INSERT OR IGNORE INTO queues(name, max_concurrent) VALUES ('Main Queue', 3);
            INSERT OR IGNORE INTO queues(name, max_concurrent) VALUES ('Secondary Queue', 1);
            ",
        )?;
        Ok(())
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        let val = serde_json::to_value(settings)?;
        let Some(map) = val.as_object() else {
            return Ok(());
        };
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        {
            let mut stmt =
                tx.prepare("INSERT OR REPLACE INTO settings(key, value) VALUES (?1, ?2)")?;
            for (k, v) in map {
                stmt.execute(params![k, serde_json::to_string(v)?])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn load_settings(&self) -> Result<AppSettings> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT key, value FROM settings")?;
        let rows = stmt.query_map([], |row| {
            let k: String = row.get(0)?;
            let v: String = row.get(1)?;
            Ok((k, v))
        })?;
        let mut raw = HashMap::new();
        for row in rows {
            let (k, v) = row?;
            let parsed = serde_json::from_str::<serde_json::Value>(&v)
                .unwrap_or_else(|_| serde_json::Value::String(v));
            raw.insert(k, parsed);
        }
        Ok(AppSettings::from_kv_map(&raw))
    }

    pub fn upsert_download(&self, item: &DownloadItem) -> Result<()> {
        let conn = self.conn.lock();
        let mut extra_val = match &item.extra {
            serde_json::Value::Object(map) => map.clone(),
            _ => serde_json::Map::new(),
        };
        if !item.torrent_files.is_empty() {
            extra_val.insert(
                "torrent_files".to_string(),
                serde_json::to_value(&item.torrent_files)?,
            );
        }
        let extra_json = serde_json::to_string(&serde_json::Value::Object(extra_val))?;
        conn.execute(
            "
            INSERT OR REPLACE INTO downloads (
                id, url, final_url, filename, save_dir, category, download_type,
                status, total_size, downloaded_size, connections, resume_supported,
                etag, last_modified, headers_json, cookies, referer, user_agent,
                proxy, auth_user, auth_pass, speed_limit_kbps,
                checksum_expected, checksum_algo, checksum_actual,
                queue_name, error_message, added_at, completed_at, segments_json,
                torrent_info_hash, torrent_file_path, torrent_sequential,
                media_format_id, extra_json
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28,
                ?29, ?30, ?31, ?32, ?33, ?34, ?35
            )
            ",
            params![
                item.id,
                item.url,
                item.final_url,
                item.filename,
                item.save_dir,
                item.category,
                item.download_type.as_str(),
                item.status.as_str(),
                item.total_size as i64,
                item.downloaded_size as i64,
                item.connections as i64,
                if item.resume_supported { 1i64 } else { 0i64 },
                item.etag,
                item.last_modified,
                serde_json::to_string(&item.headers)?,
                item.cookies,
                item.referer,
                item.user_agent,
                item.proxy,
                item.auth_user,
                item.auth_pass,
                item.speed_limit_kbps as i64,
                item.checksum_expected,
                item.checksum_algo,
                item.checksum_actual,
                item.queue_name,
                item.error_message,
                item.added_at,
                item.completed_at,
                serde_json::to_string(&item.segments)?,
                item.torrent_info_hash,
                item.torrent_file_path,
                if item.torrent_sequential { 1i64 } else { 0i64 },
                item.media_format_id,
                extra_json,
            ],
        )?;
        Ok(())
    }

    pub fn load_downloads(&self) -> Result<Vec<DownloadItem>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT * FROM downloads ORDER BY added_at DESC")?;
        let rows = stmt.query_map([], |row| {
            let headers_json: String = row.get("headers_json")?;
            let segments_json: String = row.get("segments_json")?;
            let extra_json: String = row.get("extra_json")?;
            let extra: serde_json::Value =
                serde_json::from_str(&extra_json).unwrap_or_else(|_| serde_json::json!({}));
            let torrent_files: Vec<TorrentFileItem> = extra
                .get("torrent_files")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();

            Ok(DownloadItem {
                id: row.get("id")?,
                url: row.get("url")?,
                final_url: row.get::<_, Option<String>>("final_url")?.unwrap_or_default(),
                filename: row.get("filename")?,
                save_dir: row.get("save_dir")?,
                category: row
                    .get::<_, Option<String>>("category")?
                    .unwrap_or_else(|| "General".to_string()),
                download_type: DownloadType::from_str_lossy(
                    &row.get::<_, Option<String>>("download_type")?
                        .unwrap_or_else(|| "http".to_string()),
                ),
                status: DownloadStatus::from_str_lossy(
                    &row.get::<_, Option<String>>("status")?
                        .unwrap_or_else(|| "paused".to_string()),
                ),
                total_size: row.get::<_, i64>("total_size")?.max(0) as u64,
                downloaded_size: row.get::<_, i64>("downloaded_size")?.max(0) as u64,
                speed: 0.0,
                upload_speed: 0.0,
                eta: -1.0,
                connections: row.get::<_, i64>("connections")?.max(1) as usize,
                resume_supported: row.get::<_, i64>("resume_supported")? != 0,
                etag: row.get::<_, Option<String>>("etag")?.unwrap_or_default(),
                last_modified: row
                    .get::<_, Option<String>>("last_modified")?
                    .unwrap_or_default(),
                headers: serde_json::from_str(&headers_json).unwrap_or_default(),
                cookies: row.get::<_, Option<String>>("cookies")?.unwrap_or_default(),
                referer: row.get::<_, Option<String>>("referer")?.unwrap_or_default(),
                user_agent: row.get::<_, Option<String>>("user_agent")?.unwrap_or_default(),
                proxy: row.get::<_, Option<String>>("proxy")?.unwrap_or_default(),
                auth_user: row.get::<_, Option<String>>("auth_user")?.unwrap_or_default(),
                auth_pass: row.get::<_, Option<String>>("auth_pass")?.unwrap_or_default(),
                speed_limit_kbps: row.get::<_, i64>("speed_limit_kbps")?.max(0) as u64,
                checksum_expected: row
                    .get::<_, Option<String>>("checksum_expected")?
                    .unwrap_or_default(),
                checksum_algo: row
                    .get::<_, Option<String>>("checksum_algo")?
                    .unwrap_or_else(|| "sha256".to_string()),
                checksum_actual: row
                    .get::<_, Option<String>>("checksum_actual")?
                    .unwrap_or_default(),
                queue_name: row
                    .get::<_, Option<String>>("queue_name")?
                    .unwrap_or_else(|| "Main Queue".to_string()),
                error_message: row
                    .get::<_, Option<String>>("error_message")?
                    .unwrap_or_default(),
                added_at: row.get("added_at")?,
                completed_at: row.get("completed_at")?,
                segments: serde_json::from_str::<Vec<SegmentState>>(&segments_json)
                    .unwrap_or_default(),
                torrent_info_hash: row
                    .get::<_, Option<String>>("torrent_info_hash")?
                    .unwrap_or_default(),
                torrent_file_path: row
                    .get::<_, Option<String>>("torrent_file_path")?
                    .unwrap_or_default(),
                torrent_files,
                torrent_peers: 0,
                torrent_seeds: 0,
                torrent_ratio: 0.0,
                torrent_sequential: row.get::<_, i64>("torrent_sequential")? != 0,
                media_format_id: row
                    .get::<_, Option<String>>("media_format_id")?
                    .unwrap_or_default(),
                extra,
                completion_handled: false,
            })
        })?;

        let mut items = Vec::new();
        for r in rows {
            items.push(r?);
        }
        Ok(items)
    }

    pub fn delete_download(&self, download_id: &str) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM downloads WHERE id = ?1", params![download_id])?;
        Ok(())
    }

    pub fn clear_completed(&self) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM downloads WHERE status = 'completed'", [])?;
        Ok(())
    }

    pub fn list_queues(&self) -> Result<Vec<(String, usize)>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT name, max_concurrent FROM queues ORDER BY name")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?.max(1) as usize,
            ))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }
}
