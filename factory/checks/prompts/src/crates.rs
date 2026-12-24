//! A protocol other than HTTP gets a shared crate before the service is built. The
//! build-protocol-crates step lists, for each protocol a discovered operation uses, the crate
//! that serves it: one that already exists, or one the step built. A missing crate is a defect
//! that sends the step back to build it, so a run never stops for want of one. The step lists
//! one crate for each of those protocols and no other, and changes only those crates, the
//! workspace lockfile, and the workspace manifest as far as enrolling them takes. Without the
//! discovery that shows which protocols the operations use, nothing else is checked. A crate
//! serves a protocol when its manifest says so under `[package.metadata.azure-double]`. A
//! protocol the emulator's server doesn't speak needs no crate: every scope operation this
//! service answers in it sets `served_in` to the file outside the server that answers it, such as
//! a portal page that answers messages between browser frames. Each such file exists at the start
//! outside `crates/`. A run whose operations all use HTTP or such a protocol returns the start
//! unchanged.
//!
//! The checks that read Git run first: the step starts from the target base (under `both`,
//! from the official integration's commit from contract 39) and returns a commit that descends
//! from that start, leaves the service worktree at that commit with nothing
//! uncommitted, changes only the listed crates and the workspace files, keeps every workspace
//! member and setting except to enroll a listed crate, an `existing` crate declares its
//! protocol at the start and a `new` one isn't a package there, each listed crate
//! declares its protocol at the returned commit, and the report names exactly the registry
//! packages its lockfile adds. Only when all of them pass does Cargo run, on copies of the
//! verified start and the returned commit outside every checkout, on the toolchain the checker's
//! repository pins; a temporary directory inside a checkout fails `scratch-inside-checkout`
//! before Cargo runs. At the start, a protocol that a
//! shared crate already serves, a workspace member in `crates/<name>` that declares it, is
//! listed with exactly that crate as `existing`, and a protocol none serves with a `new` one. At
//! the returned commit, the dependency policy check, `cargo xtask deny`, of the repository this
//! check was built from runs against the copy's manifest, so the license each resolved package
//! declares decides and no code or configuration from the commit or the worktree runs; every
//! listed crate is a workspace member; and it is the only member that declares its protocol.
//! The service build then starts from that commit and returns one that contains it.
use crate::{
    Defect, defect,
    late::{changed, commit_id, git, manifest_at},
    run::on_path,
    scope::{items, protocol, text},
};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

/// The workspace files every protocol crate may change beside its own directory.
const WORKSPACE: &[&str] = &["Cargo.toml", "Cargo.lock"];

/// The root of the repository this check was built from, whose dependency policy applies.
const TRUSTED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");

/// The protocols other than HTTP that the discovered operations use.
fn used(discovery: &Value) -> BTreeSet<String> {
    items(&discovery["contract"], "operations")
        .iter()
        .map(|operation| protocol(operation).to_owned())
        .filter(|name| name != "http")
        .collect()
}

/// The operations the scope gives that this service answers, not another one's `provided_by`.
fn answered(scope: &Value) -> impl Iterator<Item = &Value> {
    items(scope, "operations")
        .iter()
        .filter(|operation| text(operation, "provided_by").trim().is_empty())
}

/// Whether a file outside the emulator's server answers `name`: the scope gives operations this
/// service answers in that protocol, and each sets `served_in` to that file.
pub(crate) fn served_outside(scope: &Value, name: &str) -> bool {
    let mut answered = answered(scope)
        .filter(|operation| protocol(operation) == name)
        .peekable();
    answered.peek().is_some()
        && answered.all(|operation| !text(operation, "served_in").trim().is_empty())
}

/// A defect for each `served_in` that isn't a file at `base` outside `crates/`, where the
/// emulator's server lives, so a protocol is left without a crate only for a file that answers
/// it. The path is relative to the repository root with no empty, `.` or `..` segment, so no
/// spelling of a path under `crates/` escapes the prefix test.
fn located(root: &Path, base: &str, scope: &Value) -> Vec<Defect> {
    let paths: BTreeSet<&str> = answered(scope)
        .map(|operation| text(operation, "served_in").trim())
        .filter(|path| !path.is_empty())
        .collect();
    paths
        .into_iter()
        .filter(|path| {
            path.contains('\\')
                || path
                    .split('/')
                    .any(|segment| matches!(segment, "" | "." | ".."))
                || path.starts_with("crates/")
                || git(root, &["cat-file", "-t", &format!("{base}:{path}")])
                    .map_or(true, |kind| kind.trim_ascii() != b"blob")
        })
        .map(|path| {
            defect(
                "served-in-unresolved",
                format!(
                    "{path} isn't a file at {base} outside `crates/`; set `served_in` to the \
                     existing file outside the emulator's server that answers the operation, \
                     or leave it out so the step builds the protocol's crate"
                ),
            )
        })
        .collect()
}

