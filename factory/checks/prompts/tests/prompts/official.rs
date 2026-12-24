//! The official-integration workflow's step checks, through the shipped `prompts` binary, on the
//! Azure App Configuration emulator 1.2.0 serving the key-value API to azure-appconfiguration
//! 1.7.1.
use crate::{
    late::{BEFORE, DURING, STARTED, retain},
    support::{Checked, ROUTING, Tree, checked, repo},
    walk::{build_runner, commit_all, git},
};
use serde_json::{Map, Value, json};
use std::{
    env, fs,
    path::Path,
    process::{Command, Stdio},
};

/// The workflow file, relative to the copy's root.
const WORKFLOW: &str = "factory/workflows/official-integration.yaml";

/// The Microsoft page that states what the emulator serves.
const LEARN: &str =
    "https://learn.microsoft.com/en-us/azure/azure-app-configuration/emulator-overview";

/// A private copy with the official-integration workflow beside the service build.
fn tree(test: &str) -> Tree {
    let tree = Tree::new(test);
    fs::copy(repo().join(WORKFLOW), tree.work().join(WORKFLOW)).unwrap();
    tree
}

/// A step's passing fixture output, a workflow input, or with `files/` a file of the workflow
/// cases.
fn fixture(name: &str) -> Value {
    let base = repo().join("factory/fixtures");
    let file = match name {
        "select-scope" => base.join("prompts/official-integration/inputs/select-scope.json"),
        "package-decisions" | "test-decisions" => {
            base.join("prompts/official-integration/inputs/decisions.json")
        }
        _ => match name.strip_prefix("files/") {
            Some(file) => base.join(format!("workflows/official-integration/files/{file}.json")),
            None => base.join(format!("prompts/official-integration/returned/{name}.json")),
        },
    };
    serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
}

/// The inputs each step's validation passes, in the workflow's order.
fn inputs_of(step: &str) -> &'static [&'static str] {
    match step {
        "select-package" => &["select-scope", "package-decisions"],
        "expose-controls" => &["select-package"],
        "test-client-view" => &[
            "select-scope",
            "select-package",
            "expose-controls",
            "test-decisions",
        ],
        "return-result" => &[
            "select-scope",
            "select-package",
            "expose-controls",
            "test-client-view",
        ],
        _ => &[],
    }
}

/// Checks `output` as `step`'s output, with `inputs` replacing the step's fixture inputs.
fn check(tree: &Tree, step: &str, output: &Value, inputs: &[(&str, &Value)]) -> Checked {
    check_at(tree, ROUTING, step, output, inputs)
}

/// Checks `output` as `step`'s output under `contract`, with `inputs` replacing the step's
/// fixture inputs.
fn check_at(
    tree: &Tree,
    contract: &str,
    step: &str,
    output: &Value,
    inputs: &[(&str, &Value)],
) -> Checked {
    let output = tree.write(step, output);
    check_file(tree, contract, step, &output, inputs)
}

