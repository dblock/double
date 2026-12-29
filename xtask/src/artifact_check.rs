//! Installs a release in a clean Azure Linux 4 container and checks the installed CLI and the
//! listeners `azure-double start` runs. For a static Linux build, it also installs the release in
//! a clean container of each image in `xtask/ci/distribution-images`, and checks that the CLI
//! starts there. It runs the Linux build for the architecture of the container engine's machine,
//! and checks the files of the other builds without running them.
//!
//! The containers run the pinned images unchanged, with no network, no source tree, no
//! compiler, and no container-engine socket. The checks add a `dev` account to the Azure Linux 4
//! container, as a first login on a new machine finds it, and run the installer and the CLI as
//! `dev`. In the other images, they run as root.

use std::collections::hash_map::{DefaultHasher, RandomState};
use std::error::Error;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::hash::{BuildHasher, Hash, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

use crate::engine;
use crate::package::{self, PACKAGE, SUMS};
use crate::release;
use crate::workspace_root;

mod image;

const USAGE: &str = "Usage: cargo xtask artifact-check [--dir <directory>] [--version <version>]";
/// The container engine the check runs.
pub(crate) const ENGINE: &str = "podman";
const LABEL: &str = "org.azure.double.run";
const HOME: &str = "/home/dev";
/// The readiness keys, schemes, advertised hosts, and default ports of `azure-double start`.
const ENDPOINTS: [(&str, &str, &str, u16); 5] = [
    ("portal", "http", "127.0.0.1", 7400),
    ("resourceManager", "https", "localhost", 7401),
    ("authority", "https", "localhost", 7402),
    ("graph", "https", "localhost", 7403),
    ("keyVault", "http", "localhost", 7404),
];
/// Where the check keeps the installation root, which `curl` trusts for the HTTPS listeners.
const ROOT_FILE: &str = "installation-root.pem";
/// The addresses, in the hexadecimal form of `/proc/net/tcp` and `/proc/net/tcp6`, of 127.0.0.1
/// and `::1`.
const LOOPBACK: [&str; 2] = ["0100007F", "00000000000000000000000001000000"];
const CHECKS: usize = 12;
/// Images of other Linux distributions, each pinned by digest, one per line. The release's static
/// build must run in each one. The CI workflow pulls them before it turns the network off.
const DISTRIBUTIONS: &str = include_str!("../ci/distribution-images");
/// A path that no Azure service API uses, so no provider route serves it.
const UNROUTED: &str = "azure-double-artifact-check/unrouted";

type Check = Result<(), String>;

/// Checks the release in `--dir`, or in `target/package` by default. The files and the installed
/// CLI must have the version after `--version`, or the build version of the checkout by default. A
/// release sets `AZURE_DOUBLE_VERSION`, so its default is the version it built.
///
/// # Errors
///
/// Returns an error when the arguments are invalid, Podman isn't on `PATH`, the files don't
/// match `SHA256SUMS` or aren't this version's release, the container can't start, any check
/// fails, or cleanup fails.
pub fn run(args: impl IntoIterator<Item = OsString>) -> Result<(), Box<dyn Error>> {
    let Arguments { dir, version } = parse(args)?;
    let metadata = package::metadata()?;
    let dir = dir.unwrap_or_else(|| package::default_out_dir(&metadata));
    let version = version.unwrap_or_else(|| metadata.version.clone());
    let listing = read_listing(&dir, &version)?;
    let engine = ENGINE;
    if !Command::new(engine)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .is_ok_and(|output| output.status.success())
    {
        return Err("artifact-check needs Podman on PATH".into());
    }
    let arch = engine_arch(engine)?;
    let release = read_release(listing, version, arch)?;

    let id = run_id();
    let mut run = Run {
        engine,
        id: id.clone(),
        manifest: metadata
            .target_dir
            .join("hermetic")
            .join(&id)
            .join("manifest.json"),
        containers: Vec::new(),
        images: Vec::new(),
    };
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "run {id}")?;
    writeln!(stdout, "engine {engine}")?;
    writeln!(stdout, "arch {arch}")?;
    writeln!(stdout, "image {}", crate::azure_linux_image())?;
    for (name, _, hash) in &release.files {
        writeln!(stdout, "sha256 {hash}  {name}")?;
    }
    for other in &release.others {
        writeln!(
            stdout,
            "skip {other}: the engine runs {arch} containers, so the check reads these files \
             without running them"
        )?;
    }
    stdout.flush()?;
    drop(stdout);

    let result = check(&mut run, &release);
    let cleanup = run.cleanup();
    let (failed, ran) = result?;
    cleanup?;
    if failed == 0 {
        Ok(())
    } else {
        Err(format!("artifact checks failed: {failed} of {ran}").into())
    }
}

/// The files to check and the version they must have.
#[derive(Debug, PartialEq, Eq)]
struct Arguments {
    dir: Option<PathBuf>,
    version: Option<String>,
}

fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Arguments, String> {
    let mut parsed = Arguments {
        dir: None,
        version: None,
    };
    let mut args = args.into_iter();
    while let Some(flag) = args.next() {
        let value = args.next().ok_or(USAGE)?;
        if flag == "--dir" && parsed.dir.is_none() {
            parsed.dir = Some(PathBuf::from(value));
        } else if flag == "--version" && parsed.version.is_none() {
            let version = value
                .into_string()
                .map_err(|value| format!("--version {} is not UTF-8. {USAGE}", value.display()))?;
            if !release::is_build_version(&version) {
                return Err(format!(
                    "--version must be a version such as 1.2.3, 1.2.3-rc.1, or \
                     1.2.3-dev+0123456789ab, not {version:?}. {USAGE}"
                ));
            }
            parsed.version = Some(version);
        } else {
            return Err(USAGE.into());
        }
    }
    Ok(parsed)
}

/// The architecture of the container engine's machine, as Rust's target names spell it, from
/// `podman info`. The checks run the Linux build for that architecture.
pub(crate) fn engine_arch(engine: &str) -> Result<&'static str, String> {
    let output = Command::new(engine)
        .args(["info", "--format", "{{.Host.Arch}}"])
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("could not start {engine}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{engine} info failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    target_arch(String::from_utf8_lossy(&output.stdout).trim())
}

/// The architecture in Rust's target names for the one `podman info` reports.
fn target_arch(engine_arch: &str) -> Result<&'static str, String> {
    match engine_arch {
        "amd64" => Ok("x86_64"),
        "arm64" => Ok("aarch64"),
        other => Err(format!(
            "The container engine runs {other:?} containers, and artifact-check runs Linux builds \
             only for amd64 or arm64."
        )),
    }
}

/// Each file that `SHA256SUMS` lists, with its SHA-256.
type Listed = Vec<(String, String)>;

/// Fails unless `path` is a regular file. A link could point anywhere, so `SHA256SUMS` and each
/// release file must be regular files.
fn regular_file(path: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    if metadata.is_file() {
        Ok(())
    } else {
        Err(format!("{} is not a regular file.", path.display()))
    }
}

/// The files of the static build of `version` for `target`, in the order the build jobs write
/// them: its installer, archive, and image.
fn static_build_files(version: &str, target: &str) -> [String; 3] {
    [
        package::installer_name(version, target),
        package::archive_name(version, target),
        package::image_name(version, target),
    ]
}

/// Reads `SHA256SUMS` in `dir`, and returns its text and each file it lists with its checksum.
/// Fails when a line isn't a checksum and a file name, a file isn't one of a release of
/// `version`, a file is listed twice, or `dir` holds a file that isn't listed.
fn read_sums(dir: &Path, version: &str) -> Result<(String, Listed), Box<dyn Error>> {
    regular_file(&dir.join(SUMS))?;
    let sums = fs::read_to_string(dir.join(SUMS))
        .map_err(|error| format!("could not read {}: {error}", dir.join(SUMS).display()))?;
    // Each static build's files, and the local build's installer and archive, which has no image.
    let known: Vec<String> = release::STATIC_TARGETS
        .iter()
        .flat_map(|target| static_build_files(version, target))
        .chain([
            package::installer_name(version, release::LOCAL_TARGET),
            package::archive_name(version, release::LOCAL_TARGET),
        ])
        .collect();
    let mut listed: Listed = Vec::new();
    for line in sums.lines() {
        let Some((hash, name)) = line.split_once("  ").filter(|(hash, _)| {
            hash.len() == 64
                && hash
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        }) else {
            return Err(format!("{SUMS} has a line that is not <sha256>  <file>: {line}").into());
        };
        if !known.iter().any(|known| known == name) {
            return Err(format!(
                "{SUMS} lists {name}, which is not a file of the release of {PACKAGE} {version}."
            )
            .into());
        }
        if listed.iter().any(|(listed, _)| listed == name) {
            return Err(format!("{SUMS} lists {name} twice.").into());
        }
        listed.push((name.to_owned(), hash.to_owned()));
    }
    let listing =
        fs::read_dir(dir).map_err(|error| format!("could not read {}: {error}", dir.display()))?;
    for entry in listing {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if name != SUMS && !listed.iter().any(|(listed, _)| *listed == name) {
            return Err(format!(
                "{} holds {name}, which {SUMS} does not list.",
                dir.display()
            )
            .into());
        }
    }
    Ok((sums, listed))
}

