//! The version that `azure-double --version` and `/api/status` report for this build, as
//! docs/releases.md describes it. A build reads no Git, so without `AZURE_DOUBLE_VERSION` it is
//! the development version of no commit, unless the manifest's version has a pre-release or build
//! metadata.

/// The version this build of `azure-double` reports.
pub fn expected() -> String {
    let manifest = env!("CARGO_PKG_VERSION");
    match option_env!("AZURE_DOUBLE_VERSION") {
        Some(version) if !version.is_empty() => version.to_owned(),
        _ if manifest.contains(['-', '+']) => manifest.to_owned(),
        _ => format!("{manifest}-dev"),
    }
}
