//! Writes and reads the `zip` archive of a Windows release.
//!
//! The writer uses only the parts of the format that every `zip` reader supports: one disk, no
//! encryption, no data descriptors, no ZIP64 fields, and stored directories and deflated files.
//! Every entry has the earliest time a `zip` header holds, 1980-01-01 00:00, so the same files
//! always give the same bytes.

use std::error::Error;
use std::io::Write;

use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc, Decompress, FlushDecompress, Status};

const LOCAL: u32 = 0x0403_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const END: u32 = 0x0605_4b50;
const LOCAL_LENGTH: usize = 30;
const CENTRAL_LENGTH: usize = 46;
const END_LENGTH: usize = 22;
/// The format version a reader needs for deflate and directories, 2.0.
const VERSION: u16 = 20;
const STORED: u16 = 0;
const DEFLATED: u16 = 8;
/// 1980-01-01 in the MS-DOS date format: day 1, month 1, year 0 from 1980.
const DATE: u16 = (1 << 5) | 1;
/// The MS-DOS directory attribute.
const DIRECTORY: u32 = 0x10;
/// The MS-DOS attribute of a volume label, which is no file.
const VOLUME_LABEL: u32 = 0x08;
/// The host systems of "version made by" whose external attributes the reader knows.
const MS_DOS: u8 = 0;
const UNIX: u8 = 3;
/// The Unix file type bits of a mode, and the types of a directory and a regular file.
const UNIX_TYPE: u32 = 0o170_000;
const UNIX_DIRECTORY: u32 = 0o040_000;
const UNIX_FILE: u32 = 0o100_000;
/// The extra field in which Info-ZIP records a Unicode path, which an extractor can use in
/// place of the entry's name.
const UNICODE_PATH: u16 = 0x7075;

/// One entry: its path, with a trailing `/` for a directory, and its bytes.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub data: Vec<u8>,
}

/// Writes `entries` in order, each directory stored and each file deflated.
pub fn write(entries: &[Entry]) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut zip = Vec::new();
    let mut central = Vec::new();
    for entry in entries {
        let directory = entry.path.ends_with('/');
        let (method, data) = if directory {
            (STORED, entry.data.clone())
        } else {
            let mut deflate = DeflateEncoder::new(Vec::new(), Compression::best());
            deflate.write_all(&entry.data)?;
            (DEFLATED, deflate.finish()?)
        };
        let mut crc = Crc::new();
        crc.update(&entry.data);
        let header = Header {
            method,
            crc: crc.sum(),
            compressed: u32::try_from(data.len())?,
            size: u32::try_from(entry.data.len())?,
            name: entry.path.as_bytes(),
        };
        let offset = u32::try_from(zip.len())?;
        header.local(&mut zip)?;
        zip.extend_from_slice(&data);
        header.central(&mut central, if directory { DIRECTORY } else { 0 }, offset)?;
    }
    let count = u16::try_from(entries.len())?;
    let (size, offset) = (u32::try_from(central.len())?, u32::try_from(zip.len())?);
    zip.extend_from_slice(&central);
    put32(&mut zip, END);
    for value in [0, 0, count, count] {
        put16(&mut zip, value);
    }
    put32(&mut zip, size);
    put32(&mut zip, offset);
    put16(&mut zip, 0);
    Ok(zip)
}

/// The fields that a local header and its central directory header share.
struct Header<'a> {
    method: u16,
    crc: u32,
    compressed: u32,
    size: u32,
    name: &'a [u8],
}

