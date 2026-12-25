//! Development tasks for the Azure Double workspace, run as `cargo xtask <task>`.
//!
//! The [xtask page](https://github.com/Azure/double/blob/main/docs/xtask.md) describes each task. `src/ci.rs` runs the standard CI suite,
//! which the [CI workflow](https://github.com/Azure/double/blob/main/.github/workflows/ci.yml) runs on every pull request. `src/run.rs`
//! gives each check a [hermetic run](https://github.com/Azure/double/blob/main/docs/hermetic-runs.md) whose Podman resources and
//! directories cleanup removes without touching anything else.

mod acceptance_suite;
mod ai_scan;
mod artifact_check;
mod bench;
mod ci;
mod cli_guide;
mod client_endpoints;
mod content;
mod contoso_sample;
mod coverage;
mod crate_table;
mod deny;
mod dev_container;
mod engine;
#[cfg(all(test, unix))]
#[path = "../tests/support/executable.rs"]
mod executable;
mod factory_windows;
mod flags;
mod guide_check;
mod hooks;
mod image;
mod input_cache;
mod lint_fixtures;
mod lint_map;
mod moment;
mod notices;
mod operations;
mod package;
mod pages;
mod portal_assets;
mod release;
mod run;
mod rust_files;
mod rust_modules;
mod sample;
mod sample_infra;
mod sbom;
#[cfg(test)]
#[path = "../tests/support/scratch.rs"]
mod scratch;
mod version;
mod verus;
mod workspace_lints;

use std::env;
use std::error::Error;
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::Path;
use std::process::{ExitCode, Output};

const USAGE: &str = "\
Usage: cargo xtask <task>

