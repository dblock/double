//! Tests for `cargo xtask lint-content` and `cargo xtask lint --staged`, which
//! check the content of the repository that contains the current directory.
//!
//! Each test runs the task in its own small repository inside the test run's
//! temporary directory. Git reads no global or system configuration there and
//! runs no hook, so the contributor's own Git setup doesn't change the result.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command, Output};

/// A small repository, removed when dropped.
struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("lint-content-{name}-{}", process::id()));
        if dir.exists() {
            fs::remove_dir_all(&dir).expect("a stale scratch repository is removed");
        }
        fs::create_dir_all(&dir).expect("the scratch repository is created");
        let scratch = Self { dir };
        scratch.git(["init", "--quiet", "--template="]);
        for (key, value) in [
            ("user.name", "dev"),
            ("user.email", "dev@example.com"),
            ("commit.gpgsign", "false"),
            ("core.hooksPath", "no-hooks"),
            ("core.attributesFile", "/dev/null"),
        ] {
            scratch.git(["config", "--local", key, value]);
        }
        scratch
    }

    fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(&self.dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env_remove("GIT_DIR")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_WORK_TREE");
        command
    }

    fn git<const N: usize>(&self, args: [&str; N]) {
        let output = self.command("git").args(args).output().expect("git starts");
        assert!(output.status.success(), "git {args:?}:\n{}", text(&output));
    }

    fn write(&self, path: &str, contents: &str) {
        let file = self.dir.join(path);
        let folder = file.parent().expect("the file is in a folder");
        fs::create_dir_all(folder).expect("the folder is made");
        fs::write(file, contents).expect("the file is written");
    }

    fn stage(&self, path: &str, contents: &str) {
        self.write(path, contents);
        self.git(["add", path]);
    }

    /// Copies this repository's client endpoint cases, so that `cargo xtask pages` can write
    /// every page.
    fn with_client_endpoint_cases(&self) {
        let cases = "tests/acceptance/client-endpoints/cases.json";
        let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(cases))
            .expect("cases.json is readable");
        self.write(cases, &text);
    }

    fn xtask(&self, args: &[&str]) -> Output {
        self.command(env!("CARGO_BIN_EXE_xtask"))
            .args(args)
            .output()
            .expect("xtask starts")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// An `.editorconfig` that requires a final newline in every file.
const EDITORCONFIG: &str = "root = true\n\n[*]\ninsert_final_newline = true\n";

/// What the task reports for `notes.md` when its second line has no newline.
const NOTES_FINDING: &str = "error: notes.md:2: The file doesn't end with a newline, which .editorconfig requires. Add one after the last line.";

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn staged_mode_reads_the_index_and_the_full_check_the_working_tree() {
    let scratch = Scratch::new("staged");
    scratch.stage(".editorconfig", EDITORCONFIG);
    scratch.stage("notes.md", "first\nsecond");
    scratch.write("notes.md", "first\nsecond\n");

    let rejected = scratch.xtask(&["lint", "--staged"]);
    let tree = scratch.xtask(&["lint-content"]);

    let output = text(&rejected);
    assert_eq!(rejected.status.code(), Some(1), "{output}");
    assert!(output.contains(NOTES_FINDING), "{output}");
    assert_eq!(tree.status.code(), Some(0), "{}", text(&tree));

    scratch.stage("notes.md", "first\nsecond\n");
    scratch.write("notes.md", "first\nsecond");

    let accepted = scratch.xtask(&["lint", "--staged"]);
    let tree = scratch.xtask(&["lint-content"]);

    let output = text(&accepted);
    assert_eq!(accepted.status.code(), Some(0), "{output}");
    assert!(
        output.contains("The staged files pass the content rules."),
        "{output}"
    );
    let output = text(&tree);
    assert_eq!(tree.status.code(), Some(1), "{output}");
    assert!(output.contains(NOTES_FINDING), "{output}");
}

/// Git paths are bytes. The rules skip an index entry whose name isn't UTF-8,
/// which Linux allows, and still check the other files. The entry has no file,
/// so the test also runs on file systems that refuse such names.
#[cfg(unix)]
#[test]
fn the_rules_skip_a_path_that_isnt_utf8_and_check_the_rest() {
    use std::io::Write as _;
    use std::os::unix::ffi::OsStrExt as _;
    use std::process::Stdio;

    let scratch = Scratch::new("bytes");
    scratch.stage(".editorconfig", EDITORCONFIG);
    scratch.stage("notes.md", "first\nsecond");
    let mut hash = scratch
        .command("git")
        .args(["hash-object", "-w", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("git starts");
    hash.stdin
        .take()
        .expect("git reads standard input")
        .write_all(b"no newline")
        .expect("the blob is written");
    let blob = hash.wait_with_output().expect("git ends");
    assert!(blob.status.success(), "{}", text(&blob));
    let blob = String::from_utf8(blob.stdout).expect("the hash is ASCII");
    let name = OsStr::from_bytes(b"notes-\xff.txt");
    let mut cacheinfo = std::ffi::OsString::from(format!("100644,{},", blob.trim()));
    cacheinfo.push(name);
    let added = scratch
        .command("git")
        .args([
            OsStr::new("update-index"),
            OsStr::new("--add"),
            OsStr::new("--cacheinfo"),
        ])
        .arg(&cacheinfo)
        .output()
        .expect("git starts");
    assert!(added.status.success(), "{}", text(&added));

    let staged = scratch.xtask(&["lint", "--staged"]);
    scratch.git(["commit", "--quiet", "--message", "Start"]);
    let tree = scratch.xtask(&["lint-content"]);

    for (output, files) in [(staged, "staged"), (tree, "tracked")] {
        let printed = text(&output);
        assert_eq!(output.status.code(), Some(1), "{printed}");
        assert!(printed.contains(NOTES_FINDING), "{printed}");
        assert!(
            printed.contains(&format!(
                "The {files} files break the content rules in 1 place."
            )),
            "{printed}"
        );
    }
}

#[test]
fn content_rejects_unknown_arguments() {
    let scratch = Scratch::new("arguments");

    for args in [
        &["lint-content", "--all"][..],
        &["lint-content", "--staged", "extra"],
        &["lint", "--staged", "extra"],
    ] {
        let output = scratch.xtask(args);

        assert_eq!(output.status.code(), Some(1), "{}", text(&output));
        assert!(
            text(&output).contains("Usage: cargo xtask lint"),
            "{}",
            text(&output)
        );
    }
}

#[test]
fn a_text_file_without_a_final_newline_fails_unless_exempt() {
    let scratch = Scratch::new("newline");
    scratch.stage(
        ".editorconfig",
        "root = true\n\n[*]\ninsert_final_newline = true\n\n[*.snap]\ninsert_final_newline = false\n",
    );
    scratch.stage(
        ".gitattributes",
        "*.lock linguist-generated\n*.bin -text\ncopies/** -whitespace\n",
    );
    for path in ["output.snap", "packages.lock", "image.bin"] {
        scratch.stage(path, "no newline");
    }
    fs::create_dir_all(scratch.dir.join("copies")).expect("the directory is created");
    scratch.stage("copies/advisory.md", "no newline");
    scratch.stage("notes.md", "first\nsecond");

    let staged = scratch.xtask(&["lint", "--staged"]);

    let output = text(&staged);
    assert_eq!(staged.status.code(), Some(1), "{output}");
    assert!(
        output.contains("error: notes.md:2: The file doesn't end with a newline, which .editorconfig requires. Add one after the last line."),
        "{output}"
    );
    assert!(
        output.contains("The staged files break the content rules in 1 place."),
        "{output}"
    );

    scratch.stage("notes.md", "first\nsecond\n");

    let fixed = scratch.xtask(&["lint", "--staged"]);

    assert_eq!(fixed.status.code(), Some(0), "{}", text(&fixed));

    // Unstaged edits to both files change only the full check, which reads
    // the working tree's copies.
    scratch.write(
        ".editorconfig",
        "root = true\n\n[*]\ninsert_final_newline = true\n",
    );
    scratch.write(".gitattributes", "*.bin -text\ncopies/** -whitespace\n");

    let staged = scratch.xtask(&["lint", "--staged"]);
    let tree = scratch.xtask(&["lint-content"]);

    assert_eq!(staged.status.code(), Some(0), "{}", text(&staged));
    let output = text(&tree);
    assert_eq!(tree.status.code(), Some(1), "{output}");
    for path in ["output.snap", "packages.lock"] {
        assert!(output.contains(&format!("error: {path}:1:")), "{output}");
    }
}

/// A committed file breaks the rule in the full check, which CI runs, but not in
/// the staged check of a commit that leaves the file unchanged.
#[test]
fn the_full_check_reports_a_committed_file_that_the_staged_check_skips() {
    let scratch = Scratch::new("committed");
    scratch.stage(".editorconfig", EDITORCONFIG);
    scratch.stage("notes.md", "first\nsecond");
    scratch.git(["commit", "--quiet", "--message", "Start"]);
    scratch.stage("README.md", "# Readme\n");

    let tree = scratch.xtask(&["lint-content"]);
    let staged = scratch.xtask(&["lint", "--staged"]);

    let output = text(&tree);
    assert_eq!(tree.status.code(), Some(1), "{output}");
    assert!(output.contains(NOTES_FINDING), "{output}");
    assert!(
        output.contains("The tracked files break the content rules in 1 place."),
        "{output}"
    );
    assert_eq!(staged.status.code(), Some(0), "{}", text(&staged));

    scratch.stage("notes.md", "first\nsecond\n");

    let fixed = scratch.xtask(&["lint-content"]);

    let output = text(&fixed);
    assert_eq!(fixed.status.code(), Some(0), "{output}");
    assert!(!output.contains("notes.md"), "{output}");
}

#[test]
fn without_an_editorconfig_no_final_newline_is_required() {
    let scratch = Scratch::new("no-editorconfig");
    scratch.stage("notes.md", "no newline");

    let staged = scratch.xtask(&["lint", "--staged"]);

    assert_eq!(staged.status.code(), Some(0), "{}", text(&staged));
}

#[cfg(unix)]
#[test]
fn the_rules_skip_symbolic_links() {
    let scratch = Scratch::new("symlink");
    scratch.stage(".editorconfig", EDITORCONFIG);
    // Neither the link's staged text nor its untracked target ends with a
    // newline, so reading either one would fail.
    scratch.write("target.md", "no newline");
    std::os::unix::fs::symlink("target.md", scratch.dir.join("link.md"))
        .expect("the link is created");
    scratch.git(["add", "link.md"]);

    let staged = scratch.xtask(&["lint", "--staged"]);
    let tree = scratch.xtask(&["lint-content"]);

    assert_eq!(staged.status.code(), Some(0), "{}", text(&staged));
    assert_eq!(tree.status.code(), Some(0), "{}", text(&tree));

    // A committed link that becomes a regular file is checked when staged.
    scratch.git(["commit", "--quiet", "--message", "Add the link"]);
    fs::remove_file(scratch.dir.join("link.md")).expect("the link is removed");
    scratch.stage("link.md", "no newline");

    let staged = scratch.xtask(&["lint", "--staged"]);

    let output = text(&staged);
    assert_eq!(staged.status.code(), Some(1), "{output}");
    assert!(output.contains("error: link.md:1:"), "{output}");
}

#[test]
fn the_rules_skip_submodules() {
    let scratch = Scratch::new("submodule");
    scratch.stage(".editorconfig", EDITORCONFIG);
    fs::create_dir_all(scratch.dir.join("sub")).expect("the directory is created");
    scratch.git([
        "update-index",
        "--add",
        "--cacheinfo",
        "160000,1111111111111111111111111111111111111111,sub",
    ]);

    let staged = scratch.xtask(&["lint", "--staged"]);
    let tree = scratch.xtask(&["lint-content"]);

    assert_eq!(staged.status.code(), Some(0), "{}", text(&staged));
    assert_eq!(tree.status.code(), Some(0), "{}", text(&tree));
}

#[test]
fn a_staged_file_git_cannot_read_is_an_error() {
    let scratch = Scratch::new("unreadable");
    scratch.stage(".editorconfig", EDITORCONFIG);
    scratch.git([
        "update-index",
        "--add",
        "--cacheinfo",
        "100644,1111111111111111111111111111111111111111,notes.md",
    ]);

    let staged = scratch.xtask(&["lint", "--staged"]);

    let output = text(&staged);
    assert_eq!(staged.status.code(), Some(1), "{output}");
    assert!(
        output.contains("git cat-file blob :notes.md failed"),
        "{output}"
    );
}

#[test]
fn documentation_wording_is_checked_only_in_documentation() {
    let scratch = Scratch::new("wording");
    fs::create_dir_all(scratch.dir.join("docs")).expect("the directory is created");
    fs::create_dir_all(scratch.dir.join("notes")).expect("the directory is created");
    scratch.stage("docs/page.md", "The task doesn't run yet.\n");
    scratch.stage("notes/page.md", "The task doesn't run yet.\n");

    let staged = scratch.xtask(&["lint", "--staged"]);

    let output = text(&staged);
    assert_eq!(staged.status.code(), Some(1), "{output}");
    assert!(
        output.contains("error: docs/page.md:1: \"yet\" dates the statement."),
        "{output}"
    );
    assert!(!output.contains("notes/page.md"), "{output}");

    scratch.stage("docs/page.md", "The task doesn't run.\n");

    let fixed = scratch.xtask(&["lint", "--staged"]);

    assert_eq!(fixed.status.code(), Some(0), "{}", text(&fixed));
}

#[test]
fn an_unlisted_script_fails_by_extension_or_shebang_line() {
    let scratch = Scratch::new("scripts");
    scratch.stage("tool.ps1", "Write-Output 'tool'\n");
    scratch.stage("tool", "#!/bin/sh\necho tool\n");
    scratch.stage("client.py", "#!/usr/bin/env python3\n");
    scratch.stage("notes", "plain text\n");
    for args in [&["lint-content", "--staged"][..], &["lint-content"][..]] {
        let output = scratch.xtask(args);
        let out = text(&output);
        assert!(!output.status.success(), "{args:?}:\n{out}");
        assert!(
            out.contains("error: tool.ps1:1: The file is a script."),
            "{out}"
        );
        assert!(
            out.contains("error: tool:1: The file is a script."),
            "{out}"
        );
        assert!(!out.contains("client.py"), "{out}");
        assert!(!out.contains("notes"), "{out}");
    }

    // Each check reads the first line from its own copy: the staged check from
    // the index, the full check from the working tree.
    scratch.write("tool", "plain text\n");
    scratch.write("notes", "#!/bin/sh\n");
    let staged = text(&scratch.xtask(&["lint-content", "--staged"]));
    let tree = text(&scratch.xtask(&["lint-content"]));
    assert!(
        staged.contains("error: tool:1: The file is a script."),
        "{staged}"
    );
    assert!(!staged.contains("notes"), "{staged}");
    assert!(!tree.contains("error: tool:1:"), "{tree}");
    assert!(
        tree.contains("error: notes:1: The file is a script."),
        "{tree}"
    );
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_named_like_a_script_fails() {
    let scratch = Scratch::new("script-link");
    // The final newline rule covers every file, so the link reaches the read
    // that skips symbolic links.
    scratch.stage(".editorconfig", EDITORCONFIG);
    scratch.write("target.txt", "text\n");
    std::os::unix::fs::symlink("target.txt", scratch.dir.join("link.sh"))
        .expect("the link is created");
    scratch.git(["add", "link.sh"]);
    for args in [&["lint-content", "--staged"][..], &["lint-content"][..]] {
        let output = scratch.xtask(args);
        let out = text(&output);
        assert!(
            out.contains("error: link.sh:1: The file is a script."),
            "{args:?}:\n{out}"
        );
    }
}

#[test]
fn the_full_check_reports_a_listed_script_that_git_does_not_track() {
    let scratch = Scratch::new("script-list");
    fs::create_dir_all(scratch.dir.join("xtask/src/content"))
        .expect("the list's folder is created");
    scratch.stage("xtask/src/content/scripts.rs", "// The list's file.\n");
    let output = scratch.xtask(&["lint-content"]);
    let out = text(&output);
    assert!(!output.status.success(), "{out}");
    assert!(
        out.contains("error: xtask/src/content/scripts.rs:1: The script list names xtask/ci/prepare.sh, which Git doesn't track."),
        "{out}"
    );
    // The staged check sees only the staged files, so it can't tell.
    let staged = scratch.xtask(&["lint-content", "--staged"]);
    assert!(
        !text(&staged).contains("The script list names"),
        "{}",
        text(&staged)
    );
}

#[test]
fn a_table_cell_over_the_limit_fails_both_checks() {
    let scratch = Scratch::new("long-cell");
    let cell = "a".repeat(81);
    scratch.stage("notes.md", &format!("| A |\n|---|\n| {cell} |\n"));

    for args in [&["lint-content"][..], &["lint-content", "--staged"]] {
        let output = scratch.xtask(args);
        let out = text(&output);
        assert!(!output.status.success(), "{out}");
        assert!(
            out.contains(
                "error: notes.md:3: The table cell shows 81 characters, over the limit of 80."
            ),
            "{out}"
        );
    }
}

/// The source of the long cell list, which the command compiles in.
const LONG_CELLS: &str = include_str!("../src/content/cell_length.rs");

/// Each listed page and the number of long cells its entry allows.
fn long_cell_entries() -> Vec<(&'static str, usize)> {
    let (_, list) = LONG_CELLS
        .split_once("const LONG: &[(&str, usize, &str)] = &[")
        .expect("the list is in its file");
    let (list, _) = list.split_once("\n];").expect("the list ends");
    let mut parts = list.split('"').skip(1);
    let mut entries = Vec::new();
    while let (Some(page), Some(rest)) = (parts.next(), parts.next()) {
        let count = rest.split(',').nth(1).expect("an entry has a count");
        entries.push((page, count.trim().parse().expect("a count is a number")));
    }
    entries
}

#[test]
fn a_listed_page_passes_with_fewer_long_cells_and_fails_with_more() {
    let scratch = Scratch::new("long-cell-list");
    // The list allows this page at most two cells over the limit.
    let page = "docs/check-tenant-document.md";
    let row = format!("| {} |\n", "a".repeat(81));
    let table = |count| format!("| A |\n|---|\n{}", row.repeat(count));
    // The full check looks at the list only when Git tracks its file, and then
    // every listed page has to be there. The others keep their whole count.
    for (listed, count) in long_cell_entries() {
        scratch.write(listed, &table(count));
    }
    scratch.write("xtask/src/content/cell_length.rs", "// The list's file.\n");
    scratch.git(["add", "."]);

    // A listed page may be generated, and its stub has no sources here, so the full check
    // reports that. It may report nothing else.
    for count in [2, 1, 0] {
        scratch.stage(page, &table(count));

        let out = text(&scratch.xtask(&["lint-content"]));
        let errors: Vec<&str> = out
            .lines()
            .filter(|line| line.starts_with("error: "))
            .collect();
        assert!(
            errors
                .iter()
                .all(|error| error.contains(": The page can't be generated")),
            "{count}: {out}"
        );
        let staged = scratch.xtask(&["lint-content", "--staged"]);
        assert!(staged.status.success(), "{count}: {}", text(&staged));
    }

    scratch.stage(page, &table(3));

    for args in [&["lint-content"][..], &["lint-content", "--staged"]] {
        let output = scratch.xtask(args);
        let out = text(&output);
        assert!(!output.status.success(), "{out}");
        assert!(
            out.contains("error: docs/check-tenant-document.md:5: "),
            "{out}"
        );
        assert!(out.contains("allows at most 2."), "{out}");
    }
}

#[test]
fn the_full_check_reports_a_listed_long_cell_page_that_git_does_not_track() {
    let scratch = Scratch::new("long-cell-paths");
    fs::create_dir_all(scratch.dir.join("xtask/src/content"))
        .expect("the list's folder is created");
    scratch.stage("xtask/src/content/cell_length.rs", "// The list's file.\n");

    let output = scratch.xtask(&["lint-content"]);
    let out = text(&output);
    assert!(!output.status.success(), "{out}");
    assert!(
        out.contains("The long cell list names docs/architecture.md, which Git doesn't track."),
        "{out}"
    );
    // The staged check sees only the staged files, so it can't tell.
    let staged = scratch.xtask(&["lint-content", "--staged"]);
    assert!(staged.status.success(), "{}", text(&staged));
}

#[test]
fn the_full_check_reports_a_generated_page_that_differs_from_its_sources() {
    let scratch = Scratch::new("generated-page");
    let cases = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../tests/acceptance/client-endpoints/cases.json"),
    )
    .expect("cases.json is readable");
    scratch.stage("tests/acceptance/client-endpoints/cases.json", &cases);
    scratch.stage("docs/client-endpoints.md", "# Client endpoint probes\n");
    let output = scratch.xtask(&["lint-content"]);
    let out = text(&output);
    assert_eq!(output.status.code(), Some(1), "{out}");
    assert!(
        out.contains("error: docs/client-endpoints.md:1: The page differs from what its sources give. Run `cargo xtask pages` and commit the result."),
        "{out}"
    );
    // The staged check doesn't see every source, so it leaves the page out.
    let staged = scratch.xtask(&["lint-content", "--staged"]);
    assert!(staged.status.success(), "{}", text(&staged));

    // A page whose sources are gone can't be generated, which the check reports with the reason.
    scratch.git([
        "rm",
        "-f",
        "--quiet",
        "tests/acceptance/client-endpoints/cases.json",
    ]);
    let output = scratch.xtask(&["lint-content"]);
    let out = text(&output);
    assert_eq!(output.status.code(), Some(1), "{out}");
    assert!(
        out.contains(
            "error: docs/client-endpoints.md:1: The page can't be generated from its sources: "
        ),
        "{out}"
    );
}

#[test]
fn documentation_fails_on_an_avoided_word_or_an_em_dash() {
    let scratch = Scratch::new("avoided");
    scratch.stage(
        "README.md",
        "The list is the source of truth.\nThe task runs \u{2014} then stops.\n",
    );

    let staged = scratch.xtask(&["lint", "--staged"]);

    let output = text(&staged);
    assert_eq!(staged.status.code(), Some(1), "{output}");
    assert!(
        output.contains(
            "error: README.md:1: \"truth\" is a word that the documentation instructions avoid."
        ),
        "{output}"
    );
    assert!(
        output.contains("error: README.md:2: The line has an em dash outside a quotation."),
        "{output}"
    );
}

#[test]
fn the_full_check_reports_a_link_to_a_missing_file_or_heading() {
    let scratch = Scratch::new("links");
    fs::create_dir_all(scratch.dir.join("docs")).expect("the directory is created");
    scratch.stage("docs/guide.md", "# Guide\n\n## Set up\n");
    scratch.stage(
        "docs/page.md",
        "# Page\n\nRead [the guide](guide.md#set-up) and [the code](../src).\n\nThen read [the rest](gone.md) and [the end](guide.md#the-end).\n",
    );
    // A file that Git doesn't track is missing for a reader of the repository.
    scratch.write("docs/gone.md", "# Gone\n");

    let output = scratch.xtask(&["lint-content"]);

    let out = text(&output);
    assert_eq!(output.status.code(), Some(1), "{out}");
    for finding in [
        "error: docs/page.md:3: The link target ../src names src, which Git doesn't track. Link to a tracked file or folder.",
        "error: docs/page.md:5: The link target gone.md names docs/gone.md, which Git doesn't track. Link to a tracked file or folder.",
        "error: docs/page.md:5: The link target guide.md#the-end names the heading #the-end, which docs/guide.md doesn't have. Use the fragment of a heading in that file.",
        "The tracked files break the content rules in 3 places.",
    ] {
        assert!(out.contains(finding), "{finding}\n{out}");
    }
    // The staged check sees only the staged files, so it reads no link.
    let staged = scratch.xtask(&["lint-content", "--staged"]);
    assert_eq!(staged.status.code(), Some(0), "{}", text(&staged));

    fs::create_dir_all(scratch.dir.join("src")).expect("the directory is created");
    scratch.stage("src/lib.rs", "//! The code.\n");
    scratch.stage("docs/gone.md", "# Gone\n");
    scratch.stage("docs/guide.md", "# Guide\n\n## Set up\n\n## The end\n");

    let fixed = scratch.xtask(&["lint-content"]);

    assert_eq!(fixed.status.code(), Some(0), "{}", text(&fixed));
}

#[test]
fn a_pinned_source_label_that_differs_from_its_link_fails() {
    let scratch = Scratch::new("pins");
    // The link is built here so that this file holds no label that differs
    // from its link.
    let comment = |label: &str| {
        format!(
            "//! The operation is in\n//! [{label}](https://github.com/Azure/azure-rest-api-specs/blob/fa06e2af4f58983b56fcafb486e902eb36601b8d/a.json).\n"
        )
    };
    scratch.stage("lib.rs", &comment("azure-rest-api-specs@66d4f18b"));
    scratch.stage("notes.txt", &comment("azure-rest-api-specs@66d4f18b"));

    let staged = scratch.xtask(&["lint", "--staged"]);

    let output = text(&staged);
    assert_eq!(staged.status.code(), Some(1), "{output}");
    assert!(
        output.contains("error: lib.rs:2: The link's text names commit 66d4f18b, and its URL names commit fa06e2af. Write azure-rest-api-specs@fa06e2af, or link the commit that the text names."),
        "{output}"
    );
    assert!(!output.contains("notes.txt"), "{output}");

    scratch.stage("lib.rs", &comment("azure-rest-api-specs@fa06e2af"));

    let fixed = scratch.xtask(&["lint", "--staged"]);

    assert_eq!(fixed.status.code(), Some(0), "{}", text(&fixed));
}

#[test]
fn the_full_check_runs_the_layout_rules_and_the_staged_check_leaves_them_out() {
    let scratch = Scratch::new("layout");
    scratch.stage(".editorconfig", EDITORCONFIG);
    scratch.stage(
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\nexclude = [\"crates/out\"]\n\n[workspace.dependencies]\nserde = \"1\"\n",
    );
    for folder in ["crates/a/tests", "crates/out"] {
        fs::create_dir_all(scratch.dir.join(folder)).unwrap();
    }
    scratch.stage(
        "crates/a/Cargo.toml",
        "[package]\nname = \"a\"\nautotests = false\n\n[dependencies]\nserde = \"1\"\n",
    );
    scratch.stage("crates/out/Cargo.toml", "[dependencies]\nserde = \"1\"\n");
    scratch.stage(
        "crates/a/tests/main.rs",
        "mod declared; // one executable\n",
    );
    scratch.stage("crates/a/tests/declared.rs", "\n");
    scratch.stage("crates/a/tests/stray.rs", "\n");

    let full = scratch.xtask(&["lint-content"]);
    let output = text(&full);
    assert!(!full.status.success(), "{output}");
    assert!(
        output.contains("error: crates/a/Cargo.toml:6: serde has its version in [workspace.dependencies] of Cargo.toml."),
        "{output}"
    );
    assert!(
        output.contains("error: crates/a/tests/stray.rs:1: This crate builds its integration tests as one executable, and nothing builds this file."),
        "{output}"
    );
    assert!(!output.contains("crates/out"), "{output}");
    assert!(!output.contains("declared.rs"), "{output}");
    assert!(
        output.contains("break the content rules in 2 places"),
        "{output}"
    );

    let staged = scratch.xtask(&["lint-content", "--staged"]);
    assert!(staged.status.success(), "{}", text(&staged));

    scratch.stage("crates/a/Cargo.toml", "[dependencies\n");
    let broken = text(&scratch.xtask(&["lint-content"]));
    assert!(
        broken
            .contains("error: crates/a/Cargo.toml:1: The layout rules can't read this manifest: "),
        "{broken}"
    );
}

/// A registry with Graph and Key Vault, whose `paths` hold the test files in `graph` and `vault`,
/// and a `shared` list of `shared`.
fn registry(graph: &[&str], vault: &[&str], shared: &[&str]) -> String {
    let list = |paths: &[&str]| {
        paths
            .iter()
            .map(|path| ["      - ", path, "\n"].concat())
            .collect::<String>()
    };
    let shared: String = shared
        .iter()
        .map(|path| ["  - ", path, "\n"].concat())
        .collect();
    format!(
        "shared:\n{shared}services:\n  - short: graph\n    name: Graph\n    paths:\n{}  - short: key-vault\n    name: Key Vault\n    paths:\n{}",
        list(graph),
        list(vault)
    )
}

#[test]
fn a_test_file_needs_one_owner_in_the_registry() {
    let scratch = Scratch::new("owners");
    fs::create_dir_all(scratch.dir.join("crates/azure-double/tests")).unwrap();
    fs::create_dir_all(scratch.dir.join("docs/services")).unwrap();
    let graph = "crates/azure-double/tests/graph_bearer.rs";
    let vault = "crates/azure-double/tests/key_vault_backup.rs";
    let platform = "crates/azure-double/tests/cli.rs";
    for file in [graph, vault, platform] {
        scratch.stage(file, "\n");
    }
    scratch.stage(
        "docs/services/services.yaml",
        &registry(&[graph], &[], &[platform]),
    );

    let unowned = scratch.xtask(&["lint-content"]);

    let output = text(&unowned);
    assert_eq!(unowned.status.code(), Some(1), "{output}");
    assert!(
        output.contains(&format!("error: {vault}:1: No service's `paths` and no `shared` entry in docs/services/services.yaml match this test file")),
        "{output}"
    );
    assert!(!output.contains(&format!("{graph}:")), "{output}");
    assert!(!output.contains(&format!("{platform}:")), "{output}");
    assert!(
        output.contains("break the content rules in 1 place"),
        "{output}"
    );

    scratch.stage(
        "docs/services/services.yaml",
        &registry(&[graph], &[vault], &[platform]),
    );

    let owned = scratch.xtask(&["lint-content"]);

    assert_eq!(owned.status.code(), Some(0), "{}", text(&owned));
}

#[test]
fn a_test_file_that_two_owners_match_is_reported_with_both() {
    let scratch = Scratch::new("owners-two");
    fs::create_dir_all(scratch.dir.join("crates/azure-double/tests")).unwrap();
    fs::create_dir_all(scratch.dir.join("docs/services")).unwrap();
    let file = "crates/azure-double/tests/graph_bearer.rs";
    scratch.stage(file, "\n");
    scratch.stage(
        "docs/services/services.yaml",
        &registry(
            &[file],
            &["crates/azure-double/tests/**"],
            &["crates/azure-double/tests/graph_bearer.rs"],
        ),
    );

    let output = scratch.xtask(&["lint-content"]);

    let out = text(&output);
    assert_eq!(output.status.code(), Some(1), "{out}");
    assert!(
        out.contains(&format!(
            "error: {file}:1: 3 owners match this test file: graph, key-vault, shared."
        )),
        "{out}"
    );
}

/// The places the package registry rule reports after `files` are staged.
fn registry_findings(name: &str, files: &[(&str, &str)]) -> Vec<String> {
    let scratch = Scratch::new(name);
    for (path, contents) in files {
        scratch.stage(path, contents);
    }

    let staged = scratch.xtask(&["lint", "--staged"]);

    let output = text(&staged);
    assert_eq!(staged.status.code(), Some(1), "{output}");
    let mut found: Vec<String> = output
        .lines()
        .filter_map(|line| line.strip_prefix("error: ")?.split_once(": The "))
        .map(|(place, _)| place.to_owned())
        .collect();
    found.sort_unstable();
    found
}

#[test]
fn an_npm_source_other_than_the_public_registry_fails() {
    let found = registry_findings(
        "registries-npm",
        &[
            (
                "app/package-lock.json",
                r#"{
  "name": "app",
  "lockfileVersion": 3,
  "requires": true,
  "packages": {
    "": { "name": "app", "dependencies": { "resolved": "^1.0.0" } },
    "node_modules/a": {
      "version": "1.0.0",
      "resolved": "https://registry.npmjs.org/a/-/a-1.0.0.tgz",
      "funding": { "url": "https://example.test/fund" }
    },
    "node_modules/b": { "resolved": "packages/b", "link": true },
    "node_modules/c": {
      "version": "1.0.0",
      "resolved": "https://feed.example/npm/c/-/c-1.0.0.tgz"
    },
    "node_modules/d": {
      "resolved": "git+ssh://git@example.test/d.git#0123456"
    }
  }
}
"#,
            ),
            // Lockfile version 1 nests its records.
            (
                "old/npm-shrinkwrap.json",
                r#"{
  "name": "old",
  "lockfileVersion": 1,
  "dependencies": {
    "a": {
      "version": "1.0.0",
      "resolved": "https://registry.npmjs.org.example/a/-/a-1.0.0.tgz",
      "dependencies": {
        "b": {
          "version": "1.0.0",
          "resolved": "https://registry.npmjs.org@feed.example/b.tgz"
        }
      }
    }
  }
}
"#,
            ),
            (
                ".npmrc",
                "registry=https://registry.npmjs.org/\n\
                 //registry.npmjs.org/:_authToken=token\n\
                 @org:registry=https://feed.example/npm/\n\
                 //feed.example/npm/:_authToken=token\n",
            ),
            (
                "look/.npmrc",
                "# registry=https://feed.example/\n; @org:registry=https://feed.example/\n",
            ),
        ],
    );

    assert_eq!(
        found,
        [
            ".npmrc:3",
            ".npmrc:4",
            "app/package-lock.json:15",
            "app/package-lock.json:18",
            "old/npm-shrinkwrap.json:11",
            "old/npm-shrinkwrap.json:7",
        ]
    );
}

#[test]
fn a_crate_source_other_than_crates_io_fails() {
    let found = registry_findings(
        "registries-cargo",
        &[
            (
                "Cargo.lock",
                r#"version = 4

[[package]]
name = "a"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "b"
version = "1.0.0"
source = "sparse+https://example.invalid/index/"

[[package]]
name = "c"
version = "1.0.0"
source = "git+https://example.invalid/c.git#0123456"

[[package]]
name = "local"
version = "0.1.0"
"#,
            ),
            (
                "app/.cargo/config.toml",
                r#"[alias]
xtask = "run --package xtask --"

[source.crates-io]
replace-with = "mirror"

[source.mirror]
registry = "sparse+https://example.invalid/index/"

[registries.crates-io]
protocol = "sparse"

[registries.other]
index = "sparse+https://example.invalid/index/"
"#,
            ),
            // The `deny` command's fixtures name other sources on purpose.
            (
                "tests/deny-fixtures/git/Cargo.lock",
                "[[package]]\nsource = \"git+https://example.invalid/a.git\"\n",
            ),
        ],
    );

    assert_eq!(
        found,
        [
            "Cargo.lock:11",
            "Cargo.lock:16",
            "app/.cargo/config.toml:13",
            "app/.cargo/config.toml:5",
            "app/.cargo/config.toml:7",
        ]
    );
}

#[test]
fn a_nuget_or_python_source_other_than_the_public_one_fails() {
    let found = registry_findings(
        "registries-nuget-python",
        &[
            (
                "app/NuGet.Config",
                r#"<?xml version="1.0" encoding="utf-8"?>
<configuration>
  <config>
    <add key="http_proxy" value="http://proxy.example:8080" />
  </config>
  <packageSources>
    <clear />
    <!-- <add key="old" value="https://feed.example/old/index.json" /> -->
    <add key="nuget.org" value="https://api.nuget.org/v3/index.json" protocolVersion="3" />
    <add key="folder" value="../packages" />
    <add key="other" value="https://feed.example/v3/index.json" />
    <add key="look" value="https://api.nuget.org.example/v3/index.json" />
  </packageSources>
</configuration>
"#,
            ),
            (
                "tools/requirements-lock.txt",
                "# See https://example.test/notes\n\
                 --index-url https://pypi.org/simple\n\
                 a==1.0  # https://example.test/a\n\
                 --extra-index-url=https://feed.example/simple\n\
                 b @ https://files.pythonhosted.org/packages/b.whl\n\
                 c @ git+https://example.test/c.git\n",
            ),
            (
                "look/constraints.txt",
                "--index-url https://pypi.org.example/simple\n",
            ),
            (
                "look/pip.conf",
                "; https://example.test/notes\n[global]\nindex-url = https://feed.example/simple\n",
            ),
        ],
    );

    assert_eq!(
        found,
        [
            "app/NuGet.Config:11",
            "app/NuGet.Config:12",
            "look/constraints.txt:1",
            "look/pip.conf:3",
            "tools/requirements-lock.txt:4",
            "tools/requirements-lock.txt:6",
        ]
    );
}

#[test]
fn equivalent_formatting_gives_the_same_package_source_findings() {
    let found = registry_findings(
        "registries-format",
        &[
            (
                "compact/package-lock.json",
                r#"{"lockfileVersion":3,"packages":{"node_modules/a":{"resolved":"https:\/\/registry.npmjs.org\/a.tgz"},"node_modules/c":{"resolved" : "https:\/\/feed.example\/c.tgz"}}}"#,
            ),
            (
                "bom/package-lock.json",
                "\u{feff}{\"packages\": {\"node_modules/c\": {\"resolved\"\n:\n\"https://feed.example/c.tgz\"}}}\n",
            ),
            (
                "spaced/.cargo/config.toml",
                "[ source.crates-io ]\nreplace-with=\"mirror\"\n",
            ),
            (
                "inline/.cargo/config.toml",
                "source = { crates-io = { replace-with = \"mirror\" } }\n",
            ),
            (
                "dotted/.cargo/config",
                "source.crates-io.replace-with = \"mirror\"\n",
            ),
            (
                "public/.cargo/config.toml",
                "registries = { crates-io = { protocol = \"sparse\" } }\n[ source.crates-io ]\n",
            ),
            (
                "index/.cargo/config.toml",
                "[registries.crates-io]\nindex = \"sparse+https://example.invalid/index/\"\n",
            ),
            (
                "spaced/Cargo.lock",
                "[[ package ]]\n  source='git+https://example.invalid/a.git'\n",
            ),
            (
                "spaced/nuget.config",
                "\u{feff}<configuration><packageSources>\n<add\n  key='other'\n  value = 'https://feed.example/v3/index.json'></add>\n</packageSources></configuration>\n",
            ),
            (
                "spaced/requirements.txt",
                "-ihttps://pypi.org/simple\n\
                 -fhttps://files.pythonhosted.org/packages/\n\
                 a==1.0\t# https://example.test/a\n\
                 -ihttps://feed.example/simple\n",
            ),
        ],
    );

    assert_eq!(
        found,
        [
            "bom/package-lock.json:3",
            "compact/package-lock.json:1",
            "dotted/.cargo/config:1",
            "index/.cargo/config.toml:2",
            "inline/.cargo/config.toml:1",
            "spaced/.cargo/config.toml:2",
            "spaced/Cargo.lock:2",
            "spaced/nuget.config:4",
            "spaced/requirements.txt:4",
        ]
    );
}

#[test]
fn a_package_file_that_does_not_parse_is_reported() {
    let found = registry_findings(
        "registries-syntax",
        &[
            ("package-lock.json", "{\n  \"packages\": {,\n}\n"),
            ("Cargo.lock", "version = 4\n[[package]\n"),
            (".cargo/config.toml", "[source.crates-io\n"),
            ("nuget.config", "<configuration>\n<packageSources>\n"),
        ],
    );

    let files: Vec<&str> = found
        .iter()
        .filter_map(|place| Some(place.rsplit_once(':')?.0))
        .collect();
    assert_eq!(
        files,
        [
            ".cargo/config.toml",
            "Cargo.lock",
            "nuget.config",
            "package-lock.json",
        ]
    );
}

/// A YAML file with one table row.
const WIDGETS_YAML: &str = "\
tables:
  reads:
    item: Route
    rows:
      - route: '`GET /widgets`'
        summary: Lists the widgets.
        behavior: Returns every widget.
";

/// The page that holds the table of `WIDGETS_YAML`.
const WIDGETS_PAGE: &str = "# Widgets\n\n<!-- table:reads:start -->\n<!-- table:reads:end -->\n";

#[test]
fn a_tables_yaml_file_follows_the_wording_and_link_rules() {
    let scratch = Scratch::new("operations-page-rules");
    scratch.with_client_endpoint_cases();
    scratch.stage(
        "docs/services/widgets/operations.yaml",
        &WIDGETS_YAML.replace(
            "behavior: Returns every widget.",
            "behavior: Returns every widget yet, as [the guide](missing.md) says.",
        ),
    );
    scratch.write("docs/services/widgets/operations.md", WIDGETS_PAGE);
    let written = scratch.xtask(&["pages", "."]);
    assert_eq!(written.status.code(), Some(0), "{}", text(&written));
    scratch.git(["add", "docs/services/widgets/operations.md"]);

    let checked = scratch.xtask(&["lint-content"]);

    let output = text(&checked);
    assert_eq!(checked.status.code(), Some(1), "{output}");
    assert!(
        output.contains(
            "error: docs/services/widgets/operations.yaml:7: \"yet\" dates the statement."
        ),
        "{output}"
    );
    assert!(
        output.lines().any(|line| line
            .starts_with("error: docs/services/widgets/operations.yaml:7:")
            && line.contains("missing.md")),
        "{output}"
    );
}

#[test]
fn a_table_that_differs_from_its_yaml_file_fails_with_the_command_that_writes_it() {
    let scratch = Scratch::new("operations-page");
    scratch.with_client_endpoint_cases();
    scratch.stage("docs/services/widgets/operations.yaml", WIDGETS_YAML);
    scratch.write("docs/services/widgets/operations.md", WIDGETS_PAGE);
    let written = scratch.xtask(&["pages", "."]);
    assert_eq!(written.status.code(), Some(0), "{}", text(&written));
    scratch.git(["add", "docs/services/widgets/operations.md"]);
    let read = || {
        fs::read_to_string(scratch.dir.join("docs/services/widgets/operations.md"))
            .expect("the page is there")
    };

    let current = scratch.xtask(&["lint-content"]);
    assert_eq!(current.status.code(), Some(0), "{}", text(&current));

    scratch.write(
        "docs/services/widgets/operations.md",
        &read().replace("Lists the widgets.", "Lists every widget."),
    );
    let message = "The tables differ from what docs/services/widgets/operations.yaml gives. Make the change in docs/services/widgets/operations.yaml and run `cargo xtask pages`.";
    let stale = scratch.xtask(&["lint-content"]);
    let output = text(&stale);
    assert_eq!(stale.status.code(), Some(1), "{output}");
    assert!(
        output.contains(&format!(
            "error: docs/services/widgets/operations.md:1: {message}"
        )),
        "{output}"
    );
    let checked = scratch.xtask(&["pages", "--check", "."]);
    let output = text(&checked);
    assert_eq!(checked.status.code(), Some(1), "{output}");
    assert!(output.contains(message), "{output}");
    let rewritten = scratch.xtask(&["pages", "."]);
    assert!(
        text(&rewritten).contains("Wrote docs/services/widgets/operations.md."),
        "{}",
        text(&rewritten)
    );
    let current = scratch.xtask(&["pages", "--check", "."]);
    let output = text(&current);
    assert_eq!(current.status.code(), Some(0), "{output}");
    assert!(
        output.contains("The generated pages are current."),
        "{output}"
    );

    scratch.write(
        "docs/services/widgets/operations.yaml",
        &WIDGETS_YAML.replace("        summary: Lists the widgets.\n", ""),
    );
    let broken = scratch.xtask(&["lint-content"]);
    let output = text(&broken);
    assert_eq!(broken.status.code(), Some(1), "{output}");
    let problem = "docs/services/widgets/operations.yaml:5: the row has no `summary`. Fix it and run `cargo xtask pages`.";
    assert!(output.contains(&format!("error: {problem}")), "{output}");
    let written = read();
    for args in [&["pages", "--check", "."][..], &["pages", "."][..]] {
        let refused = scratch.xtask(args);
        let output = text(&refused);
        assert_eq!(refused.status.code(), Some(1), "{args:?}: {output}");
        assert!(output.contains(problem), "{args:?}: {output}");
        assert_eq!(read(), written, "{args:?}");
    }
}
