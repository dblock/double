//! The documentation prints versions of Azure Double, such as the `0.1.0-dev` of a source build.
//! `rcr.toml` lists them, and the portal's npm package, as `version-references`, so a release keeps
//! them at the manifest's version.
//! These tests read the real configuration and documents, so a version that falls behind, or one
//! that no reference covers, fails before a release does.

use std::collections::BTreeMap;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use regex::Regex;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask is in the workspace root")
        .to_path_buf()
}

/// The manifest's version, which the references follow.
fn manifest_version() -> String {
    let manifest =
        fs::read_to_string(root().join("crates/azure-double/Cargo.toml")).expect("manifest");
    let manifest: toml::Table = manifest.parse().expect("manifest is TOML");
    manifest["package"]["version"]
        .as_str()
        .expect("the manifest has its own version")
        .to_string()
}

/// Each `[[version-references]]` entry of `rcr.toml`: its file, and its pattern compiled the way
/// rust-crate-release does, with `^` and `$` at line boundaries.
fn references() -> Vec<(String, Regex)> {
    let config = fs::read_to_string(root().join("rcr.toml")).expect("rcr.toml");
    let config: toml::Table = config.parse().expect("rcr.toml is TOML");
    config["version-references"]
        .as_array()
        .expect("rcr.toml lists version-references")
        .iter()
        .map(|entry| {
            let file = entry["file"].as_str().expect("a file").to_string();
            let pattern = entry["pattern"].as_str().expect("a pattern");
            let pattern = Regex::new(&format!("(?m){pattern}")).expect("a valid pattern");
            assert_eq!(pattern.captures_len(), 2, "{file}: one capture group");
            (file, pattern)
        })
        .collect()
}

#[test]
fn every_reference_matches_and_holds_the_manifests_version() {
    let version = manifest_version();
    let references = references();
    assert!(!references.is_empty());
    for (file, pattern) in references {
        let text = fs::read_to_string(root().join(&file)).unwrap_or_else(|_| panic!("{file}"));
        let mut found = 0;
        for captures in pattern.captures_iter(&text) {
            found += 1;
            assert_eq!(
                &captures[1], version,
                "{file}: `{}` is not the manifest's version",
                &captures[0]
            );
        }
        assert!(found > 0, "{file}: `{pattern}` matches nothing");
    }
}

/// Every place that the documentation prints a version of Azure Double: a development build, or
/// a file or a command output that names the release. A `-next.<n>` build in an example names the
/// build of a version that the text states, so it isn't one, and the first pattern covers a `-dev`
/// that follows a file name.
fn printed_versions() -> Vec<Regex> {
    vec![
        Regex::new(r"\d+\.\d+\.\d+(?:-next\.\d+)?-dev").expect("pattern"),
        Regex::new(r"azure-double[ -]v?(\d+\.\d+\.\d+)(-next\.|-dev)?").expect("pattern"),
    ]
}

/// Documents whose examples use a version of their own.
const OWN_VERSIONS: [&str; 1] = [
    // Its example of a workspace version at 1.0.0 is a different version on purpose.
    "docs/design/feature-flags.md",
];

fn documents(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).expect("directory") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            documents(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "md") {
            found.push(path);
        }
    }
}

#[test]
fn every_version_the_documentation_prints_is_covered_by_a_reference() {
    let root = root();
    let mut covered: BTreeMap<String, Vec<Range<usize>>> = BTreeMap::new();
    for (file, pattern) in references() {
        let text = fs::read_to_string(root.join(&file)).expect("file");
        covered
            .entry(file)
            .or_default()
            .extend(pattern.find_iter(&text).map(|found| found.range()));
    }
    let mut paths = vec![root.join("README.md")];
    documents(&root.join("docs"), &mut paths);
    let mut uncovered = Vec::new();
    for path in paths {
        let file = path
            .strip_prefix(&root)
            .expect("inside")
            .to_string_lossy()
            .replace('\\', "/");
        if OWN_VERSIONS.contains(&file.as_str()) {
            continue;
        }
        let text = fs::read_to_string(&path).expect("document");
        let ranges = covered.get(&file).map(Vec::as_slice).unwrap_or_default();
        for pattern in printed_versions() {
            for captures in pattern.captures_iter(&text) {
                if captures.get(2).is_some() {
                    continue;
                }
                let found = captures.get(0).expect("the match").range();
                if !ranges
                    .iter()
                    .any(|range| range.start <= found.start && found.end <= range.end)
                {
                    let line = text[..found.start].matches('\n').count() + 1;
                    uncovered.push(format!("{file}:{line}: {}", &text[found]));
                }
            }
        }
    }
    assert!(
        uncovered.is_empty(),
        "add a [[version-references]] entry to rcr.toml for each of these, or word them without a version:\n{}",
        uncovered.join("\n")
    );
}

/// The npm manifests and lockfiles of the repository, without tests, installed, or built files.
fn npm_files(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).expect("directory") {
        let path = entry.expect("entry").path();
        let name = path.file_name().expect("a name").to_string_lossy();
        if path.is_dir() {
            if !name.starts_with('.')
                && !["tests", "node_modules", "target"].contains(&name.as_ref())
            {
                npm_files(&path, found);
            }
        } else if name == "package.json" || name == "package-lock.json" {
            found.push(path);
        }
    }
}

/// An npm package with a version of its own follows the release, so a new one can't fall behind.
/// A package under a `tests` directory isn't released, so its version is its own.
#[test]
fn every_npm_package_with_a_version_is_covered_by_a_reference() {
    let root = root();
    let referenced: Vec<String> = references().into_iter().map(|(file, _)| file).collect();
    let mut paths = Vec::new();
    npm_files(&root, &mut paths);
    assert!(
        paths
            .iter()
            .any(|path| path.ends_with("portal/package.json")),
        "the search finds the portal's package"
    );
    let mut uncovered = Vec::new();
    for path in paths {
        let file = path
            .strip_prefix(&root)
            .expect("inside")
            .to_string_lossy()
            .replace('\\', "/");
        let text = fs::read_to_string(&path).expect("npm file");
        let package: serde_json::Value = serde_json::from_str(&text).expect("JSON");
        if package.get("version").is_some() && !referenced.contains(&file) {
            uncovered.push(file);
        }
    }
    assert!(
        uncovered.is_empty(),
        "add a [[version-references]] entry to rcr.toml for each of these, or remove its version:\n{}",
        uncovered.join("\n")
    );
}
