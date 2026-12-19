//! Runs `cargo xtask notices` on the fixture workspaces in
//! `tests/notices-fixtures`.
//!
//! Every run copies the fixtures into a new directory of its own under the
//! system temporary directory, so a test can change its copy and runs never
//! share inputs. Most fixtures depend only on path crates in
//! `tests/notices-fixtures/vendor`, and each of those runs gets an empty
//! Cargo home and runs Cargo offline, so no run reads a registry. One test
//! builds its own fixture with a local git dependency instead, to check that
//! the task fetches a dependency a fresh Cargo home has never cloned; that
//! clone reads only a repository on disk, so the test still reaches no
//! network, even though Cargo doesn't run that one fetch `--offline`.

use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const NOTICES: &str = "THIRD-PARTY-NOTICES.txt";

/// The file name of the empty stand-in global git config, created once per
/// `Run` root by `GitUpstream::init` and reused by every Cargo command that
/// shares that root, so none of them read the host's real git config either.
const GIT_GLOBAL_CONFIG_STAND_IN: &str = "git-global-config-empty";

/// The copy of the notices that the executable embeds and serves.
const PORTAL_COPY: &str = "portal/dist/notices.txt";

/// The hand-edited notices of the portal's web assets.
const PORTAL_NOTICES: &str = "portal/THIRD-PARTY-NOTICES.txt";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask sits inside the workspace")
        .join("tests")
        .join("notices-fixtures")
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("the copy's directory is created");
    for entry in fs::read_dir(from).expect("the fixture directory is readable") {
        let entry = entry.expect("the fixture entry is readable");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("the entry has a type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("the fixture file is copied");
        }
    }
}

/// One run's copy of the fixtures and its empty Cargo home. Dropping it
/// removes the directory.
struct Run {
    root: PathBuf,
}

impl Run {
    fn new(name: &str) -> Self {
        let parent = env::temp_dir().join("azure-double-notices-tests");
        fs::create_dir_all(&parent).expect("the parent of the test runs is created");
        let mut number = 0_u32;
        loop {
            let root = parent.join(format!("{name}-{number}"));
            match fs::create_dir(&root) {
                Ok(()) => {
                    copy_dir(&fixtures(), &root.join("fixtures"));
                    fs::create_dir(root.join("cargo-home")).expect("the Cargo home is created");
                    return Self { root };
                }
                Err(error) if error.kind() == ErrorKind::AlreadyExists => number += 1,
                Err(error) => panic!("{} isn't created: {error}", root.display()),
            }
        }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.root.join("fixtures").join(relative)
    }

    /// Runs a Cargo command with this run's Cargo home, offline, using the
    /// toolchain that builds the tests.
    fn cargo(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        let cargo = PathBuf::from(env!("CARGO"));
        let rustc = cargo.with_file_name(format!("rustc{}", env::consts::EXE_SUFFIX));
        if rustc.is_file() {
            command.env("RUSTC", rustc);
        }
        command
            .env("CARGO", &cargo)
            .env("CARGO_HOME", self.root.join("cargo-home"))
            .env("CARGO_NET_OFFLINE", "true")
            .env_remove("CARGO_TARGET_DIR")
            // cargo xtask ci runs every step, including this one, with
            // CARGO_BUILD_WARNINGS=deny. The "complete" fixture's
            // build-dependency is deliberately unused by any build script,
            // to prove a build-only dependency never ships in the notices;
            // without clearing the inherited variable here, the warning
            // that proves that turns into an error that fails the fixture
            // run instead.
            .env_remove("CARGO_BUILD_WARNINGS");
        command
    }

    fn notices(&self, fixture: &str, args: &[&str]) -> Output {
        self.cargo(Path::new(env!("CARGO_BIN_EXE_xtask")))
            .arg("notices")
            .args(args)
            .arg("--manifest-path")
            .arg(self.path(fixture).join("Cargo.toml"))
            .output()
            .expect("xtask starts")
    }

    fn read_notices(&self, fixture: &str) -> String {
        fs::read_to_string(self.path(fixture).join(NOTICES)).expect("the notices are readable")
    }