/// The protocols that need a crate: each protocol [`used`] gives, except one that is
/// [`served_outside`] the emulator's server when the step has a scope.
fn needed(discovery: &Value, scope: Option<&Value>) -> BTreeSet<String> {
    used(discovery)
        .into_iter()
        .filter(|name| !scope.is_some_and(|scope| served_outside(scope, name)))
        .collect()
}

/// The package manifest in `directory` at `commit`, when it holds one with a name.
fn package_at(root: &Path, commit: &str, directory: &str) -> Result<Option<toml::Table>, String> {
    let manifest = manifest_at(root, commit, &format!("{directory}/Cargo.toml"))?;
    Ok(manifest.filter(|manifest| {
        manifest
            .get("package")
            .and_then(|package| package.get("name"))
            .is_some_and(toml::Value::is_str)
    }))
}

/// Whether `directory` is where a shared crate lives, `crates/<name>`, the only place the
/// report can name.
fn shared(directory: &str) -> bool {
    let mut parts = directory.split('/');
    parts.next() == Some("crates")
        && parts.next().is_some_and(|name| {
            name.starts_with(|first: char| first.is_ascii_lowercase() || first.is_ascii_digit())
                && name
                    .chars()
                    .all(|part| part.is_ascii_lowercase() || part.is_ascii_digit() || part == '-')
        })
        && parts.next().is_none()
}

/// Whether a package manifest declares that its crate serves `wanted`:
/// `protocol = "<name>"` under `[package.metadata.azure-double]`.
fn serves(manifest: &toml::Table, wanted: &str) -> bool {
    manifest
        .get("package")
        .and_then(|package| package.get("metadata"))
        .and_then(|metadata| metadata.get("azure-double"))
        .and_then(|own| own.get("protocol"))
        .and_then(toml::Value::as_str)
        == Some(wanted)
}

/// The registry packages, by name and version, in `Cargo.lock` at `commit`. A commit without a
/// lockfile resolves none.
fn resolved(root: &Path, commit: &str) -> Result<BTreeSet<(String, String)>, String> {
    let lock = manifest_at(root, commit, "Cargo.lock")?;
    Ok(lock
        .as_ref()
        .and_then(|lock| lock.get("package"))
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|package| package.get("source").is_some())
        .filter_map(|package| {
            let name = package.get("name")?.as_str()?;
            let version = package.get("version")?.as_str()?;
            Some((name.to_owned(), version.to_owned()))
        })
        .collect())
}

/// The registry packages the lockfile at `commit` adds to the one at `base`.
fn added(root: &Path, base: &str, commit: &str) -> Result<BTreeSet<(String, String)>, String> {
    let before = resolved(root, base)?;
    Ok(resolved(root, commit)?
        .into_iter()
        .filter(|package| !before.contains(package))
        .collect())
}

/// The full commit ID that the first line of `target`, blank lines aside, names in the
/// repository at `root`. The lines after it are notes for the run's agents.
fn start(root: &Path, target: &str) -> Result<String, String> {
    let target = target.trim().lines().next().unwrap_or_default().trim_end();
    let named = format!("{target}^{{commit}}");
    let id = git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &named,
        ],
    )
    .map_err(|error| format!("{target}: {error}"))?;
    Ok(String::from_utf8_lossy(&id).trim().to_owned())
}

/// Defects for a reported `base` that isn't the commit `target` names, and for a `commit` that
/// doesn't descend from `base`.
pub(crate) fn started(root: &Path, target: &str, base: &str, commit: &str) -> Vec<Defect> {
    let mut defects = Vec::new();
    match start(root, target) {
        Ok(id) if id == base => {}
        Ok(id) => defects.push(defect(
            "base-mismatch",
            format!("the step reports {base} as its start, but the target base is {id}"),
        )),
        Err(error) => defects.push(defect("target-base-unresolved", error)),
    }
    if git(root, &["merge-base", "--is-ancestor", base, commit]).is_err() {
        defects.push(defect(
            "commit-not-descendant",
            format!("{commit} doesn't descend from {base}"),
        ));
    }
    defects
}

/// Defects for each registry package the lockfile adds that the report leaves out, and for
/// each reported dependency the lockfile doesn't add.
fn reported(root: &Path, base: &str, commit: &str, dependencies: &[&Value]) -> Vec<Defect> {
    let added = match added(root, base, commit) {
        Ok(added) => added,
        Err(error) => return vec![defect("protocol-crate-manifest", error)],
    };
    let listed: BTreeSet<(String, String)> = dependencies
        .iter()
        .map(|dependency| {
            (
                text(dependency, "name").to_owned(),
                text(dependency, "version").to_owned(),
            )
        })
        .collect();
    let mut defects: Vec<Defect> = added
        .difference(&listed)
        .map(|(name, version)| {
            defect(
                "dependency-unreported",
                format!("{name} {version}: Cargo.lock adds it at {commit}; report it"),
            )
        })
        .collect();
    defects.extend(listed.difference(&added).map(|(name, version)| {
        defect(
            "dependency-unresolved",
            format!("{name} {version}: Cargo.lock doesn't add it at {commit}"),
        )
    }));
    defects
}

