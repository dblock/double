//! What a release of Azure Double ships. Every task that builds or describes a
//! release reads these lists, so the release archives and their third-party
//! notices cover the same executables and targets.

/// The packages whose executables a release ships.
pub const PACKAGES: [&str; 1] = ["azure-double"];

/// The targets that `cargo xtask package` builds executables for and the notices cover. The
/// first one also gets the installer. [`INCLUDED`] names the archives a release takes.
pub const TARGETS: [&str; 3] = [
    "x86_64-unknown-linux-gnu",
    "aarch64-apple-darwin",
    "x86_64-pc-windows-msvc",
];

/// The targets whose archives `cargo xtask package --include` adds to the Linux build. The
/// release workflow builds each on a runner of its target.
pub const INCLUDED: [&str; 2] = ["aarch64-apple-darwin", "x86_64-pc-windows-msvc"];

/// Whether `text` is a release version: three numbers separated by dots, such as `1.2.3`, each
/// without a leading zero unless it is `0`.
pub fn is_version(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    parts.len() == 3
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.bytes().all(|byte| byte.is_ascii_digit())
                && (part.len() == 1 || !part.starts_with('0'))
        })
}

#[cfg(test)]
mod tests {
    use super::is_version;

    #[test]
    fn accepts_only_three_numbers() {
        for version in ["0.1.0", "1.2.3", "10.20.30"] {
            assert!(is_version(version), "{version} is a version");
        }
        for text in [
            "",
            "1.2",
            "1.2.3.4",
            "v1.2.3",
            "1.2.x",
            "01.2.3",
            "1.2.3-rc.1",
            "1..3",
        ] {
            assert!(!is_version(text), "{text:?} is not a version");
        }
    }
}
