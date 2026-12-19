//! Builds a release of `azure-double` as `cargo xtask package`: an installer script, a `tar.gz`
//! archive with the same files, and a `SHA256SUMS` file that lists both.
//!
//! Both artifacts install the same three files under a prefix such as `/usr/local`:
//! `bin/azure-double`, and `share/doc/azure-double/LICENSE` and `THIRD-PARTY-NOTICES.txt`. The
//! installer needs only a POSIX shell and the coreutils that a minimal Linux image has, so it
//! works where `tar` and `gzip` aren't installed.
//!
//! With `--target`, the task builds only the archive for another target in
//! [`release::TARGETS`], on a machine of that target. The Windows archive is a `zip` file with
//! the same layout, whose executable is `bin/azure-double.exe`. `--include` adds the archives of
//! the targets in [`release::INCLUDED`] to the Linux build's output after checking them.
//! `--built-from <commit>` checks that the working tree matches `HEAD`, and that `HEAD` differs
//! from the commit that the caller says built those archives only in release version lines.

mod archive;
mod built_from;
mod zip;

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

/// Whether `target` is a Windows target, whose archive is a `zip` file.
fn is_windows(target: &str) -> bool {
    target.contains("-windows-")
}

/// The file name of the archive for `target`: a `zip` file for Windows, a `tar.gz` file
/// otherwise.
pub fn archive_name(version: &str, target: &str) -> String {
    let extension = if is_windows(target) { "zip" } else { "tar.gz" };
    format!("{}.{extension}", stem(version, target))
}

