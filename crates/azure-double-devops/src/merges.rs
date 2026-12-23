//! Pull request completion: the merge strategies of `GitPullRequestMergeStrategy` over a three-way
//! merge of whole files.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use azure_double_provider::Response;
use azure_double_provider::http::StatusCode;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::commits::{self, Draft, Stamp};
use crate::git::{Repository, ancestor, ancestors, delete_head};
use crate::protocol::{error, unsupported};

type Files = BTreeMap<String, Arc<str>>;

/// Completes `pull_request` in `repository` and returns the merge fields it gains. When the target
/// branch already contains `last`, its `lastMergeSourceCommit`, nothing merges and the target head
/// is the merge commit. Otherwise `last` must be the source branch's head, and the merge strategy,
/// by default `noFastForward`, moves the target branch. With `deleteSourceBranch`, the source
/// branch is then deleted unless it is in `in_review`.
pub(crate) fn complete(
    repository: &mut Repository,
    pull_request: &Value,
    last: &str,
    in_review: &BTreeSet<String>,
    now: &Stamp,
) -> Result<Value, Response> {
    let branch = |field: &str| {
        pull_request[field]
            .as_str()
            .expect("a pull request names its branches")
    };
    let (source, target) = (branch("sourceRefName"), branch("targetRefName"));
    let head = |repository: &Repository, name: &str| {
        repository.refs.get(name).cloned().ok_or_else(|| {
            unsupported("Completing a pull request whose source or target branch no longer exists is not supported.")
        })
    };
    let target_head = head(repository, target)?;
    let mut merged = target_head.clone();
    let mut merged_source = last.to_owned();
    let mut fields = json!({});
    if !ancestor(repository, last, &target_head) {
        if head(repository, source)? != last {
            return Err(error(
                StatusCode::CONFLICT,
                "StaleLastMergeSourceCommit",
                "lastMergeSourceCommit isn't the head of the source branch. Read the source branch and complete the pull request with its head.",
            ));
        }
        merged = merge(repository, pull_request, (last, &target_head), now)?;
        repository.refs.insert(target.to_owned(), merged.clone());
        merged_source = head(repository, source)?;
        fields["lastMergeSourceCommit"] = json!({ "commitId": last });
    }
    let commit = &repository.commits[&merged].metadata;
    fields["mergeStatus"] = json!("succeeded");
    fields["completionQueueTime"] = json!(now.date);
    fields["lastMergeTargetCommit"] = json!({ "commitId": target_head });
    fields["lastMergeCommit"] = json!({
        "commitId": merged, "author": commit["author"], "committer": commit["committer"],
        "comment": commit["comment"], "url": commit["url"],
    });
    if pull_request["completionOptions"]["deleteSourceBranch"] == true {
        delete_head(repository, source, &merged_source, in_review)?;
    }
    Ok(fields)
}

/// Merges the source head into the target head with the pull request's strategy and returns the
/// target branch's new head. A rebase also moves the source branch to the rebased commits.
fn merge(
    repository: &mut Repository,
    pull_request: &Value,
    (source, target): (&str, &str),
    now: &Stamp,
) -> Result<String, Response> {
    let base = merge_base(repository, source, target)?;
    let strategy = pull_request["completionOptions"]["mergeStrategy"]
        .as_str()
        .unwrap_or("noFastForward");
    let short = |field: &str| {
        let name = pull_request[field]
            .as_str()
            .expect("a pull request names its branches");
        name.strip_prefix("refs/heads/").unwrap_or(name).to_owned()
    };
    let message = pull_request["completionOptions"]["mergeCommitMessage"]
        .as_str()
        .filter(|message| !message.is_empty())
        .map_or_else(
            || {
                format!(
                    "Merge pull request {} from {} into {}",
                    pull_request["pullRequestId"],
                    short("sourceRefName"),
                    short("targetRefName")
                )
            },
            str::to_owned,
        );
    if strategy != "rebase" && message.len() > 4096 {
        return Err(unsupported(
            "A merge commit message is limited to 4096 bytes, like a pushed commit's comment.",
        ));
    }
    let merged = match strategy {
        "squash" | "noFastForward" => {
            let files = three_way(
                snapshot(repository, &base),
                snapshot(repository, target),
                snapshot(repository, source),
            )?;
            let mut parents = vec![target.to_owned()];
            if strategy == "noFastForward" {
                parents.push(source.to_owned());
            }
            create(repository, files, parents, &message, now)?
        }
        _ => {
            let rebased = if base == target {
                source.to_owned()
            } else {
                rebase(repository, (&base, source, target), now)?
            };
            let name = pull_request["sourceRefName"]
                .as_str()
                .expect("a source branch");
            repository.refs.insert(name.to_owned(), rebased.clone());
            if strategy == "rebase" {
                rebased
            } else {
                let files = snapshot(repository, &rebased).clone();
                let parents = vec![target.to_owned(), rebased];
                create(repository, files, parents, &message, now)?
            }
        }
    };
    Ok(merged)
}

