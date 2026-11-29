//! Streams a file to disk, reporting progress and honouring cancellation.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tokio::io::AsyncWriteExt;

use super::error::{Error, Result};
use super::runtime;

/// The lifecycle of a download (State pattern, expressed as an enum: every
/// state carries exactly the data that is meaningful in it).
#[derive(Debug, Clone, PartialEq)]
pub enum DownloadState {
    Queued,
    Running { received: u64, total: Option<u64> },
    Completed { path: PathBuf },
    Failed { reason: String },
    Cancelled,
}

impl DownloadState {
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Queued | Self::Running { .. })
    }

    pub fn fraction(&self) -> Option<f64> {
        match self {
            Self::Running {
                received,
                total: Some(total),
            } if *total > 0 => Some(*received as f64 / *total as f64),
            Self::Completed { .. } => Some(1.0),
            _ => None,
        }
    }
}

/// Makes a file name safe to create inside the download directory.
pub fn safe_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_start_matches('.').to_owned();
    if cleaned.is_empty() {
        "download.AppImage".to_owned()
    } else {
        cleaned
    }
}

/// Downloads `url` to `dir/file_name`. The data goes to a hidden `.part` file
/// first, so a half-written AppImage never shows up in the library.
pub async fn fetch_to_file(
    url: &str,
    dir: &Path,
    file_name: &str,
    cancel: Arc<AtomicBool>,
    mut progress: impl FnMut(u64, Option<u64>) + Send,
) -> Result<PathBuf> {
    tokio::fs::create_dir_all(dir).await?;
    let file_name = safe_file_name(file_name);
    let target = dir.join(&file_name);
    let partial = dir.join(format!(".{file_name}.part"));

    let result = async {
        let mut response = runtime::http()?.get(url).send().await?;
        if !response.status().is_success() {
            return Err(Error::Http(response.status().as_u16()));
        }
        let total = response.content_length();
        let mut file = tokio::fs::File::create(&partial).await?;
        let mut received = 0u64;
        let mut last_report = Instant::now() - Duration::from_secs(1);
        progress(0, total);
        while let Some(chunk) = response.chunk().await? {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            file.write_all(&chunk).await?;
            received += chunk.len() as u64;
            if last_report.elapsed() >= Duration::from_millis(120) {
                progress(received, total);
                last_report = Instant::now();
            }
        }
        file.flush().await?;
        file.sync_all().await?;
        progress(received, total.or(Some(received)));
        Ok(())
    }
    .await;

    if let Err(error) = result {
        let _ = tokio::fs::remove_file(&partial).await;
        return Err(error);
    }
    tokio::fs::rename(&partial, &target).await?;
    set_executable(&target)?;
    Ok(target)
}

pub fn set_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_mode(permissions.mode() | 0o111);
    std::fs::set_permissions(path, permissions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitises_names() {
        assert_eq!(safe_file_name("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(safe_file_name("App.AppImage"), "App.AppImage");
        assert_eq!(safe_file_name("..."), "download.AppImage");
    }
}