/// Whether `bytes` is an executable for `target`, by its format and the machine it names: a
/// 64-bit Mach-O file for arm64 on macOS, a PE file for x86-64 on Windows, or an ELF file for
/// x86-64 otherwise.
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
    } else if is_windows(target) {
        // The MS-DOS header holds the offset of the PE signature, which the COFF header's
        // machine field follows.
        let pe = u32_at(0x3c).and_then(|at| usize::try_from(at).ok());
        bytes.starts_with(b"MZ")
            && pe.is_some_and(|at| {
                bytes.get(at..at + 4) == Some(b"PE\0\0") && u16_at(at + 4) == Some(0x8664)
            })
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
fn files(target: &str, executable: Vec<u8>, license: Vec<u8>, notices: Vec<u8>) -> [File; 3] {
    [
        File {
            path: if is_windows(target) {
                "bin/azure-double.exe"
            } else {
                "bin/azure-double"
            },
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

/// An archive entry's path, its mode, and its tar type flag.
type Shape = (String, u32, u8);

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
    let files = files(&target, executable, license, notices);
    // Again, in case the build wrote into the output directory.
    others_in(&out_dir, &names)?;

    fs::create_dir_all(&out_dir)?;
    let mut artifacts = Vec::new();
    if target == TARGET {
        artifacts.push((installer_name(version), installer(version, &files)?));
    }
    let stem = stem(version, &target);
    let archive = if is_windows(&target) {
        zip_archive(&stem, &files)?
    } else {
        archive(&stem, &files)?
    };
    artifacts.push((archive_name(version, &target), archive));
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

/// Reads the archive of each target in [`release::INCLUDED`] from `dir`, and checks that it is
/// this version's archive for its target and ships this build's `license` and `notices`. Any
/// other `.tar.gz` or `.zip` file in `dir` fails, so an archive of another version can't go
/// unnoticed.
fn included(
    dir: &Path,
    version: &str,
    license: &[u8],
    notices: &[u8],
) -> Result<Vec<Artifact>, Box<dyn Error>> {
    let others = &release::INCLUDED;
    let names: Vec<String> = others
        .iter()
        .map(|target| archive_name(version, target))
        .collect();
    let listing =
        fs::read_dir(dir).map_err(|error| format!("could not read {}: {error}", dir.display()))?;
    for entry in listing {
        let name = entry?.file_name().to_string_lossy().into_owned();
        let archive = [".tar.gz", ".zip"].iter().any(|end| name.ends_with(end));
        if archive && !names.contains(&name) {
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
/// Returns an error naming the file when it isn't a `tar.gz` archive, or a `zip` archive for
/// Windows, its entries differ, or its executable isn't one for `target`.
pub fn check_archive(
    name: &str,
    bytes: &[u8],
    version: &str,
    target: &str,
) -> Result<Docs, Box<dyn Error>> {
    let stem = stem(version, target);
    let expected = files(target, Vec::new(), Vec::new(), Vec::new());
    let directories = directories(&stem, &expected);
    let paths = directories
        .iter()
        .cloned()
        .chain(expected.iter().map(|file| format!("{stem}/{}", file.path)));
    // Each entry as its path, its mode and type in a tar archive, and its bytes. A zip entry
    // has no mode, and its path tells a directory from a file.
    let (found, expected): (Vec<(Shape, Vec<u8>)>, Vec<Shape>) = if is_windows(target) {
        let entries =
            zip::entries(bytes).map_err(|error| format!("{name} is not a zip archive: {error}"))?;
        let found = entries
            .into_iter()
            .map(|entry| ((entry.path, 0, 0), entry.data))
            .collect();
        (found, paths.map(|path| (path, 0, 0)).collect())
    } else {
        let entries = archive::entries(bytes)
            .map_err(|error| format!("{name} is not a tar.gz archive: {error}"))?;
        let found = entries
            .into_iter()
            .map(|entry| ((entry.path, entry.mode, entry.kind), entry.data))
            .collect();
        let kinds = directories
            .iter()
            .map(|_| (0o755, b'5'))
            .chain(expected.iter().map(|file| (file.mode, b'0')));
        let expected = paths
            .zip(kinds)
            .map(|(path, (mode, kind))| (path, mode, kind))
            .collect();
        (found, expected)
    };
    let directory_holds_data = found
        .iter()
        .any(|((path, ..), data)| path.ends_with('/') && !data.is_empty());
    if !found.iter().map(|(shape, _)| shape).eq(&expected) || directory_holds_data {
        let paths: Vec<&str> = found.iter().map(|((path, ..), _)| path.as_str()).collect();
        return Err(format!(
            "{name} does not hold the files of {PACKAGE} {version} for {target}: it holds {}.",
            paths.join(", ")
        )
        .into());
    }
    let data = |index: usize| found[expected.len() - 3 + index].1.clone();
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

/// The Windows archive: the same directory and files as [`archive()`] writes, as a `zip` file.
fn zip_archive(stem: &str, files: &[File]) -> Result<Vec<u8>, Box<dyn Error>> {
    let entries: Vec<zip::Entry> = directories(stem, files)
        .into_iter()
        .map(|path| zip::Entry {
            path,
            data: Vec::new(),
        })
        .chain(files.iter().map(|file| zip::Entry {
            path: format!("{stem}/{}", file.path),
            data: file.bytes.clone(),
        }))
        .collect();
    zip::write(&entries)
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
    let files = files(
        target,
        executable.to_vec(),
        license.to_vec(),
        notices.to_vec(),
    );
    let stem = stem(version, target);
    if is_windows(target) {
        zip_archive(&stem, &files)
    } else {
        archive(&stem, &files)
    }
    .expect("the archive is written")
}

/// The headers of an executable for `target`, as [`is_executable_for`] reads them.
#[cfg(test)]
pub(crate) fn test_executable(target: &str) -> Vec<u8> {
    let mut bytes = vec![0; 0x90];
    if target.contains("-apple-") {
        bytes[..4].copy_from_slice(&0xfeed_facf_u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&0x0100_000c_u32.to_le_bytes());
    } else if is_windows(target) {
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3c..0x40].copy_from_slice(&0x80_u32.to_le_bytes());
        bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
        bytes[0x84..0x86].copy_from_slice(&0x8664_u16.to_le_bytes());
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
                "--target must be one of x86_64-unknown-linux-gnu, aarch64-apple-darwin, \
                 x86_64-pc-windows-msvc, not riscv64gc-unknown-linux-gnu."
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

    const WINDOWS: &str = "x86_64-pc-windows-msvc";

    fn windows_zip(executable: &[u8]) -> Vec<u8> {
        test_archive("1.2.3", WINDOWS, executable, b"license", b"notices")
    }

    fn zip_error(bytes: &[u8]) -> String {
        check_archive("file.zip", bytes, "1.2.3", WINDOWS)
            .err()
            .expect("the archive is refused")
            .to_string()
    }

    #[test]
    fn the_windows_archive_is_a_zip_file_with_the_same_layout() {
        assert_eq!(
            archive_name("1.2.3", WINDOWS),
            "azure-double-1.2.3-x86_64-pc-windows-msvc.zip"
        );
        let bytes = windows_zip(&test_executable(WINDOWS));
        assert_eq!(
            bytes,
            windows_zip(&test_executable(WINDOWS)),
            "the bytes repeat"
        );
        let entries = zip::entries(&bytes).expect("the entries");
        let stem = "azure-double-1.2.3-x86_64-pc-windows-msvc";
        let paths: Vec<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                format!("{stem}/"),
                format!("{stem}/bin/"),
                format!("{stem}/share/"),
                format!("{stem}/share/doc/"),
                format!("{stem}/share/doc/azure-double/"),
                format!("{stem}/bin/azure-double.exe"),
                format!("{stem}/share/doc/azure-double/LICENSE"),
                format!("{stem}/share/doc/azure-double/THIRD-PARTY-NOTICES.txt"),
            ]
        );
        assert_eq!(entries[5].data, test_executable(WINDOWS));
        // Every local header is dated 1980-01-01 00:00, and the files are deflated.
        let mut at = 0;
        for entry in &entries {
            assert_eq!(&bytes[at..at + 4], b"PK\x03\x04");
            assert_eq!(&bytes[at + 10..at + 14], &[0, 0, 0x21, 0], "{}", entry.path);
            let method = if entry.path.ends_with('/') { 0 } else { 8 };
            assert_eq!(bytes[at + 8], method, "{}", entry.path);
            let compressed = u32::from_le_bytes(bytes[at + 18..at + 22].try_into().expect("4"));
            at += 30 + entry.path.len() + usize::try_from(compressed).expect("a size");
        }
    }

    #[test]
    fn check_archive_rejects_a_windows_executable_for_another_machine_or_format() {
        let mut arm = test_executable(WINDOWS);
        arm[0x84..0x86].copy_from_slice(&0xaa64_u16.to_le_bytes());
        let mut no_signature = test_executable(WINDOWS);
        no_signature[0x80..0x84].copy_from_slice(b"NE\0\0");
        let mut far_signature = test_executable(WINDOWS);
        far_signature[0x3c..0x40].copy_from_slice(&0xffff_u32.to_le_bytes());
        let mut no_mz = test_executable(WINDOWS);
        no_mz[..2].copy_from_slice(b"ZM");
        for executable in [
            arm,
            no_signature,
            far_signature,
            no_mz,
            test_executable(TARGET),
            test_executable("aarch64-apple-darwin"),
        ] {
            assert_eq!(
                zip_error(&windows_zip(&executable)),
                "file.zip holds no executable for x86_64-pc-windows-msvc."
            );
        }
        let pe = windows_zip(&test_executable(WINDOWS));
        for target in [TARGET, "aarch64-apple-darwin"] {
            let error = check_archive("file.tar.gz", &pe, "1.2.3", target)
                .err()
                .expect("a zip file is not a tar.gz archive")
                .to_string();
            assert!(
                error.starts_with("file.tar.gz is not a tar.gz archive: "),
                "{error}"
            );
        }
        let mac = "aarch64-apple-darwin";
        let tar = test_archive("1.2.3", mac, &test_executable(WINDOWS), b"l", b"n");
        assert_eq!(
            check_archive("file.tar.gz", &tar, "1.2.3", mac)
                .err()
                .expect("a PE file is not a Mach-O file")
                .to_string(),
            "file.tar.gz holds no executable for aarch64-apple-darwin."
        );
    }

    #[test]
    fn check_archive_rejects_a_zip_of_another_version_or_layout() {
        let bytes = windows_zip(&test_executable(WINDOWS));
        let other_version = check_archive("file.zip", &bytes, "1.2.4", WINDOWS)
            .err()
            .expect("another version is refused")
            .to_string();
        assert!(
            other_version.starts_with(
                "file.zip does not hold the files of azure-double 1.2.4 for \
                 x86_64-pc-windows-msvc: it holds azure-double-1.2.3-x86_64-pc-windows-msvc/, "
            ),
            "{other_version}"
        );
        let stem = "azure-double-1.2.3-x86_64-pc-windows-msvc";
        let mut entries = zip::entries(&bytes).expect("the entries");
        entries[5].path = format!("{stem}/bin/azure-double");
        let unix_name = zip::write(&entries).expect("the archive");
        assert!(
            zip_error(&unix_name).ends_with(&format!(
                "{stem}/bin/azure-double, {stem}/share/doc/azure-double/LICENSE, \
                 {stem}/share/doc/azure-double/THIRD-PARTY-NOTICES.txt."
            )),
            "an executable without .exe"
        );
        let mut entries = zip::entries(&bytes).expect("the entries");
        entries[1].data = b"data".to_vec();
        let directory_with_data = zip::write(&entries).expect("the archive");
        assert!(
            zip_error(&directory_with_data).starts_with("file.zip does not hold the files"),
            "a directory that holds data"
        );
        assert!(zip_error(b"not a zip").starts_with("file.zip is not a zip archive: "));
    }

    #[test]
    fn a_damaged_zip_is_refused() {
        let bytes = windows_zip(&test_executable(WINDOWS));
        let end = bytes.len() - 22;
        let mut appended = bytes.clone();
        appended.extend_from_slice(b"junk");
        let mut prepended = b"junk".to_vec();
        prepended.extend_from_slice(&bytes);
        let mut comment = bytes.clone();
        comment[end + 20] = 4;
        comment.extend_from_slice(b"note");
        // The first file's data starts after the five directories' local headers.
        let stem = "azure-double-1.2.3-x86_64-pc-windows-msvc";
        let data = zip::entries(&bytes)
            .expect("the entries")
            .iter()
            .take(5)
            .map(|entry| 30 + entry.path.len())
            .sum::<usize>()
            + 30
            + format!("{stem}/bin/azure-double.exe").len();
        let mut flipped = bytes.clone();
        flipped[data] ^= 0x01;
        let mut crc = bytes.clone();
        crc[data - 30 - format!("{stem}/bin/azure-double.exe").len() + 14] ^= 0x01;
        let mut renamed = bytes.clone();
        let local_name = data - "azure-double.exe".len();
        renamed[local_name] = b'b';
        let mut encrypted = bytes.clone();
        encrypted[6] = 1;
        let cases = [
            (
                appended,
                "the archive doesn't end with an end-of-central-directory record",
            ),
            (
                prepended,
                "the central directory doesn't end at the end-of-central-directory record",
            ),
            (
                comment,
                "the archive doesn't end with an end-of-central-directory record",
            ),
            (renamed, "the local header of"),
            (crc, "the local header of"),
            (encrypted, "the local header of"),
        ];
        for (bytes, expected) in cases {
            let error = zip_error(&bytes);
            assert!(
                error.starts_with(&format!("file.zip is not a zip archive: {expected}")),
                "{error}"
            );
        }
        let error = zip_error(&flipped);
        assert!(
            error.starts_with("file.zip is not a zip archive: "),
            "a changed byte of deflated data: {error}"
        );
    }

    /// An archive of a directory `a/` and a file `a/b`, with the offsets of the file's local
    /// header and of its central directory header.
    fn two_entries() -> (Vec<u8>, usize, usize) {
        let entry = |path: &str, data: &[u8]| zip::Entry {
            path: path.to_owned(),
            data: data.to_vec(),
        };
        let bytes = zip::write(&[entry("a/", b""), entry("a/b", b"hello hello hello")])
            .expect("the archive");
        let central = bytes.len() - 22 - (46 + 3);
        (bytes, 30 + 2, central)
    }

    #[test]
    fn the_zip_reader_checks_each_entry_against_its_header() {
        let (bytes, file, central) = two_entries();
        let entry = |path: &str, data: &[u8]| zip::Entry {
            path: path.to_owned(),
            data: data.to_vec(),
        };
        assert_eq!(
            zip::entries(&bytes).expect("the entries"),
            [entry("a/", b""), entry("a/b", b"hello hello hello")]
        );
        // Set the general purpose flags in both headers of the file, as encryption does.
        let mut encrypted = bytes.clone();
        encrypted[file + 6] = 1;
        encrypted[central + 8] = 1;
        assert_eq!(
            zip::entries(&encrypted)
                .expect_err("encryption is refused")
                .to_string(),
            "a/b has general purpose flags 0x0001, such as encryption or a data descriptor"
        );
        // Record a larger size, then a smaller one, in both headers.
        let mut larger = bytes.clone();
        larger[file + 22] = 18;
        larger[central + 24] = 18;
        let error = zip::entries(&larger)
            .expect_err("the larger size is refused")
            .to_string();
        assert!(
            error.starts_with("a/b holds 17 bytes with CRC-32 ")
                && error.contains("but its header records 18 bytes with CRC-32 "),
            "{error}"
        );
        let mut smaller = bytes.clone();
        smaller[file + 22] = 16;
        smaller[central + 24] = 16;
        assert_eq!(
            zip::entries(&smaller)
                .expect_err("the smaller size is refused")
                .to_string(),
            "a/b inflates to more than the 16 bytes its header records"
        );
        // Record another CRC-32 in both headers, with the size and data unchanged.
        let mut crc = bytes.clone();
        crc[file + 14] ^= 1;
        crc[central + 16] ^= 1;
        let error = zip::entries(&crc)
            .expect_err("the CRC-32 is refused")
            .to_string();
        assert!(
            error.starts_with("a/b holds 17 bytes with CRC-32 ")
                && error.contains("but its header records 17 bytes with CRC-32 "),
            "{error}"
        );
        // Set both headers to an unsupported compression method.
        let mut method = bytes.clone();
        method[file + 8] = 12;
        method[central + 10] = 12;
        assert_eq!(
            zip::entries(&method)
                .expect_err("another method is refused")
                .to_string(),
            "a/b uses compression method 12, not stored or deflate"
        );
    }

    #[test]
    fn the_zip_reader_checks_each_entry_kind_and_disk() {
        let (bytes, file, central) = two_entries();
        // Mark the file a directory in its MS-DOS attributes.
        let mut directory = bytes.clone();
        directory[central + 38] = 0x10;
        assert_eq!(
            zip::entries(&directory)
                .expect_err("a file marked a directory is refused")
                .to_string(),
            "a/b has external attributes 0x00000010, which don't make it a regular file"
        );
        // Mark the file a volume label in its MS-DOS attributes.
        let mut label = bytes.clone();
        label[central + 38] = 0x08;
        assert_eq!(
            zip::entries(&label)
                .expect_err("a volume label is refused")
                .to_string(),
            "a/b has external attributes 0x00000008, which don't make it a regular file"
        );
        // Record another starting disk for the file.
        let mut disk = bytes.clone();
        disk[central + 34] = 1;
        assert_eq!(
            zip::entries(&disk)
                .expect_err("another disk is refused")
                .to_string(),
            "a/b starts on another disk"
        );
        // Record a size near 4 GiB; the reader reserves no more than the data fills.
        let mut huge = bytes.clone();
        huge[file + 22..file + 26].copy_from_slice(&u32::MAX.to_le_bytes());
        huge[central + 24..central + 28].copy_from_slice(&u32::MAX.to_le_bytes());
        let error = zip::entries(&huge)
            .expect_err("the size is refused")
            .to_string();
        assert!(
            error.starts_with("a/b holds 17 bytes with CRC-32 "),
            "{error}"
        );
        // Make the file a Unix symbolic link, mode 0o120777.
        let mut link = bytes.clone();
        link[central + 5] = 3;
        link[central + 38..central + 42].copy_from_slice(&(0o120_777_u32 << 16).to_le_bytes());
        assert_eq!(
            zip::entries(&link)
                .expect_err("a symbolic link is refused")
                .to_string(),
            "a/b has external attributes 0xa1ff0000, which don't make it a regular file"
        );
        // A Unix regular file, as Info-ZIP writes on Linux, is a file.
        let mut unix = bytes.clone();
        unix[central + 5] = 3;
        unix[central + 38..central + 42].copy_from_slice(&(0o100_644_u32 << 16).to_le_bytes());
        assert_eq!(zip::entries(&unix).expect("a Unix file").len(), 2);
        // Add a Unicode path extra field, which names the file c, to its central header.
        let mut unicode = bytes.clone();
        let field = [0x75, 0x70, 6, 0, 1, 0, 0, 0, 0, b'c'];
        unicode.splice(central + 46 + 3..central + 46 + 3, field);
        unicode[central + 30] = 10;
        let end = unicode.len() - 22;
        unicode[end + 12] += 10;
        assert_eq!(
            zip::entries(&unicode)
                .expect_err("a Unicode path is refused")
                .to_string(),
            "a/b has a Unicode path extra field, which an extractor can use in place of its name"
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
        let mut expected = Vec::new();
        for target in release::INCLUDED {
            assert!(
                error(b"n").starts_with("could not read "),
                "the archive for {target} is missing"
            );
            expected.push((archive_name("1.2.3", target), write("1.2.3", target, b"n")));
        }
        fs::write(scratch.0.join(SUMS), "not an archive").expect("another file is written");
        assert_eq!(
            included(&scratch.0, "1.2.3", b"l", b"n").expect("the archives"),
            expected
        );
        assert_eq!(
            error(b"other notices"),
            "azure-double-1.2.3-aarch64-apple-darwin.tar.gz ships another LICENSE or \
             THIRD-PARTY-NOTICES.txt than this build."
        );

        let targets = release::INCLUDED.join(" or ");
        let old_zip = scratch
            .0
            .join(archive_name("1.2.2", "x86_64-pc-windows-msvc"));
        fs::write(&old_zip, "old").expect("an old archive is written");
        assert_eq!(
            error(b"n"),
            format!(
                "{} holds azure-double-1.2.2-x86_64-pc-windows-msvc.zip, which is not the \
                 archive of azure-double 1.2.3 for {targets}.",
                scratch.0.display()
            )
        );
        fs::remove_file(&old_zip).expect("the old archive is removed");

        write("1.2.2", "aarch64-apple-darwin", b"n");
        assert_eq!(
            error(b"n"),
            format!(
                "{} holds azure-double-1.2.2-aarch64-apple-darwin.tar.gz, which is not the \
                 archive of azure-double 1.2.3 for {targets}.",
                scratch.0.display()
            )
        );
    }

    #[test]
    #[cfg(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "windows", target_arch = "x86_64")
    ))]
    fn this_test_executable_is_one_for_its_own_target() {
        let target = if cfg!(target_os = "linux") {
            "x86_64-unknown-linux-gnu"
        } else if cfg!(target_os = "windows") {
            "x86_64-pc-windows-msvc"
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
