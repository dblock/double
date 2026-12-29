//! Tests for `cargo xtask flags`, which checks the feature flag declaration against the workspace
//! version and the code that reads each flag.
//!
//! Each fixture is a folder laid out like the workspace: `crates/azure-double/Cargo.toml` holds
//! the workspace version, and the check reads the Rust sources under `crates`. The expiry fixture
//! builds xtask against a synthetic declaration. The other executable tests use the xtask built
//! with the real declaration.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command, Output};

use azure_double_flags::{FLAGS, ReleaseVersion};

fn flags(root: Option<&Path>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_xtask"));
    command.arg("flags").args(root);
    command.output().expect("xtask starts")
}

/// The latest version that adds a flag or turns one on by default, the earliest version at which
/// every declared flag exists. With no flags, any version works.
fn declared_version() -> ReleaseVersion {
    FLAGS
        .iter()
        .flat_map(|flag| [Some(flag.added), flag.on_by_default])
        .flatten()
        .max()
        .unwrap_or(ReleaseVersion::new(0, 0, 0))
}

/// A read of each declared flag, one per line.
fn reads_of_each_flag() -> String {
    FLAGS
        .iter()
        .flat_map(|flag| ["    let _ = flags.is_on(\"", flag.name, "\");\n"])
        .collect()
}

/// Runs the check on a fixture workspace at [`declared_version`] whose one source file holds
/// `source`, then removes the fixture.
fn flags_on_fixture(name: &str, source: &str) -> Output {
    let root = fixture_path(name);
    write_fixture(&root, &declared_version().to_string(), source);
    let output = flags(Some(&root));
    fs::remove_dir_all(&root).expect("the fixture is removed");
    output
}

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("flags-{name}-{}", process::id()))
}

fn write_fixture(root: &Path, version: &str, source: &str) {
    let product = root.join("crates/azure-double");
    fs::create_dir_all(product.join("src")).expect("the fixture folders are created");
    fs::write(
        product.join("Cargo.toml"),
        format!("[package]\nname = \"azure-double\"\nversion = \"{version}\"\n"),
    )
    .expect("the fixture manifest is written");
    fs::write(product.join("src/main.rs"), source).expect("the fixture source is written");
}

/// Copies tracked files present in the working tree so Cargo can build the real xtask with the
/// same lockfile and test-owned declarations. Cargo reports any missing build input.
fn copy_workspace_with_expiry_declaration(root: &Path) {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask sits in the workspace root");
    let files = Command::new("git")
        .current_dir(workspace)
        .args(["ls-files", "-z", "--cached"])
        .output()
        .expect("git ls-files starts");
    assert!(files.status.success(), "git ls-files: {}", stderr(&files));
    let files = String::from_utf8(files.stdout).expect("the tracked paths are UTF-8");
    for file in files.split_terminator('\0') {
        let source = workspace.join(file);
        if !source.try_exists().expect("the workspace path is checked") {
            continue;
        }
        let destination = root.join(file);
        fs::create_dir_all(destination.parent().expect("the file has a parent"))
            .expect("the copy's directory is created");
        fs::copy(source, destination).expect("the workspace file is copied");
    }

    let flags_src = root.join("crates/azure-double-flags/src");
    fs::rename(flags_src.join("lib.rs"), flags_src.join("production.rs"))
        .expect("the original flag types are kept");
    fs::write(
        flags_src.join("lib.rs"),
        "\
//! The declaration for the expiry fixture.

pub mod production;
pub use production::{Flag, ReleaseVersion};

/// The sample flag name used by the checker's reader exception.
pub const TEST: &str = \"test\";

/// A flag whose deadline is independent of the product declaration.
pub const FLAGS: &[Flag] = &[Flag {
    name: \"expiry-fixture\",
    description: \"Exercises the remove-by deadline.\",
    added: ReleaseVersion::new(0, 3, 0),
    on_by_default: None,
    remove_by: ReleaseVersion::new(0, 6, 0),
}];
",
    )
    .expect("the synthetic declaration is written");
}

