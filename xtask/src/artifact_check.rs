//! Installs a release in a clean Azure Linux 4 container and checks the installed CLI and the
//! listeners `azure-double start` runs. For the release's static Linux build, it also installs
//! the release in a clean container of each image in `xtask/ci/distribution-images`, and checks
//! that the CLI starts there.
//!
//! The containers run the pinned images unchanged, with no network, no source tree, no
//! compiler, and no container-engine socket. The checks add a `dev` account to the Azure Linux 4
//! container, as a first login on a new machine finds it, and run the installer and the CLI as
//! `dev`. In the other images, they run as root.

use std::collections::hash_map::{DefaultHasher, RandomState};
use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::hash::{BuildHasher, Hash, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

use crate::package::{self, PACKAGE, SUMS};
use crate::release;
use crate::workspace_root;

const USAGE: &str = "Usage: cargo xtask artifact-check [--dir <directory>] [--version <version>]";
/// The container engine the check runs.
const ENGINE: &str = "podman";
/// Azure Linux 4 core, tag `4-2026120601`, pinned by digest so every run starts from the same
/// files. `.github/workflows/ci.yml` pins the same image.
const IMAGE: &str = "mcr.microsoft.com/azurelinux/core@sha256:a240a9f782f535099cbf4d60d0e5876914c225d17d5953928cd0b32e826644d5";
const LABEL: &str = "org.azure.double.run";
const HOME: &str = "/home/dev";
/// The readiness keys, advertised hosts, and default ports of `azure-double start`.
const ENDPOINTS: [(&str, &str, u16); 5] = [
    ("portal", "127.0.0.1", 7400),
    ("resourceManager", "localhost", 7401),
    ("authority", "localhost", 7402),
    ("graph", "localhost", 7403),
    ("keyVault", "localhost", 7404),
];
const CHECKS: usize = 12;
/// Images of other Linux distributions, each pinned by digest, one per line. The release's static
/// build must run in each one. The CI workflow pulls them before it turns the network off.
const DISTRIBUTIONS: &str = include_str!("../ci/distribution-images");
/// A path that no Azure service API uses, so no provider route serves it.
const UNROUTED: &str = "azure-double-artifact-check/unrouted";

type Check = Result<(), String>;

/// Checks the release in `--dir`, or in `target/package` by default. The files and the installed
/// CLI must have the version after `--version`, or the version of the `azure-double` package by
/// default. A release passes the version it built, since its manifest may already name the next
/// development version when the check runs again.
///
/// # Errors
///
/// Returns an error when the arguments are invalid, Podman isn't on `PATH`, the files don't
/// match `SHA256SUMS` or aren't this version's release, the container can't start, any check
/// fails, or cleanup fails.
pub fn run(args: impl IntoIterator<Item = OsString>) -> Result<(), Box<dyn Error>> {
    let Arguments { dir, version } = parse(args)?;
    let engine = ENGINE;
    if !Command::new(engine)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .is_ok_and(|output| output.status.success())
    {
        return Err("artifact-check needs Podman on PATH".into());
    }
    let metadata = package::metadata()?;
    let dir = dir.unwrap_or_else(|| package::default_out_dir(&metadata));
    let version = version.unwrap_or_else(|| metadata.version.clone());
    let release = read_release(&dir, version)?;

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
    };
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "run {id}")?;
    writeln!(stdout, "engine {engine}")?;
    writeln!(stdout, "image {IMAGE}")?;
    for (name, _, hash) in &release.files {
        writeln!(stdout, "sha256 {hash}  {name}")?;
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
            if !release::is_version(&version) {
                return Err(format!(
                    "--version must be a version such as 1.2.3, not {version:?}. {USAGE}"
                ));
            }
            parsed.version = Some(version);
        } else {
            return Err(USAGE.into());
        }
    }
    Ok(parsed)
}

/// Each file that `SHA256SUMS` lists, with its SHA-256.
type Listed = Vec<(String, String)>;