impl Header<'_> {
    /// Appends the fields from the version needed through the name length, then a zero extra
    /// field length.
    fn common(&self, out: &mut Vec<u8>) -> Result<(), Box<dyn Error>> {
        for value in [VERSION, 0, self.method, 0, DATE] {
            put16(out, value);
        }
        for value in [self.crc, self.compressed, self.size] {
            put32(out, value);
        }
        put16(out, u16::try_from(self.name.len())?);
        put16(out, 0);
        Ok(())
    }

    fn local(&self, out: &mut Vec<u8>) -> Result<(), Box<dyn Error>> {
        put32(out, LOCAL);
        self.common(out)?;
        out.extend_from_slice(self.name);
        Ok(())
    }

    fn central(
        &self,
        out: &mut Vec<u8>,
        attributes: u32,
        offset: u32,
    ) -> Result<(), Box<dyn Error>> {
        put32(out, CENTRAL);
        // Made by version 2.0 on MS-DOS, whose attributes the external attributes hold.
        put16(out, VERSION);
        self.common(out)?;
        // No comment, disk 0, and no internal attributes.
        for value in [0, 0, 0] {
            put16(out, value);
        }
        put32(out, attributes);
        put32(out, offset);
        out.extend_from_slice(self.name);
        Ok(())
    }
}

fn put16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// The entries of a `zip` archive, in the order of its central directory. The archive must end
/// with an end-of-central-directory record without a comment, on one disk. The entries must
/// start at the first byte and follow each other with nothing between them, in the central
/// directory's order, and the central directory must follow the last one. Each local header
/// must match its central directory header, and each entry must be stored or deflated, without
/// encryption or a data descriptor, and inflate to its recorded size and CRC-32. The external
/// attributes must make a name that ends with `/` a directory and any other name a regular file,
/// and no extra field may record another path for the entry.
pub fn entries(bytes: &[u8]) -> Result<Vec<Entry>, Box<dyn Error>> {
    let end = bytes
        .len()
        .checked_sub(END_LENGTH)
        .ok_or("the archive is shorter than an end-of-central-directory record")?;
    let record = &bytes[end..];
    if u32_at(record, 0)? != END {
        return Err("the archive doesn't end with an end-of-central-directory record".into());
    }
    let count = u16_at(record, 10)?;
    if u16_at(record, 4)? != 0 || u16_at(record, 6)? != 0 || u16_at(record, 8)? != count {
        return Err("the archive spans more than one disk".into());
    }
    if u16_at(record, 20)? != 0 {
        return Err("the archive has a comment".into());
    }
    let central_start = usize::try_from(u32_at(record, 16)?)?;
    if central_start + usize::try_from(u32_at(record, 12)?)? != end {
        return Err(
            "the central directory doesn't end at the end-of-central-directory record".into(),
        );
    }
    let mut entries = Vec::new();
    let (mut at, mut central) = (0, central_start);
    for _ in 0..count {
        if u32_at(bytes, central)? != CENTRAL {
            return Err("a central directory header has the wrong signature".into());
        }
        let name_length = usize::from(u16_at(bytes, central + 28)?);
        let skipped =
            usize::from(u16_at(bytes, central + 30)?) + usize::from(u16_at(bytes, central + 32)?);
        let name = slice(bytes, central + CENTRAL_LENGTH, name_length)?;
        let path = String::from_utf8_lossy(name).into_owned();
        if u16_at(bytes, central + 34)? != 0 {
            return Err(format!("{path} starts on another disk").into());
        }
        check_kind(bytes, central, &path)?;
        check_extra(
            slice(
                bytes,
                central + CENTRAL_LENGTH + name_length,
                usize::from(u16_at(bytes, central + 30)?),
            )?,
            &path,
        )?;
        if usize::try_from(u32_at(bytes, central + 42)?)? != at {
            return Err(format!("{path} doesn't start where the entry before it ends").into());
        }
        let shared = slice(bytes, central + 6, 22)?;
        let local_name_length = usize::from(u16_at(bytes, at + 26)?);
        if u32_at(bytes, at)? != LOCAL
            || slice(bytes, at + 4, 22)? != shared
            || slice(bytes, at + LOCAL_LENGTH, local_name_length)? != name
        {
            return Err(format!(
                "the local header of {path} doesn't match its central directory header"
            )
            .into());
        }
        check_extra(
            slice(
                bytes,
                at + LOCAL_LENGTH + local_name_length,
                usize::from(u16_at(bytes, at + 28)?),
            )?,
            &path,
        )?;
        let data = read(bytes, at, &path)?;
        at += LOCAL_LENGTH
            + local_name_length
            + usize::from(u16_at(bytes, at + 28)?)
            + usize::try_from(u32_at(bytes, at + 18)?)?;
        central += CENTRAL_LENGTH + name_length + skipped;
        entries.push(Entry { path, data });
    }
    if at != central_start || central != end {
        return Err("bytes lie between the entries and the central directory, or inside it".into());
    }
    Ok(entries)
}

