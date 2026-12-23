//! In-memory text snapshots and canonical Git blob, tree and commit objects.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::sync::Arc;

use azure_double_ambient::ServiceClock;
use azure_double_provider::Response;
use azure_double_provider::http::StatusCode;
use base64::Engine;
use ring::digest::{Context, SHA1_FOR_LEGACY_USE_ONLY};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::git::{Repository, actor};
use crate::protocol::{error, service_time, unsupported};

pub(crate) const ZERO: &str = "0000000000000000000000000000000000000000";
/// The most files a commit snapshot holds.
pub(crate) const MAX_FILES: usize = 1024;
/// The largest text file a commit snapshot holds, in bytes.
pub(crate) const MAX_FILE: usize = 1024 * 1024;
/// The most text a commit snapshot holds across its files, in bytes.
pub(crate) const MAX_SNAPSHOT: usize = 16 * 1024 * 1024;

/// A commit snapshot: each file's path and text.
pub(crate) type Files = BTreeMap<String, Arc<str>>;

#[derive(Clone, Debug)]
pub(crate) struct Commit {
    pub(crate) metadata: Value,
    pub(crate) files: Arc<Files>,
    pub(crate) body: Arc<[u8]>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RefUpdate {
    pub(crate) name: String,
    pub(crate) old_object_id: String,
    pub(crate) new_object_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Push {
    ref_updates: Vec<RefUpdate>,
    commits: Vec<Input>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    comment: String,
    changes: Vec<Change>,
    parents: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Change {
    #[serde(rename = "changeType")]
    kind: Value,
    item: Item,
    new_content: Option<Content>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Content {
    content: String,
    content_type: Value,
}

pub(crate) fn push(
    repository: &mut Repository,
    input: &Push,
    clock: &ServiceClock,
) -> Result<Value, Response> {
    if input.ref_updates.len() != 1
        || input.commits.is_empty()
        || input.commits.len() > 16
        || input.ref_updates[0].new_object_id.is_some()
    {
        return Err(unsupported(
            "A push supports one branch ref update and 1 to 16 commits, without an explicit newObjectId.",
        ));
    }
    let update = &input.ref_updates[0];
    if !branch(&update.name) || !object_id(&update.old_object_id) {
        return Err(invalid(
            "A push needs a valid refs/heads branch and a 40-digit lowercase hexadecimal oldObjectId.",
        ));
    }
    let previous = repository
        .refs
        .get(&update.name)
        .map_or(ZERO, String::as_str)
        .to_owned();
    // A push to a branch that doesn't exist yet may name the commit it starts from.
    let starts = previous == ZERO && repository.commits.contains_key(&update.old_object_id);
    if previous != update.old_object_id && !starts {
        return Err(error(
            StatusCode::CONFLICT,
            "StaleOldObjectId",
            "The branch changed; read its current object ID before pushing.",
        ));
    }
    let (date, seconds) = service_time(clock)?;
    let mut parent = (update.old_object_id != ZERO).then(|| update.old_object_id.clone());
    let mut commits = Vec::new();
    for input in &input.commits {
        let parents = parents(repository, parent.as_deref(), input.parents.as_deref())?;
        let prior = parents.first().map(|id| {
            repository
                .commits
                .get(id)
                .expect("a first parent is a stored commit")
        });
        let commit = create(prior, parents, input, &date, seconds)?;
        let stored = store(repository, commit);
        parent = Some(
            stored["commitId"]
                .as_str()
                .expect("a commit has an ID")
                .to_owned(),
        );
        commits.push(stored);
    }
    let id = parent.expect("a push has at least one commit");
    repository.refs.insert(update.name.clone(), id.clone());
    let updates = vec![json!({ "name": update.name, "oldObjectId": previous, "newObjectId": id })];
    Ok(record(repository, &date, &commits, &updates))
}

/// Records a push that updated branches, numbered after the earlier pushes. The first branch a
/// repository gets becomes its default branch.
pub(crate) fn record(
    repository: &mut Repository,
    date: &str,
    commits: &[Value],
    updates: &[Value],
) -> Value {
    if repository.metadata.get("defaultBranch").is_none() {
        repository.metadata["defaultBranch"] = updates[0]["name"].clone();
    }
    let push_id = repository.pushes.len() + 1;
    let url = repository.metadata["url"].as_str().expect("repository URL");
    let result = json!({
        "pushId": push_id, "date": date, "pushedBy": actor(), "commits": commits,
        "refUpdates": updates, "repository": repository.metadata,
        "url": format!("{url}/pushes/{push_id}"),
    });
    repository
        .pushes
        .insert(push_id.to_string(), result.clone());
    result
}

/// The parents of a pushed commit: the branch head or the push's previous commit, followed by the
/// other existing commits that `parents` names. The first commit of a push that creates a branch
/// with an all-zero `oldObjectId` has no such commit, so every parent it names is an existing commit.
fn parents(
    repository: &Repository,
    previous: Option<&str>,
    requested: Option<&[String]>,
) -> Result<Vec<String>, Response> {
    let Some(requested) = requested else {
        return Ok(previous.map(str::to_owned).into_iter().collect());
    };
    if previous.is_some() && requested.first().map(String::as_str) != previous {
        return Err(unsupported(
            "A pushed commit's first parent must be the ref update's oldObjectId, or the commit before it in the push.",
        ));
    }
    for (index, id) in requested
        .iter()
        .enumerate()
        .skip(usize::from(previous.is_some()))
    {
        if !object_id(id) || requested[..index].contains(id) {
            return Err(invalid(
                "Commit parents must be distinct 40-digit lowercase hexadecimal commit IDs.",
            ));
        }
        if !repository.commits.contains_key(id) {
            return Err(invalid(
                "Each commit parent must name a commit in the repository.",
            ));
        }
    }
    Ok(requested.to_vec())
}

fn create(
    parent: Option<&Commit>,
    parents: Vec<String>,
    input: &Input,
    date: &str,
    seconds: i64,
) -> Result<Commit, Response> {
    if input.comment.is_empty()
        || input.comment.len() > 4096
        || input.changes.is_empty()
        || input.changes.len() > 256
    {
        return Err(unsupported(
            "A commit needs a nonempty comment up to 4096 bytes and 1 to 256 text-file changes.",
        ));
    }
    let mut files = parent.map_or_else(BTreeMap::new, |commit| (*commit.files).clone());
    let mut changed = BTreeSet::new();
    let mut counts = json!({ "Add": 0, "Edit": 0, "Delete": 0 });
    for change in &input.changes {
        if !path(&change.item.path) || !changed.insert(&change.item.path) {
            return Err(invalid(
                "Commit paths must be distinct absolute file paths without traversal segments or .git directories.",
            ));
        }
        let kind = change_file(&mut files, change)?;
        counts[kind] = json!(counts[kind].as_u64().expect("a change count is an integer") + 1);
    }
    let stamp = Stamp {
        date: date.to_owned(),
        seconds,
    };
    Draft {
        files,
        parents,
        comment: &input.comment,
        counts,
        author: stamp.clone(),
        committer: stamp,
    }
    .commit()
}

/// The date of a commit's author or committer, in RFC 3339 and in seconds since the Unix epoch.
#[derive(Clone)]
pub(crate) struct Stamp {
    pub(crate) date: String,
    pub(crate) seconds: i64,
}

/// A commit's snapshot, parents, message, change counts and dates, before hashing. Every commit
/// has the fictional `Local Author` identity.
pub(crate) struct Draft<'a> {
    pub(crate) files: BTreeMap<String, Arc<str>>,
    pub(crate) parents: Vec<String>,
    pub(crate) comment: &'a str,
    pub(crate) counts: Value,
    pub(crate) author: Stamp,
    pub(crate) committer: Stamp,
}

impl Draft<'_> {
    /// Hashes the canonical tree and commit objects, refusing a snapshot over the local limits.
    pub(crate) fn commit(self) -> Result<Commit, Response> {
        let files = self.files;
        if files.len() > MAX_FILES
            || files.values().map(|text| text.len()).sum::<usize>() > MAX_SNAPSHOT
        {
            return Err(unsupported(
                "A local commit snapshot supports at most 1024 files and 16 MiB of text.",
            ));
        }
        let tree = visit_tree(&files, "/", &mut |_, _| {});
        let mut body = format!("tree {tree}\n");
        for id in &self.parents {
            writeln!(body, "parent {id}").expect("writing to a String cannot fail");
        }
        let line =
            |stamp: &Stamp| format!("Local Author <author@example.test> {} +0000", stamp.seconds);
        write!(
            body,
            "author {}\ncommitter {}\n\n{}",
            line(&self.author),
            line(&self.committer),
            self.comment
        )
        .expect("writing to a String cannot fail");
        let id = hash("commit", body.as_bytes());
        let identity = |stamp: &Stamp| json!({ "name": "Local Author", "email": "author@example.test", "date": stamp.date });
        Ok(Commit {
            metadata: json!({
                "commitId": id, "treeId": tree, "parents": self.parents,
                "comment": self.comment, "author": identity(&self.author),
                "committer": identity(&self.committer), "changeCounts": self.counts,
            }),
            files: Arc::new(files),
            body: Arc::from(body.into_bytes()),
        })
    }
}

/// Stores a commit under its ID with its repository URL, keeping the metadata of an identical
/// commit stored earlier, and returns the stored metadata.
pub(crate) fn store(repository: &mut Repository, mut commit: Commit) -> Value {
    let id = commit.metadata["commitId"]
        .as_str()
        .expect("a commit has an ID")
        .to_owned();
    commit.metadata["url"] = json!(format!(
        "{}/commits/{id}",
        repository.metadata["url"].as_str().expect("repository URL")
    ));
    repository
        .commits
        .entry(id)
        .or_insert(commit)
        .metadata
        .clone()
}

/// The `changeCounts` of the snapshot `after` relative to `before`.
pub(crate) fn counts(
    before: &BTreeMap<String, Arc<str>>,
    after: &BTreeMap<String, Arc<str>>,
) -> Value {
    let added = after
        .keys()
        .filter(|path| !before.contains_key(*path))
        .count();
    let edited = after
        .iter()
        .filter(|(path, text)| before.get(*path).is_some_and(|old| old != *text))
        .count();
    let deleted = before
        .keys()
        .filter(|path| !after.contains_key(*path))
        .count();
    json!({ "Add": added, "Edit": edited, "Delete": deleted })
}

fn change_file(
    files: &mut BTreeMap<String, Arc<str>>,
    change: &Change,
) -> Result<&'static str, Response> {
    let name = &change.item.path;
    let kind = match &change.kind {
        value if *value == 1 || *value == "add" => "Add",
        value if *value == 2 || *value == "edit" => "Edit",
        value if *value == 16 || *value == "delete" => "Delete",
        _ => {
            return Err(unsupported(
                "Commit changes support only add, edit and delete.",
            ));
        }
    };
    if files.contains_key(name) != (kind != "Add") {
        return Err(invalid(
            "Add requires a new file; edit and delete require an existing file.",
        ));
    }
    if kind == "Delete" {
        if change.new_content.is_some() {
            return Err(unsupported("A deleted file must not include newContent."));
        }
        files.remove(name);
    } else {
        if files.keys().any(|existing| {
            existing.starts_with(&format!("{name}/")) || name.starts_with(&format!("{existing}/"))
        }) {
            return Err(invalid(
                "A file cannot also be a directory containing another file.",
            ));
        }
        let content = change
            .new_content
            .as_ref()
            .ok_or_else(|| invalid("Add and edit require newContent."))?;
        let text = if content.content_type == 0 || content.content_type == "rawtext" {
            content.content.clone()
        } else if content.content_type == 1 || content.content_type == "base64encoded" {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(&content.content)
                .map_err(|_invalid| invalid("newContent is not valid base64."))?;
            String::from_utf8(bytes).map_err(|_invalid| {
                unsupported("Local Git pushes support only UTF-8 text files.")
            })?
        } else {
            return Err(unsupported(
                "newContent supports rawtext or base64encoded UTF-8 text.",
            ));
        };
        if text.len() > MAX_FILE {
            return Err(unsupported("A local Git text file is limited to 1 MiB."));
        }
        files.insert(name.clone(), Arc::from(text));
    }
    Ok(kind)
}

pub(crate) fn hash(kind: &str, bytes: &[u8]) -> String {
    let mut digest = Context::new(&SHA1_FOR_LEGACY_USE_ONLY);
    digest.update(format!("{kind} {}\0", bytes.len()).as_bytes());
    digest.update(bytes);
    let mut result = String::with_capacity(40);
    for byte in digest.finish().as_ref() {
        write!(result, "{byte:02x}").expect("writing to a String cannot fail");
    }
    result
}

pub(crate) fn visit_tree(
    files: &BTreeMap<String, Arc<str>>,
    prefix: &str,
    visit: &mut impl FnMut(&str, Vec<u8>),
) -> String {
    let mut entries = BTreeMap::new();
    for (path, content) in files {
        let Some(relative) = path.strip_prefix(prefix) else {
            continue;
        };
        if let Some((directory, _rest)) = relative.split_once('/') {
            let key = format!("{directory}/");
            entries.entry(key).or_insert_with(|| {
                let id = visit_tree(files, &format!("{prefix}{directory}/"), visit);
                ("40000", id)
            });
        } else {
            entries.insert(
                relative.to_owned(),
                ("100644", hash("blob", content.as_bytes())),
            );
        }
    }
    let mut bytes = Vec::new();
    for (name, (mode, id)) in entries {
        bytes.extend_from_slice(format!("{mode} {}\0", name.trim_end_matches('/')).as_bytes());
        for pair in id.as_bytes().as_chunks::<2>().0 {
            bytes.push(
                u8::from_str_radix(std::str::from_utf8(pair).expect("hexadecimal"), 16)
                    .expect("hexadecimal"),
            );
        }
    }
    let id = hash("tree", &bytes);
    visit(&id, bytes);
    id
}

pub(crate) fn branch(name: &str) -> bool {
    name.strip_prefix("refs/heads/").is_some_and(|branch| {
        !branch.is_empty()
            && !branch.ends_with('.')
            && !branch.contains("..")
            && !branch.contains("@{")
            && !branch
                .chars()
                .any(|ch| ch.is_control() || " ~^:?*[\\".contains(ch))
            && branch.split('/').all(|part| {
                !part.is_empty() && !part.starts_with('.') && part.strip_suffix(".lock").is_none()
            })
    })
}

pub(crate) fn object_id(id: &str) -> bool {
    id.len() == 40
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(crate) fn path(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= 1024
        && !path.chars().any(char::is_control)
        && !path.contains('\\')
        && path[1..].split('/').all(|part| {
            !part.is_empty() && !matches!(part, "." | "..") && !part.eq_ignore_ascii_case(".git")
        })
}

pub(crate) fn invalid(message: &str) -> Response {
    error(StatusCode::BAD_REQUEST, "InvalidGitInput", message)
}
