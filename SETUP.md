# Setup & Build Guide — DG Download Manager v1.0.0 (Rust Source Edition)

This guide covers building, configuring, and running **DG Download Manager (DGDM) v1.0.0** from this **source-only** repository on **64-bit Windows 10/11**.

---

## 1. Prerequisites

| Requirement | Purpose | Required? |
|---|---|---|
| **Windows 10 / 11 (64-bit)** | Target platform (`winreg`, `windows-sys`, tray icon, installer) | Yes |
| **Rust toolchain (`rustup`)** | Compiles the 5-crate workspace (`edition = 2021`) | Yes |
| **Visual Studio C++ Build Tools** (*Desktop development with C++*) | MSVC linker required by Rust on Windows | Yes |
| **`yt-dlp.exe`** | Format inspection & downloading from YouTube and 1,000+ sites | Optional (video sites) |
| **`deno.exe`** | JavaScript runtime used by `yt-dlp` for YouTube signature challenges | Optional (YouTube) |
| **`ffmpeg.exe`** | Merging separate video/audio streams & remuxing HLS `.m3u8` to `.mp4` | Optional (HLS / HD video) |

> Core features — **HTTP/HTTPS segmented downloads**, **Torrents / Magnets**, **Batch & Site Grabber**, **Browser auto-launch**, and **Sniffed direct streams** — work completely without `yt-dlp.exe`, `deno.exe`, or `ffmpeg.exe`.

Install Rust on Windows from <https://rustup.rs/> and confirm it works:

```powershell
rustc --version
cargo --version
```

---

## 2. Optional: Add Video Helper Binaries

If you want full YouTube, HLS (`.m3u8`), and multi-platform video downloading/merging, place the Windows x64 binaries in **`rust_dgdm\bin\`** before running `build_rust.bat` (they are ignored by Git via `.gitignore`):

```text
rust_dgdm\
└── bin\
    ├── yt-dlp.exe
    ├── deno.exe
    └── ffmpeg.exe
```

Official upstream sources:
- **`yt-dlp.exe`**: <https://github.com/yt-dlp/yt-dlp/releases>
- **`deno.exe`**: <https://github.com/denoland/deno/releases>
- **`ffmpeg.exe`**: <https://www.gyan.dev/ffmpeg/builds/> (or <https://ffmpeg.org/download.html>)

At runtime, `dgdm-core` automatically searches for these tools in:
1. Next to `DGDownloadManager.exe` (and `bin\` beside it; `_internal\` for `deno.exe`).
2. Your Windows `PATH`.

---

## 3. Build from Source

### Option A: Full Build + Windows Setup Installer (Recommended)

Run the build script from the repository root:

```powershell
rust_dgdm\build_rust.bat
```

This script:
1. Runs `cargo build --release` inside `rust_dgdm\` (builds `DGDownloadManager.exe`, `DGDMNativeHost.exe`, `DGDownloadManager_Setup.exe`, and `Uninstall.exe`).
2. Assembles `rust_dgdm\dist_rust\DGDownloadManager_Portable\` (copying any optional binaries found in `rust_dgdm\bin\`, plus `chrome_extension\`, `README.md`, and `QUICK_START.txt`).
3. Compresses the portable stage + `Uninstall.exe` into `setup_payload.zip` and appends it to `DGDownloadManager_Setup.exe` with the `DGDMZIP1` trailer.
4. Copies the compiled binaries to the workspace root and creates a ready-to-share `DGDownloadManager_Release\` folder.

*(The first release build downloads crates and compiles dependencies like `librqbit`, `eframe`, and bundled `rusqlite`, so it may take several minutes.)*

### Option B: Compile Binaries Only (Development / Testing)

```powershell
cargo build --release --manifest-path rust_dgdm\Cargo.toml
```

Output binaries are written to `rust_dgdm\target\release\`:
- `DGDownloadManager.exe` — main desktop app
- `DGDMNativeHost.exe` — browser Native Messaging host (`com.dgdm.host`)
- `DGDownloadManager_Setup.exe` — installer stub *(requires `build_rust.bat` to embed the payload zip)*
- `Uninstall.exe` — uninstaller GUI

> **Note:** Running `rust_dgdm\target\release\DGDownloadManager_Setup.exe` directly without running `build_rust.bat` will report `"Embedded setup payload not found in executable"`. Always distribute `rust_dgdm\dist_rust\DGDownloadManager_Setup.exe` (or the copy inside `DGDownloadManager_Release\`).

---

## 4. Install & Run the App

### Using the Setup Installer
1. Run `DGDownloadManager_Release\DGDownloadManager_Setup.exe`.
2. Choose an install location (default: `%LOCALAPPDATA%\Programs\DGDownloadManager`).
3. The installer extracts all binaries and `chrome_extension\`, creates Desktop & Start Menu shortcuts, adds an Apps & Features uninstall entry, and registers `com.dgdm.host` in `HKCU` for Chrome, Brave, Edge, and Chromium.

### Running Portable
1. Copy `rust_dgdm\dist_rust\DGDownloadManager_Portable\` to a permanent folder.
2. Launch `DGDownloadManager.exe` once so it registers the `com.dgdm.host` native messaging manifest in `HKCU`.

---

## 5. Load the Browser Extension (Chrome / Brave / Edge / Chromium)

1. Open your browser's extensions page:
   - Chrome: `chrome://extensions`
   - Brave: `brave://extensions`
   - Edge: `edge://extensions`
