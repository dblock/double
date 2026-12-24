//! The production workflow under the real runner, with stand-ins for agents and acceptance.
use crate::{
    adapter::script_acceptance,
    early::{
        NO_REQUESTS, dependency_client, discovery_asking_about_dependency, scope_with_dependency,
    },
    external::scope_with_arm_operations,
    questions::{DECLINED, asked, declined_question},
    rerun::prior,
    support::{
        CONTRACT, Tree, WORKFLOW, authorized, both_scope, checked, fixture, official_scope, repo,
        scenario,
    },
};
use serde_json::{Map, Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

const AGENT_STEPS: &[&str] = &[
    "select-scope",
    "discover-behavior",
    "write-and-validate-scenarios",
    "build-protocol-crates",
    "build-the-fake",
    "check-and-repair",
    "write-service-docs",
    "publish-results",
];

/// Resolves the Cargo-built runner without copying it into temporary storage. The build also
/// puts `copilot-dispatch` beside it.
#[expect(
    clippy::disallowed_methods,
    reason = "the test harness owns its environment, arguments, and scratch directories"
)]
pub(crate) fn build_runner() -> PathBuf {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = Command::new(cargo)
        .args(["build", "--quiet", "--locked", "--offline", "-j", "6"])
        .args([
            "-p",
            "factory-runner",
            "--bin",
            "runner",
            "--bin",
            "copilot-dispatch",
            "--message-format=json",
        ])
        .arg("--manifest-path")
        .arg(repo().join("Cargo.toml"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "building the runner failed: {stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let message = stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|message| message["target"]["name"] == "runner" && message["executable"].is_string())
        .unwrap();
    PathBuf::from(message["executable"].as_str().unwrap())
}

/// The build request every walk sends unless it names an outcome.
const SERVICE: &str = "Azure Resource Manager resource groups\n";

/// A build request that asks for the official emulator and then the double.
const BOTH: &str = "Azure Resource Manager resource groups\n\nOutcome: both\n";

/// The service-build workflow from before outcomes, byte for byte, which a run started then
/// stays pinned to.
const PREDECESSOR: &str = "factory/fixtures/prompts/service-build/pinned/service-build.yaml";

/// A run of the production workflow in a private tree.
struct Walk {
    tree: Tree,
    runner: PathBuf,
    script: PathBuf,
    inputs: Vec<String>,
}

impl Walk {
    /// Agents answer with each step's fixture unless `answers` lists other outputs for it. The
    /// tree's copy is a Git repository with a package at its root that builds and passes its
    /// tests, and each build starts from and returns its first commit.
    fn new(test: &str, references: &Value, answers: &[(&str, Vec<Value>)]) -> Self {
        Self::requesting(test, SERVICE, references, answers)
    }

    /// A walk whose build request is `service`. A step outside the agent steps, such as a step
    /// of a workflow a call step runs, answers only with the outputs `answers` lists for it.
    fn requesting(
        test: &str,
        service: &str,
        references: &Value,
        answers: &[(&str, Vec<Value>)],
    ) -> Self {
        let tree = Tree::new(test);
        script_acceptance(&tree, 0, &fixture("run-acceptance"));
        package_stand_in(&tree.work());
        let base = commit_all(&tree.work(), "Base");
        let integration = integrated(&tree.work(), &base, answers);
        let start = integration.as_deref().unwrap_or(&base);
        let runner = build_runner();
        let mut script = Map::new();
        for step in AGENT_STEPS {
            let given = answers.iter().find(|(name, _)| name == step);
            let mut outputs =
                given.map_or_else(|| vec![fixture(step)], |(_, outputs)| outputs.clone());
            for output in outputs.iter_mut().filter(|output| output.is_object()) {
                if matches!(*step, "build-protocol-crates" | "build-the-fake") {
                    output["commit"] = json!(start);
                    output["base"] = json!(start);
                } else if let (true, Some(integration), Some(official)) = (
                    *step == "publish-results",
                    &integration,
                    output.get_mut("official"),
                ) {
                    committed_at(official, &base, integration);
                }
            }
            script.insert((*step).to_owned(), Value::Array(outputs));
        }
        for (step, outputs) in answers {
            if !AGENT_STEPS.contains(step) {
                let mut outputs = outputs.clone();
                if let (Some(integration), true) = (&integration, step.ends_with("/return-result"))
                {
                    for output in &mut outputs {
                        committed_at(output, &base, integration);
                    }
                }
                script.insert((*step).to_owned(), Value::Array(outputs));
            }
        }
        let script_path = tree.write("answers", &Value::Object(script));
        let mut inputs = Vec::new();
        let use_case = fixture("use-case");
        for (name, text) in [
            ("service", service),
            ("use-case", use_case.as_str().unwrap()),
            ("target-base", "main\n"),
        ] {
            let path = tree.root.join("files").join(format!("{name}.txt"));
            fs::write(&path, text).unwrap();
            inputs.push(format!("{name}={}", path.display()));
        }
        let versions =
            json!({ "api": ["2022-09-01"], "clients": { "azure-mgmt-resource": "23.1.1" } });
        let decisions = json!({ "decisions": [] });
        for (name, value) in [
            ("versions", &versions),
            ("references", references),
            ("package-decisions", &decisions),
            ("test-decisions", &decisions),
        ] {
            inputs.push(format!("{name}={}", tree.write(name, value).display()));
        }
        Self {
            tree,
            runner,
            script: script_path,
            inputs,
        }
    }

    fn runner_command(&self) -> Command {
        let mut command = Command::new(&self.runner);
        self.tree.environment(&mut command);
        command
            .env("HOME", &self.tree.root)
            .env("USERPROFILE", &self.tree.root)
            .env_remove("FACTORY_RUNNER_MINUTE")
            .current_dir(self.tree.work())
            .stdin(Stdio::null());
        command
    }

    /// Makes the scripted crate and service builds start from and return `commit`.
    fn start_builds_at(&self, commit: &str) {
        let mut script: Value = serde_json::from_slice(&fs::read(&self.script).unwrap()).unwrap();
        for step in ["build-protocol-crates", "build-the-fake"] {
            let outputs = script[step].as_array_mut().unwrap();
            for output in outputs.iter_mut().filter(|output| output.is_object()) {
                output["commit"] = json!(commit);
                output["base"] = json!(commit);
            }
        }
        fs::write(&self.script, script.to_string()).unwrap();
    }

    fn state(&self) -> String {
        self.tree.root.join("state").display().to_string()
    }

    /// Starts `run` with the walk's inputs without taking a step: on the workflow from before
    /// outcomes when `pinned`, which then finds the current workflow in the tree, as a run
    /// started before outcomes does.
    fn start(&self, run: &str, pinned: bool) {
        let work = self.tree.work();
        let workflow = work.join(WORKFLOW);
        let current = fs::read_to_string(&workflow).unwrap();
        if pinned {
            fs::copy(repo().join(PREDECESSOR), &workflow).unwrap();
        }
        let dir = work.display().to_string();
        let mut start = vec![
            "--workflow",
            WORKFLOW,
            "--budget",
            "1000",
            "--workdir",
            &dir,
        ];
        for input in &self.inputs {
            start.extend(["--input", input]);
        }
        self.runner(run, "start", &start);
        fs::write(&workflow, &current).unwrap();
    }

    /// Runs the workflow to its end with the stand-in dispatch program.
    fn run(&self, run: &str) -> Output {
        self.run_as(run, "dispatch")
    }

    /// Runs the workflow as [`Walk::run`] does, with the dispatch stand-in started as `mode`.
    fn run_as(&self, run: &str, mode: &str) -> Output {
        let mut command = self.runner_command();
        command
            .args(["run", "--state", &self.state(), "--run", run])
            .args(["--workflow", WORKFLOW, "--budget", "1000", "--workdir"])
            .arg(self.tree.work());
        for input in &self.inputs {
            command.args(["--input", input]);
        }
        command
            .arg("--")
            .arg(env::current_exe().unwrap())
            .arg(mode)
            .arg(&self.script);
        command.output().unwrap()
    }

    /// Runs the workflow to its end with `copilot-dispatch` as the dispatch program and this
    /// binary standing in for Copilot, so each agent's reply goes through the dispatcher.
    fn run_copilot(&self, run: &str) -> Output {
        let dispatch = self
            .runner
            .with_file_name(format!("copilot-dispatch{}", env::consts::EXE_SUFFIX));
        let mut command = self.runner_command();
        command
            .env_remove("COPILOT_HOME")
            .args(["run", "--state", &self.state(), "--run", run])
            .args(["--workflow", WORKFLOW, "--budget", "1000", "--workdir"])
            .arg(self.tree.work());
        for input in &self.inputs {
            command.args(["--input", input]);
        }
        command
            .arg("--")
            .arg(dispatch)
            .arg("--copilot")
            .arg(env::current_exe().unwrap())
            .args(["--plugin-dir", "factory", "copilot"])
            .arg(&self.script);
        command.output().unwrap()
    }

    /// Resumes run `run` with the stand-in dispatch program, as `runner run` does after the
    /// operator supplies a new input.
    fn resume(&self, run: &str) -> Output {
        self.runner_command()
            .args(["run", "--state", &self.state(), "--run", run, "--"])
            .arg(env::current_exe().unwrap())
            .arg("dispatch")
            .arg(&self.script)
            .output()
            .unwrap()
    }

    /// Runs a record command and returns its standard output, failing the test if it fails.
    fn runner(&self, run: &str, command: &str, rest: &[&str]) -> String {
        let out = self
            .runner_command()
            .args([command, "--state", &self.state(), "--run", run])
            .args(rest)
            .output()
            .unwrap();
        let result = checked(&out);
        assert_eq!(result.code, Some(0), "runner {command}: {}", result.stderr);
        result.stdout
    }

    /// The work orders the dispatch stand-in received, in order.
    fn orders(&self) -> Vec<Value> {
        fs::read_to_string(self.script.with_extension("json.log"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn steps(&self) -> Vec<String> {
        self.orders()
            .iter()
            .map(|order| order["step"].as_str().unwrap().to_owned())
            .collect()
    }
}

/// Writes a package at the root of `work` that builds and passes its tests, with a lockfile so
/// that `--locked` passes, for the build-the-fake check's package build on the commits the
/// scripted builds return.
fn package_stand_in(work: &Path) {
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"walk\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
        ),
        (
            "Cargo.lock",
            "version = 4\n\n[[package]]\nname = \"walk\"\nversion = \"0.1.0\"\n",
        ),
        (
            "src/lib.rs",
            "//! The package the scripted builds commit.\n",
        ),
    ] {
        fs::create_dir_all(work.join(path).parent().unwrap()).unwrap();
        fs::write(work.join(path), text).unwrap();
    }
}

/// When `answers` script an official integration, commits the files its returned result lists
/// in `tests` and `documentation` on `base`, as the integration's last step does, leaves the
/// worktree at that commit with the target base `main` still at `base`, and returns the commit's
/// full ID.
fn integrated(work: &Path, base: &str, answers: &[(&str, Vec<Value>)]) -> Option<String> {
    let (_, outputs) = answers
        .iter()
        .find(|(step, _)| step.ends_with("/return-result"))?;
    let returned = outputs.iter().find(|output| output.is_object())?;
    git(work, &["checkout", "--quiet", "--detach", base]);
    for list in ["tests", "documentation"] {
        for file in returned[list].as_array().into_iter().flatten() {
            let file = Path::new(file.as_str().unwrap());
            let path = work.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mut text = fs::read_to_string(&path).unwrap_or_default();
            // A comment under the page's title, so its sections and lists stay as the docs check
            // reads them.
            if file.extension().is_some_and(|extension| extension == "md") {
                let at = text.find('\n').map_or(text.len(), |end| end + 1);
                text.insert_str(at, "\n<!-- The official emulator's integration. -->\n");
            } else {
                text.push_str("\n// The official emulator's integration.\n");
            }
            fs::write(path, text).unwrap();
        }
    }
    Some(commit_all(work, "Integrate the official emulator"))
}

/// Records `integration`, committed on `base`, as returned official result `result`'s commit.
fn committed_at(result: &mut Value, base: &str, integration: &str) {
    result["base"] = json!(base);
    result["commit"] = json!(integration);
}

/// Commits everything in `dir`, making it a Git repository first if needed, and returns the
/// commit's full ID. The identity is set here, so no Git configuration is read or written.
pub(crate) fn commit_all(dir: &Path, message: &str) -> String {
    if !dir.join(".git").exists() {
        git(dir, &["init", "--quiet"]);
    }
    git(dir, &["add", "--all"]);
    git(
        dir,
        &["commit", "--quiet", "--no-verify", "--message", message],
    );
    git(dir, &["rev-parse", "HEAD"])
}

pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=Factory Test",
            "-c",
            "user.email=test@example.com",
        ])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let result = checked(&out);
    assert_eq!(result.code, Some(0), "git {args:?}: {}", result.stderr);
    result.stdout.trim().to_owned()
}