    /// Runs `cargo xtask notices` with this run's empty Cargo home, but
    /// without forcing `CARGO_NET_OFFLINE` to `true`, so the task can still
    /// clone a local git dependency the way a user's checkout would. It's
    /// explicitly set to `false`, not merely cleared, so an ancestor
    /// `.cargo/config.toml` that sets `net.offline = true` can't make the
    /// clone fail either: environment variables outrank config files. The
    /// task's own `cargo metadata` and `cargo tree` reads stay `--offline`
    /// regardless, because the task passes that flag itself; this only
    /// tests that the task fetches first, into a cache this run's other
    /// tests never share. Runs with its current directory set to this run's
    /// own root, outside the repository checkout, so Cargo and git can't
    /// pick up a workspace-level config file from the directory the test
    /// binary happens to inherit. That root sits under the system temporary
    /// directory, which on Windows is itself inside the user's profile, so a
    /// parent Cargo config can still be read; `CARGO_NET_OFFLINE=false`
    /// above neutralises a `net.offline = true` there, and
    /// `CARGO_NET_GIT_FETCH_WITH_CLI=false` keeps the one git fetch this
    /// test allows from honoring a parent config's credential helper or URL
    /// rewrite. `GIT_CONFIG_GLOBAL`/`GIT_CONFIG_NOSYSTEM=1` likewise keep
    /// that fetch from reading the host's real git config.
    fn notices_from_a_fresh_cache(&self, fixture: &str, args: &[&str]) -> Output {
        let mut command = self.cargo(Path::new(env!("CARGO_BIN_EXE_xtask")));
        command
            .env("CARGO_NET_OFFLINE", "false")
            .env("CARGO_NET_GIT_FETCH_WITH_CLI", "false")
            .env(
                "GIT_CONFIG_GLOBAL",
                self.root.join(GIT_GLOBAL_CONFIG_STAND_IN),
            )
            .env("GIT_CONFIG_NOSYSTEM", "1");
        command
            .current_dir(&self.root)
            .arg("notices")
            .args(args)
            .arg("--manifest-path")
            .arg(self.path(fixture).join("Cargo.toml"))
            .output()
            .expect("xtask starts")
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "status {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        stderr(output)
    );
}

#[test]
fn missing_license_text_fails_and_names_the_crate() {
    let run = Run::new("missing-license");

    for args in [&["--check"][..], &[]] {
        let output = run.notices("missing-license", args);

        assert!(!output.status.success(), "{args:?} succeeded");
        let message = stderr(&output);
        assert!(
            message.contains("unlicensed-dependency 0.1.0"),
            "{args:?}: {message}"
        );
        assert!(
            !message
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                .any(|word| word == "licensed-dependency"),
            "{args:?} names a crate that ships its license: {message}"
        );
    }
    for file in [NOTICES, PORTAL_COPY] {
        assert!(
            !run.path("missing-license").join(file).exists(),
            "the task wrote {file} without a crate's license"
        );
    }
}

#[test]
fn changed_dependency_version_reports_stale() {
    let run = Run::new("stale");
    assert_success(&run.notices("complete", &[]));
    assert_success(&run.notices("complete", &["--check"]));

    let manifest = run.path("vendor/licensed-dependency/Cargo.toml");
    let changed = fs::read_to_string(&manifest)
        .expect("the dependency manifest is readable")
        .replace("version = \"0.1.0\"", "version = \"0.2.0\"");
    fs::write(&manifest, changed).expect("the dependency manifest is written");
    let lock = run
        .cargo(Path::new(env!("CARGO")))
        .args(["generate-lockfile", "--offline", "--manifest-path"])
        .arg(run.path("complete/Cargo.toml"))
        .output()
        .expect("cargo starts");
    assert_success(&lock);

    let output = run.notices("complete", &["--check"]);

    assert!(
        !output.status.success(),
        "the check passed on stale notices"
    );
    let message = stderr(&output);
    assert!(message.contains("stale"), "{message}");
    assert!(message.contains("licensed-dependency 0.2.0"), "{message}");
    assert!(message.contains("licensed-dependency 0.1.0"), "{message}");
    assert!(message.contains("cargo xtask notices"), "{message}");
}

#[test]
fn regenerated_output_is_byte_stable() {
    let run = Run::new("stable");
    let file = run.path("complete").join(NOTICES);

    assert_success(&run.notices("complete", &[]));
    let first = fs::read(&file).expect("the notices are written");
    assert_success(&run.notices("complete", &[]));
    let second = fs::read(&file).expect("the notices are written");

    assert_eq!(first, second, "a second run changed the notices");
    assert_success(&run.notices("complete", &["--check"]));
    let copy = fs::read(run.path("complete").join(PORTAL_COPY)).expect("the copy is written");
    assert_eq!(first, copy, "the portal's copy differs from the notices");
}

