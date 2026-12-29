//! Checks the feature flag declaration against the workspace version and the code that reads each
//! flag, as `cargo xtask flags`.
//!
//! The declaration is `FLAGS` in the `azure-double-flags` crate, which this task is built with.
//! The workspace version is the version of the `azure-double` package, unless a release gives
//! another one in `AZURE_DOUBLE_VERSION`. The check tokenizes every Rust source under `crates`,
//! except the declaration crate's, and finds each call to `is_on`. The lifetime rule it enforces is
//! the one `docs/design/feature-flags.md` describes.

use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::str::FromStr;

use azure_double_flags::{FLAGS, Flag, ReleaseVersion, TEST};
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::parse::Parser;
use toml::Table;

use crate::rust_files::rust_files;
use crate::{package, workspace_root};

/// The manifest that holds the workspace version, relative to the workspace root.
const PRODUCT: &str = "crates/azure-double/Cargo.toml";
/// The folder whose Rust sources the check reads, relative to the workspace root.
const SOURCES: &str = "crates";
/// The declaration crate, relative to the workspace root. It defines `is_on`, and its examples and
/// tests read fixture flags, so the check reads none of its files.
const DECLARATION: &str = "crates/azure-double-flags";
/// The method that reads a flag.
const READ: &str = "is_on";
/// How many minor versions a flag stays after it turns on by default.
const MINOR_VERSIONS_ON_BY_DEFAULT: u64 = 2;

/// A call to `is_on` in a source file.
#[derive(Debug, PartialEq, Eq)]
struct Read {
    /// The file and line, as `crates/<crate>/src/<file>.rs:<line>`.
    at: String,
    /// The flag the call names with a string literal, or `None` when it names none.
    name: Option<String>,
}

/// A way the declaration, the workspace version, and the code that reads flags disagree.
#[derive(Debug, PartialEq, Eq)]
enum Finding {
    PastRemoval {
        name: &'static str,
        remove_by: ReleaseVersion,
        version: ReleaseVersion,
    },
    Declaration {
        name: &'static str,
        problem: String,
    },
    Unread(&'static str),
    Undeclared {
        at: String,
        name: String,
    },
    NotLiteral(String),
    NotTokens(String),
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PastRemoval {
                name,
                remove_by,
                version,
            } => write!(
                f,
                "flag {name}: the workspace version {version} is at or past its remove-by version {remove_by}, so remove the flag and the code it guards"
            ),
            Self::Declaration { name, problem } => write!(f, "flag {name}: {problem}"),
            Self::Unread(name) => write!(
                f,
                "flag {name}: no code under {SOURCES} reads it, so remove it or read it where the functionality it guards runs"
            ),
            Self::Undeclared { at, name } => write!(
                f,
                "{at}: reads the flag {name}, which FLAGS in {DECLARATION} doesn't declare"
            ),
            Self::NotLiteral(at) => write!(
                f,
                "{at}: this call to {READ} doesn't name a flag with a single string literal, so the check can't tell which flag it reads"
            ),
            Self::NotTokens(at) => write!(
                f,
                "{at}: the check can't tokenize the file here, so it can't tell which flags the file reads"
            ),
        }
    }
}

/// Checks the declaration against the workspace at `root`, or at the workspace root when `None`,
/// and prints a summary. For the workspace root, a nonempty `AZURE_DOUBLE_VERSION` replaces the
/// manifest's version, so a release checks the version it gives the build. A release tag on the
/// checked-out commit changes nothing.
///
/// # Errors
///
/// Returns an error that lists every finding, or an error when a file can't be read or the
/// workspace version isn't `MAJOR.MINOR.PATCH`.
pub fn run(root: Option<&Path>) -> Result<(), Box<dyn Error>> {
    let version = if let Some(root) = root {
        let manifest = root.join(PRODUCT);
        let manifest = fs::read_to_string(&manifest)
            .map_err(|error| format!("can't read {}: {error}", manifest.display()))?;
        workspace_version(&manifest)?
    } else {
        release_of(&package::metadata()?.declared)?
    };
    let root = root.unwrap_or(workspace_root());
    let mut reads = Vec::new();
    let mut findings = Vec::new();
    read_flags(root, Path::new(SOURCES), &mut reads, &mut findings)?;

    findings.extend(check(FLAGS, version, &reads));
    if findings.is_empty() {
        writeln!(
            io::stdout(),
            "ok: workspace version {version}, declared flags: {}, flag reads: {}; no flag is at its remove-by version, and every read names a declared flag",
            FLAGS.len(),
            reads.len()
        )?;
        Ok(())
    } else {
        let lines: Vec<String> = findings.iter().map(ToString::to_string).collect();
        Err(lines.join("\n").into())
    }
}

