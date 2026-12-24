//! The cell length rule: a Markdown table cell shows at most [`LIMIT`] characters, because a
//! longer one is hard to read in a column.
//!
//! The rule reads each cell's rendered text with `cell_texts` from `azure-double-markdown`, so a
//! link's target and other markup don't count. A page in [`LONG`] may keep at most the number of
//! longer cells that its entry gives, so a change that shortens a cell passes without an edit to
//! the list.

use azure_double_markdown as markdown;

use super::Finding;

/// The most characters that a cell may show.
const LIMIT: usize = 80;

/// The file that holds [`LONG`], which a finding about the list names.
pub(super) const LIST: &str = "xtask/src/content/cell_length.rs";

/// Why a page keeps long cells.
const PROBES: &str =
    "`cargo xtask pages` writes the page, so its cells get shorter in its sources.";
const REFERENCE: &str =
    "The page is generated from the management operations, so its cells get shorter in the code.";
const SERVICE: &str =
    "The service's tables describe each operation or behavior in full inside its cell.";
const DESIGN: &str = "The design tables give each decision and its explanation inside one cell.";
const INSTRUCTIONS: &str =
    "The tables give agents and factory contributors each rule in full inside its cell.";
const GUIDE: &str = "The guide's tables hold explanations that need sections of their own.";
const PATH: &str = "A route's method and path, which its cell shows whole, are over the limit.";

/// Each page that may have cells over the limit, how many at most, and why it keeps them.
const LONG: &[(&str, usize, &str)] = &[
    (
        ".github/instructions/documentation.instructions.md",
        1,
        INSTRUCTIONS,
    ),
    (
        ".github/skills/contribution-review/SKILL.md",
        5,
        INSTRUCTIONS,
    ),
    (
        ".github/skills/contribution-review/references/rust-conventions.md",
        22,
        INSTRUCTIONS,
    ),
    ("CONTRIBUTING.md", 39, GUIDE),
    ("README.md", 7, GUIDE),
    (
        "crates/azure-double-provider-example/management-reference.md",
        42,
        REFERENCE,
    ),
    ("docs/ambient-sources.md", 9, GUIDE),
    ("docs/architecture.md", 57, DESIGN),
    ("docs/check-tenant-document.md", 2, GUIDE),
    ("docs/cli-output.md", 3, GUIDE),
    ("docs/cli.md", 23, GUIDE),
    ("docs/client-endpoints.md", 48, PROBES),
    ("docs/contribution-review-workflows.md", 13, GUIDE),
    ("docs/dependency-policy.md", 18, GUIDE),
    ("docs/design/ambient-conditions.md", 15, DESIGN),
    ("docs/design/arm-provider-dispatch.md", 6, DESIGN),
    ("docs/design/certificates.md", 9, DESIGN),
    ("docs/design/feature-flags.md", 2, DESIGN),
    ("docs/design/official-emulators.md", 8, DESIGN),
    ("docs/design/portal-extension-host.md", 23, DESIGN),
    ("docs/design/portal-extensions.md", 12, DESIGN),
    ("docs/design/portal-service-catalog.md", 9, DESIGN),
    ("docs/design/state-store.md", 4, DESIGN),
    ("docs/design/values.md", 64, DESIGN),
    ("docs/factory/README.md", 32, GUIDE),
    ("docs/factory/checks/contribution-review.md", 8, GUIDE),
    ("docs/factory/checks/pr-dispatch.md", 5, GUIDE),
    ("docs/factory/checks/source-similarity.md", 1, GUIDE),
    ("docs/factory/copilot-dispatch.md", 2, GUIDE),
    ("docs/factory/one-shot.md", 2, GUIDE),
    ("docs/factory/questions.md", 7, GUIDE),
    ("docs/factory/report.md", 5, GUIDE),
    ("docs/factory/workflows/README.md", 12, GUIDE),
    ("docs/factory/workflows/audit.md", 4, GUIDE),
    ("docs/factory/workflows/official-integration.md", 18, GUIDE),
    ("docs/factory/workflows/planning.md", 4, GUIDE),
    ("docs/factory/workflows/release.md", 4, GUIDE),
    ("docs/factory/workflows/service-build.md", 11, GUIDE),
    ("docs/factory/workflows/state-upgrade.md", 4, GUIDE),
    ("docs/factory/workflows/version-update.md", 4, GUIDE),
    ("docs/local-checks.md", 4, GUIDE),
    ("docs/mail.md", 7, GUIDE),
    ("docs/manage-installation-root.md", 5, GUIDE),
    ("docs/management-reference.md", 111, REFERENCE),
    ("docs/management.md", 13, GUIDE),
    ("docs/motivation.md", 3, GUIDE),
    ("docs/portal.md", 24, GUIDE),
    ("docs/providers.md", 20, GUIDE),
    ("docs/providers/monitor/README.md", 8, GUIDE),
    ("docs/releases.md", 9, GUIDE),
    ("docs/samples/contoso-dotnet.md", 2, GUIDE),
    ("docs/services.md", 9, SERVICE),
    ("docs/services/arm/README.md", 78, SERVICE),
    ("docs/services/azure-devops/evidence.md", 11, SERVICE),
    ("docs/services/azure-devops/extensions.md", 1, SERVICE),
    ("docs/services/azure-devops/git.md", 15, SERVICE),
    ("docs/services/azure-devops/operations.md", 1, PATH),
    ("docs/services/graph/README.md", 27, SERVICE),
    ("docs/services/graph/routes.md", 12, SERVICE),
    ("docs/services/key-vault/README.md", 141, SERVICE),
    ("docs/services/key-vault/configure.md", 5, SERVICE),
    ("docs/services/key-vault/vaults.md", 16, SERVICE),
    ("docs/start-azure-double.md", 26, GUIDE),
    ("docs/xtask.md", 28, GUIDE),
    ("factory/checks/acceptance/README.md", 31, INSTRUCTIONS),
    ("factory/checks/evidence/README.md", 6, INSTRUCTIONS),
    ("factory/checks/security/README.md", 4, INSTRUCTIONS),
    ("factory/checks/workflows/README.md", 6, INSTRUCTIONS),
    (
        "factory/com.github.copilot/hooks/routing.md",
        10,
        INSTRUCTIONS,
    ),
    (
        "factory/prompts/service-build/select-scope.md",
        11,
        INSTRUCTIONS,
    ),
    (
        "factory/prompts/version-update/resolve-difference.md",
        1,
        INSTRUCTIONS,
    ),
    ("factory/runner/README.md", 22, INSTRUCTIONS),
    ("factory/schemas/README.md", 3, INSTRUCTIONS),
    ("tests/acceptance/client-endpoints/README.md", 2, GUIDE),
    ("tests/acceptance/contoso-dotnet-sample/README.md", 3, GUIDE),
];

