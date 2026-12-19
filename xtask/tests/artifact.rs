//! Builds a release with `cargo xtask package` and checks it with `cargo xtask artifact-check`,
//! as a maintainer runs them.
//!
//! The tests need an x86-64 Linux host with `tar` and `sha256sum`. The tests that build the
//! release's static executable also need musl's C compiler and Rust's
//! `x86_64-unknown-linux-musl` target, which `bash xtask/ci/prepare.sh musl` installs. The tests
//! that run `artifact-check` or a container also need Podman on `PATH`, and fail without it.
//! `included_archives_and_another_version_with_podman` also needs a working tree that matches
//! `HEAD`, because `--built-from` refuses local changes.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::{self, Command, Output};

const XTASK: &str = env!("CARGO_BIN_EXE_xtask");
/// The release's Linux target, whose executable links musl statically.
const RELEASE: &str = "x86_64-unknown-linux-musl";
/// The target that `cargo xtask package` builds by default, against the build machine's C library.
const LOCAL: &str = "x86_64-unknown-linux-gnu";
/// The release target whose archive the tests build with `tar`, as if another machine built it.
const FOREIGN: &str = "aarch64-apple-darwin";
const LABEL: &str = "org.azure.double.run";
/// The checks in the pinned Azure Linux 4 image, which run for every Linux build.
const CHECKS: [&str; 12] = [
    "environment",
    "archive",
    "install-refused",
    "install",
    "install-damaged",
    "install-root",
    "version",
    "help",
    "unknown-command",
    "headless",
    "portal",
    "start",
];

/// The other distributions' images that `artifact-check` runs the release's static build in.
fn distributions() -> Vec<String> {
    fs::read_to_string(workspace().join("xtask/ci/distribution-images"))
        .expect("the distribution images are listed")
        .lines()
        .map(str::to_owned)
        .collect()
}

/// The name of each distribution's check, such as `ubuntu:22.04`.
fn distribution_checks() -> Vec<String> {
    distributions()
        .iter()
        .map(|image| {
            let reference = image.split_once('@').expect("a digest").0;
            reference
                .rsplit_once('/')
                .expect("a repository")
                .1
                .to_owned()
        })
        .collect()
}

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the workspace contains xtask")
        .to_path_buf()
}