/// Reads `SHA256SUMS` in `dir`, and returns its text and each file it lists with its checksum.
/// Fails when a line isn't a checksum and a file name, a file isn't one of a release of
/// `version`, a file is listed twice, or `dir` holds a file that isn't listed.
fn read_sums(dir: &Path, version: &str) -> Result<(String, Listed), Box<dyn Error>> {
    let sums = fs::read_to_string(dir.join(SUMS))
        .map_err(|error| format!("could not read {}: {error}", dir.join(SUMS).display()))?;
    let known: Vec<String> = package::LINUX_TARGETS
        .iter()
        .map(|target| package::installer_name(version, target))
        .chain(
            release::BUILD_TARGETS
                .iter()
                .map(|target| package::archive_name(version, target)),
        )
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
/// container starts. `SHA256SUMS` lists every file in `dir`: the installer and the archive of one
/// of [`package::LINUX_TARGETS`], and any archive of `version` for another release target. Each
/// listed file has its listed checksum, and each archive holds the files of its target, with the
/// same license and notices as the Linux archive.
fn read_release(dir: &Path, version: String) -> Result<Release, Box<dyn Error>> {
    let (sums, listed) = read_sums(dir, &version)?;
    let is_listed = |name: &str| listed.iter().any(|(listed, _)| listed == name);
    let linux: Vec<&'static str> = package::LINUX_TARGETS
        .iter()
        .copied()
        .filter(|target| is_listed(&package::installer_name(&version, target)))
        .collect();
    let [target] = linux[..] else {
        return Err(format!(
            "{SUMS} lists {} installers, not the installer of {PACKAGE} {version} for one of {}.",
            linux.len(),
            package::LINUX_TARGETS.join(" or ")
        )
        .into());
    };
    let linux_archive = package::archive_name(&version, target);
    for other in package::LINUX_TARGETS {
        let name = package::archive_name(&version, other);
        if other != target && is_listed(&name) {
            return Err(format!(
                "{SUMS} lists {name} beside the installer for {target}. A release holds one \
                 Linux build."
            )
            .into());
        }
    }
    let mut wanted = vec![
        (package::installer_name(&version, target), None),
        (linux_archive.clone(), Some(target)),
    ];
    wanted.extend(
        release::TARGETS
            .iter()
            .filter(|other| !package::has_installer(other))
            .map(|other| (package::archive_name(&version, other), Some(*other))),
    );
    let mut files = Vec::new();
    let mut docs: Option<package::Docs> = None;
    for (name, archive_target) in wanted {
        let Some((_, listed_hash)) = listed.iter().find(|(listed, _)| *listed == name) else {
            if archive_target.is_none_or(|archive_target| archive_target == target) {
                return Err(format!("{SUMS} does not list {name}.").into());
            }
            continue;
        };
        let path = dir.join(&name);
        let bytes = fs::read(&path)
            .map_err(|error| format!("could not read {}: {error}", path.display()))?;
        let hash = package::sha256_hex(&bytes);
        if hash != *listed_hash {
            return Err(format!("{name} has SHA-256 {hash}, which {SUMS} does not list").into());
        }
        if let Some(archive_target) = archive_target {
            let shipped = package::check_archive(&name, &bytes, &version, archive_target)?;
            match &docs {
                None => docs = Some(shipped),
                Some(first)
                    if first.license == shipped.license && first.notices == shipped.notices => {}
                Some(_) => {
                    return Err(format!(
                        "{name} ships another LICENSE or THIRD-PARTY-NOTICES.txt than \
                         {linux_archive}."
                    )
                    .into());
                }
            }
        }
        files.push((name, bytes, hash));
    }
    Ok(Release {
        version,
        target,
        files,
        sums,
    })
}

/// A stable hash of the workspace path followed by a fresh random value.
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
    /// The Linux target of the installer and its archive.
    target: &'static str,
    files: Vec<(String, Vec<u8>, String)>,
    sums: String,
}

impl Release {
    fn installer(&self) -> &str {
        &self.files[0].0
    }
}

/// The containers one check creates, recorded in its manifest before each is created.
struct Run {
    engine: &'static str,
    id: String,
    manifest: PathBuf,
    containers: Vec<String>,
}

