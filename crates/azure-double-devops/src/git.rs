//! Stateful repository metadata, branch refs, pushes and commit snapshots.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use azure_double_ambient::{Randomness, ServiceClock};
use azure_double_provider::http::{Method, StatusCode};
use azure_double_provider::{Call, Response};
use azure_double_state::{Precondition, PutRefused, Store};
use serde::Deserialize;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::{Rfc2822, Rfc3339};

use crate::commits::{self, Commit, RefUpdate, ZERO};
use crate::projects::Projects;
use crate::protocol::{
    decoded_query, error, input, json_response, organization_url, paging, project_not_found, query,
    refuse_links, service_time, unsupported,
};
use crate::scenarios::Scenarios;

#[derive(Debug)]
pub(crate) struct Git {
    store: Store<Repository>,
    identifiers: Store<Randomness>,
    clock: ServiceClock,
}

#[derive(Clone, Debug)]
#[cfg_attr(test, derive(Default))]
pub(crate) struct Repository {
    organization: String,
    pub(crate) metadata: Value,
    pub(crate) refs: BTreeMap<String, String>,
    pub(crate) commits: BTreeMap<String, Commit>,
    pub(crate) pushes: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    name: String,
    project: Option<Project>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Project {
    id: String,
}

impl Git {
    pub(crate) fn new(randomness: &Randomness, clock: ServiceClock) -> Self {
        let identifiers = Store::new();
        let _ = identifiers.put(
            "repositories",
            Randomness::from_seed(randomness.seed().wrapping_add(1)),
            Precondition::Absent,
        );
        Self {
            store: Store::new(),
            identifiers,
            clock,
        }
    }

    pub(crate) fn repository(&self, call: &Call<'_>) -> Result<Arc<Repository>, Response> {
        self.store
            .get(&repository_key(call))
            .map(|item| item.value)
            .ok_or_else(|| not_found("RepositoryNotFound"))
    }

    /// The repository at `[organization, project ID, repository ID]`.
    pub(crate) fn at(&self, scope: [Option<&str>; 3]) -> Option<Arc<Repository>> {
        self.store
            .get(&json!(scope).to_string())
            .map(|item| item.value)
    }

    /// Whether the call's repository segment is the ID of a created repository.
    pub(crate) fn holds(&self, call: &Call<'_>) -> bool {
        self.store.get(&repository_key(call)).is_some()
    }

    /// Whether a created repository in `project` other than `id` is named `name`, compared
    /// without ASCII case, or `id` is created under another name.
    pub(crate) fn conflicts(
        &self,
        (organization, project): (&str, &str),
        id: &str,
        name: &str,
    ) -> bool {
        self.store.snapshot().iter().any(|(_key, item)| {
            let metadata = &item.value.metadata;
            let stored = metadata["name"].as_str().expect("repository name");
            item.value.organization == organization
                && metadata["project"]["id"] == project
                && (metadata["id"] == id) != stored.eq_ignore_ascii_case(name)
        })
    }

    /// The ID of the repository named `name` in the call's project, compared without ASCII case,
    /// as repository names are unique that way.
    pub(crate) fn id_by_name(&self, call: &Call<'_>, name: &str) -> Option<String> {
        let organization = call.param("organization")?;
        let project = call.param("projectId")?;
        self.by_name(organization, project, name)
            .map(|(_key, repository)| {
                repository.metadata["id"]
                    .as_str()
                    .expect("repository ID")
                    .to_owned()
            })
    }

    /// The repository named `name` in the project with ID `project`, compared without ASCII case.
    pub(crate) fn by_name(
        &self,
        organization: &str,
        project: &str,
        name: &str,
    ) -> Option<(String, Arc<Repository>)> {
        self.store.snapshot().iter().find_map(|(key, item)| {
            (item.value.organization == organization
                && item.value.metadata["project"]["id"] == project
                && item.value.metadata["name"]
                    .as_str()
                    .is_some_and(|stored| stored.eq_ignore_ascii_case(name)))
            .then(|| (key.to_owned(), Arc::clone(&item.value)))
        })
    }

