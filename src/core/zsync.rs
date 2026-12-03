//! Delta updates with zsync control files.
//!
//! A zsync control file lists a weak rolling checksum and a strong MD4
//! checksum for every block of the new file. Scanning the old file with the
//! same rolling checksum finds the blocks that did not change, so only the
//! remaining ones have to be fetched with HTTP range requests. The result is
//! checked against the SHA-1 of the new file before it replaces anything.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use md4::{Digest, Md4};
use sha1::Sha1;
use tokio::io::AsyncWriteExt;

use super::download::{safe_file_name, set_executable};
use super::error::{Error, Result};
use super::runtime;

/// Beyond this many separate ranges a plain download is cheaper.
const MAX_RANGES: usize = 1500;

#[derive(Debug, Clone)]
pub struct Header {
    pub filename: Option<String>,
    pub length: u64,
    pub block_size: usize,
    pub seq_matches: usize,
    pub rsum_bytes: usize,
    pub checksum_bytes: usize,
    /// Absolute URL of the new file.
    pub url: String,
    /// Lowercase hex SHA-1 of the new file.
    pub sha1: String,
}

impl Header {
    fn block_count(&self) -> usize {
        self.length.div_ceil(self.block_size as u64) as usize
    }

    fn rsum_mask(&self) -> u32 {
        if self.rsum_bytes >= 4 {
            u32::MAX
        } else {
            (1u32 << (8 * self.rsum_bytes)) - 1
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BlockSum {
    rsum: u32,
    strong: [u8; 16],
}

pub struct Control {
    pub header: Header,
    blocks: Vec<BlockSum>,
}

/// Parses the text header. Returns it with the offset where the block
/// checksums begin.
pub fn parse_header(bytes: &[u8], control_url: &str) -> Result<(Header, usize)> {
    let end = bytes
        .windows(2)
        .position(|w| w == b"\n\n")
        .ok_or_else(|| Error::msg("the zsync file has no complete header"))?;
    let text = String::from_utf8_lossy(&bytes[..end]);
    let mut fields: HashMap<String, String> = HashMap::new();
    for line in text.lines() {
        if let Some((key, value)) = line.split_once(':') {
            fields.insert(key.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let number = |key: &str| -> Result<u64> {
        fields
            .get(key)
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| Error::msg(format!("the zsync file has no valid “{key}”")))
    };
    let length = number("length")?;
    let block_size = number("blocksize")? as usize;
    if !(64..=1 << 20).contains(&block_size) {
        return Err(Error::msg("the zsync file has an unusual block size"));
    }
    let lengths: Vec<usize> = fields
        .get("hash-lengths")
        .map(|v| v.split(',').filter_map(|n| n.trim().parse().ok()).collect())
        .unwrap_or_else(|| vec![1, 4, 16]);
    let [seq_matches, rsum_bytes, checksum_bytes] = lengths[..] else {
        return Err(Error::msg("the zsync file has invalid hash lengths"));
    };
    if !(1..=2).contains(&seq_matches)
        || !(1..=4).contains(&rsum_bytes)
        || !(3..=16).contains(&checksum_bytes)
    {
        return Err(Error::msg("the zsync file has invalid hash lengths"));
    }
    let relative = fields
        .get("url")
        .ok_or_else(|| Error::msg("the zsync file does not say where the new file is"))?;
    let url = reqwest::Url::parse(control_url)
        .and_then(|base| base.join(relative))
        .map_err(|_| Error::msg("the zsync file has an invalid URL"))?
        .to_string();
    let sha1 = fields
        .get("sha-1")
        .filter(|v| v.len() == 40 && v.chars().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(|| Error::msg("the zsync file has no SHA-1 checksum"))?
        .to_ascii_lowercase();
    let filename = fields
        .get("filename")
        .map(|v| safe_file_name(v))
        .filter(|v| !v.is_empty());
    let header = Header {
        filename,
        length,
        block_size,
        seq_matches,
        rsum_bytes,
        checksum_bytes,
        url,
        sha1,
    };
    Ok((header, end + 2))
}

pub fn parse(bytes: &[u8], control_url: &str) -> Result<Control> {
    let (header, start) = parse_header(bytes, control_url)?;
    let record = header.rsum_bytes + header.checksum_bytes;
    let count = header.block_count();
    let data = &bytes[start..];
    if data.len() < count * record {
        return Err(Error::msg("the zsync file is truncated"));
    }
    let blocks = data
        .chunks_exact(record)
        .take(count)
        .map(|chunk| {
            let (rsum, strong) = chunk.split_at(header.rsum_bytes);
            let mut padded = [0u8; 4];
            padded[4 - rsum.len()..].copy_from_slice(rsum);
            let mut full = [0u8; 16];
            full[..strong.len()].copy_from_slice(strong);
            BlockSum {
                rsum: u32::from_be_bytes(padded),
                strong: full,
            }
        })
        .collect();
    Ok(Control { header, blocks })
}

async fn get(url: &str, range: Option<&str>) -> Result<reqwest::Response> {
    let mut request = runtime::http()?.get(url);
    if let Some(range) = range {
        request = request.header("Range", range);
    }
    let response = request.send().await?;
    if !response.status().is_success() {
        return Err(Error::Http(response.status().as_u16()));
    }
    Ok(response)
}

/// Fetches only the header, enough to know whether an update exists.
pub async fn fetch_header(url: &str) -> Result<Header> {
    let response = get(url, Some("bytes=0-16383")).await?;
    let bytes = response.bytes().await?;
    Ok(parse_header(&bytes, url)?.0)
}

pub async fn fetch_control(url: &str) -> Result<Control> {
    let bytes = get(url, None).await?.bytes().await?;
    parse(&bytes, url)
}

// ---------------------------------------------------------------------------
// Checksums
// ---------------------------------------------------------------------------

/// The rsync-style weak checksum, kept as two wrapping 16-bit sums.
#[derive(Debug, Clone, Copy)]
struct Rolling {
    a: u16,
    b: u16,
}

impl Rolling {
    fn new(block: &[u8]) -> Self {
        let mut a = 0u16;
        let mut b = 0u16;
        let len = block.len();
        for (i, &byte) in block.iter().enumerate() {
            a = a.wrapping_add(u16::from(byte));
            b = b.wrapping_add(((len - i) as u16).wrapping_mul(u16::from(byte)));
        }
        Self { a, b }
    }

    /// Slides the window one byte: `old` leaves, `new` enters.
    fn roll(&mut self, old: u8, new: u8, len: usize) {
        self.a = self
            .a
            .wrapping_sub(u16::from(old))
            .wrapping_add(u16::from(new));
        self.b = self
            .b
            .wrapping_sub((len as u16).wrapping_mul(u16::from(old)))
            .wrapping_add(self.a);
    }

    fn value(self, mask: u32) -> u32 {
        ((u32::from(self.a) << 16) | u32::from(self.b)) & mask
    }
}

fn strong(block: &[u8], len: usize) -> [u8; 16] {
    let digest = Md4::digest(block);
    let mut out = [0u8; 16];
    out[..len].copy_from_slice(&digest[..len]);
    out
}

/// For every block of the new file, the offset of an identical block in the
/// old data. `old` must already be padded with two blocks of zeros, the same
/// padding the control file was computed with.
fn find_blocks(
    control: &Control,
    old: &[u8],
    old_len: usize,
    cancel: &AtomicBool,
) -> Vec<Option<usize>> {
    let header = &control.header;
    let size = header.block_size;
    let mask = header.rsum_mask();
    let count = control.blocks.len();
    let pairs = header.seq_matches == 2;
    let mut found: Vec<Option<usize>> = vec![None; count];
    if count == 0 || old_len == 0 {
        return found;
    }

    // With two sequential matches a block only counts when the block after
    // it matches as well, so the key combines both weak checksums.
    let key = |first: u32, second: u32| (u64::from(first) << 32) | u64::from(second);
    let mut table: HashMap<u64, Vec<usize>> = HashMap::new();
    let mut filter = vec![false; 1 << 16];
    let keyed = if pairs { count - 1 } else { count };
    for index in 0..keyed {
        let second = if pairs {
            control.blocks[index + 1].rsum
        } else {
            0
        };
        let first = control.blocks[index].rsum;
        table.entry(key(first, second)).or_default().push(index);
        filter[(first & 0xffff) as usize] = true;
    }
    let last = control.blocks[count - 1];

    let verify = |index: usize, at: usize| {
        control.blocks[index].strong == strong(&old[at..at + size], header.checksum_bytes)
    };

    let mut offset = 0usize;
    let mut first = Rolling::new(&old[0..size]);
    let mut second = Rolling::new(&old[size..2 * size]);
    while offset < old_len {
        if offset % (1 << 20) == 0 && cancel.load(Ordering::Relaxed) {
            break;
        }
        let weak_first = first.value(mask);
        let mut matched = false;
        if filter[(weak_first & 0xffff) as usize] {
            let weak_second = if pairs { second.value(mask) } else { 0 };
            if let Some(candidates) = table.get(&key(weak_first, weak_second)) {
                for &index in candidates {
                    if found[index].is_some() && (!pairs || found[index + 1].is_some()) {
                        continue;
                    }
                    if verify(index, offset) && (!pairs || verify(index + 1, offset + size)) {
                        found[index].get_or_insert(offset);
                        if pairs {
                            found[index + 1].get_or_insert(offset + size);
                        }
                        matched = true;
                    }
                }
            }
        }
        // The last block has no successor to pair with.
        if pairs
            && found[count - 1].is_none()
            && weak_first == last.rsum
            && verify(count - 1, offset)
        {
            found[count - 1] = Some(offset);
        }

        if matched && offset + 3 * size <= old.len() {
            offset += size;
            first = Rolling::new(&old[offset..offset + size]);
            second = Rolling::new(&old[offset + size..offset + 2 * size]);
            continue;
        }
        if offset + 2 * size >= old.len() {
            break;
        }
        first.roll(old[offset], old[offset + size], size);
        second.roll(old[offset + size], old[offset + 2 * size], size);
        offset += 1;
    }
    found
}

/// Hex SHA-1 of a file. Blocking.
pub fn sha1_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha1::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

// ---------------------------------------------------------------------------
// Assembly
// ---------------------------------------------------------------------------

enum Piece {
    Local { from: usize, len: usize },
    Remote { start: u64, end: u64 },
}

fn pieces(header: &Header, found: &[Option<usize>]) -> Vec<Piece> {
    let size = header.block_size as u64;
    let block_len = |index: usize| (header.length - index as u64 * size).min(size) as usize;
    let mut pieces = Vec::new();
    for (index, place) in found.iter().enumerate() {
        let len = block_len(index);
        match (place, pieces.last_mut()) {
            (Some(at), Some(Piece::Local { from, len: run })) if *from + *run == *at => *run += len,
            (Some(at), _) => pieces.push(Piece::Local { from: *at, len }),
            (None, Some(Piece::Remote { end, .. })) => *end += len as u64,
            (None, _) => {
                let start = index as u64 * size;
                pieces.push(Piece::Remote {
                    start,
                    end: start + len as u64,
                });
            }
        }
    }
    pieces
}

/// Builds the new file next to `old` from the unchanged blocks of `old` and
/// the missing ones fetched from the server.
pub async fn update(
    control_url: &str,
    old: &Path,
    dir: &Path,
    file_name: &str,
    cancel: Arc<AtomicBool>,
    mut progress: impl FnMut(u64, Option<u64>) + Send,
) -> Result<PathBuf> {
    let control = fetch_control(control_url).await?;
    let header = control.header.clone();

    let old_path = old.to_owned();
    let scan_cancel = cancel.clone();
    let (data, found) = tokio::task::spawn_blocking(move || -> Result<_> {
        let mut data = Vec::new();
        std::fs::File::open(&old_path)?.read_to_end(&mut data)?;
        let old_len = data.len();
        data.resize(old_len + 2 * control.header.block_size, 0);
        let found = find_blocks(&control, &data, old_len, &scan_cancel);
        Ok((data, found))
    })
    .await
    .map_err(|e| Error::msg(e.to_string()))??;
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }

    let pieces = pieces(&header, &found);
    let remote = pieces
        .iter()
        .filter(|p| matches!(p, Piece::Remote { .. }))
        .count();
    if remote > MAX_RANGES {
        return Err(Error::msg("too many changed parts for a delta update"));
    }

    let file_name = safe_file_name(file_name);
    let target = dir.join(&file_name);
    let partial = dir.join(format!(".{file_name}.part"));
    let total = Some(header.length);

    let result = async {
        let mut file = tokio::fs::File::create(&partial).await?;
        let mut written = 0u64;
        let mut last_report = Instant::now() - Duration::from_secs(1);
        progress(0, total);
        for piece in &pieces {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            match piece {
                Piece::Local { from, len } => {
                    file.write_all(&data[*from..*from + *len]).await?;
                    written += *len as u64;
                }
                Piece::Remote { start, end } => {
                    let range = format!("bytes={start}-{}", end - 1);
                    let mut response = get(&header.url, Some(&range)).await?;
                    if response.status().as_u16() != 206 {
                        return Err(Error::msg("the server does not support partial downloads"));
                    }
                    let mut received = 0u64;
                    while let Some(chunk) = response.chunk().await? {
                        if cancel.load(Ordering::Relaxed) {
                            return Err(Error::Cancelled);
                        }
                        received += chunk.len() as u64;
                        if received > end - start {
                            return Err(Error::msg("the server sent more data than asked"));
                        }
                        file.write_all(&chunk).await?;
                        written += chunk.len() as u64;
                        if last_report.elapsed() >= Duration::from_millis(120) {
                            progress(written, total);
                            last_report = Instant::now();
                        }
                    }
                    if received != end - start {
                        return Err(Error::msg("the server sent an incomplete part"));
                    }
                }
            }
            if last_report.elapsed() >= Duration::from_millis(120) {
                progress(written, total);
                last_report = Instant::now();
            }
        }
        file.flush().await?;
        file.sync_all().await?;
        drop(file);

        let check = partial.clone();
        let sha1 = tokio::task::spawn_blocking(move || sha1_file(&check))
            .await
            .map_err(|e| Error::msg(e.to_string()))??;
        if sha1 != header.sha1 {
            return Err(Error::msg("the updated file does not match its checksum"));
        }
        progress(header.length, total);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a control file for `data` the way zsyncmake does.
    fn make_control(
        data: &[u8],
        block_size: usize,
        hash_lengths: (usize, usize, usize),
    ) -> Vec<u8> {
        let (seq, rsum_bytes, checksum_bytes) = hash_lengths;
        let sha1: String = Sha1::digest(data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let mut out = format!(
            "zsync: 0.6.2\nFilename: New.AppImage\nBlocksize: {block_size}\nLength: {}\n\
             Hash-Lengths: {seq},{rsum_bytes},{checksum_bytes}\nURL: New.AppImage\nSHA-1: {sha1}\n\n",
            data.len()
        )
        .into_bytes();
        for chunk in data.chunks(block_size) {
            let mut block = chunk.to_vec();
            block.resize(block_size, 0);
            let rolling = Rolling::new(&block);
            let rsum = ((u32::from(rolling.a) << 16) | u32::from(rolling.b)).to_be_bytes();
            out.extend_from_slice(&rsum[4 - rsum_bytes..]);
            out.extend_from_slice(&Md4::digest(&block)[..checksum_bytes]);
        }
        out
    }

    fn noise(len: usize, seed: u32) -> Vec<u8> {
        let mut state = seed;
        (0..len)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 24) as u8
            })
            .collect()
    }

    fn rebuild(control: &Control, old: &[u8], new_remote: &[u8]) -> (Vec<u8>, usize) {
        let mut padded = old.to_vec();
        padded.resize(old.len() + 2 * control.header.block_size, 0);
        let found = find_blocks(control, &padded, old.len(), &AtomicBool::new(false));
        let mut out = Vec::new();
        let mut fetched = 0;
        for piece in pieces(&control.header, &found) {
            match piece {
                Piece::Local { from, len } => out.extend_from_slice(&padded[from..from + len]),
                Piece::Remote { start, end } => {
                    out.extend_from_slice(&new_remote[start as usize..end as usize]);
                    fetched += (end - start) as usize;
                }
            }
        }
        (out, fetched)
    }

    #[test]
    fn rolling_matches_a_fresh_checksum() {
        let data = noise(300, 7);
        let mut rolling = Rolling::new(&data[0..64]);
        for offset in 1..200 {
            rolling.roll(data[offset - 1], data[offset + 63], 64);
            let fresh = Rolling::new(&data[offset..offset + 64]);
            assert_eq!((rolling.a, rolling.b), (fresh.a, fresh.b));
        }
    }

    #[test]
    fn header_resolves_relative_urls() {
        let control = make_control(b"hello", 2048, (2, 2, 5));
        let (header, _) = parse_header(&control, "https://example.org/dl/App.zsync").unwrap();
        assert_eq!(header.url, "https://example.org/dl/New.AppImage");
        assert_eq!(header.length, 5);
        assert_eq!(
            (header.seq_matches, header.rsum_bytes, header.checksum_bytes),
            (2, 2, 5)
        );
    }

    #[test]
    fn delta_reuses_shifted_blocks() {
        for lengths in [(2, 2, 5), (1, 4, 16), (2, 3, 4)] {
            let old = noise(40_000, 1);
            // Insert bytes near the start and change a slice in the middle,
            // so every later block moves to an unaligned offset.
            let mut new = noise(37, 2);
            new.extend_from_slice(&old[..20_000]);
            new.extend_from_slice(&noise(3_000, 3));
            new.extend_from_slice(&old[23_000..]);
            let control = parse(&make_control(&new, 512, lengths), "https://x/y.zsync").unwrap();
            let (rebuilt, fetched) = rebuild(&control, &old, &new);
            assert_eq!(rebuilt, new, "hash lengths {lengths:?}");
            assert!(fetched < 6_000, "fetched {fetched} bytes with {lengths:?}");
        }
    }

    #[test]
    fn unrelated_old_file_fetches_everything() {
        let new = noise(10_000, 4);
        let control = parse(&make_control(&new, 1024, (2, 2, 5)), "https://x/y.zsync").unwrap();
        let (rebuilt, fetched) = rebuild(&control, &noise(9_000, 5), &new);
        assert_eq!(rebuilt, new);
        assert_eq!(fetched, new.len());
    }

    #[test]
    fn identical_file_fetches_nothing() {
        let new = noise(10_001, 6);
        let control = parse(&make_control(&new, 1024, (2, 2, 5)), "https://x/y.zsync").unwrap();
        let (rebuilt, fetched) = rebuild(&control, &new, &new);
        assert_eq!(rebuilt, new);
        assert_eq!(fetched, 0);
    }
}
