//! Tests for `xtask/ci/prepare.sh`.
//!
//! The step tests run the script as CI does, `bash xtask/ci/prepare.sh tools`
//! or `bash -s system` from standard input. Stand-ins for `curl`, `sha256sum`,
//! `tar`, `sleep`, `rustup`, `rustc`, `cargo`, `tdnf`, `nproc`, `make`, and `uname` come
//! first on `PATH`, so no test uses the network or waits, `sleep` records how long
//! it was asked to wait, and `uname -m` names the machine architecture each test
//! chooses. The `download` tests source the script, which defines
//! its functions and runs no step, and call `download` with a stand-in `curl`.
//!
//! Every Bash process starts with a cleared environment that holds only `PATH`,
//! `HOME`, `CARGO_HOME`, and the test's own variables, so no startup file such
//! as `BASH_ENV` runs. Paths reach Bash as arguments, never as code.

use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{self, Command, Output};

const SCRIPT: &str = "xtask/ci/prepare.sh";

/// What the stand-in `curl` writes in the `download` tests.
const BODY: &str = "downloaded\n";

/// The SHA-256 of [`BODY`].
const BODY_SHA256: &str = "30031a9831674dd684c3817399acebc88a116ce5a7a3fbc0cf34d92521a534e6";

/// A folder this test run created, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let base = std::env::temp_dir();
        for attempt in 0.. {
            let dir = base.join(format!("prepare-script-{name}-{}-{attempt}", process::id()));
            match fs::create_dir(&dir) {
                Ok(()) => return Self(dir),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => panic!("cannot create {}: {error}", dir.display()),
            }
        }
        unreachable!("some attempt finds a free name")
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// Writes an executable stand-in called `name` into the `bin` folder.
    fn stand_in(&self, name: &str, body: &str) {
        let bin = self.path("bin");
        fs::create_dir_all(&bin).expect("the stand-in folder is created");
        let file = bin.join(name);
        fs::write(&file, format!("#!/usr/bin/env bash\nset -eu\n{body}\n"))
            .expect("the stand-in is written");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755))
            .expect("the stand-in is executable");
    }

    /// The lines of a log file, or none when nothing wrote it.
    fn lines(&self, name: &str) -> Vec<String> {
        fs::read_to_string(self.path(name))
            .map(|text| text.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives in the workspace")
        .to_path_buf()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// A `bash` command in the repository root with a cleared environment:
/// `scratch/bin` first on `PATH`, `HOME` and `CARGO_HOME` in the scratch
/// folder, `$SCRATCH` naming it, and `PORTAL=false`.
fn bash(scratch: &Scratch) -> Command {
    let inherited = std::env::var("PATH").unwrap_or_default();
    let mut command = Command::new("bash");
    command
        .current_dir(root())
        .env_clear()
        .env(
            "PATH",
            format!("{}:{inherited}", scratch.path("bin").display()),
        )
        .env("HOME", scratch.path("home"))
        .env("CARGO_HOME", scratch.path("cargo-home"))
        .env("SCRATCH", &scratch.0)
        .env("PORTAL", "false");
    command
}

/// Sources the script and runs `body`, with `args` as `$1` onward.
fn source(scratch: &Scratch, body: &str, args: &[&Path]) -> Output {
    bash(scratch)
        .arg("-c")
        .arg(format!("set -euo pipefail\nsource \"$PREPARE\"\n{body}\n"))
        .arg("bash")
        .args(args)
        .env("PREPARE", root().join(SCRIPT))
        .output()
        .expect("bash runs")
}

/// A stand-in `curl` that writes each argument on its own line of
/// `curl-arguments` and writes [`BODY`] to the path after `--output`.
fn stand_in_curl(scratch: &Scratch) {
    scratch.stand_in(
        "curl",
        "printf '%s\\n' \"$@\" > \"$SCRATCH/curl-arguments\"\n\
         while [[ $# -gt 0 ]]; do\n  \
           if [[ $1 == --output ]]; then printf 'downloaded\\n' > \"$2\"; fi\n  \
           shift\n\
         done",
    );
}

/// A stand-in `uname` that prints `arch` for `uname -m`.
fn stand_in_uname(scratch: &Scratch, arch: &str) {
    scratch.stand_in("uname", &format!("[[ $1 == -m ]]\necho {arch}"));
}

/// Stand-ins for the tools that `tools` runs on an `x86_64` machine. `curl` logs
/// the URL it fetches to `urls` and writes a program that succeeds, so the
/// downloaded `rustup-init` runs; `sha256sum` logs the lines it checks to
/// `checked` and accepts them; `tar` unpacks nothing; `sleep` logs its argument
/// to `sleeps`. `cargo` logs each call to `cargo-calls`, and
/// `cargo deny fetch db` fails until it has failed `failures` times.
fn stand_in_tools(scratch: &Scratch, failures: u32) {
    stand_in_uname(scratch, "x86_64");
    scratch.stand_in(
        "curl",
        "while [[ $# -gt 0 ]]; do\n  \
           if [[ $1 == https://* ]]; then echo \"$1\" >> \"$SCRATCH/urls\"; fi\n  \
           if [[ $1 == --output ]]; then printf '#!/bin/sh\\nexit 0\\n' > \"$2\"; fi\n  \
           shift\n\
         done",
    );
    scratch.stand_in("sha256sum", "cat >> \"$SCRATCH/checked\"");
    scratch.stand_in("tar", "exit 0");
    scratch.stand_in("sleep", "echo \"$1\" >> \"$SCRATCH/sleeps\"");
    scratch.stand_in("rustup", "exit 0");
    scratch.stand_in("rustc", "exit 0");
    scratch.stand_in(
        "cargo",
        &format!(
            "echo \"$*\" >> \"$SCRATCH/cargo-calls\"\n\
             if [[ $* == 'deny fetch db' ]]; then\n  \
               echo x >> \"$SCRATCH/advisory-attempts\"\n  \
               [[ $(grep -c x \"$SCRATCH/advisory-attempts\") -gt {failures} ]]\n\
             fi"
        ),
    );
}

/// Runs `bash xtask/ci/prepare.sh tools`, as CI does, with the stand-ins.
fn run_tools(scratch: &Scratch) -> Output {
    bash(scratch)
        .args([SCRIPT, "tools"])
        .output()
        .expect("bash runs")
}

fn advisory_fetches(calls: &[String]) -> usize {
    calls.iter().filter(|call| *call == "deny fetch db").count()
}

#[test]
fn tools_retries_an_advisory_fetch_that_fails_once() {
    let scratch = Scratch::new("advisory-once");
    stand_in_tools(&scratch, 1);
    let output = run_tools(&scratch);
    assert!(
        output.status.success(),
        "tools fails: {}",
        text(&output.stderr)
    );
    let calls = scratch.lines("cargo-calls");
    assert_eq!(advisory_fetches(&calls), 2, "{calls:?}");
    assert_eq!(
        calls.last().map(String::as_str),
        Some("fetch --locked"),
        "{calls:?}"
    );
    assert_eq!(scratch.lines("sleeps"), ["10"]);
}

/// The tools step downloads rustup and cargo-deny for the machine's architecture,
/// each checked against its own pinned checksum, and refuses another architecture.
#[test]
fn tools_downloads_the_tools_for_the_machine_architecture() {
    for (arch, rustup, deny) in [
        (
            "x86_64",
            "b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55",
            "f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c",
        ),
        (
            "aarch64",
            "9f608c142e0e38a78957d0661ba1dfaf0b6fb37184cfaa4b9a0aa57af6184282",
            "7058ed596d0c395c793f8b9da2a5f9c1701bcf80988bead0e3774b30fc15b68d",
        ),
    ] {
        let scratch = Scratch::new(&format!("tools-{arch}"));
        stand_in_tools(&scratch, 0);
        stand_in_uname(&scratch, arch);
        let output = run_tools(&scratch);
        assert!(
            output.status.success(),
            "tools fails on {arch}: {}",
            text(&output.stderr)
        );
        assert_eq!(
            scratch.lines("urls"),
            [
                format!(
                    "https://static.rust-lang.org/rustup/archive/1.29.3/{arch}-unknown-linux-gnu/rustup-init"
                ),
                format!(
                    "https://github.com/EmbarkStudios/cargo-deny/releases/download/0.22.3/cargo-deny-0.22.3-{arch}-unknown-linux-musl.tar.gz"
                ),
            ]
        );
        let checked = scratch.lines("checked");
        assert_eq!(checked.len(), 2, "{checked:?}");
        assert!(
            checked[0].starts_with(&format!("{rustup}  ")),
            "{checked:?}"
        );
        assert!(checked[1].starts_with(&format!("{deny}  ")), "{checked:?}");
    }
    let scratch = Scratch::new("tools-riscv64");
    stand_in_tools(&scratch, 0);
    stand_in_uname(&scratch, "riscv64");
    let output = run_tools(&scratch);
    let stderr = text(&output.stderr);
    assert!(
        !output.status.success(),
        "tools passes on riscv64: {stderr}"
    );
    assert!(
        stderr.contains("prepare.sh runs on x86_64 or aarch64, not riscv64."),
        "{stderr}"
    );
    assert!(
        scratch.lines("urls").is_empty(),
        "tools downloads on riscv64"
    );
}

#[test]
fn tools_stops_after_three_failed_advisory_fetches() {
    let scratch = Scratch::new("advisory-always");
    stand_in_tools(&scratch, 3);
    let output = run_tools(&scratch);
    let stderr = text(&output.stderr);
    assert!(!output.status.success(), "tools passes: {stderr}");
    let calls = scratch.lines("cargo-calls");
    assert_eq!(advisory_fetches(&calls), 3, "{calls:?}");
    assert!(
        !calls.iter().any(|call| call == "fetch --locked"),
        "{calls:?}"
    );
    assert_eq!(scratch.lines("sleeps"), ["10", "20"]);
    assert!(
        stderr.contains("cargo deny fetch db failed 3 times."),
        "{stderr}"
    );
}

#[test]
fn download_passes_its_limits_to_curl_and_checks_the_file() {
    let scratch = Scratch::new("download");
    stand_in_curl(&scratch);
    let file = scratch.path("downloaded file");
    let output = source(
        &scratch,
        &format!("download https://example.invalid/file \"$1\" {BODY_SHA256}"),
        &[&file],
    );
    assert!(
        output.status.success(),
        "download fails: {}",
        text(&output.stderr)
    );
    let arguments = scratch.lines("curl-arguments");
    for pair in [
        ["--connect-timeout", "20"],
        ["--speed-limit", "1"],
        ["--speed-time", "60"],
        ["--retry", "5"],
    ] {
        assert!(
            arguments.windows(2).any(|window| window == pair),
            "curl misses {pair:?}: {arguments:?}"
        );
    }
    assert!(
        arguments
            .iter()
            .any(|argument| argument == "--retry-all-errors"),
        "{arguments:?}"
    );
    assert_eq!(
        fs::read_to_string(&file).expect("the file is written"),
        BODY
    );
}

#[test]
fn download_fails_when_the_checksum_differs() {
    let scratch = Scratch::new("checksum");
    stand_in_curl(&scratch);
    let other = "0".repeat(64);
    let output = source(
        &scratch,
        &format!("download https://example.invalid/file \"$1\" {other}"),
        &[&scratch.path("downloaded file")],
    );
    assert!(!output.status.success(), "a wrong checksum passes");
}

/// Runs the script as CI's system step does, `bash -s system` reading the
/// script from standard input, with a stand-in `tdnf` that logs its arguments.
#[test]
fn the_system_step_runs_from_standard_input() {
    let scratch = Scratch::new("system");
    scratch.stand_in("tdnf", "echo \"$*\" >> \"$SCRATCH/tdnf-calls\"");
    let output = bash(&scratch)
        .args(["-s", "system"])
        .stdin(fs::File::open(root().join(SCRIPT)).expect("the script opens"))
        .output()
        .expect("bash runs");
    assert!(
        output.status.success(),
        "the system step fails: {}",
        text(&output.stderr)
    );
    let calls = scratch.lines("tdnf-calls");
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(
        calls[0].starts_with("install -y ca-certificates curl"),
        "{calls:?}"
    );
    // The musl step runs make, so the system step installs it.
    assert!(
        calls[0].split(' ').any(|package| package == "make"),
        "{calls:?}"
    );
    assert_eq!(calls[1], "clean all");
}

#[test]
fn without_a_step_the_script_prints_its_usage() {
    let scratch = Scratch::new("usage");
    for from_standard_input in [false, true] {
        let mut command = bash(&scratch);
        if from_standard_input {
            command
                .arg("-s")
                .stdin(fs::File::open(root().join(SCRIPT)).expect("the script opens"));
        } else {
            command.arg(SCRIPT);
        }
        let output = command.output().expect("bash runs");
        let stderr = text(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert!(
            stderr.contains("Usage: prepare.sh system|tools|musl..."),
            "{stderr}"
        );
    }
}

/// Runs `bash xtask/ci/prepare.sh musl` with stand-ins on a machine of each
/// architecture: `curl` logs its arguments, `tar` unpacks a `configure` that logs
/// its arguments, `make` logs its arguments and installs a `musl-gcc` stand-in on
/// `make install`, and `rustup` logs its arguments.
#[test]
fn the_musl_step_builds_musl_into_cargo_home_and_adds_the_target() {
    for arch in ["x86_64", "aarch64"] {
        musl_step(arch);
    }
}

fn musl_step(arch: &str) {
    let scratch = Scratch::new(&format!("musl-{arch}"));
    stand_in_uname(&scratch, arch);
    scratch.stand_in(
        "curl",
        "printf '%s\\n' \"$@\" >> \"$SCRATCH/curl-arguments\"\n\
         while [[ $# -gt 0 ]]; do\n  \
           if [[ $1 == --output ]]; then : > \"$2\"; fi\n  \
           shift\n\
         done",
    );
    scratch.stand_in("sha256sum", "cat > \"$SCRATCH/checked\"");
    scratch.stand_in(
        "tar",
        "dir=$4/musl-1.2.5\n\
         mkdir -p \"$dir\"\n\
         printf '#!/usr/bin/env bash\\necho \"$*\" > \"$SCRATCH/configure-arguments\"\\n' > \"$dir/configure\"\n\
         chmod 755 \"$dir/configure\"",
    );
    scratch.stand_in("nproc", "echo 4");
    scratch.stand_in(
        "make",
        "echo \"$*\" >> \"$SCRATCH/make-calls\"\n\
         if [[ $* == install ]]; then\n  \
           mkdir -p \"$CARGO_HOME/musl/bin\"\n  \
           printf '#!/bin/sh\\necho musl-gcc \"$@\"\\n' > \"$CARGO_HOME/musl/bin/musl-gcc\"\n  \
           chmod 755 \"$CARGO_HOME/musl/bin/musl-gcc\"\n\
         fi",
    );
    scratch.stand_in("rustup", "echo \"$*\" >> \"$SCRATCH/rustup-calls\"");
    let output = bash(&scratch)
        .args([SCRIPT, "musl"])
        .output()
        .expect("bash runs");
    let stdout = text(&output.stdout);
    assert!(
        output.status.success(),
        "the musl step fails: {}{stdout}",
        text(&output.stderr)
    );
    let cargo_home = scratch.path("cargo-home");
    assert!(
        scratch
            .lines("curl-arguments")
            .contains(&"https://musl.libc.org/releases/musl-1.2.5.tar.gz".to_owned()),
        "{:?}",
        scratch.lines("curl-arguments")
    );
    let checked = scratch.lines("checked");
    assert_eq!(checked.len(), 1, "{checked:?}");
    assert!(
        checked[0]
            .starts_with("a9a118bbe84d8764da0ea0d28b3ab3fae8477fc7e4085d90102b8596fc7c75e4  "),
        "{checked:?}"
    );
    assert_eq!(
        scratch.lines("configure-arguments"),
        [format!(
            "--prefix={}/musl --disable-shared",
            cargo_home.display()
        )]
    );
    assert_eq!(scratch.lines("make-calls"), ["-j4", "install"]);
    assert_eq!(
        fs::read_link(cargo_home.join(format!("bin/{arch}-linux-musl-gcc")))
            .expect("the compiler link"),
        cargo_home.join("musl/bin/musl-gcc")
    );
    assert!(stdout.contains("musl-gcc --version"), "{stdout}");
    assert_eq!(
        scratch.lines("rustup-calls"),
        [format!("target add {arch}-unknown-linux-musl")]
    );
}
