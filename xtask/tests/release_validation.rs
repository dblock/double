//! Runs the release workflow's CI requirement with controlled GitHub API responses.
#[path = "support/scratch.rs"]
mod scratch;
#[path = "support/workflow_step.rs"]
mod workflow_step;

use scratch::Scratch;
use serde_json::{Value, json};
use workflow_step::{Response, StepRun, run_step, workflow};

const RELEASE: &str = ".github/workflows/release.yml";

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

fn ci_run(status: &str, conclusion: &Value) -> Value {
    json!({
        "id": 123,
        "head_sha": SHA,
        "head_branch": "main",
        "head_repository": {"full_name": "example/double"},
        "event": "push",
        "path": ".github/workflows/ci.yml",
        "status": status,
        "conclusion": conclusion
    })
}

fn passed_run() -> Value {
    ci_run("completed", &json!("success"))
}

fn response(status: u8, body: &str) -> Response {
    Response {
        status,
        body: body.to_owned(),
        seconds: 0,
    }
}

/// A successful response that lists `runs`.
fn listing(runs: &[Value]) -> Response {
    response(0, &json!({"workflow_runs": runs}).to_string())
}

/// Runs the step that requires CI, with a response for each request.
fn require_ci(name: &str, dry_run: bool, responses: &[Response]) -> StepRun {
    let scratch = Scratch::new("release-validation", name);
    run_step(
        &scratch,
        &scratch.0,
        &workflow(RELEASE)["jobs"]["release-files"],
        "ci",
        &[
            (
                "${{ inputs.dry-run }}",
                if dry_run { "true" } else { "false" },
            ),
            ("${{ needs.source.outputs.tested }}", SHA),
            ("${{ github.token }}", "fictional-token"),
            ("${{ github.event.repository.default_branch }}", "main"),
        ],
        responses,
    )
}

#[test]
fn a_release_continues_after_successful_push_ci_for_its_exact_commit() {
    let outcome = require_ci("passed", false, &[listing(&[passed_run()])]);
    assert!(outcome.passed, "{}", outcome.log);
    assert!(outcome.log.contains("CI run 123 passed"), "{}", outcome.log);
    assert!(
        outcome.output.is_empty(),
        "no job reads an output of the step: {}",
        outcome.output
    );
    assert_eq!(outcome.requests, 1, "{}", outcome.log);
    for argument in [
        "--get",
        "--fail",
        "--max-time",
        "https://api.example.invalid/repos/example/double/actions/workflows/ci.yml/runs",
        &format!("head_sha={SHA}"),
        "branch=main",
        "event=push",
        "Authorization: Bearer fictional-token",
    ] {
        assert!(
            outcome.request.lines().any(|line| line == argument),
            "{argument}: {}",
            outcome.request
        );
    }
    assert!(
        !outcome.request.contains("status="),
        "the request must also list CI runs that have not passed: {}",
        outcome.request
    );
}

#[test]
fn a_release_waits_for_ci_that_has_not_finished() {
    for status in ["queued", "in_progress", "waiting", "pending", "requested"] {
        let unfinished = listing(&[ci_run(status, &Value::Null)]);
        let outcome = require_ci(
            status,
            false,
            &[unfinished.clone(), unfinished, listing(&[passed_run()])],
        );
        assert!(outcome.passed, "{status}: {}", outcome.log);
        assert_eq!(outcome.requests, 3, "{status}: {}", outcome.log);
    }
}

#[test]
fn a_release_stops_when_the_ci_it_waits_for_fails() {
    let outcome = require_ci(
        "fails-later",
        false,
        &[
            listing(&[ci_run("in_progress", &Value::Null)]),
            listing(&[ci_run("completed", &json!("failure"))]),
        ],
    );
    assert!(!outcome.passed, "{}", outcome.log);
    assert_eq!(outcome.requests, 2, "{}", outcome.log);
    assert!(
        outcome.log.contains("::error::CI run 123 did not pass"),
        "{}",
        outcome.log
    );
}

#[test]
fn a_release_stops_at_once_without_successful_ci() {
    for conclusion in ["failure", "cancelled", "skipped", "timed_out"] {
        let run = ci_run("completed", &json!(conclusion));
        let outcome = require_ci(conclusion, false, &[listing(&[run])]);
        assert!(!outcome.passed, "{conclusion}: {}", outcome.log);
        assert_eq!(outcome.requests, 1, "{conclusion}: {}", outcome.log);
        assert!(outcome.log.contains("::error::"), "{}", outcome.log);
    }
}

#[test]
fn a_release_accepts_no_other_ci_run() {
    for (field, value) in [
        (
            "head_sha",
            json!("abcdef0123456789abcdef0123456789abcdef01"),
        ),
        ("head_branch", json!("topic")),
        ("head_repository", json!({"full_name": "other/double"})),
        ("event", json!("pull_request")),
        ("path", json!(".github/workflows/samples.yml")),
    ] {
        let mut run = passed_run();
        run[field] = value;
        let outcome = require_ci(field, false, &[listing(&[run])]);
        assert!(!outcome.passed, "{field}: {}", outcome.log);
        assert!(
            outcome.log.contains("::error::No CI run"),
            "{}",
            outcome.log
        );
    }
    let outcome = require_ci("no-run", false, &[listing(&[])]);
    assert!(!outcome.passed, "{}", outcome.log);
    assert!(
        outcome.log.contains("::error::No CI run"),
        "{}",
        outcome.log
    );
}

