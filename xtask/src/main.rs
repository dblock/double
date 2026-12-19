//! Development tasks for the Azure Double workspace, run as `cargo xtask <task>`.

mod ai_scan;
mod artifact_check;
mod bench;
mod ci;
mod content;
mod deny;
mod dev_container;
mod flags;
mod guide_check;
mod image;
mod lint_fixtures;
mod lint_map;
mod notices;
mod package;
mod portal_assets;
mod release;
mod run;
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
  ai-scan        Run AI-Scan on every portal page in each theme; needs Node.js,
                 the portal's npm packages, and PORTAL_BROWSER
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
                 and name each step that fails
  deny           Check dependency licenses, bans, sources, and advisories
                 against deny.toml and print the advisory database commit.
                 --manifest-path <Cargo.toml> checks another manifest
  dev-container-pins [<file>]
                 Check that the version pins in .devcontainer/Containerfile,
                 or in <file>, and the release workflow's container match
                 the files CI reads them from
  flags [<root>] Check the feature flags against the workspace version and
                 the code that reads them, in this workspace or the one at
                 <root>; docs/design/feature-flags.md has the rules
  guide-check    Run each command in docs/getting-started.md, or in the given
                 guide, on a fresh Azure Linux 4 machine with Podman, and check
                 its output against the guide
  image [--dir <directory>]
                 Build the container image around the static Linux executable
                 for the engine's architecture, from the checked archive in
                 target/package or <directory>, save it as a gzip-compressed
                 docker-archive there, and add it to SHA256SUMS
  lint [--staged]
                 Run the lint steps of ci, which build no executable and run
                 no test: fmt, clippy, doc, lint-fixtures, lint-map, content,
                 and deny. --staged runs only the content rules, on the files
                 staged for the next commit
  lint-content [--staged]
                 Check that text files end with a newline, the wording of the
                 documentation, and that each script is on the allowed list,
                 in the tracked files, or with --staged in the staged files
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
                 --target aarch64-apple-darwin builds only the macOS archive
                 and SHA256SUMS, and --include <directory> --built-from
                 <commit> adds the other targets' files to the
                 x86_64-unknown-linux-musl build
  portal-assets  Build the static portal in portal/dist. --check builds it
                 and fails naming any file it adds, removes, or changes,
                 leaving portal/dist as it found it either way
  run            Manage one worktree's hermetic run (cargo xtask run for usage)";

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let task = args.next();
    let result = match task.as_ref().and_then(|task| task.to_str()) {
        Some("ai-scan") => ai_scan::run(),
        Some("artifact-check") => artifact_check::run(args),
        Some("bench") => bench::run(args),
        Some("ci") => {
            return ci::run(args).unwrap_or_else(|error| fail(&*error));
        }
        Some("deny") => deny::run(args),
        Some("image") => image::run(args),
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
        Some("portal-assets") => match args.next().as_deref().and_then(|arg| arg.to_str()) {
            None => portal_assets::run(),
            Some("--check") => portal_assets::check(),
            Some(other) => Err(format!("unknown portal-assets option: {other}").into()),
        },
        Some("run") => args
            .map(OsString::into_string)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|arg| format!("argument is not UTF-8: {}", arg.display()).into())
            .and_then(|args| run::command(&args)),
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
