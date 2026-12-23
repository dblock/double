//! Runs stock Git against the product listener. Only fixture writes and readback use REST.

#![expect(
    clippy::disallowed_methods,
    reason = "the acceptance driver reads its own inputs and creates isolated scratch directories"
)]

use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, Output};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

const MARKER: &str = "azure-double-local";
const ZERO: &str = "0000000000000000000000000000000000000000";
const MAIN: &str = "refs/heads/main";

struct Fixture {
    home: PathBuf,
    origin: String,
    root: PathBuf,
    git: PathBuf,
    project: String,
    repository: String,
    rest: String,
}

#[derive(Clone, Copy)]
enum Auth {
    Header(&'static str),
    Bearer,
    Askpass { proactive: bool, wrong: bool },
}

impl Fixture {
    fn new(name: &str) -> Self {
        let home = std::env::temp_dir().join(format!("devops-git-{}-{name}", std::process::id()));
        let endpoint = std::env::var("DEVOPS_ORIGIN").expect("set DEVOPS_ORIGIN");
        let endpoint = endpoint.trim_end_matches('/');
        assert!(
            endpoint
                .strip_prefix("https://localhost:")
                .and_then(|port| port.parse::<u16>().ok())
                .is_some()
        );
        let root = fs::canonicalize(std::env::var_os("DEVOPS_ROOT").expect("set DEVOPS_ROOT"))
            .expect("read the product's root certificate");
        let git = fs::canonicalize(std::env::var_os("DEVOPS_GIT").expect("set DEVOPS_GIT"))
            .expect("find the pinned Git executable");
        fs::create_dir(&home).expect("create isolated Git home");
        let mut fixture = Self {
            home,
            origin: format!("{endpoint}/git-fixture-{name}-{}", std::process::id()),
            root,
            git,
            project: format!("Workshop {name}"),
            repository: format!("library-{name}"),
            rest: String::new(),
        };
        let output = fixture.git(None, None, &["--version"]);
        assert_eq!(success(&output), b"git version 2.98.0\n");
        fixture.api(
            "POST",
            "_apis/projects",
            &json!({
                "name": fixture.project, "visibility": "private",
                "capabilities": {
                    "versioncontrol": { "sourceControlType": "Git" },
                    "processTemplate": { "templateTypeId": "6b724908-ef14-45cf-84f8-768b5384da45" }
                }
            }),
        );
        let projects = fixture.api("GET", "_apis/projects", &Value::Null);
        let project_id = projects["value"]
            .as_array()
            .expect("project list")
            .iter()
            .find(|project| project["name"] == fixture.project)
            .and_then(|project| project["id"].as_str())
            .expect("created project ID");
        let repositories = format!("{project_id}/_apis/git/repositories");
        let repository = fixture.api("POST", &repositories, &json!({"name": fixture.repository}));
        fixture.rest = format!(
            "{repositories}/{}",
            repository["id"].as_str().expect("repository ID")
        );
        fixture
    }

