//! Finding and installing newer versions of downloaded AppImages.
//!
//! Two strategies are tried in order:
//! 1. the update information embedded in the AppImage, compared through the
//!    SHA-1 published in the zsync control file (this also enables delta
//!    updates);
//! 2. the release the file was downloaded from with Portablr, compared by
//!    tag against the newest release of the same project.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use super::arch::Arch;
use super::download::{self, safe_file_name};
use super::error::{Error, Result};
use super::integration::{self, Registry, Targets};
use super::launcher::portable_dir;
use super::origins::{Origin, Origins};
use super::releases::{self, Asset};
use super::update_info::{UpdateInfo, glob_match};
use super::zsync;

#[derive(Debug, Clone, PartialEq)]
pub struct UpdatePlan {
    /// What to show the user: a version tag or the new file name.
    pub version: String,
    /// The release tag, when known.
    pub tag: Option<String>,
    /// Name of the new file.
    pub file_name: String,
    /// Full download of the new file.
    pub url: String,
    /// zsync control file for a delta update, when published.
    pub zsync: Option<String>,
}

/// Looks for a newer version of `appimage`. `Ok(None)` means it is current
/// or there is no way to know.
pub async fn check(
    appimage: PathBuf,
    origin: Option<Origin>,
    prereleases: bool,
) -> Result<Option<UpdatePlan>> {
    let path = appimage.clone();
    let info = tokio::task::spawn_blocking(move || UpdateInfo::read(&path))
        .await
        .map_err(|e| Error::msg(e.to_string()))?;
    let embedded = match info {
        Some(info) => Some(check_embedded(&appimage, info).await),
        None => None,
    };
    match (embedded, origin) {
        (Some(Ok(plan)), _) => Ok(plan),
        (Some(Err(error)), None) => Err(error),
        (_, Some(origin)) => check_origin(&origin, prereleases).await,
        (None, None) => Ok(None),
    }
}

async fn check_embedded(appimage: &Path, info: UpdateInfo) -> Result<Option<UpdatePlan>> {
    let (control_url, tag) = match info {
        UpdateInfo::Zsync { url } => (url, None),
        UpdateInfo::GitHubZsync {
            owner,
            repo,
            tag,
            pattern,
        } => {
            let (tag, files) = releases::github_release(&owner, &repo, &tag).await?;
            let url = files
                .into_iter()
                .find(|(name, _)| glob_match(&pattern, name))
                .map(|(_, url)| url)
                .ok_or_else(|| Error::msg("the latest release has no matching update file"))?;
            (url, Some(tag))
        }
    };
    let header = zsync::fetch_header(&control_url).await?;
    if header.sha1 == local_sha1(appimage).await? {
        return Ok(None);
    }
    let file_name = header.filename.clone().unwrap_or_else(|| {
        header
            .url
            .rsplit('/')
            .next()
            .map(safe_file_name)
            .unwrap_or_else(|| file_name_of(appimage))
    });
    // Rolling tags such as `continuous` say nothing: show the file name.
    let version = match &tag {
        Some(tag) if tag.chars().any(|c| c.is_ascii_digit()) => tag.clone(),
        _ => file_name.clone(),
    };
    Ok(Some(UpdatePlan {
        version,
        tag,
        file_name,
        url: header.url,
        zsync: Some(control_url),
    }))
}

async fn check_origin(origin: &Origin, prereleases: bool) -> Result<Option<UpdatePlan>> {
    let source = releases::source_for_url(&origin.source_url)
        .ok_or_else(|| Error::msg("the project is no longer on a supported forge"))?;
    let releases = source.releases().await?;
    let allow_pre = prereleases || origin.prerelease;
    let Some(newest) = releases.iter().find(|r| allow_pre || !r.prerelease) else {
        return Ok(None);
    };
    if newest.tag == origin.tag {
        return Ok(None);
    }
    let Some(asset) = matching_asset(&newest.assets, origin) else {
        return Ok(None);
    };
    let file_name = safe_file_name(&asset.name);
    Ok(Some(UpdatePlan {
        version: newest.tag.clone(),
        tag: Some(newest.tag.clone()),
        file_name,
        url: asset.url.clone(),
        zsync: None,
    }))
}

/// The digits of a file name hide the version; what is left identifies the
/// flavour (architecture, packaging variant).
fn shape(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        let c = if c.is_ascii_digit() { '#' } else { c };
        if !(c == '#' && out.ends_with('#')) {
            out.push(c);
        }
    }
    out
}

