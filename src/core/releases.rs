//! Release discovery on code forges.
//!
//! The catalog only links to a project; the actual AppImage files live in the
//! releases of that project. `source_for` is a factory method that picks the
//! right `ReleaseSource` implementation for a link.

use std::future::Future;
use std::pin::Pin;

use serde::Deserialize;

use super::arch::Arch;
use super::catalog::{AppEntry, LinkKind};
use super::error::{Error, Result};
use super::runtime;

#[derive(Debug, Clone)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: Option<u64>,
    pub arch: Arch,
}

#[derive(Debug, Clone)]
pub struct Release {
    pub title: String,
    pub tag: String,
    /// ISO 8601 date (only the `YYYY-MM-DD` part is kept).
    pub date: Option<String>,
    pub prerelease: bool,
    pub assets: Vec<Asset>,
}

impl Release {
    /// The asset that best fits this machine, if any.
    pub fn recommended(&self) -> Option<usize> {
        self.assets
            .iter()
            .position(|a| a.arch.matches_host())
            .or_else(|| {
                // A single asset without architecture marker is nearly always x86_64.
                (self.assets.len() == 1
                    && self.assets[0].arch == Arch::Unknown
                    && Arch::host() == Arch::X86_64)
                    .then_some(0)
            })
    }
}

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait ReleaseSource: Send + Sync {
    /// Human readable forge name.
    fn forge(&self) -> &'static str;
    /// The project link this source was created from.
    fn link(&self) -> &str;
    /// Releases that contain at least one AppImage, newest first.
    fn releases(&self) -> BoxFuture<'_, Result<Vec<Release>>>;
}

/// Factory method: the release source for an app, if its forge is supported.
pub fn source_for(app: &AppEntry) -> Option<Box<dyn ReleaseSource>> {
    let preferred = app.links.iter().filter(|l| {
        matches!(
            l.kind,
            LinkKind::Download | LinkKind::GitHub | LinkKind::GitLab | LinkKind::Codeberg
        )
    });
    preferred.filter_map(|l| source_for_url(&l.url)).next()
}

pub fn source_for_url(url: &str) -> Option<Box<dyn ReleaseSource>> {
    let without_scheme = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let mut parts = without_scheme.split('/').filter(|p| !p.is_empty());
    let host = parts.next()?.to_ascii_lowercase();
    let owner = parts.next()?.to_owned();
    let repo = parts.next()?.trim_end_matches(".git").to_owned();
    match host.as_str() {
        "github.com" | "www.github.com" => Some(Box::new(ForgeReleases {
            forge: "GitHub",
            link: url.to_owned(),
            api: format!("https://api.github.com/repos/{owner}/{repo}/releases?per_page=25"),
        })),
        "codeberg.org" => Some(Box::new(ForgeReleases {
            forge: "Codeberg",
            link: url.to_owned(),
            api: format!("https://codeberg.org/api/v1/repos/{owner}/{repo}/releases?limit=25"),
        })),
        "gitlab.com" => {
            // GitLab projects may live in nested groups: keep the full path.
            let path = without_scheme
                .split_once('/')
                .map(|(_, p)| p)?
                .split("/-/")
                .next()?
                .trim_end_matches('/')
                .trim_end_matches(".git");
            Some(Box::new(GitLabReleases {
                link: url.to_owned(),
                project: path.replace('/', "%2F"),
            }))
        }
        _ => None,
    }
}

pub(crate) async fn get_json<T: for<'de> Deserialize<'de>>(url: &str) -> Result<T> {
    let mut request = runtime::http()?
        .get(url)
        .header("Accept", "application/json");
    if url.starts_with("https://api.github.com/") {
        if let Ok(token) = std::env::var("GITHUB_TOKEN") {
            request = request.bearer_auth(token);
        }
    }
    let response = request.send().await?;
    match response.status().as_u16() {
        200..=299 => Ok(response.json().await?),
        403 | 429 => Err(Error::msg(
            "the forge refused the request (rate limit reached), try again later",
        )),
        404 => Err(Error::msg("the project has no public releases")),
        status => Err(Error::Http(status)),
    }
}

fn is_appimage(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".appimage")
}

fn short_date(date: Option<String>) -> Option<String> {
    date.map(|d| d.chars().take(10).collect())
}

// --- GitHub and Gitea/Forgejo share the same JSON layout -------------------

struct ForgeReleases {
    forge: &'static str,
    link: String,
    api: String,
}

#[derive(Deserialize)]
struct ForgeRelease {
    name: Option<String>,
    tag_name: Option<String>,
    published_at: Option<String>,
    created_at: Option<String>,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<ForgeAsset>,
}

