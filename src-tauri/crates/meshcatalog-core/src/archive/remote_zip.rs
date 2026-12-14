//! Bounded, read-only inspection of a single remote ZIP revision.

use std::{
    borrow::Cow,
    io::{self, BufRead, Read},
};

use flate2::bufread::DeflateDecoder;

use crate::{
    db::assets::read_bounded, dropbox::RemoteRangeReader, error::IpcError,
    scanner::exclusions::is_excluded,
};

const MIB: u64 = 1024 * 1024;
const VIEWER_WINDOW: u64 = 16 * MIB;
pub(crate) const MIN_BUDGET_ARCHIVE: u64 = 500_000_000;
// Include the Zip64 locator even with the longest possible EOCD comment.
const TAIL: u64 = 65_536 + 22 + 20;
const MAX_DIRECTORY: u64 = 64 * MIB;
const CORRUPT: RemoteZipError = RemoteZipError::Asset(IpcError::CorruptMeshOrAsset);

#[derive(Debug, thiserror::Error)]
pub enum RemoteZipError {
    #[error("Analisi archivio Dropbox parziale: raggiunto il limite di banda automatica.")]
    BudgetExceeded,
    #[error(
        "Analisi archivio Dropbox parziale: limite di banda già riservato per questa revisione."
    )]
    BudgetAlreadyReserved,
    #[error("La directory dell’archivio Dropbox supera il limite di sicurezza.")]
    DirectoryTooLarge,
    #[error("Il membro ZIP supera il limite di sicurezza.")]
    EntryTooLarge,
    #[error("Metodo di compressione ZIP non supportato.")]
    UnsupportedCompression,
    #[error(transparent)]
    Asset(#[from] IpcError),
}

type Result<T> = std::result::Result<T, RemoteZipError>;

#[derive(Debug)]
pub struct RemoteZipEntry {
    pub path: String,
    pub size: u64,
    pub compressed_size: u64,
    pub offset: u64,
    pub method: u16,
    crc: u32,
    directory_offset: u64,
    name_len: u16,
    pub(crate) has_backslash: bool,
}

struct Window {
    offset: u64,
    bytes: Vec<u8>,
}

impl Window {
    fn end(&self) -> u64 {
        self.offset + self.bytes.len() as u64
    }
}

pub struct RemoteZip<'a> {
    reader: &'a dyn RemoteRangeReader,
    remaining: u64,
    windows: Vec<Window>,
    stream_window: u64,
    charge: Option<&'a dyn Fn(u64) -> std::result::Result<bool, IpcError>>,
}

impl<'a> RemoteZip<'a> {
    pub fn for_indexing(reader: &'a dyn RemoteRangeReader) -> Self {
        let len = reader.content_len();
        let remaining = if len >= MIN_BUDGET_ARCHIVE {
            (len - 1) / 50
        } else {
            u64::MAX
        };
        Self {
            stream_window: MIB,
            ..Self::for_viewer(reader, remaining)
        }
    }

    pub(crate) fn for_viewer(reader: &'a dyn RemoteRangeReader, remaining: u64) -> Self {
        Self {
            reader,
            remaining,
            windows: Vec::new(),
            stream_window: VIEWER_WINDOW,
            charge: None,
        }
    }

    pub(crate) fn with_charge(
        mut self,
        charge: &'a dyn Fn(u64) -> std::result::Result<bool, IpcError>,
    ) -> Self {
        self.charge = Some(charge);
        self
    }

