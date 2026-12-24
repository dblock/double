//! Tests for `xtask/ci/prepare.sh`.
//!
//! The step tests run the script as CI does, `bash xtask/ci/prepare.sh tools`
//! or `bash -s system` from standard input. Stand-ins for `curl`, `sha256sum`,
//! `tar`, `unzip`, `sleep`, `rustup`, `rustc`, `cargo`, `tdnf`, `nproc`, `make`, `npm`,
//! and `uname` come first on `PATH`, so no test uses the network or waits. `sleep` records how long
//! it was asked to wait, and `uname -m` names the machine architecture each test
//! chooses. The `download` tests source the script, which defines
//! its functions and runs no step, and call `download` with a stand-in `curl`.
//! The restore check reads the portal test recipe's `RUN` instructions and the
//! workflows' `run` scripts as data, and fails when one runs `npm ci` itself.
//!
//! Every Bash process starts with a cleared environment that holds only `PATH`,
//! `HOME`, `CARGO_HOME`, and the test's own variables, so no startup file such
//! as `BASH_ENV` runs. Paths reach Bash as arguments, never as code.
#[path = "support/scratch.rs"]
mod scratch;
use scratch::Scratch;
#[path = "support/executable.rs"]
mod executable;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SCRIPT: &str = "xtask/ci/prepare.sh";

/// What the stand-in `curl` writes in the `download` tests.
const BODY: &str = "downloaded\n";

/// The SHA-256 of [`BODY`].
const BODY_SHA256: &str = "30031a9831674dd684c3817399acebc88a116ce5a7a3fbc0cf34d92521a534e6";

impl Scratch {
    /// Writes an executable stand-in called `name` into the `bin` folder.
    fn stand_in(&self, name: &str, body: &str) {
        let bin = self.path("bin");
        fs::create_dir_all(&bin).expect("the stand-in folder is created");
        let file = bin.join(name);
        executable::write_executable(&file, &format!("#!/usr/bin/env bash\nset -eu\n{body}\n"));
    }

    /// The lines of a log file, or none when nothing wrote it.
    fn lines(&self, name: &str) -> Vec<String> {
        fs::read_to_string(self.path(name))
            .map(|text| text.lines().map(str::to_owned).collect())
            .unwrap_or_default()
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
#[expect(
    clippy::disallowed_methods,
    reason = "the test harness owns its environment, arguments, and scratch directories"
)]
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
    let scratch = Scratch::new("prepare-script", "advisory-once");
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
        let scratch = Scratch::new("prepare-script", &format!("tools-{arch}"));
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
    let scratch = Scratch::new("prepare-script", "tools-riscv64");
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
fn only_the_verus_job_installs_unzip() {
    for task in ["ci", "lint", "verus"] {
        let scratch = Scratch::new("prepare-script", task);
        scratch.stand_in("tdnf", "echo \"$*\" >> \"$SCRATCH/tdnf-calls\"");
        let output = bash(&scratch)
            .env("CI_TASK", task)
            .env("PORTAL", if task == "ci" { "true" } else { "false" })
            .args(["-s", "system"])
            .stdin(fs::File::open(root().join(SCRIPT)).unwrap())
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", text(&output.stderr));
        let calls = scratch.lines("tdnf-calls");
        let installs = |name| calls[0].split_whitespace().any(|package| package == name);
        assert_eq!(installs("unzip"), task == "verus", "{calls:?}");
        assert_eq!(installs("nodejs24"), task == "ci", "{calls:?}");
    }
}

