//! Reads a Git pack version 2 or 3 that a client pushes, resolving its deltas.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::Arc;

use azure_double_provider::BODY_LIMIT;
use flate2::{Decompress, FlushDecompress, Status};
use ring::digest::{SHA1_FOR_LEGACY_USE_ONLY, digest};

use crate::commits::hash;

/// A Git object's type name, as its ID hashes it, and its content.
pub(super) type Object = (&'static str, Arc<[u8]>);

/// What an entry's data is: a whole object of a type, or a delta against an earlier entry or an
/// object ID.
enum Base {
    Whole(&'static str),
    Offset(usize),
    Reference(String),
}

/// Returns the pack's objects by ID. A thin pack can name a delta base outside the pack, which
/// `base` looks up among the objects the repository already has.
pub(super) fn unpack(
    pack: &[u8],
    base: &mut impl FnMut(&str) -> Option<Object>,
) -> Result<BTreeMap<String, Object>, &'static str> {
    let (content, checksum) = pack
        .split_last_chunk::<20>()
        .ok_or("the pack is truncated")?;
    if digest(&SHA1_FOR_LEGACY_USE_ONLY, content).as_ref() != checksum {
        return Err("the pack checksum does not match");
    }
    let header = content.get(..12).ok_or("the pack is truncated")?;
    if &header[..4] != b"PACK" || !matches!(header[4..8], [0, 0, 0, 2 | 3]) {
        return Err("the pack has an unsupported signature or version");
    }
    let count = u32::from_be_bytes(header[8..12].try_into().expect("four bytes"));
    let mut budget = BODY_LIMIT;
    let mut position = 12;
    let mut entries = Vec::new();
    let mut offsets = BTreeMap::new();
    for _ in 0..count {
        let start = position;
        let (kind, size) = object_header(content, &mut position)?;
        let entry = match kind {
            6 => {
                let distance = offset(content, &mut position)?;
                let base = start
                    .checked_sub(distance)
                    .and_then(|offset| offsets.get(&offset))
                    .copied()
                    .ok_or("a delta names a base offset that is not an earlier object")?;
                (
                    Base::Offset(base),
                    inflate(content, &mut position, size, &mut budget)?,
                )
            }
            7 => {
                let id = content
                    .get(position..position + 20)
                    .ok_or("the pack is truncated")?;
                position += 20;
                let id = hex(id);
                (
                    Base::Reference(id),
                    inflate(content, &mut position, size, &mut budget)?,
                )
            }
            1..=4 => {
                let name = ["commit", "tree", "blob", "tag"][usize::from(kind - 1)];
                (
                    Base::Whole(name),
                    inflate(content, &mut position, size, &mut budget)?,
                )
            }
            _ => return Err("the pack has an object of an unknown type"),
        };
        offsets.insert(start, entries.len());
        entries.push(entry);
    }
    if position != content.len() {
        return Err("the pack has data after its last object");
    }
    resolve(entries, base, &mut budget)
}

/// Formats a binary object ID as Git's hexadecimal form.
pub(super) fn hex(id: &[u8]) -> String {
    id.iter().fold(String::with_capacity(40), |mut out, byte| {
        write!(out, "{byte:02x}").expect("writing to a String cannot fail");
        out
    })
}

/// Resolves each entry once its base is ready, as Git's index-pack does: whole objects first, then
/// the deltas waiting on each resolved entry's offset or ID. A reference delta whose base isn't in
/// the pack takes it from the repository.
fn resolve(
    mut entries: Vec<(Base, Vec<u8>)>,
    base: &mut impl FnMut(&str) -> Option<Object>,
    budget: &mut usize,
) -> Result<BTreeMap<String, Object>, &'static str> {
    let mut by_offset: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut by_id: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut ready = Vec::new();
    for (index, (kind, data)) in entries.iter_mut().enumerate() {
        match kind {
            Base::Whole(name) => ready.push((index, *name, Arc::from(std::mem::take(data)))),
            Base::Offset(at) => by_offset.entry(*at).or_default().push(index),
            Base::Reference(id) => by_id.entry(std::mem::take(id)).or_default().push(index),
        }
    }
    let mut objects = BTreeMap::new();
    loop {
        while let Some((index, kind, data)) = ready.pop() {
            let id = hash(kind, &data);
            let waiting = by_offset.remove(&index).into_iter().flatten();
            for child in waiting.chain(by_id.remove(&id).into_iter().flatten()) {
                let delta = std::mem::take(&mut entries[child].1);
                ready.push((child, kind, apply(&data, &delta, budget)?));
            }
            objects.insert(id, (kind, data));
        }
        let Some((id, children)) = by_id.pop_first() else {
            break;
        };
        let (kind, data) =
            base(&id).ok_or("a delta names a base object the server does not have")?;
        for child in children {
            let delta = std::mem::take(&mut entries[child].1);
            ready.push((child, kind, apply(&data, &delta, budget)?));
        }
    }
    Ok(objects)
}