/// Reads the release of `version` from `dir` and checks it against `SHA256SUMS`, before any
/// container starts. `SHA256SUMS` lists every file in `dir`: the installer and the archive of each
/// Linux build, and any image of a static build. The Linux builds are the static ones of
/// [`release::STATIC_TARGETS`], or one local build, and one of them must be for `arch`, the
/// architecture of the engine's machine, so the checks run it. Each listed file has its listed
/// checksum, each archive holds the files of its target, with the same license and notices as the
/// first, each installer is the one for the files of its archive, and each image is the image
/// around its build's executable.
fn read_release(listing: Listing, version: String, arch: &str) -> Result<Release, Box<dyn Error>> {
    let (target, others) = linux_builds(&listing.listed, &version, arch)?;
    let mut files = Vec::new();
    let mut images = Vec::new();
    let mut image_files = Vec::new();
    let mut docs: Option<(String, Vec<u8>, Vec<u8>)> = None;
    for archive_target in std::iter::once(target).chain(others.clone()) {
        let name = package::archive_name(&version, archive_target);
        let (bytes, hash) = listing
            .file(&name)
            .ok_or_else(|| format!("{SUMS} does not list {name}."))?;
        let contents = package::check_archive(&name, &bytes, &version, archive_target)?;
        let image_name = package::image_name(&version, archive_target);
        let image_file = if package::is_static(archive_target) {
            listing.file(&image_name)
        } else {
            None
        };
        if let Some((image_bytes, image_hash)) = image_file {
            let id = package::check_image(
                &image_name,
                &image_bytes,
                &version,
                archive_target,
                &contents.executable,
            )?;
            images.push(image::Image {
                target: archive_target,
                name: image_name.clone(),
                id,
            });
            image_files.push((image_name, image_bytes, image_hash));
        }
        match &docs {
            None => {
                docs = Some((
                    name.clone(),
                    contents.license.clone(),
                    contents.notices.clone(),
                ));
            }
            Some((_, license, notices))
                if *license == contents.license && *notices == contents.notices => {}
            Some((first, ..)) => {
                return Err(format!(
                    "{name} ships another LICENSE or THIRD-PARTY-NOTICES.txt than {first}."
                )
                .into());
            }
        }
        let installer = package::installer_name(&version, archive_target);
        let (installer_bytes, installer_hash) = listing
            .file(&installer)
            .ok_or_else(|| format!("{SUMS} does not list {installer}."))?;
        package::check_installer(
            &installer,
            &installer_bytes,
            &version,
            archive_target,
            contents,
        )?;
        files.push((installer, installer_bytes, installer_hash));
        files.push((name, bytes, hash));
    }
    if let Some((name, _)) = listing.listed.iter().find(|(name, _)| {
        name.ends_with(".tar.gz")
            && release::STATIC_TARGETS
                .iter()
                .any(|target| package::image_name(&version, target) == *name)
            && !image_files.iter().any(|(image, ..)| image == name)
    }) {
        return Err(format!(
            "{SUMS} lists {name}, but not the static build whose executable it holds."
        )
        .into());
    }
    files.extend(image_files);
    Ok(Release {
        version,
        target,
        others,
        files,
        images,
        sums: listing.sums,
    })
}

/// The files of a merged release, each with its bytes, and its `SHA256SUMS`.
pub(crate) type Merged = (Vec<(String, Vec<u8>)>, String);

/// Reads the checked files of each of `dirs`, which each hold one static build of `version`, its
/// optional image, and the `SHA256SUMS` that its job checked, and nothing else, and returns them as one release with one `SHA256SUMS`.
/// Each directory's files must have the checksums its `SHA256SUMS` lists, so the release holds
/// exactly the bytes that each build's own `artifact-check` checked. The release must hold every
/// static build, and may hold each build's image, and the files must pass the file checks that
/// this task runs before it starts a container: each archive holds its target's files, with the same license and
/// notices as the others, each installer is the one for its archive's files, and each image is the
/// image around its build's executable.
///
/// # Errors
///
/// Returns an error naming the problem when a directory's files don't match its `SHA256SUMS`, a
/// directory doesn't hold exactly one build's files, two directories hold the same file, a static build is missing, or a check fails.
pub(crate) fn merge(dirs: &[PathBuf], version: &str) -> Result<Merged, Box<dyn Error>> {
    let mut files: Vec<(String, Vec<u8>, String)> = Vec::new();
    for dir in dirs {
        let listing = read_listing(dir, version)?;
        let builds: Vec<&str> = release::STATIC_TARGETS
            .into_iter()
            .filter(|target| {
                listing
                    .listed
                    .iter()
                    .any(|(name, _)| *name == package::installer_name(version, target))
            })
            .collect();
        let [target] = builds[..] else {
            return Err(format!(
                "{} must hold one static build, not {}.",
                dir.display(),
                if builds.is_empty() {
                    "none".to_owned()
                } else {
                    builds.join(" and ")
                }
            )
            .into());
        };
        let own = static_build_files(version, target);
        for (name, _) in &listing.listed {
            if !own.contains(name) {
                return Err(format!(
                    "{} holds the {target} build and {name}, which isn't one of its files.",
                    dir.display()
                )
                .into());
            }
        }
        for file in listing.files {
            if files.iter().any(|(name, ..)| *name == file.0) {
                return Err(format!(
                    "{} holds {}, which another directory holds too.",
                    dir.display(),
                    file.0
                )
                .into());
            }
            files.push(file);
        }
    }
    // The files in the order the package task writes them: each static build's installer,
    // archive, and image.
    let order: Vec<String> = release::STATIC_TARGETS
        .iter()
        .flat_map(|target| static_build_files(version, target))
        .collect();
    files.sort_by_key(|(name, ..)| order.iter().position(|known| known == name));
    let mut sums = String::new();
    for (name, _, hash) in &files {
        writeln!(sums, "{hash}  {name}")?;
    }
    let listed = files
        .iter()
        .map(|(name, _, hash)| (name.clone(), hash.clone()))
        .collect();
    // The first static target's architecture, so the checks read every build.
    let arch = release::STATIC_TARGETS[0]
        .split('-')
        .next()
        .unwrap_or_default();
    let release = read_release(
        Listing {
            sums: sums.clone(),
            listed,
            files,
        },
        version.to_owned(),
        arch,
    )?;
    for target in release::STATIC_TARGETS {
        if target != release.target && !release.others.contains(&target) {
            return Err(format!(
                "The directories hold no {} for {target}.",
                package::installer_name(version, target)
            )
            .into());
        }
    }
    let files = release
        .files
        .into_iter()
        .map(|(name, bytes, _)| (name, bytes))
        .collect();
    Ok((files, sums))
}

/// The files that `SHA256SUMS` lists, read once and checked against their checksums, so every
/// later check uses the bytes this check verified.
struct Listing {
    sums: String,
    listed: Listed,
    files: Vec<(String, Vec<u8>, String)>,
}

impl Listing {
    /// The bytes and SHA-256 of the listed file `name`.
    fn file(&self, name: &str) -> Option<Read> {
        self.files
            .iter()
            .find(|(listed, ..)| listed == name)
            .map(|(_, bytes, hash)| (bytes.clone(), hash.clone()))
    }
}

/// A file's bytes and SHA-256.
type Read = (Vec<u8>, String);

/// Reads `SHA256SUMS` in `dir` and each file it lists, and checks each file's checksum. The task
/// does this before it starts Podman, so a changed file stops the check before any container
/// command.
fn read_listing(dir: &Path, version: &str) -> Result<Listing, Box<dyn Error>> {
    let (sums, listed) = read_sums(dir, version)?;
    let mut files = Vec::new();
    for (name, listed_hash) in &listed {
        let path = dir.join(name);
        regular_file(&path)?;
        let bytes = fs::read(&path)
            .map_err(|error| format!("could not read {}: {error}", path.display()))?;
        let hash = package::sha256_hex(&bytes);
        if hash != *listed_hash {
            return Err(format!("{name} has SHA-256 {hash}, which {SUMS} does not list").into());
        }
        files.push((name.clone(), bytes, hash));
    }
    Ok(Listing {
        sums,
        listed,
        files,
    })
}

/// The Linux build whose installer `listed` has for `arch`, which the checks run, and the other
/// Linux builds it has. Fails unless the builds are static ones or one local build, each with its
/// archive, and one of them is for `arch`.
fn linux_builds(
    listed: &Listed,
    version: &str,
    arch: &str,
) -> Result<(&'static str, Vec<&'static str>), Box<dyn Error>> {
    let is_listed = |name: &str| listed.iter().any(|(listed, _)| listed == name);
    let linux: Vec<&'static str> = release::BUILD_TARGETS
        .iter()
        .copied()
        .filter(|target| is_listed(&package::installer_name(version, target)))
        .collect();
    if linux.is_empty() || (linux.len() > 1 && !linux.iter().all(|t| package::is_static(t))) {
        return Err(format!(
            "{SUMS} lists installers for {}, not those of the static builds of {PACKAGE} {version} \
             or one local build.",
            if linux.is_empty() {
                "no target".to_owned()
            } else {
                linux.join(" and ")
            }
        )
        .into());
    }
    for other in release::BUILD_TARGETS {
        let name = package::archive_name(version, other);
        if !linux.contains(&other) && is_listed(&name) {
            return Err(format!(
                "{SUMS} lists {name} but not {}.",
                package::installer_name(version, other)
            )
            .into());
        }
    }
    let Some(target) = linux
        .iter()
        .copied()
        .find(|target| target.starts_with(&format!("{arch}-")))
    else {
        return Err(format!(
            "{SUMS} lists Linux builds for {}, and none for {arch}, the architecture of the \
             container engine's machine, so the checks can't run one.",
            linux.join(" and ")
        )
        .into());
    };
    let others = linux.iter().copied().filter(|t| *t != target).collect();
    Ok((target, others))
}

