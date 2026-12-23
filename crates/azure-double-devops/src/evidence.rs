//! Pull request evidence: seeded iterations and policy evaluations, and seeded or posted statuses.
//!
//! The shapes follow `GitPullRequestIteration`, `GitPullRequestStatus`, and
//! `PolicyEvaluationRecord` in the published Azure DevOps REST specification.

use azure_double_provider::http::StatusCode;
use azure_double_provider::{ManagementError, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::commits::invalid;
use crate::protocol::{error, identifier, unsupported};

/// `GitStatusState` in the published Git specification.
const STATUS_STATES: &[&str] = &[
    "notSet",
    "pending",
    "succeeded",
    "failed",
    "error",
    "notApplicable",
];
/// `PolicyEvaluationStatus` in the published policy specification.
const EVALUATION_STATUSES: &[&str] = &[
    "queued",
    "running",
    "approved",
    "rejected",
    "notApplicable",
    "broken",
];

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Iteration {
    id: u32,
    source_ref_commit: Commit,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Commit {
    commit_id: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Status {
    #[serde(skip_serializing_if = "Option::is_none")]
    iteration_id: Option<u32>,
    state: String,
    context: Context,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    created_by: Option<Identity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    creation_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    updated_date: Option<String>,
}

impl Status {
    /// Why the status can't be stored on a pull request with the iterations `ids`, if it can't.
    fn refusal(&self, ids: &[u32]) -> Option<String> {
        if self
            .iteration_id
            .is_some_and(|iteration| !ids.contains(&iteration))
            || !STATUS_STATES.contains(&self.state.as_str())
            || self.context.name.is_empty()
        {
            return Some(format!(
                "Each status needs a context name, a state of {}, and, when it has an iterationId, the ID of a seeded iteration.",
                STATUS_STATES.join(", ")
            ));
        }
        let not_rfc3339 = |date: &Option<String>| {
            date.as_deref().is_some_and(|date| {
                time::OffsetDateTime::parse(date, &time::format_description::well_known::Rfc3339)
                    .is_err()
            })
        };
        (self
            .target_url
            .as_deref()
            .is_some_and(|url| !url.starts_with("https://") && !url.starts_with("http://"))
            || self
                .created_by
                .as_ref()
                .is_some_and(|identity| !identity.is_named())
            || not_rfc3339(&self.creation_date)
            || not_rfc3339(&self.updated_date))
        .then(|| {
            "A status targetUrl must be an absolute http or https URL, its createdBy a named identity, and its creationDate and updatedDate RFC 3339 times.".to_owned()
        })
    }
}

/// The `NewStatus` fields, in the camel case a client sends.
const NEW_STATUS_FIELDS: &[&str] = &[
    "state",
    "context",
    "iterationId",
    "description",
    "targetUrl",
];

/// The fields a client posts to create a status. The released client sends `state` as the
/// `GitStatusState` number, which counts the states in `STATUS_STATES` order from 0.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NewStatus {
    state: Value,
    context: Context,
    iteration_id: Option<u32>,
    description: Option<String>,
    target_url: Option<String>,
}

/// `IdentityRef` in the published specification, with the fields a fixture names.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Identity {
    pub(crate) id: String,
    pub(crate) display_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) unique_name: Option<String>,
}

