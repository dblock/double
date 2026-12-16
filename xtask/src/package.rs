//! Builds a release of `azure-double` as `cargo xtask package`: an installer script, a `tar.gz`
//! archive with the same files, and a `SHA256SUMS` file that lists both.
//!
//! With `--target`, the task builds only the `tar.gz` archive for another target in
//! [`release::TARGETS`], on a machine of that target. A release builds those archives on their own
//! runners, and the Linux run adds them with `--include`, after `--built-from` shows that the
//! release commit changed nothing they were built from.
//!
//! Both artifacts install the same three files under a prefix such as `/usr/local`:
//! `bin/azure-double`, and `share/doc/azure-double/LICENSE` and `THIRD-PARTY-NOTICES.txt`. The
//! installer needs only a POSIX shell and the coreutils that a minimal Linux image has, so it
//! works where `tar` and `gzip` aren't installed.

use std::error::Error;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use flate2::read::GzDecoder;
use flate2::{Compression, GzBuilder};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{cargo, notices, release, workspace_root};

/// The package whose executable a release ships.
pub const PACKAGE: &str = release::PACKAGES[0];
/// The target a release builds for.
pub const TARGET: &str = release::TARGETS[0];
/// The checksum file beside the artifacts.
pub const SUMS: &str = "SHA256SUMS";

const USAGE: &str = "Usage: cargo xtask package [--out-dir <directory>] [--target <target>] [--include <directory> --built-from <commit>]";

/// Paths a release commit may change after the commit that the included archives were built
/// from: the changelog, the guides, and the release configuration. None of them is built into
/// the executable.
const UNBUILT: [&str; 5] = ["CHANGELOG.md", "README.md", "rcr.toml", "docs/", ".github/"];
const BLOCK: usize = 512;

/// The product version and the directory Cargo builds into, as `cargo metadata` reports them.
#[derive(Debug)]
pub struct Metadata {
    pub version: String,
    pub target_dir: PathBuf,
}

/// Reads the version of [`PACKAGE`] and the target directory from `cargo metadata`.
///
/// # Errors
///
/// Returns an error when `cargo metadata` fails or doesn't list the package.
pub fn metadata() -> Result<Metadata, Box<dyn Error>> {
    let output = Command::new(cargo())
        .args(["metadata", "--format-version", "1", "--no-deps", "--locked"])
        .current_dir(workspace_root())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|error| format!("could not start cargo metadata: {error}"))?;
    if !output.status.success() {
        return Err(format!("cargo metadata failed: {}", output.status).into());
    }
    let metadata: Value = serde_json::from_slice(&output.stdout)?;
    let version = metadata["packages"]
        .as_array()
        .and_then(|packages| packages.iter().find(|package| package["name"] == PACKAGE))
        .and_then(|package| package["version"].as_str())
        .ok_or_else(|| format!("cargo metadata does not list the {PACKAGE} package"))?;
    let target_dir = metadata["target_directory"]
        .as_str()
        .ok_or("cargo metadata does not report a target directory")?;
    Ok(Metadata {
        version: version.to_owned(),
        target_dir: PathBuf::from(target_dir),
    })
}

/// The name both artifacts start with, such as `azure-double-0.1.0-x86_64-unknown-linux-gnu`.
pub fn stem(version: &str) -> String {
    stem_for(version, TARGET)
}

/// The name of the archive for `target` without `.tar.gz`, and the directory it holds.
fn stem_for(version: &str, target: &str) -> String {
    format!("{PACKAGE}-{version}-{target}")
}

/// The archive's file name for `target`.
fn archive_name_for(version: &str, target: &str) -> String {
    format!("{}.tar.gz", stem_for(version, target))
}

/// The executable's path under the prefix: Windows runs only files named `.exe`.
fn executable_path(target: &str) -> &'static str {
    if target.contains("-windows-") {
        "bin/azure-double.exe"
    } else {
        "bin/azure-double"
    }
}

/// The installer's file name.
pub fn installer_name(version: &str) -> String {
    format!("{}-install.sh", stem(version))
}

/// The archive's file name.
pub fn archive_name(version: &str) -> String {
    format!("{}.tar.gz", stem(version))
}

