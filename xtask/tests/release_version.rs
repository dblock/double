//! Runs the release workflow's version selection and the release configuration's check of the
//! released commit, with a stand-in for the release tool.
#![cfg(unix)]

#[path = "support/executable.rs"]
mod executable;
#[path = "support/scratch.rs"]
mod scratch;

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use scratch::Scratch;
use yaml_rust2::{Yaml, YamlLoader};

const TESTED: &str = "0123456789abcdef0123456789abcdef01234567";

fn source(path: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives in the workspace");
    fs::read_to_string(root.join(path)).expect("the file reads")
}

fn jobs() -> Yaml {
    let workflow = source(".github/workflows/release.yml");
    YamlLoader::load_from_str(&workflow).expect("the workflow parses")[0]["jobs"].clone()
}

/// Runs `script` with Bash as Actions does, with only the environment that the test gives it.
#[expect(
    clippy::disallowed_methods,
    reason = "the test harness supplies the workflow environment"
)]
fn bash(scratch: &Scratch, script: &str, env: &[(&str, &str)]) -> Output {
    Command::new("bash")
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("RUNNER_TEMP", &scratch.0)
        .env("GITHUB_OUTPUT", scratch.path("output"))
        .env("GITHUB_EVENT_PATH", scratch.path("event"))
        .envs(env.iter().copied())
        .args([
            "--noprofile",
            "--norc",
            "-euo",
            "pipefail",
            "-c",
            script,
            "bash",
        ])
        .output()
        .expect("Bash runs")
}

/// What the `source` job selects for an event with the `version` input, or its message.
fn selected(event: &str, version: &str) -> Result<String, String> {
    let jobs = jobs();
    let step = jobs["source"]["steps"]
        .as_vec()
        .expect("the job has steps")
        .iter()
        .find(|step| step["id"].as_str() == Some("source"))
        .expect("the job selects the version");
    let scratch = Scratch::new("release-version", event);
    fs::create_dir_all(scratch.path("rcr/bin")).expect("the tool's directory");
    executable::write_executable(
        &scratch.path("rcr/bin/rcr"),
        "#!/bin/sh\ntest \"$*\" = 'channel next' && echo '{\"version\":\"0.1.1-next.176\"}'\n",
    );
    let output = bash(
        &scratch,
        step["run"].as_str().expect("the step runs a script"),
        &[
            ("EVENT_NAME", event),
            ("VERSION", version),
            ("TESTED", TESTED),
        ],
    );
    if output.status.success() {
        Ok(fs::read_to_string(scratch.path("output")).expect("the selection is written"))
    } else {
        assert!(!scratch.path("output").exists(), "nothing is selected");
        Err(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

#[test]
fn a_dispatch_releases_only_the_stable_version_it_gives() {
    assert_eq!(
        selected("workflow_dispatch", "1.20.0"),
        Ok(format!("tested={TESTED}\nversion=1.20.0\n"))
    );
    for wrong in [
        "",
        "next",
        "v1.2.0",
        "1.2",
        "01.2.0",
        "1.2.0-rc.1",
        "1.2.0\nx",
    ] {
        let message = selected("workflow_dispatch", wrong).expect_err(wrong);
        assert!(message.contains("must be a stable version"), "{message}");
    }
}

#[test]
fn a_channel_build_takes_the_channels_next_version() {
    assert_eq!(
        selected("workflow_run", ""),
        Ok(format!("tested={TESTED}\nversion=0.1.1-next.176\n"))
    );
}

#[test]
fn every_job_uses_the_selected_commit_and_version() {
    let jobs = jobs();
    let version = Some("${{ needs.source.outputs.version }}");
    for job in ["linux-arm64-files", "linux-x86-64-files", "release-files"] {
        assert_eq!(jobs[job]["env"]["AZURE_DOUBLE_VERSION"].as_str(), version);
        assert_eq!(
            jobs[job]["steps"][0]["with"]["ref"].as_str(),
            Some("${{ needs.source.outputs.tested }}"),
            "{job}"
        );
    }
    assert_eq!(jobs["release"]["with"]["version"].as_str(), version);
}

#[test]
fn the_package_command_stops_unless_head_is_the_commit_of_the_files() {
    let config: toml::Table = source("rcr.toml").parse().expect("rcr.toml is TOML");
    let command = config["package-command"].as_array().expect("a command");
    let command = command
        .last()
        .and_then(toml::Value::as_str)
        .expect("a script");
    let script =
        format!("git() {{ echo \"$HEAD\"; }}\ncurl() {{ echo downloads; exit 3; }}\n{command}");
    let other = "abcdef0123456789abcdef0123456789abcdef01";
    // The commit of a workflow_run is the one that CI tested, not GITHUB_SHA.
    for (event, sha) in [("workflow_dispatch", TESTED), ("workflow_run", other)] {
        let scratch = Scratch::new("release-head", event);
        fs::write(
            scratch.path("event"),
            format!("{{\"workflow_run\":{{\"head_sha\":\"{TESTED}\"}}}}"),
        )
        .expect("the event is written");
        for (head, code, expected) in [
            (TESTED, 3, "downloads"),
            (other, 1, "but the files were built from"),
        ] {
            let output = bash(
                &scratch,
                &script,
                &[
                    ("GITHUB_EVENT_NAME", event),
                    ("GITHUB_SHA", sha),
                    ("GITHUB_TOKEN", "fictional-token"),
                    ("GITHUB_API_URL", "https://api.example.invalid"),
                    ("GITHUB_REPOSITORY", "example/double"),
                    ("GITHUB_RUN_ID", "1"),
                    ("HEAD", head),
                ],
            );
            let log = String::from_utf8_lossy(&output.stdout);
            assert_eq!(output.status.code(), Some(code), "{event}: {log}");
            assert!(log.contains(expected), "{event}: {log}");
        }
    }
}
