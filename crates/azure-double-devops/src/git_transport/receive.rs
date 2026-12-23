//! Git receive-pack over smart HTTP, storing pushed commits the way REST pushes store them.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use azure_double_provider::http::{StatusCode, header};
use azure_double_provider::{Call, Response};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::unpack::{Object, hex, unpack};
use super::{MAX_PACKET, Packet, decoded, packet, read_packet, text, wire};
use crate::commits::{
    Commit, Files, MAX_FILE, MAX_FILES, MAX_SNAPSHOT, ZERO, branch, counts, hash, invalid,
    object_id, path, record, visit_tree,
};
use crate::git::{Git, Repository, kept};

const ADVERTISEMENT: &str = "application/x-git-receive-pack-advertisement";
const REQUEST: &str = "application/x-git-receive-pack-request";
const RESULT: &str = "application/x-git-receive-pack-result";
const CAPABILITIES: &str =
    "report-status delete-refs side-band-64k quiet atomic ofs-delta agent=azure-double";
const TOO_LARGE: &str = "a commit snapshot holds at most 1024 files and 16 MiB of text";

#[derive(Debug, PartialEq)]
struct Command<'a> {
    old: &'a str,
    new: &'a str,
    name: &'a str,
}

#[derive(Debug, PartialEq)]
struct Request<'a> {
    commands: Vec<Command<'a>>,
    report: bool,
    sideband: bool,
    atomic: bool,
    pack: &'a [u8],
}

/// Lists the branches with receive-pack's capabilities. Git's receive-pack has no wire protocol
/// version 2, so a client that asks for version 2 gets the version 0 form.
pub(super) fn advertise(repository: &Repository) -> Response {
    let mut body = Vec::new();
    packet(&mut body, b"# service=git-receive-pack\n");
    body.extend_from_slice(b"0000");
    let mut capabilities = Some(CAPABILITIES);
    for (name, id) in &repository.refs {
        let line = match capabilities.take() {
            Some(list) => format!("{id} {name}\0{list}\n"),
            None => format!("{id} {name}\n"),
        };
        if line.len() + 4 > MAX_PACKET {
            return invalid("A branch name exceeds Git's packet size.");
        }
        packet(&mut body, line.as_bytes());
    }
    if let Some(list) = capabilities {
        packet(
            &mut body,
            format!("{ZERO} capabilities^{{}}\0{list}\n").as_bytes(),
        );
    }
    body.extend_from_slice(b"0000");
    wire(ADVERTISEMENT, body)
}

/// Applies a push to the repository stored at `key`. A deletion keeps the branches `in_review`
/// returns, as a REST ref update does; ordinary pushes don't read them.
pub(super) fn receive(
    git: &Git,
    (key, repository): (&str, &Repository),
    in_review: &dyn Fn() -> BTreeSet<String>,
    call: &Call<'_>,
) -> Response {
    let headers = call.request.headers();
    if call.request.uri().query().is_some()
        || headers
            .get(header::CONTENT_TYPE)
            .is_none_or(|value| value != REQUEST)
    {
        return invalid("Send a Git receive-pack request without query parameters.");
    }
    let body = match decoded(headers.get(header::CONTENT_ENCODING), call.request.body()) {
        Ok(body) => body,
        Err(response) => return response,
    };
    // Git probes with a lone flush before it streams a push larger than http.postBuffer.
    if *body == *b"0000" {
        return wire(RESULT, Vec::new());
    }
    let Some(request) = parse(&body) else {
        return invalid("The Git receive-pack request has invalid commands or capabilities.");
    };
    let mut known = Known::new(repository);
    let objects =
        if request.pack.is_empty() && request.commands.iter().all(|command| command.new == ZERO) {
            BTreeMap::new()
        } else {
            match unpack(request.pack, &mut |id| known.object(id)) {
                Ok(objects) => objects,
                Err(reason) => {
                    let results = vec![Err("unpacker error".to_owned()); request.commands.len()];
                    return report(&request, Err(reason), &results);
                }
            }
        };
    let in_review = if request.commands.iter().any(|command| command.new == ZERO) {
        in_review()
    } else {
        BTreeSet::new()
    };
    let prepared: Vec<_> = request
        .commands
        .iter()
        .map(|command| prepare(&objects, &mut known, command))
        .collect();
    let date = match git.time() {
        Ok((date, _seconds)) => date,
        Err(response) => return response,
    };
    match git.modify_at(key, |current| {
        Ok(apply(current, &request, &prepared, (&date, &in_review)))
    }) {
        Ok(results) => report(&request, Ok(()), &results),
        Err(_response) => text(StatusCode::NOT_FOUND, "Repository not found.\n"),
    }
}