impl Run {
    fn engine(&self, args: &[&str]) -> Result<Output, String> {
        Command::new(self.engine)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("could not start {}: {error}", self.engine))
    }

    fn engine_ok(&self, args: &[&str]) -> Result<Output, String> {
        let output = self.engine(args)?;
        if output.status.success() {
            Ok(output)
        } else {
            Err(format!(
                "{} {} failed: {}",
                self.engine,
                args.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            ))
        }
    }

    fn record(&mut self, container: &str) -> Result<(), Box<dyn Error>> {
        self.containers.push(container.to_owned());
        let resources: Vec<Value> = self
            .containers
            .iter()
            .map(|name| json!({ "kind": "container", "name": name }))
            .collect();
        let manifest = json!({ "run": self.id, "runtime": self.engine, "resources": resources });
        if let Some(dir) = self.manifest.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(&self.manifest, serde_json::to_vec_pretty(&manifest)?)?;
        Ok(())
    }

    /// Removes exactly the recorded containers. The base image stays, since other runs share it.
    fn cleanup(&self) -> Result<(), String> {
        let mut errors = Vec::new();
        for name in &self.containers {
            let remove = self.engine(&["rm", "--force", name])?;
            let stderr = String::from_utf8_lossy(&remove.stderr);
            if !remove.status.success() && !stderr.to_lowercase().contains("no such") {
                errors.push(format!(
                    "could not remove container {name}: {}",
                    stderr.trim()
                ));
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

/// Pulls `image` by digest when the engine doesn't have it. A run never removes an image, since
/// other runs share it.
fn pull(run: &Run, image: &str) -> Result<(), String> {
    if !run.engine(&["image", "inspect", image])?.status.success() {
        run.engine_ok(&["pull", image])?;
    }
    Ok(())
}

/// Starts the container and runs each check. Returns the number of checks that failed and the
/// number that ran.
fn check(run: &mut Run, release: &Release) -> Result<(usize, usize), Box<dyn Error>> {
    pull(run, IMAGE)?;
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
        IMAGE,
        "sleep",
        "infinity",
    ])?;
    let target = Target {
        engine: run.engine,
        container: &container,
    };
    target.add_dev()?;

    let checks: [(&str, &dyn Fn() -> Check); CHECKS] = [
        ("environment", &|| target.environment()),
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

    fn environment(&self) -> Check {
        let user = self.login("id -un", &[])?;
        expect(
            text(&user.stdout) == "dev\n",
            "the account is not dev",
            &user,
        )?;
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
            "curl -sS --max-time 5 -w '\\n%{http_code}\\n%{content_type}' \"$1\"",
            &[url],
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

    /// Checks that each port listens on 127.0.0.1 only, from the kernel's socket tables.
    fn loopback_only(&self, ports: &[u16]) -> Check {
        let sockets = self.login("cat /proc/net/tcp /proc/net/tcp6", &[])?;
        for port in ports {
            let listening: Vec<String> = text(&sockets.stdout)
                .lines()
                .filter_map(|line| {
                    let fields: Vec<&str> = line.split_whitespace().collect();
                    let (address, local) = fields.get(1)?.split_once(':')?;
                    (fields.get(3) == Some(&"0A")
                        && u16::from_str_radix(local, 16).ok() == Some(*port))
                    .then(|| address.to_owned())
                })
                .collect();
            if listening.is_empty() || listening.iter().any(|address| address != "0100007F") {
                return Err(format!(
                    "port {port} listens on {listening:?}, not 127.0.0.1 only"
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
            let mut ports = Vec::new();
            for (key, host, port) in ENDPOINTS {
                let expected = format!("http://{host}:{port}/");
                if ready["endpoints"][key] != expected.as_str() {
                    return Err(format!(
                        "readiness line {ready} does not report {key} at {expected}"
                    ));
                }
                ports.push(port);
            }
            let (_, host, port) = ENDPOINTS[0];
            let portal = format!("http://{host}:{port}/");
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
            for (key, host, port) in &ENDPOINTS[1..] {
                let url = format!("http://{host}:{port}/{UNROUTED}?probe=1");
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

    /// Starts the container from `image` with no network, installs the release as root, and
    /// checks that `azure-double` prints its version and starts.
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
    use crate::package::{test_archive, test_executable};

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    /// A new temporary directory, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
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

        fn error(&self) -> String {
            read_release(&self.0, "1.2.3".to_owned())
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

    fn archive(target: &str, notices: &[u8]) -> Vec<u8> {
        test_archive(
            "1.2.3",
            target,
            &test_executable(target),
            b"license",
            notices,
        )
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
    }

    #[test]
    fn rejects_a_version_that_is_not_one() {
        assert_eq!(
            parse(args(&["--version", "v0.2.0"])),
            Err(format!(
                "--version must be a version such as 1.2.3, not \"v0.2.0\". {USAGE}"
            ))
        );
        assert_eq!(parse(args(&["--version"])), Err(USAGE.to_owned()));
        assert_eq!(
            parse(args(&["--version", "0.2.0", "--version", "0.2.1"])),
            Err(USAGE.to_owned())
        );
    }

    #[test]
    fn reads_every_archive_that_sha256sums_lists() {
        let scratch = Scratch::new("every");
        let mut sums = scratch.write(
            "azure-double-1.2.3-x86_64-unknown-linux-musl-install.sh",
            b"#!/bin/sh\n",
        );
        for target in release::TARGETS {
            sums += &scratch.write(
                &package::archive_name("1.2.3", target),
                &archive(target, b"n"),
            );
        }
        fs::write(scratch.0.join(SUMS), &sums).expect("the sums are written");

        let release = read_release(&scratch.0, "1.2.3".to_owned()).expect("the release");

        let names: Vec<&str> = release
            .files
            .iter()
            .map(|(name, ..)| name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "azure-double-1.2.3-x86_64-unknown-linux-musl-install.sh",
                "azure-double-1.2.3-x86_64-unknown-linux-musl.tar.gz",
                "azure-double-1.2.3-aarch64-apple-darwin.tar.gz",
            ]
        );
        assert_eq!(release.installer(), names[0]);
        assert_eq!(release.target, "x86_64-unknown-linux-musl");
        assert_eq!(release.sums, sums);
    }

    #[test]
    fn reads_a_local_build_and_refuses_two_linux_builds() {
        let scratch = Scratch::new("local");
        let (gnu, musl) = ("x86_64-unknown-linux-gnu", "x86_64-unknown-linux-musl");
        let local = scratch.write(&package::installer_name("1.2.3", gnu), b"#!/bin/sh\n")
            + &scratch.write(&package::archive_name("1.2.3", gnu), &archive(gnu, b"n"));
        fs::write(scratch.0.join(SUMS), &local).expect("the sums are written");
        let release = read_release(&scratch.0, "1.2.3".to_owned()).expect("the local build");
        assert_eq!(release.target, gnu);
        assert_eq!(release.files.len(), 2);

        let musl_archive = package::archive_name("1.2.3", musl);
        let both = local.clone() + &scratch.write(&musl_archive, &archive(musl, b"n"));
        fs::write(scratch.0.join(SUMS), &both).expect("the sums are written");
        assert_eq!(
            scratch.error(),
            format!(
                "{SUMS} lists {musl_archive} beside the installer for {gnu}. A release holds one \
                 Linux build."
            )
        );

        let two = both + &scratch.write(&package::installer_name("1.2.3", musl), b"#!/bin/sh\n");
        fs::write(scratch.0.join(SUMS), two).expect("the sums are written");
        assert_eq!(
            scratch.error(),
            format!(
                "{SUMS} lists 2 installers, not the installer of azure-double 1.2.3 for one of \
                 x86_64-unknown-linux-musl or x86_64-unknown-linux-gnu."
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
        let target = "x86_64-unknown-linux-musl";
        let installer = "azure-double-1.2.3-x86_64-unknown-linux-musl-install.sh";
        let linux = package::archive_name("1.2.3", target);
        let mac = package::archive_name("1.2.3", "aarch64-apple-darwin");
        let base = scratch.write(installer, b"#!/bin/sh\n")
            + &scratch.write(&linux, &archive(target, b"n"));
        fs::write(scratch.0.join(SUMS), &base).expect("the sums are written");
        read_release(&scratch.0, "1.2.3".to_owned()).expect("the Linux release alone");

        let unlisted = scratch.write(&mac, &archive("aarch64-apple-darwin", b"n"));
        assert_eq!(
            scratch.error(),
            format!(
                "{} holds {mac}, which {SUMS} does not list.",
                scratch.0.display()
            )
        );

        let other_notices = scratch.write(&mac, &archive("aarch64-apple-darwin", b"other"));
        fs::write(scratch.0.join(SUMS), base.clone() + &other_notices).expect("the sums");
        assert_eq!(
            scratch.error(),
            format!("{mac} ships another LICENSE or THIRD-PARTY-NOTICES.txt than {linux}.")
        );

        fs::write(scratch.0.join(SUMS), base.clone() + &unlisted).expect("the sums");
        assert!(
            scratch.error().starts_with(&format!("{mac} has SHA-256 ")),
            "a changed archive"
        );

        fs::remove_file(scratch.0.join(&mac)).expect("the archive is removed");
        let old = package::archive_name("1.2.2", "aarch64-apple-darwin");
        let old_line = scratch.write(&old, b"old");
        fs::write(scratch.0.join(SUMS), base.clone() + &old_line).expect("the sums");
        assert_eq!(
            scratch.error(),
            format!(
                "{SUMS} lists {old}, which is not a file of the release of azure-double 1.2.3."
            )
        );
        fs::remove_file(scratch.0.join(&old)).expect("the archive is removed");

        fs::write(
            scratch.0.join(SUMS),
            base.lines().next().expect("a line").to_owned() + "\n",
        )
        .expect("the sums");
        fs::remove_file(scratch.0.join(&linux)).expect("the archive is removed");
        assert_eq!(scratch.error(), format!("{SUMS} does not list {linux}."));
    }
}
