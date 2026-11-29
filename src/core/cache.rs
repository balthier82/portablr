//! Disk cache for remote images (Proxy pattern): the UI asks for a URL and
//! gets bytes, without knowing whether they came from disk or the network.

use std::path::PathBuf;

use super::error::{Error, Result};
use super::{hash, paths, runtime};

fn cache_file(url: &str) -> PathBuf {
    paths::cache_dir()
        .join("images")
        .join(hash::short_hex(url.as_bytes()))
}

pub async fn image_bytes(url: &str) -> Result<Vec<u8>> {
    let file = cache_file(url);
    if let Ok(bytes) = tokio::fs::read(&file).await {
        if !bytes.is_empty() {
            return Ok(bytes);
        }
    }
    let response = runtime::http()?.get(url).send().await?;
    if !response.status().is_success() {
        return Err(Error::Http(response.status().as_u16()));
    }
    let bytes = response.bytes().await?.to_vec();
    if let Some(parent) = file.parent() {
        let _ = tokio::fs::create_dir_all(parent).await;
    }
    let _ = tokio::fs::write(&file, &bytes).await;
    Ok(bytes)
}

/// Removes the whole cache directory (catalog and images).
pub fn clear() -> std::io::Result<()> {
    match std::fs::remove_dir_all(paths::cache_dir()) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}
