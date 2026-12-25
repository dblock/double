//! Runs the release workflow's two checks of the portal's version with controlled files.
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

fn lock(top: &str, package: &str) -> Value {
    json!({
        "name": "azure-double-portal",
        "version": top,
        "packages": {"": {"name": "azure-double-portal", "version": package}}
    })
}

fn list(format: &str, version: &str) -> Value {
    json!({
        "bomFormat": "CycloneDX",
        "specVersion": format,
        "metadata": {"component": {"name": "portal", "version": version}}
    })
}

/// Runs the actual workflow step in a checkout that holds these portal files. Returns whether it
/// passed, and its log.
#[expect(
    clippy::disallowed_methods,
    reason = "the test harness supplies the workflow environment and scratch directories"
)]
fn check(name: &str, id: &str, files: &[(&str, &Value)]) -> (bool, String) {
    let workflow = workflow();
    let job = if id == "portal-version" {
        "source"
    } else {
        "release-files"
    };
    let script = step(&workflow, job, id)["run"]
        .as_str()
        .expect("the step runs a script");
    let scratch = Scratch::new("release-portal", name);
    fs::create_dir_all(scratch.path("portal")).expect("the portal directory is made");
    for (file, content) in files {
        fs::write(scratch.path(file), content.to_string()).expect("the file is written");
    }
    let output = Command::new("bash")
        .current_dir(&scratch.0)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", &scratch.0)
        .env("VERSION", BUILD)
        .env("LIST", scratch.path("portal.cdx.json"))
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

fn version(name: &str, package: &str, top: &str, inner: &str) -> (bool, String) {
    check(
        name,
        "portal-version",
        &[
            ("portal/package.json", &json!({"version": package})),
            ("portal/package-lock.json", &lock(top, inner)),
        ],
    )
}

fn listed(name: &str, format: &str, version: &str) -> (bool, String) {
    check(
        name,
        "portal-list",
        &[
            ("portal/package.json", &json!({"version": BUILD})),
            ("portal.cdx.json", &list(format, version)),
        ],
    )
}

#[test]
fn a_build_whose_portal_files_have_its_version_passes() {
    assert_eq!(
        version("current", BUILD, BUILD, BUILD),
        (true, String::new())
    );
}

#[test]
fn a_build_whose_package_keeps_the_manifest_version_fails() {
    let (passed, log) = version("package", "0.1.1", BUILD, BUILD);
    assert!(!passed, "{log}");
    assert_eq!(
        log,
        format!("::error::portal/package.json doesn't have version {BUILD}.\n")
    );
}

#[test]
fn a_build_whose_lockfile_keeps_the_manifest_version_in_either_place_fails() {
    for (name, top, inner) in [("top", "0.1.1", BUILD), ("inner", BUILD, "0.1.1")] {
        let (passed, log) = version(name, BUILD, top, inner);
        assert!(!passed, "{name}: {log}");
        assert_eq!(
            log,
            format!(
                "::error::portal/package-lock.json doesn't have version {BUILD} in both places.\n"
            ),
            "{name}"
        );
    }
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
fn a_list_with_the_manifest_version_fails() {
    let (passed, log) = listed("stale", "1.5", "0.1.1");
    assert!(!passed, "{log}");
    assert_eq!(
        log,
        format!("::error::npm listed the portal at 0.1.1, and portal/package.json has {BUILD}.\n")
    );
}

/// The version check needs the version that `rcr set-version next` wrote, and npm must be the
/// pinned one when it writes the list.
#[test]
fn the_checks_run_after_what_they_check() {
    let workflow = workflow();
    let position = |job: &str, find: &dyn Fn(&Yaml) -> bool| {
        workflow["jobs"][job]["steps"]
            .as_vec()
            .expect("the job has steps")
            .iter()
            .position(find)
            .unwrap_or_else(|| panic!("{job} lacks a step"))
    };
    let runs = |text: &'static str| {
        move |step: &Yaml| step["run"].as_str().is_some_and(|run| run.contains(text))
    };
    let id = |id: &'static str| move |step: &Yaml| step["id"].as_str() == Some(id);
    assert!(
        position("source", &runs("set-version next")) < position("source", &id("portal-version"))
    );
    let node = position("release-files", &|step: &Yaml| {
        step["uses"]
            .as_str()
            .is_some_and(|uses| uses.starts_with("actions/setup-node@"))
    });
    let files = workflow["jobs"]["release-files"]["steps"]
        .as_vec()
        .expect("the job has steps");
    let pinned = files[node]["with"]["node-version"]
        .as_str()
        .expect("the Node.js version is text");
    assert_eq!(pinned.split('.').count(), 3, "{pinned} must be exact");
    let npm = position("release-files", &runs("npm sbom"));
    assert!(node < npm);
    assert!(npm < position("release-files", &id("portal-list")));
}