    pub(crate) fn time(&self) -> Result<(String, i64), Response> {
        service_time(&self.clock)
    }

    /// Serves the repository, ref, push, commit and item routes. The repositories that imported
    /// pull request fixtures name in the call's project list and read like repositories created
    /// through the API, and a ref update can't delete a branch that an active pull request names.
    pub(crate) fn handle(
        &self,
        projects: &Projects,
        scenarios: &Scenarios,
        call: &Call<'_>,
    ) -> Response {
        let organization = call.param("organization").expect("organization");
        let project_id = call.param("projectId").expect("project");
        let Some(project) = projects.metadata(organization, project_id) else {
            return project_not_found();
        };
        if call.request.method() == Method::GET {
            if call.route == "devops.repositories.list" {
                let mut values: Vec<_> = self
                    .store
                    .snapshot()
                    .iter()
                    .filter(|(_key, item)| in_scope(&item.value, call))
                    .map(|(_key, item)| item.value.metadata.clone())
                    .collect();
                for repository in scenarios.repositories(call) {
                    if !values.iter().any(|listed| listed["id"] == repository["id"]) {
                        values.push(repository);
                    }
                }
                return json_response(
                    StatusCode::OK,
                    &json!({ "count": values.len(), "value": values }),
                );
            }
            let repository = self.repository(call);
            if call.route == "devops.repositories.get"
                && repository.is_err()
                && let Some(repository) = scenarios
                    .repositories(call)
                    .into_iter()
                    .find(|repository| repository["id"].as_str() == call.param("repositoryId"))
            {
                return json_response(StatusCode::OK, &repository);
            }
            return match repository.and_then(|repo| read(&repo, call)) {
                Ok(value) => json_response(StatusCode::OK, &value),
                Err(response) => response,
            };
        }
        if call.route == "devops.repositories.create" {
            return match self.create(&project, &scenarios.repositories(call), call) {
                Ok(value) => json_response(StatusCode::CREATED, &value),
                Err(response) => response,
            };
        }
        let in_review = if call.route == "devops.refs.update" {
            scenarios.active_branches(call, None)
        } else {
            BTreeSet::new()
        };
        let key = repository_key(call);
        loop {
            let Some(current) = self.store.get(&key) else {
                return not_found("RepositoryNotFound");
            };
            let mut next = (*current.value).clone();
            let value = match self.change(&mut next, call, &in_review) {
                Ok(value) => value,
                Err(response) => return response,
            };
            if self
                .store
                .put(&key, next, Precondition::Matches(current.version))
                .is_ok()
            {
                scenarios.follow(self, crate::scenarios::scope(call));
                let status = if call.route == "devops.refs.update" {
                    StatusCode::OK
                } else {
                    StatusCode::CREATED
                };
                return json_response(status, &value);
            }
        }
    }

    /// Creates a repository, unless a created or an imported repository in the project has its
    /// name.
    fn create(
        &self,
        project: &Value,
        imported: &[Value],
        call: &Call<'_>,
    ) -> Result<Value, Response> {
        loop {
            let id = self.next_id();
            let repository = create(project, call, &id)?;
            let metadata = repository.metadata.clone();
            let key = json!([call.param("organization"), call.param("projectId"), id]).to_string();
            match self
                .store
                .put_checked(&key, repository, Precondition::Absent, |current| {
                    let name = metadata["name"].as_str().expect("repository name");
                    let taken = |stored: &Value| {
                        stored["name"]
                            .as_str()
                            .is_some_and(|stored| stored.eq_ignore_ascii_case(name))
                    };
                    if imported.iter().any(taken)
                        || current.iter().any(|(_key, item)| {
                            in_scope(&item.value, call) && taken(&item.value.metadata)
                        })
                    {
                        Err(())
                    } else {
                        Ok(())
                    }
                }) {
                Ok(_) => return Ok(metadata),
                Err(PutRefused::Precondition(_)) => {}
                Err(PutRefused::Check(())) => {
                    return Err(error(
                        StatusCode::CONFLICT,
                        "RepositoryAlreadyExists",
                        "A repository with this name already exists in this project.",
                    ));
                }
            }
        }
    }