/// Reads the workspace version from the `azure-double` manifest.
fn workspace_version(manifest: &str) -> Result<ReleaseVersion, String> {
    let text = manifest
        .parse::<Table>()
        .map_err(|error| format!("{PRODUCT} isn't valid TOML: {error}"))?
        .get("package")
        .and_then(|package| package.get("version"))
        .and_then(|version| version.as_str().map(str::to_owned))
        .ok_or_else(|| format!("{PRODUCT} has no package version"))?;
    release_of(&text)
}

/// The release that `text`, a version, belongs to. A pre-release or build suffix, such as `-rc.1`,
/// is dropped, so a pre-release counts as the release it precedes.
fn release_of(text: &str) -> Result<ReleaseVersion, String> {
    let release = text.split(['-', '+']).next().unwrap_or_default();
    let parts: Option<Vec<u64>> = release.split('.').map(|part| part.parse().ok()).collect();
    match parts.as_deref() {
        Some(&[major, minor, patch]) => Ok(ReleaseVersion::new(major, minor, patch)),
        _ => Err(format!(
            "the workspace version {text} isn't MAJOR.MINOR.PATCH"
        )),
    }
}

/// Adds the reads in every Rust source under `root/folder`, in path order, except the
/// declaration crate's, and a finding for each source the check can't tokenize.
fn read_flags(
    root: &Path,
    folder: &Path,
    reads: &mut Vec<Read>,
    findings: &mut Vec<Finding>,
) -> Result<(), Box<dyn Error>> {
    for file in rust_files(root, folder, &[Path::new(DECLARATION)])? {
        let path = root.join(&file);
        let source = fs::read_to_string(&path)
            .map_err(|error| format!("can't read {}: {error}", path.display()))?;
        match reads_in(&file, &source) {
            Ok(found) => reads.extend(found),
            Err(finding) => findings.push(finding),
        }
    }
    Ok(())
}

/// Returns every call to `is_on` in `source`, which `file` names, or a finding when `source` isn't
/// Rust tokens. The scan reads tokens, so a comment, a doc comment, or a string literal that
/// mentions `is_on` isn't a read. The definition of `is_on` isn't a read either.
fn reads_in(file: &str, source: &str) -> Result<Vec<Read>, Finding> {
    let tokens = TokenStream::from_str(source)
        .map_err(|error| Finding::NotTokens(format!("{file}:{}", error.span().start().line)))?;
    let mut reads = Vec::new();
    add_reads(file, tokens, &mut reads);
    Ok(reads)
}

/// Adds the reads in `tokens` and in every group nested in them, in source order.
fn add_reads(file: &str, tokens: TokenStream, reads: &mut Vec<Read>) {
    let mut tokens = tokens.into_iter().peekable();
    let mut after_fn = false;
    while let Some(token) = tokens.next() {
        if let TokenTree::Group(group) = &token {
            add_reads(file, group.stream(), reads);
        }
        if let TokenTree::Ident(ident) = &token
            && (*ident == READ || *ident == "r#is_on")
            && !after_fn
            && let Some(TokenTree::Group(arguments)) = tokens.peek()
            && arguments.delimiter() == Delimiter::Parenthesis
        {
            reads.push(Read {
                at: format!("{file}:{}", ident.span().start().line),
                name: literal_name(arguments.stream()),
            });
        }
        after_fn = matches!(&token, TokenTree::Ident(word) if *word == "fn");
    }
}

/// The decoded name from a single string literal, with an optional trailing comma.
pub(crate) fn literal_name(arguments: TokenStream) -> Option<String> {
    let parse = |input: syn::parse::ParseStream<'_>| {
        let literal: syn::LitStr = input.parse()?;
        let _: Option<syn::Token![,]> = input.parse()?;
        Ok(literal)
    };
    let literal = parse.parse2(arguments).ok()?;
    literal.suffix().is_empty().then(|| literal.value())
}