#[test]
fn notices_list_shipped_crates_with_their_license_texts() {
    let run = Run::new("contents");

    assert_success(&run.notices("complete", &[]));

    let notices = run.read_notices("complete");
    assert!(
        notices.starts_with("Example Web Font\n\nCopyright (c) The Example Web Font authors\n"),
        "the portal's notices don't come first:\n{notices}"
    );
    for expected in [
        "licensed-dependency 0.1.0\nLicense: MIT\nRepository: https://example.com/licensed-dependency\n",
        "Copyright (c) The licensed-dependency authors",
        "transitive-dependency 0.1.0\nLicense: Apache-2.0\n",
        "--- NOTICE ---",
        "Copyright The transitive-dependency authors",
        "\nmusl, the C library that builds for x86_64-unknown-linux-musl and \
         aarch64-unknown-linux-musl link\n\n\
         musl as a whole is licensed under the following standard MIT license:\n",
        "Copyright © 2005-2020 Rich Felker, et al.",
    ] {
        assert!(
            notices.contains(expected),
            "missing {expected:?}:\n{notices}"
        );
    }
    let root = run.root.display().to_string();
    assert!(!notices.contains(&root), "names the run directory");
    assert!(!notices.contains('\r'), "has a carriage return");
}

/// A crate's `license-file` can name a path that no license prefix matches,
/// so the task reads it from the manifest and heads its text with that path.
#[test]
fn declared_license_file_ships_under_its_path() {
    let run = Run::new("license-file");

    assert_success(&run.notices("complete", &[]));

    let notices = run.read_notices("complete");
    let Some((_, entry)) = notices.split_once("transitive-dependency 0.1.0\n") else {
        panic!("transitive-dependency isn't listed:\n{notices}");
    };
    assert!(
        entry.contains(
            "\n--- legal/terms.txt ---\n\n\
             Terms for the transitive-dependency fixture, read from its declared license-file.\n"
        ),
        "the declared license file is missing:\n{notices}"
    );
}

#[test]
fn only_normal_dependencies_of_the_release_package_ship() {
    let run = Run::new("shipped");

    assert_success(&run.notices("complete", &[]));

    let notices = run.read_notices("complete");
    let listed: Vec<&str> = notices
        .lines()
        .filter_map(|line| line.strip_suffix(" 0.1.0"))
        .collect();
    assert_eq!(
        listed,
        [
            "licensed-dependency",
            "musl-only-dependency",
            "transitive-dependency"
        ],
        "a dependency of the static Linux target ships, and a build dependency, a \
         procedural macro, the crates only they use, a development dependency, a feature \
         only a development dependency turns on, and a dependency of another target \
         don't:\n{notices}"
    );
}

#[test]
fn portal_copy_is_written_and_checked() {
    let run = Run::new("portal-copy");
    let fixture = run.path("complete");
    assert_success(&run.notices("complete", &[]));
    assert_eq!(
        fs::read(fixture.join(PORTAL_COPY)).expect("the copy is written"),
        fs::read(fixture.join(NOTICES)).expect("the notices are written"),
    );

    fs::write(fixture.join(PORTAL_COPY), "Old notices\n").expect("the copy is changed");
    let output = run.notices("complete", &["--check"]);

    assert!(!output.status.success(), "the check passed on a stale copy");
    let message = stderr(&output);
    assert!(message.contains(PORTAL_COPY), "{message}");
    assert!(message.contains("cargo xtask notices"), "{message}");

    assert_success(&run.notices("complete", &[]));
    let mut portal = fs::read_to_string(fixture.join(PORTAL_NOTICES)).expect("readable");
    portal.push_str("\nExample Icons\n\nCopyright (c) The Example Icons authors\n");
    fs::write(fixture.join(PORTAL_NOTICES), portal).expect("the portal's notices are changed");
    let output = run.notices("complete", &["--check"]);

    assert!(!output.status.success(), "the check missed a portal notice");
    let message = stderr(&output);
    assert!(message.contains(NOTICES), "{message}");
    assert!(message.contains(PORTAL_NOTICES), "{message}");
}

#[test]
fn missing_portal_notices_fail() {
    let run = Run::new("missing-portal-notices");
    fs::remove_file(run.path("complete").join(PORTAL_NOTICES)).expect("the file is removed");

    for args in [&["--check"][..], &[]] {
        let output = run.notices("complete", args);

        assert!(!output.status.success(), "{args:?} succeeded");
        let message = stderr(&output);
        assert!(message.contains(PORTAL_NOTICES), "{args:?}: {message}");
    }
}
#[test]
fn override_supplies_text_for_a_crate_that_ships_none() {
    let run = Run::new("override");

    assert_success(&run.notices("override", &[]));
    assert_success(&run.notices("override", &["--check"]));

    let notices = run.read_notices("override");
    assert!(
        notices.contains(
            "--- override from https://example.com/unlicensed-dependency/blob/v0.1.0/LICENSE ---"
        ),
        "{notices}"
    );
    assert!(
        notices.contains("Copyright (c) The unlicensed-dependency authors"),
        "{notices}"
    );
}