    // Reserve all missing bytes before requesting any of them. A failed transfer also consumes its
    // reservation, because the transport may have read part of a truncated response.
    fn read(&mut self, start: u64, end: u64) -> Result<Cow<'_, [u8]>> {
        if start > end || end > self.reader.content_len() {
            return Err(CORRUPT);
        }
        if start == end {
            return Ok(Cow::Borrowed(&[]));
        }
        let gaps = self.missing_ranges(start, end);
        let transfer: u64 = gaps.iter().map(|g| g.end - g.start).sum();
        self.remaining = self
            .remaining
            .checked_sub(transfer)
            .ok_or(RemoteZipError::BudgetExceeded)?;
        if let Some(w) = self
            .windows
            .iter()
            .find(|w| w.offset <= start && w.end() >= end)
        {
            return Ok(Cow::Borrowed(
                &w.bytes[(start - w.offset) as usize..(end - w.offset) as usize],
            ));
        }
        if transfer == end - start {
            return self.fetch(start..end).map(Cow::Owned);
        }
        let mut output = Vec::with_capacity((end - start) as usize);
        let mut position = start;
        for gap in gaps {
            self.copy_cached(&mut output, position, gap.start);
            position = gap.end;
            output.extend_from_slice(&self.fetch(gap)?);
        }
        self.copy_cached(&mut output, position, end);
        Ok(Cow::Owned(output))
    }

    fn fetch(&self, gap: std::ops::Range<u64>) -> Result<Vec<u8>> {
        if let Some(charge) = self.charge {
            if !charge(gap.end - gap.start)? {
                return Err(RemoteZipError::BudgetExceeded);
            }
        }
        let bytes = self.reader.read_range(gap.start, gap.end - 1)?;
        if bytes.len() as u64 != gap.end - gap.start {
            return Err(CORRUPT);
        }
        Ok(bytes)
    }

    fn missing_ranges(&self, start: u64, end: u64) -> Vec<std::ops::Range<u64>> {
        let mut position = start;
        let mut gaps = Vec::new();
        for w in &self.windows {
            if w.end() <= position {
                continue;
            }
            if w.offset >= end {
                break;
            }
            if w.offset > position {
                gaps.push(position..w.offset);
            }
            position = w.end().min(end);
        }
        if position < end {
            gaps.push(position..end);
        }
        gaps
    }

    fn copy_cached(&self, out: &mut Vec<u8>, start: u64, end: u64) {
        for w in &self.windows {
            let a = start.max(w.offset);
            let b = end.min(w.end());
            if a < b {
                out.extend_from_slice(&w.bytes[(a - w.offset) as usize..(b - w.offset) as usize]);
            }
        }
    }

    fn cache(&mut self, start: u64, end: u64) -> Result<()> {
        if let Cow::Owned(bytes) = self.read(start, end)? {
            self.remember(Window {
                offset: start,
                bytes,
            });
        }
        Ok(())
    }

    fn remember(&mut self, mut window: Window) {
        let index = self.windows.partition_point(|w| w.end() <= window.offset);
        if let Some(previous) = self.windows.get(index).filter(|w| w.offset < window.offset) {
            if previous.end() >= window.end() {
                return;
            }
            let overlap = (previous.end() - window.offset) as usize;
            self.windows[index]
                .bytes
                .extend_from_slice(&window.bytes[overlap..]);
        } else {
            while let Some(next) = self.windows.get(index).filter(|w| w.offset < window.end()) {
                if next.end() > window.end() {
                    window
                        .bytes
                        .extend_from_slice(&next.bytes[(window.end() - next.offset) as usize..]);
                }
                self.windows.remove(index);
            }
            self.windows.insert(index, window);
            return;
        }
        while index + 1 < self.windows.len()
            && self.windows[index + 1].offset < self.windows[index].end()
        {
            let next = self.windows.remove(index + 1);
            let current = &mut self.windows[index];
            let overlap = (current.end() - next.offset) as usize;
            current
                .bytes
                .extend_from_slice(next.bytes.get(overlap..).unwrap_or_default());
        }
    }

    pub fn inspect(&mut self) -> Result<Vec<RemoteZipEntry>> {
        let len = self.reader.content_len();
        let tail_offset = len.saturating_sub(TAIL);
        self.cache(tail_offset, len)?;
        let tail = self.read(tail_offset, len)?;
        let (eocd, locator) = (0..=tail.len().checked_sub(22).ok_or(CORRUPT)?)
            .rev()
            .find_map(|at| {
                let e = &tail[at..];
                if !e.starts_with(b"PK\x05\x06") || usize::from(u16_at(e, 20)) > e.len() - 22 {
                    return None;
                }
                let locator = at
                    .checked_sub(20)
                    .map(|p| &tail[p..at])
                    .filter(|l| l.starts_with(b"PK\x06\x07"));
                // OPC may replace every disk/count field with a Zip64 sentinel.
                if locator.is_none() {
                    let size = u64::from(u32_at(e, 12));
                    let end = u64::from(u32_at(e, 16)) + size;
                    let position = tail_offset + at as u64;
                    if u16_at(e, 4) != 0
                        || u16_at(e, 6) != 0
                        || u16_at(e, 8) != u16_at(e, 10)
                        || u64::from(u16_at(e, 10)) > size / 46
                        || end > position
                        || (size == 0 && end != position)
                    {
                        return None;
                    }
                }
                Some((at, locator))
            })
            .ok_or(CORRUPT)?;
        let eocd_offset = tail_offset + eocd as u64;
        let e = &tail[eocd..];
        let (offset, size, count, directory_limit) = if let Some(locator) = locator {
            if u32_at(locator, 4) != 0 || u32_at(locator, 16) > 1 {
                return Err(CORRUPT);
            }
            let zip64 = u64_at(locator, 8);
            let locator_offset = eocd_offset - 20;
            let end = zip64
                .checked_add(56)
                .filter(|&end| end <= locator_offset)
                .ok_or(CORRUPT)?;
            self.cache(zip64, end)?;
            let record = self.read(zip64, end)?;
            if !record.starts_with(b"PK\x06\x06")
                || u64_at(&record, 4) < 44
                || u64_at(&record, 4)
                    .checked_add(zip64)
                    .and_then(|v| v.checked_add(12))
                    != Some(locator_offset)
                || u32_at(&record, 16) != 0
                || u32_at(&record, 20) != 0
                || u64_at(&record, 24) != u64_at(&record, 32)
            {
                return Err(CORRUPT);
            }
            (
                u64_at(&record, 48),
                u64_at(&record, 40),
                u64_at(&record, 32),
                zip64,
            )
        } else {
            (
                u64::from(u32_at(e, 16)),
                u64::from(u32_at(e, 12)),
                u64::from(u16_at(e, 10)),
                eocd_offset,
            )
        };
        let end = offset
            .checked_add(size)
            .filter(|&end| end <= directory_limit)
            .ok_or(CORRUPT)?;
        if count > size / 46 {
            return Err(CORRUPT);
        }
        if size > MAX_DIRECTORY {
            let missing: u64 = self
                .missing_ranges(offset, end)
                .iter()
                .map(|gap| gap.end - gap.start)
                .sum();
            return Err(if missing > self.remaining {
                RemoteZipError::BudgetExceeded
            } else {
                RemoteZipError::DirectoryTooLarge
            });
        }
        self.cache(offset, end)?;
        let cd = self.read(offset, end)?;
        parse_directory(&cd, count, offset)
    }

    pub fn extract(&mut self, entry: &RemoteZipEntry, max_bytes: u64) -> Result<Vec<u8>> {
        self.extract_at(
            entry.offset,
            entry.compressed_size,
            entry.method,
            max_bytes,
            Some((entry.size, entry.crc)),
        )
    }

    // Stop at the cached ZIP tail rather than allocating a second window to join it
    // to the last network response. The first read must include the fixed header.
    fn stream_end(&self, start: u64, end: u64, minimum: u64) -> u64 {
        let end = start.saturating_add(self.stream_window).min(end);
        self.windows
            .iter()
            .find(|w| w.offset > start && w.offset < end)
            .map_or(end, |w| {
                w.offset.max(start.saturating_add(minimum)).min(end)
            })
    }

    /// Parse a directory member without retaining either compressed or decompressed payloads.
    pub(crate) fn stream_entry<T, E: From<RemoteZipError>>(
        &mut self,
        entry: &RemoteZipEntry,
        max_bytes: u64,
        parse: impl FnOnce(&mut dyn Read) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        check_member(
            entry.method,
            entry.compressed_size,
            Some(entry.size),
            max_bytes,
        )?;
        // Automatic Pass 3 shares this reader and must not prefetch against its Range budget.
        // For the viewer, include the header and filename in the first payload request.
        let first_len = if self.stream_window == VIEWER_WINDOW {
            30 + u64::from(entry.name_len) + entry.compressed_size
        } else {
            30
        };
        let first_end = entry
            .offset
            .checked_add(first_len)
            .ok_or(CORRUPT)?
            .min(entry.directory_offset);
        let first_end = self.stream_end(entry.offset, first_end, 30);
        let mut window = self.read(entry.offset, first_end)?.into_owned();
        let header_len = local_header_len(&window, entry.method)?;
        let start = entry.offset.checked_add(header_len as u64).ok_or(CORRUPT)?;
        let end = start
            .checked_add(entry.compressed_size)
            .filter(|&end| end <= entry.directory_offset)
            .ok_or(CORRUPT)?;
        window.truncate((end - entry.offset) as usize);
        let mut input = EntryRange {
            zip: self,
            offset: first_end.max(start),
            end,
            consumed: header_len.min(window.len()),
            window,
            error: None,
        };
        let result = if entry.method == 0 {
            parse_verified(&mut input, entry, parse)
        } else {
            // OPC streams may include alignment bytes after BFINAL. Verify output, not padding.
            parse_verified(&mut DeflateDecoder::new(&mut input), entry, parse)
        };
        match input.error {
            Some(error) => Err(error.into()),
            None => result,
        }
    }

    pub(crate) fn extract_at(
        &mut self,
        offset: u64,
        compressed_size: u64,
        method: u16,
        max_bytes: u64,
        expected: Option<(u64, u32)>,
    ) -> Result<Vec<u8>> {
        check_member(
            method,
            compressed_size,
            expected.map(|(len, _)| len),
            max_bytes,
        )?;
        let limit = self.reader.content_len();
        let minimum_end = offset
            .checked_add(30)
            .and_then(|v| v.checked_add(compressed_size))
            .filter(|&end| end <= limit)
            .ok_or(CORRUPT)?;
        let first_end = minimum_end.saturating_add(512).min(limit);
        let mut window = self.read(offset, first_end)?;
        let header = local_header_len(&window, method)?;
        let end = offset
            .checked_add(header as u64)
            .and_then(|v| v.checked_add(compressed_size))
            .filter(|&end| end <= limit)
            .ok_or(CORRUPT)?;
        if end > first_end {
            let mut owned = window.into_owned();
            owned.extend_from_slice(&self.read(first_end, end)?);
            window = Cow::Owned(owned);
        }
        let payload_end = header + compressed_size as usize;
        let payload = &window[header..payload_end];
        let expected = if expected.is_some() || u16_at(&window, 6) & 8 != 0 {
            expected // Data descriptors can leave zeroes in the local header.
        } else {
            let len = u32_at(&window, 22);
            let len = if len == u32::MAX {
                let extra_start = 30 + usize::from(u16_at(&window, 26));
                zip64_value(&mut zip64_extra(&window[extra_start..header])?, len)?
            } else {
                u64::from(len)
            };
            Some((len, u32_at(&window, 14)))
        };
        let mut verify_padding = false;
        let bytes = if method == 0 {
            decode(payload, expected, max_bytes)?
        } else {
            let mut decoder = DeflateDecoder::new(payload);
            let bytes = decode(&mut decoder, expected, max_bytes)?;
            verify_padding = expected.is_none() && decoder.total_in() < compressed_size;
            bytes
        };
        // Reuse padding that may be the beginning of another member; retain no raw payload.
        if payload_end < window.len() && matches!(window, Cow::Owned(_)) {
            let bytes = window[payload_end..].to_vec();
            self.remember(Window { offset: end, bytes });
        }
        if verify_padding {
            // Stored member coordinates lack the directory CRC. Verify the
            // descriptor after the payload before accepting alignment bytes.
            let descriptor = self.read(end, end.saturating_add(24).min(limit))?;
            verify_descriptor(&descriptor, compressed_size, &bytes)?;
        }
        Ok(bytes)
    }
}

