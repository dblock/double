//! Builds, tests, and runs a sample as `cargo xtask sample <name> build|test|run|infra`. `build` builds
//! the sample's dev container image from its Containerfile. `test` builds it, then runs the sample's
//! tests in that image with no network, as a developer's offline dev container does. `run` builds
//! it, then starts the sample in it with its ports published on this machine's loopback address, so
//! a browser here can open it. `infra` compiles the sample's Bicep file and checks what it declares, with no
//! Podman. The other actions need only Podman and this repository's Rust toolchain, so
//! it needs no emulation on x86-64 or Arm machines that run Podman. The sample's page says where it was run. The
//! Samples workflow runs `infra` and `test` for each sample in its matrix. To add a sample, add an entry to
//! [`SAMPLES`] and to that matrix.

use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write as _};
use std::path::Path;
use std::process::{Command, Stdio};

use crate::artifact_check::ENGINE;
use crate::workspace_root;

const USAGE: &str = "Usage: cargo xtask sample <name> build|test|run|infra";

/// A sample that the task checks.
struct Sample {
    /// The name of the sample's folder under `samples/`, and of its entry in the workflow's matrix.
    name: &'static str,
    /// The sample's folder, relative to the workspace root.
    directory: &'static str,
    /// The sample's dev container Containerfile, relative to the workspace root. Its build context
    /// is the workspace root.
    containerfile: &'static str,
    /// The script that runs the sample's tests as the image's `dev` account, with the sample
    /// mounted read-only at `/src`. It copies the sample, because a build writes next to the
    /// projects, and restores the packages only from the image's prepared folder, as the sample's
    /// launcher does.
    tests: &'static str,
    /// How `run` starts the sample.
    run: Run,
    /// The sample's Bicep file, relative to the workspace root, which `infra` compiles and checks.
    infra: &'static str,
}

/// How `run` starts a sample in its image.
struct Run {
    /// The script that starts the sample as the image's `dev` account, with the sample mounted
    /// read-only at `/src`. It ends in `exec`, so Ctrl+C reaches the sample's own command.
    script: &'static str,
    /// Environment variables for the container, which make the sample's listeners reachable
    /// through the published ports.
    variables: &'static [(&'static str, &'static str)],
    /// The ports the container publishes, each on this machine's loopback address only.
    ports: &'static [u16],
    /// Where the sample is ready, which the sample prints too.
    url: &'static str,
}

/// Copies the sample from its read-only mount at `/src` into `$HOME/sample` and enters it. The
/// copy leaves out `bin` and `obj` folders: a build's output from another machine, or an earlier
/// build, would break this one's build, and `tar` and `rsync` aren't in the image.
macro_rules! copy_sample {
    () => {
        r#"mkdir "$HOME/sample"
cd /src
find . -type d \( -name bin -o -name obj \) -prune -o -type f -print0 | xargs -0 cp --parents -t "$HOME/sample"
cd "$HOME/sample"
"#
    };
}

const SAMPLES: &[Sample] = &[Sample {
    name: "contoso-dotnet",
    directory: "samples/contoso-dotnet",
    containerfile: "samples/contoso-dotnet/.devcontainer/Containerfile",
    tests: concat!(
        copy_sample!(),
        r#"dotnet restore tests/ContosoExpenses.Tests --locked-mode --source "$HOME/.nuget/packages" -p:NuGetAudit=false --verbosity quiet
dotnet test tests/ContosoExpenses.Tests --no-restore --nologo"#
    ),
    infra: "samples/contoso-dotnet/infra/main.bicep",
    run: Run {
        script: concat!(copy_sample!(), "exec contoso-expenses-sample"),
        variables: &[("CONTOSO_EXPENSES_BIND", "0.0.0.0")],
        // The app, and Azure Double's sign-in authority, which the browser opens. The other
        // listeners serve the app from inside the container, and the portal's management API
        // has no authentication.
        ports: &[5000, 7402],
        url: "http://localhost:5000",
    },
}];

/// What the task does with a sample.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Action {
    /// Builds the sample's dev container image.
    Build,
    /// Builds the image, then runs the sample's tests in it.
    Test,
    /// Builds the image, then starts the sample in it.
    Run,
    /// Compiles the sample's Bicep file with the Bicep CLI, and checks what it declares. It needs
    /// no Podman.
    Infra,
}

