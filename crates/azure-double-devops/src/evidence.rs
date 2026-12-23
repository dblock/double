//! Seeded pull request evidence: iterations, statuses, and policy evaluations.
//!
//! The shapes follow `GitPullRequestIteration`, `GitPullRequestStatus`, and
//! `PolicyEvaluationRecord` in the published Azure DevOps REST specification.

use azure_double_provider::ManagementError;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::protocol::identifier;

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
    iteration_id: u32,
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
        if statuses.iter().any(|status| {
            !ids.contains(&status.iteration_id)
                || !STATUS_STATES.contains(&status.state.as_str())
                || status.context.name.is_empty()
        }) {
            return Err(ManagementError::invalid_input(format!(
                "Each status needs a seeded iterationId, a context name, and a state of {}.",
                STATUS_STATES.join(", ")
            )));
        }
        if statuses.iter().any(|status| {
            status
                .target_url
                .as_deref()
                .is_some_and(|url| !url.starts_with("https://") && !url.starts_with("http://"))
                || status
                    .created_by
                    .as_ref()
                    .is_some_and(|identity| !identity.is_named())
                || status.creation_date.as_deref().is_some_and(|date| {
                    time::OffsetDateTime::parse(
                        date,
                        &time::format_description::well_known::Rfc3339,
                    )
                    .is_err()
                })
        }) {
            return Err(ManagementError::invalid_input(
                "A status targetUrl must be an absolute http or https URL, its createdBy a named identity, and its creationDate an RFC 3339 time.",
            ));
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