fn verify_descriptor(data: &[u8], compressed: u64, bytes: &[u8]) -> Result<()> {
    let crc = crc32fast::hash(bytes);
    let size = bytes.len() as u64;
    let matches = |d: &[u8]| {
        d.len() >= 12
            && u32_at(d, 0) == crc
            && ((u64::from(u32_at(d, 4)) == compressed && u64::from(u32_at(d, 8)) == size)
                || (d.len() >= 20 && u64_at(d, 4) == compressed && u64_at(d, 12) == size))
    };
    if matches(data) || data.strip_prefix(b"PK\x07\x08").is_some_and(matches) {
        Ok(())
    } else {
        Err(CORRUPT)
    }
}

fn local_header_len(header: &[u8], method: u16) -> Result<usize> {
    if header.len() < 30
        || !header.starts_with(b"PK\x03\x04")
        || u16_at(header, 6) & 1 != 0
        || u16_at(header, 8) != method
    {
        return Err(CORRUPT);
    }
    Ok(30 + usize::from(u16_at(header, 26)) + usize::from(u16_at(header, 28)))
}

fn check_member(method: u16, compressed: u64, size: Option<u64>, max: u64) -> Result<()> {
    if !matches!(method, 0 | 8) {
        return Err(RemoteZipError::UnsupportedCompression);
    }
    if size.is_some_and(|len| len > max)
        || compressed > max.saturating_add(MIB)
        || (method == 0 && compressed > max)
    {
        return Err(RemoteZipError::EntryTooLarge);
    }
    Ok(())
}

