use crate::engine::manager::{AddDownloadParams, DownloadManager};
use crate::models::{DownloadType, SniffedMedia};
use crate::utils::infer_filename_from_url;
use anyhow::Result;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{header, HeaderValue, Method, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct BridgeState {
    pub manager: Arc<DownloadManager>,
}

async fn cors_middleware(req: Request<axum::body::Body>, next: Next) -> Response {
    let origin = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("*")
        .to_string();

    let mut resp = if req.method() == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else {
        next.run(req).await
    };

    let headers = resp.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&origin) {
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, v);
    }
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, DELETE, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Content-Type, X-DGDM-Token"),
    );
    headers.insert(
        "access-control-allow-private-network",
        HeaderValue::from_static("true"),
    );
    resp
}

pub async fn start_bridge_server(
    manager: Arc<DownloadManager>,
    host: &str,
    port: u16,
    shutdown_token: CancellationToken,
) -> Result<SocketAddr> {
    let state = BridgeState { manager };
    let app = Router::new()
        .route("/api/ping", get(handle_ping))
        .route("/api/downloads", get(handle_downloads))
        .route("/api/download", post(handle_add_download))
        .route("/api/batch", post(handle_batch))
        .route(
            "/api/media",
            post(handle_register_media)
                .get(handle_list_media)
                .delete(handle_delete_media),
        )
        .route("/api/control", post(handle_control))
        .route("/api/ws", get(handle_ws))
        .layer(middleware::from_fn(cors_middleware))
        .with_state(state);

    let addr: SocketAddr = format!("{host}:{port}").parse()?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let bound = listener.local_addr()?;

    tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                shutdown_token.cancelled().await;
            })
            .await;
    });
    Ok(bound)
}

async fn handle_ping(State(state): State<BridgeState>) -> impl IntoResponse {
    let (dl_bps, ul_bps, active) = state.manager.get_total_speeds();
    let cfg = state.manager.settings.read().clone();
    Json(serde_json::json!({
        "ok": true,
        "app": "DG Download Manager",
        "version": "1.0.0",
        "active_count": active,
        "download_speed": (dl_bps * 10.0).round() / 10.0,
        "upload_speed": (ul_bps * 10.0).round() / 10.0,
        "speed_limiter_enabled": cfg.speed_limiter_enabled,
        "global_speed_limit_kbps": cfg.global_speed_limit_kbps,
        "confirm_before_download": cfg.confirm_before_download,
    }))
}

async fn handle_downloads(State(state): State<BridgeState>) -> impl IntoResponse {
    let mut items: Vec<_> = state.manager.items.read().values().cloned().collect();
    items.sort_by(|a, b| b.added_at.total_cmp(&a.added_at));
    items.truncate(40);
    let summaries: Vec<_> = items.iter().map(|i| i.to_summary_json()).collect();
    Json(serde_json::json!({ "items": summaries }))
}

