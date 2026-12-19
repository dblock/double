//! Builds a release of `azure-double` as `cargo xtask package`: an installer script, a `tar.gz`
//! archive with the same files, and a `SHA256SUMS` file that lists both.
//!
//! Both artifacts install the same three files under a prefix such as `/usr/local`:
//! `bin/azure-double`, and `share/doc/azure-double/LICENSE` and `THIRD-PARTY-NOTICES.txt`. The
//! installer needs only a POSIX shell and the coreutils that a minimal Linux image has, so it
//! works where `tar` and `gzip` aren't installed.
//!
//! With `--target`, the task builds only the archive for another target in
//! [`release::TARGETS`], on a machine of that target. `--include` adds those archives to the
//! Linux build's output after checking them. `--built-from <commit>` checks that the working tree
//! matches `HEAD`, and that `HEAD` differs from the commit that the caller says built those
//! archives only in release version lines.

mod archive;
mod built_from;

use std::error::Error;
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use flate2::{Compression, GzBuilder};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{cargo, notices, release, workspace_root};

/// The package whose executable a release ships.
pub const PACKAGE: &str = release::PACKAGES[0];
/// The target whose build also writes the installer and adds the other targets' archives.
pub const TARGET: &str = release::TARGETS[0];
/// The checksum file beside the artifacts.
pub const SUMS: &str = "SHA256SUMS";

const USAGE: &str = "Usage: cargo xtask package [--out-dir <directory>] [--target <target>] \
                     [--include <directory> --built-from <commit>]";
const LICENSE: &str = "share/doc/azure-double/LICENSE";
const NOTICES: &str = "share/doc/azure-double/THIRD-PARTY-NOTICES.txt";
const BLOCK: usize = 512;

/// The product version, its manifest, and the directory Cargo builds into, as `cargo metadata`
/// reports them.
#[derive(Debug)]
pub struct Metadata {
    pub version: String,
    pub manifest: PathBuf,
    pub target_dir: PathBuf,
}

/// Reads the version and manifest of [`PACKAGE`] and the target directory from
/// `cargo metadata`.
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
    let package = metadata["packages"]
        .as_array()
        .and_then(|packages| packages.iter().find(|package| package["name"] == PACKAGE))
        .ok_or_else(|| format!("cargo metadata does not list the {PACKAGE} package"))?;
    let (Some(version), Some(manifest)) = (
        package["version"].as_str(),
        package["manifest_path"].as_str(),
    ) else {
        return Err(format!("cargo metadata lists no version or manifest of {PACKAGE}").into());
    };
    let target_dir = metadata["target_directory"]
        .as_str()
        .ok_or("cargo metadata does not report a target directory")?;
    Ok(Metadata {
        version: version.to_owned(),
        manifest: PathBuf::from(manifest),
        target_dir: PathBuf::from(target_dir),
    })
}

/// The name an archive starts with, and the directory it holds, such as
/// `azure-double-0.1.0-x86_64-unknown-linux-gnu`.
pub fn stem(version: &str, target: &str) -> String {
    format!("{PACKAGE}-{version}-{target}")
}

/// The installer's file name. Only [`TARGET`] has an installer.
pub fn installer_name(version: &str) -> String {
    format!("{}-install.sh", stem(version, TARGET))
}

/// The file name of the archive for `target`.
pub fn archive_name(version: &str, target: &str) -> String {
    format!("{}.tar.gz", stem(version, target))
}

