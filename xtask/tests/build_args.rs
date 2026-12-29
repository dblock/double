//! Tests for `xtask/ci/build-args.sh`, which reads the Azure Linux base image from
//! `xtask/ci/azure-linux-image` and the Rust toolchain from `rust-toolchain.toml`.
//!
//! The script tests run it with `sh` on a checkout folder that each test writes, and on the
//! repository itself. The release test runs the release workflow's own step that reads the pins,
//! with Bash as GitHub runs it, against a commit from before the script existed. It then
//! resolves the `release-files` job's outputs and the release job's `toolchain` and `container`
//! inputs from the values the step wrote. It publishes nothing: the step runs in a scratch folder
//! and fetches from a local repository.
//!
//! Every process starts with a cleared environment that holds only `PATH`, `HOME`, and the test's
//! own variables.
#[path = "support/scratch.rs"]
mod scratch;
use scratch::Scratch;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use yaml_rust2::{Yaml, YamlLoader};

const SCRIPT: &str = "xtask/ci/build-args.sh";
const IMAGE: &str = "example.invalid/azurelinux/core:4@sha256:0123456789abcdef";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives in the workspace")
        .to_path_buf()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// `program` with a cleared environment that holds only `PATH` and `HOME`.
#[expect(
    clippy::disallowed_methods,
    reason = "the test harness owns its environment, arguments, and scratch directories"
)]
fn command(program: &str, scratch: &Scratch) -> Command {
    let mut command = Command::new(program);
    command
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", scratch.path("home"));
    command
}

/// Writes the two pin files into `dir`.
fn pins(dir: &Path, toolchain: &str, image: &str) {
    fs::create_dir_all(dir.join("xtask/ci")).expect("the pin folder is created");
    fs::write(dir.join("rust-toolchain.toml"), toolchain).expect("rust-toolchain.toml is written");
    fs::write(dir.join("xtask/ci/azure-linux-image"), image).expect("the image pin is written");
}

/// Runs the repository's script with `sh`, on the checkout `dir`.
fn read(scratch: &Scratch, dir: &Path) -> Output {
    command("sh", scratch)
        .arg(root().join(SCRIPT))
        .arg(dir)
        .output()
        .expect("sh runs")
}

#[test]
fn reads_a_channel_written_any_way_rust_toolchain_toml_allows_for_one_line() {
    let scratch = Scratch::new("build-args", "forms");
    let checkout = scratch.path("checkout");
    for toolchain in [
        "[toolchain]\nchannel = \"1.2.3\" # pinned\ncomponents = [\"clippy\"]\n",
        "[toolchain] # the pinned toolchain\r\nchannel='1.2.3'\r\n",
        "toolchain.channel = \"1.2.3\"\n",
        "[other]\nchannel = \"9.9.9\"\n\n[toolchain]\nprofile = \"minimal\"\nchannel = \"1.2.3\"\n",
        "[toolchain]\n\"channel\" = \"1.2.3\"\n",
        "[ 'toolchain' ] \nchannel = \"1.2.3\"\n",
        "\"toolchain\" . 'channel' = \"1.2.3\"\n",
    ] {
        let parsed: toml::Table = toolchain.parse().expect("the form is valid TOML");
        assert_eq!(parsed["toolchain"]["channel"].as_str(), Some("1.2.3"));
        pins(&checkout, toolchain, &format!("{IMAGE}\n"));
        let output = read(&scratch, &checkout);
        assert!(
            output.status.success(),
            "{toolchain:?}: {}",
            text(&output.stderr)
        );
        assert_eq!(
            text(&output.stdout),
            format!("AZURE_LINUX_IMAGE={IMAGE}\nRUST_TOOLCHAIN=1.2.3\n"),
            "{toolchain:?}"
        );
    }
}