#[test]
fn override_for_a_crate_that_ships_text_fails() {
    let run = Run::new("needless-override");
    fs::write(
        run.path("vendor/unlicensed-dependency/LICENSE"),
        "Copyright (c) The unlicensed-dependency authors\n",
    )
    .expect("the license is written");

    let output = run.notices("override", &["--check"]);

    assert!(!output.status.success(), "a needless override passed");
    let message = stderr(&output);
    assert!(message.contains("unlicensed-dependency 0.1.0"), "{message}");
    assert!(message.contains("override"), "{message}");
}

#[test]
fn override_for_a_crate_not_shipped_fails() {
    let run = Run::new("unused-override");
    fs::copy(
        run.path("override/THIRD-PARTY-NOTICES.overrides.toml"),
        run.path("complete/THIRD-PARTY-NOTICES.overrides.toml"),
    )
    .expect("the override is copied");

    let output = run.notices("complete", &[]);

    assert!(!output.status.success(), "an unused override passed");
    let message = stderr(&output);
    assert!(message.contains("unlicensed-dependency 0.1.0"), "{message}");
    assert!(message.contains("override"), "{message}");
}

/// Builds the `file://` URL Cargo expects for a local git repository at
/// `path`, which needs a leading slash before an absolute path on every
/// platform, including a Windows drive letter.
fn file_url(path: &Path) -> String {
    let mut text = path.display().to_string().replace('\\', "/");
    if !text.starts_with('/') {
        text.insert(0, '/');
    }
    format!("file://{text}")
}

/// Runs Cargo with its own Cargo home under `home`, separate from a `Run`'s
/// empty one, so setup can clone a local git fixture before a test reads it
/// with a pristine cache. `CARGO_NET_OFFLINE` is explicitly forced to
/// `false`, not just cleared, so an ancestor `.cargo/config.toml` that sets
/// `net.offline = true` (environment variables outrank config files) can't
/// make the clone fail: the clone is hermetic anyway, because the repository
/// lives on disk, not on a network. Runs with its current directory set to
/// `cwd` (a `Run`'s own root, outside the repository checkout), so Cargo and
/// git can't pick up a workspace-level config file from the directory the
/// test binary happens to inherit. `cwd` sits under the system temporary
/// directory, which on Windows is itself inside the user's profile, so a
/// parent Cargo config can still be read; `CARGO_NET_OFFLINE=false` above
/// neutralises a `net.offline = true` there, and
/// `CARGO_NET_GIT_FETCH_WITH_CLI=false` keeps the clone from honoring a
/// parent config's credential helper or URL rewrite.
/// `GIT_CONFIG_GLOBAL`/`GIT_CONFIG_NOSYSTEM=1` point at `cwd`'s own empty
/// stand-in global git config (the same one `GitUpstream::init` writes), so
/// the clone can't read the host's real git config either.
fn cargo_setup(home: &Path, cwd: &Path) -> Command {
    let mut command = Command::new(PathBuf::from(env!("CARGO")));
    command
        .env("CARGO_HOME", home)
        .env("CARGO_NET_OFFLINE", "false")
        .env("CARGO_NET_GIT_FETCH_WITH_CLI", "false")
        .env("GIT_CONFIG_GLOBAL", cwd.join(GIT_GLOBAL_CONFIG_STAND_IN))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("CARGO_TARGET_DIR")
        // cargo xtask ci sets CARGO_BUILD_WARNINGS=deny on every step and this
        // process inherits it. Generating the lock file resolves the "complete"
        // fixture's deliberately unused build-dependency, so without clearing
        // the inherited variable the same warning that fixture exists to prove
        // would fail this setup step instead.
        .env_remove("CARGO_BUILD_WARNINGS")
        .current_dir(cwd);
    command
}

/// A one-commit local git repository holding the crate `fetched-dependency`,
/// used to test that the task fetches a dependency before an empty Cargo
/// cache has ever cloned it.
struct GitUpstream;