/// A defect when the service worktree at `root` isn't at `commit` with nothing uncommitted:
/// no changed tracked file and no untracked one. The service build starts from the files on
/// disk, and Cargo reads the workspace from them.
pub(crate) fn checked_out(root: &Path, commit: &str) -> Option<Defect> {
    let head = match git(root, &["rev-parse", "HEAD"]) {
        Ok(head) => String::from_utf8_lossy(&head).trim().to_owned(),
        Err(error) => return Some(defect("worktree-unchecked", error)),
    };
    let status = match git(root, &["status", "--porcelain", "--untracked-files=all"]) {
        Ok(status) => status,
        Err(error) => return Some(defect("worktree-unchecked", error)),
    };
    let status = String::from_utf8_lossy(&status);
    let reason = if head == commit {
        let line = status.lines().next()?;
        format!("`git status` reports `{}`", line.trim_end())
    } else {
        format!("it is at {head}")
    };
    Some(defect(
        "worktree-unchecked",
        format!(
            "the service worktree isn't at {commit} with nothing uncommitted: {reason}; leave \
             it at the returned commit"
        ),
    ))
}

/// A copy of the files of a commit, in a directory of its own under the [`Scratch`] directory,
/// removed when dropped. Cargo inspects the copy, never the service worktree, and reads `.cargo`
/// configuration from every folder above the one it runs in, so the copy sits outside every
/// checkout, which [`scratch`] verifies: a file Git ignores in the service
/// worktree or in the checkout this check was built from, which the documented upgrade makes the
/// same, such as a local `.cargo/config.toml`, can't change what it reads.
struct Snapshot(PathBuf);

impl Drop for Snapshot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
        let _ = fs::remove_file(self.0.with_extension("index"));
    }
}

/// The system's temporary directory, as `TMPDIR`, or `TMP` and `TEMP` on Windows, names it.
#[expect(
    clippy::disallowed_methods,
    reason = "the snapshots must sit outside every checkout, so Cargo reads no configuration from one"
)]
fn temporary() -> PathBuf {
    std::env::temp_dir()
}

/// `path` with every link resolved, without the verbatim prefix Windows adds to a drive path,
/// which Cargo and Git don't accept as a working directory.
fn resolved_path(path: &Path) -> Result<PathBuf, String> {
    let real = fs::canonicalize(path)
        .map_err(|error| format!("cannot resolve {}: {error}", path.display()))?;
    let text = real.to_string_lossy();
    Ok(match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => real,
    })
}

/// The directory this check creates to hold its snapshots, removed with everything in it when
/// dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Creates a new directory under `parent` named `stem` and a number, never one that already
/// exists, so a path planted there, such as a link into a checkout, is never used.
fn create_new(parent: &Path, stem: &str) -> Result<PathBuf, String> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    for _ in 0..64 {
        let path = parent.join(format!(
            "{stem}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(format!("cannot create {}: {error}", path.display())),
        }
    }
    Err(format!(
        "cannot create a new directory named {stem} under {}",
        parent.display()
    ))
}

/// A new directory of this check's own for the snapshots, created under the system's temporary
/// directory and then resolved, with every link, and verified to be outside the service
/// worktree at `root` and the checkout this check was built from. Cargo would otherwise read the
/// checkout's `.cargo` configuration, so the check fails `scratch-inside-checkout` rather than
/// run it there. The location is verified after the directory exists, so what Cargo runs in is
/// the directory verified.
fn scratch(root: &Path) -> Result<Scratch, Defect> {
    let unchecked = |error| defect("scratch-unchecked", error);
    let temporary = resolved_path(&temporary()).map_err(unchecked)?;
    let mut created =
        Scratch(create_new(&temporary, "factory-protocol-crates").map_err(unchecked)?);
    let resolved = resolved_path(&created.0).map_err(unchecked)?;
    for checkout in [root, Path::new(TRUSTED)] {
        let checkout = resolved_path(checkout).map_err(unchecked)?;
        if resolved.starts_with(&checkout) {
            return Err(defect(
                "scratch-inside-checkout",
                format!(
                    "the temporary directory {} is inside the checkout {}, so Cargo would read \
                     its `.cargo` configuration; point `TMPDIR`, or `TMP` and `TEMP` on \
                     Windows, at a directory outside every checkout",
                    temporary.display(),
                    checkout.display()
                ),
            ));
        }
    }
    created.0 = resolved;
    Ok(created)
}