    fn next_id(&self) -> String {
        loop {
            let current = self
                .identifiers
                .get("repositories")
                .expect("identifiers are initialized");
            let mut next = (*current.value).clone();
            let id = next.next_guid().to_string();
            if self
                .identifiers
                .put("repositories", next, Precondition::Matches(current.version))
                .is_ok()
            {
                return id;
            }
        }
    }

    /// Applies `change` to a copy of the call's repository and stores the copy if the repository
    /// hasn't changed since it was read, retrying otherwise.
    pub(crate) fn modify<T>(
        &self,
        call: &Call<'_>,
        change: impl Fn(&mut Repository) -> Result<T, Response>,
    ) -> Result<T, Response> {
        self.modify_at(&repository_key(call), change)
    }

    /// Applies `change` to the repository stored under `key`, as [`Git::modify`] does.
    pub(crate) fn modify_at<T>(
        &self,
        key: &str,
        change: impl Fn(&mut Repository) -> Result<T, Response>,
    ) -> Result<T, Response> {
        loop {
            let current = self
                .store
                .get(key)
                .ok_or_else(|| not_found("RepositoryNotFound"))?;
            let mut next = (*current.value).clone();
            let result = change(&mut next)?;
            if self
                .store
                .put(key, next, Precondition::Matches(current.version))
                .is_ok()
            {
                return Ok(result);
            }
        }
    }

