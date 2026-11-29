//! The AppImageHub catalog: data model, download and an on-disk caching proxy.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use serde::Deserialize;

use super::categories::Category;
use super::error::{Error, Result};
use super::{hash, html, paths, runtime};

pub const FEED_URL: &str = "https://appimage.github.io/feed.json";
/// Relative icon and screenshot paths in the feed are relative to this URL.
pub const DATABASE_URL: &str =
    "https://raw.githubusercontent.com/AppImage/appimage.github.io/master/database/";

// ---------------------------------------------------------------------------
// Wire format
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct Feed {
    /// Parsed one by one so that a single malformed entry is skipped instead
    /// of rejecting the whole catalog.
    #[serde(default)]
    items: Vec<serde_json::Value>,
}

/// Accepts strings, numbers and booleans as text: the catalog is written by
/// many hands and is not always consistent.
fn lenient_text<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    Ok(match serde_json::Value::deserialize(deserializer)? {
        serde_json::Value::String(text) => Some(text),
        serde_json::Value::Number(number) => Some(number.to_string()),
        serde_json::Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    })
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct FeedItem {
    #[serde(deserialize_with = "lenient_text")]
    name: Option<String>,
    #[serde(deserialize_with = "lenient_text")]
    description: Option<String>,
    categories: Option<Vec<Option<String>>>,
    authors: Option<Vec<FeedAuthor>>,
    #[serde(deserialize_with = "lenient_text")]
    license: Option<String>,
    links: Option<Vec<FeedLink>>,
    icons: Option<Vec<String>>,
    screenshots: Option<Vec<String>>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct FeedAuthor {
    #[serde(deserialize_with = "lenient_text")]
    name: Option<String>,
    #[serde(deserialize_with = "lenient_text")]
    url: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct FeedLink {
    #[serde(rename = "type")]
    kind: Option<String>,
    url: Option<String>,
}

// ---------------------------------------------------------------------------
// Domain model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkKind {
    GitHub,
    GitLab,
    Codeberg,
    Download,
    Install,
    Other(String),
}

#[derive(Debug, Clone)]
pub struct Link {
    pub kind: LinkKind,
    pub url: String,
}

#[derive(Debug, Clone)]
pub struct Author {
    pub name: String,
    pub url: Option<String>,
}

/// One application of the catalog.
#[derive(Debug, Clone)]
pub struct AppEntry {
    /// The raw catalog name, unique within the feed.
    pub id: String,
    /// Human-friendly name.
    pub name: String,
    /// Plain-text first sentence(s) of the description.
    pub summary: String,
    /// The description as HTML, as published in the catalog.
    pub description_html: Option<String>,
    pub raw_categories: Vec<String>,
    pub sections: Vec<Category>,
    pub authors: Vec<Author>,
    pub license: Option<String>,
    pub links: Vec<Link>,
    pub icon_url: Option<String>,
    pub screenshots: Vec<String>,
    search_key: String,
}

impl AppEntry {
    fn from_feed(item: FeedItem) -> Option<Self> {
        let id = item.name?.trim().to_owned();
        if id.is_empty() {
            return None;
        }
        let name = id.replace('_', " ");
        let description_html = item.description.filter(|d| !d.trim().is_empty());
        let summary = description_html
            .as_deref()
            .map(|d| html::summary(d, 140))
            .unwrap_or_default();
        let raw_categories: Vec<String> = item
            .categories
            .unwrap_or_default()
            .into_iter()
            .flatten()
            .filter(|c| !c.trim().is_empty())
            .collect();
        let sections = Category::classify(raw_categories.iter().map(String::as_str));
        let authors = item
            .authors
            .unwrap_or_default()
            .into_iter()
            .filter_map(|a| {
                Some(Author {
                    name: a.name.filter(|n| !n.trim().is_empty())?,
                    url: a.url,
                })
            })
            .collect();
        let links = item
            .links
            .unwrap_or_default()
            .into_iter()
            .filter_map(|l| Link::from_feed(l.kind?, l.url?))
            .collect();
        let icon_url = item
            .icons
            .unwrap_or_default()
            .into_iter()
            .next()
            .map(absolute_url);
        let screenshots = item
            .screenshots
            .unwrap_or_default()
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .map(absolute_url)
            .collect();
        let search_key = format!("{} {} {}", id, name, summary).to_lowercase();
        Some(Self {
            id,
            name,
            summary,
            description_html,
            raw_categories,
            sections,
            authors,
            license: item.license.filter(|l| !l.trim().is_empty()),
            links,
            icon_url,
            screenshots,
            search_key,
        })
    }

    /// Case-insensitive match of every word of `query`.
    pub fn matches(&self, query: &str) -> bool {
        query
            .split_whitespace()
            .all(|word| self.search_key.contains(&word.to_lowercase()))
    }

    pub fn in_section(&self, section: Category) -> bool {
        self.sections.contains(&section)
    }

    /// The project homepage, when the catalog has one.
    pub fn homepage(&self) -> Option<&str> {
        self.links
            .iter()
            .find(|l| {
                matches!(
                    l.kind,
                    LinkKind::GitHub | LinkKind::GitLab | LinkKind::Codeberg
                )
            })
            .map(|l| l.url.as_str())
    }

    /// The download page published in the catalog.
    pub fn download_page(&self) -> Option<&str> {
        self.links
            .iter()
            .find(|l| matches!(l.kind, LinkKind::Download | LinkKind::Install))
            .map(|l| l.url.as_str())
    }

    pub fn developer_names(&self) -> String {
        self.authors
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn rotation_key(&self, seed: u64) -> u64 {
        hash::fnv1a(format!("{seed}:{}", self.id).as_bytes())
    }
}

impl Link {
    fn from_feed(kind: String, url: String) -> Option<Self> {
        let url = url.trim().to_owned();
        if url.is_empty() {
            return None;
        }
        let kind = match kind.to_ascii_lowercase().as_str() {
            "github" => LinkKind::GitHub,
            "gitlab" => LinkKind::GitLab,
            "codeberg" => LinkKind::Codeberg,
            "download" => LinkKind::Download,
            "install" => LinkKind::Install,
            _ => LinkKind::Other(kind),
        };
        // Forge links are often written as a bare "owner/repository".
        let url = if url.starts_with("http://") || url.starts_with("https://") {
            url
        } else {
            let host = match kind {
                LinkKind::GitLab => "https://gitlab.com/",
                LinkKind::Codeberg => "https://codeberg.org/",
                _ => "https://github.com/",
            };
            format!("{host}{}", url.trim_start_matches('/'))
        };
        Some(Self { kind, url })
    }
}

fn absolute_url(path: String) -> String {
    if path.starts_with("http://") || path.starts_with("https://") {
        path
    } else {
        format!("{DATABASE_URL}{}", path.trim_start_matches('/'))
    }
}

/// Where the catalog in memory came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Network,
    FreshCache,
    /// The network failed and an older copy is shown instead.
    StaleCache,
}

/// The whole catalog, sorted by name.
#[derive(Debug)]
pub struct Catalog {
    pub apps: Vec<Arc<AppEntry>>,
    pub origin: Origin,
}

/// Well-known apps that make a good first impression on the home page.
const SHOWCASE: &[&str] = &[
    "Krita",
    "Inkscape",
    "Kdenlive",
    "Audacity",
    "Shotcut",
    "Joplin",
    "FreeCAD",
    "MuseScore",
    "Olive",
    "PrusaSlicer",
    "Ultimaker_Cura",
    "Subsurface",
    "Zettlr",
    "Kando",
    "LibreWolf",
    "Nextcloud",
    "VSCodium",
    "Heroic_Games_Launcher",
    "Bitwarden",
    "Obsidian",
];

impl Catalog {
    fn parse(bytes: &[u8], origin: Origin) -> Result<Self> {
        let feed: Feed = serde_json::from_slice(bytes)?;
        let mut apps: Vec<Arc<AppEntry>> = feed
            .items
            .into_iter()
            .filter_map(|value| serde_json::from_value::<FeedItem>(value).ok())
            .filter_map(AppEntry::from_feed)
            .map(Arc::new)
            .collect();
        apps.sort_by_cached_key(|a| a.name.to_lowercase());
        apps.dedup_by(|a, b| a.id == b.id);
        if apps.is_empty() {
            return Err(Error::msg("the catalog is empty"));
        }
        Ok(Self { apps, origin })
    }

    pub fn count_in(&self, section: Category) -> usize {
        self.apps.iter().filter(|a| a.in_section(section)).count()
    }

    /// Apps for the home page banner: the showcase list first, then a daily
    /// rotation of apps that have both an icon and a screenshot.
    pub fn featured(&self, count: usize) -> Vec<Arc<AppEntry>> {
        // Screenshots hosted by the catalog itself are reliable; links to
        // project websites often break over time.
        let presentable = |a: &&Arc<AppEntry>| {
            a.icon_url.is_some()
                && a.screenshots
                    .first()
                    .is_some_and(|s| s.starts_with(DATABASE_URL))
        };
        let mut chosen: Vec<Arc<AppEntry>> = Vec::new();
        let mut showcase: Vec<&Arc<AppEntry>> = self
            .apps
            .iter()
            .filter(|a| SHOWCASE.iter().any(|s| s.eq_ignore_ascii_case(&a.id)))
            .filter(presentable)
            .collect();
        let seed = day_seed();
        showcase.sort_by_key(|a| a.rotation_key(seed));
        chosen.extend(showcase.into_iter().take(count.div_ceil(2)).cloned());
        for app in self
            .rotation(seed, None)
            .into_iter()
            .filter(|a| presentable(&a))
        {
            if chosen.len() >= count {
                break;
            }
            if !chosen.iter().any(|c| c.id == app.id) {
                chosen.push(app);
            }
        }
        chosen
    }

    /// A handful of presentable apps of one section, changing every day.
    pub fn picks(&self, section: Category, count: usize) -> Vec<Arc<AppEntry>> {
        self.rotation(day_seed() ^ section as u64, Some(section))
            .into_iter()
            .filter(|a| a.icon_url.is_some() && !a.summary.is_empty())
            .take(count)
            .collect()
    }

    fn rotation(&self, seed: u64, section: Option<Category>) -> Vec<Arc<AppEntry>> {
        let mut apps: Vec<Arc<AppEntry>> = self
            .apps
            .iter()
            .filter(|a| section.is_none_or(|s| a.in_section(s)))
            .cloned()
            .collect();
        apps.sort_by_key(|a| a.rotation_key(seed));
        apps
    }
}

fn day_seed() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs() / 86_400)
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Loading (Proxy pattern)
// ---------------------------------------------------------------------------

