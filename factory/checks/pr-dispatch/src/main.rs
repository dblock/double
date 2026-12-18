//! Lists the open pull requests in `Azure/double` that are ready for a maintainer's review.
//!
//! The command reads the signed-in GitHub login and the open pull requests through GitHub CLI,
//! and prints one compact JSON array. It only reads: it starts no agent, posts nothing, and
//! keeps no state.
mod select;

use serde::de::DeserializeOwned;
use serde_json::Value;
use std::{
    env,
    io::{self, Write},
    path::Path,
    process::{Command, ExitCode, Stdio},
};

const USAGE: &str = "usage: pr-dispatch";

const LOGIN: [&str; 6] = [
    "api",
    "graphql",
    "--hostname",
    "github.com",
    "-f",
    "query=query { viewer { login } }",
];

const REPOSITORY: &str = "github.com/Azure/double";

const FIELDS: &str = "author,headRefOid,isDraft,number,statusCheckRollup";

fn main() -> ExitCode {
    if env::args_os().len() > 1 {
        return say(&mut io::stderr().lock(), USAGE, 2);
    }
    let (queue, warnings) = match dispatch() {
        Ok(result) => result,
        Err(error) => return say(&mut io::stderr().lock(), &error, 1),
    };
    let mut err = io::stderr().lock();
    for warning in &warnings {
        // A warning that can't be written is dropped, so the queue still reaches its reader.
        let _ = writeln!(err, "{warning}");
    }
    match writeln!(io::stdout().lock(), "{queue}") {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => say(&mut err, &format!("cannot write the queue: {error}"), 1),
    }
}

/// Writes `line` and returns `code`, or 1 when the line can't be written.
fn say(out: &mut impl Write, line: &str, code: u8) -> ExitCode {
    match writeln!(out, "{line}") {
        Ok(()) => ExitCode::from(code),
        Err(_) => ExitCode::FAILURE,
    }
}

/// Reads the login and the open pull requests, and returns the queue as compact JSON with the
/// warnings about candidates it may be missing.
fn dispatch() -> Result<(String, Vec<String>), String> {
    let viewer: Value = gh(&LOGIN)?;
    let login = viewer
        .pointer("/data/viewer/login")
        .and_then(Value::as_str)
        .filter(|login| !login.is_empty())
        .ok_or("GitHub did not return the signed-in login.")?;
    let limit = select::PULL_LIMIT.to_string();
    let pulls: Vec<select::Pull> = gh(&[
        "pr", "list", "--repo", REPOSITORY, "--state", "open", "--limit", &limit, "--json", FIELDS,
    ])?;
    let selection = select::queue(&pulls, login);
    let queue = serde_json::to_string(&selection.queue).map_err(|error| error.to_string())?;
    Ok((queue, selection.warnings))
}

/// Runs GitHub CLI without prompts or telemetry and parses its output as JSON.
fn gh<T: DeserializeOwned>(args: &[&str]) -> Result<T, String> {
    call(Path::new("gh"), args)
}

/// Runs `program` as GitHub CLI with `args` and parses its output as JSON.
fn call<T: DeserializeOwned>(program: &Path, args: &[&str]) -> Result<T, String> {
    let out = Command::new(program)
        .args(args)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_TELEMETRY", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|error| format!("cannot run GitHub CLI: {error}"))?;
    if !out.status.success() {
        return Err(match out.status.code() {
            Some(code) => format!("GitHub CLI failed with exit code {code}."),
            None => "GitHub CLI failed without an exit code.".to_owned(),
        });
    }
    serde_json::from_slice(&out.stdout)
        .map_err(|error| format!("GitHub CLI returned unexpected JSON: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_cant_start_is_an_error() {
        let absent = env::temp_dir()
            .join(format!("pr-dispatch-{}-absent", std::process::id()))
            .join("gh");
        assert!(!absent.exists());
        let error = call::<Value>(&absent, &LOGIN).unwrap_err();
        assert!(error.starts_with("cannot run GitHub CLI: "), "{error}");
    }
}