    fn change(
        &self,
        repository: &mut Repository,
        call: &Call<'_>,
        in_review: &BTreeSet<String>,
    ) -> Result<Value, Response> {
        match call.route {
            "devops.pushes.create" => commits::push(repository, &input(call)?, &self.clock),
            "devops.refs.update" => {
                update_refs(repository, &input::<Vec<RefUpdate>>(call)?, in_review)
            }
            _ => Err(unsupported(call.route)),
        }
    }
}

fn create(project: &Value, call: &Call<'_>, id: &str) -> Result<Repository, Response> {
    let input: Create = input(call)?;
    if input.name.trim().is_empty()
        || input.name.len() > 128
        || input
            .name
            .chars()
            .any(|ch| ch.is_control() || "/\\?#".contains(ch))
    {
        return Err(commits::invalid(
            "A local repository needs a nonempty name up to 128 bytes without URL separators.",
        ));
    }
    if input
        .project
        .is_some_and(|provided| Some(provided.id.as_str()) != project["id"].as_str())
    {
        return Err(commits::invalid(
            "The repository's project ID must match the request's project.",
        ));
    }
    let metadata = json!({
        "id": id, "name": input.name, "project": project,
        "url": repository_url(call, id),
    });
    Ok(Repository {
        organization: call.param("organization").expect("organization").to_owned(),
        metadata,
        refs: BTreeMap::new(),
        commits: BTreeMap::new(),
        pushes: BTreeMap::new(),
    })
}

fn read(repository: &Repository, call: &Call<'_>) -> Result<Value, Response> {
    match call.route {
        "devops.repositories.get" => Ok(repository.metadata.clone()),
        "devops.refs.list" => {
            let filter = decoded_query(call, "filter")?.unwrap_or_default();
            let prefix = format!("refs/{filter}");
            let refs: Vec<_> = repository
                .refs
                .iter()
                .filter(|(name, _id)| filter.is_empty() || name.starts_with(&prefix))
                .map(|(name, id)| json!({ "name": name, "objectId": id }))
                .collect();
            Ok(json!({ "count": refs.len(), "value": refs }))
        }
        "devops.commits.get" => repository
            .commits
            .get(call.param("commitId").expect("commit"))
            .map(|commit| commit.metadata.clone())
            .ok_or_else(|| not_found("CommitNotFound")),
        "devops.pushes.get" => {
            let mut push = repository
                .pushes
                .get(call.param("pushId").expect("push"))
                .cloned()
                .ok_or_else(|| not_found("PushNotFound"))?;
            let count = query(call, "includeCommits")
                .unwrap_or("0")
                .parse::<usize>()
                .ok()
                .filter(|count| *count <= 16)
                .ok_or_else(|| unsupported("includeCommits must be an integer from 0 to 16."))?;
            push["commits"]
                .as_array_mut()
                .expect("push commits")
                .truncate(count);
            match query(call, "includeRefUpdates") {
                None | Some("false") => {
                    push.as_object_mut().expect("push").remove("refUpdates");
                }
                Some("true") => {}
                _ => return Err(unsupported("includeRefUpdates must be a boolean.")),
            }
            Ok(push)
        }
        "devops.pushes.list" => list_pushes(repository, call),
        "devops.items.get" => item(repository, call),
        _ => Err(unsupported(call.route)),
    }
}

/// Lists the repository's pushes newest first, as the Pushes - List sample orders them, from
/// `searchCriteria.fromDate` on, then pages them with `$skip` and `$top`. Pushes carry their ref
/// updates only when `searchCriteria.includeRefUpdates` is true, and never their commits.
fn list_pushes(repository: &Repository, call: &Call<'_>) -> Result<Value, Response> {
    let (skip, top) = paging(call)?;
    let from = decoded_query(call, "searchCriteria.fromDate")?
        .map(|text| {
            date(&text).ok_or_else(|| {
                unsupported("searchCriteria.fromDate must be an RFC 3339 or RFC 2822 date.")
            })
        })
        .transpose()?;
    let include_ref_updates = match query(call, "searchCriteria.includeRefUpdates") {
        None | Some("false") => false,
        Some("true") => true,
        _ => {
            return Err(unsupported(
                "searchCriteria.includeRefUpdates must be a boolean.",
            ));
        }
    };
    refuse_links(call, "Push lists")?;
    let mut pushes: Vec<Value> = repository
        .pushes
        .values()
        .filter(|push| from.is_none_or(|from| push["date"].as_str().and_then(date) >= Some(from)))
        .cloned()
        .collect();
    pushes.sort_by_key(|push| std::cmp::Reverse(push["pushId"].as_u64()));
    let pushes: Vec<Value> = pushes
        .into_iter()
        .skip(skip)
        .take(top)
        .map(|mut push| {
            let fields = push.as_object_mut().expect("push");
            fields.remove("commits");
            if !include_ref_updates {
                fields.remove("refUpdates");
            }
            push
        })
        .collect();
    Ok(json!({ "count": pushes.len(), "value": pushes }))
}

/// Parses an RFC 3339 date, or the RFC 2822 date the released Node client sends for a `Date`.
fn date(text: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(text, &Rfc3339)
        .or_else(|_invalid| OffsetDateTime::parse(text, &Rfc2822))
        .ok()
}

fn item(repository: &Repository, call: &Call<'_>) -> Result<Value, Response> {
    let path =
        decoded_query(call, "path")?.ok_or_else(|| commits::invalid("A file path is required."))?;
    let version = decoded_query(call, "versionDescriptor.version")?;
    let kind = query(call, "versionDescriptor.versionType").unwrap_or("branch");
    let id = match kind {
        "0" | "branch" => {
            let name = version
                .as_deref()
                .or_else(|| repository.metadata["defaultBranch"].as_str())
                .ok_or_else(|| not_found("BranchNotFound"))?;
            let name = if name.starts_with("refs/heads/") {
                name.to_owned()
            } else {
                format!("refs/heads/{name}")
            };
            repository
                .refs
                .get(&name)
                .ok_or_else(|| not_found("BranchNotFound"))?
                .clone()
        }
        "2" | "commit" => {
            version.ok_or_else(|| commits::invalid("A commit version is required."))?
        }
        _ => {
            return Err(unsupported(
                "Item versions support only a branch or commit.",
            ));
        }
    };
    let commit = repository
        .commits
        .get(&id)
        .ok_or_else(|| not_found("CommitNotFound"))?;
    let content = commit
        .files
        .get(&path)
        .ok_or_else(|| not_found("ItemNotFound"))?;
    let encoded = percent_encoding::utf8_percent_encode(&path, percent_encoding::NON_ALPHANUMERIC);
    let mut value = json!({
        "path": path, "objectId": commits::hash("blob", content.as_bytes()), "gitObjectType": "blob",
        "commitId": id, "isFolder": false,
        "url": format!("{}/items?api-version=7.1&path={encoded}&versionDescriptor.versionType=commit&versionDescriptor.version={id}", repository.metadata["url"].as_str().expect("repository URL")),
    });
    match query(call, "includeContent") {
        Some("true") => value["content"] = json!(content.as_ref()),
        None | Some("false") => {}
        _ => return Err(unsupported("includeContent must be a boolean.")),
    }
    Ok(value)
}

fn update_refs(
    repository: &mut Repository,
    updates: &[RefUpdate],
    in_review: &BTreeSet<String>,
) -> Result<Value, Response> {
    if updates.len() != 1 {
        return Err(unsupported(
            "Local ref updates support one branch per request.",
        ));
    }
    let update = &updates[0];
    let new = update
        .new_object_id
        .as_deref()
        .ok_or_else(|| commits::invalid("A ref update needs newObjectId."))?;
    if !commits::object_id(&update.old_object_id) || !commits::object_id(new) {
        return Err(commits::invalid(
            "Ref object IDs must be 40 lowercase hexadecimal digits.",
        ));
    }
    if new == ZERO {
        return delete_ref(repository, update, in_review);
    }
    let previous = repository
        .refs
        .get(&update.name)
        .map_or(ZERO, String::as_str);
    let status = if !commits::branch(&update.name) {
        "invalidRefName"
    } else if previous != update.old_object_id {
        "staleOldObjectId"
    } else if !repository.commits.contains_key(new) {
        "unresolvableToCommit"
    } else if previous != ZERO && !ancestor(repository, previous, new) {
        return Err(unsupported(
            "Non-fast-forward branch updates are outside this Git scenario.",
        ));
    } else {
        repository.refs.insert(update.name.clone(), new.to_owned());
        "succeeded"
    };
    Ok(ref_result(update, new, status))
}

/// Deletes the branch `name` when its head is `expected`, as a ref update with that commit as
/// `oldObjectId` does, including its refusal of the default branch and of the branches in
/// `in_review`. A missing branch, or one that moved, is left as it is.
pub(crate) fn delete_head(
    repository: &mut Repository,
    name: &str,
    expected: &str,
    in_review: &BTreeSet<String>,
) -> Result<(), Response> {
    if repository
        .refs
        .get(name)
        .is_none_or(|head| head != expected)
    {
        return Ok(());
    }
    let update = RefUpdate {
        name: name.to_owned(),
        old_object_id: expected.to_owned(),
        new_object_id: Some(ZERO.to_owned()),
    };
    delete_ref(repository, &update, in_review).map(|_result| ())
}

/// Deletes a branch when `oldObjectId` names its current commit, the compare-and-swap other ref
/// updates use. A missing branch reports `succeededNonExistentRef`, which the `GitRefUpdateStatus`
/// enumeration describes as a successful delete of a ref that doesn't exist. `in_review` holds
/// the branches that active pull requests name, which stay.
fn delete_ref(
    repository: &mut Repository,
    update: &RefUpdate,
    in_review: &BTreeSet<String>,
) -> Result<Value, Response> {
    if update.old_object_id == ZERO {
        return Err(unsupported(
            "A ref update with both oldObjectId and newObjectId all zeros is outside this Git scenario.",
        ));
    }
    if let Some(branch) = kept(repository, &update.name, in_review) {
        return Err(unsupported(&format!(
            "Deleting {branch} is outside this Git scenario."
        )));
    }
    let status = if commits::branch(&update.name) {
        match repository.refs.get(&update.name) {
            None => "succeededNonExistentRef",
            Some(head) if *head != update.old_object_id => "staleOldObjectId",
            Some(_head) => {
                repository.refs.remove(&update.name);
                "succeeded"
            }
        }
    } else {
        "invalidRefName"
    };
    Ok(ref_result(update, ZERO, status))
}

/// The branch `name` described as one that stays when it is the repository's default branch or
/// one of the branches active pull requests name in `in_review`.
pub(crate) fn kept(
    repository: &Repository,
    name: &str,
    in_review: &BTreeSet<String>,
) -> Option<&'static str> {
    if repository.metadata["defaultBranch"].as_str() == Some(name) {
        Some("the repository's default branch")
    } else if in_review.contains(name) {
        Some("a branch that an active pull request names as its source or target")
    } else {
        None
    }
}

