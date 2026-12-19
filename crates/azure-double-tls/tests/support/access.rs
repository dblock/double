//! Grants and checks who can open a file or directory: on Unix through its mode, and on Windows
//! through its access list, which `icacls` changes and prints in SDDL form.
//!
//! A Unix owner-only mode still lets the superuser open the file. The Windows counterpart of the
//! superuser is the `SYSTEM` account and the Administrators group, so an owner-only access list
//! grants the owner, `SYSTEM`, and Administrators, and no one else.

use std::fs;
use std::path::Path;

/// Access another user gets.
#[derive(Clone, Copy, Debug)]
pub enum Grant {
    /// The group, or on Windows the Users group, can read.
    GroupRead,
    /// The group, or on Windows the Users group, can read and change.
    GroupChange,
    /// Everyone can read.
    EveryoneRead,
    /// Everyone can read and change.
    EveryoneChange,
}

/// Gives other users `grant` on `path`.
pub fn grant(path: &Path, grant: Grant) {
    platform::grant(path, grant);
}

/// Makes `path` openable only by its owner, as Azure Double makes the files it creates.
pub fn make_private(path: &Path) {
    platform::make_private(path);
}

/// Checks that only the owner can open `path`.
pub fn assert_private(path: &Path) {
    platform::assert_private(path);
}

/// Who can open `path`, in a form to compare before and after a step.
pub fn access(path: &Path) -> String {
    platform::access(path)
}

/// Makes `link` a symbolic link to `target`.
pub fn symlink(target: &Path, link: &Path) {
    platform::symlink(target, link);
}

/// Writes a new file that only its owner can read, as Azure Double writes the root file.
pub fn write_private(path: &Path, contents: &str) {
    fs::write(path, contents).expect("a new file");
    make_private(path);
}

#[cfg(unix)]
mod platform {
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::Path;

    use super::Grant;

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .expect("a mode the owner can set");
    }

    pub(super) fn grant(path: &Path, grant: Grant) {
        let directory = path.is_dir();
        let mode = match (grant, directory) {
            (Grant::GroupRead, true) => 0o750,
            (Grant::GroupRead, false) => 0o640,
            (Grant::GroupChange, true) => 0o770,
            (Grant::GroupChange, false) => 0o660,
            (Grant::EveryoneRead, true) => 0o755,
            (Grant::EveryoneRead, false) => 0o644,
            (Grant::EveryoneChange, true) => 0o1777,
            (Grant::EveryoneChange, false) => 0o602,
        };
        set_mode(path, mode);
    }

    pub(super) fn make_private(path: &Path) {
        set_mode(path, if path.is_dir() { 0o700 } else { 0o600 });
    }

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path)
            .expect("the path exists")
            .permissions()
            .mode()
    }

    pub(super) fn assert_private(path: &Path) {
        let expected = if path.is_dir() { 0o700 } else { 0o600 };
        let mode = mode(path);
        assert_eq!(mode & 0o777, expected, "{}: {mode:o}", path.display());
    }

    pub(super) fn access(path: &Path) -> String {
        format!("{:o}", mode(path))
    }

    pub(super) fn symlink(target: &Path, link: &Path) {
        std::os::unix::fs::symlink(target, link).expect("a symbolic link");
    }
}

#[cfg(windows)]
mod platform {
    use std::ffi::OsStr;
    use std::fs;
    use std::hash::{DefaultHasher, Hash as _, Hasher as _};
    use std::path::Path;
    use std::process::Command;

    use super::Grant;

    /// The `SYSTEM` account.
    const SYSTEM: &str = "S-1-5-18";
    /// The Administrators group.
    const ADMINISTRATORS: &str = "S-1-5-32-544";