/// Anything able to produce the raw catalog bytes.
pub trait CatalogSource: Send + Sync {
    fn fetch(&self) -> impl std::future::Future<Output = Result<Vec<u8>>> + Send;
}

/// Reads the catalog straight from AppImageHub.
pub struct RemoteCatalog;

impl CatalogSource for RemoteCatalog {
    async fn fetch(&self) -> Result<Vec<u8>> {
        let response = runtime::http()?.get(FEED_URL).send().await?;
        if !response.status().is_success() {
            return Err(Error::Http(response.status().as_u16()));
        }
        Ok(response.bytes().await?.to_vec())
    }
}

/// A caching proxy in front of another source: answers from disk while the
/// copy is fresh, refreshes it otherwise and falls back to the old copy when
/// the network is unavailable.
pub struct CachedCatalog<S: CatalogSource> {
    inner: S,
    file: PathBuf,
    max_age: Duration,
}

impl<S: CatalogSource> CachedCatalog<S> {
    pub fn new(inner: S) -> Self {
        Self {
            inner,
            file: paths::cache_dir().join("feed.json"),
            max_age: Duration::from_secs(6 * 3600),
        }
    }

    fn cache_age(&self) -> Option<Duration> {
        let modified = std::fs::metadata(&self.file).ok()?.modified().ok()?;
        SystemTime::now().duration_since(modified).ok()
    }

