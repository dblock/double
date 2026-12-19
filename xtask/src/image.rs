//! Builds the container image file of a release as `cargo xtask image`. The task reads the static
//! Linux archive for the architecture of Podman's machine from a directory that `cargo xtask
//! package` wrote, builds the image that `container/Containerfile` describes around its
//! executable, saves it with `podman save --format docker-archive`, compresses it with gzip, and
//! adds the file and its line to the directory's `SHA256SUMS`.

use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use flate2::{Compression, GzBuilder};

use crate::package::{self, SUMS};
use crate::{artifact_check, release, workspace_root};

const USAGE: &str = "Usage: cargo xtask image [--dir <directory>]";
/// The container engine that builds the image.
const ENGINE: &str = "podman";

/// Builds the image file for the release in `--dir`, or in `target/package` by default.
///
/// # Errors
///
/// Returns an error when the arguments are invalid, Podman can't build or save the image, the
/// archive doesn't match `SHA256SUMS` or isn't this version's, the directory already holds the
/// image file, Podman already has an image with the image's tag, or a file can't be written.
pub fn run(args: impl IntoIterator<Item = OsString>) -> Result<(), Box<dyn Error>> {
    let dir = parse(args)?;
    let arch = artifact_check::engine_arch(ENGINE)?;
    let target = release::STATIC_TARGETS
        .into_iter()
        .find(|target| target.starts_with(&format!("{arch}-")))
        .ok_or_else(|| format!("No static Linux target is for {arch}."))?;
    let metadata = package::metadata()?;
    let dir = dir.unwrap_or_else(|| package::default_out_dir(&metadata));
    let version = &metadata.version;
    let executable = checked_executable(&dir, version, target)?;
    let name = package::image_name(version, target);
    let tag = package::image_tag(version);
    if artifact_check::image_exists(ENGINE, &tag)? {
        return Err(format!(
            "Podman already has {tag}. Remove it with `podman rmi {tag}`, so the task can build \
             the image under that name."
        )
        .into());
    }
    let context = metadata
        .target_dir
        .join("image")
        .join(format!("{arch}-{}", std::process::id()));
    let saved = build_and_save(&context, &executable, target, &tag);
    let _ = fs::remove_dir_all(&context);
    let tar = saved?;
    let mut gzip = GzBuilder::new()
        .mtime(0)
        .write(Vec::new(), Compression::default());
    gzip.write_all(&tar)?;
    let bytes = gzip.finish()?;
    let id = package::check_image(&name, &bytes, version, target, &executable)?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join(&name))
        .map_err(|error| format!("could not create {name}: {error}"))?;
    file.write_all(&bytes)?;
    let line = format!("{}  {name}\n", package::sha256_hex(&bytes));
    let sums = fs::read_to_string(dir.join(SUMS))? + &line;
    fs::write(dir.join(SUMS), sums)?;
    let mut stdout = io::stdout().lock();
    write!(stdout, "{line}")?;
    writeln!(stdout, "image {tag} {id}")?;
    writeln!(stdout, "{}", dir.display())?;
    Ok(())
}

fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Option<PathBuf>, String> {
    let mut args = args.into_iter();
    match (args.next(), args.next(), args.next()) {
        (None, ..) => Ok(None),
        (Some(flag), Some(dir), None) if flag == "--dir" => Ok(Some(PathBuf::from(dir))),
        _ => Err(USAGE.into()),
    }
}

/// The executable in the archive of `version` for `target` in `dir`, after checking the archive
/// against the directory's `SHA256SUMS`, and that the directory holds no image file yet.
fn checked_executable(dir: &Path, version: &str, target: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let sums = fs::read_to_string(dir.join(SUMS))
        .map_err(|error| format!("could not read {}: {error}", dir.join(SUMS).display()))?;
    let name = package::image_name(version, target);
    if dir.join(&name).exists()
        || sums
            .lines()
            .any(|line| line.ends_with(&format!("  {name}")))
    {
        return Err(format!("{} already holds {name}.", dir.display()).into());
    }
    let archive = package::archive_name(version, target);
    let bytes = fs::read(dir.join(&archive))
        .map_err(|error| format!("could not read {}: {error}", dir.join(&archive).display()))?;
    let line = format!("{}  {archive}", package::sha256_hex(&bytes));
    if !sums.lines().any(|listed| listed == line) {
        return Err(format!("{archive} doesn't have the SHA-256 that {SUMS} lists for it.").into());
    }
    Ok(package::check_archive(&archive, &bytes, version, target)?.executable)
}

