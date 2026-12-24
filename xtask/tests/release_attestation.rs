//! Checks how the release publishes and signs the bill of materials: what the release workflow
//! asks of the release tool, what `rcr.toml` checks, and what `cargo xtask sbom` writes.

#[path = "support/scratch.rs"]
mod scratch;

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use scratch::Scratch;
use yaml_rust2::{Yaml, YamlLoader};

fn read(file: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(file);
    fs::read_to_string(path).expect("the file is readable")
}

fn workflow() -> Yaml {
    YamlLoader::load_from_str(&read(".github/workflows/release.yml"))
        .expect("the workflow parses")
        .remove(0)
}

fn config() -> toml::Table {
    toml::from_str(&read("rcr.toml")).expect("rcr.toml parses")
}

/// Runs the artifact check of `rcr.toml` on the files of release 1.2.3, with `extra` listed in the
/// inventory after them.
fn check(name: &str, extra: &[&str]) -> Output {
    let released = [
        "azure-double-1.2.3-aarch64-unknown-linux-musl-install.sh",
        "azure-double-1.2.3-aarch64-unknown-linux-musl.tar.gz",
        "azure-double-1.2.3-linux-amd64.tar.gz",
        "azure-double-1.2.3-linux-arm64.tar.gz",
        "azure-double-1.2.3-x86_64-unknown-linux-musl-install.sh",
        "azure-double-1.2.3-x86_64-unknown-linux-musl.tar.gz",
    ];
    let scratch = Scratch::new("release-artifact-check", name);
    // Each file is empty, so each has this checksum.
    let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    let mut sums = String::new();
    for file in released {
        fs::write(scratch.path(file), "").expect("the release file is written");
        writeln!(sums, "{empty}  {file}").expect("a string takes the line");
    }
    fs::write(scratch.path("SHA256SUMS"), sums).expect("the checksums are written");
    let assets: Vec<String> = released
        .iter()
        .chain(&["SHA256SUMS"])
        .chain(extra)
        .map(|file| format!("{{\"filename\":\"{file}\"}}"))
        .collect();
    fs::write(
        scratch.path("azure-double-1.2.3.assets.json"),
        format!("{{\"assets\":[{}]}}", assets.join(",")),
    )
    .expect("the inventory is written");

    let config = config();
    let command: Vec<String> = config["artifact-check-command"]
        .as_array()
        .expect("the check is a command")
        .iter()
        .map(|argument| {
            argument
                .as_str()
                .expect("each argument is text")
                .replace("{artifact-directory}", &scratch.path("").to_string_lossy())
                .replace("{release-version}", "1.2.3")
        })
        .collect();
    Command::new(&command[0])
        .args(&command[1..])
        .output()
        .expect("the check runs")
}

#[test]
fn accepts_the_release_files_with_the_bill_of_materials() {
    let output = check("with-sbom", &["azure-double.spdx.json"]);
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn fails_a_release_without_the_bill_of_materials() {
    let output = check("without-sbom", &[]);
    assert!(!output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("The inventory lists"));
}

#[test]
fn publishes_the_bill_of_materials_that_the_workflow_writes() {
    let config = config();
    let sbom = config["sbom"].as_str().expect("rcr.toml names the SBOM");
    let file = PathBuf::from(sbom);
    let name = file
        .file_name()
        .expect("the SBOM is a file")
        .to_string_lossy();
    let workflow = workflow();
    let steps = workflow["jobs"]["release-files"]["steps"]
        .as_vec()
        .expect("release-files has steps");
    assert!(steps.iter().any(|step| {
        step["run"]
            .as_str()
            .is_some_and(|run| run.contains("cargo xtask sbom") && run.contains(&*name))
    }));
    let package = config["package-command"]
        .as_array()
        .and_then(|command| command.last())
        .and_then(toml::Value::as_str)
        .expect("the package command runs a script");
    assert!(package.contains("artifact sbom\n"));
    assert!(package.contains("-d target/sbom\n"));
}

#[test]
fn only_the_release_job_can_sign() {
    let workflow = workflow();
    let jobs = workflow["jobs"].as_hash().expect("the workflow has jobs");
    for permission in ["id-token", "attestations"] {
        let signers: Vec<&str> = jobs
            .iter()
            .filter(|(_, job)| job["permissions"][permission].as_str() == Some("write"))
            .filter_map(|(name, _)| name.as_str())
            .collect();
        assert_eq!(signers, ["release"], "{permission}");
    }
}

/// Evaluates the `attestations` input for one event. It reads only the form `condition && 'kinds'
/// || ''`, and panics on any other, so a changed expression fails the test.
fn attestations(expression: &str, event: &str) -> String {
    let (condition, kinds) = expression
        .strip_prefix("${{ github.event_name == '")
        .and_then(|rest| rest.strip_suffix("' || '' }}"))
        .and_then(|rest| rest.split_once("' && '"))
        .unwrap_or_else(|| panic!("the test can't evaluate {expression}"));
    if condition == event {
        kinds.to_owned()
    } else {
        String::new()
    }
}

#[test]
fn signs_only_releases_built_from_the_commit_that_provenance_names() {
    let workflow = workflow();
    let expression = workflow["jobs"]["release"]["with"]["attestations"]
        .as_str()
        .expect("the release job asks for attestations");
    assert_eq!(
        attestations(expression, "workflow_dispatch"),
        "build-provenance sbom"
    );
    // The provenance of a next pre-release could name a later commit than the one it was built from.
    assert_eq!(attestations(expression, "workflow_run"), "");
}

#[test]
fn lists_what_this_build_ships() {
    let scratch = Scratch::new("sbom", "written");
    let file = scratch.path("out/azure-double.spdx.json");
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("sbom")
        .arg("--output")
        .arg(&file)
        .output()
        .expect("xtask runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let document: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(file).expect("the file is written"))
            .expect("the file is JSON");
    let purls: Vec<&str> = document["packages"]
        .as_array()
        .expect("the document lists packages")
        .iter()
        .filter_map(|package| package["externalRefs"][0]["referenceLocator"].as_str())
        .collect();
    for prefix in [
        "pkg:cargo/serde@",
        "pkg:npm/%40fluentui/",
        "pkg:generic/rust-std@",
        "pkg:generic/musl@",
    ] {
        assert!(
            purls.iter().any(|purl| purl.starts_with(prefix)),
            "{prefix}"
        );
    }
}

#[test]
fn needs_an_output_file_for_the_bill_of_materials() {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("sbom")
        .output()
        .expect("xtask runs");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--output <file>"));
}