#[test]
fn verus_tools_check_the_pinned_archive_and_fetch_both_lockfiles() {
    let scratch = Scratch::new("prepare-script", "verus-tools");
    stand_in_tools(&scratch, 0);
    fs::create_dir(scratch.path("home")).unwrap();
    scratch.stand_in("unzip", "echo \"$*\" >> \"$SCRATCH/unzip-calls\"");
    let output = bash(&scratch)
        .env("CI_TASK", "verus")
        .args([SCRIPT, "tools"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    let pins: toml::Table = fs::read_to_string(root().join("xtask/ci/verus.toml"))
        .unwrap()
        .parse()
        .unwrap();
    let version = pins["version"].as_str().unwrap();
    let url = format!(
        "https://github.com/verus-lang/verus/releases/download/release/{version}/verus-{version}-x86-linux.zip"
    );
    assert!(scratch.lines("urls").contains(&url));
    let checks = scratch.lines("checked");
    let (sum, archive) = checks.last().unwrap().split_once("  ").unwrap();
    assert_eq!(sum, pins["x86-linux-sha256"].as_str().unwrap());
    assert_eq!(
        scratch.lines("unzip-calls"),
        [format!(
            "-q {archive} -d {}",
            scratch.path("home").display()
        )]
    );
    let calls = scratch.lines("cargo-calls");
    assert!(calls.iter().any(|call| call == "fetch --locked"));
    assert!(calls.iter().any(|call| {
        call == "fetch --locked --manifest-path crates/azure-double-state/verus/Cargo.toml"
    }));
}

#[test]
fn a_bad_verus_archive_fails_before_extraction() {
    let scratch = Scratch::new("prepare-script", "verus-checksum");
    fs::create_dir(scratch.path("home")).unwrap();
    stand_in_uname(&scratch, "x86_64");
    stand_in_curl(&scratch);
    scratch.stand_in("cargo", "exit 0");
    scratch.stand_in("unzip", "echo unpacked > \"$SCRATCH/unzip-calls\"");
    let output = source(&scratch, "verus_tools", &[]);
    assert!(!output.status.success());
    assert!(text(&output.stdout).contains("FAILED"), "{output:?}");
    assert!(!scratch.path("unzip-calls").exists());
}

#[test]
fn the_offline_verus_job_propagates_proof_and_control_failures() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci-xtask.yml")).unwrap();
    let docs = yaml_rust2::YamlLoader::load_from_str(&workflow).unwrap();
    let suite = docs[0]["jobs"]["ci"]["steps"]
        .as_vec()
        .unwrap()
        .iter()
        .find_map(|step| step["env"]["SUITE"].as_str())
        .expect("the offline suite");
    // Stand in for the network probe so this test also runs on a connected host.
    let script = format!("bash() {{ echo 'Network is unreachable' >&2; return 1; }}\n{suite}");
    for (fail, status) in [("xtask", 17), ("test", 17), ("neither", 0)] {
        let scratch = Scratch::new("prepare-script", fail);
        scratch.stand_in(
            "cargo",
            r#"echo "${VERUS_Z3_PATH:-} $*" >> "$SCRATCH/cargo-calls"
if [[ $1 == "$FAIL" ]]; then exit 17; fi"#,
        );
        let output = bash(&scratch)
            .env("TASK", "verus")
            .env("FAIL", fail)
            .args(["-euo", "pipefail", "-c", &script])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(status), "{output:?}");
        let solver = scratch.path("home/verus-x86-linux/z3");
        let solver = solver.display();
        let mut expected = vec![format!("{solver} xtask verus")];
        if fail != "xtask" {
            expected.push(format!(
                "{solver} test --locked --offline -p xtask --features verus-tests --test verus -- --exact --skip verus_reports_the_verified_decision"
            ));
        }
        assert_eq!(scratch.lines("cargo-calls"), expected);
    }
}

#[test]
fn tools_stops_after_three_failed_advisory_fetches() {
    let scratch = Scratch::new("prepare-script", "advisory-always");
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
    let scratch = Scratch::new("prepare-script", "download");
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
    let scratch = Scratch::new("prepare-script", "checksum");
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
    let scratch = Scratch::new("prepare-script", "system");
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
    let scratch = Scratch::new("prepare-script", "usage");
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
            stderr.contains("Usage: prepare.sh system|tools|musl|portal..."),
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
        musl_step(arch, &[]);
    }
}