impl GitUpstream {
    /// Creates the repository at `path` and returns its HEAD commit.
    fn init(path: &Path) -> String {
        fs::create_dir_all(path.join("src")).expect("the upstream source directory is created");
        fs::write(
            path.join("Cargo.toml"),
            "[package]\nname = \"fetched-dependency\"\nversion = \"0.1.0\"\n\
             edition = \"2021\"\nlicense = \"MIT\"\n",
        )
        .expect("the upstream manifest is written");
        fs::write(path.join("src").join("lib.rs"), "").expect("the upstream source is written");
        fs::write(
            path.join("LICENSE"),
            "Copyright (c) The fetched-dependency authors\n",
        )
        .expect("the upstream license is written");

        // An empty stand-in for the user's and machine's git config, pointed to by
        // GIT_CONFIG_GLOBAL, plus GIT_CONFIG_NOSYSTEM=1, so none of these commands can read
        // the host's real ~/.gitconfig or /etc/gitconfig (for example a signing requirement
        // that would otherwise make `git commit` block on a passphrase or fail outright).
        let global_config = path.with_file_name(GIT_GLOBAL_CONFIG_STAND_IN);
        fs::write(&global_config, b"").expect("the empty global git config is written");

        let git = |args: &[&str]| {
            let output = Command::new("git")
                .current_dir(path)
                .env("GIT_CONFIG_GLOBAL", &global_config)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(args)
                .output()
                .expect("git starts");
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            output
        };
        // A fixture-local identity and a disabled line-ending rewrite keep the
        // commit reproducible on top of the host's git config being excluded above.
        git(&["init", "-q"]);
        git(&["config", "user.email", "notices-test@example.invalid"]);
        git(&["config", "user.name", "Notices Test"]);
        git(&["config", "core.autocrlf", "false"]);
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "initial"]);
        let revision = git(&["rev-parse", "HEAD"]);
        String::from_utf8(revision.stdout)
            .expect("the commit hash is UTF-8")
            .trim()
            .to_owned()
    }
}

/// On a fresh Cargo home that has never cloned `fetched-dependency`'s git
/// repository, the task must fetch it before `cargo metadata` and `cargo
/// tree` read the dependency graph `--offline`, or those reads fail the way
/// they did before the task fetched first: "you are in the offline mode
/// (--offline)". A path dependency, which every other fixture in this file
/// uses, never exercises that failure, because Cargo always finds a path
/// dependency on disk whether or not it was ever fetched.
#[test]
fn fresh_cargo_home_fetches_a_git_dependency_before_the_offline_read() {
    let run = Run::new("git-fetch");
    let upstream = run.root.join("upstream");
    let commit = GitUpstream::init(&upstream);
    let url = file_url(&upstream);

    let fixture = run.path("git-dependency");
    fs::create_dir_all(fixture.join("src")).expect("the fixture source directory is created");
    fs::write(fixture.join("src").join("lib.rs"), "").expect("the fixture source is written");
    fs::create_dir_all(fixture.join("portal")).expect("the fixture portal directory is created");
    fs::write(fixture.join("portal").join("THIRD-PARTY-NOTICES.txt"), "")
        .expect("the fixture's portal notices are written");
    fs::write(
        fixture.join("Cargo.toml"),
        format!(
            "[package]\nname = \"azure-double\"\nversion = \"0.1.0\"\n\
             edition = \"2021\"\nlicense = \"MIT\"\npublish = false\n\n\
             [dependencies]\nfetched-dependency = {{ git = \"{url}\", rev = \"{commit}\" }}\n\n\
             [workspace]\n"
        ),
    )
    .expect("the fixture manifest is written");

    // A separate, throwaway Cargo home generates the lock file by cloning the
    // upstream repository once, here, with no `--offline` restriction. The
    // run's own Cargo home, which the task reads next, never shares that
    // clone: it stays exactly as empty as a checkout nothing has fetched into yet.
    let setup_home = run.root.join("setup-cargo-home");
    fs::create_dir_all(&setup_home).expect("the setup Cargo home is created");
    let lock = cargo_setup(&setup_home, &run.root)
        .args(["generate-lockfile", "--manifest-path"])
        .arg(fixture.join("Cargo.toml"))
        .output()
        .expect("cargo starts");
    assert_success(&lock);

    let write = run.notices_from_a_fresh_cache("git-dependency", &[]);

    assert_success(&write);
    let notices = run.read_notices("git-dependency");
    assert!(
        notices.contains("fetched-dependency 0.1.0"),
        "the fetched dependency isn't listed:\n{notices}"
    );

    fs::remove_dir_all(run.root.join("cargo-home")).expect("the warmed Cargo home is removed");
    fs::create_dir(run.root.join("cargo-home")).expect("the check gets an empty Cargo home");
    let check = run.notices_from_a_fresh_cache("git-dependency", &["--check"]);
    assert_success(&check);
}
