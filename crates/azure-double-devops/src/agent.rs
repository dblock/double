//! Self-hosted agent pools: registration, the listener's OAuth token, sessions, job messages,
//! and the job's timeline, logs and completion event, as the released Azure Pipelines agent
//! 5.282.0 sends them. See docs/services/azure-devops/agents.md.

mod jobs;
mod registration;
mod reports;

use registration::{locations, pools};
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;

use azure_double_ambient::{Randomness, ServiceClock};
use azure_double_provider::http::header::{AUTHORIZATION, WWW_AUTHENTICATE};
use azure_double_provider::http::{HeaderValue, Method, StatusCode};
use azure_double_provider::{
    Call, Host, Manage, ManagementError, Operation, Reply, Response, Route,
};
use serde_json::{Map, Value, json};

use crate::protocol::{basic_marker, error, service_time};
use crate::shared::Shared;

const POOL_ID: u64 = 1;
const TOKEN_LIFETIME: i64 = 3600;
/// The one personal access token the agent routes accept, so a real one is never taken.
const MARKER: &str = "azure-double-local";
/// How long a renewal locks a job request for its agent.
const LOCK_SECONDS: i64 = 300;
/// How far ahead of the service clock an agent's client assertion may start.
const CLOCK_SKEW_SECONDS: i64 = 300;

/// The routes the agent and its worker call.
pub(crate) fn routes() -> Vec<Route> {
    [
        (
            "devops.agent.connectionData",
            Method::GET,
            "/{organization}/_apis/connectionData",
        ),
        (
            "devops.agent.locations",
            Method::OPTIONS,
            "/{organization}/_apis/",
        ),
        (
            "devops.agent.token",
            Method::POST,
            "/{organization}/_apis/oauth2/token",
        ),
        (
            "devops.agent.pools",
            Method::GET,
            "/{organization}/_apis/distributedtask/pools",
        ),
        (
            "devops.agent.agents.list",
            Method::GET,
            "/{organization}/_apis/distributedtask/pools/{poolId}/agents",
        ),
        (
            "devops.agent.agents.add",
            Method::POST,
            "/{organization}/_apis/distributedtask/pools/{poolId}/agents",
        ),
        (
            "devops.agent.sessions.create",
            Method::POST,
            "/{organization}/_apis/distributedtask/pools/{poolId}/sessions",
        ),
        (
            "devops.agent.sessions.delete",
            Method::DELETE,
            "/{organization}/_apis/distributedtask/pools/{poolId}/sessions/{sessionId}",
        ),
        (
            "devops.agent.messages.get",
            Method::GET,
            "/{organization}/_apis/distributedtask/pools/{poolId}/messages",
        ),
        (
            "devops.agent.messages.delete",
            Method::DELETE,
            "/{organization}/_apis/distributedtask/pools/{poolId}/messages/{messageId}",
        ),
        (
            "devops.agent.requests.update",
            Method::PATCH,
            "/{organization}/_apis/distributedtask/pools/{poolId}/jobrequests/{requestId}",
        ),
        (
            "devops.agent.tasks.get",
            Method::GET,
            "/{organization}/_apis/distributedtask/tasks/{taskId}",
        ),
        (
            "devops.agent.tasks.zip",
            Method::GET,
            "/{organization}/_apis/distributedtask/tasks/{taskId}/{versionString}",
        ),
    ]
    .into_iter()
    .chain(reports::ROUTES)
    .map(|(id, method, path)| Route {
        id,
        method,
        path,
        operation: None,
        host: Host::DevOps,
    })
    .collect()
}

#[derive(Debug)]
pub(crate) struct Agents {
    store: Shared<Database>,
    clock: ServiceClock,
}

#[derive(Clone, Debug)]
struct Database {
    randomness: Randomness,
    next: u64,
    organizations: BTreeMap<String, Organization>,
}

#[derive(Clone, Debug, Default)]
struct Organization {
    id: String,
    agents: BTreeMap<u64, Agent>,
    tokens: BTreeMap<String, Grant>,
    sessions: BTreeMap<String, u64>,
    jobs: BTreeMap<u64, Job>,
    tasks: BTreeMap<String, Arc<Vec<u8>>>,
}

#[derive(Clone, Debug)]
struct Agent {
    record: Value,
    client_id: String,
    modulus: Vec<u8>,
    exponent: Vec<u8>,
}

/// A token the organization issued, refused from `expires` on, in service time.
#[derive(Clone, Copy, Debug)]
struct Grant {
    holder: Holder,
    expires: i64,
}