/// When musl.libc.org doesn't answer, the musl step downloads the same file from
/// Debian's archive and checks it against the same checksum.
#[test]
fn the_musl_step_downloads_from_debian_when_musl_libc_org_fails() {
    musl_step("x86_64", &["musl.libc.org"]);
}

/// When neither host answers, the musl step fails before it unpacks anything.
#[test]
fn the_musl_step_fails_when_both_hosts_fail() {
    let scratch = Scratch::new("prepare-script", "musl-no-host");
    stand_in_uname(&scratch, "x86_64");
    stand_in_failing_curl(&scratch, &["musl.libc.org", "deb.debian.org"]);
    scratch.stand_in("sha256sum", "cat >> \"$SCRATCH/checked\"");
    scratch.stand_in("tar", "echo unpacked >> \"$SCRATCH/tar-calls\"");
    let output = bash(&scratch)
        .args([SCRIPT, "musl"])
        .output()
        .expect("bash runs");
    assert!(!output.status.success(), "{}", text(&output.stdout));
    assert_eq!(
        scratch
            .lines("curl-arguments")
            .iter()
            .filter(|line| line.starts_with("https://"))
            .count(),
        2
    );
    assert!(!scratch.path("checked").exists());
    assert!(!scratch.path("tar-calls").exists());
}

/// A stand-in `curl` that logs its arguments to `curl-arguments`, exits 28, as curl
/// does on a timeout, for a URL that contains one of `failing`, and otherwise
/// writes an empty file to the path after `--output`.
fn stand_in_failing_curl(scratch: &Scratch, failing: &[&str]) {
    let mut cases = String::new();
    for host in failing {
        cases.push_str("  if [[ $url == *");
        cases.push_str(host);
        cases.push_str("* ]]; then exit 28; fi\n");
    }
    scratch.stand_in(
        "curl",
        &format!(
            "printf '%s\\n' \"$@\" >> \"$SCRATCH/curl-arguments\"\n\
             url=${{*: -1}}\n\
             {cases}\
             while [[ $# -gt 0 ]]; do\n  \
               if [[ $1 == --output ]]; then : > \"$2\"; fi\n  \
               shift\n\
             done"
        ),
    );
}