/// Copies the files of `commit` in the repository at `root` into a new snapshot under `parent`.
/// Git writes them through an index of the snapshot's own, so the repository's index, `HEAD` and
/// worktree stay as they are and no hook runs.
fn snapshot(parent: &Path, root: &Path, commit: &str) -> Result<Snapshot, String> {
    let copy = Snapshot(create_new(parent, &commit[..12])?);
    let index = copy.0.with_extension("index");
    for args in [
        &["read-tree", commit][..],
        &["checkout-index", "--all", "--force"],
    ] {
        let ran = Command::new("git")
            .arg("-C")
            .arg(root)
            .arg("--work-tree")
            .arg(&copy.0)
            .args(args)
            .env("GIT_INDEX_FILE", &index)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("cannot run git: {error}"))?;
        if !ran.status.success() {
            return Err(format!(
                "cannot copy {commit}: {}",
                String::from_utf8_lossy(&ran.stderr).trim()
            ));
        }
    }
    Ok(copy)
}

/// The toolchain the repository this check was built from pins in `rust-toolchain.toml`, if any.
fn pinned_toolchain() -> Option<String> {
    let file = fs::read_to_string(Path::new(TRUSTED).join("rust-toolchain.toml")).ok()?;
    let pin: toml::Table = file.parse().ok()?;
    pin.get("toolchain")?
        .get("channel")?
        .as_str()
        .map(str::to_owned)
}

/// Cargo on the toolchain the repository this check was built from pins. Cargo runs outside that
/// repository, where rustup would otherwise pick its default toolchain, or one the copied
/// commit names, so the pin is set explicitly.
fn cargo() -> Command {
    let mut command = on_path("cargo");
    if let Some(channel) = pinned_toolchain() {
        command.env("RUSTUP_TOOLCHAIN", channel);
    }
    command
}

/// The directories, relative to `root` and separated by `/`, of the packages Cargo reports as
/// the workspace's members in the checkout at `root`, as `cargo metadata` lists them: the
/// `members` patterns, less `exclude`, and the path dependencies Cargo enrolls on its own.
fn members(root: &Path) -> Result<BTreeSet<String>, String> {
    let ran = cargo()
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
        ])
        .current_dir(root)
        .output()
        .map_err(|error| format!("cannot run `cargo metadata`: {error}"))?;
    if !ran.status.success() {
        let log = String::from_utf8_lossy(&ran.stderr);
        let reason = log
            .lines()
            .find(|line| line.trim_start().starts_with("error"))
            .unwrap_or("no output")
            .trim()
            .to_owned();
        return Err(format!("`cargo metadata` fails: {reason}"));
    }
    let metadata: Value = serde_json::from_slice(&ran.stdout)
        .map_err(|error| format!("`cargo metadata` prints no JSON: {error}"))?;
    let workspace = Path::new(text(&metadata, "workspace_root"));
    let ids: BTreeSet<&str> = items(&metadata, "workspace_members")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    Ok(items(&metadata, "packages")
        .iter()
        .filter(|package| ids.contains(text(package, "id")))
        .filter_map(|package| {
            let manifest = Path::new(text(package, "manifest_path"));
            let directory = manifest.parent()?.strip_prefix(workspace).ok()?;
            Some(
                directory
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/"),
            )
        })
        .collect())
}

/// Runs the dependency policy check, `cargo xtask deny`, of the repository this check was built
/// from against the manifest in the snapshot of `commit` at `copy`, so the license each resolved
/// package declares decides. The task and its `deny.toml` come from that repository, never from
/// the commit; cargo-deny only reads the commit's manifest and lockfile. Cargo runs in the
/// snapshot's parent directory, outside every checkout, on the toolchain that repository pins,
/// and builds the task through its manifest rather than its `xtask` alias, so no `.cargo`
/// configuration in the repository, the service worktree or a file Git ignores in either applies.
fn policy(copy: &Path, commit: &str) -> Vec<Defect> {
    let Some(outside) = copy.parent() else {
        return vec![defect(
            "dependency-policy-unchecked",
            format!("{} has no parent directory", copy.display()),
        )];
    };
    match cargo()
        .args(["run", "--quiet", "--manifest-path"])
        .arg(Path::new(TRUSTED).join("Cargo.toml"))
        .args(["--package", "xtask", "--", "deny", "--manifest-path"])
        .arg(copy.join("Cargo.toml"))
        .current_dir(outside)
        .output()
    {
        Ok(ran) if ran.status.success() => Vec::new(),
        Ok(ran) => {
            let log = String::from_utf8_lossy(&ran.stderr);
            let reason = log
                .lines()
                .find(|line| line.trim_start().starts_with("error"))
                .or_else(|| log.lines().rev().find(|line| !line.trim().is_empty()))
                .unwrap_or("no output")
                .trim()
                .to_owned();
            vec![defect(
                "dependency-policy",
                format!("`cargo xtask deny` fails at {commit}: {reason}"),
            )]
        }
        Err(error) => vec![defect(
            "dependency-policy-unchecked",
            format!("cannot run `cargo xtask deny`: {error}"),
        )],
    }
}

