//! Branch policy configurations of a project, for the policy types the double serves.
//!
//! The shapes follow `PolicyConfiguration` in the published Azure DevOps policy specification.

use azure_double_ambient::ServiceClock;
use azure_double_provider::http::StatusCode;
use azure_double_provider::{Bytes, Call, Response};
use azure_double_state::{Precondition, Store};
use serde_json::{Map, Value, json};

use crate::commits::{hash, invalid};
use crate::git::actor;
use crate::protocol::{
    decoded_query, error, identifier, input, json_response, organization_url, service_time,
    unsupported,
};

/// The policy type that counts approving votes.
pub(crate) const MINIMUM_REVIEWERS: &str = "fa4e907d-c16b-4a4c-9dfa-4906e5d171dd";
/// The policy type that checks a pull request status.
pub(crate) const STATUS: &str = "cbdc66da-9728-4af8-aada-9a5a32e4a226";
/// The served policy types and their display names.
const TYPES: [(&str, &str); 2] = [
    (MINIMUM_REVIEWERS, "Minimum number of reviewers"),
    (STATUS, "Status"),
];
/// The fields of a `PolicyConfiguration` a client may send. The service sets the ones other than
/// `isEnabled`, `isBlocking`, `type` and `settings`, so a configuration read back can be sent again.
const FIELDS: &[&str] = &[
    "isEnabled",
    "isBlocking",
    "type",
    "settings",
    "id",
    "revision",
    "url",
    "createdBy",
    "createdDate",
    "isDeleted",
    "_links",
];
/// The minimum-reviewer settings the double serves, and the ones it accepts only as `false`.
const REVIEWER_SETTINGS: &[&str] = &[
    "minimumApproverCount",
    "creatorVoteCounts",
    "allowDownvotes",
];
const REVIEWER_RESETS: &[&str] = &[
    "resetOnSourcePush",
    "resetRejectionsOnSourcePush",
    "requireVoteOnLastIteration",
    "requireVoteOnEachIteration",
    "blockLastPusherVote",
];
/// The status settings the double serves, and the ones it accepts only when empty or `false`.
const STATUS_SETTINGS: &[&str] = &[
    "statusName",
    "statusGenre",
    "defaultDisplayName",
    "policyApplicability",
    "invalidateOnSourceUpdate",
];
const STATUS_UNSET: &[&str] = &["authorId", "filenamePatterns"];

#[derive(Debug)]
pub(crate) struct Policies {
    /// Each configuration, under `{organization}/{projectId}/{id}`. A deleted one stays, marked
    /// `isDeleted`, so that its ID isn't given out again.
    store: Store<Value>,
    clock: ServiceClock,
}

impl Policies {
    pub(crate) fn new(clock: ServiceClock) -> Self {
        Self {
            store: Store::new(),
            clock,
        }
    }

    pub(crate) fn handle(&self, call: &Call<'_>) -> Response {
        let result = match call.route {
            "devops.policyConfigurations.create" => self.create(call),
            "devops.policyConfigurations.list" => self.list(call),
            "devops.policyConfiguration.get" => self.get(call).map(|(_key, value)| value),
            "devops.policyConfiguration.update" => self.update(call),
            "devops.policyConfiguration.delete" => self.delete(call),
            _ => unreachable!("lib.rs routes only policy configuration calls here"),
        };
        match result {
            Ok(Value::Null) => {
                let mut response = Response::new(Bytes::new());
                *response.status_mut() = StatusCode::NO_CONTENT;
                response
            }
            Ok(value) => json_response(StatusCode::OK, &with_url(value, call)),
            Err(response) => response,
        }
    }

