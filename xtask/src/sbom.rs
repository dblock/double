//! Writes the software bill of materials of a release: an SPDX 2.3 JSON document that lists the
//! third-party code a release ships. It lists the crates that the static executables link, the
//! portal's npm packages, the Rust standard library, and the musl C library.

use std::collections::BTreeSet;
use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use crate::notices::{Crate, read_crates};
use crate::{package, release, succeeded, toolchain_channel, workspace_root};

const USAGE: &str = "Usage: cargo xtask sbom --output <file>";

/// The portal's lockfile. Its packages that aren't development dependencies ship in the portal.
const LOCKFILE: &str = "portal/package-lock.json";

/// Pins the Rust toolchain, whose standard library the executables link.
const TOOLCHAIN: &str = "rust-toolchain.toml";

/// Builds the musl that the static executables link, and pins its version.
const PREPARE: &str = "xtask/ci/prepare.sh";

/// A third-party package that a release ships.
#[derive(Debug, PartialEq, Eq)]
struct Component {
    name: String,
    version: Option<String>,
    license: Option<String>,
    purl: Option<String>,
}

/// Writes the SBOM of the release build of this checkout to `--output`.
///
/// # Errors
///
/// Returns an error when the arguments are invalid, the locked dependencies can't be fetched or
/// read, Git can't report the commit, or the file can't be written.
pub fn run(args: impl IntoIterator<Item = OsString>) -> Result<(), Box<dyn Error>> {
    let args: Vec<OsString> = args.into_iter().collect();
    let output = match args.as_slice() {
        [flag, file] if flag == "--output" => PathBuf::from(file),
        _ => return Err(USAGE.into()),
    };
    let root = workspace_root();
    let manifest = root.join("Cargo.toml");
    let read = |file: &str| {
        fs::read_to_string(root.join(file))
            .map_err(|error| format!("could not read {file}: {error}"))
    };
    let lockfile = read(LOCKFILE)?;
    let mut components = crate_components(&read_crates(&manifest)?);
    components.extend(npm_components(&lockfile)?);
    components.push(linked(
        "rust-std",
        toolchain_channel(&read(TOOLCHAIN)?)?,
        "MIT OR Apache-2.0",
    ));
    components.push(linked("musl", musl_version(&read(PREPARE)?)?, "MIT"));

    let version = package::metadata()?.version;
    let commit = git(root, &["rev-parse", "HEAD"])?;
    let created = git(
        root,
        &[
            "log",
            "-1",
            "--date=format-local:%Y-%m-%dT%H:%M:%SZ",
            "--format=%cd",
        ],
    )?;
    let document = document(&version, &commit, &created, &components);

    if let Some(directory) = output.parent() {
        fs::create_dir_all(directory)?;
    }
    fs::write(
        &output,
        format!("{}\n", serde_json::to_string_pretty(&document)?),
    )
    .map_err(|error| format!("could not write {}: {error}", output.display()))?;
    writeln!(
        io::stdout(),
        "Wrote {}: {} packages listed.",
        output.display(),
        components.len()
    )?;
    Ok(())
}

/// The trimmed standard output of `git` with `args` in `root`, with times in UTC.
fn git(root: &Path, args: &[&str]) -> Result<String, Box<dyn Error>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("TZ", "UTC")
        .output()
        .map_err(|error| format!("could not start git: {error}"))?;
    Ok(succeeded(output, "git")?.trim_end().to_owned())
}

/// A library that every static executable links and no lockfile lists.
fn linked(name: &str, version: String, license: &str) -> Component {
    Component {
        name: name.to_owned(),
        purl: Some(format!("pkg:generic/{name}@{version}")),
        version: Some(version),
        license: Some(license.to_owned()),
    }
}

/// The musl version that `prepare`, the text of the setup script, assigns.
fn musl_version(prepare: &str) -> Result<String, Box<dyn Error>> {
    prepare
        .lines()
        .find_map(|line| line.strip_prefix("MUSL_VERSION="))
        .map(str::to_owned)
        .ok_or_else(|| format!("{PREPARE} assigns no MUSL_VERSION").into())
}

fn crate_components(crates: &[Crate]) -> Vec<Component> {
    crates
        .iter()
        .map(|krate| Component {
            name: krate.name.clone(),
            version: Some(krate.version.clone()),
            // Older crates separate alternative licenses with a slash, which SPDX doesn't allow.
            license: krate
                .license
                .as_ref()
                .map(|license| license.replace('/', " OR ")),
            purl: Some(format!("pkg:cargo/{}@{}", krate.name, krate.version)),
        })
        .collect()
}

/// The packages of an npm `lockfile` that aren't development dependencies, each listed once.
fn npm_components(lockfile: &str) -> Result<Vec<Component>, Box<dyn Error>> {
    let lockfile: Value = serde_json::from_str(lockfile)
        .map_err(|error| format!("{LOCKFILE} isn't JSON: {error}"))?;
    let packages = lockfile["packages"]
        .as_object()
        .ok_or_else(|| format!("{LOCKFILE} has no packages"))?;
    let mut seen = BTreeSet::new();
    let mut components = Vec::new();
    for (path, package) in packages {
        // The entry with an empty path is the portal itself.
        let Some((_, name)) = path.rsplit_once("node_modules/") else {
            continue;
        };
        if package["dev"].as_bool() == Some(true) {
            continue;
        }
        let version = package["version"]
            .as_str()
            .ok_or_else(|| format!("{LOCKFILE} gives {name} no version"))?;
        if seen.insert((name.to_owned(), version.to_owned())) {
            components.push(Component {
                name: name.to_owned(),
                version: Some(version.to_owned()),
                license: package["license"].as_str().map(str::to_owned),
                purl: Some(format!("pkg:npm/{}@{version}", name.replace('@', "%40"))),
            });
        }
    }
    Ok(components)
}