/// Checks the output at `output` as `step`'s output under `contract`, with `inputs` replacing
/// the step's fixture inputs.
fn check_file(
    tree: &Tree,
    contract: &str,
    step: &str,
    output: &Path,
    inputs: &[(&str, &Value)],
) -> Checked {
    let output = output.display().to_string();
    let mut args: Vec<String> = ["--workflow", WORKFLOW, "--step", step, "--output", &output]
        .into_iter()
        .map(str::to_owned)
        .collect();
    args.extend(["--contract".to_owned(), contract.to_owned()]);
    for name in inputs_of(step) {
        let value = inputs
            .iter()
            .find(|(given, _)| given == name)
            .map_or_else(|| fixture(name), |(_, value)| (*value).clone());
        let path = tree.write(&format!("input-{name}"), &value);
        args.extend(["--input".to_owned(), (*name).to_owned()]);
        args.push(path.display().to_string());
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    tree.prompts(&args)
}

/// Checks `output` as the service build's call step does, with the scope it passes.
fn check_call(tree: &Tree, output: &Value, scope: &Value) -> Checked {
    check_call_at(tree, ROUTING, output, scope)
}

/// Checks `output` as the service build's call step does under `contract`, with the scope it
/// passes.
fn check_call_at(tree: &Tree, contract: &str, output: &Value, scope: &Value) -> Checked {
    let output = tree.write("official-integration", output);
    let scope = tree.write("input-select-scope", scope);
    tree.prompts(&[
        "--workflow",
        "factory/workflows/service-build.yaml",
        "--step",
        "official-integration",
        "--output",
        output.to_str().unwrap(),
        "--contract",
        contract,
        "--input",
        "select-scope",
        scope.to_str().unwrap(),
    ])
}

/// The block a decision clears, for `items` held until `input` decides them.
fn block(items: &[&str], input: &str) -> Value {
    json!({
        "cause": "An item needs a decision.",
        "items": items,
        "input": input,
        "clears": format!("A decision for each item in {input}."),
    })
}

/// The runner validates the workflow: every input resolves, every branch reads a boolean, and
/// every path ends at complete or blocked.
pub(crate) fn official_integration_workflow_is_valid() {
    let tree = tree("official-valid");
    let out = Command::new(build_runner())
        .args(["validate", "--workflow", WORKFLOW])
        .env("PATH", tree.path())
        .env_remove("FACTORY_RUNNER_MINUTE")
        .current_dir(tree.work())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let out = checked(&out);
    assert_eq!(out.code, Some(0), "{}{}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "workflow `official-integration` is valid: 4 steps\n"
    );
}

/// The runner runs the workflow to completion with the stand-in dispatch program answering
/// each step with its passing fixture. Each work order carries the step's rendered prompt,
/// which names the retained file of every input the order lists and leaves no `{input:`
/// placeholder, so a missing template or an unresolved input fails here.
pub(crate) fn runner_dispatches_each_step_with_its_prompt() {
    const STEPS: [&str; 4] = [
        "select-package",
        "expose-controls",
        "test-client-view",
        "return-result",
    ];
    let tree = tree("official-run");
    let prompts = "factory/prompts/official-integration";
    fs::create_dir_all(tree.work().join(prompts)).unwrap();
    for entry in fs::read_dir(repo().join(prompts)).unwrap() {
        let entry = entry.unwrap();
        fs::copy(
            entry.path(),
            tree.work().join(prompts).join(entry.file_name()),
        )
        .unwrap();
    }
    // The stand-in commits the integration on the target base, as return-result's agent does.
    let base = commit_all(&tree.work(), "Base");
    let mut result = fixture("return-result");
    integrate(&tree.work(), &result);
    result["base"] = json!(base);
    result["commit"] = json!(commit_all(&tree.work(), "Integrate the emulator"));
    let answers: Map<String, Value> = STEPS
        .iter()
        .map(|step| match *step {
            "return-result" => ((*step).to_owned(), json!([result])),
            _ => ((*step).to_owned(), json!([fixture(step)])),
        })
        .collect();
    let script = tree.write("answers", &Value::Object(answers));
    let target = tree.write_text("target-base", &format!("{base}\n"));
    let mut inputs = vec![format!("target-base={}", target.display())];
    for name in ["select-scope", "package-decisions", "test-decisions"] {
        inputs.push(format!(
            "{name}={}",
            tree.write(name, &fixture(name)).display()
        ));
    }
    let versions = tree.write("versions", &fixture("files/versions"));
    inputs.push(format!("versions={}", versions.display()));
    let mut command = Command::new(build_runner());
    command
        .args(["run", "--state"])
        .arg(tree.root.join("state"))
        .args(["--run", "oi-1", "--workflow", WORKFLOW, "--budget", "100"])
        .arg("--workdir")
        .arg(tree.work());
    for input in &inputs {
        command.args(["--input", input]);
    }
    tree.environment(&mut command);
    let out = command
        .arg("--")
        .arg(env::current_exe().unwrap())
        .arg("dispatch")
        .arg(&script)
        .env("HOME", &tree.root)
        .env("USERPROFILE", &tree.root)
        .env_remove("FACTORY_RUNNER_MINUTE")
        .current_dir(tree.work())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let out = checked(&out);
    assert_eq!(out.code, Some(0), "{}{}", out.stdout, out.stderr);
    assert!(
        out.stdout.contains("run `oi-1` is complete"),
        "{}",
        out.stdout
    );
    let orders: Vec<Value> = fs::read_to_string(script.with_extension("json.log"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let steps: Vec<&str> = orders.iter().map(|o| o["step"].as_str().unwrap()).collect();
    assert_eq!(steps, STEPS);
    for order in &orders {
        let Some(prompt) = order["prompt"].as_str() else {
            panic!("no rendered prompt in {order}");
        };
        let text = fs::read_to_string(prompt).unwrap();
        assert!(!text.contains("{input:"), "unresolved input in {prompt}");
        let inputs = order["inputs"].as_object().unwrap();
        assert!(!inputs.is_empty(), "{order}");
        for (name, path) in inputs {
            let path = path.as_str().unwrap();
            assert!(
                text.contains(path),
                "{prompt} doesn't name `{name}` at {path}"
            );
        }
    }
}

/// The service build's call step checks what the workflow returns: the result that passes
/// return-result's check also passes the call step's check.
pub(crate) fn call_step_takes_the_returned_result() {
    let tree = tree("official-call");
    let result = fixture("return-result");
    check(&tree, "return-result", &result, &[]).passes("return-result");
    check_call(&tree, &result, &fixture("select-scope")).passes("official-integration");
}

/// Checks `output` as `step` does under `contract`, with the target base `main`: the service
/// build's `official-integration` call step with the scope it passes, or the integration's own
/// `return-result` step with its fixture inputs.
fn check_committed(tree: &Tree, step: &str, contract: &str, output: &Value) -> Checked {
    let output = tree.write(step, output);
    let target = tree.write_text("input-target-base", "main\n");
    let (workflow, inputs): (&str, &[&str]) = if step == "return-result" {
        (WORKFLOW, inputs_of(step))
    } else {
        ("factory/workflows/service-build.yaml", &["select-scope"])
    };
    let mut args: Vec<String> = [
        "--workflow",
        workflow,
        "--step",
        step,
        "--contract",
        contract,
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    args.extend(["--output".to_owned(), output.display().to_string()]);
    for name in inputs {
        let path = tree.write(&format!("input-{name}"), &fixture(name));
        args.extend(["--input".to_owned(), (*name).to_owned()]);
        args.push(path.display().to_string());
    }
    args.extend(["--input".to_owned(), "target-base".to_owned()]);
    args.push(target.display().to_string());
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    tree.prompts(&args)
}

/// Changes each file the returned `result` lists in `tests` and `documentation` in `work`.
fn integrate(work: &Path, result: &Value) {
    for list in ["tests", "documentation"] {
        for file in result[list].as_array().unwrap() {
            let path = work.join(file.as_str().unwrap());
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mut text = fs::read_to_string(&path).unwrap_or_default();
            text.push_str("\nThe emulator's integration.\n");
            fs::write(path, text).unwrap();
        }
    }
}

/// From contract 39 `step` takes the integration only as a commit on the target base, with the
/// worktree at it and nothing uncommitted, since the double builds on that commit. A result that
/// returns its base as `commit` with the integration left uncommitted, or a commit that leaves
/// out or deletes a file it lists, fails, and so does a `base` that isn't the target base's commit; under
/// contract 38 the uncommitted result keeps its passing verdict.
fn takes_only_a_committed_integration(step: &str) {
    let tree = tree(&format!("official-committed-{step}"));
    let work = tree.work();
    let mut result = fixture("return-result");
    // The listed files exist on the base, so a commit can delete one.
    integrate(&work, &result);
    let base = commit_all(&work, "Base");
    integrate(&work, &result);
    result["base"] = json!(base);
    result["commit"] = json!(base);
    check_committed(&tree, step, "38", &result).passes(step);
    let checked = check_committed(&tree, step, "39", &result);
    checked.names(&format!("{step}: integration-uncommitted: "));
    checked.names(&format!("{step}: worktree-unchecked: "));

    let documentation = result["documentation"][0].as_str().unwrap().to_owned();
    git(&work, &["checkout", "--quiet", "-b", "integration"]);
    git(
        &work,
        &["add", "--all", "--", ".", &format!(":!{documentation}")],
    );
    git(
        &work,
        &["commit", "--quiet", "--no-verify", "--message", "Tests"],
    );
    result["commit"] = json!(git(&work, &["rev-parse", "HEAD"]));
    let checked = check_committed(&tree, step, "39", &result);
    checked.names(&format!(
        "{step}: integration-uncommitted: {} doesn't add or change {documentation:?}",
        result["commit"].as_str().unwrap()
    ));
    checked.names(&format!("{step}: worktree-unchecked: "));

    let complete = commit_all(&work, "Integrate the emulator");
    result["commit"] = json!(complete);
    check_committed(&tree, step, "39", &result).passes(step);
    for list in ["tests", "documentation"] {
        let file = result[list][0].as_str().unwrap().to_owned();
        git(&work, &["rm", "--quiet", "--", &file]);
        result["commit"] = json!(commit_all(&work, "Delete a listed file"));
        check_committed(&tree, step, "39", &result).names(&format!(
            "{step}: integration-uncommitted: {} doesn't add or change {file:?}",
            result["commit"].as_str().unwrap()
        ));
        git(&work, &["reset", "--quiet", "--hard", &complete]);
    }
    result["commit"] = json!(complete);
    result["base"] = json!("main");
    check_committed(&tree, step, "39", &result).names(&format!("{step}: base-mismatch: "));
}

/// The service build's call step takes the official integration only as a commit.
pub(crate) fn call_step_takes_only_a_committed_integration() {
    takes_only_a_committed_integration("official-integration");
}

/// The integration's last step returns it only as a commit, so a result its agent didn't commit
/// fails that step's own check, which retries the step, before the call step, which has one
/// attempt, takes it.
pub(crate) fn return_step_returns_only_a_committed_integration() {
    takes_only_a_committed_integration("return-result");
}

/// Each package and controls fixture passes its checks with its inputs: the step fixtures, and
/// the control-plane scope held for a decision and then decided.
pub(crate) fn package_fixtures_pass() {
    let tree = tree("official-package-fixtures");
    for step in ["select-package", "expose-controls"] {
        check(&tree, step, &fixture(step), &[]).passes(step);
    }
    let scope = fixture("files/select-scope-control-plane");
    let held = fixture("files/select-package-control-plane");
    let package = fixture("files/select-package-control-plane-decided");
    let leave = fixture("files/decisions-control-plane");
    let step = "select-package";
    check(&tree, step, &held, &[("select-scope", &scope)]).passes(step);
    check(
        &tree,
        step,
        &package,
        &[("select-scope", &scope), ("package-decisions", &leave)],
    )
    .passes(step);
}

/// The schema holds a gap to a block, a block to a gap, the digest to its form, and each
/// decision to its kind.
pub(crate) fn package_outputs_follow_their_schemas() {
    let tree = tree("official-package-schemas");
    let step = "select-package";
    let mut unblocked = fixture(step);
    unblocked["gap"] = json!(true);
    check(&tree, step, &unblocked, &[]).names("select-package: evidence-missing: ");
    let mut stray = fixture(step);
    stray["block"] = block(&["MIT License"], "package-decisions");
    check(&tree, step, &stray, &[]).names("select-package: schema-invalid: ");
    let mut tagged = fixture(step);
    tagged["package"]["digest"] = json!("1.2.0");
    check(&tree, step, &tagged, &[]).names("select-package: schema-invalid: /package/digest");
    let rebuilt = json!({ "decisions": [{
        "item": "GetKeyValues",
        "decision": "build-replacement",
        "reason": "The emulator lacks the operation."
    }] });
    let decided = [("package-decisions", &rebuilt)];
    check(&tree, step, &fixture(step), &decided)
        .names("select-package: input-invalid: package-decisions");
}

/// Package selection pins the scope's official implementation, accounts for every scope
/// operation, and holds the run for exactly the items no decision settles. A block names the
/// decisions input only when a decision can settle every item it lists; a package that can't run
/// offline is one no decision settles, so that block names no input.
pub(crate) fn package_selection_holds_undecided_items() {
    let tree = tree("official-package");
    let step = "select-package";
    let mut other = fixture(step);
    other["package"]["version"] = json!("1.1.0");
    check(&tree, step, &other, &[]).names("select-package: package-mismatch: package.version");
    let mut dropped = fixture(step);
    dropped["operations"].as_array_mut().unwrap().pop();
    check(&tree, step, &dropped, &[])
        .names("select-package: operation-unaccounted: DeleteKeyValue");
    let mut terms = fixture(step);
    terms["terms"]["requires_acceptance"] = json!(true);
    check(&tree, step, &terms, &[]).names("select-package: gap-unreported: ");
    terms["gap"] = json!(true);
    terms["block"] = block(&["MIT License"], "package-decisions");
    check(&tree, step, &terms, &[]).passes(step);
    let accepted = json!({ "decisions": [{
        "item": "MIT License",
        "decision": "accept-terms",
        "reason": "The license allows redistribution in tests."
    }] });
    check(&tree, step, &terms, &[("package-decisions", &accepted)])
        .names("select-package: gap-unfounded: ");
    terms["block"]["input"] = json!("test-decisions");
    check(&tree, step, &terms, &[]).names("select-package: block-input: ");
    terms["block"].as_object_mut().unwrap().remove("input");
    check(&tree, step, &terms, &[]).names("select-package: block-input: ");

    let mut offline = fixture(step);
    offline["offline"]["runs"] = json!(false);
    offline["gap"] = json!(true);
    offline["block"] = json!({
        "cause": "The emulator image pulls its configuration from the network at startup.",
        "items": ["offline"],
        "clears": "An official implementation that runs offline, or the double outcome."
    });
    check(&tree, step, &offline, &[]).passes(step);
    offline["block"]["items"] = json!(["offline", "GetKeyValues"]);
    check(&tree, step, &offline, &[]).names("select-package: block-mismatch: ");
    offline["block"]["items"] = json!(["offline"]);
    offline["block"]["input"] = json!("package-decisions");
    check(&tree, step, &offline, &[]).names("select-package: block-input: ");
    let mut mixed = offline.clone();
    mixed["terms"]["requires_acceptance"] = json!(true);
    mixed["block"]["items"] = json!(["MIT License", "offline"]);
    check(&tree, step, &mixed, &[]).names("select-package: block-input: ");
}

/// The command group calls only controls select-package documented, accounts for each one,
/// and turns telemetry off with the documented switch.
pub(crate) fn controls_come_from_the_package() {
    let tree = tree("official-controls");
    let step = "expose-controls";
    let mut invented = fixture(step);
    invented["commands"][0]["control"] = json!("GET http://localhost:8483/metrics");
    check(&tree, step, &invented, &[])
        .names("expose-controls: control-undocumented: GET http://localhost:8483/metrics");
    let mut forgotten = fixture(step);
    forgotten["omitted"].as_array_mut().unwrap().pop();
    check(&tree, step, &forgotten, &[]).names("expose-controls: control-unaccounted: ");
    let mut twice = fixture(step);
    let copy = twice["commands"][0].clone();
    twice["commands"].as_array_mut().unwrap().push(copy);
    check(&tree, step, &twice, &[]).names("expose-controls: command-duplicate: status");
    let mut moved = fixture(step);
    moved["digest"] = json!(format!("sha256:{}", "e".repeat(64)));
    check(&tree, step, &moved, &[]).names("expose-controls: digest-mismatch: ");
    let mut package = fixture("select-package");
    package["telemetry"]["switch"] = json!("-e Telemetry:Enabled=false");
    check(&tree, step, &fixture(step), &[("select-package", &package)])
        .names("expose-controls: telemetry-on: ");
    let mut off = fixture(step);
    off["telemetry_off"] = json!("-e Telemetry:Enabled=false");
    check(&tree, step, &off, &[("select-package", &package)]).passes(step);
}

/// Each client test and returned-result fixture passes its checks with its inputs, and the
/// service build's call step accepts each returned result with the scope it passes.
pub(crate) fn client_fixtures_pass() {
    let tree = tree("official-client-fixtures");
    for step in ["test-client-view", "return-result"] {
        check(&tree, step, &fixture(step), &[]).passes(step);
    }
    let entra = fixture("files/decisions-entra");
    let decided = fixture("files/test-client-view-entra-decided");
    let step = "test-client-view";
    check(
        &tree,
        step,
        &fixture("files/test-client-view-entra-limited"),
        &[],
    )
    .passes(step);
    check(&tree, step, &decided, &[("test-decisions", &entra)]).passes(step);
    let entra_result = fixture("files/return-result-entra");
    check(
        &tree,
        "return-result",
        &entra_result,
        &[("test-client-view", &decided)],
    )
    .passes("return-result");

    let scope = fixture("files/select-scope-control-plane");
    let package = fixture("files/select-package-control-plane-decided");
    let view = fixture("files/test-client-view-control-plane");
    let given = [("select-scope", &scope), ("select-package", &package)];
    check(&tree, "test-client-view", &view, &given).passes("test-client-view");
    let control_result = fixture("files/return-result-control-plane");
    let given = [
        ("select-scope", &scope),
        ("select-package", &package),
        ("test-client-view", &view),
    ];
    check(&tree, "return-result", &control_result, &given).passes("return-result");

    let call = "official-integration";
    check_call(&tree, &entra_result, &fixture("select-scope")).passes(call);
    check_call(&tree, &control_result, &scope).passes(call);
}

/// The schema holds a block to what clears it, the client test to the offline environment, the
/// result to its matrix, and each decision to its kind.
pub(crate) fn client_outputs_follow_their_schemas() {
    let tree = tree("official-client-schemas");
    let mut unclear = fixture("files/test-client-view-entra-limited");
    unclear["block"].as_object_mut().unwrap().remove("clears");
    check(&tree, "test-client-view", &unclear, &[])
        .names("test-client-view: evidence-missing: /block");
    let mut offline = fixture("test-client-view");
    offline["offline"] = json!(false);
    check(&tree, "test-client-view", &offline, &[])
        .names("test-client-view: schema-invalid: /offline");
    let mut result = fixture("return-result");
    result.as_object_mut().unwrap().remove("matrix");
    check(&tree, "return-result", &result, &[]).names("return-result: evidence-missing: ");
    let rebuilt = json!({ "decisions": [{
        "item": "appconfig-entra-read",
        "decision": "build-replacement",
        "reason": "The emulator lacks Entra ID authentication."
    }] });
    check(
        &tree,
        "test-client-view",
        &fixture("test-client-view"),
        &[("test-decisions", &rebuilt)],
    )
    .names("test-client-view: input-invalid: test-decisions");
}

/// A limitation of the client test holds the run until a decision in test-decisions settles
/// it, so its block names that input.
pub(crate) fn client_view_blocks_name_the_test_decisions() {
    let tree = tree("official-client-block");
    let step = "test-client-view";
    let mut limited = fixture("files/test-client-view-entra-limited");
    limited["block"]["input"] = json!("package-decisions");
    check(&tree, step, &limited, &[]).names("test-client-view: block-input: ");
    limited["block"].as_object_mut().unwrap().remove("input");
    check(&tree, step, &limited, &[]).names("test-client-view: block-input: ");
}
/// The client test runs every command and covers every scope operation with a pinned released
/// client, and a failure is an integration defect unless it is a cited limitation.
pub(crate) fn client_view_tells_defects_from_limitations() {
    let tree = tree("official-view");
    let step = "test-client-view";
    check(
        &tree,
        step,
        &fixture("files/test-client-view-unauthorized"),
        &[],
    )
    .names("test-client-view: scenario-failed: appconfig-set-get");
    let mut skipped = fixture(step);
    skipped["commands"].as_array_mut().unwrap().pop();
    check(&tree, step, &skipped, &[]).names("test-client-view: command-untested: ");
    let mut broken = fixture(step);
    broken["commands"][0]["outcome"] = json!("failed");
    check(&tree, step, &broken, &[]).names("test-client-view: command-failed: status");
    let mut uncovered = fixture(step);
    uncovered["scenarios"].as_array_mut().unwrap().pop();
    check(&tree, step, &uncovered, &[])
        .names("test-client-view: operation-uncovered: DeleteKeyValue");
    let mut unpinned = fixture(step);
    unpinned["scenarios"][0]["case"]["client"]["version"] = json!("1.6.0");
    check(&tree, step, &unpinned, &[])
        .names("test-client-view: client-unpinned: appconfig-set-get");
    let mut optional = fixture("files/test-client-view-entra-decided");
    optional["limitations"][0]["required"] = json!(false);
    check(&tree, step, &optional, &[])
        .names("test-client-view: limitation-mismatch: appconfig-entra-read");
    let mut uncited = fixture("files/test-client-view-entra-limited");
    uncited["limitations"][0]["sources"] = json!(["https://example.com/emulator-limits"]);
    check(&tree, step, &uncited, &[])
        .names("test-client-view: limitation-uncited: appconfig-entra-read");
    let mut hidden = fixture("files/test-client-view-entra-decided");
    hidden["limitations"][0]["sources"] = json!([LEARN]);
    check(&tree, step, &hidden, &[]).names("test-client-view: gap-unreported: ");
    let mut moved = fixture(step);
    moved["digest"] = json!(format!("sha256:{}", "e".repeat(64)));
    check(&tree, step, &moved, &[]).names("test-client-view: digest-mismatch: ");
}

/// The official implementation's required set is the selected operations and the credential
/// forms released clients send for them: a scenario that covers a selected operation is
/// required, and a released-client operation outside the scope is reported without a gap.
pub(crate) fn client_view_requires_the_selected_operations() {
    let tree = tree("official-required");
    let step = "test-client-view";
    let mut dodged = fixture("files/test-client-view-entra-limited");
    let scenarios = dodged["scenarios"].as_array_mut().unwrap();
    scenarios.last_mut().unwrap()["required"] = json!(false);
    dodged["limitations"][0]["required"] = json!(false);
    dodged["gap"] = json!(false);
    dodged.as_object_mut().unwrap().remove("block");
    check(&tree, step, &dodged, &[])
        .names("test-client-view: scenario-unrequired: appconfig-entra-read");
    let outside = fixture("files/test-client-view-outside-scope");
    check(&tree, step, &outside, &[]).passes(step);
    let mut required = outside.clone();
    required["limitations"][0]["required"] = json!(true);
    check(&tree, step, &required, &[])
        .names("test-client-view: limitation-mismatch: ConfigurationStores_Create");
    let reported = fixture("files/return-result-outside-scope");
    check(
        &tree,
        "return-result",
        &reported,
        &[("test-client-view", &outside)],
    )
    .passes("return-result");
    let call = "official-integration";
    check_call(&tree, &reported, &fixture("select-scope")).passes(call);
}

/// The returned result reports exactly what the client test established, carries the case of
/// each required scenario that didn't pass as the client test ran it and no other case, and a
/// required behavior the official implementation lacks makes it a gap.
pub(crate) fn returned_result_reports_the_client_view() {
    let tree = tree("official-result");
    let step = "return-result";
    let mut other = fixture(step);
    other["package"]["digest"] = json!(format!("sha256:{}", "e".repeat(64)));
    check(&tree, step, &other, &[]).names("return-result: package-mismatch: ");
    let mut renamed = fixture(step);
    renamed["command_group"] = json!("appconfig");
    check(&tree, step, &renamed, &[]).names("return-result: command-unreported: ");
    let mut clients = fixture(step);
    clients["versions"]["clients"][0]["version"] = json!("1.6.0");
    check(&tree, step, &clients, &[]).names("return-result: version-mismatch: ");
    let mut claimed = fixture(step);
    claimed["outcomes"][2]["outcome"] = json!("failed");
    check(&tree, step, &claimed, &[]).names("return-result: result-mismatch: appconfig-delete");
    let mut counted = fixture(step);
    counted["passed"] = json!(2);
    check(&tree, step, &counted, &[]).names("return-result: count-mismatch: passed must be 3");
    let mut validated = fixture(step);
    validated["outcomes"][0]["azure_validated"] = json!(true);
    check(&tree, step, &validated, &[]).names("return-result: level-unearned: appconfig-set-get");
    let mut closed = fixture(step);
    closed["azure_validated_open"].as_array_mut().unwrap().pop();
    check(&tree, step, &closed, &[]).names("return-result: azure-validation-unreported: ");
    let mut referenced = fixture(step);
    referenced["matrix"][0]["evidence"]["released_client"] = json!({
        "result": "passed",
        "artifact": "runs/app-configuration/azure/appconfig-set-get.json"
    });
    check(&tree, step, &referenced, &[]).names("return-result: level-unearned: appconfig-set-get");
    let mut missing = fixture(step);
    missing["matrix"].as_array_mut().unwrap().pop();
    check(&tree, step, &missing, &[]).names("return-result: matrix-mismatch: appconfig-delete");
    let view = fixture("files/test-client-view-entra-decided");
    let given = [("test-client-view", &view)];
    let mut unreported = fixture("files/return-result-entra");
    unreported["unsupported"] = json!([]);
    check(&tree, step, &unreported, &given)
        .names("return-result: limitation-unreported: appconfig-entra-read");
    let mut uncited = fixture("files/return-result-entra");
    uncited["unsupported"][0]["sources"] = json!(["https://example.com/emulator-limits"]);
    check(&tree, step, &uncited, &given)
        .names("return-result: unsupported-uncited: appconfig-entra-read");
    let mut replaced = fixture("files/return-result-entra");
    replaced["gap"] = json!(false);
    replaced["gaps"] = json!([]);
    check(&tree, step, &replaced, &given).names("return-result: gap-unflagged: ");
    let call = check_call(&tree, &replaced, &fixture("select-scope"));
    call.names("official-integration: gap-unflagged: ");
    let mut dropped = fixture("files/return-result-entra");
    dropped["cases"] = json!([]);
    check(&tree, step, &dropped, &given)
        .names("return-result: case-mismatch: appconfig-entra-read");
    check_call(&tree, &dropped, &fixture("select-scope"))
        .names("official-integration: case-mismatch: appconfig-entra-read");
    let mut rewritten = fixture("files/return-result-entra");
    rewritten["cases"][0]["expected_result"] = json!("The read fails with status 401.");
    check(&tree, step, &rewritten, &given)
        .names("return-result: case-mismatch: appconfig-entra-read");
    let mut passed = fixture("files/return-result-entra");
    let cases = passed["cases"].as_array_mut().unwrap();
    cases.push(view["scenarios"][0]["case"].clone());
    check(&tree, step, &passed, &given).names("return-result: case-mismatch: appconfig-set-get");
}

/// A limitation cites a run that failed. A required scenario that was skipped never ran, so it
/// can't cite itself.
pub(crate) fn skipped_runs_are_no_limitation_evidence() {
    let tree = tree("official-skipped");
    let step = "test-client-view";
    let mut skipped = fixture("files/test-client-view-entra-limited");
    skipped["scenarios"][3]["outcome"] = json!("skipped");
    skipped["limitations"][0]["sources"] = json!(["appconfig-entra-read"]);
    check(&tree, step, &skipped, &[])
        .names("test-client-view: limitation-uncited: appconfig-entra-read");
    let view = fixture("files/test-client-view-entra-decided");
    let mut unrun = view.clone();
    unrun["scenarios"][3]["outcome"] = json!("skipped");
    let mut result = fixture("files/return-result-entra");
    result["unsupported"][0]["sources"] = json!(["appconfig-entra-read"]);
    result["outcomes"][3]["outcome"] = json!("skipped");
    check(
        &tree,
        "return-result",
        &result,
        &[("test-client-view", &unrun)],
    )
    .names("return-result: unsupported-uncited: appconfig-entra-read");
}

/// Each scenario appears once in the client test and in the returned result, so a passing
/// scenario listed twice, with the counts raised to match, fails both checks.
pub(crate) fn scenario_ids_are_unique() {
    let tree = tree("official-unique");
    let step = "test-client-view";
    let mut view = fixture(step);
    let first = view["scenarios"][0].clone();
    view["scenarios"].as_array_mut().unwrap().push(first);
    check(&tree, step, &view, &[]).names("test-client-view: scenario-duplicate: appconfig-set-get");
    let step = "return-result";
    let mut result = fixture(step);
    let first = result["outcomes"][0].clone();
    result["outcomes"].as_array_mut().unwrap().push(first);
    for key in ["required", "passed"] {
        result[key] = json!(result[key].as_u64().unwrap() + 1);
    }
    check(&tree, step, &result, &[("test-client-view", &view)])
        .names("return-result: scenario-duplicate: appconfig-set-get");
    check_call(&tree, &result, &fixture("select-scope"))
        .names("official-integration: scenario-duplicate: appconfig-set-get");
}

/// The call step reads the scope, so a returned result that lists a selected operation as
/// unsupported must flag the gap, while an operation outside the scope doesn't.
pub(crate) fn call_step_flags_an_unserved_scope_operation() {
    let tree = tree("official-unserved");
    let scope = fixture("files/select-scope-control-plane");
    let mut unflagged = fixture("files/return-result-control-plane");
    unflagged["gap"] = json!(false);
    unflagged["gaps"] = json!([]);
    check_call(&tree, &unflagged, &scope)
        .names("official-integration: gap-unflagged: ConfigurationStores_Create");
    let outside = fixture("files/return-result-outside-scope");
    check_call(&tree, &outside, &fixture("select-scope")).passes("official-integration");
}

/// Under the `both` outcome the double serves every required scenario, so a documented
/// limitation of the official implementation holds nothing: package selection and the client
/// test report it without a gap, and the result still reports it as the official side's gap.
/// An uncited limitation and a failure that isn't a limitation stay defects.
pub(crate) fn both_outcome_leaves_limitations_to_the_double() {
    let tree = tree("official-both");
    let both = fixture("files/select-scope-both");
    let step = "test-client-view";
    let view = fixture("files/test-client-view-entra-decided");
    check(&tree, step, &view, &[]).names("test-client-view: gap-unreported: ");
    check(&tree, step, &view, &[("select-scope", &both)]).passes(step);
    let held = fixture("files/test-client-view-entra-limited");
    check(&tree, step, &held, &[("select-scope", &both)])
        .names("test-client-view: gap-unfounded: ");
    let mut uncited = view.clone();
    uncited["limitations"][0]["sources"] = json!(["https://example.com/emulator-limits"]);
    check(&tree, step, &uncited, &[("select-scope", &both)])
        .names("test-client-view: limitation-uncited: appconfig-entra-read");
    let mut broken = view.clone();
    broken["commands"][0]["outcome"] = json!("failed");
    check(&tree, step, &broken, &[("select-scope", &both)])
        .names("test-client-view: command-failed: status");

    let result = fixture("files/return-result-entra");
    let given = [("select-scope", &both), ("test-client-view", &view)];
    check(&tree, "return-result", &result, &given).passes("return-result");
    let mut hidden = result.clone();
    hidden["gap"] = json!(false);
    hidden["gaps"] = json!([]);
    check(&tree, "return-result", &hidden, &given).names("return-result: gap-unflagged: ");

    let mut scope = fixture("files/select-scope-control-plane");
    scope["outcome"] = json!("both");
    let step = "select-package";
    let mut package = fixture("files/select-package-control-plane");
    check(&tree, step, &package, &[("select-scope", &scope)])
        .names("select-package: gap-unfounded: ");
    package["gap"] = json!(false);
    package.as_object_mut().unwrap().remove("block");
    check(&tree, step, &package, &[("select-scope", &scope)]).passes(step);
    package["offline"]["runs"] = json!(false);
    check(&tree, step, &package, &[("select-scope", &scope)])
        .names("select-package: gap-unreported: ");
}

/// Under the `both` outcome an operation select-package marks unsupported holds nothing, so the
/// client test and the returned result still report it: the client test as a cited limitation,
/// and the result in `unsupported`, where the service build's double takes it over. A client
/// test that claims a passing scenario covers the operation, instead of or beside the
/// limitation, and a result that leaves it out of `unsupported`, fail their checks.
pub(crate) fn both_outcome_reports_each_unsupported_package_operation() {
    let tree = tree("official-both-unsupported");
    let item = "ConfigurationStores_Create";
    let mut scope = fixture("files/select-scope-control-plane");
    scope["outcome"] = json!("both");
    let mut package = fixture("files/select-package-control-plane");
    package["gap"] = json!(false);
    package.as_object_mut().unwrap().remove("block");
    check(
        &tree,
        "select-package",
        &package,
        &[("select-scope", &scope)],
    )
    .passes("select-package");

    let step = "test-client-view";
    let view = fixture("files/test-client-view-control-plane");
    let mut claimed = view.clone();
    claimed["limitations"] = json!([]);
    let covers = claimed["scenarios"][0]["covers"].as_array_mut().unwrap();
    covers.push(json!(item));
    let given = [("select-scope", &scope), ("select-package", &package)];
    check(&tree, step, &view, &given).passes(step);
    check(&tree, step, &claimed, &given).names(&format!("{step}: package-unsupported: {item}"));
    let mut both_claims = view.clone();
    let covers = both_claims["scenarios"][0]["covers"]
        .as_array_mut()
        .unwrap();
    covers.push(json!(item));
    let refused = check(&tree, step, &both_claims, &given);
    refused.names(&format!("{step}: limitation-covered: appconfig-set-get: "));
    assert!(refused.stderr.contains(item), "{}", refused.stderr);

    let step = "return-result";
    let listed = fixture("files/return-result-control-plane");
    let given = [
        ("select-scope", &scope),
        ("select-package", &package),
        ("test-client-view", &view),
    ];
    check(&tree, step, &listed, &given).passes(step);
    let mut omitted = listed.clone();
    omitted["unsupported"] = json!([]);
    omitted["gap"] = json!(false);
    omitted["gaps"] = json!([]);
    let given = [
        ("select-scope", &scope),
        ("select-package", &package),
        ("test-client-view", &claimed),
    ];
    check(&tree, step, &omitted, &given).names(&format!("{step}: package-unsupported: {item}"));
}

/// A scenario that passed shows the official implementation serves what it tests. Under the
/// `both` outcome, where a limitation holds nothing, a client test that also lists that scenario
/// as a limitation, or lists an operation the scenario covers as one for any reason, such as a
/// Microsoft Learn page, fails its check.
pub(crate) fn passing_scenario_is_no_limitation() {
    let tree = tree("official-passed-limited");
    let mut scope = fixture("files/select-scope-control-plane");
    scope["outcome"] = json!("both");
    let mut package = fixture("files/select-package-control-plane");
    package["gap"] = json!(false);
    package.as_object_mut().unwrap().remove("block");
    let given = [("select-scope", &scope), ("select-package", &package)];
    let step = "test-client-view";
    let view = fixture("files/test-client-view-control-plane");
    check(&tree, step, &view, &given).passes(step);
    let limitation = |item: &str| {
        json!({
            "item": item,
            "required": true,
            "reason": "The emulator answers this differently from Azure.",
            "sources": [LEARN]
        })
    };
    let mut listed = view.clone();
    let limitations = listed["limitations"].as_array_mut().unwrap();
    limitations.push(limitation("appconfig-list"));
    check(&tree, step, &listed, &given)
        .names(&format!("{step}: limitation-passed: appconfig-list"));
    let mut covered = view;
    let limitations = covered["limitations"].as_array_mut().unwrap();
    limitations.push(limitation("GetKeyValues"));
    let refused = check(&tree, step, &covered, &given);
    refused.names(&format!("{step}: limitation-covered: appconfig-list: "));
    assert!(
        refused.stderr.contains("GetKeyValues"),
        "{}",
        refused.stderr
    );
}

/// A returned result saved under the contract its run started with still passes under that
/// contract. Before contract 22 a result carries no `cases`, so a result whose required scenario
/// didn't pass, saved without them, passes return-result, the service build's call step, and,
/// embedded as `official`, its published result; from contract 22 the same result misses that
/// evidence, and the result with its cases passes.
pub(crate) fn official_results_keep_their_contract() {
    let tree = tree("official-result-contract");
    let step = "return-result";
    let view = fixture("files/test-client-view-entra-decided");
    let given = [("test-client-view", &view)];
    let current = fixture("files/return-result-entra");
    let mut saved = current.clone();
    saved.as_object_mut().unwrap().remove("cases");
    let scope = fixture("select-scope");
    check_at(&tree, "5", step, &saved, &given).passes(step);
    check_call_at(&tree, "12", &saved, &scope).passes("official-integration");
    check_at(&tree, ROUTING, step, &saved, &given).names("return-result: evidence-missing: ");
    check_call_at(&tree, ROUTING, &saved, &scope).names("official-integration: evidence-missing: ");
    check_at(&tree, ROUTING, step, &current, &given).passes(step);

    let step = "publish-results";
    let mut official = crate::support::fixture("integrate-before-double");
    assert!(official["cases"].is_array(), "{official}");
    official.as_object_mut().unwrap().remove("cases");
    let mut published = crate::support::fixture(step);
    published["official"] = official.clone();
    let given = [("integrate-before-double", &official)];
    tree.check_under(Some("14"), step, &published, &given)
        .passes(step);
    tree.check_under(Some(ROUTING), step, &published, &given)
        .names("publish-results: evidence-missing: /official");
}

/// A client test or returned result saved under the contract its run started with still passes
/// under that contract. Before contract 22 a passing scenario may be listed as a limitation or
/// cover one, and an operation select-package marks unsupported needn't be a limitation or in
/// `unsupported`; from contract 22 each of the same outputs fails as
/// [`both_outcome_reports_each_unsupported_package_operation`] and
/// [`passing_scenario_is_no_limitation`] show.
pub(crate) fn official_limitation_rules_keep_their_contract() {
    let tree = tree("official-limitation-contract");
    let item = "ConfigurationStores_Create";
    let mut scope = fixture("files/select-scope-control-plane");
    scope["outcome"] = json!("both");
    let mut package = fixture("files/select-package-control-plane");
    package["gap"] = json!(false);
    package.as_object_mut().unwrap().remove("block");
    let view = fixture("files/test-client-view-control-plane");
    let limitation = |item: &str| {
        json!({
            "item": item,
            "required": true,
            "reason": "The emulator answers this differently from Azure.",
            "sources": [LEARN]
        })
    };
    let mut claimed = view.clone();
    claimed["limitations"] = json!([]);
    let covers = claimed["scenarios"][0]["covers"].as_array_mut().unwrap();
    covers.push(json!(item));
    let mut both_claims = view.clone();
    let covers = both_claims["scenarios"][0]["covers"]
        .as_array_mut()
        .unwrap();
    covers.push(json!(item));
    let mut listed = view.clone();
    let limitations = listed["limitations"].as_array_mut().unwrap();
    limitations.push(limitation("appconfig-list"));
    let mut covered = view;
    let limitations = covered["limitations"].as_array_mut().unwrap();
    limitations.push(limitation("GetKeyValues"));
    let step = "test-client-view";
    let given = [("select-scope", &scope), ("select-package", &package)];
    let rows = [
        (&claimed, format!("package-unsupported: {item}")),
        (
            &both_claims,
            "limitation-covered: appconfig-set-get: ".to_owned(),
        ),
        (&listed, "limitation-passed: appconfig-list".to_owned()),
        (&covered, "limitation-covered: appconfig-list: ".to_owned()),
    ];
    for (saved, defect) in rows {
        check_at(&tree, "5", step, saved, &given).passes(step);
        check_at(&tree, ROUTING, step, saved, &given).names(&format!("{step}: {defect}"));
    }

    let step = "return-result";
    let mut omitted = fixture("files/return-result-control-plane");
    omitted["unsupported"] = json!([]);
    omitted["gap"] = json!(false);
    omitted["gaps"] = json!([]);
    let given = [
        ("select-scope", &scope),
        ("select-package", &package),
        ("test-client-view", &claimed),
    ];
    check_at(&tree, "5", step, &omitted, &given).passes(step);
    check_at(&tree, ROUTING, step, &omitted, &given)
        .names(&format!("{step}: package-unsupported: {item}"));
}

/// The run that retains the client test, which the service build's call step runs inside it.
const RUN: &str = "runs/oi";

/// Where run `oi` keeps the client test's output and the prompt of the attempt that wrote it.
const VIEW_OUTPUT: &str = "runs/oi/steps/integrate-before-double/test-client-view/1";
const VIEW_PROMPT: &str = "runs/oi/dispatch/integrate-before-double/test-client-view/1/prompt.md";

/// The record of run `oi` while the call step's client test attempt is pending.
fn view_pending() -> Value {
    json!({
        "pending": { "step": "integrate-before-double/test-client-view", "prompt": VIEW_PROMPT },
        "results": []
    })
}

/// The record of run `oi` once it keeps the client test's result.
fn view_recorded() -> Value {
    json!({ "results": [{
        "step": "integrate-before-double/test-client-view",
        "output": VIEW_OUTPUT,
        "prompt": VIEW_PROMPT
    }] })
}

/// Checks `view` as the runner does in run `oi`: the attempt's prompt is written when it
/// begins, and `record` cites it.
fn check_view_in_run(tree: &Tree, view: &Value, record: &Value) -> Checked {
    retain(tree, "runs/oi/record/1.json", &record.to_string(), STARTED);
    retain(tree, VIEW_PROMPT, "Test what the client sees", STARTED);
    retain(tree, VIEW_OUTPUT, &view.to_string(), DURING);
    let output = tree.root.join("state").join(VIEW_OUTPUT);
    check_file(tree, ROUTING, "test-client-view", &output, &[])
}

/// The client test fixture citing, for each scenario, a client run output in run `oi`, last
/// modified at `seconds`.
fn client_ran(tree: &Tree, seconds: u64) -> Value {
    let mut view = fixture("test-client-view");
    for scenario in view["scenarios"].as_array_mut().unwrap() {
        let id = scenario["case"]["id"].as_str().unwrap();
        let cited = format!("{RUN}/client-view/{id}.json");
        retain(tree, &cited, "{}", seconds);
        scenario["artifact"] = json!(cited);
    }
    view
}

/// A client test that ran nothing still reports passes, citing client runs it never wrote.
pub(crate) fn client_view_citing_no_run_is_named() {
    let tree = tree("client-hollow");
    check_view_in_run(&tree, &fixture("test-client-view"), &view_pending()).names(
        "test-client-view: client-file-missing: appconfig-set-get: \
         runs/app-configuration/client-view/appconfig-set-get.json",
    );

    // A file another run wrote is not this run's client output.
    let mut borrowed = client_ran(&tree, DURING);
    let other = "runs/other/client-view/appconfig-list.json";
    retain(&tree, other, "{}", DURING);
    borrowed["scenarios"][1]["artifact"] = json!(other);
    check_view_in_run(&tree, &borrowed, &view_pending()).names(&format!(
        "test-client-view: client-file-missing: appconfig-list: {other}"
    ));
}

/// Client outputs written before the attempt began are from an earlier attempt or step, whether
/// the attempt is pending or the runner checks its kept result again.
pub(crate) fn client_view_from_before_the_attempt_is_named() {
    let tree = tree("client-earlier");
    let stale = client_ran(&tree, BEFORE);
    let named = format!(
        "test-client-view: client-file-stale: appconfig-delete: {RUN}/client-view/appconfig-delete.json"
    );
    check_view_in_run(&tree, &stale, &view_pending()).names(&named);
    check_view_in_run(&tree, &stale, &view_recorded()).names(&named);
}

/// Client outputs the attempt wrote pass, both while it is pending and once the run keeps it.
pub(crate) fn client_view_run_in_the_attempt_passes() {
    let tree = tree("client-written");
    let view = client_ran(&tree, DURING);
    check_view_in_run(&tree, &view, &view_pending()).passes("test-client-view");
    check_view_in_run(&tree, &view, &view_recorded()).passes("test-client-view");
}

/// A client run output is in the run's `client-view` folder, where the prompt has the agent write
/// it, so a fresh file the runner wrote, such as the attempt's own prompt or the run's record,
/// isn't one.
pub(crate) fn client_view_citing_runner_files_is_named() {
    let tree = tree("client-runner-files");
    let elsewhere = format!("{RUN}/steps/appconfig-delete.json");
    retain(&tree, &elsewhere, "{}", DURING);
    for cited in [VIEW_PROMPT, "runs/oi/record/1.json", elsewhere.as_str()] {
        let mut view = client_ran(&tree, DURING);
        view["scenarios"][1]["artifact"] = json!(cited);
        check_view_in_run(&tree, &view, &view_pending()).names(&format!(
            "test-client-view: client-file-missing: appconfig-list: {cited}"
        ));
    }
}

/// A pinned image runs only when a command calls one of its controls, so an empty command group
/// for an image integrates nothing: both the integration and the client test that ran none of
/// its commands fail. A package that isn't an image may leave the group empty.
pub(crate) fn image_with_no_command_is_named() {
    let tree = tree("no-commands");
    let mut controls = fixture("expose-controls");
    let commands = controls["commands"].take();
    for command in commands.as_array().unwrap() {
        let omitted = controls["omitted"].as_array_mut().unwrap();
        omitted.push(json!({ "control": command["control"], "reason": "No command calls it." }));
    }
    controls["commands"] = json!([]);
    check(&tree, "expose-controls", &controls, &[]).names("expose-controls: commands-empty: ");
    let mut view = fixture("test-client-view");
    view["commands"] = json!([]);
    let given = [("expose-controls", &controls)];
    check(&tree, "test-client-view", &view, &given).names("test-client-view: commands-empty: ");

    let mut package = fixture("select-package");
    package["package"]["location"] =
        json!("https://example.com/app-configuration-emulator-1.2.0.tar.gz");
    let given = [("select-package", &package)];
    check(&tree, "expose-controls", &controls, &given).passes("expose-controls");
}

/// Only a location that is a container image reference, whose first part names a registry host,
/// needs a command: a path, a drive, a package URL, a Git remote, or a URL doesn't.
pub(crate) fn image_is_a_registry_reference() {
    let tree = tree("image-reference");
    let mut controls = fixture("expose-controls");
    let commands = controls["commands"].take();
    for command in commands.as_array().unwrap() {
        let omitted = controls["omitted"].as_array_mut().unwrap();
        omitted.push(json!({ "control": command["control"], "reason": "No command calls it." }));
    }
    controls["commands"] = json!([]);
    let images = [
        "localhost:5000/x",
        "localhost/x:1.0",
        "registry:5000/x",
        "mcr.microsoft.com/x@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        "mcr.microsoft.com/x:tag",
    ];
    let others = [
        "./x/y",
        "../x",
        "C:/x",
        "pkg:npm/x",
        "git@host:org/repo",
        "https://mcr.microsoft.com/x",
        "x/y",
    ];
    let cases = images
        .map(|location| (location, true))
        .into_iter()
        .chain(others.map(|location| (location, false)));
    for (location, image) in cases {
        let mut package = fixture("select-package");
        package["package"]["location"] = json!(location);
        let given = [("select-package", &package)];
        let checked = check(&tree, "expose-controls", &controls, &given);
        if image {
            checked.names(&format!(
                "expose-controls: commands-empty: select-package pins the image {location}"
            ));
        } else {
            checked.passes("expose-controls");
        }
    }
}
