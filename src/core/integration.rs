//! Desktop integration: adds an AppImage to the application menu and removes
//! it again.
//!
//! Integrating extracts only the `.desktop` file and the icon from the
//! AppImage (`--appimage-extract <pattern>`), rewrites the desktop file so it
//! points at the AppImage, and records what was installed in a small JSON
//! registry so that removal never has to guess.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};

use super::desktop_entry::DesktopEntryBuilder;
use super::download::set_executable;
use super::error::{Error, Result};
use super::{hash, launcher, paths};

// ---------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IntegrationRecord {
    pub appimage: PathBuf,
    pub desktop_file: PathBuf,
    pub icon: Option<PathBuf>,
    /// The `Name=` of the desktop entry.
    #[serde(default)]
    pub name: Option<String>,
    pub integrated_at: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Registry {
    #[serde(default)]
    records: Vec<IntegrationRecord>,
}

impl Registry {
    fn file() -> PathBuf {
        paths::state_dir().join("integrations.json")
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
        fs::write(&file, serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }

    pub fn find(&self, appimage: &Path) -> Option<&IntegrationRecord> {
        self.records.iter().find(|r| r.appimage == appimage)
    }

    /// Forgets AppImages that were deleted or moved outside Portablr and
    /// removes the menu entries they left behind.
    pub fn prune(&mut self) -> Result<bool> {
        let (gone, kept): (Vec<_>, Vec<_>) =
            self.records.drain(..).partition(|r| !r.appimage.exists());
        self.records = kept;
        for record in &gone {
            remove_files(record);
        }
        if !gone.is_empty() {
            self.save()?;
        }
        Ok(!gone.is_empty())
    }
}

// ---------------------------------------------------------------------------
// Icon lookup (Chain of Responsibility)
// ---------------------------------------------------------------------------

/// Everything an icon handler may look at.
pub struct IconContext<'a> {
    pub appimage: &'a Path,
    pub root: &'a Path,
    pub icon_name: Option<&'a str>,
}

pub struct FoundIcon {
    pub path: PathBuf,
    pub extension: String,
    /// Icon theme size folder, e.g. `256x256` or `scalable`.
    pub size: String,
}

/// One link of the chain: either handles the request or passes it on.
pub trait IconHandler {
    fn next(&self) -> Option<&dyn IconHandler>;
    fn try_handle(&self, context: &IconContext) -> Option<FoundIcon>;

    fn handle(&self, context: &IconContext) -> Option<FoundIcon> {
        self.try_handle(context)
            .or_else(|| self.next().and_then(|n| n.handle(context)))
    }
}

/// Looks in the hicolor theme shipped by the AppImage, preferring vectors
/// and then the largest bitmap.
struct ThemeIconHandler {
    next: Option<Box<dyn IconHandler>>,
}

impl IconHandler for ThemeIconHandler {
    fn next(&self) -> Option<&dyn IconHandler> {
        self.next.as_deref()
    }

    fn try_handle(&self, context: &IconContext) -> Option<FoundIcon> {
        let name = context.icon_name?;
        extract(
            context.appimage,
            context.root,
            &format!("usr/share/icons/*/{name}.*"),
        );
        let theme = context.root.join("usr/share/icons/hicolor");
        let mut best: Option<(u32, PathBuf)> = None;
        for size_dir in fs::read_dir(&theme).ok()?.flatten() {
            let label = size_dir.file_name().to_string_lossy().into_owned();
            let rank = if label == "scalable" {
                u32::MAX
            } else {
                label
                    .split('x')
                    .next()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0)
            };
            for extension in ["svg", "png"] {
                let candidate = size_dir
                    .path()
                    .join("apps")
                    .join(format!("{name}.{extension}"));
                if inside(context.root, &candidate) && best.as_ref().is_none_or(|(r, _)| rank > *r)
                {
                    best = Some((rank, candidate));
                }
            }
        }
        best.and_then(|(_, path)| found(path))
    }
}

/// Looks for `<Icon>.png` / `<Icon>.svg` at the top of the AppDir.
struct RootIconHandler {
    next: Option<Box<dyn IconHandler>>,
}

impl IconHandler for RootIconHandler {
    fn next(&self) -> Option<&dyn IconHandler> {
        self.next.as_deref()
    }

    fn try_handle(&self, context: &IconContext) -> Option<FoundIcon> {
        let name = context.icon_name?;
        ["svg", "png"].into_iter().find_map(|extension| {
            let file = format!("{name}.{extension}");
            extract(context.appimage, context.root, &file);
            let candidate = context.root.join(&file);
            inside(context.root, &candidate)
                .then(|| found(candidate))
                .flatten()
        })
    }
}