    fn api(&self, method: &str, path: &str, body: &Value) -> Value {
        let mut curl = Command::new("curl");
        curl.env_clear()
            .args([
                "--disable",
                "--noproxy",
                "*",
                "--silent",
                "--show-error",
                "--fail-with-body",
                "--max-time",
                "10",
                "--cacert",
            ])
            .arg(&self.root)
            .args([
                "--request",
                method,
                "--header",
                &format!("Authorization: Bearer {MARKER}"),
            ]);
        if !body.is_null() {
            curl.args(["--json", &body.to_string()]);
        }
        let output = curl
            .arg(format!("{}/{path}?api-version=7.1", self.origin))
            .output()
            .expect("call the local fixture API");
        assert!(
            output.status.success(),
            "fixture REST {method} {path}: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        serde_json::from_slice(&output.stdout).expect("fixture response is JSON")
    }

    fn push(&self, branch: &str, old: &str, path: &str, kind: &str, text: &str) -> String {
        let response = self.api(
            "POST",
            &format!("{}/pushes", self.rest),
            &json!({
                "refUpdates": [{"name": branch, "oldObjectId": old}],
                "commits": [{"comment": format!("Change {text:?}"), "changes": [{
                    "changeType": kind, "item": {"path": path},
                    "newContent": {"content": text, "contentType": "rawtext"}
                }]}]
            }),
        );
        response["commits"][0]["commitId"]
            .as_str()
            .expect("pushed commit ID")
            .to_owned()
    }

    fn branch(&self, branch: &str, id: &str) {
        let response = self.api(
            "POST",
            &format!("{}/refs", self.rest),
            &json!([
                {"name": branch, "oldObjectId": ZERO, "newObjectId": id}
            ]),
        );
        assert_eq!(response["value"][0]["success"], true);
    }

    fn tip(&self, branch: &str) -> String {
        self.api("GET", &format!("{}/refs", self.rest), &Value::Null)["value"]
            .as_array()
            .expect("ref list")
            .iter()
            .find(|value| value["name"] == branch)
            .and_then(|value| value["objectId"].as_str())
            .expect("listed branch ID")
            .to_owned()
    }

    fn url(&self, project: &str, repository: &str) -> String {
        format!(
            "{}/{}/_git/{repository}",
            self.origin,
            project.replace(' ', "%20")
        )
    }

    fn clone(&self, auth: Auth, options: &[&str]) -> Output {
        self.clone_url(auth, options, &self.url(&self.project, &self.repository))
    }

    fn clone_url(&self, auth: Auth, options: &[&str], url: &str) -> Output {
        self.git(
            None,
            Some(auth),
            &[&["clone"][..], options, &[url, "checkout"]].concat(),
        )
    }

    fn local(&self, args: &[&str]) -> Output {
        self.git(Some("checkout"), None, args)
    }

    fn git(&self, directory: Option<&str>, auth: Option<Auth>, args: &[&str]) -> Output {
        let mut git = Command::new(&self.git);
        git.env_clear()
            .env("HOME", &self.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ALLOW_PROTOCOL", "https")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("LC_ALL", "C")
            .current_dir(directory.map_or_else(|| self.home.clone(), |name| self.home.join(name)))
            .args([
                "-c",
                "protocol.version=2",
                "-c",
                "core.autocrlf=false",
                "-c",
                "credential.helper=",
                "-c",
                "http.followRedirects=false",
            ])
            .args([
                "-c",
                "http.sslVerify=true",
                "-c",
                &format!("http.sslCAInfo={}", self.root.display()),
            ]);
        if let Some(auth) = auth {
            git.env("GIT_TRACE_PACKET", "1")
                .env("GIT_TRACE_CURL", "1")
                .env("GIT_TRACE_REDACT", "1")
                .env("GIT_TRACE_CURL_NO_DATA", "1");
            match auth {
                Auth::Header(user) => {
                    let value = STANDARD.encode(format!("{user}:{MARKER}"));
                    git.env("DEVOPS_GIT_HEADER", format!("Authorization: Basic {value}"))
                        .arg("--config-env=http.extraHeader=DEVOPS_GIT_HEADER");
                }
                Auth::Bearer => {
                    git.env(
                        "DEVOPS_GIT_HEADER",
                        format!("Authorization: Bearer {MARKER}"),
                    )
                    .arg("--config-env=http.extraHeader=DEVOPS_GIT_HEADER");
                }
                Auth::Askpass { proactive, wrong } => {
                    git.args([
                        "-c",
                        if proactive {
                            "http.proactiveAuth=basic"
                        } else {
                            "http.proactiveAuth=none"
                        },
                    ])
                    .env(
                        "GIT_ASKPASS",
                        std::env::current_exe().expect("find test executable"),
                    )
                    .env(
                        "DEVOPS_ASKPASS",
                        if wrong {
                            "wrong-fictional-marker"
                        } else {
                            MARKER
                        },
                    );
                }
            }
        }
        git.args(args).output().expect("run the pinned Git client")
    }

    fn rev(&self, name: &str) -> String {
        String::from_utf8_lossy(success(&self.local(&["rev-parse", name])))
            .trim()
            .to_owned()
    }
}

impl Drop for Fixture {
    #[expect(
        clippy::print_stderr,
        reason = "report cleanup errors without panicking in Drop"
    )]
    fn drop(&mut self) {
        if let Err(why) = fs::remove_dir_all(&self.home) {
            eprintln!("Could not clean the isolated Git home: {why}");
        }
    }
}

fn success(output: &Output) -> &[u8] {
    assert!(output.status.success(), "Git failed: {}", output.status);
    &output.stdout
}

fn trace(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_ascii_lowercase()
}

fn test_clone_by_name_from_rest_state() {
    let f = Fixture::new("history");
    let first = f.push(MAIN, ZERO, "/greeting.txt", "add", "first greeting\n");
    f.push(MAIN, &first, "/greeting.txt", "edit", "revised greeting\n");
    f.branch("refs/heads/snapshot", &first);
    let main = f.tip(MAIN);
    let snapshot = f.tip("refs/heads/snapshot");
    let output = f.clone(Auth::Header(""), &[]);
    success(&output);
    let traffic = trace(&output);
    assert!(traffic.contains("get /") && traffic.contains("info/refs?service=git-upload-pack"));
    assert!(traffic.contains("post /") && traffic.contains("/git-upload-pack"));
    assert_eq!(f.rev("HEAD"), main);
    assert_eq!(f.rev("refs/remotes/origin/main"), main);
    assert_eq!(f.rev("refs/remotes/origin/snapshot"), snapshot);
    assert_ne!(main, snapshot);
    assert_eq!(
        fs::read(f.home.join("checkout/greeting.txt")).expect("read cloned greeting"),
        b"revised greeting\n"
    );
    assert_eq!(
        success(&f.local(&["show", "origin/snapshot:greeting.txt"])),
        b"first greeting\n"
    );
}

fn test_clone_filter_full_pack_fallback() {
    let f = Fixture::new("filter");
    f.push(MAIN, ZERO, "/payload.txt", "add", "complete payload\n");
    let output = f.clone(
        Auth::Header("fixture-user"),
        &["--no-checkout", "--no-tags", "--filter=blob:none"],
    );
    success(&output);
    assert!(!trace(&output).contains("> filter "));
    assert!(!f.home.join("checkout/payload.txt").exists());
    assert_eq!(
        success(&f.local(&["show", "HEAD:payload.txt"])),
        b"complete payload\n"
    );
}

fn test_fetch_updated_branch_from_rest_push() {
    let f = Fixture::new("branch");
    let old = f.push(MAIN, ZERO, "/branch.txt", "add", "original branch\n");
    success(&f.clone(Auth::Header(""), &[]));
    assert_eq!(f.rev("refs/remotes/origin/main"), old);
    f.push(MAIN, &old, "/branch.txt", "edit", "new branch contents\n");
    let tip = f.tip(MAIN);
    let output = f.git(
        Some("checkout"),
        Some(Auth::Askpass {
            proactive: true,
            wrong: false,
        }),
        &["fetch", "origin", "main"],
    );
    success(&output);
    let traffic = trace(&output);
    let (sent, _) = traffic
        .split_once("<= recv header: http/")
        .expect("first HTTP exchange");
    assert!(sent.contains("=> send header: authorization: basic "));
    assert_eq!(f.rev("refs/remotes/origin/main"), tip);
    assert_ne!(tip, old);
    assert_eq!(f.rev("HEAD"), old);
    assert_eq!(
        fs::read(f.home.join("checkout/branch.txt")).expect("read unchanged worktree"),
        b"original branch\n"
    );
    assert_eq!(
        success(&f.local(&["show", "origin/main:branch.txt"])),
        b"new branch contents\n"
    );
}

fn test_fetch_reachable_non_tip_commit() {
    let f = Fixture::new("commit");
    let old = f.push(MAIN, ZERO, "/history.txt", "add", "original\n");
    success(&f.clone(Auth::Header(""), &[]));
    let branch = "refs/heads/side";
    f.branch(branch, &old);
    let wanted = f.push(branch, &old, "/history.txt", "edit", "requested ancestor\n");
    let tip = f.push(branch, &wanted, "/history.txt", "edit", "later tip\n");
    assert_eq!(f.tip(branch), tip);
    assert_eq!(
        f.api("GET", &format!("{}/commits/{tip}", f.rest), &Value::Null)["parents"],
        json!([wanted])
    );
    assert_ne!(f.tip(MAIN), wanted);
    assert!(!f.local(&["cat-file", "-e", &wanted]).status.success());
    let output = f.git(
        Some("checkout"),
        Some(Auth::Header("")),
        &["fetch", "origin", &wanted],
    );
    success(&output);
    let traffic = trace(&output);
    assert!(traffic.contains("< version 2") && traffic.contains(&format!("> want {wanted}")));
    assert_eq!(f.rev("FETCH_HEAD"), wanted);
    assert_ne!(f.rev("FETCH_HEAD"), tip);
    assert_eq!(success(&f.local(&["cat-file", "-t", &wanted])), b"commit\n");
    assert_eq!(
        success(&f.local(&["show", "FETCH_HEAD:history.txt"])),
        b"requested ancestor\n"
    );
}

fn test_fetch_pull_request_merge_with_both_parents() {
    let f = Fixture::new("merge");
    let base = f.push(MAIN, ZERO, "/base.txt", "add", "base\n");
    success(&f.clone(Auth::Header(""), &[]));
    let branch = "refs/heads/feature";
    f.branch(branch, &base);
    let feature = f.push(branch, &base, "/feature.txt", "add", "feature\n");
    let main = f.push(MAIN, &base, "/main.txt", "add", "main\n");
    let created = f.api(
        "POST",
        &format!("{}/pullRequests", f.rest),
        &json!({ "sourceRefName": branch, "targetRefName": MAIN, "title": "Feature" }),
    );
    let completed = f.api(
        "PATCH",
        &format!("{}/pullRequests/{}", f.rest, created["pullRequestId"]),
        &json!({ "status": "completed", "lastMergeSourceCommit": { "commitId": feature } }),
    );
    let merge = completed["lastMergeCommit"]["commitId"]
        .as_str()
        .expect("merge commit ID")
        .to_owned();
    success(&f.git(
        Some("checkout"),
        Some(Auth::Header("")),
        &["fetch", "origin"],
    ));
    assert_eq!(f.rev("refs/remotes/origin/main"), merge);
    assert_eq!(
        success(&f.local(&["log", "-1", "--format=%P", "origin/main"])),
        format!("{main} {feature}\n").as_bytes()
    );
    success(&f.local(&["fsck", "--strict"]));
    assert_eq!(
        success(&f.local(&["show", "origin/main:feature.txt"])),
        b"feature\n"
    );
}

fn in_pack(f: &Fixture) -> u64 {
    String::from_utf8_lossy(success(&f.local(&["count-objects", "-v"])))
        .lines()
        .find_map(|line| line.strip_prefix("in-pack: "))
        .and_then(|count| count.parse().ok())
        .expect("count of packed objects")
}

fn test_clone_many_branches_with_gzip_request() {
    let f = Fixture::new("branches");
    let first = f.push(MAIN, ZERO, "/base.txt", "add", "shared base\n");
    let mut tips = Vec::new();
    for index in 1..=24 {
        let branch = format!("refs/heads/feature-{index}");
        f.branch(&branch, &first);
        let tip = f.push(
            &branch,
            &first,
            &format!("/feature-{index}.txt"),
            "add",
            "feature\n",
        );
        tips.push((format!("refs/remotes/origin/feature-{index}"), tip));
    }
    let output = f.clone(Auth::Header(""), &[]);
    success(&output);
    assert!(trace(&output).contains("=> send header: content-encoding: gzip"));
    for (name, tip) in tips {
        assert_eq!(f.rev(&name), tip);
    }
    success(&f.local(&["fsck", "--strict"]));
}

fn test_fetch_after_many_commits_sends_only_new_objects() {
    let f = Fixture::new("incremental");
    let mut tip = f.push(MAIN, ZERO, "/base.txt", "add", "shared base\n");
    success(&f.clone(Auth::Header(""), &[]));
    for index in 1..=25 {
        success(&f.local(&[
            "-c",
            "user.name=Fixture Author",
            "-c",
            "user.email=fixture@example.test",
            "commit",
            "--allow-empty",
            "-m",
            &format!("Local {index}"),
        ]));
        tip = f.push(
            MAIN,
            &tip,
            &format!("/log/entry-{index}.txt"),
            "add",
            &format!("entry {index}\n"),
        );
    }
    let before = in_pack(&f);
    let output = f.git(
        Some("checkout"),
        Some(Auth::Header("")),
        &["-c", "fetch.unpackLimit=1", "fetch", "origin", "main"],
    );
    success(&output);
    assert!(trace(&output).contains("=> send header: content-encoding: gzip"));
    assert_eq!(f.rev("refs/remotes/origin/main"), tip);
    // Each new commit brings its root tree, the log tree, and one blob.
    assert_eq!(in_pack(&f) - before, 25 * 4);
    assert_eq!(
        success(&f.local(&["show", "origin/main:log/entry-25.txt"])),
        b"entry 25\n"
    );
    success(&f.local(&["fsck", "--strict"]));
}

fn test_clone_with_bearer_header() {
    let f = Fixture::new("bearer");
    let tip = f.push(MAIN, ZERO, "/bearer.txt", "add", "bearer fixture\n");
    let output = f.clone(Auth::Bearer, &[]);
    success(&output);
    let traffic = trace(&output);
    assert!(
        traffic.contains("=> send header: authorization: bearer ")
            && !traffic.contains("http/1.1 401")
    );
    assert_eq!(f.rev("HEAD"), tip);
}

fn test_clone_after_basic_challenge() {
    let f = Fixture::new("challenge");
    let tip = f.push(MAIN, ZERO, "/challenge.txt", "add", "challenge fixture\n");
    let output = f.clone(
        Auth::Askpass {
            proactive: false,
            wrong: false,
        },
        &[],
    );
    success(&output);
    let traffic = trace(&output);
    let (first, retry) = traffic
        .split_once("http/1.1 401")
        .expect("401 on first discovery");
    assert!(!first.contains("=> send header: authorization:"));
    assert!(retry.contains("<= recv header: www-authenticate: basic"));
    assert!(retry.contains("=> send header: authorization: basic ") && retry.contains("post /"));
    assert_eq!(f.rev("HEAD"), tip);
}

fn test_clone_rejects_wrong_basic_password() {
    let f = Fixture::new("bad-marker");
    f.push(MAIN, ZERO, "/fixture.txt", "add", "existing fixture\n");
    let output = f.clone(
        Auth::Askpass {
            proactive: false,
            wrong: true,
        },
        &[],
    );
    assert!(!output.status.success());
    let traffic = trace(&output);
    let (_, retry) = traffic
        .split_once("http/1.1 401")
        .expect("401 on first discovery");
    assert!(retry.contains("=> send header: authorization: basic "));
    assert!(retry.contains("authentication failed") && !retry.contains("post /"));
    assert!(!f.home.join("checkout/.git").exists());
}

fn missing(f: &Fixture, project: &str, repository: &str) {
    let output = f.clone_url(Auth::Header(""), &[], &f.url(project, repository));
    assert!(!output.status.success());
    let traffic = trace(&output);
    assert!(traffic.contains("http/1.1 404") && traffic.contains("not found"));
    assert!(!f.home.join("checkout/.git").exists());
}

fn test_clone_missing_repository() {
    let f = Fixture::new("missing-repo");
    missing(&f, &f.project, "absent-library");
}

fn test_clone_missing_project() {
    let f = Fixture::new("missing-project");
    missing(&f, "Absent Workshop", &f.repository);
}

fn test_receive_pack_disabled_at_discovery() {
    let f = Fixture::new("read-only");
    f.push(MAIN, ZERO, "/fixture.txt", "add", "remote content\n");
    let before = f.tip(MAIN);
    success(&f.clone(Auth::Header(""), &[]));
    success(&f.local(&[
        "-c",
        "user.name=Fixture Author",
        "-c",
        "user.email=fixture@example.test",
        "commit",
        "--allow-empty",
        "-m",
        "Local child",
    ]));
    let output = f.git(
        Some("checkout"),
        Some(Auth::Header("")),
        &["push", "origin", "HEAD:refs/heads/main"],
    );
    assert!(!output.status.success());
    let traffic = trace(&output);
    assert!(
        traffic.contains("info/refs?service=git-receive-pack") && traffic.contains("http/1.1 403")
    );
    assert!(traffic.contains("git-receive-pack is unsupported"));
    assert!(!traffic.contains("=> send header: post /"));
    assert_eq!(f.tip(MAIN), before);
}

fn main() {
    if let Some(value) = std::env::var_os("DEVOPS_ASKPASS") {
        let prompt = std::env::args().nth(1).expect("Git credential prompt");
        let answer = if prompt.starts_with("Username") {
            "fixture-user".into()
        } else {
            assert!(prompt.starts_with("Password"));
            value.to_string_lossy()
        };
        writeln!(io::stdout().lock(), "{answer}").expect("answer the Git askpass prompt");
        return;
    }
    let mut args = std::env::args().skip(1);
    match (args.next().as_deref(), args.next()) {
        (Some("--test"), Some(name)) => match name.as_str() {
            "test_clone_by_name_from_rest_state" => test_clone_by_name_from_rest_state(),
            "test_clone_filter_full_pack_fallback" => test_clone_filter_full_pack_fallback(),
            "test_fetch_updated_branch_from_rest_push" => {
                test_fetch_updated_branch_from_rest_push();
            }
            "test_fetch_reachable_non_tip_commit" => test_fetch_reachable_non_tip_commit(),
            "test_fetch_pull_request_merge_with_both_parents" => {
                test_fetch_pull_request_merge_with_both_parents();
            }
            "test_clone_many_branches_with_gzip_request" => {
                test_clone_many_branches_with_gzip_request();
            }
            "test_fetch_after_many_commits_sends_only_new_objects" => {
                test_fetch_after_many_commits_sends_only_new_objects();
            }
            "test_clone_with_bearer_header" => test_clone_with_bearer_header(),
            "test_clone_after_basic_challenge" => test_clone_after_basic_challenge(),
            "test_clone_rejects_wrong_basic_password" => test_clone_rejects_wrong_basic_password(),
            "test_clone_missing_repository" => test_clone_missing_repository(),
            "test_clone_missing_project" => test_clone_missing_project(),
            "test_receive_pack_disabled_at_discovery" => test_receive_pack_disabled_at_discovery(),
            _ => panic!("Unknown Git acceptance test: {name}"),
        },
        _ => panic!("Use --test with a named Git acceptance test"),
    }
}