fn ref_result(update: &RefUpdate, new: &str, status: &str) -> Value {
    json!({ "count": 1, "value": [{
        "name": update.name, "oldObjectId": update.old_object_id, "newObjectId": new,
        "updateStatus": status, "success": status.starts_with("succeeded"),
    }] })
}

/// Whether `old` is `new` or one of its ancestors through any parent.
pub(crate) fn ancestor(repository: &Repository, old: &str, new: &str) -> bool {
    walk(repository, new, Some(old)).contains(old)
}

/// The commit `id` and its ancestors through every parent.
pub(crate) fn ancestors<'a>(repository: &'a Repository, id: &'a str) -> BTreeSet<&'a str> {
    walk(repository, id, None)
}

/// The stored commits in `tips` and their ancestors through every parent, without entering the
/// commits in `stop`.
pub(crate) fn reach<'a>(
    repository: &'a Repository,
    tips: impl IntoIterator<Item = &'a str>,
    stop: &BTreeSet<&str>,
) -> BTreeSet<&'a str> {
    let mut seen = BTreeSet::new();
    let mut pending: Vec<&str> = tips.into_iter().collect();
    while let Some(id) = pending.pop() {
        if stop.contains(id) {
            continue;
        }
        if let Some((id, commit)) = repository.commits.get_key_value(id)
            && seen.insert(id.as_str())
        {
            pending.extend(
                commit.metadata["parents"]
                    .as_array()
                    .expect("a commit has parents")
                    .iter()
                    .map(|parent| parent.as_str().expect("a parent is an ID")),
            );
        }
    }
    seen
}

