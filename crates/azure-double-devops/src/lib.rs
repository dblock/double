//! Experimental Azure DevOps project, Git and local PR-extension workflows.
//!
//! The provider serves only the operations in `docs/services/azure-devops/operations.md`. It does not establish
//! compatibility with the live service, implement Git transport, or implement real authorization.

use std::sync::Arc;

use azure_double_ambient::{Randomness, ServiceClock};
use azure_double_directory::Directory;
use azure_double_provider::http::{Method, StatusCode};
use azure_double_provider::{
    Call, Host, Manage, ManagementError, Operation, Provider, Reply, Response, Route,
};
use serde_json::json;

mod agent;
mod commits;
mod declaration;
mod evidence;
mod extensions;
mod git;
mod git_transport;
mod merges;
mod pipelines;
mod policies;
mod projects;
mod protocol;
mod pull_requests;
mod scenarios;
mod shared;

pub use declaration::declaration;
use projects::Projects;
use protocol::{error, json_response, project_not_found};

/// The Azure DevOps project provider. All state belongs to this provider instance.
#[derive(Debug)]
pub struct DevOps {
    agents: agent::Agents,
    projects: Projects,
    scenarios: scenarios::Scenarios,
    extensions: extensions::Extensions,
    git: git::Git,
    clock: ServiceClock,
    directory: Option<Arc<Directory>>,
    pipelines: pipelines::Pipelines,
    policies: policies::Policies,
}

impl DevOps {
    /// Starts with no projects and a test-controlled source of identifiers.
    #[must_use]
    pub fn new(randomness: Randomness) -> Self {
        Self::with_clock(randomness, ServiceClock::new())
    }

    /// Uses the instance's test-controlled clock for comment timestamps.
    #[must_use]
    pub fn with_clock(randomness: Randomness, clock: ServiceClock) -> Self {
        Self {
            agents: agent::Agents::new(randomness.clone(), clock.clone()),
            git: git::Git::new(&randomness, clock.clone()),
            projects: Projects::new(randomness),
            pipelines: pipelines::Pipelines::new(clock.clone()),
            policies: policies::Policies::new(clock.clone()),
            scenarios: scenarios::Scenarios::new(clock.clone()),
            extensions: extensions::Extensions::new(),
            clock,
            directory: None,
        }
    }

    /// Also accepts a Microsoft Entra access token for Azure DevOps from a tenant in `directory`,
    /// checked on the service clock.
    #[must_use]
    pub fn with_directory(mut self, directory: Arc<Directory>) -> Self {
        self.directory = Some(directory);
        self
    }

    /// Replaces a project or repository name in the path with its ID, as Azure DevOps accepts
    /// either, or returns none when the path names neither.
    fn named_params(&self, call: &Call<'_>) -> Option<Vec<(&'static str, String)>> {
        let projects = self.projects.named_project_params(call);
        let call = &Call::new(
            call.route,
            projects.as_deref().unwrap_or(call.params),
            call.request,
            call.origins,
            call.gate,
        );
        self.named_repository_params(call).or(projects)
    }

    /// Serves the Git routes, which see the repositories and active pull requests of imported or
    /// created pull requests.
    fn handle_git(&self, call: &Call<'_>) -> Response {
        self.git.handle(&self.projects, &self.scenarios, call)
    }

    /// Replaces a repository name in the path with its ID. A segment that names no repository is
    /// left for the route to report as not found.
    fn named_repository_params(&self, call: &Call<'_>) -> Option<Vec<(&'static str, String)>> {
        let index = call
            .params
            .iter()
            .position(|(key, _)| *key == "repositoryId")?;
        let segment = &call.params[index].1;
        if self.git.holds(call) || self.scenarios.holds_repository(call) {
            return None;
        }
        let name = percent_encoding::percent_decode_str(segment)
            .decode_utf8()
            .ok()?;
        let id = self
            .git
            .id_by_name(call, &name)
            .or_else(|| self.scenarios.repository_id_by_name(call, &name))?;
        if id == *segment {
            return None;
        }
        let mut params = call.params.to_vec();
        params[index].1 = id;
        Some(params)
    }