/// Builds the image in `context` with `tag`, around `executable`, for the architecture of
/// `target`, and returns the docker-archive that `podman save` writes for it. The build copies
/// the executable into the base image and runs nothing, so it needs no network.
fn build_and_save(
    context: &Path,
    executable: &[u8],
    target: &str,
    tag: &str,
) -> Result<Vec<u8>, Box<dyn Error>> {
    fs::create_dir_all(context)?;
    fs::write(context.join("azure-double"), executable)?;
    let containerfile = workspace_root().join("container/Containerfile");
    let platform = format!("linux/{}", package::image_arch(target));
    let saved = context.join("image.tar");
    let (Some(containerfile), Some(context_path), Some(saved_path)) =
        (containerfile.to_str(), context.to_str(), saved.to_str())
    else {
        return Err("the image's paths are not UTF-8".into());
    };
    engine(&[
        "build",
        "--network",
        "none",
        "--platform",
        &platform,
        "--file",
        containerfile,
        "--tag",
        tag,
        context_path,
    ])?;
    // The build created the name, which didn't exist before, so the task removes it whether or
    // not the save works. `rmi` without `--force` untags an image that has other names, and
    // `--no-prune` keeps the layers it shares with other images.
    let saved_result = engine(&[
        "save",
        "--format",
        "docker-archive",
        "--output",
        saved_path,
        tag,
    ]);
    let removed = engine(&["rmi", "--no-prune", tag]);
    saved_result?;
    removed?;
    Ok(fs::read(&saved)?)
}

/// Runs Podman with `args`, its output on standard error, and fails naming the command.
fn engine(args: &[&str]) -> Result<(), String> {
    let status = Command::new(ENGINE)
        .args(args)
        .stdin(Stdio::null())
        .stdout(io::stderr())
        .status()
        .map_err(|error| format!("could not start {ENGINE}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{ENGINE} {} failed: {status}", args.join(" ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_the_directory() {
        assert_eq!(parse(args(&[])), Ok(None));
        assert_eq!(
            parse(args(&["--dir", "out"])),
            Ok(Some(PathBuf::from("out")))
        );
        for wrong in [
            &["--dir"][..],
            &["--out", "x"],
            &["--dir", "a", "--dir", "b"],
        ] {
            assert_eq!(parse(args(wrong)), Err(USAGE.to_owned()), "{wrong:?}");
        }
    }

    #[test]
    fn refuses_an_archive_that_sha256sums_does_not_list_or_an_image_already_there() {
        let dir = std::env::temp_dir().join(format!("xtask-image-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("the directory is created");
        let target = release::STATIC_TARGET;
        let archive = package::archive_name("1.2.3", target);
        let executable = package::test_executable(target);
        let bytes = package::test_archive("1.2.3", target, &executable, b"l", b"n");
        fs::write(dir.join(&archive), &bytes).expect("the archive is written");
        fs::write(dir.join(SUMS), format!("{}  {archive}\n", "0".repeat(64))).expect("sums");
        let error = |dir: &Path| {
            checked_executable(dir, "1.2.3", target)
                .expect_err("the directory is refused")
                .to_string()
        };
        assert_eq!(
            error(&dir),
            format!("{archive} doesn't have the SHA-256 that {SUMS} lists for it.")
        );
        let line = format!("{}  {archive}\n", package::sha256_hex(&bytes));
        fs::write(dir.join(SUMS), &line).expect("sums");
        assert_eq!(
            checked_executable(&dir, "1.2.3", target).expect("the executable"),
            executable
        );
        let image = package::image_name("1.2.3", target);
        fs::write(dir.join(&image), "old").expect("an old image");
        assert_eq!(
            error(&dir),
            format!("{} already holds {image}.", dir.display())
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
