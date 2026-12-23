//! Runs stock Git against the product listener. Only fixture writes and readback use REST.

#![expect(
    clippy::disallowed_methods,
    reason = "the acceptance driver reads its own inputs and creates isolated scratch directories"
)]

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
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

/// The fixture's REST calls, which the driver also makes when Git runs it as a hook.
struct Rest<'a> {
    origin: &'a str,
    root: &'a Path,
}

impl Rest<'_> {
    fn curl(&self) -> Command {
        let mut curl = Command::new("curl");
        curl.env_clear()
            .args([
                "--disable",
                "--noproxy",
                "*",
                "--silent",
                "--show-error",
                "--max-time",
                "10",
                "--cacert",
            ])
            .arg(self.root)
            .args(["--header", &format!("Authorization: Bearer {MARKER}")]);
        curl
    }

    fn call(&self, method: &str, path: &str, body: &Value) -> Value {
        let mut curl = self.curl();
        curl.args(["--fail-with-body", "--request", method]);
        if !body.is_null() {
            curl.args(["--json", &body.to_string()]);
        }
        let separator = if path.contains('?') { '&' } else { '?' };
        let output = curl
            .arg(format!("{}/{path}{separator}api-version=7.1", self.origin))
            .output()
            .expect("call the local fixture API");
        assert!(
            output.status.success(),
            "fixture REST {method} {path}: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        serde_json::from_slice(&output.stdout).expect("fixture response is JSON")
    }
}