impl Grant {
    fn new(holder: Holder, now: i64) -> Self {
        Self {
            holder,
            expires: now + TOKEN_LIFETIME,
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Holder {
    Listener(u64),
    Job(u64),
}

#[derive(Clone, Debug)]
struct Job {
    project: String,
    plan: String,
    timeline: String,
    id: String,
    step: String,
    script: String,
    agent: Option<u64>,
    delivered: bool,
    acknowledged: bool,
    token: Option<String>,
    result: Option<String>,
    feed: Vec<String>,
    records: BTreeMap<String, Value>,
    logs: BTreeMap<u64, Arc<String>>,
}

impl Job {
    fn summary(&self, request: u64) -> Map<String, Value> {
        let records: Vec<_> = self.records.values().cloned().collect();
        let log: String = self.logs.values().map(|text| text.as_str()).collect();
        let state = match (&self.result, self.delivered) {
            (Some(_), _) => "completed",
            (None, true) => "inProgress",
            (None, false) => "queued",
        };
        json!({
            "requestId": request,
            "jobId": self.id,
            "planId": self.plan,
            "timelineId": self.timeline,
            "script": self.script,
            "state": state,
            "result": self.result,
            "feed": self.feed,
            "records": records,
            "log": log,
        })
        .as_object()
        .expect("a job is an object")
        .clone()
    }
}

impl Database {
    fn guid(&mut self) -> String {
        self.randomness.next_guid().to_string()
    }

    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn organization(&mut self, name: &str) -> &mut Organization {
        if !self.organizations.contains_key(name) {
            let id = self.guid();
            self.organizations.insert(
                name.to_owned(),
                Organization {
                    id,
                    ..Organization::default()
                },
            );
        }
        self.organizations.get_mut(name).expect("inserted above")
    }
}

enum Caller {
    Basic,
    Token(Holder),
}

impl Agents {
    pub(crate) fn new(randomness: Randomness, clock: ServiceClock) -> Self {
        let store = Shared::new(Database {
            randomness,
            next: 0,
            organizations: BTreeMap::new(),
        });
        Self { store, clock }
    }

    fn update<T>(&self, change: impl Fn(&mut Database) -> T) -> T {
        match self.store.try_update(|db| Ok::<T, Infallible>(change(db))) {
            Ok(out) => out,
            Err(never) => match never {},
        }
    }

    fn read<T>(&self, organization: &str, view: impl FnOnce(&Organization) -> T) -> Option<T> {
        self.store.read().organizations.get(organization).map(view)
    }

    /// Answers a call to one of [`routes`], or `None` when the route isn't one of them.
    pub(crate) fn handle(&self, call: &Call<'_>) -> Option<Response> {
        let route = call.route.strip_prefix("devops.agent.")?;
        let organization = call.param("organization").expect("every route captures it");
        if route == "token" {
            return Some(self.token(call, organization));
        }
        let caller = match self.caller(call, organization) {
            Ok(caller) => caller,
            Err(response) => return Some(response),
        };
        let response = match (route, caller) {
            ("connectionData", _) => self.connection_data(call, organization),
            ("locations", _) => locations(),
            ("pools", _) => pools(call),
            ("agents.list", _) => self.list_agents(call, organization),
            ("agents.add", Caller::Basic) => self.add_agent(call, organization),
            ("tasks.get" | "tasks.zip", _) => self.task(call, organization),
            (_, Caller::Token(Holder::Listener(agent))) => match route {
                "sessions.create" => self.create_session(call, organization, agent),
                "sessions.delete" => self.delete_session(call, organization, agent),
                "messages.get" => self.message(call, organization, agent),
                "messages.delete" => self.acknowledge(call, organization, agent),
                "requests.update" => self.update_request(call, organization, agent),
                _ => forbidden(),
            },
            (_, Caller::Token(Holder::Job(request))) if call.param("planId").is_some() => {
                self.job_call(route, call, organization, request)
            }
            _ => forbidden(),
        };
        Some(response)
    }

    fn caller(&self, call: &Call<'_>, organization: &str) -> Result<Caller, Response> {
        let header = call
            .request
            .headers()
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if basic_marker(header, MARKER) {
            return Ok(Caller::Basic);
        }
        if let Some(token) = header.strip_prefix("Bearer ")
            && let Some(Some(grant)) =
                self.read(organization, |org| org.tokens.get(token.trim()).copied())
            && service_time(&self.clock).is_ok_and(|(_, now)| now < grant.expires)
        {
            return Ok(Caller::Token(grant.holder));
        }
        let mut response = error(
            StatusCode::UNAUTHORIZED,
            "UnauthorizedRequestException",
            "Send the fictional personal access token 'azure-double-local' with Basic authentication, or a token this organization issued. Never send a real token.",
        );
        response
            .headers_mut()
            .append(WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        response.headers_mut().append(
            WWW_AUTHENTICATE,
            HeaderValue::from_static("Basic realm=\"Azure Double\""),
        );
        Err(response)
    }

    pub(crate) fn manage(&self, call: &Manage<'_>) -> Option<Result<Reply, ManagementError>> {
        let organization = call.text("organization").unwrap_or_default();
        Some(match call.operation {
            "devops.job.queue" => self.queue(call, organization),
            "devops.job.show" => self.show(call, organization),
            "devops.task.install" => self.install(call, organization),
            _ => return None,
        })
    }
}

pub(crate) fn operations() -> Vec<Operation> {
    jobs::operations()
}

fn bad_request(message: &str) -> Response {
    error(StatusCode::BAD_REQUEST, "InvalidRequest", message)
}

fn forbidden() -> Response {
    error(
        StatusCode::FORBIDDEN,
        "AccessDeniedException",
        "This token doesn't grant this request.",
    )
}

#[cfg(test)]
mod tests {
    use azure_double_ambient::{Randomness, ServiceClock};

    use super::{Agents, Holder};

    #[test]
    fn the_same_seed_issues_different_access_tokens() {
        let token = || {
            Agents::new(Randomness::from_seed(42), ServiceClock::new())
                .grant("contoso", Holder::Listener(1), 0)
                .expect("the operating system has random bytes")
        };
        assert_ne!(token(), token());
    }
}