/// Checks `flags` against the workspace `version` and the `reads` in its code.
fn check(flags: &[Flag], version: ReleaseVersion, reads: &[Read]) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut names = BTreeSet::new();
    for flag in flags {
        let problems = [
            (!names.insert(flag.name)).then(|| "is declared more than once".to_owned()),
            (!valid_name(flag.name)).then(|| {
                "has a name other than lowercase ASCII letters, digits, and hyphens starting with a letter".to_owned()
            }),
            flag.description
                .trim()
                .is_empty()
                .then(|| "has no description".to_owned()),
            (flag.added > version).then(|| {
                format!(
                    "was added at {}, after the workspace version {version}",
                    flag.added
                )
            }),
        ];
        let on_by_default = flag
            .on_by_default
            .map(|on| default_problems(flag, on, version));
        findings.extend(
            problems
                .into_iter()
                .flatten()
                .chain(on_by_default.into_iter().flatten())
                .map(|problem| Finding::Declaration {
                    name: flag.name,
                    problem,
                }),
        );
        if version >= flag.remove_by {
            findings.push(Finding::PastRemoval {
                name: flag.name,
                remove_by: flag.remove_by,
                version,
            });
        }
        if flag.name != TEST
            && !reads
                .iter()
                .any(|read| read.name.as_deref() == Some(flag.name))
        {
            findings.push(Finding::Unread(flag.name));
        }
    }
    for read in reads {
        match &read.name {
            None => findings.push(Finding::NotLiteral(read.at.clone())),
            Some(name) if !flags.iter().any(|flag| flag.name == name) => {
                findings.push(Finding::Undeclared {
                    at: read.at.clone(),
                    name: name.clone(),
                });
            }
            Some(_) => {}
        }
    }
    findings
}