struct EntryRange<'a, 'r> {
    zip: &'a mut RemoteZip<'r>,
    offset: u64,
    end: u64,
    window: Vec<u8>,
    consumed: usize,
    error: Option<RemoteZipError>,
}

impl Read for EntryRange<'_, '_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let input = self.fill_buf()?;
        let n = input.len().min(out.len());
        out[..n].copy_from_slice(&input[..n]);
        self.consume(n);
        Ok(n)
    }
}

impl BufRead for EntryRange<'_, '_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.consumed == self.window.len() && self.offset < self.end {
            // Release the previous allocation before fetching another full window.
            self.window = Vec::new();
            let next = self.zip.stream_end(self.offset, self.end, 0);
            self.window = match self.zip.read(self.offset, next) {
                Ok(bytes) => bytes.into_owned(),
                Err(error) => {
                    self.error = Some(error);
                    return Err(io::Error::other("ZIP range read failed"));
                }
            };
            self.offset = next;
            self.consumed = 0;
        }
        Ok(&self.window[self.consumed..])
    }

    fn consume(&mut self, amount: usize) {
        self.consumed += amount;
    }
}

pub(crate) struct CheckedEntry<R> {
    source: R,
    remaining: u64,
    crc: crc32fast::Hasher,
}

impl<R> CheckedEntry<R> {
    pub(crate) fn new(source: R, size: u64) -> Self {
        Self {
            source,
            remaining: size,
            crc: crc32fast::Hasher::new(),
        }
    }

