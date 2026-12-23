//! The runs a client queues for a registered pipeline. A run stays `inProgress` until the
//! management command `devops pipeline run complete` sets its result.

use std::collections::{BTreeMap, BTreeSet};

use azure_double_ambient::ServiceClock;
use azure_double_provider::http::{Method, StatusCode};
use azure_double_provider::{
    Call, Field, Host, Kind, Manage, ManagementError, Operation, Output, Record, Reply, Response,
    Route,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use time::OffsetDateTime;

use super::{ORGANIZATION, PROJECT, Pipeline, Pipelines, Urls, field, number, pipeline_missing};
use crate::protocol::{error, input, json_response, organization_url, service_time, unsupported};

/// The results `devops pipeline run complete` accepts, as the `RunResult` enumeration names them.
const RESULTS: [&str; 3] = ["succeeded", "failed", "canceled"];

/// The location of Runs - Run Pipeline, Runs - List and Runs - Get.
pub(super) const LOCATION: (&str, &str, &str, u32) = (
    "7859261e-d2e9-4a68-b820-a5d84cc5bb3d",
    "runs",
    "{project}/_apis/pipelines/{pipelineId}/{resource}/{runId}",
    1,
);

pub(super) fn routes() -> impl Iterator<Item = Route> {
    [
        (
            "devops.pipelines.runs.create",
            Method::POST,
            "/{organization}/{projectId}/_apis/pipelines/{pipelineId}/runs",
        ),
        (
            "devops.pipelines.runs.list",
            Method::GET,
            "/{organization}/{projectId}/_apis/pipelines/{pipelineId}/runs",
        ),
        (
            "devops.pipelines.runs.get",
            Method::GET,
            "/{organization}/{projectId}/_apis/pipelines/{pipelineId}/runs/{runId}",
        ),
    ]
    .into_iter()
    .map(|(id, method, path)| Route {
        id,
        method,
        path,
        operation: None,
        host: Host::DevOps,
    })
}

#[derive(Clone, Debug)]
pub(super) struct Run {
    pub(super) project: String,
    pipeline: u64,
    name: String,
    created: String,
    finished: Option<String>,
    result: Option<String>,
    repository: Option<Value>,
    variables: Option<Value>,
    template_parameters: Option<Value>,
    pub(super) tags: BTreeSet<String>,
}

/// The body of Runs - Run Pipeline. Any field this type doesn't list returns `501`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RunInput {
    #[serde(default)]
    resources: Option<ResourcesInput>,
    #[serde(default)]
    variables: Option<BTreeMap<String, VariableInput>>,
    #[serde(default)]
    template_parameters: Option<BTreeMap<String, String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResourcesInput {
    #[serde(default)]
    repositories: BTreeMap<String, RepositoryInput>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RepositoryInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    ref_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    /// Accepted and ignored, never echoed. No published schema defines `versionType`, so
    /// accepting `commit`, and only `commit`, is a local choice.
    #[serde(default, rename = "versionType", skip_serializing)]
    _version_type: Option<VersionType>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum VersionType {
    Commit,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct VariableInput {
    value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_secret: Option<bool>,
}

impl Urls {
    fn run_json(&self, id: u64, run: &Run, pipeline: &Pipeline) -> Value {
        let url = format!("{}/runs/{id}", self.pipeline(run.pipeline));
        let mut body = json!({
            "id": id,
            "name": run.name,
            "state": if run.result.is_some() { "completed" } else { "inProgress" },
            "createdDate": run.created,
            "url": url,
            "pipeline": {
                "id": run.pipeline,
                "name": pipeline.name,
                "folder": "\\",
                "revision": 1,
                "url": self.pipeline(run.pipeline),
            },
            "_links": {
                "self": { "href": url },
                "web": { "href": format!("{}_build/results?buildId={id}", self.project) },
                "pipeline": { "href": self.pipeline(run.pipeline) },
            },
        });
        let fields = body.as_object_mut().expect("a run is an object");
        for (name, value) in [
            ("result", run.result.clone().map(Value::from)),
            ("finishedDate", run.finished.clone().map(Value::from)),
            ("variables", run.variables.clone()),
            ("templateParameters", run.template_parameters.clone()),
            (
                "resources",
                run.repository
                    .clone()
                    .map(|repository| json!({ "repositories": { "self": repository } })),
            ),
        ] {
            if let Some(value) = value {
                fields.insert(name.to_owned(), value);
            }
        }
        body
    }
}

/// The `self` repository a run checks out, or the `501` for any other repository resource.
fn repository(resources: Option<ResourcesInput>) -> Result<Option<Value>, Response> {
    let Some(resources) = resources else {
        return Ok(None);
    };
    let mut repositories = resources.repositories.into_iter();
    match (repositories.next(), repositories.next()) {
        (None, _) => Ok(None),
        (Some((name, repository)), None) if name == "self" => Ok(Some(json!(repository))),
        _ => Err(unsupported(
            "A run accepts only the 'self' repository resource in this experimental scenario.",
        )),
    }
}

impl Pipelines {
    /// Answers Runs - List and Runs - Get.
    pub(super) fn read_runs(&self, call: &Call<'_>, organization: &str) -> Response {
        let run_id = number(call, "runId");
        self.with_pipeline(call, organization, |org, id, pipeline, urls| {
            if call.route == "devops.pipelines.runs.list" {
                let values: Vec<_> = org
                    .runs
                    .iter()
                    .rev()
                    .filter(|(_, run)| run.pipeline == id)
                    .map(|(run_id, run)| urls.run_json(*run_id, run, pipeline))
                    .collect();
                return json_response(
                    StatusCode::OK,
                    &json!({ "count": values.len(), "value": values }),
                );
            }
            run_id
                .and_then(|run_id| org.runs.get(&run_id).map(|run| (run_id, run)))
                .filter(|(_, run)| run.pipeline == id)
                .map_or_else(run_missing, |(run_id, run)| {
                    json_response(StatusCode::OK, &urls.run_json(run_id, run, pipeline))
                })
        })
    }

    pub(super) fn run_pipeline(&self, call: &Call<'_>, organization: &str) -> Response {
        let project = call.param("projectId").expect("the route captures it");
        let urls = Urls::new(&organization_url(call), project);
        let request: RunInput = match input(call) {
            Ok(request) => request,
            Err(response) => return response,
        };
        let repository = match repository(request.resources) {
            Ok(repository) => repository,
            Err(response) => return response,
        };
        let variables = request.variables.filter(|variables| !variables.is_empty());
        if variables
            .iter()
            .flatten()
            .any(|(_, variable)| variable.is_secret == Some(true))
        {
            return unsupported("Secret run variables are outside this experimental scenario.");
        }
        let Ok((created, _)) = service_time(&self.clock) else {
            return clock_invalid();
        };
        let day = day(&self.clock);
        let Some(pipeline_id) = number(call, "pipelineId") else {
            return pipeline_missing();
        };
        let template_parameters = request
            .template_parameters
            .filter(|parameters| !parameters.is_empty())
            .map(|parameters| json!(parameters));
        let variables = variables.map(|variables| json!(variables));
        self.store
            .try_update(|db| {
                let org = db.organizations.entry(organization.to_owned()).or_default();
                let pipeline = org
                    .pipelines
                    .get(&pipeline_id)
                    .filter(|pipeline| pipeline.project == project)
                    .cloned()
                    .ok_or_else(pipeline_missing)?;
                let same_day = org
                    .runs
                    .values()
                    .filter(|run| run.pipeline == pipeline_id && run.name.starts_with(&day))
                    .count();
                let id = org.runs.keys().next_back().map_or(1, |last| last + 1);
                let run = Run {
                    project: project.to_owned(),
                    pipeline: pipeline_id,
                    name: format!("{day}.{}", same_day + 1),
                    created: created.clone(),
                    finished: None,
                    result: None,
                    repository: repository.clone(),
                    variables: variables.clone(),
                    template_parameters: template_parameters.clone(),
                    tags: BTreeSet::new(),
                };
                let body = urls.run_json(id, &run, &pipeline);
                org.runs.insert(id, run);
                Ok::<_, Response>(json_response(StatusCode::OK, &body))
            })
            .unwrap_or_else(|response| response)
    }

    pub(super) fn complete(
        &self,
        call: &Manage<'_>,
        organization: &str,
        project: &str,
    ) -> Result<Reply, ManagementError> {
        let result = call.text("result").unwrap_or_default().to_owned();
        if !RESULTS.contains(&result.as_str()) {
            return Err(ManagementError::invalid_input(
                "The result is succeeded, failed or canceled.",
            ));
        }
        let parse = |name: &str| call.text(name).and_then(|text| text.parse::<u64>().ok());
        let (pipeline, run) = parse("pipelineId").zip(parse("runId")).ok_or_else(|| {
            ManagementError::invalid_input("The pipeline and run IDs are numbers.")
        })?;
        let (finished, _) = service_time(&self.clock).map_err(|_invalid| {
            ManagementError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "InvalidServiceTime",
                "The service clock cannot be formatted as RFC3339.",
            )
        })?;
        let completed = self.store.try_update(|db| {
            let stored = db
                .organizations
                .get_mut(organization)
                .and_then(|org| org.runs.get_mut(&run))
                .filter(|stored| stored.project == project && stored.pipeline == pipeline)
                .ok_or_else(|| {
                    ManagementError::not_found(format!(
                        "Pipeline {pipeline} in project {project} of {organization} has no run {run}."
                    ))
                })?;
            if let Some(previous) = &stored.result {
                return Err(ManagementError::new(
                    StatusCode::CONFLICT,
                    "RunCompleted",
                    format!("Run {run} already completed with the result {previous}."),
                ));
            }
            stored.result = Some(result.clone());
            stored.finished = Some(finished.clone());
            Ok(stored.clone())
        })?;
        let mut fields = Map::new();
        fields.insert("id".into(), json!(run));
        fields.insert("name".into(), json!(completed.name));
        fields.insert("pipelineId".into(), json!(pipeline));
        fields.insert("state".into(), json!("completed"));
        fields.insert("result".into(), json!(completed.result));
        fields.insert("createdDate".into(), json!(completed.created));
        fields.insert("finishedDate".into(), json!(completed.finished));
        Ok(Reply::Item(Record {
            fields,
            version: None,
        }))
    }
}

/// The service clock's date as `yyyyMMdd`, the date part of the default run number format.
fn day(clock: &ServiceClock) -> String {
    let now = OffsetDateTime::from(clock.now());
    format!(
        "{:04}{:02}{:02}",
        now.year(),
        u8::from(now.month()),
        now.day()
    )
}

fn clock_invalid() -> Response {
    error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "InvalidServiceTime",
        "The service clock cannot be formatted as RFC3339.",
    )
}

fn run_missing() -> Response {
    error(
        StatusCode::NOT_FOUND,
        "PipelineRunNotFoundException",
        "This pipeline has no run with this ID.",
    )
}

const COMPLETE_INPUT: &[Field] = &[
    ORGANIZATION,
    PROJECT,
    field(
        "pipelineId",
        Kind::Text,
        "The pipeline ID 'devops pipeline create' returned.",
    ),
    field(
        "runId",
        Kind::Text,
        "The run ID Runs - Run Pipeline returned.",
    ),
    field("result", Kind::Text, "succeeded, failed or canceled."),
];

const COMPLETE_OUTPUT: &[Field] = &[
    field(
        "id",
        Kind::Integer,
        "The run ID, which is also its build ID.",
    ),
    field("name", Kind::Text, "The run number."),
    field("pipelineId", Kind::Integer, "The pipeline ID."),
    field("state", Kind::Text, "completed."),
    field("result", Kind::Text, "The result the run completed with."),
    field(
        "createdDate",
        Kind::Text,
        "When the run was queued, on the service clock.",
    ),
    field(
        "finishedDate",
        Kind::Text,
        "When the run completed, on the service clock.",
    ),
];

pub(super) fn operation() -> Operation {
    Operation {
        id: "devops.pipeline.run.complete",
        noun: "devops pipeline run",
        verb: "complete",
        summary: "Complete a queued pipeline run with the result a test chooses.",
        method: Method::POST,
        path: "/devops/pipelines/{organization}/{projectId}/{pipelineId}/runs/{runId}/complete",
        input: COMPLETE_INPUT,
        output: Output::Item(COMPLETE_OUTPUT),
    }
}
