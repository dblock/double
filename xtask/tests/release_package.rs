//! Runs the release's package command, and checks what the release downloads.
#[path = "support/scratch.rs"]
mod scratch;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use scratch::Scratch;
use yaml_rust2::YamlLoader;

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

/// Runs the actual package command in a new repository, with `built` as the downloaded tree.
/// Without it, the tree of the repository's commit is written.
fn package(name: &str, built: Option<&str>) -> Output {
    let scratch = Scratch::new("release-package", name);
    let repository = &scratch.0;
    git(repository, &["init", "--quiet"]);
    git(
        repository,
        &["commit", "--quiet", "--allow-empty", "--message", "Release"],
    );
    let tree = git(repository, &["rev-parse", "HEAD^{tree}"]);
    let downloaded = scratch.path("target/built-tree");
    fs::create_dir_all(&downloaded).expect("the download directory is created");
    fs::write(downloaded.join("tree"), built.unwrap_or(&tree)).expect("the tree is written");
    let config = config();
    let argv: Vec<&str> = config["package-command"]
        .as_array()
        .expect("package-command is an array")
        .iter()
        .map(|argument| argument.as_str().expect("an argument"))
        .collect();
    command(argv[0], repository)
        .args(&argv[1..])
        .output()
        .expect("the package command runs")
}

#[test]
fn accepts_a_release_commit_with_the_tree_of_the_built_commit() {
    let output = package("same", None);
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn stops_a_release_commit_with_another_tree() {
    let other = "0123456789abcdef0123456789abcdef01234567";
    let output = package("other", Some(other));
    assert!(!output.status.success(), "{output:?}");
    let log = String::from_utf8_lossy(&output.stdout);
    assert!(
        log.contains(&format!("does not have tree {other}")),
        "{log}"
    );
}

#[test]
fn downloads_only_artifacts_that_every_run_uploads() {
    let source = fs::read_to_string(root().join(".github/workflows/release.yml"))
        .expect("the release workflow reads");
    let workflow = &YamlLoader::load_from_str(&source).expect("the workflow parses")[0];
    let uploaded: Vec<&str> = workflow["jobs"]["release-files"]["steps"]
        .as_vec()
        .expect("release-files has steps")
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