    pub(crate) fn matches(self, crc: u32) -> bool {
        self.remaining == 0 && self.crc.finalize() == crc
    }
}

impl<R: Read> Read for CheckedEntry<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let max = out.len().min(
            self.remaining
                .saturating_add(1)
                .try_into()
                .unwrap_or(usize::MAX),
        );
        let n = self.source.read(&mut out[..max])?;
        self.remaining = self.remaining.checked_sub(n as u64).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "ZIP member exceeds declared length",
            )
        })?;
        self.crc.update(&out[..n]);
        Ok(n)
    }
}

fn parse_verified<T, E: From<RemoteZipError>>(
    source: impl Read,
    entry: &RemoteZipEntry,
    parse: impl FnOnce(&mut dyn Read) -> std::result::Result<T, E>,
) -> std::result::Result<T, E> {
    let mut checked = CheckedEntry::new(source, entry.size);
    let result = parse(&mut checked)?;
    if checked.read(&mut [0]).map_err(|_| CORRUPT)? != 0 || !checked.matches(entry.crc) {
        return Err(CORRUPT.into());
    }
    Ok(result)
}

/// Inspect just the directory of a remote ZIP with the automatic archive budget.
pub fn inspect_remote_zip(reader: &dyn RemoteRangeReader) -> Result<Vec<RemoteZipEntry>> {
    RemoteZip::for_indexing(reader).inspect()
}

/// Extract one member by its coordinates. This is for explicitly authorized reads, not Pass 2.
pub fn extract_remote_zip_entry(
    reader: &dyn RemoteRangeReader,
    offset: u64,
    csize: u64,
    method: u16,
    max_uncompressed_bytes: u64,
) -> Result<Vec<u8>> {
    let mut zip = RemoteZip::for_viewer(reader, u64::MAX);
    zip.extract_at(offset, csize, method, max_uncompressed_bytes, None)
}

fn decode(mut reader: impl Read, expected: Option<(u64, u32)>, max: u64) -> Result<Vec<u8>> {
    if let Some((size, crc)) = expected {
        if size > max {
            return Err(RemoteZipError::EntryTooLarge);
        }
        let bytes = read_bounded(reader, size, max)?;
        if crc32fast::hash(&bytes) != crc {
            return Err(CORRUPT);
        }
        return Ok(bytes);
    }
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take(max.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| CORRUPT)?;
    if bytes.len() as u64 > max {
        return Err(RemoteZipError::EntryTooLarge);
    }
    Ok(bytes)
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(b[at..at + 2].try_into().unwrap())
}
fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

