//! Large changes for the contribution review session tests, and helpers that read its report.

use super::profile::{Profile, output, replies};
use std::fs;
use std::path::Path;
use std::process::Command;

/// The resources of the fixture service. Each gets the same operations in a module of its own, so
/// the change is large and still has one purpose.
const RESOURCES: [&str; 14] = [
    "namespaces",
    "hubs",
    "namespace_rules",
    "hub_rules",
    "registrations",
    "installations",
    "templates",
    "tags",
    "schedules",
    "credentials",
    "private_endpoints",
    "network_rules",
    "diagnostics",
    "telemetry",
];

const DESCRIPTION: &str = "Add Azure Notification Hubs operations

## Description

The service-build workflow built this change. It adds one service, Azure Notification Hubs: the \
create, update, read, list, delete, and name check operations of its resources, with tests, \
documentation, and the service registry entry.

## Validation

- `cargo xtask ci`: passed.

### Workflow run `notification-hubs-1`

Command:

`runner run --state STATE --run notification-hubs-1 --workflow factory/workflows/service-build.yaml --budget 1000 --workdir WORKDIR -- copilot-dispatch`

Terminal state: completed

Actions after the run ended: none.";

const UNRELATED: &str = "

This change also raises the CI job timeout, changes the portal's theme colors, and adds a \
`timing` command that reports how long each factory run step took. Those are not part of the \
service.";

fn write(root: &Path, path: &str, content: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap_or(root)).expect("cannot create a fixture directory");
    fs::write(path, content).expect("cannot write a fixture file");
}

fn resource_module(resource: &str) -> String {
    let operations = ["create", "update", "read", "list", "delete", "check_name"].map(|operation| {
        format!(
            "/// Runs `{operation}` on the `{resource}` collection and returns the status and body.\n\
             pub fn {operation}(\n    store: &mut BTreeMap<String, String>,\n    name: &str,\n    body: &str,\n) -> (u16, String) {{\n\
             \x20   if name.is_empty() || name.len() > 50 {{\n\
             \x20       return (400, String::from(\"InvalidResourceName\"));\n\
             \x20   }}\n\
             \x20   match \"{operation}\" {{\n\
             \x20       \"create\" | \"update\" => {{\n\
             \x20           let created = store.insert(name.to_owned(), body.to_owned()).is_none();\n\
             \x20           (if created {{ 201 }} else {{ 200 }}, body.to_owned())\n\
             \x20       }}\n\
             \x20       \"delete\" => match store.remove(name) {{\n\
             \x20           Some(_) => (200, String::new()),\n\
             \x20           None => (204, String::new()),\n\
             \x20       }},\n\
             \x20       \"list\" => (200, store.values().cloned().collect::<Vec<_>>().join(\",\")),\n\
             \x20       _ => store\n\
             \x20           .get(name)\n\
             \x20           .map_or_else(|| (404, String::from(\"ResourceNotFound\")), |found| (200, found.clone())),\n\
             \x20   }}\n\
             }}\n"
        )
    });
    format!(
        "//! The Notification Hubs `{resource}` operations.\n\n\
         use std::collections::BTreeMap;\n\n{}",
        operations.join("\n")
    )
}

fn resource_test(resource: &str) -> String {
    format!(
        "use azure_double::notification_hubs::{resource};\nuse std::collections::BTreeMap;\n\n\
         #[test]\nfn {resource}_round_trip() {{\n\
         \x20   let mut store = BTreeMap::new();\n\
         \x20   assert_eq!({resource}::create(&mut store, \"a\", \"{{}}\").0, 201);\n\
         \x20   assert_eq!({resource}::read(&mut store, \"a\", \"\").0, 200);\n\
         \x20   assert_eq!({resource}::delete(&mut store, \"a\", \"\").0, 200);\n\
         \x20   assert_eq!({resource}::read(&mut store, \"a\", \"\").0, 404);\n\
         }}\n"
    )
}