    /// The enabled configurations of the call's project whose scope names the pull request's
    /// repository and target branch, by ID.
    pub(crate) fn applicable(&self, call: &Call<'_>, pull_request: &Value) -> Vec<Value> {
        let repository = &pull_request["repository"]["id"];
        self.configurations(
            call.param("organization").expect("organization"),
            call.param("projectId").expect("project"),
        )
        .into_iter()
        .filter(|configuration| {
            configuration["isEnabled"] == true
                && configuration["settings"]["scope"]
                    .as_array()
                    .expect("a stored scope is an array")
                    .iter()
                    .any(|scope| {
                        scope["refName"] == pull_request["targetRefName"]
                            && (scope["repositoryId"].is_null()
                                || scope["repositoryId"] == *repository)
                    })
        })
        .collect()
    }

    /// The evaluations of a pull request created through the API in the call's project: one per
    /// [applicable](Self::applicable) configuration. `statuses` holds all the pull request's
    /// statuses, and `current` tells those of its latest iteration. Each evaluation follows the
    /// pull request's current reviewers and statuses, so a vote, a status or a new iteration
    /// changes it at once.
    pub(crate) fn evaluate(
        &self,
        call: &Call<'_>,
        pull_request: &Value,
        statuses: &[Value],
        current: &dyn Fn(&Value) -> bool,
    ) -> Vec<Value> {
        let organization = call.param("organization").expect("organization");
        let project = call.param("projectId").expect("project");
        let repository = pull_request["repository"]["id"]
            .as_str()
            .unwrap_or_default();
        let number = &pull_request["pullRequestId"];
        self.applicable(call, pull_request)
            .into_iter()
            .map(|configuration| {
                let settings = &configuration["settings"];
                let status = if configuration["type"]["id"] == MINIMUM_REVIEWERS {
                    reviewers_status(settings, pull_request)
                } else {
                    status_status(settings, statuses, current)
                };
                let id = evaluation_id(&format!(
                    "{organization}/{project}/{repository}/{number}/{}",
                    configuration["id"]
                ));
                json!({
                    "evaluationId": id,
                    "artifactId": format!("vstfs:///CodeReview/CodeReviewId/{project}/{number}"),
                    "status": status,
                    "configuration": with_url(configuration, call),
                })
            })
            .collect()
    }

    /// The configurations of the project that aren't deleted, by ID.
    fn configurations(&self, organization: &str, project: &str) -> Vec<Value> {
        let prefix = format!("{organization}/{project}/");
        let mut values: Vec<Value> = self
            .store
            .snapshot()
            .iter()
            .filter(|(key, item)| key.starts_with(&prefix) && item.value["isDeleted"] == false)
            .map(|(_key, item)| (*item.value).clone())
            .collect();
        values.sort_by_key(|value| value["id"].as_u64());
        values
    }

    /// Stores a new configuration with the next ID of the project, counting deleted ones.
    fn create(&self, call: &Call<'_>) -> Result<Value, Response> {
        let body: Value = input(call)?;
        let (kind, mut value) = configuration(&body)?;
        let (date, _seconds) = service_time(&self.clock)?;
        let prefix = prefix(call);
        value["type"] = kind;
        value["isDeleted"] = json!(false);
        value["revision"] = json!(1);
        value["createdBy"] = actor();
        value["createdDate"] = json!(date);
        loop {
            let id = self
                .store
                .snapshot()
                .iter()
                .filter(|(key, _item)| key.starts_with(&prefix))
                .filter_map(|(_key, item)| item.value["id"].as_u64())
                .max()
                .unwrap_or(0)
                + 1;
            if i32::try_from(id).is_err() {
                return Err(unsupported(
                    "The local policy configuration ID range is exhausted.",
                ));
            }
            value["id"] = json!(id);
            let key = format!("{prefix}{id}");
            if self
                .store
                .put(&key, value.clone(), Precondition::Absent)
                .is_ok()
            {
                return Ok(value);
            }
        }
    }

    fn list(&self, call: &Call<'_>) -> Result<Value, Response> {
        if decoded_query(call, "scope")?.is_some() {
            return Err(unsupported(
                "Policy configurations are listed for the whole project, without the legacy scope.",
            ));
        }
        let kind = decoded_query(call, "policyType")?;
        let values: Vec<Value> = self
            .configurations(
                call.param("organization").expect("organization"),
                call.param("projectId").expect("project"),
            )
            .into_iter()
            .filter(|value| {
                kind.as_ref()
                    .is_none_or(|kind| value["type"]["id"] == **kind)
            })
            .map(|value| with_url(value, call))
            .collect();
        Ok(json!({ "count": values.len(), "value": values }))
    }

