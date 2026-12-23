//! Construction of local PRs, their labels, and explicit reviewer assignment and voting.

use azure_double_ambient::ServiceClock;
use azure_double_provider::http::StatusCode;
use azure_double_provider::{Call, Response};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::commits::invalid;
use crate::git::{Repository, actor};
use crate::protocol::{error, identifier, input, service_time, unsupported};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Input {
    title: String,
    description: Option<String>,
    source_ref_name: String,
    target_ref_name: String,
}

pub(crate) fn create(
    repository: &Repository,
    clock: &ServiceClock,
    call: &Call<'_>,
) -> Result<Value, Response> {
    let input: Input = input(call)?;
    if input.title.trim().is_empty()
        || input.title.len() > 4096
        || input
            .description
            .as_ref()
            .is_some_and(|text| text.len() > 16384)
        || input.source_ref_name == input.target_ref_name
    {
        return Err(invalid(
            "A PR needs a nonempty title up to 4096 bytes, an optional description up to 16384 bytes, and distinct source and target branches.",
        ));
    }
    let source = repository
        .refs
        .get(&input.source_ref_name)
        .ok_or_else(|| invalid("The PR source branch does not exist in this repository."))?;
    let target = repository
        .refs
        .get(&input.target_ref_name)
        .ok_or_else(|| invalid("The PR target branch does not exist in this repository."))?;
    let (date, _seconds) = service_time(clock)?;
    let mut value = json!({
        "title": input.title, "sourceRefName": input.source_ref_name, "targetRefName": input.target_ref_name,
        "repository": repository.metadata, "status": "active", "createdBy": actor(), "creationDate": date,
        "lastMergeSourceCommit": { "commitId": source }, "lastMergeTargetCommit": { "commitId": target },
        "reviewers": [],
    });
    if let Some(description) = input.description {
        value["description"] = json!(description);
    }
    Ok(value)
}

pub(crate) fn assign(
    reviewers: &mut Vec<Value>,
    call: &Call<'_>,
    input: &Value,
) -> Result<Value, Response> {
    let inputs = if call.route == "devops.reviewers.create" {
        input
            .as_array()
            .filter(|items| !items.is_empty() && items.len() <= 100)
            .cloned()
            .ok_or_else(|| invalid("Reviewer assignment needs 1 to 100 identity references."))?
    } else {
        vec![input.clone()]
    };
    let mut assigned = Vec::new();
    for input in inputs {
        let fields = input
            .as_object()
            .ok_or_else(|| invalid("A reviewer must be an object."))?;
        if fields
            .keys()
            .any(|name| !matches!(name.as_str(), "id" | "displayName" | "uniqueName" | "vote"))
        {
            return Err(unsupported(
                "Reviewer assignment supports id, displayName, uniqueName and vote only.",
            ));
        }
        let id = call
            .param("reviewerId")
            .or_else(|| input["id"].as_str())
            .ok_or_else(|| invalid("A reviewer ID is required."))?;
        if !identifier(id) || input.get("id").is_some_and(|value| value != id) {
            return Err(invalid(
                "Reviewer IDs must be URL-safe and match the path when supplied.",
            ));
        }
        if input
            .get("displayName")
            .is_some_and(|name| name.as_str().is_none_or(str::is_empty))
            || input
                .get("uniqueName")
                .is_some_and(|name| !name.is_string())
        {
            return Err(invalid(
                "Reviewer displayName and uniqueName must be text; displayName cannot be empty.",
            ));
        }
        if call.route == "devops.reviewers.create" && input.get("vote").is_some() {
            return Err(unsupported(
                "Bulk reviewer assignment takes identity references; set votes through the individual reviewer PUT.",
            ));
        }
        if input
            .get("vote")
            .is_some_and(|vote| !matches!(vote.as_i64(), Some(-10 | -5 | 0 | 5 | 10)))
        {
            return Err(invalid("Reviewer votes must be -10, -5, 0, 5 or 10."));
        }
        let index = reviewers.iter().position(|reviewer| reviewer["id"] == id);
        let mut reviewer = index.map_or_else(|| json!({
            "id": id, "displayName": id, "vote": 0, "isFlagged": false, "isContainer": false,
        }), |index| reviewers[index].clone());
        for field in ["displayName", "uniqueName", "vote"] {
            if let Some(value) = input.get(field) {
                reviewer[field] = value.clone();
            }
        }
        if let Some(index) = index {
            reviewers[index] = reviewer.clone();
        } else {
            reviewers.push(reviewer.clone());
        }
        assigned.push(reviewer);
    }
    Ok(if call.route == "devops.reviewers.create" {
        Value::Array(assigned)
    } else {
        assigned.remove(0)
    })
}

pub(crate) fn reviewer_index(reviewers: &[Value], id: &str) -> Result<usize, Response> {
    reviewers
        .iter()
        .position(|reviewer| reviewer["id"] == id)
        .ok_or_else(|| {
            error(
                StatusCode::NOT_FOUND,
                "ReviewerNotFound",
                "This identity is not a reviewer of this pull request.",
            )
        })
}

/// The labels on the pull request.
pub(crate) fn labels(pull_request: &Value) -> &[Value] {
    pull_request["labels"].as_array().map_or(&[], Vec::as_slice)
}

/// Adds the label a client posts as active, or returns the label whose name matches it without
/// ASCII case.
pub(crate) fn add_label(pull_request: &mut Value, input: &Value) -> Result<Value, Response> {
    if input
        .as_object()
        .is_none_or(|fields| fields.keys().any(|name| name != "name"))
    {
        return Err(unsupported("A new label takes only a name."));
    }
    let name = input["name"]
        .as_str()
        .filter(|name| !name.trim().is_empty())
        .ok_or_else(|| invalid("A label needs a nonempty name."))?;
    if let Some(label) = labels(pull_request)
        .iter()
        .find(|label| same_label(label, name))
    {
        return Ok(label.clone());
    }
    let label = json!({ "name": name, "active": true });
    pull_request
        .as_object_mut()
        .expect("a stored pull request is an object")
        .entry("labels")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .expect("stored labels")
        .push(label.clone());
    Ok(label)
}

/// Removes the label whose name matches the percent-encoded `name` without ASCII case.
pub(crate) fn remove_label(pull_request: &mut Value, name: &str) -> Result<(), Response> {
    let name = percent_encoding::percent_decode_str(name).decode_utf8_lossy();
    let index = labels(pull_request)
        .iter()
        .position(|label| same_label(label, &name))
        .ok_or_else(|| {
            error(
                StatusCode::NOT_FOUND,
                "LabelNotFound",
                "No label on this pull request has this name.",
            )
        })?;
    let labels = pull_request["labels"]
        .as_array_mut()
        .expect("the label was found");
    labels.remove(index);
    if labels.is_empty() {
        pull_request
            .as_object_mut()
            .expect("a stored pull request is an object")
            .remove("labels");
    }
    Ok(())
}

fn same_label(label: &Value, name: &str) -> bool {
    label["name"]
        .as_str()
        .is_some_and(|stored| stored.eq_ignore_ascii_case(name))
}
