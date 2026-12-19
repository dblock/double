//! Builds a release with `cargo xtask package` and checks it with `cargo xtask artifact-check`,
//! as a maintainer runs them.
//!
//! The tests need an x86-64 or arm64 Linux host with `tar` and `sha256sum`. The tests that build
//! a static executable build the one for the host's architecture, and also need musl's C compiler
//! and Rust's musl target for it, which `bash xtask/ci/prepare.sh musl` installs. The tests that
//! build the local `x86_64-unknown-linux-gnu` target, or add files to the x86-64 release with
//! `--include`, run only on x86-64. The tests that run `artifact-check` or a container also need
//! Podman on `PATH`, and fail without it. `included_files_and_another_version_with_podman` also
//! needs a working tree that matches `HEAD`, because `--built-from` refuses local changes.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io::{self, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{self, Command, Output};

const XTASK: &str = env!("CARGO_BIN_EXE_xtask");
/// The release's Linux target for the host's architecture, whose executable links musl
/// statically.
#[cfg(target_arch = "aarch64")]
const RELEASE: &str = "aarch64-unknown-linux-musl";
#[cfg(not(target_arch = "aarch64"))]
const RELEASE: &str = "x86_64-unknown-linux-musl";
/// The target that `cargo xtask package` builds by default, against the build machine's C library.
const LOCAL: &str = "x86_64-unknown-linux-gnu";
/// The release target whose archive the tests build with `tar`, as if another machine built it.
#[cfg(target_arch = "x86_64")]
const FOREIGN: &str = "aarch64-apple-darwin";
/// The release's arm64 Linux target, whose files a test builds around a stand-in executable, as
/// if an arm64 machine built them.
#[cfg(target_arch = "x86_64")]
const ARM64: &str = "aarch64-unknown-linux-musl";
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
/// The checks of the release's container image for the host's architecture, which run after the
/// distributions' checks when the directory holds the image.
const IMAGE_CHECKS: [&str; 5] = [
    "image-load",
    "image-start",
    "image-version",
    "image-user",
    "image-read-only",
];
/// The architecture of the host as image names spell it.
#[cfg(target_arch = "aarch64")]
const IMAGE_ARCH: &str = "arm64";
#[cfg(not(target_arch = "aarch64"))]
const IMAGE_ARCH: &str = "amd64";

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

    #[cfg(target_arch = "x86_64")]
    fn archive(&self) -> String {
        format!("{}.tar.gz", self.stem())
    }
}

/// Runs `cargo xtask package --out-dir <out>` for the default target, [`LOCAL`], and reads the
/// version from the files it wrote.
#[cfg(target_arch = "x86_64")]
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

#[cfg(target_arch = "x86_64")]
fn lf(path: &Path) -> String {
    fs::read_to_string(path)
        .expect("the file is UTF-8")
        .replace("\r\n", "\n")
}