/// The listed crates the step may change: one per protocol that [`needed`] gives. Defects for a
/// protocol listed twice, a needed protocol without a crate, and an entry for a protocol no
/// discovered operation uses or a file outside the server answers, whose directory grants no
/// paths.
fn selected<'v>(
    listed: &'v [Value],
    discovery: &Value,
    scope: Option<&Value>,
    defects: &mut Vec<Defect>,
) -> Vec<&'v Value> {
    let names: BTreeSet<&str> = listed.iter().map(protocol).collect();
    for name in &names {
        let count = listed
            .iter()
            .filter(|entry| protocol(entry) == *name)
            .count();
        if count > 1 {
            defects.push(defect(
                "protocol-crate-duplicate",
                format!("{name}: {count} entries; list the one crate that serves it"),
            ));
        }
    }
    // Only a crate for a needed protocol is the step's to change; another entry's directory
    // grants no paths.
    let used = used(discovery);
    let needed = needed(discovery, scope);
    for name in &needed {
        if !names.contains(name.as_str()) {
            defects.push(defect(
                "protocol-crate-missing",
                format!(
                    "{name}: build its shared crate in this step; a missing protocol crate never \
                     stops the build"
                ),
            ));
        }
    }
    for name in names.iter().filter(|name| !needed.contains(**name)) {
        let reason = if used.contains(*name) {
            "every scope operation in it sets `served_in`, so a file outside the emulator's \
             server answers it"
        } else {
            "no discovered operation uses it"
        };
        defects.push(defect(
            "protocol-crate-unneeded",
            format!(
                "{name}: {reason}; list only the crates for the protocols other than HTTP that \
                 discovery found and the server speaks"
            ),
        ));
    }
    listed
        .iter()
        .filter(|entry| needed.contains(protocol(entry)))
        .collect()
}

/// The discovery the crate list answers to: a discover-behavior output whose
/// `contract.operations` is an array of operations. Without one, nothing shows which protocols
/// the service uses, so no crate list, the empty one included, can be checked.
fn discovered(discovery: Option<&Value>) -> Result<&Value, Defect> {
    let operations = discovery.map(|discovery| &discovery["contract"]["operations"]);
    match operations.and_then(Value::as_array) {
        Some(operations) if operations.iter().all(Value::is_object) => {
            Ok(discovery.unwrap_or(&Value::Null))
        }
        _ => Err(defect(
            "discovery-missing",
            "pass the discover-behavior output, whose `contract.operations` lists each \
             discovered operation, so the protocols the service uses can be checked",
        )),
    }
}

/// The public contracts the scope gives for `name`: the `contract` of each operation this service
/// answers in that protocol.
fn scoped_contracts<'v>(scope: &'v Value, name: &str) -> BTreeSet<&'v str> {
    items(scope, "operations")
        .iter()
        .filter(|operation| {
            protocol(operation) == name && text(operation, "provided_by").trim().is_empty()
        })
        .map(|operation| text(operation, "contract").trim())
        .filter(|contract| !contract.is_empty())
        .collect()
}

/// Each listed crate follows every public contract the scope gives for its protocol, the ones its
/// builder is told to implement, and no other, never a discovery value such as `unknown`: the
/// URLs in its `contract` and `contracts` together are exactly the scope's. A protocol the scope
/// gives no contract for, such as one only another service answers, is left to discovery.
fn followed(crates: &[&Value], scope: &Value) -> Vec<Defect> {
    crates
        .iter()
        .filter_map(|entry| {
            let name = protocol(entry);
            let wanted = scoped_contracts(scope, name);
            let given: BTreeSet<&str> = std::iter::once(text(entry, "contract"))
                .chain(items(entry, "contracts").iter().filter_map(Value::as_str))
                .collect();
            (!wanted.is_empty() && given != wanted).then(|| {
                let given: Vec<&str> = given.into_iter().collect();
                let wanted: Vec<&str> = wanted.into_iter().collect();
                defect(
                    "protocol-crate-contract",
                    format!(
                        "{name}: {} follows {}; build it from the public contract the scope \
                         gives for {name}, {}, and record exactly those URLs in its `contract` \
                         and `contracts`",
                        text(entry, "crate"),
                        given.join(" and "),
                        wanted.join(" and ")
                    ),
                )
            })
        })
        .collect()
}

