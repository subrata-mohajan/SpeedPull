//! Registers the native messaging host for the current user (HKCU, no admin) in Chrome, Edge, Brave and Firefox.

pub const HOST_NAME: &str = "io.github.subratamohajan.speedpull";
pub const CHROMIUM_IDS: [&str; 1] = ["gjgikeaencpcbahdaemmeagemkkepfih"];
pub const FIREFOX_ID: &str = "speedpull@subratamohajan.github.io";

use std::io;
use std::path::Path;

use serde_json::json;

/// Host manifests: Chromium browsers want `allowed_origins`, Firefox wants `allowed_extensions`.
pub fn host_manifests(host_exe: &Path, chromium_ids: &[&str], firefox_id: &str) -> (String, String) {
    let path = host_exe.to_string_lossy();
    let base = |key: &str, list: Vec<String>| {
        json!({ "name": HOST_NAME, "description": "SpeedPull download hand-off", "path": path, "type": "stdio", key: list })
    };
    let chromium = base("allowed_origins", chromium_ids.iter().map(|id| format!("chrome-extension://{id}/")).collect());
    let firefox = base("allowed_extensions", vec![firefox_id.to_string()]);
    (serde_json::to_string_pretty(&chromium).unwrap(), serde_json::to_string_pretty(&firefox).unwrap())
}

/// (HKCU key under which the host is registered, is_firefox).
/// Brave may also read Chrome's key; writing its own is harmless.
pub fn registry_keys() -> Vec<(&'static str, bool)> {
    vec![
        (r"Software\Google\Chrome\NativeMessagingHosts", false),
        (r"Software\Microsoft\Edge\NativeMessagingHosts", false),
        (r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts", false),
        (r"Software\Mozilla\NativeMessagingHosts", true),
    ]
}

/// Writes both manifests into `dir` and points every browser's HKCU key at them. Safe to run on every start.
pub fn register_all(dir: &Path, host_exe: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let (chromium, firefox) = host_manifests(host_exe, &CHROMIUM_IDS, FIREFOX_ID);
    let chromium_path = dir.join("chromium.json");
    let firefox_path = dir.join("firefox.json");
    std::fs::write(&chromium_path, chromium)?;
    std::fs::write(&firefox_path, firefox)?;
    let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    for (key, is_firefox) in registry_keys() {
        let (k, _) = hkcu.create_subkey(format!(r"{key}\{HOST_NAME}"))?;
        let manifest = if is_firefox { &firefox_path } else { &chromium_path };
        k.set_value("", &manifest.to_string_lossy().to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifests_list_ids_and_path() {
        let exe = Path::new(r"C:\Program Files\SpeedPull\speedpull-host.exe");
        let (chromium, firefox) = host_manifests(exe, &CHROMIUM_IDS, FIREFOX_ID);
        let c: serde_json::Value = serde_json::from_str(&chromium).unwrap();
        let f: serde_json::Value = serde_json::from_str(&firefox).unwrap();
        assert_eq!(c["name"], HOST_NAME);
        assert_eq!(c["type"], "stdio");
        assert_eq!(c["path"], r"C:\Program Files\SpeedPull\speedpull-host.exe");
        assert_eq!(c["allowed_origins"][0], "chrome-extension://gjgikeaencpcbahdaemmeagemkkepfih/");
        assert!(c.get("allowed_extensions").is_none());
        assert_eq!(f["allowed_extensions"][0], FIREFOX_ID);
        assert!(f.get("allowed_origins").is_none());
        assert_eq!(f["path"], c["path"]);
    }

    #[test]
    fn registry_keys_for_every_browser() {
        let keys = registry_keys();
        let ch: Vec<&str> = keys.iter().filter(|(_, ff)| !ff).map(|(k, _)| *k).collect();
        assert!(ch.contains(&r"Software\Google\Chrome\NativeMessagingHosts"));
        assert!(ch.contains(&r"Software\Microsoft\Edge\NativeMessagingHosts"));
        assert!(ch.contains(&r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts"));
        assert!(keys.contains(&(r"Software\Mozilla\NativeMessagingHosts", true)));
    }
}