#[cfg(target_arch = "x86_64")]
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
    let release = package_for(&scratch.path("out"), RELEASE);
    let installer = release.dir.join(release.installer());
    let mut bytes = fs::read(&installer).expect("the installer");
    bytes.extend_from_slice(b"# changed after packaging\n");
    fs::write(&installer, bytes).expect("the installer is rewritten");

    // A stand-in Podman records each command it gets, so the test shows that none ran.
    let bin = scratch.path("bin");
    fs::create_dir_all(&bin).expect("the stand-in directory");
    let calls = scratch.path("podman-calls");
    let podman = bin.join("podman");
    fs::write(
        &podman,
        format!("#!/bin/sh\necho \"$*\" >> '{}'\nexit 1\n", calls.display()),
    )
    .expect("the stand-in Podman");
    fs::set_permissions(&podman, fs::Permissions::from_mode(0o755)).expect("it runs");
    let path = env::join_paths(
        std::iter::once(bin).chain(env::split_paths(&env::var_os("PATH").unwrap_or_default())),
    )
    .expect("the path");
    let result = Command::new(XTASK)
        .args(["artifact-check", "--dir", utf8(&release.dir)])
        .env("CARGO_TARGET_DIR", build_dir())
        .env("PATH", path)
        .current_dir(workspace())
        .output()
        .expect("xtask starts");
    assert_eq!(result.status.code(), Some(1), "{}", text(&result.stderr));
    assert!(
        text(&result.stderr).contains(&format!("{} has SHA-256", release.installer())),
        "{}",
        text(&result.stderr)
    );
    assert!(
        !calls.exists(),
        "the check ran Podman: {}",
        fs::read_to_string(&calls).unwrap_or_default()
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
#[cfg(target_arch = "x86_64")]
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

/// Runs `cargo xtask package --target aarch64-unknown-linux-musl --out-dir <out>` on this x86-64
/// machine, as an arm64 machine would. A stand-in for Cargo reports a stand-in arm64 static
/// executable for the build, the headers that the task checks, and runs the Cargo that runs the
/// test for everything else. A stand-in compiler passes the task's check for musl's compiler.
#[cfg(target_arch = "x86_64")]
fn arm64_files(scratch: &Scratch, out: &Path) -> Release {
    // An ELF header and one program header for a loadable segment of the whole file that holds
    // code, for EM_AARCH64, so the file names no interpreter and needs no library.
    let mut executable = vec![0_u8; 0x40 + 56];
    executable[..6].copy_from_slice(b"\x7fELF\x02\x01");
    executable[16..18].copy_from_slice(&2_u16.to_le_bytes());
    executable[18..20].copy_from_slice(&0xb7_u16.to_le_bytes());
    executable[0x20..0x28].copy_from_slice(&0x40_u64.to_le_bytes());
    executable[0x36..0x38].copy_from_slice(&56_u16.to_le_bytes());
    executable[0x38..0x3a].copy_from_slice(&1_u16.to_le_bytes());
    executable[0x40..0x44].copy_from_slice(&1_u32.to_le_bytes());
    executable[0x44..0x48].copy_from_slice(&5_u32.to_le_bytes());
    executable[0x60..0x68].copy_from_slice(&(0x40_u64 + 56).to_le_bytes());
    executable[0x68..0x70].copy_from_slice(&(0x40_u64 + 56).to_le_bytes());
    let path = scratch.path("arm64-azure-double");
    fs::write(&path, executable).expect("the stand-in executable is written");
    let message = format!(
        "{{\"reason\":\"compiler-artifact\",\"target\":{{\"name\":\"azure-double\"}},\"executable\":\"{}\"}}",
        utf8(&path)
    );
    let real = env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let cargo = scratch.path("arm64-cargo");
    fs::write(
        &cargo,
        format!(
            "#!/bin/sh\n\
             if [ \"$1\" = build ]; then\n\
             \x20 echo '{message}'\n\
             else\n\
             \x20 exec '{real}' \"$@\"\n\
             fi\n"
        ),
    )
    .expect("the stand-in for Cargo is written");
    let compiler = scratch.path("arm64-gcc");
    fs::write(&compiler, "#!/bin/sh\nexit 0\n").expect("the stand-in compiler is written");
    succeeded(
        &run("chmod", &["755", utf8(&cargo), utf8(&compiler)], &scratch.0),
        "chmod",
    );
    let output = Command::new(XTASK)
        .args(["package", "--target", ARM64, "--out-dir", utf8(out)])
        .env("CARGO_TARGET_DIR", build_dir())
        .env("CARGO", &cargo)
        .env("CC_aarch64_unknown_linux_musl", &compiler)
        .current_dir(workspace())
        .output()
        .expect("xtask starts");
    succeeded(&output, "package --target aarch64-unknown-linux-musl");
    let version = fs::read_dir(out)
        .expect("the output directory exists")
        .filter_map(|entry| entry.expect("an entry").file_name().into_string().ok())
        .find_map(|name| {
            name.strip_prefix("azure-double-")?
                .strip_suffix(&format!("-{ARM64}.tar.gz"))
                .map(str::to_owned)
        })
        .expect("package wrote an archive");
    Release {
        dir: out.to_path_buf(),
        version,
        target: ARM64,
    }
}

/// Writes a stand-in for Cargo that reports the version after `version` as the manifest's, as
/// after a release, and runs the Cargo that runs the test for everything else. Returns its path
/// and the next version.
#[cfg(target_arch = "x86_64")]
fn next_version_cargo(scratch: &Scratch, version: &str) -> (PathBuf, String) {
    let (major_minor, patch) = version
        .rsplit_once('.')
        .expect("the version has a patch number");
    let next = format!(
        "{major_minor}.{}",
        patch.parse::<u32>().expect("a patch number") + 1
    );
    let real = env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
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

/// The files that other machines built join the x86-64 Linux release through `--include`, and
/// `artifact-check --version` checks them after the manifest has moved to the next version. The
/// check runs the x86-64 build and reads the arm64 files without running them.
/// Checks that `artifact-check` refuses the files in `out` while a stand-in for Cargo reports the
/// next version as the manifest's, and returns that stand-in.
#[cfg(target_arch = "x86_64")]
fn refuses_the_next_version(scratch: &Scratch, release: &Release, out: &Path) -> PathBuf {
    let (cargo, next) = next_version_cargo(scratch, &release.version);
    let manifest_version = xtask_with_cargo(&["artifact-check", "--dir", utf8(out)], Some(&cargo));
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
    cargo
}

#[cfg(target_arch = "x86_64")]
#[test]
fn included_files_and_another_version_with_podman() {
    assert_podman();
    let scratch = Scratch::new("included");
    let release = package_for(&scratch.path("linux"), RELEASE);
    let foreign = scratch.path("foreign");
    fs::create_dir(&foreign).expect("the foreign directory is created");
    let name = foreign_archive(&release, &scratch, &foreign);
    let arm64 = arm64_files(&scratch, &scratch.path("arm64"));
    for file in [arm64.installer(), arm64.archive()] {
        fs::copy(arm64.dir.join(&file), foreign.join(&file)).expect("the arm64 file is copied");
    }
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
    let included = [arm64.installer(), arm64.archive(), name.clone()];
    assert_eq!(
        names(&out),
        BTreeSet::from_iter(
            [
                release.installer(),
                release.archive(),
                "SHA256SUMS".to_owned()
            ]
            .into_iter()
            .chain(included.clone())
        )
    );
    for file in &included {
        assert!(
            fs::read(out.join(file)).expect("the included file")
                == fs::read(foreign.join(file)).expect("the foreign file"),
            "package changed the included {file}"
        );
    }
    assert_eq!(
        succeeded(
            &run("sha256sum", &["--check", "--strict", "SHA256SUMS"], &out),
            "sha256sum --check"
        ),
        format!(
            "{}: OK\n{}: OK\n{}: OK\n{}: OK\n{name}: OK\n",
            release.installer(),
            release.archive(),
            arm64.installer(),
            arm64.archive()
        )
    );

    let cargo = refuses_the_next_version(&scratch, &release, &out);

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
    for file in [release.installer(), release.archive()]
        .into_iter()
        .chain(included)
    {
        assert!(
            stdout
                .lines()
                .any(|line| line.starts_with("sha256 ") && line.ends_with(&format!("  {file}"))),
            "the check reads no {file}: {stdout}"
        );
    }
    assert!(
        stdout.contains(&format!(
            "skip {ARM64}: the engine runs x86_64 containers, so the check reads these files \
             without running them\n"
        )),
        "{stdout}"
    );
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
    let dir = utf8(&release.dir);

    // The image task builds the image around the checked executable and lists it.
    let image = format!("azure-double-{}-linux-{IMAGE_ARCH}.tar.gz", release.version);
    let tag = format!("localhost/azure-double:{}", release.version);
    let built = succeeded(&xtask(&["image", "--dir", dir]), "image");
    let lines: Vec<&str> = built.lines().collect();
    assert_eq!(lines.len(), 3, "{built}");
    assert!(lines[0].ends_with(&format!("  {image}")), "{built}");
    assert!(lines[1].starts_with(&format!("image {tag} ")), "{built}");
    assert_eq!(lines[2], dir);
    let sums = fs::read_to_string(release.dir.join("SHA256SUMS")).expect("the sums");
    assert!(sums.ends_with(&format!("{}\n", lines[0])), "{sums}");
    assert_no_image(&tag, &scratch, "the image task");
    let again = xtask(&["image", "--dir", dir]);
    assert_eq!(again.status.code(), Some(1));
    assert!(
        text(&again.stderr).contains(&format!("already holds {image}.")),
        "{}",
        text(&again.stderr)
    );

    refuses_an_image_podman_already_has(&scratch, &release.dir, &image, &tag);

    let result = xtask(&["artifact-check", "--dir", dir]);
    let passed: Vec<String> = release_checks()
        .into_iter()
        .chain(IMAGE_CHECKS.map(str::to_owned))
        .collect();
    let stdout = assert_checks_passed(&result, &scratch, &passed);
    assert_no_image(&tag, &scratch, "artifact-check");
    let lines: Vec<&str> = stdout.lines().collect();
    assert!(lines.contains(&"engine podman"), "{stdout}");
    assert!(
        lines.iter().any(|line| line
            .strip_prefix("cold-start-ms ")
            .is_some_and(|ms| ms.parse::<u64>().is_ok())),
        "the check reports no cold-start time"
    );
}

/// Asserts that Podman has no image named `tag` after `what` ran: `podman image exists` exits with
/// status 1, which means a missing image, not an error.
fn assert_no_image(tag: &str, scratch: &Scratch, what: &str) {
    let exists = run("podman", &["image", "exists", tag], &scratch.0);
    assert_eq!(
        exists.status.code(),
        Some(1),
        "{what} left {tag}, or Podman couldn't tell: {}",
        text(&exists.stderr)
    );
}

/// Removes the image named in it, which the test built, when the test ends.
struct Placeholder(String);

impl Drop for Placeholder {
    fn drop(&mut self) {
        let _ = Command::new("podman").args(["rmi", "--", &self.0]).output();
    }
}

/// Builds another image named `tag`, from the pinned Azure Linux 4 image with only a label added,
/// and checks that `artifact-check` fails its image checks and `cargo xtask image` refuses to build,
/// both without touching that image. `dir` holds the release with `image`.
fn refuses_an_image_podman_already_has(scratch: &Scratch, dir: &Path, image: &str, tag: &str) {
    let context = scratch.path("placeholder");
    fs::create_dir_all(&context).expect("the context directory");
    let base = fs::read_to_string(workspace().join("xtask/ci/azure-linux-image"))
        .expect("the pinned image");
    fs::write(
        context.join("Containerfile"),
        format!(
            "FROM {}\nLABEL org.azure.double.test=placeholder\n",
            base.trim()
        ),
    )
    .expect("the Containerfile");
    let placeholder = Placeholder(tag.to_owned());
    succeeded(
        &run(
            "podman",
            &["build", "--network", "none", "--tag", tag, utf8(&context)],
            &scratch.0,
        ),
        "podman build",
    );
    let id = |what: &str| {
        succeeded(
            &run(
                "podman",
                &["image", "inspect", "--format", "{{.Id}}", tag],
                &scratch.0,
            ),
            what,
        )
    };
    let before = id("podman image inspect");

    let result = xtask(&["artifact-check", "--dir", utf8(dir)]);
    let stdout = text(&result.stdout);
    assert_eq!(result.status.code(), Some(1), "{stdout}");
    assert!(
        stdout.contains(&format!("FAILED image-load: Podman already has {tag};")),
        "{stdout}"
    );
    assert!(
        stdout.contains("FAILED image-read-only: the image did not load"),
        "{stdout}"
    );

    // The image task, given the same files without the image, refuses to build over the name.
    let fresh = scratch.path("without-image");
    fs::create_dir_all(&fresh).expect("the directory");
    let mut sums = String::new();
    for line in fs::read_to_string(dir.join("SHA256SUMS"))
        .expect("the sums")
        .lines()
        .filter(|line| !line.ends_with(&format!("  {image}")))
    {
        sums.push_str(line);
        sums.push('\n');
    }
    for line in sums.lines() {
        let (_, name) = line.split_once("  ").expect("a checksum line");
        fs::copy(dir.join(name), fresh.join(name)).expect("the file is copied");
    }
    fs::write(fresh.join("SHA256SUMS"), sums).expect("the sums are written");
    let built = xtask(&["image", "--dir", utf8(&fresh)]);
    assert_eq!(built.status.code(), Some(1));
    assert!(
        text(&built.stderr).contains(&format!("Podman already has {tag}.")),
        "{}",
        text(&built.stderr)
    );
    assert!(!fresh.join(image).exists(), "the image task wrote {image}");
    assert_eq!(id("the placeholder after the checks"), before);
    drop(placeholder);
}

/// Checks with `readelf`, independently of the task's own check, that `executable` is an ELF file
/// for the host's CPU, and a static executable: it names no interpreter and needs no library.
fn assert_static_for_host(executable: &Path, dir: &Path) {
    let headers = succeeded(
        &run(
            "readelf",
            &[
                "--wide",
                "--file-header",
                "--program-headers",
                "--dynamic",
                utf8(executable),
            ],
            dir,
        ),
        "readelf",
    );
    let machine = if cfg!(target_arch = "aarch64") {
        "AArch64"
    } else {
        "Advanced Micro Devices X86-64"
    };
    assert!(
        headers.lines().any(|line| {
            line.trim()
                .strip_prefix("Machine:")
                .is_some_and(|value| value.trim() == machine)
        }) && headers.contains("LOAD")
            && !headers.contains("INTERP")
            && !headers.contains("(NEEDED)"),
        "{headers}"
    );
}

/// `cargo xtask package --target <RELEASE>`, the static target for the host's architecture,
/// writes the installer, the archive, and `SHA256SUMS` for that target. `readelf` finds the
/// host's CPU, no interpreter, and no needed library in the archived executable, and the
/// installer, run as this account, installs an executable that runs
/// and the notices with musl's copyright. The test must not run as root, which installs into
/// `/usr/local`.
#[test]
fn static_build_with_musl() {
    let scratch = Scratch::new("static");
    let out = scratch.path("out");
    let stdout = succeeded(
        &xtask(&["package", "--target", RELEASE, "--out-dir", utf8(&out)]),
        &format!("package --target {RELEASE}"),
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
    let executable = scratch.0.join(&stem).join("bin/azure-double");
    assert_static_for_host(&executable, &scratch.0);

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
#[cfg(target_arch = "x86_64")]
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