/// A directory owned by one test in one test process. Dropping it removes only that directory.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let path = workspace()
            .join("target/xtask-artifact-tests")
            .join(format!("{}-{name}", process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("the scratch directory is created");
        Self(path)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn utf8(path: &Path) -> &str {
    path.to_str().expect("a UTF-8 path")
}

/// The target directory of the nested release builds. A separate directory keeps them off the
/// test run's own lock.
fn build_dir() -> PathBuf {
    workspace().join("target/xtask-artifact-build")
}

fn xtask(args: &[&str]) -> Output {
    xtask_with_cargo(args, None)
}

/// Runs xtask with `CARGO` set to `cargo`, when given, in place of the Cargo that runs the test.
fn xtask_with_cargo(args: &[&str], cargo: Option<&Path>) -> Output {
    let mut command = Command::new(XTASK);
    command
        .args(args)
        .env("CARGO_TARGET_DIR", build_dir())
        .current_dir(workspace());
    if let Some(cargo) = cargo {
        command.env("CARGO", cargo);
    }
    command.output().expect("xtask starts")
}

fn run(program: &str, args: &[&str], dir: &Path) -> Output {
    Command::new(program)
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap_or_else(|error| panic!("could not start {program}; put it on PATH: {error}"))
}

fn succeeded(output: &Output, what: &str) -> String {
    assert!(
        output.status.success(),
        "{what} failed with {}:\n{}{}",
        output.status,
        text(&output.stdout),
        text(&output.stderr)
    );
    text(&output.stdout)
}

/// The files a release writes, by name.
struct Release {
    dir: PathBuf,
    version: String,
    target: &'static str,
}

impl Release {
    fn stem(&self) -> String {
        format!("azure-double-{}-{}", self.version, self.target)
    }

    fn installer(&self) -> String {
        format!("{}-install.sh", self.stem())
    }

    fn archive(&self) -> String {
        format!("{}.tar.gz", self.stem())
    }
}

/// Runs `cargo xtask package --out-dir <out>` for the default target, [`LOCAL`], and reads the
/// version from the files it wrote.
fn package(out: &Path) -> Release {
    package_for(out, LOCAL)
}

/// Runs `cargo xtask package --out-dir <out>`, with `--target <target>` unless it is the default,
/// and reads the version from the files it wrote.
fn package_for(out: &Path, target: &'static str) -> Release {
    let mut args = vec!["package", "--out-dir", utf8(out)];
    if target != LOCAL {
        args.extend(["--target", target]);
    }
    let stdout = succeeded(&xtask(&args), "package");
    assert_eq!(
        stdout.lines().last(),
        Some(utf8(out)),
        "package reports its output directory last"
    );
    let version = fs::read_dir(out)
        .expect("the output directory exists")
        .filter_map(|entry| entry.expect("an entry").file_name().into_string().ok())
        .find_map(|name| {
            name.strip_prefix("azure-double-")?
                .strip_suffix(&format!("-{target}.tar.gz"))
                .map(str::to_owned)
        })
        .expect("package wrote an archive");
    Release {
        dir: out.to_path_buf(),
        version,
        target,
    }
}

fn names(dir: &Path) -> BTreeSet<String> {
    fs::read_dir(dir)
        .expect("the directory exists")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

fn lf(path: &Path) -> String {
    fs::read_to_string(path)
        .expect("the file is UTF-8")
        .replace("\r\n", "\n")
}

#[test]
fn archive_contents() {
    let scratch = Scratch::new("contents");
    let release = package(&scratch.path("out"));
    let (installer, archive, stem) = (release.installer(), release.archive(), release.stem());
    assert_eq!(
        names(&release.dir),
        BTreeSet::from([installer.clone(), archive.clone(), "SHA256SUMS".to_owned()])
    );

    let check = run(
        "sha256sum",
        &["--check", "--strict", "SHA256SUMS"],
        &release.dir,
    );
    assert_eq!(
        succeeded(&check, "sha256sum --check"),
        format!("{installer}: OK\n{archive}: OK\n")
    );

    let listing = succeeded(&run("tar", &["-tvzf", &archive], &release.dir), "tar -tvzf");
    let entries: Vec<(&str, &str, &str)> = listing
        .lines()
        .map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            (fields[0], fields[1], *fields.last().expect("a name"))
        })
        .collect();
    let doc = format!("{stem}/share/doc/azure-double");
    assert_eq!(
        entries,
        [
            ("drwxr-xr-x", "root/root", format!("{stem}/").as_str()),
            ("drwxr-xr-x", "root/root", format!("{stem}/bin/").as_str()),
            ("drwxr-xr-x", "root/root", format!("{stem}/share/").as_str()),
            (
                "drwxr-xr-x",
                "root/root",
                format!("{stem}/share/doc/").as_str()
            ),
            ("drwxr-xr-x", "root/root", format!("{doc}/").as_str()),
            (
                "-rwxr-xr-x",
                "root/root",
                format!("{stem}/bin/azure-double").as_str()
            ),
            ("-rw-r--r--", "root/root", format!("{doc}/LICENSE").as_str()),
            (
                "-rw-r--r--",
                "root/root",
                format!("{doc}/THIRD-PARTY-NOTICES.txt").as_str()
            ),
        ]
    );

    // The archive unpacks into a prefix, as the install section of docs/cli.md shows.
    let prefix = scratch.path("prefix");
    fs::create_dir(&prefix).expect("the prefix is created");
    succeeded(
        &run(
            "tar",
            &[
                "-xzf",
                utf8(&release.dir.join(&archive)),
                "-C",
                utf8(&prefix),
                "--strip-components=1",
            ],
            &scratch.0,
        ),
        "tar -xzf",
    );
    let version = run(
        utf8(&prefix.join("bin/azure-double")),
        &["--version"],
        &prefix,
    );
    assert_eq!(
        succeeded(&version, "azure-double --version"),
        format!("azure-double {}\n", release.version)
    );
    let docs = prefix.join("share/doc/azure-double");
    let license = fs::read(docs.join("LICENSE")).expect("the license is unpacked");
    assert!(
        !license.contains(&b'\r'),
        "LICENSE ships with CR line endings"
    );
    assert_eq!(text(&license), lf(&workspace().join("LICENSE.TXT")));
    assert_eq!(
        lf(&docs.join("THIRD-PARTY-NOTICES.txt")),
        lf(&workspace().join("THIRD-PARTY-NOTICES.txt")),
        "the archive ships the committed notices"
    );

    let again = package(&scratch.path("again"));
    for name in [installer, archive, "SHA256SUMS".to_owned()] {
        assert!(
            fs::read(release.dir.join(&name)).expect("the first build")
                == fs::read(again.dir.join(&name)).expect("the second build"),
            "two packages of the same build differ in {name}"
        );
    }
}

#[test]
fn checksum_mismatch_stops_the_check_before_any_container() {
    let scratch = Scratch::new("mismatch");
    let release = package(&scratch.path("out"));
    let installer = release.dir.join(release.installer());
    let mut bytes = fs::read(&installer).expect("the installer");
    bytes.extend_from_slice(b"# changed after packaging\n");
    fs::write(&installer, bytes).expect("the installer is rewritten");

    let result = xtask(&["artifact-check", "--dir", utf8(&release.dir)]);
    assert_eq!(result.status.code(), Some(1), "{}", text(&result.stderr));
    assert!(
        text(&result.stderr).contains(&format!("{} has SHA-256", release.installer())),
        "{}",
        text(&result.stderr)
    );
    assert!(
        !text(&result.stdout).contains("run "),
        "the check started a run: {}",
        text(&result.stdout)
    );
}

#[test]
fn engine_option_is_rejected() {
    let result = xtask(&["artifact-check", "--engine", "docker"]);
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.is_empty(), "{}", text(&result.stdout));
    assert!(
        text(&result.stderr).contains("Usage: cargo xtask artifact-check [--dir <directory>]"),
        "{}",
        text(&result.stderr)
    );
}