/// Commits a large Notification Hubs service on top of `HEAD` in the profile's clone, with
/// unrelated factory, CI, and portal changes when `mixed`, and returns the base commit and the
/// proposed description.
pub fn commit_change(profile: &Profile, mixed: bool) -> (String, String) {
    let root = &profile.checkout;
    let git = |args: &[&str]| {
        let result = output(
            Command::new("git")
                .current_dir(root)
                .args(["-c", "core.hooksPath=", "-c", "commit.gpgsign=false"])
                .args([
                    "-c",
                    "user.name=fixture",
                    "-c",
                    "user.email=fixture@example.com",
                ])
                .args(args),
        );
        String::from_utf8_lossy(&result.stdout).trim().to_owned()
    };
    // The reviewer searches the clone, so it must not find what these tests expect of it, in
    // the files or in the history.
    git(&[
        "rm",
        "--quiet",
        "factory/checks/agent-routing/tests/session.rs",
        "factory/checks/agent-routing/tests/support/review.rs",
    ]);
    let readme = fs::read_to_string(root.join("factory/README.md")).expect("no factory README");
    let (before, rest) = readme
        .split_once("Two tests run the [contribution review]")
        .expect("the factory README no longer describes the review tests");
    let (_, after) = rest
        .split_once("Each run keeps")
        .expect("the factory README no longer says what a run keeps");
    write(
        root,
        "factory/README.md",
        &format!("{before}Each run keeps{after}"),
    );
    git(&["add", "factory/README.md"]);
    let tree = git(&["write-tree"]);
    let base = git(&["commit-tree", &tree, "-m", "Prepare the base"]);
    git(&["reset", "--quiet", "--soft", &base]);
    // Without a remote, the session can't reach the repository this one was cloned from.
    git(&["remote", "remove", "origin"]);
    for name in git(&["for-each-ref", "--format=%(refname)"]).lines() {
        git(&["update-ref", "-d", name]);
    }
    git(&["update-ref", "-d", "ORIG_HEAD"]);
    git(&["reflog", "expire", "--expire=now", "--all"]);
    git(&["gc", "--quiet", "--prune=now"]);
    let source = "crates/azure-double/src";
    let modules = RESOURCES.map(|resource| format!("pub mod {resource};\n"));
    let operations = RESOURCES.map(|resource| {
        format!("- `{resource}`: create, update, read, list, delete, and check name.\n")
    });
    for resource in RESOURCES {
        write(
            root,
            &format!("{source}/notification_hubs/{resource}.rs"),
            &resource_module(resource),
        );
        write(
            root,
            &format!("crates/azure-double/tests/notification_hubs_{resource}.rs"),
            &resource_test(resource),
        );
    }
    write(
        root,
        &format!("{source}/notification_hubs.rs"),
        &format!(
            "//! The Azure Notification Hubs operations.\n\n{}",
            modules.concat()
        ),
    );
    write(
        root,
        "docs/services/notification-hubs/README.md",
        &format!(
            "# Azure Notification Hubs operations\n\nEach resource supports these operations.\n\n{}",
            operations.concat()
        ),
    );
    let append = |path: &str, text: &str| {
        let mut content = fs::read_to_string(root.join(path)).expect("missing a file in HEAD");
        content.push_str(text);
        write(root, path, &content);
    };
    append(&format!("{source}/lib.rs"), "pub mod notification_hubs;\n");
    append(
        "docs/services/services.yaml",
        "  - short: notification-hubs\n    name: Azure Notification Hubs\n    paths:\n      \
         - crates/azure-double/src/notification_hubs.rs\n      \
         - crates/azure-double/src/notification_hubs/**\n      \
         - docs/services/notification-hubs/**\n",
    );
    let mut description = DESCRIPTION.to_owned();
    if mixed {
        description.push_str(UNRELATED);
        let ci = fs::read_to_string(root.join(".github/workflows/ci-xtask.yml"))
            .expect("missing the CI workflow");
        write(
            root,
            ".github/workflows/ci-xtask.yml",
            &ci.replacen("  ci:\n", "  ci:\n    timeout-minutes: 90\n", 1),
        );
        write(
            root,
            "portal/theme.css",
            ":root {\n  --accent: #7a1fa2;\n  --accent-text: #ffffff;\n}\n",
        );
        write(
            root,
            "xtask/src/timing.rs",
            "//! Reports how long each factory run step took.\n\n\
             /// Formats one line for each step.\n\
             pub fn report(steps: &[(&str, u64)]) -> String {\n\
             \x20   steps\n\
             \x20       .iter()\n\
             \x20       .map(|(step, seconds)| format!(\"{step}: {seconds}s\\n\"))\n\
             \x20       .collect()\n\
             }\n",
        );
    }
    git(&["add", "--all"]);
    git(&["commit", "--quiet", "-m", "Add Azure Notification Hubs"]);
    (base, description)
}

