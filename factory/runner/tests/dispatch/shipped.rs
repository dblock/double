//! The runner with the shipped `prompts` check: a build that committed its work and returned an
//! empty scenario list is asked once for the list, and the answer that lists it passes. An agent
//! can check its draft, and a target base with notes after the commit doesn't repeat a step. Each
//! shipped step whose prompt commits goes to an agent that can run commands.
use crate::support::{Scratch, commit_all, head, text};
use factory_runner::agent;
use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use yaml_rust2::YamlLoader;

/// The repository this test runs from.
fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Files the build check reads, relative to the repository root.
const FILES: &[&str] = &[
    "factory/workflows/service-build.yaml",
    "factory/schemas/pack.schema.json",
    "docs/services/services.yaml",
];

/// Directories the build check reads, copied whole, relative to the repository root.
const DIRS: &[&str] = &["factory/workflows/schemas", "factory/prompts/service-build"];

/// Files of the Microsoft Graph service the build changes, all within the paths the registry
/// gives it.
const CHANGED: &[&str] = &[
    "crates/azure-double/src/graph.rs",
    "crates/azure-double/src/graph/auth.rs",
    "crates/azure-double/src/graph/membership.rs",
    "crates/azure-double/src/graph/query.rs",
    "docs/services/graph/routes.md",
    "tests/acceptance/graph/Fixture.cs",
    "tests/acceptance/graph/Graph.Acceptance.csproj",
    "tests/acceptance/graph/Program.cs",
];

/// A location discovery read, cited by each scenario the recorded build left unimplemented.
const READ: &str = "https://learn.microsoft.com/en-us/graph/api/overview?view=graph-rest-1.0";