#[test]
fn one_successful_run_is_enough() {
    let outcome = require_ci(
        "two-runs",
        false,
        &[listing(&[
            ci_run("completed", &json!("cancelled")),
            ci_run("in_progress", &Value::Null),
            passed_run(),
        ])],
    );
    assert!(outcome.passed, "{}", outcome.log);
    assert_eq!(outcome.requests, 1, "{}", outcome.log);
}

#[test]
fn a_release_retries_a_lookup_that_fails() {
    for (name, status, body) in [
        ("rate-limit", 0, r#"{"message":"API rate limit exceeded"}"#),
        ("not-json", 0, "not JSON"),
        ("empty", 0, ""),
        ("http-error", 22, ""),
        ("timeout", 28, ""),
    ] {
        let outcome = require_ci(
            name,
            false,
            &[response(status, body), listing(&[passed_run()])],
        );
        assert!(outcome.passed, "{name}: {}", outcome.log);
        assert_eq!(outcome.requests, 2, "{name}: {}", outcome.log);
    }
    let failed = Response {
        status: 22,
        ..listing(&[passed_run()])
    };
    let outcome = require_ci("failed-request-with-a-body", false, &[failed]);
    assert!(!outcome.passed, "{}", outcome.log);
}

#[test]
fn a_release_stops_waiting_after_30_minutes() {
    for (name, response, problem) in [
        (
            "never-finishes",
            listing(&[ci_run("queued", &Value::Null)]),
            "::error::CI run 123 has not finished",
        ),
        ("never-answers", response(22, ""), "could not be read"),
    ] {
        let outcome = require_ci(name, false, &[response]);
        assert!(!outcome.passed, "{name}: {}", outcome.log);
        assert!(outcome.log.contains(problem), "{name}: {}", outcome.log);
        // One lookup at the start, and one after each 30 seconds that leave time for another.
        assert_eq!(outcome.requests, 60, "{name}: {}", outcome.log);
    }
}

#[test]
fn a_request_counts_toward_the_30_minutes() {
    let after = |seconds, response: Response| Response {
        seconds,
        ..response
    };
    let unfinished = listing(&[ci_run("in_progress", &Value::Null)]);
    // A lookup and the wait after it take 59 seconds, so the 31st lookup starts 30 seconds before
    // the limit.
    let mut responses = vec![after(29, unfinished.clone()); 30];
    responses.push(after(29, listing(&[passed_run()])));
    let outcome = require_ci("passes-in-time", false, &responses);
    assert!(outcome.passed, "{}", outcome.log);
    assert_eq!(outcome.requests, 31, "{}", outcome.log);

    responses[30].seconds = 30;
    let outcome = require_ci("passes-too-late", false, &responses);
    assert!(!outcome.passed, "{}", outcome.log);
    assert_eq!(outcome.requests, 31, "{}", outcome.log);
    assert!(
        outcome
            .log
            .contains("::error::The success of CI run 123 for"),
        "{}",
        outcome.log
    );

    // 31 lookups that take 859 seconds, and the 30 seconds after each, leave 11 for the last one.
    let mut responses = vec![after(29, unfinished.clone()); 29];
    responses.extend([after(18, unfinished.clone()), unfinished]);
    responses.push(after(12, listing(&[passed_run()])));
    let outcome = require_ci("no-time-left", false, &responses);
    assert!(!outcome.passed, "{}", outcome.log);
    assert_eq!(outcome.requests, 32, "{}", outcome.log);
    assert!(
        outcome.request.contains("--max-time\n11\n"),
        "the last request must end with the limit: {}",
        outcome.request
    );
    assert!(outcome.log.contains("could not be read"), "{}", outcome.log);
}

#[test]
fn a_dry_run_looks_once_and_continues_with_a_warning() {
    for (name, response) in [
        ("dry-queued", listing(&[ci_run("queued", &Value::Null)])),
        (
            "dry-failed",
            listing(&[ci_run("completed", &json!("failure"))]),
        ),
        ("dry-missing", listing(&[])),
        ("dry-unreadable", response(22, "")),
    ] {
        let outcome = require_ci(name, true, &[response]);
        assert!(outcome.passed, "{name}: {}", outcome.log);
        assert_eq!(outcome.requests, 1, "{name}: {}", outcome.log);
        assert!(
            outcome.log.contains("::warning::"),
            "{name}: {}",
            outcome.log
        );
    }
    let outcome = require_ci("dry-passed", true, &[listing(&[passed_run()])]);
    assert!(outcome.passed, "{}", outcome.log);
    assert!(!outcome.log.contains("::warning::"), "{}", outcome.log);
}

#[test]
fn only_a_dispatched_release_looks_for_ci_and_no_release_runs_the_suite() {
    let jobs = &workflow(RELEASE)["jobs"];
    let step = jobs["release-files"]["steps"]
        .as_vec()
        .expect("release-files has steps")
        .iter()
        .find(|step| step["id"].as_str() == Some("ci"))
        .expect("release-files requires CI");
    assert_eq!(
        step["if"].as_str(),
        Some("github.event_name == 'workflow_dispatch'"),
        "a channel build starts from the CI run that passed"
    );
    assert_eq!(
        jobs["release-files"]["permissions"]["actions"].as_str(),
        Some("read")
    );
    let release = &jobs["release"];
    assert!(
        release["needs"]
            .as_vec()
            .expect("the release needs other jobs")
            .iter()
            .any(|job| job.as_str() == Some("release-files")),
        "the release must wait for the CI requirement"
    );
    assert_eq!(
        release["with"]["validate-command"].as_str(),
        Some(r#"["cargo", "metadata", "--locked", "--format-version", "1"]"#)
    );
}
