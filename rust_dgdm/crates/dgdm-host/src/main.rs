use std::env;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const DETACHED_PROCESS: u32 = 0x0000_0008;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

fn read_native_message() -> Option<serde_json::Value> {
    let mut stdin = io::stdin().lock();
    let mut len_buf = [0u8; 4];
    if stdin.read_exact(&mut len_buf).is_err() {
        return None;
    }
    let msg_len = u32::from_le_bytes(len_buf) as usize;
    if msg_len == 0 || msg_len > 1_048_576 {
        return None;
    }
    let mut payload = vec![0u8; msg_len];
    if stdin.read_exact(&mut payload).is_err() {
        return None;
    }
    serde_json::from_slice(&payload).ok()
}

fn write_native_message(obj: &serde_json::Value) {
    let encoded = serde_json::to_vec(obj).unwrap_or_else(|_| b"{}".to_vec());
    let len = (encoded.len() as u32).to_le_bytes();
    let mut stdout = io::stdout().lock();
    let _ = stdout.write_all(&len);
    let _ = stdout.write_all(&encoded);
    let _ = stdout.flush();
}

fn is_bridge_alive(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(200)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(300)));
    if stream
        .write_all(b"GET /api/ping HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut buf = [0u8; 64];
    match stream.read(&mut buf) {
        Ok(n) if n > 0 => {
            let head = String::from_utf8_lossy(&buf[..n]);
            head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.0 200")
        }
        _ => false,
    }
}

fn find_app_executable() -> Option<PathBuf> {
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            for cand in [
                dir.join("DGDownloadManager.exe"),
                dir.parent()
                    .map(|p| p.join("DGDownloadManager.exe"))
                    .unwrap_or_default(),
            ] {
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    if let Ok(cwd) = env::current_dir() {
        for cand in [
            cwd.join("target").join("release").join("DGDownloadManager.exe"),
            cwd.join("target").join("debug").join("DGDownloadManager.exe"),
            cwd.join("DGDownloadManager.exe"),
        ] {
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

fn launch_detached(app_exe: &PathBuf) -> io::Result<()> {
    let mut cmd = Command::new(app_exe);
    if let Some(dir) = app_exe.parent() {
        cmd.current_dir(dir);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    cmd.spawn().map(|_| ())
}

fn main() {
    let msg = read_native_message().unwrap_or_else(|| serde_json::json!({}));
    let port = msg
        .get("port")
        .and_then(|v| v.as_u64())
        .map(|p| p.clamp(1, 65535) as u16)
        .unwrap_or(49675);

    if is_bridge_alive(port) {
        write_native_message(&serde_json::json!({ "ok": true, "already_running": true }));
        return;
    }

    let Some(app_exe) = find_app_executable() else {
        write_native_message(
            &serde_json::json!({ "ok": false, "error": "DGDownloadManager executable not found" }),
        );
        return;
    };

    if let Err(e) = launch_detached(&app_exe) {
        write_native_message(&serde_json::json!({ "ok": false, "error": e.to_string() }));
        return;
    }

    let start = Instant::now();
    let timeout = Duration::from_secs(20);
    while start.elapsed() < timeout {
        if is_bridge_alive(port) {
            write_native_message(&serde_json::json!({ "ok": true, "launched": true }));
            return;
        }
        let sleep_ms = if start.elapsed() < Duration::from_millis(2500) {
            40
        } else {
            100
        };
        std::thread::sleep(Duration::from_millis(sleep_ms));
    }

    write_native_message(
        &serde_json::json!({ "ok": false, "error": "Timed out waiting for DG Download Manager bridge" }),
    );
}
