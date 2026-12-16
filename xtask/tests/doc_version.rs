//! Tests for `cargo xtask doc-version`, which a release runs to set the version of Azure Double
//! that the guides show. Each test runs the built task on copies of the pages in a scratch
//! directory, which `XTASK_DOC_ROOT` points the task at.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command, Output};

const README: &str = "\
curl -fLO https://github.com/Azure/double/releases/download/v0.1.0/azure-double-0.1.0-x86_64-unknown-linux-gnu-install.sh
Installed azure-double 0.1.0 in /home/dev/.local/bin/azure-double.
";
const CLI: &str = "azure-double 0.1.0\n";
const GUIDE: &str = "\
sh target/package/azure-double-0.1.1-x86_64-unknown-linux-gnu-install.sh
{\"status\":\"ready\",\"version\":\"0.1.1\"}
";

/// A scratch copy of the three pages, removed when the test ends.
struct Pages(PathBuf);

impl Pages {
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("doc-version-{name}-{}", process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("docs")).expect("the scratch directory is created");
        fs::write(root.join("README.md"), README).expect("README.md is written");
        fs::write(root.join("docs/cli.md"), CLI).expect("docs/cli.md is written");
        fs::write(root.join("docs/getting-started.md"), GUIDE)
            .expect("docs/getting-started.md is written");
        Self(root)
    }

    fn read(&self, page: &str) -> String {
        fs::read_to_string(self.0.join(page)).expect("the page is readable")
    }

    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_xtask"))
            .arg("doc-version")
            .args(args)
            .env("XTASK_DOC_ROOT", &self.0)
            .env_remove("RCR_RELEASE_VERSION")
            .env_remove("RCR_NEXT_VERSION")
            .envs(env.iter().copied())
            .output()
            .expect("xtask starts")
    }
}

impl Drop for Pages {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn release_sets_the_release_version_on_every_page() {
    let pages = Pages::new("release");
    let output = pages.run(&["release"], &[("RCR_RELEASE_VERSION", "0.2.0")]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stdout),
        "\
README.md: set 3 versions to 0.2.0.
docs/cli.md: set 1 version to 0.2.0.
docs/getting-started.md: set 2 versions to 0.2.0.
"
    );
    assert_eq!(pages.read("README.md"), README.replace("0.1.0", "0.2.0"));
    assert_eq!(pages.read("docs/cli.md"), "azure-double 0.2.0\n");
    assert_eq!(
        pages.read("docs/getting-started.md"),
        GUIDE.replace("0.1.1", "0.2.0")
    );
}

#[test]
fn development_sets_only_the_guide_that_builds_from_source() {
    let pages = Pages::new("development");
    let output = pages.run(&["development"], &[("RCR_NEXT_VERSION", "0.2.1")]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stdout),
        "docs/getting-started.md: set 2 versions to 0.2.1.\n"
    );
    assert_eq!(pages.read("README.md"), README);
    assert_eq!(pages.read("docs/cli.md"), CLI);
    assert_eq!(
        pages.read("docs/getting-started.md"),
        GUIDE.replace("0.1.1", "0.2.1")
    );
}

#[test]
fn the_version_flag_takes_the_place_of_the_variable() {
    let pages = Pages::new("flag");
    let output = pages.run(
        &["development", "--version", "0.3.0"],
        &[("RCR_NEXT_VERSION", "0.2.1")],
    );
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(
        pages.read("docs/getting-started.md"),
        GUIDE.replace("0.1.1", "0.3.0")
    );
}

#[test]
fn a_missing_version_changes_nothing() {
    let pages = Pages::new("missing");
    let output = pages.run(&["release"], &[]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        text(&output.stderr).contains("RCR_RELEASE_VERSION is not set. Set it or pass --version."),
        "{}",
        text(&output.stderr)
    );
    assert_eq!(pages.read("README.md"), README);
}

#[test]
fn a_page_without_a_version_fails() {
    let pages = Pages::new("no-version");
    fs::write(pages.0.join("docs/cli.md"), "No version here.\n").expect("docs/cli.md is written");
    let output = pages.run(&["release", "--version", "0.2.0"], &[]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        text(&output.stderr).contains("docs/cli.md shows no version of Azure Double to set."),
        "{}",
        text(&output.stderr)
    );
}
