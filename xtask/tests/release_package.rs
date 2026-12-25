//! Runs the release's package command, and checks what the release downloads.
#[path = "support/scratch.rs"]
mod scratch;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use scratch::Scratch;
use yaml_rust2::{Yaml, YamlLoader};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives in the workspace")
        .to_path_buf()
}

fn config() -> toml::Table {
    let source = fs::read_to_string(root().join("rcr.toml")).expect("rcr.toml reads");
    source.parse().expect("rcr.toml is TOML")
}

/// A command with only the search path of the test's environment.
#[expect(
    clippy::disallowed_methods,
    reason = "the test harness needs the search path for Bash and Git"
)]
fn command(program: &str, repository: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .current_dir(repository)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", repository)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid");
    command
}

fn git(repository: &Path, arguments: &[&str]) -> String {
    let output = command("git", repository)
        .args(arguments)
        .output()
        .expect("git runs");
    assert!(output.status.success(), "git {arguments:?}: {output:?}");
    String::from_utf8(output.stdout).expect("git prints text")
}

fn workflow() -> Yaml {
    let source = fs::read_to_string(root().join(".github/workflows/release.yml"))
        .expect("the release workflow reads");
    let mut documents = YamlLoader::load_from_str(&source).expect("the workflow parses");
    documents.remove(0)
}

fn release_files_steps(workflow: &Yaml) -> &[Yaml] {
    workflow["jobs"]["release-files"]["steps"]
        .as_vec()
        .expect("release-files has steps")
}

/// A new repository with one commit.
fn repository(name: &str) -> Scratch {
    let scratch = Scratch::new("release-package", name);
    git(&scratch.0, &["init", "--quiet"]);
    git(
        &scratch.0,
        &["commit", "--quiet", "--allow-empty", "--message", "Release"],
    );
    scratch
}

/// Runs the actual workflow step that writes the built-tree artifact, and puts its file where
/// the release downloads it.
fn write_built_tree(scratch: &Scratch) {
    let workflow = workflow();
    let script = release_files_steps(&workflow)
        .iter()
        .find(|step| step["name"].as_str() == Some("Write the tree of the built commit"))
        .and_then(|step| step["run"].as_str())
        .expect("release-files writes the tree");
    let output = command("bash", &scratch.0)
        .env("RUNNER_TEMP", scratch.path("runner"))
        .args(["-euo", "pipefail", "-c"])
        .arg(format!("mkdir \"$RUNNER_TEMP\"\n{script}"))
        .output()
        .expect("the step runs");
    assert!(output.status.success(), "{output:?}");
    let downloaded = scratch.path("target/built-tree");
    fs::create_dir_all(&downloaded).expect("the download directory is created");
    fs::copy(
        scratch.path("runner/built-tree/tree"),
        downloaded.join("tree"),
    )
    .expect("the step wrote the tree");
}

/// Runs the actual package command in the repository.
fn package(scratch: &Scratch) -> Output {
    let config = config();
    let argv: Vec<&str> = config["package-command"]
        .as_array()
        .expect("package-command is an array")
        .iter()
        .map(|argument| argument.as_str().expect("an argument"))
        .collect();
    command(argv[0], &scratch.0)
        .args(&argv[1..])
        .output()
        .expect("the package command runs")
}

#[test]
fn accepts_a_release_commit_with_the_tree_of_the_built_commit() {
    let scratch = repository("same");
    write_built_tree(&scratch);
    let output = package(&scratch);
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn stops_a_release_commit_with_another_tree() {
    let scratch = repository("other");
    write_built_tree(&scratch);
    fs::write(scratch.path("source"), "changed").expect("the file is written");
    git(&scratch.0, &["add", "source"]);
    git(&scratch.0, &["commit", "--quiet", "--message", "Change"]);
    let output = package(&scratch);
    assert!(!output.status.success(), "{output:?}");
    let log = String::from_utf8_lossy(&output.stdout);
    assert!(log.contains("does not have tree"), "{log}");
}

#[test]
fn stops_a_release_without_the_built_tree() {
    let output = package(&repository("missing"));
    assert!(!output.status.success(), "{output:?}");
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(log.contains("target/built-tree/tree"), "{log}");
}

#[test]
fn downloads_only_artifacts_that_every_run_uploads() {
    let workflow = workflow();
    let uploaded: Vec<&str> = release_files_steps(&workflow)
        .iter()
        .filter(|step| step["if"].is_badvalue())
        .filter(|step| {
            step["uses"]
                .as_str()
                .is_some_and(|uses| uses.starts_with("actions/upload-artifact@"))
        })
        .filter_map(|step| step["with"]["name"].as_str())
        .collect();
    let config = config();
    let downloads: Vec<&str> = config["download"]
        .as_array()
        .expect("rcr.toml downloads artifacts")
        .iter()
        .map(|download| download["artifact"].as_str().expect("an artifact name"))
        .collect();
    assert!(downloads.contains(&"release-files"), "{downloads:?}");
    for artifact in downloads {
        assert!(uploaded.contains(&artifact), "{artifact}: {uploaded:?}");
    }
}
