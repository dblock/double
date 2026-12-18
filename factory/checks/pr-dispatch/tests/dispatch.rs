//! The dispatcher reads GitHub only through two GitHub CLI calls and prints the queue as JSON.
//!
//! This test binary also plays GitHub CLI. Before any test starts, `main` copies it as `gh` into
//! a folder of its own, copies the built dispatcher beside it, and each test runs that copy with
//! the folder as its only `PATH` entry. On Windows, Rust looks for a program in the running
//! program's own folder before the system folders and `PATH`; elsewhere, it searches only `PATH`.
//! Either way the stand-in is the first `gh` the dispatcher finds, never one installed on the
//! host. Copying only before the tests start keeps a test from starting a program while another
//! test still has a copy open for writing, which fails on Linux with "Text file busy". Started as
//! `gh`, the binary records the call in the folder that `PR_DISPATCH_TEST_ANSWERS` names and
//! answers from files that the test wrote there instead of calling GitHub. A plain harness lets
//! one binary be both the tests and the stand-in.
#![expect(
    clippy::unwrap_used,
    clippy::print_stdout,
    reason = "A plain harness has no cfg(test), so it reports through standard output, and its \
              tests and stand-in fail by panicking, as libtest tests do."
)]
#[path = "../../../runner/tests/shared/harness.rs"]
mod harness;

use std::{
    env,
    fs::{self, OpenOptions},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Output, Stdio},
    thread,
    time::Duration,
};

/// Names the test's folder, where the stand-in finds its answers and records its calls.
const ANSWERS: &str = "PR_DISPATCH_TEST_ANSWERS";

const LOGIN_CALL: &str = "GH_PROMPT_DISABLED=1 GH_TELEMETRY=0 [api] [graphql] [--hostname] [github.com] [-f] [query=query { viewer { login } }]";

const PULLS_CALL: &str = "GH_PROMPT_DISABLED=1 GH_TELEMETRY=0 [pr] [list] [--repo] [github.com/Azure/double] [--state] [open] [--limit] [100] [--json] [author,headRefOid,isDraft,number,statusCheckRollup]";

/// A directory that holds the stand-in `gh`, its answers, and its call log.
struct GitHub {
    dir: PathBuf,
}