/// Checks the cells of the Markdown file at `path`.
pub(super) fn check(path: &str, text: &str) -> Vec<Finding> {
    let long = long_cells(text);
    let allowed = entry(path).map_or(0, |(_, count, _)| *count);
    if long.len() <= allowed {
        return Vec::new();
    }
    let listed = if allowed == 0 {
        String::new()
    } else {
        format!(
            " The page has {} such cells and its entry in {LIST} allows at most {allowed}.",
            long.len()
        )
    };
    long.into_iter()
        .map(|(line, length)| {
            Finding::error(
                path,
                line,
                format!(
                    "The table cell shows {length} characters, over the limit of {LIMIT}. Move the detail into a section below the table or into the code's documentation.{listed}"
                ),
            )
        })
        .collect()
}

/// Finds each listed page that the repository no longer tracks.
pub(super) fn stale_paths(paths: &[String]) -> Vec<Finding> {
    LONG.iter()
        .filter(|(listed, ..)| !paths.iter().any(|path| path == listed))
        .map(|(listed, ..)| {
            Finding::error(
                LIST,
                1,
                format!("The long cell list names {listed}, which Git doesn't track. Remove it from the list."),
            )
        })
        .collect()
}

fn entry(path: &str) -> Option<&'static (&'static str, usize, &'static str)> {
    LONG.iter().find(|(listed, ..)| *listed == path)
}

/// The line and the length of each cell over the limit.
fn long_cells(text: &str) -> Vec<(usize, usize)> {
    markdown::cell_texts(text)
        .into_iter()
        .map(|(line, cell)| (line, cell.chars().count()))
        .filter(|&(_, length)| length > LIMIT)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table with one row for each length in `lengths`, its cell that many characters long.
    fn table(lengths: &[usize]) -> String {
        let rows: Vec<String> = lengths
            .iter()
            .map(|&length| format!("| {} |\n", "a".repeat(length)))
            .collect();
        format!("| A |\n|---|\n{}", rows.concat())
    }

    fn messages(findings: &[Finding]) -> Vec<String> {
        findings.iter().map(Finding::to_string).collect()
    }

    #[test]
    fn a_cell_over_the_limit_is_reported_with_its_line_and_length() {
        assert_eq!(check("page.md", &table(&[LIMIT])), []);

        assert_eq!(
            messages(&check("page.md", &table(&[1, LIMIT + 1]))),
            [
                "error: page.md:4: The table cell shows 81 characters, over the limit of 80. Move the detail into a section below the table or into the code's documentation."
            ]
        );
    }

    #[test]
    fn only_the_rendered_text_counts() {
        let linked = format!(
            "| A |\n|---|\n| [{}](a/long/target/{}.md) |\n",
            "é".repeat(LIMIT),
            "b".repeat(LIMIT)
        );
        let code = format!("```text\n{}```\n", table(&[LIMIT + 1]));

        assert_eq!(check("page.md", &linked), []);
        assert_eq!(check("page.md", &code), []);
    }

    #[test]
    fn a_listed_page_keeps_at_most_its_count_of_long_cells() {
        let (path, count, _) = LONG[0];
        let long = |number: usize| table(&vec![LIMIT + 1; number]);

        assert_eq!(check(path, &long(count)), []);
        assert_eq!(check(path, &long(count - 1)), []);
        assert_eq!(check(path, &long(0)), []);

        let more = check(path, &long(count + 1));
        assert_eq!(more.len(), count + 1);
        assert!(
            more[0]
                .message
                .ends_with(&format!("its entry in {LIST} allows at most {count}.")),
            "{}",
            more[0].message
        );
    }

    #[test]
    fn a_listed_page_that_git_does_not_track_is_reported() {
        let mut paths: Vec<String> = LONG.iter().map(|(path, ..)| (*path).to_owned()).collect();
        assert_eq!(stale_paths(&paths), []);
        let gone = paths.remove(0);

        let findings = stale_paths(&paths);
        assert_eq!(findings.len(), 1);
        assert!(findings[0].message.contains(&gone));
    }

    #[test]
    fn every_entry_has_a_count_and_a_reason_and_appears_once() {
        for (index, (path, count, reason)) in LONG.iter().enumerate() {
            assert!(*count > 0 && reason.ends_with('.'), "{path}");
            assert!(
                !LONG[..index].iter().any(|(other, ..)| other == path),
                "{path}"
            );
        }
    }
}
