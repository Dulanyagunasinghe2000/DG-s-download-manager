use crate::config::{get_app_data_dir, DEFAULT_EXTENSION_ID, NATIVE_HOST_NAME};
use anyhow::Result;
use std::env;
use std::fs;
use std::path::PathBuf;

const REGISTRY_PATHS: &[&str] = &[
    r"Software\Google\Chrome\NativeMessagingHosts\com.dgdm.host",
    r"Software\Microsoft\Edge\NativeMessagingHosts\com.dgdm.host",
    r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.dgdm.host",
    r"Software\Chromium\NativeMessagingHosts\com.dgdm.host",
];

pub fn resolve_native_host_executable() -> PathBuf {
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            for cand in [
                dir.join("DGDMNativeHost.exe"),
                dir.join("DGDMNativeHost").join("DGDMNativeHost.exe"),
            ] {
                if cand.is_file() {
                    return cand;
                }
            }
        }
    }
    if let Ok(cwd) = env::current_dir() {
        for cand in [
            cwd.join("target").join("release").join("DGDMNativeHost.exe"),
            cwd.join("target").join("debug").join("DGDMNativeHost.exe"),
            cwd.join("DGDMNativeHost.exe"),
        ] {
            if cand.is_file() {
                return cand;
            }
        }
    }
    PathBuf::from("DGDMNativeHost.exe")
}

pub fn register_native_messaging_host(extra_extension_id: &str) -> Result<PathBuf> {
    let data_dir = get_app_data_dir();
    let host_path = resolve_native_host_executable();

    let mut origins = vec![format!("chrome-extension://{DEFAULT_EXTENSION_ID}/")];
    let extra = extra_extension_id.trim().to_lowercase();
    if !extra.is_empty() && extra != DEFAULT_EXTENSION_ID {
        origins.push(format!("chrome-extension://{extra}/"));
    }

    let manifest = serde_json::json!({
        "name": NATIVE_HOST_NAME,
        "description": "DG Download Manager Auto-Launch Native Messaging Host",
        "path": host_path.to_string_lossy(),
        "type": "stdio",
        "allowed_origins": origins,
    });
    let manifest_text = serde_json::to_string_pretty(&manifest)?;
    let manifest_path = data_dir.join(format!("{NATIVE_HOST_NAME}.json"));

    let existing = fs::read_to_string(&manifest_path).unwrap_or_default();
    if existing != manifest_text {
        fs::write(&manifest_path, &manifest_text)?;
    }

    #[cfg(windows)]
    {
        use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
        use winreg::RegKey;

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let target_val = manifest_path.to_string_lossy().to_string();
        for subkey in REGISTRY_PATHS {
            let already_set = hkcu
                .open_subkey_with_flags(subkey, KEY_READ)
                .ok()
                .and_then(|k| k.get_value::<String, _>("").ok())
                .map(|v| v == target_val)
                .unwrap_or(false);
            if !already_set {
                let (key, _) = hkcu.create_subkey_with_flags(subkey, KEY_SET_VALUE)?;
                key.set_value("", &target_val)?;
            }
        }
    }

    Ok(manifest_path)
}