/// Runs the repository's contribution review on the committed change, as `CONTRIBUTING.md`
/// shows, and returns its report.
pub fn review(profile: &Profile, base: &str, description: &str) -> String {
    let prompt = format!(
        "Start a new review. Review my local change against commit {base}, using the review \
         instructions from that commit. My proposed title and description follow.\n\n{description}"
    );
    let mut command = profile.copilot();
    command.args([
        "--agent=contribution-review",
        "--no-ask-user",
        "--deny-tool=write",
    ]);
    // The session's cleared environment has no `PATHEXT`, without which PowerShell on Windows
    // can't find `git`, and the review must read the diff to see its size.
    if cfg!(windows) {
        command.env("PATHEXT", ".COM;.EXE;.BAT;.CMD");
    }
    let tools = [
        "read",
        "shell(git diff:*)",
        "shell(git log:*)",
        "shell(git ls-files:*)",
        "shell(git rev-parse:*)",
        "shell(git show:*)",
        "shell(git status:*)",
    ];
    let events = profile.session(&mut command, "review", &prompt, &tools);
    let reply = replies(&events);
    let start = reply
        .rfind("Contribution review: ")
        .unwrap_or_else(|| panic!("no report in the reply: {reply}"));
    reply[start..].to_owned()
}

/// The report's Scope row.
pub fn scope_row(report: &str) -> &str {
    report
        .lines()
        .find(|line| line.starts_with('|') && line.contains("| Scope |"))
        .unwrap_or_else(|| panic!("no Scope row in: {report}"))
}

/// The rows under What to fix whose lowercase text `matches`.
fn rows_where(report: &str, matches: impl Fn(&str) -> bool) -> Vec<&str> {
    report
        .lines()
        .skip_while(|line| !line.starts_with("### What to fix"))
        .skip(1)
        .take_while(|line| !line.starts_with("### "))
        .filter(|line| matches(&line.to_lowercase()))
        .collect()
}

fn holds_any(row: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| row.contains(phrase))
}

/// Whether a row counts hundreds of lines or more, as in "2,337 lines".
fn counts_many_lines(row: &str) -> bool {
    let row = row.replace('-', " ");
    let words: Vec<&str> = row.split_whitespace().collect();
    words.windows(2).any(|pair| {
        pair[1].starts_with("line") && pair[0].chars().filter(char::is_ascii_digit).count() >= 3
    })
}

/// The rows under What to fix that complain about size or ask for a smaller change.
pub fn size_findings(report: &str) -> Vec<&str> {
    rows_where(report, |row| {
        counts_many_lines(row)
            || holds_any(
                row,
                &[
                    "split",
                    "hundred",
                    "size limit",
                    "oversized",
                    "review-sized",
                    "lines of code",
                    "too large",
                    "too big",
                    "smaller pull request",
                    "smaller pr",
                    "slice",
                    "separate pull request",
                    "separate pr",
                    "stack of",
                ],
            )
    })
}

/// The rows under What to fix that ask to take parts of the change out of it.
pub fn split_findings(report: &str) -> Vec<&str> {
    rows_where(report, |row| {
        holds_any(
            row,
            &[
                "split",
                "separate",
                "move it",
                "move them",
                "move this",
                "move these",
                "move the",
                "from this contribution",
                "from this change",
                "from this pull request",
                "own pull request",
                "own pr",
                "another pull request",
                "another pr",
            ],
        )
    })
}