/// Runs `xtask`, built from the workspace copy, on that copy without a path, once for each value
/// of `AZURE_DOUBLE_VERSION`. The manifest's version is 0.5.0, before the fixture flag's deadline,
/// and the clean commit has the tag of the release 0.6.0, at the deadline.
fn flags_at_a_release_tag(workspace: &Path, xtask: &Path) -> Vec<(Option<&'static str>, Output)> {
    // The product's sources read the real flags, which the fixture's declaration doesn't have.
    fs::remove_dir_all(workspace.join("crates/azure-double/src"))
        .expect("the copy's product sources are removed");
    write_fixture(
        workspace,
        "0.5.0",
        "fn guarded(flags: &Flags) -> bool {\n    flags.is_on(\"expiry-fixture\")\n}\n",
    );
    for args in [
        &["init", "--quiet"][..],
        &["add", "--all"],
        &["commit", "--quiet", "--no-verify", "--message", "Fixture"],
        &["tag", "v0.6.0"],
    ] {
        let output = Command::new("git")
            .current_dir(workspace)
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
            .args(args)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .output()
            .expect("git starts");
        assert!(output.status.success(), "git {args:?}: {}", stderr(&output));
    }
    [None, Some(""), Some("0.6.0"), Some("0.6")]
        .into_iter()
        .map(|overridden| {
            let mut command = Command::new(xtask);
            command.arg("flags").env_remove("AZURE_DOUBLE_VERSION");
            command.envs(overridden.map(|version| ("AZURE_DOUBLE_VERSION", version)));
            (
                overridden,
                command.output().expect("the fixture's xtask starts"),
            )
        })
        .collect()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn assert_rejected_naming(output: &Output, expected: &[&str]) {
    let stderr = stderr(output);
    assert!(!output.status.success(), "the check passed:\n{stderr}");
    for text in expected {
        assert!(
            stderr.contains(text),
            "the error doesn't name {text}:\n{stderr}"
        );
    }
}

#[test]
fn flags_match_workspace() {
    let output = flags(None);

    assert!(output.status.success(), "{}", stderr(&output));
}

/// A release gives its version to the build in `AZURE_DOUBLE_VERSION` and leaves the manifest
/// alone, so the check reads the version from there.
#[test]
fn flags_reject_a_release_at_a_remove_by_version() {
    for flag in FLAGS {
        for version in [
            flag.remove_by.to_string(),
            format!("{}-next.1", flag.remove_by),
        ] {
            let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
                .arg("flags")
                .env("AZURE_DOUBLE_VERSION", version)
                .output()
                .expect("xtask starts");

            assert_rejected_naming(
                &output,
                &[&format!(
                    "flag {}: the workspace version {} is at or past its remove-by version",
                    flag.name, flag.remove_by
                )],
            );
        }
    }
}

#[test]
fn flags_reject_expired_declaration_at_release_and_rc() {
    const DEADLINE: &str = concat!(
        "flag expiry-fixture: the workspace version 0.6.0 is at or past its ",
        "remove-by version 0.6.0, so remove the flag and the code it guards"
    );
    let scratch = fixture_path("expiry");
    fs::create_dir(&scratch).expect("the expiry fixture has a fresh directory");
    let workspace = scratch.join("workspace");
    copy_workspace_with_expiry_declaration(&workspace);
    let results = ["0.6.0", "0.6.0-rc.1"].map(|version| {
        let root = scratch.join(version);
        write_fixture(
            &root,
            version,
            "fn guarded(flags: &Flags) -> bool {\n    flags.is_on(\"expiry-fixture\")\n}\n",
        );
        let output = Command::new(env!("CARGO"))
            .current_dir(&workspace)
            .args(["run", "--quiet", "--locked", "--offline", "-p", "xtask"])
            .arg("--target-dir")
            .arg(scratch.join("target"))
            .args(["--bin", "xtask", "--", "flags"])
            .arg(root)
            .output()
            .expect("cargo starts the fixture's xtask");
        (version, output)
    });
    let checkout = flags_at_a_release_tag(&workspace, &scratch.join("target/debug/xtask"));
    fs::remove_dir_all(&scratch).expect("the expiry fixture is removed");

    for (version, output) in results {
        let stderr = stderr(&output);
        assert!(!output.status.success(), "{version}: the check passed");
        assert!(
            stderr.lines().any(|line| line == DEADLINE),
            "{version}: {stderr}"
        );
    }

    for (overridden, output) in checkout {
        let stderr = stderr(&output);
        match overridden {
            None | Some("") => {
                assert!(output.status.success(), "{overridden:?}: {stderr}");
                let stdout = String::from_utf8_lossy(&output.stdout);
                assert!(
                    stdout.starts_with("ok: workspace version 0.5.0,"),
                    "{overridden:?}: {stdout}"
                );
            }
            Some("0.6.0") => {
                assert!(!output.status.success(), "0.6.0: the check passed");
                assert!(stderr.lines().any(|line| line == DEADLINE), "{stderr}");
            }
            Some(invalid) => assert_rejected_naming(
                &output,
                &[&format!(
                    "AZURE_DOUBLE_VERSION is {invalid:?}, which isn't a release version"
                )],
            ),
        }
    }
}

#[test]
fn flags_reject_a_read_of_an_undeclared_flag() {
    let output = flags_on_fixture(
        "undeclared",
        "fn guarded(flags: &Flags) -> bool {\n    flags.is_on(\"no-such-flag\")\n}\n",
    );

    assert_rejected_naming(
        &output,
        &["crates/azure-double/src/main.rs:2", "no-such-flag"],
    );
}

#[test]
fn flags_reject_a_raw_method_read_of_an_undeclared_flag() {
    let output = flags_on_fixture(
        "raw-method",
        "fn guarded(flags: &Flags) -> bool {\n    flags.r#is_on(\"no-such-flag\")\n}\n",
    );

    assert_rejected_naming(
        &output,
        &[
            "crates/azure-double/src/main.rs:2: reads the flag no-such-flag, which FLAGS in crates/azure-double-flags doesn't declare",
        ],
    );
}

#[test]
fn flags_reject_a_read_without_a_string_literal() {
    let output = flags_on_fixture(
        "variable",
        "fn guarded(flags: &Flags, name: &str) -> bool {\n    flags.is_on(name)\n}\n",
    );

    assert_rejected_naming(
        &output,
        &["crates/azure-double/src/main.rs:2", "string literal"],
    );
}

#[test]
fn flags_reject_a_computed_argument_starting_with_a_string_literal() {
    let output = flags_on_fixture(
        "computed",
        &format!(
            "fn main() {{\n    let _ = flags.is_on(\"preview\".trim());\n{}}}\n",
            reads_of_each_flag()
        ),
    );

    assert_rejected_naming(
        &output,
        &["crates/azure-double/src/main.rs:2", "string literal"],
    );
}

#[test]
fn flags_require_one_string_literal_with_at_most_one_trailing_comma() {
    for (name, arguments) in [
        ("extra-argument", r#""preview", "preview""#),
        ("extra-comma", r#""preview",,"#),
        ("suffixed", r#""preview"suffix"#),
        ("bytes", r#"b"preview""#),
        ("empty", ""),
    ] {
        let output = flags_on_fixture(
            name,
            &format!(
                "fn main() {{\n    let _ = flags.is_on({arguments});\n{}}}\n",
                reads_of_each_flag()
            ),
        );

        assert_rejected_naming(
            &output,
            &["crates/azure-double/src/main.rs:2", "string literal"],
        );
    }
}

#[test]
fn flags_accept_prose_that_mentions_a_read() {
    let output = flags_on_fixture(
        "prose",
        &format!(
            "/// Handlers check a flag with flags.is_on(name).\nfn main() {{\n{}    // was flags.is_on(\"no-such-flag\")\n    let _ = \"flags.is_on(NAME)\";\n}}\n",
            reads_of_each_flag()
        ),
    );

    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn flags_reject_a_source_they_cant_tokenize() {
    let output = flags_on_fixture("tokens", "fn main() {\n    let text = \"unterminated;\n}\n");

    assert_rejected_naming(
        &output,
        &["crates/azure-double/src/main.rs:2", "can't tokenize"],
    );
}
