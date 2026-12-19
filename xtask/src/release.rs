//! What a release of Azure Double ships. Every task that builds or describes a
//! release reads these lists, so the release archives and their third-party
//! notices cover the same executables and targets.

/// The packages whose executables a release ships.
pub const PACKAGES: [&str; 1] = ["azure-double"];

/// The Linux x86-64 target whose executable links musl statically, so it needs no C library on
/// the machine that runs it. Its build writes the release's `SHA256SUMS`, and adds the files of
/// the other release targets.
pub const STATIC_TARGET: &str = "x86_64-unknown-linux-musl";

/// The Linux arm64 target, whose executable also links musl statically. An arm64 Linux machine
/// builds it.
pub const STATIC_ARM64_TARGET: &str = "aarch64-unknown-linux-musl";

/// The static Linux targets, whose builds each write an installer and an archive.
pub const STATIC_TARGETS: [&str; 2] = [STATIC_TARGET, STATIC_ARM64_TARGET];

/// The Linux target that `cargo xtask package` builds by default. Its executable links the build
/// machine's GNU C library, so it needs no musl tools to build and runs where it was built.
pub const LOCAL_TARGET: &str = "x86_64-unknown-linux-gnu";

/// The macOS target, whose archive a macOS machine builds.
pub const MACOS_TARGET: &str = "aarch64-apple-darwin";

/// The targets a release builds the executables for: the static Linux targets, then macOS. The
/// build of the first one adds the files of the others.
pub const TARGETS: [&str; STATIC_TARGETS.len() + 1] = {
    let [x86_64, arm64] = STATIC_TARGETS;
    [x86_64, arm64, MACOS_TARGET]
};

/// Every target that `cargo xtask package` builds: the local target and the release targets. The
/// notices cover the crates that any of them links, so they hold for every build of the task.
pub const BUILD_TARGETS: [&str; TARGETS.len() + 1] = {
    let [first, second, third] = TARGETS;
    [LOCAL_TARGET, first, second, third]
};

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