/// Where the task writes the artifacts without `--out-dir`.
pub fn default_out_dir(metadata: &Metadata) -> PathBuf {
    metadata.target_dir.join("package")
}

/// The lowercase hexadecimal SHA-256 of `bytes`, as `sha256sum` prints it.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// One installed file: its path under the prefix, its mode, and its bytes.
struct File {
    path: &'static str,
    mode: u32,
    bytes: Vec<u8>,
}

/// Builds the release and writes the installer, the archive, and `SHA256SUMS`.
///
/// # Errors
///
/// Returns an error when the arguments are invalid, the locked dependencies can't be fetched,
/// the notices are stale or can't be generated, the build fails, or a file can't be written.
pub fn run(args: impl IntoIterator<Item = OsString>) -> Result<(), Box<dyn Error>> {
    let Options {
        out_dir,
        target,
        include,
    } = parse(args)?;
    let metadata = metadata()?;
    // Check the included archives' source first, so a release stops before the long build.
    if let Some((_, commit)) = &include {
        built_from(commit)?;
    }
    // The notices reader runs `cargo metadata` and `cargo tree` `--offline`, so a checkout
    // whose Cargo cache doesn't yet hold the workspace's dependencies needs them fetched first.
    // Fetching before the notices, rather than relying on the build to fetch them later, keeps
    // the notices reader's `--offline` contract true on a fresh machine too.
    fetch()?;
    // The notices come next, so stale notices stop the task before the build.
    let notices = notices::checked(&workspace_root().join("Cargo.toml"))?;
    let binary = build(&target)?;
    let files = [
        File {
            path: executable_path(&target),
            mode: 0o755,
            bytes: fs::read(&binary)
                .map_err(|error| format!("could not read {}: {error}", binary.display()))?,
        },
        File {
            path: "share/doc/azure-double/LICENSE",
            mode: 0o644,
            // A Windows checkout can hold CRLF line endings; the release ships LF.
            bytes: fs::read_to_string(workspace_root().join("LICENSE.TXT"))
                .map_err(|error| format!("could not read LICENSE.TXT: {error}"))?
                .replace("\r\n", "\n")
                .into_bytes(),
        },
        File {
            path: "share/doc/azure-double/THIRD-PARTY-NOTICES.txt",
            mode: 0o644,
            bytes: notices.text.into_bytes(),
        },
    ];

    let out_dir = out_dir.unwrap_or_else(|| default_out_dir(&metadata));
    fs::create_dir_all(&out_dir)?;
    let version = &metadata.version;
    let mut artifacts = Vec::new();
    if target == TARGET {
        artifacts.push((installer_name(version), installer(version, &files)?));
    }
    artifacts.push((
        archive_name_for(version, &target),
        archive(&stem_for(version, &target), &files)?,
    ));
    if let Some((dir, _)) = &include {
        for other in &release::TARGETS[1..] {
            artifacts.push(included(dir, version, other)?);
        }
    }
    let mut sums = String::new();
    for (name, bytes) in &artifacts {
        fs::write(out_dir.join(name), bytes)
            .map_err(|error| format!("could not write {name}: {error}"))?;
        writeln!(sums, "{}  {name}", sha256_hex(bytes))?;
    }
    fs::write(out_dir.join(SUMS), &sums)?;

    let mut stdout = io::stdout().lock();
    stdout.write_all(sums.as_bytes())?;
    writeln!(stdout, "{}", out_dir.display())?;
    Ok(())
}

/// Fetches the workspace's locked dependencies, so the notices reader's `cargo metadata` and
/// `cargo tree --offline` and the release build find every crate already in the Cargo cache.
fn fetch() -> Result<(), Box<dyn Error>> {
    let status = Command::new(cargo())
        .args(["fetch", "--locked", "--manifest-path"])
        .arg(workspace_root().join("Cargo.toml"))
        .current_dir(workspace_root())
        .status()
        .map_err(|error| format!("could not start cargo fetch: {error}"))?;
    if !status.success() {
        return Err(format!("cargo fetch failed: {status}").into());
    }
    Ok(())
}