/// Builds the image of the sample that the arguments name, and with `test` runs its tests in it. With
/// `infra` it builds no image, and compiles and checks the sample's Bicep file instead.
/// The image keeps its tag, `localhost/<name>-sample:ci`, so a later run reuses its layers.
///
/// # Errors
///
/// Returns an error when the arguments don't name one sample and one action, or when Podman can't
/// pull the base image, build the sample's image, or run its tests, when the tests fail, or when the
/// Bicep CLI can't compile the sample's file or the file declares what Azure Double doesn't serve.
#[expect(
    clippy::disallowed_methods,
    reason = "tooling reads its configuration from its own command line and environment"
)]
pub fn run(args: impl IntoIterator<Item = OsString>) -> Result<(), Box<dyn Error>> {
    let (sample, action) = parse(args)?;
    let root = workspace_root();
    if action == Action::Infra {
        let bicep = std::env::var_os("BICEP").unwrap_or_else(|| "bicep".into());
        let report = crate::sample_infra::check(&bicep, &root.join(sample.infra))?;
        let _ = io::stdout().lock().write_all(report.as_bytes());
        return Ok(());
    }
    let tag = format!("localhost/{}-sample:ci", sample.name);
    engine(&words(["pull", crate::azure_linux_image()]))?;
    engine(&build(sample, root, &tag, &build_arguments(root)?))?;
    match action {
        // `Infra` returned above, before the image was built.
        Action::Build | Action::Infra => {}
        Action::Test => engine(&test(sample, root, &tag))?,
        Action::Run => {
            let _ = io::stdout().lock().write_all(run_notes(sample).as_bytes());
            engine(&start(sample, root, &tag))?;
        }
    }
    Ok(())
}

fn parse(args: impl IntoIterator<Item = OsString>) -> Result<(&'static Sample, Action), String> {
    let mut args = args.into_iter();
    let (Some(name), Some(action), None) = (args.next(), args.next(), args.next()) else {
        return Err(USAGE.into());
    };
    let action = match action.to_str() {
        Some("build") => Action::Build,
        Some("test") => Action::Test,
        Some("run") => Action::Run,
        Some("infra") => Action::Infra,
        _ => return Err(USAGE.into()),
    };
    let name = name.to_string_lossy();
    let sample = SAMPLES
        .iter()
        .find(|sample| sample.name == name)
        .ok_or_else(|| {
            let known: Vec<_> = SAMPLES.iter().map(|sample| sample.name).collect();
            format!(
                "{name} isn't a sample that the task checks. The samples are: {}.",
                known.join(", ")
            )
        })?;
    Ok((sample, action))
}

/// The `--build-arg NAME=value` flags that the Containerfile build takes: the pinned base image
/// and the Rust toolchain. They match what `xtask/ci/build-args.sh` prints, which the dev
/// containers and workflows use, and a test checks it. The task reads them here, so it needs no
/// shell.
fn build_arguments(root: &Path) -> Result<Vec<String>, Box<dyn Error>> {
    let file = root.join("rust-toolchain.toml");
    let toolchain = fs::read_to_string(&file)
        .map_err(|error| format!("could not read {}: {error}", file.display()))?;
    let channel = crate::toolchain_channel(&toolchain)?;
    Ok(build_flags(&format!(
        "AZURE_LINUX_IMAGE={}\nRUST_TOOLCHAIN={channel}\n",
        crate::azure_linux_image()
    )))
}

fn build_flags(lines: &str) -> Vec<String> {
    lines
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .flat_map(|line| ["--build-arg".to_owned(), line.to_owned()])
        .collect()
}

fn build(sample: &Sample, root: &Path, tag: &str, arguments: &[String]) -> Vec<String> {
    let mut command = words(["build", "--pull=never"]);
    command.extend_from_slice(arguments);
    command.extend(words([
        "--file",
        &root.join(sample.containerfile).display().to_string(),
        "--tag",
        tag,
        &root.display().to_string(),
    ]));
    command
}

fn words<const N: usize>(args: [&str; N]) -> Vec<String> {
    args.map(str::to_owned).to_vec()
}

fn test(sample: &Sample, root: &Path, tag: &str) -> Vec<String> {
    words([
        "run",
        "--rm",
        "--pull=never",
        "--network",
        "none",
        "--user",
        "dev",
        "--volume",
        &format!("{}:/src:ro", root.join(sample.directory).display()),
        tag,
        "bash",
        "-euo",
        "pipefail",
        "-c",
        sample.tests,
    ])
}

/// The name of the container that `run` starts.
fn container(sample: &Sample) -> String {
    format!("{}-run", sample.name)
}