fn assert_podman() {
    let present = Command::new("podman")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    assert!(present, "the artifact check needs Podman on PATH");
}

/// Asserts that `artifact-check` ran exactly the checks in `passed`, in order, that each passed,
/// and that the run left no container.
fn assert_checks_passed(result: &Output, scratch: &Scratch, passed: &[String]) -> String {
    let stdout = text(&result.stdout);
    // The output is the evidence of the run, so the test shows it.
    let _ = writeln!(io::stderr(), "artifact-check:\n{stdout}");
    assert!(result.status.success(), "{stdout}{}", text(&result.stderr));
    let lines: Vec<&str> = stdout.lines().collect();
    let checks: Vec<&str> = lines
        .iter()
        .filter_map(|line| line.strip_prefix("ok "))
        .collect();
    assert_eq!(checks, passed);
    let id = lines
        .iter()
        .find_map(|line| line.strip_prefix("run "))
        .expect("the check reports its run");
    let left = succeeded(
        &run(
            "podman",
            &[
                "ps",
                "--all",
                "--quiet",
                "--filter",
                &format!("label={LABEL}={id}"),
            ],
            &scratch.0,
        ),
        "ps",
    );
    assert!(left.trim().is_empty(), "the check left containers: {left}");
    stdout
}

/// Writes the archive that `cargo xtask package --target aarch64-apple-darwin` would write, with
/// GNU `tar`: the Linux archive's files, with a stand-in arm64 Mach-O header as the executable.
fn foreign_archive(release: &Release, scratch: &Scratch, dir: &Path) -> String {
    let unpack = scratch.path("unpack");
    fs::create_dir(&unpack).expect("the unpack directory is created");
    let archive = utf8(&release.dir.join(release.archive())).to_owned();
    succeeded(&run("tar", &["-xzf", &archive], &unpack), "tar -xzf");
    let stem = format!("azure-double-{}-{FOREIGN}", release.version);
    fs::rename(unpack.join(release.stem()), unpack.join(&stem)).expect("the folder is renamed");
    let mut executable = vec![0_u8; 64];
    executable[..4].copy_from_slice(&0xfeed_facf_u32.to_le_bytes());
    executable[4..8].copy_from_slice(&0x0100_000c_u32.to_le_bytes());
    fs::write(unpack.join(&stem).join("bin/azure-double"), executable)
        .expect("the executable is written");
    let doc = format!("{stem}/share/doc/azure-double");
    let directories = [
        format!("{stem}/"),
        format!("{stem}/bin/"),
        format!("{stem}/share/"),
        format!("{stem}/share/doc/"),
        format!("{doc}/"),
    ];
    let files = [
        (format!("{stem}/bin/azure-double"), "755"),
        (format!("{doc}/LICENSE"), "644"),
        (format!("{doc}/THIRD-PARTY-NOTICES.txt"), "644"),
    ];
    for (path, mode) in directories
        .iter()
        .map(|path| (path, "755"))
        .chain(files.iter().map(|(path, mode)| (path, *mode)))
    {
        succeeded(&run("chmod", &[mode, path], &unpack), "chmod");
    }
    let name = format!("{stem}.tar.gz");
    let mut args = vec![
        "--format=ustar".to_owned(),
        "--owner=0".to_owned(),
        "--group=0".to_owned(),
        "--numeric-owner".to_owned(),
        "--mtime=@0".to_owned(),
        "--no-recursion".to_owned(),
        "-czf".to_owned(),
        utf8(&dir.join(&name)).to_owned(),
    ];
    args.extend(directories);
    args.extend(files.into_iter().map(|(path, _)| path));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    succeeded(&run("tar", &args, &unpack), "tar -czf");
    name
}