/// A stable hash of the workspace path followed by a fresh random value.
#[expect(
    clippy::disallowed_methods,
    reason = "tooling draws a unique name, not a reproducible value"
)]
fn run_id() -> String {
    let mut workspace = DefaultHasher::new();
    fs::canonicalize(workspace_root())
        .unwrap_or_else(|_| workspace_root().to_path_buf())
        .hash(&mut workspace);
    let random = RandomState::new().build_hasher().finish();
    format!("{:08x}{:08x}", workspace.finish() >> 32, random >> 32)
}

/// The files the check copies into the container, the installer first, with their checksums.
struct Release {
    version: String,
    /// The Linux target whose installer the checks run, the first of the files.
    target: &'static str,
    /// The other Linux targets, whose files the check reads without running them.
    others: Vec<&'static str>,
    files: Vec<(String, Vec<u8>, String)>,
    /// The image files of the static builds, each checked against its build's executable.
    images: Vec<image::Image>,
    sums: String,
}

impl Release {
    fn installer(&self) -> &str {
        &self.files[0].0
    }
}

/// The containers one check creates, and the image it loads, recorded in its manifest before
/// each is created.
struct Run {
    engine: &'static str,
    id: String,
    manifest: PathBuf,
    containers: Vec<String>,
    images: Vec<String>,
}

impl Run {
    fn engine(&self, args: &[&str]) -> Result<Output, String> {
        engine::output(self.engine, args)
    }

    fn engine_ok(&self, args: &[&str]) -> Result<Output, String> {
        engine::output_ok(self.engine, args)
    }

    fn record(&mut self, container: &str) -> Result<(), Box<dyn Error>> {
        self.containers.push(container.to_owned());
        self.write_manifest()
    }

    fn record_image(&mut self, image: &str) -> Result<(), Box<dyn Error>> {
        self.images.push(image.to_owned());
        self.write_manifest()
    }

    fn write_manifest(&self) -> Result<(), Box<dyn Error>> {
        let resources: Vec<Value> = self
            .containers
            .iter()
            .map(|name| json!({ "kind": "container", "name": name }))
            .chain(
                self.images
                    .iter()
                    .map(|name| json!({ "kind": "image", "name": name })),
            )
            .collect();
        let manifest = json!({ "run": self.id, "runtime": self.engine, "resources": resources });
        if let Some(dir) = self.manifest.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(&self.manifest, serde_json::to_vec_pretty(&manifest)?)?;
        Ok(())
    }

    /// Removes exactly the recorded containers, then the image the run loaded. The base images
    /// stay, since other runs share them.
    fn cleanup(&self) -> Result<(), String> {
        let mut errors = Vec::new();
        let removals = self
            .containers
            .iter()
            // The check reads nothing from a container after its checks end. Most of them run
            // `sleep infinity` or `tail -f /dev/null`, which ignore SIGTERM as process 1, so the
            // default stop would wait ten seconds for each one before it killed it.
            .map(|name| ("container", name, vec!["rm", "--force", "--time", "0"]))
            .chain(
                self.images
                    .iter()
                    .map(|name| ("image", name, vec!["rmi", "--no-prune"])),
            );
        for (kind, name, mut args) in removals {
            args.push(name.as_str());
            let remove = self.engine(&args)?;
            let stderr = String::from_utf8_lossy(&remove.stderr);
            let gone = ["no such", "image not known"]
                .iter()
                .any(|missing| stderr.to_lowercase().contains(missing));
            if !remove.status.success() && !gone {
                errors.push(format!("could not remove {kind} {name}: {}", stderr.trim()));
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "{}; the manifest is {}",
                errors.join("; "),
                self.manifest.display()
            ))
        }
    }
}

/// Whether `engine` has an image named `name`. `podman image exists` exits with status 1 when it
/// doesn't, and with another status when it can't tell, which is an error.
pub(crate) fn image_exists(engine: &str, name: &str) -> Result<bool, String> {
    let output = Command::new(engine)
        .args(["image", "exists", name])
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("could not start {engine}: {error}"))?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(format!(
            "{engine} image exists {name} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )),
    }
}

/// Pulls `image` by digest when the engine doesn't have it. A run never removes a base image,
/// since other runs share it.
fn pull(run: &Run, image: &str) -> Result<(), String> {
    if !run.engine(&["image", "inspect", image])?.status.success() {
        run.engine_ok(&["pull", image])?;
    }
    Ok(())
}

/// Starts the container and runs each check. Returns the number of checks that failed and the
/// number that ran.
fn check(run: &mut Run, release: &Release) -> Result<(usize, usize), Box<dyn Error>> {
    pull(run, crate::azure_linux_image())?;
    let container = format!("double-{}-artifact", run.id);
    run.record(&container)?;
    let label = format!("{LABEL}={}", run.id);
    run.engine_ok(&[
        "run",
        "--detach",
        "--name",
        &container,
        "--label",
        &label,
        "--network",
        "none",
        "--pull=never",
        crate::azure_linux_image(),
        "sleep",
        "infinity",
    ])?;
    let target = Target {
        engine: run.engine,
        container: &container,
    };
    target.add_dev()?;

    let checks: [(&str, &dyn Fn() -> Check); CHECKS] = [
        ("environment", &|| target.environment(release.target)),
        ("archive", &|| target.archive(release)),
        ("install-refused", &|| target.install_refused(release)),
        ("install", &|| target.install(release)),
        ("install-damaged", &|| target.install_damaged(release)),
        ("install-root", &|| target.install_root(release)),
        ("version", &|| target.version(&release.version)),
        ("help", &|| target.help()),
        ("unknown-command", &|| target.unknown_command()),
        ("headless", &|| target.headless()),
        ("portal", &|| target.portal()),
        ("start", &|| target.start(&release.version)),
    ];
    let mut failed = 0;
    let mut ran = 0;
    let mut report = |name: &str, result: Check| -> io::Result<()> {
        let mut stdout = io::stdout().lock();
        ran += 1;
        match result {
            Ok(()) => writeln!(stdout, "ok {name}")?,
            Err(reason) => {
                failed += 1;
                writeln!(stdout, "FAILED {name}: {}", reason.replace('\n', "\\n"))?;
            }
        }
        stdout.flush()
    };
    for (name, check) in checks {
        report(name, check())?;
    }
    for image in distributions() {
        let name = distribution_name(image);
        if !package::is_static(release.target) {
            let mut stdout = io::stdout().lock();
            writeln!(
                stdout,
                "skip {name}: {} links the C library of the machine that built it",
                release.target
            )?;
            continue;
        }
        // A failed pull fails this distribution's check, and the others still run.
        let result = match pull(run, image) {
            Ok(()) => {
                let container = format!("double-{}-{}", run.id, name.replace([':', '.'], "-"));
                run.record(&container)?;
                Distribution {
                    engine: run.engine,
                    container: &container,
                }
                .check(image, &label, release)
            }
            Err(error) => Err(format!("could not pull {image}: {error}")),
        };
        report(&name, result)?;
    }
    if let Some(native) = release
        .images
        .iter()
        .find(|image| image.target == release.target)
    {
        for (name, result) in image::check(run, release, native)? {
            report(name, result)?;
        }
    }
    Ok((failed, ran))
}

/// The image references in [`DISTRIBUTIONS`].
fn distributions() -> impl Iterator<Item = &'static str> {
    DISTRIBUTIONS.lines().filter(|line| !line.trim().is_empty())
}

/// The name of a check in another distribution: its image's repository and tag, such as
/// `ubuntu:22.04`.
fn distribution_name(image: &str) -> String {
    let reference = image
        .split_once('@')
        .map_or(image, |(reference, _)| reference);
    reference
        .rsplit_once('/')
        .map_or(reference, |(_, name)| name)
        .to_owned()
}

/// The local addresses, in the hexadecimal form of `/proc/net/tcp`, that listen on `port`.
fn listening(sockets: &str, port: u16) -> Vec<String> {
    sockets
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let (address, local) = fields.get(1)?.split_once(':')?;
            (fields.get(3) == Some(&"0A") && u16::from_str_radix(local, 16).ok() == Some(port))
                .then(|| address.to_owned())
        })
        .collect()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn describe(output: &Output) -> String {
    format!(
        "exit {:?}, stdout {:?}, stderr {:?}",
        output.status.code(),
        text(&output.stdout),
        text(&output.stderr)
    )
}

fn expect(condition: bool, what: &str, output: &Output) -> Check {
    if condition {
        Ok(())
    } else {
        Err(format!("{what}; {}", describe(output)))
    }
}

/// Fails unless `machine`, the output of `uname -m` in `container`, names the architecture of
/// `target`, so a container that an emulator runs can't pass for a native one.
fn expect_machine(machine: &Output, target: &str, container: &str) -> Check {
    let arch = target.split('-').next().unwrap_or_default();
    expect(
        machine.status.success() && text(&machine.stdout) == format!("{arch}\n"),
        &format!("{container}'s machine is not {arch}"),
        machine,
    )
}

/// The running container.
struct Target<'a> {
    engine: &'static str,
    container: &'a str,
}

/// A listener's response to one GET.
struct Response {
    status: String,
    content_type: String,
    body: String,
}

