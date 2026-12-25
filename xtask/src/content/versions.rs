//! The pinned version rule: a build, a workflow, or a documented command names
//! each container image, action, and runner exactly, so it changes only
//! through a commit.
//!
//! [docs/xtask.md](../../../docs/xtask.md) lists the files that the rule reads,
//! what it reports, and what it doesn't check.
//!
//! Generated `.lock.yml` workflows are exempt, because `gh aw compile` writes
//! their pins, and so are `fixtures` folders, which hold test data.

use std::collections::{HashMap, HashSet, VecDeque};

use regex::Regex;
use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser};
use yaml_rust2::scanner::Marker;

use super::Finding;

/// The file that holds the exceptions, which a finding about them names.
pub(super) const LIST: &str = "xtask/src/content/versions.rs";

/// Each image that files may name without a digest, those files, and why.
const ALLOWED: &[(&str, &[&str], &str)] = &[(
    "ghcr.io/azure/double",
    &[
        "README.md",
        "docs/docker.md",
        "docs/images/getting-started.tape",
        "docs/container-image.md",
    ],
    "A reader runs the latest release, or one that they choose, so no one digest fits.",
)];

/// Each action and reusable workflow that a workflow may use, and what it
/// downloads. A pinned action can still fetch a tool at its latest release, so
/// check what a new one downloads, and pin it through its inputs, before you
/// add it.
const ACTIONS: &[(&str, &str)] = &[
    ("actions/checkout", "It downloads only the repository."),
    (
        "actions/download-artifact",
        "It downloads only artifacts of the run.",
    ),
    (
        "actions/setup-node",
        "Its node-version input pins the Node.js release it downloads, which includes npm.",
    ),
    ("actions/upload-artifact", "It downloads nothing."),
    (
        "dblock/rust-crate-release",
        "Its tool-ref input pins the tool it builds, which cargo xtask dev-container-pins checks.",
    ),
];

/// The extensions of the scripts that the rule reads. A tape types its commands.
const SCRIPTS: [&str; 5] = ["sh", "bash", "ps1", "psm1", "tape"];

/// The files that list one image on each line.
const IMAGE_LISTS: [&str; 2] = ["xtask/ci/azure-linux-image", "xtask/ci/distribution-images"];

#[derive(Clone, Copy)]
enum Kind {
    Containerfile,
    Workflow,
    /// A Markdown page, and whether its frontmatter is a workflow.
    Markdown(bool),
    Images,
    /// A script, a tape, or a dev container configuration.
    Script,
}