/// The asset of a new release that corresponds to the downloaded one.
fn matching_asset<'a>(assets: &'a [Asset], origin: &Origin) -> Option<&'a Asset> {
    let arch = origin.arch();
    let same_arch: Vec<&Asset> = assets
        .iter()
        .filter(|a| {
            a.arch == arch
                || (arch == Arch::Unknown && a.arch.matches_host())
                || (a.arch == Arch::Unknown && arch.matches_host())
        })
        .collect();
    let wanted = shape(&origin.asset_name);
    same_arch
        .iter()
        .find(|a| shape(&a.name) == wanted)
        .or_else(|| same_arch.first())
        .copied()
}

fn file_name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// SHA-1 of a local file, remembered while the file stays unchanged.
async fn local_sha1(path: &Path) -> Result<String> {
    type Key = (PathBuf, u64, Option<SystemTime>);
    static CACHE: OnceLock<Mutex<HashMap<Key, String>>> = OnceLock::new();
    let metadata = tokio::fs::metadata(path).await?;
    let key: Key = (path.to_owned(), metadata.len(), metadata.modified().ok());
    let cache = CACHE.get_or_init(Mutex::default);
    if let Some(hash) = cache.lock().ok().and_then(|c| c.get(&key).cloned()) {
        return Ok(hash);
    }
    let file = path.to_owned();
    let hash = tokio::task::spawn_blocking(move || zsync::sha1_file(&file))
        .await
        .map_err(|e| Error::msg(e.to_string()))??;
    if let Ok(mut cache) = cache.lock() {
        cache.insert(key, hash.clone());
    }
    Ok(hash)
}

/// Downloads the new version next to `old`, then swaps it in: the old file
/// is deleted, its portable folders and app menu entry move to the new one.
pub async fn install(
    plan: UpdatePlan,
    old: PathBuf,
    targets: Targets,
    cancel: Arc<AtomicBool>,
    mut progress: impl FnMut(u64, Option<u64>) + Send,
) -> Result<PathBuf> {
    let dir = old
        .parent()
        .map(Path::to_owned)
        .ok_or_else(|| Error::msg("the AppImage is not in a folder"))?;
    let fetched = match &plan.zsync {
        Some(control) => {
            match zsync::update(
                control,
                &old,
                &dir,
                &plan.file_name,
                cancel.clone(),
                &mut progress,
            )
            .await
            {
                Ok(path) => path,
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(error) => {
                    eprintln!("portablr: delta update failed, downloading the whole file: {error}");
                    download::fetch_to_file(&plan.url, &dir, &plan.file_name, cancel, &mut progress)
                        .await?
                }
            }
        }
        None => {
            download::fetch_to_file(&plan.url, &dir, &plan.file_name, cancel, &mut progress).await?
        }
    };

    tokio::task::spawn_blocking(move || swap(&old, &fetched, &plan, &targets).map(|()| fetched))
        .await
        .map_err(|e| Error::msg(e.to_string()))?
}

fn swap(old: &Path, new: &Path, plan: &UpdatePlan, targets: &Targets) -> Result<()> {
    let integrated = Registry::load().find(old).is_some();
    if integrated {
        integration::disintegrate(old)?;
    }
    if old != new {
        for suffix in [".home", ".config"] {
            let (from, to) = (portable_dir(old, suffix), portable_dir(new, suffix));
            if from.is_dir() && !to.exists() {
                let _ = std::fs::rename(from, to);
            }
        }
        std::fs::remove_file(old)?;
    }
    Origins::moved(old, new, plan.tag.as_deref(), &file_name_of(new))?;
    if integrated {
        integration::integrate(new, targets)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(name: &str) -> Asset {
        Asset {
            name: name.into(),
            url: format!("https://x/{name}"),
            size: None,
            arch: Arch::from_file_name(name),
        }
    }

    #[test]
    fn picks_the_same_flavour() {
        let origin = Origin {
            appimage: PathBuf::from("/a/Tool-1.2.0-x86_64.AppImage"),
            source_url: "https://github.com/o/tool".into(),
            tag: "v1.2.0".into(),
            asset_name: "Tool-1.2.0-x86_64.AppImage".into(),
            prerelease: false,
        };
        let assets = [
            asset("Tool-Qt6-1.3.0-x86_64.AppImage"),
            asset("Tool-1.3.0-aarch64.AppImage"),
            asset("Tool-1.3.0-x86_64.AppImage"),
        ];
        assert_eq!(
            matching_asset(&assets, &origin).unwrap().name,
            "Tool-1.3.0-x86_64.AppImage"
        );
    }

    #[test]
    fn shapes_ignore_versions() {
        assert_eq!(
            shape("App-1.10.2-x86_64.AppImage"),
            shape("App-2.0.0-x86_64.AppImage")
        );
        assert_ne!(
            shape("App-1.0-x86_64.AppImage"),
            shape("App-1.0-aarch64.AppImage")
        );
    }
}
