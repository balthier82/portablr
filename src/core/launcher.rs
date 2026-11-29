//! Starting AppImages (Strategy pattern).
//!
//! Inside a Flatpak sandbox programs must be started on the host through
//! `flatpak-spawn`; everywhere else they are started directly. Either way the
//! child gets a clean environment: when Portablr itself runs as an AppImage,
//! variables such as `LD_LIBRARY_PATH` point into our own bundle and would
//! break the launched program.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::download::set_executable;
use super::error::Result;

pub trait LaunchStrategy {
    fn command(&self, program: &Path) -> Command;
}

struct DirectLaunch;

impl LaunchStrategy for DirectLaunch {
    fn command(&self, program: &Path) -> Command {
        Command::new(program)
    }
}

struct FlatpakHostLaunch;

impl LaunchStrategy for FlatpakHostLaunch {
    fn command(&self, program: &Path) -> Command {
        let mut command = Command::new("flatpak-spawn");
        command.arg("--host").arg(program);
        command
    }
}

pub fn strategy() -> Box<dyn LaunchStrategy> {
    if Path::new("/.flatpak-info").exists() {
        Box::new(FlatpakHostLaunch)
    } else {
        Box::new(DirectLaunch)
    }
}

/// Options that change how an AppImage is started.
#[derive(Debug, Clone, Copy, Default)]
pub struct LaunchOptions {
    /// Use `<file>.home` next to the AppImage as `$HOME`.
    pub portable_home: bool,
    /// Use `<file>.config` next to the AppImage as `$XDG_CONFIG_HOME`.
    pub portable_config: bool,
}

/// The `<file>.home` / `<file>.config` folders the AppImage runtime honours.
pub fn portable_dir(appimage: &Path, suffix: &str) -> PathBuf {
    let mut name = appimage.file_name().map(OsString::from).unwrap_or_default();
    name.push(suffix);
    appimage.with_file_name(name)
}

pub fn launch(appimage: &Path, options: LaunchOptions) -> Result<()> {
    set_executable(appimage)?;
    // The AppImage runtime switches to these folders by itself when they
    // exist, which is exactly what `--appimage-portable-*` would create.
    if options.portable_home {
        std::fs::create_dir_all(portable_dir(appimage, ".home"))?;
    }
    if options.portable_config {
        std::fs::create_dir_all(portable_dir(appimage, ".config"))?;
    }
    let mut command = strategy().command(appimage);
    if let Some(dir) = appimage.parent() {
        command.current_dir(dir);
    }
    sanitize_environment(&mut command);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn()?;
    // Reap the child when it exits so it never lingers as a zombie.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Removes everything our own AppImage bundle put in the environment.
pub fn sanitize_environment(command: &mut Command) {
    const BUNDLE_VARIABLES: &[&str] = &[
        "APPDIR",
        "APPIMAGE",
        "ARGV0",
        "OWD",
        "LD_LIBRARY_PATH",
        "LD_PRELOAD",
        "GDK_PIXBUF_MODULE_FILE",
        "GDK_PIXBUF_MODULEDIR",
        "GTK_PATH",
        "GTK_EXE_PREFIX",
        "GTK_DATA_PREFIX",
        "GTK_IM_MODULE_FILE",
        "GIO_MODULE_DIR",
        "GSETTINGS_SCHEMA_DIR",
        "GI_TYPELIB_PATH",
        "PYTHONHOME",
        "PYTHONPATH",
    ];
    let Some(appdir) = std::env::var_os("APPDIR") else {
        return;
    };
    let appdir = PathBuf::from(appdir);
    for variable in BUNDLE_VARIABLES {
        command.env_remove(variable);
    }
    for list in ["PATH", "XDG_DATA_DIRS", "XDG_CONFIG_DIRS"] {
        if let Some(value) = std::env::var_os(list) {
            let kept: Vec<PathBuf> = std::env::split_paths(&value)
                .filter(|p| !p.starts_with(&appdir))
                .collect();
            if kept.is_empty() {
                command.env_remove(list);
            } else if let Ok(joined) = std::env::join_paths(kept) {
                command.env(list, joined);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_dirs_sit_next_to_the_file() {
        let dir = portable_dir(Path::new("/a/App.AppImage"), ".home");
        assert_eq!(dir, PathBuf::from("/a/App.AppImage.home"));
    }
}