    /// The stored key and configuration the call names, unless it is deleted.
    fn get(&self, call: &Call<'_>) -> Result<(String, Value), Response> {
        let id = call
            .param("configurationId")
            .expect("the route captures a configuration");
        let key = format!("{}{id}", prefix(call));
        self.store
            .get(&key)
            .map(|item| (*item.value).clone())
            .filter(|value| value["isDeleted"] == false)
            .map(|value| (key, value))
            .ok_or_else(|| {
                error(
                    StatusCode::NOT_FOUND,
                    "PolicyConfigurationNotFound",
                    "No policy configuration has this ID in the project.",
                )
            })
    }

    /// Replaces `isEnabled`, `isBlocking` and `settings`, keeping the type, and counts a revision.
    fn update(&self, call: &Call<'_>) -> Result<Value, Response> {
        let body: Value = input(call)?;
        let (kind, fields) = configuration(&body)?;
        self.write(call, |value| {
            if value["type"]["id"] != kind["id"] {
                return Err(invalid(
                    "A policy configuration keeps its type; create a configuration for another type.",
                ));
            }
            for field in ["isEnabled", "isBlocking", "settings"] {
                value[field] = fields[field].clone();
            }
            value["revision"] = json!(value["revision"].as_u64().unwrap_or(1) + 1);
            Ok(())
        })
    }

    fn delete(&self, call: &Call<'_>) -> Result<Value, Response> {
        self.write(call, |value| {
            value["isDeleted"] = json!(true);
            Ok(())
        })?;
        Ok(Value::Null)
    }

    fn write(
        &self,
        call: &Call<'_>,
        change: impl Fn(&mut Value) -> Result<(), Response>,
    ) -> Result<Value, Response> {
        loop {
            let (key, mut value) = self.get(call)?;
            let version = self
                .store
                .get(&key)
                .expect("the configuration was read")
                .version;
            change(&mut value)?;
            if self
                .store
                .put(&key, value.clone(), Precondition::Matches(version))
                .is_ok()
            {
                return Ok(value);
            }
        }
    }
}

/// How a minimum-reviewer configuration evaluates: rejected while a reviewer votes to wait or
/// reject, unless the settings allow downvotes; approved once enough reviewers approve, with or
/// without suggestions, counting the creator only when `creatorVoteCounts` allows it; queued
/// otherwise.
fn reviewers_status(settings: &Value, pull_request: &Value) -> &'static str {
    let reviewers = pull_request["reviewers"]
        .as_array()
        .expect("stored reviewers");
    let vote = |reviewer: &Value| reviewer["vote"].as_i64().unwrap_or_default();
    if settings["allowDownvotes"] != true && reviewers.iter().any(|reviewer| vote(reviewer) < 0) {
        return "rejected";
    }
    let creator = &pull_request["createdBy"]["id"];
    let approvals = reviewers
        .iter()
        .filter(|reviewer| settings["creatorVoteCounts"] == true || reviewer["id"] != *creator)
        .filter(|reviewer| vote(reviewer) >= 5)
        .count();
    let minimum = settings["minimumApproverCount"]
        .as_u64()
        .expect("a stored minimum is a positive count");
    if u64::try_from(approvals).is_ok_and(|approvals| approvals >= minimum) {
        "approved"
    } else {
        "queued"
    }
}