/// With no reference run authorized, the production workflow runs every step with its
/// production prompt and completes, with Azure validation left open in the published result.
pub(crate) fn production_run_completes_without_a_reference() {
    let walk = Walk::new("walk-complete", &fixture("references"), &[]);
    let work = walk.tree.work();
    let workflow = fs::read_to_string(work.join(WORKFLOW)).unwrap();
    let at = workflow.find("--contract, \"").unwrap() + "--contract, \"".len();
    let contract = &workflow[at..at + workflow[at..].find('"').unwrap()];
    let scope = work.join("factory/prompts/service-build/select-scope.md");
    let mut template = fs::read_to_string(&scope).unwrap();
    template.push_str("\nCheck the result under contract {contract}.\n");
    fs::write(&scope, template).unwrap();
    walk.start_builds_at(&commit_all(&work, "Name the contract"));
    let out = checked(&walk.run("rg-1"));
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    assert!(
        out.stdout.contains("run `rg-1` is complete"),
        "{}",
        out.stdout
    );
    assert_eq!(walk.steps(), AGENT_STEPS);
    for order in walk.orders() {
        let prompt = fs::read_to_string(order["prompt"].as_str().unwrap()).unwrap();
        assert!(!prompt.trim().is_empty(), "{order}");
        assert!(!prompt.contains("{input:"), "unexpanded input in {order}");
        assert!(
            !prompt.contains("{contract"),
            "unexpanded contract in {order}"
        );
    }
    // The current contract gets every instruction tagged for it, none of those for an earlier
    // contract, and its own number wherever a prompt names the contract.
    let prompt = |step: &str| {
        let order = walk
            .orders()
            .into_iter()
            .find(|order| order["step"] == step)
            .unwrap();
        fs::read_to_string(order["prompt"].as_str().unwrap()).unwrap()
    };
    let scope = prompt("select-scope");
    assert!(
        scope.contains(&format!("Check the result under contract {contract}.")),
        "{scope}"
    );
    let discover = prompt("discover-behavior");
    assert!(discover.contains("Record under `transports`"), "{discover}");
    assert!(
        !discover.contains("Leave out each client's `transports`"),
        "{discover}"
    );
    let publish = prompt("publish-results");
    assert!(publish.contains("Record in `transports`"), "{publish}");
    assert!(!publish.contains("Leave out `transports`"), "{publish}");
    assert!(discover.contains("Record under `left_out`"), "{discover}");
    assert!(
        scope.contains("give the protocol's public contract as an `https://` URL"),
        "{scope}"
    );
    let build = prompt("build-the-fake");
    for line in [
        "Choose a served transport for each non-HTTP protocol an implemented scenario uses.",
        "Record its protocol, one listed port, and the service hostname.",
        "Record each listener under `listeners`, with the fields `protocol`, `port`, `host` and `tls`.",
        "Record the runner that has them in the scenario's `runner`",
        "Also return a `runner` for each scenario whose tests need privileges, and `listeners` for each protocol",
    ] {
        assert!(build.contains(line), "{line} missing from {build}");
    }
    let docs = prompt("write-service-docs");
    assert!(
        docs.contains(&format!("--coverage-matrix --contract {contract} ")),
        "{docs}"
    );
    // The crate step receives the scope whose public contract its builder is told to follow.
    let crates = walk
        .orders()
        .into_iter()
        .find(|order| order["step"] == "build-protocol-crates")
        .unwrap();
    let scope_input = crates["inputs"]["select-scope"].as_str().unwrap();
    let crates = prompt("build-protocol-crates");
    assert!(
        crates.contains(&format!("The scope, with each selected operation's protocol and the public contract it follows: `{scope_input}`")),
        "{crates}"
    );
    assert!(
        crates.contains("Implement the protocol from its public contracts, every `contract` that"),
        "{crates}"
    );
    assert!(
        !crates.contains("the `contract` discovery recorded for the transport: framing"),
        "{crates}"
    );
    let summary = walk.runner("rg-1", "summary", &[]);
    assert!(summary.contains("Terminal state: completed."), "{summary}");
}

/// An authorized reference run that hasn't run holds the run before the build: a scenario
/// locked from the contract fails its check, and the corrected output blocks the run.
pub(crate) fn unrun_authorization_holds_the_production_run() {
    let mut waiting = fixture("write-and-validate-scenarios");
    waiting["awaiting_reference"] = json!(true);
    let entry = scenario(&mut waiting, "rg-delete");
    entry["validation"] =
        json!({ "kind": "awaiting-reference", "authorization": "rg-reference-1" });
    entry["locked"] = json!(false);
    let answers = [(
        "write-and-validate-scenarios",
        vec![fixture("write-and-validate-scenarios"), waiting],
    )];
    let walk = Walk::new("walk-held", &authorized("rg-delete"), &answers);
    let out = checked(&walk.run("rg-held"));
    assert_eq!(out.code, Some(3), "{}", out.stderr);
    let blocked: Value = serde_json::from_str(out.stdout.trim()).unwrap();
    assert_eq!(blocked["blocked"]["step"], "write-and-validate-scenarios");
    assert_eq!(
        walk.steps(),
        [
            "select-scope",
            "discover-behavior",
            "write-and-validate-scenarios",
            "write-and-validate-scenarios"
        ]
    );
    let status = walk.runner("rg-held", "status", &[]);
    assert!(
        status.contains("validation-mismatch: rg-delete"),
        "the repair task doesn't name the defect: {status}"
    );
}

/// A fixture run in progress dispatches a newer prompt template from its working directory,
/// but keeps the workflow it started with, and so its contract.
pub(crate) fn in_flight_run_takes_newer_files_but_keeps_its_contract() {
    let walk = Walk::new("walk-upgrade", &fixture("references"), &[]);
    let work = walk.tree.work();
    let workflow = work.join(WORKFLOW);
    let current = fs::read_to_string(&workflow).unwrap();
    // The first workflow passed no contract and gave select-scope no use case or request to
    // check against.
    let pinned = current
        .replace(&format!(", --contract, \"{CONTRACT}\""), "")
        .replace(", --input, use-case, \"{input:use-case}\"", "")
        .replace(", --input, service, \"{input:service}\"", "");
    assert_ne!(pinned, current);
    let template = work.join("factory/prompts/service-build/discover-behavior.md");
    let newer = fs::read_to_string(&template).unwrap();
    fs::write(&workflow, &pinned).unwrap();
    fs::write(&template, "Earlier discovery prompt.\n").unwrap();

    let mut start = vec!["--workflow", WORKFLOW, "--budget", "1000", "--workdir"];
    let dir = work.display().to_string();
    start.push(&dir);
    for input in &walk.inputs {
        start.extend(["--input", input]);
    }
    walk.runner("up", "start", &start);
    let order =
        |walk: &Walk| -> Value { serde_json::from_str(&walk.runner("up", "next", &[])).unwrap() };
    let submit = |walk: &Walk, step: &str, output: &Value| {
        let file = walk.tree.write(&format!("{step}-output"), output);
        let file = file.display().to_string();
        let args = ["--step", step, "--output", &file, "--spent", "1"];
        walk.runner("up", "submit", &args);
    };
    // The earlier contract recorded no requirements, set-aside blocks, or Portal pages.
    let mut scope = fixture("select-scope");
    for field in ["requirements", "set_aside", "portal_pages"] {
        scope.as_object_mut().unwrap().remove(field);
    }
    assert_eq!(order(&walk)["step"], "select-scope");
    submit(&walk, "select-scope", &scope);

    // The operator puts the newer workflow and discovery prompt in the working directory. A
    // line that names the contract has no number to name for a run that passes none.
    fs::write(&workflow, &current).unwrap();
    fs::write(
        &template,
        format!("{newer}\nCheck the result under contract {{contract}}.\n"),
    )
    .unwrap();

    let dispatched = order(&walk);
    assert_eq!(dispatched["step"], "discover-behavior");
    let prompt = fs::read_to_string(dispatched["prompt"].as_str().unwrap()).unwrap();
    let first = newer.lines().find(|line| !line.trim().is_empty()).unwrap();
    assert!(
        prompt.contains(first),
        "the newer prompt wasn't dispatched: {prompt}"
    );
    // The run's contract predates the transport inventory, so the prompt doesn't ask for one.
    assert!(!prompt.contains("{contract"), "{prompt}");
    assert!(!prompt.contains("Record under `transports`"), "{prompt}");
    assert!(
        !prompt.contains("Check the result under contract"),
        "{prompt}"
    );
    assert!(
        prompt.contains("Leave out each client's `transports`"),
        "{prompt}"
    );

    // A rule that applies under every contract takes effect.
    let mut discovery = fixture("discover-behavior");
    for client in discovery["clients"].as_array_mut().unwrap() {
        client.as_object_mut().unwrap().remove("documentation");
    }
    let mut unsourced = discovery.clone();
    unsourced["external_operations"] = json!([{
        "name": "Acquire a token with a client secret",
        "method": "POST",
        "path": "/{tenant}/oauth2/v2.0/token",
        "provided_by": "Microsoft Entra ID",
        "sources": ["https://learn.microsoft.com/entra/identity-platform/v2-oauth2-client-creds-grant-flow"]
    }]);
    submit(&walk, "discover-behavior", &unsourced);
    let status = walk.runner("up", "status", &[]);
    assert!(status.contains("external-unsourced"), "{status}");

    // A field the newer contract requires stays optional for the run's pinned contract.
    assert_eq!(order(&walk)["step"], "discover-behavior");
    submit(&walk, "discover-behavior", &discovery);
    let next = order(&walk);
    let status = walk.runner("up", "status", &[]);
    assert_eq!(next["step"], "write-and-validate-scenarios", "{status}");
}

