//! XDG base directories, resolved without any toolkit dependency.

use std::env;
use std::path::PathBuf;

pub fn home() -> PathBuf {
    env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn xdg(variable: &str, fallback: &str) -> PathBuf {
    env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home().join(fallback))
}

pub fn data_home() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share")
}

pub fn config_dir() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("portablr")
}

pub fn cache_dir() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache").join("portablr")
}

pub fn state_dir() -> PathBuf {
    data_home().join("portablr")
}

pub fn default_download_dir() -> PathBuf {
    home().join("Applications")
}

pub fn default_applications_dir() -> PathBuf {
    data_home().join("applications")
}

pub fn default_icons_dir() -> PathBuf {
    data_home().join("icons")
}