fn byte(content: &[u8], position: &mut usize) -> Result<u8, &'static str> {
    let value = *content.get(*position).ok_or("the pack is truncated")?;
    *position += 1;
    Ok(value)
}

fn object_header(content: &[u8], position: &mut usize) -> Result<(u8, usize), &'static str> {
    let mut value = byte(content, position)?;
    let kind = (value >> 4) & 7;
    let mut size = usize::from(value & 0x0f);
    let mut shift = 4;
    while value & 0x80 != 0 {
        value = byte(content, position)?;
        size |= usize::from(value & 0x7f)
            .checked_shl(shift)
            .filter(|_| shift < usize::BITS - 7)
            .ok_or("an object size is too large")?;
        shift += 7;
    }
    Ok((kind, size))
}

/// Reads an offset delta's distance back to its base, in Git's offset encoding.
fn offset(content: &[u8], position: &mut usize) -> Result<usize, &'static str> {
    let mut value = byte(content, position)?;
    let mut distance = usize::from(value & 0x7f);
    while value & 0x80 != 0 {
        value = byte(content, position)?;
        distance = distance
            .checked_add(1)
            .and_then(|distance| distance.checked_mul(128))
            .map(|distance| distance | usize::from(value & 0x7f))
            .ok_or("a delta base offset is too large")?;
    }
    Ok(distance)
}

/// Inflates one zlib stream of the declared size, and moves `position` past its compressed bytes.
fn inflate(
    content: &[u8],
    position: &mut usize,
    size: usize,
    budget: &mut usize,
) -> Result<Vec<u8>, &'static str> {
    *budget = budget
        .checked_sub(size)
        .ok_or("the pack's objects expand beyond the 16 MiB request limit")?;
    let input = &content[*position..];
    let mut stream = Decompress::new(true);
    let mut out = Vec::with_capacity(size + 1);
    loop {
        let consumed = stream.total_in();
        let produced = out.len();
        let read = usize::try_from(consumed).expect("the input fits in memory");
        let status = stream
            .decompress_vec(&input[read..], &mut out, FlushDecompress::None)
            .map_err(|_invalid| "an object is not valid zlib data")?;
        if out.len() > size {
            return Err("an object is larger than its declared size");
        }
        if status == Status::StreamEnd {
            break;
        }
        if stream.total_in() == consumed && out.len() == produced {
            return Err("the pack is truncated");
        }
    }
    if out.len() != size {
        return Err("an object is smaller than its declared size");
    }
    *position += usize::try_from(stream.total_in()).expect("the input fits in memory");
    Ok(out)
}

