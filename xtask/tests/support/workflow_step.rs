//! Runs the script of one step of a GitHub Actions workflow file with `bash --noprofile --norc -eo
//! pipefail`, as GitHub runs a step that sets `shell: bash`. GitHub runs a step that sets no shell
//! without `pipefail`. Only curl, date, and sleep are replaced, when a test gives responses.
//!
//! Every process starts with a cleared environment that holds only `PATH`, `HOME`, and the test's
//! own variables.
use std::fs;
use std::path::Path;
use std::process::Command;

use yaml_rust2::{Yaml, YamlLoader};

use crate::scratch::Scratch;

/// Curl records its arguments, one on each line, and gives the test's next response. The last response
/// repeats. A response that takes longer than `--max-time` times out, as with the real curl. The clock
/// is a file, which only curl and sleep move, so no test waits.
const STUBS: &str = r#"
curl() {
  printf '%s\n' "$@" > "$STUBS/request"
  echo request >> "$STUBS/requests"
  local number
  number=$(grep --count request "$STUBS/requests")
  ((number <= RESPONSES)) || number=$RESPONSES
  local seconds limit argument previous=
  seconds=$(cat "$STUBS/seconds-$number")
  for argument in "$@"; do
    [[ $previous != --max-time ]] || limit=$argument
    previous=$argument
  done
  if ((seconds > limit)); then
    sleep "$limit"
    return 28
  fi
  sleep "$seconds"
  cat "$STUBS/response-$number"
  return "$(cat "$STUBS/status-$number")"
}
date() { cat "$STUBS/clock"; }
sleep() { echo "$(($(cat "$STUBS/clock") + $1))" > "$STUBS/clock"; }
"#;

/// What the replaced curl does for one request.
#[derive(Clone)]
pub(crate) struct Response {
    pub(crate) status: u8,
    pub(crate) body: String,
    /// How far the request moves the clock.
    pub(crate) seconds: u32,
}

/// What a step did.
pub(crate) struct StepRun {
    pub(crate) passed: bool,
    /// The step's standard output, then its standard error.
    pub(crate) log: String,
    /// The step's `GITHUB_OUTPUT` file, empty when the step wrote none.
    pub(crate) output: String,
    /// The arguments of the step's last API request, empty when the step made none.
    pub(crate) request: String,
    /// How many API requests the step made.
    pub(crate) requests: usize,
}

/// The text of a file in this repository.
pub(crate) fn source(path: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives in the workspace");
    fs::read_to_string(root.join(path)).expect("the workflow reads")
}

pub(crate) fn workflow(path: &str) -> Yaml {
    let parsed = YamlLoader::load_from_str(&source(path)).expect("the workflow parses");
    parsed[0].clone()
}

#[expect(
    clippy::disallowed_methods,
    reason = "the test harness supplies the workflow environment and scratch directories"
)]
pub(crate) fn command(program: &str, scratch: &Scratch, dir: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", &scratch.0);
    command
}

/// Runs the step of `job` with this `id`, in `dir`. `inputs` gives the value of each expression in
/// the step's `env`. `responses` holds one response for each request.
pub(crate) fn run_step(
    scratch: &Scratch,
    dir: &Path,
    job: &Yaml,
    id: &str,
    inputs: &[(&str, &str)],
    responses: &[Response],
) -> StepRun {
    let step = job["steps"]
        .as_vec()
        .expect("the job has steps")
        .iter()
        .find(|step| step["id"].as_str() == Some(id))
        .expect("the job has the step");
    let mut bash = command("bash", scratch, dir);
    for (name, value) in step["env"].as_hash().expect("the step has an environment") {
        let expression = value.as_str().expect("the environment value is text");
        let (_, value) = inputs
            .iter()
            .find(|(input, _)| *input == expression)
            .unwrap_or_else(|| panic!("unexpected workflow input {expression}"));
        bash.env(name.as_str().expect("an environment name"), value);
    }
    let mut script = step["run"]
        .as_str()
        .expect("the step runs a script")
        .to_owned();
    if !responses.is_empty() {
        fs::write(scratch.path("clock"), "1000000").expect("the clock is written");
        for (index, response) in responses.iter().enumerate() {
            for (name, value) in [
                ("response", response.body.clone()),
                ("status", response.status.to_string()),
                ("seconds", response.seconds.to_string()),
            ] {
                fs::write(scratch.path(&format!("{name}-{}", index + 1)), value)
                    .expect("the response is written");
            }
        }
        script = format!("{STUBS}{script}");
        bash.env("STUBS", &scratch.0)
            .env("RESPONSES", responses.len().to_string());
    }
    let result = bash
        .env("GITHUB_API_URL", "https://api.example.invalid")
        .env("GITHUB_REPOSITORY", "example/double")
        .env("GITHUB_OUTPUT", scratch.path("output"))
        .args(["--noprofile", "--norc", "-eo", "pipefail", "-c", &script])
        .output()
        .expect("Bash runs");
    StepRun {
        passed: result.status.success(),
        log: format!(
            "{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        ),
        output: fs::read_to_string(scratch.path("output")).unwrap_or_default(),
        request: fs::read_to_string(scratch.path("request")).unwrap_or_default(),
        requests: fs::read_to_string(scratch.path("requests"))
            .unwrap_or_default()
            .lines()
            .count(),
    }
}