async fn handle_add_download(
    State(state): State<BridgeState>,
    Json(data): Json<serde_json::Value>,
) -> impl IntoResponse {
    let url = data
        .get("url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if url.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "Missing url" })),
        );
    }

    let silent = data.get("silent").and_then(|v| v.as_bool()).unwrap_or(false);
    let use_ytdlp = data.get("ytdlp").and_then(|v| v.as_bool()).unwrap_or(false);
    let dl_type = if use_ytdlp {
        DownloadType::Ytdlp.as_str().to_string()
    } else {
        data.get("download_type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };

    let confirm = state.manager.settings.read().confirm_before_download;
    if !silent && confirm {
        let payload = serde_json::json!({
            "url": url,
            "filename": data.get("filename").and_then(|v| v.as_str()).unwrap_or(""),
            "cookies": data.get("cookies").and_then(|v| v.as_str()).unwrap_or(""),
            "referer": data.get("referer").and_then(|v| v.as_str()).unwrap_or(""),
            "user_agent": data.get("user_agent").and_then(|v| v.as_str()).unwrap_or(""),
            "headers": data.get("headers").cloned().unwrap_or_else(|| serde_json::json!({})),
            "download_type": dl_type,
            "file_size": data.get("fileSize").and_then(|v| v.as_u64()).unwrap_or(0),
        });
        state.manager.queue_prompt_download(payload);
        return (
            StatusCode::OK,
            Json(serde_json::json!({ "ok": true, "queued": true, "prompted": true })),
        );
    }

    let headers: HashMap<String, String> = data
        .get("headers")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();

    let item = state.manager.add_download(AddDownloadParams {
        url,
        filename: data
            .get("filename")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        download_type: dl_type,
        headers,
        cookies: data
            .get("cookies")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        referer: data
            .get("referer")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        user_agent: data
            .get("user_agent")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        start_now: data.get("start_now").and_then(|v| v.as_bool()).unwrap_or(true),
        ..Default::default()
    });

    (
        StatusCode::OK,
        Json(serde_json::json!({ "ok": true, "item": item.to_summary_json() })),
    )
}

async fn handle_batch(
    State(state): State<BridgeState>,
    Json(data): Json<serde_json::Value>,
) -> impl IntoResponse {
    let Some(links) = data.get("links").and_then(|v| v.as_array()) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "No links provided" })),
        );
    };
    if links.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "No links provided" })),
        );
    }

    let silent = data.get("silent").and_then(|v| v.as_bool()).unwrap_or(false);
    if !silent {
        state.manager.queue_prompt_batch(links.clone());
        return (
            StatusCode::OK,
            Json(serde_json::json!({ "ok": true, "count": links.len(), "prompted": true })),
        );
    }

    let cookies = data
        .get("cookies")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let referer = data
        .get("referer")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let ua = data
        .get("user_agent")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let mut count = 0usize;
    for entry in links.iter().take(200) {
        let (url, fname) = if let Some(obj) = entry.as_object() {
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
        state.manager.add_download(AddDownloadParams {
            url,
            filename: fname,
            cookies: cookies.clone(),
            referer: referer.clone(),
            user_agent: ua.clone(),
            start_now: true,
            ..Default::default()
        });
        count += 1;
    }

    (
        StatusCode::OK,
        Json(serde_json::json!({ "ok": true, "count": count })),
    )
}

async fn handle_register_media(
    State(state): State<BridgeState>,
    Json(data): Json<serde_json::Value>,
) -> impl IntoResponse {
    let url = data
        .get("url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if url.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "Missing url" })),
        );
    }

    let mime = data
        .get("mime_type")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let lower = url.split('?').next().unwrap_or("").to_lowercase();
    let mut media_type = data
        .get("media_type")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if media_type.is_empty() {
        media_type = if lower.contains(".m3u8") || mime.contains("mpegurl") {
            "hls".to_string()
        } else if lower.contains(".mpd") || mime.contains("dash") {
            "dash".to_string()
        } else if mime.starts_with("audio/")
            || lower.ends_with(".mp3")
            || lower.ends_with(".m4a")
            || lower.ends_with(".aac")
            || lower.ends_with(".ogg")
        {
            "audio".to_string()
        } else {
            "video".to_string()
        };
    }

    let filename = data
        .get("filename")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| infer_filename_from_url(&url, "", &mime));
    let headers: HashMap<String, String> = data
        .get("headers")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();

    let media = SniffedMedia {
        url,
        page_url: data
            .get("page_url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        page_title: data
            .get("page_title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        filename,
        media_type,
        mime_type: mime,
        size: data.get("size").and_then(|v| v.as_u64()).unwrap_or(0),
        quality: data
            .get("quality")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        headers,
        cookies: data
            .get("cookies")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        ..Default::default()
    };

    let saved = state.manager.register_sniffed_media(media);
    (
        StatusCode::OK,
        Json(serde_json::json!({ "ok": true, "media": saved })),
    )
}

#[derive(Deserialize)]
struct MediaQuery {
    page_url: Option<String>,
    id: Option<String>,
}

async fn handle_list_media(
    State(state): State<BridgeState>,
    Query(q): Query<MediaQuery>,
) -> impl IntoResponse {
    let items = state
        .manager
        .list_sniffed_media(q.page_url.as_deref().unwrap_or(""));
    let sliced: Vec<_> = items.into_iter().take(50).collect();
    Json(serde_json::json!({ "items": sliced }))
}

async fn handle_delete_media(
    State(state): State<BridgeState>,
    Query(q): Query<MediaQuery>,
    body: axum::body::Bytes,
) -> impl IntoResponse {
    let mut ids: Vec<String> = q
        .id
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| vec![s.to_string()])
        .unwrap_or_default();

    if ids.is_empty() && !body.is_empty() {
        if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&body) {
            if let Some(arr) = val.get("ids").and_then(|v| v.as_array()) {
                ids = arr
                    .iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .filter(|s| !s.is_empty())
                    .collect();
            } else if let Some(single) = val.get("id").and_then(|v| v.as_str()) {
                if !single.is_empty() {
                    ids.push(single.to_string());
                }
            }
        }
    }

    let removed = if ids.is_empty() {
        state.manager.clear_sniffed_media()
    } else {
        state.manager.delete_sniffed_media(&ids)
    };
    Json(serde_json::json!({ "ok": true, "removed": removed }))
}