/// Writes a stand-in for Cargo that reports the version after `version` as the manifest's, as
/// after a release, and runs the Cargo that runs the test for everything else. Returns its path
/// and the next version.
fn next_version_cargo(scratch: &Scratch, version: &str) -> (PathBuf, String) {
    let (major_minor, patch) = version
        .rsplit_once('.')
        .expect("the version has a patch number");
    let next = format!(
        "{major_minor}.{}",
        patch.parse::<u32>().expect("a patch number") + 1
    );
    let real = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let cargo = scratch.path("cargo");
    fs::write(
        &cargo,
        format!(
            "#!/bin/sh\n\
             if [ \"$1\" = metadata ]; then\n\
             \x20 '{real}' \"$@\" | sed 's/\"name\":\"azure-double\",\"version\":\"{version}\"/\"name\":\"azure-double\",\"version\":\"{next}\"/'\n\
             else\n\
             \x20 exec '{real}' \"$@\"\n\
             fi\n"
        ),
    )
    .expect("the stand-in for Cargo is written");
    succeeded(&run("chmod", &["755", utf8(&cargo)], &scratch.0), "chmod");
    (cargo, next)
}

/// A release built elsewhere joins the Linux release through `--include`, and `artifact-check
/// --version` checks it after the manifest has moved to the next version.
#[test]
fn included_archives_and_another_version_with_podman() {
    assert_podman();
    let scratch = Scratch::new("included");
    let release = package_for(&scratch.path("linux"), RELEASE);
    let foreign = scratch.path("foreign");
    fs::create_dir(&foreign).expect("the foreign directory is created");
    let name = foreign_archive(&release, &scratch, &foreign);
    let head = succeeded(
        &run("git", &["rev-parse", "HEAD"], &workspace()),
        "git rev-parse",
    );

    let out = scratch.path("out");
    let packaged = xtask(&[
        "package",
        "--target",
        RELEASE,
        "--out-dir",
        utf8(&out),
        "--include",
        utf8(&foreign),
        "--built-from",
        head.trim(),
    ]);
    succeeded(&packaged, "package --include");
    assert_eq!(
        names(&out),
        BTreeSet::from([
            release.installer(),
            release.archive(),
            name.clone(),
            "SHA256SUMS".to_owned()
        ])
    );
    assert!(
        fs::read(out.join(&name)).expect("the included archive")
            == fs::read(foreign.join(&name)).expect("the foreign archive"),
        "package changed the included archive"
    );
    assert_eq!(
        succeeded(
            &run("sha256sum", &["--check", "--strict", "SHA256SUMS"], &out),
            "sha256sum --check"
        ),
        format!(
            "{}: OK\n{}: OK\n{name}: OK\n",
            release.installer(),
            release.archive()
        )
    );

    let (cargo, next) = next_version_cargo(&scratch, &release.version);

    let manifest_version = xtask_with_cargo(&["artifact-check", "--dir", utf8(&out)], Some(&cargo));
    assert_eq!(
        manifest_version.status.code(),
        Some(1),
        "{}",
        text(&manifest_version.stdout)
    );
    assert!(
        text(&manifest_version.stderr).contains(&format!(
            "SHA256SUMS lists {}, which is not a file of the release of azure-double {next}.",
            release.installer()
        )),
        "{}",
        text(&manifest_version.stderr)
    );

    let result = xtask_with_cargo(
        &[
            "artifact-check",
            "--dir",
            utf8(&out),
            "--version",
            &release.version,
        ],
        Some(&cargo),
    );
    let stdout = assert_checks_passed(&result, &scratch, &release_checks());
    for file in [release.installer(), release.archive(), name] {
        assert!(
            stdout
                .lines()
                .any(|line| line.starts_with("sha256 ") && line.ends_with(&format!("  {file}"))),
            "the check reads no {file}: {stdout}"
        );
    }
}

