//! A private copy of the repository files the check reads, the step fixtures, and CLI runs.
use crate::engine::{
    ENGINE, LOG, PINS, STAND_IN_IMAGE, STATE, TOOLCHAIN, commands, committed_pins,
};
use serde_json::{Value, json};
use std::{
    cell::{OnceCell, RefCell},
    env,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

/// The repository root, three levels above this crate.
pub(crate) fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

/// Files the check and the runner read, relative to the repository root.
const FILES: &[&str] = &[
    "factory/workflows/service-build.yaml",
    "factory/workflows/official-integration.yaml",
    "factory/workflows/service-docs.yaml",
    "factory/schemas/pack.schema.json",
    "factory/schemas/matrix.schema.json",
    "docs/design/ambient-conditions.md",
    "docs/design/principles.md",
    "docs/services/services.yaml",
    "factory/plugin.json",
    "deny.toml",
];

/// Directories copied whole, relative to the repository root.
const DIRS: &[&str] = &[
    "factory/workflows/schemas",
    "factory/prompts/service-build",
    "factory/prompts/official-integration",
];

/// The pages and images the docs fixture names, copied to the same paths under the copy's root.
const DOCS: &str = "factory/fixtures/prompts/service-build/docs";

/// The step contract that routes the service build by the recorded outcome, and from which the
/// official result's cases, reference answers, and exact numbers are checked.
pub(crate) const ROUTING: &str = "22";

/// The step contract the production workflow passes, as `--contract` takes it.
pub(crate) const CONTRACT: &str = "39";

/// The step contract from which discovery asks scope about a dependency library in scope that
/// sends no requests, and scope may drop it.
pub(crate) const CLIENT_ROUTE: &str = "28";

/// The last step contract before [`CLIENT_ROUTE`], whose runs keep the verdicts they had.
pub(crate) const BEFORE_CLIENT_ROUTE: &str = "27";

/// The workflow file, relative to the copy's root, as the production workflow names it.
pub(crate) const WORKFLOW: &str = "factory/workflows/service-build.yaml";

/// A step's passing fixture output, or a fixture input. The use case and the service request
/// are markdown, so each is the file's text as a JSON string.
pub(crate) fn fixture(step: &str) -> Value {
    let dir = repo().join("factory/fixtures/prompts/service-build");
    if step == "use-case" || step == "service" {
        let path = dir.join(format!("inputs/{step}.md"));
        return Value::String(fs::read_to_string(path).unwrap());
    }
    let file = match step {
        "references" => "inputs/references.json".to_owned(),
        _ => format!("returned/{step}.json"),
    };
    serde_json::from_slice(&fs::read(dir.join(file)).unwrap()).unwrap()
}

/// The service-build fixture's scope with an official implementation of `kind`.
pub(crate) fn official_scope(kind: &str) -> Value {
    let mut scope = fixture("select-scope");
    scope["official_implementation"] = json!(true);
    scope["official"] = json!({
        "name": "Example official implementation",
        "version": "1.0.0",
        "kind": kind,
        "source": { "location": "https://learn.microsoft.com/example", "retrieved_on": "2026-12-12" }
    });
    scope
}

/// The fixture scope for a service with an official emulator, under the `both` outcome.
pub(crate) fn both_scope() -> Value {
    let mut scope = official_scope("emulator");
    scope["outcome"] = json!("both");
    scope["integrate_then_build"] = json!(true);
    scope
}

/// The inputs each step's validation passes, in the production workflow's order.
pub(crate) fn inputs_of(step: &str) -> &'static [&'static str] {
    match step {
        "select-scope" => &["use-case", "service"],
        "discover-behavior" => &["select-scope"],
        "write-and-validate-scenarios" => &["references", "discover-behavior", "select-scope"],
        "build-protocol-crates" => &["discover-behavior", "select-scope"],
        "register-service" => &[
            "select-scope",
            "build-protocol-crates",
            "write-and-validate-scenarios",
        ],
        "build-the-fake" => &[
            "write-and-validate-scenarios",
            "discover-behavior",
            "select-scope",
            "build-protocol-crates",
            "register-service",
        ],
        "check-and-repair" => &["write-and-validate-scenarios"],
        "run-acceptance" => &[
            "check-and-repair",
            "write-and-validate-scenarios",
            "build-the-fake",
        ],
        "write-service-docs" => &[
            "select-scope",
            "discover-behavior",
            "write-and-validate-scenarios",
            "build-the-fake",
            "run-acceptance",
        ],
        "replay-demonstrations" => &["write-service-docs", "run-acceptance"],
        "publish-results" => &[
            "discover-behavior",
            "write-and-validate-scenarios",
            "run-acceptance",
        ],
        _ => &[],
    }
}

