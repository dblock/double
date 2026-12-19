//! Loads the release's container image for the engine's architecture and runs it as a user of
//! the image would, with a read-only root file system and no network.

use std::error::Error;
use std::io::Write as _;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use serde_json::Value;

use super::{Check, ENDPOINTS, LABEL, Release, Run, UNROUTED, expect, listening, text};
use crate::package::{self, PACKAGE};

/// The names of the image checks, in the order they run.
pub(super) const CHECKS: [&str; 5] = [
    "image-load",
    "image-start",
    "image-version",
    "image-user",
    "image-read-only",
];
/// How many times the check asks for readiness, a quarter second apart, before it gives up.
const READY_ATTEMPTS: u32 = 240;

/// The image file of a static Linux build in the release, which [`package::check_image`] checked.
pub(super) struct Image {
    pub target: &'static str,
    pub name: String,
    /// The image ID: the SHA-256 of the image's configuration.
    pub id: String,
}

/// Loads `image`, the image file for the engine's architecture, runs it, and returns the result
/// of each of [`CHECKS`]. When a check that the others need fails, the others fail naming it.
///
/// # Errors
///
/// Returns an error when the run's manifest can't be written.
pub(super) fn check(
    run: &mut Run,
    release: &Release,
    image: &Image,
) -> Result<Vec<(&'static str, Check)>, Box<dyn Error>> {
    let tag = package::image_tag(&release.version);
    let mut results = Vec::new();
    let loaded = load(run, release, image, &tag)?;
    let blocked = |results: &mut Vec<(&'static str, Check)>, from: usize, why: &str| {
        for name in &CHECKS[from..] {
            results.push((*name, Err(why.to_owned())));
        }
    };
    let failed = loaded.is_err();
    results.push((CHECKS[0], loaded));
    if failed {
        blocked(&mut results, 1, "the image did not load");
        return Ok(results);
    }
    let container = format!("double-{}-image", run.id);
    run.record(&container)?;
    let started = start(run, &container, &tag, &release.version);
    let failed = started.is_err();
    results.push((CHECKS[1], started));
    if failed {
        blocked(&mut results, 2, "the image did not start");
        return Ok(results);
    }
    results.push((CHECKS[2], version(run, &container, &release.version)));
    results.push((CHECKS[3], user(run, &container)));
    results.push((CHECKS[4], read_only(run, &container)));
    Ok(results)
}

