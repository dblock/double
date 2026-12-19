//! Names and reads the container image files of a release: one per static Linux target, each the
//! image that `container/Containerfile` builds from that target's executable, saved by
//! `podman save --format docker-archive` and compressed with gzip. `podman load` and
//! `docker load` read the file as it is.

use std::error::Error;

use serde_json::Value;

use super::{PACKAGE, archive, sha256_hex};
#[cfg(test)]
use {
    super::{BLOCK, append},
    flate2::{Compression, GzBuilder},
    serde_json::json,
    std::io::Write as _,
};

/// Where the image puts the executable, as a path in its last layer.
const EXECUTABLE: &str = "usr/local/bin/azure-double";
/// The user and group the image runs as.
pub const USER: &str = "65532:65532";

/// The architecture of the static Linux `target` as container images name it: `arm64` or
/// `amd64`.
pub fn image_arch(target: &str) -> &'static str {
    if target.starts_with("aarch64-") {
        "arm64"
    } else {
        "amd64"
    }
}

/// The file name of the image for `target`, such as `azure-double-0.1.0-linux-amd64.tar.gz`.
pub fn image_name(version: &str, target: &str) -> String {
    format!("{PACKAGE}-{version}-linux-{}.tar.gz", image_arch(target))
}

/// The name and tag the image file gives the image it loads, such as
/// `localhost/azure-double:0.1.0`. Podman names a local image under `localhost`, and Docker
/// loads it under the same name.
pub fn image_tag(version: &str) -> String {
    format!("localhost/{PACKAGE}:{version}")
}

/// Checks that `bytes`, the file `name`, is the image of `version` for `target` around
/// `executable`, the executable of the checked archive for that target, and returns the image's
/// ID, the SHA-256 of its configuration, which Podman reports for the loaded image.
///
/// The file must be a gzip-compressed docker-archive that holds one image tagged
/// [`image_tag`], whose configuration and layers have the digests their names and the
/// configuration give them. The configuration must name the target's architecture, Linux, the
/// user [`USER`], and the executable as the entry point. The last layer must hold only the
/// executable, byte for byte, with mode `0755`, and its directories.
///
/// # Errors
///
/// Returns an error naming the file and the first difference.
pub fn check_image(
    name: &str,
    bytes: &[u8],
    version: &str,
    target: &str,
    executable: &[u8],
) -> Result<String, Box<dyn Error>> {
    let problem = |what: String| {
        format!("{name} is not the image of {PACKAGE} {version} for {target}: {what}.")
    };
    let tar = archive::gunzip(bytes).map_err(|error| problem(format!("{error}")))?;
    let entries = archive::tar_entries(&tar)
        .and_then(apply_pax)
        .map_err(|error| problem(format!("{error}")))?;
    let file = |path: &str| {
        entries
            .iter()
            .find(|entry| entry.path == path && entry.kind == b'0')
            .map(|entry| entry.data.as_slice())
            .ok_or_else(|| problem(format!("it holds no {path}")))
    };
    let manifest: Value = serde_json::from_slice(file("manifest.json")?)
        .map_err(|error| problem(format!("manifest.json is not JSON: {error}")))?;
    let [image] = manifest.as_array().map(Vec::as_slice).unwrap_or_default() else {
        return Err(problem("manifest.json doesn't list one image".to_owned()).into());
    };
    let tag = image_tag(version);
    if image["RepoTags"] != serde_json::json!([tag]) {
        return Err(problem(format!(
            "its tags are {}, not [\"{tag}\"]",
            image["RepoTags"]
        ))
        .into());
    }
    let config_name = image["Config"].as_str().unwrap_or_default();
    let id = config_name.strip_suffix(".json").unwrap_or_default();
    let config_bytes = file(config_name)?;
    if id.is_empty() || sha256_hex(config_bytes) != id {
        return Err(problem(format!(
            "its configuration {config_name} has another digest"
        ))
        .into());
    }
    let config: Value = serde_json::from_slice(config_bytes)
        .map_err(|error| problem(format!("{config_name} is not JSON: {error}")))?;
    let layers: Vec<&str> = image["Layers"]
        .as_array()
        .filter(|layers| !layers.is_empty())
        .and_then(|layers| layers.iter().map(Value::as_str).collect())
        .ok_or_else(|| {
            problem(format!(
                "manifest.json lists layers {}, not a list of layer file names",
                image["Layers"]
            ))
        })?;
    let mut diff_ids = Vec::new();
    for layer in &layers {
        let digest = sha256_hex(file(layer)?);
        if layer.strip_suffix(".tar") != Some(digest.as_str()) {
            return Err(problem(format!("its layer {layer} has another digest")).into());
        }
        diff_ids.push(format!("sha256:{digest}"));
    }
    let expected = [
        ("architecture", serde_json::json!(image_arch(target))),
        ("os", serde_json::json!("linux")),
        ("user", serde_json::json!(USER)),
        ("entry point", serde_json::json!([format!("/{EXECUTABLE}")])),
        ("layers", serde_json::json!(diff_ids)),
    ];
    let found = [
        &config["architecture"],
        &config["os"],
        &config["config"]["User"],
        &config["config"]["Entrypoint"],
        &config["rootfs"]["diff_ids"],
    ];
    for ((what, expected), found) in expected.iter().zip(found) {
        if found != expected {
            return Err(problem(format!("its {what} is {found}, not {expected}")).into());
        }
    }
    let last = layers.last().copied().unwrap_or_default();
    check_last_layer(file(last)?, executable).map_err(problem)?;
    Ok(id.to_owned())
}