/// The build-protocol-crates rules, for the repository at `root`, with the target base the step
/// started from when the workflow passes it, and, from contract 16, the scope whose public
/// contracts the crates follow. Cargo runs only for a report with no other defect,
/// whose commit starts where it should, sits checked out with nothing uncommitted, and changes only the crates that serve the
/// needed protocols and the workspace files.
pub(crate) fn built(
    output: &Value,
    discovery: Option<&Value>,
    target: Option<&str>,
    scope: Option<&Value>,
    root: &Path,
    draft: bool,
) -> Vec<Defect> {
    let mut defects = Vec::new();
    let discovery = match discovered(discovery) {
        Ok(discovery) => discovery,
        Err(missing) => return vec![missing],
    };
    let crates = selected(items(output, "crates"), discovery, scope, &mut defects);
    if let Some(scope) = scope {
        defects.extend(followed(&crates, scope));
    }
    let base = text(output, "base");
    let commit = text(output, "commit");
    // The schema reports a missing or malformed commit ID; Git is never given one.
    if !commit_id(base) || !commit_id(commit) {
        return defects;
    }
    // The start is verified on every path, the unchanged all-HTTP one included.
    match target {
        Some(target) => defects.extend(started(root, target, base, commit)),
        None => defects.push(defect(
            "target-base-unresolved",
            format!("the workflow passes no target base, so {base} can't be verified"),
        )),
    }
    if let Some(scope) = scope {
        defects.extend(located(root, base, scope));
    }
    if base != commit && needed(discovery, scope).is_empty() {
        defects.push(defect(
            "commit-changed",
            format!(
                "no protocol the discovered operations use needs a crate, so return the base \
                 {base} as `commit`, not {commit}"
            ),
        ));
    }
    defects.extend(checked_out(root, commit));
    let granted = associated(root, base, &crates, &mut defects);
    defects.extend(owned(root, base, commit, &granted));
    defects.extend(enrolling(root, base, commit, &granted));
    defects.extend(declared(root, commit, &crates));
    if base == commit && crates.is_empty() {
        return defects;
    }
    let dependencies: Vec<&Value> = crates
        .iter()
        .flat_map(|entry| items(entry, "dependencies"))
        .collect();
    defects.extend(reported(root, base, commit, &dependencies));
    // Cargo runs only for a report with no defect at all, so the base is the verified target
    // base, the commit stays in scope, and the crate list names each protocol once. A draft
    // check stops here, before the first Cargo step.
    if draft || !defects.is_empty() {
        return defects;
    }
    let scratch = match scratch(root) {
        Ok(scratch) => scratch,
        Err(defect) => return vec![defect],
    };
    let parent = &scratch.0;
    let before = match snapshot(parent, root, base).and_then(|copy| members(&copy.0)) {
        Ok(members) => members,
        Err(error) => return vec![defect("protocol-crate-manifest", error)],
    };
    defects.extend(reused(root, base, &crates, &before));
    if !defects.is_empty() {
        return defects;
    }
    let copy = match snapshot(parent, root, commit) {
        Ok(copy) => copy,
        Err(error) => {
            defects.push(defect("commit-uncopied", error));
            return defects;
        }
    };
    let after = match members(&copy.0) {
        Ok(members) => members,
        Err(error) => return vec![defect("protocol-crate-manifest", error)],
    };
    defects.extend(kept(base, commit, &before, &after));
    defects.extend(enrolled(commit, &crates, &after));
    defects.extend(alone(root, commit, &crates, &after));
    // The dependency policy runs Cargo on the whole workspace, so it runs last, for a commit
    // whose members already check out.
    if defects.is_empty() && base != commit {
        defects.extend(policy(&copy.0, commit));
    }
    defects
}

/// A defect for each package Cargo counts among the workspace's members at `base` but not at
/// `commit`. Building a protocol crate enrolls crates and never drops one, including a package
/// that only a path dependency enrolls, which leaves without any change to the root manifest.
fn kept(
    base: &str,
    commit: &str,
    before: &BTreeSet<String>,
    after: &BTreeSet<String>,
) -> Vec<Defect> {
    before
        .difference(after)
        .map(|member| {
            defect(
                "workspace-member-dropped",
                format!(
                    "{member} is a workspace member at {base} but not at {commit}; keep every \
                     member"
                ),
            )
        })
        .collect()
}

/// The listed crates whose directories the step may change, read from Git: an `existing` crate
/// whose manifest at `base` declares the protocol it is listed for, and a `new` one that isn't a
/// package at `base`. Defects for the others. Whether the workspace at `base` already has a
/// crate for the protocol takes Cargo, so [`reused`] checks it once every Git check has passed.
fn associated<'v>(
    root: &Path,
    base: &str,
    crates: &[&'v Value],
    defects: &mut Vec<Defect>,
) -> Vec<&'v Value> {
    let mut granted = Vec::new();
    for entry in crates {
        let directory = text(entry, "crate");
        let wanted = protocol(entry);
        let new = text(entry, "origin") == "new";
        match package_at(root, base, directory) {
            Ok(None) if new => granted.push(*entry),
            Ok(Some(_)) if new => defects.push(defect(
                "protocol-crate-origin",
                format!("{directory} is already a crate at {base}; list it as `existing`"),
            )),
            Ok(None) => defects.push(defect(
                "protocol-crate-origin",
                format!("{directory} isn't a crate at {base}; build it and list it as `new`"),
            )),
            Ok(Some(manifest)) if serves(&manifest, wanted) => granted.push(*entry),
            Ok(Some(_)) => defects.push(defect(
                "protocol-crate-unrelated",
                format!(
                    "{directory} doesn't declare `protocol = \"{wanted}\"` under \
                     `[package.metadata.azure-double]` at {base}; list the crate that serves \
                     {wanted}, or build one"
                ),
            )),
            Err(error) => defects.push(defect("protocol-crate-manifest", error)),
        }
    }
    granted
}