Tasks:
  acceptance-suite <suite> [--executable <file> |
                   --azure <subscription> --test-tenant <tenant-id>]
                 Build an acceptance suite's images with Podman and run the
                 acceptance check and its control run on them, or run the
                 suite's client tests against Azure
  ai-scan        Run AI-Scan on every portal page in each theme; needs Node.js,
                 the portal's npm packages, and Microsoft Edge
  artifact-check Install the release in a clean Azure Linux 4 container with
                 Podman and check the CLI and each listener, and check
                 every file against SHA256SUMS. It runs the Linux build
                 for the engine's architecture.
                 --dir <directory>, --version <version>
  bench          Time the startup and requests of an optimized azure-double
                 and the state store's operations, and print a summary.
                 --exe <path> times another build, --samples <count> sets
                 the samples per measurement (default 100)
  ci             Run every check that continuous integration runs, in order,
                 and name each step that fails. --groups <names> runs only
                 the steps of the groups that it names, from tests, factory,
                 lint and portal
  client-endpoints
                 Run released Azure clients against a plain-HTTP stand-in in
                 a Podman pod with no network, and compare each outcome with
                 tests/acceptance/client-endpoints/cases.json.
                 --pip-index-url <url>, --nuget-source <source>,
                 --build-option <option> (repeatable),
                 --output-directory <directory>
  contoso-sample Sign both users in to the Contoso Expenses sample in
                 Microsoft Edge and check Adele's sign-out, then check that
                 startup stops on a busy port or a missing package, with
                 Podman, offline.
                 --browser-image <image> --sample-image <image>
                 [--output-directory <directory>]
  coverage [--check | --refresh] [<root>]
                 Write the operations table of each service page, and the
                 counts of each API on the services page, from the pinned
                 REST specifications, the routes that name their
                 operations, and the test markers. --check fails on a stale
                 table or a disagreement; --refresh reads the operations
                 snapshot again from the specs repository
  deny           Check dependency licenses, bans, sources, and advisories
                 against deny.toml and print the advisory database commit.
                 --manifest-path <Cargo.toml> checks another manifest
  dev-container-pins [<file>]
                 Check that the rustup and cargo-deny pins in
                 .devcontainer/Containerfile,
                 factory/checks/acceptance/Containerfile, and
                 samples/contoso-dotnet/.devcontainer/Containerfile, or in
                 <file>, match xtask/ci/prepare.sh, and that the release
                 workflow names one rust-crate-release revision
  factory-windows [--out-dir <directory>]
                 Build runner, agent-dispatch, prompts, and acceptance for
                 x86_64-pc-windows-gnu in the dev container image, and write
                 each .exe and the runtime notices to target/factory-windows
                 in the workspace, or to <directory>
  flags [<root>] Check the feature flags against the workspace version and
                 the code that reads them, in this workspace or the one at
                 <root>; docs/design/feature-flags.md has the rules
  guide-check    Run each command in docs/building.md, or in the given
                 guide, on a fresh Azure Linux 4 machine with Podman, and check
                 its output against the guide
  hooks          Turn on the pre-commit hook for this clone and its
                 worktrees, unless it has a hook path or hook of its own
  image [--dir <directory>]
                 Build the container image around the static Linux executable
                 for the engine's architecture, from the checked archive in
                 target/package or <directory>, save it as a gzip-compressed
                 docker-archive there, and add it to SHA256SUMS
  input-cache <directory> [crates] [deny] [npm] [system]
                 Download the locked crates, the pinned cargo-deny releases
                 and the advisory database, the portal's npm packages, and
                 the system packages of an isolated run into a cache that
                 DOUBLE_INPUT_CACHE names, with this account's Cargo, Git,
                 and npm settings and the image's package repositories.
                 --manifest-path <Cargo.toml> reads another workspace
  lint [--staged]
                 Run the lint steps of ci, which build no executable and run
                 no test: fmt, clippy, doc, lint-fixtures, lint-map, content,
                 coverage, and deny. --staged runs only the content rules,
                 on the files staged for the next commit
  lint-content [--staged]
                 Check that text files end with a newline, the wording of the
                 documentation, and that each script is on the allowed list,
                 in the tracked files, or with --staged in the staged files.
                 The full check also fails on a stale generated page
  lint-fixtures  Check that Clippy reports exactly the expected lints for each
                 fixture in tests/lint-fixtures
  lint-map [<file>]
                 Check that the guideline-to-lint map in the contribution-review
                 Rust reference, or in <file>, lists exactly the lints in
                 [workspace.lints] and that no link in the review checklist's
                 Source column also appears in the map's Source column
  notices        Write THIRD-PARTY-NOTICES.txt and portal/dist/notices.txt
                 from the portal's notices and the dependency graph.
                 --check fails when either committed file is stale
  package        Build the release installer, archive, and SHA256SUMS in
                 target/package, or in --out-dir <directory>.
                 --merge <directory> --merge <directory> combines the
                 checked files of each static build into one release
                 with one SHA256SUMS, without rebuilding
  pages [--check] [<root>]
                 Write each documentation page that is generated from its
                 sources, such as docs/client-endpoints.md from
                 tests/acceptance/client-endpoints/cases.json, the crate
                 table of docs/architecture.md from each crate's Cargo.toml,
                 and each table that a service page takes from the YAML file
                 beside it. --check, and lint-content, fail on a page that
                 differs from what its sources give
  portal-assets  Build the static portal in portal/dist. --check builds it
                 and fails naming any file it adds, removes, or changes,
                 leaving portal/dist as it found it either way. It also
                 fails on a stale built file under portal/extensions
  run            Manage one worktree's hermetic run (cargo xtask run for usage)
  sbom --output <file>
                 List the libraries that a release links and no lockfile
                 names, for its bill of materials
  sample <name> build|test|run|infra
                 Build the dev container image of a sample, or build it and
                 run the sample's tests in it with no network, with Podman.
                 infra compiles the sample's Bicep file with the Bicep CLI
                 and checks what it declares. samples/<name> names the
                 sample, and the Samples workflow runs each one
  version        Print the version that a build of this checkout reports and
                 that names its release files; docs/releases.md has the rule
  verus [--list-manifests]
                 Verify the listed Rust functions offline.
                 See docs/local-checks.md for the pinned tools and setup.
                 --list-manifests prints each listed proof's manifest,
                 read as the check reads the list, and verifies nothing";

