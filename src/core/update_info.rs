//! The update information AppImages carry in their `.upd_info` ELF section.
//!
//! Tools that build AppImages write a short string there telling where newer
//! versions are published, for example
//! `gh-releases-zsync|owner|repo|latest|App-*-x86_64.AppImage.zsync`.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateInfo {
    /// A fixed URL of a zsync control file.
    Zsync { url: String },
    /// The zsync control file is an asset of a GitHub release.
    GitHubZsync {
        owner: String,
        repo: String,
        /// `latest` or the name of a fixed tag such as `continuous`.
        tag: String,
        /// File name pattern of the control file, `*` and `?` allowed.
        pattern: String,
    },
}

impl UpdateInfo {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim_matches(|c: char| c == '\0' || c.is_whitespace());
        let fields: Vec<&str> = text.split('|').map(str::trim).collect();
        match fields.as_slice() {
            ["zsync", url] if url.starts_with("http") => Some(Self::Zsync {
                url: (*url).to_owned(),
            }),
            ["gh-releases-zsync", owner, repo, tag, pattern]
                if [owner, repo, tag, pattern].iter().all(|f| !f.is_empty()) =>
            {
                Some(Self::GitHubZsync {
                    owner: (*owner).to_owned(),
                    repo: (*repo).to_owned(),
                    tag: (*tag).to_owned(),
                    pattern: (*pattern).to_owned(),
                })
            }
            _ => None,
        }
    }

    /// Reads and parses the update information of an AppImage, if it has any.
    pub fn read(appimage: &Path) -> Option<Self> {
        let bytes = elf_section(appimage, ".upd_info").ok()??;
        Self::parse(&String::from_utf8_lossy(&bytes))
    }
}

/// Matches a file name against a pattern with `*` and `?` wildcards.
pub fn glob_match(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    let (mut p, mut n) = (0, 0);
    let mut backtrack: Option<(usize, usize)> = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                backtrack = Some((p, n));
                p += 1;
            }
            Some(&c) if c == '?' || c == name[n] => {
                p += 1;
                n += 1;
            }
            _ => match backtrack {
                Some((star, matched)) => {
                    p = star + 1;
                    n = matched + 1;
                    backtrack = Some((star, matched + 1));
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

// ---------------------------------------------------------------------------
// Minimal ELF section reader
// ---------------------------------------------------------------------------

const MAX_SECTIONS: u64 = 4096;
const MAX_SECTION_SIZE: u64 = 64 * 1024;

struct Reader {
    file: File,
    is_64: bool,
    little_endian: bool,
}

impl Reader {
    fn bytes(&mut self, offset: u64, len: usize) -> std::io::Result<Vec<u8>> {
        let mut buffer = vec![0; len];
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.read_exact(&mut buffer)?;
        Ok(buffer)
    }

    fn number(&self, bytes: &[u8]) -> u64 {
        let mut value = 0u64;
        let mut push = |b: &u8| value = (value << 8) | u64::from(*b);
        if self.little_endian {
            bytes.iter().rev().for_each(&mut push);
        } else {
            bytes.iter().for_each(&mut push);
        }
        value
    }

    /// Reads a field of `size` bytes at `offset` of `record`.
    fn field(&self, record: &[u8], offset: usize, size: usize) -> u64 {
        self.number(&record[offset..offset + size])
    }
}

/// Returns the contents of the named section, or `None` if it is missing.
fn elf_section(path: &Path, wanted: &str) -> std::io::Result<Option<Vec<u8>>> {
    let file = File::open(path)?;
    let mut reader = Reader {
        file,
        is_64: false,
        little_endian: true,
    };
    let ident = reader.bytes(0, 16)?;
    if &ident[..4] != b"\x7fELF" {
        return Ok(None);
    }
    reader.is_64 = ident[4] == 2;
    reader.little_endian = ident[5] != 2;

    let header = reader.bytes(0, if reader.is_64 { 64 } else { 52 })?;
    let (shoff, shentsize, shnum, shstrndx) = if reader.is_64 {
        (
            reader.field(&header, 0x28, 8),
            reader.field(&header, 0x3A, 2),
            reader.field(&header, 0x3C, 2),
            reader.field(&header, 0x3E, 2),
        )
    } else {
        (
            reader.field(&header, 0x20, 4),
            reader.field(&header, 0x2E, 2),
            reader.field(&header, 0x30, 2),
            reader.field(&header, 0x32, 2),
        )
    };
    let minimum_entry = if reader.is_64 { 0x28 } else { 0x20 };
    if shoff == 0 || shnum == 0 || shnum > MAX_SECTIONS || shentsize < minimum_entry {
        return Ok(None);
    }
    if shstrndx >= shnum {
        return Ok(None);
    }

    let table = reader.bytes(shoff, (shentsize * shnum) as usize)?;
    // (name offset, file offset, size) of every section.
    let sections: Vec<(u64, u64, u64)> = table
        .chunks_exact(shentsize as usize)
        .map(|record| {
            if reader.is_64 {
                (
                    reader.field(record, 0, 4),
                    reader.field(record, 0x18, 8),
                    reader.field(record, 0x20, 8),
                )
            } else {
                (
                    reader.field(record, 0, 4),
                    reader.field(record, 0x10, 4),
                    reader.field(record, 0x14, 4),
                )
            }
        })
        .collect();

    let (_, names_offset, names_size) = sections[shstrndx as usize];
    if names_size > MAX_SECTION_SIZE {
        return Ok(None);
    }
    let names = reader.bytes(names_offset, names_size as usize)?;
    for &(name_offset, offset, size) in &sections {
        let Some(rest) = names.get(name_offset as usize..) else {
            continue;
        };
        let name = rest.split(|&b| b == 0).next().unwrap_or_default();
        if name == wanted.as_bytes() {
            if size > MAX_SECTION_SIZE {
                return Ok(None);
            }
            return reader.bytes(offset, size as usize).map(Some);
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_known_formats() {
        assert_eq!(
            UpdateInfo::parse("gh-releases-zsync|me|app|latest|App-*-x86_64.AppImage.zsync\0\0"),
            Some(UpdateInfo::GitHubZsync {
                owner: "me".into(),
                repo: "app".into(),
                tag: "latest".into(),
                pattern: "App-*-x86_64.AppImage.zsync".into(),
            })
        );
        assert_eq!(
            UpdateInfo::parse("zsync|https://example.org/App.AppImage.zsync"),
            Some(UpdateInfo::Zsync {
                url: "https://example.org/App.AppImage.zsync".into()
            })
        );
        assert_eq!(UpdateInfo::parse(""), None);
        assert_eq!(UpdateInfo::parse("pling-v1-zsync|123"), None);
    }

    #[test]
    fn wildcards() {
        assert!(glob_match(
            "App-*-x86_64.AppImage.zsync",
            "App-1.2.3-x86_64.AppImage.zsync"
        ));
        assert!(glob_match("*.zsync", "a.zsync"));
        assert!(glob_match("a?c", "abc"));
        assert!(!glob_match(
            "App-*-x86_64.AppImage.zsync",
            "App-1.2-aarch64.AppImage.zsync"
        ));
        assert!(!glob_match("*.zsync", "a.zsync.txt"));
    }

    #[test]
    fn reads_a_section_from_a_real_elf_file() {
        // The test binary itself is an ELF file without `.upd_info`.
        let me = std::env::current_exe().unwrap();
        assert_eq!(elf_section(&me, ".upd_info").unwrap(), None);
        assert!(elf_section(&me, ".shstrtab").unwrap().is_some());
    }
}
