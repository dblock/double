//! Chooses the version of a build of `azure-double` from the manifest, `AZURE_DOUBLE_VERSION`, and
//! Git, by the rule in `crates/azure-double/build/version.rs`, which the executable's build script
//! reads too. `cargo xtask version` prints it, and `cargo xtask package`, `image`, and
//! `artifact-check` name their files with it, so the files and the executable agree.

#[path = "../../crates/azure-double/build/version.rs"]
mod rule;

use std::error::Error;
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::Path;
use std::process::{Command, Stdio};

pub use rule::VARIABLE;
use rule::{Commit, identity};

use crate::package;

const USAGE: &str = "Usage: cargo xtask version";

/// Prints the version of a build of this checkout.
///
/// # Errors
///
/// Returns an error when an argument is given, `cargo metadata` fails, or the version can't be
/// chosen.
pub fn run(args: impl IntoIterator<Item = OsString>) -> Result<(), Box<dyn Error>> {
    if args.into_iter().next().is_some() {
        return Err(USAGE.into());
    }
    let version = package::metadata()?.version;
    writeln!(io::stdout().lock(), "{version}")?;
    Ok(())
}

/// The version of a build of the checkout at `root`, whose manifest version is `manifest`, with
/// `overridden`, the value of [`VARIABLE`].
///
/// # Errors
///
/// Returns an error when `overridden` isn't a release version, the manifest's version, or, when the
/// manifest's version is plain, a development version of it.
pub fn resolve(root: &Path, manifest: &str, overridden: Option<&str>) -> Result<String, String> {
    identity(manifest, overridden, commit(root).as_ref())
}

/// The version that the checkout declares: `overridden`, the value of [`VARIABLE`], when it's set
/// and not empty, and otherwise the manifest's version `manifest`, with `-dev` unless it's stamped.
/// A release tag on the commit doesn't change it.
///
/// # Errors
///
/// Returns an error when `overridden` isn't a release version, the manifest's version, or, when the
/// manifest's version is plain, a development version of it.
pub fn declared(manifest: &str, overridden: Option<&str>) -> Result<String, String> {
    identity(manifest, overridden, None)
}

/// What Git reports about the working tree at `root`, or `None` when `root` isn't the top of a
/// Git working tree with a commit, or Git can't read it, as in a source archive or a checkout
/// that another account owns.
fn commit(root: &Path) -> Option<Commit> {
    let top = git(root, &["rev-parse", "--show-toplevel"])?;
    if Path::new(top.trim_end()).canonicalize().ok()? != root.canonicalize().ok()? {
        return None;
    }
    let (id, dirty) = head(root)?;
    let tags = git(root, &["tag", "--points-at", "HEAD"])?
        .lines()
        .map(str::to_owned)
        .collect();
    Some(Commit { id, dirty, tags })
}

/// The ID of the commit checked out at `root`, and whether tracked files differ from it, or `None`
/// when Git can't read them.
pub(crate) fn head(root: &Path) -> Option<(String, bool)> {
    let id = git(root, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])?
        .trim_end()
        .to_owned();
    // Untracked files don't count: a build reads only the files that Cargo's manifests and the
    // tracked sources name, and a new source file is read only after a tracked file names it.
    let dirty = !git(
        root,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain",
            "--untracked-files=no",
        ],
    )?
    .is_empty();
    Some((id, dirty))
}