fn parse(mut input: &[u8]) -> Option<Request<'_>> {
    let mut commands = Vec::new();
    let mut capabilities = None;
    loop {
        match read_packet(&mut input)? {
            Packet::Line(line) => {
                let line = if commands.is_empty() {
                    let (line, list) = line.split_once('\0')?;
                    capabilities = Some(list);
                    line
                } else {
                    line
                };
                let mut parts = line.splitn(3, ' ');
                let (old, new, name) = (parts.next()?, parts.next()?, parts.next()?);
                if !object_id(old) || !object_id(new) || name.is_empty() || name.len() > 1024 {
                    return None;
                }
                commands.push(Command { old, new, name });
            }
            Packet::Flush if !commands.is_empty() => break,
            _ => return None,
        }
    }
    let mut request = Request {
        commands,
        report: false,
        sideband: false,
        atomic: false,
        pack: input,
    };
    for capability in capabilities?.split(' ') {
        match capability {
            "report-status" => request.report = true,
            "side-band-64k" => request.sideband = true,
            "atomic" => request.atomic = true,
            "" | "delete-refs" | "quiet" | "ofs-delta" | "object-format=sha1" => {}
            other if other.starts_with("agent=") => {}
            _ => return None,
        }
    }
    Some(request)
}

/// Builds the commits a branch update brings, oldest first, or the reason the store can't hold
/// them.
fn prepare(
    objects: &BTreeMap<String, Object>,
    known: &mut Known<'_>,
    command: &Command<'_>,
) -> Result<Vec<Commit>, String> {
    if !branch(command.name) {
        return Err(if command.name.starts_with("refs/tags/") {
            "tags are unsupported; push branches under refs/heads".to_owned()
        } else {
            "only branches under refs/heads are supported".to_owned()
        });
    }
    if command.new == ZERO {
        return Ok(Vec::new());
    }
    let repository = known.repository;
    let url = repository.metadata["url"].as_str().expect("repository URL");
    let mut snapshots: BTreeMap<&str, Arc<Files>> = BTreeMap::new();
    let mut commits = Vec::new();
    for (id, data, commit) in new_commits(objects, repository, command.new)? {
        let files = Arc::new(snapshot(objects, known, commit.tree)?);
        let empty = Files::new();
        let before = commit.parents.first().map_or(&empty, |parent| {
            snapshots
                .get(parent)
                .map_or_else(|| &*repository.commits[*parent].files, |files| &**files)
        });
        let counts = counts(before, &files);
        commits.push(Commit {
            metadata: json!({
                "commitId": id, "treeId": commit.tree, "parents": commit.parents,
                "comment": commit.message, "author": commit.author, "committer": commit.committer,
                "changeCounts": counts, "url": format!("{url}/commits/{id}"),
            }),
            files: Arc::clone(&files),
            body: Arc::clone(data),
        });
        snapshots.insert(id, files);
    }
    Ok(commits)
}

/// A pushed commit's ID, its bytes and what they say.
type Pushed<'o> = (&'o str, &'o Arc<[u8]>, Parsed<'o>);

/// The pushed commits that `tip` reaches through every parent and the repository doesn't hold,
/// each after its parents.
fn new_commits<'o>(
    objects: &'o BTreeMap<String, Object>,
    repository: &Repository,
    tip: &'o str,
) -> Result<Vec<Pushed<'o>>, String> {
    let mut ordered = Vec::new();
    let mut parsed = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut pending = vec![(tip, false)];
    while let Some((id, parents_done)) = pending.pop() {
        if parents_done {
            let (data, commit) = parsed.remove(id).expect("a parsed commit");
            ordered.push((id, data, commit));
            continue;
        }
        if repository.commits.contains_key(id) || !seen.insert(id) {
            continue;
        }
        let Some((kind, data)) = objects.get(id) else {
            return Err(format!("the pack is missing commit {id}"));
        };
        match *kind {
            "commit" => {}
            "tag" => return Err("annotated tags are unsupported".to_owned()),
            _ => return Err("a branch must point to a commit".to_owned()),
        }
        let commit = parse_commit(data)?;
        pending.push((id, true));
        pending.extend(commit.parents.iter().rev().map(|parent| (*parent, false)));
        parsed.insert(id, (data, commit));
    }
    Ok(ordered)
}