async fn handle_control(
    State(state): State<BridgeState>,
    Json(data): Json<serde_json::Value>,
) -> impl IntoResponse {
    let action = data.get("action").and_then(|v| v.as_str()).unwrap_or("");
    let item_id = data.get("id").and_then(|v| v.as_str()).unwrap_or("");

    match action {
        "pause" if !item_id.is_empty() => state.manager.pause_download(item_id),
        "resume" if !item_id.is_empty() => state.manager.start_download(item_id, true),
        "delete" if !item_id.is_empty() => {
            let del_files = data
                .get("delete_files")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            state.manager.delete_download(item_id, del_files);
        }
        "delete_sniffed" => {
            let mut ids: Vec<String> = data
                .get("ids")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            if ids.is_empty() && !item_id.is_empty() {
                ids.push(item_id.to_string());
            }
            state.manager.delete_sniffed_media(&ids);
        }
        "clear_sniffed" => {
            state.manager.clear_sniffed_media();
        }
        "pause_all" => state.manager.pause_all(),
        "resume_all" => state.manager.resume_all(),
        "toggle_limiter" => {
            state.manager.toggle_speed_limiter(None);
        }
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "ok": false, "error": "Unknown control action" })),
            );
        }
    }

    (StatusCode::OK, Json(serde_json::json!({ "ok": true })))
}

async fn handle_ws(ws: WebSocketUpgrade, State(state): State<BridgeState>) -> impl IntoResponse {
    ws.on_upgrade(|socket| ws_client_loop(socket, state.manager))
}

async fn ws_client_loop(mut socket: WebSocket, manager: Arc<DownloadManager>) {
    let mut interval = tokio::time::interval(Duration::from_millis(600));
    loop {
        tokio::select! {
            _ = interval.tick() => {
                let (dl_bps, ul_bps, active) = manager.get_total_speeds();
                let mut items: Vec<_> = manager.items.read().values().cloned().collect();
                items.sort_by(|a, b| b.added_at.total_cmp(&a.added_at));
                items.truncate(25);
                let summaries: Vec<_> = items.iter().map(|i| i.to_summary_json()).collect();
                let payload = serde_json::json!({
                    "type": "snapshot",
                    "active_count": active,
                    "download_speed": (dl_bps * 10.0).round() / 10.0,
                    "upload_speed": (ul_bps * 10.0).round() / 10.0,
                    "items": summaries,
                });
                if socket.send(Message::Text(payload.to_string().into())).await.is_err() {
                    break;
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }
}
