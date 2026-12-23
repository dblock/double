//! Git pack version 2 with whole objects, using the same bytes as the REST object IDs.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};

use flate2::{Compression, write::ZlibEncoder};
use ring::digest::{SHA1_FOR_LEGACY_USE_ONLY, digest};

use crate::commits::{Commit, hash, visit_tree};

enum Kind {
    Commit = 1,
    Tree = 2,
    Blob = 3,
}

/// Packs the commits with their trees and blobs, leaving out the trees and blobs in the snapshots
/// of `known` commits, which the client already has.
pub(super) fn build<'a>(
    commits: impl Iterator<Item = &'a Commit>,
    known: impl Iterator<Item = &'a Commit>,
) -> io::Result<Vec<u8>> {
    let mut present = BTreeSet::new();
    for commit in known {
        visit_tree(&commit.files, "/", &mut |id, _| {
            present.insert(id.to_owned());
        });
        for text in commit.files.values() {
            present.insert(hash("blob", text.as_bytes()));
        }
    }
    let mut objects = BTreeMap::new();
    for commit in commits {
        let id = commit.metadata["commitId"].as_str().expect("commit ID");
        objects.insert(
            id.to_owned(),
            (Kind::Commit, Cow::Borrowed(commit.body.as_ref())),
        );
        visit_tree(&commit.files, "/", &mut |id, bytes| {
            if !present.contains(id) {
                objects
                    .entry(id.to_owned())
                    .or_insert((Kind::Tree, Cow::Owned(bytes)));
            }
        });
        for text in commit.files.values() {
            let data = text.as_bytes();
            let id = hash("blob", data);
            if !present.contains(&id) {
                objects
                    .entry(id)
                    .or_insert((Kind::Blob, Cow::Borrowed(data)));
            }
        }
    }
    let count = u32::try_from(objects.len()).map_err(io::Error::other)?;
    let mut bytes = b"PACK\0\0\0\x02".to_vec();
    bytes.extend_from_slice(&count.to_be_bytes());
    for (kind, body) in objects.into_values() {
        object_header(&mut bytes, kind, body.len());
        let mut encoder = ZlibEncoder::new(&mut bytes, Compression::fast());
        encoder.write_all(&body)?;
        encoder.finish()?;
    }
    let checksum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &bytes);
    bytes.extend_from_slice(checksum.as_ref());
    Ok(bytes)
}

fn object_header(out: &mut Vec<u8>, kind: Kind, mut size: usize) {
    let mut byte = ((kind as u8) << 4) | (size.to_le_bytes()[0] & 0x0f);
    size >>= 4;
    while size != 0 {
        out.push(byte | 0x80);
        byte = size.to_le_bytes()[0] & 0x7f;
        size >>= 7;
    }
    out.push(byte);
}