/// What to build, where to write it, and the archives to add from another directory.
#[derive(Debug, PartialEq, Eq)]
struct Options {
    out_dir: Option<PathBuf>,
    target: String,
    /// The directory that holds the other targets' archives, and the commit they were built
    /// from.
    include: Option<(PathBuf, String)>,
}

fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Options, String> {
    let (mut out_dir, mut target, mut include_dir, mut built) = (None, None, None, None);
    let mut args = args.into_iter();
    while let Some(flag) = args.next() {
        let value = args.next().ok_or(USAGE)?;
        let slot = match flag.to_str() {
            Some("--out-dir") if out_dir.is_none() => {
                out_dir = Some(PathBuf::from(value));
                continue;
            }
            Some("--include") if include_dir.is_none() => {
                include_dir = Some(PathBuf::from(value));
                continue;
            }
            Some("--target") if target.is_none() => &mut target,
            Some("--built-from") if built.is_none() => &mut built,
            _ => return Err(USAGE.into()),
        };
        *slot = Some(value.into_string().map_err(|value| {
            format!(
                "{} {} is not UTF-8. {USAGE}",
                flag.display(),
                value.display()
            )
        })?);
    }
    let target = target.unwrap_or_else(|| TARGET.to_owned());
    if !release::TARGETS.contains(&target.as_str()) {
        return Err(format!(
            "--target must be one of {}, not {target}.",
            release::TARGETS.join(", ")
        ));
    }
    let include = match (include_dir, built) {
        (Some(dir), Some(commit)) if target == TARGET => Some((dir, commit)),
        (Some(_), Some(_)) => {
            return Err(format!(
                "--include works only for {TARGET}, which builds the installer."
            ));
        }
        (None, None) => None,
        _ => return Err(format!("--include and --built-from go together. {USAGE}")),
    };
    Ok(Options {
        out_dir,
        target,
        include,
    })
}

/// Fails unless every path that the release commit changed since `commit` is one that isn't
/// built into the executable, so archives built from `commit` match the release commit.
fn built_from(commit: &str) -> Result<(), Box<dyn Error>> {
    let output = Command::new("git")
        .args(["diff", "--name-only", commit, "HEAD", "--"])
        .current_dir(workspace_root())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|error| format!("could not start git diff: {error}"))?;
    if !output.status.success() {
        return Err(format!("git diff {commit} HEAD failed: {}", output.status).into());
    }
    let diff = String::from_utf8(output.stdout)?;
    let built = built_paths(&diff);
    if built.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the included archives were built from {commit}, but HEAD changed files that the executable is built from: {}.",
            built.join(", ")
        )
        .into())
    }
}

/// The paths in `git diff --name-only` output that the executable is built from.
fn built_paths(diff: &str) -> Vec<&str> {
    diff.lines()
        .filter(|path| {
            !UNBUILT.iter().any(|unbuilt| {
                path == unbuilt || unbuilt.ends_with('/') && path.starts_with(unbuilt)
            })
        })
        .collect()
}

/// Reads the archive for `target` from `dir` and checks that it holds this version's executable
/// for that target, so a stale or misnamed download can't join the release.
fn included(dir: &Path, version: &str, target: &str) -> Result<(String, Vec<u8>), Box<dyn Error>> {
    let name = archive_name_for(version, target);
    let path = dir.join(&name);
    let bytes =
        fs::read(&path).map_err(|error| format!("could not read {}: {error}", path.display()))?;
    let executable = format!("{}/{}", stem_for(version, target), executable_path(target));
    let entries =
        entries(&bytes).map_err(|error| format!("{name} is not a tar.gz archive: {error}"))?;
    if entries.contains(&executable) {
        Ok((name, bytes))
    } else {
        Err(format!("{name} does not hold {executable}.").into())
    }
}