/// Reads a commit's tree into the text snapshot that REST commits store, with the same limits.
fn snapshot(
    objects: &BTreeMap<String, Object>,
    known: &mut Known<'_>,
    tree: &str,
) -> Result<Files, String> {
    let mut walk = Walk {
        objects,
        known,
        files: BTreeMap::new(),
        bytes: 0,
    };
    walk.tree(tree, "/")?;
    let files = walk.files;
    if files.keys().any(|name| !path(name)) {
        return Err("a path has a .git directory, a backslash or a control character".to_owned());
    }
    // A tree the snapshot can't reproduce, such as one with entries out of Git's order, would
    // change its ID when a clone reads it back.
    if visit_tree(&files, "/", &mut |_, _| {}) != tree {
        return Err("a tree has entries out of Git's order".to_owned());
    }
    Ok(files)
}

struct Parsed<'a> {
    tree: &'a str,
    parents: Vec<&'a str>,
    author: Value,
    committer: Value,
    message: &'a str,
}

fn parse_commit(data: &[u8]) -> Result<Parsed<'_>, String> {
    let malformed = || "a commit is malformed".to_owned();
    let text = std::str::from_utf8(data)
        .map_err(|_invalid| "commits with text that is not UTF-8 are unsupported".to_owned())?;
    let (header, message) = text.split_once("\n\n").ok_or_else(malformed)?;
    let (mut tree, mut parents, mut author, mut committer) = (None, Vec::new(), None, None);
    for line in header.lines() {
        let (field, value) = line.split_once(' ').unwrap_or((line, ""));
        match field {
            "tree" => tree = Some(value),
            "parent" => parents.push(value),
            "author" => author = identity(value),
            "committer" => committer = identity(value),
            _ => {}
        }
    }
    let tree = tree.filter(|id| object_id(id)).ok_or_else(malformed)?;
    if !parents.iter().all(|id| object_id(id)) {
        return Err(malformed());
    }
    Ok(Parsed {
        tree,
        parents,
        author: author.ok_or_else(malformed)?,
        committer: committer.ok_or_else(malformed)?,
        message: message.strip_suffix('\n').unwrap_or(message),
    })
}

/// Reads Git's `Name <email> seconds zone` identity, with the date in UTC.
fn identity(value: &str) -> Option<Value> {
    let (person, when) = value.rsplit_once("> ")?;
    let (name, email) = person.split_once('<')?;
    let (seconds, zone) = when.split_once(' ')?;
    if zone.len() != 5
        || !zone.starts_with(['+', '-'])
        || !zone[1..].bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let date = OffsetDateTime::from_unix_timestamp(seconds.parse().ok()?)
        .ok()?
        .format(&Rfc3339)
        .ok()?;
    Some(json!({ "name": name.trim_end(), "email": email, "date": date }))
}

/// Walks a pushed tree into a snapshot. A tree can name the same subtree many times, so the walk
/// stops at the snapshot limits as it goes, refuses empty directories and repeated names (each
/// directory then adds at least one new file), and reads each blob's text once.
struct Walk<'o, 'k, 'r> {
    objects: &'o BTreeMap<String, Object>,
    known: &'k mut Known<'r>,
    files: Files,
    bytes: usize,
}