/// Checks that `layer`, the image's last layer, holds only `executable` at [`EXECUTABLE`], with
/// mode `0755`, and the parent directories that `COPY` adds, and returns what differs.
fn check_last_layer(layer: &[u8], executable: &[u8]) -> Result<(), String> {
    let added = archive::tar_entries(layer)
        .and_then(apply_pax)
        .map_err(|error| format!("its last layer is not a tar archive: {error}"))?;
    let parents = ["usr", "usr/local", "usr/local/bin"];
    let files: Vec<&str> = added
        .iter()
        .filter(|entry| {
            !(entry.kind == b'5' && parents.contains(&entry.path.trim_end_matches('/')))
        })
        .map(|entry| entry.path.as_str())
        .collect();
    let copied = added
        .iter()
        .find(|entry| entry.path == EXECUTABLE && entry.kind == b'0');
    match copied {
        Some(entry) if files == [EXECUTABLE] && entry.mode == 0o755 && entry.data == executable => {
            Ok(())
        }
        _ => Err(format!(
            "its last layer holds {}, not only /{EXECUTABLE} with mode 0755 and the archive's \
             executable",
            files.join(", ")
        )),
    }
}

/// Applies each PAX extended header to the entry after it and drops the headers, as a `tar` reader
/// does. Podman writes one before an entry whose time has more precision than a tar header holds.
/// A `path` record renames the next entry, a `size` record fails, and the check ignores the other
/// records, such as times. A global header, which no Podman archive has, fails. Two entries with
/// the same path fail too, since a reader could take either.
fn apply_pax(entries: Vec<archive::Entry>) -> Result<Vec<archive::Entry>, Box<dyn Error>> {
    let mut applied = Vec::new();
    let mut path = None;
    let mut pending = false;
    for mut entry in entries {
        match entry.kind {
            b'x' if pending => {
                return Err(format!("{} follows another PAX header", entry.path).into());
            }
            b'x' => {
                path = pax_path(&entry.data)?;
                pending = true;
            }
            b'g' => return Err(format!("{} is a global PAX header", entry.path).into()),
            _ => {
                if let Some(path) = path.take() {
                    entry.path = path;
                }
                pending = false;
                applied.push(entry);
            }
        }
    }
    if pending {
        return Err("a PAX header ends the archive".into());
    }
    let mut paths: Vec<&str> = applied
        .iter()
        .map(|entry| entry.path.trim_end_matches('/'))
        .collect();
    paths.sort_unstable();
    if let Some([twice, _]) = paths.windows(2).find(|pair| pair[0] == pair[1]) {
        return Err(format!("it holds {twice} twice").into());
    }
    Ok(applied)
}

