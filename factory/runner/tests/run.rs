//! The run record survives restarts, and only checks advance a run.
#![cfg(test)]

use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

/// A run's private directories under the system temporary directory, outside every repository.
struct Scratch {
    root: PathBuf,
    state: PathBuf,
    work: PathBuf,
}

/// The variable that sets how many seconds a minute of a step's time limit lasts.
const MINUTE: &str = "FACTORY_RUNNER_MINUTE";

/// The seconds a minute lasts in the tests of the time limit.
const SHORT_MINUTE: &str = "10";

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

const RESULT_SCHEMA: &str = r#"{"type":"object","properties":{"expectation":{"type":"boolean"}}}"#;

/// One agent step checked against `expected.json`, then a command step that reads its output.
const SAMPLE: &str = r#"
name: sample
inputs: [scope]
required_checks: [scenarios]
start: write
steps:
  - id: write
    kind: agent
    agent: Sage
    inputs: [scope]
    output_schema: result.schema.json
    validation: [git, diff, --no-index, --quiet, expected.json, "{output}"]
    checks: [scenarios]
    transitions: { success: record, failure: write }
    limits: { attempts: 2, minutes: 5, spending: 3 }
    after_interruption: { mode: rerun }
  - id: record
    kind: command
    command: [git, hash-object, "{input:write}"]
    inputs: [write]
    output_schema: result.schema.json
    validation: [git, hash-object, "{output}"]
    transitions: { success: complete, failure: blocked }
    limits: { attempts: 1, minutes: 5, spending: 0 }
    after_interruption: { mode: rerun }
"#;