impl Walk<'_, '_, '_> {
    fn tree(&mut self, id: &str, prefix: &str) -> Result<(), String> {
        let data = match self.objects.get(id) {
            Some(("tree", data)) => Arc::clone(data),
            Some(_) => return Err("a tree entry names an object of another type".to_owned()),
            None => match self.known.object(id) {
                Some(("tree", data)) => data,
                _ => return Err(format!("the pack is missing object {id}")),
            },
        };
        if data.is_empty() && prefix != "/" {
            return Err("empty directories are unsupported".to_owned());
        }
        let malformed = || "a tree is malformed".to_owned();
        let mut rest = &*data;
        while !rest.is_empty() {
            let space = rest
                .iter()
                .position(|byte| *byte == b' ')
                .ok_or_else(malformed)?;
            let mode = &rest[..space];
            rest = &rest[space + 1..];
            let end = rest
                .iter()
                .position(|byte| *byte == 0)
                .ok_or_else(malformed)?;
            let name = std::str::from_utf8(&rest[..end])
                .map_err(|_invalid| "paths that are not UTF-8 are unsupported".to_owned())?;
            let raw = rest.get(end + 1..end + 21).ok_or_else(malformed)?;
            rest = &rest[end + 21..];
            let entry = hex(raw);
            let name = format!("{prefix}{name}");
            if name.len() > 1024 {
                return Err("a path is longer than 1024 bytes".to_owned());
            }
            match mode {
                b"40000" => self.tree(&entry, &format!("{name}/"))?,
                b"100644" => self.file(name, &entry)?,
                b"100755" => return Err("executable files are unsupported".to_owned()),
                b"120000" => return Err("symbolic links are unsupported".to_owned()),
                b"160000" => return Err("submodules are unsupported".to_owned()),
                _ => return Err("a tree has an unsupported file mode".to_owned()),
            }
        }
        Ok(())
    }

    fn file(&mut self, name: String, id: &str) -> Result<(), String> {
        if self.files.len() == MAX_FILES {
            return Err(TOO_LARGE.to_owned());
        }
        let text = self.blob(id)?;
        if text.len() > MAX_FILE {
            return Err("a text file is limited to 1 MiB".to_owned());
        }
        self.bytes += text.len();
        if self.bytes > MAX_SNAPSHOT {
            return Err(TOO_LARGE.to_owned());
        }
        if self.files.insert(name, text).is_some() {
            return Err("a tree names an entry twice".to_owned());
        }
        Ok(())
    }

    /// Returns a blob's text, shared with every other path and commit that names the same blob.
    fn blob(&mut self, id: &str) -> Result<Arc<str>, String> {
        if let Some(text) = self.known.texts.get(id) {
            return Ok(Arc::clone(text));
        }
        let text: Arc<str> = match self.objects.get(id) {
            Some(("blob", data)) => std::str::from_utf8(data)
                .map(Arc::from)
                .map_err(|_invalid| "files that are not UTF-8 text are unsupported".to_owned())?,
            Some(_) => return Err("a tree entry names an object of another type".to_owned()),
            None => {
                return self
                    .known
                    .text(id)
                    .ok_or_else(|| format!("the pack is missing object {id}"));
            }
        };
        self.known.texts.insert(id.to_owned(), Arc::clone(&text));
        Ok(text)
    }
}

/// Applies the prepared updates whose old object ID still matches, or none of them when the client
/// asked for an atomic push and one fails.
fn apply(
    repository: &mut Repository,
    request: &Request<'_>,
    prepared: &[Result<Vec<Commit>, String>],
    (date, in_review): (&str, &BTreeSet<String>),
) -> Vec<Result<(), String>> {
    let mut results: Vec<_> = request
        .commands
        .iter()
        .zip(prepared)
        .map(|(command, commits)| {
            commits.as_ref().map_err(Clone::clone)?;
            if command.new == ZERO
                && let Some(branch) = kept(repository, command.name, in_review)
            {
                return Err(format!("deleting {branch} is unsupported"));
            }
            let current = repository
                .refs
                .get(command.name)
                .map_or(ZERO, String::as_str);
            if current == command.old {
                Ok(())
            } else {
                Err("the branch moved; fetch and push again".to_owned())
            }
        })
        .collect();
    if request.atomic && results.iter().any(Result::is_err) {
        for result in &mut results {
            if result.is_ok() {
                *result = Err("atomic push failure".to_owned());
            }
        }
        return results;
    }
    let mut created = Vec::new();
    let mut updates = Vec::new();
    for ((command, commits), result) in request.commands.iter().zip(prepared).zip(&results) {
        let (Ok(()), Ok(commits)) = (result, commits) else {
            continue;
        };
        if command.new == ZERO {
            repository.refs.remove(command.name);
            continue;
        }
        for commit in commits {
            let id = commit.metadata["commitId"].as_str().expect("commit ID");
            if !repository.commits.contains_key(id) {
                created.push(commit.metadata.clone());
                repository.commits.insert(id.to_owned(), commit.clone());
            }
        }
        repository
            .refs
            .insert(command.name.to_owned(), command.new.to_owned());
        updates.push(
            json!({ "name": command.name, "oldObjectId": command.old, "newObjectId": command.new }),
        );
    }
    if !updates.is_empty() {
        record(repository, date, &created, &updates);
    }
    results
}