/// The problems with a flag that turned on by default at `on`.
fn default_problems(flag: &Flag, on: ReleaseVersion, version: ReleaseVersion) -> Vec<String> {
    let latest = ReleaseVersion::new(
        on.major,
        on.minor.saturating_add(MINOR_VERSIONS_ON_BY_DEFAULT),
        0,
    );
    [
        (on < flag.added).then(|| {
            format!(
                "turned on by default at {on}, before it was added at {}",
                flag.added
            )
        }),
        (on > version).then(|| {
            format!("turned on by default at {on}, after the workspace version {version}")
        }),
        (flag.remove_by > latest).then(|| {
            format!(
                "has the remove-by version {}, but a flag that turned on by default at {on} is removed by {latest}",
                flag.remove_by
            )
        }),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn valid_name(name: &str) -> bool {
    name.starts_with(|character: char| character.is_ascii_lowercase())
        && name.chars().all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn flag(
        name: &'static str,
        added: ReleaseVersion,
        on_by_default: Option<ReleaseVersion>,
        remove_by: ReleaseVersion,
    ) -> Flag {
        Flag {
            name,
            description: "A fixture flag.",
            added,
            on_by_default,
            remove_by,
        }
    }

    const V0_3_0: ReleaseVersion = ReleaseVersion::new(0, 3, 0);
    const V0_4_0: ReleaseVersion = ReleaseVersion::new(0, 4, 0);
    const V0_5_0: ReleaseVersion = ReleaseVersion::new(0, 5, 0);
    const V0_6_0: ReleaseVersion = ReleaseVersion::new(0, 6, 0);

    fn read(name: &str) -> Read {
        Read {
            at: "crates/demo/src/lib.rs:7".to_owned(),
            name: Some(name.to_owned()),
        }
    }

    #[test]
    fn a_flag_before_its_remove_by_version_passes() {
        let flags = [flag("preview", V0_3_0, Some(V0_4_0), V0_6_0)];

        assert_eq!(
            check(&flags, ReleaseVersion::new(0, 5, 9), &[read("preview")]),
            Vec::<Finding>::new()
        );
    }

    #[test]
    fn empty_and_whitespace_only_descriptions_are_the_only_finding() {
        for description in ["", " \t\n"] {
            let flags = [Flag {
                description,
                ..flag("preview", V0_3_0, None, V0_6_0)
            }];
            let findings = check(&flags, V0_3_0, &[read("preview")]);

            assert_eq!(
                findings.iter().map(ToString::to_string).collect::<Vec<_>>(),
                ["flag preview: has no description"],
                "{description:?}"
            );
        }
    }

    #[test]
    fn a_flag_at_or_past_its_remove_by_version_fails() {
        let flags = [flag("preview", V0_3_0, Some(V0_4_0), V0_6_0)];

        for (text, version) in [
            ("0.6.0", V0_6_0),
            ("0.6.0-rc.1", V0_6_0),
            ("0.6.1", ReleaseVersion::new(0, 6, 1)),
            ("1.0.0", ReleaseVersion::new(1, 0, 0)),
        ] {
            let manifest = format!("[package]\nversion = \"{text}\"\n");
            let workspace = workspace_version(&manifest).expect("the fixture version is valid");

            assert_eq!(
                check(&flags, workspace, &[read("preview")]),
                [Finding::PastRemoval {
                    name: "preview",
                    remove_by: V0_6_0,
                    version,
                }],
                "{text}"
            );
        }
    }

    #[test]
    fn a_flag_on_by_default_is_removed_within_two_minor_versions() {
        let late = [flag("preview", V0_3_0, Some(V0_3_0), V0_6_0)];
        let patch = [flag(
            "preview",
            V0_3_0,
            Some(ReleaseVersion::new(0, 3, 2)),
            V0_5_0,
        )];

        assert_eq!(
            check(&late, V0_3_0, &[read("preview")]),
            [Finding::Declaration {
                name: "preview",
                problem: "has the remove-by version 0.6.0, but a flag that turned on by default at 0.3.0 is removed by 0.5.0".to_owned(),
            }]
        );
        assert_eq!(
            check(&patch, ReleaseVersion::new(0, 3, 2), &[read("preview")]),
            Vec::<Finding>::new()
        );
    }

    #[test]
    fn declared_versions_are_not_after_the_workspace_version() {
        let early = [flag("preview", V0_4_0, Some(V0_3_0), V0_5_0)];
        let future = [flag("preview", V0_4_0, Some(V0_5_0), V0_6_0)];

        let problems = |findings: Vec<Finding>| -> Vec<String> {
            findings.iter().map(ToString::to_string).collect()
        };
        assert_eq!(
            problems(check(&early, V0_4_0, &[read("preview")])),
            ["flag preview: turned on by default at 0.3.0, before it was added at 0.4.0"]
        );
        assert_eq!(
            problems(check(&future, V0_3_0, &[read("preview")])),
            [
                "flag preview: was added at 0.4.0, after the workspace version 0.3.0",
                "flag preview: turned on by default at 0.5.0, after the workspace version 0.3.0",
            ]
        );
    }

    #[test]
    fn a_declared_flag_that_no_code_reads_fails_unless_it_is_the_test_flag() {
        let flags = [
            flag("preview", V0_3_0, None, V0_6_0),
            flag(TEST, V0_3_0, None, V0_6_0),
        ];

        assert_eq!(check(&flags, V0_3_0, &[]), [Finding::Unread("preview")]);
    }

    #[test]
    fn names_are_unique_and_lowercase_with_hyphens() {
        let flags = [
            flag("preview", V0_3_0, None, V0_6_0),
            flag("preview", V0_3_0, None, V0_6_0),
            flag("Preview_2", V0_3_0, None, V0_6_0),
        ];
        let reads = [read("preview"), read("Preview_2")];

        let findings = check(&flags, V0_3_0, &reads);

        assert_eq!(
            findings,
            [
                Finding::Declaration {
                    name: "preview",
                    problem: "is declared more than once".to_owned(),
                },
                Finding::Declaration {
                    name: "Preview_2",
                    problem: "has a name other than lowercase ASCII letters, digits, and hyphens starting with a letter".to_owned(),
                },
            ]
        );
    }

    /// The reads in a fixture `source` at `crates/demo/src/lib.rs`.
    fn reads(source: &str) -> Vec<Read> {
        reads_in("crates/demo/src/lib.rs", source).expect("the fixture is Rust tokens")
    }

    #[test]
    fn equivalent_plain_escaped_and_raw_arguments_name_the_same_flag() {
        let flags = [flag("preview", V0_3_0, None, V0_6_0)];
        let reads = reads(
            r##"fn guarded(flags: &Flags) -> bool {
    flags.is_on("preview") && flags.is_on("\x70re\u{76}iew") && flags.is_on(r#"preview"#,)
}"##,
        );

        assert_eq!(reads.len(), 3);
        assert_eq!(check(&flags, V0_3_0, &reads), Vec::<Finding>::new());
    }

    #[test]
    fn an_empty_declaration_passes_when_no_code_reads_a_flag() {
        assert_eq!(
            check(&[], V0_6_0, &reads("fn main() {}")),
            Vec::<Finding>::new()
        );
    }

    #[test]
    fn reads_name_their_flag_with_a_string_literal() {
        let source = "\
pub fn is_on(&self, name: &str) -> bool { todo }
fn guarded(flags: &Flags) -> bool {
    flags.is_on(\"preview\") && flags.is_on(
        \"other\"
    ) && this_is_on(1) && flags.is_on(NAME)
}
";

        assert_eq!(
            reads(source),
            [
                Read {
                    at: "crates/demo/src/lib.rs:3".to_owned(),
                    name: Some("preview".to_owned()),
                },
                Read {
                    at: "crates/demo/src/lib.rs:3".to_owned(),
                    name: Some("other".to_owned()),
                },
                Read {
                    at: "crates/demo/src/lib.rs:5".to_owned(),
                    name: None,
                },
            ]
        );
    }

    #[test]
    fn reads_inside_nested_groups_count_and_may_end_with_a_comma() {
        let source = "\
fn guarded(flags: &Flags) -> Vec<bool> {
    if flags.is_on(\"outer\") {
        return vec![flags.is_on(
            \"inner\",
        )];
    }
    Vec::new()
}
";

        assert_eq!(
            reads(source),
            [
                Read {
                    at: "crates/demo/src/lib.rs:2".to_owned(),
                    name: Some("outer".to_owned()),
                },
                Read {
                    at: "crates/demo/src/lib.rs:3".to_owned(),
                    name: Some("inner".to_owned()),
                },
            ]
        );
    }

    #[test]
    fn comments_and_string_literals_are_not_reads() {
        let sources = [
            r#"// x.is_on("f")"#,
            "/// x.is_on(name)\nfn documented() {}",
            r#"const TEXT: &str = "x.is_on(\"f\")";"#,
            r##"const RAW: &str = r#"x.is_on("f")"#;"##,
            "/* x.is_on(\"f\")\n   x.is_on(name) */",
        ];

        let read: Vec<(&str, Vec<Read>)> = sources
            .into_iter()
            .map(|source| (source, reads(source)))
            .filter(|(_, reads)| !reads.is_empty())
            .collect();

        assert!(read.is_empty(), "{read:#?}");
    }

    #[test]
    fn a_source_the_check_cant_tokenize_is_a_finding_with_its_path() {
        let source = "fn broken() {\n    let text = \"unterminated;\n}\n";

        assert_eq!(
            reads_in("crates/demo/src/lib.rs", source),
            Err(Finding::NotTokens("crates/demo/src/lib.rs:2".to_owned()))
        );
    }

    #[test]
    fn a_read_of_an_undeclared_flag_or_without_a_literal_fails() {
        let reads = [
            read("no-such-flag"),
            Read {
                at: "crates/demo/src/lib.rs:9".to_owned(),
                name: None,
            },
        ];

        assert_eq!(
            check(&[], V0_3_0, &reads),
            [
                Finding::Undeclared {
                    at: "crates/demo/src/lib.rs:7".to_owned(),
                    name: "no-such-flag".to_owned(),
                },
                Finding::NotLiteral("crates/demo/src/lib.rs:9".to_owned()),
            ]
        );
    }

    #[test]
    fn the_workspace_version_drops_a_prerelease_or_build_suffix() {
        let manifest = |version: &str| {
            format!("[package]\nname = \"azure-double\"\nversion = \"{version}\"\n")
        };

        assert_eq!(
            workspace_version(&manifest("0.10.2")),
            Ok(ReleaseVersion::new(0, 10, 2))
        );
        assert_eq!(
            workspace_version(&manifest("1.0.0-rc.1")),
            Ok(ReleaseVersion::new(1, 0, 0))
        );
        assert_eq!(
            workspace_version(&manifest("1.0.0+build.5")),
            Ok(ReleaseVersion::new(1, 0, 0))
        );
        assert_eq!(
            workspace_version(&manifest("1.0")),
            Err("the workspace version 1.0 isn't MAJOR.MINOR.PATCH".to_owned())
        );
    }
}