    /// Whether the call's project exists through the API or an imported fixture.
    fn project_exists(&self, call: &Call<'_>) -> bool {
        let organization = call.param("organization").expect("organization");
        let project = call.param("projectId").expect("project");
        self.projects.metadata(organization, project).is_some()
            || self.scenarios.holds_project(call)
    }

    /// Lists the pull requests of a project that exists through the API or an imported fixture.
    fn project_pull_requests(&self, call: &Call<'_>) -> Response {
        if !self.project_exists(call) {
            return project_not_found();
        }
        self.scenarios.list(call)
    }

    fn handle_projects(&self, call: &Call<'_>) -> Response {
        if let Err(response) = protocol::authorize(call, self.directory.as_deref(), &self.clock) {
            return response;
        }
        if let Err(response) = protocol::check_version(call) {
            return response;
        }
        let params = self.named_params(call);
        let call = &Call::new(
            call.route,
            params.as_deref().unwrap_or(call.params),
            call.request,
            call.origins,
            call.gate,
        );
        match call.route {
            "devops.locations" => protocol::locations(false),
            "devops.coreLocations" => protocol::locations(true),
            "devops.gitLocations" => protocol::git_locations(),
            "devops.policyLocations" => protocol::policy_locations(),
            "devops.pullRequest.byId" => self.scenarios.by_id(call),
            "devops.evaluations.list" => self.scenarios.evaluations(&self.policies, call),
            "devops.resourceAreas" => {
                let areas = protocol::resource_areas(call);
                let count = areas.len();
                json_response(StatusCode::OK, &json!({ "count": count, "value": areas }))
            }
            route if route.starts_with("devops.pipelines.") => self.pipelines.handle(call),
            route if route.starts_with("devops.policyConfiguration") => {
                if self.project_exists(call) {
                    self.policies.handle(call)
                } else {
                    project_not_found()
                }
            }
            "devops.projects.create" => self.projects.create(call),
            "devops.projects.list" => self.projects.list(call),
            "devops.projects.get" => self.projects.get(call),
            "devops.operations.get" => self.projects.operation(call),
            "devops.repositories.create"
            | "devops.repositories.list"
            | "devops.repositories.get"
            | "devops.refs.list"
            | "devops.refs.update"
            | "devops.pushes.create"
            | "devops.pushes.list"
            | "devops.pushes.get"
            | "devops.commits.get"
            | "devops.items.get" => self.handle_git(call),
            "devops.pullRequests.create" => match self.git.repository(call) {
                Ok(repository) => {
                    let response = self.scenarios.create(&repository, call);
                    // A Git write between the repository read and the store missed the new pull
                    // request, so its source branch may have moved since its first iteration.
                    if response.status().is_success() {
                        self.scenarios.follow(&self.git, scenarios::scope(call));
                    }
                    response
                }
                Err(response) => response,
            },
            "devops.pullRequests.list" => match self.git.repository(call) {
                Err(response) if !self.scenarios.holds_repository(call) => response,
                _ => self.scenarios.list(call),
            },
            "devops.pullRequests.byProject" => self.project_pull_requests(call),
            route if PULL_REQUEST_ROUTES.contains(&route) => self.scenarios.handle(
                scenarios::Services {
                    git: &self.git,
                    policies: &self.policies,
                },
                call,
            ),
            _ => error(
                StatusCode::NOT_IMPLEMENTED,
                "UnsupportedOperation",
                call.route,
            ),
        }
    }
}

/// The routes that read or change one stored pull request.
const PULL_REQUEST_ROUTES: [&str; 23] = [
    "devops.pullRequest.get",
    "devops.pullRequest.update",
    "devops.statuses.list",
    "devops.statuses.create",
    "devops.statuses.update",
    "devops.labels.list",
    "devops.labels.create",
    "devops.label.delete",
    "devops.iterations.list",
    "devops.iteration.get",
    "devops.threads.get",
    "devops.threads.create",
    "devops.thread.get",
    "devops.thread.update",
    "devops.comments.create",
    "devops.comment.update",
    "devops.reviewers.reset",
    "devops.reviewer.flag",
    "devops.reviewers.list",
    "devops.reviewers.create",
    "devops.reviewer.get",
    "devops.reviewer.put",
    "devops.reviewer.delete",
];

