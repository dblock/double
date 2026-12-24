use std::collections::BTreeMap;
use std::env;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command};

/// The portal source directory `node build.mjs` runs in. Overridable with
/// `XTASK_PORTAL_DIR` so tests can point at a stand-in directory (for
/// example one with no `node_modules`) without touching the real `portal/`.
#[expect(
    clippy::disallowed_methods,
    reason = "tooling reads its configuration from its own command line and environment"
)]
fn portal_dir() -> PathBuf {
    env::var_os("XTASK_PORTAL_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../portal"),
        PathBuf::from,
    )
}

/// Where the build's output ends up. Overridable with `XTASK_PORTAL_DIST` so
/// tests can check and restore a throwaway copy of `portal/dist` instead of
/// the real one, even though the build still runs against the real
/// `portal/` sources and `node_modules`.
#[expect(
    clippy::disallowed_methods,
    reason = "tooling reads its configuration from its own command line and environment"
)]
fn dist_dir() -> PathBuf {
    env::var_os("XTASK_PORTAL_DIST").map_or_else(|| portal_dir().join("dist"), PathBuf::from)
}

/// Runs `build.mjs` into a throwaway staging directory, then syncs only the
/// files that changed from there into `dist`, so a file the build happens
/// to rewrite identically keeps its original modified time instead of
/// forcing a downstream tool (such as a `cargo:rerun-if-changed` build
/// script) to treat it as changed.
#[expect(
    clippy::disallowed_methods,
    reason = "tooling reads its configuration from its own command line and environment"
)]
pub(super) fn run() -> Result<(), Box<dyn Error>> {
    let portal = portal_dir();
    if !portal.join("node_modules").is_dir() {
        return Err(
            "portal/node_modules is missing; run `bash xtask/ci/prepare.sh portal` first (missing prerequisite: portal/node_modules)"
                .into(),
        );
    }
    let staging = env::temp_dir().join(format!("xtask-portal-assets-build-{}", process::id()));
    let _ = fs::remove_dir_all(&staging);
    let status = Command::new("node")
        .arg("build.mjs")
        .arg(&staging)
        .current_dir(&portal)
        .status()
        .map_err(|error| format!("could not start node; check that Node.js is on PATH: {error}"));
    let result = match status {
        Ok(status) if status.success() => {
            snapshot(&staging).and_then(|built| sync_dir(&dist_dir(), &built))
        }
        Ok(status) => Err(format!("portal asset build failed: {status}").into()),
        Err(error) => Err(error.into()),
    };
    let _ = fs::remove_dir_all(&staging);
    result
}

/// Snapshot of every file under a directory, keyed by its path relative to
/// that directory, with each file's exact on-disk bytes. `portal/dist` is
/// marked `-text` in `.gitattributes` and embedded verbatim at compile time,
/// so a line-ending difference (for example from a tool that reintroduces
/// CRLF) is real staleness, not a checkout artifact, and must not be
/// normalized away.
type Snapshot = BTreeMap<PathBuf, Vec<u8>>;

fn snapshot(dir: &Path) -> Result<Snapshot, Box<dyn Error>> {
    fn walk(root: &Path, dir: &Path, out: &mut Snapshot) -> Result<(), Box<dyn Error>> {
        if !dir.exists() {
            return Ok(());
        }
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                walk(root, &path, out)?;
            } else {
                let relative = path.strip_prefix(root)?.to_path_buf();
                out.insert(relative, fs::read(&path)?);
            }
        }
        Ok(())
    }

    let mut out = Snapshot::new();
    walk(dir, dir, &mut out)?;
    Ok(out)
}

/// Replaces `dir`'s contents on disk with exactly the files and bytes in
/// `target`, regardless of what wrote to `dir` in between. Only adds,
/// removes, or overwrites a file when its content actually differs from
/// what's already there, so an unchanged file keeps its original modified
/// time.
fn sync_dir(dir: &Path, target: &Snapshot) -> Result<(), Box<dyn Error>> {
    let current = snapshot(dir).unwrap_or_default();
    for relative in current.keys() {
        if !target.contains_key(relative) {
            fs::remove_file(dir.join(relative))?;
        }
    }
    for (relative, bytes) in target {
        if current.get(relative) != Some(bytes) {
            let path = dir.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(path, bytes)?;
        }
    }
    Ok(())
}

