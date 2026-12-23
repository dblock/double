//! The `devops scenario import` command, which only creates fixtures: importing the same document
//! again changes nothing, and a changed one at the same IDs is refused without a version to send.

use std::path::Path;

use serde_json::{Value, json};

use crate::devops_agents::Organization;
use crate::devops_pipelines::project;

#[test]
fn a_scenario_imports_again_unchanged_and_refuses_a_change() {
    let organization = Organization::start();
    let project = project(&organization);
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "devops-scenario-{}-{}.json",
        std::process::id(),
        organization.instance.port("portal")
    ));
    let sample = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/clients/azure-devops/review-scenario.json");
    let mut scenario: Value = serde_json::from_str(
        &std::fs::read_to_string(sample).expect("the sample scenario is readable"),
    )
    .expect("the sample scenario is JSON");
    let scenario_path = path.to_str().expect("a UTF-8 path");
    let import = [
        "devops",
        "scenario",
        "import",
        "--organization",
        "contoso",
        "--project-id",
        &project,
        "--scenario",
        scenario_path,
    ];
    std::fs::write(&path, scenario.to_string()).expect("the scenario is written");
    let imported = organization.instance.run_json(&import);
    assert_eq!(imported["pullRequestId"], json!(42), "{imported}");
    assert_eq!(organization.instance.run_json(&import), imported);

    scenario["pullRequest"]["title"] = json!("Rewrite the release checklist");
    std::fs::write(&path, scenario.to_string()).expect("the scenario is written");
    let output = organization.instance.run(&import);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_ne!(output.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.starts_with("FixtureAlreadyExists: ")
            && stderr.contains("already holds a different local PR fixture"),
        "{stderr}"
    );
    assert!(!stderr.contains("if-match"), "{stderr}");

    let output = organization
        .instance
        .run(&[&import[..], &["--if-match", "1"]].concat());
    assert_ne!(output.status.code(), Some(0), "--if-match was accepted");
    let shown = organization.instance.run_json(&[
        "devops",
        "scenario",
        "show",
        "--organization",
        "contoso",
        "--project-id",
        &project,
        "--repository-id",
        "20000000-0000-4000-8000-000000000001",
        "--pull-request-id",
        "42",
    ]);
    assert_eq!(
        shown["scenario"]["pullRequest"]["title"], "Improve the release checklist",
        "{shown}"
    );
    std::fs::remove_file(&path).expect("the scenario is removed");
}