fn start(sample: &Sample, root: &Path, tag: &str) -> Vec<String> {
    let mut command = words([
        "run",
        "--rm",
        "--pull=never",
        "--replace",
        "--name",
        &container(sample),
        "--user",
        "dev",
        "--volume",
        &format!("{}:/src:ro", root.join(sample.directory).display()),
    ]);
    for (name, value) in sample.run.variables {
        command.extend(words(["--env", &format!("{name}={value}")]));
    }
    for port in sample.run.ports {
        command.extend(words(["--publish", &format!("127.0.0.1:{port}:{port}")]));
    }
    command.extend(words([
        tag,
        "bash",
        "-euo",
        "pipefail",
        "-c",
        sample.run.script,
    ]));
    command
}

/// What the task tells the reader before the sample's own output starts: where to open it, how to
/// make the browser trust Azure Double, and how to stop.
fn run_notes(sample: &Sample) -> String {
    let container = container(sample);
    format!(
        "Starting {name}. The first build takes several minutes. When the sample says it is ready, open {url}.\n\
         \n\
         To sign in, your browser has to trust Azure Double's installation root. In another terminal, export it:\n\
         \n  podman exec {container} azure-double certificate export --out /tmp/azure-double-root.pem\
         \n  podman cp {container}:/tmp/azure-double-root.pem azure-double-root.pem\n\
         \n\
         Then import azure-double-root.pem as a trusted root in your browser or system. docs/samples/{name}.md describes both steps.\n\
         Press Ctrl+C to stop the sample.\n\n",
        name = sample.name,
        url = sample.run.url,
    )
}

