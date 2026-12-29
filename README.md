# DG Download Manager (DGDM) — Rust Native Edition (v1.0.0)

A fast, lightweight, dark-mode Windows download manager built in Rust with a Manifest V3 browser extension for Chrome, Brave, Edge, and Chromium.

> **Source-Only Repository**  
> This repository contains **source code only** (under 1 MB) to keep cloning fast and stay within GitHub's file-size limits. Prebuilt Windows installers (`DGDownloadManager_Setup.exe`) and bundled helper tools (`yt-dlp.exe`, `deno.exe`, `ffmpeg.exe`) are distributed via **GitHub Releases**, or you can build them yourself using **[SETUP.md](SETUP.md)**.

## Features

- **Multi-Connection Segmented HTTP/HTTPS Engine** (`1–32` connections) with **dynamic work-stealing** (splits remaining segments when a worker finishes early).
- **Pause & Resume Across Restarts** with `ETag` / `Last-Modified` validation, checksum verification (`MD5`, `SHA-1`, `SHA-256`, `SHA-512`), and **Refresh Download Address** for expired URLs.
- **BitTorrent & Magnet Engine** (`librqbit`) with selective file picking, DHT/UPnP, and persistence.
- **Video & Stream Grabber** (requires optional `yt-dlp.exe`, `deno.exe`, and `ffmpeg.exe`):
  - Multi-connection **HLS (`.m3u8`)** downloader and `.mp4` remuxer via `ffmpeg.exe`.
  - **`yt-dlp.exe`** format inspector and downloader for YouTube, Vimeo, TikTok, Instagram, X/Twitter, Reddit, and 1,000+ supported sites.
  - Multi-select deletion and **Clear All Sniffed** controls for sniffed media history.
- **Batch & Site Grabber**: Wildcard patterns (`[01-20]`, `[a-z]`) and webpage link/media crawler.
- **After-Download Actions & Scheduler**:
  - Pressing **Download Now** prompts for: **Keep software open (Standby — Default)**, **Close the app after download finishes**, or **Close the app and shut down the device** (cancelable countdown).
  - Main-window **`Exit when done`** and **`Shutdown PC when done`** toggles, plus full **`Exit`** control.
- **Native Dark-Mode Windows UI** (`eframe`/`egui`): Category sidebar, live segment map, speed graph, system tray icon, custom wallpapers, and always-on-top **Floating Speed & Drop-Target Widget**.
- **Manifest V3 Browser Extension (`chrome_extension/`)**:
  - Auto-captures downloads with `Cookie`, `Referer`, and `User-Agent` forwarding (hold `Alt` while clicking to temporarily bypass).
  - Auto-launches `DGDownloadManager.exe` when closed via native Rust host `DGDMNativeHost.exe` (`com.dgdm.host`).
  - Live stream sniffer, popup **Clear** / remove buttons, and hover `"↓ Download with DGDM"` pill on `<video>` players.

## Repository Structure

```text
.
├── assets/                     # App icon (dgdm.ico)
├── chrome_extension/           # Manifest V3 extension (Chrome / Brave / Edge / Chromium)
├── rust_dgdm/
│   ├── assets/                 # Icon asset used by Windows build.rs resource scripts
│   ├── build_rust.bat          # Builds release binaries, Setup installer & Release folder
│   ├── Cargo.toml              # Rust workspace definition (v1.0.0, edition 2021)
│   ├── Cargo.lock              # Locked dependency versions
│   └── crates/
│       ├── dgdm-core/          # HTTP, Torrent, HLS/yt-dlp, SQLite, Bridge API, Config & tests
│       ├── dgdm-app/           # Main GUI binary (DGDownloadManager.exe)
│       ├── dgdm-host/          # Chrome Native Messaging host (DGDMNativeHost.exe)
│       ├── dgdm-setup/         # Windows Setup Wizard (DGDownloadManager_Setup.exe)
│       └── dgdm-uninstall/     # Uninstaller GUI (Uninstall.exe)
├── .gitignore                  # Excludes build outputs, executables, archives & local DBs
├── LICENSE-APACHE              # Apache License, Version 2.0
├── LICENSE-MIT                 # MIT License
├── QUICK_START.txt             # Short setup and usage guide
├── README.md                   # This file
└── SETUP.md                    # Full build, helper-tool & extension setup instructions
```

## Tech Stack

- **Desktop UI / Installer**: Rust, `eframe` / `egui` `0.31`, `rfd` `0.15`, `tray-icon` `0.20`, `arboard` `3.4`, `image` `0.25`
- **Networking / Async / Bridge**: `tokio` `1.43`, `reqwest` `0.12` (`rustls-tls`), `axum` `0.8` (HTTP + WebSocket), `tower-http` `0.6`
- **Torrents / Storage / Parsing**: `librqbit` `8.1`, `rusqlite` `0.32` (bundled SQLite), `scraper` `0.22`, `regex` `1.11`
- **Browser Extension**: Manifest V3 (`downloads`, `cookies`, `contextMenus`, `webRequest`, `nativeMessaging`)

## Getting Started

- **End users (no build needed):** Download `DGDownloadManager_Setup.exe` from the **Releases** tab of this repository and follow the installer wizard.
- **Developers (building from source):** Follow **[SETUP.md](SETUP.md)** for Windows prerequisites, optional `yt-dlp.exe` / `deno.exe` / `ffmpeg.exe` setup, compiling all 5 Rust crates, packaging the installer, and loading `chrome_extension/`.

## Quick Build & Test

```powershell
# Run core tests
cargo test --manifest-path rust_dgdm\Cargo.toml --workspace

# Build release binaries only (no Setup payload required)
cargo build --release --manifest-path rust_dgdm\Cargo.toml

# Build everything + assemble DGDownloadManager_Setup.exe & DGDownloadManager_Release\
rust_dgdm\build_rust.bat
```

See **[SETUP.md](SETUP.md)** for full instructions and troubleshooting.

## Platform Support

Windows 10 / 11 (64-bit). The native messaging registration, tray integration, and installer target Windows APIs (`winreg`, `windows-sys`).

## License

Copyright © 2026 **Dulanya Gunasinghe**

Licensed under either of:

- **Apache License, Version 2.0** ([LICENSE-APACHE](LICENSE-APACHE) or <https://www.apache.org/licenses/LICENSE-2.0>)
- **MIT License** ([LICENSE-MIT](LICENSE-MIT) or <https://opensource.org/licenses/MIT>)

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this work shall be dual-licensed as above, without any additional terms or conditions.

*Optional third-party tools downloaded or bundled separately in release builds (`yt-dlp.exe`, `deno.exe`, `ffmpeg.exe`) remain under their own respective licenses.*

## Disclaimer

This tool is intended for downloading content you own or have permission to access. Respect site terms of service and copyright laws in your jurisdiction.