    fn icacls<I: AsRef<OsStr>>(path: &Path, args: impl IntoIterator<Item = I>) {
        let output = Command::new("icacls")
            .arg(path)
            .args(args)
            .output()
            .expect("icacls runs");
        assert!(
            output.status.success(),
            "icacls {}: {}{}",
            path.display(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// Resolves an account alias in a Windows access list, such as `LA` for the machine's own
    /// Administrator account, to its security identifier. PowerShell's `SecurityIdentifier`
    /// reads the alias with the system's parser for the Security Descriptor Definition Language
    /// (SDDL), the text form of access lists.
    fn alias_sid(alias: &str) -> String {
        let output = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(format!(
                "[Security.Principal.SecurityIdentifier]::new('{alias}').Value"
            ))
            .output()
            .expect("PowerShell runs");
        assert!(
            output.status.success(),
            "PowerShell can't read the SDDL alias {alias}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("PowerShell prints UTF-8")
            .trim()
            .to_owned()
    }

    /// The current user's security identifier, from `whoami`.
    fn user() -> String {
        let output = Command::new("whoami")
            .args(["/user", "/fo", "csv", "/nh"])
            .output()
            .expect("whoami runs");
        let text = String::from_utf8(output.stdout).expect("whoami prints UTF-8");
        let sid = text
            .trim()
            .rsplit(',')
            .next()
            .expect("whoami prints the name and the identifier");
        sid.trim_matches('"').to_owned()
    }

    pub(super) fn grant(path: &Path, grant: Grant) {
        let entry = match grant {
            Grant::GroupRead => "*S-1-5-32-545:(R)",
            Grant::GroupChange => "*S-1-5-32-545:(M)",
            Grant::EveryoneRead => "*S-1-1-0:(R)",
            Grant::EveryoneChange => "*S-1-1-0:(M)",
        };
        icacls(path, ["/grant", entry]);
    }

    pub(super) fn make_private(path: &Path) {
        let inherit = if path.is_dir() { "(OI)(CI)" } else { "" };
        let user = user();
        icacls(
            path,
            [
                "/inheritance:r".to_owned(),
                "/grant:r".to_owned(),
                format!("*{user}:{inherit}(F)"),
                format!("*{SYSTEM}:{inherit}(F)"),
                format!("*{ADMINISTRATORS}:{inherit}(F)"),
            ],
        );
    }

    /// The access list of `path` in SDDL form, which `icacls /save` writes in UTF-16.
    pub(super) fn access(path: &Path) -> String {
        let mut hasher = DefaultHasher::new();
        path.hash(&mut hasher);
        let saved = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("access-{:016x}.sddl", hasher.finish()));
        let mut icacls = Command::new("icacls");
        icacls.arg(path).arg("/save").arg(&saved);
        if fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_symlink()) {
            icacls.arg("/L");
        }
        let output = icacls.output().expect("icacls runs");
        assert!(output.status.success(), "icacls /save {}", path.display());
        let bytes = fs::read(&saved).expect("icacls wrote the access list");
        fs::remove_file(&saved).expect("the saved access list is removable");
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        let text = String::from_utf16(&units).expect("UTF-16 text");
        text.lines()
            .nth(1)
            .expect("the line after the name holds the SDDL")
            .trim_start_matches('\u{feff}')
            .to_owned()
    }

    pub(super) fn assert_private(path: &Path) {
        let sddl = access(path);
        let user = user();
        let dacl = sddl
            .strip_prefix("D:")
            .expect("the access list in SDDL form");
        assert!(
            dacl.starts_with('P'),
            "{}: the access list inherits entries: {sddl}",
            path.display()
        );
        let mut trustees = Vec::new();
        for entry in dacl.split('(').skip(1) {
            let fields: Vec<&str> = entry.trim_end_matches(')').split(';').collect();
            assert_eq!(fields[0], "A", "{}: {sddl}", path.display());
            assert_eq!(fields[2], "FA", "{}: {sddl}", path.display());
            // SDDL writes well-known accounts as two-letter aliases, such as `LA` for the
            // machine's own Administrator account, which a CI runner may run as.
            let trustee = match fields[5] {
                "SY" => SYSTEM.to_owned(),
                "BA" => ADMINISTRATORS.to_owned(),
                sid if sid.starts_with("S-") => sid.to_owned(),
                alias => alias_sid(alias),
            };
            trustees.push(trustee);
        }
        trustees.sort();
        let mut expected = vec![user, SYSTEM.to_owned(), ADMINISTRATORS.to_owned()];
        expected.sort();
        assert_eq!(trustees, expected, "{}: {sddl}", path.display());
    }

    pub(super) fn symlink(target: &Path, link: &Path) {
        if target.is_dir() {
            std::os::windows::fs::symlink_dir(target, link).expect("a symbolic link");
        } else {
            std::os::windows::fs::symlink_file(target, link).expect("a symbolic link");
        }
    }
}