impl GitHub {
    fn new(name: &str) -> Self {
        let dir = fresh_dir(name);
        let github = Self { dir };
        github.answer("api", r#"{"data":{"viewer":{"login":"reviewer"}}}"#);
        github.answer("pr", "[]");
        github
    }

    fn answer(&self, command: &str, json: &str) {
        fs::write(self.dir.join(format!("{command}.json")), json).unwrap();
    }

    fn fail(&self, command: &str) {
        fs::write(self.dir.join(format!("{command}.exit")), "4").unwrap();
    }

    fn run(&self, args: &[&str]) -> Output {
        dispatcher(&self.dir).args(args).output().unwrap()
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.dir.join("calls"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

impl Drop for GitHub {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Creates a directory that didn't exist before, so the test removes only what it created.
fn fresh_dir(name: &str) -> PathBuf {
    let base = format!("pr-dispatch-{}-{name}", std::process::id());
    for attempt in 0.. {
        let dir = env::temp_dir().join(format!("{base}-{attempt}"));
        match fs::create_dir(&dir) {
            Ok(()) => return dir,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => panic!("cannot create {}: {error}", dir.display()),
        }
    }
    unreachable!("the attempts never end")
}

/// The folder that holds the copies of the dispatcher and the stand-in `gh` for this run.
fn programs() -> PathBuf {
    env::temp_dir().join(format!("pr-dispatch-{}-programs", std::process::id()))
}

/// Creates [`programs`] and copies the built dispatcher and this binary, as `gh`, into it. `main`
/// calls it before any test starts. It fails when the folder already exists rather than remove
/// files that this run didn't create.
fn copy_programs() -> io::Result<()> {
    let dir = programs();
    fs::create_dir(&dir)?;
    let exe = |name: &str| dir.join(format!("{name}{}", env::consts::EXE_SUFFIX));
    fs::copy(env::current_exe()?, exe("gh"))?;
    fs::copy(env!("CARGO_BIN_EXE_pr-dispatch"), exe("pr-dispatch"))?;
    Ok(())
}

/// The copy of the dispatcher, with [`programs`] as its only `PATH` folder, the test's folder
/// `answers` for the stand-in, and the GitHub CLI settings it should set removed from its
/// environment.
fn dispatcher(answers: &Path) -> Command {
    let dir = programs();
    let mut command = Command::new(dir.join(format!("pr-dispatch{}", env::consts::EXE_SUFFIX)));
    command
        .env("PATH", &dir)
        .env(ANSWERS, answers)
        .env_remove("GH_PROMPT_DISABLED")
        .env_remove("GH_TELEMETRY");
    command
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn the_queue_comes_from_the_login_and_the_open_pull_requests_with_only_those_two_reads() {
    let github = GitHub::new("queue");
    let head = |number: u32| format!("{number:040x}");
    github.answer(
        "pr",
        &format!(
            r#"[
              {{"number":1,"isDraft":false,"author":{{"login":"contributor"}},"headRefOid":"{}",
                "statusCheckRollup":[{{"status":"COMPLETED","conclusion":"SUCCESS"}}]}},
              {{"number":2,"isDraft":false,"author":{{"login":"contributor"}},"headRefOid":"{}",
                "statusCheckRollup":[{{"state":"FAILURE"}}]}},
              {{"number":3,"isDraft":false,"author":{{"login":"Reviewer"}},"headRefOid":"{}",
                "statusCheckRollup":[{{"state":"SUCCESS"}}]}},
              {{"number":4,"isDraft":true,"author":{{"login":"contributor"}},"headRefOid":"{}",
                "statusCheckRollup":[{{"state":"SUCCESS"}}]}}
            ]"#,
            head(1),
            head(2),
            head(3),
            head(4)
        ),
    );
    let out = github.run(&[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        format!(
            "[{{\"number\":1,\"head\":\"{}\",\"checks\":\"passed\"}},{{\"number\":2,\"head\":\"{}\",\"checks\":\"failed\"}}]\n",
            head(1),
            head(2)
        )
    );
    assert_eq!(github.calls(), [LOGIN_CALL, PULLS_CALL]);
}

fn an_empty_queue_prints_an_empty_json_array() {
    let github = GitHub::new("empty");
    let out = github.run(&[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "[]\n");
    assert_eq!(github.calls(), [LOGIN_CALL, PULLS_CALL]);
}

fn an_argument_is_rejected_before_any_github_call() {
    let github = GitHub::new("arguments");
    for args in [&["--repo", "example/project"][..], &["example/project"]] {
        let out = github.run(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert_eq!(text(&out.stdout), "", "{args:?}");
        assert_eq!(text(&out.stderr), "usage: pr-dispatch\n", "{args:?}");
    }
    assert_eq!(github.calls(), [""; 0]);
}

fn a_failed_login_read_stops_with_an_error_and_no_queue() {
    let github = GitHub::new("login-fails");
    github.fail("api");
    let out = github.run(&[]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(text(&out.stdout), "");
    assert_eq!(text(&out.stderr), "GitHub CLI failed with exit code 4.\n");
    assert_eq!(github.calls(), [LOGIN_CALL]);
}

fn a_failed_pull_request_read_stops_with_an_error_and_no_queue() {
    let github = GitHub::new("list-fails");
    github.fail("pr");
    let out = github.run(&[]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(text(&out.stdout), "");
    assert_eq!(text(&out.stderr), "GitHub CLI failed with exit code 4.\n");
    assert_eq!(github.calls(), [LOGIN_CALL, PULLS_CALL]);
}

fn a_missing_login_stops_with_an_error_before_reading_pull_requests() {
    let github = GitHub::new("no-login");
    github.answer("api", r#"{"data":{"viewer":{"login":""}}}"#);
    let out = github.run(&[]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(text(&out.stdout), "");
    assert_eq!(
        text(&out.stderr),
        "GitHub did not return the signed-in login.\n"
    );
    assert_eq!(github.calls(), [LOGIN_CALL]);
}

fn output_that_isnt_json_stops_with_an_error_and_no_queue() {
    let github = GitHub::new("not-json");
    github.answer("pr", "not json");
    let out = github.run(&[]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(text(&out.stdout), "");
    let stderr = text(&out.stderr);
    assert!(
        stderr.starts_with("GitHub CLI returned unexpected JSON: "),
        "{stderr}"
    );
    assert_eq!(github.calls(), [LOGIN_CALL, PULLS_CALL]);
}

fn the_programs_folder_is_never_reused() {
    let dir = programs();
    let before: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    let error = copy_programs().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists);
    let after: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(after, before);
}

fn a_queue_that_cant_be_written_stops_with_an_error() {
    let github = GitHub::new("closed-output");
    fs::write(github.dir.join("pr.hold"), "").unwrap();
    let mut child = dispatcher(&github.dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    fs::write(github.dir.join("pr.release"), "").unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let stderr = text(&out.stderr);
    assert!(stderr.starts_with("cannot write the queue: "), "{stderr}");
    assert_eq!(github.calls(), [LOGIN_CALL, PULLS_CALL]);
}

fn a_warning_that_cant_be_written_still_leaves_the_queue() {
    let github = GitHub::new("closed-error");
    github.answer("pr", &format!("[{}]", finished_pull(7, 100)));
    fs::write(github.dir.join("pr.hold"), "").unwrap();
    let mut child = dispatcher(&github.dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stderr.take());
    fs::write(github.dir.join("pr.release"), "").unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(text(&out.stdout), "[]\n");
    assert_eq!(github.calls(), [LOGIN_CALL, PULLS_CALL]);
}

/// A pull request from another author whose head has `checks` successful checks.
fn finished_pull(number: u32, checks: usize) -> String {
    let check = r#"{"status":"COMPLETED","conclusion":"SUCCESS"}"#;
    format!(
        r#"{{"number":{number},"isDraft":false,"author":{{"login":"contributor"}},"headRefOid":"{number:040x}","statusCheckRollup":[{}]}}"#,
        vec![check; checks].join(",")
    )
}

fn a_full_window_of_pull_requests_is_warned_about_beside_the_queue() {
    let github = GitHub::new("full-window");
    let pulls: Vec<String> = (1..=100).map(|number| finished_pull(number, 1)).collect();
    github.answer("pr", &format!("[{}]", pulls.join(",")));
    let out = github.run(&[]);
    assert_eq!(out.status.code(), Some(0));
    let queue: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(queue.len(), 100);
    assert_eq!(
        text(&out.stderr),
        "warning: the command reads at most 100 open pull requests, so older pull requests may be missing from the queue.\n"
    );
}

fn a_head_skipped_at_the_check_limit_is_warned_about_beside_the_queue() {
    let github = GitHub::new("check-limit");
    github.answer(
        "pr",
        &format!("[{},{}]", finished_pull(7, 100), finished_pull(8, 99)),
    );
    let out = github.run(&[]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        text(&out.stdout),
        format!(
            "[{{\"number\":8,\"head\":\"{:040x}\",\"checks\":\"passed\"}}]\n",
            8
        )
    );
    assert_eq!(
        text(&out.stderr),
        "warning: pull request #7 has 100 or more checks, the most GitHub CLI reports, so it isn't in the queue.\n"
    );
}

/// Each test, by name.
const TESTS: &[harness::Test] = &[
    (
        "the_programs_folder_is_never_reused",
        the_programs_folder_is_never_reused,
    ),
    (
        "the_queue_comes_from_the_login_and_the_open_pull_requests_with_only_those_two_reads",
        the_queue_comes_from_the_login_and_the_open_pull_requests_with_only_those_two_reads,
    ),
    (
        "an_empty_queue_prints_an_empty_json_array",
        an_empty_queue_prints_an_empty_json_array,
    ),
    (
        "an_argument_is_rejected_before_any_github_call",
        an_argument_is_rejected_before_any_github_call,
    ),
    (
        "a_failed_login_read_stops_with_an_error_and_no_queue",
        a_failed_login_read_stops_with_an_error_and_no_queue,
    ),
    (
        "a_failed_pull_request_read_stops_with_an_error_and_no_queue",
        a_failed_pull_request_read_stops_with_an_error_and_no_queue,
    ),
    (
        "a_missing_login_stops_with_an_error_before_reading_pull_requests",
        a_missing_login_stops_with_an_error_before_reading_pull_requests,
    ),
    (
        "output_that_isnt_json_stops_with_an_error_and_no_queue",
        output_that_isnt_json_stops_with_an_error_and_no_queue,
    ),
    (
        "a_full_window_of_pull_requests_is_warned_about_beside_the_queue",
        a_full_window_of_pull_requests_is_warned_about_beside_the_queue,
    ),
    (
        "a_head_skipped_at_the_check_limit_is_warned_about_beside_the_queue",
        a_head_skipped_at_the_check_limit_is_warned_about_beside_the_queue,
    ),
    (
        "a_warning_that_cant_be_written_still_leaves_the_queue",
        a_warning_that_cant_be_written_still_leaves_the_queue,
    ),
    (
        "a_queue_that_cant_be_written_stops_with_an_error",
        a_queue_that_cant_be_written_stops_with_an_error,
    ),
];

fn main() -> ExitCode {
    if started_as_gh() {
        return gh();
    }
    let args: Vec<String> = env::args().skip(1).collect();
    if let Err(error) = copy_programs() {
        println!(
            "cannot prepare {}: {error}. Remove it if no test run is using it.",
            programs().display()
        );
        return ExitCode::FAILURE;
    }
    let code = harness::main(TESTS, &args);
    let _ = fs::remove_dir_all(programs());
    code
}

/// Whether this process was started under the name `gh`.
fn started_as_gh() -> bool {
    env::current_exe()
        .unwrap()
        .file_stem()
        .is_some_and(|stem| stem == "gh")
}

/// Plays GitHub CLI: appends the call and the values of `GH_PROMPT_DISABLED` and `GH_TELEMETRY`
/// to `calls` in the folder that [`ANSWERS`] names, prints `<command>.json`, and exits with the code in `<command>.exit`,
/// or 0. When `<command>.hold` exists, it waits for `<command>.release` before it answers.
fn gh() -> ExitCode {
    let dir = PathBuf::from(env::var_os(ANSWERS).unwrap());
    let dir = dir.as_path();
    let args: Vec<String> = env::args().skip(1).collect();
    let prompts = env::var("GH_PROMPT_DISABLED").unwrap_or_default();
    let telemetry = env::var("GH_TELEMETRY").unwrap_or_default();
    let mut line = format!("GH_PROMPT_DISABLED={prompts} GH_TELEMETRY={telemetry}");
    for arg in &args {
        line.push_str(" [");
        line.push_str(arg);
        line.push(']');
    }
    let mut calls = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("calls"))
        .unwrap();
    writeln!(calls, "{line}").unwrap();
    let command = &args[0];
    if dir.join(format!("{command}.hold")).exists() {
        wait_for(&dir.join(format!("{command}.release")));
    }
    let answer = fs::read(dir.join(format!("{command}.json"))).unwrap();
    io::stdout().write_all(&answer).unwrap();
    let code = fs::read_to_string(dir.join(format!("{command}.exit")))
        .map_or(0, |code| code.trim().parse().unwrap());
    ExitCode::from(code)
}

/// Waits until `file` exists, checking every 10 milliseconds for at most a minute.
fn wait_for(file: &Path) {
    for _ in 0..6000 {
        if file.exists() {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("{} never appeared", file.display());
}