#[test]
fn fails_without_a_channel_or_an_image() {
    let scratch = Scratch::new("build-args", "missing");
    let checkout = scratch.path("checkout");
    for (toolchain, image, error) in [
        (
            "[toolchain]\nprofile = \"minimal\"\n",
            IMAGE,
            "sets no toolchain.channel",
        ),
        (
            "[other]\nchannel = \"1.2.3\"\n",
            IMAGE,
            "sets no toolchain.channel",
        ),
        (
            "\"toolchain.channel\" = \"1.2.3\"\n",
            IMAGE,
            "sets no toolchain.channel",
        ),
        (
            "[toolchain.other]\nchannel = \"1.2.3\"\n",
            IMAGE,
            "sets no toolchain.channel",
        ),
        (
            "[toolchain]\nchannel = [\"1.2.3\"]\n",
            IMAGE,
            "toolchain.channel is not a one-line string",
        ),
        ("[toolchain]\nchannel = \"1.2.3\"\n", "\n", "names no image"),
    ] {
        pins(&checkout, toolchain, image);
        let output = read(&scratch, &checkout);
        assert!(!output.status.success(), "{toolchain:?} {image:?} passed");
        assert_eq!(text(&output.stdout), "", "{toolchain:?} {image:?}");
        assert!(
            text(&output.stderr).contains(error),
            "{toolchain:?} {image:?}: {}",
            text(&output.stderr)
        );
    }
}

/// Without an argument, the script reads the checkout that holds it, from any folder.
#[test]
fn reads_the_repository_pins() {
    let scratch = Scratch::new("build-args", "repository");
    fs::create_dir_all(scratch.path("home")).expect("the home folder is created");
    let output = command("sh", &scratch)
        .current_dir(scratch.path("home"))
        .arg(root().join(SCRIPT))
        .output()
        .expect("sh runs");
    assert!(output.status.success(), "{}", text(&output.stderr));
    let toolchain: toml::Table = fs::read_to_string(root().join("rust-toolchain.toml"))
        .expect("rust-toolchain.toml reads")
        .parse()
        .expect("rust-toolchain.toml parses");
    let channel = toolchain["toolchain"]["channel"]
        .as_str()
        .expect("the channel is a string");
    let image =
        fs::read_to_string(root().join("xtask/ci/azure-linux-image")).expect("the image pin reads");
    assert_eq!(
        text(&output.stdout),
        format!(
            "AZURE_LINUX_IMAGE={}\nRUST_TOOLCHAIN={channel}\n",
            image.trim()
        )
    );
}

/// Runs git in `dir` with a fixed identity, and fails with what it printed.
fn git(scratch: &Scratch, dir: &Path, args: &[&str]) -> String {
    let output = command("git", scratch)
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Build args test",
            "-c",
            "user.email=build-args@example.invalid",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {} failed: {}",
        args.join(" "),
        text(&output.stderr)
    );
    text(&output.stdout).trim().to_owned()
}

/// The value of a workflow expression that is the whole of `value`, such as
/// `${{ steps.build-args.outputs.RUST_TOOLCHAIN }}`, from `context`.
fn resolve(value: &Yaml, context: &HashMap<String, String>) -> String {
    let value = value.as_str().expect("the value is a string");
    let name = value
        .strip_prefix("${{")
        .and_then(|rest| rest.strip_suffix("}}"))
        .map_or_else(|| panic!("{value} is not one expression"), str::trim);
    context
        .get(name)
        .unwrap_or_else(|| panic!("{name} has no value"))
        .clone()
}

fn job<'a>(workflow: &'a Yaml, name: &str) -> &'a Yaml {
    let job = &workflow["jobs"][name];
    assert!(!job.is_badvalue(), "the release workflow has no {name} job");
    job
}