/// The entry names of a `tar.gz` archive, joining each ustar prefix and name.
fn entries(bytes: &[u8]) -> Result<Vec<String>, Box<dyn Error>> {
    let mut tar = Vec::new();
    GzDecoder::new(bytes).read_to_end(&mut tar)?;
    let mut names = Vec::new();
    let mut at = 0;
    while let Some(header) = tar.get(at..at + BLOCK) {
        if header.iter().all(|byte| *byte == 0) {
            break;
        }
        let field = |range: std::ops::Range<usize>| {
            let raw = &header[range];
            let end = raw.iter().position(|byte| *byte == 0).unwrap_or(raw.len());
            String::from_utf8_lossy(&raw[..end]).into_owned()
        };
        let (name, prefix) = (field(0..100), field(345..500));
        let size = u64::from_str_radix(field(124..136).trim(), 8)?;
        names.push(if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        });
        let data = usize::try_from(size.div_ceil(BLOCK as u64))? * BLOCK;
        at += BLOCK + data;
    }
    Ok(names)
}

/// Builds the release executable for `target` and returns the path Cargo reports for it.
fn build(target: &str) -> Result<PathBuf, Box<dyn Error>> {
    let mut child = Command::new(cargo())
        .args(["build", "--release", "--locked", "--package", PACKAGE])
        .args([
            "--target",
            target,
            "--message-format",
            "json-render-diagnostics",
        ])
        .current_dir(workspace_root())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not start cargo build: {error}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or("cargo build has no standard output")?;
    let mut executable = None;
    for line in BufReader::new(stdout).lines() {
        let message: Value = serde_json::from_str(&line?)?;
        if message["reason"] == "compiler-artifact"
            && message["target"]["name"] == PACKAGE
            && let Some(path) = message["executable"].as_str()
        {
            executable = Some(PathBuf::from(path));
        }
    }
    let status = child.wait()?;
    if !status.success() {
        return Err(format!("cargo build for {target} failed: {status}").into());
    }
    executable.ok_or_else(|| format!("cargo build reported no {PACKAGE} executable").into())
}

/// The installer: a shell script followed by each file's bytes. The script copies each file
/// out of itself with `tail` and `head`, at offsets written into the script.
fn installer(version: &str, files: &[File]) -> Result<Vec<u8>, Box<dyn Error>> {
    // An offset's digit count changes the script's length, which moves every offset, so render
    // until the length stops changing.
    let mut length = 0;
    loop {
        let script = installer_script(version, files, length)?;
        if script.len() == length {
            let mut bytes = script.into_bytes();
            for file in files {
                bytes.extend_from_slice(&file.bytes);
            }
            return Ok(bytes);
        }
        length = script.len();
    }
}

fn installer_script(
    version: &str,
    files: &[File],
    script_length: usize,
) -> Result<String, Box<dyn Error>> {
    // Every file is first written beside its destination and its length checked, and only then
    // are all of them renamed over their destinations, so an interrupted or incomplete install
    // replaces nothing. `sh` has no pipefail, so the length check also catches a failed `tail`.
    // `tail -c +N` counts from 1.
    let mut copies = String::new();
    let mut moves = String::new();
    let mut staging = Vec::new();
    let mut start = script_length + 1;
    for (index, file) in files.iter().enumerate() {
        let length = file.bytes.len();
        let mode = file.mode;
        let path = file.path;
        let directory = path.rsplit_once('/').map_or("", |(directory, _)| directory);
        let staged = format!("$prefix/{directory}/.{PACKAGE}.install.$$.{index}");
        writeln!(
            copies,
            "tail -c +{start} \"$0\" | head -c {length} > \"{staged}\"\n\
             [ \"$(wc -c < \"{staged}\")\" -eq {length} ] || incomplete\n\
             chmod {mode:o} \"{staged}\""
        )?;
        writeln!(moves, "mv -f \"{staged}\" \"$prefix/{path}\"")?;
        staging.push(format!("\"{staged}\""));
        start += length;
    }
    let staging = staging.join(" ");
    Ok(format!(
        r#"#!/bin/sh
# Installs {PACKAGE} {version} for {TARGET}. Run it with: sh {name}
# As root, it installs into /usr/local. As another user, it installs into ~/.local, when
# ~/.local/bin is on PATH, as it is in a login shell on Azure Linux.
set -eu
if [ ! -f "$0" ] || [ ! -r "$0" ]; then
  echo "{PACKAGE}: run this installer as: sh <file>" >&2
  exit 1
fi
incomplete() {{
  echo "{PACKAGE}: $0 is incomplete, so nothing was installed." >&2
  exit 1
}}
if [ "$(id -u)" -eq 0 ]; then
  prefix=/usr/local
else
  prefix="${{HOME:?HOME is not set}}/.local"
fi
case ":$PATH:" in
  *":$prefix/bin:"*) ;;
  *)
    echo "{PACKAGE}: $prefix/bin is not on PATH, so nothing was installed." >&2
    echo "Add $prefix/bin to PATH and run this installer again, or run it as root to install into /usr/local/bin." >&2
    exit 1
    ;;
esac
mkdir -p "$prefix/bin" "$prefix/share/doc/{PACKAGE}"
trap 'rm -f {staging}' EXIT
{copies}{moves}echo "Installed {PACKAGE} {version} in $prefix/bin/{PACKAGE}."
exit 0
"#,
        name = installer_name(version),
    ))
}