fn report(
    request: &Request<'_>,
    unpacked: Result<(), &str>,
    results: &[Result<(), String>],
) -> Response {
    if !request.report {
        return wire(RESULT, Vec::new());
    }
    let mut status = Vec::new();
    match unpacked {
        Ok(()) => packet(&mut status, b"unpack ok\n"),
        Err(reason) => packet(&mut status, format!("unpack {reason}\n").as_bytes()),
    }
    for (command, result) in request.commands.iter().zip(results) {
        let line = match result {
            Ok(()) => format!("ok {}\n", command.name),
            Err(reason) => format!("ng {} {reason}\n", command.name),
        };
        packet(&mut status, line.as_bytes());
    }
    status.extend_from_slice(b"0000");
    if !request.sideband {
        return wire(RESULT, status);
    }
    let mut body = Vec::new();
    for block in status.chunks(MAX_PACKET - 5) {
        let mut line = Vec::with_capacity(block.len() + 1);
        line.push(1);
        line.extend_from_slice(block);
        packet(&mut body, &line);
    }
    body.extend_from_slice(b"0000");
    wire(RESULT, body)
}

/// Objects the repository already has, which a thin pack and a pushed tree can leave out. It reads
/// the snapshots of the branch tips first, since Git builds thin packs on the branches the server
/// advertised, and reads every stored snapshot only when an object is still missing.
struct Known<'a> {
    repository: &'a Repository,
    trees: BTreeMap<String, Arc<[u8]>>,
    texts: BTreeMap<String, Arc<str>>,
    hashed: BTreeSet<usize>,
    loaded: u8,
}

impl<'a> Known<'a> {
    fn new(repository: &'a Repository) -> Self {
        Self {
            repository,
            trees: BTreeMap::new(),
            texts: BTreeMap::new(),
            hashed: BTreeSet::new(),
            loaded: 0,
        }
    }

    fn object(&mut self, id: &str) -> Option<Object> {
        if let Some(commit) = self.repository.commits.get(id) {
            return Some(("commit", Arc::clone(&commit.body)));
        }
        self.find(|known| {
            known
                .trees
                .get(id)
                .map(|data| ("tree", Arc::clone(data)))
                .or_else(|| {
                    known
                        .texts
                        .get(id)
                        .map(|text| ("blob", Arc::from(text.as_bytes())))
                })
        })
    }

    fn text(&mut self, id: &str) -> Option<Arc<str>> {
        self.find(|known| known.texts.get(id).cloned())
    }

    fn find<T>(&mut self, get: impl Fn(&Self) -> Option<T>) -> Option<T> {
        loop {
            if let Some(found) = get(self) {
                return Some(found);
            }
            let repository = self.repository;
            match self.loaded {
                0 => self.load(
                    repository
                        .refs
                        .values()
                        .filter_map(|id| repository.commits.get(id)),
                ),
                1 => self.load(repository.commits.values()),
                _ => return None,
            }
            self.loaded += 1;
        }
    }