2. Enable **Developer mode** (top-right toggle).
3. Click **Load unpacked**.
4. Select the **permanent** `chrome_extension\` folder:
   - If installed via Setup: `%LOCALAPPDATA%\Programs\DGDownloadManager\chrome_extension`
   - If running portable from source: `<repo>\chrome_extension`
5. Pin **DG Download Manager Integration** to the toolbar.

The extension manifest pins a fixed public `key` so the extension ID stays `eicdekmmklbcccaaocoajdckhkbpkamj`, matching `com.dgdm.host` automatically.

---

## 6. Run Tests

Run the Rust workspace test suite:

```powershell
cargo test --manifest-path rust_dgdm\Cargo.toml --workspace
```

---

## 7. Publishing a Release on GitHub

Because packaged installers exceed GitHub's 100 MB per-file Git limit when `ffmpeg.exe`, `deno.exe`, and `yt-dlp.exe` are bundled:

1. Push only the source files (`.gitignore` already excludes `*.exe`, `*.zip`, `rust_dgdm\target\`, `rust_dgdm\dist_rust\`, `rust_dgdm\bin\`, and `DGDownloadManager_Release\`).
2. On GitHub, open **Releases → Draft a new release**.
3. Create a tag (e.g., `v1.0.0`).
4. Attach `DGDownloadManager_Release\DGDownloadManager_Setup.exe` (and/or a zipped `DGDownloadManager_Release\`) as release assets (up to 2 GB each).

---

## 8. Troubleshooting

- **`Access is denied` / file locked during `build_rust.bat`:**  
  Fully close DG Download Manager (use **Exit**, not minimize to tray) before rebuilding so `DGDownloadManager.exe` and `DGDMNativeHost.exe` can be overwritten.
- **Video inspection fails or YouTube formats are missing:**  
  Ensure `yt-dlp.exe`, `deno.exe`, and `ffmpeg.exe` are placed in `rust_dgdm\bin\` before packaging, next to `DGDownloadManager.exe`, or available on `PATH`. For YouTube videos that require authentication/bot checks, trigger the download via the browser extension while signed in so active cookies are passed automatically.
- **Browser does not auto-launch DGDM:**  
  Make sure you loaded the extension from the installed `chrome_extension\` folder (not a temporary folder) and ran `DGDownloadManager.exe` at least once from its permanent location.
- **Windows SmartScreen warning on unsigned binaries:**  
  Self-built or unsigned open-source `.exe` files may trigger SmartScreen; click **More info → Run anyway** (or sign binaries with your own code-signing certificate).
