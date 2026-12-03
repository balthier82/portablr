//! Remembers the main window geometry between sessions.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::paths;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowState {
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            width: 1180,
            height: 780,
            maximized: false,
        }
    }
}

impl WindowState {
    const MIN_WIDTH: i32 = 360;
    const MIN_HEIGHT: i32 = 420;

    fn file() -> PathBuf {
        paths::config_dir().join("window-state.json")
    }

    /// Loads the saved geometry, falling back to defaults for missing or
    /// nonsensical values.
    pub fn load() -> Self {
        std::fs::read(Self::file())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .map(Self::sanitized)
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

    fn sanitized(self) -> Self {
        Self {
            width: self.width.max(Self::MIN_WIDTH),
            height: self.height.max(Self::MIN_HEIGHT),
            maximized: self.maximized,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiny_sizes_are_clamped() {
        let state = WindowState {
            width: 0,
            height: -5,
            maximized: true,
        }
        .sanitized();
        assert_eq!(
            (state.width, state.height, state.maximized),
            (360, 420, true)
        );
    }

    #[test]
    fn missing_fields_use_defaults() {
        let state: WindowState = serde_json::from_str(r#"{"width": 900}"#).unwrap();
        assert_eq!((state.width, state.height), (900, 780));
    }
}
