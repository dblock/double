//! What a release of Azure Double ships. Every task that builds or describes a
//! release reads these lists, so the release archives and their third-party
//! notices cover the same executables and targets.

/// The packages whose executables a release ships.
pub const PACKAGES: [&str; 1] = ["azure-double"];

/// The Linux target whose executable links musl statically, so it needs no C library on the
/// machine that runs it.
pub const STATIC_TARGET: &str = "x86_64-unknown-linux-musl";

/// The Linux target that `cargo xtask package` builds by default. Its executable links the build
/// machine's GNU C library, so it needs no musl tools to build and runs where it was built.
pub const LOCAL_TARGET: &str = "x86_64-unknown-linux-gnu";

/// The macOS target, whose archive a macOS machine builds.
pub const MACOS_TARGET: &str = "aarch64-apple-darwin";

/// The targets a release builds the executables for. The first one also gets the installer.
pub const TARGETS: [&str; 2] = [STATIC_TARGET, MACOS_TARGET];

/// Every target that `cargo xtask package` builds. The notices cover the crates that any of them
/// links, so they hold for every build of the task.
pub const BUILD_TARGETS: [&str; 3] = [LOCAL_TARGET, STATIC_TARGET, MACOS_TARGET];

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
