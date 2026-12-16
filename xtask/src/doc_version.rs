//! Keeps the version of Azure Double that the guides show in step with a release.
//!
//! A release runs `cargo xtask doc-version release` after it sets the release version, and
//! `cargo xtask doc-version development` after it sets the next development version. The pages
//! that install a published release show the latest release version. The getting-started guide
//! builds from source, so it shows the version that the source has.

use std::env;
use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;

use crate::release;
use crate::workspace_root;

const USAGE: &str = "Usage: cargo xtask doc-version <release|development> [--version <version>]";

/// Pages that install a published release, so they show the latest release version.
const RELEASE_PAGES: [&str; 2] = ["README.md", "docs/cli.md"];

/// Pages that build Azure Double from source, so they show the version that the source has.
const DEVELOPMENT_PAGES: [&str; 1] = ["docs/getting-started.md"];

/// The text right before a version of Azure Double on a page: a file name, the CLI's
/// `--version` and installer output, Cargo's install output, the readiness JSON, and the URLs of
/// a GitHub release.
const PREFIXES: [&str; 6] = [
    "azure-double-",
    "azure-double ",
    "azure-double v",
    "\"version\":\"",
    "/releases/download/v",
    "/releases/tag/v",
];

/// Which version the task sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    /// The release version, on every page.
    Release,
    /// The next development version, on the pages that build from source.
    Development,
}

impl Scope {
    /// The variable that a release sets to this version.
    const fn variable(self) -> &'static str {
        match self {
            Self::Release => "RCR_RELEASE_VERSION",
            Self::Development => "RCR_NEXT_VERSION",
        }
    }

    fn pages(self) -> Vec<&'static str> {
        match self {
            Self::Release => RELEASE_PAGES
                .iter()
                .chain(&DEVELOPMENT_PAGES)
                .copied()
                .collect(),
            Self::Development => DEVELOPMENT_PAGES.to_vec(),
        }
    }
}

/// Sets the version on each page in the scope and prints how many versions it set on each.
///
/// The version comes from `--version`, or else from the variable that a release sets. The pages
/// are read from the repository root, or from `XTASK_DOC_ROOT` when it is set.
///
/// # Errors
///
/// Returns an error when the arguments are invalid, no version is given, or a page can't be
/// read or written or shows no version to set.
pub fn run(args: impl IntoIterator<Item = OsString>) -> Result<(), Box<dyn Error>> {
    let (scope, version) = parse(args)?;
    let version = if let Some(version) = version {
        version
    } else {
        let variable = scope.variable();
        let value = env::var_os(variable)
            .ok_or_else(|| format!("{variable} is not set. Set it or pass --version. {USAGE}"))?;
        let version = value
            .into_string()
            .map_err(|value| format!("{variable} {} is not UTF-8.", value.display()))?;
        check(&version)?;
        version
    };
    let root =
        env::var_os("XTASK_DOC_ROOT").map_or_else(|| workspace_root().to_path_buf(), PathBuf::from);
    let mut stdout = io::stdout().lock();
    for page in scope.pages() {
        let path = root.join(page);
        let text = fs::read_to_string(&path)
            .map_err(|error| format!("could not read {}: {error}", path.display()))?;
        let (updated, count) = replace(&text, &version);
        if count == 0 {
            return Err(format!("{page} shows no version of Azure Double to set.").into());
        }
        if updated != text {
            fs::write(&path, updated)
                .map_err(|error| format!("could not write {}: {error}", path.display()))?;
        }
        let noun = if count == 1 { "version" } else { "versions" };
        writeln!(stdout, "{page}: set {count} {noun} to {version}.")?;
    }
    Ok(())
}

fn parse(args: impl IntoIterator<Item = OsString>) -> Result<(Scope, Option<String>), String> {
    let mut args = args.into_iter();
    let scope = match args.next().as_deref().and_then(|arg| arg.to_str()) {
        Some("release") => Scope::Release,
        Some("development") => Scope::Development,
        _ => return Err(USAGE.into()),
    };
    let mut version = None;
    while let Some(flag) = args.next() {
        let value = args.next().ok_or(USAGE)?;
        if flag == "--version" && version.is_none() {
            let value = value
                .into_string()
                .map_err(|value| format!("--version {} is not UTF-8. {USAGE}", value.display()))?;
            check(&value)?;
            version = Some(value);
        } else {
            return Err(USAGE.into());
        }
    }
    Ok((scope, version))
}