impl Scratch {
    fn new(test: &str) -> Self {
        let root = env::temp_dir().join(format!("factory-runner-{test}-{}", std::process::id()));
        if root.exists() {
            fs::remove_dir_all(&root).unwrap();
        }
        let (state, work) = (root.join("state"), root.join("work"));
        fs::create_dir_all(&state).unwrap();
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("result.schema.json"), RESULT_SCHEMA).unwrap();
        fs::write(work.join("expected.json"), "{\"scenarios\": 1}\n").unwrap();
        fs::write(work.join("scope.txt"), "widgets\n").unwrap();
        fs::write(root.join("gitconfig"), "").unwrap();
        Self { root, state, work }
    }

    /// Runs the runner in the work directory. The Git commands its steps run read no user or
    /// system configuration, so a setting such as line-ending conversion adds no warnings.
    fn runner(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_runner"))
            .args(args)
            .env("GIT_CONFIG_GLOBAL", self.root.join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove(MINUTE)
            .envs(self.minute())
            .current_dir(&self.work)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    /// Makes a minute of a step's time limit last `SHORT_MINUTE` seconds in the commands that
    /// follow.
    #[cfg(unix)]
    fn shorten(&self) {
        fs::write(self.root.join("minute"), "").unwrap();
    }

    /// The short minute for a scratch folder that holds the file `minute`, which a test of the
    /// time limit writes, and no setting for any other.
    fn minute(&self) -> Option<(&'static str, &'static str)> {
        self.root
            .join("minute")
            .exists()
            .then_some((MINUTE, SHORT_MINUTE))
    }

    /// Runs a record command against `run` and returns its standard output.
    fn ok(&self, run: &str, command: &str, rest: &[&str]) -> String {
        let state = self.state.to_str().unwrap();
        let mut args = vec![command, "--state", state, "--run", run];
        args.extend_from_slice(rest);
        let out = self.runner(&args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "runner {args:?} failed: {stderr}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn start(&self, run: &str, workflow: &str, budget: &str, inputs: &[&str]) {
        let file = format!("{run}.yaml");
        fs::write(self.work.join(&file), workflow).unwrap();
        let mut rest = vec!["--workflow", &file, "--budget", budget];
        for input in inputs {
            rest.extend(["--input", input]);
        }
        self.ok(run, "start", &rest);
    }

    fn next(&self, run: &str) -> Value {
        let out = self.ok(run, "next", &[]);
        serde_json::from_str(&out).unwrap_or_else(|_| Value::String(out.trim().to_owned()))
    }

    fn submit(&self, run: &str, step: &str, output: &str, spent: &str) -> String {
        let file = self.root.join(format!("{run}-{step}-output.json"));
        fs::write(&file, output).unwrap();
        let file = file.to_str().unwrap();
        self.ok(
            run,
            "submit",
            &["--step", step, "--output", file, "--spent", spent],
        )
    }

    fn status(&self, run: &str) -> Value {
        serde_json::from_str(&self.ok(run, "status", &[])).unwrap()
    }

    fn results(&self, run: &str, step: &str) -> Vec<Value> {
        let status = self.status(run);
        let results = status["results"].as_array().unwrap();
        results
            .iter()
            .filter(|r| r["step"] == step)
            .cloned()
            .collect()
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=runner",
            "-c",
            "user.email=runner@example.invalid",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn assert_usage_error(out: &Output, usage: &str) {
    assert_eq!(
        out.status.code(),
        Some(2),
        "stdout: {}; stderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        format!("usage: {usage}\n")
    );
}

#[test]
fn start_rejects_undefined_options() {
    let s = Scratch::new("start-option");
    fs::write(s.work.join("r.yaml"), SAMPLE).unwrap();
    let out = s.runner(&[
        "start",
        "--state",
        s.state.to_str().unwrap(),
        "--run",
        "r",
        "--workflow",
        "r.yaml",
        "--budget",
        "9",
        "--input",
        "scope=scope.txt",
        "--workflw",
        "r.yaml",
    ]);
    assert_usage_error(
        &out,
        "runner start --state <dir> --run <id> --workflow <file> --budget <units> [--workdir <dir>] [--input <name>=<file>]...",
    );
    assert!(s.state.read_dir().unwrap().next().is_none());
}

#[test]
fn supply_rejects_undefined_options() {
    let s = Scratch::new("supply-option");
    s.start("r", SAMPLE, "9", &["scope=scope.txt"]);
    let before = s.status("r");
    fs::write(s.work.join("changed.txt"), "gadgets\n").unwrap();
    let out = s.runner(&[
        "supply",
        "--state",
        s.state.to_str().unwrap(),
        "--run",
        "r",
        "--input",
        "scope=changed.txt",
        "--workflow",
        "r.yaml",
    ]);
    assert_usage_error(
        &out,
        "runner supply --state <dir> --run <id> --input <name>=<file>",
    );
    assert_eq!(s.status("r"), before);
    assert!(!s.state.join("runs/r/inputs/scope/2").exists());
}

#[test]
fn status_rejects_undefined_options() {
    let s = Scratch::new("status-option");
    s.start("r", SAMPLE, "9", &["scope=scope.txt"]);
    let out = s.runner(&[
        "status",
        "--state",
        s.state.to_str().unwrap(),
        "--run",
        "r",
        "--input",
        "scope=scope.txt",
    ]);
    assert_usage_error(&out, "runner status --state <dir> --run <id>");
}

#[test]
fn start_rejects_repeated_workdir() {
    let s = Scratch::new("workdir-option");
    fs::write(s.work.join("r.yaml"), SAMPLE).unwrap();
    let out = s.runner(&[
        "start",
        "--state",
        s.state.to_str().unwrap(),
        "--run",
        "r",
        "--workflow",
        "r.yaml",
        "--budget",
        "9",
        "--workdir",
        ".",
        "--workdir",
        ".",
    ]);
    assert_usage_error(
        &out,
        "runner start --state <dir> --run <id> --workflow <file> --budget <units> [--workdir <dir>] [--input <name>=<file>]...",
    );
    assert!(s.state.read_dir().unwrap().next().is_none());
}

#[test]
fn next_rejects_undefined_options() {
    let s = Scratch::new("next-option");
    s.start("r", SAMPLE, "9", &["scope=scope.txt"]);
    let before = s.status("r");
    let state = s.state.to_str().unwrap();
    let out = s.runner(&["next", "--state", state, "--run", "r", "--step", "write"]);
    assert_usage_error(&out, "runner next --state <dir> --run <id>");
    assert_eq!(s.status("r"), before);
}

#[test]
fn submit_rejects_undefined_options() {
    let s = Scratch::new("submit-option");
    s.start("r", SAMPLE, "9", &["scope=scope.txt"]);
    s.next("r");
    let before = s.status("r");
    let state = s.state.to_str().unwrap();
    let out = s.runner(&[
        "submit",
        "--state",
        state,
        "--run",
        "r",
        "--step",
        "write",
        "--outptu",
        "expected.json",
        "--spent",
        "1",
    ]);
    assert_usage_error(
        &out,
        "runner submit --state <dir> --run <id> --step <step> --output <file> --spent <units>",
    );
    assert_eq!(s.status("r"), before);
}

#[test]
fn authorize_rejects_undefined_options() {
    let s = Scratch::new("authorize-option");
    s.start("r", SAMPLE, "1", &["scope=scope.txt"]);
    let before = s.status("r");
    let state = s.state.to_str().unwrap();
    let out = s.runner(&[
        "authorize",
        "--state",
        state,
        "--run",
        "r",
        "--amount",
        "3",
        "--budget",
        "3",
    ]);
    assert_usage_error(
        &out,
        "runner authorize --state <dir> --run <id> --amount <units>",
    );
    assert_eq!(s.status("r"), before);
}

#[test]
fn record_outside_repository() {
    let s = Scratch::new("outside");
    git(&s.work, &["init", "--quiet"]);
    fs::write(s.work.join("r.yaml"), SAMPLE).unwrap();
    git(&s.work, &["add", "--all"]);
    git(&s.work, &["commit", "--quiet", "--message", "fixture"]);

    let inside = s.work.join("state");
    let args = ["start", "--state", inside.to_str().unwrap(), "--run", "r"];
    let refused = s.runner(&[&args[..], &["--workflow", "r.yaml", "--budget", "9"]].concat());
    assert_eq!(refused.status.code(), Some(1));
    assert!(!inside.exists());

    s.start("r", SAMPLE, "9", &["scope=scope.txt"]);
    s.next("r");
    s.submit("r", "write", "{\"scenarios\": 1}\n", "2");
    assert_eq!(s.next("r"), "run `r` is complete");
    assert!(s.state.join("runs/r/record").read_dir().unwrap().count() > 1);
    assert_eq!(git(&s.work, &["status", "--porcelain", "--ignored"]), "");
}

#[test]
fn outputs_stored_by_run() {
    let s = Scratch::new("outputs");
    s.start("r", SAMPLE, "9", &["scope=scope.txt"]);
    s.next("r");
    s.submit("r", "write", "{\"scenarios\": 1}\n", "2");
    s.next("r");
    let write = fs::read_to_string(s.state.join("runs/r/steps/write/1")).unwrap();
    assert_eq!(write, "{\"scenarios\": 1}\n");
    let hash = fs::read_to_string(s.state.join("runs/r/steps/record/1")).unwrap();
    assert_eq!(
        hash.trim(),
        git(&s.work, &["hash-object", "expected.json"]).trim()
    );
    for (step, output) in [
        ("write", "runs/r/steps/write/1"),
        ("record", "runs/r/steps/record/1"),
    ] {
        assert_eq!(s.results("r", step)[0]["output"], output);
    }

    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../schemas/examples/inventory.json");
    let mut pack: Value = serde_json::from_slice(&fs::read(examples).unwrap()).unwrap();
    pack["scenarios"][0]["implementation"] =
        json!({ "result": "passed", "artifact": "runs/r/steps/record/1" });
    let matrix = check_pack(&pack);
    assert_eq!(matrix[0]["level"], "implemented");
}

/// Checks a pack with the specification pack checker, built from this workspace.
fn check_pack(pack: &Value) -> Value {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../schemas/Cargo.toml");
    let mut child = Command::new(env!("CARGO"))
        .args(["run", "--quiet", "--locked", "--manifest-path"])
        .arg(manifest)
        .args(["--", "validate"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    serde_json::to_writer(child.stdin.take().unwrap(), pack).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn agent_success_claim_does_not_advance() {
    let s = Scratch::new("claim");
    s.start("r", SAMPLE, "9", &["scope=scope.txt"]);
    let order = s.next("r");
    assert_eq!(
        (order["step"].as_str(), order["agent"].as_str()),
        (Some("write"), Some("Sage"))
    );
    let verdict = s.submit(
        "r",
        "write",
        r#"{"status":"success","summary":"all checks pass"}"#,
        "2",
    );
    assert_eq!(verdict.trim(), "step `write` failed its check");

    let status = s.status("r");
    assert_eq!(status["current"], "write");
    assert_eq!(s.results("r", "record"), Vec::<Value>::new());
    let repair = &status["repairs"][0];
    assert_eq!(repair["role"], "Sage");
    assert_eq!(repair["inputs"]["scope"], "runs/r/inputs/scope/1");
    assert!(
        repair["expected"]
            .as_str()
            .unwrap()
            .contains("expected.json")
    );
    // The status line comes first; the validator's own output, such as a git warning, follows.
    let actual = repair["actual"].as_str().unwrap();
    let ended = actual.lines().next().unwrap();
    assert!(ended.ends_with("` exited with status 1"), "{actual}");
    assert_eq!(repair["artifacts"][0], "runs/r/steps/write/1");

    let retry = s.next("r");
    assert_eq!(
        (retry["step"].as_str(), retry["attempt"].as_u64()),
        (Some("write"), Some(2))
    );
}

#[test]
fn decision_only_on_budget() {
    let s = Scratch::new("decision");
    let failing = SAMPLE.replace(
        r#"[git, hash-object, "{input:write}"]"#,
        "[git, hash-object, absent.txt]",
    );
    let once = SAMPLE.replace("attempts: 2", "attempts: 1");
    s.start("missing", SAMPLE, "9", &[]);
    s.start("attempts", &once, "9", &["scope=scope.txt"]);
    s.next("attempts");
    s.submit("attempts", "write", "{}", "1");
    s.start("failure", &failing, "9", &["scope=scope.txt"]);
    s.next("failure");
    s.submit("failure", "write", "{\"scenarios\": 1}\n", "1");
    // `start` refuses a definition with a path that skips a required check, so this run's
    // recorded workflow loses the check afterwards, as an edit to the state directory would.
    s.start("checks", SAMPLE, "9", &["scope=scope.txt"]);
    let record = s.state.join("runs/checks/record");
    let latest = record.read_dir().unwrap().count();
    let saved = fs::read(record.join(format!("{latest}.json"))).unwrap();
    let mut saved: Value = serde_json::from_slice(&saved).unwrap();
    let workflow = saved["workflow"].as_str().unwrap();
    saved["workflow"] = workflow.replace("    checks: [scenarios]\n", "").into();
    let edited = serde_json::to_vec(&saved).unwrap();
    fs::write(record.join(format!("{}.json", latest + 1)), edited).unwrap();
    s.next("checks");
    s.submit("checks", "write", "{\"scenarios\": 1}\n", "1");
    s.start("budget", SAMPLE, "2", &["scope=scope.txt"]);
    let unstartable = SAMPLE.replace(
        r#"[git, hash-object, "{input:write}"]"#,
        "[no-such-program-for-runner-tests]",
    );
    s.start("unstartable", &unstartable, "9", &["scope=scope.txt"]);
    s.next("unstartable");
    s.submit("unstartable", "write", "{\"scenarios\": 1}\n", "1");

    let blocks = [
        ("missing", "write", "missing-input"),
        ("attempts", "write", "attempts"),
        ("failure", "record", "failure-transition"),
        ("checks", "record", "missing-checks"),
        ("budget", "write", "spending"),
    ];
    let continues = [
        "`scope` has a checked value",
        "a corrected input after diagnosis",
        "a corrected input",
        "passing results for `scenarios`",
        "an operator authorizes at least 1 more",
    ];
    for ((run, step, cause), when) in blocks.into_iter().zip(continues) {
        let block = &s.next(run)["blocked"];
        assert_eq!(
            (&block["step"], &block["cause"], &block["resume_when"]),
            (&json!(step), &json!(cause), &json!(when)),
            "{run}"
        );
        let decision = &block["decision"];
        if cause == "spending" {
            assert_eq!(decision, &json!({ "needed": 3, "remaining": 2 }));
        } else {
            assert!(decision.is_null(), "{run} requested a decision");
        }
    }
    let block = &s.next("unstartable")["blocked"];
    let when = block["resume_when"].as_str().unwrap();
    assert_eq!(
        (&block["step"], &block["cause"]),
        (&json!("record"), &json!("failure-transition"))
    );
    assert!(
        when.starts_with(
            "a new run whose step programs start: cannot start `no-such-program-for-runner-tests`: "
        ),
        "{when}"
    );
}

/// A step that reads an output the run can't have produced yet never starts: `start` refuses
/// the definition, so no run blocks waiting for that output.
#[test]
fn start_refuses_a_read_before_its_step_passes() {
    let s = Scratch::new("unproduced");
    // `write` reads the output of `record`, which runs only after `write` passes.
    let unproduced = SAMPLE.replacen("    inputs: [scope]\n", "    inputs: [scope, record]\n", 1);
    fs::write(s.work.join("unproduced.yaml"), unproduced).unwrap();
    let out = s.runner(&[
        "start",
        "--state",
        s.state.to_str().unwrap(),
        "--run",
        "r",
        "--workflow",
        "unproduced.yaml",
        "--budget",
        "9",
        "--input",
        "scope=scope.txt",
    ]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(
            "step `write` reads the output of `record`, but a path from the start step reaches \
             `write` before `record` passes"
        ),
        "{stderr}"
    );
    assert!(!s.state.join("runs/r").exists());
}

/// Prepares from the scope, then needs a client package before Sage writes scenarios.
const PACKAGED: &str = r#"
name: packaged
inputs: [scope, client]
required_checks: [scenarios]
start: prepare
steps:
  - id: prepare
    kind: command
    command: [git, hash-object, "{input:scope}"]
    inputs: [scope]
    output_schema: result.schema.json
    validation: [git, hash-object, "{output}"]
    transitions: { success: write, failure: blocked }
    limits: { attempts: 1, minutes: 5, spending: 0 }
    after_interruption: { mode: rerun }
  - id: write
    kind: agent
    agent: Sage
    inputs: [prepare, client]
    output_schema: result.schema.json
    validation: [git, diff, --no-index, --quiet, expected.json, "{output}"]
    checks: [scenarios]
    transitions: { success: complete, failure: write }
    limits: { attempts: 2, minutes: 5, spending: 3 }
    after_interruption: { mode: rerun }
"#;

#[test]
fn blocked_step_resumes_same_run() {
    let s = Scratch::new("resume");
    s.start("blocked", PACKAGED, "9", &["scope=scope.txt"]);
    s.start("ready", SAMPLE, "9", &["scope=scope.txt"]);
    assert_eq!(s.next("blocked")["blocked"]["step"], "write");
    let before = s.status("blocked");

    s.next("ready");
    s.submit("ready", "write", "{\"scenarios\": 1}\n", "2");
    assert_eq!(s.next("ready"), "run `ready` is complete");
    assert_eq!(s.next("blocked")["blocked"]["cause"], "missing-input");
    let after = s.status("blocked");
    assert_eq!(
        (&after["budget"], &after["results"]),
        (&before["budget"], &before["results"])
    );

    fs::write(s.work.join("client.txt"), "example-client 1.0\n").unwrap();
    s.ok("blocked", "supply", &["--input", "client=client.txt"]);
    let order = s.next("blocked");
    assert_eq!(
        (order["step"].as_str(), order["attempt"].as_u64()),
        (Some("write"), Some(1))
    );
    assert_eq!(s.results("blocked", "prepare").len(), 1);
    s.submit("blocked", "write", "{\"scenarios\": 1}\n", "2");
    assert_eq!(s.next("blocked"), "run `blocked` is complete");
}

#[test]
fn authorization_increase_keeps_spending() {
    let s = Scratch::new("authorize");
    let reviewed = SAMPLE
        .replace(
            "kind: command\n    command: [git, hash-object, \"{input:write}\"]",
            "kind: agent\n    agent: Ellis",
        )
        .replace("spending: 0", "spending: 5");
    s.start("r", &reviewed, "3", &["scope=scope.txt"]);
    assert_eq!(s.next("r")["reserved"], 3);
    s.submit("r", "write", "{\"scenarios\": 1}\n", "3");
    let block = s.next("r")["blocked"].clone();
    assert_eq!(block["decision"], json!({ "needed": 5, "remaining": 0 }));

    let out = s.ok("r", "authorize", &["--amount", "5"]);
    let budget: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        budget["budget"],
        json!({ "authorized": 8, "spent": 3, "reserved": 0 })
    );
    let order = s.next("r");
    assert_eq!(
        (order["step"].as_str(), order["reserved"].as_u64()),
        (Some("record"), Some(5))
    );
}

#[test]
fn failed_write_blocks_paid_dispatch() {
    let s = Scratch::new("write");
    s.start("r", SAMPLE, "9", &["scope=scope.txt"]);
    let record = s.state.join("runs/r/record");
    let versions = record.read_dir().unwrap().count();
    let obstruction = record.join(format!("{}.json", versions + 1));
    fs::create_dir(&obstruction).unwrap();
    let state = s.state.to_str().unwrap();
    let failed = s.runner(&["next", "--state", state, "--run", "r"]);
    assert_eq!(failed.status.code(), Some(1));
    assert!(
        failed.stdout.is_empty(),
        "dispatched without a durable reservation"
    );
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(stderr.contains("cannot write the run record"), "{stderr}");

    fs::remove_dir(&obstruction).unwrap();
    let status = s.status("r");
    assert_eq!(
        (status["budget"]["reserved"].as_u64(), &status["pending"]),
        (Some(0), &Value::Null)
    );
    let order = s.next("r");
    assert_eq!(
        (order["attempt"].as_u64(), order["reserved"].as_u64()),
        (Some(1), Some(3))
    );
}

/// Two command steps, each reading one input.
const TWO_INPUTS: &str = r#"
name: two-inputs
inputs: [first, second]
required_checks: [hashed]
start: one
steps:
  - id: one
    kind: command
    command: [git, hash-object, "{input:first}"]
    inputs: [first]
    output_schema: result.schema.json
    validation: [git, hash-object, "{output}"]
    transitions: { success: two, failure: blocked }
    limits: { attempts: 1, minutes: 5, spending: 1 }
    after_interruption: { mode: rerun }
  - id: two
    kind: command
    command: [git, hash-object, "{input:second}"]
    inputs: [second]
    output_schema: result.schema.json
    validation: [git, hash-object, "{output}"]
    checks: [hashed]
    transitions: { success: complete, failure: blocked }
    limits: { attempts: 1, minutes: 5, spending: 1 }
    after_interruption: { mode: rerun }
"#;

/// Only files are versions of the record, so a stray directory with a version's name
/// doesn't stop the run from being read or advanced.
#[test]
fn stray_directory_is_not_a_record_version() {
    let s = Scratch::new("stray");
    s.start("r", SAMPLE, "9", &["scope=scope.txt"]);
    fs::create_dir(s.state.join("runs/r/record/99.json")).unwrap();
    assert_eq!(s.status("r")["run"], "r");
    assert_eq!(s.next("r")["step"], "write");
}

/// A symbolic link at the next version's name blocks the write for good, so the command says
/// it cannot write the record instead of asking for a retry that fails the same way.
#[cfg(unix)]
#[test]
fn symbolic_link_at_the_next_record_version_is_a_write_error() {
    let s = Scratch::new("version-link");
    s.start("r", SAMPLE, "9", &["scope=scope.txt"]);
    let record = s.state.join("runs/r/record");
    let latest = fs::read_dir(&record).unwrap().count();
    let blocked = record.join(format!("{}.json", latest + 1));
    std::os::unix::fs::symlink(record.join("1.json"), &blocked).unwrap();
    fs::write(s.work.join("scope.txt"), "gadgets\n").unwrap();

    let state = s.state.to_str().unwrap();
    let out = s.runner(&[
        "supply",
        "--state",
        state,
        "--run",
        "r",
        "--input",
        "scope=scope.txt",
    ]);

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{stderr}");
    assert!(stderr.contains("cannot write the run record"), "{stderr}");
}

/// A `supply` whose file matches the latest input version keeps no new version of the input,
/// and editing the workflow file after `start` doesn't change the run.
#[test]
fn unchanged_supply_and_later_workflow_edit_leave_the_run_alone() {
    let s = Scratch::new("unchanged");
    s.start("r", SAMPLE, "9", &["scope=scope.txt"]);
    let kept = || {
        let dir = s.state.join("runs/r/inputs/scope");
        fs::read_dir(dir).unwrap().count()
    };
    let before = s.status("r");

    let same = s.ok("r", "supply", &["--input", "scope=scope.txt"]);
    assert_eq!(same.trim(), "input `scope` is unchanged");
    let after = s.status("r");
    assert_eq!((kept(), &after["inputs"]), (1, &before["inputs"]));
    assert_eq!(after["current"], before["current"]);

    let edited = SAMPLE.replace("start: write", "start: record");
    fs::write(s.work.join("r.yaml"), edited).unwrap();
    assert_eq!(s.status("r")["workflow"], SAMPLE);
    assert_eq!(s.next("r")["step"], "write");
}

#[test]
fn reuse_checks_inputs() {
    let s = Scratch::new("reuse");
    fs::write(s.work.join("first.txt"), "one\n").unwrap();
    fs::write(s.work.join("second.txt"), "two\n").unwrap();
    s.start(
        "r",
        TWO_INPUTS,
        "9",
        &["first=first.txt", "second=second.txt"],
    );
    assert_eq!(s.next("r"), "run `r` is complete");

    let same = s.ok("r", "supply", &["--input", "first=first.txt"]);
    assert_eq!(same.trim(), "input `first` is unchanged");
    fs::write(s.work.join("second.txt"), "changed\n").unwrap();
    s.ok("r", "supply", &["--input", "second=second.txt"]);
    assert_eq!(s.next("r"), "run `r` is complete");

    assert_eq!(s.results("r", "one").len(), 1);
    let two = s.results("r", "two");
    assert_eq!(two.len(), 2);
    assert_eq!(two[1]["inputs"]["second"], "runs/r/inputs/second/2");
    let status = s.status("r");
    let reused: Vec<(&str, bool)> = status["transitions"]
        .as_array()
        .unwrap()
        .iter()
        .skip(2)
        .map(|t| (t["from"].as_str().unwrap(), t["reused"].as_bool().unwrap()))
        .collect();
    assert_eq!(reused, [("one", true), ("two", false)]);
    assert_eq!(status["budget"]["spent"], 3);
}

/// A failed check that leads back to an earlier step sends the repair to that step's agent as a
/// new attempt instead of reusing the step's earlier pass.
#[test]
fn failure_routed_back_dispatches_the_earlier_step() {
    let s = Scratch::new("routed-back");
    let routed = SAMPLE
        .replace(
            r#"[git, hash-object, "{input:write}"]"#,
            "[git, hash-object, absent.txt]",
        )
        .replace(
            "transitions: { success: complete, failure: blocked }",
            "transitions: { success: complete, failure: write }",
        );
    s.start("r", &routed, "9", &["scope=scope.txt"]);
    s.next("r");
    s.submit("r", "write", "{\"scenarios\": 1}\n", "1");

    let order = s.next("r");
    assert_eq!(
        (&order["step"], &order["agent"], &order["attempt"]),
        (&json!("write"), &json!("Sage"), &json!(2)),
        "{order}"
    );
    let status = s.status("r");
    let repair = &status["repairs"][0];
    assert_eq!(
        (&repair["step"], &repair["role"], &repair["expected"]),
        (
            &json!("record"),
            &json!("Sage"),
            &json!("`git hash-object absent.txt` exits with status 0")
        )
    );
    let reused = status["transitions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["reused"] == true);
    assert!(!reused, "{}", status["transitions"]);
}
/// Sage writes, a command stamps the scope, and Ellis reviews. A failed review, and a passing
/// review that finds a wrong expectation, both send the run back to the stamp.
const REWORK: &str = r#"
name: rework
inputs: [scope]
required_checks: [review]
start: write
steps:
  - id: write
    kind: agent
    agent: Sage
    inputs: [scope]
    output_schema: result.schema.json
    validation: [git, hash-object, "{output}"]
    transitions: { success: stamp, failure: blocked }
    limits: { attempts: 1, minutes: 5, spending: 1 }
    after_interruption: { mode: rerun }
  - id: stamp
    kind: command
    command: [git, hash-object, "{input:scope}"]
    inputs: [scope]
    output_schema: result.schema.json
    validation: [git, hash-object, "{output}"]
    transitions: { success: review, failure: blocked }
    limits: { attempts: 3, minutes: 5, spending: 0 }
    after_interruption: { mode: rerun }
  - id: review
    kind: agent
    agent: Ellis
    inputs: [scope]
    output_schema: result.schema.json
    validation: [git, diff, --no-index, --quiet, expected.json, "{output}"]
    checks: [review]
    transitions:
      success: complete
      failure: stamp
      branches:
        - when: /expectation
          to: stamp
    limits: { attempts: 3, minutes: 5, spending: 1 }
    after_interruption: { mode: rerun }
"#;

/// A command step that a failure or a branch routes back to runs again instead of reusing its
/// earlier pass.
#[test]
fn routed_back_command_step_runs_again() {
    let s = Scratch::new("routed-command");
    fs::write(s.work.join("expected.json"), "{\"expectation\": true}\n").unwrap();
    s.start("r", REWORK, "9", &["scope=scope.txt"]);
    s.next("r");
    s.submit("r", "write", "{}\n", "1");
    assert_eq!(s.next("r")["attempt"], 1);
    // The review fails, and its failure transition leads to `stamp`.
    s.submit("r", "review", "{\"expectation\": false}\n", "1");
    let order = s.next("r");
    assert_eq!(
        (&order["step"], &order["attempt"]),
        (&json!("review"), &json!(2))
    );
    // The review passes, and its branch leads to `stamp`.
    s.submit("r", "review", "{\"expectation\": true}\n", "1");
    let order = s.next("r");
    assert_eq!(
        (&order["step"], &order["attempt"]),
        (&json!("review"), &json!(3))
    );

    let attempts: Vec<Value> = s
        .results("r", "stamp")
        .iter()
        .map(|r| r["attempt"].clone())
        .collect();
    assert_eq!(attempts, [json!(1), json!(2), json!(3)]);
    let status = s.status("r");
    let reused = status["transitions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["reused"] == true);
    assert!(!reused, "{}", status["transitions"]);
}

#[test]
fn changed_input_keeps_cited_outputs() {
    let s = Scratch::new("cited");
    let any_output = SAMPLE.replace(
        r#"[git, diff, --no-index, --quiet, expected.json, "{output}"]"#,
        r#"[git, hash-object, "{output}"]"#,
    );
    s.start("r", &any_output, "9", &["scope=scope.txt"]);
    s.next("r");
    s.submit("r", "write", "first\n", "2");
    assert_eq!(s.next("r"), "run `r` is complete");

    fs::write(s.work.join("scope.txt"), "gadgets\n").unwrap();
    s.ok("r", "supply", &["--input", "scope=scope.txt"]);
    assert_eq!(s.next("r")["attempt"], 1);
    s.submit("r", "write", "second\n", "2");
    assert_eq!(s.next("r"), "run `r` is complete");

    let records = s.results("r", "record");
    assert_eq!(
        records.len(),
        2,
        "the dependent step was reused with a stale input"
    );
    let writes = s.results("r", "write");
    let cited: Vec<&str> = writes
        .iter()
        .map(|r| r["output"].as_str().unwrap())
        .collect();
    assert_eq!(writes[1]["attempt"], 1);
    assert_ne!(cited[0], cited[1], "a new result replaced a cited output");
    assert_eq!(
        fs::read_to_string(s.state.join(cited[0])).unwrap(),
        "first\n"
    );
    assert_eq!(records[1]["inputs"]["write"], cited[1]);
}

/// A check whose failure sends the run back to the step that built the checked output.
const REPAIR_LOOP: &str = r#"
name: repair-loop
inputs: [scope]
required_checks: [scenarios]
start: build
steps:
  - id: build
    kind: agent
    agent: Rowan
    inputs: [scope]
    output_schema: result.schema.json
    validation: [git, hash-object, "{output}"]
    transitions: { success: check, failure: build }
    limits: { attempts: 3, minutes: 5, spending: 1 }
    after_interruption: { mode: rerun }
  - id: check
    kind: agent
    agent: Ellis
    inputs: [build]
    output_schema: result.schema.json
    validation: [git, diff, --no-index, --quiet, expected.json, "{output}"]
    checks: [scenarios]
    transitions: { success: complete, failure: build }
    limits: { attempts: 3, minutes: 5, spending: 1 }
    after_interruption: { mode: rerun }
"#;

#[test]
fn failed_check_sends_the_repair_to_the_builder() {
    let s = Scratch::new("repair-loop");
    s.start("r", REPAIR_LOOP, "9", &["scope=scope.txt"]);
    assert_eq!(s.next("r")["step"], "build");
    s.submit("r", "build", "{\"expectation\": false}\n", "1");
    let first = s.next("r");
    assert_eq!(first["step"], "check");
    s.submit("r", "check", "{\"scenarios\": 0}\n", "1");

    let order = s.next("r");
    assert_eq!(
        (order["step"].as_str(), order["agent"].as_str()),
        (Some("build"), Some("Rowan")),
        "the check ran again on the output it rejected"
    );
    assert_eq!(order["attempt"], 2);
    let repairs = s.status("r")["repairs"].clone();
    assert_eq!(repairs[0]["role"], "Rowan");
    assert_eq!(
        order["repairs"].as_array().map(Vec::len),
        Some(1),
        "the builder's work order lacks the check's repair task"
    );
    let given = &order["repairs"][0];
    assert_eq!(
        (&given["step"], &given["role"]),
        (&json!("check"), &json!("Rowan"))
    );
    assert_eq!(given["expected"], repairs[0]["expected"]);
    assert_eq!(given["actual"], repairs[0]["actual"]);
    assert!(
        !given["actual"].as_str().unwrap().is_empty(),
        "the task says nothing about what happened"
    );

    s.submit("r", "build", "{\"expectation\": true}\n", "1");
    let second = s.next("r");
    assert_eq!(second["step"], "check");
    assert_ne!(
        second["inputs"]["build"], first["inputs"]["build"],
        "the check did not read the rebuilt output"
    );
    s.submit("r", "check", "{\"scenarios\": 1}\n", "1");
    assert_eq!(s.next("r"), "run `r` is complete");
}

/// Acceptance failures go to Ellis for triage, which routes a wrong expectation to Sage.
const TRIAGE: &str = r#"
name: triage
inputs: [scope]
required_checks: [acceptance]
start: acceptance
steps:
  - id: acceptance
    kind: command
    command: [git, hash-object, absent.txt]
    inputs: [scope]
    output_schema: result.schema.json
    validation: [git, hash-object, "{output}"]
    checks: [acceptance]
    transitions: { success: complete, failure: triage }
    limits: { attempts: 2, minutes: 5, spending: 0 }
    after_interruption: { mode: rerun }
  - id: triage
    kind: agent
    agent: Ellis
    inputs: [scope]
    output_schema: result.schema.json
    validation: [git, hash-object, "{output}"]
    transitions:
      success: repair
      failure: blocked
      branches:
        - when: /expectation
          to: scenario-review
    limits: { attempts: 1, minutes: 5, spending: 1 }
    after_interruption: { mode: rerun }
  - id: scenario-review
    kind: agent
    agent: Sage
    inputs: [triage]
    output_schema: result.schema.json
    validation: [git, hash-object, "{output}"]
    transitions: { success: acceptance, failure: blocked }
    limits: { attempts: 1, minutes: 5, spending: 1 }
    after_interruption: { mode: rerun }
  - id: repair
    kind: agent
    agent: Rowan
    inputs: [triage]
    output_schema: result.schema.json
    validation: [git, hash-object, "{output}"]
    transitions: { success: acceptance, failure: blocked }
    limits: { attempts: 1, minutes: 5, spending: 1 }
    after_interruption: { mode: rerun }
"#;

#[test]
fn test_expectation_failure_goes_to_scenario_review() {
    let s = Scratch::new("expectation");
    s.start("r", TRIAGE, "9", &["scope=scope.txt"]);
    assert_eq!(s.next("r")["agent"], "Ellis");
    s.submit("r", "triage", r#"{"expectation": true}"#, "1");
    let order = s.next("r");
    assert_eq!(
        (order["step"].as_str(), order["agent"].as_str()),
        (Some("scenario-review"), Some("Sage"))
    );
    let status = s.status("r");
    let roles: Vec<&str> = status["repairs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["Ellis"]);
}

/// A command step that stops its own runner the first time it runs, as a crash would. Each run
/// of the command appends a line to `runs.log`.
#[cfg(unix)]
const CRASH: &str = r#"
name: crash
inputs: [scope]
required_checks: [scenarios]
start: record
steps:
  - id: record
    kind: command
    command: [sh, -c, 'echo run >> runs.log; test -e crashed || { touch crashed; kill -9 $PPID; exit 0; }; cat "$0"', "{input:scope}"]
    inputs: [scope]
    output_schema: result.schema.json
    validation: [git, hash-object, "{output}"]
    checks: [scenarios]
    transitions: { success: complete, failure: blocked }
    limits: { attempts: 2, minutes: 1, spending: 1 }
    after_interruption: { mode: rerun }
"#;

/// Checks whether the interrupted command took effect: prints the scope and exits with the
/// status written in `verdict`.
#[cfg(unix)]
const VERIFY: &str =
    r#"{ mode: verify, command: [sh, -c, 'cat "$0"; exit $(cat verdict)', "{input:scope}"] }"#;

/// Starts a run of `CRASH` with `after_interruption` set to `after`, stops its runner during the
/// command step, and returns the run's directories and what the next `next` printed.
#[cfg(unix)]
fn interrupted(test: &str, after: &str, verdict: &str) -> (Scratch, Value) {
    interrupted_in(
        Scratch::new(&format!("interrupted-{test}")),
        test,
        after,
        verdict,
    )
}

/// What `interrupted` does, in the scratch folder `s`.
#[cfg(unix)]
fn interrupted_in(s: Scratch, test: &str, after: &str, verdict: &str) -> (Scratch, Value) {
    use std::os::unix::process::ExitStatusExt;

    fs::write(s.work.join("verdict"), verdict).unwrap();
    s.start(
        "r",
        &CRASH.replace("{ mode: rerun }", after),
        "9",
        &["scope=scope.txt"],
    );
    let state = s.state.to_str().unwrap();
    let crashed = s.runner(&["next", "--state", state, "--run", "r"]);
    assert_eq!(crashed.status.signal(), Some(9), "{test}");
    let status = s.status("r");
    assert_eq!(
        (&status["pending"]["step"], &status["budget"]["reserved"]),
        (&json!("record"), &json!(1)),
        "{test}"
    );
    let next = s.next("r");
    (s, next)
}

#[cfg(unix)]
#[test]
fn interrupted_command_step_follows_its_mode() {
    let runs = |s: &Scratch| fs::read_to_string(s.work.join("runs.log")).unwrap();

    // `rerun`, and a verification that finds the action didn't take effect, charge the
    // interrupted attempt's reservation and run the command again as attempt 2.
    for (test, after) in [("rerun", "{ mode: rerun }"), ("not-applied", VERIFY)] {
        let (s, next) = interrupted(test, after, "1");
        assert_eq!(next, "run `r` is complete", "{test}");
        let attempts: Vec<(Value, Value)> = s
            .results("r", "record")
            .iter()
            .map(|r| (r["attempt"].clone(), r["passed"].clone()))
            .collect();
        assert_eq!(
            attempts,
            [(json!(1), json!(false)), (json!(2), json!(true))],
            "{test}"
        );
        assert_eq!(s.status("r")["budget"]["spent"], 2, "{test}");
        assert_eq!(runs(&s), "run\nrun\n", "{test}");
    }

    // A verification that finds the action took effect supplies the step's output, which is
    // checked like any other, and the command doesn't run again.
    let (s, next) = interrupted("applied", VERIFY, "0");
    assert_eq!(next, "run `r` is complete");
    let results = s.results("r", "record");
    assert_eq!((results.len(), &results[0]["passed"]), (1, &json!(true)));
    let output = fs::read_to_string(s.state.join("runs/r/steps/record/1")).unwrap();
    assert_eq!(output, "widgets\n");
    assert_eq!(s.status("r")["budget"]["spent"], 1);
    assert_eq!(runs(&s), "run\n");

    // Any other verification status leaves the outcome unknown, so the step blocks for
    // diagnosis instead of running again.
    let (s, next) = interrupted("unknown", VERIFY, "3");
    let block = &next["blocked"];
    assert_eq!(
        (&block["cause"], &block["role"], &block["decision"]),
        (&json!("unknown-outcome"), &json!("Noor"), &Value::Null)
    );
    let status = s.status("r");
    assert_eq!(
        (&status["pending"], &status["budget"]["spent"]),
        (&Value::Null, &json!(1))
    );
    assert_eq!(s.results("r", "record"), Vec::<Value>::new());
    assert_eq!(runs(&s), "run\n");
}

/// `supply` of a changed input lifts an `unknown-outcome` block, as the guide says, and the step
/// then runs again on the changed input; an unchanged file doesn't lift it.
#[cfg(unix)]
#[test]
fn changed_input_continues_an_unknown_outcome() {
    let (s, next) = interrupted("unknown-supply", VERIFY, "3");
    assert_eq!(next["blocked"]["cause"], "unknown-outcome");

    s.ok("r", "supply", &["--input", "scope=scope.txt"]);
    assert_eq!(s.status("r")["blocked"]["cause"], "unknown-outcome");

    fs::write(s.work.join("scope.txt"), "gadgets\n").unwrap();
    s.ok("r", "supply", &["--input", "scope=scope.txt"]);
    assert_eq!(s.status("r")["blocked"], Value::Null);
    assert_eq!(s.next("r"), "run `r` is complete");
    let runs = fs::read_to_string(s.work.join("runs.log")).unwrap();
    assert_eq!(runs, "run\nrun\n");
}

/// `supply` while a stopped command step is pending names `next`, which settles that step.
#[cfg(unix)]
#[test]
fn supply_names_next_for_an_interrupted_command() {
    use std::os::unix::process::ExitStatusExt;

    let s = Scratch::new("supply-interrupted");
    s.start("r", CRASH, "9", &["scope=scope.txt"]);
    let state = s.state.to_str().unwrap();
    let crashed = s.runner(&["next", "--state", state, "--run", "r"]);
    assert_eq!(crashed.status.signal(), Some(9));
    let supply = s.runner(&[
        "supply",
        "--state",
        state,
        "--run",
        "r",
        "--input",
        "scope=scope.txt",
    ]);
    assert_eq!(supply.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&supply.stderr);
    assert!(
        stderr.contains("step `record` is awaiting its result; run `next` to settle it"),
        "{stderr}"
    );
}
/// A command step that copies its input. `TICK` in its command or validation makes that program
/// start a background process that appends a line to `ticks` five times a second and ends after 750.
#[cfg(unix)]
const SLOW: &str = r#"
name: slow
inputs: [scope]
required_checks: [scenarios]
start: record
steps:
  - id: record
    kind: command
    command: [sh, -c, 'cat "$0"; COMMAND', "{input:scope}"]
    inputs: [scope]
    output_schema: result.schema.json
    validation: [sh, -c, 'VALIDATION']
    checks: [scenarios]
    transitions: { success: complete, failure: blocked }
    limits: { attempts: 1, minutes: 1, spending: 1 }
    after_interruption: { mode: rerun }
"#;

#[cfg(unix)]
const TICK: &str =
    "(i=0; while [ $i -lt 750 ]; do echo tick >> ticks; i=$((i+1)); sleep 0.2; done) & wait";

#[cfg(unix)]
#[test]
fn step_stops_at_time_limit() {
    use std::{thread, time::Duration};

    let ticks = |s: &Scratch| {
        let ticks = fs::read_to_string(s.work.join("ticks")).unwrap();
        ticks.lines().count()
    };
    // An interrupted step's verification command that runs past the limit leaves the outcome
    // unknown.
    let verify = VERIFY.replace("exit $(cat verdict)", TICK);
    let verifying = thread::spawn(move || {
        let s = Scratch::new("interrupted-slow-verify");
        s.shorten();
        interrupted_in(s, "slow-verify", &verify, "0")
    });
    let runs = [
        ("COMMAND", "VALIDATION", ""),
        ("VALIDATION", "COMMAND", "widgets\n"),
    ]
    .map(|(slow, quick, output)| {
        let s = Scratch::new(&format!("time-limit-{slow}"));
        s.shorten();
        let workflow = SLOW.replace(slow, TICK).replace(quick, "true");
        s.start("r", &workflow, "9", &["scope=scope.txt"]);
        let next = Command::new(env!("CARGO_BIN_EXE_runner"))
            .args(["next", "--state", s.state.to_str().unwrap(), "--run", "r"])
            .env_remove(MINUTE)
            .envs(s.minute())
            .current_dir(&s.work)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        (s, next, output, slow)
    });
    let (verified, next) = verifying.join().unwrap();
    assert_eq!(next["blocked"]["cause"], "unknown-outcome");
    let verify_ticks = ticks(&verified);
    assert!((15..100).contains(&verify_ticks), "{verify_ticks} ticks");
    for (s, mut next, output, slow) in runs {
        assert!(next.wait().unwrap().success());
        let stopped = ticks(&s);
        assert!((15..100).contains(&stopped), "{stopped} ticks");
        thread::sleep(Duration::from_secs(3));
        assert_eq!(ticks(&s), stopped);
        let status = s.status("r");
        assert_eq!(
            (&status["status"], &status["blocked"]["cause"]),
            (&json!("blocked"), &json!("failure-transition"))
        );
        assert_eq!(s.results("r", "record")[0]["passed"], false);
        let actual = status["repairs"][0]["actual"].as_str().unwrap();
        let stopped = "` ran past the step's time limit and was stopped";
        assert!(actual.ends_with(stopped), "{actual}");
        // The repair task expects success from the program that ran past the limit.
        let expected = status["repairs"][0]["expected"].as_str().unwrap();
        let command = expected.contains(r#"cat "$0""#);
        assert_eq!(command, slow == "COMMAND", "{expected}");
        let retained = fs::read_to_string(s.state.join("runs/r/steps/record/1")).unwrap();
        assert_eq!(retained, output);
    }
    assert_eq!(ticks(&verified), verify_ticks);
}

#[test]
fn failed_start_can_be_retried_with_the_same_id() {
    let s = Scratch::new("retry");
    fs::write(s.work.join("r.yaml"), SAMPLE).unwrap();
    let state = s.state.to_str().unwrap();
    let start = [
        "start",
        "--state",
        state,
        "--run",
        "r",
        "--workflow",
        "r.yaml",
        "--budget",
        "9",
    ];
    let bogus = s.runner(&[&start[..], &["--input", "bogus=scope.txt"]].concat());
    assert_eq!(bogus.status.code(), Some(1));
    let unreadable = s.runner(&[&start[..], &["--input", "scope=missing.txt"]].concat());
    assert_eq!(unreadable.status.code(), Some(1));

    s.start("r", SAMPLE, "9", &["scope=scope.txt"]);
    assert_eq!(s.status("r")["inputs"]["scope"], 1);

    // A start that stopped after it created the run directory and before it wrote version 1.
    fs::create_dir_all(s.state.join("runs/q/record")).unwrap();
    s.start("q", SAMPLE, "9", &["scope=scope.txt"]);
    assert_eq!(s.status("q")["current"], "write");

    let again = s.runner(&[&start[..], &["--input", "scope=scope.txt"]].concat());
    assert_eq!(again.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&again.stderr),
        "run `r` already exists\n"
    );
}

/// `start` validates and stores one read of the workflow file. The file here is a pipe that
/// yields a valid workflow on its first open and one the validator rejects on its second.
#[cfg(unix)]
#[test]
fn start_stores_the_text_it_validated() {
    use std::{
        fs::OpenOptions,
        io::{Read, Write},
        os::unix::fs::OpenOptionsExt,
        thread,
        time::Duration,
    };

    let s = Scratch::new("single-read");
    let fifo = s.work.join("workflow.yaml");
    let made = Command::new("mkfifo").arg(&fifo).status().unwrap();
    assert!(made.success());
    let invalid = SAMPLE.replace(
        "    inputs: [scope]\n    output_schema",
        "    inputs: [missing]\n    output_schema",
    );
    let writer = {
        let (fifo, texts) = (fifo.clone(), [SAMPLE.to_owned(), invalid]);
        thread::spawn(move || {
            for text in texts {
                let mut pipe = OpenOptions::new().write(true).open(&fifo).unwrap();
                let _ = pipe.write_all(text.as_bytes());
                drop(pipe);
                // The first reader reaches end of file before the second open.
                thread::sleep(Duration::from_secs(1));
            }
        })
    };
    let state = s.state.to_str().unwrap();
    let started = s.runner(&[
        "start",
        "--state",
        state,
        "--run",
        "r",
        "--workflow",
        fifo.to_str().unwrap(),
        "--budget",
        "9",
        "--input",
        "scope=scope.txt",
    ]);
    // Release a writer that waits for a second reader.
    let mut drain = OpenOptions::new()
        .read(true)
        .custom_flags(0o4000)
        .open(&fifo)
        .unwrap();
    while !writer.is_finished() {
        let _ = drain.read(&mut [0; 4096]);
        thread::sleep(Duration::from_millis(10));
    }
    writer.join().unwrap();

    let stderr = String::from_utf8_lossy(&started.stderr);
    assert!(started.status.success(), "{stderr}");
    assert_eq!(s.status("r")["workflow"], SAMPLE);
}

#[test]
fn supply_never_replaces_an_input_version_another_writer_kept() {
    let s = Scratch::new("kept-input");
    s.start("r", SAMPLE, "9", &["scope=scope.txt"]);
    // Another `supply` kept version 2 of the input and hasn't written its record yet.
    let other = s.state.join("runs/r/inputs/scope/2");
    fs::write(&other, "other\n").unwrap();

    let changed = s.root.join("scope.txt");
    fs::write(&changed, "gadgets\n").unwrap();
    let input = format!("scope={}", changed.to_str().unwrap());
    s.ok("r", "supply", &["--input", &input]);

    assert_eq!(fs::read_to_string(&other).unwrap(), "other\n");
    let cited = s.status("r")["inputs"]["scope"].as_u64().unwrap();
    let kept = s.state.join(format!("runs/r/inputs/scope/{cited}"));
    assert_eq!(fs::read_to_string(kept).unwrap(), "gadgets\n");
}

#[test]
fn submit_never_replaces_an_output_another_writer_kept() {
    let s = Scratch::new("kept-output");
    s.start("r", SAMPLE, "9", &["scope=scope.txt"]);
    s.next("r");
    // Another `submit` for the same step kept its output and hasn't written its record yet.
    let other = s.state.join("runs/r/steps/write/1");
    fs::create_dir_all(other.parent().unwrap()).unwrap();
    fs::write(&other, "other\n").unwrap();

    s.submit("r", "write", "{\"scenarios\": 1}\n", "2");

    assert_eq!(fs::read_to_string(&other).unwrap(), "other\n");
    let cited = s.results("r", "write")[0]["output"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(cited, "runs/r/steps/write/1");
    let kept = fs::read_to_string(s.state.join(&cited)).unwrap();
    assert_eq!(kept, "{\"scenarios\": 1}\n");
}

/// A result cites a location no earlier result cites, even after a skipped number: the next
/// result starts after the highest number the step's results cite.
#[test]
fn identical_output_after_a_skipped_number_cites_a_new_location() {
    let s = Scratch::new("skipped");
    let any_output = SAMPLE.replace(
        r#"[git, diff, --no-index, --quiet, expected.json, "{output}"]"#,
        r#"[git, hash-object, "{output}"]"#,
    );
    s.start("r", &any_output, "9", &["scope=scope.txt"]);
    s.next("r");
    // Another `submit` for the step kept location 1 with other bytes and never recorded it.
    let other = s.state.join("runs/r/steps/write/1");
    fs::create_dir_all(other.parent().unwrap()).unwrap();
    fs::write(&other, "other\n").unwrap();
    s.submit("r", "write", "same\n", "2");
    assert_eq!(s.next("r"), "run `r` is complete");

    fs::write(s.work.join("scope.txt"), "gadgets\n").unwrap();
    s.ok("r", "supply", &["--input", "scope=scope.txt"]);
    s.next("r");
    s.submit("r", "write", "same\n", "2");
    assert_eq!(s.next("r"), "run `r` is complete");

    let cited: Vec<String> = s
        .results("r", "write")
        .iter()
        .map(|r| r["output"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(cited, ["runs/r/steps/write/2", "runs/r/steps/write/3"]);
    assert_eq!(
        s.results("r", "record").len(),
        2,
        "the dependent step ran again"
    );
}

/// Starts run `r` with the state directory given exactly as `state`, from the working tree.
fn start_with_state(s: &Scratch, state: &str) -> Output {
    fs::write(s.work.join("r.yaml"), SAMPLE).unwrap();
    s.runner(&[
        "start",
        "--state",
        state,
        "--run",
        "r",
        "--workflow",
        "r.yaml",
        "--budget",
        "9",
    ])
}

#[test]
fn state_outside_the_tree_through_a_parent_component_is_accepted() {
    let s = Scratch::new("parent");
    git(&s.work, &["init", "--quiet"]);
    let out = start_with_state(&s, "../outside");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(s.root.join("outside/runs/r/record/1.json").is_file());
}

#[cfg(unix)]
#[test]
fn state_inside_the_tree_through_a_symbolic_link_is_refused() {
    let s = Scratch::new("link");
    git(&s.work, &["init", "--quiet"]);
    fs::create_dir(s.work.join("inner")).unwrap();
    let link = s.root.join("link");
    std::os::unix::fs::symlink(s.work.join("inner"), &link).unwrap();
    let out = start_with_state(&s, link.join("state").to_str().unwrap());
    assert_eq!(out.status.code(), Some(1));
    assert!(!s.work.join("inner/state").exists());
}