/// The standard output of `git` with `args` in `dir`, or `None` when it fails. The variables that
/// point Git at another repository are removed, so `dir` alone chooses it.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;

    /// A scratch directory that holds Git repositories, removed when the test ends.
    struct Scratch(PathBuf);

    impl Scratch {
        #[expect(
            clippy::disallowed_methods,
            reason = "the test harness owns its environment, arguments, and scratch directories"
        )]
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("xtask-version-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("the scratch directory is created");
            fs::write(dir.join("gitconfig"), "").expect("an empty Git configuration");
            Self(dir)
        }

        /// Runs `git` in `dir` with only this test's identity, so the account's Git configuration
        /// can't sign or change a commit, and returns its standard output.
        fn git(&self, dir: &Path, args: &[&str]) -> String {
            let output = Command::new("git")
                .arg("-C")
                .arg(dir)
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.com",
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "tag.gpgsign=false",
                    "-c",
                    "init.defaultBranch=main",
                ])
                .args(args)
                .env("GIT_CONFIG_GLOBAL", self.0.join("gitconfig"))
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .env_remove("GIT_INDEX_FILE")
                .output()
                .expect("git starts");
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).expect("git prints UTF-8")
        }

        /// A new repository named `name` with one commit of `Cargo.toml`, and that commit's name.
        fn repository(&self, name: &str) -> (PathBuf, String) {
            let dir = self.0.join(name);
            fs::create_dir_all(&dir).expect("the repository directory is created");
            self.git(&dir, &["init", "--quiet"]);
            fs::write(dir.join("Cargo.toml"), "[workspace]\n").expect("a tracked file");
            self.git(&dir, &["add", "Cargo.toml"]);
            self.git(&dir, &["commit", "--quiet", "--message", "First"]);
            let head = self.head(&dir);
            (dir, head)
        }

        fn head(&self, dir: &Path) -> String {
            self.git(dir, &["rev-parse", "HEAD"]).trim_end().to_owned()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn version(dir: &Path, manifest: &str) -> String {
        resolve(dir, manifest, None).expect("the version is chosen")
    }

    #[test]
    fn a_clean_commit_is_a_development_version_that_names_it_in_every_clone() {
        let scratch = Scratch::new("clean");
        let (dir, head) = scratch.repository("origin");
        let expected = format!("0.1.0-dev+{}", &head[..12]);
        assert_eq!(version(&dir, "0.1.0"), expected);

        // A full clone and a clone of depth 1, as CI checks out, give the same version.
        let origin = format!("file://{}", dir.display());
        let full = scratch.0.join("full");
        let shallow = scratch.0.join("shallow");
        scratch.git(&scratch.0, &["clone", "--quiet", &origin, "full"]);
        scratch.git(
            &scratch.0,
            &["clone", "--quiet", "--depth", "1", &origin, "shallow"],
        );
        assert_eq!(version(&full, "0.1.0"), expected);
        assert_eq!(version(&shallow, "0.1.0"), expected);

        // The next commit gets its own version.
        fs::write(dir.join("Cargo.toml"), "[workspace]\nmembers = []\n").expect("a change");
        scratch.git(&dir, &["commit", "--quiet", "--all", "--message", "Second"]);
        let next = scratch.head(&dir);
        assert_ne!(next, head);
        assert_eq!(version(&dir, "0.1.0"), format!("0.1.0-dev+{}", &next[..12]));
    }

    #[test]
    fn a_changed_tracked_file_marks_the_version_dirty_and_an_untracked_file_does_not() {
        let scratch = Scratch::new("dirty");
        let (dir, head) = scratch.repository("repository");
        fs::write(dir.join("notes.txt"), "untracked").expect("an untracked file");
        assert_eq!(version(&dir, "0.1.0"), format!("0.1.0-dev+{}", &head[..12]));

        fs::write(dir.join("Cargo.toml"), "[workspace]\nmembers = []\n").expect("a change");
        assert_eq!(
            version(&dir, "0.1.0"),
            format!("0.1.0-dev+{}.dirty", &head[..12])
        );
        scratch.git(&dir, &["add", "Cargo.toml"]);
        assert_eq!(
            version(&dir, "0.1.0"),
            format!("0.1.0-dev+{}.dirty", &head[..12]),
            "a staged change is a change too"
        );
    }

    #[test]
    fn the_release_tag_keeps_its_exact_version_while_the_tree_is_clean() {
        let scratch = Scratch::new("tagged");
        let (dir, head) = scratch.repository("repository");
        for other in ["v0.2.0-next.1", "0.2.0", "v0.2", "v00.2.0", "v0.2.0.1"] {
            scratch.git(&dir, &["tag", other]);
        }
        assert_eq!(
            version(&dir, "0.1.0"),
            format!("0.1.0-dev+{}", &head[..12]),
            "only the tag of a stable release names a release"
        );
        scratch.git(&dir, &["tag", "v0.0.9"]);
        assert_eq!(version(&dir, "0.1.0"), "0.0.9");
        scratch.git(&dir, &["tag", "v0.0.10"]);
        assert_eq!(version(&dir, "0.1.0"), "0.0.10", "the highest release wins");

        fs::write(dir.join("Cargo.toml"), "[workspace]\nmembers = []\n").expect("a change");
        assert_eq!(
            version(&dir, "0.1.0"),
            format!("0.1.0-dev+{}.dirty", &head[..12])
        );
        scratch.git(&dir, &["commit", "--quiet", "--all", "--message", "After"]);
        let after = scratch.head(&dir);
        assert_eq!(
            version(&dir, "0.1.0"),
            format!("0.1.0-dev+{}", &after[..12])
        );
    }

    #[test]
    fn a_stamped_manifest_keeps_its_exact_version() {
        let scratch = Scratch::new("stamped");
        let (dir, _) = scratch.repository("repository");
        let plain = scratch.0.join("plain");
        fs::create_dir_all(&plain).expect("a directory without Git");
        for stamped in ["0.1.0-next.3", "0.1.0+local"] {
            assert_eq!(version(&dir, stamped), stamped);
            assert_eq!(version(&plain, stamped), stamped);
        }
    }

    #[test]
    fn a_build_without_git_is_a_development_version_without_a_commit() {
        let scratch = Scratch::new("no-git");
        let plain = scratch.0.join("plain");
        fs::create_dir_all(&plain).expect("a directory without Git");
        assert_eq!(version(&plain, "0.1.0"), "0.1.0-dev");

        // A source folder inside another repository isn't that repository's commit.
        let (dir, _) = scratch.repository("outer");
        let inner = dir.join("unpacked");
        fs::create_dir_all(&inner).expect("a folder inside the repository");
        assert_eq!(version(&inner, "0.1.0"), "0.1.0-dev");

        // A repository without a commit has no commit to name.
        let empty = scratch.0.join("empty");
        fs::create_dir_all(&empty).expect("the repository directory is created");
        scratch.git(&empty, &["init", "--quiet"]);
        assert_eq!(version(&empty, "0.1.0"), "0.1.0-dev");
    }

    #[test]
    fn the_variable_sets_the_version_of_a_release_build() {
        let scratch = Scratch::new("variable");
        let (dir, head) = scratch.repository("repository");
        for release in ["0.1.0", "0.2.0", "0.1.0-next.1", "10.20.30-next.176"] {
            assert_eq!(
                resolve(&dir, "0.1.0", Some(release)),
                Ok(release.to_owned()),
                "the release builds its version before the tag exists"
            );
        }
        assert_eq!(
            resolve(&dir, "0.1.0", Some("")),
            Ok(format!("0.1.0-dev+{}", &head[..12])),
            "an empty value is no value"
        );
        assert_eq!(
            resolve(&dir, "0.1.0", Some("0.1.0-dev+local.1")),
            Ok("0.1.0-dev+local.1".to_owned())
        );
        for (manifest, wrong) in [
            ("0.1.0", "0.2.0-dev"),
            ("0.1.0", "v0.2.0"),
            ("0.1.0", "0.2"),
            ("0.1.0", "0.2.0.1"),
            ("0.1.0", "00.2.0"),
            ("0.1.0", "+0.2.0"),
            ("0.1.0", "0.2.0-rc.1"),
            ("0.1.0", "0.2.0-next.01"),
            ("0.1.0", "0.2.0-next.1-next.2"),
            ("0.1.0", "0.1.0-dev+"),
            ("0.1.0", "0.1.0-devel"),
            ("0.1.0-next.3", "0.1.0-next.3-dev"),
            ("0.1.0+local", "0.1.0+local-dev"),
        ] {
            let error = resolve(&dir, manifest, Some(wrong)).expect_err(wrong);
            assert!(
                error.starts_with(&format!(
                    "{VARIABLE} is {wrong:?}, which isn't a release version"
                )),
                "{error}"
            );
            assert!(
                error.contains(&format!("the version {manifest} that")),
                "{error}"
            );
            assert_eq!(
                error.contains(&format!("such as {manifest}-dev")),
                manifest == "0.1.0",
                "the error suggests only values that a build accepts: {error}"
            );
            assert_eq!(
                resolve(&dir, manifest, Some(manifest)),
                Ok(manifest.to_owned())
            );
        }
    }
}