impl Identity {
    /// Whether the identity has an ID of letters, digits, hyphens or underscores and a name.
    pub(crate) fn is_named(&self) -> bool {
        identifier(&self.id) && !self.display_name.is_empty()
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Context {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    genre: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Evaluation {
    #[serde(rename = "evaluationId")]
    id: String,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    configuration: Option<Configuration>,
    #[serde(skip_serializing_if = "Option::is_none")]
    context: Option<serde_json::Map<String, Value>>,
}

/// `PolicyConfiguration` in the published policy specification: the policy an evaluation checks.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Configuration {
    id: u32,
    #[serde(default = "first_revision")]
    revision: u32,
    is_enabled: bool,
    is_blocking: bool,
    #[serde(default)]
    is_deleted: bool,
    #[serde(rename = "type")]
    kind: PolicyType,
    #[serde(default)]
    settings: serde_json::Map<String, Value>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PolicyType {
    id: String,
    display_name: String,
}

const fn first_revision() -> u32 {
    1
}

/// The evidence one fixture seeds for its pull request, stored in the shapes the reads return.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Evidence {
    pub(crate) iterations: Vec<Value>,
    pub(crate) statuses: Vec<Value>,
    pub(crate) evaluations: Vec<Value>,
}

impl Evidence {
    /// Checks a fixture's evidence for the pull request `pull_request` in `project`.
    pub(crate) fn new(
        iterations: &[Iteration],
        statuses: &[Status],
        evaluations: &[Evaluation],
        (project, pull_request): (&str, u32),
    ) -> Result<Self, ManagementError> {
        let mut ids: Vec<u32> = Vec::new();
        for iteration in iterations {
            let commit = &iteration.source_ref_commit.commit_id;
            if iteration.id == 0
                || ids.contains(&iteration.id)
                || commit.len() != 40
                || !commit.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                return Err(ManagementError::invalid_input(
                    "Iterations need distinct positive IDs and a 40-digit hexadecimal sourceRefCommit.commitId.",
                ));
            }
            ids.push(iteration.id);
        }
        if let Some(refusal) = statuses.iter().find_map(|status| status.refusal(&ids)) {
            return Err(ManagementError::invalid_input(refusal));
        }
        let mut evaluation_ids: Vec<&str> = Vec::new();
        for evaluation in evaluations {
            if !identifier(&evaluation.id)
                || evaluation_ids.contains(&evaluation.id.as_str())
                || !EVALUATION_STATUSES.contains(&evaluation.status.as_str())
                || evaluation
                    .configuration
                    .as_ref()
                    .is_some_and(|configuration| {
                        configuration.id == 0
                            || !identifier(&configuration.kind.id)
                            || configuration.kind.display_name.is_empty()
                    })
            {
                return Err(ManagementError::invalid_input(format!(
                    "Policy evaluations need distinct evaluationId values and a status of {}. A configuration needs a positive id and a type with an id and a displayName.",
                    EVALUATION_STATUSES.join(", ")
                )));
            }
            evaluation_ids.push(&evaluation.id);
        }
        let artifact = format!("vstfs:///CodeReview/CodeReviewId/{project}/{pull_request}");
        Ok(Self {
            iterations: iterations.iter().map(to_value).collect(),
            statuses: statuses
                .iter()
                .zip(1..)
                .map(|(status, id): (_, u32)| {
                    let mut value = to_value(status);
                    value["id"] = json!(id);
                    value
                })
                .collect(),
            evaluations: evaluations
                .iter()
                .map(|evaluation| {
                    let mut value = to_value(evaluation);
                    value["artifactId"] = json!(artifact);
                    value
                })
                .collect(),
        })
    }

    /// The fixture fields that seed this evidence, ready to import again, or none when it seeds
    /// nothing.
    pub(crate) fn export(&self) -> Option<Value> {
        if self == &Self::default() {
            return None;
        }
        let without = |values: &[Value], field: &str| -> Vec<Value> {
            values
                .iter()
                .map(|value| {
                    let mut value = value.clone();
                    value
                        .as_object_mut()
                        .expect("evidence is stored as objects")
                        .remove(field);
                    value
                })
                .collect()
        };
        Some(json!({
            "iterations": self.iterations,
            "statuses": without(&self.statuses, "id"),
            "policyEvaluations": without(&self.evaluations, "artifactId"),
        }))
    }

    /// Appends the status a client posts, numbered one more than the highest status ID the pull
    /// request holds, and returns it. An `iterationId` must name one of `iterations`.
    pub(crate) fn add_status(
        &mut self,
        input: Value,
        created_by: Identity,
        iterations: &[Value],
        now: &str,
    ) -> Result<Value, Response> {
        let unknown = |value: &Value, known: &[&str]| {
            value
                .as_object()
                .is_some_and(|fields| fields.keys().any(|name| !known.contains(&name.as_str())))
        };
        if unknown(&input, NEW_STATUS_FIELDS) || unknown(&input["context"], &["name", "genre"]) {
            return Err(unsupported(
                "A new status takes state, context {name, genre}, iterationId, description and targetUrl only.",
            ));
        }
        let input: NewStatus = serde_json::from_value(input).map_err(|why| {
            invalid(&format!(
                "A new status needs a state and a context with a name, with fields of their published types: {why}"
            ))
        })?;
        let state = match &input.state {
            Value::String(name) => name.clone(),
            Value::Number(number) => number
                .as_u64()
                .and_then(|index| STATUS_STATES.get(usize::try_from(index).ok()?))
                .map_or_else(String::new, |name| (*name).to_owned()),
            _ => String::new(),
        };
        let status = Status {
            iteration_id: input.iteration_id,
            state,
            context: input.context,
            description: input.description,
            target_url: input.target_url,
            created_by: Some(created_by),
            creation_date: Some(now.to_owned()),
            updated_date: Some(now.to_owned()),
        };
        let ids: Vec<u32> = iterations
            .iter()
            .filter_map(|iteration| u32::try_from(iteration["id"].as_u64()?).ok())
            .collect();
        if let Some(refusal) = status.refusal(&ids) {
            return Err(invalid(&refusal));
        }
        let id = self
            .statuses
            .iter()
            .filter_map(|status| status["id"].as_u64())
            .max()
            .unwrap_or(0)
            + 1;
        let mut value = to_value(&status);
        value["id"] = json!(id);
        self.statuses.push(value.clone());
        Ok(value)
    }

    /// Removes the statuses that a JSON Patch document's `remove` operations name by
    /// `/{statusId}`, or none of them when one names no status.
    pub(crate) fn remove_statuses(&mut self, input: &Value) -> Result<(), Response> {
        let operations = input
            .as_array()
            .filter(|operations| !operations.is_empty())
            .ok_or_else(|| unsupported("The statuses update takes a nonempty JSON Patch array."))?;
        let mut ids = Vec::new();
        for operation in operations {
            let removal = operation.as_object().is_some_and(|fields| {
                operation["op"] == "remove"
                    && fields.iter().all(|(name, value)| {
                        matches!(name.as_str(), "op" | "path")
                            || (matches!(name.as_str(), "from" | "value") && value.is_null())
                    })
            });
            let id = operation["path"]
                .as_str()
                .and_then(|path| path.strip_prefix('/'))
                .and_then(|id| id.parse::<u64>().ok())
                .filter(|_id| removal)
                .ok_or_else(|| {
                    unsupported(
                        "The statuses update supports only remove operations whose path is /{statusId}.",
                    )
                })?;
            if !self.statuses.iter().any(|status| status["id"] == id) {
                return Err(error(
                    StatusCode::NOT_FOUND,
                    "StatusNotFound",
                    "No status on this pull request has this ID, so no status was removed.",
                ));
            }
            ids.push(id);
        }
        self.statuses
            .retain(|status| !ids.iter().any(|id| status["id"] == *id));
        Ok(())
    }

    /// The evaluations on `artifact`, leaving out the ones that don't apply unless asked for.
    pub(crate) fn evaluations<'a>(
        &'a self,
        artifact: &'a str,
        include_not_applicable: bool,
    ) -> impl Iterator<Item = &'a Value> {
        self.evaluations.iter().filter(move |evaluation| {
            evaluation["artifactId"] == artifact
                && (include_not_applicable || evaluation["status"] != "notApplicable")
        })
    }
}

