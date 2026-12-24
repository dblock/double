//! Rules for the build, evaluation, acceptance, and published outputs against the locked scenarios.
use crate::operations::Place;
use crate::pins;
use crate::record::Attempt;
use crate::registry::{self, Registry};
use crate::{
    Defect, defect,
    scope::{items, text},
    sources::{self, normalize},
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    process::{Command, Stdio},
};

/// The scenarios output's entries by case id.
fn by_id(scenarios: Option<&Value>) -> BTreeMap<&str, &Value> {
    scenarios
        .map(|scenarios| items(scenarios, "scenarios"))
        .unwrap_or_default()
        .iter()
        .map(|entry| (text(&entry["case"], "id"), entry))
        .collect()
}

fn locked(entry: &Value) -> bool {
    entry["locked"].as_bool() == Some(true)
}

/// Whether `test` names one test: `<file>::<test name>`, with no spaces, rather than a command.
fn named_test(test: &str) -> bool {
    test.split_once("::")
        .is_some_and(|(file, name)| !file.is_empty() && !name.is_empty())
        && !test.contains(char::is_whitespace)
}

/// The build implements every locked scenario as written and nothing that isn't locked, and
/// every implemented scenario names its own tests under every contract: a test another
/// implemented scenario also cites is evidence for at most one of them. Under the current
/// contract, every scenario left unimplemented also says why and cites a location discovery read.
/// A scenario that names a token validator names a client discovery recorded. A requirement the
/// build lists as `unresolved` names only scenarios the build leaves not implemented. A scenario a
/// question in `needs_evidence` names waits for the answer, so it may stay unimplemented. The
/// package may fail while the build waits only when a question names a scenario that exists and
/// that the build leaves not implemented; a question with no such scenario waits for nothing.
/// With `checked`, the check builds the package itself, so the build's record of whether it
/// passed fails nothing here.
pub(crate) fn build(
    build: &Value,
    scenarios: Option<&Value>,
    discovery: Option<&Value>,
    current: bool,
    checked: bool,
) -> Vec<Defect> {
    let mut defects = Vec::new();
    let Some(scenarios) = scenarios else {
        return defects;
    };
    let cases = by_id(Some(scenarios));
    let review = build["scenario_review"].as_bool() == Some(true);
    let asked = asked(build);
    let reviewed = |id: &str| {
        (review && items(&build["review"], "scenarios").iter().any(|r| r == id))
            || asked
                .iter()
                .any(|question| items(question, "scenarios").iter().any(|s| s == id))
    };
    let read = discovery.filter(|_| current).map(sources::read);
    let clients: Vec<&Value> = discovery
        .map(|discovery| items(discovery, "clients"))
        .unwrap_or_default()
        .iter()
        .map(|client| &client["client"])
        .collect();
    let mut seen = BTreeSet::new();
    let mut citing: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for entry in items(build, "scenarios") {
        let id = text(entry, "id");
        seen.insert(id);
        let Some(case) = cases.get(id) else {
            defects.push(defect("unknown-scenario", id));
            continue;
        };
        if entry["expected_result"] != case["case"]["expected_result"] {
            defects.push(defect(
                "changed-expectation",
                format!("{id}: the build copies the locked expected result unchanged"),
            ));
        }
        let implemented = text(entry, "status") == "implemented";
        if current && !implemented && text(entry, "reason").trim().is_empty() {
            defects.push(defect("reason-missing", id));
        }
        if let Some(read) = &read
            && !implemented
            && !items(entry, "sources")
                .iter()
                .filter_map(Value::as_str)
                .any(|source| read.contains(&normalize(source)))
        {
            defects.push(defect(
                "untraced-source",
                format!("{id}: none of its sources is a location discovery read"),
            ));
        }
        let validator = &entry["validator"];
        if validator.is_object() && !clients.contains(&validator) {
            defects.push(defect(
                "validator-unpinned",
                format!(
                    "{id}: {} {} {}",
                    text(validator, "language"),
                    text(validator, "package"),
                    text(validator, "version")
                ),
            ));
        }
        if implemented {
            for test in items(entry, "tests").iter().filter_map(Value::as_str) {
                if !named_test(test) {
                    defects.push(defect("test-unnamed", format!("{id}: {test}")));
                }
                citing.entry(test).or_default().insert(id);
            }
        }
        if locked(case) && !implemented && !reviewed(id) {
            defects.push(defect("locked-not-implemented", id));
        }
        if !locked(case) && implemented {
            defects.push(defect("unlocked-implemented", id));
        }
        if implemented && items(entry, "tests").is_empty() {
            defects.push(defect("untested", id));
        }
    }
    for id in cases.keys().filter(|id| !seen.contains(*id)) {
        defects.push(defect("scenario-missing", *id));
    }
    defects.extend(unresolved(build, &cases));
    for (test, ids) in citing.iter().filter(|(_, ids)| ids.len() > 1) {
        let ids: Vec<&str> = ids.iter().copied().collect();
        defects.push(defect(
            "implemented-shared-test",
            format!("{test}: {}", ids.join(", ")),
        ));
    }
    defects.extend(package(build, review, &asked, &cases, checked));
    defects
}

