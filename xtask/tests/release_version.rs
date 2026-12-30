//! Runs the release workflow's version selection and approval check, and the release
//! configuration's check of the released commit, with stand-ins for the release tool and `gh`.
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

/// Evaluates a condition of the approval job for a run. It panics on a term it doesn't know, so a
/// changed condition fails the test.
fn holds(condition: &str, event: &str, dry_run: bool) -> bool {
    condition.split(" && ").all(|term| match term {
        "github.event_name == 'workflow_dispatch'" => event == "workflow_dispatch",
        "!inputs.dry-run" => !dry_run,
        _ => panic!("the test can't evaluate {term}"),
    })
}

fn protection_step(approval: &Yaml) -> &Yaml {
    approval["steps"]
        .as_vec()
        .expect("the job has steps")
        .iter()
        .find(|step| step["id"].as_str() == Some("protection"))
        .expect("the job checks the environment")
}

#[test]
fn only_a_versioned_release_waits_for_a_second_person() {
    let jobs = jobs();
    let release = &jobs["release"];
    assert!(
        release["needs"]
            .as_vec()
            .expect("the release job needs other jobs")
            .iter()
            .any(|job| job.as_str() == Some("approval")),
        "the release job starts without the approval job"
    );
    // With a condition of its own, either job could run or skip whatever the approval says.
    assert!(release["if"].is_badvalue());
    let approval = &jobs["approval"];
    assert!(approval["if"].is_badvalue());
    // Either setting would let the release start after a failed check.
    assert!(approval["continue-on-error"].is_badvalue());
    assert!(protection_step(approval)["continue-on-error"].is_badvalue());
    assert_eq!(approval["needs"].as_str(), Some("release-files"));

    let (condition, protected, other) = approval["environment"]
        .as_str()
        .and_then(|expression| expression.strip_prefix("${{ "))
        .and_then(|rest| rest.strip_suffix("' }}"))
        .and_then(|rest| rest.split_once("' || '"))
        .and_then(|(rest, other)| {
            let (condition, protected) = rest.rsplit_once(" && '")?;
            Some((condition, protected, other))
        })
        .expect("the environment depends on the run");
    let check = protection_step(approval)["if"]
        .as_str()
        .expect("the check has a condition");
    // A run from workflow_run has no dry-run input, and GitHub reads a missing input as false.
    for (event, dry_run, waits) in [
        ("workflow_dispatch", false, true),
        ("workflow_dispatch", true, false),
        ("workflow_run", false, false),
    ] {
        let environment = if holds(condition, event, dry_run) {
            protected
        } else {
            other
        };
        let expected = if waits {
            "versioned-release"
        } else {
            "release"
        };
        assert_eq!(environment, expected, "{event}, dry run: {dry_run}");
        assert_eq!(holds(check, event, dry_run), waits, "{event}: {dry_run}");
    }
}

/// Runs the approval job's check with `gh` printing `environment`, or failing without one.
fn protection(name: &str, environment: Option<&str>) -> Output {
    let jobs = jobs();
    let scratch = Scratch::new("release-approval", name);
    let bin = scratch.path("bin");
    fs::create_dir_all(&bin).expect("the stand-in's directory");
    if let Some(environment) = environment {
        fs::write(scratch.path("reply"), environment).expect("the reply is written");
    }
    executable::write_executable(
        &bin.join("gh"),
        "#!/bin/sh\ntest \"$*\" = 'api repos/Azure/double/environments/versioned-release' && cat \"$RUNNER_TEMP/reply\"\n",
    );
    let check = protection_step(&jobs["approval"])["run"]
        .as_str()
        .expect("the step runs a script");
    bash(
        &scratch,
        &format!("PATH=\"$STAND_IN:$PATH\"\n{check}"),
        &[
            ("STAND_IN", &bin.display().to_string()),
            ("GITHUB_REPOSITORY", "Azure/double"),
        ],
    )
}

#[test]
fn a_versioned_release_stops_unless_its_environment_requires_a_second_person() {
    let reviewers = |bypass: bool, prevent: bool, people: &str| {
        format!(
            r#"{{"can_admins_bypass":{bypass},"protection_rules":[{{"type":"branch_policy"}},{{"type":"required_reviewers",
            "prevent_self_review":{prevent},"reviewers":[{people}]}}]}}"#
        )
    };
    let person = r#"{"type":"User"}"#;
    let output = protection("protected", Some(&reviewers(false, true, person)));
    assert!(output.status.success(), "{output:?}");

    for (name, environment) in [
        (
            "unprotected",
            r#"{"can_admins_bypass":false,"protection_rules":[]}"#.to_owned(),
        ),
        ("self-review", reviewers(false, false, person)),
        ("nobody", reviewers(false, true, "")),
        ("bypass", reviewers(true, true, person)),
        (
            "unknown-bypass",
            reviewers(false, true, person).replace("can_admins_bypass", "other"),
        ),
    ] {
        let output = protection(name, Some(&environment));
        assert!(!output.status.success(), "{name}: {output:?}");
        let message = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(message.contains("must require a reviewer"), "{message}");
    }
    let output = protection("unreadable", None);
    assert!(!output.status.success(), "{output:?}");
}

#[test]
fn the_package_command_stops_unless_head_is_the_commit_of_the_files() {
    let config: toml::Table = source("rcr.toml").parse().expect("rcr.toml is TOML");
    let command = config["package-command"].as_array().expect("a command");
    let command = command
        .last()
        .and_then(toml::Value::as_str)
        .expect("a script");
    let script = format!("git() {{ echo \"$HEAD\"; }}\n{command}");
    let other = "abcdef0123456789abcdef0123456789abcdef01";
    // The commit of a workflow_run is the one that CI tested, not GITHUB_SHA.
    for (event, sha) in [("workflow_dispatch", TESTED), ("workflow_run", other)] {
        let scratch = Scratch::new("release-head", event);
        fs::write(
            scratch.path("event"),
            format!("{{\"workflow_run\":{{\"head_sha\":\"{TESTED}\"}}}}"),
        )
        .expect("the event is written");
        for (head, code, expected) in [(TESTED, 0, ""), (other, 1, "but the files were built from")]
        {
            let output = bash(
                &scratch,
                &script,
                &[
                    ("GITHUB_EVENT_NAME", event),
                    ("GITHUB_SHA", sha),
                    ("HEAD", head),
                ],
            );
            let log = String::from_utf8_lossy(&output.stdout);
            assert_eq!(output.status.code(), Some(code), "{event}: {log}");
            assert!(log.contains(expected), "{event}: {log}");
        }
    }
}