/// Loads the checked bytes of `image` with `podman load`, from standard input, and checks that
/// Podman reports the image ID, architecture, system, and user of the file. Fails when Podman
/// already has an image named `tag`, so the check never confuses another image with the
/// release's, and never removes one it didn't load.
fn load(
    run: &mut Run,
    release: &Release,
    image: &Image,
    tag: &str,
) -> Result<Check, Box<dyn Error>> {
    if super::image_exists(run.engine, tag)? {
        return Ok(Err(format!(
            "Podman already has {tag}; remove it with `podman rmi {tag}` so the check loads the \
             release's image"
        )));
    }
    let Some((_, bytes, _)) = release.files.iter().find(|(name, ..)| *name == image.name) else {
        return Ok(Err(format!("the release has no {}", image.name)));
    };
    run.record_image(tag)?;
    let mut child = Command::new(run.engine)
        .args(["load", "--quiet"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not start {}: {error}", run.engine))?;
    let mut stdin = child.stdin.take().ok_or("no standard input")?;
    let written = stdin.write_all(bytes);
    drop(stdin);
    let output = child.wait_with_output()?;
    if let Err(error) = written {
        return Ok(Err(format!(
            "could not send {} to podman load: {error}",
            image.name
        )));
    }
    if let Err(error) = expect(output.status.success(), "podman load failed", &output) {
        return Ok(Err(error));
    }
    let inspect = run.engine(&[
        "image",
        "inspect",
        "--format",
        "{{.Id}} {{.Architecture}} {{.Os}} {{.User}}",
        tag,
    ])?;
    let expected = format!(
        "{} {} linux {}\n",
        image.id,
        package::image_arch(image.target),
        package::IMAGE_USER
    );
    Ok(expect(
        inspect.status.success() && text(&inspect.stdout) == expected,
        &format!(
            "{tag} is not the image of {} as Podman inspects it",
            image.name
        ),
        &inspect,
    ))
}

/// Runs the image's default command with a read-only root file system and no network, waits
/// until `/api/status` reports ready with the release version, and checks that each service
/// listener answers a path no provider serves with `501`, sent from inside the container, and
/// that `/proc/net/tcp` shows it listening on every address, which `podman run --publish` needs.
fn start(run: &Run, container: &str, tag: &str, version: &str) -> Check {
    let label = format!("{LABEL}={}", run.id);
    run.engine_ok(&[
        "run",
        "--detach",
        "--name",
        container,
        "--label",
        &label,
        "--network",
        "none",
        "--read-only",
        "--pull=never",
        tag,
    ])?;
    let (_, _, portal) = ENDPOINTS[0];
    let status_url = format!("http://127.0.0.1:{portal}/api/status");
    let mut last = String::new();
    let mut ready = false;
    for _ in 0..READY_ATTEMPTS {
        let state = run.engine(&["inspect", "--format", "{{.State.Running}}", container])?;
        if text(&state.stdout).trim() != "true" {
            let logs = run.engine(&["logs", container])?;
            return Err(format!(
                "the container stopped before it was ready: {}",
                text(&logs.stderr).trim()
            ));
        }
        let probe = request(run, container, portal, "/api/status")?;
        last.clone_from(&probe.1);
        let report: Value = serde_json::from_str(&probe.1).unwrap_or_default();
        if probe.0 == "200" && report["status"] == "ready" {
            if report["version"] != version {
                return Err(format!(
                    "GET {status_url} reports {report}, not version {version}"
                ));
            }
            ready = true;
            break;
        }
        thread::sleep(Duration::from_millis(250));
    }
    if !ready {
        return Err(format!(
            "GET {status_url} did not report ready after {READY_ATTEMPTS} attempts: {last}"
        ));
    }
    let mut ports = Vec::new();
    for (key, _, port) in &ENDPOINTS[1..] {
        let url = format!("http://127.0.0.1:{port}/{UNROUTED}");
        let (status, body) = request(run, container, *port, &format!("/{UNROUTED}"))?;
        if status != "501" {
            return Err(format!("GET {url} ({key}) gave {status} {body:?}, not 501"));
        }
        ports.push(*port);
    }
    let sockets = run.engine(&["exec", container, "cat", "/proc/net/tcp", "/proc/net/tcp6"])?;
    for port in ports {
        let addresses = listening(&text(&sockets.stdout), port);
        if !addresses
            .iter()
            .any(|address| address.chars().all(|c| c == '0'))
        {
            return Err(format!(
                "port {port} listens on {addresses:?}, not every address, so --publish can't \
                 reach it"
            ));
        }
    }
    Ok(())
}

/// A `GET` request to a port in the container, sent from inside it. The image holds no HTTP
/// client, so the request uses the shell's `/dev/tcp`, as docs/container-image.md shows.
/// `timeout` ends each request, from connecting to reading the answer, within 5 seconds, so a
/// listener that accepts a connection and never answers fails the check rather than stopping it.
const REQUEST: &str = "exec 3<>\"/dev/tcp/127.0.0.1/$1\" && \
    printf 'GET %s HTTP/1.0\\r\\nHost: 127.0.0.1\\r\\n\\r\\n' \"$2\" >&3 && cat <&3";

/// The status code and body of `GET path` on `port`, sent from inside `container`. The status
/// is empty when the request fails, such as before the listener accepts connections.
fn request(run: &Run, container: &str, port: u16, path: &str) -> Result<(String, String), String> {
    let port = port.to_string();
    let output = run.engine(&[
        "exec", container, "timeout", "5", "bash", "-c", REQUEST, "bash", &port, path,
    ])?;
    let response = text(&output.stdout);
    let (head, body) = response.split_once("\r\n\r\n").unwrap_or_default();
    let status = head
        .split_whitespace()
        .nth(1)
        .filter(|_| output.status.success() && head.starts_with("HTTP/1."))
        .unwrap_or_default();
    if status.is_empty() {
        return Ok((String::new(), text(&output.stderr).trim().to_owned()));
    }
    Ok((status.to_owned(), body.to_owned()))
}

fn version(run: &Run, container: &str, version: &str) -> Check {
    let output = run.engine(&["exec", container, PACKAGE, "--version"])?;
    expect(
        output.status.success()
            && text(&output.stdout) == format!("{PACKAGE} {version}\n")
            && output.stderr.is_empty(),
        &format!("--version in the image is not exactly \"{PACKAGE} {version}\" with exit 0"),
        &output,
    )
}

/// The server, process 1, runs as the image's user, which isn't root.
fn user(run: &Run, container: &str) -> Check {
    let (uid, gid) = package::IMAGE_USER.split_once(':').unwrap_or_default();
    // `/proc/<pid>/status` lists the real, effective, saved, and file-system IDs.
    let listed = |id: &str| [id; 4].join("\t");
    let output = run.engine(&["exec", container, "cat", "/proc/1/status"])?;
    let status = text(&output.stdout);
    let ids = |key: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .map(str::to_owned)
    };
    expect(
        output.status.success()
            && ids("Uid:\t") == Some(listed(uid))
            && ids("Gid:\t") == Some(listed(gid)),
        &format!(
            "process 1 does not run as {}, not root",
            package::IMAGE_USER
        ),
        &output,
    )
}

/// The root file system is mounted read-only and refuses a write for that reason, and the server
/// keeps its state under `XDG_STATE_HOME`, `/tmp`, which Podman mounts writable:
/// `certificate export` creates the installation root there, readable only by the image's user.
fn read_only(run: &Run, container: &str) -> Check {
    let mounts = run.engine(&["exec", container, "cat", "/proc/self/mounts"])?;
    expect(
        mounts.status.success() && root_is_read_only(&text(&mounts.stdout)),
        "the root file system is not mounted read-only",
        &mounts,
    )?;
    let write = run.engine(&["exec", container, "touch", "/usr/local/bin/changed"])?;
    expect(
        !write.status.success() && text(&write.stderr).contains("Read-only file system"),
        "a write to the root file system did not fail as read-only",
        &write,
    )?;
    let export = run.engine(&["exec", container, PACKAGE, "certificate", "export"])?;
    expect(
        export.status.success() && text(&export.stdout).starts_with("-----BEGIN CERTIFICATE-----"),
        "certificate export did not print a PEM certificate",
        &export,
    )?;
    let state = run.engine(&[
        "exec",
        container,
        "stat",
        "-c",
        "%u:%g %a",
        "/tmp/azure-double",
    ])?;
    expect(
        state.status.success() && text(&state.stdout) == format!("{} 700\n", package::IMAGE_USER),
        "the state directory is not /tmp/azure-double, owned by the image's user with mode 700",
        &state,
    )
}

/// Whether `mounts`, the text of `/proc/self/mounts`, mounts `/` with the `ro` option.
fn root_is_read_only(mounts: &str) -> bool {
    mounts.lines().any(|line| {
        let fields: Vec<&str> = line.split(' ').collect();
        fields.get(1) == Some(&"/")
            && fields
                .get(3)
                .is_some_and(|options| options.split(',').any(|option| option == "ro"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_is_read_only_reads_the_options_of_the_root_mount() {
        let read_only = "proc /proc proc rw,nosuid 0 0\n\
                         overlay / overlay ro,relatime,lowerdir=/a 0 0\n\
                         tmpfs /tmp tmpfs rw,nosuid 0 0\n";
        assert!(root_is_read_only(read_only));
        let writable = read_only.replace(" ro,", " rw,");
        assert!(!root_is_read_only(&writable));
        let only_tmp = "tmpfs /tmp tmpfs ro,nosuid 0 0\n";
        assert!(!root_is_read_only(only_tmp));
        assert!(!root_is_read_only("overlay / overlay rw,errors=ro 0 0\n"));
    }
}