    fn load<'b>(&mut self, commits: impl Iterator<Item = &'b Commit>) {
        for commit in commits {
            visit_tree(&commit.files, "/", &mut |id, bytes| {
                self.trees
                    .entry(id.to_owned())
                    .or_insert_with(|| Arc::from(bytes));
            });
            for text in commit.files.values() {
                // Snapshots share unchanged file allocations, so each is hashed once.
                if self.hashed.insert(Arc::as_ptr(text).cast::<u8>().addr()) {
                    self.texts
                        .entry(hash("blob", text.as_bytes()))
                        .or_insert_with(|| Arc::clone(text));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use serde_json::json;

    use super::{
        Command, Known, Object, Request, TOO_LARGE, apply, packet, parse, parse_commit, prepare,
        snapshot,
    };
    use crate::commits::hash;
    use crate::git::Repository;

    const OLD: &str = "0000000000000000000000000000000000000000";
    const NEW: &str = "0123456789abcdef0123456789abcdef01234567";

    fn single(text: &str) -> Vec<u8> {
        let mut body = Vec::new();
        packet(&mut body, text.as_bytes());
        body.extend_from_slice(b"0000");
        body
    }

    /// Stores a tree of `(mode, name, id)` entries and returns its ID.
    fn tree(objects: &mut BTreeMap<String, Object>, entries: &[(&str, &str, &str)]) -> String {
        let mut data = Vec::new();
        for (mode, name, id) in entries {
            data.extend_from_slice(format!("{mode} {name}\0").as_bytes());
            for pair in id.as_bytes().chunks(2) {
                let pair = std::str::from_utf8(pair).expect("hexadecimal");
                data.push(u8::from_str_radix(pair, 16).expect("hexadecimal"));
            }
        }
        let id = hash("tree", &data);
        objects.insert(id.clone(), ("tree", Arc::from(data)));
        id
    }

    /// Builds 20 trees that each name the next one twice, over `leaf`, which would expand to a
    /// million paths if the walk followed every name.
    fn chain(objects: &mut BTreeMap<String, Object>, leaf: String, names: [&str; 2]) -> String {
        (0..20).fold(leaf, |inner, _| {
            tree(
                objects,
                &[("40000", names[0], &inner), ("40000", names[1], &inner)],
            )
        })
    }

    #[test]
    fn tree_walk_stops_at_the_snapshot_limits_and_shares_blobs() {
        let repository = Repository::default();
        let mut objects = BTreeMap::new();
        let text = b"shared text\n";
        let blob = hash("blob", text);
        objects.insert(blob.clone(), ("blob", Arc::from(&text[..])));
        let leaf = tree(&mut objects, &[("100644", "file.txt", &blob)]);

        let small = (0..3).fold(leaf.clone(), |inner, _| {
            tree(
                &mut objects,
                &[("40000", "a", &inner), ("40000", "b", &inner)],
            )
        });
        let files = snapshot(&objects, &mut Known::new(&repository), &small).expect("snapshot");
        assert_eq!(files.len(), 8);
        let first = files.values().next().expect("a file");
        assert!(files.values().all(|text| Arc::ptr_eq(text, first)));

        let wide = chain(&mut objects, leaf.clone(), ["a", "b"]);
        let repeated = chain(&mut objects, leaf, ["a", "a"]);
        let empty = tree(&mut objects, &[]);
        let hollow = chain(&mut objects, empty, ["a", "b"]);
        for (root, reason) in [
            (wide, TOO_LARGE),
            (repeated, "a tree names an entry twice"),
            (hollow, "empty directories are unsupported"),
        ] {
            let result = snapshot(&objects, &mut Known::new(&repository), &root);
            assert_eq!(result.err().as_deref(), Some(reason));
        }
    }

    #[test]
    fn receive_request_reads_commands_capabilities_and_pack() {
        let mut body = Vec::new();
        packet(
            &mut body,
            format!("{OLD} {NEW} refs/heads/main\0report-status side-band-64k quiet atomic agent=git/2.56.1").as_bytes(),
        );
        packet(&mut body, format!("{NEW} {OLD} refs/heads/old").as_bytes());
        body.extend_from_slice(b"0000PACK");
        let request = parse(&body).expect("parse receive-pack request");
        assert_eq!(
            request.commands,
            [
                Command {
                    old: OLD,
                    new: NEW,
                    name: "refs/heads/main"
                },
                Command {
                    old: NEW,
                    new: OLD,
                    name: "refs/heads/old"
                },
            ]
        );
        assert!(request.report && request.sideband && request.atomic);
        assert_eq!(request.pack, b"PACK");

        let body = single(&format!("{OLD} {NEW} refs/heads/main\0"));
        let plain = parse(&body).expect("parse");
        assert!(!plain.report && !plain.sideband && plain.pack.is_empty());
        for bad in [
            format!("{OLD} {NEW} refs/heads/main"),
            format!("{OLD} {NEW} refs/heads/main\0push-options"),
            format!("{OLD} {} refs/heads/main\0", &NEW[1..]),
            format!("{OLD} {NEW}\0"),
        ] {
            assert!(parse(&single(&bad)).is_none(), "{bad:?}");
        }
        assert!(parse(b"0000").is_none());
    }

    /// Stores a commit of `tree` with `parents` and returns its ID.
    fn commit(objects: &mut BTreeMap<String, Object>, tree: &str, parents: &[&str]) -> String {
        let mut data = format!("tree {tree}\n");
        for parent in parents {
            data.extend(["parent ", parent, "\n"]);
        }
        data.push_str("author A <a@example.test> 1700000000 +0000\ncommitter A <a@example.test> 1700000000 +0000\n\nMessage\n");
        let id = hash("commit", data.as_bytes());
        objects.insert(id.clone(), ("commit", Arc::from(data.as_bytes())));
        id
    }

    #[test]
    fn merge_push_stores_parents_first_with_every_parent() {
        let mut repository = Repository::default();
        repository.metadata = json!({ "url": "https://localhost/repository" });
        let mut objects = BTreeMap::new();
        let mut files = Vec::new();
        for name in ["base.txt", "left.txt", "right.txt"] {
            let blob = hash("blob", name.as_bytes());
            objects.insert(blob.clone(), ("blob", Arc::from(name.as_bytes())));
            files.push((name, blob));
        }
        let mut tree_of = |indexes: &[usize]| {
            let entries: Vec<_> = indexes
                .iter()
                .map(|index| ("100644", files[*index].0, files[*index].1.as_str()))
                .collect();
            tree(&mut objects, &entries)
        };
        let (base_tree, left_tree) = (tree_of(&[0]), tree_of(&[0, 1]));
        let (right_tree, merge_tree) = (tree_of(&[0, 2]), tree_of(&[0, 1, 2]));
        let base = commit(&mut objects, &base_tree, &[]);
        let left = commit(&mut objects, &left_tree, &[&base]);
        let right = commit(&mut objects, &right_tree, &[&base]);
        let merge = commit(&mut objects, &merge_tree, &[&left, &right]);
        let command = Command {
            old: OLD,
            new: &merge,
            name: "refs/heads/main",
        };
        let commits =
            prepare(&objects, &mut Known::new(&repository), &command).expect("prepare merge");
        let ids: Vec<_> = commits
            .iter()
            .map(|commit| commit.metadata["commitId"].as_str().expect("an ID"))
            .collect();
        assert_eq!(ids, [&base, &left, &right, &merge]);
        let merged = &commits[3].metadata;
        assert_eq!(merged["parents"], json!([left, right]));
        assert_eq!(
            merged["changeCounts"],
            json!({ "Add": 1, "Edit": 0, "Delete": 0 })
        );
        assert_eq!(commits[3].files.len(), 3);
    }

    #[test]
    fn deletion_keeps_the_default_branch_and_branches_in_review() {
        let mut repository = Repository::default();
        repository.metadata = json!({ "defaultBranch": "refs/heads/main" });
        for name in ["main", "review", "old", "moved"] {
            repository
                .refs
                .insert(format!("refs/heads/{name}"), NEW.to_owned());
        }
        let command = |name, old| Command {
            old,
            new: OLD,
            name,
        };
        let request = Request {
            commands: vec![
                command("refs/heads/main", NEW),
                command("refs/heads/review", NEW),
                command("refs/heads/old", NEW),
                command("refs/heads/moved", OLD),
            ],
            report: true,
            sideband: false,
            atomic: false,
            pack: b"",
        };
        let prepared = vec![Ok(Vec::new()); 4];
        let in_review = ["refs/heads/review".to_owned()].into();
        let results = apply(&mut repository, &request, &prepared, ("", &in_review));
        assert_eq!(
            results,
            [
                Err("deleting the repository's default branch is unsupported".to_owned()),
                Err("deleting a branch that an active pull request names as its source or target is unsupported".to_owned()),
                Ok(()),
                Err("the branch moved; fetch and push again".to_owned()),
            ]
        );
        assert_eq!(
            repository.refs.keys().collect::<Vec<_>>(),
            ["refs/heads/main", "refs/heads/moved", "refs/heads/review"]
        );
    }

    #[test]
    fn commit_reads_parents_and_identities() {
        let body = format!(
            "tree {NEW}\nparent {NEW}\nauthor Avery Green <avery@example.test> 1700000000 +0100\ncommitter Casey Reed <casey@example.test> 1700000060 -0500\ngpgsig -----BEGIN-----\n \n -----END-----\n\nSubject\n\nBody\n"
        );
        let commit = parse_commit(body.as_bytes()).expect("parse commit");
        assert_eq!(commit.tree, NEW);
        assert_eq!(commit.parents, [NEW]);
        assert_eq!(commit.author["name"], "Avery Green");
        assert_eq!(commit.author["date"], "2023-11-14T22:13:20Z");
        assert_eq!(commit.committer["email"], "casey@example.test");
        assert_eq!(commit.message, "Subject\n\nBody");

        let merge = body.replace("author", &format!("parent {OLD}\nauthor"));
        let merge = parse_commit(merge.as_bytes()).expect("parse merge");
        assert_eq!(merge.parents, [NEW, OLD]);
        let bad = body.replace("1700000000 +0100", "soon");
        assert!(parse_commit(bad.as_bytes()).is_err());
    }
}