/// The single best common ancestor of two commits: a common ancestor that isn't a parent of
/// another common ancestor.
fn merge_base(repository: &Repository, source: &str, target: &str) -> Result<String, Response> {
    let common: BTreeSet<&str> = ancestors(repository, source)
        .intersection(&ancestors(repository, target))
        .copied()
        .collect();
    let superseded: BTreeSet<&str> = common
        .iter()
        .flat_map(|id| parents(repository, id))
        .collect();
    let mut bases = common.difference(&superseded);
    match (bases.next(), bases.next()) {
        (Some(base), None) => Ok((*base).to_owned()),
        (None, _) => Err(unsupported(
            "Completing a pull request whose source and target branches share no commit is not supported.",
        )),
        (Some(_), Some(_)) => Err(unsupported(
            "Completing a pull request whose branches have more than one merge base is not supported.",
        )),
    }
}

/// Replays the source commits after `base` onto `target`, in order, and returns the last one.
/// Each keeps its message and author date, and the committer date is `now`.
fn rebase(
    repository: &mut Repository,
    (base, source, target): (&str, &str, &str),
    now: &Stamp,
) -> Result<String, Response> {
    let mut replayed = Vec::new();
    let mut id = source.to_owned();
    while id != base {
        let [parent] = parents(repository, &id).collect::<Vec<_>>()[..] else {
            return Err(unsupported(
                "Rebasing a pull request whose source branch contains a merge commit is not supported.",
            ));
        };
        let parent = parent.to_owned();
        replayed.push(std::mem::replace(&mut id, parent));
    }
    let mut head = target.to_owned();
    for id in replayed.into_iter().rev() {
        let commit = &repository.commits[&id];
        let parent = parents(repository, &id)
            .next()
            .expect("a replayed commit has a parent");
        let files = three_way(
            snapshot(repository, parent),
            snapshot(repository, &head),
            &commit.files,
        )?;
        let author = commit.metadata["author"]["date"]
            .as_str()
            .expect("a commit has an author date")
            .to_owned();
        let seconds = OffsetDateTime::parse(&author, &Rfc3339)
            .expect("stored dates come from the service clock")
            .unix_timestamp();
        let comment = commit.metadata["comment"]
            .as_str()
            .expect("a commit has a comment")
            .to_owned();
        let draft = Draft {
            counts: commits::counts(snapshot(repository, &head), &files),
            files,
            parents: vec![head],
            comment: &comment,
            author: Stamp {
                date: author,
                seconds,
            },
            committer: now.clone(),
        };
        head = store(repository, draft)?;
    }
    Ok(head)
}

/// Stores a commit of the local identity, dated `now`, and returns its ID.
fn create(
    repository: &mut Repository,
    files: Files,
    parents: Vec<String>,
    message: &str,
    now: &Stamp,
) -> Result<String, Response> {
    let draft = Draft {
        counts: commits::counts(snapshot(repository, &parents[0]), &files),
        files,
        parents,
        comment: message,
        author: now.clone(),
        committer: now.clone(),
    };
    store(repository, draft)
}

fn store(repository: &mut Repository, draft: Draft<'_>) -> Result<String, Response> {
    let stored = commits::store(repository, draft.commit()?);
    Ok(stored["commitId"]
        .as_str()
        .expect("a commit has an ID")
        .to_owned())
}

/// Merges files: a path that one side changed from `base` takes that side's version, and a path
/// both sides changed alike takes it too. A file both sides changed differently merges line by
/// line, as Git's default merge does, and a file both sides added merges against an empty one.
/// Overlapping line changes, a file one side deleted and the other changed, or a file that the
/// other side's files place inside a directory of the same path, are a conflict.
fn three_way(base: &Files, ours: &Files, theirs: &Files) -> Result<Files, Response> {
    let paths: BTreeSet<&String> = base
        .keys()
        .chain(ours.keys())
        .chain(theirs.keys())
        .collect();
    let mut merged = Files::new();
    for path in paths {
        let (old, left, right) = (base.get(path), ours.get(path), theirs.get(path));
        let kept = if left == right || right == old {
            left.map(Arc::clone)
        } else if left == old {
            right.map(Arc::clone)
        } else {
            let (Some(left), Some(right)) = (left, right) else {
                return Err(conflicts());
            };
            let text = diffy::merge(old.map_or("", |text| text), left, right)
                .map_err(|_markers| conflicts())?;
            Some(Arc::from(text))
        };
        if let Some(text) = kept {
            merged.insert(path.clone(), text);
        }
    }
    if merged.keys().any(|path| {
        let directory = format!("{path}/");
        merged
            .range(directory.clone()..)
            .next()
            .is_some_and(|(next, _text)| next.starts_with(&directory))
    }) {
        return Err(conflicts());
    }
    Ok(merged)
}

fn conflicts() -> Response {
    error(
        StatusCode::CONFLICT,
        "PullRequestMergeConflicts",
        "The source and target branches change the same lines of a file, one deletes a file the other changes, or one places a file where the other has a directory, so the pull request can't be completed. Resolve the conflict on the source branch and complete it again.",
    )
}

fn snapshot<'a>(repository: &'a Repository, id: &str) -> &'a Files {
    &repository.commits[id].files
}

fn parents<'a>(repository: &'a Repository, id: &str) -> impl Iterator<Item = &'a str> {
    repository.commits[id].metadata["parents"]
        .as_array()
        .expect("a commit has parents")
        .iter()
        .map(|parent| parent.as_str().expect("a parent is an ID"))
}
