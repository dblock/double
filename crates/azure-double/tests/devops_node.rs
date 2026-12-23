//! Exercises the actual executable through the pinned, unmodified Azure DevOps Node client.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;

#[expect(dead_code, reason = "these tests use only part of the process helper")]
#[path = "support/child.rs"]
mod child;
#[expect(dead_code, reason = "these tests use only part of the instance helper")]
#[path = "support/instance.rs"]
mod instance;
#[expect(dead_code, reason = "these tests use only part of the shell helper")]
#[path = "support/shell.rs"]
mod shell;
#[expect(dead_code, reason = "these tests use only part of the TLS client")]
#[path = "support/tls_client.rs"]
mod tls_client;
#[path = "support/unseeded.rs"]
mod unseeded;

use instance::Instance;
use rustls::ClientConfig;
use tls_client::StateHome;

const BIN: &str = env!("CARGO_BIN_EXE_azure-double");
/// The fictional personal access token `azure-double-local`, with Basic authentication.
const PAT: &str = "Basic VnN0c0FnZW50OmF6dXJlLWRvdWJsZS1sb2NhbA==";

#[test]
fn released_node_client_scenarios() {
    let scenarios = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
        .join("clients")
        .join("azure-devops");
    let status = Command::new("node")
        .args([
            "--test",
            "projects.test.js",
            "git.test.js",
            "reads.test.js",
            "evidence.test.js",
            "policies.test.js",
            "entra.test.js",
            "extension.test.js",
            "pipelines.test.js",
        ])
        .current_dir(scenarios)
        .env("AZURE_DOUBLE_BIN", env!("CARGO_BIN_EXE_azure-double"))
        .env_remove("ADO_EXTENSION_VSIX")
        .status()
        .expect(
            "install Node.js and restore the pinned scenario packages before running engine tests",
        );
    assert!(
        status.success(),
        "the released Node client's scenarios failed: {status}"
    );
}