/// How a Status configuration evaluates from the latest status whose context name and genre match
/// its `statusName` and `statusGenre`: approved when it succeeded, not applicable when it says so
/// or, for a conditional policy, when none is posted, rejected when it failed or reported an
/// error, and queued otherwise. With `invalidateOnSourceUpdate`, only the latest iteration's
/// statuses count, so a new iteration queues the policy until a status is posted for it.
fn status_status(
    settings: &Value,
    statuses: &[Value],
    current: &dyn Fn(&Value) -> bool,
) -> &'static str {
    let genre = settings["statusGenre"].as_str().unwrap_or_default();
    let mut matching = statuses.iter().rev().filter(|status| {
        status["context"]["name"] == settings["statusName"]
            && status["context"]["genre"].as_str().unwrap_or_default() == genre
    });
    let posted = matching.clone().next().is_some();
    let latest = if settings["invalidateOnSourceUpdate"] == true {
        matching.find(|status| current(status))
    } else {
        matching.next()
    };
    match latest.and_then(|status| status["state"].as_str()) {
        Some("succeeded") => "approved",
        Some("notApplicable") => "notApplicable",
        Some("failed" | "error") => "rejected",
        None if settings["policyApplicability"] == 1 && !posted => "notApplicable",
        _ => "queued",
    }
}

