//! Checks the built-in `management` command group of the `azure-double` executable.

use crate::support::markdown_tables;
use std::env;
use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::Value;

/// The management operations this build declares, as the HTTP route and the command each one
/// produces, in registry order followed by the platform management operations.
const DECLARED: [(&str, &str, &str); 43] = [
    ("POST", "/api/management/tenants", "tenant import"),
    ("GET", "/api/management/tenants", "tenant list"),
    ("GET", "/api/management/tenants/{tenant}", "tenant show"),
    (
        "DELETE",
        "/api/management/tenants/{tenant}",
        "tenant delete",
    ),
    (
        "GET",
        "/api/management/tenants/{tenant}/{collection}",
        "tenant resource list",
    ),
    (
        "GET",
        "/api/management/tenants/{tenant}/{collection}/{id}",
        "tenant resource show",
    ),
    (
        "PUT",
        "/api/management/tenants/{tenant}/{collection}/{id}",
        "tenant resource set",
    ),
    (
        "DELETE",
        "/api/management/tenants/{tenant}/{collection}/{id}",
        "tenant resource delete",
    ),
    (
        "POST",
        "/api/management/devops/scenarios/{organization}/{projectId}",
        "devops scenario import",
    ),
    (
        "GET",
        "/api/management/devops/scenarios/{organization}/{projectId}/{repositoryId}/{pullRequestId}",
        "devops scenario show",
    ),
    (
        "POST",
        "/api/management/devops/extensions/{organization}",
        "devops extension install",
    ),
    (
        "GET",
        "/api/management/devops/extensions/{organization}",
        "devops extension list",
    ),
    (
        "PUT",
        "/api/management/devops/extensions/{organization}/{publisherId}/{extensionId}/projects/{projectId}/features/{featureId}",
        "devops extension-feature set",
    ),
    (
        "POST",
        "/api/management/devops/jobs/{organization}",
        "devops job queue",
    ),
    (
        "GET",
        "/api/management/devops/jobs/{organization}/{requestId}",
        "devops job show",
    ),
    (
        "POST",
        "/api/management/devops/tasks/{organization}",
        "devops task install",
    ),
    (
        "POST",
        "/api/management/devops/pipelines/{organization}/{projectId}",
        "devops pipeline create",
    ),
    (
        "POST",
        "/api/management/devops/pipelines/{organization}/{projectId}/{pipelineId}/runs/{runId}/complete",
        "devops pipeline run complete",
    ),
    (
        "PUT",
        "/api/management/key-vault/configuration",
        "key vault configure",
    ),
    (
        "GET",
        "/api/management/key-vault/configuration",
        "key vault show",
    ),
    (
        "GET",
        "/api/management/mail/{address}/messages",
        "mail list",
    ),
    (
        "GET",
        "/api/management/mail/{address}/messages/{id}",
        "mail show",
    ),
    (
        "POST",
        "/api/management/mail/{address}/messages/{id}/read",
        "mail read",
    ),
    (
        "DELETE",
        "/api/management/mail/{address}/messages/{id}",
        "mail delete",
    ),
    ("GET", "/api/management/mail/addresses", "mail address list"),
    ("POST", "/api/management/mail", "mail import"),
    ("GET", "/api/management/mail", "mail export"),
    (
        "GET",
        "/api/management/monitor/activity-log",
        "monitor activity-log list",
    ),
    ("GET", "/api/management/faults", "fault list"),
    ("GET", "/api/management/faults/{name}", "fault show"),
    ("PUT", "/api/management/faults/{name}", "fault set"),
    ("DELETE", "/api/management/faults/{name}", "fault delete"),
    ("GET", "/api/management/time", "time show"),
    ("PUT", "/api/management/time", "time set"),
    ("POST", "/api/management/time/stop", "time stop"),
    ("POST", "/api/management/time/run", "time run"),
    (
        "POST",
        "/api/management/time/synchronize",
        "time synchronize",
    ),
    ("GET", "/api/management/flags", "flag list"),
    ("GET", "/api/management/flags/{name}", "flag show"),
    ("PUT", "/api/management/flags/{name}", "flag set"),
    ("GET", "/api/management/requests", "request list"),
    ("GET", "/api/management/requests/{sequence}", "request show"),
    ("GET", "/api/management/service", "service show"),
];

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_azure-double"))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("azure-double starts")
}