#[derive(Deserialize)]
struct ForgeAsset {
    name: String,
    size: Option<u64>,
    browser_download_url: String,
}

impl ReleaseSource for ForgeReleases {
    fn forge(&self) -> &'static str {
        self.forge
    }

    fn link(&self) -> &str {
        &self.link
    }

    fn releases(&self) -> BoxFuture<'_, Result<Vec<Release>>> {
        Box::pin(async move {
            let raw: Vec<ForgeRelease> = get_json(&self.api).await?;
            Ok(raw
                .into_iter()
                .filter(|r| !r.draft)
                .map(|r| {
                    let tag = r.tag_name.unwrap_or_default();
                    Release {
                        title: r
                            .name
                            .filter(|n| !n.trim().is_empty())
                            .unwrap_or_else(|| tag.clone()),
                        tag,
                        date: short_date(r.published_at.or(r.created_at)),
                        prerelease: r.prerelease,
                        assets: r
                            .assets
                            .into_iter()
                            .filter(|a| is_appimage(&a.name))
                            .map(|a| Asset {
                                arch: Arch::from_file_name(&a.name),
                                name: a.name,
                                url: a.browser_download_url,
                                size: a.size,
                            })
                            .collect(),
                    }
                })
                .filter(|r| !r.assets.is_empty())
                .collect())
        })
    }
}

/// One GitHub release with all of its files, not only the AppImages.
/// `tag` is either a tag name or `latest`.
pub async fn github_release(
    owner: &str,
    repo: &str,
    tag: &str,
) -> Result<(String, Vec<(String, String)>)> {
    let url = if tag == "latest" {
        format!("https://api.github.com/repos/{owner}/{repo}/releases/latest")
    } else {
        format!("https://api.github.com/repos/{owner}/{repo}/releases/tags/{tag}")
    };
    let release: ForgeRelease = get_json(&url).await?;
    let files = release
        .assets
        .into_iter()
        .map(|a| (a.name, a.browser_download_url))
        .collect();
    Ok((release.tag_name.unwrap_or_else(|| tag.to_owned()), files))
}

// --- GitLab ----------------------------------------------------------------

struct GitLabReleases {
    link: String,
    project: String,
}

#[derive(Deserialize)]
struct GitLabRelease {
    name: Option<String>,
    tag_name: Option<String>,
    released_at: Option<String>,
    #[serde(default)]
    upcoming_release: bool,
    assets: Option<GitLabAssets>,
}

#[derive(Deserialize)]
struct GitLabAssets {
    #[serde(default)]
    links: Vec<GitLabLink>,
}

#[derive(Deserialize)]
struct GitLabLink {
    name: String,
    url: String,
    direct_asset_url: Option<String>,
}

impl ReleaseSource for GitLabReleases {
    fn forge(&self) -> &'static str {
        "GitLab"
    }

    fn link(&self) -> &str {
        &self.link
    }

    fn releases(&self) -> BoxFuture<'_, Result<Vec<Release>>> {
        Box::pin(async move {
            let url = format!(
                "https://gitlab.com/api/v4/projects/{}/releases?per_page=25",
                self.project
            );
            let raw: Vec<GitLabRelease> = get_json(&url).await?;
            Ok(raw
                .into_iter()
                .map(|r| {
                    let tag = r.tag_name.unwrap_or_default();
                    Release {
                        title: r
                            .name
                            .filter(|n| !n.trim().is_empty())
                            .unwrap_or_else(|| tag.clone()),
                        tag,
                        date: short_date(r.released_at),
                        prerelease: r.upcoming_release,
                        assets: r
                            .assets
                            .map(|a| a.links)
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|l| is_appimage(&l.name) || is_appimage(&l.url))
                            .map(|l| Asset {
                                arch: Arch::from_file_name(&l.name),
                                url: l.direct_asset_url.unwrap_or(l.url),
                                name: l.name,
                                size: None,
                            })
                            .collect(),
                    }
                })
                .filter(|r| !r.assets.is_empty())
                .collect())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factory_picks_the_forge() {
        assert_eq!(
            source_for_url("https://github.com/o/r/releases")
                .unwrap()
                .forge(),
            "GitHub"
        );
        assert_eq!(
            source_for_url("https://codeberg.org/o/r").unwrap().forge(),
            "Codeberg"
        );
        assert_eq!(
            source_for_url("https://gitlab.com/g/sub/r/-/releases")
                .unwrap()
                .forge(),
            "GitLab"
        );
        assert!(source_for_url("https://example.org/download").is_none());
    }
}