/// The SPDX document of the build of `commit` whose version is `version`.
fn document(version: &str, commit: &str, created: &str, components: &[Component]) -> Value {
    let root = "SPDXRef-azure-double";
    let mut packages = vec![json!({
        "SPDXID": root,
        "name": release::PACKAGES[0],
        "versionInfo": version,
        "downloadLocation": "https://github.com/Azure/double",
        "filesAnalyzed": false,
        "licenseConcluded": "NOASSERTION",
        "licenseDeclared": "MIT",
    })];
    let mut relationships = vec![json!({
        "spdxElementId": "SPDXRef-DOCUMENT",
        "relationshipType": "DESCRIBES",
        "relatedSpdxElement": root,
    })];
    for (index, component) in components.iter().enumerate() {
        let id = format!("SPDXRef-package-{index}");
        let mut package = json!({
            "SPDXID": id,
            "name": component.name,
            "downloadLocation": "NOASSERTION",
            "filesAnalyzed": false,
            "licenseConcluded": "NOASSERTION",
            "licenseDeclared": component.license.as_deref().unwrap_or("NOASSERTION"),
        });
        if let Some(version) = &component.version {
            package["versionInfo"] = json!(version);
        }
        if let Some(purl) = &component.purl {
            package["externalRefs"] = json!([{
                "referenceCategory": "PACKAGE-MANAGER",
                "referenceType": "purl",
                "referenceLocator": purl,
            }]);
        }
        packages.push(package);
        relationships.push(json!({
            "spdxElementId": root,
            "relationshipType": "DEPENDS_ON",
            "relatedSpdxElement": id,
        }));
    }
    json!({
        "spdxVersion": "SPDX-2.3",
        "dataLicense": "CC0-1.0",
        "SPDXID": "SPDXRef-DOCUMENT",
        "name": format!("azure-double-{version}"),
        "documentNamespace": format!("https://github.com/Azure/double/sbom/{version}/{commit}"),
        "creationInfo": { "created": created, "creators": ["Tool: cargo-xtask-sbom"] },
        "packages": packages,
        "relationships": relationships,
    })
}

#[cfg(test)]
mod tests {
    use super::{Component, Crate, crate_components, document, musl_version, npm_components};
    use crate::toolchain_channel;

    #[test]
    fn writes_alternative_licenses_as_spdx() {
        let components = crate_components(&[Crate {
            name: "old".to_owned(),
            version: "1.0.0".to_owned(),
            license: Some("MIT/Apache-2.0".to_owned()),
            license_file: None,
            repository: None,
            directory: "old".into(),
        }]);
        assert_eq!(components[0].license.as_deref(), Some("MIT OR Apache-2.0"));
        assert_eq!(components[0].purl.as_deref(), Some("pkg:cargo/old@1.0.0"));
    }

    #[test]
    fn requires_the_pinned_versions_of_linked_libraries() {
        toolchain_channel("[toolchain]\n").expect_err("no channel");
        musl_version("MUSL_SHA256=abc\n").expect_err("no version");
    }

    #[test]
    fn lists_shipped_npm_packages_once() {
        let lockfile = r#"{"packages": {
            "": {"name": "portal"},
            "node_modules/@example/ui": {"version": "1.0.0", "license": "MIT"},
            "node_modules/other/node_modules/@example/ui": {"version": "1.0.0", "license": "MIT"},
            "node_modules/bundler": {"version": "2.0.0", "dev": true}
        }}"#;
        let components = npm_components(lockfile).expect("the lockfile parses");
        assert_eq!(
            components,
            [Component {
                name: "@example/ui".to_owned(),
                version: Some("1.0.0".to_owned()),
                license: Some("MIT".to_owned()),
                purl: Some("pkg:npm/%40example/ui@1.0.0".to_owned()),
            }]
        );
    }

    #[test]
    fn rejects_a_lockfile_it_cannot_read() {
        for (lockfile, expected) in [
            ("not JSON", "isn't JSON"),
            ("{}", "has no packages"),
            (
                r#"{"packages": {"node_modules/a": {}}}"#,
                "gives a no version",
            ),
        ] {
            let error = npm_components(lockfile).expect_err(lockfile).to_string();
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn describes_the_build_and_what_it_ships() {
        let components = [Component {
            name: "musl".to_owned(),
            version: None,
            license: None,
            purl: None,
        }];
        let document = document("1.2.3", "abc", "2026-01-02T03:04:05Z", &components);
        assert_eq!(document["spdxVersion"], "SPDX-2.3");
        assert_eq!(document["packages"][0]["versionInfo"], "1.2.3");
        assert_eq!(document["packages"][1]["licenseDeclared"], "NOASSERTION");
        assert!(document["packages"][1].get("versionInfo").is_none());
        assert!(document["packages"][1].get("externalRefs").is_none());
        assert_eq!(
            document["relationships"][1]["relationshipType"],
            "DEPENDS_ON"
        );
    }
}