/// The checks that `artifact-check` runs on the release's static build: those in Azure Linux 4,
/// then one in each other distribution.
fn release_checks() -> Vec<String> {
    CHECKS
        .iter()
        .map(|check| (*check).to_owned())
        .chain(distribution_checks())
        .collect()
}

#[test]
fn artifact_check_with_podman() {
    assert_podman();
    let scratch = Scratch::new("runtime");
    let release = package_for(&scratch.path("out"), RELEASE);
    let result = xtask(&["artifact-check", "--dir", utf8(&release.dir)]);
    let stdout = assert_checks_passed(&result, &scratch, &release_checks());
    let lines: Vec<&str> = stdout.lines().collect();
    assert!(lines.contains(&"engine podman"), "{stdout}");
    assert!(
        lines.iter().any(|line| line
            .strip_prefix("cold-start-ms ")
            .is_some_and(|ms| ms.parse::<u64>().is_ok())),
        "the check reports no cold-start time"
    );
}

/// `cargo xtask package --target x86_64-unknown-linux-musl` writes the installer, the archive,
/// and `SHA256SUMS` for that target. `readelf` finds no interpreter and no needed library in the
/// archived executable, and the installer, run as this account, installs an executable that runs
/// and the notices with musl's copyright. The test must not run as root, which installs into
/// `/usr/local`.
#[test]
fn static_build_with_musl() {
    let scratch = Scratch::new("static");
    let out = scratch.path("out");
    let stdout = succeeded(
        &xtask(&["package", "--target", RELEASE, "--out-dir", utf8(&out)]),
        "package --target x86_64-unknown-linux-musl",
    );
    assert_eq!(stdout.lines().last(), Some(utf8(&out)));
    let archive = names(&out)
        .into_iter()
        .find(|name| name.ends_with(&format!("-{RELEASE}.tar.gz")))
        .expect("package wrote the archive");
    let stem = archive
        .strip_suffix(".tar.gz")
        .expect("an archive")
        .to_owned();
    let version = stem
        .strip_prefix("azure-double-")
        .and_then(|rest| rest.strip_suffix(&format!("-{RELEASE}")))
        .expect("the archive names the version")
        .to_owned();
    let installer = format!("{stem}-install.sh");
    assert_eq!(
        names(&out),
        BTreeSet::from([installer.clone(), archive.clone(), "SHA256SUMS".to_owned()])
    );
    assert_eq!(
        succeeded(
            &run("sha256sum", &["--check", "--strict", "SHA256SUMS"], &out),
            "sha256sum --check"
        ),
        format!("{installer}: OK\n{archive}: OK\n")
    );
    succeeded(
        &run("tar", &["-xzf", utf8(&out.join(&archive))], &scratch.0),
        "tar -xzf",
    );
    // readelf reads the executable's program headers and dynamic section independently of the
    // task's own check: a static executable names no interpreter and needs no library.
    let executable = scratch.0.join(&stem).join("bin/azure-double");
    let headers = succeeded(
        &run(
            "readelf",
            &[
                "--wide",
                "--program-headers",
                "--dynamic",
                utf8(&executable),
            ],
            &scratch.0,
        ),
        "readelf",
    );
    assert!(
        headers.contains("LOAD") && !headers.contains("INTERP") && !headers.contains("(NEEDED)"),
        "{headers}"
    );

    // The installer installs into ~/.local for an account other than root.
    let home = scratch.path("home");
    let bin = home.join(".local/bin");
    fs::create_dir_all(&bin).expect("the home directory is created");
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let install = Command::new("sh")
        .arg(out.join(&installer))
        .current_dir(&scratch.0)
        .env_clear()
        .env("HOME", &home)
        .env("PATH", &path)
        .output()
        .expect("sh starts");
    assert_eq!(
        succeeded(&install, "the installer"),
        format!(
            "Installed azure-double {version} in {}.\n",
            bin.join("azure-double").display()
        )
    );
    assert!(
        fs::read(bin.join("azure-double")).expect("the installed executable")
            == fs::read(&executable).expect("the archived executable"),
        "the installer installs another executable than the archive's"
    );
    assert_eq!(
        succeeded(
            &run(utf8(&bin.join("azure-double")), &["--version"], &scratch.0),
            "azure-double --version"
        ),
        format!("azure-double {version}\n")
    );
    let notices = home.join(".local/share/doc/azure-double/THIRD-PARTY-NOTICES.txt");
    let notices = fs::read_to_string(&notices).expect("the installer installs the notices");
    assert!(
        notices.contains("Copyright © 2005-2020 Rich Felker, et al."),
        "{notices}"
    );
}

/// A local build links the GNU C library of the machine that built it, so `artifact-check` runs
/// its checks in Azure Linux 4 and skips the other distributions for it.
#[test]
fn local_build_skips_the_distributions_with_podman() {
    assert_podman();
    let scratch = Scratch::new("local");
    let release = package(&scratch.path("out"));
    let result = xtask(&["artifact-check", "--dir", utf8(&release.dir)]);
    let checks: Vec<String> = CHECKS.iter().map(|check| (*check).to_owned()).collect();
    let stdout = assert_checks_passed(&result, &scratch, &checks);
    for name in distribution_checks() {
        assert!(
            stdout.contains(&format!(
                "skip {name}: {LOCAL} links the C library of the machine that built it\n"
            )),
            "{stdout}"
        );
    }
}
