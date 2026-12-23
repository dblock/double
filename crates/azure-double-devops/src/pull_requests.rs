//! Construction and updates of local PRs, their labels, and explicit reviewer assignment and
//! voting.

use std::collections::BTreeSet;

use azure_double_ambient::ServiceClock;
use azure_double_provider::http::StatusCode;
use azure_double_provider::{Call, Response};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::commits::{Stamp, invalid};
use crate::git::{Git, Repository, actor};
use crate::merges;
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

/// The iteration `id` of `pull_request` at the repository's current branch heads, created at
/// `date`, or none when its source branch doesn't exist. `commonRefCommit` is the merge base, left
/// out when the branches have none or more than one.
pub(crate) fn iteration(
    repository: &Repository,
    pull_request: &Value,
    id: u64,
    date: &str,
) -> Option<Value> {
    let head = |field: &str| {
        let name = pull_request[field]
            .as_str()
            .expect("a pull request names its branches");
        repository.refs.get(name)
    };
    let source = head("sourceRefName")?;
    let mut iteration = json!({
        "id": id, "sourceRefCommit": { "commitId": source }, "createdDate": date,
    });
    if let Some(target) = head("targetRefName") {
        iteration["targetRefCommit"] = json!({ "commitId": target });
        if let Ok(base) = merges::merge_base(repository, source, target) {
            iteration["commonRefCommit"] = json!({ "commitId": base });
        }
    }
    Some(iteration)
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

/// `GitCommitRef` in the published Git specification, with the field a merge commit names.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MergeCommit {
    commit_id: String,
}

impl MergeCommit {
    /// Whether the commit ID is a 40-digit hexadecimal object ID.
    pub(crate) fn is_valid(&self) -> bool {
        self.commit_id.len() == 40 && self.commit_id.bytes().all(|byte| byte.is_ascii_hexdigit())
    }
}

/// `GitPullRequestCompletionOptions` in the published Git specification, with the fields a fixture
/// or an update names.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CompletionOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    merge_strategy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delete_source_branch: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    transition_work_items: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    merge_commit_message: Option<String>,
}

/// `GitPullRequestMergeStrategy` in the published Git specification, from 1.
const MERGE_STRATEGIES: [&str; 4] = ["noFastForward", "squash", "rebase", "rebaseMerge"];

impl CompletionOptions {
    /// Whether the merge strategy, if any, is one the specification names.
    pub(crate) fn is_valid(&self) -> bool {
        self.merge_strategy
            .as_deref()
            .is_none_or(|strategy| MERGE_STRATEGIES.contains(&strategy))
    }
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

/// The status an update sets, from its `PullRequestStatus` name or number, if it sets one.
pub(crate) fn new_status(input: &Value) -> Result<Option<&'static str>, Response> {
    let Some(status) = input.get("status") else {
        return Ok(None);
    };
    match (status.as_str(), status.as_u64()) {
        (Some("active"), _) | (_, Some(1)) => Ok(Some("active")),
        (Some("abandoned"), _) | (_, Some(2)) => Ok(Some("abandoned")),
        (Some("completed"), _) | (_, Some(3)) => Ok(Some("completed")),
        _ => Err(unsupported(
            "A pull request update sets status active, abandoned or completed.",
        )),
    }
}

/// Applies an update's status, completion options and auto-complete, and returns the commit that
/// a completion names as `lastMergeSourceCommit`. Completion merges separately, through
/// [`complete`]. Pull Requests - Update lists status, title, description, completionOptions,
/// mergeOptions, autoCompleteSetBy.id and targetRefName as the fields it changes, so the commit
/// only checks a completion and isn't stored.
pub(crate) fn update(
    pull_request: &mut Value,
    input: &Value,
    now: &str,
) -> Result<Option<String>, Response> {
    if input.as_object().is_none_or(|fields| {
        fields.is_empty()
            || fields.keys().any(|name| {
                !matches!(
                    name.as_str(),
                    "status" | "lastMergeSourceCommit" | "completionOptions" | "autoCompleteSetBy"
                )
            })
            || (fields.contains_key("autoCompleteSetBy") && fields.contains_key("status"))
    }) {
        return Err(unsupported(
            "A pull request update supports status, completionOptions, autoCompleteSetBy without status, and lastMergeSourceCommit with status completed only.",
        ));
    }
    if let Some(identity) = input.get("autoCompleteSetBy") {
        set_auto_complete(pull_request, identity)?;
    }
    let status = new_status(input)?;
    let commit = input
        .get("lastMergeSourceCommit")
        .map(|commit| {
            if status != Some("completed") {
                return Err(unsupported(
                    "lastMergeSourceCommit is accepted only with status completed, as the commit the target branch must contain.",
                ));
            }
            serde_json::from_value::<MergeCommit>(commit.clone())
                .ok()
                .filter(MergeCommit::is_valid)
                .map(|commit| commit.commit_id)
                .ok_or_else(|| {
                    invalid("lastMergeSourceCommit takes a 40-digit hexadecimal commitId.")
                })
        })
        .transpose()?;
    if let Some(options) = input.get("completionOptions") {
        pull_request["completionOptions"] = json!(completion_options(options)?);
    }
    if let Some(status) = status {
        pull_request["status"] = json!(status);
        let fields = pull_request
            .as_object_mut()
            .expect("a stored pull request is an object");
        if status == "active" {
            fields.remove("closedDate");
        } else {
            fields.insert("closedDate".to_owned(), json!(now));
        }
    }
    Ok(commit)
}

