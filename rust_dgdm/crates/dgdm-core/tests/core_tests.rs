use axum::body::Body;
use axum::extract::Request;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use dgdm_core::bridge::server::start_bridge_server;
use dgdm_core::config::AppSettings;
use dgdm_core::database::Database;
use dgdm_core::engine::http_engine::HttpDownloadEngine;
use dgdm_core::engine::limiter::TokenBucketLimiter;
use dgdm_core::engine::manager::{DownloadManager, PendingPrompt};
use dgdm_core::engine::media_engine::MediaEngine;
use dgdm_core::models::{DownloadItem, DownloadType};
use dgdm_core::utils::{
    detect_category, expand_wildcard_url, infer_filename_from_url, is_non_video_feed_page,
    is_ytdlp_url,
};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "dgdm_rust_test_{}_{}_{}",
        name,
        std::process::id(),
        dgdm_core::models::now_unix_secs().to_bits()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn test_wildcard_and_category_detection() {
    let urls = expand_wildcard_url("https://cdn.example.com/part_[01-04].zip", 500);
    assert_eq!(
        urls,
        vec![
            "https://cdn.example.com/part_01.zip",
            "https://cdn.example.com/part_02.zip",
            "https://cdn.example.com/part_03.zip",
            "https://cdn.example.com/part_04.zip",
        ]
    );
    let alpha = expand_wildcard_url("https://cdn.example.com/[a-c].txt", 500);
    assert_eq!(
        alpha,
        vec![
            "https://cdn.example.com/a.txt",
            "https://cdn.example.com/b.txt",
            "https://cdn.example.com/c.txt",
        ]
    );
    assert_eq!(detect_category("movie.mp4", ""), "Video");
    assert_eq!(detect_category("setup.exe", ""), "Programs");
    assert_eq!(detect_category("archive.7z", ""), "Compressed");
    assert_eq!(detect_category("track.flac", ""), "Music");
    assert_eq!(detect_category("paper.pdf", ""), "Documents");
    assert_eq!(detect_category("ubuntu.torrent", ""), "Torrents");
    assert_eq!(
        infer_filename_from_url(
            "https://x.com/dl?id=1",
            "attachment; filename=\"my file.zip\"",
            ""
        ),
        "my file.zip"
    );
    assert!(is_ytdlp_url("https://www.youtube.com/watch?v=3tV586A542Y"));
    assert!(!is_ytdlp_url("https://i.ytimg.com/vi/abc/hqdefault.jpg"));
    assert!(is_non_video_feed_page("https://www.youtube.com/"));
    assert!(!is_non_video_feed_page("https://youtu.be/3tV586A542Y"));
}