/// The questions the build sends back to scope and discovery.
fn asked(build: &Value) -> Vec<&Value> {
    ["select-scope", "discover-behavior"]
        .iter()
        .flat_map(|step| items(&build["needs_evidence"], step))
        .collect()
}

/// Whether a question in `asked` names a scenario that exists and that the build leaves not
/// implemented, so the package may fail while it waits for the answer.
fn waiting(build: &Value, asked: &[&Value], cases: &BTreeMap<&str, &Value>) -> bool {
    let open = |id: &str| {
        items(build, "scenarios")
            .iter()
            .any(|entry| text(entry, "id") == id && text(entry, "status") != "implemented")
    };
    asked
        .iter()
        .flat_map(|question| items(question, "scenarios"))
        .filter_map(Value::as_str)
        .any(|id| cases.contains_key(id) && open(id))
}

/// Whether the build's package may fail: during a review, or while a question waits for a
/// scenario, as [`build`] describes. Without the scenarios the check doesn't judge the package.
pub(crate) fn package_may_fail(build: &Value, scenarios: Option<&Value>) -> bool {
    let Some(scenarios) = scenarios else {
        return true;
    };
    build["scenario_review"].as_bool() == Some(true)
        || waiting(build, &asked(build), &by_id(Some(scenarios)))
}

/// A defect for each scenario a question names that doesn't exist, and, unless the check builds
/// the package itself, `package-failed` when the build records a failed package outside a review
/// and no question names a scenario that exists and that the build leaves not implemented.
fn package(
    build: &Value,
    review: bool,
    asked: &[&Value],
    cases: &BTreeMap<&str, &Value>,
    checked: bool,
) -> Vec<Defect> {
    let mut defects: Vec<Defect> = asked
        .iter()
        .flat_map(|question| items(question, "scenarios"))
        .filter_map(Value::as_str)
        .filter(|id| !cases.contains_key(id))
        .map(|id| defect("unknown-scenario", id))
        .collect();
    if !checked
        && text(&build["package"], "result") != "passed"
        && !review
        && !waiting(build, asked, cases)
    {
        defects.push(defect("package-failed", text(&build["package"], "command")));
    }
    defects
}

/// A requirement the build lists as `unresolved` names only scenarios that exist and that the
/// build leaves not implemented.
fn unresolved(build: &Value, cases: &BTreeMap<&str, &Value>) -> Vec<Defect> {
    let implemented: BTreeSet<&str> = items(build, "scenarios")
        .iter()
        .filter(|entry| text(entry, "status") == "implemented")
        .map(|entry| text(entry, "id"))
        .collect();
    let mut defects = Vec::new();
    for item in items(build, "unresolved") {
        for id in items(item, "scenarios").iter().filter_map(Value::as_str) {
            if implemented.contains(id) {
                defects.push(defect(
                    "unresolved-implemented",
                    format!("{}: {id}", text(item, "requirement")),
                ));
            } else if !cases.contains_key(id) {
                defects.push(defect("unknown-scenario", id));
            }
        }
    }
    defects
}

/// From this contract, an evaluation names the record its own package run left.
pub(crate) const PACKAGE_RECORD_FROM: u8 = 26;

