//! Reads the `tar.gz` archives that [`super::archive()`] writes, so a release can check an archive
//! that another machine built before it ships it.

use std::error::Error;
use std::io::Read;

use flate2::bufread::GzDecoder;

use super::BLOCK;

/// One ustar entry: its path, joined from the prefix and name fields, its mode, its type flag,
/// and its bytes.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub mode: u32,
    pub kind: u8,
    pub data: Vec<u8>,
}

/// The entries of a `tar.gz` archive, in order, as [`gunzip`] and [`tar_entries`] read them.
pub fn entries(bytes: &[u8]) -> Result<Vec<Entry>, Box<dyn Error>> {
    tar_entries(&gunzip(bytes)?)
}

/// The bytes of `bytes`, which must be one whole gzip member, whose checksum `flate2` checks,
/// with nothing after it.
pub fn gunzip(bytes: &[u8]) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut tar = Vec::new();
    let mut gzip = GzDecoder::new(bytes);
    gzip.read_to_end(&mut tar)?;
    if !gzip.into_inner().is_empty() {
        return Err("bytes follow the gzip stream".into());
    }
    Ok(tar)
}

/// The entries of the ustar archive `tar`, in order. Each tar header's checksum must match its
/// bytes, and the entries must end with two zero blocks and only zeros after them, as a standard
/// `tar` reader requires.
pub fn tar_entries(tar: &[u8]) -> Result<Vec<Entry>, Box<dyn Error>> {
    let mut entries = Vec::new();
    let mut at = 0;
    loop {
        let header = tar
            .get(at..at + BLOCK)
            .ok_or("the archive ends without an end-of-archive block")?;
        if header.iter().all(|byte| *byte == 0) {
            let end = tar.get(at..).unwrap_or_default();
            if end.len() < 2 * BLOCK || end.iter().any(|byte| *byte != 0) {
                return Err("the archive doesn't end with two zero blocks".into());
            }
            return Ok(entries);
        }
        if header[257..265] != *b"ustar\x0000" {
            return Err(format!(
                "the header of {} isn't a POSIX ustar header",
                field(&header[..100])
            )
            .into());
        }
        let (name, prefix) = (field(&header[..100]), field(&header[345..500]));
        // The checksum sums the header's bytes with its own field read as spaces.
        let sum: u64 = header
            .iter()
            .enumerate()
            .map(|(at, byte)| {
                u64::from(if (148..156).contains(&at) {
                    b' '
                } else {
                    *byte
                })
            })
            .sum();
        let recorded = octal(&header[148..156])?;
        if sum != recorded {
            return Err(format!(
                "the header of {name} has checksum {recorded:o}, but its bytes sum to {sum:o}"
            )
            .into());
        }
        let size = usize::try_from(octal(&header[124..136])?)?;
        let start = at + BLOCK;
        let data = tar
            .get(start..start + size)
            .ok_or_else(|| format!("the entry {name} ends past the archive"))?;
        entries.push(Entry {
            path: if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            },
            mode: u32::try_from(octal(&header[100..108])?)?,
            kind: header[156],
            data: data.to_vec(),
        });
        at = start + size.next_multiple_of(BLOCK);
    }
}

/// A NUL-terminated text field of a header.
fn field(raw: &[u8]) -> String {
    let end = raw.iter().position(|byte| *byte == 0).unwrap_or(raw.len());
    String::from_utf8_lossy(&raw[..end]).into_owned()
}

/// A NUL- or space-terminated octal number field of a header.
fn octal(raw: &[u8]) -> Result<u64, Box<dyn Error>> {
    let text = field(raw);
    Ok(u64::from_str_radix(text.trim(), 8)
        .map_err(|error| format!("the header field {text:?} is not an octal number: {error}"))?)
}
