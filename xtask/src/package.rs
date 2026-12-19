//! Builds a release of `azure-double` as `cargo xtask package`: an installer script, a `tar.gz`
//! archive with the same files, and a `SHA256SUMS` file that lists both.
//!
//! Both artifacts install the same three files under a prefix such as `/usr/local`:
//! `bin/azure-double`, and `share/doc/azure-double/LICENSE` and `THIRD-PARTY-NOTICES.txt`. The
//! installer needs only a POSIX shell and the coreutils that a minimal Linux image has, so it
//! works where `tar` and `gzip` aren't installed.
//!
//! Without `--target`, the task builds for [`release::LOCAL_TARGET`], linked against the build
//! machine's C library. `--target` with one of [`release::STATIC_TARGETS`] builds a static Linux
//! executable on a machine of that architecture, and needs musl's C compiler. With a target that
//! isn't Linux, the task builds only the archive for it, on a machine of that target.
//! `--include` adds the files of the other release targets to the build of the first one in
//! [`release::TARGETS`], after checking them. `--built-from <commit>` checks that the working
//! tree matches `HEAD`, and that `HEAD` differs from the commit that the caller says built those
//! files only in release version lines.

mod archive;
mod built_from;
mod image;

#[cfg(test)]
pub(crate) use image::test_image;
pub use image::{USER as IMAGE_USER, check_image, image_arch, image_name, image_tag};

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
/// The target the task builds without `--target`.
pub const DEFAULT_TARGET: &str = release::LOCAL_TARGET;
/// The Linux targets, whose builds also write the installer: the static ones and the local one.
pub const LINUX_TARGETS: [&str; release::STATIC_TARGETS.len() + 1] = {
    let [x86_64, arm64] = release::STATIC_TARGETS;
    [x86_64, arm64, release::LOCAL_TARGET]
};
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

/// The file name of the installer for `target`, one of [`LINUX_TARGETS`].
pub fn installer_name(version: &str, target: &str) -> String {
    format!("{}-install.sh", stem(version, target))
}

/// Whether the build for `target` writes an installer: whether it is one of [`LINUX_TARGETS`].
pub fn has_installer(target: &str) -> bool {
    LINUX_TARGETS.contains(&target)
}

/// Whether `target` links its C library statically, so its executable loads no shared library.
pub fn is_static(target: &str) -> bool {
    target.ends_with("-linux-musl")
}