fn varint(delta: &mut &[u8]) -> Option<usize> {
    let mut value = 0usize;
    let mut shift = 0;
    loop {
        let (&byte, rest) = delta.split_first()?;
        *delta = rest;
        if shift >= usize::BITS - 7 {
            return None;
        }
        value |= usize::from(byte & 0x7f) << shift;
        shift += 7;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
}

/// Applies a Git delta: copy instructions name ranges of the base, insert instructions carry
/// literal bytes.
fn apply(base: &[u8], mut delta: &[u8], budget: &mut usize) -> Result<Arc<[u8]>, &'static str> {
    const INVALID: &str = "a delta is not valid for its base object";
    let source = varint(&mut delta).ok_or(INVALID)?;
    let target = varint(&mut delta).ok_or(INVALID)?;
    if source != base.len() {
        return Err(INVALID);
    }
    *budget = budget
        .checked_sub(target)
        .ok_or("the pack's objects expand beyond the 16 MiB request limit")?;
    let mut out = Vec::with_capacity(target);
    while let Some((&op, rest)) = delta.split_first() {
        delta = rest;
        let data = if op & 0x80 != 0 {
            let mut fields = [0usize; 2];
            for (bit, shift) in (0..7).map(|bit| (bit, 8 * (bit % 4))) {
                if op & (1 << bit) != 0 {
                    let (&byte, rest) = delta.split_first().ok_or(INVALID)?;
                    delta = rest;
                    fields[usize::from(bit >= 4)] |= usize::from(byte) << shift;
                }
            }
            let [start, length] = fields;
            let length = if length == 0 { 0x10000 } else { length };
            start
                .checked_add(length)
                .and_then(|end| base.get(start..end))
                .ok_or(INVALID)?
        } else if op != 0 {
            let (data, rest) = delta.split_at_checked(usize::from(op)).ok_or(INVALID)?;
            delta = rest;
            data
        } else {
            return Err(INVALID);
        };
        if out.len() + data.len() > target {
            return Err(INVALID);
        }
        out.extend_from_slice(data);
    }
    if out.len() != target {
        return Err(INVALID);
    }
    Ok(Arc::from(out))
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::Arc;

    use flate2::{Compression, write::ZlibEncoder};
    use ring::digest::{SHA1_FOR_LEGACY_USE_ONLY, digest};

    use super::{Object, apply, unpack};
    use crate::commits::hash;

    fn compressed(data: &[u8]) -> Vec<u8> {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(data).expect("compress in memory");
        encoder.finish().expect("compress in memory")
    }

    fn header(kind: u8, size: usize) -> Vec<u8> {
        let mut out = Vec::new();
        let mut byte = (kind << 4) | u8::try_from(size & 0x0f).expect("four bits");
        let mut rest = size >> 4;
        while rest != 0 {
            out.push(byte | 0x80);
            byte = u8::try_from(rest & 0x7f).expect("seven bits");
            rest >>= 7;
        }
        out.push(byte);
        out
    }

    fn pack(objects: &[Vec<u8>]) -> Vec<u8> {
        let mut bytes = b"PACK\0\0\0\x02".to_vec();
        bytes.extend_from_slice(&u32::try_from(objects.len()).expect("count").to_be_bytes());
        for object in objects {
            bytes.extend_from_slice(object);
        }
        let checksum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &bytes);
        bytes.extend_from_slice(checksum.as_ref());
        bytes
    }

    fn whole(kind: u8, data: &[u8]) -> Vec<u8> {
        [header(kind, data.len()), compressed(data)].concat()
    }

    // Base "hello world\n" (12 bytes) to "hello there world\n": copy 6, insert 6, copy 6.
    const DELTA: &[u8] = b"\x0c\x12\x90\x06\x06there \x91\x06\x06";

    #[test]
    fn delta_copies_and_inserts() {
        let mut budget = 1024;
        let out = apply(b"hello world\n", DELTA, &mut budget).expect("apply delta");
        assert_eq!(&*out, b"hello there world\n");
        for bad in [
            &b"\x0b\x12\x90\x06\x06there \x91\x06\x06"[..],
            b"\x0c\x12\x90\x06\x06there \x91\x06\x07",
            b"\x0c\x12\x90\x06\x00",
            b"\x0c\x13\x90\x06\x06there \x91\x06\x06",
        ] {
            apply(b"hello world\n", bad, &mut budget).expect_err("invalid delta");
        }
        let mut small = 4;
        apply(b"hello world\n", DELTA, &mut small).expect_err("over budget");
    }

    #[test]
    fn pack_resolves_long_delta_chains_in_any_order() {
        fn varint(mut value: usize, out: &mut Vec<u8>) {
            while value >= 0x80 {
                out.push(u8::try_from(value & 0x7f).expect("seven bits") | 0x80);
                value >>= 7;
            }
            out.push(u8::try_from(value).expect("seven bits"));
        }
        // Copies the whole base, then inserts a line.
        fn append(base: &[u8], line: &[u8]) -> Vec<u8> {
            let mut out = Vec::new();
            varint(base.len(), &mut out);
            varint(base.len() + line.len(), &mut out);
            let [low, high, ..] = base.len().to_le_bytes();
            out.extend_from_slice(&[0xb0, low, high, u8::try_from(line.len()).expect("short")]);
            out.extend_from_slice(line);
            out
        }
        let mut versions = vec![b"start\n".to_vec()];
        for index in 1..=500 {
            let mut next = versions[index - 1].clone();
            next.extend_from_slice(format!("line {index}\n").as_bytes());
            versions.push(next);
        }
        let ids: Vec<_> = versions.iter().map(|text| hash("blob", text)).collect();
        let raw = |id: &str| -> Vec<u8> {
            id.as_bytes()
                .chunks(2)
                .map(|pair| {
                    u8::from_str_radix(std::str::from_utf8(pair).expect("hex"), 16).expect("hex")
                })
                .collect()
        };
        let delta = |index: usize| {
            let line = &versions[index][versions[index - 1].len()..];
            append(&versions[index - 1], line)
        };

        // Each reference delta names the object of the entry after it, so the pack lists every
        // delta before its base.
        let mut reversed: Vec<_> = (1..versions.len())
            .rev()
            .map(|index| {
                let data = delta(index);
                [
                    header(7, data.len()),
                    raw(&ids[index - 1]),
                    compressed(&data),
                ]
                .concat()
            })
            .collect();
        reversed.push(whole(3, &versions[0]));
        // Each offset delta names the entry just before it.
        let mut forward = vec![whole(3, &versions[0])];
        for index in 1..versions.len() {
            let data = delta(index);
            let distance = forward.last().expect("previous entry").len();
            let mut entry = header(6, data.len());
            let mut encoded = vec![u8::try_from(distance & 0x7f).expect("seven bits")];
            let mut rest = distance >> 7;
            while rest != 0 {
                rest -= 1;
                encoded.push(u8::try_from(rest & 0x7f).expect("seven bits") | 0x80);
                rest >>= 7;
            }
            encoded.reverse();
            entry.extend_from_slice(&encoded);
            entry.extend_from_slice(&compressed(&data));
            forward.push(entry);
        }

        let mut none = |_: &str| None;
        for entries in [reversed, forward] {
            let objects = unpack(&pack(&entries), &mut none).expect("unpack chain");
            assert_eq!(objects.len(), versions.len());
            let last = ids.last().expect("last version");
            assert_eq!(
                &*objects[last].1,
                versions.last().expect("last version").as_slice()
            );
        }
    }

    #[test]
    fn pack_resolves_offset_and_thin_reference_deltas() {
        let base = b"hello world\n";
        let first = whole(3, base);
        let offset = [
            header(6, DELTA.len()),
            vec![u8::try_from(first.len()).expect("small")],
        ]
        .concat();
        let offset = [offset, compressed(DELTA)].concat();
        let base_id = hash("blob", base);
        let mut raw_id = Vec::new();
        for pair in base_id.as_bytes().chunks(2) {
            raw_id.push(
                u8::from_str_radix(std::str::from_utf8(pair).expect("hex"), 16).expect("hex"),
            );
        }
        let thin = [header(7, DELTA.len()), raw_id, compressed(DELTA)].concat();
        let expected = hash("blob", b"hello there world\n");

        let mut none = |_: &str| None;
        let objects = unpack(&pack(&[first, offset]), &mut none).expect("unpack");
        assert_eq!(objects.len(), 2);
        assert_eq!(&*objects[&expected].1, b"hello there world\n");

        assert_eq!(
            unpack(&pack(std::slice::from_ref(&thin)), &mut none),
            Err("a delta names a base object the server does not have")
        );
        let mut existing = |id: &str| -> Option<Object> {
            (id == base_id).then(|| ("blob", Arc::from(&base[..])))
        };
        let objects = unpack(&pack(&[thin]), &mut existing).expect("unpack thin pack");
        assert_eq!(objects.keys().collect::<Vec<_>>(), [&expected]);

        let mut corrupt = pack(&[whole(3, base)]);
        let last = corrupt.len() - 1;
        corrupt[last] ^= 1;
        assert_eq!(
            unpack(&corrupt, &mut none),
            Err("the pack checksum does not match")
        );
        let short = [header(3, 13), compressed(base)].concat();
        assert_eq!(
            unpack(&pack(&[short]), &mut none),
            Err("an object is smaller than its declared size")
        );
    }
}