/// Runs the engine with `args`, showing its output.
fn engine(args: &[String]) -> Result<(), Box<dyn Error>> {
    let status = Command::new(ENGINE)
        .args(args)
        .stdin(Stdio::null())
        .status()
        .map_err(|error| format!("could not start {ENGINE}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "{ENGINE} {} failed: {status}",
            args.first().map_or("", String::as_str)
        )
        .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yaml_rust2::YamlLoader;

    const WORKFLOW: &str = include_str!("../../.github/workflows/samples.yml");

    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    fn a_sample_and_an_action_are_the_two_arguments() {
        let (sample, action) = parse(args(&["contoso-dotnet", "test"])).unwrap();
        assert_eq!((sample.name, action), ("contoso-dotnet", Action::Test));
        let (_, action) = parse(args(&["contoso-dotnet", "build"])).unwrap();
        assert_eq!(action, Action::Build);
        let (_, action) = parse(args(&["contoso-dotnet", "run"])).unwrap();
        assert_eq!(action, Action::Run);
        let (sample, action) = parse(args(&["contoso-dotnet", "infra"])).unwrap();
        assert_eq!(action, Action::Infra);
        assert!(
            workspace_root().join(sample.infra).is_file(),
            "{}",
            sample.infra
        );
    }

    #[test]
    fn a_missing_extra_or_unknown_argument_shows_the_usage() {
        for bad in [
            &[][..],
            &["contoso-dotnet"],
            &["contoso-dotnet", "start"],
            &["contoso-dotnet", "test", "more"],
        ] {
            assert_eq!(parse(args(bad)).err().as_deref(), Some(USAGE), "{bad:?}");
        }
    }

    #[test]
    fn an_unknown_name_lists_the_samples() {
        let error = parse(args(&["nothing", "test"])).err().unwrap();
        assert_eq!(
            error,
            "nothing isn't a sample that the task checks. The samples are: contoso-dotnet."
        );
    }

    #[test]
    fn the_build_passes_each_pinned_value_as_a_build_argument_and_uses_the_workspace_as_context() {
        let sample = &SAMPLES[0];
        let flags =
            build_flags("AZURE_LINUX_IMAGE=mcr.example/linux@sha256:1\n\nRUST_TOOLCHAIN=1.99.0\n");
        let command = build(sample, Path::new("/work"), "localhost/x:ci", &flags);

        assert_eq!(
            command,
            [
                "build",
                "--pull=never",
                "--build-arg",
                "AZURE_LINUX_IMAGE=mcr.example/linux@sha256:1",
                "--build-arg",
                "RUST_TOOLCHAIN=1.99.0",
                "--file",
                "/work/samples/contoso-dotnet/.devcontainer/Containerfile",
                "--tag",
                "localhost/x:ci",
                "/work",
            ]
        );
    }

    /// The script that the dev containers and workflows read the pins with.
    #[cfg(unix)]
    #[test]
    fn the_pinned_values_match_what_the_shell_script_prints() {
        let output = Command::new("sh")
            .arg(workspace_root().join("xtask/ci/build-args.sh"))
            .output()
            .unwrap();
        assert!(output.status.success());

        assert_eq!(
            build_arguments(workspace_root()).unwrap(),
            build_flags(&String::from_utf8(output.stdout).unwrap())
        );
    }

    #[test]
    fn the_pinned_values_are_the_base_image_and_the_toolchain() {
        let flags = build_arguments(workspace_root()).unwrap();

        assert_eq!(flags.len(), 4);
        assert_eq!(flags[0], "--build-arg");
        assert_eq!(
            flags[1],
            format!("AZURE_LINUX_IMAGE={}", crate::azure_linux_image())
        );
        assert!(
            flags[3].len() > "RUST_TOOLCHAIN=".len() && flags[3].starts_with("RUST_TOOLCHAIN="),
            "{flags:?}"
        );
    }

    #[test]
    fn the_tests_run_offline_as_dev_on_a_read_only_copy_of_the_sample() {
        let sample = &SAMPLES[0];
        let command = test(sample, Path::new("/work"), "localhost/x:ci");

        let joined = command.join(" ");
        assert!(joined.contains("--network none --user dev"), "{joined}");
        assert!(
            joined.contains("--volume /work/samples/contoso-dotnet:/src:ro localhost/x:ci"),
            "{joined}"
        );
        assert!(command.last().unwrap().contains("dotnet test"));
    }

    #[test]
    fn run_publishes_only_the_browser_ports_on_loopback_and_opts_the_sample_in_to_binding() {
        let command = start(&SAMPLES[0], Path::new("/work"), "localhost/x:ci").join(" ");

        assert!(
            command.contains(
                "--publish 127.0.0.1:5000:5000 --publish 127.0.0.1:7402:7402 localhost/x:ci"
            ),
            "{command}"
        );
        assert!(
            command.contains("--env CONTOSO_EXPENSES_BIND=0.0.0.0"),
            "{command}"
        );
        assert!(command.contains("--name contoso-dotnet-run"), "{command}");
        // The portal's management API at 7400 has no authentication, so it isn't published.
        assert!(!command.contains("7400"), "{command}");
        // It isn't the offline test run: the published ports need the container's network.
        assert!(!command.contains("--network none"), "{command}");
    }

    #[test]
    fn run_tells_the_reader_where_to_open_the_sample_and_how_to_trust_azure_double() {
        let notes = run_notes(&SAMPLES[0]);

        assert!(notes.contains("open http://localhost:5000."), "{notes}");
        assert!(
            notes.contains("podman exec contoso-dotnet-run azure-double certificate export --out /tmp/azure-double-root.pem"),
            "{notes}"
        );
        assert!(
            notes.contains(
                "podman cp contoso-dotnet-run:/tmp/azure-double-root.pem azure-double-root.pem"
            ),
            "{notes}"
        );
    }

    #[test]
    fn the_published_ports_are_the_ones_the_launcher_serves() {
        // The launcher's constants are 5000 for the app and 7402 for the sign-in authority.
        let launcher = fs::read_to_string(
            workspace_root().join("samples/contoso-dotnet/launcher/src/launch.rs"),
        )
        .unwrap();
        assert!(launcher.contains("const APP_PORT: u16 = 5000;"));
        assert!(launcher.contains("const AUTHORITY: &str = \"https://localhost:7402\";"));
        assert_eq!(SAMPLES[0].run.ports, [5000, 7402]);
    }

    #[test]
    fn both_scripts_copy_the_sample_without_its_build_output() {
        for sample in SAMPLES {
            for script in [sample.tests, sample.run.script] {
                assert!(
                    script.contains(r"find . -type d \( -name bin -o -name obj \) -prune"),
                    "{script}"
                );
                assert!(!script.contains("cp -r"), "{script}");
            }
        }
    }

    #[test]
    fn each_sample_has_its_folder_and_containerfile() {
        let root = workspace_root();
        for sample in SAMPLES {
            assert!(
                root.join(sample.directory).is_dir(),
                "{} has no folder",
                sample.name
            );
            assert!(
                root.join(sample.containerfile).is_file(),
                "{} has no Containerfile",
                sample.name
            );
            assert_eq!(sample.directory, format!("samples/{}", sample.name));
        }
    }

    #[test]
    fn the_workflow_matrix_lists_exactly_the_samples_the_task_knows() {
        let docs = YamlLoader::load_from_str(WORKFLOW).unwrap();
        let entries = docs[0]["jobs"]["sample"]["strategy"]["matrix"]["entry"]
            .as_vec()
            .unwrap();
        let mut listed: Vec<_> = entries
            .iter()
            .map(|entry| entry["name"].as_str().unwrap())
            .collect();
        let mut known: Vec<_> = SAMPLES.iter().map(|sample| sample.name).collect();
        listed.sort_unstable();
        known.sort_unstable();
        assert_eq!(listed, known);
    }
}