/// The files the evaluation cites are ones its attempt wrote: each scenario's `artifact` and,
/// from [`PACKAGE_RECORD_FROM`], `package.record`. An output no run retains has no attempt to
/// hold them to.
fn cited(evaluation: &Value, attempt: &Attempt, contract: u8) -> Vec<Defect> {
    let mut defects = Vec::new();
    for entry in items(evaluation, "scenarios") {
        let path = text(entry, "artifact");
        let detail = format!("{}: {path}", text(entry, "id"));
        match attempt.wrote(path) {
            None => defects.push(defect("evaluation-file-missing", detail)),
            Some(false) => defects.push(defect("evaluation-file-stale", detail)),
            Some(true) => {}
        }
    }
    match evaluation["package"]["record"].as_str() {
        Some(path) => match attempt.wrote(path) {
            None => defects.push(defect("package-record-missing", path)),
            Some(false) => defects.push(defect("package-record-stale", path)),
            Some(true) => {}
        },
        None if contract >= PACKAGE_RECORD_FROM => defects.push(defect(
            "package-record-missing",
            "package.record names no file",
        )),
        None => {}
    }
    defects
}

/// The evaluation passed every locked scenario it ran and every locked required scenario with
/// fresh values, and cites files its `attempt` wrote. The suite excludes an open scenario, so a
/// result for one isn't a failure. Without the scenarios to say which are locked, every result
/// counts.
pub(crate) fn evaluate(
    evaluation: &Value,
    scenarios: Option<&Value>,
    attempt: Option<&Attempt>,
    contract: u8,
) -> Vec<Defect> {
    let mut defects = attempt.map_or_else(Vec::new, |attempt| cited(evaluation, attempt, contract));
    if text(&evaluation["package"], "result") != "passed" {
        defects.push(defect(
            "package-failed",
            text(&evaluation["package"], "command"),
        ));
    }
    let cases = by_id(scenarios);
    let judged = |id: &str| scenarios.is_none() || cases.get(id).is_none_or(|case| locked(case));
    let results = items(evaluation, "scenarios");
    for entry in results {
        let id = text(entry, "id");
        if scenarios.is_some() && !cases.contains_key(id) {
            defects.push(defect("unknown-scenario", id));
        }
        if judged(id) && text(entry, "result") != "passed" {
            defects.push(defect(
                "scenario-failed",
                format!("{id}: {}", text(entry, "result")),
            ));
        }
    }
    for (id, case) in &cases {
        let needed = locked(case) && case["required"].as_bool() == Some(true);
        if needed && !results.iter().any(|entry| text(entry, "id") == *id) {
            defects.push(defect("scenario-unevaluated", *id));
        }
    }
    if let Some(scenarios) = scenarios {
        for generated in items(evaluation, "generated") {
            let value = text(generated, "value");
            if !value.is_empty() && seen(scenarios, value) {
                defects.push(defect("generated-value-seen", value));
            }
        }
    }
    defects
}

/// Whether a string or number field of `document` holds the generated `value`: the field equals
/// it, or holds it as a whole token, with no letter or digit on either side. So a value copied
/// into a message is seen, and `18` inside the identifier `0B18` isn't.
///
/// The rule misses a copy that touches a letter or digit: `18ms`, `vault7f3` after the percent
/// escape in `%3Dvault7f3`, or a value ending in punctuation that the text extends, such as
/// `https://x.test/` in `https://x.test/secrets`.
fn seen(document: &Value, value: &str) -> bool {
    let holds = |field: &str| {
        field.char_indices().any(|(start, _)| {
            field[start..].strip_prefix(value).is_some_and(|after| {
                !field[..start].ends_with(char::is_alphanumeric)
                    && !after.starts_with(char::is_alphanumeric)
            })
        })
    };
    match document {
        Value::String(field) => holds(field),
        Value::Number(field) => holds(&field.to_string()),
        Value::Array(entries) => entries.iter().any(|entry| seen(entry, value)),
        Value::Object(fields) => fields.values().any(|field| seen(field, value)),
        Value::Null | Value::Bool(_) => false,
    }
}

/// An image digest without its `sha256:` prefix.
fn digest(image: &str) -> &str {
    image.strip_prefix("sha256:").unwrap_or(image)
}