    /// Loads the catalog; `force` skips a fresh cache.
    pub async fn load(&self, force: bool) -> Result<Catalog> {
        if !force && self.cache_age().is_some_and(|age| age < self.max_age) {
            if let Ok(bytes) = tokio::fs::read(&self.file).await {
                if let Ok(catalog) = Catalog::parse(&bytes, Origin::FreshCache) {
                    return Ok(catalog);
                }
            }
        }
        match self
            .inner
            .fetch()
            .await
            .and_then(|b| Catalog::parse(&b, Origin::Network).map(|c| (b, c)))
        {
            Ok((bytes, catalog)) => {
                if let Some(parent) = self.file.parent() {
                    let _ = tokio::fs::create_dir_all(parent).await;
                }
                let _ = tokio::fs::write(&self.file, bytes).await;
                Ok(catalog)
            }
            Err(network_error) => match tokio::fs::read(&self.file).await {
                Ok(bytes) => Catalog::parse(&bytes, Origin::StaleCache),
                Err(_) => bundled_snapshot().unwrap_or(Err(network_error)),
            },
        }
    }
}

mod snapshot {
    include!(concat!(env!("OUT_DIR"), "/catalog_snapshot.rs"));
}

/// The catalog copy embedded at build time, if any.
fn bundled_snapshot() -> Option<Result<Catalog>> {
    use std::io::Read;
    let compressed = snapshot::SNAPSHOT?;
    let mut bytes = Vec::new();
    if flate2::read::GzDecoder::new(compressed)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return None;
    }
    Some(Catalog::parse(&bytes, Origin::StaleCache))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"items":[
        {"name":"Zeta_App","description":"<p>Second app.</p>","categories":["Game",null],
         "links":[{"type":"GitHub","url":"owner/zeta"},{"type":"Download","url":"https://github.com/owner/zeta/releases"}],
         "icons":["Zeta_App/icons/128x128/zeta.png"],"screenshots":["Zeta_App/screenshot.png"],
         "authors":[{"name":"Someone","url":"https://example.org"}],"license":"MIT"},
        {"name":"alpha","categories":null,"authors":[{"name":7757,"url":"https://x.org"}]},
        {"name":"broken","links":"not a list"},
        {"description":"no name, dropped"}
    ]}"#;

    #[test]
    fn parses_and_normalises() {
        let catalog = Catalog::parse(SAMPLE.as_bytes(), Origin::Network).unwrap();
        assert_eq!(catalog.apps.len(), 2);
        assert_eq!(catalog.apps[0].id, "alpha");
        assert_eq!(catalog.apps[0].sections, vec![Category::Other]);
        assert_eq!(catalog.apps[0].authors[0].name, "7757");
        let zeta = &catalog.apps[1];
        assert_eq!(zeta.name, "Zeta App");
        assert_eq!(zeta.summary, "Second app.");
        assert_eq!(zeta.sections, vec![Category::Games]);
        assert_eq!(zeta.homepage(), Some("https://github.com/owner/zeta"));
        assert!(zeta.icon_url.as_deref().unwrap().starts_with(DATABASE_URL));
        assert!(zeta.matches("zeta SECOND"));
        assert!(!zeta.matches("zeta third"));
    }
}