/// Last resort: the `.DirIcon` every AppImage is supposed to carry.
struct DirIconHandler;

impl IconHandler for DirIconHandler {
    fn next(&self) -> Option<&dyn IconHandler> {
        None
    }

    fn try_handle(&self, context: &IconContext) -> Option<FoundIcon> {
        extract(context.appimage, context.root, ".DirIcon");
        let link = context.root.join(".DirIcon");
        // Usually a symlink: extract its target too.
        if let Ok(target) = fs::read_link(&link) {
            if target.is_relative() {
                extract(context.appimage, context.root, &target.to_string_lossy());
            }
        }
        if !inside(context.root, &link) {
            return None;
        }
        found(link)
    }
}

fn icon_chain() -> Box<dyn IconHandler> {
    Box::new(ThemeIconHandler {
        next: Some(Box::new(RootIconHandler {
            next: Some(Box::new(DirIconHandler)),
        })),
    })
}

/// Whether `path` resolves to a regular file inside `root` (symlinks in an
/// AppImage must not point at files of the host system).
fn inside(root: &Path, path: &Path) -> bool {
    match (fs::canonicalize(root), fs::canonicalize(path)) {
        (Ok(root), Ok(real)) => real.starts_with(root) && real.is_file(),
        _ => false,
    }
}

fn found(path: PathBuf) -> Option<FoundIcon> {
    let mut header = [0u8; 32];
    let read = fs::File::open(&path)
        .and_then(|mut f| f.read(&mut header))
        .ok()?;
    let header = &header[..read];
    if header.starts_with(b"\x89PNG\r\n\x1a\n") && header.len() >= 24 {
        let width = u32::from_be_bytes([header[16], header[17], header[18], header[19]]);
        Some(FoundIcon {
            path,
            extension: "png".into(),
            size: theme_size(width),
        })
    } else if header.windows(4).any(|w| w == b"<svg" || w == b"<?xm") {
        Some(FoundIcon {
            path,
            extension: "svg".into(),
            size: "scalable".into(),
        })
    } else {
        None
    }
}

/// Icon themes only look in the folders listed in their index file.
fn theme_size(width: u32) -> String {
    const SIZES: [u32; 13] = [16, 22, 24, 32, 36, 48, 64, 72, 96, 128, 192, 256, 512];
    let size = SIZES.into_iter().find(|s| *s >= width).unwrap_or(512);
    format!("{size}x{size}")
}

// ---------------------------------------------------------------------------
// Extraction
// ---------------------------------------------------------------------------

/// AppImage type, read from the magic bytes at offset 8.
fn appimage_type(path: &Path) -> Option<u8> {
    let mut header = [0u8; 11];
    fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut header))
        .ok()?;
    (header[8] == b'A' && header[9] == b'I').then_some(header[10])
}

/// Runs `<appimage> --appimage-extract <pattern>` inside `root`'s parent.
/// The process is killed if it does not finish in time.
/// Packaging tools often place only symlinks at the top of the AppDir (for
/// example `App.desktop -> usr/share/applications/App.desktop`). Extracting
/// by pattern copies the link but not its target, so fetch the targets too.
fn extract_link_targets(appimage: &Path, root: &Path, extension: &str) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != extension) {
            continue;
        }
        if let Ok(target) = fs::read_link(&path) {
            if target.is_relative() {
                extract(appimage, root, &target.to_string_lossy());
            }
        }
    }
}