fn text_push(branch: &str, old: &str, path: &str, kind: &str, text: &str) -> Value {
    json!({
        "refUpdates": [{"name": branch, "oldObjectId": old}],
        "commits": [{"comment": format!("Change {text:?}"), "changes": [{
            "changeType": kind, "item": {"path": path},
            "newContent": {"content": text, "contentType": "rawtext"}
        }]}]
    })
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
        Rest {
            origin: &self.origin,
            root: &self.root,
        }
        .call(method, path, body)
    }

    fn push(&self, branch: &str, old: &str, path: &str, kind: &str, text: &str) -> String {
        let response = self.api(
            "POST",
            &format!("{}/pushes", self.rest),
            &text_push(branch, old, path, kind, text),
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

const AUTHOR: [&str; 4] = [
    "-c",
    "user.name=Fixture Author",
    "-c",
    "user.email=fixture@example.test",
];

fn commit(f: &Fixture, path: &str, text: Option<&str>, message: &str) -> String {
    if let Some(text) = text {
        let file = f.home.join("checkout").join(path);
        fs::create_dir_all(file.parent().expect("file directory")).expect("create directory");
        fs::write(&file, text).expect("write fixture file");
        success(&f.local(&["add", path]));
    } else {
        success(&f.local(&["rm", "-q", path]));
    }
    success(&f.local(&[&AUTHOR[..], &["commit", "-q", "-m", message]].concat()));
    f.rev("HEAD")
}

fn push(f: &Fixture, args: &[&str]) -> Output {
    f.git(
        Some("checkout"),
        Some(Auth::Header("")),
        &[&["push"][..], args].concat(),
    )
}

fn rest(f: &Fixture, path: &str) -> Value {
    f.api("GET", &format!("{}/{path}", f.rest), &Value::Null)
}

fn test_push_new_branch_with_several_commits() {
    let f = Fixture::new("push-branch");
    let notes = "shared line\n".repeat(40);
    let base = f.push(MAIN, ZERO, "/notes.txt", "add", &notes);
    success(&f.clone(Auth::Header(""), &[]));
    success(&f.local(&["switch", "-q", "-c", "feature"]));
    // Editing a file the server has makes Git send a thin pack with a delta against it.
    let edit = commit(
        &f,
        "notes.txt",
        Some(&format!("{notes}added\n")),
        "Edit notes",
    );
    let add = commit(
        &f,
        "docs/guide.md",
        Some("# Guide\n"),
        "Add guide\n\nWith a body.",
    );
    let tip = commit(&f, "notes.txt", None, "Remove notes");
    let output = push(&f, &["origin", "feature"]);
    success(&output);
    let traffic = trace(&output);
    assert!(traffic.contains("info/refs?service=git-receive-pack"));
    assert!(traffic.contains("post /") && traffic.contains("/git-receive-pack"));
    assert!(traffic.contains("unpack ok") && traffic.contains("ok refs/heads/feature"));
    assert_eq!(f.tip("refs/heads/feature"), tip);
    assert_eq!(f.tip(MAIN), base);

    let pushed = rest(&f, &format!("commits/{add}"));
    assert_eq!(pushed["parents"], json!([edit]));
    assert_eq!(pushed["comment"], "Add guide\n\nWith a body.");
    assert_eq!(pushed["author"]["email"], "fixture@example.test");
    assert_eq!(
        pushed["changeCounts"],
        json!({"Add": 1, "Edit": 0, "Delete": 0})
    );
    assert_eq!(
        rest(&f, &format!("commits/{tip}"))["changeCounts"]["Delete"],
        1
    );
    let record = rest(&f, "pushes/2?includeCommits=16&includeRefUpdates=true");
    assert_eq!(
        record["refUpdates"],
        json!([{"name": "refs/heads/feature", "oldObjectId": ZERO, "newObjectId": tip}])
    );
    assert_eq!(record["commits"].as_array().expect("push commits").len(), 3);
    let item = rest(
        &f,
        "items?path=/docs/guide.md&versionDescriptor.version=feature&includeContent=true",
    );
    assert_eq!(item["content"], "# Guide\n");

    let url = f.url(&f.project, &f.repository);
    success(&f.git(
        None,
        Some(Auth::Header("")),
        &["clone", "-q", "--branch", "feature", &url, "fresh"],
    ));
    success(&f.git(Some("fresh"), None, &["fsck", "--strict"]));
    assert_eq!(
        fs::read(f.home.join("fresh/docs/guide.md")).expect("read pushed guide"),
        b"# Guide\n"
    );
}

fn test_push_fast_forward_then_force() {
    let f = Fixture::new("push-force");
    f.push(MAIN, ZERO, "/fixture.txt", "add", "remote content\n");
    success(&f.clone(Auth::Header(""), &[]));
    let forward = commit(&f, "next.txt", Some("next\n"), "Next");
    success(&push(&f, &["origin", "main"]));
    assert_eq!(f.tip(MAIN), forward);

    success(&f.local(&["reset", "-q", "--hard", "HEAD~1"]));
    let diverged = commit(&f, "other.txt", Some("other\n"), "Diverge");
    let output = push(&f, &["origin", "main"]);
    assert!(!output.status.success());
    let traffic = trace(&output);
    assert!(traffic.contains("[rejected]") && !traffic.contains("post /"));
    assert_eq!(f.tip(MAIN), forward);

    success(&push(&f, &["--force", "origin", "main"]));
    assert_eq!(f.tip(MAIN), diverged);
    let record = rest(&f, "pushes/3?includeRefUpdates=true");
    assert_eq!(record["refUpdates"][0]["oldObjectId"], forward.as_str());
    assert_eq!(record["refUpdates"][0]["newObjectId"], diverged.as_str());
}

fn refused(f: &Fixture, args: &[&str], reason: &str) {
    let output = push(f, args);
    assert!(!output.status.success());
    let traffic = trace(&output);
    assert!(traffic.contains("[remote rejected]") && traffic.contains(reason));
}

fn test_push_refuses_what_the_store_cannot_hold() {
    let f = Fixture::new("push-refused");
    let base = f.push(MAIN, ZERO, "/fixture.txt", "add", "remote content\n");
    success(&f.clone(Auth::Header(""), &[]));
    success(&f.local(&["switch", "-q", "-c", "exec"]));
    fs::write(f.home.join("checkout/run.sh"), "echo run\n").expect("write script");
    success(&f.local(&["add", "--chmod=+x", "run.sh"]));
    success(&f.local(&[&AUTHOR[..], &["commit", "-q", "-m", "Executable"]].concat()));
    refused(&f, &["origin", "exec"], "executable files are unsupported");

    success(&f.local(&[&AUTHOR[..], &["tag", "-a", "v1", "-m", "Version", "main"]].concat()));
    refused(&f, &["origin", "v1"], "tags are unsupported");

    assert_eq!(rest(&f, "refs")["count"], 1);
    assert_eq!(f.tip(MAIN), base);
}

fn test_push_merge_then_delete_branches() {
    let f = Fixture::new("push-merge");
    f.push(MAIN, ZERO, "/fixture.txt", "add", "remote content\n");
    success(&f.clone(Auth::Header(""), &[]));
    success(&f.local(&["switch", "-q", "-c", "side"]));
    let side = commit(&f, "side.txt", Some("side\n"), "Side");
    success(&push(&f, &["origin", "side"]));
    success(&f.local(&["switch", "-q", "main"]));
    let main = commit(&f, "main.txt", Some("main\n"), "Main");
    success(
        &f.local(
            &[
                &AUTHOR[..],
                &["merge", "-q", "--no-ff", "-m", "Merge side", "side"],
            ]
            .concat(),
        ),
    );
    let merge = f.rev("HEAD");
    success(&push(&f, &["origin", "main"]));
    assert_eq!(f.tip(MAIN), merge);
    let merged = rest(&f, &format!("commits/{merge}"));
    assert_eq!(merged["parents"], json!([main, side]));
    assert_eq!(
        merged["changeCounts"],
        json!({"Add": 1, "Edit": 0, "Delete": 0})
    );
    let record = rest(&f, "pushes/3?includeCommits=16");
    assert_eq!(record["commits"].as_array().expect("push commits").len(), 2);

    let url = f.url(&f.project, &f.repository);
    success(&f.git(
        None,
        Some(Auth::Header("")),
        &["clone", "-q", &url, "fresh"],
    ));
    success(&f.git(Some("fresh"), None, &["fsck", "--strict"]));
    assert_eq!(
        success(&f.git(Some("fresh"), None, &["log", "-1", "--format=%P"])),
        format!("{main} {side}\n").as_bytes()
    );

    let output = push(&f, &["origin", "--delete", "side"]);
    success(&output);
    assert!(trace(&output).contains("ok refs/heads/side"));
    assert!(
        rest(&f, "refs")["value"]
            .as_array()
            .expect("refs")
            .iter()
            .all(|item| item["name"] != "refs/heads/side")
    );

    refused(
        &f,
        &["origin", "--delete", "main"],
        "deleting the repository's default branch is unsupported",
    );
    success(&f.local(&["switch", "-q", "-c", "review"]));
    commit(&f, "review.txt", Some("review\n"), "Review");
    success(&push(&f, &["origin", "review"]));
    f.api(
        "POST",
        &format!("{}/pullRequests", f.rest),
        &json!({ "sourceRefName": "refs/heads/review", "targetRefName": MAIN, "title": "Review" }),
    );
    refused(
        &f,
        &["origin", "--delete", "review"],
        "deleting a branch that an active pull request names as its source or target is unsupported",
    );
    assert_eq!(f.tip(MAIN), merge);
    assert_eq!(rest(&f, "refs")["count"], 2);
}

fn test_push_to_pull_request_source_adds_iteration() {
    let f = Fixture::new("push-iteration");
    let base = f.push(MAIN, ZERO, "/fixture.txt", "add", "remote content\n");
    f.branch("refs/heads/review", &base);
    let created = f.api(
        "POST",
        &format!("{}/pullRequests", f.rest),
        &json!({ "sourceRefName": "refs/heads/review", "targetRefName": MAIN, "title": "Review" }),
    );
    let id = &created["pullRequestId"];
    success(&f.clone(Auth::Header(""), &[]));
    success(&f.local(&["switch", "-q", "review"]));
    let tip = commit(&f, "review.txt", Some("review\n"), "Review");
    success(&push(&f, &["origin", "review"]));
    let iterations = rest(&f, &format!("pullRequests/{id}/iterations"));
    assert_eq!(iterations["count"], 2);
    let pushed = &iterations["value"][1];
    assert_eq!(pushed["id"], 2);
    assert_eq!(pushed["sourceRefCommit"]["commitId"], tip.as_str());
    assert_eq!(pushed["targetRefCommit"]["commitId"], base.as_str());
    assert_eq!(pushed["commonRefCommit"]["commitId"], base.as_str());
    assert_eq!(
        rest(&f, &format!("pullRequests/{id}"))["lastMergeSourceCommit"]["commitId"],
        tip.as_str()
    );
}

fn test_push_streams_a_large_pack_after_the_probe() {
    use std::fmt::Write as _;

    let f = Fixture::new("push-large");
    f.push(MAIN, ZERO, "/fixture.txt", "add", "remote content\n");
    success(&f.clone(Auth::Header(""), &[]));
    // Text that zlib can't shrink below http.postBuffer, so Git probes and then streams.
    let mut state = 0x2545_f491_u32;
    let mut text = String::new();
    for index in 0..40_000 {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let end = if index % 8 == 7 { '\n' } else { ' ' };
        write!(text, "{state:08x}{end}").expect("a String accepts text");
    }
    let tip = commit(&f, "large.txt", Some(&text), "Large");
    let output = f.git(
        Some("checkout"),
        Some(Auth::Header("")),
        &["-c", "http.postBuffer=65536", "push", "origin", "main"],
    );
    success(&output);
    let traffic = trace(&output);
    assert!(traffic.contains("=> send header: content-length: 4"));
    assert!(traffic.contains("=> send header: transfer-encoding: chunked"));
    assert_eq!(f.tip(MAIN), tip);
    let item = rest(&f, "items?path=/large.txt&includeContent=true");
    assert_eq!(item["content"], text.as_str());
}

fn test_atomic_push_after_the_branch_moves() {
    let f = Fixture::new("push-atomic");
    let base = f.push(MAIN, ZERO, "/fixture.txt", "add", "remote content\n");
    success(&f.clone(Auth::Header(""), &[]));
    let local = commit(&f, "next.txt", Some("next\n"), "Next");
    success(&f.local(&["branch", "second"]));
    // Git runs pre-push after it reads the advertised branches and before it sends the pack, so
    // the hook's REST push moves main between the two requests.
    let hook = f.home.join("checkout/.git/hooks/pre-push");
    let driver = std::env::current_exe().expect("find test executable");
    fs::write(
        &hook,
        format!(
            "#!/bin/sh\nexec '{}' --move-branch '{}' '{}' '{}' '{base}'\n",
            driver.display(),
            f.origin,
            f.root.display(),
            f.rest
        ),
    )
    .expect("write pre-push hook");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).expect("make hook runnable");
    }
    let output = push(&f, &["--atomic", "origin", "main", "second"]);
    assert!(!output.status.success());
    let traffic = trace(&output);
    assert!(traffic.contains("post /") && traffic.contains("/git-receive-pack"));
    assert!(traffic.contains("main -> main (the branch moved; fetch and push again)"));
    assert!(traffic.contains("second -> second (atomic push failure)"));
    let moved = f.tip(MAIN);
    assert_ne!(moved, base);
    assert_ne!(moved, local);
    assert_eq!(rest(&f, "refs")["count"], 1);
}