fn to_value(fixture: &impl Serialize) -> Value {
    serde_json::to_value(fixture).expect("fixture types serialize to JSON")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evidence(fixture: &Value) -> Result<Evidence, ManagementError> {
        let parse = |field: &str| fixture[field].clone();
        Evidence::new(
            &serde_json::from_value::<Vec<Iteration>>(parse("iterations")).expect("iterations"),
            &serde_json::from_value::<Vec<Status>>(parse("statuses")).expect("statuses"),
            &serde_json::from_value::<Vec<Evaluation>>(parse("policyEvaluations"))
                .expect("evaluations"),
            ("project-one", 7),
        )
    }

    #[test]
    fn refuses_a_status_on_an_iteration_the_fixture_does_not_seed() {
        let fixture = json!({
            "iterations": [{ "id": 1, "sourceRefCommit": { "commitId": "a".repeat(40) } }],
            "statuses": [{ "iterationId": 2, "state": "pending", "context": { "name": "build" } }],
            "policyEvaluations": [],
        });
        evidence(&fixture).expect_err("the fixture is refused");
    }

    #[test]
    fn refuses_states_and_statuses_outside_the_published_enumerations() {
        let iterations = json!([{ "id": 1, "sourceRefCommit": { "commitId": "a".repeat(40) } }]);
        let state = json!({
            "iterations": iterations,
            "statuses": [{ "iterationId": 1, "state": "passed", "context": { "name": "build" } }],
            "policyEvaluations": [],
        });
        let status = json!({
            "iterations": iterations, "statuses": [],
            "policyEvaluations": [{ "evaluationId": "evaluation-one", "status": "done" }],
        });
        evidence(&state).expect_err("the fixture is refused");
        evidence(&status).expect_err("the fixture is refused");
    }

    #[test]
    fn ties_evaluations_to_the_pull_request_artifact_and_round_trips() {
        let fixture = json!({
            "iterations": [{ "id": 1, "sourceRefCommit": { "commitId": "a".repeat(40) } }],
            "statuses": [{ "iterationId": 1, "state": "succeeded", "context": { "name": "build", "genre": "ci" } }],
            "policyEvaluations": [
                { "evaluationId": "evaluation-one", "status": "approved" },
                { "evaluationId": "evaluation-two", "status": "notApplicable" },
            ],
        });
        let seeded = evidence(&fixture).expect("valid evidence");
        let artifact = "vstfs:///CodeReview/CodeReviewId/project-one/7";
        assert_eq!(seeded.evaluations(artifact, false).count(), 1);
        assert_eq!(seeded.evaluations(artifact, true).count(), 2);
        assert_eq!(
            seeded
                .evaluations("vstfs:///CodeReview/CodeReviewId/project-one/8", true)
                .count(),
            0
        );
        assert_eq!(seeded.export(), Some(fixture));
    }
}