/// The acceptance report accepted the image the evaluation built, under a suite that requires
/// every locked required scenario and traces each one to that scenario as locked.
pub(crate) fn accept(
    report: &Value,
    evaluation: Option<&Value>,
    scenarios: Option<&Value>,
) -> Vec<Defect> {
    let mut defects = Vec::new();
    let count = |key: &str| report[key].as_u64().unwrap_or_default();
    let clean = ["failed", "skipped", "errors", "missing"]
        .iter()
        .all(|key| count(key) == 0);
    if report["accepted"].as_bool() != Some(true) || count("passed") != count("required") || !clean
    {
        let reasons: Vec<&str> = items(report, "reasons")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        defects.push(defect(
            "not-accepted",
            format!(
                "{} of {} required scenarios passed; {}",
                count("passed"),
                count("required"),
                if reasons.is_empty() {
                    "no reason given".to_owned()
                } else {
                    reasons.join("; ")
                }
            ),
        ));
    }
    if let Some(evaluation) = evaluation {
        let built = text(&evaluation["package"], "image");
        let product = text(report, "product");
        if digest(built) != digest(product) {
            defects.push(defect(
                "image-mismatch",
                format!("acceptance ran {product}, but the evaluation built {built}"),
            ));
        }
    }
    let required: Vec<&str> = items(report, "scenarios")
        .iter()
        .filter(|entry| entry.get("excluded").is_none())
        .map(|entry| text(entry, "id"))
        .collect();
    for (id, entry) in by_id(scenarios) {
        if !locked(entry) || entry["required"].as_bool() != Some(true) {
            continue;
        }
        if !required.contains(&id) {
            defects.push(defect(
                "suite-incomplete",
                format!("{id}: the acceptance suite doesn't require this locked scenario"),
            ));
        }
        trace(report, id, &entry["case"], &mut defects);
    }
    defects
}

/// The report traces `id` to the locked scenario's source, client release, API version, and
/// expected result. A scenario that passed must be traced.
fn trace(report: &Value, id: &str, case: &Value, defects: &mut Vec<Defect>) {
    let Some(traced) = report["trace"].get(id) else {
        let passed = items(report, "scenarios")
            .iter()
            .any(|entry| text(entry, "id") == id && text(entry, "outcome") == "passed");
        if passed {
            defects.push(defect(
                "untraced",
                format!("{id}: the report passes this scenario but doesn't trace it"),
            ));
        }
        return;
    };
    for field in ["source", "client", "api_version", "expected_result"] {
        if traced[field] != case[field] {
            defects.push(defect(
                "trace-mismatch",
                format!("{id}: {field} differs from the locked scenario"),
            ));
        }
    }
}

/// The published counts and gap flag agree with the acceptance report.
fn publish_counts(result: &Value, acceptance: &Value, defects: &mut Vec<Defect>) {
    for key in ["passed", "required"] {
        if result[key] != acceptance[key] {
            defects.push(defect(
                "count-mismatch",
                format!(
                    "{key}: published {}, acceptance {}",
                    result[key], acceptance[key]
                ),
            ));
        }
    }
    if acceptance["accepted"].as_bool() != Some(true) && result["gap"].as_bool() != Some(true) {
        defects.push(defect(
            "gap-unflagged",
            "acceptance didn't accept, so gap must be true",
        ));
    }
}

/// Every scenario is reported or excluded, and the open Azure validations are listed exactly.
fn publish_coverage(
    result: &Value,
    cases: &BTreeMap<&str, &Value>,
    reported: &BTreeSet<&str>,
    defects: &mut Vec<Defect>,
) {
    let excluded: BTreeSet<&str> = items(result, "excluded")
        .iter()
        .map(|e| text(e, "id"))
        .collect();
    for id in cases
        .keys()
        .filter(|id| !reported.contains(*id) && !excluded.contains(*id))
    {
        defects.push(defect("scenario-unreported", *id));
    }
    let open: BTreeSet<&str> = cases
        .iter()
        .filter(|(_, case)| case["azure_validated"].as_bool() != Some(true))
        .map(|(id, _)| *id)
        .collect();
    let listed: BTreeSet<&str> = items(result, "azure_validated_open")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for (ids, correction) in [
        (open.difference(&listed), "missing from"),
        (listed.difference(&open), "remove from"),
    ] {
        let ids = ids.map(|id| format!("{id:?}")).collect::<Vec<_>>();
        if !ids.is_empty() {
            defects.push(defect(
                "azure-validation-unreported",
                format!("{correction} azure_validated_open: {}", ids.join(", ")),
            ));
        }
    }
}