fn check(version: &str) -> Result<(), String> {
    if release::is_version(version) {
        Ok(())
    } else {
        Err(format!(
            "the version must be a version such as 1.2.3, not {version:?}."
        ))
    }
}

/// Replaces each version that follows one of [`PREFIXES`] in `text` with `version`, and returns
/// the new text and how many versions it replaced.
fn replace(text: &str, version: &str) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut count = 0;
    let mut rest = text;
    while !rest.is_empty() {
        let found = PREFIXES.iter().find_map(|prefix| {
            let after = rest.strip_prefix(prefix)?;
            let length = version_length(after)?;
            Some((prefix.len(), length))
        });
        if let Some((prefix, length)) = found {
            out.push_str(&rest[..prefix]);
            out.push_str(version);
            rest = &rest[prefix + length..];
            count += 1;
        } else {
            let mut chars = rest.chars();
            if let Some(next) = chars.next() {
                out.push(next);
            }
            rest = chars.as_str();
        }
    }
    (out, count)
}

/// The length of the version at the start of `text`, such as `0.1.0` in `0.1.0-x86_64` or
/// `0.1.0.` at the end of a sentence, or `None` when `text` doesn't start with a version.
fn version_length(text: &str) -> Option<usize> {
    let run = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let candidate = text[..run].trim_end_matches('.');
    release::is_version(candidate).then_some(candidate.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_each_kind_of_version() {
        let text = "\
sh azure-double-0.1.0-x86_64-unknown-linux-gnu-install.sh
Installed azure-double 0.1.0 in /home/dev/.local/bin/azure-double.
Installed package `azure-double v0.1.0 (C:\\double)`
{\"status\":\"ready\",\"version\":\"0.1.0\"}
https://github.com/Azure/double/releases/download/v0.1.0/SHA256SUMS
https://github.com/Azure/double/releases/tag/v0.1.0
";
        let (updated, count) = replace(text, "2.10.3");
        assert_eq!(count, 6);
        assert_eq!(
            updated,
            "\
sh azure-double-2.10.3-x86_64-unknown-linux-gnu-install.sh
Installed azure-double 2.10.3 in /home/dev/.local/bin/azure-double.
Installed package `azure-double v2.10.3 (C:\\double)`
{\"status\":\"ready\",\"version\":\"2.10.3\"}
https://github.com/Azure/double/releases/download/v2.10.3/SHA256SUMS
https://github.com/Azure/double/releases/tag/v2.10.3
"
        );
    }

    #[test]
    fn keeps_text_that_is_not_a_version_of_azure_double() {
        let text = "\
Compiling azure-double-state v0.1.0
azure-double start
azure-double 1.2 is not a full version.
Rust 1.100.1
";
        assert_eq!(replace(text, "0.2.0"), (text.to_owned(), 0));
    }

    #[test]
    fn keeps_the_period_that_ends_a_sentence() {
        assert_eq!(
            replace("This guide installs azure-double 0.1.0.", "0.1.1"),
            ("This guide installs azure-double 0.1.1.".to_owned(), 1)
        );
    }

    #[test]
    fn parses_the_scope_and_version() {
        let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(parse(args(&["release"])), Ok((Scope::Release, None)));
        assert_eq!(
            parse(args(&["development", "--version", "0.1.1"])),
            Ok((Scope::Development, Some("0.1.1".to_owned())))
        );
        assert_eq!(parse(args(&[])), Err(USAGE.to_owned()));
        assert_eq!(parse(args(&["publish"])), Err(USAGE.to_owned()));
        assert_eq!(
            parse(args(&["release", "--version"])),
            Err(USAGE.to_owned())
        );
        assert_eq!(
            parse(args(&["release", "--version", "v0.1.1"])),
            Err("the version must be a version such as 1.2.3, not \"v0.1.1\".".to_owned())
        );
        assert_eq!(
            parse(args(&[
                "release",
                "--version",
                "0.1.1",
                "--version",
                "0.1.2"
            ])),
            Err(USAGE.to_owned())
        );
    }

    #[test]
    fn release_sets_every_page_and_development_only_the_source_build() {
        assert_eq!(
            Scope::Release.pages(),
            ["README.md", "docs/cli.md", "docs/getting-started.md"]
        );
        assert_eq!(Scope::Development.pages(), ["docs/getting-started.md"]);
    }
}