fn kind(path: &str) -> Option<Kind> {
    if path.split('/').any(|folder| folder == "fixtures") || path.ends_with(".lock.yml") {
        return None;
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let yaml = matches!(extension, "yml" | "yaml");
    let workflow = path.starts_with(".github/workflows/");
    if matches!(stem, "Containerfile" | "Dockerfile")
        || matches!(extension, "Containerfile" | "Dockerfile")
    {
        Some(Kind::Containerfile)
    } else if yaml && (workflow || stem == "action") {
        Some(Kind::Workflow)
    } else if extension == "md" {
        Some(Kind::Markdown(workflow))
    } else if IMAGE_LISTS.contains(&path) {
        Some(Kind::Images)
    } else if SCRIPTS.contains(&extension)
        || path.starts_with(".githooks/")
        || matches!(name, "devcontainer.json" | ".devcontainer.json")
    {
        Some(Kind::Script)
    } else {
        None
    }
}

/// Whether the rule reads the file at `path`.
pub(super) fn applies(path: &str) -> bool {
    kind(path).is_some()
}

/// The rule's patterns, built once, and the entries that the checked files need.
pub(super) struct Rule {
    image: Regex,
    digest: Regex,
    base: Regex,
    argument: Regex,
    from: Regex,
    syntax: Regex,
    heredoc: Regex,
    runner: Regex,
    used: HashSet<(&'static str, &'static str)>,
}

/// The problems of one file, each with its line.
type Problems = Vec<(usize, String)>;

impl Rule {
    pub(super) fn new() -> Self {
        Self {
            image: regex(concat!(
                r#"(?:^|[\s"'`=(\[{,]|:-|docker://)"#,
                r"((?:mcr\.microsoft\.com|ghcr\.io|(?:index\.|registry-1\.)?docker\.io|quay\.io",
                r"|gcr\.io|registry\.k8s\.io|public\.ecr\.aws|registry\.access\.redhat\.com",
                r"|registry\.fedoraproject\.org|[a-z0-9]+\.azurecr\.io)",
                r"/[\w./-]+(?::[\w.-]+)?)",
            )),
            // A digest ends the name. Only closing quotes and brackets and the
            // punctuation of a sentence or a command may follow it.
            digest: regex(concat!(
                r"^@sha256:[0-9a-f]{64}",
                r#"(?:[.:!?]*(?:\\+["']|["'`)\]}]))*[.:!?]*"#,
                r"(?:$|[\s,;|&<>]|\\+(?:$|[\snrt]))",
            )),
            base: regex(r"(?i)^FROM\s+(?:--\S+\s+)*(\S+)(?:\s+AS\s+(\S+))?"),
            argument: regex(r#"(?i)^ARG\s+(\w+)=["']?([^\s"']+)"#),
            from: regex(r"(?i)^(?:COPY|ADD|RUN)\s.*?(?:--from=|--mount=\S*?\bfrom=)([^\s,]+)"),
            syntax: regex(r"(?i)^#\s*syntax\s*=\s*(\S+)"),
            heredoc: regex(r#"(?:^|\s)\d?<<-?["']?([A-Za-z_]\w*)"#),
            runner: regex(r"\b(?:ubuntu|windows|macos)-latest\b"),
            used: HashSet::new(),
        }
    }

    /// Checks a file that [`applies`] selects, and records each exception and
    /// action that the file needs.
    pub(super) fn check(&mut self, path: &str, text: &str) -> Vec<Finding> {
        let Some(kind) = kind(path) else {
            return Vec::new();
        };
        let mut problems = Problems::new();
        match kind {
            Kind::Workflow => {
                self.script(path, 1, text, &mut problems);
                self.workflow(text, text, &mut problems);
            }
            Kind::Markdown(workflow) => {
                let frontmatter = text
                    .strip_prefix("---\n")
                    .and_then(|rest| rest.split_once("\n---\n"));
                if let (true, Some((yaml, _))) = (workflow, frontmatter) {
                    // The line that opens the frontmatter keeps the line numbers.
                    let yaml = format!("\n{yaml}");
                    self.script(path, 1, &yaml, &mut problems);
                    self.workflow(&yaml, text, &mut problems);
                }
                for (first, block) in azure_double_markdown::fenced(text) {
                    self.script(path, first, &block, &mut problems);
                }
            }
            Kind::Containerfile => self.containerfile(path, text, &mut problems),
            Kind::Images => {
                for (number, line) in commands(text) {
                    let problem = self.undigested(&line);
                    problems.extend(problem.map(|problem| (number, problem)));
                }
            }
            Kind::Script => self.script(path, 1, text, &mut problems),
        }
        problems.sort_by_key(|(number, _)| *number);
        problems
            .into_iter()
            .map(|(number, problem)| Finding::error(path, number, problem))
            .collect()
    }

    /// Reports each exception and listed action that no file needs any longer.
    pub(super) fn stale(&self) -> Vec<Finding> {
        let exceptions = ALLOWED
            .iter()
            .flat_map(|(image, files, _)| files.iter().map(move |file| (*file, *image)));
        let actions = ACTIONS.iter().map(|(action, _)| (*action, *action));
        exceptions
            .chain(actions)
            .filter(|key| !self.used.contains(key))
            .map(|(file, name)| {
                Finding::error(
                    LIST,
                    1,
                    format!("Nothing needs the listed entry for {name} ({file}). Remove it."),
                )
            })
            .collect()
    }

    /// Checks the images that the lines of `text` name, whose first line is
    /// line `first`. Comment lines are left out.
    fn script(&mut self, path: &str, first: usize, text: &str, problems: &mut Problems) {
        for (index, line) in text.lines().enumerate() {
            if !is_comment(line) {
                let found = self.images(path, line);
                problems.extend(found.into_iter().map(|problem| (first + index, problem)));
            }
        }
    }

    /// Each image from a registry that the line names without a digest and no
    /// exception covers. A name that a variable or a placeholder completes is
    /// left to whatever fills it in.
    fn images(&mut self, path: &str, line: &str) -> Vec<String> {
        let mut problems = Vec::new();
        for found in self.image.captures_iter(line) {
            let Some(name) = found.get(1) else {
                continue;
            };
            let rest = &line[name.end()..];
            if self.digest.is_match(rest) || completed(rest) {
                continue;
            }
            let image = name.as_str().trim_end_matches('.');
            // Microsoft's example registry, which no one pulls from.
            if image.starts_with("contoso.azurecr.io/") {
                continue;
            }
            // An exception leaves the digest out, and excuses no broken one.
            let exceptions = if rest.starts_with('@') { &[] } else { ALLOWED };
            let allowed = exceptions.iter().find_map(|(allowed, files, _)| {
                let tag = image.strip_prefix(allowed)?;
                let file = files.iter().find(|file| **file == path)?;
                (tag.is_empty() || tag.starts_with(':')).then_some((*file, *allowed))
            });
            match allowed {
                Some(key) => {
                    self.used.insert(key);
                }
                None => problems.push(unpinned_image(image)),
            }
        }
        problems
    }

    /// An image without a registry's name, which [`Self::images`] doesn't see,
    /// when it has no digest.
    fn short_image(&self, image: &str) -> Option<String> {
        (!self.image.is_match(image))
            .then(|| self.undigested(image))
            .flatten()
    }

    fn undigested(&self, image: &str) -> Option<String> {
        let pinned = if let Some(at) = image.find('@') {
            let digest = &image[at..];
            self.digest.is_match(digest) || completed(digest)
        } else {
            // A `localhost/` image is built on the machine, so no registry gives it a digest.
            image.starts_with("localhost/") || image.contains('$')
        };
        (!pinned).then(|| unpinned_image(image))
    }

    fn containerfile(&mut self, path: &str, text: &str, problems: &mut Problems) {
        self.script(path, 1, text, problems);
        for (index, line) in text.lines().enumerate() {
            // A directive is a comment, which the commands leave out.
            if let Some(found) = self.syntax.captures(line) {
                problems.extend(self.short_image(&found[1]).map(|p| (index + 1, p)));
            }
        }
        let mut stages = HashSet::new();
        let mut arguments = HashMap::new();
        let mut bodies: VecDeque<String> = VecDeque::new();
        let commands = commands(text);
        for (at, (number, line)) in commands.iter().enumerate() {
            let number = *number;
            // The lines of a heredoc are a file or a script, not instructions.
            if let Some(end) = bodies.front() {
                if line == end {
                    bodies.pop_front();
                }
                continue;
            }
            let instruction = line.split_whitespace().next().unwrap_or_default();
            if ["RUN", "COPY", "ADD"]
                .iter()
                .any(|name| instruction.eq_ignore_ascii_case(name))
            {
                // A `<<` that no later line ends, as in a quoted text or a shift,
                // starts no heredoc.
                let ends = self.heredoc.captures_iter(line);
                let ends = ends.map(|found| found[1].to_owned());
                bodies.extend(
                    ends.filter(|end| commands[at + 1..].iter().any(|(_, line)| line == end)),
                );
            }
            if let Some(found) = self.argument.captures(line) {
                arguments.insert(found[1].to_owned(), found[2].to_owned());
            }
            let base = self.base.captures(line);
            let source = base
                .as_ref()
                .or(self.from.captures(line).as_ref())
                .map(|found| {
                    let image = found[1].to_owned();
                    let name = image.trim_start_matches('$').trim_matches(['{', '}']);
                    arguments.get(name).cloned().unwrap_or(image)
                });
            if let Some(image) = source {
                let local = image == "scratch"
                    || image.bytes().all(|byte| byte.is_ascii_digit())
                    || stages.contains(&image.to_lowercase());
                if !local {
                    problems.extend(self.short_image(&image).map(|p| (number, p)));
                }
            }
            if let Some(stage) = base.and_then(|found| found.get(2)) {
                stages.insert(stage.as_str().to_lowercase());
            }
        }
    }

    /// Checks the actions, runners, and images that the workflow or action in
    /// `yaml` names, whose lines are those of the file's `text`.
    fn workflow(&mut self, yaml: &str, text: &str, problems: &mut Problems) {
        let mut values = Values::default();
        if let Err(error) = Parser::new_from_str(yaml).load(&mut values, true) {
            let problem = format!("The pinned version rule can't read this YAML: {error}.");
            problems.push((error.marker().line(), problem));
            return;
        }
        let lines: Vec<&str> = text.lines().collect();
        for Value { keys, text, line } in values.found {
            let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
            let mut found = Vec::new();
            let mut image = matches!(
                keys.as_slice(),
                ["jobs", _, "container"]
                    | ["jobs", _, "container", "image"]
                    | ["jobs", _, "services", _, "image"]
                    | ["runs", "image"]
            );
            if keys.last() == Some(&"uses") {
                if let Some(action) = text.strip_prefix("docker://") {
                    found.extend(self.short_image(action));
                    image = false;
                } else if !text.starts_with("./") {
                    let written = lines.get(line.saturating_sub(1)).copied();
                    found.extend(self.action(&text, written.unwrap_or_default()));
                }
            }
            // An action's `image` may name its own Containerfile.
            if image && !text.starts_with('.') && !text.ends_with("file") {
                found.extend(self.short_image(&text));
            }
            if (keys.contains(&"runs-on") || keys.contains(&"matrix"))
                && let Some(runner) = self.runner.find(&text)
            {
                found.push(format!(
                    "The runner {} moves to a new system without a commit. Name its version.",
                    runner.as_str()
                ));
            }
            problems.extend(found.into_iter().map(|problem| (line, problem)));
        }
    }

    /// Checks the action or reusable workflow that `uses` names on the line
    /// `written`.
    fn action(&mut self, uses: &str, written: &str) -> Option<String> {
        let (name, reference) = uses.split_once('@').unwrap_or((uses, ""));
        let commit = reference.len() == 40 && is_hex(reference);
        let version = written
            .split_once('#')
            .is_some_and(|(_, tag)| tag.contains(|c: char| c.is_ascii_digit()));
        let repository = name.split('/').take(2).collect::<Vec<_>>().join("/");
        let listed = ACTIONS.iter().find(|(action, _)| *action == repository);
        if let Some((action, _)) = listed {
            self.used.insert((action, action));
        }
        if !commit || !version {
            Some(format!(
                "The action {name} isn't pinned. Name its full commit, with its version tag in a comment."
            ))
        } else if listed.is_none() {
            Some(format!(
                "The action {name} isn't listed. Check that it downloads no tool at its latest release, pin any such tool through its inputs, and add it to ACTIONS in {LIST}."
            ))
        } else {
            None
        }
    }
}

/// A scalar of a YAML document, the keys of the mappings that hold it, and its
/// line.
struct Value {
    keys: Vec<String>,
    text: String,
    line: usize,
}

/// Collects each value from the parser's events. It reads them instead of a
/// loaded document, which has no line numbers.
#[derive(Default)]
struct Values {
    /// Each open collection: whether it's a mapping, and the key it awaits a
    /// value for.
    open: Vec<(bool, Option<String>)>,
    found: Vec<Value>,
}

impl MarkedEventReceiver for Values {
    fn on_event(&mut self, ev: Event, mark: Marker) {
        match ev {
            Event::MappingStart(..) => self.open.push((true, None)),
            Event::SequenceStart(..) => self.open.push((false, None)),
            Event::MappingEnd | Event::SequenceEnd => {
                self.open.pop();
                if let Some((true, key)) = self.open.last_mut() {
                    *key = None;
                }
            }
            // An alias takes a key's or a value's place. What it repeats is
            // checked where its anchor is.
            Event::Alias(_) => {
                if let Some((true, key)) = self.open.last_mut() {
                    *key = key.is_none().then(String::new);
                }
            }
            Event::Scalar(value, ..) => {
                if let Some((true, key @ None)) = self.open.last_mut() {
                    *key = Some(value);
                    return;
                }
                let keys = self.open.iter().filter_map(|(_, key)| key.clone());
                self.found.push(Value {
                    keys: keys.collect(),
                    text: value,
                    line: mark.line(),
                });
                if let Some((true, key)) = self.open.last_mut() {
                    *key = None;
                }
            }
            _ => {}
        }
    }
}

/// Whether a variable or a placeholder gives the rest of an image's name, whose
/// text so far is followed by `rest`.
fn completed(rest: &str) -> bool {
    [
        "$",
        "{",
        "<",
        ":$",
        ":{",
        ":<",
        "@$",
        "@{",
        "@<",
        "@sha256:$",
        "@sha256:{",
        "@sha256:<",
    ]
    .iter()
    .any(|start| rest.starts_with(start))
}

/// Whether the line is a comment in a script, YAML, or a Containerfile.
fn is_comment(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with('#') || line.starts_with("//")
}

/// The lines of `text` that aren't empty or comments, with each one that ends in
/// `\` joined to the next, and the number of the line each starts on, counted
/// from 1.
fn commands(text: &str) -> Vec<(usize, String)> {
    let mut commands = Vec::new();
    let mut pending: Option<(usize, String)> = None;
    for (index, line) in text.lines().enumerate() {
        if is_comment(line) {
            continue;
        }
        let line = line.trim();
        let (number, mut joined) = pending.take().unwrap_or((index + 1, String::new()));
        if let Some(start) = line.strip_suffix('\\') {
            joined.push_str(start);
            pending = Some((number, joined));
        } else {
            joined.push_str(line);
            commands.push((number, joined));
        }
    }
    commands.extend(pending);
    commands.retain(|(_, line)| !line.is_empty());
    commands
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

fn is_hex(text: &str) -> bool {
    text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn unpinned_image(image: &str) -> String {
    format!("The image {image} has no digest. Add @sha256:<digest> after its tag.")
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST: &str = "@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

    fn check(path: &str, text: &str) -> Vec<Finding> {
        Rule::new().check(path, text)
    }

    fn lines(path: &str, text: &str) -> Vec<usize> {
        check(path, text)
            .iter()
            .map(|finding| finding.line)
            .collect()
    }

    fn passes(path: &str, line: &str) -> bool {
        lines(path, line).is_empty()
    }

    #[test]
    fn a_documented_command_names_each_image_by_digest() {
        let page = format!(
            "Run `mcr.microsoft.com/azure-cli:2.94.1`.\n\n```shell\npodman run mcr.microsoft.com/azure-cli:2.94.1 sleep\npodman run mcr.microsoft.com/azure-cli:2.94.1{DIGEST} sleep\n```\n\n~~~\ndocker pull ghcr.io/owner/tool\n~~~\n"
        );
        assert_eq!(lines("docs/page.md", &page), [4, 9]);
        let finding = &check("docs/page.md", &page)[0];
        assert_eq!(
            finding.to_string(),
            "error: docs/page.md:4: The image mcr.microsoft.com/azure-cli:2.94.1 has no digest. Add @sha256:<digest> after its tag."
        );
    }

    #[test]
    fn a_variable_or_a_url_is_not_an_unpinned_image() {
        for line in [
            "podman pull ghcr.io/owner/tool:$TAG",
            "podman pull ghcr.io/owner/tool:<version>",
            "podman pull mcr.microsoft.com/azure-cli:{version}",
            "podman pull ghcr.io/owner/$NAME",
            "curl https://mcr.microsoft.com/v2/dotnet/sdk/manifests/10.0",
            "# podman pull ghcr.io/owner/tool",
        ] {
            assert!(passes("run.sh", line), "{line}");
        }
    }

    #[test]
    fn a_containerfile_pins_each_base_image_but_scratch_and_its_stages() {
        let file = format!(
            "FROM debian:12 AS build\nFROM build\nFROM scratch\nFROM ${{BASE}}\nFROM --platform=linux/amd64 alpine\nFROM debian:12{DIGEST}\nCOPY --from=ghcr.io/owner/tool:1 /a /a\n"
        );
        assert_eq!(lines("portal/Containerfile.test", &file), [1, 5, 7]);
        assert_eq!(lines("a/Client.Containerfile", "FROM ubuntu"), [1]);
    }

    #[test]
    fn a_workflow_pins_actions_images_and_runners() {
        let path = ".github/workflows/ci.yml";
        assert!(passes(
            path,
            &format!("- uses: actions/checkout@{COMMIT} # v7.0.1")
        ));
        assert!(passes(path, "uses: ./.github/actions/local"));
        for line in [
            "uses: actions/checkout@v7".to_owned(),
            format!("uses: actions/checkout@{COMMIT}"),
            "uses: docker://alpine:3".to_owned(),
            "jobs: { a: { services: { db: { image: \"postgres:16\" } } } }".to_owned(),
            "jobs: { a: { container: node } }".to_owned(),
            "runs-on: ubuntu-latest".to_owned(),
        ] {
            assert_eq!(lines(path, &line), [1], "{line}");
        }
    }

    #[test]
    fn an_action_that_is_not_listed_is_reported_even_when_pinned() {
        // Its coverage-reporter-version input defaults to latest.
        let line = format!("uses: coverallsapp/github-action@{COMMIT} # v2.3.8");
        let findings = check(".github/workflows/coverage.yml", &line);
        assert_eq!(findings.len(), 1);
        assert!(findings[0].to_string().contains("isn't listed"));
    }

    #[test]
    fn a_tape_and_a_dev_container_are_read_line_by_line() {
        let tape = "Output a.gif\nType `podman pull ghcr.io/owner/tool:1`\n";
        assert_eq!(lines("docs/images/a.tape", tape), [2]);
        let container =
            "{\n  // ghcr.io/owner/tool\n  \"image\": \"mcr.microsoft.com/base:1\"\n}\n";
        assert_eq!(lines(".devcontainer/devcontainer.json", container), [3]);
    }

    #[test]
    fn generated_workflows_fixtures_and_other_files_are_not_read() {
        for path in [
            ".github/workflows/audit.lock.yml",
            "factory/fixtures/page.md",
            "src/main.rs",
            "rcr.toml",
        ] {
            assert!(!applies(path), "{path}");
        }
    }

    #[test]
    fn an_exception_covers_only_its_file_and_image() {
        let block = "```\npodman run ghcr.io/azure/double:latest\n```\n";
        let mut rule = Rule::new();
        assert_eq!(rule.check("README.md", block), []);
        assert!(rule.used.contains(&("README.md", "ghcr.io/azure/double")));
        assert_eq!(lines("docs/other.md", block), [2]);
        assert_eq!(
            lines(
                "README.md",
                "```\npodman run ghcr.io/azure/double-tools\n```\n"
            ),
            [2]
        );
    }

    #[test]
    fn an_entry_that_nothing_needs_is_reported() {
        let mut rule = Rule::new();
        rule.used = ALLOWED
            .iter()
            .flat_map(|(image, files, _)| files.iter().map(move |file| (*file, *image)))
            .chain(ACTIONS.iter().map(|(action, _)| (*action, *action)))
            .collect();
        assert_eq!(rule.stale(), []);
        rule.used.remove(&("actions/checkout", "actions/checkout"));
        let findings = rule.stale();
        assert_eq!(findings.len(), 1);
        assert!(findings[0].to_string().contains("actions/checkout"));
    }

    #[test]
    fn every_entry_gives_a_reason() {
        let reasons = ALLOWED.iter().map(|(_, _, reason)| reason);
        for reason in reasons.chain(ACTIONS.iter().map(|(_, reason)| reason)) {
            assert!(reason.ends_with('.'), "{reason}");
        }
    }

    #[test]
    fn a_workflow_is_read_as_yaml() {
        let path = ".github/workflows/ci.yml";
        for line in [
            "steps: [{ uses: actions/checkout@v7 }]",
            "- \"uses\": actions/checkout@v7",
            "- uses : actions/checkout@v7",
            "strategy: { matrix: { os: [ubuntu-latest] } }",
            "runs-on: { labels: ubuntu-latest }",
            "runs-on: { group: large, labels: [windows-latest] }",
            "jobs: { a: { services: { db: { image: postgres } } } }",
        ] {
            assert_eq!(lines(path, line), [1], "{line}");
        }
        assert!(passes(path, "steps: [{ with: { image: thing } }]"));
        let file = "jobs:\n  a:\n    steps:\n      - run: |\n          true\n\n          podman pull ghcr.io/o/t:1\n";
        assert_eq!(lines(path, file), [7]);
        let broken = check(path, "a: [");
        assert!(broken[0].to_string().contains("can't read this YAML"));
    }

    #[test]
    fn a_yaml_alias_keeps_each_key_with_its_value() {
        let path = ".github/workflows/ci.yml";
        for after in [
            "env: *a\nruns-on: ubuntu-latest\n",
            "with: *a\nuses: actions/checkout@v4\n",
            "<<: *a\nruns-on: ubuntu-latest\n",
        ] {
            let file = format!("x: &a {{ b: c }}\n{after}");
            assert_eq!(lines(path, &file), [3], "{after}");
        }
    }

    #[test]
    fn the_frontmatter_of_an_agentic_workflow_is_read() {
        let page = "---\njobs:\n  a:\n    runs-on: ubuntu-latest\n---\n\n# Title\n";
        assert_eq!(lines(".github/workflows/review.md", page), [4]);
        assert!(passes("docs/review.md", page));
    }

    #[test]
    fn a_containerfile_checks_every_image_it_reads() {
        let file = format!(
            "# syntax=docker/dockerfile:1\nARG BASE=debian:12\nARG PINNED=debian:12{DIGEST}\nFROM ${{BASE}} AS one\nFROM $PINNED\nCOPY --from=nginx /a /a\nCOPY --from=one /a /a\nCOPY --from=0 /a /a\nRUN --mount=type=bind,from=busybox,target=/b true\n"
        );
        assert_eq!(lines("Containerfile", &file), [1, 4, 6, 9]);
        assert!(passes("Containerfile", "FROM localhost/toolchain"));
    }

    #[test]
    fn the_lines_of_a_heredoc_are_not_instructions() {
        let file = format!(
            "FROM debian:12{DIGEST}\nRUN <<EOF\nfrom os import path\nEOF\nCOPY <<-\"SQL\" /a.sql\nSELECT name\nFROM users;\nSQL\nRUN echo $((1<<n))\nFROM alpine\n"
        );
        assert_eq!(lines("Containerfile", &file), [10]);
    }

    #[test]
    fn a_heredoc_mark_that_nothing_ends_hides_no_line() {
        for line in ["RUN echo \"use <<EOF here\"", "RUN echo $(( 1 <<n ))"] {
            let file = format!("{line}\nFROM alpine\n");
            assert_eq!(lines("Containerfile", &file), [2], "{line}");
        }
    }

    #[test]
    fn a_digest_ends_the_image_reference() {
        let short = &DIGEST[..DIGEST.len() - 1];
        let broken = [
            short.to_owned(),
            format!("{DIGEST}0"),
            format!("{DIGEST}-x"),
            format!("{DIGEST}.x"),
            format!("{DIGEST}_x"),
            format!("{DIGEST}/x"),
            format!("{DIGEST}:latest"),
            format!("{DIGEST}@sha256:abc"),
            format!("{DIGEST}$SUFFIX"),
            format!("{DIGEST}\\\"-x"),
            format!("@sha256:abc{DIGEST}"),
            DIGEST.to_uppercase(),
        ];
        let ends = [
            "",
            " sleep",
            "\"",
            "'",
            "`",
            "\")",
            "]",
            ",target=/a",
            ".",
            ". Then",
            "\".",
            "\"}",
            "}",
            ";true",
            "|cat",
            ")",
            "&&true",
            ">log",
            " \\",
            "\\",
            "\\n\"",
            ": done",
            "\\\\\\\"",
        ];
        for image in ["debian:12", "ghcr.io/owner/tool:1"] {
            for end in ends {
                let line = format!("podman run \"{image}{DIGEST}{end}");
                assert!(passes("run.sh", &line), "{line}");
            }
            for open in &broken {
                let file = format!("FROM {image}{open}");
                assert_eq!(lines("Containerfile", &file), [1], "{file}");
            }
        }
        for open in &broken {
            let image = format!("debian:12{open}");
            let workflow = format!("jobs: {{ a: {{ container: '{image}' }} }}");
            assert!(!passes(".github/workflows/ci.yml", &workflow), "{image}");
            let action = format!("uses: 'docker://{image}'");
            assert!(!passes(".github/workflows/ci.yml", &action), "{image}");
            assert!(!passes("xtask/ci/distribution-images", &image), "{image}");
        }
        assert!(passes(
            "run.sh",
            "podman pull ghcr.io/owner/tool@sha256:${DIGEST}"
        ));
        assert!(!passes(
            "run.sh",
            &format!("podman run \"ghcr.io/o/t{DIGEST}\"-x")
        ));
        assert!(!passes("Containerfile", "FROM $REGISTRY/tool@sha256:abc"));
        let block = "```\npodman pull ghcr.io/azure/double@sha256:abc\n```\n";
        assert!(!passes("README.md", block));
    }

    #[test]
    fn a_default_image_and_an_example_registry() {
        assert!(!passes("run.sh", "podman run ${IMAGE:-ghcr.io/o/t:1}"));
        assert!(passes("run.sh", "podman push contoso.azurecr.io/app:v1"));
        assert!(!passes("run.sh", "podman pull tools.azurecr.io/app:v1"));
    }

    #[test]
    fn other_registries_and_image_lists_need_digests() {
        for image in [
            "index.docker.io/library/a:1",
            "registry-1.docker.io/library/a:1",
            "registry.fedoraproject.org/fedora:41",
        ] {
            assert!(
                !passes("run.sh", &format!("podman pull {image}")),
                "{image}"
            );
        }
        assert_eq!(lines("xtask/ci/distribution-images", "debian:12\n"), [1]);
    }
}