/// The published result reports what acceptance and the scenarios show, and no more.
pub(crate) fn publish(
    result: &Value,
    scenarios: Option<&Value>,
    acceptance: Option<&Value>,
) -> Vec<Defect> {
    let mut defects = Vec::new();
    if let Some(acceptance) = acceptance {
        publish_counts(result, acceptance, &mut defects);
    }
    let accepted: BTreeMap<&str, &str> = acceptance
        .map(|acceptance| items(acceptance, "scenarios"))
        .unwrap_or_default()
        .iter()
        .map(|entry| (text(entry, "id"), text(entry, "outcome")))
        .collect();
    let cases = by_id(scenarios);
    let mut reported = BTreeSet::new();
    for outcome in items(result, "outcomes") {
        let id = text(outcome, "id");
        reported.insert(id);
        if let Some(found) = accepted.get(id)
            && text(outcome, "outcome") != *found
        {
            defects.push(defect(
                "outcome-mismatch",
                format!(
                    "{id}: published {}, acceptance {found}",
                    text(outcome, "outcome")
                ),
            ));
        }
        let validated = outcome["azure_validated"].as_bool() == Some(true);
        let level = text(outcome, "level");
        if level == "released-client passed" && text(outcome, "outcome") != "passed" {
            defects.push(defect(
                "unearned-level",
                format!("{id}: {level} needs a passed outcome"),
            ));
        }
        let Some(case) = cases.get(id) else {
            if scenarios.is_some() {
                defects.push(defect("unknown-scenario", id));
            }
            continue;
        };
        if outcome["required"] != case["required"] {
            defects.push(defect(
                "outcome-mismatch",
                format!("{id}: required differs from the scenario"),
            ));
        }
        let earned = case["azure_validated"].as_bool() == Some(true);
        if validated && !earned {
            defects.push(defect("azure-validation-promoted", id));
        } else if earned && !validated {
            defects.push(defect("azure-validation-misreported", id));
        }
        if level == "reference-compared" && !earned {
            defects.push(defect(
                "unearned-level",
                format!("{id}: {level} needs Azure validation"),
            ));
        }
    }
    if scenarios.is_some() {
        publish_coverage(result, &cases, &reported, &mut defects);
    }
    defects
}

/// Whether `id` is a full commit ID, so it reaches Git as a revision and never as an option.
pub(crate) fn commit_id(id: &str) -> bool {
    id.len() == 40 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("cannot run git: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        return Err(if stderr.is_empty() {
            format!("git exited with {}", output.status)
        } else {
            stderr.to_owned()
        });
    }
    Ok(output.stdout)
}

/// From contract 10, `scenarios-unlisted` when the build's only defects come from an empty
/// `scenarios` list: its commit is the `HEAD` of the repository that holds `workflow` and its
/// package passed, so the work stands and only the list that describes it is missing. The check
/// then exits 3, and the runner asks the build once for the list instead of counting a failed
/// attempt. With `own_build`, the check built the package itself, and a failure is among `defects`,
/// so the build's record of the package doesn't count. When the check doesn't build the package,
/// the build's record says whether it passed.
pub(crate) fn unlisted(
    build: &Value,
    workflow: &Path,
    defects: &[Defect],
    own_build: bool,
) -> Option<Defect> {
    let empty = build["scenarios"].as_array().is_some_and(Vec::is_empty);
    let missing = defects.iter().any(|found| found.code == "scenario-missing");
    let only = defects.iter().all(|found| {
        found.code == "scenario-missing"
            || (found.code == "schema-invalid" && found.detail.starts_with("/scenarios: "))
    });
    let commit = text(build, "commit");
    if !(empty && missing && only)
        || (!own_build && text(&build["package"], "result") != "passed")
        || !commit_id(commit)
    {
        return None;
    }
    let root = &crate::workflow::root(workflow);
    let head = git(root, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]).ok()?;
    (String::from_utf8_lossy(&head).trim() == commit).then(|| {
        defect(
            "scenarios-unlisted",
            format!(
                "the result lists no scenarios for commit {commit}, whose package passed; return \
                 the result for that commit with each scenario's status"
            ),
        )
    })
}

/// The files the build's commit changed since the commit it started from, in the repository
/// at `root`. Renames count as a removal and an addition, so both paths are checked.
pub(crate) fn changed(root: &Path, base: &str, commit: &str) -> Result<Vec<String>, String> {
    diffed(root, base, commit, &[])
}