/// Checks that the external attributes of the central directory header at `central` make
/// `path` a directory when it ends with `/` and a regular file otherwise, so an extractor
/// writes what the reader reports and no symbolic link.
fn check_kind(bytes: &[u8], central: usize, path: &str) -> Result<(), Box<dyn Error>> {
    let directory = path.ends_with('/');
    let host = u16_at(bytes, central + 4)?.to_be_bytes()[0];
    let attributes = u32_at(bytes, central + 38)?;
    let matches = match host {
        MS_DOS => attributes & VOLUME_LABEL == 0 && (attributes & DIRECTORY != 0) == directory,
        UNIX => {
            let kind = (attributes >> 16) & UNIX_TYPE;
            kind == if directory { UNIX_DIRECTORY } else { UNIX_FILE }
        }
        _ => {
            return Err(format!(
                "{path} was made on host system {host}, whose attributes the reader doesn't know"
            )
            .into());
        }
    };
    if matches {
        Ok(())
    } else {
        Err(format!(
            "{path} has external attributes {attributes:#010x}, which don't make it a {}",
            if directory {
                "directory"
            } else {
                "regular file"
            }
        )
        .into())
    }
}

/// Checks that the extra fields of `path`'s header record no other path for it.
fn check_extra(mut extra: &[u8], path: &str) -> Result<(), Box<dyn Error>> {
    while !extra.is_empty() {
        let id = u16_at(extra, 0)?;
        let length = usize::from(u16_at(extra, 2)?);
        if id == UNICODE_PATH {
            return Err(format!(
                "{path} has a Unicode path extra field, which an extractor can use in place of its name"
            )
            .into());
        }
        extra = extra
            .get(4 + length..)
            .ok_or_else(|| format!("an extra field of {path} ends past its header"))?;
    }
    Ok(())
}

/// Reads and checks the data of the entry whose local header starts at `at`.
fn read(bytes: &[u8], at: usize, path: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let (flags, method) = (u16_at(bytes, at + 6)?, u16_at(bytes, at + 8)?);
    if flags != 0 {
        return Err(format!(
            "{path} has general purpose flags {flags:#06x}, such as encryption or a data descriptor"
        )
        .into());
    }
    let crc = u32_at(bytes, at + 14)?;
    let compressed = usize::try_from(u32_at(bytes, at + 18)?)?;
    let size = usize::try_from(u32_at(bytes, at + 22)?)?;
    let start = at
        + LOCAL_LENGTH
        + usize::from(u16_at(bytes, at + 26)?)
        + usize::from(u16_at(bytes, at + 28)?);
    let raw = bytes
        .get(start..start + compressed)
        .ok_or_else(|| format!("the data of {path} ends past the archive"))?;
    let data = match method {
        STORED => raw.to_vec(),
        DEFLATED => inflate(raw, size, path)?,
        _ => {
            return Err(
                format!("{path} uses compression method {method}, not stored or deflate").into(),
            );
        }
    };
    if data.len() > size {
        return Err(
            format!("{path} inflates to more than the {size} bytes its header records").into(),
        );
    }
    let mut sum = Crc::new();
    sum.update(&data);
    if data.len() != size || sum.sum() != crc {
        return Err(format!(
            "{path} holds {} bytes with CRC-32 {:08x}, but its header records {size} bytes with CRC-32 {crc:08x}",
            data.len(),
            sum.sum()
        )
        .into());
    }
    Ok(data)
}