/// Checks that `portal/dist` is exactly what building the portal sources
/// produces right now, leaving `portal/dist` as it found it either way.
///
/// The build writes its output to a staging directory and only syncs
/// changed files into `portal/dist`, so this snapshots `portal/dist` first,
/// rebuilds, compares, and syncs the snapshot back. Comparison is byte-for-
/// byte: `portal/dist` is `-text` and embedded verbatim, so even a
/// line-ending-only difference counts as stale.
///
/// # Errors
///
/// Returns an error naming each file the build adds, removes, or changes
/// when `portal/dist` doesn't match the sources, an error from the build
/// itself, or an error naming a missing prerequisite (Node.js, or
/// `portal/node_modules`) when the build can't run at all.
pub(super) fn check() -> Result<(), Box<dyn Error>> {
    let dist = dist_dir();
    let before = snapshot(&dist)?;
    let build_result = run();
    let after = snapshot(&dist);
    sync_dir(&dist, &before)?;
    build_result?;
    let after = after?;

    let mut stale: Vec<String> = Vec::new();
    for path in before
        .keys()
        .chain(after.keys())
        .collect::<std::collections::BTreeSet<_>>()
    {
        match (before.get(path), after.get(path)) {
            (Some(_), None) => stale.push(format!(
                "{} (the build no longer writes it)",
                path.display()
            )),
            (None, Some(_)) => {
                stale.push(format!("{} (the build writes a new file)", path.display()));
            }
            (Some(before), Some(after)) if before != after => {
                stale.push(format!(
                    "{} (the build writes different content)",
                    path.display()
                ));
            }
            _ => {}
        }
    }

    if stale.is_empty() {
        Ok(())
    } else {
        stale.sort();
        stale.dedup();
        Err(format!(
            "portal/dist is stale; building the portal sources now produces different output for: {}. Run `cargo xtask portal-assets` and commit portal/dist.",
            stale.join(", ")
        )
        .into())
    }
}

#[cfg(test)]
mod tests {
    const WORKFLOW: &str = ".github/workflows/ci-portal.yml";

    /// The portal job runs the image's checks as four groups side by side. Together the groups
    /// run every command that the image runs by default, so a check added to the image can't go
    /// missing from the pull request checks. `xtask/tests/portal_check_script.rs` runs the script.
    #[test]
    fn the_portal_job_runs_every_command_of_the_portal_check_image() {
        let root = crate::workspace_root();
        let read = |path: &str| std::fs::read_to_string(root.join(path)).expect("readable");
        let image = read("portal/Containerfile.test");
        let command = image
            .lines()
            .find_map(|line| line.strip_prefix("CMD [\"sh\", \"-ec\", \""))
            .and_then(|rest| rest.strip_suffix("\"]"))
            .expect("the image's command is one sh -ec line");
        assert!(
            read(WORKFLOW).contains(
                "run: bash xtask/ci/portal-check.sh \"$PORTAL_CHECK_IMAGE\" \"$RUNNER_TEMP\""
            ),
            "the portal job runs the script"
        );
        let script = read("xtask/ci/portal-check.sh");
        let list = script
            .split_once("commands=(\n")
            .and_then(|(_, rest)| rest.split_once("\n)\n"))
            .map(|(list, _)| list)
            .expect("the script lists its groups in `commands`");
        // The management suite runs as two groups: one file, and every file but that one. The
        // two together are the package's `test:management` script, with its options.
        let package = read("portal/package.json");
        let management = "node --test --test-concurrency=1 tests/management/*.test.mjs";
        assert!(
            package.contains(&format!("\"test:management\": \"{management}\"")),
            "the script splits the `test:management` command, so the two have to change together"
        );
        let slow = "tests/management/accessibility.test.mjs";
        assert!(root.join("portal").join(slow).is_file(), "{slow}");
        let (start, files) = management.rsplit_once(' ').expect("the files come last");
        let one = format!("{start} {slow}");
        let others = format!("{start} $(ls {files} | grep -v /accessibility.test.mjs)");
        let mut split = std::collections::BTreeSet::new();
        let listed: Vec<Vec<&str>> = list
            .lines()
            .map(|line| {
                let group = line.trim().trim_matches(['"', '\'']);
                group
                    .split(" && ")
                    .map(|run| {
                        if run == one || run == others {
                            split.insert(run);
                            "npm run test:management"
                        } else {
                            run
                        }
                    })
                    .collect()
            })
            .collect();
        assert_eq!(
            split.len(),
            2,
            "both halves of the management suite run: {list}"
        );
        // The build rewrites the generated extension files, so the check of the checked-in ones
        // has to come first in its group.
        for group in &listed {
            if let Some(check) = group
                .iter()
                .position(|run| *run == "npm run check:extensions-dist")
            {
                let build = group.iter().position(|run| *run == "npm run build");
                assert!(build.is_none_or(|build| check < build), "{group:?}");
            }
        }
        let groups: Vec<&str> = listed.into_iter().flatten().collect();

        let steps: Vec<&str> = command.split(" && ").collect();
        assert!(steps.len() >= 5, "{steps:?}");
        for step in steps {
            assert!(
                groups.contains(&step),
                "the portal job doesn't run `{step}`: {groups:?}"
            );
        }
    }
}
