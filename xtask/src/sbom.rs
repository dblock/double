//! Writes the part of a release's software bill of materials that the release tool can't find: the
//! Rust standard library and the musl C library, which the static executables link. It's a
//! `CycloneDX` file that `rcr.toml` includes in the bill of materials that the tool generates.

use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::{toolchain_channel, workspace_root};

const USAGE: &str = "Usage: cargo xtask sbom --output <file>";

/// Pins the Rust toolchain, whose standard library the executables link.
const TOOLCHAIN: &str = "rust-toolchain.toml";

/// Pins the musl version, which must match the copy that the Rust target links.
const PREPARE: &str = "xtask/ci/prepare.sh";

/// Writes the file of the libraries that the release build of this checkout links to `--output`.
///
/// # Errors
///
/// Returns an error when the arguments are invalid, a pinned version can't be read, or the file
/// can't be written.
pub fn run(args: impl IntoIterator<Item = OsString>) -> Result<(), Box<dyn Error>> {
    let args: Vec<OsString> = args.into_iter().collect();
    let output = match args.as_slice() {
        [flag, file] if flag == "--output" => PathBuf::from(file),
        _ => return Err(USAGE.into()),
    };
    let root = workspace_root();
    let read = |file: &str| {
        fs::read_to_string(root.join(file))
            .map_err(|error| format!("could not read {file}: {error}"))
    };
    let document = document(
        &toolchain_channel(&read(TOOLCHAIN)?)?,
        &musl_version(&read(PREPARE)?)?,
    );

    if let Some(directory) = output.parent() {
        fs::create_dir_all(directory)?;
    }
    fs::write(
        &output,
        format!("{}\n", serde_json::to_string_pretty(&document)?),
    )
    .map_err(|error| format!("could not write {}: {error}", output.display()))?;
    writeln!(io::stdout(), "Wrote {}.", output.display())?;
    Ok(())
}

/// The musl version that `prepare`, the text of the setup script, assigns.
fn musl_version(prepare: &str) -> Result<String, Box<dyn Error>> {
    crate::dev_container::script_variable(prepare, "MUSL_VERSION")?
        .ok_or_else(|| format!("{PREPARE} assigns no MUSL_VERSION").into())
}

/// The `CycloneDX` document that lists the two libraries.
fn document(rust: &str, musl: &str) -> Value {
    let library = |name: &str, version: &str, license: &str| {
        json!({
            "type": "library",
            "bom-ref": format!("pkg:generic/{name}@{version}"),
            "name": name,
            "version": version,
            "purl": format!("pkg:generic/{name}@{version}"),
            "licenses": [{ "expression": license }],
        })
    };
    json!({
        "bomFormat": "CycloneDX",
        "specVersion": "1.6",
        "components": [
            library("rust-std", rust, "MIT OR Apache-2.0"),
            library("musl", musl, "MIT"),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::musl_version;
    use crate::toolchain_channel;

    #[test]
    fn requires_the_pinned_versions_of_linked_libraries() {
        toolchain_channel("[toolchain]\n").expect_err("no channel");
        musl_version("MUSL_SHA256=abc\n").expect_err("no version");
    }
}