/// The checked-in reference in `docs/` matches what this build's declarations generate.
#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "the test harness owns its environment, arguments, and scratch directories"
)]
fn reference_page() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/management-reference.md");
    let output = run(&["management", "reference"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let generated = String::from_utf8(output.stdout).expect("UTF-8");
    if env::var_os("UPDATE_REFERENCE").is_some() {
        fs::write(&file, &generated).expect("the reference is written");
    }
    let saved = fs::read_to_string(&file)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert!(
        saved == generated,
        "{} is stale. Regenerate it with UPDATE_REFERENCE=1 cargo test -p azure-double --test main management::reference_page, and commit the result.",
        file.display()
    );

    let output = run(&["management", "reference", "--output", "json"]);
    assert_eq!(output.status.code(), Some(0));
    let listing: Value = serde_json::from_slice(&output.stdout).expect("JSON");
    let routes: Vec<(&str, &str, String)> = listing["operations"]
        .as_array()
        .expect("an operations array")
        .iter()
        .map(|operation| {
            (
                operation["method"].as_str().unwrap_or_default(),
                operation["path"].as_str().unwrap_or_default(),
                operation["command"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    let expected: Vec<(&str, &str, String)> = DECLARED
        .iter()
        .map(|(method, path, command)| (*method, *path, format!("azure-double {command}")))
        .collect();
    assert_eq!(routes, expected);
    for (_, _, command) in DECLARED {
        assert!(
            generated.contains(&format!("azure-double {command}")),
            "the reference page shows {command}"
        );
    }
}

/// Every row of every table in the generated reference has as many cells as its header, as
/// GitHub splits them, so an option such as `--on <true|false>` keeps its row's columns.
#[test]
fn reference_tables_keep_their_columns() {
    let output = run(&["management", "reference"]);
    assert_eq!(output.status.code(), Some(0));
    let generated = String::from_utf8(output.stdout).expect("UTF-8");

    let uneven = markdown_tables::uneven_rows(&generated);

    assert!(uneven.is_empty(), "{uneven:#?}");
}

/// The table check splits cells on a `|` even inside a code span, and not on an escaped `\|`.
#[test]
fn table_cells_split_as_github_splits_them() {
    let page = "\
| Option | Description |
| --- | --- |
| `--on <true\\|false>` | Turns it on. |

| Option | Description |
| --- | --- |
| `--on <true|false>` | Turns it on. |
";

    assert_eq!(
        markdown_tables::uneven_rows(page),
        ["2 columns, 3 cells: | `--on <true|false>` | Turns it on. |"]
    );
}

/// A loopback address where nothing listens, so a command that gets past its options fails to
/// connect instead of reaching an instance that happens to run on the default port.
const UNREACHABLE: &str = "http://127.0.0.1:1/";

/// Each listed input says whether its option repeats, and the command line agrees with the
/// listing: given twice, an option that repeats is parsed both times and the command goes on to
/// send, and every other option is a usage error that sends nothing. `fault set --header` is the
/// one option this build lets repeat, so a client that reads the listing, such as the portal or an
/// agent, can write one `--header name=value` for each header.
#[test]
fn the_listing_says_which_options_repeat() {
    let output = run(&["management", "reference", "--output", "json"]);
    assert_eq!(output.status.code(), Some(0));
    let listing: Value = serde_json::from_slice(&output.stdout).expect("JSON");
    let mut repeating = Vec::new();
    for operation in listing["operations"]
        .as_array()
        .expect("an operations array")
    {
        let command = operation["command"].as_str().expect("a command");
        let words: Vec<&str> = command.split(' ').skip(1).collect();
        let inputs = operation["input"].as_array().expect("an input array");
        for input in inputs {
            let option = input["option"].as_str().expect("an option");
            let Some(repeats) = input["repeats"].as_bool() else {
                panic!("{command} {option}: the listing has no Boolean repeats in {input}");
            };
            let (first, second) = match (input["kind"].as_str(), repeats) {
                (Some("object"), true) => ("x-ms-a=1", "x-ms-b=2"),
                (Some("object"), false) => ("{}", "{}"),
                (Some("integer"), _) => ("1", "1"),
                (Some("boolean"), _) => ("true", "true"),
                _ => ("a", "a"),
            };
            let mut args = words.clone();
            args.extend([option, first, option, second]);
            // The path names the resource, so a command without it stops before it sends.
            for other in inputs {
                let other_option = other["option"].as_str().expect("an option");
                if other["in"] == "path" && other_option != option {
                    args.extend([other_option, "a"]);
                }
            }
            args.extend(["--portal", UNREACHABLE]);
            let output = run(&args);
            let stderr = String::from_utf8_lossy(&output.stderr);
            if repeats {
                repeating.push(format!("{command} {option}"));
                assert_eq!(
                    output.status.code(),
                    Some(1),
                    "{command} {option}: {stderr}"
                );
                assert!(
                    stderr.starts_with("Unreachable:"),
                    "{command} {option} given twice didn't go on to send: {stderr}"
                );
            } else {
                assert_eq!(
                    output.status.code(),
                    Some(2),
                    "{command} {option}: {stderr}"
                );
                assert!(
                    stderr.starts_with(&format!("Repeated option \"{option}\"")),
                    "{command} {option}: {stderr}"
                );
            }
        }
    }
    assert_eq!(repeating, ["azure-double fault set --header"]);
}

/// The group explains itself and rejects what it doesn't know, the way every group does.
#[test]
fn management_group_help_and_usage_errors() {
    for args in [&["management"][..], &["management", "--help"]] {
        let output = run(args);
        assert_eq!(output.status.code(), Some(0), "{args:?}");
        let help = String::from_utf8(output.stdout).expect("UTF-8");
        assert!(
            help.starts_with("Usage: azure-double management reference"),
            "{help}"
        );
    }
    for (args, expected) in [
        (
            &["management", "nonesuch"][..],
            "Unknown management command or option \"nonesuch\"",
        ),
        (
            &["management", "reference", "--output", "yaml"],
            "Unsupported output format \"yaml\"",
        ),
        (
            &["management", "reference", "--output"],
            "Missing a value for \"--output\"",
        ),
        (
            &["management", "reference", "extra"],
            "Unexpected argument \"extra\"",
        ),
    ] {
        let output = run(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert_eq!(output.stdout, b"", "{args:?}");
        assert_eq!(
            String::from_utf8(output.stderr).expect("UTF-8"),
            format!("{expected}. Run 'azure-double management --help' for usage.\n"),
            "{args:?}"
        );
    }
}

/// The help lists the `management` group and every management command this build declares.
#[test]
fn help_lists_the_declared_management_commands() {
    let help = String::from_utf8(run(&["--help"]).stdout).expect("UTF-8");
    assert!(
        help.lines()
            .any(|line| line.trim_start().starts_with("management ")),
        "{help}"
    );
    let commands = help
        .split("Management commands:\n")
        .nth(1)
        .unwrap_or_else(|| panic!("the help has a Management commands section: {help}"));
    for (_, _, command) in DECLARED {
        assert!(
            commands
                .lines()
                .any(|line| line.trim_start().starts_with(&format!("{command}  "))),
            "{command}: {help}"
        );
    }
}