/// Defects for each listed crate that doesn't reuse the workspace's crate for its protocol at
/// the verified `base`. The shared crates there that serve a protocol are the packages in
/// `crates/<name>` that Cargo counts among the workspace's members and whose manifests declare
/// it. When there is one, the report lists exactly that crate as `existing`, whatever else at
/// `base` declares the protocol; when there is none, the report lists a `new` crate.
fn reused(root: &Path, base: &str, crates: &[&Value], members: &BTreeSet<String>) -> Vec<Defect> {
    let mut defects = Vec::new();
    for entry in crates {
        let directory = text(entry, "crate").trim_end_matches('/');
        let wanted = protocol(entry);
        let mut serving = Vec::new();
        for member in members.iter().filter(|member| shared(member)) {
            match package_at(root, base, member) {
                Ok(Some(manifest)) if serves(&manifest, wanted) => serving.push(member.as_str()),
                Ok(_) => {}
                Err(error) => defects.push(defect("protocol-crate-manifest", error)),
            }
        }
        let new = text(entry, "origin") == "new";
        if serving.is_empty() {
            if !new {
                defects.push(defect(
                    "protocol-crate-origin",
                    format!(
                        "{directory} isn't a workspace member that serves {wanted} at {base}; \
                         build the shared crate and list it as `new`"
                    ),
                ));
            }
        } else if new || !serving.contains(&directory) {
            let instead = if new { "building" } else { "listing" };
            defects.push(defect(
                "protocol-crate-reuse",
                format!(
                    "{wanted}: {} already serves it at {base}; list it as `existing` instead of \
                     {instead} {directory}",
                    serving.join(", ")
                ),
            ));
        }
    }
    defects
}

/// A defect for each file `commit` changes since `base` outside the `granted` crates and the
/// workspace's `Cargo.toml` and `Cargo.lock`.
fn owned(root: &Path, base: &str, commit: &str, granted: &[&Value]) -> Vec<Defect> {
    match changed(root, base, commit) {
        Ok(files) => files
            .into_iter()
            .filter(|file| {
                !WORKSPACE.contains(&file.as_str())
                    && !granted.iter().any(|entry| {
                        file.strip_prefix(text(entry, "crate"))
                            .is_some_and(|rest| rest.starts_with('/'))
                    })
            })
            .map(|file| defect("path-not-owned", file))
            .collect(),
        Err(error) => vec![defect("diff-failed", format!("{base}...{commit}: {error}"))],
    }
}

/// The entries of the workspace's `key` array, such as `members`, with any trailing slash
/// dropped.
fn entries(manifest: &toml::Table, key: &str) -> BTreeSet<String> {
    manifest
        .get("workspace")
        .and_then(|workspace| workspace.get(key))
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_str)
        .map(|entry| entry.trim_end_matches('/').to_owned())
        .collect()
}

/// The manifest with the workspace's `members` and `exclude` taken out.
fn settings(mut manifest: toml::Table) -> toml::Table {
    if let Some(workspace) = manifest
        .get_mut("workspace")
        .and_then(toml::Value::as_table_mut)
    {
        workspace.remove("members");
        workspace.remove("exclude");
    }
    manifest
}

/// A defect when the workspace manifest at `commit` changes more than enrolling the `granted`
/// crates needs: it may add a granted crate's directory to `members` and drop one from
/// `exclude`, and nothing else. Every other member and exclusion, and every other setting, stays
/// as it is at `base`. Read from Git, before Cargo runs.
fn enrolling(root: &Path, base: &str, commit: &str, granted: &[&Value]) -> Vec<Defect> {
    let (before, after) = match (
        manifest_at(root, base, "Cargo.toml"),
        manifest_at(root, commit, "Cargo.toml"),
    ) {
        (Ok(before), Ok(after)) => (before.unwrap_or_default(), after.unwrap_or_default()),
        (Err(error), _) | (_, Err(error)) => {
            return vec![defect("protocol-crate-manifest", error)];
        }
    };
    if before == after {
        return Vec::new();
    }
    let listed: BTreeSet<String> = granted
        .iter()
        .map(|entry| text(entry, "crate").trim_end_matches('/').to_owned())
        .collect();
    let (members, enrolled) = (entries(&before, "members"), entries(&after, "members"));
    let (excluded, still) = (entries(&before, "exclude"), entries(&after, "exclude"));
    let unlisted = |entry: &&String| !listed.contains(*entry);
    let mut changes: Vec<String> = members
        .difference(&enrolled)
        .map(|entry| format!("`members` drops {entry}"))
        .collect();
    changes.extend(
        enrolled
            .difference(&members)
            .filter(unlisted)
            .map(|entry| format!("`members` adds {entry}, which the report doesn't list")),
    );
    changes.extend(
        still
            .difference(&excluded)
            .map(|entry| format!("`exclude` adds {entry}")),
    );
    changes.extend(
        excluded
            .difference(&still)
            .filter(unlisted)
            .map(|entry| format!("`exclude` drops {entry}, which the report doesn't list")),
    );
    if settings(before) != settings(after) {
        changes.push("a workspace setting other than `members` or `exclude` changes".to_owned());
    }
    if changes.is_empty() {
        return Vec::new();
    }
    vec![defect(
        "workspace-manifest-changed",
        format!(
            "Cargo.toml at {commit}: {}; change it only to enroll the listed crates",
            changes.join("; ")
        ),
    )]
}

