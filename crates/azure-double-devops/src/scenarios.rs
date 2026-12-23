//! Local PR state, explicit fixture imports and reviewer/thread operations.

use std::collections::BTreeSet;

use azure_double_ambient::ServiceClock;
use azure_double_guid::Guid;
use azure_double_provider::http::{Method, StatusCode};
use azure_double_provider::{
    Call, Field, Host, Kind, Manage, ManagementError, Operation, Output, Record, Reply, Response,
};
use azure_double_state::{Precondition, PutRefused, Store, Version};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;

use crate::commits::Stamp;
use crate::evidence::{self, Evidence, Identity};
use crate::git::{Git, Repository as GitRepository, repository_url};
use crate::policies::Policies;
use crate::projects::Projects;
use crate::protocol::{
    date, decoded_query, error, identifier, json_response, organization_url, paging, refuse_links,
    resource_areas, service_time, unsupported,
};
use crate::pull_requests::{self, CompletionOptions, MergeCommit, reviewer_index};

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
    summary: "An existing project's ID.",
};
const REPOSITORY: Field = Field {
    name: "repositoryId",
    kind: Kind::Text,
    required: true,
    summary: "The imported repository's ID.",
};
const PULL_REQUEST: Field = Field {
    name: "pullRequestId",
    kind: Kind::Integer,
    required: true,
    summary: "The imported pull request's number.",
};

/// The code of the error for a changed fixture imported at the IDs of an existing one.
const EXISTS: &str = "FixtureAlreadyExists";

pub(crate) fn operation() -> Operation {
    Operation {
        id: "devops.scenario.import",
        noun: "devops scenario",
        verb: "import",
        summary: "Create a local repository and pull-request fixture in an existing project, not a Git history or real Azure resource.",
        method: Method::POST,
        path: "/devops/scenarios/{organization}/{projectId}",
        input: &[
            ORGANIZATION,
            PROJECT,
            Field {
                name: "scenario",
                kind: Kind::Document,
                required: true,
                summary: "A JSON fixture with actor, repository and pullRequest; see docs/services/azure-devops/fixtures.md.",
            },
        ],
        output: Output::Item(&[PROJECT, REPOSITORY, PULL_REQUEST]),
    }
}

pub(crate) fn show_operation() -> Operation {
    Operation {
        id: "devops.scenario.show",
        noun: "devops scenario",
        verb: "show",
        summary: "Read the current local PR fixture in the format scenario import accepts.",
        method: Method::GET,
        path: "/devops/scenarios/{organization}/{projectId}/{repositoryId}/{pullRequestId}",
        input: &[
            ORGANIZATION,
            PROJECT,
            REPOSITORY,
            Field {
                kind: Kind::Text,
                ..PULL_REQUEST
            },
        ],
        output: Output::Item(&[Field {
            name: "scenario",
            kind: Kind::Document,
            required: true,
            summary: "The actor, repository and current pull request, ready to import.",
        }]),
    }
}

#[derive(Debug)]
pub(crate) struct Scenarios {
    store: Store<Scenario>,
    clock: ServiceClock,
}

/// The other stores a pull request write reads or changes: the repositories created through the
/// API, which a completion merges, and the policy configurations that apply to the pull request.
#[derive(Clone, Copy)]
pub(crate) struct Services<'a> {
    pub(crate) git: &'a Git,
    pub(crate) policies: &'a Policies,
}

