//! The `devops pipeline` commands: a test registers a pipeline, a client queues runs through the
//! Pipelines REST API, and the test completes each run with the result it chooses.

use serde_json::{Value, json};

use crate::devops_agents::{Organization, PAT};

/// Creates the project `Merge` through the Projects REST API and returns its ID.
pub(crate) fn project(organization: &Organization) -> String {
    let body = json!({
        "name": "Merge",
        "capabilities": {
            "versioncontrol": {"sourceControlType": "Git"},
            "processTemplate": {"templateTypeId": "6b724908-ef14-45cf-84f8-768b5384da45"},
        },
    });
    let queued = organization.call(
        "POST",
        "_apis/projects?api-version=7.1",
        PAT,
        body.to_string().as_bytes(),
    );
    assert_eq!(queued.status, 202, "{}", queued.text());
    let operation = queued.json()["id"]
        .as_str()
        .expect("an operation ID")
        .to_owned();
    organization.json(
        "GET",
        &format!("_apis/operations/{operation}?api-version=7.1"),
        PAT,
        &Value::Null,
    );
    let projects = organization.json("GET", "_apis/projects?api-version=7.1", PAT, &Value::Null);
    projects["value"][0]["id"]
        .as_str()
        .expect("a project ID")
        .to_owned()
}

pub(crate) fn refused(organization: &Organization, args: &[&str], message: &str) {
    let output = organization.instance.run(args);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_ne!(output.status.code(), Some(0), "{args:?} succeeded");
    assert!(stderr.contains(message), "{args:?}: {stderr}");
}

/// The command that registers the pipeline `Validate` in `project`.
fn create_args(project: &str) -> [&str; 9] {
    [
        "devops",
        "pipeline",
        "create",
        "--organization",
        "contoso",
        "--name",
        "Validate",
        "--project-id",
        project,
    ]
}

/// Registers the pipeline `Validate` in `project` and checks the command's output.
pub(crate) fn create(organization: &Organization, project: &str) {
    let created = organization.instance.run_json(&create_args(project));
    assert_eq!(
        created,
        json!({"id": 1, "name": "Validate", "projectId": project})
    );
}

#[test]
fn a_registered_pipeline_is_readable_and_its_name_unique() {
    let organization = Organization::start();
    let project = project(&organization);
    create(&organization, &project);
    let read = organization.json(
        "GET",
        &format!("{project}/_apis/pipelines/1?api-version=7.1"),
        PAT,
        &Value::Null,
    );
    assert_eq!(read["name"], "Validate");
    refused(
        &organization,
        &create_args(&project),
        "already has a pipeline named 'Validate'",
    );
    refused(
        &organization,
        &create_args("missing"),
        "No project with ID missing",
    );
}

#[test]
fn pipeline_runs_complete_with_the_result_a_test_chooses() {
    let organization = Organization::start();
    let project = project(&organization);
    create(&organization, &project);
    let runs = format!("{project}/_apis/pipelines/1/runs?api-version=7.1");
    let run = organization.json("POST", &runs, PAT, &json!({}));
    assert_eq!(run["state"], "inProgress");

    organization
        .instance
        .run_json(&["time", "set", "--instant", "2030-01-02T03:14:05Z"]);
    let complete = |run: &'static str, result: &'static str| {
        vec![
            "devops",
            "pipeline",
            "run",
            "complete",
            "--organization",
            "contoso",
            "--project-id",
            &project,
            "--pipeline-id",
            "1",
            "--run-id",
            run,
            "--result",
            result,
        ]
    };
    let completed = organization.instance.run_json(&complete("1", "succeeded"));
    assert_eq!(
        completed,
        json!({
            "id": 1, "name": "20300102.1", "pipelineId": 1, "state": "completed",
            "result": "succeeded", "createdDate": "2030-01-02T03:04:05Z",
            "finishedDate": "2030-01-02T03:14:05Z",
        })
    );
    let read = organization.json(
        "GET",
        &format!("{project}/_apis/pipelines/1/runs/1?api-version=7.1"),
        PAT,
        &Value::Null,
    );
    assert_eq!(read["result"], "succeeded");
    assert_eq!(read["finishedDate"], "2030-01-02T03:14:05Z");

    refused(&organization, &complete("1", "failed"), "already completed");
    refused(
        &organization,
        &complete("1", "skipped"),
        "succeeded, failed or canceled",
    );
    refused(&organization, &complete("2", "failed"), "has no run 2");
    refused(&organization, &complete("one", "failed"), "are numbers");
}