/// The variables `certificate env` prints, which make the programs that get them trust the
/// installation root in `state`.
fn trust_variables(state: &StateHome) -> Vec<(String, String)> {
    let (name, value) = state.variable();
    let output = unseeded::command(BIN)
        .args(["certificate", "env"])
        .env(name, value)
        .env_remove("SSL_CERT_DIR")
        .env_remove("NODE_EXTRA_CA_CERTS")
        .output()
        .expect("azure-double runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let environment = String::from_utf8(output.stdout).expect("certificate env prints UTF-8");
    let names = ["SSL_CERT_DIR", "NODE_EXTRA_CA_CERTS"];
    names
        .map(str::to_owned)
        .into_iter()
        .zip(shell::evaluated(&environment, &names))
        .collect()
}

/// Runs the released, unmodified Azure Pipelines agent against a fresh Azure Double.
///
/// `AZURE_PIPELINES_AGENT_DIR` names an unpacked agent 5.282.0 release, and
/// `CMDLINE_TASK_PACKAGE` names a `devops task install` package that holds the
/// `CmdLine` 2.283.0 task zip. The agent trusts the installation root through
/// `SSL_CERT_DIR`, which .NET reads on Linux and not on macOS.
struct PipelinesAgent {
    instance: Instance,
    client: Arc<ClientConfig>,
    port: u16,
    origin: String,
    work: std::path::PathBuf,
    requests: std::path::PathBuf,
    trust: Vec<(String, String)>,
    _state: StateHome,
}

impl PipelinesAgent {
    #[expect(
        clippy::disallowed_methods,
        reason = "the test harness owns its environment, arguments, and scratch directories"
    )]
    fn configure() -> (Self, std::process::Output) {
        let release = std::env::var_os("AZURE_PIPELINES_AGENT_DIR")
            .expect("set AZURE_PIPELINES_AGENT_DIR to an unpacked agent 5.282.0 release");
        // Each test runs on its own thread, which names its scratch files.
        let name = std::thread::current().name().unwrap_or("agent").to_owned();
        let work =
            std::env::temp_dir().join(format!("azure-double-agent-{}-{name}", std::process::id()));
        let requests = work.with_extension("requests.jsonl");
        let copied = Command::new("cp")
            .arg("-R")
            .arg(&release)
            .arg(&work)
            .status()
            .expect("copy the agent release");
        assert!(copied.success(), "copying the agent release failed");
        let state = StateHome::new(&format!("devops-agent-{name}"));
        let instance = Instance::start_with(
            BIN,
            &[
                "--devops-origin",
                "https://localhost:0",
                "--request-log",
                requests.to_str().expect("a UTF-8 path"),
            ],
            &[state.variable()],
        );
        let listener = instance.endpoint("devOps").trim_end_matches('/').to_owned();
        let port = listener
            .rsplit(':')
            .next()
            .and_then(|port| port.parse().ok())
            .expect("the Azure DevOps listener has a port");
        let agent = Self {
            client: tls_client::client(&tls_client::export_root(BIN, &state)),
            port,
            origin: format!("{listener}/contoso"),
            instance,
            work,
            requests,
            trust: trust_variables(&state),
            _state: state,
        };
        let output = Command::new("./config.sh")
            .args([
                "--unattended",
                "--auth",
                "pat",
                "--token",
                "azure-double-local",
            ])
            .args(["--pool", "Default", "--agent", "agent-one"])
            .arg("--url")
            .arg(&agent.origin)
            .current_dir(&agent.work)
            .envs(agent.trust.iter().cloned())
            .output()
            .expect("run config.sh");
        (agent, output)
    }

    fn manage(&self, args: &[&str]) -> serde_json::Value {
        self.instance
            .run_json(&[args, &["--organization", "contoso"]].concat())
    }

    /// Queues a `CmdLine` job, runs `run.sh --once`, and returns the job the agent reported.
    #[expect(
        clippy::disallowed_methods,
        reason = "the test harness owns its environment, arguments, and scratch directories"
    )]
    fn run_once(&self, script: &str) -> serde_json::Value {
        let package = std::env::var("CMDLINE_TASK_PACKAGE")
            .expect("set CMDLINE_TASK_PACKAGE to the CmdLine 2.283.0 task package");
        self.manage(&["devops", "task", "install", "--package", &package]);
        let queued = self.manage(&["devops", "job", "queue", "--script", script]);
        let request = queued["requestId"].to_string();
        let status = Command::new("./run.sh")
            .arg("--once")
            .current_dir(&self.work)
            .envs(self.trust.iter().cloned())
            .stdout(std::process::Stdio::null())
            .status()
            .expect("run run.sh --once");
        assert!(status.success(), "run.sh --once failed: {status}");
        self.manage(&["devops", "job", "show", "--request-id", &request])
    }

    /// The agents named `agent-one` that Agents - List returns to a separate request with the
    /// fictional token.
    fn agents(&self) -> serde_json::Value {
        let (status, _, body) = tls_client::request_at(
            &self.client,
            "localhost",
            self.port,
            "GET",
            "/contoso/_apis/distributedtask/pools/1/agents?agentName=agent-one",
            &[("Authorization", PAT)],
            b"",
        );
        assert_eq!(status, 200, "Agents - List failed");
        serde_json::from_slice::<serde_json::Value>(&body).expect("Agents - List answers JSON")
            ["value"]
            .clone()
    }

    /// The status Sessions - Create answers for a bearer token the organization didn't issue.
    fn forged_session(&self) -> u16 {
        tls_client::request_at(
            &self.client,
            "localhost",
            self.port,
            "POST",
            "/contoso/_apis/distributedtask/pools/1/sessions",
            &[
                ("Authorization", "Bearer forged-token"),
                ("Content-Type", "application/json"),
            ],
            br#"{"ownerName":"agent-one"}"#,
        )
        .0
    }

    fn answered(&self) -> Vec<String> {
        std::fs::read_to_string(&self.requests)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .map(|entry| {
                format!(
                    "{} {}",
                    entry["answeredBy"].as_str().unwrap_or_default(),
                    entry["status"]
                )
            })
            .collect()
    }
}

/// The timeline record the agent reported for the job's single `CmdLine` step.
fn step_record(job: &serde_json::Value) -> &serde_json::Value {
    let steps: Vec<_> = job["records"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|record| record["type"] == "Task" && record["refName"] == "CmdLine")
        .collect();
    assert_eq!(steps.len(), 1, "no single CmdLine step record: {job}");
    steps[0]
}