/// A package at the root of the working tree that builds and passes its tests, with a lockfile
/// so that `--locked` passes, and a `.gitignore` that keeps its build output out of Git. From
/// contract 27 the shipped check builds the package at the build's commit.
const PACKAGE: &[(&str, &str)] = &[
    (".gitignore", "target/\n"),
    (
        "Cargo.toml",
        "[package]\nname = \"graph\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    ),
    (
        "Cargo.lock",
        "version = 4\n\n[[package]]\nname = \"graph\"\nversion = \"0.1.0\"\n",
    ),
    (
        "src/lib.rs",
        "//! The package the stand-in build commits.\n",
    ),
];

/// Builds the shipped `prompts` check in the directory that holds this test's own build, where
/// the workspace build has usually left it, and returns the executable.
#[expect(
    clippy::disallowed_methods,
    reason = "the test harness owns its environment, arguments, and scratch directories"
)]
fn prompts_binary() -> PathBuf {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = Command::new(cargo)
        .args(["build", "--quiet", "--locked", "--offline", "-j", "6"])
        .args(["-p", "factory-prompts-check", "--bin", "prompts"])
        .arg("--message-format=json")
        .arg("--manifest-path")
        .arg(repo().join("Cargo.toml"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|message| message["target"]["name"] == "prompts" && message["executable"].is_string())
        .unwrap()["executable"]
        .as_str()
        .map(PathBuf::from)
        .unwrap()
}

/// Copies the files the build check reads into the scratch working tree.
fn copy_inputs(work: &Path) {
    for file in FILES {
        let to = work.join(file);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(repo().join(file), to).unwrap();
    }
    for dir in DIRS {
        let to = work.join(dir);
        fs::create_dir_all(&to).unwrap();
        for entry in fs::read_dir(repo().join(dir)).unwrap() {
            let entry = entry.unwrap();
            fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    }
}

/// The production `step`'s `inputs` list, as written, such as
/// `[write-and-validate-scenarios, target-base]`.
fn production_inputs(work: &Path, step: &str) -> String {
    let production = fs::read_to_string(work.join("factory/workflows/service-build.yaml")).unwrap();
    let step = production
        .split(&format!("  - id: {step}\n"))
        .nth(1)
        .unwrap();
    let line = step
        .lines()
        .find(|line| line.trim_start().starts_with("inputs:"));
    line.unwrap()
        .trim()
        .trim_start_matches("inputs:")
        .trim()
        .to_owned()
}

/// A workflow with one build step whose inputs and check are the production build-the-fake
/// step's, as the production workflow runs it, so the dispatch renders every prompt line the
/// production step gets. The step opts in to being asked again after a commit as the production
/// step does, and has a single attempt.
fn workflow(work: &Path) -> String {
    let production = fs::read_to_string(work.join("factory/workflows/service-build.yaml")).unwrap();
    let validation = production
        .lines()
        .find(|line| line.contains("--step, build-the-fake,"))
        .unwrap()
        .trim();
    let inputs = production_inputs(work, "build-the-fake");
    format!(
        "name: flow
inputs: {inputs}
required_checks: [scenarios]
start: build
steps:
  - id: build
    kind: agent
    agent: Rowan
    inputs: {inputs}
    ask_again_after_commit: true
    output_schema: result.schema.json
    {validation}
    checks: [scenarios]
    transitions: {{ success: complete, failure: build }}
    limits: {{ attempts: 1, minutes: 5, spending: 5 }}
    after_interruption: {{ mode: rerun }}
"
    )
}

/// Makes the production build-the-fake prompt the prompt of the flow's `build` step.
fn production_prompt(work: &Path) {
    let prompts = work.join("factory/prompts");
    fs::create_dir_all(prompts.join("flow")).unwrap();
    let from = prompts.join("service-build/build-the-fake.md");
    fs::copy(from, prompts.join("flow/build.md")).unwrap();
}

/// The build-the-fake output the Graph run returned, based on `base` and committed at the head
/// the stand-in substitutes, with sources for the scenarios it left unimplemented.
fn recorded(base: &str) -> Value {
    let file =
        repo().join("factory/fixtures/prompts/service-build/recorded/graph-build-the-fake.json");
    let mut build: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    build["base"] = json!(base);
    build["commit"] = json!("{head}");
    for entry in build["scenarios"].as_array_mut().unwrap() {
        if entry["status"] == "not-implemented" {
            entry["sources"] = json!([READ]);
        }
    }
    build
}

/// Scenarios that lock each scenario `build` implemented and leave the rest unlocked.
fn scenarios_for(build: &Value) -> Value {
    let scenarios: Vec<Value> = build["scenarios"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            json!({
                "case": { "id": entry["id"], "expected_result": entry["expected_result"] },
                "locked": entry["status"] == "implemented",
                "required": true
            })
        })
        .collect();
    json!({ "service": "graph", "awaiting_reference": false, "unsupported": [], "scenarios": scenarios })
}

/// A build that committed its Graph files and returned an empty scenario list fails the shipped
/// check with exit status 3, so the runner asks the step once for the list instead of using its
/// only attempt. The production prompt the second dispatch reads names the commit and asks for its
/// result without new work, and the answer that lists the same commit passes the same check. The
/// tree holds a package that builds, which the check builds with the host's cargo, since the test
/// has no build image.
pub(crate) fn shipped_check_asks_a_committed_build_for_its_list() {
    let scratch = Scratch::new("shipped-unlisted");
    let work = scratch.work.clone();
    copy_inputs(&work);
    production_prompt(&work);
    fs::write(work.join("flow.yaml"), workflow(&work)).unwrap();
    for path in CHANGED {
        let file = work.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "before\n").unwrap();
    }
    for (path, text) in PACKAGE {
        let file = work.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    let base = commit_all(&work, "Base");
    let build = recorded(&base);
    let mut unlisted = build.clone();
    unlisted["scenarios"] = json!([]);
    let scenarios = scratch.root.join("scenarios.json");
    fs::write(&scenarios, scenarios_for(&build).to_string()).unwrap();
    let discovery = scratch.root.join("discovery.json");
    fs::write(&discovery, json!({ "read": [READ] }).to_string()).unwrap();

    let prompts = prompts_binary();
    scratch.use_checks(prompts.parent().unwrap());
    scratch.var("DOUBLE_PROMPTS_HOST_CARGO", "1");
    let dir = work.to_str().unwrap();
    scratch.answers(&json!({
        "build": [
            { "output": unlisted.to_string(), "spent": 1, "commit": dir, "paths": CHANGED },
            { "output": build.to_string(), "spent": 1, "at": dir },
        ],
    }));
    let target = scratch.root.join("target-base.txt");
    fs::write(&target, format!("{base}\n")).unwrap();
    let scope = scratch.root.join("scope.json");
    fs::write(&scope, json!({ "service": "graph" }).to_string()).unwrap();
    let crates = scratch.root.join("crates.json");
    fs::write(
        &crates,
        json!({ "base": base, "commit": base, "crates": [] }).to_string(),
    )
    .unwrap();
    let registration = scratch.root.join("registration.json");
    fs::write(
        &registration,
        json!({ "service": "graph", "base": base, "commit": base }).to_string(),
    )
    .unwrap();
    let given = [
        ("write-and-validate-scenarios", scenarios),
        ("build-protocol-crates", crates),
        ("register-service", registration),
        ("discover-behavior", discovery),
        ("select-scope", scope),
        ("target-base", target),
    ];
    let mut args = ["--workflow", "flow.yaml", "--budget", "20"]
        .map(String::from)
        .to_vec();
    for name in production_inputs(&work, "build-the-fake")
        .trim_matches(['[', ']'])
        .split(", ")
    {
        let (_, file) = given.iter().find(|(given, _)| *given == name).unwrap();
        args.extend(["--input".to_owned(), format!("{name}={}", file.display())]);
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = scratch.launch("shipped-unlisted", &args);
    let shown = format!("{}\n{}", text(&out.stdout), text(&out.stderr));
    assert!(out.status.success(), "{shown}");

    assert_eq!(scratch.dispatched_steps(), ["build", "build"]);
    let committed = head(&work);
    let second = &scratch.dispatches()[1];
    asks_for_the_commit(second, &committed);
    let repairs = &second["repairs"];
    let actual = repairs[0]["actual"].as_str().unwrap();
    assert!(
        actual.contains("exited with status 3") && actual.contains("scenarios-unlisted"),
        "{actual}"
    );
    let status = scratch.status("shipped-unlisted");
    assert_eq!(status["status"], "complete", "{status}");
    let answer = fs::read(second["output"].as_str().unwrap()).unwrap();
    let answer: Value = serde_json::from_slice(&answer).unwrap();
    assert_eq!(answer["commit"], json!(committed), "{answer}");
    assert_eq!(head(&work), committed);
}

/// Asserts that the second dispatch's rendered prompt, the production build prompt with its
/// repair task, asks for the result of `commit` and tells the build to leave it unchanged.
fn asks_for_the_commit(dispatch: &Value, commit: &str) {
    let prompt = fs::read_to_string(dispatch["prompt"].as_str().unwrap()).unwrap();
    let (template, repair) = prompt
        .split_once("## Earlier attempts failed their checks")
        .unwrap();
    assert!(template.starts_with("# Build the fake"), "{template}");
    let section = template
        .split_once("## Asked for the result of a commit")
        .unwrap()
        .1;
    for wanted in [
        "Don't do steps 1 to 10 again",
        "don't start from",
        "Leave the service worktree and the named commit unchanged",
        "make no new commit",
        "Return the complete result for the named commit",
    ] {
        assert!(section.contains(wanted), "{wanted:?} is not in:\n{section}");
    }
    let expected = dispatch["repairs"][0]["expected"].as_str().unwrap();
    for text in [repair, expected] {
        assert!(text.contains(commit), "{commit} is not in:\n{text}");
        assert!(text.contains("make no new commit"), "{text}");
    }
}

/// A `target-base` input that names the commit on its first line and goes on with notes for the
/// agents reaches the shipped check through the production crate step's command. The correct
/// all-HTTP result passes on the first attempt instead of failing `target-base-unresolved` until
/// the attempts run out.
pub(crate) fn target_base_notes_do_not_repeat_the_crate_step() {
    let scratch = Scratch::new("shipped-target-base");
    let work = scratch.work.clone();
    copy_inputs(&work);
    let step = "build-protocol-crates";
    let prompts = work.join("factory/prompts");
    fs::create_dir_all(prompts.join("flow")).unwrap();
    fs::copy(
        prompts.join(format!("service-build/{step}.md")),
        prompts.join(format!("flow/{step}.md")),
    )
    .unwrap();
    let production = fs::read_to_string(work.join("factory/workflows/service-build.yaml")).unwrap();
    let validation = production
        .lines()
        .find(|line| line.contains(&format!("--step, {step},")))
        .unwrap()
        .trim();
    // The flow has no official integration, so its check gets none, as a production run outside
    // the `both` outcome gets it empty, which the check reads as absent.
    let pair = ", --input, integrate-before-double, \"{input:integrate-before-double}\"";
    assert!(validation.contains(pair), "{validation}");
    let validation = validation.replace(pair, "");
    let inputs = production_inputs(&work, step);
    fs::write(
        work.join("flow.yaml"),
        format!(
            "name: flow
inputs: {inputs}
required_checks: [scenarios]
start: {step}
steps:
  - id: {step}
    kind: agent
    agent: Rowan
    inputs: {inputs}
    output_schema: result.schema.json
    {validation}
    checks: [scenarios]
    transitions: {{ success: complete, failure: {step} }}
    limits: {{ attempts: 3, minutes: 5, spending: 5 }}
    after_interruption: {{ mode: rerun }}
"
        ),
    )
    .unwrap();
    let base = commit_all(&work, "Base");

    let fixtures = repo().join("factory/fixtures/prompts/service-build/returned");
    let target = scratch.root.join("target-base.md");
    fs::write(
        &target,
        format!("{base}\n\n# Target base\n\nStart from the commit above.\n"),
    )
    .unwrap();
    let given = [
        ("discover-behavior", fixtures.join("discover-behavior.json")),
        ("select-scope", fixtures.join("select-scope.json")),
        ("target-base", target),
    ];
    let binary = prompts_binary();
    scratch.use_checks(binary.parent().unwrap());
    let output = json!({ "base": base, "commit": base, "crates": [] }).to_string();
    let answer = json!({ "output": output, "spent": 1 });
    scratch.answers(&json!({ step: [answer, answer, answer] }));
    let mut args = ["--workflow", "flow.yaml", "--budget", "20"]
        .map(String::from)
        .to_vec();
    for (name, file) in &given {
        args.extend(["--input".to_owned(), format!("{name}={}", file.display())]);
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = scratch.launch("shipped-target-base", &args);
    let shown = format!("{}\n{}", text(&out.stdout), text(&out.stderr));

    let status = scratch.status("shipped-target-base");
    assert_eq!(status["status"], "complete", "{status}\n{shown}");
    assert_eq!(scratch.dispatched_steps(), [step]);
}

/// The scenarios step's production validation and prompt in a one-step flow whose step runs as
/// `agent` with `attempts` attempts.
fn scenarios_workflow(work: &Path, agent: &str, attempts: u32) -> String {
    let production = fs::read_to_string(work.join("factory/workflows/service-build.yaml")).unwrap();
    let mut validation = production
        .lines()
        .find(|line| line.contains("--step, write-and-validate-scenarios,"))
        .unwrap()
        .trim()
        .to_owned();
    let step = production
        .split("  - id: write-and-validate-scenarios\n")
        .nth(1)
        .unwrap();
    let step = step.split("\n  - id: ").next().unwrap();
    let optional = step
        .lines()
        .find_map(|line| line.trim().strip_prefix("optional_inputs:"))
        .unwrap_or_default()
        .trim()
        .trim_matches(['[', ']']);
    // The flow has no step that an optional input names, so its check gets none of them, as a
    // production run that didn't take that step gets each one empty, which the check reads as
    // absent.
    for name in optional.split(", ").filter(|name| !name.is_empty()) {
        let pair = format!(", --input, {name}, \"{{input:{name}}}\"");
        assert!(validation.contains(&pair), "{validation}");
        validation = validation.replace(&pair, "");
    }
    let inputs = production_inputs(work, "write-and-validate-scenarios");
    format!(
        "name: flow
inputs: {inputs}
required_checks: [scenarios]
start: write-and-validate-scenarios
steps:
  - id: write-and-validate-scenarios
    kind: agent
    agent: {agent}
    inputs: {inputs}
    reads_own_output: true
    output_schema: result.schema.json
    {validation}
    checks: [scenarios]
    transitions: {{ success: complete, failure: write-and-validate-scenarios }}
    limits: {{ attempts: {attempts}, minutes: 5, spending: 5 }}
    after_interruption: {{ mode: rerun }}
"
    )
}

/// The scenarios output the shipped check passes, and the same output with a requirement
/// paraphrased, which the check reports as `requirement-narrowed`.
fn scenarios_outputs() -> (String, String) {
    let fixtures = repo().join("factory/fixtures/prompts/service-build");
    let fixed =
        fs::read_to_string(fixtures.join("returned/write-and-validate-scenarios.json")).unwrap();
    let paraphrase = "the poller reaches a terminal state";
    assert!(fixed.contains(paraphrase));
    let narrowed = fixed.replace(paraphrase, "the delete completes");
    (fixed, narrowed)
}

/// Runs the scenarios step of `scenarios_workflow` as `agent` under the shipped check, with the
/// production prompt and the shipped agent definitions, and the stand-in's `answers` for it.
fn run_scenarios(scratch: &Scratch, run: &str, agent: &str, attempts: u32, answers: &Value) {
    let work = scratch.work.clone();
    copy_inputs(&work);
    let agents = "factory/com.github.copilot/agents";
    fs::create_dir_all(work.join(agents)).unwrap();
    for entry in fs::read_dir(repo().join(agents)).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), work.join(agents).join(entry.file_name())).unwrap();
    }
    let prompts = work.join("factory/prompts");
    fs::create_dir_all(prompts.join("flow")).unwrap();
    fs::copy(
        prompts.join("service-build/write-and-validate-scenarios.md"),
        prompts.join("flow/write-and-validate-scenarios.md"),
    )
    .unwrap();
    fs::write(
        work.join("flow.yaml"),
        scenarios_workflow(&work, agent, attempts),
    )
    .unwrap();

    let fixtures = repo().join("factory/fixtures/prompts/service-build");
    let kept = |from: &str, to: &str| {
        let file = scratch.root.join(to);
        fs::copy(fixtures.join(from), &file).unwrap();
        file
    };
    let binary = prompts_binary();
    scratch.use_checks(binary.parent().unwrap());
    scratch.answers(&json!({ "write-and-validate-scenarios": answers }));
    let given = [
        (
            "references",
            kept("inputs/references.json", "references.json"),
        ),
        (
            "discover-behavior",
            kept("returned/discover-behavior.json", "discovery.json"),
        ),
        (
            "select-scope",
            kept("returned/select-scope.json", "scope.json"),
        ),
    ];
    let mut args = ["--workflow", "flow.yaml", "--budget", "20"]
        .map(String::from)
        .to_vec();
    for (name, file) in &given {
        args.extend(["--input".to_owned(), format!("{name}={}", file.display())]);
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = scratch.launch(run, &args);
    let shown = format!("{}\n{}", text(&out.stdout), text(&out.stderr));
    assert!(out.status.success(), "{shown}");
}

/// An agent that can run commands, whose first scenarios draft paraphrases a requirement, so the
/// shipped check reports `requirement-narrowed`, runs the check command its prompt gives,
/// corrects the draft, and replies. The step passes on its only attempt.
pub(crate) fn agent_runs_the_step_check_on_its_draft() {
    let scratch = Scratch::new("shipped-draft");
    let (fixed, narrowed) = scenarios_outputs();
    let dir = scratch.work.clone();
    let answers = json!([{
        "check": { "first": narrowed, "fixed": fixed, "dir": dir },
        "spent": 1
    }]);
    run_scenarios(&scratch, "shipped-draft", "Marin", 1, &answers);

    assert_eq!(scratch.dispatched_steps(), ["write-and-validate-scenarios"]);
    let first = fs::read_to_string(scratch.root.join("script.json.first")).unwrap();
    assert!(
        first.contains("write-and-validate-scenarios: requirement-narrowed: rg-delete: poller"),
        "{first}"
    );
    let status = scratch.status("shipped-draft");
    assert_eq!(status["status"], "complete", "{status}");
    let results = status["results"].as_array().unwrap();
    assert_eq!(results.len(), 1, "{status}");
    assert_eq!(results[0]["passed"], true, "{status}");
}

/// The command a step prompt gives its agent to commit, the one every factory step commits with.
const COMMITS: &str = "git -c core.hooksPath= commit";

/// Each shipped agent step whose prompt tells its agent to commit dispatches an agent whose
/// definition grants `shell`, since an agent without it can't run Git and returns no commit.
pub(crate) fn steps_that_commit_go_to_an_agent_with_a_shell() {
    let mut committing = Vec::new();
    let mut unable = Vec::new();
    for entry in fs::read_dir(repo().join("factory/workflows")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|extension| extension != "yaml") {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        let workflow = &YamlLoader::load_from_str(&text).unwrap()[0];
        let name = workflow["name"].as_str().unwrap();
        for step in workflow["steps"].as_vec().unwrap() {
            let (Some(id), Some(agent)) = (step["id"].as_str(), step["agent"].as_str()) else {
                continue;
            };
            let prompt = repo().join(format!("factory/prompts/{name}/{id}.md"));
            if !fs::read_to_string(prompt).unwrap().contains(COMMITS) {
                continue;
            }
            committing.push(format!("{name}/{id}"));
            let file = agent.to_lowercase();
            let definition =
                repo().join(format!("factory/com.github.copilot/agents/{file}.agent.md"));
            if !agent::read(agent, &fs::read_to_string(definition).unwrap()).runs_commands() {
                unable.push(format!("{name}/{id} dispatches {agent}"));
            }
        }
    }
    assert!(!committing.is_empty(), "no shipped step prompt commits");
    assert!(
        unable.is_empty(),
        "these steps tell an agent without `shell` to commit: {unable:?}"
    );
}

/// The heading of the production prompts' draft check section.
const DRAFT_HEADING: &str = "## Check your draft before you reply\n";

/// An agent whose definition grants `shell` gets the production prompt's draft check section:
/// its heading, the draft's path in the worktree's `target/factory-draft` folder, and the step's
/// check as a command line that starts the shipped check on that draft with `--draft`.
pub(crate) fn agent_with_a_shell_gets_the_draft_check() {
    let scratch = Scratch::new("shipped-shell");
    let (fixed, _) = scenarios_outputs();
    let answers = json!([{ "output": fixed, "spent": 1 }]);
    run_scenarios(&scratch, "shipped-shell", "Marin", 1, &answers);

    let prompt = fs::read_to_string(scratch.dispatches()[0]["prompt"].as_str().unwrap()).unwrap();
    assert!(prompt.contains(DRAFT_HEADING), "{prompt}");
    let draft = prompt
        .lines()
        .find_map(|line| line.strip_prefix("1. Write your draft of the output to `"))
        .and_then(|rest| rest.strip_suffix("`."))
        .unwrap_or_else(|| panic!("{prompt}"));
    assert!(
        Path::new(draft).ends_with("target/factory-draft/write-and-validate-scenarios.json"),
        "{prompt}"
    );
    let command = prompt
        .lines()
        .map(str::trim)
        .find(|line| line.ends_with(" --draft"))
        .unwrap_or_else(|| panic!("{prompt}"));
    let program = Path::new(command.split(' ').next().unwrap());
    assert_eq!(program.file_stem().unwrap(), "prompts", "{command}");
    assert!(program.is_absolute(), "{command}");
    assert!(
        command.contains(" --step write-and-validate-scenarios "),
        "{command}"
    );
    assert!(
        command.contains(&format!(" --output {draft} ")),
        "{command}"
    );
    assert!(
        !prompt.contains("{check}") && !prompt.contains("{draft}"),
        "{prompt}"
    );
}

/// Asserts that `prompt` has no part of the draft check section: no heading, command, draft
/// path, or instruction to run it.
fn has_no_draft_check(prompt: &str) {
    for text in [
        DRAFT_HEADING.trim_end(),
        "Run it yourself",
        "draft check",
        "--draft",
        "factory-draft",
        "{check}",
        "{draft}",
    ] {
        assert!(!prompt.contains(text), "`{text}` in:\n{prompt}");
    }
}

/// An agent whose definition grants no `shell` gets none of the production prompt's draft check
/// section, since it can't run the command, and the runner makes no draft folder for it.
pub(crate) fn agent_without_a_shell_gets_no_draft_check() {
    let scratch = Scratch::new("shipped-no-shell");
    let (fixed, _) = scenarios_outputs();
    let answers = json!([{ "output": fixed, "spent": 1 }]);
    run_scenarios(&scratch, "shipped-no-shell", "Sage", 1, &answers);

    let prompt = fs::read_to_string(scratch.dispatches()[0]["prompt"].as_str().unwrap()).unwrap();
    has_no_draft_check(&prompt);
    assert!(prompt.contains("\n## Output\n"), "{prompt}");
    assert!(!scratch.work.join("target/factory-draft").exists());
    let status = scratch.status("shipped-no-shell");
    assert_eq!(status["status"], "complete", "{status}");
}

/// The check the runner runs after the reply still decides the step of an agent that gets no
/// draft check: a reply that paraphrases a requirement fails it with `requirement-narrowed`, and
/// the corrected reply on the next attempt passes.
pub(crate) fn reply_without_a_draft_check_still_fails_the_step_check() {
    let scratch = Scratch::new("shipped-no-shell-fails");
    let (fixed, narrowed) = scenarios_outputs();
    let answers = json!([
        { "output": narrowed, "spent": 1 },
        { "output": fixed, "spent": 1 },
    ]);
    run_scenarios(&scratch, "shipped-no-shell-fails", "Sage", 2, &answers);

    let dispatches = scratch.dispatches();
    assert_eq!(dispatches.len(), 2);
    has_no_draft_check(&fs::read_to_string(dispatches[0]["prompt"].as_str().unwrap()).unwrap());
    let actual = dispatches[1]["repairs"][0]["actual"].as_str().unwrap();
    assert!(
        actual.contains("write-and-validate-scenarios: requirement-narrowed: rg-delete: poller"),
        "{actual}"
    );
    let status = scratch.status("shipped-no-shell-fails");
    let results = status["results"].as_array().unwrap();
    assert_eq!(
        results
            .iter()
            .map(|result| &result["passed"])
            .collect::<Vec<_>>(),
        [&json!(false), &json!(true)],
        "{status}"
    );
    assert_eq!(status["status"], "complete", "{status}");
}