fn musl_step(arch: &str, failing: &[&str]) {
    let scratch = Scratch::new("prepare-script", &format!("musl-{arch}-{}", failing.len()));
    stand_in_uname(&scratch, arch);
    stand_in_failing_curl(&scratch, failing);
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
    let urls: Vec<String> = scratch
        .lines("curl-arguments")
        .into_iter()
        .filter(|line| line.starts_with("https://"))
        .collect();
    let mut expected = vec!["https://musl.libc.org/releases/musl-1.2.5.tar.gz".to_owned()];
    if !failing.is_empty() {
        expected.push(
            "https://deb.debian.org/debian/pool/main/m/musl/musl_1.2.5.orig.tar.gz".to_owned(),
        );
    }
    assert_eq!(urls, expected);
    // The first host gets one short attempt, so a runner that can't reach it moves on to the
    // second, which keeps every retry.
    let mut calls: Vec<Vec<String>> = vec![Vec::new()];
    for argument in scratch.lines("curl-arguments") {
        let last = argument.starts_with("https://");
        calls.last_mut().expect("a call").push(argument);
        if last {
            calls.push(Vec::new());
        }
    }
    let option = |call: &[String], name: &str| {
        let at = call.iter().position(|argument| argument == name);
        at.and_then(|at| call.get(at + 1)).cloned()
    };
    let limits: Vec<(Option<String>, Option<String>)> = calls
        .iter()
        .filter(|call| !call.is_empty())
        .map(|call| (option(call, "--retry"), option(call, "--connect-timeout")))
        .collect();
    let limit = |retry: &str, timeout: &str| (Some(retry.to_owned()), Some(timeout.to_owned()));
    let mut expected = vec![limit("0", "10")];
    if !failing.is_empty() {
        expected.push(limit("5", "20"));
    }
    assert_eq!(limits, expected);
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

/// A stand-in `npm` that writes each argument on its own line of `npm-arguments`.
fn stand_in_npm(scratch: &Scratch) {
    scratch.stand_in("npm", "printf '%s\\n' \"$@\" > \"$SCRATCH/npm-arguments\"");
}

/// The `npm` arguments of a portal restore from `registry`.
fn portal_restore(registry: &str) -> Vec<String> {
    [
        "ci",
        "--prefix",
        "portal",
        &format!("--registry={registry}"),
        "--ignore-scripts",
        "--no-audit",
        "--no-fund",
        "--no-update-notifier",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// The portal step names its registry to npm: the public npm registry, or
/// `NPM_REGISTRY` when it is set and not empty.
#[test]
fn the_portal_step_restores_from_the_public_registry_or_npm_registry() {
    for (variable, expected) in [
        (None, "https://registry.npmjs.org/"),
        (Some(""), "https://registry.npmjs.org/"),
        (
            Some("https://example.invalid/npm/"),
            "https://example.invalid/npm/",
        ),
    ] {
        let scratch = Scratch::new("prepare-script", "portal");
        stand_in_npm(&scratch);
        let mut command = bash(&scratch);
        command.args([SCRIPT, "portal"]);
        if let Some(value) = variable {
            command.env("NPM_REGISTRY", value);
        }
        let output = command.output().expect("bash runs");
        assert!(
            output.status.success(),
            "the portal step fails with NPM_REGISTRY {variable:?}: {}",
            text(&output.stderr)
        );
        assert_eq!(scratch.lines("npm-arguments"), portal_restore(expected));
    }
}

/// The tools step restores the portal's packages through the portal step, and
/// skips them when `PORTAL=false`.
#[test]
fn tools_restores_the_portal_packages_through_the_portal_step() {
    for (portal, expected) in [
        ("true", portal_restore("https://example.invalid/npm/")),
        ("false", Vec::new()),
    ] {
        let scratch = Scratch::new("prepare-script", &format!("tools-portal-{portal}"));
        stand_in_tools(&scratch, 0);
        stand_in_npm(&scratch);
        let output = bash(&scratch)
            .args([SCRIPT, "tools"])
            .env("PORTAL", portal)
            .env("NPM_REGISTRY", "https://example.invalid/npm/")
            .output()
            .expect("bash runs");
        assert!(
            output.status.success(),
            "tools fails with PORTAL={portal}: {}",
            text(&output.stderr)
        );
        assert_eq!(scratch.lines("npm-arguments"), expected);
    }
}

/// Whether a shell command runs `npm ci` or `npm install` itself.
fn runs_npm_restore(command: &str) -> bool {
    let words: Vec<&str> = command
        .split(|c: char| c.is_whitespace() || ";&|()".contains(c))
        .filter(|word| !word.is_empty())
        .collect();
    words.windows(2).any(|pair| {
        (pair[0] == "npm" || pair[0].ends_with("/npm")) && ["ci", "install", "i"].contains(&pair[1])
    })
}

/// The commands of a Containerfile's `RUN` instructions, with continued lines joined.
fn run_instructions(containerfile: &str) -> Vec<String> {
    let mut instructions = Vec::new();
    let mut current = String::new();
    for line in containerfile.lines() {
        let line = line.trim();
        if current.is_empty() && (line.is_empty() || line.starts_with('#')) {
            continue;
        }
        if let Some(start) = line.strip_suffix('\\') {
            current.push_str(start);
            current.push(' ');
        } else {
            current.push_str(line);
            instructions.push(std::mem::take(&mut current));
        }
    }
    instructions
        .into_iter()
        .filter_map(|instruction| {
            let mut words = instruction.split_whitespace();
            let keyword = words.next()?;
            keyword
                .eq_ignore_ascii_case("RUN")
                .then(|| words.collect::<Vec<_>>().join(" "))
        })
        .collect()
}

/// Every `run` script in a workflow file.
fn workflow_scripts(yaml: &yaml_rust2::Yaml, scripts: &mut Vec<String>) {
    match yaml {
        yaml_rust2::Yaml::Hash(map) => {
            for (key, value) in map {
                if key.as_str() == Some("run")
                    && let Some(script) = value.as_str()
                {
                    scripts.push(script.to_owned());
                }
                workflow_scripts(value, scripts);
            }
        }
        yaml_rust2::Yaml::Array(items) => {
            for item in items {
                workflow_scripts(item, scripts);
            }
        }
        _ => {}
    }
}

/// The `run` scripts of each workflow file in `folder`. Only `.yml` and
/// `.yaml` files are workflows; an agentic workflow's `.md` source sits beside
/// its compiled `.lock.yml` and isn't YAML.
fn workflow_run_scripts(folder: &Path) -> Vec<(PathBuf, Vec<String>)> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).expect("the workflows folder reads") {
        let path = entry.expect("a workflow entry").path();
        if !matches!(
            path.extension().and_then(|extension| extension.to_str()),
            Some("yml" | "yaml")
        ) {
            continue;
        }
        let text = fs::read_to_string(&path).expect("the workflow reads");
        let mut scripts = Vec::new();
        for doc in yaml_rust2::YamlLoader::load_from_str(&text).expect("the workflow parses") {
            workflow_scripts(&doc, &mut scripts);
        }
        found.push((path, scripts));
    }
    found.sort();
    found
}

#[test]
fn the_restore_check_reads_only_yaml_workflows() {
    let scratch = Scratch::new("prepare-script", "workflow-files");
    fs::write(
        scratch.path("command.md"),
        "---\non: issue_comment\n---\n\n# Review\n\n`npm ci` restores packages.\n",
    )
    .expect("the agentic source is written");
    fs::write(
        scratch.path("command.lock.yml"),
        "jobs:\n  a:\n    steps:\n      - run: npm ci\n",
    )
    .expect("the lock file is written");
    fs::write(
        scratch.path("ci.yaml"),
        "jobs:\n  b:\n    steps:\n      - run: echo ok\n",
    )
    .expect("the workflow is written");
    assert_eq!(
        workflow_run_scripts(&scratch.0),
        [
            (scratch.path("ci.yaml"), vec!["echo ok".to_owned()]),
            (scratch.path("command.lock.yml"), vec!["npm ci".to_owned()]),
        ]
    );
}

/// The portal test image and the workflows restore the portal's packages only
/// through the portal step, so every restore uses the same registry rule.
#[test]
fn every_portal_restore_goes_through_the_portal_step() {
    let containerfile = fs::read_to_string(root().join("portal/Containerfile.test"))
        .expect("the portal test recipe reads");
    let runs = run_instructions(&containerfile);
    assert!(
        !runs.iter().any(|run| runs_npm_restore(run)),
        "portal/Containerfile.test restores npm packages itself: {runs:?}"
    );
    assert!(
        runs.iter()
            .any(|run| run.contains("xtask/ci/prepare.sh portal")),
        "portal/Containerfile.test doesn't run the portal step: {runs:?}"
    );
    for (path, scripts) in workflow_run_scripts(&root().join(".github/workflows")) {
        for script in scripts {
            assert!(
                !runs_npm_restore(&script),
                "{} restores npm packages itself: {script}",
                path.display()
            );
        }
    }
}

#[test]
fn the_restore_check_finds_npm_restores() {
    assert!(runs_npm_restore(
        "test -n \"$R\" && npm ci --registry=\"$R\""
    ));
    assert!(runs_npm_restore("cd portal; /usr/bin/npm install"));
    assert!(!runs_npm_restore("npm run build && npm test"));
    assert_eq!(
        run_instructions("FROM x\nRUN a && \\\n    npm ci\nCOPY a b\nRUN b\n"),
        ["a && npm ci", "b"]
    );
}