#[test]
fn test_sqlite_roundtrip() {
    let tmp = temp_dir("sqlite");
    let db = Database::open(Some(tmp.join("test.db"))).unwrap();
    let mut settings = AppSettings::default();
    settings.default_save_dir = tmp.to_string_lossy().to_string();
    settings.temp_dir = tmp.to_string_lossy().to_string();
    settings.max_connections = 16;
    settings.theme_preset = "ocean".to_string();
    settings.accent_color_hex = "#14B8A6".to_string();
    settings.wallpaper_enabled = true;
    settings.wallpaper_path = "C:\\wallpapers\\sky.png".to_string();
    settings.wallpaper_fit = "cover".to_string();
    settings.wallpaper_opacity = 0.55;
    settings.wallpaper_dim = 0.4;
    settings.wallpaper_panel_opacity = 0.68;
    settings.wallpaper_blur = 3;
    settings.theme_apply_to_widget = false;
    db.save_settings(&settings).unwrap();
    let loaded = db.load_settings().unwrap();
    assert_eq!(loaded.max_connections, 16);
    assert_eq!(loaded.theme_preset, "ocean");
    assert_eq!(loaded.accent_color_hex, "#14B8A6");
    assert!(loaded.wallpaper_enabled);
    assert_eq!(loaded.wallpaper_path, "C:\\wallpapers\\sky.png");
    assert_eq!(loaded.wallpaper_fit, "cover");
    assert!((loaded.wallpaper_opacity - 0.55).abs() < 1e-6);
    assert!((loaded.wallpaper_dim - 0.4).abs() < 1e-6);
    assert!((loaded.wallpaper_panel_opacity - 0.68).abs() < 1e-6);
    assert_eq!(loaded.wallpaper_blur, 3);
    assert!(!loaded.theme_apply_to_widget);

    let item = DownloadItem {
        url: "https://example.com/a.zip".to_string(),
        filename: "a.zip".to_string(),
        save_dir: tmp.to_string_lossy().to_string(),
        category: "Compressed".to_string(),
        total_size: 12345,
        ..Default::default()
    };
    db.upsert_download(&item).unwrap();
    let items = db.load_downloads().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].filename, "a.zip");
    assert_eq!(items[0].total_size, 12345);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn test_segmented_http_download_and_checksum() {
    let tmp = temp_dir("http");
    let payload: Vec<u8> = (0..1_500_000usize).map(|i| (i % 251) as u8).collect();
    let expected_sha = hex::encode(Sha256::digest(&payload));
    let payload_arc = Arc::new(payload);
    let range_hits = Arc::new(AtomicUsize::new(0));

    let p_clone = payload_arc.clone();
    let r_clone = range_hits.clone();
    let app = Router::new().route(
        "/sample.bin",
        get(move |req: Request<Body>| {
            let data = p_clone.clone();
            let hits = r_clone.clone();
            async move {
                if let Some(range_hdr) = req.headers().get(header::RANGE).and_then(|v| v.to_str().ok()) {
                    if let Some(spec) = range_hdr.strip_prefix("bytes=") {
                        hits.fetch_add(1, Ordering::Relaxed);
                        let (s_str, e_str) = spec.split_once('-').unwrap_or(("0", ""));
                        let start = s_str.parse::<usize>().unwrap_or(0);
                        let end = if e_str.is_empty() {
                            data.len() - 1
                        } else {
                            e_str.parse::<usize>().unwrap_or(data.len() - 1).min(data.len() - 1)
                        };
                        let slice = data[start..=end].to_vec();
                        let mut hdrs = HeaderMap::new();
                        hdrs.insert(
                            header::CONTENT_RANGE,
                            format!("bytes {start}-{end}/{}", data.len()).parse().unwrap(),
                        );
                        hdrs.insert(header::ACCEPT_RANGES, "bytes".parse().unwrap());
                        hdrs.insert(header::ETAG, "\"test-etag\"".parse().unwrap());
                        return (StatusCode::PARTIAL_CONTENT, hdrs, slice).into_response();
                    }
                }
                let mut hdrs = HeaderMap::new();
                hdrs.insert(header::CONTENT_LENGTH, data.len().to_string().parse().unwrap());
                hdrs.insert(header::ACCEPT_RANGES, "bytes".parse().unwrap());
                hdrs.insert(
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"sample.bin\"".parse().unwrap(),
                );
                hdrs.insert(header::ETAG, "\"test-etag\"".parse().unwrap());
                (StatusCode::OK, hdrs, (*data).clone()).into_response()
            }
        }),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let client = reqwest::Client::new();
    let eng = HttpDownloadEngine::new(
        client,
        Arc::new(TokenBucketLimiter::new(0)),
        Arc::new(|_, _| {}),
        3,
    );
    let item = DownloadItem {
        url: format!("http://127.0.0.1:{port}/sample.bin"),
        filename: "sample.bin".to_string(),
        save_dir: tmp.to_string_lossy().to_string(),
        connections: 4,
        checksum_expected: expected_sha.clone(),
        checksum_algo: "sha256".to_string(),
        ..Default::default()
    };
    eng.download(item.clone(), CancellationToken::new()).await.unwrap();
    let disk_bytes = std::fs::read(tmp.join("sample.bin")).unwrap();
    assert_eq!(disk_bytes.len(), payload_arc.len());
    assert_eq!(disk_bytes, *payload_arc);
    assert!(range_hits.load(Ordering::Relaxed) >= 3);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn test_hls_playlist_download_and_merge() {
    let tmp = temp_dir("hls");
    let seg0 = b"SEG0_".repeat(512);
    let seg1 = b"SEG1_".repeat(512);
    let playlist = "#EXTM3U\n#EXTINF:2.0,\nseg0.ts\n#EXTINF:2.0,\nseg1.ts\n#EXT-X-ENDLIST\n";

    let s0 = seg0.clone();
    let s1 = seg1.clone();
    let app = Router::new()
        .route("/stream.m3u8", get(move || async move { playlist }))
        .route("/seg0.ts", get(move || async move { s0.clone() }))
        .route("/seg1.ts", get(move || async move { s1.clone() }));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let eng = MediaEngine::new(
        reqwest::Client::new(),
        Arc::new(TokenBucketLimiter::new(0)),
        Arc::new(|_, _| {}),
    );
    let item = DownloadItem {
        url: format!("http://127.0.0.1:{port}/stream.m3u8"),
        filename: "video.ts".to_string(),
        save_dir: tmp.to_string_lossy().to_string(),
        download_type: DownloadType::Hls,
        connections: 2,
        ..Default::default()
    };
    eng.download_hls(item, CancellationToken::new()).await.unwrap();
    let out = std::fs::read(tmp.join("video.ts")).unwrap();
    let mut expected = Vec::new();
    expected.extend_from_slice(&seg0);
    expected.extend_from_slice(&seg1);
    assert_eq!(out, expected);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn test_bridge_api_endpoints() {
    let tmp = temp_dir("bridge");
    let db = Database::open(Some(tmp.join("bridge.db"))).unwrap();
    let mgr = DownloadManager::new(db, tokio::runtime::Handle::current()).unwrap();
    {
        let mut s = mgr.settings.write();
        s.default_save_dir = tmp.to_string_lossy().to_string();
        s.confirm_before_download = false;
    }

    let tok = CancellationToken::new();
    let addr = start_bridge_server(mgr.clone(), "127.0.0.1", 0, tok.clone())
        .await
        .unwrap();
    let base = format!("http://127.0.0.1:{}", addr.port());
    let client = reqwest::Client::new();

    let ping: serde_json::Value = client
        .get(format!("{base}/api/ping"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ping["ok"], true);
    assert_eq!(ping["app"], "DG Download Manager");

    let media_resp: serde_json::Value = client
        .post(format!("{base}/api/media"))
        .json(&serde_json::json!({
            "url": "https://cdn.example.com/video/master.m3u8",
            "page_url": "https://example.com/watch",
            "page_title": "Sample Video"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(media_resp["media"]["media_type"], "hls");

    let dl_resp: serde_json::Value = client
        .post(format!("{base}/api/download"))
        .json(&serde_json::json!({
            "url": "https://example.com/archive.zip",
            "filename": "archive.zip",
            "start_now": false,
            "silent": true
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(dl_resp["ok"], true);
    let item_id = dl_resp["item"]["id"].as_str().unwrap().to_string();

    let ctrl_resp: serde_json::Value = client
        .post(format!("{base}/api/control"))
        .json(&serde_json::json!({ "action": "delete", "id": item_id }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ctrl_resp["ok"], true);

    tok.cancel();
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn test_early_prompt_download_buffered_before_ui_subscribes() {
    let tmp = temp_dir("early_prompt");
    let db = Database::open(Some(tmp.join("prompt.db"))).unwrap();
    let mgr = DownloadManager::new(db, tokio::runtime::Handle::current()).unwrap();
    mgr.settings.write().confirm_before_download = true;

    let tok = CancellationToken::new();
    let addr = start_bridge_server(mgr.clone(), "127.0.0.1", 0, tok.clone())
        .await
        .unwrap();
    let base = format!("http://127.0.0.1:{}", addr.port());
    let client = reqwest::Client::new();

    let resp: serde_json::Value = client
        .post(format!("{base}/api/download"))
        .json(&serde_json::json!({
            "url": "https://example.com/setup.exe",
            "filename": "setup.exe"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(resp["prompted"], true);

    let prompts = mgr.drain_prompts();
    assert_eq!(prompts.len(), 1);
    match &prompts[0] {
        PendingPrompt::Download(v) => assert_eq!(v["url"], "https://example.com/setup.exe"),
        _ => panic!("Expected PendingPrompt::Download"),
    }

    tok.cancel();
    let _ = std::fs::remove_dir_all(&tmp);
}
