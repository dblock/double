//! Tests for `.github/workflows/next-pre-release.yml`, which decides whether a commit that passed
//! CI gets a pre-release build, and calls the release workflow for one that does.
//!
//! The comparison tests run the workflow's own step, with Bash as GitHub runs it, in a checkout of
//! a local repository. The newer push tests run the workflow's step with a controlled GitHub API
//! response. The other tests read the workflow files.
#[path = "support/scratch.rs"]
mod scratch;
#[path = "support/workflow_step.rs"]
mod workflow_step;

use std::fs;
use std::path::Path;

use scratch::Scratch;
use serde_json::{Value, json};
use workflow_step::{Response, StepRun, command, run_step, source, workflow};
use yaml_rust2::Yaml;

const RELEASE: &str = ".github/workflows/release.yml";
const NEXT: &str = ".github/workflows/next-pre-release.yml";
const BUILDS: &str = "needs.check.outputs.builds == 'true'";

fn git(scratch: &Scratch, dir: &Path, args: &[&str]) -> String {
    let output = command("git", scratch, dir)
        .args(["-c", "user.name=Release tool test"])
        .args(["-c", "user.email=release-tool@example.invalid"])
        .args(["-c", "init.defaultBranch=main"])
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Commits `release` as the release workflow, or a commit without one, and returns its SHA.
fn commit(scratch: &Scratch, origin: &Path, release: Option<&str>) -> String {
    let path = origin.join(RELEASE);
    if let Some(release) = release {
        fs::create_dir_all(path.parent().expect("the workflow has a folder"))
            .expect("the workflow folder is made");
        fs::write(path, release).expect("the release workflow is written");
    }
    git(scratch, origin, &["add", "--all"]);
    git(
        scratch,
        origin,
        &["commit", "--quiet", "--allow-empty", "--message", "change"],
    );
    git(scratch, origin, &["rev-parse", "HEAD"])
}

/// Runs the workflow's comparison step, for a tested commit that holds `tested` as its release
/// workflow, in a shallow checkout of a later commit that holds this repository's. Returns the
/// tested commit, the step's output file, and its log.
fn comparison(name: &str, tested: Option<&str>) -> (String, String, String) {
    let scratch = Scratch::new("release-tool", name);
    let origin = scratch.path("origin");
    fs::create_dir_all(&origin).expect("the origin is created");
    git(&scratch, &origin, &["init", "--quiet"]);
    git(
        &scratch,
        &origin,
        &["config", "uploadpack.allowAnySHA1InWant", "true"],
    );
    let tested = commit(&scratch, &origin, tested);
    let current = commit(&scratch, &origin, Some(&source(RELEASE)));

    // The checkout has only the later commit, as `actions/checkout` leaves it.
    let checkout = scratch.path("checkout");
    fs::create_dir_all(&checkout).expect("the checkout is created");
    let url = format!("file://{}", origin.display());
    git(&scratch, &checkout, &["init", "--quiet"]);
    git(&scratch, &checkout, &["remote", "add", "origin", &url]);
    git(
        &scratch,
        &checkout,
        &["fetch", "--quiet", "--depth", "1", "origin", &current],
    );
    git(
        &scratch,
        &checkout,
        &["checkout", "--quiet", "--detach", &current],
    );

    let run = run_step(
        &scratch,
        &checkout,
        &workflow(NEXT)["jobs"]["check"],
        "compare",
        &[("${{ github.event.workflow_run.head_sha }}", &tested)],
        &[],
    );
    assert!(run.passed, "{}", run.log);
    (tested, run.output, run.log)
}

fn assert_skipped(name: &str, release: Option<&str>) {
    let (tested, output, log) = comparison(name, release);
    assert_eq!(output, "builds=false\n", "{log}");
    assert_eq!(
        log,
        format!(
            "::notice::Skipping {tested}. Its release.yml differs from the one that this run \
             uses.\n"
        )
    );
}

#[test]
fn a_commit_with_this_release_workflow_gets_a_build() {
    let (_, output, log) = comparison("same", Some(&source(RELEASE)));
    assert_eq!(output, "builds=true\n", "{log}");
    assert!(log.is_empty(), "{log}");
}

/// CI can finish for a commit from before a release tool change after the change merges.
#[test]
fn a_commit_that_pins_an_earlier_release_tool_gets_no_build() {
    let release = source(RELEASE);
    let parsed = workflow(RELEASE);
    let pinned = parsed["jobs"]["source"]["env"]["RCR_REF"]
        .as_str()
        .expect("the source job pins the release tool");
    let earlier = release.replace(pinned, "0123456789abcdef0123456789abcdef01234567");
    assert_ne!(earlier, release);
    assert_skipped("earlier", Some(&earlier));
}

/// The files that the jobs pass to each other can change while the release tool stays the same.
#[test]
fn a_commit_with_the_same_release_tool_and_other_files_gets_no_build() {
    let release = source(RELEASE);
    let other = release.replace("name: release-files\n", "name: other-files\n");
    assert_ne!(other, release);
    assert_skipped("files", Some(&other));
}

#[test]
fn a_commit_without_a_release_workflow_gets_no_build() {
    assert_skipped("none", None);
}

/// A successful CI run of a push with this number.
fn passed(number: u32) -> Value {
    json!({
        "run_number": number,
        "head_sha": format!("commit-{number}"),
        "head_repository": {"full_name": "example/double"}
    })
}

/// Runs the workflow's step that looks for a newer push, for CI run 10.
fn newer_push(name: &str, response: &str, curl_status: u8) -> StepRun {
    let scratch = Scratch::new("release-tool-newest", name);
    let check = &workflow(NEXT)["jobs"]["check"];
    assert_eq!(check["permissions"]["actions"].as_str(), Some("read"));
    run_step(
        &scratch,
        &scratch.0,
        check,
        "newest",
        &[
            ("${{ github.event.workflow_run.head_sha }}", "commit-10"),
            ("${{ github.event.workflow_run.run_number }}", "10"),
            ("${{ github.event.repository.default_branch }}", "main"),
            ("${{ github.token }}", "fictional-token"),
        ],
        &[Response {
            status: curl_status,
            body: response.to_owned(),
            seconds: 0,
        }],
    )
}

#[test]
fn the_newest_push_that_passed_ci_gets_a_build() {
    let mut fork = passed(12);
    fork["head_repository"]["full_name"] = json!("other/double");
    for (name, runs) in [
        ("itself", json!([passed(10), passed(9)])),
        ("none", json!([])),
        ("fork", json!([fork, passed(10)])),
    ] {
        let response = json!({"workflow_runs": runs}).to_string();
        let run = newer_push(name, &response, 0);
        assert!(run.passed, "{}", run.log);
        assert_eq!(run.output, "builds=true\n", "{}", run.log);
        for argument in [
            "https://api.example.invalid/repos/example/double/actions/workflows/ci.yml/runs",
            "branch=main",
            "event=push",
            "status=success",
        ] {
            assert!(
                run.request.lines().any(|line| line == argument),
                "{}",
                run.request
            );
        }
    }
}

/// A build of the older push would take a higher version than the newer code.
#[test]
fn a_push_that_passes_ci_after_a_newer_one_gets_no_build() {
    let response = json!({"workflow_runs": [passed(11), passed(12), passed(10)]}).to_string();
    let run = newer_push("newer", &response, 0);
    assert!(run.passed, "{}", run.log);
    assert_eq!(run.requests, 1, "{}", run.log);
    assert_eq!(run.output, "builds=false\n", "{}", run.log);
    assert_eq!(
        run.log,
        "::notice::Skipping commit-10. The newer commit commit-12 has already passed CI.\n"
    );
}

#[test]
fn a_failed_lookup_of_newer_pushes_builds_nothing() {
    for (name, response, status) in [
        ("http", "", 22),
        ("message", r#"{"message":"API rate limit exceeded"}"#, 0),
        ("text", "not JSON", 0),
        ("empty", "", 0),
    ] {
        let run = newer_push(name, response, status);
        assert!(!run.passed, "{name}: {}", run.log);
        assert!(run.output.is_empty(), "{name}: {}", run.output);
    }
}

/// GitHub cancels the run that waits in a concurrency group when another one enters it, so pushes
/// must not share a group. The revisions of a pull request share one.
#[test]
fn pushes_do_not_share_a_ci_group() {
    let ci = workflow(".github/workflows/ci.yml");
    assert_eq!(
        ci["concurrency"]["group"].as_str(),
        Some("${{ github.workflow }}-${{ github.event.pull_request.number || github.sha }}")
    );
    assert_eq!(
        ci["concurrency"]["cancel-in-progress"].as_str(),
        Some("${{ github.event_name == 'pull_request' }}")
    );
}

/// GitHub cancels the run or job that waits in a concurrency group when another one enters it. A
/// run that builds nothing must therefore stay out of the group that the builds wait in.
#[test]
fn only_a_run_that_builds_enters_the_queue() {
    let next = workflow(NEXT);
    assert!(next["concurrency"].is_badvalue());
    let jobs = next["jobs"].as_hash().expect("the workflow has jobs");
    assert_eq!(jobs.len(), 2);
    let check = &next["jobs"]["check"];
    assert!(check["concurrency"].is_badvalue());
    assert_eq!(
        check["outputs"]["builds"].as_str(),
        Some(
            "${{ steps.compare.outputs.builds == 'true' && steps.newest.outputs.builds == 'true' }}"
        )
    );

    let build = &next["jobs"]["build"];
    assert_eq!(build["needs"].as_str(), Some("check"));
    assert_eq!(build["if"].as_str(), Some(BUILDS));
    assert_eq!(
        build["concurrency"]["group"].as_str(),
        Some(format!("${{{{ {BUILDS} && 'Release-next' || github.run_id }}}}").as_str())
    );
    assert_eq!(
        build["concurrency"]["cancel-in-progress"].as_bool(),
        Some(false)
    );
    assert_eq!(
        build["uses"].as_str(),
        Some("./.github/workflows/release.yml")
    );
}

/// A CI run reaches the release workflow only through the check.
#[test]
fn the_release_workflow_has_no_trigger_or_queue_of_its_own_for_a_ci_run() {
    let release = workflow(RELEASE);
    let triggers: Vec<_> = release["on"]
        .as_hash()
        .expect("the workflow has triggers")
        .keys()
        .filter_map(Yaml::as_str)
        .collect();
    assert_eq!(triggers, ["workflow_dispatch", "workflow_call"]);
    assert!(release["concurrency"].is_badvalue());
}

/// GitHub rejects a called workflow whose jobs ask for more than the calling job grants.
#[test]
fn the_build_grants_what_the_release_workflow_jobs_need() {
    let next = workflow(NEXT);
    let granted = &next["jobs"]["build"]["permissions"];
    let release = workflow(RELEASE);
    for (job, value) in release["jobs"].as_hash().expect("the workflow has jobs") {
        for (scope, access) in value["permissions"]
            .as_hash()
            .expect("the job has permissions")
        {
            let scope = scope.as_str().expect("a permission name");
            let grant = granted[scope].as_str();
            assert!(
                grant == Some("write") || grant == access.as_str(),
                "{job:?} needs {scope}: {access:?}, and the build job grants {grant:?}"
            );
        }
    }
}