#[expect(
    clippy::disallowed_methods,
    reason = "tooling reads its configuration from its own command line and environment"
)]
fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let task = args.next();
    let result = match task.as_ref().and_then(|task| task.to_str()) {
        Some("acceptance-suite") => {
            return acceptance_suite::run(args).unwrap_or_else(|error| fail(&*error));
        }
        Some("ai-scan") => ai_scan::run(),
        Some("artifact-check") => artifact_check::run(args),
        Some("bench") => bench::run(args),
        Some("ci") => {
            return ci::run(args).unwrap_or_else(|error| fail(&*error));
        }
        Some("client-endpoints") => {
            return client_endpoints::run(args).unwrap_or_else(|error| fail(&*error));
        }
        Some("contoso-sample") => return contoso_sample::run(args),
        Some("coverage") => coverage::run(args),
        Some("deny") => deny::run(args),
        Some("factory-windows") => factory_windows::run(args),
        Some("hooks") => hooks::run(args),
        Some("image") => image::run(args),
        Some("input-cache") => input_cache::run(args),
        Some("dev-container-pins") => match (args.next(), args.next()) {
            (containerfile, None) => dev_container::run(containerfile.as_deref().map(Path::new)),
            (_, Some(_)) => Err(USAGE.into()),
        },
        Some("flags") => match (args.next(), args.next()) {
            (root, None) => flags::run(root.as_deref().map(Path::new)),
            (_, Some(_)) => Err(USAGE.into()),
        },
        Some("guide-check") => guide_check::run(args),
        Some("lint") => ci::lint(args),
        Some("lint-content") => content::run(args),
        Some("lint-fixtures") => lint_fixtures::run(),
        Some("lint-map") => match (args.next(), args.next()) {
            (reference, None) => lint_map::run(reference.as_deref().map(Path::new)),
            (_, Some(_)) => Err(USAGE.into()),
        },
        Some("notices") => notices::run(args),
        Some("package") => package::run(args),
        Some("pages") => pages::run(args),
        Some("portal-assets") => match args.next().as_deref().and_then(|arg| arg.to_str()) {
            None => portal_assets::run(),
            Some("--check") => portal_assets::check(),
            Some(other) => Err(format!("unknown portal-assets option: {other}").into()),
        },
        Some("sbom") => sbom::run(args),
        Some("run") => args
            .map(OsString::into_string)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|arg| format!("argument is not UTF-8: {}", arg.display()).into())
            .and_then(|args| run::command(&args)),
        Some("sample") => sample::run(args),
        Some("version") => version::run(args),
        Some("verus") => verus::run(args),
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => fail(&*error),
    }
}

fn fail(error: &dyn Error) -> ExitCode {
    // The exit code reports the failure even when standard error is closed.
    let _ = writeln!(io::stderr(), "{error}");
    ExitCode::FAILURE
}

fn workspace_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the xtask crate sits in the workspace root")
}

/// The pinned Azure Linux 4 image that `xtask/ci/azure-linux-image` names.
fn azure_linux_image() -> &'static str {
    include_str!("../ci/azure-linux-image").trim()
}

/// The Rust version that `toolchain`, the text of `rust-toolchain.toml`, pins.
fn toolchain_channel(toolchain: &str) -> Result<String, Box<dyn Error>> {
    let toolchain: toml::Table = toml::from_str(toolchain)
        .map_err(|error| format!("could not parse rust-toolchain.toml: {error}"))?;
    let channel = toolchain
        .get("toolchain")
        .and_then(|table| table.get("channel"))
        .and_then(toml::Value::as_str)
        .ok_or("rust-toolchain.toml has no toolchain.channel")?;
    Ok(channel.to_owned())
}

#[expect(
    clippy::disallowed_methods,
    reason = "tooling reads its configuration from its own command line and environment"
)]
fn cargo() -> OsString {
    env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}

/// Returns the standard output of a command that succeeded, or an error with
/// its status and standard error.
fn succeeded(output: Output, command: &str) -> Result<String, Box<dyn Error>> {
    if output.status.success() {
        Ok(String::from_utf8(output.stdout)?)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!("{command} failed with {}:\n{stderr}", output.status).into())
    }
}