impl Target<'_> {
    /// Runs `args` in the container as `user`, with the engine's default `PATH`.
    fn exec_as(&self, user: &str, args: &[&str]) -> Result<Output, String> {
        let workdir = if user == "root" { "/" } else { HOME };
        let home = if user == "root" {
            "HOME=/root"
        } else {
            "HOME=/home/dev"
        };
        Command::new(self.engine)
            .args(["exec", "--user", user, "--workdir", workdir, "--env", home])
            .arg(self.container)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("could not start {}: {error}", self.engine))
    }

    /// Runs `script` as `dev` in a login shell, as a terminal on the machine would.
    fn login(&self, script: &str, args: &[&str]) -> Result<Output, String> {
        let mut all = vec!["bash", "-l", "-c", script, "bash"];
        all.extend_from_slice(args);
        self.exec_as("dev", &all)
    }

    /// Adds the `dev` account, with a home directory copied from `/etc/skel`. The image has no
    /// `useradd`, so the check writes the account entries directly.
    fn add_dev(&self) -> Result<(), String> {
        let output = self.exec_as(
            "root",
            &[
                "sh",
                "-c",
                "echo 'dev:x:1000:1000::/home/dev:/bin/bash' >> /etc/passwd && \
                 echo 'dev:x:1000:' >> /etc/group && \
                 cp -R /etc/skel /home/dev && chown -R 1000:1000 /home/dev",
            ],
        )?;
        expect(output.status.success(), "adding dev failed", &output)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> Check {
        let mut child = Command::new(self.engine)
            .args(["exec", "--interactive", "--user", "dev", "--workdir", HOME])
            .args([self.container, "sh", "-c", "cat > \"$1\"", "sh", name])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("could not start {}: {error}", self.engine))?;
        let mut stdin = child.stdin.take().ok_or("no standard input")?;
        stdin.write_all(bytes).map_err(|error| error.to_string())?;
        drop(stdin);
        let output = child
            .wait_with_output()
            .map_err(|error| error.to_string())?;
        expect(
            output.status.success(),
            &format!("copying {name} failed"),
            &output,
        )
    }

    /// The container runs as `dev`, on the CPU of the Linux `target` it installs, with no network,
    /// compiler, archive tool, engine socket, or installed CLI.
    fn environment(&self, target: &str) -> Check {
        let user = self.login("id -un", &[])?;
        expect(
            text(&user.stdout) == "dev\n",
            "the account is not dev",
            &user,
        )?;
        let machine = self.login("uname -m", &[])?;
        expect_machine(&machine, target, "the container")?;
        let net = self.login("ls /sys/class/net", &[])?;
        expect(
            text(&net.stdout) == "lo\n",
            "an interface other than lo exists",
            &net,
        )?;
        let tools = self.login("command -v cargo rustc cc gcc c++ tar gzip || true", &[])?;
        expect(
            tools.stdout.is_empty(),
            "a compiler or an archive tool is installed",
            &tools,
        )?;
        // Any Unix socket under /run could be an engine API, so none may exist.
        let sockets = self.login(
            "for s in /run/* /run/*/* /run/*/*/* /run/*/*/*/*; do \
             test -S \"$s\" && echo \"$s\"; done; true",
            &[],
        )?;
        expect(
            sockets.stdout.is_empty(),
            "a Unix socket exists under /run",
            &sockets,
        )?;
        let home = self.login("ls \"$HOME\"; command -v azure-double || true", &[])?;
        expect(
            home.stdout.is_empty(),
            "the home directory holds files, or azure-double is already installed",
            &home,
        )
    }

    fn archive(&self, release: &Release) -> Check {
        for (name, bytes, _) in &release.files {
            self.write(name, bytes)?;
        }
        self.write(SUMS, release.sums.as_bytes())?;
        let sums = self.login("sha256sum --check --strict SHA256SUMS", &[])?;
        expect(sums.status.success(), "sha256sum --check failed", &sums)
    }

    /// Without its install directory on `PATH`, the installer installs nothing and says why.
    fn install_refused(&self, release: &Release) -> Check {
        let output = self.exec_as(
            "dev",
            &["env", "PATH=/usr/bin:/bin", "sh", release.installer()],
        )?;
        expect(
            output.status.code() == Some(1)
                && text(&output.stderr).contains("/home/dev/.local/bin is not on PATH"),
            "the installer did not refuse a directory that is not on PATH",
            &output,
        )?;
        let left = self.login("ls -A \"$HOME/.local\" 2>/dev/null || true", &[])?;
        expect(
            left.stdout.is_empty(),
            "the refused install left files",
            &left,
        )
    }

    /// The documented command, then the CLI in the same shell with no other step.
    fn install(&self, release: &Release) -> Check {
        let output = self.login(
            "sh \"$1\" && azure-double --version && command -v azure-double && \
             ls \"$HOME/.local/share/doc/azure-double\"",
            &[release.installer()],
        )?;
        let version = &release.version;
        expect(
            output.status.success()
                && text(&output.stdout)
                    == format!(
                        "Installed {PACKAGE} {version} in {HOME}/.local/bin/{PACKAGE}.\n\
                         {PACKAGE} {version}\n{HOME}/.local/bin/{PACKAGE}\n\
                         LICENSE\nTHIRD-PARTY-NOTICES.txt\n"
                    ),
            "sh <installer> did not install azure-double on dev's PATH",
            &output,
        )
    }

    /// An installer read from standard input, or cut short, installs nothing and leaves the
    /// installed CLI as it was.
    fn install_damaged(&self, release: &Release) -> Check {
        let output = self.login(
            "before=$(sha256sum < \"$HOME/.local/bin/azure-double\") && \
             size=$(wc -c < \"$1\") && head -c $((size - 100)) \"$1\" > short.sh && \
             if sh < \"$1\"; then echo piped-installed; fi && \
             if sh short.sh; then echo short-installed; fi && \
             rm short.sh && \
             test \"$(sha256sum < \"$HOME/.local/bin/azure-double\")\" = \"$before\" && \
             ls -A \"$HOME/.local/bin\" && azure-double --version",
            &[release.installer()],
        )?;
        let version = &release.version;
        let stderr = text(&output.stderr);
        expect(
            output.status.success()
                && text(&output.stdout) == format!("{PACKAGE}\n{PACKAGE} {version}\n")
                && stderr.contains("azure-double: run this installer as: sh <file>")
                && stderr
                    .contains("azure-double: short.sh is incomplete, so nothing was installed."),
            "a piped or incomplete installer changed the installed CLI",
            &output,
        )
    }

    /// As root, the installer installs into `/usr/local`, on the default `PATH` of every account.
    fn install_root(&self, release: &Release) -> Check {
        let installer = format!("{HOME}/{}", release.installer());
        let output = self.exec_as(
            "root",
            &[
                "sh",
                "-c",
                // /usr/local/sbin, first on the default PATH, can be a link to /usr/local/bin.
                "sh \"$1\" && readlink -f \"$(command -v azure-double)\" && azure-double --version && \
                 ls /usr/local/share/doc/azure-double",
                "sh",
                &installer,
            ],
        )?;
        let version = &release.version;
        expect(
            output.status.success()
                && text(&output.stdout)
                    == format!(
                        "Installed {PACKAGE} {version} in /usr/local/bin/{PACKAGE}.\n\
                         /usr/local/bin/{PACKAGE}\n{PACKAGE} {version}\n\
                         LICENSE\nTHIRD-PARTY-NOTICES.txt\n"
                    ),
            "sh <installer> as root did not install into /usr/local",
            &output,
        )
    }

    fn version(&self, version: &str) -> Check {
        let output = self.login("azure-double --version", &[])?;
        expect(
            output.status.success()
                && text(&output.stdout) == format!("{PACKAGE} {version}\n")
                && output.stderr.is_empty(),
            &format!("--version is not exactly \"{PACKAGE} {version}\" with exit 0"),
            &output,
        )
    }

    fn help(&self) -> Check {
        let output = self.login("azure-double --help", &[])?;
        let stdout = text(&output.stdout);
        expect(
            output.status.success()
                && output.stderr.is_empty()
                && stdout.contains("Usage: azure-double")
                && stdout.contains("test double"),
            "--help does not show usage and the test-double notice with exit 0",
            &output,
        )
    }

    fn unknown_command(&self) -> Check {
        let output = self.login("azure-double nonesuch", &[])?;
        let stderr = text(&output.stderr);
        expect(
            output.status.code() == Some(2)
                && output.stdout.is_empty()
                && stderr.contains("\"nonesuch\"")
                && stderr.contains("azure-double --help"),
            "an unknown command does not exit 2 naming it and the help command",
            &output,
        )
    }

    /// Closed standard input, redirected standard error, and `NO_COLOR`, each under a 5 s limit.
    fn headless(&self) -> Check {
        let script = "timeout 5 azure-double \"$@\" <&- 2>\"$HOME/.stderr\"; status=$?; \
                      cat \"$HOME/.stderr\" >&2; rm -f \"$HOME/.stderr\"; exit $status";
        for args in [
            &[][..],
            &["--help"],
            &["--version"],
            &["portal", "--help"],
            &["start", "--help"],
        ] {
            let output = self.login(script, args)?;
            expect(
                output.status.success(),
                &format!("{args:?} with closed standard input did not exit 0 within 5 s"),
                &output,
            )?;
            expect(
                !output.stdout.contains(&0x1b) && !output.stderr.contains(&0x1b),
                &format!("{args:?} wrote ANSI escapes without a terminal"),
                &output,
            )?;
        }
        let output = self.login("NO_COLOR=1 timeout 5 azure-double --help <&-", &[])?;
        expect(
            output.status.success() && !output.stdout.contains(&0x1b),
            "NO_COLOR=1 --help wrote ANSI escapes",
            &output,
        )
    }

    /// Starts `azure-double <args>` in the background as `dev` and waits up to 10 s for its first
    /// line of standard output. Returns the process ID, the time from launch to that line in
    /// milliseconds, and the line.
    fn launch(&self, name: &str, args: &[&str]) -> Result<(String, u64, Value), String> {
        let script = "name=$1; shift
            rm -f \"$name\".*
            start=$(date +%s%N)
            sh -c 'name=$1; shift; azure-double \"$@\" >\"$name.out\" 2>\"$name.err\" & \
                   echo $! >\"$name.pid\"; wait $!; echo $? >\"$name.status\"' sh \"$name\" \"$@\" \
                   >/dev/null 2>&1 &
            i=0
            until [ -s \"$name.out\" ]; do
              if [ -e \"$name.status\" ] || [ $i -ge 1000 ]; then
                echo \"no readiness line; exit $(cat \"$name.status\" 2>/dev/null)\" >&2
                cat \"$name.err\" >&2
                exit 1
              fi
              i=$((i + 1))
              sleep 0.01
            done
            ready=$(date +%s%N)
            cat \"$name.pid\"
            echo $(( (ready - start) / 1000000 ))
            head -n 1 \"$name.out\"";
        let mut all = vec![name];
        all.extend_from_slice(args);
        let output = self.login(script, &all)?;
        expect(
            output.status.success(),
            "the process did not report readiness",
            &output,
        )?;
        let stdout = text(&output.stdout);
        let mut lines = stdout.lines();
        let (Some(pid), Some(ms), Some(ready)) = (lines.next(), lines.next(), lines.next()) else {
            return Err(format!("unexpected launch output; {}", describe(&output)));
        };
        let ms = ms.parse().map_err(|error| format!("{ms:?}: {error}"))?;
        let ready = serde_json::from_str(ready)
            .map_err(|error| format!("readiness line {ready:?} is not JSON: {error}"))?;
        Ok((pid.to_owned(), ms, ready))
    }

    /// Sends SIGINT to the process [`Self::launch`] started and waits up to 5 s for exit 0.
    fn interrupt(&self, name: &str, pid: &str) -> Check {
        let output = self.login(
            "kill -INT \"$2\" || exit 1
             i=0
             until [ -e \"$1.status\" ]; do
               [ $i -ge 500 ] && { echo 'still running 5 s after SIGINT' >&2; exit 1; }
               i=$((i + 1)); sleep 0.01
             done
             cat \"$1.status\"",
            &[name, pid],
        )?;
        expect(
            output.status.success() && text(&output.stdout) == "0\n",
            "the process did not exit with status 0 after SIGINT",
            &output,
        )
    }

    /// Stops the process `launch` started, then reports `result`, or the stop's failure.
    fn stopping(&self, name: &str, pid: &str, result: Check) -> Check {
        let stopped = self.interrupt(name, pid);
        result.and(stopped)
    }

    fn get(&self, url: &str) -> Result<Response, String> {
        let output = self.login(
            "root=\"$HOME/$2\"
             if [ -s \"$root\" ]; then trust=(--cacert \"$root\"); else trust=(); fi
             curl -sS --max-time 5 \"${trust[@]}\" -w '\\n%{http_code}\\n%{content_type}' \"$1\"",
            &[url, ROOT_FILE],
        )?;
        expect(
            output.status.success(),
            &format!("GET {url} failed"),
            &output,
        )?;
        let stdout = text(&output.stdout);
        let mut parts = stdout.rsplitn(3, '\n');
        let (Some(content_type), Some(status), Some(body)) =
            (parts.next(), parts.next(), parts.next())
        else {
            return Err(format!("GET {url}: unexpected curl output {stdout:?}"));
        };
        Ok(Response {
            status: status.to_owned(),
            content_type: content_type.to_owned(),
            body: body.to_owned(),
        })
    }

    /// Checks that each port listens on loopback addresses only, from the kernel's socket tables:
    /// 127.0.0.1, and `::1` for a listener whose HTTPS hosts include `localhost`.
    fn loopback_only(&self, ports: &[u16]) -> Check {
        let sockets = self.login("cat /proc/net/tcp /proc/net/tcp6", &[])?;
        for port in ports {
            let listening = listening(&text(&sockets.stdout), *port);
            if !listening.iter().any(|address| address == LOOPBACK[0])
                || listening
                    .iter()
                    .any(|address| !LOOPBACK.contains(&address.as_str()))
            {
                return Err(format!(
                    "port {port} listens on {listening:?}, not loopback only"
                ));
            }
        }
        Ok(())
    }

    fn shell_page(&self, url: &str) -> Check {
        let page = self.get(url)?;
        if page.status == "200"
            && page.content_type.starts_with("text/html")
            && page.body.to_lowercase().starts_with("<!doctype html")
            && page.body.contains("Test double")
        {
            Ok(())
        } else {
            Err(format!(
                "GET {url} gave {} {} instead of the portal shell",
                page.status, page.content_type
            ))
        }
    }

    fn portal(&self) -> Check {
        let (pid, _, ready) = self.launch(
            "portal",
            &["portal", "start", "--port", "0", "--output", "json"],
        )?;
        let result = (|| {
            let url = ready["url"].as_str().unwrap_or_default();
            let port = url
                .strip_prefix("http://127.0.0.1:")
                .and_then(|rest| rest.strip_suffix('/'))
                .and_then(|port| port.parse::<u16>().ok())
                .filter(|_| ready["ready"] == true)
                .ok_or_else(|| {
                    format!("readiness line {ready} has no loopback URL and ready: true")
                })?;
            self.shell_page(url)?;
            self.loopback_only(&[port])
        })();
        self.stopping("portal", &pid, result)
    }

    /// Runs `azure-double start` with its default ports, reports the cold-start time, and checks
    /// the documented response of every listener it reports.
    fn start(&self, version: &str) -> Check {
        let (pid, ms, ready) = self.launch("start", &["start", "--output", "json"])?;
        // The cold-start time is evidence, not a gate: from launch to the readiness line, which
        // `start` prints once every listener accepts connections.
        let mut stdout = io::stdout().lock();
        let _ = writeln!(stdout, "cold-start-ms {ms}");
        let _ = stdout.flush();
        drop(stdout);
        let result = (|| {
            if ready["ready"] != true {
                return Err(format!("readiness line {ready} lacks ready: true"));
            }
            let root = self.login(
                "azure-double certificate export > \"$HOME/$1\"",
                &[ROOT_FILE],
            )?;
            expect(
                root.status.success(),
                "azure-double certificate export failed",
                &root,
            )?;
            let mut ports = Vec::new();
            for (key, scheme, host, port) in ENDPOINTS {
                let expected = format!("{scheme}://{host}:{port}/");
                if ready["endpoints"][key] != expected.as_str() {
                    return Err(format!(
                        "readiness line {ready} does not report {key} at {expected}"
                    ));
                }
                ports.push(port);
            }
            let (_, scheme, host, port) = ENDPOINTS[0];
            let portal = format!("{scheme}://{host}:{port}/");
            self.shell_page(&portal)?;
            let status = self.get(&format!("{portal}api/status"))?;
            let report: Value = serde_json::from_str(&status.body)
                .map_err(|error| format!("/api/status is not JSON: {error}"))?;
            if status.status != "200"
                || status.content_type != "application/json"
                || report["status"] != "ready"
                || report["version"] != version
                || report["portal"]["address"] != portal.as_str()
            {
                return Err(format!("GET /api/status gave {} {report}", status.status));
            }
            // The image has no cmp, so the check compares checksums.
            let notices = self.login(
                "set -o pipefail
                 curl -sS --max-time 5 --fail \"$1\" | sha256sum
                 sha256sum < \"$HOME/.local/share/doc/azure-double/THIRD-PARTY-NOTICES.txt\"",
                &[&format!("{portal}notices.txt")],
            )?;
            let sums = text(&notices.stdout);
            let mut lines = sums.lines();
            expect(
                notices.status.success()
                    && lines.next().is_some()
                    && lines.next() == sums.lines().next(),
                "/notices.txt differs from the installed THIRD-PARTY-NOTICES.txt",
                &notices,
            )?;
            // Every service listener answers a path that no provider route serves with the `501`
            // that docs/providers.md documents, naming the method and the path without its query.
            for (key, scheme, host, port) in &ENDPOINTS[1..] {
                let url = format!("{scheme}://{host}:{port}/{UNROUTED}?probe=1");
                let response = self.get(&url)?;
                let expected = json!({ "error": {
                    "code": "NotImplemented",
                    "message": format!("Azure Double doesn't emulate GET /{UNROUTED}."),
                }});
                if response.status != "501"
                    || response.content_type != "application/json"
                    || serde_json::from_str::<Value>(&response.body).ok() != Some(expected)
                {
                    return Err(format!(
                        "GET {url} ({key}) gave {} {} {:?}, not 501 NotImplemented",
                        response.status, response.content_type, response.body
                    ));
                }
            }
            self.loopback_only(&ports)
        })();
        self.stopping("start", &pid, result)
    }
}

/// Starts `azure-double start` as root, waits up to 10 s for its readiness line, runs
/// `azure-double service show` against it, and stops it with SIGINT. It prints the readiness
/// line, then `service <status>` and `exit <status>`. It runs in POSIX `sh`, with only the
/// utilities that a minimal image of each distribution has.
const DISTRIBUTION_START: &str = r#"cd /tmp
azure-double start --output json >start.out 2>start.err &
pid=$!
i=0
until [ -s start.out ]; do
  if ! kill -0 "$pid" 2>/dev/null || [ "$i" -ge 1000 ]; then
    echo "no readiness line" >&2
    cat start.err >&2
    kill -9 "$pid" 2>/dev/null
    exit 1
  fi
  i=$((i + 1))
  sleep 0.01
done
head -n 1 start.out
azure-double service show >service.out 2>&1
echo "service $?"
if kill -INT "$pid"; then
  wait "$pid"
  echo "exit $?"
else
  echo "exited before SIGINT"
fi
cat service.out start.err >&2
"#;

/// A container of another distribution's image.
struct Distribution<'a> {
    engine: &'static str,
    container: &'a str,
}

impl Distribution<'_> {
    fn exec(&self, args: &[&str]) -> Result<Output, String> {
        Command::new(self.engine)
            .args(["exec", "--user", "root", "--workdir", "/tmp"])
            .arg(self.container)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("could not start {}: {error}", self.engine))
    }

    /// Starts the container from `image` with no network, checks that it runs on the CPU of the
    /// release's Linux target, installs the release as root, and checks that `azure-double`
    /// prints its version and starts.
    fn check(&self, image: &str, label: &str, release: &Release) -> Check {
        let output = Command::new(self.engine)
            .args([
                "run",
                "--detach",
                "--name",
                self.container,
                "--label",
                label,
            ])
            .args(["--network", "none", "--pull=never", image])
            .args(["tail", "-f", "/dev/null"])
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("could not start {}: {error}", self.engine))?;
        expect(
            output.status.success(),
            &format!("the {image} container did not start"),
            &output,
        )?;
        let machine = self.exec(&["uname", "-m"])?;
        expect_machine(&machine, release.target, &format!("the {image} container"))?;
        let (installer, bytes, _) = &release.files[0];
        let mut child = Command::new(self.engine)
            .args(["exec", "--interactive", "--user", "root", self.container])
            .args(["sh", "-c", "cat > \"/tmp/$1\"", "sh", installer])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("could not start {}: {error}", self.engine))?;
        let mut stdin = child.stdin.take().ok_or("no standard input")?;
        stdin.write_all(bytes).map_err(|error| error.to_string())?;
        drop(stdin);
        let output = child
            .wait_with_output()
            .map_err(|error| error.to_string())?;
        expect(
            output.status.success(),
            &format!("copying {installer} failed"),
            &output,
        )?;
        let install = self.exec(&["sh", &format!("/tmp/{installer}")])?;
        expect(
            install.status.success()
                && text(&install.stdout)
                    == format!(
                        "Installed {PACKAGE} {} in /usr/local/bin/{PACKAGE}.\n",
                        release.version
                    ),
            "the installer did not install into /usr/local as root",
            &install,
        )?;
        let version = self.exec(&["azure-double", "--version"])?;
        expect(
            version.status.success()
                && text(&version.stdout) == format!("{PACKAGE} {}\n", release.version),
            &format!(
                "--version is not exactly \"{PACKAGE} {}\" with exit 0",
                release.version
            ),
            &version,
        )?;
        let start = self.exec(&["timeout", "30", "sh", "-c", DISTRIBUTION_START])?;
        let stdout = text(&start.stdout);
        let lines: Vec<&str> = stdout.lines().collect();
        let ready = lines
            .first()
            .and_then(|line| serde_json::from_str::<Value>(line).ok());
        expect(
            start.status.success()
                && ready.is_some_and(|ready| ready["ready"] == true)
                && lines.get(1..) == Some(&["service 0", "exit 0"][..]),
            "start did not report readiness, answer service show, and exit 0 after SIGINT",
            &start,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::executable::write_executable;
    use crate::package::{test_archive, test_executable, test_image, test_installer};

    const MUSL: &str = release::STATIC_TARGET;
    const ARM64: &str = release::STATIC_ARM64_TARGET;
    const GNU: &str = release::LOCAL_TARGET;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    /// A new temporary directory, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        #[expect(
            clippy::disallowed_methods,
            reason = "the test harness owns its environment, arguments, and scratch directories"
        )]
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "xtask-artifact-check-{}-{name}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("the directory is created");
            Self(dir)
        }

        /// Writes a file, and returns its `SHA256SUMS` line.
        fn write(&self, name: &str, bytes: &[u8]) -> String {
            fs::write(self.0.join(name), bytes).expect("the file is written");
            format!("{}  {name}\n", package::sha256_hex(bytes))
        }

        /// Writes the files of version 1.2.3 for `target` with `notices`, the installer first,
        /// and returns their `SHA256SUMS` lines.
        fn build(&self, target: &str, notices: &[u8]) -> String {
            let executable = test_executable(target);
            self.write(
                &package::installer_name("1.2.3", target),
                &test_installer("1.2.3", target, &executable, b"license", notices),
            ) + &self.write(
                &package::archive_name("1.2.3", target),
                &test_archive("1.2.3", target, &executable, b"license", notices),
            )
        }

        fn sums(&self, sums: &str) {
            fs::write(self.0.join(SUMS), sums).expect("the sums are written");
        }

        fn release(&self, arch: &str) -> Result<Release, Box<dyn Error>> {
            read_release(read_listing(&self.0, "1.2.3")?, "1.2.3".to_owned(), arch)
        }

        fn read(&self, arch: &str) -> Release {
            self.release(arch).expect("the release")
        }

        fn error(&self) -> String {
            self.release("x86_64")
                .err()
                .expect("the release is refused")
                .to_string()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn names(release: &Release) -> Vec<&str> {
        release
            .files
            .iter()
            .map(|(name, ..)| name.as_str())
            .collect()
    }

    #[test]
    fn parses_the_directory_and_version() {
        assert_eq!(
            parse(args(&[])),
            Ok(Arguments {
                dir: None,
                version: None
            })
        );
        assert_eq!(
            parse(args(&["--dir", "assets", "--version", "0.2.0"])),
            Ok(Arguments {
                dir: Some(PathBuf::from("assets")),
                version: Some("0.2.0".to_owned())
            })
        );
        assert_eq!(
            parse(args(&["--version", "0.2.0-next.14"])),
            Ok(Arguments {
                dir: None,
                version: Some("0.2.0-next.14".to_owned())
            })
        );
        assert_eq!(
            parse(args(&["--version", "0.2.0-dev+0123456789ab.dirty"])),
            Ok(Arguments {
                dir: None,
                version: Some("0.2.0-dev+0123456789ab.dirty".to_owned())
            })
        );
    }

    #[test]
    fn rejects_a_version_that_is_not_one() {
        assert_eq!(
            parse(args(&["--version", "v0.2.0"])),
            Err(format!(
                "--version must be a version such as 1.2.3, 1.2.3-rc.1, or \
                 1.2.3-dev+0123456789ab, not \"v0.2.0\". {USAGE}"
            ))
        );
        assert_eq!(parse(args(&["--version"])), Err(USAGE.to_owned()));
        assert_eq!(
            parse(args(&["--version", "0.2.0", "--version", "0.2.1"])),
            Err(USAGE.to_owned())
        );
    }

    #[test]
    fn image_exists_tells_a_missing_image_from_an_engine_error() {
        let scratch = Scratch::new("image-exists");
        for (status, expected) in [(0, Ok(true)), (1, Ok(false))] {
            let engine = scratch.0.join(format!("engine-{status}"));
            write_executable(&engine, &format!("#!/bin/sh\nexit {status}\n"));
            let engine = engine.to_str().expect("UTF-8");
            assert_eq!(image_exists(engine, "localhost/x:1"), expected);
        }
        let engine = scratch.0.join("engine-125");
        write_executable(
            &engine,
            "#!/bin/sh\necho 'storage is locked' >&2\nexit 125\n",
        );
        let engine = engine.to_str().expect("UTF-8");
        assert_eq!(
            image_exists(engine, "localhost/x:1"),
            Err(format!(
                "{engine} image exists localhost/x:1 failed: storage is locked"
            ))
        );
    }

    #[test]
    fn a_container_of_another_machine_fails_the_machine_check() {
        use std::os::unix::process::ExitStatusExt as _;
        let exited = |name: &str, status: i32| Output {
            status: std::process::ExitStatus::from_raw(status << 8),
            stdout: format!("{name}\n").into_bytes(),
            stderr: Vec::new(),
        };
        let machine = |name: &str| exited(name, 0);
        for target in release::STATIC_TARGETS {
            let arch = target.split('-').next().expect("an architecture");
            assert_eq!(
                expect_machine(&machine(arch), target, "the container"),
                Ok(())
            );
            assert!(
                expect_machine(&exited(arch, 1), target, "the container").is_err(),
                "a failed uname -m is refused"
            );
        }
        let error = expect_machine(&machine("x86_64"), release::STATIC_ARM64_TARGET, "the c")
            .expect_err("an x86-64 container is refused");
        assert!(
            error.starts_with("the c's machine is not aarch64; "),
            "{error}"
        );
        let error = expect_machine(&machine("aarch64"), release::STATIC_TARGET, "the c")
            .expect_err("an arm64 container is refused");
        assert!(
            error.starts_with("the c's machine is not x86_64; "),
            "{error}"
        );
    }

    #[test]
    fn names_the_engine_architecture_as_rust_targets_do() {
        assert_eq!(target_arch("amd64"), Ok("x86_64"));
        assert_eq!(target_arch("arm64"), Ok("aarch64"));
        assert_eq!(
            target_arch("riscv64"),
            Err(
                "The container engine runs \"riscv64\" containers, and artifact-check runs \
                 Linux builds only for amd64 or arm64."
                    .to_owned()
            )
        );
    }

    /// The release holds both static builds, and the check runs the one for the engine's
    /// architecture first and reads the other's files without running them.
    #[test]
    fn reads_every_file_that_sha256sums_lists_and_runs_the_build_for_the_engine() {
        let scratch = Scratch::new("every");
        let sums = release::STATIC_TARGETS
            .iter()
            .map(|target| scratch.build(target, b"n"))
            .collect::<String>();
        scratch.sums(&sums);

        let release = scratch.read("x86_64");
        assert_eq!(
            names(&release),
            [
                "azure-double-1.2.3-x86_64-unknown-linux-musl-install.sh",
                "azure-double-1.2.3-x86_64-unknown-linux-musl.tar.gz",
                "azure-double-1.2.3-aarch64-unknown-linux-musl-install.sh",
                "azure-double-1.2.3-aarch64-unknown-linux-musl.tar.gz",
            ]
        );
        assert_eq!(release.installer(), names(&release)[0]);
        assert_eq!((release.target, release.others), (MUSL, vec![ARM64]));
        assert_eq!(release.sums, sums);

        let release = scratch.read("aarch64");
        assert_eq!(
            names(&release)[..4],
            [
                "azure-double-1.2.3-aarch64-unknown-linux-musl-install.sh",
                "azure-double-1.2.3-aarch64-unknown-linux-musl.tar.gz",
                "azure-double-1.2.3-x86_64-unknown-linux-musl-install.sh",
                "azure-double-1.2.3-x86_64-unknown-linux-musl.tar.gz",
            ]
        );
        assert_eq!((release.target, release.others), (ARM64, vec![MUSL]));

        // The arm64 build alone runs on arm64, and has nothing for x86-64 to run.
        let arm64 = Scratch::new("arm64");
        arm64.sums(&arm64.build(ARM64, b"n"));
        assert_eq!(arm64.read("aarch64").target, ARM64);
        assert_eq!(
            arm64.error(),
            format!(
                "{SUMS} lists Linux builds for {ARM64}, and none for x86_64, the architecture \
                 of the container engine's machine, so the checks can't run one."
            )
        );
    }

    #[test]
    fn reads_the_image_of_each_static_build_and_refuses_one_around_another_executable() {
        let scratch = Scratch::new("images");
        let mut sums = release::STATIC_TARGETS
            .iter()
            .map(|target| scratch.build(target, b"n"))
            .collect::<String>();
        let mut ids = Vec::new();
        for target in release::STATIC_TARGETS {
            let (bytes, id) = test_image("1.2.3", target, &test_executable(target));
            sums += &scratch.write(&package::image_name("1.2.3", target), &bytes);
            ids.push((target, id));
        }
        scratch.sums(&sums);
        let release = scratch.read("aarch64");
        assert_eq!(
            names(&release)[4..],
            [
                "azure-double-1.2.3-linux-arm64.tar.gz",
                "azure-double-1.2.3-linux-amd64.tar.gz",
            ]
        );
        let images: Vec<(&str, String)> = release
            .images
            .iter()
            .map(|image| (image.target, image.id.clone()))
            .collect();
        assert_eq!(images, [ids[1].clone(), ids[0].clone()]);

        // An arm64 image around the x86-64 executable is refused.
        let arm64 = package::image_name("1.2.3", ARM64);
        let (other, _) = test_image("1.2.3", ARM64, &test_executable(MUSL));
        let line = scratch.write(&arm64, &other);
        let sums = sums
            .lines()
            .map(|listed| {
                if listed.ends_with(&arm64) {
                    line.clone()
                } else {
                    format!("{listed}\n")
                }
            })
            .collect::<String>();
        scratch.sums(&sums);
        assert!(
            scratch.error().starts_with(&format!(
                "{arm64} is not the image of azure-double 1.2.3 for {ARM64}: its last layer"
            )),
            "{}",
            scratch.error()
        );

        // An image without its static build, beside a local build, is refused.
        let local = Scratch::new("local-image");
        let (bytes, _) = test_image("1.2.3", MUSL, &test_executable(MUSL));
        let amd64 = package::image_name("1.2.3", MUSL);
        local.sums(&(local.build(GNU, b"n") + &local.write(&amd64, &bytes)));
        assert_eq!(
            local.error(),
            format!("{SUMS} lists {amd64}, but not the static build whose executable it holds.")
        );
    }

    #[test]
    fn reads_the_files_of_a_pre_release_build() {
        const VERSION: &str = "0.1.0-next.3";
        let scratch = Scratch::new("pre-release");
        let mut sums = String::new();
        for target in release::STATIC_TARGETS {
            let executable = test_executable(target);
            sums += &scratch.write(
                &package::installer_name(VERSION, target),
                &test_installer(VERSION, target, &executable, b"license", b"n"),
            );
            sums += &scratch.write(
                &package::archive_name(VERSION, target),
                &test_archive(VERSION, target, &executable, b"license", b"n"),
            );
            let (image, _) = test_image(VERSION, target, &executable);
            sums += &scratch.write(&package::image_name(VERSION, target), &image);
        }
        scratch.sums(&sums);
        let listing = read_listing(&scratch.0, VERSION).expect("the listing");
        let release = read_release(listing, VERSION.to_owned(), "x86_64").expect("the release");
        assert_eq!(
            names(&release),
            [
                "azure-double-0.1.0-next.3-x86_64-unknown-linux-musl-install.sh",
                "azure-double-0.1.0-next.3-x86_64-unknown-linux-musl.tar.gz",
                "azure-double-0.1.0-next.3-aarch64-unknown-linux-musl-install.sh",
                "azure-double-0.1.0-next.3-aarch64-unknown-linux-musl.tar.gz",
                "azure-double-0.1.0-next.3-linux-amd64.tar.gz",
                "azure-double-0.1.0-next.3-linux-arm64.tar.gz",
            ]
        );
        assert_eq!(release.images.len(), 2);
        assert_eq!(
            package::image_tag(VERSION),
            "localhost/azure-double:0.1.0-next.3"
        );

        // The files of the stable version aren't these.
        let error = read_listing(&scratch.0, "0.1.0")
            .err()
            .expect("another version's listing is refused")
            .to_string();
        assert!(
            error.contains("is not a file of the release of azure-double 0.1.0"),
            "{error}"
        );
    }

    #[test]
    fn reads_a_local_build_and_refuses_it_beside_another_linux_build() {
        let scratch = Scratch::new("local");
        let local = scratch.build(GNU, b"n");
        scratch.sums(&local);
        let release = scratch.read("x86_64");
        assert_eq!((release.target, release.files.len()), (GNU, 2));

        let musl_archive = package::archive_name("1.2.3", MUSL);
        let both = local.clone()
            + &scratch.write(
                &musl_archive,
                &test_archive("1.2.3", MUSL, &test_executable(MUSL), b"license", b"n"),
            );
        scratch.sums(&both);
        assert_eq!(
            scratch.error(),
            format!(
                "{SUMS} lists {musl_archive} but not {}.",
                package::installer_name("1.2.3", MUSL)
            )
        );

        scratch.sums(&(local + &scratch.build(MUSL, b"n")));
        assert_eq!(
            scratch.error(),
            format!(
                "{SUMS} lists installers for {GNU} and {MUSL}, not those of the static builds of \
                 azure-double 1.2.3 or one local build."
            )
        );
    }

    #[test]
    fn names_each_distribution_by_its_repository_and_tag() {
        assert_eq!(
            distribution_name("docker.io/library/ubuntu:22.04@sha256:00"),
            "ubuntu:22.04"
        );
        assert!(distributions().next().is_some());
        for image in distributions() {
            let (_, digest) = image.split_once("@sha256:").expect("a digest");
            assert!(
                digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()),
                "{image} is not pinned by digest"
            );
        }
    }

    #[test]
    fn refuses_a_file_that_is_unlisted_misnamed_changed_or_unlike_the_others() {
        let scratch = Scratch::new("refused");
        let linux = package::archive_name("1.2.3", MUSL);
        let arm64_archive = package::archive_name("1.2.3", ARM64);
        let base = scratch.build(MUSL, b"n");
        scratch.sums(&base);
        scratch.read("x86_64");

        scratch.write(
            &arm64_archive,
            &test_archive("1.2.3", ARM64, &test_executable(ARM64), b"license", b"n"),
        );
        assert_eq!(
            scratch.error(),
            format!(
                "{} holds {arm64_archive}, which {SUMS} does not list.",
                scratch.0.display()
            )
        );

        let unlisted = scratch.build(ARM64, b"n");
        let other_notices = scratch.build(ARM64, b"other");
        scratch.sums(&(base.clone() + &other_notices));
        assert_eq!(
            scratch.error(),
            format!(
                "{arm64_archive} ships another LICENSE or THIRD-PARTY-NOTICES.txt than {linux}."
            )
        );

        // An archive that changed after SHA256SUMS listed it is refused.
        scratch.build(ARM64, b"n");
        scratch.sums(&(base.clone() + &unlisted));
        scratch.read("x86_64");
        scratch.write(
            &arm64_archive,
            &test_archive(
                "1.2.3",
                ARM64,
                &test_executable(ARM64),
                b"license",
                b"other",
            ),
        );
        assert!(
            scratch
                .error()
                .starts_with(&format!("{arm64_archive} has SHA-256 ")),
            "a changed archive"
        );

        // An arm64 installer that installs other files than its archive's is refused, though
        // SHA256SUMS lists it.
        let arm64_installer = package::installer_name("1.2.3", ARM64);
        let arm64 = scratch.build(ARM64, b"n");
        let other = scratch.write(
            &arm64_installer,
            &test_installer(
                "1.2.3",
                ARM64,
                &test_executable(ARM64),
                b"license",
                b"other",
            ),
        );
        let archive_line = arm64.lines().nth(1).expect("the archive line").to_owned() + "\n";
        scratch.sums(&(base.clone() + &other + &archive_line));
        assert_eq!(
            scratch.error(),
            format!(
                "{arm64_installer} is not the installer that azure-double 1.2.3 for {ARM64} has \
                 for the files of {}.",
                package::archive_name("1.2.3", ARM64)
            )
        );
        fs::remove_file(scratch.0.join(&arm64_installer)).expect("the installer is removed");
        fs::remove_file(scratch.0.join(package::archive_name("1.2.3", ARM64)))
            .expect("the archive is removed");

        // An archive of another version, or of this version for the macOS target that releases no
        // longer ship, is refused.
        for old in [
            package::archive_name("1.2.2", ARM64),
            package::archive_name("1.2.3", "aarch64-apple-darwin"),
        ] {
            let old_line = scratch.write(&old, b"old");
            scratch.sums(&(base.clone() + &old_line));
            assert_eq!(
                scratch.error(),
                format!(
                    "{SUMS} lists {old}, which is not a file of the release of azure-double 1.2.3."
                )
            );
            fs::remove_file(scratch.0.join(&old)).expect("the archive is removed");
        }

        scratch.sums(&(base.lines().next().expect("a line").to_owned() + "\n"));
        fs::remove_file(scratch.0.join(&linux)).expect("the archive is removed");
        assert_eq!(scratch.error(), format!("{SUMS} does not list {linux}."));
    }

    /// Writes one checked static build of version 1.2.3 for `target` into `scratch`, with its
    /// image and its `SHA256SUMS`, as its job uploads it.
    fn checked_build(scratch: &Scratch, target: &str, notices: &[u8]) {
        let (image, _) = test_image("1.2.3", target, &test_executable(target));
        scratch.sums(
            &(scratch.build(target, notices)
                + &scratch.write(&package::image_name("1.2.3", target), &image)),
        );
    }

    fn merged(dirs: &[&Scratch]) -> Result<Merged, String> {
        let dirs: Vec<PathBuf> = dirs.iter().map(|dir| dir.0.clone()).collect();
        merge(&dirs, "1.2.3").map_err(|error| error.to_string())
    }

    #[test]
    fn merges_the_checked_files_of_each_static_build_into_one_release() {
        let (x86_64, arm64) = (Scratch::new("merge-x86-64"), Scratch::new("merge-arm64"));
        checked_build(&x86_64, MUSL, b"n");
        checked_build(&arm64, ARM64, b"n");
        // The arm64 directory first, as a caller may give them, and the release in package order.
        let (files, sums) = merged(&[&arm64, &x86_64]).expect("the merged release");
        let order: Vec<&str> = sums
            .lines()
            .map(|line| line.split_once("  ").expect("a sums line").1)
            .collect();
        assert_eq!(
            order,
            [
                "azure-double-1.2.3-x86_64-unknown-linux-musl-install.sh",
                "azure-double-1.2.3-x86_64-unknown-linux-musl.tar.gz",
                "azure-double-1.2.3-linux-amd64.tar.gz",
                "azure-double-1.2.3-aarch64-unknown-linux-musl-install.sh",
                "azure-double-1.2.3-aarch64-unknown-linux-musl.tar.gz",
                "azure-double-1.2.3-linux-arm64.tar.gz",
            ]
        );
        // Each file keeps the bytes and the checksum that its own directory's SHA256SUMS lists.
        let listed = [x86_64.0.join(SUMS), arm64.0.join(SUMS)]
            .iter()
            .map(|path| fs::read_to_string(path).expect("the sums"))
            .collect::<String>();
        for (name, bytes) in &files {
            let line = format!("{}  {name}", package::sha256_hex(bytes));
            assert!(listed.lines().any(|listed| listed == line), "{line}");
            assert!(sums.lines().any(|merged| merged == line), "{line}");
        }
        assert_eq!(files.len(), 6);
    }

    #[test]
    fn refuses_to_merge_changed_repeated_missing_or_unlike_builds_and_merges_one_without_its_image()
    {
        let (x86_64, arm64) = (Scratch::new("refuse-x86-64"), Scratch::new("refuse-arm64"));
        checked_build(&x86_64, MUSL, b"n");
        checked_build(&arm64, ARM64, b"n");

        // A file that changed after its job checked it.
        let archive = package::archive_name("1.2.3", ARM64);
        let original = fs::read(arm64.0.join(&archive)).expect("the archive");
        fs::write(arm64.0.join(&archive), b"changed").expect("the archive changes");
        let error = merged(&[&x86_64, &arm64]).expect_err("the change is refused");
        assert!(
            error.starts_with(&format!("{archive} has SHA-256 ")),
            "{error}"
        );
        fs::write(arm64.0.join(&archive), original).expect("the archive is restored");

        // The same build twice.
        assert_eq!(
            merged(&[&x86_64, &x86_64]).expect_err("the repeat is refused"),
            format!(
                "{} holds azure-double-1.2.3-x86_64-unknown-linux-musl-install.sh, which another \
                 directory holds too.",
                x86_64.0.display()
            )
        );

        // A directory that holds no build.
        let empty = Scratch::new("refuse-empty");
        empty.sums("");
        assert_eq!(
            merged(&[&x86_64, &empty]).expect_err("the missing build is refused"),
            format!(
                "{} must hold one static build, not none.",
                empty.0.display()
            )
        );

        // Both builds in one directory, beside a directory that holds none.
        let both = Scratch::new("refuse-both");
        both.sums(&(both.build(MUSL, b"n") + &both.build(ARM64, b"n")));
        assert_eq!(
            merged(&[&both, &empty]).expect_err("two builds in one directory are refused"),
            format!(
                "{} must hold one static build, not x86_64-unknown-linux-musl and \
                 aarch64-unknown-linux-musl.",
                both.0.display()
            )
        );

        // A build beside the image of the other one.
        let (image, _) = test_image("1.2.3", ARM64, &test_executable(ARM64));
        let mixed = Scratch::new("refuse-mixed");
        mixed.sums(
            &(mixed.build(MUSL, b"n") + &mixed.write(&package::image_name("1.2.3", ARM64), &image)),
        );
        assert_eq!(
            merged(&[&mixed, &arm64]).expect_err("another build's image is refused"),
            format!(
                "{} holds the x86_64-unknown-linux-musl build and \
                 azure-double-1.2.3-linux-arm64.tar.gz, which isn't one of its files.",
                mixed.0.display()
            )
        );

        // A SHA256SUMS that links to the checked one.
        let sums = Scratch::new("refuse-link-sums");
        fs::rename(arm64.0.join(SUMS), sums.0.join(SUMS)).expect("the sums move out");
        std::os::unix::fs::symlink(sums.0.join(SUMS), arm64.0.join(SUMS)).expect("the link");
        assert_eq!(
            merged(&[&x86_64, &arm64]).expect_err("the linked sums are refused"),
            format!("{} is not a regular file.", arm64.0.join(SUMS).display())
        );
        fs::remove_file(arm64.0.join(SUMS)).expect("the link goes");
        fs::rename(sums.0.join(SUMS), arm64.0.join(SUMS)).expect("the sums return");

        // An image that links to the checked image, outside the directory.
        let image = package::image_name("1.2.3", ARM64);
        let outside = Scratch::new("refuse-link-target");
        fs::rename(arm64.0.join(&image), outside.0.join("image")).expect("the image moves out");
        std::os::unix::fs::symlink(outside.0.join("image"), arm64.0.join(&image))
            .expect("the link");
        assert_eq!(
            merged(&[&x86_64, &arm64]).expect_err("the linked image is refused"),
            format!("{} is not a regular file.", arm64.0.join(&image).display())
        );
        fs::remove_file(arm64.0.join(&image)).expect("the link goes");
        fs::rename(outside.0.join("image"), arm64.0.join(&image)).expect("the image returns");
        merged(&[&x86_64, &arm64]).expect("the release with the image back");

        // A build without its image merges, as artifact-check reads one.
        fs::remove_file(arm64.0.join(&image)).expect("the image is removed");
        arm64.sums(&arm64.build(ARM64, b"n"));
        let (files, _) = merged(&[&x86_64, &arm64]).expect("the release without the arm64 image");
        assert!(files.iter().all(|(name, _)| *name != image));
        assert_eq!(files.len(), 5);

        // A build that ships other notices than the other one.
        checked_build(&arm64, ARM64, b"other notices");
        assert!(
            merged(&[&x86_64, &arm64])
                .expect_err("the other notices are refused")
                .ends_with(
                    "ships another LICENSE or THIRD-PARTY-NOTICES.txt than \
                            azure-double-1.2.3-x86_64-unknown-linux-musl.tar.gz."
                ),
        );
    }
}
