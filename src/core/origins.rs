//! Remembers which release every downloaded AppImage came from, so updates
//! can be found even for AppImages without embedded update information.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::arch::Arch;
use super::error::Result;
use super::paths;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Origin {
    /// Where the AppImage is stored; empty until the download completes.
    #[serde(default)]
    pub appimage: PathBuf,
    /// The project link the releases were listed from.
    pub source_url: String,
    pub tag: String,
    pub asset_name: String,
    #[serde(default)]
    pub prerelease: bool,
}

impl Origin {
    pub fn arch(&self) -> Arch {
        Arch::from_file_name(&self.asset_name)
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Origins {
    #[serde(default)]
    records: Vec<Origin>,
}

impl Origins {
    fn file() -> PathBuf {
        paths::state_dir().join("origins.json")
    }

    pub fn load() -> Self {
        fs::read(Self::file())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn save(&self) -> Result<()> {
        let file = Self::file();
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        let temporary = file.with_extension("json.tmp");
        fs::write(&temporary, serde_json::to_vec_pretty(self)?)?;
        fs::rename(temporary, file)?;
        Ok(())
    }

    pub fn find(&self, appimage: &Path) -> Option<&Origin> {
        self.records.iter().find(|r| r.appimage == appimage)
    }

    /// Stores where `origin.appimage` came from, replacing older knowledge.
    pub fn record(origin: Origin) -> Result<()> {
        let mut origins = Self::load();
        origins
            .records
            .retain(|r| r.appimage != origin.appimage && r.appimage.exists());
        origins.records.push(origin);
        origins.save()
    }

    /// Follows an AppImage that was replaced by a newer file.
    pub fn moved(old: &Path, new: &Path, tag: Option<&str>, asset_name: &str) -> Result<()> {
        let mut origins = Self::load();
        let Some(mut origin) = origins.find(old).cloned() else {
            return Ok(());
        };
        origins
            .records
            .retain(|r| r.appimage != old && r.appimage != new);
        origin.appimage = new.to_owned();
        origin.asset_name = asset_name.to_owned();
        if let Some(tag) = tag {
            origin.tag = tag.to_owned();
        }
        origins.records.push(origin);
        origins.save()
    }
}
