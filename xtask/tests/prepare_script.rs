//! Tests for `xtask/ci/prepare.sh`.
//!
//! The step tests run the script as CI does, `bash xtask/ci/prepare.sh tools`
//! or `bash -s system` from standard input. Stand-ins for `curl`, `sha256sum`,
//! `tar`, `sleep`, `rustup`, `rustc`, `cargo`, and `tdnf` come first on
//! `PATH`, so no test uses the network or waits, and `sleep` records how long
//! it was asked to wait. The `download` tests source the script, which defines
//! its functions and runs no step, and call `download` with a stand-in `curl`.
//!
//! Every Bash process starts with a cleared environment that holds only `PATH`,
//! `HOME`, `CARGO_HOME`, and the test's own variables, so no startup file such
//! as `BASH_ENV` runs. Paths reach Bash as arguments, never as code.
//!
//! The script prepares Azure Linux containers, and the windows CI job runs its portal-packages
//! step. The tests build only on Unix, because they run
//! stand-in scripts with Unix execute permissions.

#![cfg(unix)]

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

/// Stand-ins for the tools that `tools` runs. `curl` writes a program that
/// succeeds, so the downloaded `rustup-init` runs; `sha256sum` accepts it;
/// `tar` unpacks nothing; `sleep` logs its argument to `sleeps`. `cargo` logs
/// each call to `cargo-calls`, and `cargo deny fetch db` fails until it has
/// failed `failures` times.
fn stand_in_tools(scratch: &Scratch, failures: u32) {
    scratch.stand_in(
        "curl",
        "while [[ $# -gt 0 ]]; do\n  \
           if [[ $1 == --output ]]; then printf '#!/bin/sh\\nexit 0\\n' > \"$2\"; fi\n  \
           shift\n\
         done",
    );
    scratch.stand_in("sha256sum", "cat > /dev/null");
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
    assert_eq!(calls[1], "clean all");
}

/// The system step installs the Node.js packages of `NODE_MAJOR`, a number, which the CI
/// workflow's windows job also reads.
#[test]
fn the_system_step_installs_the_node_major_version() {
    let scratch = Scratch::new("node");
    scratch.stand_in("tdnf", "echo \"$*\" >> \"$SCRATCH/tdnf-calls\"");
    let output = source(
        &scratch,
        "[[ $NODE_MAJOR =~ ^[0-9]+$ ]]\nportal=true\nNODE_MAJOR=99\nsystem",
        &[],
    );
    assert!(output.status.success(), "{}", text(&output.stderr));
    let calls = scratch.lines("tdnf-calls");
    assert!(calls[0].ends_with(" nodejs99 nodejs99-npm"), "{calls:?}");
}

/// The windows CI job installs the portal's packages with this step alone.
#[test]
fn the_portal_packages_step_installs_the_locked_packages_without_scripts() {
    let scratch = Scratch::new("portal-packages");
    scratch.stand_in("npm", "echo \"$*\" >> \"$SCRATCH/npm-calls\"");
    let output = bash(&scratch)
        .args([SCRIPT, "portal-packages"])
        .output()
        .expect("bash runs");
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(
        scratch.lines("npm-calls"),
        ["ci --prefix portal --ignore-scripts --no-audit --no-fund --no-update-notifier"]
    );
}

/// The tools step installs the portal's packages once, unless `PORTAL` is `false`.
#[test]
fn tools_installs_the_portal_packages_unless_the_portal_is_off() {
    for (portal, calls) in [("true", 1), ("false", 0)] {
        let scratch = Scratch::new(&format!("tools-portal-{portal}"));
        stand_in_tools(&scratch, 0);
        scratch.stand_in("npm", "echo \"$*\" >> \"$SCRATCH/npm-calls\"");
        let output = bash(&scratch)
            .args([SCRIPT, "tools"])
            .env("PORTAL", portal)
            .output()
            .expect("bash runs");
        assert!(output.status.success(), "{}", text(&output.stderr));
        let npm = scratch.lines("npm-calls");
        assert_eq!(npm.len(), calls, "PORTAL={portal}: {npm:?}");
    }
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
            stderr.contains("Usage: prepare.sh system|tools|portal-packages..."),
            "{stderr}"
        );
    }
}
