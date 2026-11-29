//! User settings, stored as JSON (`%APPDATA%\SpeedPull\settings.json` in the app).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub folder: PathBuf,
    /// Upper limit of connections per download.
    pub max_conns: usize,
    /// Downloads running at the same time.
    pub parallel: usize,
    /// Network ids the user switched off.
    pub networks_off: Vec<String>,
    /// Metered network ids the user switched on (metered ones are off unless listed here).
    pub metered_on: Vec<String>,
    /// "en" or "bn".
    pub language: String,
    pub autostart: bool,
    pub close_to_tray: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            folder: dirs::download_dir().unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join("Downloads")),
            max_conns: 32,
            parallel: 3,
            networks_off: Vec::new(),
            metered_on: Vec::new(),
            language: "en".into(),
            autostart: false,
            close_to_tray: true,
        }
    }
}

impl Settings {
    /// Missing or unreadable file gives defaults (a broken settings file must not stop the app).
    pub fn load(path: &Path) -> Settings {
        std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self).map_err(std::io::Error::other)?)
    }
}