/// Inflates the raw deflate stream `raw` of `path`, whose header records `size` bytes. The
/// stream must end with its final block at the end of `raw`. Inflating stops one byte past
/// `size`, so an entry that inflates to more fails the size check without filling memory.
fn inflate(raw: &[u8], size: usize, path: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut data = Vec::new();
    let mut stream = Decompress::new(false);
    let mut status = Status::Ok;
    // Each step inflates into a 64 KiB chunk, no more than one byte past `size` in all, so a
    // header that records a huge size reserves no memory the data doesn't fill.
    let mut chunk = vec![0; 1 << 16];
    while status != Status::StreamEnd && data.len() <= size {
        let room = (size + 1 - data.len()).min(chunk.len());
        let (before_in, before_out) = (stream.total_in(), stream.total_out());
        let input = usize::try_from(before_in)?;
        status = stream.decompress(&raw[input..], &mut chunk[..room], FlushDecompress::None)?;
        let written = usize::try_from(stream.total_out() - before_out)?;
        data.extend_from_slice(&chunk[..written]);
        if stream.total_in() == before_in && written == 0 {
            break;
        }
    }
    if data.len() > size {
        return Ok(data);
    }
    if status != Status::StreamEnd {
        return Err(format!("the deflate stream of {path} has no final block").into());
    }
    if stream.total_in() != u64::try_from(raw.len())? {
        return Err(format!("the deflate stream of {path} ends before its data").into());
    }
    Ok(data)
}

fn slice(bytes: &[u8], at: usize, length: usize) -> Result<&[u8], Box<dyn Error>> {
    bytes
        .get(at..at + length)
        .ok_or_else(|| "a header ends past the archive".into())
}

fn u16_at(bytes: &[u8], at: usize) -> Result<u16, Box<dyn Error>> {
    let raw = slice(bytes, at, 2)?;
    Ok(u16::from_le_bytes([raw[0], raw[1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, Box<dyn Error>> {
    let raw = slice(bytes, at, 4)?;
    Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

#[cfg(test)]
mod tests {
    use flate2::{Compress, Compression, FlushCompress, Status};

    /// Deflates `data`, ending the stream with its final block when `finish` is true and with
    /// only a sync flush otherwise, so all the data inflates but the stream has no end.
    fn deflate(data: &[u8], finish: bool) -> Vec<u8> {
        let mut stream = Compress::new(Compression::best(), false);
        // Room for data that doesn't compress, which deflate stores in blocks of up to 64 KiB
        // with a few bytes of header each.
        let mut raw = Vec::with_capacity(data.len() + data.len() / 1000 + 1024);
        let flush = if finish {
            FlushCompress::Finish
        } else {
            FlushCompress::Sync
        };
        let status = stream
            .compress_vec(data, &mut raw, flush)
            .expect("the data deflates");
        assert_eq!(
            usize::try_from(stream.total_in()).expect("a size"),
            data.len(),
            "the buffer holds the whole stream"
        );
        assert!(!finish || status == Status::StreamEnd, "the stream ends");
        raw
    }

    #[test]
    fn a_deflate_stream_must_end_with_its_final_block() {
        let data = b"hello hello hello";
        let complete = deflate(data, true);
        assert_eq!(
            super::inflate(&complete, data.len(), "a").expect("a complete stream"),
            data
        );
        let truncated = deflate(data, false);
        assert_eq!(
            super::inflate(&truncated, data.len(), "a")
                .expect_err("a stream without its final block is refused")
                .to_string(),
            "the deflate stream of a has no final block"
        );
        // Data that doesn't compress inflates in several chunks.
        let mut state = 1_u32;
        let noise: Vec<u8> = (0..300_000)
            .map(|_| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                state.to_be_bytes()[0]
            })
            .collect();
        assert_eq!(
            super::inflate(&deflate(&noise, true), noise.len(), "a").expect("a long stream"),
            noise
        );
        let large = vec![b'a'; 200_000];
        let inflated = super::inflate(&deflate(&large, true), 1000, "a")
            .expect("inflating stops past the recorded size");
        assert_eq!(inflated.len(), 1001);
        let mut trailing = complete.clone();
        trailing.push(0);
        assert_eq!(
            super::inflate(&trailing, data.len(), "a")
                .expect_err("bytes after the stream are refused")
                .to_string(),
            "the deflate stream of a ends before its data"
        );
    }
}