/// Sets auto-complete to the creator or reviewer `identity` names by ID, or clears it for the
/// empty GUID, which the Azure CLI sends to cancel auto-complete.
fn set_auto_complete(pull_request: &mut Value, identity: &Value) -> Result<(), Response> {
    let id = identity
        .as_object()
        .and_then(|fields| fields.get("id"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            unsupported("autoCompleteSetBy takes an identity with an id, or the empty GUID to cancel auto-complete.")
        })?;
    let fields = pull_request
        .as_object_mut()
        .expect("a stored pull request is an object");
    if id == "00000000-0000-0000-0000-000000000000" {
        fields.remove("autoCompleteSetBy");
        return Ok(());
    }
    let known = std::iter::once(&fields["createdBy"])
        .chain(fields["reviewers"].as_array().into_iter().flatten())
        .find(|known| known["id"] == id)
        .ok_or_else(|| {
            unsupported("autoCompleteSetBy names only the pull request's creator or one of its reviewers here, because the double has no identity directory.")
        })?;
    let mut setter = json!({ "id": id, "displayName": known["displayName"] });
    if let Some(unique) = known.get("uniqueName") {
        setter["uniqueName"] = unique.clone();
    }
    fields.insert("autoCompleteSetBy".to_owned(), setter);
    Ok(())
}

/// Completes a pull request in its Git repository, merging `commit`, or the pull request's own
/// `lastMergeSourceCommit` when the update names none, with its completion options when the target
/// branch doesn't contain it, and returns the merge fields the pull request gains. `others` holds
/// the branches that other active pull requests name, which a completion doesn't delete.
pub(crate) fn complete(
    git: &Git,
    call: &Call<'_>,
    pull_request: &Value,
    commit: Option<String>,
    others: &BTreeSet<String>,
    now: &Stamp,
) -> Result<Value, Response> {
    git.repository(call).map_err(|_missing| {
        unsupported(
            "Completing a pull request needs its Git repository, and this one was imported without one.",
        )
    })?;
    let commit = commit
        .or_else(|| {
            pull_request["lastMergeSourceCommit"]["commitId"]
                .as_str()
                .map(str::to_owned)
        })
        .ok_or_else(|| {
            unsupported(
                "Completing a pull request needs lastMergeSourceCommit, the source commit it merges.",
            )
        })?;
    git.modify(call, |repository| {
        merges::complete(repository, pull_request, &commit, others, now)
    })
}

/// Completion options from their names, or the merge strategy's `GitPullRequestMergeStrategy`
/// number, which the released client sends.
fn completion_options(input: &Value) -> Result<CompletionOptions, Response> {
    let mut input = input.clone();
    if let Some(number) = input["mergeStrategy"].as_u64() {
        let name = usize::try_from(number)
            .ok()
            .and_then(|number| MERGE_STRATEGIES.get(number.checked_sub(1)?))
            .ok_or_else(merge_strategy_refusal)?;
        input["mergeStrategy"] = json!(name);
    }
    let options: CompletionOptions = serde_json::from_value(input).map_err(|why| {
        unsupported(&format!(
            "completionOptions takes mergeStrategy, deleteSourceBranch, transitionWorkItems and mergeCommitMessage only: {why}"
        ))
    })?;
    if !options.is_valid() {
        return Err(merge_strategy_refusal());
    }
    Ok(options)
}

fn merge_strategy_refusal() -> Response {
    invalid("The mergeStrategy is noFastForward, squash, rebase or rebaseMerge.")
}
