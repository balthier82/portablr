//! The AppImages present in the download folder.

use std::path::{Path, PathBuf};

use super::integration::Registry;

#[derive(Debug, Clone)]
pub struct InstalledApp {
    pub path: PathBuf,
    pub display_name: String,
    pub size: u64,
    pub integrated: bool,
    pub icon: Option<PathBuf>,
}

impl InstalledApp {
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    pub fn matches(&self, query: &str) -> bool {
        let haystack = self.file_name().to_lowercase();
        query
            .split_whitespace()
            .all(|w| haystack.contains(&w.to_lowercase()))
    }
}

pub fn is_appimage(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("appimage"))
        && path.is_file()
}

/// Turns `My_App-1.2.3-x86_64.AppImage` into `My App 1.2.3`.
pub fn display_name(path: &Path) -> String {
    const ARCH_MARKERS: [&str; 8] = [
        "x86_64", "x86-64", "amd64", "aarch64", "arm64", "armhf", "i686", "i386",
    ];
    let mut stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    for marker in ARCH_MARKERS {
        while let Some(at) = stem.to_ascii_lowercase().find(marker) {
            stem.replace_range(at..at + marker.len(), " ");
        }
    }
    let name = stem
        .replace(['_', '-'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if name.is_empty() {
        "AppImage".to_owned()
    } else {
        name
    }
}

/// Lists the AppImages of `dir`, sorted by name.
pub fn scan(dir: &Path, registry: &Registry) -> Vec<InstalledApp> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut apps: Vec<InstalledApp> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| is_appimage(p))
        .map(|path| {
            let metadata = std::fs::metadata(&path).ok();
            let record = registry.find(&path);
            InstalledApp {
                display_name: record
                    .and_then(|r| r.name.clone())
                    .unwrap_or_else(|| display_name(&path)),
                size: metadata.map(|m| m.len()).unwrap_or_default(),
                integrated: record.is_some(),
                icon: record.and_then(|r| r.icon.clone()).filter(|i| i.exists()),
                path,
            }
        })
        .collect();
    apps.sort_by_cached_key(|a| a.display_name.to_lowercase());
    apps
}

/// Formats a byte count the way GNOME does (decimal units).
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "kB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} {}", UNITS[0]);
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_sizes() {
        assert_eq!(
            display_name(Path::new("/x/My_App-1.2-x86_64.AppImage")),
            "My App 1.2"
        );
        assert_eq!(display_name(Path::new("/x/Tool-ARM64.AppImage")), "Tool");
        assert_eq!(format_size(512), "512 bytes");
        assert_eq!(format_size(1_500_000), "1.5 MB");
    }
}