/// A run pinned to the contract 14 workflow, whose publication step has no discovery input,
/// dispatches the newer publication prompt without the instruction that needs discovery, tells
/// the agent to leave out the inventory the current schema lists as required, and expands every
/// input it names.
pub(crate) fn pinned_publication_skips_the_inventory() {
    let walk = Walk::new("walk-publish-14", &fixture("references"), &[]);
    let workflow = walk.tree.work().join(WORKFLOW);
    let current = fs::read_to_string(&workflow).unwrap();
    let (steps, publish) = current.split_at(current.find("  - id: publish-results").unwrap());
    let contract = publish.find("--contract, \"").unwrap() + "--contract, \"".len();
    let end = contract + publish[contract..].find('"').unwrap();
    let publish = format!("{}14{}", &publish[..contract], &publish[end..])
        .replace(
            ", discover-behavior, write-and-validate-scenarios",
            ", write-and-validate-scenarios",
        )
        .replace(
            "--input, discover-behavior, \"{input:discover-behavior}\", ",
            "",
        );
    assert!(!publish.contains("discover-behavior"), "{publish}");
    let pinned = format!("{steps}{publish}");
    fs::write(&workflow, &pinned).unwrap();
    walk.start_builds_at(&commit_all(
        &walk.tree.work(),
        "Pin the contract 14 workflow",
    ));
    let out = checked(&walk.run("rg-6"));
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    let orders = walk.orders();
    let publish = orders
        .iter()
        .find(|order| order["step"] == "publish-results")
        .unwrap();
    let prompt = fs::read_to_string(publish["prompt"].as_str().unwrap()).unwrap();
    assert!(!prompt.contains("{input:"), "{prompt}");
    assert!(!prompt.contains("{contract"), "{prompt}");
    assert!(!prompt.contains("Record in `transports`"), "{prompt}");
    assert!(prompt.contains("Leave out `transports`"), "{prompt}");
    assert!(prompt.contains("Copy the required count"), "{prompt}");
}

/// `workflow` with every step's validation passing `contract`.
fn pinned_to(workflow: &str, contract: u32) -> String {
    let flag = "--contract, \"";
    let mut pinned = String::new();
    let mut rest = workflow;
    while let Some(at) = rest.find(flag) {
        let start = at + flag.len();
        let end = start + rest[start..].find('"').unwrap();
        pinned.push_str(&rest[..start]);
        pinned.push_str(&contract.to_string());
        rest = &rest[end..];
    }
    pinned.push_str(rest);
    assert_ne!(pinned, workflow, "{workflow}");
    pinned
}

/// A run pinned to the contract 15 workflow dispatches the newer prompts with that contract's
/// instructions: the docs step runs the matrix command with the run's contract, not the one the
/// working copy's workflow passes, and scope and discovery aren't asked for what contract 16
/// checks.
pub(crate) fn pinned_run_gets_its_contract_instructions() {
    let walk = Walk::new("walk-contract-15", &fixture("references"), &[]);
    let workflow = walk.tree.work().join(WORKFLOW);
    let current = fs::read_to_string(&workflow).unwrap();
    let pinned = pinned_to(&current, 15);
    fs::write(&workflow, &pinned).unwrap();
    walk.start_builds_at(&commit_all(
        &walk.tree.work(),
        "Pin the contract 15 workflow",
    ));
    let out = checked(&walk.run("rg-7"));
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    let orders = walk.orders();
    let prompt = |step: &str| {
        let order = orders.iter().find(|order| order["step"] == step).unwrap();
        fs::read_to_string(order["prompt"].as_str().unwrap()).unwrap()
    };
    let docs = prompt("write-service-docs");
    assert!(!docs.contains("{contract"), "{docs}");
    assert!(
        docs.contains("prompts --coverage-matrix --contract 15 "),
        "{docs}"
    );
    let scope = prompt("select-scope");
    assert!(!scope.contains("{contract"), "{scope}");
    assert!(!scope.contains("protocol-contract-unknown"), "{scope}");
    let discovery = prompt("discover-behavior");
    assert!(!discovery.contains("{contract"), "{discovery}");
    assert!(
        !discovery.contains("Record under `left_out`"),
        "{discovery}"
    );
    assert!(
        discovery.contains("Record under `transports`"),
        "{discovery}"
    );
}

/// A run pinned to the contract 16 workflow dispatches the newer build prompt without the
/// listener, privileged-test, and listener and runner output instructions its check doesn't
/// apply, and with the rest of the build instructions.
pub(crate) fn pinned_build_skips_listeners_and_runners() {
    let walk = Walk::new("walk-contract-16", &fixture("references"), &[]);
    let workflow = walk.tree.work().join(WORKFLOW);
    let current = fs::read_to_string(&workflow).unwrap();
    let pinned = pinned_to(&current, 16);
    fs::write(&workflow, &pinned).unwrap();
    walk.start_builds_at(&commit_all(
        &walk.tree.work(),
        "Pin the contract 16 workflow",
    ));
    let out = checked(&walk.run("rg-8"));
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    let orders = walk.orders();
    let build = orders
        .iter()
        .find(|order| order["step"] == "build-the-fake")
        .unwrap();
    let prompt = fs::read_to_string(build["prompt"].as_str().unwrap()).unwrap();
    assert!(!prompt.contains("{contract"), "{prompt}");
    for absent in ["listener", "Privileged tests", "`runner`"] {
        assert!(!prompt.contains(absent), "{absent}: {prompt}");
    }
    assert!(prompt.contains("record its full SHA as `base`"), "{prompt}");
    assert!(prompt.contains("Return one JSON object"), "{prompt}");
}

/// A run pinned to a workflow without the protocol crate step dispatches the newer build prompt
/// with the instruction to start from the target base and record it, and without the
/// instructions that need the protocol crates.
pub(crate) fn pinned_build_starts_from_the_target_base() {
    let walk = Walk::new("walk-build-6", &fixture("references"), &[]);
    let workflow = walk.tree.work().join(WORKFLOW);
    let current = fs::read_to_string(&workflow).unwrap();
    let start = current.find("  # 4. Build the shared crate").unwrap();
    let end = current.find("  # 6. Build the fake").unwrap();
    let pinned = format!("{}{}", &current[..start], &current[end..])
        .replace("success: build-protocol-crates", "success: build-the-fake")
        .replace(
            ", build-protocol-crates, register-service, target-base]",
            ", target-base]",
        )
        .replace(
            ", --input, build-protocol-crates, \"{input:build-protocol-crates}\"",
            "",
        )
        .replace(
            ", --input, register-service, \"{input:register-service}\"",
            "",
        )
        .replace(&format!("--contract, \"{CONTRACT}\""), "--contract, \"19\"");
    assert!(!pinned.contains("build-protocol-crates"), "{pinned}");
    assert!(!pinned.contains("register-service"), "{pinned}");
    fs::write(&workflow, &pinned).unwrap();
    let out = checked(&walk.run("rg-pinned-build"));
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    let orders = walk.orders();
    let build = orders
        .iter()
        .find(|order| order["step"] == "build-the-fake")
        .unwrap();
    let prompt = fs::read_to_string(build["prompt"].as_str().unwrap()).unwrap();
    assert!(!prompt.contains("{input:"), "{prompt}");
    assert!(!prompt.contains("protocol-crates-dropped"), "{prompt}");
    let target = build["inputs"]["target-base"].as_str().unwrap();
    assert!(
        prompt.contains(
            "start from the first commit this list gives, and record its full SHA as `base`"
        ),
        "{prompt}"
    );
    assert!(prompt.contains(&format!("   - `{target}`.")), "{prompt}");
}

/// The official integration's steps, in order.
const OFFICIAL_STEPS: &[&str] = &[
    "select-package",
    "expose-controls",
    "test-client-view",
    "return-result",
];

/// The answers of the official integration's steps when call step `call` runs it: each step's
/// fixture, which passes its own check, with `returned` as the result its last step returns. The
/// client test runs each case `returned` carries, as the return step's check requires.
fn official_answers(call: &str, returned: &Value) -> Vec<(String, Vec<Value>)> {
    OFFICIAL_STEPS
        .iter()
        .map(|step| {
            let output = if *step == "return-result" {
                returned.clone()
            } else {
                let mut output = fixture(&format!("integrate-before-double/{step}"));
                if *step == "test-client-view" {
                    ran_cases(&mut output, returned);
                }
                output
            };
            (format!("{call}/{step}"), vec![output])
        })
        .collect()
}

/// Makes each scenario of client view `view` run the case of `returned` with the same ID.
fn ran_cases(view: &mut Value, returned: &Value) {
    let cases = returned["cases"].as_array().into_iter().flatten();
    for case in cases {
        let scenarios = view["scenarios"].as_array_mut().unwrap();
        for scenario in scenarios
            .iter_mut()
            .filter(|s| s["case"]["id"] == case["id"])
        {
            scenario["case"] = case.clone();
        }
    }
}

