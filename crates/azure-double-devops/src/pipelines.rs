//! Pipelines a test registers with the management command `devops pipeline create`, the runs a
//! client queues for them, and the tags on those runs' builds. A pipeline has no YAML and runs
//! nothing. See docs/services/azure-devops/pipelines.md.

mod runs;
mod tags;

use std::collections::BTreeMap;

use azure_double_ambient::ServiceClock;
use azure_double_provider::http::{Method, StatusCode};
use azure_double_provider::{
    Call, Field, Host, Kind, Manage, ManagementError, Operation, Output, Record, Reply, Response,
    Route,
};
use serde_json::{Map, Value, json};

use crate::projects::Projects;
use crate::protocol::{area_locations, error, json_response, organization_url};
use crate::shared::Shared;

/// The routes the released client's `PipelinesApi` and `BuildApi` tag methods call.
pub(crate) fn routes() -> Vec<Route> {
    [
        (
            "devops.pipelines.locations",
            Method::OPTIONS,
            "/{organization}/_apis/pipelines",
        ),
        (
            "devops.pipelines.list",
            Method::GET,
            "/{organization}/{projectId}/_apis/pipelines",
        ),
        (
            "devops.pipelines.get",
            Method::GET,
            "/{organization}/{projectId}/_apis/pipelines/{pipelineId}",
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
    .chain(runs::routes())
    .chain(tags::routes())
    .collect()
}

#[derive(Debug)]
pub(crate) struct Pipelines {
    store: Shared<Database>,
    clock: ServiceClock,
}

#[derive(Clone, Debug, Default)]
struct Database {
    organizations: BTreeMap<String, Organization>,
}

/// Pipeline and run IDs count up from 1 in each organization. A run's ID is also its build's ID.
#[derive(Clone, Debug, Default)]
struct Organization {
    pipelines: BTreeMap<u64, Pipeline>,
    runs: BTreeMap<u64, runs::Run>,
}

#[derive(Clone, Debug)]
struct Pipeline {
    project: String,
    name: String,
}

/// The local URLs of one project's pipelines.
struct Urls {
    project: String,
}

impl Urls {
    fn new(organization_url: &str, project: &str) -> Self {
        Self {
            project: format!("{organization_url}{project}/"),
        }
    }

    fn pipeline(&self, id: u64) -> String {
        format!("{}_apis/pipelines/{id}", self.project)
    }

    fn pipeline_json(&self, id: u64, pipeline: &Pipeline) -> Value {
        let url = self.pipeline(id);
        json!({
            "id": id,
            "name": pipeline.name,
            "folder": "\\",
            "revision": 1,
            "url": url,
            "_links": {
                "self": { "href": url },
                "web": { "href": format!("{}_build/definition?definitionId={id}", self.project) },
            },
        })
    }
}

impl Pipelines {
    pub(crate) fn new(clock: ServiceClock) -> Self {
        Self {
            store: Shared::new(Database::default()),
            clock,
        }
    }

    /// Views `organization`, which is empty until a test registers a pipeline in it.
    fn read<T>(&self, organization: &str, view: impl FnOnce(&Organization) -> T) -> T {
        let db = self.store.read();
        let empty = Organization::default();
        view(db.organizations.get(organization).unwrap_or(&empty))
    }

    /// Answers a call to one of [`routes`].
    pub(crate) fn handle(&self, call: &Call<'_>) -> Response {
        let organization = call.param("organization").expect("every route captures it");
        match call.route {
            "devops.pipelines.locations" => area_locations(
                "pipelines",
                &[
                    (
                        "28e1305e-2afe-47bf-abaf-cbb0e6a91988",
                        "pipelines",
                        "{project}/_apis/{resource}/{pipelineId}",
                        1,
                    ),
                    runs::LOCATION,
                ],
            ),
            "devops.pipelines.list" => self.list_pipelines(call, organization),
            "devops.pipelines.runs.create" => self.run_pipeline(call, organization),
            "devops.pipelines.runs.list" | "devops.pipelines.runs.get" => {
                self.read_runs(call, organization)
            }
            "devops.pipelines.buildLocations" => tags::locations(),
            "devops.pipelines.tags.list" => self.list_tags(call, organization),
            "devops.pipelines.tags.add" => self.add_tag(call, organization),
            _ => self.with_pipeline(call, organization, |_, id, pipeline, urls| {
                json_response(StatusCode::OK, &urls.pipeline_json(id, pipeline))
            }),
        }
    }

    fn list_pipelines(&self, call: &Call<'_>, organization: &str) -> Response {
        let project = call.param("projectId").expect("the route captures it");
        let urls = Urls::new(&organization_url(call), project);
        let mut values: Vec<_> = self.read(organization, |org| {
            org.pipelines
                .iter()
                .filter(|(_, pipeline)| pipeline.project == project)
                .map(|(id, pipeline)| urls.pipeline_json(*id, pipeline))
                .collect()
        });
        values.sort_by(|left, right| left["name"].as_str().cmp(&right["name"].as_str()));
        json_response(
            StatusCode::OK,
            &json!({ "count": values.len(), "value": values }),
        )
    }

    /// Views the pipeline the route names in the route's project, or returns `404`.
    fn with_pipeline(
        &self,
        call: &Call<'_>,
        organization: &str,
        view: impl FnOnce(&Organization, u64, &Pipeline, &Urls) -> Response,
    ) -> Response {
        let project = call.param("projectId").expect("the route captures it");
        let urls = Urls::new(&organization_url(call), project);
        let pipeline_id = number(call, "pipelineId");
        self.read(organization, |org| {
            match pipeline_id
                .and_then(|id| org.pipelines.get(&id).map(|pipeline| (id, pipeline)))
                .filter(|(_, pipeline)| pipeline.project == project)
            {
                Some((id, pipeline)) => view(org, id, pipeline, &urls),
                None => pipeline_missing(),
            }
        })
    }

    pub(crate) fn manage(
        &self,
        projects: &Projects,
        call: &Manage<'_>,
    ) -> Option<Result<Reply, ManagementError>> {
        let organization = call.text("organization").unwrap_or_default();
        let project = call.text("projectId").unwrap_or_default();
        Some(match call.operation {
            "devops.pipeline.create" => self.create(projects, call, organization, project),
            "devops.pipeline.run.complete" => self.complete(call, organization, project),
            _ => return None,
        })
    }

    fn create(
        &self,
        projects: &Projects,
        call: &Manage<'_>,
        organization: &str,
        project: &str,
    ) -> Result<Reply, ManagementError> {
        let name = call.text("name").unwrap_or_default().trim().to_owned();
        if name.is_empty() {
            return Err(ManagementError::invalid_input("Give the pipeline a name."));
        }
        if projects.metadata(organization, project).is_none() {
            return Err(ManagementError::not_found(format!(
                "No project with ID {project} exists in {organization}. Create it through the Projects REST API first."
            )));
        }
        let id = self.store.try_update(|db| {
            let org = db
                .organizations
                .entry(organization.to_owned())
                .or_default();
            if org
                .pipelines
                .values()
                .any(|pipeline| pipeline.project == project && pipeline.name == name)
            {
                return Err(ManagementError::new(
                    StatusCode::CONFLICT,
                    "PipelineExists",
                    format!("Project {project} already has a pipeline named '{name}'. Choose another name."),
                ));
            }
            let id = org.pipelines.keys().next_back().map_or(1, |last| last + 1);
            org.pipelines.insert(
                id,
                Pipeline {
                    project: project.to_owned(),
                    name: name.clone(),
                },
            );
            Ok(id)
        })?;
        let mut fields = Map::new();
        fields.insert("id".into(), json!(id));
        fields.insert("name".into(), json!(name));
        fields.insert("projectId".into(), json!(project));
        Ok(Reply::Item(Record {
            fields,
            version: None,
        }))
    }
}

/// A numeric path segment, or `None` when it isn't one.
fn number(call: &Call<'_>, name: &str) -> Option<u64> {
    call.param(name).and_then(|text| text.parse().ok())
}

fn pipeline_missing() -> Response {
    error(
        StatusCode::NOT_FOUND,
        "PipelineNotFoundException",
        "No pipeline with this ID exists in this project.",
    )
}

const ORGANIZATION: Field = Field {
    name: "organization",
    kind: Kind::Text,
    required: true,
    summary: "The local Azure DevOps organization.",
};

const PROJECT: Field = Field {
    name: "projectId",
    kind: Kind::Text,
    required: true,
    summary: "The ID of a project created through the Projects REST API.",
};

/// A required management field.
const fn field(name: &'static str, kind: Kind, summary: &'static str) -> Field {
    Field {
        name,
        kind,
        required: true,
        summary,
    }
}

const CREATE_INPUT: &[Field] = &[
    ORGANIZATION,
    PROJECT,
    field(
        "name",
        Kind::Text,
        "The pipeline's name, unique in its project.",
    ),
];

const CREATE_OUTPUT: &[Field] = &[
    field("id", Kind::Integer, "The pipeline ID."),
    field("name", Kind::Text, "The pipeline's name."),
    field("projectId", Kind::Text, "The project the pipeline is in."),
];

pub(crate) fn operations() -> Vec<Operation> {
    vec![
        Operation {
            id: "devops.pipeline.create",
            noun: "devops pipeline",
            verb: "create",
            summary: "Register a pipeline, with no YAML, whose runs a client queues through the Pipelines REST API.",
            method: Method::POST,
            path: "/devops/pipelines/{organization}/{projectId}",
            input: CREATE_INPUT,
            output: Output::Item(CREATE_OUTPUT),
        },
        runs::operation(),
    ]
}