/// The `path` record of a PAX extended header, whose records are each `<length> <key>=<value>\n`.
fn pax_path(mut records: &[u8]) -> Result<Option<String>, Box<dyn Error>> {
    let mut path = None;
    while !records.is_empty() {
        let record = records
            .iter()
            .position(|byte| *byte == b' ')
            .and_then(|space| {
                let length: usize = std::str::from_utf8(&records[..space]).ok()?.parse().ok()?;
                Some((records.get(space + 1..length)?.strip_suffix(b"\n")?, length))
            });
        let Some((record, length)) = record else {
            return Err("a PAX header has a record without a length and a newline".into());
        };
        if let Some(value) = record.strip_prefix(b"path=") {
            path = Some(String::from_utf8(value.to_vec())?);
        } else if record.starts_with(b"size=") {
            return Err(
                "a PAX header changes an entry's size, which the check doesn't read".into(),
            );
        }
        records = &records[length..];
    }
    Ok(path)
}

/// What a test image holds. `Default` gives the image of 1.2.3 for x86-64 around `exe`. An empty
/// executable entry in `last_layer` holds `executable`.
#[cfg(test)]
pub(crate) struct Parts {
    pub executable: Vec<u8>,
    pub tags: Value,
    pub arch: &'static str,
    pub user: &'static str,
    pub last_layer: Vec<(&'static str, u32, u8, Vec<u8>)>,
    /// Whether the layer's file name keeps the digest of other bytes.
    pub stale_layer_name: bool,
}

#[cfg(test)]
impl Default for Parts {
    fn default() -> Self {
        Self {
            executable: b"exe".to_vec(),
            tags: json!(["localhost/azure-double:1.2.3"]),
            arch: "amd64",
            user: USER,
            last_layer: vec![
                ("usr/", 0o755, b'5', Vec::new()),
                ("usr/local/", 0o755, b'5', Vec::new()),
                ("usr/local/bin/", 0o755, b'5', Vec::new()),
                (EXECUTABLE, 0o755, b'0', Vec::new()),
            ],
            stale_layer_name: false,
        }
    }
}

#[cfg(test)]
fn test_tar(entries: &[(&str, u32, u8, Vec<u8>)]) -> Vec<u8> {
    let mut tar = Vec::new();
    for (path, mode, kind, data) in entries {
        append(&mut tar, path, *mode, *kind, data).expect("the entry is written");
    }
    tar.resize(tar.len() + 2 * BLOCK, 0);
    tar
}

/// A gzip-compressed docker-archive of a base layer and `parts.last_layer`, as
/// `podman save --format docker-archive` writes one, and its image ID.
#[cfg(test)]
pub(crate) fn test_image_of(parts: &Parts) -> (Vec<u8>, String) {
    let base = test_tar(&[("etc/os-release", 0o644, b'0', b"base".to_vec())]);
    let mut last_layer = parts.last_layer.clone();
    for entry in &mut last_layer {
        if entry.0 == EXECUTABLE && entry.3.is_empty() {
            entry.3.clone_from(&parts.executable);
        }
    }
    let last = test_tar(&last_layer);
    let layer_names: Vec<String> = [&base, &last]
        .iter()
        .map(|layer| format!("{}.tar", sha256_hex(layer)))
        .collect();
    let config = json!({
        "architecture": parts.arch,
        "os": "linux",
        "config": {"User": parts.user, "Entrypoint": ["/usr/local/bin/azure-double"]},
        "rootfs": {"type": "layers", "diff_ids": [
            format!("sha256:{}", sha256_hex(&base)),
            format!("sha256:{}", sha256_hex(&last)),
        ]},
    })
    .to_string()
    .into_bytes();
    let id = sha256_hex(&config);
    let mut last_bytes = last;
    if parts.stale_layer_name {
        last_bytes.push(0);
    }
    let manifest = json!([{
        "Config": format!("{id}.json"),
        "RepoTags": parts.tags,
        "Layers": layer_names,
    }])
    .to_string()
    .into_bytes();
    let outer = test_tar(&[
        (layer_names[0].as_str(), 0o444, b'0', base.clone()),
        (layer_names[1].as_str(), 0o444, b'0', last_bytes),
        (format!("{id}.json").as_str(), 0o444, b'0', config),
        ("manifest.json", 0o444, b'0', manifest),
    ]);
    let mut gzip = GzBuilder::new().write(Vec::new(), Compression::fast());
    gzip.write_all(&outer).expect("the image is compressed");
    (gzip.finish().expect("the gzip stream ends"), id)
}

/// The image file of `version` for the static `target` around `executable`, and its image ID.
#[cfg(test)]
pub(crate) fn test_image(version: &str, target: &str, executable: &[u8]) -> (Vec<u8>, String) {
    test_image_of(&Parts {
        executable: executable.to_vec(),
        tags: serde_json::json!([image_tag(version)]),
        arch: image_arch(target),
        ..Parts::default()
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const MUSL: &str = "x86_64-unknown-linux-musl";
    const ARM64: &str = "aarch64-unknown-linux-musl";

    fn error(parts: &Parts, target: &str) -> String {
        check_image("file", &test_image_of(parts).0, "1.2.3", target, b"exe")
            .expect_err("the image is refused")
            .to_string()
    }

    #[test]
    fn check_image_reads_the_pax_headers_that_podman_writes() {
        let pax =
            |path: &'static str, records: &str| (path, 0o644, b'x', records.as_bytes().to_vec());
        let mut parts = Parts {
            last_layer: vec![
                pax("usr/PaxHeaders.0", "24 mtime=1702.123456789\n"),
                ("usr/", 0o755, b'5', Vec::new()),
                pax("usr/local/bin/PaxHeaders.0", "24 mtime=1702.123456789\n"),
                (EXECUTABLE, 0o755, b'0', Vec::new()),
            ],
            ..Parts::default()
        };
        let (bytes, id) = test_image_of(&parts);
        assert_eq!(
            check_image("file", &bytes, "1.2.3", MUSL, b"exe").expect("the image"),
            id
        );

        // A path record renames the next entry, so a header can't hide another file.
        parts
            .last_layer
            .push(pax("PaxHeaders.0/x", "24 path=etc/hidden-file\n"));
        parts.last_layer.push(("x", 0o644, b'0', b"other".to_vec()));
        assert!(error(&parts, MUSL).contains(&format!(
            "its last layer holds {EXECUTABLE}, etc/hidden-file, not only"
        )));

        let layer = |first: (&'static str, u32, u8, Vec<u8>)| {
            vec![
                first,
                ("usr/", 0o755, b'5', Vec::new()),
                (EXECUTABLE, 0o755, b'0', Vec::new()),
            ]
        };
        parts.last_layer = layer(pax("usr/PaxHeaders.0", "13 size=1024\n"));
        assert!(
            error(&parts, MUSL).contains("a PAX header changes an entry's size"),
            "{}",
            error(&parts, MUSL)
        );
        parts.last_layer = layer(pax("usr/PaxHeaders.0", "24 mtime=1702.123456789\n"));
        parts
            .last_layer
            .insert(1, pax("usr/PaxHeaders.1", "24 path=etc/hidden-file\n"));
        assert!(
            error(&parts, MUSL).contains("usr/PaxHeaders.1 follows another PAX header"),
            "{}",
            error(&parts, MUSL)
        );
        parts.last_layer = layer(pax("usr/PaxHeaders.0", "24 mtime=1702.123456789\n"));
        parts
            .last_layer
            .push((EXECUTABLE, 0o755, b'0', b"other".to_vec()));
        assert!(
            error(&parts, MUSL).contains(&format!("it holds {EXECUTABLE} twice")),
            "{}",
            error(&parts, MUSL)
        );
        parts.last_layer = layer(pax("usr/PaxHeaders.0", "24 mtime=1702.123456789\n"));
        parts.last_layer[0] = pax("usr/PaxHeaders.0", "99 mtime=1\n");
        assert!(
            error(&parts, MUSL).contains("a PAX header has a record without a length"),
            "{}",
            error(&parts, MUSL)
        );
    }

    #[test]
    fn check_image_refuses_a_manifest_whose_layers_are_not_file_names() {
        let (bytes, _) = test_image_of(&Parts::default());
        let tar = archive::gunzip(&bytes).expect("the tar");
        let entries = archive::tar_entries(&tar).expect("the entries");
        for layers in [json!([]), json!([1]), json!("a.tar"), json!(null)] {
            let mut outer = Vec::new();
            for entry in &entries {
                let data = if entry.path == "manifest.json" {
                    let mut manifest: Value =
                        serde_json::from_slice(&entry.data).expect("the manifest");
                    manifest[0]["Layers"] = layers.clone();
                    manifest.to_string().into_bytes()
                } else {
                    entry.data.clone()
                };
                append(&mut outer, &entry.path, entry.mode, entry.kind, &data).expect("an entry");
            }
            outer.resize(outer.len() + 2 * BLOCK, 0);
            let mut gzip = GzBuilder::new().write(Vec::new(), Compression::fast());
            gzip.write_all(&outer).expect("the image is compressed");
            let bytes = gzip.finish().expect("the gzip stream ends");
            assert_eq!(
                check_image("file", &bytes, "1.2.3", MUSL, b"exe")
                    .expect_err("the manifest is refused")
                    .to_string(),
                format!(
                    "file is not the image of azure-double 1.2.3 for {MUSL}: manifest.json lists \
                     layers {layers}, not a list of layer file names."
                )
            );
        }
    }

    #[test]
    fn names_the_image_of_each_static_target() {
        assert_eq!(
            crate::release::STATIC_TARGETS.map(|target| image_name("1.2.3", target)),
            [
                "azure-double-1.2.3-linux-amd64.tar.gz",
                "azure-double-1.2.3-linux-arm64.tar.gz"
            ]
        );
        assert_eq!(image_tag("1.2.3"), "localhost/azure-double:1.2.3");
    }

    #[test]
    fn check_image_returns_the_id_of_the_image_around_the_executable() {
        let (bytes, id) = test_image_of(&Parts::default());
        assert_eq!(
            check_image("file", &bytes, "1.2.3", MUSL, b"exe").expect("the image"),
            id
        );
        let arm64 = Parts {
            arch: "arm64",
            ..Parts::default()
        };
        let (bytes, id) = test_image_of(&arm64);
        assert_eq!(
            check_image("file", &bytes, "1.2.3", ARM64, b"exe").expect("the image"),
            id
        );
    }

    #[test]
    fn check_image_refuses_another_tag_architecture_user_layer_or_executable() {
        let prefix = "file is not the image of azure-double 1.2.3 for x86_64-unknown-linux-musl: ";
        let cases = [
            (
                Parts {
                    tags: json!(["azure-double:1.2.3"]),
                    ..Parts::default()
                },
                "its tags are [\"azure-double:1.2.3\"], not [\"localhost/azure-double:1.2.3\"].",
            ),
            (
                Parts {
                    arch: "arm64",
                    ..Parts::default()
                },
                "its architecture is \"arm64\", not \"amd64\".",
            ),
            (
                Parts {
                    user: "0:0",
                    ..Parts::default()
                },
                "its user is \"0:0\", not \"65532:65532\".",
            ),
            (
                Parts {
                    stale_layer_name: true,
                    ..Parts::default()
                },
                "its layer ",
            ),
        ];
        for (parts, expected) in cases {
            let error = error(&parts, MUSL);
            assert!(error.starts_with(&format!("{prefix}{expected}")), "{error}");
        }
        let mut other = Parts::default();
        other.last_layer[3].3 = b"other".to_vec();
        let mut extra = Parts::default();
        extra
            .last_layer
            .push(("etc/passwd", 0o644, b'0', b"root".to_vec()));
        let mut writable = Parts::default();
        writable.last_layer[3].1 = 0o777;
        let mut directory = Parts::default();
        directory.last_layer.push(("etc/", 0o755, b'5', Vec::new()));
        for (parts, files) in [
            (other, EXECUTABLE.to_owned()),
            (extra, format!("{EXECUTABLE}, etc/passwd")),
            (writable, EXECUTABLE.to_owned()),
            (directory, format!("{EXECUTABLE}, etc/")),
        ] {
            assert_eq!(
                error(&parts, MUSL),
                format!(
                    "{prefix}its last layer holds {files}, not only /{EXECUTABLE} with mode 0755 \
                     and the archive's executable."
                )
            );
        }
        let (bytes, _) = test_image_of(&Parts::default());
        let truncated = &bytes[..bytes.len() - 8];
        assert!(
            check_image("file", truncated, "1.2.3", MUSL, b"exe")
                .expect_err("a truncated file")
                .to_string()
                .starts_with(prefix)
        );
    }
}