/// The archive: one directory named `stem` that holds the files under their prefix paths,
/// owned by root, with every entry time 0, so the same build always gives the same bytes.
fn archive(stem: &str, files: &[File]) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut tar = Vec::new();
    // Each directory comes before its contents, once, in the order the files first need it.
    let mut directories = vec![format!("{stem}/")];
    for file in files {
        let ends = file.path.match_indices('/').map(|(at, _)| at + 1);
        for end in ends {
            let directory = format!("{stem}/{}", &file.path[..end]);
            if !directories.contains(&directory) {
                directories.push(directory);
            }
        }
    }
    for directory in &directories {
        append(&mut tar, directory, 0o755, b'5', &[])?;
    }
    for file in files {
        append(
            &mut tar,
            &format!("{stem}/{}", file.path),
            file.mode,
            b'0',
            &file.bytes,
        )?;
    }
    tar.resize(tar.len() + 2 * BLOCK, 0);
    let mut gzip = GzBuilder::new()
        .mtime(0)
        .write(Vec::new(), Compression::best());
    gzip.write_all(&tar)?;
    Ok(gzip.finish()?)
}

/// Appends one ustar entry owned by root, splitting a long path into the prefix and name fields.
fn append(
    tar: &mut Vec<u8>,
    path: &str,
    mode: u32,
    kind: u8,
    data: &[u8],
) -> Result<(), Box<dyn Error>> {
    let mut header = [0_u8; BLOCK];
    let (prefix, name) = match path.len() {
        0..=100 => ("", path),
        _ => path
            .trim_end_matches('/')
            .rfind('/')
            .map(|at| (&path[..at], &path[at + 1..]))
            .filter(|(prefix, name)| prefix.len() <= 155 && name.len() <= 100)
            .ok_or_else(|| format!("archive path {path} does not fit a ustar header"))?,
    };
    header[..name.len()].copy_from_slice(name.as_bytes());
    header[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());
    octal(&mut header[100..108], u64::from(mode))?;
    octal(&mut header[108..116], 0)?;
    octal(&mut header[116..124], 0)?;
    octal(&mut header[124..136], u64::try_from(data.len())?)?;
    octal(&mut header[136..148], 0)?;
    header[148..156].fill(b' ');
    header[156] = kind;
    header[257..265].copy_from_slice(b"ustar\x0000");
    header[265..269].copy_from_slice(b"root");
    header[297..301].copy_from_slice(b"root");
    let checksum: u64 = header.iter().map(|&byte| u64::from(byte)).sum();
    header[148..156].copy_from_slice(format!("{checksum:06o}\0 ").as_bytes());
    tar.extend_from_slice(&header);
    tar.extend_from_slice(data);
    tar.resize(tar.len().next_multiple_of(BLOCK), 0);
    Ok(())
}