fn extract(appimage: &Path, root: &Path, pattern: &str) -> bool {
    let Some(work_dir) = root.parent() else {
        return false;
    };
    let mut command = Command::new(appimage);
    command
        .arg("--appimage-extract")
        .arg(pattern)
        .current_dir(work_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    launcher::sanitize_environment(&mut command);
    let Ok(mut child) = command.spawn() else {
        return false;
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Public operations
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Targets {
    pub applications_dir: PathBuf,
    pub icons_dir: PathBuf,
}

/// Stable identifier derived from the AppImage path.
fn identifier(appimage: &Path) -> String {
    let stem: String = appimage
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let stem = stem.trim_matches('-');
    let short: String = hash::short_hex(appimage.to_string_lossy().as_bytes())
        .chars()
        .take(8)
        .collect();
    format!(
        "portablr-{}-{short}",
        if stem.is_empty() { "app" } else { stem }
    )
}

/// Adds the AppImage to the application menu. Blocking: run it off the UI thread.
pub fn integrate(appimage: &Path, targets: &Targets) -> Result<IntegrationRecord> {
    let appimage = fs::canonicalize(appimage)?;
    match appimage_type(&appimage) {
        Some(2) => {}
        Some(1) => return Err(Error::msg("legacy type 1 AppImages cannot be integrated")),
        _ => return Err(Error::msg("this file is not a valid AppImage")),
    }
    set_executable(&appimage)?;
    let mut registry = Registry::load();
    if let Some(existing) = registry.find(&appimage) {
        return Ok(existing.clone());
    }

    let work = tempfile::Builder::new().prefix("portablr-").tempdir()?;
    let root = work.path().join("squashfs-root");
    extract(&appimage, &root, "*.desktop");
    extract_link_targets(&appimage, &root, "desktop");
    let desktop_source = find_desktop_file(&root)
        .ok_or_else(|| Error::msg("the AppImage does not contain a desktop file"))?;
    let source = fs::read_to_string(&desktop_source)?;
    let icon_name = DesktopEntryBuilder::declared_icon(&source);
    let name = DesktopEntryBuilder::declared_name(&source);

    let id = identifier(&appimage);
    let context = IconContext {
        appimage: &appimage,
        root: &root,
        icon_name: icon_name.as_deref(),
    };
    let icon = match icon_chain().handle(&context) {
        Some(found) => {
            let dir = targets
                .icons_dir
                .join("hicolor")
                .join(&found.size)
                .join("apps");
            fs::create_dir_all(&dir)?;
            let target = dir.join(format!("{id}.{}", found.extension));
            fs::copy(&found.path, &target)?;
            Some(target)
        }
        None => None,
    };

    let mut builder = DesktopEntryBuilder::new(source)
        .exec_program(&appimage)
        .key("X-Portablr-AppImage", appimage.to_string_lossy());
    if let Some(icon) = &icon {
        builder = builder.icon(icon.to_string_lossy());
    }
    fs::create_dir_all(&targets.applications_dir)?;
    let desktop_file = targets.applications_dir.join(format!("{id}.desktop"));
    fs::write(&desktop_file, builder.build())?;

    let record = IntegrationRecord {
        appimage,
        desktop_file,
        icon,
        name,
        integrated_at: SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or_default(),
    };
    registry.records.push(record.clone());
    registry.save()?;
    refresh_desktop_database(&targets.applications_dir);
    Ok(record)
}

/// Removes the AppImage from the application menu.
pub fn disintegrate(appimage: &Path) -> Result<()> {
    let mut registry = Registry::load();
    let Some(position) = registry.records.iter().position(|r| r.appimage == appimage) else {
        return Ok(());
    };
    let record = registry.records.remove(position);
    remove_files(&record);
    registry.save()?;
    if let Some(dir) = record.desktop_file.parent() {
        refresh_desktop_database(dir);
    }
    Ok(())
}

/// Deletes the AppImage, after removing it from the menu.
pub fn delete(appimage: &Path) -> Result<()> {
    disintegrate(appimage)?;
    fs::remove_file(appimage)?;
    Ok(())
}

fn remove_files(record: &IntegrationRecord) {
    let _ = fs::remove_file(&record.desktop_file);
    if let Some(icon) = &record.icon {
        let _ = fs::remove_file(icon);
    }
}

/// Prefers the desktop file at the top of the AppDir.
fn find_desktop_file(root: &Path) -> Option<PathBuf> {
    let top = fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "desktop") && inside(root, p));
    top.or_else(|| {
        let nested = root.join("usr/share/applications");
        fs::read_dir(nested)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|e| e == "desktop") && inside(root, p))
    })
}

fn refresh_desktop_database(dir: &Path) {
    let _ = Command::new("update-desktop-database")
        .arg(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_are_stable_and_safe() {
        let id = identifier(Path::new("/home/u/Applications/My App_1.0.AppImage"));
        assert!(id.starts_with("portablr-my-app-1-0-"));
        assert_eq!(
            id,
            identifier(Path::new("/home/u/Applications/My App_1.0.AppImage"))
        );
    }

    #[test]
    fn rounds_icon_sizes_to_theme_folders() {
        assert_eq!(theme_size(100), "128x128");
        assert_eq!(theme_size(256), "256x256");
        assert_eq!(theme_size(1024), "512x512");
    }
}