/// Whether `bytes` is an executable for `target`, by its format and the machine it names: a
/// 64-bit Mach-O file for arm64 on macOS, or an ELF file for x86-64 otherwise.
fn is_executable_for(target: &str, bytes: &[u8]) -> bool {
    let u16_at = |at: usize| {
        bytes
            .get(at..at + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let u32_at = |at: usize| {
        bytes
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    if target.contains("-apple-") {
        u32_at(0) == Some(0xfeed_facf) && u32_at(4) == Some(0x0100_000c)
    } else {
        bytes.starts_with(b"\x7fELF") && u16_at(18) == Some(0x3e)
    }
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

/// A file the task writes: its name and its bytes.
type Artifact = (String, Vec<u8>);

/// One installed file: its path under the prefix, its mode, and its bytes.
struct File {
    path: &'static str,
    mode: u32,
    bytes: Vec<u8>,
}

/// The files an archive for `target` holds, in order.
fn files(executable: Vec<u8>, license: Vec<u8>, notices: Vec<u8>) -> [File; 3] {
    [
        File {
            path: "bin/azure-double",
            mode: 0o755,
            bytes: executable,
        },
        File {
            path: LICENSE,
            mode: 0o644,
            bytes: license,
        },
        File {
            path: NOTICES,
            mode: 0o644,
            bytes: notices,
        },
    ]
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
    let (mut out_dir, mut target, mut include_dir, mut built_from) = (None, None, None, None);
    let mut args = args.into_iter();
    while let Some(flag) = args.next() {
        let value = args.next().ok_or(USAGE)?;
        match flag.to_str() {
            Some("--out-dir") if out_dir.is_none() => out_dir = Some(PathBuf::from(value)),
            Some("--include") if include_dir.is_none() => include_dir = Some(PathBuf::from(value)),
            Some(name @ ("--target" | "--built-from")) => {
                let slot = if name == "--target" {
                    &mut target
                } else {
                    &mut built_from
                };
                if slot.is_some() {
                    return Err(USAGE.into());
                }
                *slot = Some(value.into_string().map_err(|value| {
                    format!("{name} {} is not UTF-8. {USAGE}", value.display())
                })?);
            }
            _ => return Err(USAGE.into()),
        }
    }
    let target = target.unwrap_or_else(|| TARGET.to_owned());
    if !release::TARGETS.contains(&target.as_str()) {
        return Err(format!(
            "--target must be one of {}, not {target}.",
            release::TARGETS.join(", ")
        ));
    }
    let include = match (include_dir, built_from) {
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

/// Builds the release and writes the installer, the archives, and `SHA256SUMS`.
///
/// # Errors
///
/// Returns an error when the arguments are invalid, the included archives were built from other
/// source or don't match this build, the locked dependencies can't be fetched, the notices are
/// stale or can't be generated, the build fails, or a file can't be written.
pub fn run(args: impl IntoIterator<Item = OsString>) -> Result<(), Box<dyn Error>> {
    let Options {
        out_dir,
        target,
        include,
    } = parse(args)?;
    let metadata = metadata()?;
    let version = &metadata.version;
    // Check the included archives' source first, so a release stops before the long build.
    if let Some((_, commit)) = &include {
        let manifest = metadata
            .manifest
            .strip_prefix(workspace_root())
            .map_err(|error| format!("the {PACKAGE} manifest is outside the workspace: {error}"))?
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        built_from::check(workspace_root(), commit, &[&manifest, "Cargo.lock"])?;
    }
    // The notices reader runs `cargo metadata` and `cargo tree` `--offline`, so a checkout
    // whose Cargo cache doesn't yet hold the workspace's dependencies needs them fetched first.
    // Fetching before the notices, rather than relying on the build to fetch them later, keeps
    // the notices reader's `--offline` contract true on a fresh machine too.
    fetch()?;
    // The notices come next, so stale notices stop the task before the build.
    let notices = notices::checked(&workspace_root().join("Cargo.toml"))?
        .text
        .into_bytes();
    // A Windows checkout can hold CRLF line endings; the release ships LF.
    let license = fs::read_to_string(workspace_root().join("LICENSE.TXT"))
        .map_err(|error| format!("could not read LICENSE.TXT: {error}"))?
        .replace("\r\n", "\n")
        .into_bytes();
    let included = match &include {
        Some((dir, _)) => included(dir, version, &license, &notices)?,
        None => Vec::new(),
    };
    let out_dir = out_dir.unwrap_or_else(|| default_out_dir(&metadata));
    let mut names = vec![archive_name(version, &target), SUMS.to_owned()];
    if target == TARGET {
        names.push(installer_name(version));
    }
    names.extend(included.iter().map(|(name, _)| name.clone()));
    // Stop before the build, so a stale file never sits beside a SHA256SUMS that omits it.
    others_in(&out_dir, &names)?;
    let binary = build(&cargo(), &["--target", &target])?;
    let executable = fs::read(&binary)
        .map_err(|error| format!("could not read {}: {error}", binary.display()))?;
    let files = files(executable, license, notices);
    // Again, in case the build wrote into the output directory.
    others_in(&out_dir, &names)?;

    fs::create_dir_all(&out_dir)?;
    let mut artifacts = Vec::new();
    if target == TARGET {
        artifacts.push((installer_name(version), installer(version, &files)?));
    }
    artifacts.push((
        archive_name(version, &target),
        archive(&stem(version, &target), &files)?,
    ));
    artifacts.extend(included);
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

/// Fails when `dir` holds anything but the files in `names`, which this run writes, so
/// `SHA256SUMS` lists every file in it. An existing entry with one of those names must be a
/// regular file, not a directory or a link that the write would follow. It removes nothing.
fn others_in(dir: &Path, names: &[String]) -> Result<(), Box<dyn Error>> {
    let listing = match fs::read_dir(dir) {
        Ok(listing) => listing,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("could not read {}: {error}", dir.display()).into()),
    };
    let mut others = Vec::new();
    for entry in listing {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !names.contains(&name) || !entry.file_type()?.is_file() {
            others.push(name);
        }
    }
    others.sort();
    if others.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{} holds files that this run doesn't write: {}. Remove them, or pass an empty \
             --out-dir.",
            dir.display(),
            others.join(", ")
        )
        .into())
    }
}

/// Reads the archive of each target other than [`TARGET`] from `dir`, and checks that it is
/// this version's archive for its target and ships this build's `license` and `notices`. Any
/// other `.tar.gz` file in `dir` fails, so an archive of another version can't go unnoticed.
fn included(
    dir: &Path,
    version: &str,
    license: &[u8],
    notices: &[u8],
) -> Result<Vec<Artifact>, Box<dyn Error>> {
    let others = &release::TARGETS[1..];
    let names: Vec<String> = others
        .iter()
        .map(|target| archive_name(version, target))
        .collect();
    let listing =
        fs::read_dir(dir).map_err(|error| format!("could not read {}: {error}", dir.display()))?;
    for entry in listing {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if name.ends_with(".tar.gz") && !names.contains(&name) {
            return Err(format!(
                "{} holds {name}, which is not the archive of {PACKAGE} {version} for {}.",
                dir.display(),
                others.join(" or ")
            )
            .into());
        }
    }
    let mut archives = Vec::new();
    for (target, name) in others.iter().zip(names) {
        let path = dir.join(&name);
        let bytes = fs::read(&path)
            .map_err(|error| format!("could not read {}: {error}", path.display()))?;
        let docs = check_archive(&name, &bytes, version, target)?;
        if docs.license != license || docs.notices != notices {
            return Err(format!(
                "{name} ships another LICENSE or THIRD-PARTY-NOTICES.txt than this build."
            )
            .into());
        }
        archives.push((name, bytes));
    }
    Ok(archives)
}

/// The license and notices an archive ships beside its executable.
pub struct Docs {
    pub license: Vec<u8>,
    pub notices: Vec<u8>,
}

/// Checks that `bytes`, the file `name`, holds exactly the entries that this task writes in the
/// archive of `version` for `target`, with an executable for that target, and returns the
/// license and notices it ships.
///
/// # Errors
///
/// Returns an error naming the file when it isn't a `tar.gz` archive, its entries differ, or
/// its executable isn't one for `target`.
pub fn check_archive(
    name: &str,
    bytes: &[u8],
    version: &str,
    target: &str,
) -> Result<Docs, Box<dyn Error>> {
    let entries = archive::entries(bytes)
        .map_err(|error| format!("{name} is not a tar.gz archive: {error}"))?;
    let stem = stem(version, target);
    let expected = files(Vec::new(), Vec::new(), Vec::new());
    let expected: Vec<(String, u32, u8)> = directories(&stem, &expected)
        .into_iter()
        .map(|directory| (directory, 0o755, b'5'))
        .chain(
            expected
                .iter()
                .map(|file| (format!("{stem}/{}", file.path), file.mode, b'0')),
        )
        .collect();
    let found: Vec<(String, u32, u8)> = entries
        .iter()
        .map(|entry| (entry.path.clone(), entry.mode, entry.kind))
        .collect();
    if found != expected {
        let paths: Vec<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
        return Err(format!(
            "{name} does not hold the files of {PACKAGE} {version} for {target}: it holds {}.",
            paths.join(", ")
        )
        .into());
    }
    let data = |index: usize| entries[expected.len() - 3 + index].data.clone();
    if !is_executable_for(target, &data(0)) {
        return Err(format!("{name} holds no executable for {target}.").into());
    }
    Ok(Docs {
        license: data(1),
        notices: data(2),
    })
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

/// Builds the release executable with `cargo` and the extra `cargo build` arguments, such as
/// a `--target`, and returns the path Cargo reports for it.
pub(crate) fn build(cargo: &OsStr, extra: &[&str]) -> Result<PathBuf, Box<dyn Error>> {
    let mut command = Command::new(cargo);
    command
        .args(["build", "--release", "--locked", "--package", PACKAGE])
        .args(extra);
    run_build(command, PACKAGE)
}

/// Runs a Cargo command that builds the target named `target`, and returns the path Cargo
/// reports for its executable. The Cargo process has ended when this returns.
pub(crate) fn run_build(mut command: Command, target: &str) -> Result<PathBuf, Box<dyn Error>> {
    let mut child = command
        .args(["--message-format", "json-render-diagnostics"])
        .current_dir(workspace_root())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not start cargo to build {target}: {error}"))?;
    let stdout = child.stdout.take().ok_or("cargo has no standard output")?;
    let mut executable = None;
    let mut unread: Option<Box<dyn Error>> = None;
    for line in BufReader::new(stdout).lines() {
        let message = match line
            .map_err(Box::<dyn Error>::from)
            .and_then(|line| Ok(serde_json::from_str::<Value>(&line)?))
        {
            Ok(message) => message,
            Err(error) => {
                unread = Some(error);
                break;
            }
        };
        if message["reason"] == "compiler-artifact"
            && message["target"]["name"] == target
            && let Some(path) = message["executable"].as_str()
        {
            executable = Some(PathBuf::from(path));
        }
    }
    if let Some(error) = unread {
        // Cargo may still run, so end it before reporting the line that couldn't be read.
        let _ = child.kill();
        let _ = child.wait();
        return Err(
            format!("could not read cargo's messages while building {target}: {error}").into(),
        );
    }
    let status = child.wait()?;
    if !status.success() {
        return Err(format!("cargo build of {target} failed: {status}").into());
    }
    executable.ok_or_else(|| format!("cargo build reported no {target} executable").into())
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

/// The directories of an archive: `stem` and each directory under it that `files` need, each
/// once, in the order the files first need it.
fn directories(stem: &str, files: &[File]) -> Vec<String> {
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
    directories
}

/// The archive: one directory named `stem` that holds the files under their prefix paths,
/// owned by root, with every entry time 0, so the same build always gives the same bytes.
fn archive(stem: &str, files: &[File]) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut tar = Vec::new();
    // Each directory comes before its contents.
    for directory in &directories(stem, files) {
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

/// The archive this task writes for `version` and `target` with the given file contents.
#[cfg(test)]
pub(crate) fn test_archive(
    version: &str,
    target: &str,
    executable: &[u8],
    license: &[u8],
    notices: &[u8],
) -> Vec<u8> {
    let files = files(executable.to_vec(), license.to_vec(), notices.to_vec());
    archive(&stem(version, target), &files).expect("the archive is written")
}

/// The headers of an executable for `target`, as [`is_executable_for`] reads them.
#[cfg(test)]
pub(crate) fn test_executable(target: &str) -> Vec<u8> {
    let mut bytes = vec![0; 0x90];
    if target.contains("-apple-") {
        bytes[..4].copy_from_slice(&0xfeed_facf_u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&0x0100_000c_u32.to_le_bytes());
    } else {
        bytes[..4].copy_from_slice(b"\x7fELF");
        bytes[18..20].copy_from_slice(&0x3e_u16.to_le_bytes());
    }
    bytes
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// A directory that no earlier run created. Dropping it ends the stand-in for Cargo whose
    /// process ID is in `cargo.pid`, if any, and removes the directory, also when an assertion
    /// fails.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            loop {
                let index = NEXT.fetch_add(1, Ordering::Relaxed);
                let dir = std::env::temp_dir().join(format!(
                    "xtask-package-{}-{name}-{index}",
                    std::process::id()
                ));
                match fs::create_dir(&dir) {
                    Ok(()) => return Self(dir),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => panic!("could not create {}: {error}", dir.display()),
                }
            }
        }

        #[cfg(unix)]
        /// Writes an executable shell script. A child process writes it, so no process that
        /// another test thread starts holds the file open for writing when the script runs.
        fn script(&self, name: &str, text: &str) -> PathBuf {
            let path = self.0.join(name);
            let mut writer = Command::new("/bin/sh")
                .args(["-c", r#"cat > "$0" && chmod 700 "$0""#])
                .arg(&path)
                .stdin(Stdio::piped())
                .spawn()
                .expect("the shell starts");
            writer
                .stdin
                .take()
                .expect("the shell reads the script")
                .write_all(text.as_bytes())
                .expect("the script is sent");
            assert!(writer.wait().expect("the shell ends").success());
            path
        }

        #[cfg(unix)]
        /// Whether the process whose ID is in `cargo.pid` still exists, running or ended but
        /// not waited for. Fails when the file is missing or holds no process ID.
        fn cargo_running(&self) -> bool {
            let id = fs::read_to_string(self.0.join("cargo.pid"))
                .expect("the stand-in for Cargo records its process ID");
            let id: u32 = id
                .trim()
                .parse()
                .unwrap_or_else(|error| panic!("{id:?} is no process ID: {error}"));
            signal(id, "0")
        }
    }

    #[cfg(unix)]
    /// Sends a signal to a process, and returns whether the process exists.
    fn signal(id: u32, signal: &str) -> bool {
        Command::new("/bin/sh")
            .args(["-c", r#"kill -"$0" "$1" 2> /dev/null"#, signal])
            .arg(id.to_string())
            .status()
            .expect("the shell starts")
            .success()
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            #[cfg(unix)]
            if let Some(id) = fs::read_to_string(self.0.join("cargo.pid"))
                .ok()
                .and_then(|id| id.trim().parse().ok())
            {
                signal(id, "9");
            }
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn build_forwards_its_arguments_and_returns_the_package_executable() {
        let scratch = Scratch::new("build");
        // The stand-in records its arguments and reports an executable for the requested target
        // between two others.
        let messages = ["before", PACKAGE, "after"].map(|target| {
            serde_json::json!({
                "reason": "compiler-artifact",
                "target": {"name": target},
                "executable": scratch.0.join(target),
            })
            .to_string()
        });
        fs::write(scratch.0.join("cargo.json"), messages.join("\n") + "\n")
            .expect("the messages are written");
        let cargo = scratch.script(
            "cargo",
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.args\"\ncat \"$0.json\"\n",
        );

        let executable = build(
            cargo.as_os_str(),
            &["--target", TARGET, "--features", "marker"],
        )
        .expect("the build");

        assert_eq!(executable, scratch.0.join(PACKAGE));
        let args = fs::read_to_string(scratch.0.join("cargo.args")).expect("the arguments");
        assert_eq!(
            args.lines().collect::<Vec<_>>(),
            [
                "build",
                "--release",
                "--locked",
                "--package",
                PACKAGE,
                "--target",
                TARGET,
                "--features",
                "marker",
                "--message-format",
                "json-render-diagnostics",
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn run_build_ends_a_cargo_that_prints_a_line_that_is_not_a_message() {
        let scratch = Scratch::new("unreadable");
        let cargo = scratch.script(
            "cargo",
            "#!/bin/sh\necho $$ > \"$0.pid\"\necho 'not a message'\nexec sleep 600\n",
        );

        let result = run_build(Command::new(cargo), "azure-double");

        let running = scratch.cargo_running();
        let error = result.expect_err("the line is no message").to_string();
        assert!(
            error.starts_with("could not read cargo's messages while building azure-double: "),
            "{error}"
        );
        assert!(!running, "the stand-in for Cargo still runs");
    }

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
    fn rejects_an_unknown_target_a_half_include_and_a_repeated_option() {
        assert_eq!(
            parse(args(&["--target", "riscv64gc-unknown-linux-gnu"])),
            Err(
                "--target must be one of x86_64-unknown-linux-gnu, aarch64-apple-darwin, not \
                 riscv64gc-unknown-linux-gnu."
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
                "aarch64-apple-darwin",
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
        for flag in ["--out-dir", "--target", "--include", "--built-from"] {
            assert_eq!(
                parse(args(&[flag, TARGET, flag, TARGET])),
                Err(USAGE.to_owned()),
                "{flag} twice"
            );
        }
    }

    #[test]
    fn check_archive_reads_back_what_archive_writes_for_each_target() {
        for target in release::TARGETS {
            let name = archive_name("1.2.3", target);
            let bytes = test_archive(
                "1.2.3",
                target,
                &test_executable(target),
                b"license",
                b"notices",
            );
            let docs = check_archive(&name, &bytes, "1.2.3", target).expect("the archive");
            assert_eq!(
                (docs.license.as_slice(), docs.notices.as_slice()),
                (&b"license"[..], &b"notices"[..])
            );
        }
        let mac = test_archive(
            "1.2.3",
            "aarch64-apple-darwin",
            &test_executable("aarch64-apple-darwin"),
            b"license",
            b"notices",
        );
        let entries = archive::entries(&mac).expect("the entries");
        assert!(
            entries.iter().any(|entry| entry.path
                == "azure-double-1.2.3-aarch64-apple-darwin/bin/azure-double"
                && entry.mode == 0o755),
            "the macOS archive holds bin/azure-double"
        );
    }

    #[test]
    fn check_archive_rejects_another_version_target_or_executable() {
        let mac = "aarch64-apple-darwin";
        let bytes = test_archive("1.2.3", mac, &test_executable(mac), b"l", b"n");
        let error = |bytes: &[u8], version, target| {
            check_archive("file.tar.gz", bytes, version, target)
                .err()
                .expect("the archive is refused")
                .to_string()
        };

        let other_version = error(&bytes, "1.2.4", mac);
        assert!(
            other_version.starts_with(
                "file.tar.gz does not hold the files of azure-double 1.2.4 for \
                 aarch64-apple-darwin: it holds azure-double-1.2.3-aarch64-apple-darwin/, "
            ),
            "{other_version}"
        );
        let other_target = error(&bytes, "1.2.3", TARGET);
        assert!(
            other_target.starts_with("file.tar.gz does not hold the files of azure-double 1.2.3"),
            "{other_target}"
        );
        let mut intel = test_executable(mac);
        intel[4..8].copy_from_slice(&0x0100_0007_u32.to_le_bytes());
        let intel = test_archive("1.2.3", mac, &intel, b"l", b"n");
        assert_eq!(
            error(&intel, "1.2.3", mac),
            "file.tar.gz holds no executable for aarch64-apple-darwin."
        );
        let elf = test_archive("1.2.3", mac, &test_executable(TARGET), b"l", b"n");
        assert_eq!(
            error(&elf, "1.2.3", mac),
            "file.tar.gz holds no executable for aarch64-apple-darwin."
        );
        assert!(
            error(b"not gzip", "1.2.3", mac).starts_with("file.tar.gz is not a tar.gz archive: "),
        );
    }

    #[test]
    fn a_header_whose_checksum_does_not_match_is_refused() {
        use std::io::Read as _;

        let target = "aarch64-apple-darwin";
        let bytes = test_archive("1.2.3", target, &test_executable(target), b"l", b"n");
        let mut tar = Vec::new();
        flate2::read::GzDecoder::new(bytes.as_slice())
            .read_to_end(&mut tar)
            .expect("the archive decompresses");
        // The second header names azure-double-1.2.3-aarch64-apple-darwin/bin/; make it bim/.
        let at = BLOCK + "azure-double-1.2.3-aarch64-apple-darwin/bi".len();
        assert_eq!(tar[at], b'n');
        tar[at] = b'm';
        let mut gzip = GzBuilder::new().write(Vec::new(), Compression::best());
        gzip.write_all(&tar).expect("the archive compresses");
        let damaged = gzip.finish().expect("the archive compresses");

        let error = check_archive("file.tar.gz", &damaged, "1.2.3", target)
            .err()
            .expect("the damaged archive is refused")
            .to_string();
        assert!(
            error.starts_with(
                "file.tar.gz is not a tar.gz archive: the header of \
                 azure-double-1.2.3-aarch64-apple-darwin/bim/ has checksum "
            ),
            "{error}"
        );
    }

    #[test]
    fn a_header_that_is_not_posix_ustar_is_refused() {
        use std::io::Read as _;

        let target = "aarch64-apple-darwin";
        let bytes = test_archive("1.2.3", target, &test_executable(target), b"l", b"n");
        let mut tar = Vec::new();
        flate2::read::GzDecoder::new(bytes.as_slice())
            .read_to_end(&mut tar)
            .expect("the archive decompresses");
        // An old GNU header, whose prefix field holds other data, with a valid checksum.
        tar[257..265].copy_from_slice(b"ustar  \0");
        tar[148..156].fill(b' ');
        let sum: u32 = tar[..BLOCK].iter().map(|byte| u32::from(*byte)).sum();
        tar[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        let mut gzip = GzBuilder::new().write(Vec::new(), Compression::best());
        gzip.write_all(&tar).expect("the archive compresses");
        let error = check_archive(
            "file.tar.gz",
            &gzip.finish().expect("compressed"),
            "1.2.3",
            target,
        )
        .err()
        .expect("the GNU header is refused")
        .to_string();
        assert_eq!(
            error,
            "file.tar.gz is not a tar.gz archive: the header of \
             azure-double-1.2.3-aarch64-apple-darwin/ isn't a POSIX ustar header"
        );
    }

    #[test]
    fn bytes_after_the_archive_are_refused() {
        use std::io::Read as _;

        let target = "aarch64-apple-darwin";
        let bytes = test_archive("1.2.3", target, &test_executable(target), b"l", b"n");
        let error = |bytes: &[u8]| {
            check_archive("file.tar.gz", bytes, "1.2.3", target)
                .err()
                .expect("the damaged archive is refused")
                .to_string()
        };
        let mut gzip_tail = bytes.clone();
        gzip_tail.extend_from_slice(b"junk");
        assert_eq!(
            error(&gzip_tail),
            "file.tar.gz is not a tar.gz archive: bytes follow the gzip stream"
        );

        let mut tar = Vec::new();
        flate2::read::GzDecoder::new(bytes.as_slice())
            .read_to_end(&mut tar)
            .expect("the archive decompresses");
        let last = tar.len() - 1;
        tar[last] = 1;
        let mut gzip = GzBuilder::new().write(Vec::new(), Compression::best());
        gzip.write_all(&tar).expect("the archive compresses");
        let tar_tail = gzip.finish().expect("the archive compresses");
        assert_eq!(
            error(&tar_tail),
            "file.tar.gz is not a tar.gz archive: the archive doesn't end with two zero blocks"
        );
    }

    #[test]
    fn a_long_path_reads_back_from_the_prefix_and_name_fields() {
        let path = "share/doc/azure-double/a-file-name-long-enough-to-need-the-ustar-prefix-field-of-the-header.txt";
        let stem = stem("1.2.3", "aarch64-apple-darwin");
        let bytes = archive(
            &stem,
            &[File {
                path,
                mode: 0o644,
                bytes: vec![7; 600],
            }],
        )
        .expect("the archive");
        let entries = archive::entries(&bytes).expect("the entries");
        let last = entries.last().expect("an entry");
        assert_eq!(
            (last.path.as_str(), last.mode, last.data.as_slice()),
            (format!("{stem}/{path}").as_str(), 0o644, &[7; 600][..])
        );
    }

    #[test]
    fn an_out_dir_with_other_files_is_refused_and_left_alone() {
        let scratch = Scratch::new("out-dir");
        let names = [archive_name("1.2.3", TARGET), SUMS.to_owned()];
        others_in(&scratch.0.join("missing"), &names).expect("a missing directory is empty");
        fs::write(scratch.0.join(&names[0]), "old").expect("a file of this run");
        others_in(&scratch.0, &names).expect("a file this run writes again");

        let old = archive_name("1.2.2", TARGET);
        fs::write(scratch.0.join(&old), "old").expect("a file of an earlier version");
        assert_eq!(
            others_in(&scratch.0, &names)
                .expect_err("the old archive is refused")
                .to_string(),
            format!(
                "{} holds files that this run doesn't write: {old}. Remove them, or pass an \
                 empty --out-dir.",
                scratch.0.display()
            )
        );
        assert!(
            scratch.0.join(&old).exists(),
            "the old archive is left alone"
        );
        fs::remove_file(scratch.0.join(&old)).expect("the old archive is removed");

        fs::create_dir(scratch.0.join(SUMS)).expect("a directory named like a file");
        assert!(
            others_in(&scratch.0, &names).is_err(),
            "a directory is refused"
        );
        fs::remove_dir(scratch.0.join(SUMS)).expect("the directory is removed");

        let outside = scratch.0.join("outside");
        fs::create_dir(&outside).expect("a directory outside");
        let target = outside.join("kept");
        fs::write(&target, "kept").expect("a file outside");
        // Creating a symbolic link on Windows needs a privilege that a test can't assume.
        #[cfg(unix)]
        let names = [names[0].clone(), SUMS.to_owned(), "outside".to_owned()];
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, scratch.0.join(SUMS)).expect("a link");
        #[cfg(unix)]
        assert_eq!(
            others_in(&scratch.0, &names)
                .expect_err("a link is refused")
                .to_string(),
            format!(
                "{} holds files that this run doesn't write: {SUMS}, outside. Remove them, or \
                 pass an empty --out-dir.",
                scratch.0.display()
            )
        );
        assert_eq!(fs::read_to_string(&target).expect("kept"), "kept");
    }

    #[test]
    fn included_reads_the_archive_of_each_other_target() {
        let scratch = Scratch::new("included");
        let write = |version: &str, target: &str, notices: &[u8]| {
            let bytes = test_archive(version, target, &test_executable(target), b"l", notices);
            fs::write(scratch.0.join(archive_name(version, target)), &bytes)
                .expect("the archive is written");
            bytes
        };
        let error = |notices: &[u8]| {
            included(&scratch.0, "1.2.3", b"l", notices)
                .expect_err("the archives are refused")
                .to_string()
        };
        assert!(
            error(b"n").starts_with("could not read "),
            "the macOS archive is missing"
        );

        let mac = write("1.2.3", "aarch64-apple-darwin", b"n");
        fs::write(scratch.0.join(SUMS), "not an archive").expect("another file is written");
        assert_eq!(
            included(&scratch.0, "1.2.3", b"l", b"n").expect("the archives"),
            [(archive_name("1.2.3", "aarch64-apple-darwin"), mac)]
        );
        assert_eq!(
            error(b"other notices"),
            "azure-double-1.2.3-aarch64-apple-darwin.tar.gz ships another LICENSE or \
             THIRD-PARTY-NOTICES.txt than this build."
        );

        write("1.2.2", "aarch64-apple-darwin", b"n");
        assert_eq!(
            error(b"n"),
            format!(
                "{} holds azure-double-1.2.2-aarch64-apple-darwin.tar.gz, which is not the \
                 archive of azure-double 1.2.3 for aarch64-apple-darwin.",
                scratch.0.display()
            )
        );
    }

    #[test]
    #[cfg(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    ))]
    fn this_test_executable_is_one_for_its_own_target() {
        let target = if cfg!(target_os = "linux") {
            "x86_64-unknown-linux-gnu"
        } else {
            "aarch64-apple-darwin"
        };
        let path = std::env::current_exe().expect("the test executable's path");
        let bytes = fs::read(&path).expect("the test executable");
        assert!(is_executable_for(target, &bytes), "{}", path.display());
        let others = release::TARGETS.iter().filter(|other| **other != target);
        for other in others {
            assert!(!is_executable_for(other, &bytes), "{other}");
        }
    }
}