#[derive(Clone, Debug)]
struct Scenario {
    organization: String,
    project: Value,
    actor: Value,
    pull_request: Value,
    /// The imported fixture's evidence, or, for a pull request created through the API, the
    /// statuses posted to it, if any.
    evidence: Option<Evidence>,
    /// The iterations of a pull request created through the API, one for its creation and one for
    /// each later source head. An imported fixture's iterations are in its evidence.
    iterations: Vec<Value>,
    /// The IDs of the statuses posted without an `iterationId` since the latest iteration, which
    /// a Status policy that resets on source updates still counts.
    unbound_statuses: Vec<u64>,
    /// Whether a fixture created the pull request, rather than the API.
    imported: bool,
    threads: Vec<Value>,
    notifications: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Input {
    actor: Identity,
    repository: Repository,
    pull_request: PullRequest,
    #[serde(default)]
    iterations: Vec<evidence::Iteration>,
    #[serde(default)]
    statuses: Vec<evidence::Status>,
    #[serde(default)]
    policy_evaluations: Vec<evidence::Evaluation>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Repository {
    id: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PullRequest {
    #[serde(rename = "pullRequestId")]
    id: u32,
    title: String,
    status: String,
    source_ref_name: String,
    target_ref_name: String,
    reviewers: Vec<Reviewer>,
    #[serde(default)]
    is_draft: bool,
    #[serde(default)]
    labels: Vec<Label>,
    last_merge_source_commit: Option<MergeCommit>,
    last_merge_target_commit: Option<MergeCommit>,
    auto_complete_set_by: Option<Identity>,
    completion_options: Option<CompletionOptions>,
}

/// `WebApiTagDefinition` in the published Git specification, with the fields a fixture names.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Label {
    name: String,
    #[serde(default = "active")]
    active: bool,
}

const fn active() -> bool {
    true
}

/// The optional pull request fields a fixture seeds, in the fixture's own spelling, which is
/// also the spelling the reads return.
const DETAILS: &[&str] = &[
    "isDraft",
    "labels",
    "lastMergeSourceCommit",
    "lastMergeTargetCommit",
    "autoCompleteSetBy",
    "completionOptions",
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Reviewer {
    id: String,
    display_name: String,
    unique_name: Option<String>,
    vote: i16,
    #[serde(default)]
    is_flagged: bool,
    #[serde(default)]
    is_container: bool,
    #[serde(default)]
    is_required: bool,
}

impl Scenarios {
    pub(crate) fn new(clock: ServiceClock) -> Self {
        Self {
            store: Store::new(),
            clock,
        }
    }

    pub(crate) fn import(
        &self,
        projects: &Projects,
        git: &Git,
        call: &Manage<'_>,
    ) -> Result<Reply, ManagementError> {
        if call.if_match.is_some() {
            return Err(ManagementError::invalid_input(
                "Scenario import only creates fixtures. Leave out --if-match and use a new repository or pull request ID.",
            ));
        }
        let organization = call.text("organization").unwrap_or_default();
        if !identifier(organization) {
            return Err(ManagementError::invalid_input(
                "The local organization must be one URL-safe segment of letters, digits, hyphens or underscores.",
            ));
        }
        let project_id = call.text("projectId").unwrap_or_default();
        let project = projects.metadata(organization, project_id).ok_or_else(|| {
            ManagementError::not_found(
                "Create the project with the Core REST API before importing its local PR fixture.",
            )
        })?;
        if call.origins.get(Host::DevOps).is_none() {
            return Err(ManagementError::invalid_input(
                "Start Azure Double with --devops-port before importing a fixture.",
            ));
        }
        let input: Input =
            serde_json::from_value(call.input["scenario"].clone()).map_err(|why| {
                ManagementError::invalid_input(format!("Invalid local PR fixture: {why}"))
            })?;
        check_input(&input)?;
        let evidence = Evidence::new(
            &input.iterations,
            &input.statuses,
            &input.policy_evaluations,
            (project_id, input.pull_request.id),
        )?;
        let repository_id = &input.repository.id;
        let pr = &input.pull_request;
        let key = key(organization, project_id, repository_id, &pr.id.to_string());
        let actor = json!({
            "id": input.actor.id, "displayName": input.actor.display_name,
            "uniqueName": input.actor.unique_name,
        });
        let pull_request = pull_request_value(&input, &project, &actor);
        let scenario = Scenario {
            organization: organization.to_owned(),
            project: project.clone(),
            actor: actor.clone(),
            pull_request,
            evidence: Some(evidence),
            iterations: Vec::new(),
            unbound_statuses: Vec::new(),
            imported: true,
            threads: Vec::new(),
            notifications: Vec::new(),
        };
        let version = match self.unchanged(&key, &scenario) {
            Some(version) => version,
            None => self.add(git, &key, scenario)?,
        };
        Ok(Reply::Item(Record {
            fields: json!({ "projectId": project_id, "repositoryId": repository_id, "pullRequestId": pr.id })
                .as_object().expect("a record is an object").clone(),
            version: Some(version.get()),
        }))
    }

    /// The version of the fixture at `key` when it holds the same actor, pull request, and
    /// evidence as `scenario`, so importing `scenario` again changes nothing.
    fn unchanged(&self, key: &str, scenario: &Scenario) -> Option<Version> {
        self.store
            .get(key)
            .filter(|item| {
                item.value.actor == scenario.actor
                    && item.value.pull_request == scenario.pull_request
                    && item.value.evidence == scenario.evidence
            })
            .map(|item| item.version)
    }

    /// Stores a new fixture, unless another repository of its organization holds its pull request
    /// ID, or its repository's name or ID names another repository of its project, compared
    /// without ASCII case, as Azure DevOps keeps one repository per name. When an identical
    /// fixture is stored at `key` first, as by a concurrent import, it returns that one's version.
    fn add(&self, git: &Git, key: &str, scenario: Scenario) -> Result<Version, ManagementError> {
        let imported = scenario.clone();
        let organization = scenario.organization.clone();
        let id = scenario.pull_request["pullRequestId"].clone();
        let repository = scenario.pull_request["repository"].clone();
        let (repository_id, name) = (
            repository["id"].as_str().expect("repository ID"),
            repository["name"].as_str().expect("repository name"),
        );
        let project = scenario.project["id"]
            .as_str()
            .expect("project ID")
            .to_owned();
        let renamed = |other: &Value| {
            (other["id"] == repository["id"])
                != other["name"]
                    .as_str()
                    .is_some_and(|other| other.eq_ignore_ascii_case(name))
        };
        if git.conflicts((&organization, &project), repository_id, name) {
            return Err(renamed_error());
        }
        self.store
            .put_checked(key, scenario, Precondition::Absent, |current| {
                let held = || {
                    current
                        .iter()
                        .filter(|(_key, item)| item.value.organization == organization)
                };
                if held().any(|(_key, item)| {
                    item.value.project["id"] == project.as_str()
                        && renamed(&item.value.pull_request["repository"])
                }) {
                    Err(Refusal::Repository)
                } else if held().any(|(_key, item)| {
                    item.value.pull_request["repository"]["id"] != repository["id"]
                        && item.value.pull_request["pullRequestId"] == id
                }) {
                    Err(Refusal::PullRequestId)
                } else {
                    Ok(())
                }
            })
            .or_else(|refused| match refused {
                PutRefused::Check(Refusal::PullRequestId) => Err(ManagementError::invalid_input(format!(
                    "Another repository of this organization holds pull request ID {id}. Use an ID that no other repository holds."
                ))),
                PutRefused::Check(Refusal::Repository) => Err(renamed_error()),
                PutRefused::Precondition(_failed) => self.unchanged(key, &imported).ok_or_else(|| ManagementError::new(
                    StatusCode::CONFLICT,
                    EXISTS,
                    format!(
                        "Repository {repository_id} already holds a different local PR fixture with pull request ID {id}, so the import changed nothing. Scenario import only creates fixtures: import the changed fixture with a new repository or pull request ID."
                    ),
                )),
            })
    }

    pub(crate) fn show(&self, call: &Manage<'_>) -> Result<Reply, ManagementError> {
        let key = key(
            call.text("organization").unwrap_or_default(),
            call.text("projectId").unwrap_or_default(),
            call.text("repositoryId").unwrap_or_default(),
            call.text("pullRequestId").unwrap_or_default(),
        );
        let current = self.store.get(&key).ok_or_else(|| {
            ManagementError::not_found("No local PR fixture exists at these IDs.")
        })?;
        let pr = &current.value.pull_request;
        let mut scenario = json!({
            "actor": current.value.actor,
            "repository": { "id": pr["repository"]["id"], "name": pr["repository"]["name"] },
            "pullRequest": {
                "pullRequestId": pr["pullRequestId"], "title": pr["title"], "status": pr["status"],
                "sourceRefName": pr["sourceRefName"], "targetRefName": pr["targetRefName"],
                "reviewers": pr["reviewers"],
            },
        });
        for field in DETAILS {
            if let Some(value) = pr.get(field) {
                scenario["pullRequest"][field] = value.clone();
            }
        }
        if let Some(Value::Object(evidence)) =
            current.value.evidence.as_ref().and_then(Evidence::export)
        {
            scenario
                .as_object_mut()
                .expect("a fixture is an object")
                .extend(evidence);
        }
        Ok(Reply::Item(Record {
            fields: json!({ "scenario": scenario })
                .as_object()
                .expect("a record is an object")
                .clone(),
            version: Some(current.version.get()),
        }))
    }

    pub(crate) fn context(&self, call: &Call<'_>) -> Option<Value> {
        let current = self.store.get(&call_key(call))?;
        Some(json!({
            "project": current.value.project, "actor": current.value.actor,
            "pullRequest": current.value.pull_request, "threads": current.value.threads,
            "notifications": current.value.notifications,
            "organization": call.param("organization"), "baseUrl": organization_url(call),
            "resourceAreas": resource_areas(call),
        }))
    }

    pub(crate) fn create(&self, repository: &GitRepository, call: &Call<'_>) -> Response {
        let value = match pull_requests::create(repository, &self.clock, call) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let created = value["creationDate"].as_str().expect("a creation date");
        let first = pull_requests::iteration(repository, &value, 1, created)
            .expect("a new pull request's source branch exists");
        loop {
            let snapshot = self.store.snapshot();
            let maximum = snapshot
                .iter()
                .filter(|(_key, item)| in_scope(&item.value, call))
                .filter_map(|(_key, item)| item.value.pull_request["pullRequestId"].as_u64())
                .max()
                .unwrap_or(0);
            let Some(number) = maximum
                .checked_add(1)
                .filter(|number| u32::try_from(*number).is_ok())
            else {
                return unsupported("The local PR number range is exhausted.");
            };
            let mut pull_request = value.clone();
            pull_request["pullRequestId"] = json!(number);
            pull_request["url"] = json!(format!(
                "{}/pullRequests/{number}",
                repository.metadata["url"].as_str().expect("repository URL")
            ));
            let scenario = Scenario {
                organization: call.param("organization").expect("organization").to_owned(),
                project: repository.metadata["project"].clone(),
                actor: pull_request["createdBy"].clone(),
                pull_request: pull_request.clone(),
                evidence: None,
                iterations: vec![first.clone()],
                unbound_statuses: Vec::new(),
                imported: false,
                threads: Vec::new(),
                notifications: Vec::new(),
            };
            let key = key(
                &scenario.organization,
                call.param("projectId").expect("project"),
                call.param("repositoryId").expect("repository"),
                &number.to_string(),
            );
            let result = self
                .store
                .put_checked(&key, scenario, Precondition::Absent, |current| {
                    if current.iter().any(|(_key, item)| {
                        in_scope(&item.value, call)
                            && item.value.pull_request["status"] == "active"
                            && item.value.pull_request["sourceRefName"] == value["sourceRefName"]
                            && item.value.pull_request["targetRefName"] == value["targetRefName"]
                    }) {
                        Err(())
                    } else {
                        Ok(())
                    }
                });
            match result {
                Ok(_version) => return json_response(StatusCode::CREATED, &pull_request),
                Err(PutRefused::Check(())) => {
                    return error(
                        StatusCode::CONFLICT,
                        "PullRequestAlreadyExists",
                        "An active PR already exists for this source and target branch.",
                    );
                }
                Err(PutRefused::Precondition(_failed)) => {}
            }
        }
    }

    /// Lists the pull requests of the call's repository, or of its project when the route names no
    /// repository, that match the search criteria, newest first, then pages them with `$skip` and
    /// `$top`, so filtering never leaves a page short.
    pub(crate) fn list(&self, call: &Call<'_>) -> Response {
        let search = match Search::new(call) {
            Ok(search) => search,
            Err(response) => return response,
        };
        let scoped = |scenario: &Scenario| {
            if call.param("repositoryId").is_some() {
                in_scope(scenario, call)
            } else {
                in_project(scenario, call)
            }
        };
        let snapshot = self.store.snapshot();
        let mut values: Vec<_> = snapshot
            .iter()
            .filter(|(_key, item)| scoped(&item.value) && search.matches(&item.value))
            .map(|(_key, item)| item.value.pull_request.clone())
            .collect();
        // Both references' samples list pull requests newest first: 22, 21, then 1.
        values.sort_by(|left, right| {
            right["pullRequestId"]
                .as_u64()
                .cmp(&left["pullRequestId"].as_u64())
                .then_with(|| {
                    left["repository"]["id"]
                        .as_str()
                        .cmp(&right["repository"]["id"].as_str())
                })
        });
        let values: Vec<_> = values
            .into_iter()
            .skip(search.skip)
            .take(search.top)
            .map(listed)
            .collect();
        json_response(
            StatusCode::OK,
            &json!({ "count": values.len(), "value": values }),
        )
    }

    /// Whether an imported fixture holds the call's repository, which then exists without a Git
    /// repository created through the API.
    pub(crate) fn holds_repository(&self, call: &Call<'_>) -> bool {
        self.store
            .snapshot()
            .iter()
            .any(|(_key, item)| in_scope(&item.value, call))
    }

    /// Whether an imported fixture names the call's project, which then exists without a project
    /// created through the API.
    pub(crate) fn holds_project(&self, call: &Call<'_>) -> bool {
        self.store
            .snapshot()
            .iter()
            .any(|(_key, item)| in_project(&item.value, call))
    }

    /// The repositories that imported fixtures name in the call's project, once each.
    pub(crate) fn repositories(&self, call: &Call<'_>) -> Vec<Value> {
        let mut repositories: Vec<Value> = Vec::new();
        for (_key, item) in self.store.snapshot().iter() {
            let repository = &item.value.pull_request["repository"];
            if item.value.imported
                && in_project(&item.value, call)
                && !repositories
                    .iter()
                    .any(|listed| listed["id"] == repository["id"])
            {
                let mut repository = repository.clone();
                let id = repository["id"].as_str().expect("repository ID").to_owned();
                repository["url"] = json!(repository_url(call, &id));
                repositories.push(repository);
            }
        }
        repositories
    }

    /// Gives each active pull request created through the API in the repository at
    /// `[organization, project ID, repository ID]` a new iteration when its source branch has moved
    /// since its last one. Git writes call it after they store the repository, and pull request
    /// creation after it stores the pull request, so neither misses the other. Each attempt reads
    /// the repository after the pull request, so a slower call can't record an older head after a
    /// newer one.
    pub(crate) fn follow(&self, git: &Git, scope: [Option<&str>; 3]) {
        let Ok((date, _seconds)) = service_time(&self.clock) else {
            return;
        };
        for (key, item) in self.store.snapshot().iter() {
            if !in_repository(&item.value, scope) {
                continue;
            }
            while let Some(current) = self.store.get(key) {
                if current.value.pull_request["status"] != "active" {
                    break;
                }
                let Some(iteration) = git
                    .at(scope)
                    .and_then(|repository| next_iteration(&current.value, &repository, &date))
                else {
                    break;
                };
                let mut next = (*current.value).clone();
                record_iteration(&mut next, iteration);
                if self
                    .store
                    .put(key, next, Precondition::Matches(current.version))
                    .is_ok()
                {
                    break;
                }
            }
        }
    }

    /// The branches that active pull requests of the call's repository, other than the one stored
    /// at `except`, name as their source or target.
    pub(crate) fn active_branches(
        &self,
        call: &Call<'_>,
        except: Option<&str>,
    ) -> BTreeSet<String> {
        self.active_branches_in(scope(call), except)
    }

    /// The branches that active pull requests of the repository at `[organization, project ID,
    /// repository ID]`, other than the one stored at `except`, name as their source or target.
    pub(crate) fn active_branches_in(
        &self,
        scope: [Option<&str>; 3],
        except: Option<&str>,
    ) -> BTreeSet<String> {
        let mut branches = BTreeSet::new();
        for (key, item) in self.store.snapshot().iter() {
            let scenario = &item.value;
            let pull_request = &scenario.pull_request;
            if in_repository(scenario, scope)
                && pull_request["status"] == "active"
                && except != Some(key)
            {
                for field in ["sourceRefName", "targetRefName"] {
                    if let Some(name) = pull_request[field].as_str() {
                        branches.insert(name.to_owned());
                    }
                }
            }
        }
        branches
    }

    /// The ID of the imported repository named `name` in the call's project, compared without
    /// ASCII case.
    pub(crate) fn repository_id_by_name(&self, call: &Call<'_>, name: &str) -> Option<String> {
        self.store.snapshot().iter().find_map(|(_key, item)| {
            let repository = &item.value.pull_request["repository"];
            (in_project(&item.value, call)
                && repository["name"]
                    .as_str()
                    .is_some_and(|stored| stored.eq_ignore_ascii_case(name)))
            .then(|| repository["id"].as_str().expect("repository ID").to_owned())
        })
    }

    /// Reads a pull request by ID within the project, without its repository.
    pub(crate) fn by_id(&self, call: &Call<'_>) -> Response {
        let id = call
            .param("pullRequestId")
            .expect("the route captures pull request")
            .parse::<u64>()
            .ok();
        let snapshot = self.store.snapshot();
        let mut matches = snapshot.iter().filter(|(_key, item)| {
            in_project(&item.value, call) && item.value.pull_request["pullRequestId"].as_u64() == id
        });
        match (matches.next(), matches.next()) {
            (Some((_key, item)), None) => json_response(StatusCode::OK, &item.value.pull_request),
            (None, _) => error(
                StatusCode::NOT_FOUND,
                "PullRequestNotFound",
                "No local pull request has this ID in the project.",
            ),
            (Some(_), Some(_)) => unsupported(
                "More than one local pull request has this ID in the project, because pull requests created through the API are numbered within their repository. Read this one through its repository.",
            ),
        }
    }

    /// Lists the policy evaluations on one pull request artifact in the project: the seeded ones
    /// of an imported pull request, or, for one created through the API, the ones the project's
    /// policy configurations give it.
    pub(crate) fn evaluations(&self, policies: &Policies, call: &Call<'_>) -> Response {
        let artifact = match decoded_query(call, "artifactId") {
            Ok(Some(artifact)) => artifact,
            Ok(None) => {
                return unsupported("Policy evaluations are listed only for an artifactId.");
            }
            Err(response) => return response,
        };
        let include_not_applicable = match decoded_query(call, "includeNotApplicable") {
            Ok(None) => false,
            Ok(Some(text)) if text == "false" => false,
            Ok(Some(text)) if text == "true" => true,
            Ok(Some(_)) => return unsupported("includeNotApplicable must be true or false."),
            Err(response) => return response,
        };
        let project = call.param("projectId").expect("the route captures project");
        let snapshot = self.store.snapshot();
        let mut matches = snapshot.iter().filter(|(_key, item)| {
            let number = &item.value.pull_request["pullRequestId"];
            in_project(&item.value, call)
                && artifact == format!("vstfs:///CodeReview/CodeReviewId/{project}/{number}")
        });
        let values: Vec<Value> = match (matches.next(), matches.next()) {
            (Some((_key, item)), None) if item.value.imported => item
                .value
                .evidence
                .iter()
                .flat_map(|evidence| evidence.evaluations(&artifact, include_not_applicable))
                .cloned()
                .collect(),
            (Some((_key, item)), None) => evaluate(policies, &item.value, call)
                .into_iter()
                .filter(|evaluation| {
                    include_not_applicable || evaluation["status"] != "notApplicable"
                })
                .collect(),
            (None, _) => Vec::new(),
            (Some(_), Some(_)) => {
                return unsupported(
                    "More than one local pull request in the project has this artifact's ID, because pull requests created through the API are numbered within their repository.",
                );
            }
        };
        json_response(
            StatusCode::OK,
            &json!({ "count": values.len(), "value": values }),
        )
    }

    /// Serves the routes of one stored pull request. `git` holds the repositories created through
    /// the API, which a completion merges and whose source branch it may delete. A completion
    /// merges once: when another write to the pull request intervenes, the retry records the same
    /// merge. The branches and the pull request are stored separately, so if that write leaves the
    /// pull request inactive, the merge stays and the completion returns 409.
    pub(crate) fn handle(&self, services: Services<'_>, call: &Call<'_>) -> Response {
        let mut merged = None;
        loop {
            let key = call_key(call);
            let Some(current) = self.store.get(&key) else {
                return not_found();
            };
            if let Some(response) = read(&current.value, call) {
                return response;
            }
            if current.value.pull_request["status"] != "active"
                && !reactivates(&current.value, call)
                && !LABEL_WRITES.contains(&call.route)
            {
                return error(
                    StatusCode::CONFLICT,
                    "PullRequestNotActive",
                    "This local PR is not active.",
                );
            }
            let mut next = (*current.value).clone();
            let mut result = match self.change(&mut next, (services, &mut merged), call) {
                Ok(result) => result,
                Err(response) => return response,
            };
            match self.auto_complete(&mut next, (services, &mut merged), call) {
                Ok(true) if call.route == "devops.pullRequest.update" => {
                    result = next.pull_request.clone();
                }
                Ok(_) => {}
                Err(response) => return response,
            }
            if self
                .store
                .put(&key, next, Precondition::Matches(current.version))
                .is_ok()
            {
                if merged.is_some() {
                    self.follow(services.git, scope(call));
                }
                return match call.route {
                    "devops.reviewers.reset" | "devops.reviewer.delete" | "devops.label.delete" => {
                        Response::new(azure_double_provider::Bytes::new())
                    }
                    "devops.statuses.update" => {
                        let mut response = Response::new(azure_double_provider::Bytes::new());
                        *response.status_mut() = StatusCode::NO_CONTENT;
                        response
                    }
                    _ => json_response(StatusCode::OK, &result),
                };
            }
        }
    }

    fn change(
        &self,
        scenario: &mut Scenario,
        (services, merged): (Services<'_>, &mut Option<Value>),
        call: &Call<'_>,
    ) -> Result<Value, Response> {
        if call.route == "devops.reviewer.delete" {
            let reviewers = scenario.pull_request["reviewers"]
                .as_array_mut()
                .expect("stored reviewers");
            let index = reviewer_index(reviewers, call.param("reviewerId").expect("reviewer"))?;
            reviewers.remove(index);
            return Ok(Value::Null);
        }
        if call.route == "devops.label.delete" {
            let name = call
                .param("labelIdOrName")
                .expect("the route captures a label");
            pull_requests::remove_label(&mut scenario.pull_request, name)?;
            return Ok(Value::Null);
        }
        let input: Value = serde_json::from_slice(call.request.body()).map_err(|_invalid| {
            error(
                StatusCode::BAD_REQUEST,
                "InvalidJson",
                "The request body must be JSON.",
            )
        })?;
        match call.route {
            "devops.labels.create" => {
                return pull_requests::add_label(&mut scenario.pull_request, &input);
            }
            "devops.pullRequest.update" => {
                return self.update(scenario, (services, merged), call, &input);
            }
            "devops.statuses.create" | "devops.statuses.update" => {
                return self.statuses(scenario, call, input);
            }
            _ => {}
        }
        if matches!(
            call.route,
            "devops.threads.create"
                | "devops.thread.update"
                | "devops.comments.create"
                | "devops.comment.update"
        ) {
            return self.threads(scenario, call, &input);
        }
        let reviewers = scenario.pull_request["reviewers"]
            .as_array_mut()
            .expect("reviewers are imported as an array");
        if matches!(
            call.route,
            "devops.reviewers.create" | "devops.reviewer.put"
        ) {
            return pull_requests::assign(reviewers, call, &input);
        }
        if call.route == "devops.reviewers.reset" {
            let Some(ids) = input.as_array().filter(|items| {
                !items.is_empty()
                    && items.iter().all(|item| {
                        item.as_object().is_some_and(|fields| fields.len() == 1)
                            && item["id"].is_string()
                    })
            }) else {
                return Err(unsupported(
                    "Vote reset accepts only a nonempty array of {id} objects, not vote or flag changes.",
                ));
            };
            let mut indices = Vec::new();
            for id in ids {
                indices.push(reviewer_index(
                    reviewers,
                    id["id"].as_str().expect("IDs were checked"),
                )?);
            }
            for index in &indices {
                reviewers[*index]["vote"] = json!(0);
            }
            return Ok(Value::Null);
        }
        if input.as_object().is_none_or(|fields| fields.len() != 1)
            || !input["isFlagged"].is_boolean()
        {
            return Err(unsupported(
                "The reviewer patch accepts only {isFlagged: boolean}; votes are reset with the collection PATCH.",
            ));
        }
        let index = reviewer_index(
            reviewers,
            call.param("reviewerId")
                .expect("the route captures a reviewer"),
        )?;
        reviewers[index]["isFlagged"] = input["isFlagged"].clone();
        Ok(reviewers[index].clone())
    }

    /// Updates the pull request and, when the update completes it, records the merge fields of a
    /// completion that runs once per request.
    fn update(
        &self,
        scenario: &mut Scenario,
        (services, merged): (Services<'_>, &mut Option<Value>),
        call: &Call<'_>,
        input: &Value,
    ) -> Result<Value, Response> {
        if scenario.imported && input.get("autoCompleteSetBy").is_some() {
            return Err(unsupported(
                "Auto-complete needs the pull request's Git repository, and this one was imported without one.",
            ));
        }
        let (date, seconds) = service_time(&self.clock)?;
        let commit = pull_requests::update(&mut scenario.pull_request, input, &date)?;
        if scenario.pull_request["status"] != "completed" {
            return Ok(scenario.pull_request.clone());
        }
        if !scenario.imported && !policies_pass(services.policies, scenario, call, false) {
            return Err(error(
                StatusCode::CONFLICT,
                "PullRequestPoliciesNotMet",
                "A blocking branch policy of this pull request isn't approved, so it can't be completed.",
            ));
        }
        if merged.is_none() {
            let now = Stamp {
                date: date.clone(),
                seconds,
            };
            let others = self.active_branches(call, Some(&call_key(call)));
            *merged = Some(pull_requests::complete(
                services.git,
                call,
                &scenario.pull_request,
                commit,
                &others,
                &now,
            )?);
        }
        // A rebase moves the source branch, which gives the pull request an iteration.
        if let Ok(repository) = services.git.repository(call)
            && let Some(iteration) = next_iteration(scenario, &repository, &date)
        {
            record_iteration(scenario, iteration);
        }
        let fields = merged.as_ref().and_then(Value::as_object);
        for (field, value) in fields.expect("completion returns fields") {
            scenario.pull_request[field] = value.clone();
        }
        Ok(scenario.pull_request.clone())
    }

    /// Completes an active pull request created through the API that has auto-complete set once
    /// every policy evaluation, blocking or optional, passes, merging the source branch's head as
    /// an explicit completion would, and returns whether anything changed. The service completes
    /// it in the background; the double does it in the write that made the policies pass. A merge
    /// conflict leaves the pull request active, with auto-complete set and `mergeStatus`
    /// `conflicts`.
    fn auto_complete(
        &self,
        scenario: &mut Scenario,
        (services, merged): (Services<'_>, &mut Option<Value>),
        call: &Call<'_>,
    ) -> Result<bool, Response> {
        // A retry after another write to the pull request keeps a merge an earlier attempt made.
        if scenario.pull_request["status"] != "active"
            || (merged.is_none()
                && (scenario.imported
                    || scenario.pull_request["autoCompleteSetBy"].is_null()
                    || !policies_pass(services.policies, scenario, call, true)))
        {
            return Ok(false);
        }
        let source = scenario.pull_request["sourceRefName"]
            .as_str()
            .expect("a pull request names its source branch");
        let head = services.git.repository(call)?.refs.get(source).cloned();
        let mut completed = scenario.pull_request.clone();
        let (date, seconds) = service_time(&self.clock)?;
        pull_requests::update(&mut completed, &json!({ "status": "completed" }), &date)?;
        if merged.is_none() {
            let now = Stamp {
                date: date.clone(),
                seconds,
            };
            let others = self.active_branches(call, Some(&call_key(call)));
            match pull_requests::complete(services.git, call, &completed, head, &others, &now) {
                Ok(fields) => *merged = Some(fields),
                Err(response) if conflicts(&response) => {
                    scenario.pull_request["mergeStatus"] = json!("conflicts");
                    return Ok(true);
                }
                Err(response) => return Err(response),
            }
        }
        // A rebase moves the source branch, which gives the pull request an iteration.
        if let Ok(repository) = services.git.repository(call)
            && let Some(iteration) = next_iteration(scenario, &repository, &date)
        {
            record_iteration(scenario, iteration);
        }
        let fields = merged.as_ref().and_then(Value::as_object);
        for (field, value) in fields.expect("completion returns fields") {
            completed[field] = value.clone();
        }
        scenario.pull_request = completed;
        Ok(true)
    }

    /// Posts a status to, or removes statuses from, the pull request's evidence.
    fn statuses(
        &self,
        scenario: &mut Scenario,
        call: &Call<'_>,
        input: Value,
    ) -> Result<Value, Response> {
        let iterations = scenario.iterations().to_vec();
        let evidence = scenario.evidence.get_or_insert_with(Evidence::default);
        if call.route == "devops.statuses.update" {
            evidence.remove_statuses(&input)?;
            let remaining = &evidence.statuses;
            scenario
                .unbound_statuses
                .retain(|id| remaining.iter().any(|status| status["id"] == *id));
            return Ok(Value::Null);
        }
        let (now, _seconds) = service_time(&self.clock)?;
        let actor = &scenario.actor;
        let created_by = Identity {
            id: actor["id"].as_str().unwrap_or_default().to_owned(),
            display_name: actor["displayName"].as_str().unwrap_or_default().to_owned(),
            unique_name: actor["uniqueName"].as_str().map(str::to_owned),
        };
        let status = evidence.add_status(input, created_by, &iterations, &now)?;
        if status["iterationId"].is_null() {
            scenario
                .unbound_statuses
                .push(status["id"].as_u64().expect("a posted status has an ID"));
        }
        Ok(status)
    }

    /// Creates or updates a thread, or adds or edits one of its comments.
    fn threads(
        &self,
        scenario: &mut Scenario,
        call: &Call<'_>,
        input: &Value,
    ) -> Result<Value, Response> {
        let (now, _seconds) = service_time(&self.clock)?;
        if call.route == "devops.threads.create" {
            return create_thread(scenario, input, &now);
        }
        let index = thread_index(&scenario.threads, call)?;
        if call.route == "devops.thread.update" {
            if input.as_object().is_none_or(|fields| fields.len() != 1)
                || !THREAD_STATUSES.contains(&input["status"].as_str().unwrap_or_default())
            {
                return Err(unsupported(
                    "The thread update accepts only {status}, where status is active or closed.",
                ));
            }
            let thread = &mut scenario.threads[index];
            thread["status"] = input["status"].clone();
            thread["lastUpdatedDate"] = json!(now);
            return Ok(thread.clone());
        }
        if call.route == "devops.comments.create" {
            if !text_comment(input) {
                return Err(unsupported(
                    "A new comment must be one text comment with parentCommentId 0.",
                ));
            }
            let thread_id = scenario.threads[index]["id"].clone();
            let comments = scenario.threads[index]["comments"]
                .as_array()
                .expect("stored comments");
            if comments.len() >= MAX_THREAD_COMMENTS {
                return Err(unsupported("A thread holds at most 500 comments."));
            }
            let comment = new_comment(comments.len() + 1, &input["content"], &scenario.actor, &now);
            notify(scenario, &comment, &thread_id)?;
            scenario.threads[index]["comments"]
                .as_array_mut()
                .expect("stored comments")
                .push(comment.clone());
            return Ok(comment);
        }
        if input.as_object().is_none_or(|fields| fields.len() != 1) || !valid_content(input) {
            return Err(unsupported(
                "The comment update accepts only {content}, with 1 to 16384 characters.",
            ));
        }
        let comments = scenario.threads[index]["comments"]
            .as_array_mut()
            .expect("stored comments");
        let comment = index_by_id(
            comments,
            call.param("commentId")
                .expect("the route captures a comment"),
            "CommentNotFound",
            "No comment in this thread has this ID.",
        )?;
        comments[comment]["content"] = input["content"].clone();
        comments[comment]["lastUpdatedDate"] = json!(now);
        comments[comment]["lastContentUpdatedDate"] = json!(now);
        Ok(comments[comment].clone())
    }
}

impl Scenario {
    /// The fixture's seeded iterations, or those of a pull request created through the API.
    fn iterations(&self) -> &[Value] {
        match (self.imported, &self.evidence) {
            (true, Some(evidence)) => &evidence.iterations,
            _ => &self.iterations,
        }
    }
}

/// The next iteration of a pull request created through the API, when its source branch in
/// `repository` has a head other than its last iteration's source commit.
fn next_iteration(scenario: &Scenario, repository: &GitRepository, date: &str) -> Option<Value> {
    let last = scenario.iterations.last()?;
    let source = scenario.pull_request["sourceRefName"].as_str()?;
    if repository.refs.get(source).map(String::as_str)
        == last["sourceRefCommit"]["commitId"].as_str()
    {
        return None;
    }
    let id = last["id"].as_u64()?.checked_add(1)?;
    pull_requests::iteration(repository, &scenario.pull_request, id, date)
}

/// Appends `iteration`, makes the pull request's last merge commits its source and target
/// commits, and leaves no status unbound since the latest iteration.
fn record_iteration(scenario: &mut Scenario, iteration: Value) {
    scenario.unbound_statuses.clear();
    let pull_request = &mut scenario.pull_request;
    pull_request["lastMergeSourceCommit"] = iteration["sourceRefCommit"].clone();
    if let Some(target) = iteration.get("targetRefCommit") {
        pull_request["lastMergeTargetCommit"] = target.clone();
    }
    scenario.iterations.push(iteration);
}

/// The response to a read of the pull request, or none when the call changes it.
fn read(scenario: &Scenario, call: &Call<'_>) -> Option<Response> {
    let reviewers = scenario.pull_request["reviewers"]
        .as_array()
        .expect("stored reviewers");
    Some(match call.route {
        "devops.pullRequest.get" => json_response(StatusCode::OK, &scenario.pull_request),
        "devops.statuses.list" => {
            let statuses = scenario.evidence.as_ref();
            collection(statuses.map_or(&[], |evidence| &evidence.statuses))
        }
        "devops.labels.list" => collection(pull_requests::labels(&scenario.pull_request)),
        "devops.iterations.list" => {
            let iterations = scenario.iterations();
            match decoded_query(call, "includeCommits") {
                Ok(None) => collection(iterations),
                Ok(Some(include)) if include == "false" => collection(iterations),
                Ok(Some(_)) => unsupported(
                    "Iteration commits are outside this scenario. Send includeCommits=false.",
                ),
                Err(response) => response,
            }
        }
        "devops.iteration.get" => {
            let iterations = scenario.iterations();
            match index_by_id(
                iterations,
                call.param("iterationId")
                    .expect("the route captures an iteration"),
                "IterationNotFound",
                "This pull request has no iteration with this ID.",
            ) {
                Ok(index) => json_response(StatusCode::OK, &iterations[index]),
                Err(response) => response,
            }
        }
        "devops.thread.get" => match thread_index(&scenario.threads, call) {
            Ok(index) => json_response(StatusCode::OK, &scenario.threads[index]),
            Err(response) => response,
        },
        "devops.threads.get" => collection(&scenario.threads),
        "devops.reviewers.list" => collection(reviewers),
        "devops.reviewer.get" => {
            match reviewer_index(reviewers, call.param("reviewerId").expect("reviewer")) {
                Ok(index) => json_response(StatusCode::OK, &reviewers[index]),
                Err(response) => response,
            }
        }
        _ => return None,
    })
}

/// Whether the call reactivates an abandoned pull request, the one change a pull request that
/// isn't active takes.
fn reactivates(scenario: &Scenario, call: &Call<'_>) -> bool {
    call.route == "devops.pullRequest.update"
        && scenario.pull_request["status"] == "abandoned"
        && serde_json::from_slice::<Value>(call.request.body())
            .is_ok_and(|input| matches!(pull_requests::new_status(&input), Ok(Some("active"))))
}

/// The label writes, which a completed or abandoned pull request also accepts: the Pull Request
/// Labels reference gives no status restriction.
const LABEL_WRITES: [&str; 2] = ["devops.labels.create", "devops.label.delete"];

/// The thread statuses that thread creation and updates accept.
const THREAD_STATUSES: [&str; 2] = ["active", "closed"];

/// The most comments that Comments - Create allows in one thread.
const MAX_THREAD_COMMENTS: usize = 500;

fn create_thread(scenario: &mut Scenario, input: &Value, now: &str) -> Result<Value, Response> {
    if input.as_object().is_none_or(|fields| fields.len() != 2)
        || !THREAD_STATUSES.contains(&input["status"].as_str().unwrap_or_default())
        || input["comments"]
            .as_array()
            .is_none_or(|comments| comments.len() != 1 || !text_comment(&comments[0]))
    {
        return Err(unsupported(
            "Thread creation supports one text comment with parentCommentId 0 in an active or closed thread.",
        ));
    }
    let comment = new_comment(1, &input["comments"][0]["content"], &scenario.actor, now);
    let thread = json!({
        "id": scenario.threads.len() + 1, "status": input["status"], "isDeleted": false,
        "publishedDate": now, "lastUpdatedDate": now, "comments": [comment],
    });
    notify(scenario, &comment, &thread["id"])?;
    scenario.threads.push(thread.clone());
    Ok(thread)
}

fn text_comment(comment: &Value) -> bool {
    comment.as_object().is_some_and(|fields| fields.len() == 3)
        && comment["parentCommentId"] == 0
        && comment["commentType"] == "text"
        && valid_content(comment)
}

fn valid_content(comment: &Value) -> bool {
    comment["content"]
        .as_str()
        .is_some_and(|text| !text.is_empty() && text.chars().count() <= 16_384)
}

fn new_comment(id: usize, content: &Value, author: &Value, now: &str) -> Value {
    json!({
        "id": id, "parentCommentId": 0, "commentType": "text", "content": content,
        "author": author, "publishedDate": now, "lastUpdatedDate": now,
    })
}

/// The policy evaluations that the project's configurations give a pull request created through
/// the API, from its current reviewers and statuses. The statuses of the latest iteration are
/// those posted to it, or posted without an `iterationId` since it was recorded.
fn evaluate(policies: &Policies, scenario: &Scenario, call: &Call<'_>) -> Vec<Value> {
    let statuses = scenario
        .evidence
        .as_ref()
        .map_or(&[][..], |evidence| &evidence.statuses);
    let latest = scenario.iterations.last().map(|iteration| &iteration["id"]);
    let current = |status: &Value| {
        status["iterationId"].as_u64().map_or_else(
            || {
                status["id"]
                    .as_u64()
                    .is_some_and(|id| scenario.unbound_statuses.contains(&id))
            },
            |iteration| latest.is_some_and(|latest| *latest == iteration),
        )
    };
    policies.evaluate(call, &scenario.pull_request, statuses, &current)
}

/// Whether every blocking evaluation, or with `optional` every evaluation, of a pull request
/// created through the API is approved or doesn't apply.
fn policies_pass(
    policies: &Policies,
    scenario: &Scenario,
    call: &Call<'_>,
    optional: bool,
) -> bool {
    evaluate(policies, scenario, call).iter().all(|evaluation| {
        (!optional && evaluation["configuration"]["isBlocking"] != true)
            || matches!(
                evaluation["status"].as_str(),
                Some("approved" | "notApplicable")
            )
    })
}

/// Whether a completion failed on a merge conflict.
fn conflicts(response: &Response) -> bool {
    response.status() == StatusCode::CONFLICT
        && serde_json::from_slice::<Value>(response.body())
            .is_ok_and(|body| body["typeKey"] == "PullRequestMergeConflicts")
}

/// Records one notification for each distinct imported actor or reviewer that the comment
/// mentions as `@<identity-id>`.
fn notify(scenario: &mut Scenario, comment: &Value, thread_id: &Value) -> Result<(), Response> {
    let content = comment["content"].as_str().expect("content was checked");
    let mut recipients = Vec::new();
    for mention in content.split("@<").skip(1) {
        let Some((id, _)) = mention.split_once('>') else {
            return Err(unsupported("A mention must have the form @<identity-id>."));
        };
        if recipients.contains(&id) {
            continue;
        }
        let recipient = scenario.pull_request["reviewers"]
            .as_array()
            .expect("reviewers are an array")
            .iter()
            .chain(std::iter::once(&scenario.actor))
            .find(|identity| identity["id"] == id)
            .ok_or_else(|| unsupported("Mentions must identify an imported actor or reviewer."))?;
        recipients.push(id);
        scenario.notifications.push(json!({
            "recipient": { "id": recipient["id"], "displayName": recipient["displayName"] },
            "threadId": thread_id, "commentId": comment["id"], "createdDate": comment["publishedDate"],
        }));
    }
    Ok(())
}

fn thread_index(threads: &[Value], call: &Call<'_>) -> Result<usize, Response> {
    let id = call.param("threadId").expect("the route captures a thread");
    index_by_id(
        threads,
        id,
        "ThreadNotFound",
        "No thread on this pull request has this ID.",
    )
}

/// Finds the item whose numeric `id` matches the path parameter, or returns `404` with `code`.
fn index_by_id(items: &[Value], id: &str, code: &str, message: &str) -> Result<usize, Response> {
    items
        .iter()
        .position(|item| {
            item["id"]
                .as_u64()
                .is_some_and(|stored| stored.to_string() == id)
        })
        .ok_or_else(|| error(StatusCode::NOT_FOUND, code, message))
}

/// Why `add` refuses a fixture.
enum Refusal {
    PullRequestId,
    Repository,
}

fn renamed_error() -> ManagementError {
    ManagementError::new(
        StatusCode::CONFLICT,
        "RepositoryAlreadyExists",
        "Another repository of this project has this repository's name or ID. Give each repository one ID and a name no other repository has, compared without case.",
    )
}

fn in_scope(scenario: &Scenario, call: &Call<'_>) -> bool {
    in_repository(scenario, scope(call))
}

/// The call's `[organization, project ID, repository ID]`.
pub(crate) fn scope<'a>(call: &'a Call<'_>) -> [Option<&'a str>; 3] {
    ["organization", "projectId", "repositoryId"].map(|name| call.param(name))
}

fn in_repository(
    scenario: &Scenario,
    [organization, project, repository]: [Option<&str>; 3],
) -> bool {
    Some(scenario.organization.as_str()) == organization
        && scenario.project["id"].as_str() == project
        && scenario.pull_request["repository"]["id"].as_str() == repository
}

fn in_project(scenario: &Scenario, call: &Call<'_>) -> bool {
    Some(scenario.organization.as_str()) == call.param("organization")
        && scenario.project["id"].as_str() == call.param("projectId")
}

fn not_found() -> Response {
    error(
        StatusCode::NOT_FOUND,
        "PullRequestNotFound",
        "No imported pull request exists at this organization, project, repository and PR ID.",
    )
}

fn collection(values: &[Value]) -> Response {
    json_response(
        StatusCode::OK,
        &json!({ "count": values.len(), "value": values }),
    )
}

/// The pull request search criteria and paging this provider serves.
struct Search {
    statuses: &'static [&'static str],
    repository: Option<String>,
    target: Option<String>,
    source: Option<String>,
    reviewer: Option<String>,
    range: &'static str,
    min: Option<OffsetDateTime>,
    max: Option<OffsetDateTime>,
    skip: usize,
    top: usize,
}

impl Search {
    fn new(call: &Call<'_>) -> Result<Self, Response> {
        if decoded_query(call, "searchCriteria")?.is_some() {
            return Err(unsupported(
                "Send search criteria as searchCriteria.status, searchCriteria.targetRefName and the other searchCriteria fields.",
            ));
        }
        refuse_links(call, "Pull request lists")?;
        let (skip, top) = paging(call)?;
        let time = |name: &str| -> Result<Option<OffsetDateTime>, Response> {
            decoded_query(call, name)?
                .map(|text| {
                    date(&text).ok_or_else(|| {
                        unsupported(&format!("Send {name} as an RFC 3339 or RFC 2822 date."))
                    })
                })
                .transpose()
        };
        Ok(Self {
            statuses: statuses(decoded_query(call, "searchCriteria.status")?.as_deref())?,
            repository: decoded_query(call, "searchCriteria.repositoryId")?
                .map(repository_guid)
                .transpose()?,
            target: decoded_query(call, "searchCriteria.targetRefName")?,
            source: decoded_query(call, "searchCriteria.sourceRefName")?,
            reviewer: decoded_query(call, "searchCriteria.reviewerId")?,
            range: range(decoded_query(call, "searchCriteria.queryTimeRangeType")?.as_deref())?,
            min: time("searchCriteria.minTime")?,
            max: time("searchCriteria.maxTime")?,
            skip,
            top,
        })
    }

    /// Whether the pull request was created, or closed, strictly after `min` and before `max`,
    /// as the references word both bounds. A pull request without the date, such as an imported
    /// one without a creation date or an active one, matches no time range.
    fn in_range(&self, pull_request: &Value) -> bool {
        if self.min.is_none() && self.max.is_none() {
            return true;
        }
        pull_request[self.range]
            .as_str()
            .and_then(date)
            .is_some_and(|when| {
                self.min.is_none_or(|min| when > min) && self.max.is_none_or(|max| when < max)
            })
    }

    fn matches(&self, scenario: &Scenario) -> bool {
        let pull_request = &scenario.pull_request;
        let same = |criterion: &Option<String>, value: &Value| {
            criterion.as_ref().is_none_or(|criterion| {
                value
                    .as_str()
                    .is_some_and(|value| value.eq_ignore_ascii_case(criterion))
            })
        };
        pull_request["status"]
            .as_str()
            .is_some_and(|status| self.statuses.contains(&status))
            && same(&self.repository, &pull_request["repository"]["id"])
            && self.in_range(pull_request)
            && self
                .target
                .as_ref()
                .is_none_or(|target| pull_request["targetRefName"] == target.as_str())
            && self
                .source
                .as_ref()
                .is_none_or(|source| pull_request["sourceRefName"] == source.as_str())
            && self.reviewer.as_ref().is_none_or(|_reviewer| {
                pull_request["reviewers"]
                    .as_array()
                    .is_some_and(|reviewers| {
                        reviewers
                            .iter()
                            .any(|reviewer| same(&self.reviewer, &reviewer["id"]))
                    })
            })
    }
}

/// The pull request date a `searchCriteria.queryTimeRangeType` compares. The specification
/// names `created` and `closed`, and says the type "Defaults to Created if unset"; the released
/// client sends the `PullRequestTimeRangeType` number, where 1 is Created and 2 Closed.
fn range(kind: Option<&str>) -> Result<&'static str, Response> {
    match kind.map(str::to_ascii_lowercase).as_deref() {
        None | Some("created" | "1") => Ok("creationDate"),
        Some("closed" | "2") => Ok("closedDate"),
        Some(_) => Err(unsupported(
            "Send searchCriteria.queryTimeRangeType as created or closed.",
        )),
    }
}

/// A `searchCriteria.repositoryId`, which the specification types as a GUID. Another GUID
/// spelling .NET reads, in braces or parentheses or without hyphens, isn't served; any other
/// text is invalid.
fn repository_guid(text: String) -> Result<String, Response> {
    if text.parse::<Guid>().is_ok() {
        return Ok(text);
    }
    let inner = ["{}", "()"]
        .into_iter()
        .find_map(|pair| {
            text.strip_prefix(&pair[..1])
                .and_then(|rest| rest.strip_suffix(&pair[1..]))
        })
        .unwrap_or(&text);
    if inner.parse::<Guid>().is_ok()
        || (inner.len() == 32 && inner.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err(unsupported(
            "Send searchCriteria.repositoryId as a hyphenated GUID.",
        ));
    }
    Err(error(
        StatusCode::BAD_REQUEST,
        "InvalidArgumentValueException",
        "searchCriteria.repositoryId must be a repository GUID.",
    ))
}

/// The pull request statuses a `searchCriteria.status` value selects. The specification types
/// the status as a name; the released client sends the `PullRequestStatus` number, where 1 is
/// Active, 2 Abandoned, 3 Completed and 4 All. An absent status selects active pull requests.
fn statuses(status: Option<&str>) -> Result<&'static [&'static str], Response> {
    match status.map(str::to_ascii_lowercase).as_deref() {
        None | Some("active" | "1") => Ok(&["active"]),
        Some("abandoned" | "2") => Ok(&["abandoned"]),
        Some("completed" | "3") => Ok(&["completed"]),
        Some("all" | "4") => Ok(&["active", "abandoned", "completed"]),
        Some(_) => Err(unsupported(
            "searchCriteria.status must be active, abandoned, completed or all.",
        )),
    }
}

/// A pull request as a list returns it: the Get Pull Requests references say the description
/// "will be truncated up to 400 symbols in the result".
fn listed(mut pull_request: Value) -> Value {
    let truncated = pull_request["description"]
        .as_str()
        .and_then(|description| {
            description
                .char_indices()
                .nth(400)
                .map(|(end, _char)| description[..end].to_owned())
        });
    if let Some(description) = truncated {
        pull_request["description"] = json!(description);
    }
    pull_request
}

fn key(organization: &str, project: &str, repository: &str, pull_request: &str) -> String {
    json!([organization, project, repository, pull_request]).to_string()
}

fn call_key(call: &Call<'_>) -> String {
    key(
        call.param("organization")
            .expect("the route captures organization"),
        call.param("projectId").expect("the route captures project"),
        call.param("repositoryId")
            .expect("the route captures repository"),
        call.param("pullRequestId")
            .expect("the route captures pull request"),
    )
}

fn check_input(input: &Input) -> Result<(), ManagementError> {
    let pr = &input.pull_request;
    let mut ids: Vec<&str> = Vec::new();
    if !identifier(&input.actor.id)
        || input.actor.display_name.is_empty()
        || !identifier(&input.repository.id)
        || input.repository.name.is_empty()
        || pr.id == 0
        || pr.title.is_empty()
        || !matches!(pr.status.as_str(), "active" | "completed" | "abandoned")
        || !pr.source_ref_name.starts_with("refs/heads/")
        || !pr.target_ref_name.starts_with("refs/heads/")
        || pr.reviewers.iter().any(|reviewer| {
            let duplicate = ids.contains(&reviewer.id.as_str());
            ids.push(reviewer.id.as_str());
            duplicate
                || !identifier(&reviewer.id)
                || reviewer.display_name.is_empty()
                || !matches!(reviewer.vote, -10 | -5 | 0 | 5 | 10)
        })
    {
        return Err(ManagementError::invalid_input(
            "The fixture needs named identities and repository, a positive PR number, active/completed/abandoned status, refs/heads branches, and distinct reviewers with votes -10, -5, 0, 5 or 10.",
        ));
    }
    let commit = |merge: &Option<MergeCommit>| merge.as_ref().is_none_or(MergeCommit::is_valid);

    if pr.labels.iter().any(|label| label.name.is_empty())
        || !commit(&pr.last_merge_source_commit)
        || !commit(&pr.last_merge_target_commit)
        || pr
            .auto_complete_set_by
            .as_ref()
            .is_some_and(|identity| !identity.is_named())
        || pr
            .completion_options
            .as_ref()
            .is_some_and(|options| !options.is_valid())
    {
        return Err(ManagementError::invalid_input(
            "Labels need names, merge commits a 40-digit hexadecimal commitId, autoCompleteSetBy a named identity, and a mergeStrategy is noFastForward, squash, rebase or rebaseMerge.",
        ));
    }

    Ok(())
}

/// The pull request a fixture seeds, in the shape the reads return.
fn pull_request_value(input: &Input, project: &Value, actor: &Value) -> Value {
    let pr = &input.pull_request;
    let repository_id = &input.repository.id;
    let reviewers: Vec<_> = pr
        .reviewers
        .iter()
        .map(|reviewer| {
            let mut value = json!({
                "id": reviewer.id, "displayName": reviewer.display_name, "vote": reviewer.vote,
                "isFlagged": reviewer.is_flagged, "isContainer": reviewer.is_container,
            });
            if let Some(unique_name) = &reviewer.unique_name {
                value["uniqueName"] = json!(unique_name);
            }
            if reviewer.is_required {
                value["isRequired"] = json!(true);
            }
            value
        })
        .collect();
    let mut pull_request = json!({
        "repository": { "id": repository_id, "name": input.repository.name, "project": project },
        "pullRequestId": pr.id, "title": pr.title, "status": pr.status,
        "sourceRefName": pr.source_ref_name, "targetRefName": pr.target_ref_name,
        "createdBy": actor, "reviewers": reviewers,
    });
    if pr.is_draft {
        pull_request["isDraft"] = json!(true);
    }
    if !pr.labels.is_empty() {
        pull_request["labels"] = to_value(&pr.labels);
    }
    for (field, value) in [
        (
            "lastMergeSourceCommit",
            to_value(&pr.last_merge_source_commit),
        ),
        (
            "lastMergeTargetCommit",
            to_value(&pr.last_merge_target_commit),
        ),
        ("completionOptions", to_value(&pr.completion_options)),
        ("autoCompleteSetBy", to_value(&pr.auto_complete_set_by)),
    ] {
        if !value.is_null() {
            pull_request[field] = value;
        }
    }
    pull_request
}

fn to_value(fixture: &impl Serialize) -> Value {
    serde_json::to_value(fixture).expect("fixture types serialize to JSON")
}

#[cfg(test)]
mod tests {
    use azure_double_ambient::{Randomness, ServiceClock};
    use serde_json::json;

    use super::{EXISTS, Scenario, Scenarios};
    use crate::git::Git;

    fn scenario(title: &str) -> Scenario {
        Scenario {
            organization: "contoso".to_owned(),
            project: json!({"id": "project"}),
            actor: json!({"id": "author", "displayName": "Demo Author"}),
            pull_request: json!({"pullRequestId": 42, "title": title,
                "repository": {"id": "repository", "name": "review-demo"}}),
            evidence: None,
            iterations: Vec::new(),
            unbound_statuses: Vec::new(),
            imported: true,
            threads: Vec::new(),
            notifications: Vec::new(),
        }
    }

    /// An import that finds the same fixture stored first, as by a concurrent import of the same
    /// document, gets that fixture's version; a different fixture at the same IDs gets a conflict.
    #[test]
    fn an_import_that_loses_a_race_to_the_same_fixture_returns_its_version() {
        let clock = ServiceClock::new();
        let scenarios = Scenarios::new(clock.clone());
        let git = Git::new(&Randomness::from_seed(1), clock);
        let stored = scenarios
            .add(&git, "key", scenario("First"))
            .expect("the fixture is stored");
        let again = scenarios
            .add(&git, "key", scenario("First"))
            .expect("the same fixture is accepted");
        assert_eq!(again, stored);
        let changed = scenarios
            .add(&git, "key", scenario("Second"))
            .expect_err("a changed fixture is refused");
        assert_eq!((changed.code, changed.status.as_u16()), (EXISTS, 409));
        assert!(!changed.message.contains("if-match"), "{}", changed.message);
    }
}