/// A GUID-shaped evaluation ID that `seed` fixes, so a pull request keeps one evaluation per
/// configuration.
fn evaluation_id(seed: &str) -> String {
    let hex = hash("evaluation", seed.as_bytes());
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

fn prefix(call: &Call<'_>) -> String {
    format!(
        "{}/{}/",
        call.param("organization").expect("organization"),
        call.param("projectId").expect("project")
    )
}

fn with_url(mut value: Value, call: &Call<'_>) -> Value {
    if let Some(id) = value["id"].as_u64() {
        value["url"] = json!(format!(
            "{}{}/_apis/policy/configurations/{id}",
            organization_url(call),
            call.param("projectId").expect("project")
        ));
    }
    value
}

/// The type reference and the `isEnabled`, `isBlocking` and `settings` of a configuration a
/// client sends, with each scope's `matchKind` spelled as the service returns it.
fn configuration(input: &Value) -> Result<(Value, Value), Response> {
    let fields = input
        .as_object()
        .ok_or_else(|| invalid("A policy configuration must be an object."))?;
    if fields.keys().any(|name| !FIELDS.contains(&name.as_str())) {
        return Err(unsupported(
            "A policy configuration takes isEnabled, isBlocking, type and settings; the double sets the other fields.",
        ));
    }
    let id = input["type"]["id"]
        .as_str()
        .ok_or_else(|| invalid("A policy configuration needs a type with an id."))?;
    let (id, name) = TYPES
        .iter()
        .find(|(known, _name)| known.eq_ignore_ascii_case(id))
        .ok_or_else(|| {
            unsupported(&format!(
                "The double serves only the policy types {}.",
                TYPES
                    .map(|(id, name)| format!("{name} ({id})"))
                    .join(" and ")
            ))
        })?;
    if !input["isEnabled"].is_boolean() || !input["isBlocking"].is_boolean() {
        return Err(invalid(
            "A policy configuration needs isEnabled and isBlocking booleans.",
        ));
    }
    let mut settings = input["settings"]
        .as_object()
        .cloned()
        .ok_or_else(|| invalid("A policy configuration needs settings."))?;
    let scope = scope(settings.get("scope"))?;
    settings.insert("scope".to_owned(), scope);
    if *id == MINIMUM_REVIEWERS {
        reviewer_settings(&settings)?;
    } else {
        status_settings(&settings)?;
    }
    Ok((
        json!({ "id": id, "displayName": name }),
        json!({
            "isEnabled": input["isEnabled"], "isBlocking": input["isBlocking"],
            "settings": settings,
        }),
    ))
}

/// The branches a configuration applies to: each one names a full ref and an optional
/// repository, which `null` leaves as every repository of the project.
fn scope(input: Option<&Value>) -> Result<Value, Response> {
    let items = input
        .and_then(Value::as_array)
        .filter(|items| !items.is_empty())
        .ok_or_else(|| invalid("A policy configuration's settings need a nonempty scope array."))?;
    let mut scope = Vec::new();
    for item in items {
        let fields = item
            .as_object()
            .ok_or_else(|| invalid("Each scope entry must be an object."))?;
        if fields
            .keys()
            .any(|name| !matches!(name.as_str(), "refName" | "matchKind" | "repositoryId"))
            || !fields.contains_key("refName")
        {
            return Err(unsupported(
                "Each scope entry needs a refName, and takes only refName, matchKind and repositoryId.",
            ));
        }
        let ref_name = item["refName"]
            .as_str()
            .filter(|name| name.starts_with("refs/heads/") && name.len() > "refs/heads/".len())
            .ok_or_else(|| {
                invalid("A scope refName must be a full branch name like refs/heads/main.")
            })?;
        match item["matchKind"].as_str() {
            Some(kind) if kind.eq_ignore_ascii_case("exact") => {}
            Some(kind)
                if kind.eq_ignore_ascii_case("prefix")
                    || kind.eq_ignore_ascii_case("defaultBranch") =>
            {
                return Err(unsupported(
                    "The double matches scope branches exactly only.",
                ));
            }
            _ => {
                return Err(invalid(
                    "A scope matchKind is exact, prefix or defaultBranch.",
                ));
            }
        }
        let repository = &item["repositoryId"];
        if !repository.is_null() && !repository.as_str().is_some_and(identifier) {
            return Err(invalid("A scope repositoryId is a repository ID or null."));
        }
        scope
            .push(json!({ "refName": ref_name, "matchKind": "Exact", "repositoryId": repository }));
    }
    Ok(Value::Array(scope))
}

fn reviewer_settings(settings: &Map<String, Value>) -> Result<(), Response> {
    check_settings(settings, REVIEWER_SETTINGS, REVIEWER_RESETS)?;
    if settings
        .get("minimumApproverCount")
        .and_then(Value::as_i64)
        .is_none_or(|count| count < 1 || i32::try_from(count).is_err())
        || ["creatorVoteCounts", "allowDownvotes"]
            .iter()
            .any(|name| settings.get(*name).is_some_and(|value| !value.is_boolean()))
    {
        return Err(invalid(
            "The minimum-reviewer policy needs a positive minimumApproverCount, and creatorVoteCounts and allowDownvotes are booleans.",
        ));
    }
    Ok(())
}

fn status_settings(settings: &Map<String, Value>) -> Result<(), Response> {
    check_settings(settings, STATUS_SETTINGS, STATUS_UNSET)?;
    let text = |name: &str| settings.get(name).is_none_or(Value::is_string);
    if settings
        .get("statusName")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
        || !text("statusGenre")
        || !text("defaultDisplayName")
        || settings
            .get("invalidateOnSourceUpdate")
            .is_some_and(|value| !value.is_boolean())
    {
        return Err(invalid(
            "The status policy needs a nonempty statusName, statusGenre and defaultDisplayName are text, and invalidateOnSourceUpdate is a boolean.",
        ));
    }
    match settings.get("policyApplicability") {
        None | Some(Value::Null) => Ok(()),
        Some(value) if value == 0 || value == 1 => Ok(()),
        Some(_) => Err(invalid(
            "The status policy's policyApplicability is 0 or null to apply by default, or 1 to apply once a status is posted.",
        )),
    }
}

/// Refuses settings other than `scope`, `known`, and `unset` ones that are empty or `false`.
fn check_settings(
    settings: &Map<String, Value>,
    known: &[&str],
    unset: &[&str],
) -> Result<(), Response> {
    for (name, value) in settings {
        let empty = match value {
            Value::Null => true,
            Value::Bool(set) => !set,
            Value::String(text) => text.is_empty(),
            Value::Array(items) => items.is_empty(),
            _ => false,
        };
        if name != "scope"
            && !known.contains(&name.as_str())
            && !(unset.contains(&name.as_str()) && empty)
        {
            return Err(unsupported(&format!(
                "The double serves the settings {} of this policy type, and accepts {} only when they are empty or false.",
                known.join(", "),
                unset.join(", ")
            )));
        }
    }
    Ok(())
}