impl Drop for PipelinesAgent {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.work);
        let _ = std::fs::remove_file(&self.requests);
    }
}

#[test]
#[ignore = "needs Linux and AZURE_PIPELINES_AGENT_DIR with the released Azure Pipelines agent"]
fn configure_agent_pat() {
    let (agent, output) = PipelinesAgent::configure();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "config.sh failed: {stdout}");
    assert!(stdout.contains("Successfully added the agent"), "{stdout}");
    assert!(
        agent.work.join(".agent").exists(),
        "config.sh saved no settings"
    );
    let found = agent.agents();
    assert_eq!(found.as_array().map(Vec::len), Some(1), "{found}");
    let registered = &found[0];
    assert!(registered["id"].is_u64(), "{registered}");
    assert_eq!(registered["name"], "agent-one", "{registered}");
    assert_eq!(registered["version"], "5.282.0", "{registered}");
    let authorization = &registered["authorization"];
    assert!(
        authorization["clientId"]
            .as_str()
            .is_some_and(|id| !id.is_empty()),
        "{registered}"
    );
    assert!(
        authorization["authorizationUrl"]
            .as_str()
            .is_some_and(|url| url.starts_with("https://")),
        "{registered}"
    );
}

#[test]
#[ignore = "needs Linux, AZURE_PIPELINES_AGENT_DIR, and CMDLINE_TASK_PACKAGE"]
fn agent_oauth_token() {
    let (agent, output) = PipelinesAgent::configure();
    assert!(output.status.success(), "config.sh failed");
    assert_eq!(
        agent.forged_session(),
        401,
        "Sessions - Create took a forged token"
    );
    let job = agent.run_once("echo hello");
    assert_eq!(job["state"], "completed", "{job}");
    let answered = agent.answered();
    let token = answered
        .iter()
        .position(|line| line == "route:devops.agent.token 200")
        .expect("the agent exchanged its client assertion for a token");
    assert!(
        answered[token..].contains(&"route:devops.agent.sessions.create 200".to_owned()),
        "the agent didn't create a session with the issued token: {answered:?}"
    );
}

#[test]
#[ignore = "needs Linux, AZURE_PIPELINES_AGENT_DIR, and CMDLINE_TASK_PACKAGE"]
fn run_once_takes_queued_job() {
    let (agent, output) = PipelinesAgent::configure();
    assert!(output.status.success(), "config.sh failed");
    let job = agent.run_once("echo hello");
    assert_eq!(job["state"], "completed", "{job}");
    assert!(
        job["log"].as_str().is_some_and(|log| !log.is_empty()),
        "{job}"
    );
    let answered = agent.answered();
    assert!(
        answered.contains(&"route:devops.agent.tasks.get 200".to_owned()),
        "the agent didn't download its task: {answered:?}"
    );
}

#[test]
#[ignore = "needs Linux, AZURE_PIPELINES_AGENT_DIR, and CMDLINE_TASK_PACKAGE"]
fn script_step_succeeded() {
    let (agent, output) = PipelinesAgent::configure();
    assert!(output.status.success(), "config.sh failed");
    let job = agent.run_once("echo hello");
    assert_eq!(job["result"], "succeeded", "{job}");
    let step = step_record(&job);
    assert_eq!(step["state"], "completed", "{step}");
    assert_eq!(step["result"], "succeeded", "{step}");
    let log = job["log"].as_str().unwrap_or_default();
    assert!(log.lines().any(|line| line.ends_with(" hello")), "{log}");
}

#[test]
#[ignore = "needs Linux, AZURE_PIPELINES_AGENT_DIR, and CMDLINE_TASK_PACKAGE"]
fn script_step_nonzero_exit_failed() {
    let (agent, output) = PipelinesAgent::configure();
    assert!(output.status.success(), "config.sh failed");
    let job = agent.run_once("echo before-exit; exit 3");
    assert_eq!(job["result"], "failed", "{job}");
    assert_eq!(step_record(&job)["result"], "failed", "{job}");
    let log = job["log"].as_str().unwrap_or_default();
    assert!(log.contains("before-exit"), "{log}");
}