/// Runs as Git's pre-push hook: moves the branch with a REST push.
fn move_branch(origin: &str, root: &str, repository: &str, old: &str) {
    Rest {
        origin,
        root: Path::new(root),
    }
    .call(
        "POST",
        &format!("{repository}/pushes"),
        &text_push(MAIN, old, "/fixture.txt", "edit", "moved by REST\n"),
    );
}

/// Wraps data in gzip with stored deflate blocks, which a decoder reads like compressed ones.
fn gzip(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
    let mut chunks = data.chunks(0xffff).peekable();
    if chunks.peek().is_none() {
        out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    while let Some(chunk) = chunks.next() {
        let length = u16::try_from(chunk.len()).expect("a stored block holds 65535 bytes");
        out.push(u8::from(chunks.peek().is_none()));
        out.extend_from_slice(&length.to_le_bytes());
        out.extend_from_slice(&(!length).to_le_bytes());
        out.extend_from_slice(chunk);
    }
    let mut crc = !0u32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    out.extend_from_slice(&(!crc).to_le_bytes());
    let size = u32::try_from(data.len() % (1 << 32)).expect("fits");
    out.extend_from_slice(&size.to_le_bytes());
    out
}

/// Sends a receive-pack request body as Git would, and returns the HTTP status and reply.
fn receive_pack(f: &Fixture, body: &[u8], encoding: Option<&str>) -> (String, Vec<u8>) {
    let request = f.home.join("request.bin");
    let reply = f.home.join("reply.bin");
    fs::write(&request, body).expect("write request body");
    let mut curl = Rest {
        origin: &f.origin,
        root: &f.root,
    }
    .curl();
    curl.args([
        "--header",
        "Content-Type: application/x-git-receive-pack-request",
        "--write-out",
        "%{http_code}",
        "--output",
    ])
    .arg(&reply)
    .arg("--data-binary")
    .arg(format!("@{}", request.display()));
    if let Some(encoding) = encoding {
        curl.args(["--header", &format!("Content-Encoding: {encoding}")]);
    }
    let url = format!("{}/git-receive-pack", f.url(&f.project, &f.repository));
    let output = curl.arg(url).output().expect("send receive-pack request");
    let status = String::from_utf8_lossy(&output.stdout).into_owned();
    (status, fs::read(&reply).unwrap_or_default())
}

fn test_push_request_accepts_gzip_and_refuses_oversized_bodies() {
    let f = Fixture::new("push-gzip");
    let base = f.push(MAIN, ZERO, "/fixture.txt", "add", "remote content\n");
    let line = format!("{ZERO} {base} refs/heads/zipped\0report-status\n");
    let mut body = format!("{:04x}{line}0000", line.len() + 4).into_bytes();
    // A pack with no objects, since the branch names a commit the repository has.
    body.extend_from_slice(b"PACK\0\0\0\x02\0\0\0\0");
    body.extend_from_slice(&[
        0x02, 0x9d, 0x08, 0x82, 0x3b, 0xd8, 0xa8, 0xea, 0xb5, 0x10, 0xad, 0x6a, 0xc7, 0x5c, 0x82,
        0x3c, 0xfd, 0x3e, 0xd3, 0x1e,
    ]);
    let (status, reply) = receive_pack(&f, &gzip(&body), Some("gzip"));
    assert_eq!(status, "200");
    let reply = String::from_utf8_lossy(&reply);
    assert!(reply.contains("unpack ok") && reply.contains("ok refs/heads/zipped"));
    assert_eq!(f.tip("refs/heads/zipped"), base);

    let oversized = vec![b'0'; 17 * 1024 * 1024];
    assert_eq!(receive_pack(&f, &oversized, None).0, "413");
    assert_eq!(receive_pack(&f, &gzip(&oversized), Some("gzip")).0, "413");
    assert_eq!(rest(&f, "refs")["count"], 2);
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
    if let (Some("--move-branch"), Some(origin), Some(root), Some(repository), Some(old)) = (
        args.next().as_deref(),
        args.next(),
        args.next(),
        args.next(),
        args.next(),
    ) {
        move_branch(&origin, &root, &repository, &old);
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
            "test_push_new_branch_with_several_commits" => {
                test_push_new_branch_with_several_commits();
            }
            "test_push_fast_forward_then_force" => test_push_fast_forward_then_force(),
            "test_push_merge_then_delete_branches" => test_push_merge_then_delete_branches(),
            "test_push_to_pull_request_source_adds_iteration" => {
                test_push_to_pull_request_source_adds_iteration();
            }
            "test_push_refuses_what_the_store_cannot_hold" => {
                test_push_refuses_what_the_store_cannot_hold();
            }
            "test_push_streams_a_large_pack_after_the_probe" => {
                test_push_streams_a_large_pack_after_the_probe();
            }
            "test_atomic_push_after_the_branch_moves" => test_atomic_push_after_the_branch_moves(),
            "test_push_request_accepts_gzip_and_refuses_oversized_bodies" => {
                test_push_request_accepts_gzip_and_refuses_oversized_bodies();
            }
            _ => panic!("Unknown Git acceptance test: {name}"),
        },
        _ => panic!("Use --test with a named Git acceptance test"),
    }
}