/// The routes that serve the files of an installed extension.
fn extension_asset_routes() -> [(&'static str, Method, &'static str); 3] {
    [
        (
            "devops.extension.asset",
            Method::GET,
            "/{organization}/_extensions/{publisher}/{extension}/{version}/{folder}/{asset}",
        ),
        (
            "devops.extension.nestedAsset",
            Method::GET,
            "/{organization}/_extensions/{publisher}/{extension}/{version}/{folder}/{subfolder}/{asset}",
        ),
        (
            "devops.extension.rootAsset",
            Method::GET,
            "/{organization}/_extensions/{publisher}/{extension}/{version}/{asset}",
        ),
    ]
}

/// The routes that update a pull request, write its statuses, and read or write its labels.
const PULL_REQUEST_UPDATES: [(&str, Method, &str); 6] = [
    (
        "devops.pullRequest.update",
        Method::PATCH,
        "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}",
    ),
    (
        "devops.statuses.create",
        Method::POST,
        "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/statuses",
    ),
    (
        "devops.statuses.update",
        Method::PATCH,
        "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/statuses",
    ),
    (
        "devops.labels.list",
        Method::GET,
        "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/labels",
    ),
    (
        "devops.labels.create",
        Method::POST,
        "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/labels",
    ),
    (
        "devops.label.delete",
        Method::DELETE,
        "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/labels/{labelIdOrName}",
    ),
];

/// The routes that list policy evaluations and create, read, list, replace and delete policy
/// configurations.
const POLICY_ROUTES: [(&str, Method, &str); 6] = [
    (
        "devops.evaluations.list",
        Method::GET,
        "/{organization}/{projectId}/_apis/policy/evaluations",
    ),
    (
        "devops.policyConfigurations.create",
        Method::POST,
        "/{organization}/{projectId}/_apis/policy/configurations",
    ),
    (
        "devops.policyConfigurations.list",
        Method::GET,
        "/{organization}/{projectId}/_apis/policy/configurations",
    ),
    (
        "devops.policyConfiguration.get",
        Method::GET,
        "/{organization}/{projectId}/_apis/policy/configurations/{configurationId}",
    ),
    (
        "devops.policyConfiguration.update",
        Method::PUT,
        "/{organization}/{projectId}/_apis/policy/configurations/{configurationId}",
    ),
    (
        "devops.policyConfiguration.delete",
        Method::DELETE,
        "/{organization}/{projectId}/_apis/policy/configurations/{configurationId}",
    ),
];