/// The file name of the archive for `target`.
pub fn archive_name(version: &str, target: &str) -> String {
    format!("{}.tar.gz", stem(version, target))
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let field = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([field[0], field[1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let field = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([field[0], field[1], field[2], field[3]]))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<usize> {
    let field: [u8; 8] = bytes.get(at..at.checked_add(8)?)?.try_into().ok()?;
    usize::try_from(u64::from_le_bytes(field)).ok()
}

/// The ELF machine number of the Linux `target`'s CPU: `EM_AARCH64` for arm64, `EM_X86_64`
/// otherwise.
fn elf_machine(target: &str) -> u16 {
    if target.starts_with("aarch64-") {
        0xb7
    } else {
        0x3e
    }
}

/// Whether `bytes` is a 64-bit little-endian ELF file for the CPU of the Linux `target`.
fn is_elf_for(target: &str, bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x7fELF\x02\x01") && u16_at(bytes, 18) == Some(elf_machine(target))
}

/// Whether the ELF file `bytes` loads shared libraries when it starts: whether it names a program
/// interpreter, or its dynamic section lists a library it needs. A static position-independent
/// executable has a dynamic section for its own relocations, but needs no library. Returns `None`
/// when the file isn't a complete executable: its type is neither an executable nor a
/// position-independent one, its program headers aren't the 56 bytes the loader reads, it has no
/// program header table, a program header or the dynamic
/// section lies past its end, or its entry point isn't in a loadable segment of executable bytes
/// from the file that fit in its memory size. This checks how the file links. Only running it
/// shows that it starts.
fn loads_shared_libraries(bytes: &[u8]) -> Option<bool> {
    const ET_EXEC: u16 = 2;
    const ET_DYN: u16 = 3;
    const PF_X: u32 = 1;
    const PT_LOAD: u32 = 1;
    const PT_DYNAMIC: u32 = 2;
    const PT_INTERP: u32 = 3;
    const DT_NULL: usize = 0;
    const DT_NEEDED: usize = 1;
    let offset = u64_at(bytes, 0x20)?;
    let size = usize::from(u16_at(bytes, 0x36)?);
    let count = usize::from(u16_at(bytes, 0x38)?);
    if count == 0 || size != 56 || !matches!(u16_at(bytes, 16)?, ET_EXEC | ET_DYN) {
        return None;
    }
    let entry = u64_at(bytes, 0x18)?;
    let (mut loadable, mut interpreter, mut dynamic) = (false, false, None);
    for index in 0..count {
        let header = offset.checked_add(index.checked_mul(size)?)?;
        bytes.get(header..header.checked_add(size)?)?;
        match u32_at(bytes, header)? {
            PT_LOAD => {
                let start = u64_at(bytes, header.checked_add(8)?)?;
                let address = u64_at(bytes, header.checked_add(16)?)?;
                let length = u64_at(bytes, header.checked_add(32)?)?;
                let memory = u64_at(bytes, header.checked_add(40)?)?;
                loadable |= u32_at(bytes, header.checked_add(4)?)? & PF_X != 0
                    && length <= memory
                    && bytes.get(start..start.checked_add(length)?).is_some()
                    && (address..address.checked_add(length)?).contains(&entry);
            }
            PT_INTERP => interpreter = true,
            PT_DYNAMIC => {
                dynamic = Some((
                    u64_at(bytes, header.checked_add(8)?)?,
                    u64_at(bytes, header.checked_add(32)?)?,
                ));
            }
            _ => {}
        }
    }
    if !loadable {
        return None;
    }
    let mut needs = interpreter;
    if let Some((start, length)) = dynamic {
        let end = start.checked_add(length)?;
        bytes.get(start..end)?;
        for entry in (start..end).step_by(16) {
            match u64_at(bytes, entry)? {
                DT_NULL => break,
                DT_NEEDED => needs = true,
                _ => {}
            }
        }
    }
    Some(needs)
}

/// Whether `bytes` is an executable for `target`, by its format and the machine it names: a
/// 64-bit Mach-O file for arm64 on macOS, or an ELF file for the target's CPU, arm64 or x86-64,
/// on Linux. For a static target, the ELF file must also load no shared library.
fn is_executable_for(target: &str, bytes: &[u8]) -> bool {
    if target.contains("-apple-") {
        u32_at(bytes, 0) == Some(0xfeed_facf) && u32_at(bytes, 4) == Some(0x0100_000c)
    } else {
        is_elf_for(target, bytes)
            && (!is_static(target) || loads_shared_libraries(bytes) == Some(false))
    }
}

/// Why `bytes`, the executable in the file `name`, isn't one for `target`, or `None` when it is.
fn executable_problem(name: &str, target: &str, bytes: &[u8]) -> Option<String> {
    if is_executable_for(target, bytes) {
        None
    } else if is_static(target)
        && is_elf_for(target, bytes)
        && loads_shared_libraries(bytes) == Some(true)
    {
        Some(format!(
            "{name} holds an executable for {target} that loads shared libraries, so it is not \
             static."
        ))
    } else {
        Some(format!("{name} holds no executable for {target}."))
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
    let target = target.unwrap_or_else(|| DEFAULT_TARGET.to_owned());
    if !release::BUILD_TARGETS.contains(&target.as_str()) {
        return Err(format!(
            "--target must be one of {}, not {target}.",
            release::BUILD_TARGETS.join(", ")
        ));
    }
    let include = match (include_dir, built_from) {
        (Some(dir), Some(commit)) if target == release::TARGETS[0] => Some((dir, commit)),
        (Some(_), Some(_)) => {
            return Err(format!(
                "--include works only for {}, the first release target.",
                release::TARGETS[0]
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
    let compiler = if is_static(&target) {
        Some(musl_compiler(
            &target,
            |name| std::env::var_os(name),
            &musl_compilers(&target),
        )?)
    } else {
        None
    };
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
    if has_installer(&target) {
        names.push(installer_name(version, &target));
    }
    names.extend(included.iter().map(|(name, _)| name.clone()));
    // Stop before the build, so a stale file never sits beside a SHA256SUMS that omits it.
    others_in(&out_dir, &names)?;
    let binary = run_build(
        target_build(&cargo(), &target, compiler.as_deref()),
        PACKAGE,
    )?;
    let executable = fs::read(&binary)
        .map_err(|error| format!("could not read {}: {error}", binary.display()))?;
    if let Some(problem) = executable_problem(&binary.display().to_string(), &target, &executable) {
        return Err(problem.into());
    }
    let files = files(executable, license, notices);
    // Again, in case the build wrote into the output directory.
    others_in(&out_dir, &names)?;

    fs::create_dir_all(&out_dir)?;
    let mut artifacts = Vec::new();
    if has_installer(&target) {
        artifacts.push((
            installer_name(version, &target),
            installer(version, &target, &files)?,
        ));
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

/// The C compilers that the `cc` crate looks for, in its order, when it builds the C code of ring
/// and aws-lc-sys for the static `target`, such as `x86_64-linux-musl-gcc` and `musl-gcc` for
/// `x86_64-unknown-linux-musl`. Without one, it falls back to the build machine's compiler, whose
/// GNU C headers don't match musl, and the link fails.
fn musl_compilers(target: &str) -> [String; 2] {
    let arch = target.split('-').next().unwrap_or_default();
    [format!("{arch}-linux-musl-gcc"), "musl-gcc".to_owned()]
}

/// Returns the C compiler for the static `target`, and fails unless it runs, so the build stops
/// before it starts rather than at its last link. `lookup` reads an environment variable. When
/// `CC_<target>` is set, the compiler it names must run. Like the `cc` crate, the task splits the
/// value at spaces, so it can name a wrapper and its compiler, such as `ccache musl-gcc`.
/// Otherwise the first of `candidates` that runs is the compiler, whatever `TARGET_CC` or `CC`
/// name, because the build names it in `CC_<target>`. A relative path in the variable becomes
/// absolute, because the build scripts that read it run in other directories.
fn musl_compiler(
    target: &str,
    lookup: impl Fn(&str) -> Option<OsString>,
    candidates: &[String],
) -> Result<String, String> {
    let current_dir = std::env::current_dir().unwrap_or_default();
    let runs = |compiler: &str| {
        let mut words = compiler.split_whitespace();
        words.next().is_some_and(|program| {
            Command::new(program)
                .args(words)
                .arg("--version")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        })
    };
    if let Some((variable, compiler)) = compiler_variables(target)
        .into_iter()
        .find_map(|variable| lookup(&variable).map(|compiler| (variable, compiler)))
    {
        let compiler = absolute_command(&compiler.to_string_lossy(), &current_dir);
        return if runs(&compiler) {
            Ok(compiler)
        } else {
            Err(format!(
                "{variable} names {compiler:?}, and `{compiler} --version` doesn't run. Name a C \
                 compiler for musl there, or unset it to use {}.",
                candidates.join(" or ")
            ))
        };
    }
    candidates
        .iter()
        .find(|candidate| runs(candidate))
        .cloned()
        .ok_or_else(|| {
            format!(
                "Building for {target} needs musl's C compiler, {}, on PATH. Run `bash \
                 xtask/ci/prepare.sh musl` after the tools step to build musl and install it.",
                candidates.join(" or ")
            )
        })
}

/// `command` with each word that is a relative path, such as `bin/musl-gcc`, made absolute
/// against `dir`, so a compiler behind a wrapper, as in `ccache bin/musl-gcc`, resolves too. A
/// bare name stays, so the build finds it on `PATH`, and so does an option, which starts with `-`.
fn absolute_command(command: &str, dir: &Path) -> String {
    command
        .split_whitespace()
        .map(|word| {
            if word.contains('/') && !word.starts_with('-') && Path::new(word).is_relative() {
                dir.join(word).display().to_string()
            } else {
                word.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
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

/// Reads the files of each release target after the first from `dir`: its archive, the installer
/// of a Linux one, and the container image of a static one when `dir` holds it. Checks that each
/// archive is this version's archive for its target and ships this build's `license` and
/// `notices`, that each installer is the one this task writes for the files of its archive, and
/// that each image is the image around the archive's executable. Any other `.tar.gz` or
/// `-install.sh` file in `dir` fails, so a file of another version can't go unnoticed.
fn included(
    dir: &Path,
    version: &str,
    license: &[u8],
    notices: &[u8],
) -> Result<Vec<Artifact>, Box<dyn Error>> {
    let others = &release::TARGETS[1..];
    let names: Vec<String> = others
        .iter()
        .filter(|target| has_installer(target))
        .map(|target| installer_name(version, target))
        .chain(others.iter().map(|target| archive_name(version, target)))
        .chain(
            others
                .iter()
                .filter(|target| is_static(target))
                .map(|target| image_name(version, target)),
        )
        .collect();
    let listing =
        fs::read_dir(dir).map_err(|error| format!("could not read {}: {error}", dir.display()))?;
    for entry in listing {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if (name.ends_with(".tar.gz") || name.ends_with("-install.sh")) && !names.contains(&name) {
            return Err(format!(
                "{} holds {name}, which is not a file of {PACKAGE} {version} for {}.",
                dir.display(),
                others.join(" or ")
            )
            .into());
        }
    }
    let read = |name: &str| {
        let path = dir.join(name);
        fs::read(&path).map_err(|error| format!("could not read {}: {error}", path.display()))
    };
    let mut files = Vec::new();
    for target in others {
        let name = archive_name(version, target);
        let bytes = read(&name)?;
        let contents = check_archive(&name, &bytes, version, target)?;
        if contents.license != license || contents.notices != notices {
            return Err(format!(
                "{name} ships another LICENSE or THIRD-PARTY-NOTICES.txt than this build."
            )
            .into());
        }
        let image = image_name(version, target);
        // Only a missing entry means no image. A link, a directory, or another kind of file at
        // the image's path is an error, so `--include` never skips an image it was given.
        let present = match fs::symlink_metadata(dir.join(&image)) {
            Ok(metadata) if metadata.is_file() => true,
            Ok(_) => {
                return Err(
                    format!("{} is not a regular file.", dir.join(&image).display()).into(),
                );
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => {
                return Err(
                    format!("could not read {}: {error}", dir.join(&image).display()).into(),
                );
            }
        };
        let image_bytes = if is_static(target) && present {
            let image_bytes = read(&image)?;
            check_image(&image, &image_bytes, version, target, &contents.executable)?;
            Some(image_bytes)
        } else {
            None
        };
        if has_installer(target) {
            let installer = installer_name(version, target);
            let installer_bytes = read(&installer)?;
            check_installer(&installer, &installer_bytes, version, target, contents)?;
            files.push((installer, installer_bytes));
        }
        files.push((name, bytes));
        if let Some(image_bytes) = image_bytes {
            files.push((image, image_bytes));
        }
    }
    Ok(files)
}

/// The files an archive ships: its executable, license, and notices.
pub struct Contents {
    pub executable: Vec<u8>,
    pub license: Vec<u8>,
    pub notices: Vec<u8>,
}

/// Checks that `bytes`, the file `name`, is the installer that this task writes for `version` and
/// `target` with `contents`, the files of that target's archive, byte for byte. A machine of
/// another architecture can run the installer but not the executable it installs, so this check
/// shows that the installer carries the files of the checked archive.
///
/// # Errors
///
/// Returns an error naming the file when it differs from that installer.
pub fn check_installer(
    name: &str,
    bytes: &[u8],
    version: &str,
    target: &str,
    contents: Contents,
) -> Result<(), Box<dyn Error>> {
    let Contents {
        executable,
        license,
        notices,
    } = contents;
    if installer(version, target, &files(executable, license, notices))? == bytes {
        Ok(())
    } else {
        Err(format!(
            "{name} is not the installer that {PACKAGE} {version} for {target} has for the files \
             of {}.",
            archive_name(version, target)
        )
        .into())
    }
}

/// Checks that `bytes`, the file `name`, holds exactly the entries that this task writes in the
/// archive of `version` for `target`, with an executable for that target, and returns the files
/// it ships.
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
) -> Result<Contents, Box<dyn Error>> {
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
    if let Some(problem) = executable_problem(name, target, &data(0)) {
        return Err(problem.into());
    }
    Ok(Contents {
        executable: data(0),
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
    run_build(build_command(cargo, extra), PACKAGE)
}

/// The Cargo command that builds the release profile of the package with `extra` arguments.
fn build_command(cargo: &OsStr, extra: &[&str]) -> Command {
    let mut command = Command::new(cargo);
    command
        .args(["build", "--release", "--locked", "--package", PACKAGE])
        .args(extra);
    command
}

/// The Cargo command that builds the package for `target`. When `compiler` names the C compiler
/// that the task checked, the command sets both spellings of `CC_<target>` to it. The `cc` crate
/// reads those before `TARGET_CC` and `CC`, so the build compiles C code with that compiler.
fn target_build(cargo: &OsStr, target: &str, compiler: Option<&str>) -> Command {
    let mut command = build_command(cargo, &["--target", target]);
    if let Some(compiler) = compiler {
        for variable in compiler_variables(target) {
            command.env(variable, compiler);
        }
    }
    command
}

/// The variables that name the C compiler for `target`, in the order the `cc` crate reads them.
fn compiler_variables(target: &str) -> [String; 2] {
    [
        format!("CC_{target}"),
        format!("CC_{}", target.replace('-', "_")),
    ]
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
fn installer(version: &str, target: &str, files: &[File]) -> Result<Vec<u8>, Box<dyn Error>> {
    // An offset's digit count changes the script's length, which moves every offset, so render
    // until the length stops changing.
    let mut length = 0;
    loop {
        let script = installer_script(version, target, files, length)?;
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
    target: &str,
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
# Installs {PACKAGE} {version} for {target}. Run it with: sh {name}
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
        name = installer_name(version, target),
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

/// The installer this task writes for `version` and `target` with the given file contents.
#[cfg(test)]
pub(crate) fn test_installer(
    version: &str,
    target: &str,
    executable: &[u8],
    license: &[u8],
    notices: &[u8],
) -> Vec<u8> {
    let files = files(executable.to_vec(), license.to_vec(), notices.to_vec());
    installer(version, target, &files).expect("the installer is written")
}

/// The headers of an executable for `target`, as [`is_executable_for`] reads them.
#[cfg(test)]
pub(crate) fn test_executable(target: &str) -> Vec<u8> {
    if target.contains("-apple-") {
        let mut bytes = vec![0; 0x90];
        bytes[..4].copy_from_slice(&0xfeed_facf_u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&0x0100_000c_u32.to_le_bytes());
        bytes
    } else {
        // An executable's ELF header and one program header, for a loadable segment of the
        // whole file that holds code, so the file names no interpreter and needs no library.
        let mut bytes = vec![0; 0x40 + 56];
        bytes[..6].copy_from_slice(b"\x7fELF\x02\x01");
        bytes[16..18].copy_from_slice(&2_u16.to_le_bytes());
        bytes[18..20].copy_from_slice(&elf_machine(target).to_le_bytes());
        bytes[0x20..0x28].copy_from_slice(&0x40_u64.to_le_bytes());
        bytes[0x36..0x38].copy_from_slice(&56_u16.to_le_bytes());
        bytes[0x38..0x3a].copy_from_slice(&1_u16.to_le_bytes());
        bytes[0x40..0x44].copy_from_slice(&1_u32.to_le_bytes());
        bytes[0x44..0x48].copy_from_slice(&5_u32.to_le_bytes());
        bytes[0x60..0x68].copy_from_slice(&(0x40_u64 + 56).to_le_bytes());
        bytes[0x68..0x70].copy_from_slice(&(0x40_u64 + 56).to_le_bytes());
        bytes
    }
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
            &["--target", DEFAULT_TARGET, "--features", "marker"],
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
                DEFAULT_TARGET,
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

    /// An x86-64 ELF executable with the program headers `headers`, each a type and the offset
    /// and size of its segment, followed by the dynamic entries `dynamic`, each a tag and a
    /// value. A `PT_DYNAMIC` header whose size is 0 covers the dynamic entries.
    fn elf(headers: &[(u32, usize, usize)], dynamic: &[(u64, u64)]) -> Vec<u8> {
        let mut bytes = test_executable(DEFAULT_TARGET);
        bytes.resize(0x40, 0);
        let entries = 0x40 + 56 * headers.len();
        bytes[0x20..0x28].copy_from_slice(&0x40_u64.to_le_bytes());
        bytes[0x36..0x38].copy_from_slice(&56_u16.to_le_bytes());
        let count = u16::try_from(headers.len()).expect("few headers");
        bytes[0x38..0x3a].copy_from_slice(&count.to_le_bytes());
        for &(kind, offset, size) in headers {
            let (offset, size) = match (kind, size) {
                (2, 0) => (entries, 16 * dynamic.len()),
                (1, 0) => (0, 0x40),
                _ => (offset, size),
            };
            let mut header = [0_u8; 56];
            header[..4].copy_from_slice(&kind.to_le_bytes());
            // A loadable segment is readable and executable.
            header[4..8].copy_from_slice(&5_u32.to_le_bytes());
            header[8..16].copy_from_slice(&(offset as u64).to_le_bytes());
            header[32..40].copy_from_slice(&(size as u64).to_le_bytes());
            header[40..48].copy_from_slice(&(size as u64).to_le_bytes());
            bytes.extend_from_slice(&header);
        }
        for &(tag, value) in dynamic {
            bytes.extend_from_slice(&tag.to_le_bytes());
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    /// An executable that needs `libc.so.6`, as one linked against the GNU C library does.
    fn dynamic_executable() -> Vec<u8> {
        elf(&[(1, 0, 0), (3, 0, 0), (2, 0, 0)], &[(1, 1), (0, 0)])
    }

    #[test]
    fn a_static_target_needs_an_executable_that_loads_no_shared_library() {
        let musl = "x86_64-unknown-linux-musl";
        // A static position-independent executable has a dynamic section but needs no library.
        let mut static_pie = elf(&[(1, 0, 0), (2, 0, 0)], &[(0x6fff_fffb, 0), (0, 0)]);
        static_pie[16..18].copy_from_slice(&3_u16.to_le_bytes());
        let interpreter = elf(&[(1, 0, 0), (3, 0, 0)], &[]);
        let needs = elf(&[(1, 0, 0), (2, 0, 0)], &[(0x6fff_fffb, 0), (1, 1), (0, 0)]);
        let past_the_end = elf(&[(1, 0, 0), (2, 0x1000, 16)], &[]);
        let header_only = elf(&[], &[]);
        let no_load = elf(&[(2, 0, 0)], &[(0, 0)]);
        let mut truncated = static_pie.clone();
        truncated[0x38..0x3a].copy_from_slice(&3_u16.to_le_bytes());
        let mut wide_headers = static_pie.clone();
        wide_headers[0x36..0x38].copy_from_slice(&64_u16.to_le_bytes());
        let mut relocatable = static_pie.clone();
        relocatable[16..18].copy_from_slice(&1_u16.to_le_bytes());
        let mut no_code = static_pie.clone();
        no_code[0x44..0x48].copy_from_slice(&4_u32.to_le_bytes());
        let mut empty_load = static_pie.clone();
        empty_load[0x60..0x68].copy_from_slice(&0_u64.to_le_bytes());
        let mut more_in_file_than_memory = static_pie.clone();
        more_in_file_than_memory[0x68..0x70].copy_from_slice(&1_u64.to_le_bytes());
        let mut entry_outside = static_pie.clone();
        entry_outside[0x18..0x20].copy_from_slice(&0x1000_u64.to_le_bytes());
        let load_past_the_end = elf(&[(1, 0, 0x10_000)], &[]);
        for (bytes, loads) in [
            (test_executable(musl), Some(false)),
            (static_pie.clone(), Some(false)),
            (interpreter.clone(), Some(true)),
            (needs.clone(), Some(true)),
            (dynamic_executable(), Some(true)),
            (past_the_end.clone(), None),
            (header_only.clone(), None),
            (no_load.clone(), None),
            (truncated.clone(), None),
            (wide_headers.clone(), None),
            (relocatable.clone(), None),
            (no_code.clone(), None),
            (empty_load.clone(), None),
            (load_past_the_end.clone(), None),
            (entry_outside.clone(), None),
            (more_in_file_than_memory.clone(), None),
        ] {
            assert_eq!(loads_shared_libraries(&bytes), loads);
            assert_eq!(is_executable_for(musl, &bytes), loads == Some(false));
            assert!(is_executable_for(DEFAULT_TARGET, &bytes));
        }
        assert_eq!(
            executable_problem("bin", musl, &needs).as_deref(),
            Some(
                "bin holds an executable for x86_64-unknown-linux-musl that loads shared \
                 libraries, so it is not static."
            )
        );
        assert_eq!(executable_problem("bin", musl, &static_pie), None);
        for malformed in [
            &header_only,
            &no_load,
            &truncated,
            &wide_headers,
            &relocatable,
            &no_code,
            &entry_outside,
        ] {
            let archive = test_archive("1.2.3", musl, malformed, b"l", b"n");
            assert_eq!(
                check_archive("file.tar.gz", &archive, "1.2.3", musl)
                    .err()
                    .expect("the archive is refused")
                    .to_string(),
                "file.tar.gz holds no executable for x86_64-unknown-linux-musl."
            );
        }
        let mut big_endian = static_pie;
        big_endian[5] = 2;
        assert_eq!(
            executable_problem("bin", musl, &big_endian).as_deref(),
            Some("bin holds no executable for x86_64-unknown-linux-musl.")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_static_build_needs_a_c_compiler_that_runs() {
        let scratch = Scratch::new("musl-compiler");
        let compiler = scratch.script("compiler", "#!/bin/sh\nexit 0\n");
        let compiler = compiler.to_str().expect("UTF-8").to_owned();
        // A wrapper, such as ccache, runs the compiler that follows it.
        let wrapper = scratch.script("wrapper", "#!/bin/sh\nexec \"$@\"\n");
        let through_wrapper = format!("{} {compiler}", wrapper.display());
        let missing = scratch.0.join("missing-gcc").display().to_string();
        let musl = "x86_64-unknown-linux-musl";
        let with = |variable: &'static str, value: &str| {
            let value = OsString::from(value);
            move |name: &str| (name == variable).then(|| value.clone())
        };
        let named = |value: &str| with("CC_x86_64_unknown_linux_musl", value);
        assert_eq!(
            musl_compiler(musl, named(&compiler), &[]),
            Ok(compiler.clone())
        );
        assert_eq!(
            musl_compiler(musl, named(&through_wrapper), &[]),
            Ok(through_wrapper.clone())
        );
        assert_eq!(
            musl_compiler(
                musl,
                with("CC_x86_64-unknown-linux-musl", &through_wrapper),
                &[]
            ),
            Ok(through_wrapper.clone())
        );
        // TARGET_CC and CC don't count: the build names the checked compiler in CC_<target>.
        for variable in ["TARGET_CC", "CC"] {
            assert_eq!(
                musl_compiler(
                    musl,
                    with(variable, &missing),
                    &[missing.clone(), compiler.clone()]
                ),
                Ok(compiler.clone())
            );
        }
        let missing_through_wrapper = format!("{} {missing}", wrapper.display());
        for value in [missing.as_str(), "", missing_through_wrapper.as_str()] {
            assert_eq!(
                musl_compiler(musl, named(value), std::slice::from_ref(&compiler)),
                Err(format!(
                    "CC_x86_64_unknown_linux_musl names {value:?}, and `{value} --version` \
                     doesn't run. Name a C compiler for musl there, or unset it to use {compiler}."
                ))
            );
        }
        assert_eq!(
            musl_compiler(musl, |_| None, std::slice::from_ref(&missing)),
            Err(format!(
                "Building for x86_64-unknown-linux-musl needs musl's C compiler, {missing}, on \
                 PATH. Run `bash xtask/ci/prepare.sh musl` after the tools step to build musl and \
                 install it."
            ))
        );
    }

    #[test]
    fn each_static_target_looks_for_the_musl_compiler_of_its_architecture() {
        assert_eq!(
            release::STATIC_TARGETS.map(musl_compilers),
            [
                ["x86_64-linux-musl-gcc", "musl-gcc"].map(str::to_owned),
                ["aarch64-linux-musl-gcc", "musl-gcc"].map(str::to_owned),
            ]
        );
    }

    #[test]
    fn a_relative_compiler_path_becomes_absolute() {
        let dir = Path::new("/work");
        assert_eq!(
            absolute_command("bin/musl-gcc", dir),
            Path::new("/work")
                .join("bin/musl-gcc")
                .display()
                .to_string()
        );
        assert_eq!(
            absolute_command("./wrap musl-gcc -O2", dir),
            format!(
                "{} musl-gcc -O2",
                Path::new("/work").join("./wrap").display()
            )
        );
        assert_eq!(
            absolute_command("ccache toolchain/musl-gcc -I/x", dir),
            format!(
                "ccache {} -I/x",
                Path::new("/work").join("toolchain/musl-gcc").display()
            )
        );
        for unchanged in ["musl-gcc", "ccache musl-gcc", "/opt/musl/bin/musl-gcc", ""] {
            assert_eq!(absolute_command(unchanged, dir), unchanged);
        }
    }

    #[test]
    fn a_static_build_names_the_checked_compiler_for_the_cc_crate() {
        let command = target_build(
            OsStr::new("cargo"),
            "x86_64-unknown-linux-musl",
            Some("ccache musl-gcc"),
        );
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            [
                "build",
                "--release",
                "--locked",
                "--package",
                PACKAGE,
                "--target",
                "x86_64-unknown-linux-musl"
            ]
        );
        assert_eq!(
            command.get_envs().collect::<Vec<_>>(),
            [
                (
                    OsStr::new("CC_x86_64-unknown-linux-musl"),
                    Some(OsStr::new("ccache musl-gcc"))
                ),
                (
                    OsStr::new("CC_x86_64_unknown_linux_musl"),
                    Some(OsStr::new("ccache musl-gcc"))
                )
            ]
        );
        let local = target_build(OsStr::new("cargo"), DEFAULT_TARGET, None);
        assert_eq!(local.get_envs().count(), 0);
    }

    #[test]
    fn only_the_linux_targets_have_an_installer() {
        assert_eq!(
            release::BUILD_TARGETS.map(has_installer),
            [true, true, true, false]
        );
        assert_eq!(
            installer_name("1.2.3", "aarch64-unknown-linux-musl"),
            "azure-double-1.2.3-aarch64-unknown-linux-musl-install.sh"
        );
        assert_eq!(release::STATIC_TARGETS.map(is_static), [true, true]);
        assert!(!is_static(DEFAULT_TARGET));
    }

    #[test]
    fn parses_the_default_and_each_option() {
        assert_eq!(
            parse(args(&[])),
            Ok(Options {
                out_dir: None,
                target: DEFAULT_TARGET.to_owned(),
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
            parse(args(&[
                "--target",
                release::TARGETS[0],
                "--include",
                "binaries",
                "--built-from",
                "abc123"
            ])),
            Ok(Options {
                out_dir: None,
                target: release::TARGETS[0].to_owned(),
                include: Some((PathBuf::from("binaries"), "abc123".to_owned()))
            })
        );
    }

    #[test]
    fn rejects_an_unknown_target_a_half_include_and_a_repeated_option() {
        assert_eq!(
            parse(args(&["--target", "riscv64gc-unknown-linux-gnu"])),
            Err(
                "--target must be one of x86_64-unknown-linux-gnu, x86_64-unknown-linux-musl, \
                 aarch64-unknown-linux-musl, aarch64-apple-darwin, not \
                 riscv64gc-unknown-linux-gnu."
                    .to_owned()
            )
        );
        assert_eq!(
            parse(args(&["--include", "binaries"])),
            Err(format!("--include and --built-from go together. {USAGE}"))
        );
        for target in release::BUILD_TARGETS
            .into_iter()
            .filter(|target| *target != release::TARGETS[0])
        {
            assert_eq!(
                parse(args(&[
                    "--target",
                    target,
                    "--include",
                    "binaries",
                    "--built-from",
                    "abc123"
                ])),
                Err(format!(
                    "--include works only for {}, the first release target.",
                    release::TARGETS[0]
                ))
            );
        }
        assert_eq!(parse(args(&["--out-dir"])), Err(USAGE.to_owned()));
        for flag in ["--out-dir", "--target", "--include", "--built-from"] {
            assert_eq!(
                parse(args(&[flag, DEFAULT_TARGET, flag, DEFAULT_TARGET])),
                Err(USAGE.to_owned()),
                "{flag} twice"
            );
        }
    }

    #[test]
    fn check_archive_reads_back_what_archive_writes_for_each_target() {
        for target in release::BUILD_TARGETS {
            let name = archive_name("1.2.3", target);
            let bytes = test_archive(
                "1.2.3",
                target,
                &test_executable(target),
                b"license",
                b"notices",
            );
            let contents = check_archive(&name, &bytes, "1.2.3", target).expect("the archive");
            assert_eq!(
                (
                    contents.executable,
                    contents.license.as_slice(),
                    contents.notices.as_slice()
                ),
                (test_executable(target), &b"license"[..], &b"notices"[..])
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
        let other_target = error(&bytes, "1.2.3", DEFAULT_TARGET);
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
        let elf = test_archive("1.2.3", mac, &test_executable(DEFAULT_TARGET), b"l", b"n");
        assert_eq!(
            error(&elf, "1.2.3", mac),
            "file.tar.gz holds no executable for aarch64-apple-darwin."
        );
        let musl = "x86_64-unknown-linux-musl";
        let dynamic = test_archive("1.2.3", musl, &dynamic_executable(), b"l", b"n");
        assert_eq!(
            error(&dynamic, "1.2.3", musl),
            "file.tar.gz holds an executable for x86_64-unknown-linux-musl that loads shared \
             libraries, so it is not static."
        );
        let mac_in_musl = test_archive("1.2.3", musl, &test_executable(mac), b"l", b"n");
        assert_eq!(
            error(&mac_in_musl, "1.2.3", musl),
            "file.tar.gz holds no executable for x86_64-unknown-linux-musl."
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
        let names = [archive_name("1.2.3", DEFAULT_TARGET), SUMS.to_owned()];
        others_in(&scratch.0.join("missing"), &names).expect("a missing directory is empty");
        fs::write(scratch.0.join(&names[0]), "old").expect("a file of this run");
        others_in(&scratch.0, &names).expect("a file this run writes again");

        let old = archive_name("1.2.2", DEFAULT_TARGET);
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

    /// Writes the files that `cargo xtask package` writes for `target` and `version` into `dir`,
    /// with a stand-in executable, and returns each file's name and bytes, the installer first.
    fn write_target(dir: &Path, version: &str, target: &str, notices: &[u8]) -> Vec<Artifact> {
        let files = files(test_executable(target), b"l".to_vec(), notices.to_vec());
        let mut written = Vec::new();
        if has_installer(target) {
            let bytes = installer(version, target, &files).expect("the installer");
            written.push((installer_name(version, target), bytes));
        }
        let bytes = archive(&stem(version, target), &files).expect("the archive");
        written.push((archive_name(version, target), bytes));
        for (name, bytes) in &written {
            fs::write(dir.join(name), bytes).expect("the file is written");
        }
        written
    }

    #[test]
    fn included_reads_the_files_of_each_other_target() {
        let scratch = Scratch::new("included");
        let error = |notices: &[u8]| {
            included(&scratch.0, "1.2.3", b"l", notices)
                .expect_err("the files are refused")
                .to_string()
        };
        let arm64 = write_target(&scratch.0, "1.2.3", release::STATIC_ARM64_TARGET, b"n");
        assert!(
            error(b"n").starts_with("could not read "),
            "the macOS archive is missing"
        );

        let mac = write_target(&scratch.0, "1.2.3", release::MACOS_TARGET, b"n");
        fs::write(scratch.0.join(SUMS), "not an archive").expect("another file is written");
        assert_eq!(
            included(&scratch.0, "1.2.3", b"l", b"n").expect("the files"),
            [arm64.clone(), mac].concat()
        );
        assert_eq!(
            error(b"other notices"),
            "azure-double-1.2.3-aarch64-unknown-linux-musl.tar.gz ships another LICENSE or \
             THIRD-PARTY-NOTICES.txt than this build."
        );

        // An installer that differs from the one for the archive's files, such as an installer
        // whose last byte changed, is refused.
        let (installer, mut bytes) = arm64[0].clone();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        fs::write(scratch.0.join(&installer), &bytes).expect("the installer is written");
        assert_eq!(
            error(b"n"),
            "azure-double-1.2.3-aarch64-unknown-linux-musl-install.sh is not the installer \
             that azure-double 1.2.3 for aarch64-unknown-linux-musl has for the files of \
             azure-double-1.2.3-aarch64-unknown-linux-musl.tar.gz."
        );
        fs::remove_file(scratch.0.join(&installer)).expect("the installer is removed");
        assert!(
            error(b"n").starts_with("could not read "),
            "the arm64 installer is missing"
        );

        // An arm64 archive that holds an x86-64 executable is refused.
        let x86_64 = files(
            test_executable(release::STATIC_TARGET),
            b"l".to_vec(),
            b"n".to_vec(),
        );
        let archive_name = archive_name("1.2.3", release::STATIC_ARM64_TARGET);
        let bytes =
            archive(&stem("1.2.3", release::STATIC_ARM64_TARGET), &x86_64).expect("the archive");
        fs::write(scratch.0.join(&archive_name), bytes).expect("the archive is written");
        assert_eq!(
            error(b"n"),
            format!("{archive_name} holds no executable for aarch64-unknown-linux-musl.")
        );
        write_target(&scratch.0, "1.2.3", release::STATIC_ARM64_TARGET, b"n");

        for old in [
            archive_name.replace("1.2.3", "1.2.2"),
            installer.replace("1.2.3", "1.2.2"),
        ] {
            fs::write(scratch.0.join(&old), "old").expect("the old file is written");
            assert_eq!(
                error(b"n"),
                format!(
                    "{} holds {old}, which is not a file of azure-double 1.2.3 for \
                     aarch64-unknown-linux-musl or aarch64-apple-darwin.",
                    scratch.0.display()
                )
            );
            fs::remove_file(scratch.0.join(&old)).expect("the old file is removed");
        }
        included(&scratch.0, "1.2.3", b"l", b"n").expect("the files");
    }

    #[test]
    fn included_reads_the_image_of_the_arm64_build_when_the_directory_holds_it() {
        let scratch = Scratch::new("included-image");
        let arm64 = write_target(&scratch.0, "1.2.3", release::STATIC_ARM64_TARGET, b"n");
        let mac = write_target(&scratch.0, "1.2.3", release::MACOS_TARGET, b"n");
        let target = release::STATIC_ARM64_TARGET;
        let name = image_name("1.2.3", target);
        let (bytes, _) = test_image("1.2.3", target, &test_executable(target));
        fs::write(scratch.0.join(&name), &bytes).expect("the image is written");
        assert_eq!(
            included(&scratch.0, "1.2.3", b"l", b"n").expect("the files"),
            [arm64, vec![(name.clone(), bytes)], mac].concat()
        );

        // An image around another executable, such as the x86-64 one, is refused.
        let (other, _) = test_image("1.2.3", target, &test_executable(release::STATIC_TARGET));
        fs::write(scratch.0.join(&name), other).expect("the image is written");
        let error = included(&scratch.0, "1.2.3", b"l", b"n")
            .expect_err("the image is refused")
            .to_string();
        assert!(
            error.starts_with(&format!(
                "{name} is not the image of azure-double 1.2.3 for {target}: its last layer holds"
            )),
            "{error}"
        );

        // A directory or a dangling link where the image belongs is an error, not a missing image.
        fs::remove_file(scratch.0.join(&name)).expect("the image is removed");
        let not_regular = format!("{} is not a regular file.", scratch.0.join(&name).display());
        fs::create_dir(scratch.0.join(&name)).expect("a directory takes its place");
        assert_eq!(
            included(&scratch.0, "1.2.3", b"l", b"n")
                .expect_err("the directory is refused")
                .to_string(),
            not_regular
        );
        fs::remove_dir(scratch.0.join(&name)).expect("the directory is removed");
        std::os::unix::fs::symlink(scratch.0.join("missing"), scratch.0.join(&name))
            .expect("a dangling link takes its place");
        assert_eq!(
            included(&scratch.0, "1.2.3", b"l", b"n")
                .expect_err("the link is refused")
                .to_string(),
            not_regular
        );
        fs::remove_file(scratch.0.join(&name)).expect("the link is removed");

        // An image of another version is a file the task doesn't know.
        let old = name.replace("1.2.3", "1.2.2");
        fs::write(scratch.0.join(&old), "old").expect("the old image is written");
        assert!(
            included(&scratch.0, "1.2.3", b"l", b"n")
                .expect_err("the old image is refused")
                .to_string()
                .contains(&format!(
                    "holds {old}, which is not a file of azure-double 1.2.3"
                ))
        );
    }

    #[test]
    #[cfg(any(
        all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"),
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
        // On Linux, the test executable links the GNU C library, so it isn't static.
        let others = release::BUILD_TARGETS
            .iter()
            .filter(|other| **other != target);
        for other in others {
            assert!(!is_executable_for(other, &bytes), "{other}");
        }
    }
}