/// `owned` as the borrowed answers `Walk::requesting` takes, after `first`.
fn answers<'a>(
    first: &[(&'a str, Vec<Value>)],
    owned: &'a [(String, Vec<Value>)],
) -> Vec<(&'a str, Vec<Value>)> {
    let called = owned
        .iter()
        .map(|(step, outputs)| (step.as_str(), outputs.clone()));
    first.iter().cloned().chain(called).collect()
}

/// Under the `both` outcome the runner runs the official integration's own steps in the same
/// run, each checked by its production check, checks the result its last step returns with the
/// call step's validation, and builds the double. The scenarios and the published result receive
/// the checked official result: the double takes over the required scenario the emulator
/// failed, and the published result reports the emulator's coverage beside the double's.
pub(crate) fn both_outcome_builds_the_double_after_the_emulator() {
    let official = fixture("integrate-before-double");
    let mut published = fixture("publish-results");
    published["official"] = official.clone();
    let called = official_answers("integrate-before-double", &official);
    let given = [
        ("select-scope", vec![both_scope()]),
        ("publish-results", vec![published]),
    ];
    let answers = answers(&given, &called);
    let walk = Walk::requesting("walk-both", BOTH, &fixture("references"), &answers);
    let out = checked(&walk.run("rg-both"));
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    assert!(
        out.stdout.contains("run `rg-both` is complete"),
        "{}",
        out.stdout
    );
    let mut expected = vec!["select-scope".to_owned()];
    expected.extend(called.iter().map(|(step, _)| step.clone()));
    expected.extend(AGENT_STEPS[1..].iter().map(|step| (*step).to_owned()));
    assert_eq!(walk.steps(), expected);
    for order in walk.orders() {
        let given = order["inputs"].get("integrate-before-double").is_some();
        let reads = [
            "write-and-validate-scenarios",
            "build-protocol-crates",
            "publish-results",
        ]
        .contains(&order["step"].as_str().unwrap());
        assert_eq!(given, reads, "{order}");
    }
    let crates = walk
        .orders()
        .into_iter()
        .find(|order| order["step"] == "build-protocol-crates")
        .unwrap();
    let prompt = fs::read_to_string(crates["prompt"].as_str().unwrap()).unwrap();
    assert!(
        prompt.contains("start instead from the `commit` in the official implementation's"),
        "{prompt}"
    );
}

/// When the double's scenarios leave out a required scenario the official emulator failed,
/// each attempt at the scenarios fails its check, and the run blocks before the double is
/// built, so it can't complete.
pub(crate) fn both_outcome_blocks_without_the_takeover() {
    let renamed = |value: Value| -> Value {
        let text = value
            .to_string()
            .replace("rg-delete", "rg-created-vs-existing");
        serde_json::from_str(&text).unwrap()
    };
    let mut called = official_answers(
        "integrate-before-double",
        &fixture("integrate-before-double"),
    );
    for (_, outputs) in &mut called {
        for output in outputs.iter_mut() {
            *output = renamed(output.take());
        }
    }
    let given = [("select-scope", vec![both_scope()])];
    let answers = answers(&given, &called);
    let walk = Walk::requesting("walk-both-short", BOTH, &fixture("references"), &answers);
    let out = checked(&walk.run("rg-short"));
    assert_eq!(out.code, Some(3), "{}", out.stderr);
    let blocked: Value = serde_json::from_str(out.stdout.trim()).unwrap();
    assert_eq!(blocked["blocked"]["step"], "write-and-validate-scenarios");
    let mut expected = vec!["select-scope".to_owned()];
    expected.extend(called.iter().map(|(step, _)| step.clone()));
    expected.push("discover-behavior".to_owned());
    expected.extend(vec!["write-and-validate-scenarios".to_owned(); 3]);
    assert_eq!(walk.steps(), expected);
    let status = walk.runner("rg-short", "status", &[]);
    assert!(
        status.contains("takeover-missing: rg-created-vs-existing"),
        "the repair task doesn't name the scenario to take over: {status}"
    );
}

/// Under the `both` outcome a required case the emulator failed, whose authorized reference run
/// hasn't run, stays unchanged and unlocked, so the scenarios pass and the run holds before the
/// build. Supplying the reference result runs the scenarios again, without redoing the steps
/// before them; the case then locks from the reference run's answer, and the run completes.
pub(crate) fn both_outcome_holds_for_a_pending_reference_and_resumes() {
    let official = fixture("integrate-before-double");
    let step = "write-and-validate-scenarios";
    let mut waiting = fixture(step);
    waiting["awaiting_reference"] = json!(true);
    let entry = scenario(&mut waiting, "rg-delete");
    entry["validation"] =
        json!({ "kind": "awaiting-reference", "authorization": "rg-reference-1" });
    entry["locked"] = json!(false);
    let result = json!({
        "run_id": "rg-reference-run-1",
        "executed_on": "2026-12-14",
        "artifact": "runs/rg-reference/result.json",
        "passed": ["rg-delete"],
        "answers": [{
            "case": "rg-delete",
            "expected_result": official["cases"][0]["expected_result"]
        }]
    });
    let mut locked = fixture(step);
    let entry = scenario(&mut locked, "rg-delete");
    entry["validation"] = json!({
        "kind": "azure",
        "authorization": "rg-reference-1",
        "run_id": result["run_id"],
        "executed_on": result["executed_on"],
        "artifact": result["artifact"]
    });
    entry["azure_validated"] = json!(true);
    let mut published = fixture("publish-results");
    published["official"] = official.clone();
    for outcome in published["outcomes"].as_array_mut().unwrap() {
        if outcome["id"] == "rg-delete" {
            outcome["azure_validated"] = json!(true);
        }
    }
    let open = published["azure_validated_open"].as_array_mut().unwrap();
    open.retain(|id| id != "rg-delete");
    let called = official_answers("integrate-before-double", &official);
    let given = [
        ("select-scope", vec![both_scope()]),
        (step, vec![waiting, locked]),
        ("publish-results", vec![published]),
    ];
    let answers = answers(&given, &called);
    let references = authorized("rg-delete");
    let walk = Walk::requesting("walk-both-reference", BOTH, &references, &answers);
    let out = checked(&walk.run("rg-reference"));
    assert_eq!(out.code, Some(3), "{}{}", out.stdout, out.stderr);
    let blocked: Value = serde_json::from_str(out.stdout.trim()).unwrap();
    assert_eq!(blocked["blocked"]["step"], step);
    let mut held = vec!["select-scope".to_owned()];
    held.extend(called.iter().map(|(step, _)| step.clone()));
    held.extend(["discover-behavior".to_owned(), step.to_owned()]);
    assert_eq!(walk.steps(), held);

    let mut ran = references;
    ran["authorizations"][0]["result"] = result;
    let file = walk.tree.write("references-run", &ran);
    let supplied = format!("references={}", file.display());
    walk.runner("rg-reference", "supply", &["--input", &supplied]);
    let out = checked(&walk.resume("rg-reference"));
    assert_eq!(out.code, Some(0), "{}{}", out.stdout, out.stderr);
    assert!(
        out.stdout.contains("run `rg-reference` is complete"),
        "{}",
        out.stdout
    );
    let mut expected = held;
    expected.extend(AGENT_STEPS[2..].iter().map(|step| (*step).to_owned()));
    assert_eq!(walk.steps(), expected);
}

/// A step of the official integration that holds the run holds the service build: `runner run`
/// stops with the step's checked block, and `runner next` shows its cause, its items, the input
/// whose new version resumes the run, and what clears it. A new `package-decisions` with the decision
/// resumes the same run inside the official integration, reusing the passed scope, and the run
/// completes.
pub(crate) fn official_block_holds_the_build_until_its_decision() {
    let hold = json!({
        "cause": "The emulator's license requires acceptance before installation.",
        "input": "package-decisions",
        "clears": "Supply package-decisions with an accept-terms decision for MIT License.",
        "items": ["MIT License"]
    });
    let mut accepted = fixture("integrate-before-double/select-package");
    accepted["terms"]["requires_acceptance"] = json!(true);
    let mut holding = accepted.clone();
    holding["gap"] = json!(true);
    holding["block"] = hold.clone();
    let official = fixture("integrate-before-double");
    let mut published = fixture("publish-results");
    published["official"] = official.clone();
    let mut called = official_answers("integrate-before-double", &official);
    called[0].1 = vec![holding, accepted];
    let given = [
        ("select-scope", vec![both_scope()]),
        ("publish-results", vec![published]),
    ];
    let answers = answers(&given, &called);
    let walk = Walk::requesting("walk-terms", BOTH, &fixture("references"), &answers);
    let out = checked(&walk.run("rg-terms"));
    assert_eq!(out.code, Some(3), "{}", out.stderr);
    let line = out.stdout.trim().lines().last().unwrap();
    let blocked: Value = serde_json::from_str(line).unwrap();
    let next: Value = serde_json::from_str(&walk.runner("rg-terms", "next", &[])).unwrap();
    for shown in [&blocked["blocked"], &next["blocked"]] {
        assert_eq!(
            (&shown["step"], &shown["hold"], &shown["resume_when"]),
            (
                &json!("integrate-before-double/select-package"),
                &hold,
                &json!("a new `package-decisions` input")
            ),
            "{shown}"
        );
    }

    let decisions = json!({ "decisions": [{
        "item": "MIT License",
        "decision": "accept-terms",
        "reason": "The person running the factory accepts the license."
    }] });
    let file = walk
        .tree
        .write("accepted-terms", &decisions)
        .display()
        .to_string();
    let supplied = walk.runner(
        "rg-terms",
        "supply",
        &["--input", &format!("package-decisions={file}")],
    );
    assert_eq!(supplied.trim(), "input `package-decisions` changed");
    let out = checked(&walk.resume("rg-terms"));
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    assert!(
        out.stdout.contains("run `rg-terms` is complete"),
        "{}",
        out.stdout
    );
    let mut expected = vec!["select-scope".to_owned()];
    expected.extend([
        "integrate-before-double/select-package".to_owned(),
        "integrate-before-double/select-package".to_owned(),
    ]);
    expected.extend(called[1..].iter().map(|(step, _)| step.clone()));
    expected.extend(AGENT_STEPS[1..].iter().map(|step| (*step).to_owned()));
    assert_eq!(walk.steps(), expected);
}

/// Under the `both` outcome the official case for a required scenario the emulator failed can
/// carry a question as its expected result. While its authorized reference run is pending the
/// case stays unchanged and the run holds. When the supplied result passes the case and records
/// its answer, the scenarios settle the expected result with that answer, as the only change,
/// and lock it `azure`, and the run completes; or, when the result records no answer, they keep
/// the question and leave the case `open`, and the run goes on to the build.
pub(crate) fn both_outcome_settles_an_official_question_from_a_passing_reference() {
    let step = "write-and-validate-scenarios";
    let mut official = fixture("integrate-before-double");
    let answer = official["cases"][0]["expected_result"].clone();
    let question = json!({ "status": "undetermined", "investigation": "rg-delete-poller" });
    official["cases"][0]["expected_result"] = question.clone();
    let mut waiting = fixture(step);
    waiting["awaiting_reference"] = json!(true);
    let entry = scenario(&mut waiting, "rg-delete");
    entry["case"]["expected_result"] = question.clone();
    entry["validation"] =
        json!({ "kind": "awaiting-reference", "authorization": "rg-reference-1" });
    entry["locked"] = json!(false);
    let result = json!({
        "run_id": "rg-reference-run-1",
        "executed_on": "2026-12-14",
        "artifact": "runs/rg-reference/result.json",
        "passed": ["rg-delete"]
    });
    let mut settled = fixture(step);
    let entry = scenario(&mut settled, "rg-delete");
    entry["validation"] = json!({
        "kind": "azure",
        "authorization": "rg-reference-1",
        "run_id": result["run_id"],
        "executed_on": result["executed_on"],
        "artifact": result["artifact"]
    });
    entry["azure_validated"] = json!(true);
    let mut open = waiting.clone();
    open["awaiting_reference"] = json!(false);
    scenario(&mut open, "rg-delete")["validation"] = json!({
        "kind": "open",
        "investigation": "rg-delete-poller",
        "reason": "The passing reference run doesn't answer the question."
    });
    let mut published = fixture("publish-results");
    published["official"] = official.clone();
    for outcome in published["outcomes"].as_array_mut().unwrap() {
        if outcome["id"] == "rg-delete" {
            outcome["azure_validated"] = json!(true);
        }
    }
    let listed = published["azure_validated_open"].as_array_mut().unwrap();
    listed.retain(|id| id != "rg-delete");
    let called = official_answers("integrate-before-double", &official);
    let mut held = vec!["select-scope".to_owned()];
    held.extend(called.iter().map(|(step, _)| step.clone()));
    held.extend(["discover-behavior".to_owned(), step.to_owned()]);
    for (run, answered) in [("rg-settled", settled), ("rg-open", open)] {
        let given = [
            ("select-scope", vec![both_scope()]),
            (step, vec![waiting.clone(), answered]),
            ("publish-results", vec![published.clone()]),
        ];
        let answers = answers(&given, &called);
        let references = authorized("rg-delete");
        let walk = Walk::requesting(&format!("walk-{run}"), BOTH, &references, &answers);
        let out = checked(&walk.run(run));
        assert_eq!(out.code, Some(3), "{run}: {}{}", out.stdout, out.stderr);
        assert_eq!(walk.steps(), held, "{run}");

        let mut ran = references;
        ran["authorizations"][0]["result"] = result.clone();
        if run == "rg-settled" {
            ran["authorizations"][0]["result"]["answers"] =
                json!([{ "case": "rg-delete", "expected_result": answer }]);
        }
        let file = walk.tree.write("references-run", &ran);
        let supplied = format!("references={}", file.display());
        walk.runner(run, "supply", &["--input", &supplied]);
        let mut expected = held.clone();
        expected.push(step.to_owned());
        if run == "rg-settled" {
            let out = checked(&walk.resume(run));
            assert_eq!(out.code, Some(0), "{run}: {}{}", out.stdout, out.stderr);
            expected.extend(AGENT_STEPS[3..].iter().map(|step| (*step).to_owned()));
        } else {
            let out = walk
                .runner_command()
                .args(["run", "--state", &walk.state(), "--run", run])
                .args(["--stop-before", "build-the-fake", "--"])
                .arg(env::current_exe().unwrap())
                .arg("dispatch")
                .arg(&walk.script)
                .output()
                .unwrap();
            let out = checked(&out);
            assert_eq!(out.code, Some(4), "{run}: {}{}", out.stdout, out.stderr);
            assert!(
                out.stdout
                    .contains(r#"{"stopped":{"before":"build-the-fake"}}"#),
                "{run}: {}",
                out.stdout
            );
            expected.push("build-protocol-crates".to_owned());
        }
        assert_eq!(walk.steps(), expected, "{run}");
    }
}

/// A run pinned to the workflow from before outcomes passes select-scope no request and routes
/// by `official_implementation` alone. Under the current prompts and checks, its scope can't
/// take an outcome that route can't honor, or hold the run for one: the check names the outcome
/// the route takes and tells the operator to start a new run for another. The route's own
/// outcome passes and goes to official integration, whose first step runs next.
pub(crate) fn pinned_run_takes_only_the_outcome_its_route_honors() {
    let request = "Azure Resource Manager resource groups\n\nOutcome: double\n";
    let walk = Walk::requesting("walk-pinned", request, &fixture("references"), &[]);
    walk.start("old", true);
    let next = || -> Value { serde_json::from_str(&walk.runner("old", "next", &[])).unwrap() };
    let submit = |output: &Value| {
        assert_eq!(next()["step"], "select-scope");
        let file = walk.tree.write("select-scope-output", output);
        let file = file.display().to_string();
        let args = ["--step", "select-scope", "--output", &file, "--spent", "1"];
        walk.runner("old", "submit", &args);
        walk.runner("old", "status", &[])
    };

    let mut double = official_scope("emulator");
    double["outcome"] = json!("double");
    let status = submit(&double);
    assert!(
        status.contains(
            "outcome-pinned: this run's workflow passes select-scope no request and routes this \
             scope to official integration, so it can't take `double`: record no outcome or \
             `official` with outcome_needed false, or start a new run of \
             factory/workflows/service-build.yaml"
        ),
        "{status}"
    );
    let mut held = official_scope("emulator");
    held["outcome_needed"] = json!(true);
    held["block"] = json!({
        "cause": "The request names no outcome for a service with an official emulator.",
        "input": "service",
        "clears": "Add `Outcome: official`, `Outcome: double`, or `Outcome: both` to the request."
    });
    let status = submit(&held);
    assert!(status.contains("can't take a hold"), "{status}");

    let mut official = official_scope("emulator");
    official["experiences"][0]["choice"] = json!("official");
    official["outcome"] = json!("official");
    official["integrate_only"] = json!(true);
    submit(&official);
    assert_eq!(next()["step"], "official-integration/select-package");
}

/// A run pinned to the workflow from before outcomes gets the instructions its route follows.
/// For a request with no `Outcome:` line and an official emulator, its select-scope prompt says
/// to record `official` and not to hold the run, and the scope it describes passes that run's
/// check and goes to official integration. A run of the current workflow gets the outcome table
/// and the hold instead. On the route to the double, the pinned run's scenarios and publish
/// prompts name no official result, which its steps don't read, and its scenarios prompt locks a
/// case from the reference run that passed it, which its check accepts, rather than from the
/// answer a passing run records, which the current workflow's check requires.
pub(crate) fn pinned_run_gets_the_prompt_its_route_follows() {
    let walk = Walk::requesting("walk-pinned-prompt", SERVICE, &fixture("references"), &[]);
    walk.start("old", true);
    walk.start("new", false);
    let prompt = |run: &str| {
        let order: Value = serde_json::from_str(&walk.runner(run, "next", &[])).unwrap();
        assert_eq!(order["step"], "select-scope");
        fs::read_to_string(order["prompt"].as_str().unwrap()).unwrap()
    };
    let hold = "| An official emulator | No outcome | `outcome_needed` `true`, no `outcome`, and a \
                `block`. |";
    let route = "When `official_implementation` is `true`, record `outcome` `official` and \
                 `integrate_only` `true`.";
    let old = prompt("old");
    assert!(old.contains(route) && !old.contains(hold), "{old}");
    let new = prompt("new");
    assert!(new.contains(hold) && !new.contains(route), "{new}");
    for text in [&old, &new] {
        assert!(
            !text.contains("<!--") && !text.contains("{input:"),
            "{text}"
        );
    }

    let mut official = official_scope("emulator");
    official["experiences"][0]["choice"] = json!("official");
    official["outcome"] = json!("official");
    official["integrate_only"] = json!(true);
    let file = walk.tree.write("select-scope-output", &official);
    let file = file.display().to_string();
    let args = ["--step", "select-scope", "--output", &file, "--spent", "1"];
    walk.runner("old", "submit", &args);
    let order: Value = serde_json::from_str(&walk.runner("old", "next", &[])).unwrap();
    assert_eq!(order["step"], "official-integration/select-package");

    // A pinned run that builds the double reads no official result: its scenarios and publish
    // prompts carry neither the input nor the instructions for it. A run of the current workflow
    // on the same route keeps the instructions. It goes first: its crate step's check needs a
    // service worktree with no untracked file, and the acceptance stand-in leaves its records
    // beside the suite.
    walk.start("old-double", true);
    walk.start("new-double", false);
    for run in ["new-double", "old-double"] {
        let out = checked(&walk.resume(run));
        assert_eq!(out.code, Some(0), "{run}: {}", out.stderr);
    }
    let orders = walk.orders();
    for step in ["write-and-validate-scenarios", "publish-results"] {
        let prompts: Vec<String> = orders
            .iter()
            .filter(|order| order["step"] == step)
            .map(|order| fs::read_to_string(order["prompt"].as_str().unwrap()).unwrap())
            .collect();
        let [new, old] = prompts.as_slice() else {
            panic!("{step} wasn't dispatched once in each run: {orders:?}");
        };
        for text in [
            "{input:",
            "integrate-before-double",
            "official implementation",
        ] {
            assert!(!old.contains(text), "{step}: `{text}` in {old}");
        }
        assert!(!new.contains("{input:"), "{step}: {new}");
        assert!(new.contains("official implementation"), "{step}: {new}");
        if step == "write-and-validate-scenarios" {
            let passed = "covers the case and its result lists the case as passed. Record the \
                          authorization ID";
            let answered = "and its `answers` record an expected result for the case";
            assert!(old.contains(passed) && !old.contains(answered), "{old}");
            assert!(new.contains(answered) && !new.contains(passed), "{new}");
        }
    }
}

/// A run pinned to the workflow from before outcomes keeps a scope saved without the routing
/// flags when the build routes back to select-scope: its prompt for the return says to keep
/// every routing field as saved and limits the outcome rules to the first selection. A reply
/// that adds the flags as `false` fails as a changed scope; the reply that keeps the saved scope
/// and answers the question passes, and the run returns to the build and completes.
pub(crate) fn pinned_evidence_return_keeps_a_scope_saved_without_flags() {
    let saved = fixture("select-scope");
    let flags = ["integrate_only", "integrate_then_build", "outcome_needed"];
    assert!(
        flags.iter().all(|flag| saved.get(flag).is_none()),
        "{saved}"
    );
    let question = "Which API version lists resource groups?";
    let mut asking = fixture("build-the-fake");
    asking["needs_evidence"] = json!({ "select-scope": [{ "question": question }] });
    let mut answered = saved.clone();
    answered["evidence_answers"] = json!([{
        "question": question,
        "answer": "The selected API version, 2022-09-01.",
        "sources": ["https://learn.microsoft.com/rest/api/resources/resource-groups/list"]
    }]);
    let mut flagged = answered.clone();
    for flag in flags {
        flagged[flag] = json!(false);
    }
    let answers = [
        ("select-scope", vec![saved, flagged, answered]),
        ("build-the-fake", vec![asking, fixture("build-the-fake")]),
    ];
    let walk = Walk::requesting(
        "walk-pinned-evidence",
        SERVICE,
        &fixture("references"),
        &answers,
    );
    walk.start("old", true);
    let out = checked(&walk.resume("old"));
    assert_eq!(out.code, Some(0), "{}{}", out.stdout, out.stderr);
    assert!(
        out.stdout.contains("run `old` is complete"),
        "{}",
        out.stdout
    );
    assert_eq!(
        walk.steps(),
        [
            "select-scope",
            "discover-behavior",
            "write-and-validate-scenarios",
            "build-the-fake",
            "select-scope",
            "select-scope",
            "build-the-fake",
            "check-and-repair",
            "write-service-docs",
            "publish-results"
        ]
    );
    let status = walk.runner("old", "status", &[]);
    assert!(
        status.contains("changed-on-route-back: `outcome_needed`"),
        "{status}"
    );

    let orders = walk.orders();
    let prompt = fs::read_to_string(orders[4]["prompt"].as_str().unwrap()).unwrap();
    for rule in [
        "Record the outcome when this step first selects the scope.",
        "Every routing field keeps its presence and its value",
    ] {
        assert!(prompt.contains(rule), "`{rule}` isn't in {prompt}");
    }
    let given = orders[6]["inputs"]["select-scope"].as_str().unwrap();
    let given: Value = serde_json::from_slice(&fs::read(given).unwrap()).unwrap();
    assert_eq!(given["evidence_answers"][0]["question"], question);
    assert!(
        flags.iter().all(|flag| given.get(flag).is_none()),
        "{given}"
    );
}

/// A newer check put in place during a run can reject a scope that passed when it was saved.
/// When the build then routes back to select-scope, a reply that adds the field the newer schema
/// requires fails as a changed scope, and the reply that keeps the saved scope and answers the
/// question passes, because the defect it keeps is the saved scope's. The run returns to the
/// build and completes.
pub(crate) fn evidence_return_keeps_a_scope_a_newer_check_rejects() {
    let saved = fixture("select-scope");
    let question = "Which API version lists resource groups?";
    let mut asking = fixture("build-the-fake");
    asking["needs_evidence"] = json!({ "select-scope": [{ "question": question }] });
    let mut answered = saved.clone();
    answered["evidence_answers"] = json!([{
        "question": question,
        "answer": "The selected API version, 2022-09-01.",
        "sources": ["https://learn.microsoft.com/rest/api/resources/resource-groups/list"]
    }]);
    let mut reviewed = answered.clone();
    reviewed["reviewed"] = json!(true);
    let answers = [
        ("select-scope", vec![reviewed, answered]),
        ("build-the-fake", vec![asking, fixture("build-the-fake")]),
    ];
    let walk = Walk::new("walk-newer-check", &fixture("references"), &answers);
    walk.start("mid", false);
    let order: Value = serde_json::from_str(&walk.runner("mid", "next", &[])).unwrap();
    assert_eq!(order["step"], "select-scope");
    let file = walk.tree.write("select-scope-output", &saved);
    let file = file.display().to_string();
    let args = ["--step", "select-scope", "--output", &file, "--spent", "1"];
    walk.runner("mid", "submit", &args);

    // The operator puts a newer scope schema in place, which requires a field the saved scope
    // lacks, and a new selection must give it.
    let schema = "factory/workflows/schemas/scope.schema.json";
    walk.tree.edit(
        schema,
        r#""official_search", "gaps"]"#,
        r#""official_search", "gaps", "reviewed"]"#,
    );
    walk.tree.edit(
        schema,
        r#""properties": {
    "service""#,
        r#""properties": {
    "reviewed": { "type": "boolean" },
    "service""#,
    );
    walk.tree
        .check("select-scope", &saved)
        .names("select-scope: evidence-missing: /: missing properties 'reviewed'");
    // The builds start from the branch's tip and leave the worktree clean, so the newer schema
    // is committed and the builds return that commit.
    walk.start_builds_at(&commit_all(
        &walk.tree.work(),
        "Require reviewed in the scope",
    ));

    let out = checked(&walk.resume("mid"));
    assert_eq!(out.code, Some(0), "{}{}", out.stdout, out.stderr);
    assert!(
        out.stdout.contains("run `mid` is complete"),
        "{}",
        out.stdout
    );
    let mut expected = vec![
        "discover-behavior",
        "write-and-validate-scenarios",
        "build-protocol-crates",
        "build-the-fake",
        "select-scope",
        "select-scope",
        "build-the-fake",
    ];
    expected.extend(AFTER_BUILD);
    assert_eq!(walk.steps(), expected);
    let status = walk.runner("mid", "status", &[]);
    assert!(
        status.contains("changed-on-route-back: `reviewed`"),
        "{status}"
    );
}

/// The workflow that writes the docs for a run that finished without the docs step.
const DOCS_WORKFLOW: &str = "factory/workflows/service-docs.yaml";

/// A run pinned to a workflow from before the docs step finishes without the service's page.
/// A docs run started from the finished run's accepted outputs dispatches the production docs
/// prompt, checks the page with the production check, retries a page that fails it, and the
/// finished run records the commit as an action after it ended.
pub(crate) fn finished_run_gets_its_docs_from_its_record() {
    let mut outdated = fixture("write-service-docs");
    outdated["matrix_sha256"] = json!("1".repeat(64));
    let answers = [(
        "write-service-docs",
        vec![outdated, fixture("write-service-docs")],
    )];
    let walk = Walk::new("walk-docs", &fixture("references"), &answers);
    let work = walk.tree.work();
    let workflow = work.join(WORKFLOW);
    let current = fs::read_to_string(&workflow).unwrap();
    let start = current
        .find("  # 9. Write the service's user documentation")
        .unwrap();
    let end = current.find("  # 11. Publish results").unwrap();
    let pinned = format!("{}{}", &current[..start], &current[end..])
        .replace("success: write-service-docs", "success: publish-results")
        .replace(", write-service-docs, target-base", ", target-base");
    assert!(!pinned.contains("write-service-docs"), "{pinned}");
    fs::write(&workflow, &pinned).unwrap();
    // The builds start from the branch's tip and leave the worktree clean, so the pinned
    // workflow is committed and the builds return that commit.
    walk.start_builds_at(&commit_all(
        &work,
        "Pin the workflow from before the docs step",
    ));
    let out = checked(&walk.run("rg-old"));
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    assert!(!walk.steps().iter().any(|step| step == "write-service-docs"));
    fs::write(&workflow, &current).unwrap();

    // The documented sequence: each input is the finished run's last accepted output.
    let record: Value = serde_json::from_str(&walk.runner("rg-old", "status", &[])).unwrap();
    let state = walk.state();
    let mut command = walk.runner_command();
    command
        .args(["run", "--state", &state, "--run", "rg-old-docs"])
        .args(["--workflow", DOCS_WORKFLOW, "--budget", "45", "--workdir"])
        .arg(&work);
    for step in [
        "select-scope",
        "discover-behavior",
        "write-and-validate-scenarios",
        "build-the-fake",
        "check-and-repair",
        "run-acceptance",
    ] {
        let result = record["results"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .find(|result| result["step"] == step && result["passed"] == true)
            .unwrap();
        let output = Path::new(&state).join(result["output"].as_str().unwrap());
        command.args(["--input", &format!("{step}={}", output.display())]);
    }
    command
        .arg("--")
        .arg(env::current_exe().unwrap())
        .arg("dispatch")
        .arg(&walk.script);
    let out = checked(&command.output().unwrap());
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    assert!(
        out.stdout.contains("run `rg-old-docs` is complete"),
        "{}",
        out.stdout
    );
    let orders = walk.orders();
    let docs: Vec<&Value> = orders
        .iter()
        .filter(|order| order["step"] == "write-service-docs")
        .collect();
    assert_eq!(docs.len(), 2, "the outdated page wasn't retried");
    let template =
        fs::read_to_string(work.join("factory/prompts/service-build/write-service-docs.md"))
            .unwrap();
    let heading = template.lines().next().unwrap();
    let prompt = fs::read_to_string(docs[0]["prompt"].as_str().unwrap()).unwrap();
    assert!(prompt.contains(heading), "{prompt}");
    assert!(!prompt.contains("{input:"), "{prompt}");
    assert!(
        prompt.contains("prompts --coverage-matrix --contract 14 "),
        "{prompt}"
    );
    let status = walk.runner("rg-old-docs", "status", &[]);
    assert!(status.contains("matrix-hash"), "{status}");

    let commit = commit_all(&work, "Write the resource groups docs page");
    walk.runner(
        "rg-old",
        "act",
        &[
            "--by",
            "Operator",
            "--action",
            "Wrote the service docs page in run rg-old-docs",
            "--reason",
            "The run's workflow predates the docs step",
            "--commit",
            &commit,
        ],
    );
    let summary = walk.runner("rg-old", "summary", &[]);
    assert!(summary.contains(&commit), "{summary}");
}

/// The build-the-fake output the App Configuration run returned. It asked scope and discovery
/// to select a released token-signature validator for the checks the fake itself makes on the
/// tokens it accepts, and left each token-bearing locked scenario waiting for the answer.
fn recorded_app_configuration() -> Value {
    let file = repo().join(
        "factory/fixtures/prompts/service-build/recorded/app-configuration-build-the-fake.json",
    );
    serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
}

/// The scenarios the recorded build answered, locked when its validator question names them,
/// as the run's scenarios locked exactly those, and a discovery stand-in that read every
/// location the build cites.
fn app_configuration_inputs(build: &Value, waiting: &[Value]) -> (Value, Value) {
    let entries = build["scenarios"].as_array().unwrap();
    let scenarios: Vec<Value> = entries
        .iter()
        .map(|entry| {
            json!({
                "case": { "id": entry["id"], "expected_result": entry["expected_result"] },
                "locked": waiting.contains(&entry["id"]),
                "required": true
            })
        })
        .collect();
    let read: Vec<&Value> = entries.iter().map(|entry| &entry["sources"]).collect();
    let scenarios = json!({
        "service": "app-configuration",
        "awaiting_reference": false,
        "unsupported": [],
        "scenarios": scenarios
    });
    (scenarios, json!({ "clients": [], "read": read }))
}

/// The dispatched prompt the runner rendered for `step`.
fn rendered(walk: &Walk, step: &str) -> String {
    let orders = walk.orders();
    let order = orders.iter().find(|order| order["step"] == step).unwrap();
    fs::read_to_string(order["prompt"].as_str().unwrap()).unwrap()
}

/// The App Configuration build asked scope and discovery to select a released test validator for
/// tokens the fake only accepts, and neither could answer. The build and scope prompts the runner
/// renders keep the pinned test validator for tokens the fake issues as a client, need none for
/// tokens it only accepts, and exclude the crates the fake uses as internal dependencies. The
/// check takes the build that implements the waiting scenarios without a validator or a question.
pub(crate) fn fake_dependencies_are_not_clients() {
    let recorded = recorded_app_configuration();
    let asked = &recorded["needs_evidence"]["select-scope"][0];
    assert!(
        asked["question"]
            .as_str()
            .unwrap()
            .contains("released token-signature validator"),
        "{asked}"
    );
    let waiting = asked["scenarios"].as_array().unwrap().clone();

    let walk = Walk::new("walk-dependencies", &fixture("references"), &[]);
    let out = checked(&walk.run("rg-dependencies"));
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    for step in ["build-the-fake", "select-scope"] {
        let prompt = rendered(&walk, step);
        for rule in [
            "Clients are the released SDKs and tools that call the emulated service, and the pinned test validator for tokens the fake issues, which stays a client",
            "the fake only accepts",
            "internal dependencies, not clients",
            "`Cargo.lock` pins their versions",
        ] {
            assert!(prompt.contains(rule), "{step} lacks `{rule}`:\n{prompt}");
        }
        assert!(
            !prompt.contains("Clients are only"),
            "{step} excludes the test validator from the clients:\n{prompt}"
        );
        assert!(
            !prompt.contains("issues or accepts a token"),
            "{step} still asks for a validator of the tokens the fake accepts:\n{prompt}"
        );
    }
    let prompt = rendered(&walk, "build-the-fake");
    assert!(
        prompt.contains("never a question for either step"),
        "the build may still ask about its own crates:\n{prompt}"
    );

    let (scenarios, discovery) = app_configuration_inputs(&recorded, &waiting);
    // The recorded build started from its own base, where no protocol crate was built.
    let crates = json!({ "base": recorded["base"], "commit": recorded["base"], "crates": [] });
    let inputs = [
        ("write-and-validate-scenarios", &scenarios),
        ("discover-behavior", &discovery),
        ("build-protocol-crates", &crates),
    ];
    walk.tree
        .check_with("build-the-fake", &recorded, &inputs)
        .passes("build-the-fake");

    // Without the question, nothing excuses a locked token-bearing scenario left unbuilt.
    let mut unasked = recorded.clone();
    unasked.as_object_mut().unwrap().remove("needs_evidence");
    walk.tree
        .check_with("build-the-fake", &unasked, &inputs)
        .names("build-the-fake: locked-not-implemented: stable-bad-signature");

    // The build the rule asks for implements them, with no validator and no question.
    let mut built = unasked;
    for entry in built["scenarios"].as_array_mut().unwrap() {
        if waiting.contains(&entry["id"]) {
            let id = entry["id"].as_str().unwrap().replace('-', "_");
            let fields = entry.as_object_mut().unwrap();
            fields.remove("reason");
            fields.remove("sources");
            assert!(!fields.contains_key("validator"));
            fields.insert("status".into(), json!("implemented"));
            let test = format!("tests/acceptance/app-configuration/test_{id}.py::test_{id}");
            fields.insert("tests".into(), json!([test]));
        }
    }
    walk.tree
        .check_with("build-the-fake", &built, &inputs)
        .passes("build-the-fake");
}

/// The scope's reply to a routed-back `question`: its fixture with `entry` as the one answer.
fn scope_answering(question: &str, entry: &Value) -> Value {
    answering("select-scope", question, entry)
}

/// `step`'s reply to a routed-back `question`: its fixture with `entry` as the one answer.
fn answering(step: &str, question: &str, entry: &Value) -> Value {
    let mut reply = fixture(step);
    let mut entry = entry.clone();
    entry["question"] = json!(question);
    reply["evidence_answers"] = json!([entry]);
    reply
}

/// A behavior question the scenarios step can't settle from its inputs, and discovery's answer.
const LIST_QUESTION: &str = "Before I lock the list scenarios: does Resource Manager return an \
                             empty `value` array or leave `value` out when a subscription has no \
                             resource groups?";

fn discovery_answering_the_list_question() -> Value {
    answering(
        "discover-behavior",
        LIST_QUESTION,
        &json!({
            "answer": "It returns an empty `value` array; the list response schema requires it.",
            "sources": ["https://learn.microsoft.com/rest/api/resources/resource-groups/list"]
        }),
    )
}

/// The steps a completed run dispatches after the build passes.
const AFTER_BUILD: [&str; 3] = ["check-and-repair", "write-service-docs", "publish-results"];

/// The recorded build reply that declined the work and asked the operator whether to follow the
/// use case's stated requirements reaches a build: the dispatcher routes its question back to
/// scope, which owns requirement authority, scope answers it, and the build runs again with the
/// answer and the run completes.
pub(crate) fn declined_build_question_routes_back_and_builds() {
    let question = declined_question();
    let scope = scope_answering(
        question,
        &json!({
            "answer": "Build every locked scenario. The issue comment's stated requirements are \
                       no reason to stop: one that no source supports stays unresolved, with its \
                       scenario open and Azure validation open.",
            "sources": [
                "factory/prompts/service-build/open-choices.md",
                "docs/design/principles.md"
            ]
        }),
    );
    let answers = [
        ("select-scope", vec![fixture("select-scope"), scope]),
        (
            "build-the-fake",
            vec![json!(DECLINED), fixture("build-the-fake")],
        ),
    ];
    let walk = Walk::new("walk-question", &fixture("references"), &answers);
    let out = checked(&walk.run_copilot("rg-question"));
    assert_eq!(out.code, Some(0), "{}{}", out.stdout, out.stderr);
    assert!(
        out.stdout.contains("run `rg-question` is complete"),
        "{}",
        out.stdout
    );
    let mut expected = vec![
        "select-scope",
        "discover-behavior",
        "write-and-validate-scenarios",
        "build-protocol-crates",
        "build-the-fake",
        "select-scope",
        "build-the-fake",
    ];
    expected.extend(AFTER_BUILD);
    assert_eq!(walk.steps(), expected);
    let orders = walk.orders();
    let asked =
        fs::read_to_string(orders[5]["inputs"]["build-the-fake"].as_str().unwrap()).unwrap();
    let asked: Value = serde_json::from_str(&asked).unwrap();
    assert_eq!(
        asked["needs_evidence"]["select-scope"][0]["question"], question,
        "{asked}"
    );
}

/// When scope can't answer the routed-back question and records a gap, the build that asks it
/// again fails, and the run stops naming the question and the gap.
pub(crate) fn unanswered_build_question_fails_naming_it() {
    let question = declined_question();
    let scope = scope_answering(
        question,
        &json!({
            "gap": "No Microsoft source or design rule settles whether to follow the comment.",
            "sources": ["docs/design/principles.md"]
        }),
    );
    let answers = [
        ("select-scope", vec![fixture("select-scope"), scope]),
        ("build-the-fake", vec![json!(DECLINED)]),
    ];
    let walk = Walk::new("walk-question-gap", &fixture("references"), &answers);
    let out = checked(&walk.run_copilot("rg-gap"));
    assert_eq!(out.code, Some(3), "{}{}", out.stdout, out.stderr);
    let blocked: Value = serde_json::from_str(out.stdout.trim()).unwrap();
    assert_eq!(blocked["blocked"]["step"], "build-the-fake", "{blocked}");
    let status = walk.runner("rg-gap", "status", &[]);
    assert!(
        status.contains(&format!("reply-asks-question: {question}")),
        "{status}"
    );
    assert!(status.contains("recorded a gap"), "{status}");
    let steps = walk.steps();
    assert_eq!(
        steps[..6],
        [
            "select-scope",
            "discover-behavior",
            "write-and-validate-scenarios",
            "build-protocol-crates",
            "build-the-fake",
            "select-scope"
        ]
    );
    assert!(
        steps[6..].iter().all(|step| step == "build-the-fake"),
        "{steps:?}"
    );
}

/// A scenarios reply that ends with a behavior question routes back to discovery through the
/// real dispatcher. Discovery answers it, the scenarios step runs again with the answer and with
/// no earlier scenarios to keep, and the run reaches the build and completes.
pub(crate) fn scenarios_question_routes_back_and_resumes() {
    let answers = [
        (
            "discover-behavior",
            vec![
                fixture("discover-behavior"),
                discovery_answering_the_list_question(),
            ],
        ),
        (
            "write-and-validate-scenarios",
            vec![
                json!(LIST_QUESTION),
                fixture("write-and-validate-scenarios"),
            ],
        ),
    ];
    let walk = Walk::new("walk-scenarios-question", &fixture("references"), &answers);
    let out = checked(&walk.run_copilot("rg-scenarios-question"));
    assert_eq!(out.code, Some(0), "{}{}", out.stdout, out.stderr);
    let mut expected = vec![
        "select-scope",
        "discover-behavior",
        "write-and-validate-scenarios",
        "discover-behavior",
        "write-and-validate-scenarios",
        "build-protocol-crates",
        "build-the-fake",
    ];
    expected.extend(AFTER_BUILD);
    assert_eq!(walk.steps(), expected);
    let orders = walk.orders();
    let asked = fs::read_to_string(
        orders[3]["inputs"]["write-and-validate-scenarios"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let asked: Value = serde_json::from_str(&asked).unwrap();
    assert_eq!(
        asked["needs_evidence"]["discover-behavior"][0]["question"], LIST_QUESTION,
        "{asked}"
    );
    assert!(
        orders[4]["inputs"]
            .get("write-and-validate-scenarios")
            .is_none(),
        "the question was read as earlier scenarios: {}",
        orders[4]
    );
}

/// A scope client that sends no requests routes back from discovery to scope. Discovery asks
/// scope about the client instead of failing on it, scope drops it and answers, and discovery
/// runs once more against the corrected scope, never twice against the scope that still lists
/// the client, and the run completes.
pub(crate) fn no_request_client_routes_back_to_scope() {
    let dropped = scope_answering(
        NO_REQUESTS,
        &json!({
            "answer": "It is a dependency of the released client and sends no requests, so it \
                       leaves the clients.",
            "sources": ["https://pypi.org/project/typing-extensions/4.12.2/"]
        }),
    );
    let answers = [
        ("select-scope", vec![scope_with_dependency(), dropped]),
        (
            "discover-behavior",
            vec![
                discovery_asking_about_dependency(),
                fixture("discover-behavior"),
            ],
        ),
    ];
    let walk = Walk::new("walk-scope-client", &fixture("references"), &answers);
    let out = checked(&walk.run("rg-scope-client"));
    assert_eq!(out.code, Some(0), "{}{}", out.stdout, out.stderr);
    assert!(
        out.stdout.contains("run `rg-scope-client` is complete"),
        "{}",
        out.stdout
    );
    let mut expected = vec![
        "select-scope",
        "discover-behavior",
        "select-scope",
        "discover-behavior",
        "write-and-validate-scenarios",
        "build-protocol-crates",
        "build-the-fake",
    ];
    expected.extend(AFTER_BUILD);
    assert_eq!(walk.steps(), expected);
    let orders = walk.orders();
    let read = |order: &Value, name: &str| -> Value {
        let file = order["inputs"][name].as_str().unwrap();
        serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap()
    };
    let asked = read(&orders[2], "discover-behavior");
    assert_eq!(
        asked["needs_evidence"]["select-scope"][0]["client"],
        dependency_client(),
        "{asked}"
    );
    let scope = read(&orders[3], "select-scope");
    assert!(
        !scope["clients"]
            .as_array()
            .unwrap()
            .contains(&dependency_client()),
        "discovery ran again against the scope that lists the client: {scope}"
    );
}

/// A scenarios rerun that asks a question and then drops coverage still fails the coverage
/// check: after the route back, the rerun reads the last scenario set the step wrote, not the
/// question, as the set it replaces.
pub(crate) fn rerun_after_a_question_keeps_the_coverage_check() {
    const STEP: &str = "write-and-validate-scenarios";
    let walk = Walk::new("walk-question-rerun", &fixture("references"), &[]);
    let work = walk.tree.work();
    let mut start = vec!["--workflow", WORKFLOW, "--budget", "1000", "--workdir"];
    let dir = work.display().to_string();
    start.push(&dir);
    for input in &walk.inputs {
        start.extend(["--input", input]);
    }
    walk.runner("rq", "start", &start);
    let order =
        |walk: &Walk| -> Value { serde_json::from_str(&walk.runner("rq", "next", &[])).unwrap() };
    let submit = |walk: &Walk, step: &str, output: &Value| {
        let file = walk.tree.write(&format!("{step}-output"), output);
        let file = file.display().to_string();
        let args = ["--step", step, "--output", &file, "--spent", "1"];
        walk.runner("rq", "submit", &args);
    };
    assert_eq!(order(&walk)["step"], "select-scope");
    submit(&walk, "select-scope", &fixture("select-scope"));
    assert_eq!(order(&walk)["step"], "discover-behavior");
    submit(&walk, "discover-behavior", &fixture("discover-behavior"));
    assert_eq!(order(&walk)["step"], STEP);
    let earlier = prior();
    submit(&walk, STEP, &earlier);
    assert_eq!(order(&walk)["step"], "build-protocol-crates");
    walk.runner("rq", "settle", &[]);

    // A newer reference decision runs the scenarios again, and this time they ask a question.
    let references = walk.tree.root.join("files").join("references-2.json");
    let mut decision = fixture("references");
    decision["decision"] = json!(
        "The maintainer still authorizes no reference run against Azure for this build, so \
         scenarios lock from the published contract and released-client analysis."
    );
    fs::write(&references, decision.to_string()).unwrap();
    let supplied = format!("references={}", references.display());
    walk.runner("rq", "supply", &["--input", &supplied]);
    assert_eq!(order(&walk)["step"], STEP);
    submit(&walk, STEP, &asked(LIST_QUESTION, "discover-behavior"));
    let routed = order(&walk);
    assert_eq!(routed["step"], "discover-behavior", "{routed}");
    submit(
        &walk,
        "discover-behavior",
        &discovery_answering_the_list_question(),
    );

    let rerun = order(&walk);
    assert_eq!(rerun["step"], STEP, "{rerun}");
    let own = fs::read_to_string(rerun["inputs"][STEP].as_str().unwrap()).unwrap();
    let own: Value = serde_json::from_str(&own).unwrap();
    assert_eq!(own, earlier, "the rerun didn't read the last scenario set");
    submit(&walk, STEP, &fixture(STEP));
    let status = walk.runner("rq", "status", &[]);
    assert!(
        status.contains("scenario-dropped: rg-list-after-delete"),
        "{status}"
    );
}

/// A scenarios result that asks discovery a structured question in `needs_evidence` again after
/// discovery recorded a gap for it fails as `reply-asks-question`, so the production workflow
/// stops naming the question instead of routing it back again.
pub(crate) fn repeated_structured_question_stops_the_run() {
    let mut scenarios = fixture("write-and-validate-scenarios");
    scenarios["needs_evidence"] = json!({ "discover-behavior": [{ "question": LIST_QUESTION }] });
    let discovery = answering(
        "discover-behavior",
        LIST_QUESTION,
        &json!({
            "gap": "No Microsoft source shows the list response for a subscription with no groups.",
            "sources": ["https://learn.microsoft.com/rest/api/resources/resource-groups/list"]
        }),
    );
    let answers = [
        (
            "discover-behavior",
            vec![fixture("discover-behavior"), discovery],
        ),
        ("write-and-validate-scenarios", vec![scenarios]),
    ];
    let walk = Walk::new("walk-structured-repeat", &fixture("references"), &answers);
    let out = checked(&walk.run_copilot("rg-structured"));
    assert_eq!(out.code, Some(3), "{}{}", out.stdout, out.stderr);
    let blocked: Value = serde_json::from_str(out.stdout.trim()).unwrap();
    assert_eq!(
        blocked["blocked"]["step"], "write-and-validate-scenarios",
        "{blocked}"
    );
    let status = walk.runner("rg-structured", "status", &[]);
    assert!(
        status.contains(&format!("reply-asks-question: {LIST_QUESTION}")),
        "{status}"
    );
    assert!(status.contains("recorded a gap"), "{status}");
    let steps = walk.steps();
    assert_eq!(
        steps[..4],
        [
            "select-scope",
            "discover-behavior",
            "write-and-validate-scenarios",
            "discover-behavior"
        ]
    );
    assert!(
        steps[4..]
            .iter()
            .all(|step| step == "write-and-validate-scenarios"),
        "{steps:?}"
    );
}

/// Only the steps that route back are told their questions route back. The scenarios and build
/// prompts the runner renders say a question goes back to scope or discovery; the scope prompt
/// says it has no route back and records a gap instead, and the discovery prompt asks scope only
/// about a dependency library that sends no requests and records a gap for any other choice.
pub(crate) fn only_steps_that_route_back_are_told_questions_route_back() {
    let walk = Walk::new("walk-routing-prompts", &fixture("references"), &[]);
    let out = checked(&walk.run("rg-routing-prompts"));
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    let routes = [
        (
            "write-and-validate-scenarios",
            "A question your reply ends with routes back the same way",
        ),
        (
            "build-the-fake",
            "The run routes such a question back to scope",
        ),
    ];
    for (step, routing) in routes {
        let prompt = rendered(&walk, step);
        assert!(
            prompt.contains(routing),
            "{step} lacks `{routing}`:\n{prompt}"
        );
        assert!(!prompt.contains("has no route back"), "{step}:\n{prompt}");
    }
    for step in ["select-scope", "discover-behavior"] {
        let prompt = rendered(&walk, step);
        for (_, routing) in routes {
            assert!(
                !prompt.contains(routing),
                "{step} is told `{routing}`:\n{prompt}"
            );
        }
        let only = if step == "select-scope" {
            "This step has no route back, so a question in your reply reaches no one"
        } else {
            "Ask scope only about a dependency library that sends no requests"
        };
        for rule in [only, "can't settle in `gaps`"] {
            assert!(prompt.contains(rule), "{step} lacks `{rule}`:\n{prompt}");
        }
    }
    assert!(!rendered(&walk, "discover-behavior").contains("has no route back"));
    // No step routes a stated requirement that no source supports: scope and discovery record a
    // gap, and the build keeps it in `unresolved` and goes on, so it is never a reason to ask.
    let shared = walk
        .tree
        .work()
        .join("factory/prompts/service-build/open-choices.md");
    let shared = fs::read_to_string(shared).unwrap();
    let texts = [
        "select-scope",
        "discover-behavior",
        "write-and-validate-scenarios",
        "build-the-fake",
    ]
    .map(|step| (step, rendered(&walk, step)));
    let texts = texts
        .iter()
        .map(|(step, text)| (*step, text.as_str()))
        .chain([("open-choices.md", shared.as_str())]);
    for (name, text) in texts {
        for routing in [
            "sends it to discovery",
            "back to scope when it names a requirement",
            "`select-scope` for requirements",
        ] {
            assert!(!text.contains(routing), "{name} says `{routing}`:\n{text}");
        }
    }
    for (name, text, rule) in [
        (
            "open-choices.md",
            shared.as_str(),
            "no step asks a question about one that no source supports",
        ),
        (
            "build-the-fake",
            &rendered(&walk, "build-the-fake"),
            "A requirement the use case states is never a reason to stop or to ask",
        ),
        (
            "write-and-validate-scenarios",
            &rendered(&walk, "write-and-validate-scenarios"),
            "A requirement the use case states that no source supports is never a question",
        ),
    ] {
        assert!(text.contains(rule), "{name} lacks `{rule}`:\n{text}");
    }
}

/// A route back whose pointer escapes `/` as `~1` and `~` as `~0` reaches its owner. The workflow
/// asks scope at `/questions/scope~1use~0case`, the key `scope/use~case`, as the runner reads the
/// pointer. The real dispatcher writes the recorded decline's question at that key, the build's
/// check accepts it, the runner routes back to scope, and the build resumes and the run completes.
pub(crate) fn escaped_route_back_pointer_reaches_its_owner() {
    let question = declined_question();
    let scope = scope_answering(
        question,
        &json!({
            "answer": "Build every locked scenario; an unsupported stated requirement stays \
                       unresolved with its scenario open.",
            "sources": ["factory/prompts/service-build/open-choices.md"]
        }),
    );
    let answers = [
        ("select-scope", vec![fixture("select-scope"), scope]),
        (
            "build-the-fake",
            vec![json!(DECLINED), fixture("build-the-fake")],
        ),
    ];
    let walk = Walk::new("walk-escaped-pointer", &fixture("references"), &answers);
    walk.tree.edit(
        "factory/workflows/service-build.yaml",
        "        - when: /scenario_review
          to: blocked
        - when: /needs_evidence/select-scope
          to: select-scope
          route_back: 3
        - when: /needs_evidence/discover-behavior
          to: discover-behavior
",
        "        - when: /scenario_review
          to: blocked
        - when: /questions/scope~1use~0case
          to: select-scope
          route_back: 3
        - when: /questions/service~1behavior
          to: discover-behavior
",
    );
    walk.tree.edit(
        "factory/workflows/schemas/build.schema.json",
        "    \"needs_evidence\": {",
        "    \"questions\": {
      \"type\": \"object\",
      \"properties\": {
        \"scope/use~case\": { \"type\": \"array\", \"items\": { \"type\": \"object\" } },
        \"service/behavior\": { \"type\": \"array\", \"items\": { \"type\": \"object\" } }
      }
    },
    \"needs_evidence\": {",
    );
    let base = commit_all(&walk.tree.work(), "Escaped pointers");
    walk.start_builds_at(&base);
    let out = checked(&walk.run_copilot("rg-escaped"));
    assert_eq!(out.code, Some(0), "{}{}", out.stdout, out.stderr);
    let mut expected = vec![
        "select-scope",
        "discover-behavior",
        "write-and-validate-scenarios",
        "build-protocol-crates",
        "build-the-fake",
        "select-scope",
        "build-the-fake",
    ];
    expected.extend(AFTER_BUILD);
    assert_eq!(walk.steps(), expected);
    let orders = walk.orders();
    let asked =
        fs::read_to_string(orders[5]["inputs"]["build-the-fake"].as_str().unwrap()).unwrap();
    let asked: Value = serde_json::from_str(&asked).unwrap();
    assert_eq!(
        asked["questions"]["scope/use~case"][0]["question"], question,
        "{asked}"
    );
}

/// The first discovery prompt of a run whose scope is [`scope_with_arm_operations`], the
/// operations the listing names, and the work order of that dispatch.
fn discovery_run(test: &str, mode: &str) -> (Walk, Vec<Value>) {
    let answers = [("select-scope", vec![scope_with_arm_operations()])];
    let walk = Walk::new(test, &fixture("references"), &answers);
    let _ = walk.run_as("arm-1", mode);
    let orders = walk
        .orders()
        .into_iter()
        .filter(|order| order["step"] == "discover-behavior")
        .collect();
    (walk, orders)
}

/// The rendered discovery prompt of a run tells the agent to list the scope's provided
/// operations, and the command it names prints every provided operation of the scope. The
/// runner substitutes input paths, not contents, so the list comes from the command.
pub(crate) fn discovery_prompt_lists_every_provided_operation() {
    let (walk, orders) = discovery_run("walk-listed", "dispatch");
    let prompt = fs::read_to_string(orders[0]["prompt"].as_str().unwrap()).unwrap();
    let at = prompt.find("`prompts --provided-operations").unwrap() + 1;
    let command = prompt[at..].split('`').next().unwrap();
    let args: Vec<&str> = command.split_whitespace().skip(1).collect();
    let listed = walk.tree.prompts(&args);
    assert_eq!(listed.code, Some(0), "{}", listed.stderr);
    for name in [
        "Get cloud metadata",
        "Subscriptions_Get",
        "Subscriptions_List",
    ] {
        assert!(
            listed.stdout.contains(&format!("{name}: provided by arm")),
            "{}",
            listed.stdout
        );
    }
}

/// A discovery agent that records every operation the prompt's list names passes the check on
/// its first attempt, where the arm-deployments run's agent, which left three of them out, failed
/// it with `operation-undiscovered`.
pub(crate) fn discovery_following_the_list_passes_on_attempt_one() {
    let (_walk, orders) = discovery_run("walk-follows", "dispatch-list");
    assert_eq!(
        orders.len(),
        1,
        "discovery needed {} attempts: {:?}",
        orders.len(),
        orders
            .iter()
            .map(|order| &order["repairs"])
            .collect::<Vec<_>>()
    );
    assert!(
        orders[0]["repairs"].as_array().is_none_or(Vec::is_empty),
        "{}",
        orders[0]
    );
}

/// The emulator doesn't serve the selected `ResourceGroups_Delete` operation, so the double
/// covers it. Scenarios that list the operation as unsupported on the double's side as well fail
/// each attempt, and the run blocks before the double is built.
pub(crate) fn both_outcome_blocks_when_both_sides_leave_an_operation_out() {
    let mut scenarios = fixture("write-and-validate-scenarios");
    let sources = scenarios["unsupported"][0]["sources"].clone();
    scenarios["unsupported"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "item": "ResourceGroups_Delete",
            "reason": "The double doesn't delete resource groups.",
            "sources": sources
        }));
    let called = official_answers(
        "integrate-before-double",
        &fixture("integrate-before-double"),
    );
    let given = [
        ("select-scope", vec![both_scope()]),
        ("write-and-validate-scenarios", vec![scenarios]),
    ];
    let answers = answers(&given, &called);
    let walk = Walk::requesting("walk-both-unserved", BOTH, &fixture("references"), &answers);
    let out = checked(&walk.run("rg-unserved"));
    assert_eq!(out.code, Some(3), "{}", out.stderr);
    let blocked: Value = serde_json::from_str(out.stdout.trim()).unwrap();
    assert_eq!(blocked["blocked"]["step"], "write-and-validate-scenarios");
    let mut expected = vec!["select-scope".to_owned()];
    expected.extend(called.iter().map(|(step, _)| step.clone()));
    expected.push("discover-behavior".to_owned());
    expected.extend(vec!["write-and-validate-scenarios".to_owned(); 3]);
    assert_eq!(walk.steps(), expected);
    let status = walk.runner("rg-unserved", "status", &[]);
    assert!(
        status.contains("takeover-missing: ResourceGroups_Delete"),
        "the repair task doesn't name the operation to take over: {status}"
    );
}

/// A Microsoft emulator that serves only some of the selected operations stays the scope's
/// official implementation, so `both` keeps it and the double covers the rest. The select-scope
/// prompt says so. A scope that drops the emulator for its partial coverage, and so holds the run
/// for `Outcome: double`, fails its check, and the corrected scope goes on: official integration
/// reports the selected `ResourceGroups_Delete` operation, which the emulator doesn't serve, as
/// unsupported, the double's scenarios take it over, and the run completes.
pub(crate) fn both_outcome_keeps_a_partial_emulator() {
    let unserved = "ResourceGroups_Delete";
    let mut dropped = official_scope("emulator");
    dropped["official_implementation"] = json!(false);
    dropped["outcome_needed"] = json!(true);
    dropped["block"] = json!({
        "cause": format!("The request names `both`, and the emulator doesn't serve {unserved}."),
        "input": "service",
        "clears": "Keep one `Outcome:` line in the request: `Outcome: double`."
    });
    let official = fixture("integrate-before-double");
    let reported = official["unsupported"].as_array().unwrap();
    assert!(reported.iter().any(|entry| entry["item"] == unserved));
    let mut published = fixture("publish-results");
    published["official"] = official.clone();
    let called = official_answers("integrate-before-double", &official);
    let given = [
        ("select-scope", vec![dropped, both_scope()]),
        ("publish-results", vec![published]),
    ];
    let answers = answers(&given, &called);
    let walk = Walk::requesting("walk-both-partial", BOTH, &fixture("references"), &answers);
    let out = checked(&walk.run("rg-partial"));
    assert_eq!(out.code, Some(0), "{}{}", out.stdout, out.stderr);
    let mut expected = vec!["select-scope".to_owned(), "select-scope".to_owned()];
    expected.extend(called.iter().map(|(step, _)| step.clone()));
    expected.extend(AGENT_STEPS[1..].iter().map(|step| (*step).to_owned()));
    assert_eq!(walk.steps(), expected);
    let status = walk.runner("rg-partial", "status", &[]);
    assert!(status.contains("official-dropped"), "{status}");

    let orders = walk.orders();
    let prompt = fs::read_to_string(orders[0]["prompt"].as_str().unwrap()).unwrap();
    let kept = "An emulator or local runtime that serves only some of the selected operations \
                still sets it to `true`";
    assert!(prompt.contains(kept), "{prompt}");
    let scenarios = orders
        .iter()
        .find(|order| order["step"] == "write-and-validate-scenarios")
        .unwrap();
    let given = scenarios["inputs"]["integrate-before-double"]
        .as_str()
        .unwrap();
    let given: Value = serde_json::from_slice(&fs::read(given).unwrap()).unwrap();
    let handed = given["unsupported"].as_array().unwrap();
    assert!(
        handed.iter().any(|entry| entry["item"] == unserved),
        "{given}"
    );
}