/// A repository whose `old` branch holds a commit with the pins but no script, and whose
/// `main` branch, the workflow's revision, adds the script and pins other values. Returns a clone
/// of only the older commit, as the build checkout, and the workflow's revision.
fn older_build_checkout(scratch: &Scratch) -> (PathBuf, String) {
    let origin = scratch.path("origin");
    fs::create_dir_all(&origin).expect("the origin is created");
    git(scratch, &origin, &["init", "--quiet"]);
    git(
        scratch,
        &origin,
        &["config", "uploadpack.allowAnySHA1InWant", "true"],
    );
    pins(
        &origin,
        "[toolchain]\nchannel = \"1.2.3\" # pinned\n",
        &format!("{IMAGE}\n"),
    );
    git(scratch, &origin, &["add", "--all"]);
    git(scratch, &origin, &["commit", "--quiet", "--message", "old"]);
    git(scratch, &origin, &["branch", "old"]);
    pins(
        &origin,
        "[toolchain]\nchannel = \"9.9.9\"\n",
        "example.invalid/newer:5\n",
    );
    fs::copy(root().join(SCRIPT), origin.join(SCRIPT)).expect("the script is copied");
    git(scratch, &origin, &["add", "--all"]);
    git(
        scratch,
        &origin,
        &["commit", "--quiet", "--message", "workflow"],
    );
    let workflow_sha = git(scratch, &origin, &["rev-parse", "HEAD"]);

    // The build checkout has only the older commit.
    let url = format!("file://{}", origin.display());
    git(
        scratch,
        &scratch.0,
        &[
            "clone",
            "--quiet",
            "--depth",
            "1",
            "--single-branch",
            "--branch",
            "old",
            &url,
            "workspace",
        ],
    );
    let workspace = scratch.path("workspace");
    assert!(!workspace.join(SCRIPT).exists());
    (workspace, workflow_sha)
}

/// A CI run for a push from before the script existed can finish after it merges, and GitHub then
/// runs the release workflow from the default branch on that older commit. The release
/// job still gets that commit's own toolchain and image.
#[test]
fn the_release_job_reads_the_pins_of_a_commit_that_has_no_script() {
    let scratch = Scratch::new("build-args", "release");
    fs::create_dir_all(scratch.path("home")).expect("the home folder is created");
    let (workspace, workflow_sha) = older_build_checkout(&scratch);

    let workflow = fs::read_to_string(root().join(".github/workflows/release.yml"))
        .expect("the release workflow reads");
    let workflow = &YamlLoader::load_from_str(&workflow).expect("the release workflow parses")[0];
    let release_files = job(workflow, "release-files");
    let step = release_files["steps"]
        .as_vec()
        .expect("the release-files job has steps")
        .iter()
        .find(|step| step["id"].as_str() == Some("build-args"))
        .expect("the release-files job has the build-args step");

    let github = HashMap::from([("github.workflow_sha".to_owned(), workflow_sha)]);
    let runner_temp = scratch.path("runner-temp");
    fs::create_dir_all(&runner_temp).expect("the runner's temporary folder is created");
    let github_output = scratch.path("github-output");
    fs::write(&github_output, "").expect("the output file is created");
    let mut bash = command("bash", &scratch);
    bash.current_dir(&workspace)
        .env("GITHUB_WORKSPACE", &workspace)
        .env("RUNNER_TEMP", &runner_temp)
        .env("GITHUB_OUTPUT", &github_output);
    if let Some(env) = step["env"].as_hash() {
        for (name, value) in env {
            bash.env(
                name.as_str().expect("an environment name"),
                resolve(value, &github),
            );
        }
    }
    let output = bash
        .args(["--noprofile", "--norc", "-eo", "pipefail", "-c"])
        .arg(step["run"].as_str().expect("the step runs a script"))
        .output()
        .expect("bash runs");
    assert!(
        output.status.success(),
        "the step failed: {}{}",
        text(&output.stdout),
        text(&output.stderr)
    );

    let steps: HashMap<String, String> = fs::read_to_string(&github_output)
        .expect("the step's outputs read")
        .lines()
        .map(|line| {
            let (name, value) = line.split_once('=').expect("a NAME=value line");
            (format!("steps.build-args.outputs.{name}"), value.to_owned())
        })
        .collect();
    let mut needs = HashMap::new();
    for name in ["container", "toolchain"] {
        needs.insert(
            format!("needs.release-files.outputs.{name}"),
            resolve(&release_files["outputs"][name], &steps),
        );
    }
    let release = job(workflow, "release");
    assert!(
        release["needs"].as_vec().is_some_and(|needs| needs
            .iter()
            .any(|job| job.as_str() == Some("release-files"))),
        "the release job doesn't wait for release-files, so it can't read its outputs"
    );
    assert_eq!(resolve(&release["with"]["toolchain"], &needs), "1.2.3");
    assert_eq!(resolve(&release["with"]["container"], &needs), IMAGE);
}