/// The files of [`changed`] that `commit` adds or changes, without the ones it deletes.
pub(crate) fn kept(root: &Path, base: &str, commit: &str) -> Result<Vec<String>, String> {
    diffed(root, base, commit, &["--diff-filter=d"])
}

fn diffed(root: &Path, base: &str, commit: &str, filter: &[&str]) -> Result<Vec<String>, String> {
    let range = format!("{base}...{commit}");
    let mut args = vec![
        "-c",
        "core.quotepath=off",
        "diff",
        "--name-only",
        "--no-renames",
    ];
    args.extend_from_slice(filter);
    args.extend([range.as_str(), "--"]);
    let output = git(root, &args)?;
    Ok(String::from_utf8_lossy(&output)
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

/// Reads a file's text at `commit`. Only a successful tree lookup with no entry means the
/// path is absent; failure to read an existing blob is an error.
pub(crate) fn text_at(root: &Path, commit: &str, path: &str) -> Result<Option<String>, String> {
    let listing = git(
        root,
        &[
            "ls-tree",
            "--full-tree",
            "--object-only",
            commit,
            "--",
            path,
        ],
    )
    .map_err(|error| format!("{path} at {commit}: cannot look up the file: {error}"))?;
    if listing.is_empty() {
        return Ok(None);
    }
    let object = str::from_utf8(&listing)
        .map_err(|error| format!("{path} at {commit}: invalid Git tree listing: {error}"))?;
    let blob = git(root, &["cat-file", "blob", object.trim()])
        .map_err(|error| format!("{path} at {commit}: cannot read the file: {error}"))?;
    String::from_utf8(blob)
        .map(Some)
        .map_err(|error| format!("{path} at {commit}: invalid UTF-8: {error}"))
}

/// Reads a manifest from the starting commit.
pub(crate) fn manifest_at(
    root: &Path,
    base: &str,
    path: &str,
) -> Result<Option<toml::Table>, String> {
    text_at(root, base, path)?
        .map(|text| {
            text.parse()
                .map_err(|error| format!("{path} at {base}: invalid TOML: {error}"))
        })
        .transpose()
}

/// Whether the starting commit contains this package and the executable links it directly.
pub(crate) fn declared_crate(root: &Path, base: &str, directory: &str) -> Result<bool, String> {
    const EXECUTABLE: &str = "crates/azure-double/Cargo.toml";
    let manifest = manifest_at(root, base, &format!("crates/{directory}/Cargo.toml"))?;
    let Some(package) = manifest
        .as_ref()
        .and_then(|manifest| manifest.get("package"))
        .and_then(|package| package.get("name"))
        .and_then(toml::Value::as_str)
    else {
        return Ok(false);
    };
    let executable = manifest_at(root, base, EXECUTABLE)?;
    let Some(dependencies) = executable
        .as_ref()
        .and_then(|manifest| manifest.get("dependencies"))
        .and_then(toml::Value::as_table)
    else {
        return Ok(false);
    };
    let expected = format!("../{directory}");
    let mut declared = false;
    for (name, dependency) in dependencies {
        let actual = dependency
            .get("package")
            .and_then(toml::Value::as_str)
            .unwrap_or(name);
        if actual != package
            || dependency.get("path").and_then(toml::Value::as_str) != Some(expected.as_str())
        {
            continue;
        }
        match dependency.get("optional") {
            None | Some(toml::Value::Boolean(false)) => declared = true,
            Some(toml::Value::Boolean(true)) => {}
            Some(_) => {
                return Err(format!(
                    "{EXECUTABLE} at {base}: dependency `{name}` has non-boolean `optional`"
                ));
            }
        }
    }
    Ok(declared)
}

/// A defect for each change to the registry or the operations snapshot beyond the service's
/// own `spec` pin and snapshot entry.
fn pin_changes(
    root: &Path,
    base: &str,
    commit: &str,
    short: &str,
    files: &[String],
) -> Vec<Defect> {
    let mut defects = Vec::new();
    for path in [pins::REGISTRY, pins::SNAPSHOT] {
        if !files.iter().any(|file| file == path) {
            continue;
        }
        let texts =
            text_at(root, base, path).and_then(|before| Ok((before, text_at(root, commit, path)?)));
        let detail = match texts {
            Err(error) => Some(error),
            Ok((before, after)) if path == pins::REGISTRY => pins::registry_change(
                short,
                before.as_deref().unwrap_or_default(),
                after.as_deref().unwrap_or_default(),
            ),
            Ok((before, after)) => {
                pins::snapshot_change(short, before.as_deref(), after.as_deref())
            }
        };
        defects.extend(detail.map(|detail| defect("pin-not-owned", detail)));
    }
    defects
}

/// The build changes only the files of the service the scenarios describe, its registered
/// and declared crate, and the `shared` files every service build may change. With `package`,
/// the check also builds the package and runs its tests at the build commit, in `place`.
pub(crate) fn owned(
    build: &Value,
    scenarios: Option<&Value>,
    registry: &Registry,
    root: &Path,
    shared: &[String],
    place: Option<Place>,
    package: bool,
) -> Vec<Defect> {
    let base = text(build, "base");
    let commit = text(build, "commit");
    // The schema reports a missing or malformed commit ID; Git is never given one.
    if !commit_id(base) || !commit_id(commit) {
        return Vec::new();
    }
    let Some(scenarios) = scenarios else {
        return vec![defect(
            "service-unknown",
            "pass the write-and-validate-scenarios output as an input",
        )];
    };
    let service = text(scenarios, "service");
    let Some(short) = registry.serving(service) else {
        return vec![defect("service-unregistered", service)];
    };
    let files = match changed(root, base, commit) {
        Ok(files) => files,
        Err(error) => return vec![defect("diff-failed", format!("{base}...{commit}: {error}"))],
    };
    let mut defects = pin_changes(root, base, commit, short, &files);
    let occupied = registry.paths(short);
    let provider = registry.provider_crate(short).and_then(|directory| {
        let pattern = format!("crates/{directory}/**");
        if !files.iter().any(|file| registry::matches(&pattern, file)) {
            return None;
        }
        match declared_crate(root, base, directory) {
            Ok(true) => Some(pattern),
            Ok(false) => None,
            Err(error) => {
                defects.push(defect("provider-manifest", error));
                // The manifest defect already explains why this crate cannot pass.
                Some(pattern)
            }
        }
    });
    defects.extend(
        files
            .into_iter()
            .filter(|file| {
                !matches!(file.as_str(), pins::REGISTRY | pins::SNAPSHOT)
                    && !occupied
                        .iter()
                        .chain(provider.iter())
                        .chain(shared)
                        .any(|pattern| registry::matches(pattern, file))
            })
            .map(|file| defect("path-not-owned", file)),
    );
    if let Some(place) = place {
        defects.extend(tasks(root, commit, short, place, package));
    }
    defects
}

/// The defects of the tasks the check runs at the build commit, in `place`: the findings of
/// `cargo xtask coverage --check` when the service has a `spec` pin there, and, with `package`,
/// whether the package builds and passes its tests. The tasks run in the working directory, or
/// the build image's clone of its `HEAD`, so that directory must be at the build commit.
fn tasks(root: &Path, commit: &str, short: &str, place: Place, package: bool) -> Vec<Defect> {
    let mut defects = Vec::new();
    let coverage = match text_at(root, commit, pins::REGISTRY) {
        Ok(registry) => registry
            .as_deref()
            .is_some_and(|registry| pins::pinned(short, registry)),
        Err(error) => {
            defects.push(defect("operations-check", error));
            false
        }
    };
    let failed = |defects: &mut Vec<Defect>, error: &dyn Fn(&str) -> String| {
        for (code, runs, task) in [
            (
                "operations-check",
                coverage,
                "`cargo xtask coverage --check` can't check the build",
            ),
            (
                "package-failed",
                package,
                "the check can't build the package",
            ),
        ] {
            if runs {
                defects.push(defect(code, error(task)));
            }
        }
    };
    if !coverage && !package {
        return defects;
    }
    match git(root, &["rev-parse", "HEAD"]) {
        Ok(head) if String::from_utf8_lossy(&head).trim() == commit => {
            defects.extend(crate::operations::build(root, place, coverage, package));
        }
        Ok(head) => failed(&mut defects, &|task| {
            format!(
                "the working directory is at {}, not at the build commit {commit}, so {task}",
                String::from_utf8_lossy(&head).trim()
            )
        }),
        Err(error) => failed(&mut defects, &|_| error.clone()),
    }
    defects
}