/// The result of one `prompts` run.
pub(crate) struct Checked {
    pub(crate) code: Option<i32>,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

impl Checked {
    /// Asserts the check failed with a defect line that starts with `prefix`.
    pub(crate) fn names(&self, prefix: &str) {
        assert_eq!(self.code, Some(1), "expected defects: {}", self.stderr);
        assert!(
            self.stderr.lines().any(|line| line.starts_with(prefix)),
            "no defect starting `{prefix}` in:\n{}",
            self.stderr
        );
    }

    /// Asserts the check passed.
    pub(crate) fn passes(&self, step: &str) {
        assert_eq!(self.code, Some(0), "expected a pass: {}", self.stderr);
        assert_eq!(
            self.stdout,
            format!("step `{step}` output passed its checks\n")
        );
    }
}

/// A private copy of the files under the system temporary directory, outside every repository.
pub(crate) struct Tree {
    pub(crate) root: PathBuf,
    acceptance_bin: OnceCell<PathBuf>,
    /// The folder of the stand-in engine and host cargo, and the settings that reach them.
    engine: OnceCell<(PathBuf, Vec<(&'static str, OsString)>)>,
    /// The environment variables [`Tree::set_env`] sets for every later `prompts` run.
    extra_env: RefCell<Vec<(String, OsString)>>,
}

impl Drop for Tree {
    fn drop(&mut self) {
        if let Some(bin) = self.acceptance_bin.get() {
            let _ = fs::remove_dir_all(bin);
        }
        if let Some((bin, _)) = self.engine.get() {
            let _ = fs::remove_dir_all(bin);
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Tree {
    #[expect(
        clippy::disallowed_methods,
        reason = "the test harness owns its environment, arguments, and scratch directories"
    )]
    pub(crate) fn new(test: &str) -> Self {
        let root = env::temp_dir().join(format!("factory-prompts-{test}-{}", std::process::id()));
        if root.exists() {
            fs::remove_dir_all(&root).unwrap();
        }
        let tree = Self {
            root,
            acceptance_bin: OnceCell::new(),
            engine: OnceCell::new(),
            extra_env: RefCell::new(Vec::new()),
        };
        for file in FILES {
            let to = tree.work().join(file);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::copy(repo().join(file), to).unwrap();
        }
        for dir in DIRS {
            let to = tree.work().join(dir);
            fs::create_dir_all(&to).unwrap();
            for entry in fs::read_dir(repo().join(dir)).unwrap() {
                let entry = entry.unwrap();
                fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
            }
        }
        copy_tree(&repo().join(DOCS), &tree.work().join("docs"));
        // A build of a pinned service runs `cargo xtask coverage --check` in the work tree.
        coverage_stand_in(&tree.work());
        for dir in ["files", "state"] {
            fs::create_dir_all(tree.root.join(dir)).unwrap();
        }
        tree
    }

    /// Replaces the one occurrence of `from` with `to` in the copy's file at `path`.
    pub(crate) fn edit(&self, path: &str, from: &str, to: &str) {
        let file = self.work().join(path);
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(text.matches(from).count(), 1, "`{from}` in {path}");
        fs::write(&file, text.replacen(from, to, 1)).unwrap();
    }

    /// The copy's root: the runner's working directory and the check's repository.
    pub(crate) fn work(&self) -> PathBuf {
        self.root.join("work")
    }

    /// Writes `value` as a JSON file outside the copy and returns its path.
    pub(crate) fn write(&self, name: &str, value: &Value) -> PathBuf {
        let path = self.root.join("files").join(format!("{name}.json"));
        fs::write(&path, value.to_string()).unwrap();
        path
    }

    /// Writes `text` as a markdown file outside the copy and returns its path.
    pub(crate) fn write_text(&self, name: &str, text: &str) -> PathBuf {
        let path = self.root.join("files").join(format!("{name}.md"));
        fs::write(&path, text).unwrap();
        path
    }

    pub(crate) fn install_acceptance(&self, executable: &Path) {
        self.install_tool(executable, "acceptance");
    }

    /// The directory on the tree's `PATH` that holds its installed tools, once one is installed.
    pub(crate) fn tool_dir(&self) -> Option<&Path> {
        self.acceptance_bin.get().map(PathBuf::as_path)
    }

    /// Puts `executable` on the tree's `PATH` as `name`.
    pub(crate) fn install_tool(&self, executable: &Path, name: &str) {
        // The temp tree can be on another filesystem. Link beside the built executable
        // so a concurrent test cannot inherit a write handle to a copy.
        let bin = self.acceptance_bin.get_or_init(|| {
            let bin = executable.with_file_name(self.root.file_name().unwrap());
            fs::create_dir(&bin).unwrap();
            bin
        });
        let name = format!("{name}{}", env::consts::EXE_SUFFIX);
        assert!(!bin.join(&name).exists(), "{name} already installed");
        fs::hard_link(executable, bin.join(name)).unwrap();
    }

    /// Puts this test binary first on the tree's `PATH` as the stand-in engine, `podman`, and as
    /// a host `cargo` that records each run and fails, and gives every later `prompts` run the
    /// stand-in toolchain image, Cargo settings, and a remote stand-in engine. The tree's copy
    /// commits `rust-toolchain.toml` and `xtask/ci/azure-linux-image` from this repository, so
    /// the image's labels name the pins the copy commits.
    pub(crate) fn install_engine(&self) {
        let executable = env::current_exe().unwrap();
        let bin = executable.with_file_name(format!(
            "{}-engine",
            self.root.file_name().unwrap().to_string_lossy()
        ));
        fs::create_dir(&bin).unwrap();
        for name in ["podman", "cargo"] {
            let link = bin.join(format!("{name}{}", env::consts::EXE_SUFFIX));
            fs::hard_link(&executable, link).unwrap();
        }
        for file in ["rust-toolchain.toml", "xtask/ci/azure-linux-image"] {
            let to = self.work().join(file);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::copy(repo().join(file), to).unwrap();
        }
        let settings = self.root.join("cargo-config.toml");
        fs::write(
            &settings,
            "[source.crates-io]\nreplace-with = \"configured\"\n\n[source.configured]\n\
             registry = \"sparse+https://packages.example.test/index/\"\n",
        )
        .unwrap();
        let vars = vec![
            (TOOLCHAIN, OsString::from(STAND_IN_IMAGE)),
            ("DOUBLE_CARGO_CONFIG", settings.into_os_string()),
            (ENGINE, OsString::from("remote")),
            (LOG, self.root.join("engine.log").into_os_string()),
            (STATE, self.root.join("engine-state").into_os_string()),
            (PINS, OsString::from(committed_pins(&repo()))),
        ];
        self.engine.set((bin, vars)).unwrap();
    }

    /// Makes the copy a Git repository, if it isn't one, and commits everything in it, since the
    /// build image is provisioned from the worktree's `HEAD`.
    pub(crate) fn commit_all(&self) {
        let work = self.work();
        for args in [
            &["init", "--quiet"][..],
            &["add", "--all"],
            &[
                "commit",
                "--quiet",
                "--no-verify",
                "--allow-empty",
                "--message",
                "Copy",
            ],
        ] {
            let out = Command::new("git")
                .args([
                    "-c",
                    "user.name=Factory Test",
                    "-c",
                    "user.email=test@example.com",
                ])
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "init.defaultBranch=main",
                ])
                .args(args)
                .current_dir(&work)
                .stdin(Stdio::null())
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    /// The commands the stand-in engine and host cargo recorded since the tree installed them.
    pub(crate) fn engine_commands(&self) -> Vec<Vec<String>> {
        commands(&self.root.join("engine.log"))
    }

    /// `PATH` with this tree's private tools before anything built beside `prompts`.
    #[expect(
        clippy::disallowed_methods,
        reason = "the test harness owns its environment, arguments, and scratch directories"
    )]
    pub(crate) fn path(&self) -> OsString {
        let prompts = Path::new(env!("CARGO_BIN_EXE_prompts")).parent().unwrap();
        let mut dirs: Vec<_> = self
            .engine
            .get()
            .map(|(bin, _)| bin.clone())
            .into_iter()
            .collect();
        dirs.extend(self.acceptance_bin.get().cloned());
        dirs.push(prompts.to_path_buf());
        dirs.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
        env::join_paths(dirs).unwrap()
    }

    /// Gives `command` this tree's `PATH` and build image settings. A tree that installed the
    /// stand-in engine runs `cargo xtask coverage` in its build image. Any other tree has no
    /// build image, so it sets `DOUBLE_PROMPTS_HOST_CARGO=1` and its checks run the coverage
    /// stand-in workspace with the host's cargo. The acceptance check's opt-out and opt-in are
    /// never set, and neither is a request to color cargo's output, which tests read.
    pub(crate) fn environment(&self, command: &mut Command) {
        for var in [
            "DOUBLE_ACCEPTANCE_HOST_CARGO",
            "DOUBLE_ACCEPTANCE_BUILD_IMAGE",
            "DOUBLE_ACCEPTANCE_DISABLE_SELINUX_LABELS",
            "DOUBLE_PROMPTS_HOST_CARGO",
            "DOUBLE_PROMPTS_BUILD_IMAGE",
            "DOUBLE_INPUT_CACHE",
            "DOUBLE_CARGO_CONFIG",
            "CARGO_TERM_COLOR",
            TOOLCHAIN,
        ] {
            command.env_remove(var);
        }
        match self.engine.get() {
            Some((_, settings)) => {
                command.envs(settings.iter().map(|(name, value)| (name, value)));
            }
            None => {
                command.env("DOUBLE_PROMPTS_HOST_CARGO", "1");
            }
        }
        command.env("PATH", self.path());
        command.envs(self.extra_env.borrow().iter().cloned());
    }

    /// Sets the environment variable `name` to `value` for every later `prompts` run.
    pub(crate) fn set_env(&self, name: &str, value: impl Into<OsString>) {
        self.extra_env
            .borrow_mut()
            .push((name.to_owned(), value.into()));
    }

    /// Runs `prompts` in the copy with `args`.
    pub(crate) fn prompts(&self, args: &[&str]) -> Checked {
        self.prompts_env(args, &[])
    }

    /// Runs `prompts` in the copy with `args` and the environment variables `vars`. The
    /// environment is the one [`Tree::environment`] gives, with `vars` after it.
    pub(crate) fn prompts_env(&self, args: &[&str], vars: &[(&str, &str)]) -> Checked {
        let mut command = Command::new(env!("CARGO_BIN_EXE_prompts"));
        self.environment(&mut command);
        let out = command
            .args(args)
            .current_dir(self.work())
            .envs(vars.iter().copied())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        checked(&out)
    }

    /// Checks `output` as `step`'s output under the current contract, with `inputs` replacing
    /// the step's fixture inputs, as the production workflow's validation does. A build is
    /// checked under contract 3: from contract 4 its commit is diffed against `base` in a
    /// repository, and the owned-path tests check that against a real history.
    pub(crate) fn check_with(
        &self,
        step: &str,
        output: &Value,
        inputs: &[(&str, &Value)],
    ) -> Checked {
        let contract = if step == "build-the-fake" {
            "3"
        } else {
            CONTRACT
        };
        self.check_under(Some(contract), step, output, inputs)
    }

    /// Checks `output` as a contract 1 run does: without `--contract`.
    pub(crate) fn check_pinned(
        &self,
        step: &str,
        output: &Value,
        inputs: &[(&str, &Value)],
    ) -> Checked {
        self.check_under(None, step, output, inputs)
    }

    /// Checks `output` as a run that started under `contract` does; `None` passes no version.
    /// Each of `inputs` replaces the step's fixture input of that name, and one the step's
    /// validation doesn't always pass, such as an optional input, is passed after them.
    pub(crate) fn check_under(
        &self,
        contract: Option<&str>,
        step: &str,
        output: &Value,
        inputs: &[(&str, &Value)],
    ) -> Checked {
        self.check_full(contract, step, output, inputs, &[], &[])
    }

    /// Checks `output` as [`Tree::check_under`] does, with the environment variables `vars`.
    pub(crate) fn check_env(
        &self,
        contract: Option<&str>,
        step: &str,
        output: &Value,
        inputs: &[(&str, &Value)],
        vars: &[(&str, &str)],
    ) -> Checked {
        self.check_full(contract, step, output, inputs, &[], vars)
    }

    /// Checks `output` as [`Tree::check_under`] does, passing none of the inputs named in
    /// `lacking`, as an older pinned workflow that doesn't pass them does.
    pub(crate) fn check_lacking(
        &self,
        contract: Option<&str>,
        step: &str,
        output: &Value,
        inputs: &[(&str, &Value)],
        lacking: &[&str],
    ) -> Checked {
        self.check_full(contract, step, output, inputs, lacking, &[])
    }

    /// Checks `output` without the inputs named in `lacking` and with the environment `vars`.
    fn check_full(
        &self,
        contract: Option<&str>,
        step: &str,
        output: &Value,
        inputs: &[(&str, &Value)],
        lacking: &[&str],
        vars: &[(&str, &str)],
    ) -> Checked {
        let args = self.step_args(contract, step, output, inputs, lacking);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        self.prompts_env(&args, vars)
    }

    /// Checks `output` as a draft: the check's command line under `contract` with `--draft`.
    pub(crate) fn check_draft(
        &self,
        contract: &str,
        step: &str,
        output: &Value,
        inputs: &[(&str, &Value)],
    ) -> Checked {
        let mut args = self.step_args(Some(contract), step, output, inputs, &[]);
        args.push("--draft".to_owned());
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        self.prompts_env(&args, &[])
    }

    /// The command line that checks `output` as `step`'s output, without the inputs named in
    /// `lacking`.
    fn step_args(
        &self,
        contract: Option<&str>,
        step: &str,
        output: &Value,
        inputs: &[(&str, &Value)],
        lacking: &[&str],
    ) -> Vec<String> {
        let output = self.write(step, output);
        let mut paths = Vec::new();
        for name in inputs_of(step)
            .iter()
            .filter(|name| !lacking.contains(name))
        {
            let value = inputs
                .iter()
                .find(|(given, _)| given == name)
                .map_or_else(|| fixture(name), |(_, value)| (*value).clone());
            let file = format!("input-{name}");
            let path = match &value {
                Value::String(text) => self.write_text(&file, text),
                _ => self.write(&file, &value),
            };
            paths.push((*name, path));
        }
        // An input the production workflow passes only during a route back, such as the build's
        // questions to scope or discovery, is passed only when the test gives it.
        for (name, value) in inputs {
            if !inputs_of(step).contains(name) {
                let file = format!("input-{name}");
                let path = match value {
                    Value::String(text) => self.write_text(&file, text),
                    _ => self.write(&file, value),
                };
                paths.push((*name, path));
            }
        }
        let mut args = vec![
            "--workflow",
            WORKFLOW,
            "--step",
            step,
            "--output",
            output.to_str().unwrap(),
        ];
        if let Some(contract) = contract {
            args.extend(["--contract", contract]);
        }
        for (name, path) in &paths {
            args.extend(["--input", name, path.to_str().unwrap()]);
        }
        args.into_iter().map(str::to_owned).collect()
    }

    /// Checks `output` as `step`'s output with the step's fixture inputs.
    pub(crate) fn check(&self, step: &str, output: &Value) -> Checked {
        self.check_with(step, output, &[])
    }

    /// Checks `output` under `contract` where a runner keeps it, at `retained`.
    pub(crate) fn check_retained(
        &self,
        contract: &str,
        step: &str,
        output: &Value,
        retained: &Path,
    ) -> Checked {
        fs::create_dir_all(retained.parent().unwrap()).unwrap();
        fs::write(retained, output.to_string()).unwrap();
        let mut args = self.step_args(Some(contract), step, output, &[], &[]);
        let at = args.iter().position(|arg| arg == "--output").unwrap();
        args[at + 1] = retained.display().to_string();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        self.prompts_env(&args, &[])
    }
}

/// Copies the directory `from` and everything under it to `to`.
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Splits a finished process into its exit code and text.
pub(crate) fn checked(out: &Output) -> Checked {
    Checked {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

/// The references input with one authorized reference run, not yet run, covering `case`.
pub(crate) fn authorized(case: &str) -> Value {
    let mut references = fixture("references");
    references["authorizations"] = json!([{
        "id": "rg-reference-1",
        "authorized_by": "A maintainer, in the build's planning record.",
        "target": "A test subscription",
        "spending": 1,
        "cases": [case]
    }]);
    references
}

/// The scenario entry with `id` in a scenarios output.
pub(crate) fn scenario<'a>(scenarios: &'a mut Value, id: &str) -> &'a mut Value {
    scenarios["scenarios"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|entry| entry["case"]["id"] == id || entry["id"] == id)
        .unwrap()
}

/// The stand-in for `cargo xtask coverage`. With `--check` it prints the text of a `findings`
/// file to standard error, or of a `findings-on-stdout` file to standard output, and then fails.
/// Without it, or with `--refresh`, it writes its arguments to `docs/services/specs.json`. As
/// `cargo xtask lint-content`, it prints the text of a `lint-findings` file and fails, and passes
/// without one.
const COVERAGE_STAND_IN: &str = r#"fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args == ["lint-content"] {
        if let Ok(text) = std::fs::read_to_string("lint-findings") {
            eprint!("{text}");
            std::process::exit(1);
        }
        return;
    }
    if args != ["coverage", "--check"] {
        assert!(args == ["coverage"] || args == ["coverage", "--refresh"], "{args:?}");
        std::fs::write("docs/services/specs.json", format!("{args:?}\n")).unwrap();
        return;
    }
    if let Ok(text) = std::fs::read_to_string("findings") {
        eprint!("{text}");
        std::process::exit(1);
    }
    if let Ok(text) = std::fs::read_to_string("findings-on-stdout") {
        print!("{text}");
        std::process::exit(1);
    }
}
"#;

/// Writes a small Cargo workspace into `work/xtask` whose `cargo xtask coverage --check` is the
/// stand-in above, with a lockfile so that `--locked` passes. It is its own workspace, so a test
/// that writes a root `Cargo.toml` of its own doesn't change it.
pub(crate) fn coverage_stand_in(work: &Path) {
    for (path, text) in [
        (".gitignore", "target/\n"),
        (
            ".cargo/config.toml",
            "[alias]\nxtask = \"run --quiet --manifest-path xtask/Cargo.toml --\"\n",
        ),
        (
            "xtask/Cargo.toml",
            "[package]\nname = \"xtask\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ),
        (
            "xtask/Cargo.lock",
            "version = 4\n\n[[package]]\nname = \"xtask\"\nversion = \"0.1.0\"\n",
        ),
        ("xtask/src/main.rs", COVERAGE_STAND_IN),
    ] {
        fs::create_dir_all(work.join(path).parent().unwrap()).unwrap();
        fs::write(work.join(path), text).unwrap();
    }
}