impl Provider for DevOps {
    fn routes(&self) -> Vec<Route> {
        let mut routes: Vec<_> = [
            (
                "devops.locations",
                Method::OPTIONS,
                "/{organization}/_apis/Location",
            ),
            (
                "devops.coreLocations",
                Method::OPTIONS,
                "/{organization}/_apis/core",
            ),
            ("devops.gitLocations", Method::OPTIONS, "/{organization}/_apis/git"),
            ("devops.policyLocations", Method::OPTIONS, "/{organization}/_apis/policy"),
            (
                "devops.resourceAreas",
                Method::GET,
                "/{organization}/_apis/resourceAreas",
            ),
            (
                "devops.projects.create",
                Method::POST,
                "/{organization}/_apis/projects",
            ),
            (
                "devops.projects.list",
                Method::GET,
                "/{organization}/_apis/projects",
            ),
            (
                "devops.projects.get",
                Method::GET,
                "/{organization}/_apis/projects/{projectId}",
            ),
            (
                "devops.operations.get",
                Method::GET,
                "/{organization}/_apis/operations/{operationId}",
            ),
            ("devops.pullRequest.get", Method::GET,
                "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}"),
            ("devops.pullRequest.byId", Method::GET, "/{organization}/{projectId}/_apis/git/pullRequests/{pullRequestId}"),
            ("devops.pullRequests.byProject", Method::GET, "/{organization}/{projectId}/_apis/git/pullRequests"),
            ("devops.statuses.list", Method::GET,
                "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/statuses"),
            ("devops.iterations.list", Method::GET, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/iterations"),
            ("devops.iteration.get", Method::GET, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/iterations/{iterationId}"),
            ("devops.repositories.create", Method::POST, "/{organization}/{projectId}/_apis/git/repositories"),
            ("devops.repositories.list", Method::GET, "/{organization}/{projectId}/_apis/git/repositories"),
            ("devops.repositories.get", Method::GET, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}"),
            ("devops.refs.list", Method::GET, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/refs"),
            ("devops.refs.update", Method::POST, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/refs"),
            ("devops.pushes.create", Method::POST, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pushes"),
            ("devops.pushes.list", Method::GET, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pushes"),
            ("devops.pushes.get", Method::GET, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pushes/{pushId}"),
            ("devops.commits.get", Method::GET, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/commits/{commitId}"),
            ("devops.items.get", Method::GET, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/items"),
            ("devops.pullRequests.create", Method::POST, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests"),
            ("devops.pullRequests.list", Method::GET, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests"),
            ("devops.reviewers.list", Method::GET, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/reviewers"),
            ("devops.reviewers.create", Method::POST, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/reviewers"),
            ("devops.reviewer.get", Method::GET, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/reviewers/{reviewerId}"),
            ("devops.reviewer.put", Method::PUT, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/reviewers/{reviewerId}"),
            ("devops.reviewer.delete", Method::DELETE, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/reviewers/{reviewerId}"),
            ("devops.threads.get", Method::GET,
                "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/threads"),
            ("devops.threads.create", Method::POST,
                "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/threads"),
            ("devops.thread.get", Method::GET, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/threads/{threadId}"),
            ("devops.thread.update", Method::PATCH, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/threads/{threadId}"),
            ("devops.comments.create", Method::POST, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/threads/{threadId}/comments"),
            ("devops.comment.update", Method::PATCH, "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/threads/{threadId}/comments/{commentId}"),
            ("devops.reviewers.reset", Method::PATCH,
                "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/reviewers"),
            ("devops.reviewer.flag", Method::PATCH,
                "/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/reviewers/{reviewerId}"),
        ]
        .into_iter()
        .chain(extension_asset_routes())
        .chain(PULL_REQUEST_UPDATES.into_iter().chain(git_transport::ROUTES))
        .chain(POLICY_ROUTES)
        .map(|(id, method, path)| Route {
            id,
            method,
            path,
            operation: None,
            host: Host::DevOps,
        })
        .collect();
        routes.extend([Route {
            id: "devops.local.context",
            method: Method::GET,
            host: Host::Portal,
            path: "/api/devops/context/{organization}/{projectId}/{repositoryId}/{pullRequestId}",
            operation: None,
        }]);
        routes.extend(agent::routes().into_iter().chain(pipelines::routes()));
        routes
    }

    fn handle(&self, call: &Call<'_>) -> Response {
        if matches!(
            call.route,
            git_transport::DISCOVERY | git_transport::UPLOAD | git_transport::RECEIVE
        ) {
            return git_transport::handle(self, call);
        }
        if let Some(response) = self.agents.handle(call) {
            return response;
        }
        match call.route {
            "devops.extension.asset"
            | "devops.extension.rootAsset"
            | "devops.extension.nestedAsset" => self.extensions.asset(call),
            "devops.local.context" => match self.scenarios.context(call) {
                Some(mut context) => {
                    context["extensions"] = self.extensions.project_extensions(call);
                    json_response(StatusCode::OK, &context)
                }
                None => error(
                    StatusCode::NOT_FOUND,
                    "LocalScenarioNotFound",
                    "Create a local PR through the Git API, or import a fixture with 'azure-double devops scenario import'.",
                ),
            },
            _ => self.handle_projects(call),
        }
    }

    fn management(&self) -> Vec<Operation> {
        vec![
            scenarios::operation(),
            scenarios::show_operation(),
            extensions::operation(),
            extensions::list_operation(),
            extensions::feature_operation(),
        ]
        .into_iter()
        .chain(agent::operations())
        .chain(pipelines::operations())
        .collect()
    }

    fn unversioned_operations(&self) -> &'static [&'static str] {
        &[
            "devops.scenario.import",
            "devops.extension.install",
            "devops.extension-feature.set",
            "devops.job.queue",
            "devops.task.install",
            "devops.pipeline.create",
            "devops.pipeline.run.complete",
        ]
    }

    fn manage(&self, call: &Manage<'_>) -> Result<Reply, ManagementError> {
        if let Some(reply) = self.agents.manage(call) {
            return reply;
        }
        if let Some(reply) = self.pipelines.manage(&self.projects, call) {
            return reply;
        }
        match call.operation {
            "devops.extension.install" => self.extensions.install(call),
            "devops.extension.list" => Ok(self.extensions.list_managed(call)),
            "devops.extension-feature.set" => self.extensions.set_feature(&self.projects, call),
            "devops.scenario.show" => self.scenarios.show(call),
            "devops.scenario.import" => self.scenarios.import(&self.projects, &self.git, call),
            _ => Err(ManagementError::new(
                StatusCode::NOT_FOUND,
                "UnknownOperation",
                format!("Unknown DevOps management operation '{}'.", call.operation),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use azure_double_ambient::{Randomness, ServiceClock};
    use azure_double_provider::http::{self, Method, StatusCode};
    use azure_double_provider::{
        Bytes, Call, Gate, Host, MANAGEMENT_PREFIX, Manage, Origins, Provider, Request, Response,
    };
    use serde_json::{Map, Value, json};
    use yaml_rust2::YamlLoader;

    use super::{DevOps, scenarios::Scenarios};

    /// The number of yield points to pass, and what to run at the one after them.
    type Hook = (usize, Box<dyn FnOnce()>);

    thread_local! {
        static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    /// The pull request store's yield point: runs the armed request once, when it is due.
    fn interleave() {
        let due = HOOK.with(|hook| {
            let mut hook = hook.borrow_mut();
            match hook.as_mut() {
                Some((0, _then)) => hook.take(),
                Some((pass, _then)) => {
                    *pass -= 1;
                    None
                }
                None => None,
            }
        });
        if let Some((_passed, then)) = due {
            then();
        }
    }

    /// Runs `then` after `pass` yield points of the pull request store. Each write yields before
    /// it reads and again before it publishes.
    fn arm(pass: usize, then: impl FnOnce() + 'static) {
        HOOK.with(|hook| *hook.borrow_mut() = Some((pass, Box::new(then))));
    }

    const PROJECT: [(&str, &str); 1] = [("organization", "contoso")];

    /// Sends one request to the provider and returns the status and the JSON body.
    fn send(
        provider: &DevOps,
        route: &'static str,
        method: Method,
        params: &[(&'static str, &str)],
        body: &Value,
    ) -> (StatusCode, Value) {
        let params: Vec<_> = params
            .iter()
            .map(|(name, value)| (*name, (*value).to_owned()))
            .collect();
        let request: Request = http::Request::builder()
            .method(method)
            .uri("/?api-version=7.1")
            .header("authorization", "Bearer azure-double-local")
            .body(Bytes::from(body.to_string()))
            .expect("the request is valid");
        let origins = Origins::new(vec![(Host::DevOps, "http://devops.test/".to_owned())]);
        let gate = Gate::standard();
        let response: Response =
            provider.handle(&Call::new(route, &params, &request, &origins, &gate));
        let body = serde_json::from_slice(response.body()).unwrap_or(Value::Null);
        (response.status(), body)
    }

    /// A project with a repository whose `topic` branch is at the head of `main`, and an active
    /// pull request from one to the other. Returns the parameters of the pull request's routes.
    fn pull_request(provider: &DevOps) -> Vec<(&'static str, String)> {
        let project = json!({"name": "demo", "capabilities": {
            "versioncontrol": {"sourceControlType": "Git"},
            "processTemplate": {"templateTypeId": "6b724908-ef14-45cf-84f8-768b5384da45"},
        }});
        let (status, created) = send(
            provider,
            "devops.projects.create",
            Method::POST,
            &PROJECT,
            &project,
        );
        assert_eq!(status, StatusCode::ACCEPTED, "{created}");
        let (_status, projects) = send(
            provider,
            "devops.projects.list",
            Method::GET,
            &PROJECT,
            &Value::Null,
        );
        let project = projects["value"][0]["id"]
            .as_str()
            .expect("a project")
            .to_owned();
        let mut params = vec![("organization", "contoso"), ("projectId", project.as_str())];
        let (_status, repository) = send(
            provider,
            "devops.repositories.create",
            Method::POST,
            &params,
            &json!({"name": "repo"}),
        );
        let repository = repository["id"].as_str().expect("a repository").to_owned();
        params.push(("repositoryId", repository.as_str()));
        let zero = "0".repeat(40);
        let (_status, push) = send(
            provider,
            "devops.pushes.create",
            Method::POST,
            &params,
            &json!({
                "refUpdates": [{"name": "refs/heads/main", "oldObjectId": zero}],
                "commits": [{"comment": "First", "changes": [{"changeType": "add",
                    "item": {"path": "/a.txt"},
                    "newContent": {"content": "a", "contentType": "rawtext"}}]}],
            }),
        );
        let head = push["commits"][0]["commitId"].clone();
        send(
            provider,
            "devops.refs.update",
            Method::POST,
            &params,
            &json!([{"name": "refs/heads/topic", "oldObjectId": zero, "newObjectId": head}]),
        );
        let (status, created) = send(
            provider,
            "devops.pullRequests.create",
            Method::POST,
            &params,
            &json!({"title": "Topic", "sourceRefName": "refs/heads/topic",
                "targetRefName": "refs/heads/main"}),
        );
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let number = created["pullRequestId"].to_string();
        params.push(("pullRequestId", number.as_str()));
        params
            .into_iter()
            .map(|(name, value)| (name, value.to_owned()))
            .collect()
    }

    /// The names and heads of the repository's branches, from a pull request's route parameters.
    fn branches(provider: &DevOps, params: &[(&'static str, &str)]) -> Value {
        let (_status, refs) = send(
            provider,
            "devops.refs.list",
            Method::GET,
            &params[..3],
            &Value::Null,
        );
        refs["value"].clone()
    }

    /// Completes the pull request with an abandon arriving after `pass` yield points, and
    /// returns both responses.
    fn complete_as_an_abandon_arrives(
        provider: &Rc<DevOps>,
        params: &[(&'static str, &str)],
        completion: &Value,
        pass: usize,
    ) -> [(StatusCode, Value); 2] {
        let abandoned = Rc::new(RefCell::new(None));
        let (during, result) = (Rc::clone(provider), Rc::clone(&abandoned));
        let owned: Vec<_> = params
            .iter()
            .map(|(name, value)| (*name, (*value).to_owned()))
            .collect();
        arm(pass, move || {
            let params: Vec<_> = owned
                .iter()
                .map(|(name, value)| (*name, value.as_str()))
                .collect();
            *result.borrow_mut() = Some(send(
                &during,
                "devops.pullRequest.update",
                Method::PATCH,
                &params,
                &json!({"status": "abandoned"}),
            ));
        });
        let completed = send(
            provider,
            "devops.pullRequest.update",
            Method::PATCH,
            params,
            completion,
        );
        let abandoned = abandoned.borrow_mut().take().expect("the abandon ran");
        [completed, abandoned]
    }

    /// Pushes a second commit to `topic`, which a completion must then merge, and returns the
    /// completion's body.
    fn push_to_topic(provider: &DevOps, params: &[(&'static str, &str)]) -> Value {
        add_to_topic(provider, params, "/b.txt")
    }

    /// As [`push_to_topic`], adding the file at `path`.
    fn add_to_topic(provider: &DevOps, params: &[(&'static str, &str)], path: &str) -> Value {
        let head = branches(provider, params)[1]["objectId"].clone();
        let (status, push) = send(
            provider,
            "devops.pushes.create",
            Method::POST,
            &params[..3],
            &json!({
                "refUpdates": [{"name": "refs/heads/topic", "oldObjectId": head}],
                "commits": [{"comment": "Second", "changes": [{"changeType": "add",
                    "item": {"path": path},
                    "newContent": {"content": "b", "contentType": "rawtext"}}]}],
            }),
        );
        assert_eq!(status, StatusCode::CREATED, "{push}");
        json!({"status": "completed",
            "lastMergeSourceCommit": {"commitId": push["commits"][0]["commitId"]}})
    }

    fn interleaved() -> Rc<DevOps> {
        let mut provider = DevOps::new(Randomness::from_seed(1));
        provider.scenarios = Scenarios::with_yield_point(ServiceClock::new(), interleave);
        Rc::new(provider)
    }

    /// An abandon that lands between a completion's read and its claim wins: the completion is
    /// refused, and the source branch it would have deleted stays.
    #[test]
    fn a_completion_that_an_abandon_overtakes_keeps_the_source_branch() {
        let provider = interleaved();
        let params = pull_request(&provider);
        let params: Vec<_> = params
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        let before = branches(&provider, &params);
        let completion =
            json!({"status": "completed", "completionOptions": {"deleteSourceBranch": true}});
        let [(completed, body), (abandoned, _)] =
            complete_as_an_abandon_arrives(&provider, &params, &completion, 0);
        assert_eq!(abandoned, StatusCode::OK);
        assert_eq!(completed, StatusCode::CONFLICT, "{body}");
        assert_eq!(branches(&provider, &params), before);
    }

    /// A completion that loses to an abandon merges nothing: every branch stays where it was.
    #[test]
    fn a_completion_that_an_abandon_overtakes_moves_no_branch() {
        let provider = interleaved();
        let params = pull_request(&provider);
        let params: Vec<_> = params
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        let completion = push_to_topic(&provider, &params);
        let before = branches(&provider, &params);
        let [(completed, body), (abandoned, _)] =
            complete_as_an_abandon_arrives(&provider, &params, &completion, 0);
        assert_eq!(abandoned, StatusCode::OK);
        assert_eq!(completed, StatusCode::CONFLICT, "{body}");
        assert_eq!(branches(&provider, &params), before);
    }

    /// Once a completion has claimed the pull request, an abandon is refused and the completion
    /// commits both the target branch and the completed status.
    #[test]
    fn an_abandon_that_arrives_during_a_completion_is_refused() {
        let provider = interleaved();
        let params = pull_request(&provider);
        let params: Vec<_> = params
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        let completion = push_to_topic(&provider, &params);
        let before = branches(&provider, &params);
        // The claim's write yields twice, so the third point is the completed pull request's write.
        let [(completed, body), (abandoned, refusal)] =
            complete_as_an_abandon_arrives(&provider, &params, &completion, 2);
        assert_eq!(abandoned, StatusCode::CONFLICT, "{refusal}");
        assert_eq!(refusal["typeKey"], "PullRequestBeingCompleted");
        assert_eq!(completed, StatusCode::OK, "{body}");
        assert_eq!(body["status"], "completed");
        let after = branches(&provider, &params);
        assert_ne!(after[0], before[0]);
        assert_eq!(after[0]["objectId"], body["lastMergeCommit"]["commitId"]);
    }

    /// An auto-completion claims the pull request too: an abandon that overtakes the update that
    /// sets auto-complete refuses it, and no branch moves.
    #[test]
    fn an_auto_completion_that_an_abandon_overtakes_moves_no_branch() {
        let provider = interleaved();
        let params = pull_request(&provider);
        let params: Vec<_> = params
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        push_to_topic(&provider, &params);
        let before = branches(&provider, &params);
        let (_status, pull_request) = send(
            &provider,
            "devops.pullRequest.get",
            Method::GET,
            &params,
            &Value::Null,
        );
        let completion = json!({"autoCompleteSetBy": {"id": pull_request["createdBy"]["id"]}});
        let [(completed, body), (abandoned, _)] =
            complete_as_an_abandon_arrives(&provider, &params, &completion, 0);
        assert_eq!(abandoned, StatusCode::OK);
        assert_eq!(completed, StatusCode::CONFLICT, "{body}");
        assert_eq!(branches(&provider, &params), before);
    }

    /// A completion that the merge refuses releases the pull request for later writes.
    #[test]
    fn a_refused_completion_releases_the_pull_request() {
        let provider = DevOps::new(Randomness::from_seed(1));
        let params = pull_request(&provider);
        let params: Vec<_> = params
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        push_to_topic(&provider, &params);
        let send_update = |body: Value| {
            send(
                &provider,
                "devops.pullRequest.update",
                Method::PATCH,
                &params,
                &body,
            )
        };
        let before = branches(&provider, &params);
        let (status, body) = send_update(
            json!({"status": "completed", "lastMergeSourceCommit": {"commitId": "f".repeat(40)}}),
        );
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(branches(&provider, &params), before);
        let (status, body) = send_update(json!({"status": "abandoned"}));
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    /// Two writes to the source branch, the second landing before the first one's iteration is
    /// stored, each give the pull request an iteration.
    #[test]
    fn overlapping_source_writes_each_add_an_iteration() {
        let provider = interleaved();
        let params = pull_request(&provider);
        let params: Vec<_> = params
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        let first = branches(&provider, &params)[1]["objectId"].clone();
        let second = Rc::new(RefCell::new(Value::Null));
        let (during, moved) = (Rc::clone(&provider), Rc::clone(&second));
        let owned: Vec<_> = params
            .iter()
            .map(|(name, value)| (*name, (*value).to_owned()))
            .collect();
        arm(0, move || {
            let params: Vec<_> = owned
                .iter()
                .map(|(name, value)| (*name, value.as_str()))
                .collect();
            let completion = add_to_topic(&during, &params, "/c.txt");
            *moved.borrow_mut() = completion["lastMergeSourceCommit"]["commitId"].clone();
        });
        let completion = push_to_topic(&provider, &params);
        let pushed = completion["lastMergeSourceCommit"]["commitId"].clone();
        let (status, iterations) = send(
            &provider,
            "devops.iterations.list",
            Method::GET,
            &params,
            &Value::Null,
        );
        assert_eq!(status, StatusCode::OK, "{iterations}");
        let heads: Vec<_> = iterations["value"]
            .as_array()
            .expect("iterations")
            .iter()
            .map(|iteration| iteration["sourceRefCommit"]["commitId"].clone())
            .collect();
        assert_eq!(heads, [first, pushed, second.borrow().clone()]);
    }

    #[test]
    fn unknown_management_operation_does_not_dispatch_to_import() {
        let provider = DevOps::new(Randomness::new());
        let input = Map::new();
        let origins = Origins::new(Vec::new());
        let result = provider.manage(&Manage {
            operation: "devops.scenario.typo",
            input: &input,
            if_match: None,
            origins: &origins,
        });
        let Err(error) = result else {
            panic!("an unknown operation must fail");
        };
        assert_eq!(error.status, StatusCode::NOT_FOUND);
        assert_eq!(error.code, "UnknownOperation");
    }

    /// The method and path of each route that the operations page's YAML file lists: the code
    /// span of each row's `route`, after its table's `prefix`, without the query string.
    fn documented_routes(yaml: &str) -> Vec<(String, String)> {
        let mut routes = Vec::new();
        for document in YamlLoader::load_from_str(yaml).expect("the YAML file parses") {
            for table in document["tables"]
                .as_hash()
                .expect("the file has tables")
                .values()
            {
                let prefix = table["prefix"].as_str().unwrap_or_default();
                for row in table["rows"].as_vec().expect("a table has rows") {
                    let route = row["route"].as_str().expect("a row has a route");
                    let span = route.split('`').nth(1).expect("a route is a code span");
                    let (method, path) = span.split_once(' ').expect("a method and a path");
                    let path = path.split_once('?').map_or(path, |(path, _query)| path);
                    routes.push((method.to_owned(), format!("{prefix}{path}")));
                }
            }
        }
        routes
    }

    #[test]
    fn the_operations_page_lists_each_route_and_only_registered_routes() {
        let yaml = include_str!("../../../docs/services/azure-devops/operations.yaml");
        let documented = documented_routes(yaml);
        let provider = DevOps::new(Randomness::from_seed(1));
        let routes: Vec<(String, String)> = provider
            .routes()
            .iter()
            .map(|route| (route.method.to_string(), route.path.to_owned()))
            .collect();
        let management: Vec<(String, String)> = provider
            .management()
            .iter()
            .map(|operation| {
                (
                    operation.method.to_string(),
                    format!("{MANAGEMENT_PREFIX}{}", operation.path),
                )
            })
            .collect();
        let missing: Vec<_> = routes
            .iter()
            .filter(|route| !documented.contains(route))
            .collect();
        assert!(
            missing.is_empty(),
            "docs/services/azure-devops/operations.yaml has no entry for these registered routes: {missing:?}"
        );
        let unknown: Vec<_> = documented
            .iter()
            .filter(|route| !routes.contains(route) && !management.contains(route))
            .collect();
        assert!(
            unknown.is_empty(),
            "docs/services/azure-devops/operations.yaml lists these routes, which DevOps doesn't register: {unknown:?}"
        );
    }
}
