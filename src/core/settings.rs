//! User preferences, stored as JSON in the XDG config directory.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::paths;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ColorScheme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ViewMode {
    #[default]
    Grid,
    List,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub download_dir: PathBuf,
    pub applications_dir: PathBuf,
    pub icons_dir: PathBuf,
    pub color_scheme: ColorScheme,
    pub view_mode: ViewMode,
    pub portable_home: bool,
    pub portable_config: bool,
    pub show_prereleases: bool,
    /// Look for newer versions of the library when the app starts.
    pub check_updates: bool,
    /// Interface language code; `None` follows the system.
    pub language: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            download_dir: paths::default_download_dir(),
            applications_dir: paths::default_applications_dir(),
            icons_dir: paths::default_icons_dir(),
            color_scheme: ColorScheme::System,
            view_mode: ViewMode::Grid,
            portable_home: false,
            portable_config: false,
            show_prereleases: false,
            check_updates: true,
            language: None,
        }
    }
}

impl Settings {
    fn file() -> PathBuf {
        paths::config_dir().join("settings.json")
    }

    pub fn load() -> Self {
        std::fs::read(Self::file())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let file = Self::file();
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        let temporary = file.with_extension("json.tmp");
        std::fs::write(&temporary, json)?;
        std::fs::rename(temporary, file)
    }
}