fn zip64_value(extra: &mut &[u8], value: u32) -> Result<u64> {
    if value != u32::MAX {
        return Ok(u64::from(value));
    }
    let (value, rest) = extra.split_at_checked(8).ok_or(CORRUPT)?;
    *extra = rest;
    Ok(u64_at(value, 0))
}

fn zip64_extra(mut extra: &[u8]) -> Result<&[u8]> {
    while !extra.is_empty() {
        let (header, rest) = extra.split_at_checked(4).ok_or(CORRUPT)?;
        let (value, remaining) = rest
            .split_at_checked(u16_at(header, 2).into())
            .ok_or(CORRUPT)?;
        if u16_at(header, 0) == 1 {
            return Ok(value);
        }
        extra = remaining;
    }
    Ok(&[])
}

fn entry_name(name: &[u8], utf8: bool) -> Result<String> {
    if utf8 {
        return Ok(std::str::from_utf8(name)
            .map_err(|_| CORRUPT)?
            .replace('\\', "/"));
    }
    const CP437: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■ ";
    Ok(name
        .iter()
        .map(|&b| match b {
            b'\\' => '/',
            0..=127 => char::from(b),
            _ => CP437.chars().nth(usize::from(b - 128)).unwrap(),
        })
        .collect())
}

fn parse_directory(
    mut cd: &[u8],
    count: u64,
    directory_offset: u64,
) -> Result<Vec<RemoteZipEntry>> {
    let mut entries = Vec::new();
    for _ in 0..count {
        let (header, rest) = cd.split_at_checked(46).ok_or(CORRUPT)?;
        if !header.starts_with(b"PK\x01\x02")
            || u16_at(header, 8) & 1 != 0
            || !matches!(u16_at(header, 34), 0 | u16::MAX)
        {
            return Err(CORRUPT);
        }
        let (name, rest) = rest
            .split_at_checked(u16_at(header, 28).into())
            .ok_or(CORRUPT)?;
        let (extra, rest) = rest
            .split_at_checked(u16_at(header, 30).into())
            .ok_or(CORRUPT)?;
        cd = rest.get(u16_at(header, 32) as usize..).ok_or(CORRUPT)?;
        let (size, compressed_size, offset) =
            (u32_at(header, 24), u32_at(header, 20), u32_at(header, 42));
        let disk_sentinel = u16_at(header, 34) == u16::MAX;
        let mut extra = zip64_extra(extra)?;
        // Some writers emit the complete tuple even without 32-bit sentinels.
        let (size, compressed_size, offset) = if extra.len() >= 24 {
            let fields = (u64_at(extra, 0), u64_at(extra, 8), u64_at(extra, 16));
            extra = &extra[24..];
            fields
        } else {
            (
                zip64_value(&mut extra, size)?,
                zip64_value(&mut extra, compressed_size)?,
                zip64_value(&mut extra, offset)?,
            )
        };
        if disk_sentinel && extra.get(..4) != Some(&[0; 4]) {
            return Err(CORRUPT);
        }
        if size > i64::MAX as u64
            || offset
                .checked_add(30)
                .and_then(|v| v.checked_add(compressed_size))
                .is_none_or(|end| end > directory_offset)
        {
            return Err(CORRUPT);
        }
        let name = &name[name.iter().take_while(|&&byte| byte == b'/').count()..];
        let path = entry_name(name, u16_at(header, 8) & (1 << 11) != 0)?;
        let unix_type = u32_at(header, 38) >> 28;
        if (header[5] == 3 && !matches!(unix_type, 0 | 8))
            || path.split('/').any(|p| {
                p.is_empty()
                    || matches!(p, "." | "..")
                    || p.contains(['\0', ':'])
                    || is_excluded(p.as_ref())
            })
        {
            continue;
        }
        entries.push(RemoteZipEntry {
            path,
            size,
            compressed_size,
            offset,
            method: u16_at(header, 10),
            crc: u32_at(header, 16),
            directory_offset,
            name_len: u16_at(header, 28),
            has_backslash: name.contains(&b'\\'),
        });
    }
    if !cd.is_empty()
        && !(cd.starts_with(b"PK\x05\x05")
            && cd.len() >= 6
            && cd.len() == 6 + usize::from(u16_at(cd, 4)))
    {
        return Err(CORRUPT);
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    entries.dedup_by(|a, b| a.path == b.path);
    Ok(entries)
}
