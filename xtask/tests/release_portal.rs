//! Runs the release workflow's check of the portal's list with controlled files.
#[path = "support/scratch.rs"]
mod scratch;

use std::fs;
use std::path::Path;
use std::process::Command;

use scratch::Scratch;
use serde_json::{Value, json};
use yaml_rust2::{Yaml, YamlLoader};

const BUILD: &str = "0.1.1-next.3";

fn workflow() -> Yaml {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives in the workspace");
    let source = fs::read_to_string(root.join(".github/workflows/release.yml"))
        .expect("the release workflow reads");
    YamlLoader::load_from_str(&source)
        .expect("the workflow parses")
        .remove(0)
}

fn step<'a>(workflow: &'a Yaml, job: &str, id: &str) -> &'a Yaml {
    workflow["jobs"][job]["steps"]
        .as_vec()
        .expect("the job has steps")
        .iter()
        .find(|step| step["id"].as_str() == Some(id))
        .unwrap_or_else(|| panic!("{job} has no step {id}"))
}

fn list(format: &str, version: &str) -> Value {
    json!({
        "bomFormat": "CycloneDX",
        "specVersion": format,
        "metadata": {"component": {"name": "portal", "version": version}}
    })
}

/// Runs the actual workflow step on this list. Returns whether it passed, and its log.
#[expect(
    clippy::disallowed_methods,
    reason = "the test harness supplies the workflow environment and scratch directories"
)]
fn listed(name: &str, format: &str, version: &str) -> (bool, String) {
    let workflow = workflow();
    let script = step(&workflow, "release-files", "portal-list")["run"]
        .as_str()
        .expect("the step runs a script");
    let scratch = Scratch::new("release-portal", name);
    let file = scratch.path("portal.cdx.json");
    fs::write(&file, list(format, version).to_string()).expect("the file is written");
    let output = Command::new("bash")
        .current_dir(&scratch.0)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", &scratch.0)
        .env("AZURE_DOUBLE_VERSION", BUILD)
        .env("LIST", file)
        .args(["--noprofile", "--norc", "-eo", "pipefail", "-c", script])
        .output()
        .expect("Bash runs");
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), log)
}

#[test]
fn a_list_in_a_merged_format_with_the_build_version_passes() {
    for format in ["1.4", "1.5", "1.6"] {
        assert_eq!(
            listed(format, format, BUILD),
            (true, String::new()),
            "{format}"
        );
    }
}

#[test]
fn a_list_in_a_format_the_release_tool_does_not_merge_fails() {
    for format in ["1.3", "1.7"] {
        let (passed, log) = listed(format, format, BUILD);
        assert!(!passed, "{format}: {log}");
        assert_eq!(
            log,
            format!(
                "::error::npm wrote CycloneDX {format}, and the release tool merges 1.4 through \
                 1.6.\n"
            )
        );
    }
}

#[test]
fn a_list_with_another_version_fails() {
    let (passed, log) = listed("stale", "1.5", "0.1.1");
    assert!(!passed, "{log}");
    assert_eq!(
        log,
        format!("::error::npm listed the portal at 0.1.1, and the release is {BUILD}.\n")
    );
}

/// npm must be the pinned one, and the portal's files must have the release's version, when npm
/// writes the list.
#[test]
fn the_list_is_written_after_what_it_needs_and_checked_afterwards() {
    let workflow = workflow();
    let files = workflow["jobs"]["release-files"]["steps"]
        .as_vec()
        .expect("the job has steps");
    let position = |find: &dyn Fn(&Yaml) -> bool| {
        files
            .iter()
            .position(find)
            .expect("release-files has the step")
    };
    let node = position(&|step: &Yaml| {
        step["uses"]
            .as_str()
            .is_some_and(|uses| uses.starts_with("actions/setup-node@"))
    });
    let pinned = files[node]["with"]["node-version"]
        .as_str()
        .expect("the Node.js version is text");
    assert_eq!(pinned.split('.').count(), 3, "{pinned} must be exact");
    let npm = position(&|step: &Yaml| {
        step["run"]
            .as_str()
            .is_some_and(|run| run.contains("npm sbom"))
    });
    assert!(node < npm);
    let script = files[npm]["run"].as_str().expect("the step runs a script");
    let version = script
        .find("npm version \"$AZURE_DOUBLE_VERSION\" --no-git-tag-version")
        .expect("the step sets the portal's version");
    assert!(
        version
            < script
                .find("npm sbom")
                .expect("the step lists the packages")
    );
    assert!(npm < position(&|step: &Yaml| step["id"].as_str() == Some("portal-list")));
}