/// Defects for each listed crate at `commit` that has no package manifest or whose manifest
/// doesn't declare the protocol it is listed for. Read from Git, before Cargo runs.
fn declared(root: &Path, commit: &str, crates: &[&Value]) -> Vec<Defect> {
    let mut defects = Vec::new();
    for entry in crates {
        let directory = text(entry, "crate");
        let wanted = protocol(entry);
        match package_at(root, commit, directory) {
            Ok(Some(manifest)) if serves(&manifest, wanted) => {}
            Ok(Some(_)) => defects.push(defect(
                "protocol-crate-unrelated",
                format!(
                    "{directory} doesn't declare `protocol = \"{wanted}\"` under \
                     `[package.metadata.azure-double]` at {commit}"
                ),
            )),
            Ok(None) => defects.push(defect(
                "protocol-crate-unbuilt",
                format!("{directory} has no package manifest at {commit}"),
            )),
            Err(error) => defects.push(defect("protocol-crate-manifest", error)),
        }
    }
    defects
}

/// A defect for each listed crate Cargo doesn't count among the workspace's `members` at
/// `commit`.
fn enrolled(commit: &str, crates: &[&Value], members: &BTreeSet<String>) -> Vec<Defect> {
    crates
        .iter()
        .map(|entry| text(entry, "crate"))
        .filter(|directory| !members.contains(directory.trim_end_matches('/')))
        .map(|directory| {
            defect(
                "protocol-crate-outside-workspace",
                format!("{directory} isn't a workspace member at {commit}"),
            )
        })
        .collect()
}

/// A defect for each listed protocol that more than one workspace member at `commit` declares
/// it serves, whether the report names them or Cargo enrolls one on its own, such as a path
/// dependency inside the listed crate: every service shares the one crate for its protocol.
fn alone(root: &Path, commit: &str, crates: &[&Value], members: &BTreeSet<String>) -> Vec<Defect> {
    let mut defects = Vec::new();
    for entry in crates {
        let wanted = protocol(entry);
        let mut found = Vec::new();
        for directory in members {
            match package_at(root, commit, directory) {
                Ok(manifest)
                    if manifest
                        .as_ref()
                        .is_some_and(|manifest| serves(manifest, wanted)) =>
                {
                    found.push(directory.as_str());
                }
                Ok(_) => {}
                Err(error) => defects.push(defect("protocol-crate-manifest", error)),
            }
        }
        if found.len() > 1 {
            defects.push(defect(
                "protocol-crate-duplicate-member",
                format!(
                    "{wanted}: {} serve it at {commit}; keep one shared crate for the \
                     protocol and list it",
                    found.join(", ")
                ),
            ));
        }
    }
    defects
}

/// The service build starts from the commit that holds the protocol crates, or from contract 21
/// the commit that holds the service's registration: the `commit` of `crates`, the output of
/// the step `from` names. When `in_repository`, as from contract 4, where the build's commit
/// is read from the repository at `root`, the commit it returns must also contain that commit.
pub(crate) fn based(
    build: &Value,
    crates: Option<&Value>,
    from: &str,
    root: &Path,
    in_repository: bool,
) -> Vec<Defect> {
    let Some(crates) = crates else {
        return Vec::new();
    };
    let holding = text(crates, "commit");
    if !commit_id(holding) {
        return Vec::new();
    }
    let mut defects = Vec::new();
    let base = text(build, "base");
    if !base.is_empty() && base != holding {
        defects.push(defect(
            "base-mismatch",
            format!("the build starts from {base}, not the {from} commit {holding}"),
        ));
    }
    let commit = text(build, "commit");
    if in_repository
        && commit_id(commit)
        && git(root, &["merge-base", "--is-ancestor", holding, commit]).is_err()
    {
        defects.push(defect(
            "protocol-crates-dropped",
            format!("{commit} doesn't contain the {from} commit {holding}"),
        ));
    }
    defects
}