/// The commits reachable from `id` through every parent, stopping once `until` is reached.
fn walk<'a>(repository: &'a Repository, id: &'a str, until: Option<&str>) -> BTreeSet<&'a str> {
    let mut seen = BTreeSet::new();
    let mut pending = vec![id];
    while let Some(id) = pending.pop() {
        if until == Some(id) {
            seen.insert(id);
            break;
        }
        if seen.insert(id)
            && let Some(commit) = repository.commits.get(id)
        {
            pending.extend(
                commit.metadata["parents"]
                    .as_array()
                    .expect("a commit has parents")
                    .iter()
                    .map(|parent| parent.as_str().expect("a parent is an ID")),
            );
        }
    }
    seen
}

/// The REST URL of the repository `id` in the call's project.
pub(crate) fn repository_url(call: &Call<'_>, id: &str) -> String {
    format!(
        "{}{}/_apis/git/repositories/{id}",
        organization_url(call),
        call.param("projectId").expect("project")
    )
}

fn in_scope(repository: &Repository, call: &Call<'_>) -> bool {
    Some(repository.organization.as_str()) == call.param("organization")
        && repository.metadata["project"]["id"].as_str() == call.param("projectId")
}

fn repository_key(call: &Call<'_>) -> String {
    json!([
        call.param("organization"),
        call.param("projectId"),
        call.param("repositoryId")
    ])
    .to_string()
}

fn not_found(kind: &str) -> Response {
    error(
        StatusCode::NOT_FOUND,
        kind,
        "The requested Git object does not exist in this organization, project and repository.",
    )
}

pub(crate) fn actor() -> Value {
    json!({ "id": "00000000-0000-4000-8000-000000000001", "displayName": "Local Author", "uniqueName": "author@example.test" })
}