fn octal(field: &mut [u8], value: u64) -> Result<(), Box<dyn Error>> {
    let digits = format!("{value:0width$o}\0", width = field.len() - 1);
    if digits.len() != field.len() {
        return Err(format!("{value} does not fit in a tar header field").into());
    }
    field.copy_from_slice(digits.as_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_the_default_and_each_option() {
        assert_eq!(
            parse(args(&[])),
            Ok(Options {
                out_dir: None,
                target: TARGET.to_owned(),
                include: None
            })
        );
        assert_eq!(
            parse(args(&[
                "--target",
                "aarch64-apple-darwin",
                "--out-dir",
                "out"
            ])),
            Ok(Options {
                out_dir: Some(PathBuf::from("out")),
                target: "aarch64-apple-darwin".to_owned(),
                include: None
            })
        );
        assert_eq!(
            parse(args(&["--include", "binaries", "--built-from", "abc123"])),
            Ok(Options {
                out_dir: None,
                target: TARGET.to_owned(),
                include: Some((PathBuf::from("binaries"), "abc123".to_owned()))
            })
        );
    }

    #[test]
    fn rejects_an_unknown_target_and_a_half_include() {
        assert_eq!(
            parse(args(&["--target", "riscv64gc-unknown-linux-gnu"])),
            Err(
                "--target must be one of x86_64-unknown-linux-gnu, x86_64-pc-windows-msvc, \
                 aarch64-apple-darwin, not riscv64gc-unknown-linux-gnu."
                    .to_owned()
            )
        );
        assert_eq!(
            parse(args(&["--include", "binaries"])),
            Err(format!("--include and --built-from go together. {USAGE}"))
        );
        assert_eq!(
            parse(args(&[
                "--target",
                "x86_64-pc-windows-msvc",
                "--include",
                "binaries",
                "--built-from",
                "abc123"
            ])),
            Err(format!(
                "--include works only for {TARGET}, which builds the installer."
            ))
        );
        assert_eq!(parse(args(&["--out-dir"])), Err(USAGE.to_owned()));
        assert_eq!(
            parse(args(&["--out-dir", "a", "--out-dir", "b"])),
            Err(USAGE.to_owned())
        );
    }

    #[test]
    fn only_paths_outside_the_build_count_as_built() {
        let diff = "CHANGELOG.md\nREADME.md\nrcr.toml\ndocs/cli.md\n.github/workflows/release.yml\n\
                    crates/azure-double/Cargo.toml\nCargo.lock\ndocs.rs\n";
        assert_eq!(
            built_paths(diff),
            ["crates/azure-double/Cargo.toml", "Cargo.lock", "docs.rs"]
        );
        assert_eq!(
            built_paths("CHANGELOG.md\ndocs/releases.md\n"),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn an_included_archive_must_hold_the_executable_of_its_target() {
        let dir = workspace_root().join("target/tmp/package-included");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let target = "x86_64-pc-windows-msvc";
        let name = archive_name_for("1.2.3", target);
        let file = |path| File {
            path,
            mode: 0o755,
            bytes: b"bytes".to_vec(),
        };
        let good = archive(&stem_for("1.2.3", target), &[file("bin/azure-double.exe")]).unwrap();
        fs::write(dir.join(&name), &good).unwrap();
        assert_eq!(
            included(&dir, "1.2.3", target).unwrap(),
            (name.clone(), good)
        );

        let wrong = archive(&stem_for("1.2.3", target), &[file("bin/azure-double")]).unwrap();
        fs::write(dir.join(&name), wrong).unwrap();
        assert_eq!(
            included(&dir, "1.2.3", target).unwrap_err().to_string(),
            format!(
                "{name} does not hold azure-double-1.2.3-x86_64-pc-windows-msvc/bin/azure-double.exe."
            )
        );

        fs::write(dir.join(&name), b"not gzip").unwrap();
        assert!(
            included(&dir, "1.2.3", target)
                .unwrap_err()
                .to_string()
                .starts_with(&format!("{name} is not a tar.gz archive: "))
        );
    }

    #[test]
    fn a_long_path_reads_back_from_the_prefix_and_name_fields() {
        let path = "share/doc/azure-double/a-file-name-long-enough-to-need-the-ustar-prefix-field-of-the-header.txt";
        let stem = stem_for("1.2.3", "aarch64-apple-darwin");
        let bytes = archive(
            &stem,
            &[File {
                path,
                mode: 0o644,
                bytes: vec![7; 600],
            }],
        )
        .unwrap();
        let names = entries(&bytes).unwrap();
        assert_eq!(names.last().unwrap(), &format!("{stem}/{path}"));
    }
}
