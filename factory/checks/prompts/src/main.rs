//! `prompts` checks the evidence a service-build, version-update, or official-integration step
//! returns against that step's contract.
//!
//! - `prompts --workflow FILE --step ID --output FILE [--contract N] [--input NAME FILE]...
//!   [--shared PATH]... [--draft]` checks one step's output. It validates the output against the schema
//!   the workflow gives for the step, then applies the rules a schema can't state, which compare
//!   the output with the inputs it was built from. Because those rules compare values, from
//!   contract 22 every number in the output must read exactly: an integer within 64 bits, or a
//!   decimal equal to the shortest form of the 64-bit floating-point value it reads as. Exit
//!   status 0 prints ``step `ID` output passed its checks``. Exit status 1 prints one
//!   `ID: CODE: DETAIL` line per defect on standard error. Exit status 3 prints the same lines
//!   when a build's only defects come from an empty scenario list for committed work, as
//!   described under contract 10. Exit status 2 is a usage or file error.
//!
//!   `--contract` names the version of the step contract the workflow's validation asks for.
//!   The service-build and official-integration workflows pass `--contract 39` to every step,
//!   and the version-update workflow `--contract 22`. A validation that passes none is checked
//!   under contract 1, which holds a step to the base fields and rules and not to the fields and
//!   rules a later contract adds.
//!
//!   From contract 4, build-the-fake returns `base`, the commit its build started from, and
//!   every file its commit changed since `base` lies in the paths the registry lists for the
//!   service the scenarios describe, or matches a shared path: a file any service build may
//!   change. From contract 25 the shared paths are the registry's `shared` list and `--shared`
//!   is refused; an earlier contract reads each `--shared PATH`. A path is a repository-relative
//!   file, or a directory followed by `/**`. Contract 4
//!   also requires select-scope to list the Portal pages the build adds in `portal_pages`, and
//!   discover-behavior to list each client's documentation pages in `documentation`.
//!
//!   From contract 5, discover-behavior records each credential form the pinned clients send in
//!   `credential_forms`, and the scenarios send each form or list it as unsupported. From
//!   contract 5 the scenarios also pass the pack validator acceptance runs. A run that started
//!   under contract 4 or earlier is not asked for either.
//!
//!   From contract 6, write-service-docs records in `setup` the literal variable assignments its
//!   demonstrations run with, each for a variable a demonstration expands, and the `replay-demonstrations` step compares the page's demonstrations with
//!   what the accepted build printed when they were replayed: the replay ran the image the
//!   acceptance report accepted, under the recorded setup, and each command the page shows in a
//!   `console` block exited 0 and printed the output the page shows. A run that started under
//!   contract 5 or earlier has no replay step.
//!
//!   From contract 7, each locked or required scenario's client is a release the scope selected,
//!   so the scenarios check needs `--input select-scope` and reports `input-missing` without it,
//!   and each source of an answer to the build's route back is an `https://` URL or a file in
//!   the repository. A run that started under contract 6 or earlier keeps the senders and answer
//!   sources its check accepted.
//!
//!   From contract 8, a rerun of write-and-validate-scenarios reads the set it replaces as
//!   `--input write-and-validate-scenarios FILE`, `none` on a first run, and keeps its coverage:
//!   every scope item each prior required scenario covered at its API version, and every
//!   operation and requirement it covered together, is covered by a required scenario of the new
//!   set, or the prior scenario has a `dropped` entry with why and the sources, or the item, or
//!   the scenario's credential form, has an `unsupported` entry. A lost unit fails
//!   `scenario-dropped`, or `scenario-narrowed` when the scenario's ID remains, and a `dropped`
//!   entry naming no prior scenario fails `dropped-unknown`. A run that started under contract 7
//!   or earlier regenerates its scenarios without this comparison.
//!
//!   From contract 11, discover-behavior lists in `transports` every transport each analyzed
//!   client can use on each plane, each call shape travels over a transport its client lists,
//!   and each scope operation this service answers travels over a transport some analyzed client
//!   lists for its plane. A run that started under contract 10 or earlier is not asked for them.
//!
//!   From contract 12, each write-and-validate-scenarios case covers each scope operation this
//!   service answers at an API version the scope's `api_version` lists for it, and fails
//!   `api-version-undeclared` at any other. A case's `api_version` lists each version it sends,
//!   separated by commas, or is `omitted` alone, and fails `api-version-malformed` with an empty
//!   entry or `omitted` in a list. A negative case that shows the service refuses a
//!   version instead names it in `refused_api_version`, and fails `api-version-refusal-invalid`
//!   when it isn't negative, doesn't send it, or covers an operation the scope lists at it. A run
//!   that started under contract 11 or earlier accepts any version, as its scope could list only
//!   one. A rerun compares a prior case's coverage at each version it lists, so reordering the
//!   list or splitting it across scenarios keeps the coverage; a run that started under
//!   contract 11 or earlier compares the whole `api_version` as one version. From contract 12
//!   the version-update exercise-candidate check also proves a scenario at a candidate API
//!   version when any version its traced case lists is one, and fails a traced list with an
//!   empty entry or `omitted` in it as `api-version-malformed`; a run that started under
//!   contract 11 or earlier compares the whole `api_version`.
//!
//!   From contract 10, a build-the-fake output whose `scenarios` list is empty, whose `commit` is
//!   the repository's `HEAD`, whose package passed, and whose only other defects are the
//!   scenarios the empty list leaves out also reports `scenarios-unlisted` and exits 3, so the
//!   runner asks the build once for the list that describes its committed work instead of
//!   counting a failed attempt. A run that started under an earlier contract exits 1 for that
//!   output.
//!
//!   From contract 9, a step that routes back accepts a question result: the output
//!   `copilot-dispatch` writes when the agent's reply ends by asking the operator a question,
//!   `{"reply_question": Q, ...}` with the same question asked at one of the step's route-back
//!   pointers, such as `/needs_evidence/select-scope`. Any other shape fails as
//!   `question-unroutable`. A step with no route back has no one to ask, so under every
//!   contract its question result fails as `reply-asks-question` and tells the agent to decide
//!   from the step's inputs. A question that a step it routes back to already answered, or
//!   recorded as a gap, in the input the check reads for that step fails as
//!   `reply-asks-question`, naming the question and what that step found. The same holds for
//!   each structured question in a step's route-back pointers, such as a scenarios or build
//!   result's `needs_evidence`, so a settled question isn't routed back again. Under contract 8 or
//!   earlier every question result fails as `reply-asks-question` with the question, as the reply
//!   failed before. The build's check reads `--input select-scope` and `--input
//!   discover-behavior` for this rule, and the scenarios check already reads both.
//!
//!   From contract 13, acceptance runs inside the CI build image unless
//!   `DOUBLE_ACCEPTANCE_HOST_CARGO=1` opts out: the acceptance and replay modes pass the
//!   `acceptance` check `--build-image`. A run on an earlier contract keeps the host's cargo
//!   unless `DOUBLE_ACCEPTANCE_BUILD_IMAGE=1` opts it in, which changes only where cargo runs.
//!   Setting both variables exits 2. `DOUBLE_ACCEPTANCE_DISABLE_SELINUX_LABELS=1` makes both
//!   modes also pass `--disable-selinux-labels`, for a host whose `SELinux` denies the run
//!   harness the engine socket.
//!
//!   From contract 14, `cargo xtask coverage --check`, which the build-the-fake check runs for a
//!   service with a `spec` pin and the write-service-docs check runs for a page with an operations
//!   table, runs inside the same build image unless `DOUBLE_PROMPTS_HOST_CARGO=1` opts out. When a
//!   finding's remedy refreshes the snapshot or writes the operations table, the check carries it
//!   out in that image, and the finding tells the build to commit the changes it left. A run
//!   on an earlier contract keeps the host's cargo and the task's own remedies, unless
//!   `DOUBLE_PROMPTS_BUILD_IMAGE=1` opts it in, which runs the task in the build image under any
//!   contract, including a run with no `--contract`. Setting both variables is an error.
//!
//!   From contract 14 the write-service-docs check also runs `cargo xtask lint-content`, in the
//!   same build image and in its clone of the committed `HEAD`, and fails with `content-lint`
//!   when the committed tree breaks a content rule, so the docs agent never runs it itself.
//!   `DOUBLE_PROMPTS_HOST_CARGO=1` runs it with the host's cargo in the worktree instead.
//!
//!   From contract 15, publish-results records discovery's transport inventory in `transports`,
//!   and the check takes discover-behavior as an input to compare them. A run that started under
//!   contract 14 or earlier passes no discovery to publication and is not asked for it.
//!
//!   From contract 16, select-scope gives each operation this service answers over a protocol
//!   other than HTTP its protocol's public `contract`, and discover-behavior serves or records
//!   under `left_out` each transport variant an analyzed client lists. A run that started under
//!   contract 15 or earlier is not asked for either.
//!
//!   From contract 17, build-the-fake lists a listener for each protocol other than HTTP that an
//!   implemented scenario speaks, and names the runner for each scenario over a mounted file
//!   system or a block device. A protocol whose every operation the service answers sets
//!   `served_in` needs no listener. A run that started under contract 16 or earlier is not asked
//!   for them.
//!
//!   From contract 18, build-the-fake fails `commit-trailers-split` for each non-merge commit
//!   from `base` to `commit` whose message names a co-author in a `Co-authored-by` line that
//!   `git interpret-trailers --parse` doesn't read as a trailer, as when a blank line splits the
//!   lines into two paragraphs. A co-author that the body repeats and the final block lists
//!   passes.
//!
//!   From contract 20, an agent step's prompt gives the agent its step check as `{check}` to run on
//!   a draft before it replies. `--draft` makes the check skip what builds crates or needs the
//!   build image: write-service-docs' `cargo xtask coverage --check` and `cargo xtask
//!   lint-content`, and build-the-fake's `cargo xtask coverage --check` and, from contract 27,
//!   its package build. For build-protocol-crates it runs the checks that read only Git and
//!   stops before the first Cargo step, so the crate build and the dependency policy are left
//!   out. It reports every other defect the full check reports, prints one
//!   `ID: skipped: NAME: WHY` line on standard output for each check it left out, and never
//!   starts the build image or the host's cargo. A draft that passes is not a verdict: the
//!   runner's check after the reply, without `--draft`, decides.
//!
//!   From contract 21, the `register-service` command step registers a new service before its
//!   build, and build-the-fake starts from the commit `--input register-service FILE` gives
//!   rather than the protocol crates' commit, failing `input-missing` without it. A run that
//!   started under contract 20 or earlier has no registration step and keeps the protocol
//!   crates' commit as its base.
//!
//!   From contract 22, the contract that routes the service build by the recorded outcome, the
//!   check refuses a number in the output that doesn't read exactly. A written scenario locks
//!   from an authorized reference run only with the expected result the passing runs record for
//!   it in `answers`, every run counted whatever its order, and cites that run's ID, date, and
//!   artifact. The official result holds the case of each required scenario that didn't pass in
//!   `cases`; the client test lists each operation select-package marks unsupported as a
//!   limitation, and never lists a scenario that passed or an item one covers; and the returned
//!   result lists each such operation in `unsupported`. A run on an earlier contract keeps the
//!   outputs its check accepted: the first authorized run that passed a case locks it as `azure`
//!   citing that authorization, else the first run with no result holds it, an official result
//!   needs no `cases`, and the check compares numbers as they read.
//!
//!   A check-and-repair output a run retains cites only files that attempt wrote under the
//!   run's folder, relative to the state directory: each scenario's `artifact`, failing
//!   `evaluation-file-missing` or `evaluation-file-stale`, and `package.record`, failing
//!   `package-record-missing` or `package-record-stale`. From contract 26, `package.record` is
//!   required.
//!
//!   From contract 27, the build-the-fake check builds the package and runs its tests itself
//!   with `cargo test --workspace --locked`, in the build image's clone of the committed `HEAD`,
//!   with no network, the same image the coverage task runs in, and fails `package-failed` with
//!   what the command printed. The build's `package.result` doesn't pass or fail the step, and
//!   a build whose commit isn't the working directory's `HEAD` fails `package-failed`. The check
//!   skips the package during a review, or while a question waits for a scenario that exists
//!   and that the build leaves not implemented. `DOUBLE_PROMPTS_HOST_CARGO=1` runs the command
//!   with the host's cargo in the worktree instead. A run that started under contract 26 or
//!   earlier fails `package-failed` when the build records a failed package, under the same
//!   exceptions. `--draft` leaves the package build out and lists it as skipped.
//!
//!   A test-client-view output a run retains cites, as each scenario's `artifact`, only files
//!   that attempt wrote in the run's `client-view` folder, failing `client-file-missing` or
//!   `client-file-stale`. When select-package pins a container image, expose-controls and
//!   test-client-view fail `commands-empty` for an empty `commands`.
//!
//!   An input named `use-case` is the run's use case as markdown text, an input named `service` is
//!   the build request as text, and an input named `target-base` is text whose first line names
//!   the commit the build starts from; every other input is
//!   JSON. An input whose file is `none` is absent, as the runner passes the output of a step that
//!   routes back when no route back is active, and so is an input with an empty path, as the runner
//!   passes for an optional input whose step the run didn't take. When build-the-fake or, from
//!   contract 9, write-and-validate-scenarios routed back to select-scope or discover-behavior,
//!   that step's check reads the asking step as `--input build-the-fake FILE` or `--input
//!   write-and-validate-scenarios FILE`, and its `evidence_answers` answer each question that step
//!   asked it, or record a gap, with the sources read, from contract 7 each an `https://` URL or a
//!   file in the repository. The check also reads the step's earlier result as `--input STEP FILE`,
//!   and fails a reply that changes any of its fields other than `evidence_answers` and `gaps`.
//!   From contract 28, when the workflow routes discover-behavior back to select-scope at
//!   `/needs_evidence/select-scope`, discovery may ask scope there about a dependency library in
//!   scope that sends no requests, naming it in `client`, instead of analyzing it, and the
//!   select-scope check reads discovery as `--input discover-behavior FILE`: scope answers each
//!   question and may drop the clients discovery named from `clients`, and no other client. A
//!   named client stays, and a drop fails as `client-kept` and an ask as `client-unanalyzed`,
//!   when the fake issues tokens, since the token validator stays a client, when discovery
//!   records a credential form it sends, or when no client discovery analyzed lists it in
//!   `dependencies`. A question discovery's reply ends with has no route back and fails as
//!   `reply-asks-question`. A run on contract 27 or earlier keeps its verdicts: a discovery
//!   result with `needs_evidence` fails the schema, and every scope client it leaves out fails as
//!   `client-unanalyzed`.
//!   From contract 38, the build serves its operations without startup credentials: each Rust
//!   line its commit adds outside tests that reads the process environment or command line
//!   fails as `environment-read`, and each constant or static it adds that holds key material,
//!   a key, secret, or password name with a base64 literal or a connection string with a key
//!   field, fails as `credential-constant`. A key an official emulator's publisher documents,
//!   such as Azurite's, passes when a comment directly above it cites the publisher's page, and
//!   fails as `credential-uncited` without one. A file in a `tests` folder, named `tests.rs`, or
//!   marked `#![cfg(test)]`, and an inline item a `#[cfg(test)]` marks, belong to tests. A run on
//!   a contract before 38 isn't asked.
//!   With the `service` input, select-scope records the outcome the request's `Outcome:` line names
//!   for a service with an official implementation, or holds the run until the request names one
//!   clearly; without it, select-scope records only what a workflow from before outcomes routes.
//!   With the `integrate-before-double` input, the scenarios take over each required scenario the
//!   official implementation didn't pass, and publish-results reports that result as `official`.
//!   From contract 39, the official integration's return-result step and the service build's call
//!   steps take the integration's result only as a commit: with the run's `target-base` as input,
//!   a result whose `base` isn't the target base's commit fails `base-mismatch`, one whose
//!   `commit` is its base or doesn't add or change a file it lists in `tests` or `documentation` fails
//!   `integration-uncommitted`, and one whose service worktree isn't at `commit` with nothing
//!   uncommitted fails `worktree-unchecked`. Return-result retries such a result, so it doesn't
//!   reach the call step, which has one attempt. Under the `both` outcome build-protocol-crates
//!   reads `--input integrate-before-double FILE` and starts from that result's `commit` instead
//!   of the target base.
//! - `prompts --run-acceptance --evaluation FILE [--contract N]` runs the `acceptance` check on the image and
//!   suite the evaluation step recorded, prints the report, and exits with the check's status.
//! - `prompts --replay-demonstrations --docs FILE --evaluation FILE --acceptance FILE
//!   [--contract N]` replays the demonstrations of the page the docs output names, read from the working directory, on the
//!   image the acceptance report accepted with the suite the evaluation recorded. It runs the
//!   `acceptance` check's `--replay` mode, prints the transcript, and exits with its status.
//! - `prompts --coverage-matrix [--contract N] --input NAME FILE... [--details ROW]...` prints a
//!   service page's coverage matrix, generated from the `select-scope`, `discover-behavior`,
//!   `write-and-validate-scenarios`, `build-the-fake`, and `run-acceptance` outputs, in the
//!   layout of contract `N`, the version the run's write-service-docs validation passes, or of
//!   contract 1 when none is given: from contract 16 a service that speaks a protocol other than
//!   HTTP gets one table per protocol. Each
//!   `--details` names a row, by its first cell without code marks, whose evidence cell links to
//!   the page's `Coverage details` table. A provider resolves through
//!   `docs/services/services.yaml` in the working directory; an unregistered one prints
//!   `write-service-docs: provider-unregistered: OPERATION: PROVIDER` on standard error and
//!   exits 1, as a `--details` row the matrix doesn't have prints `details-row-unknown`. Exit
//!   status 2 is a usage or file error.
//! - `prompts --provided-operations --input select-scope FILE` prints each scope operation that
//!   has a `provided_by`, one per line as `NAME: provided by SHORT`, with the provider's short
//!   name from `docs/services/services.yaml` in the working directory, or `none` when the scope
//!   has no such operation. Discovery's prompt from contract 19 tells the agent to run it and to
//!   record every listed operation under `external_operations` or `dependencies`. Exit status 2
//!   is a usage or file error.
//! - `prompts --register-service --input select-scope FILE --input build-protocol-crates FILE`
//!   registers the scope's service in the repository whose root is the working directory, which
//!   is at the protocol crates' commit and clean. For a service `docs/services/services.yaml`
//!   doesn't serve, it appends the entry, adds and links the provider crate with a declaration
//!   that serves no route, adds the empty executable test module, commits those files, and
//!   prints the step output with the new commit. A service the registry already serves gets no
//!   commit when its entry lists `tests/acceptance/<short>/**`, and otherwise a commit that adds
//!   that one path; one an earlier run registered gets that run's commit. The step's check fails
//!   `acceptance-unowned` for an entry without that path. Exit status 1 prints one
//!   `register-service: CODE: DETAIL` line per reason it refuses, such as `name-taken`, or
//!   `short-invalid` for a short name whose test module would start with a digit or be a Rust
//!   keyword, and writes nothing. Exit status 2 is a usage, file, or Git error; a commit that
//!   fails leaves the working tree as it was.
//! - `prompts --xtask-coverage [--check | --refresh]` runs `cargo xtask coverage`, for a
//!   maintainer rather than an agent's step, in the repository that holds the working directory, inside the pinned build image unless
//!   `DOUBLE_PROMPTS_HOST_CARGO=1` opts out, prints what it prints, and exits with its status.
//!   Setting `DOUBLE_PROMPTS_BUILD_IMAGE=1` too is an error.
//!   `--check` writes nothing and has no network; the write mode and `--refresh` may write only
//!   `docs/services`, and only `--refresh`, which reads the pinned specifications, reaches the
//!   network.
//! - `prompts --service-links DIR` checks the service folders in `DIR`, normally
//!   `docs/services` at the top of a published stack: the registry `DIR/services.yaml` names no
//!   service twice, each folder is a registered service's and holds its root page `README.md`,
//!   no page lies beside the folders, and every relative link in the folder's pages resolves
//!   to a file and to the heading its fragment names. Exit status 1
//!   prints one `service-links: CODE: DETAIL` line per defect.
mod coverage;
mod crates;
mod credentials;
#[path = "../../../runner/src/run/digest.rs"]
mod digest;
mod docs;
mod external;
mod forms;
mod late;
mod listeners;
mod markdown;
mod numbers;
mod official;
mod operations;
mod outcome;
mod pins;
mod proof;
mod provided;
mod question;
mod record;
mod register;
mod registry;
mod rerun;
mod run;
mod scenarios;
mod schema;
mod scope;
#[path = "../../acceptance/src/setup.rs"]
mod setup;
#[path = "../../../../xtask/src/guide_check/shown.rs"]
mod shown;
mod sources;
mod trailers;
mod transports;
mod usecase;
mod version;
mod workflow;

use registry::Registry;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

const USAGE: &str =
    "usage: prompts --workflow FILE --step ID --output FILE [--contract N] [--input NAME FILE]...
                [--shared PATH]... [--draft]
       prompts --run-acceptance --evaluation FILE [--contract N]
       prompts --replay-demonstrations --docs FILE --evaluation FILE --acceptance FILE
                [--contract N]
       prompts --coverage-matrix [--contract N] --input NAME FILE... [--details ROW]...
       prompts --provided-operations --input select-scope FILE
       prompts --register-service --input select-scope FILE --input build-protocol-crates FILE
                [--contract N]
       prompts --service-links DIR
       prompts --xtask-coverage [--check | --refresh]";

/// One defect in a step's output: a stable code and what it concerns.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Defect {
    pub(crate) code: &'static str,
    pub(crate) detail: String,
}

/// A defect with `code` about `detail`.
pub(crate) fn defect(code: &'static str, detail: impl Into<String>) -> Defect {
    Defect {
        code,
        detail: detail.into(),
    }
}

/// The step contract that routes the service build by the recorded outcome, and from which the
/// check holds the official result's cases, reference answers, and exact numbers.
pub(crate) const ROUTING: u8 = 22;

/// The newest step contract this check knows, [`official::COMMITTED`]. Contract 19 adds
/// the list of provided operations to discovery's prompt, contract 20 adds the step check to the
/// prompts of the agent steps, contract 21 registers a new service before its build, contract 22
/// is [`ROUTING`], contract 25 reads the shared files from the registry, contract 26 requires
/// the evaluation to name the record of its own package run, contract 27 has the build-the-fake
/// check build the package and run its tests itself, contract 28 routes a scope client that
/// sends no requests from discovery back to scope, and contract 38 fails a build that reads
/// the process environment or holds a credential constant, and contract 39 is
/// [`official::COMMITTED`].
const CURRENT: u8 = official::COMMITTED;

/// The steps that route back to select-scope and discover-behavior with questions.
const ASKERS: [&str; 2] = ["write-and-validate-scenarios", "build-the-fake"];

/// The steps whose questions scope and discovery answer under `contract`: the scenarios step
/// routes back from contract 9, and the build under every contract.
fn askers(contract: u8) -> impl Iterator<Item = &'static str> {
    ASKERS
        .into_iter()
        .filter(move |asker| contract >= 9 || *asker == "build-the-fake")
}

/// What the command line asks for.
enum Mode {
    Step {
        workflow: PathBuf,
        step: String,
        output: PathBuf,
        contract: u8,
        inputs: Vec<(String, PathBuf)>,
        shared: Vec<String>,
        draft: bool,
    },
    Acceptance {
        evaluation: PathBuf,
        contract: u8,
    },
    Replay {
        docs: PathBuf,
        evaluation: PathBuf,
        acceptance: PathBuf,
        contract: u8,
    },
    Matrix {
        inputs: Vec<(String, PathBuf)>,
        details: Vec<String>,
        contract: u8,
    },
    Provided {
        scope: PathBuf,
    },
    Register {
        scope: PathBuf,
        crates: PathBuf,
    },
    ServiceLinks {
        dir: PathBuf,
    },
    XtaskCoverage {
        flag: Option<String>,
    },
}

#[expect(
    clippy::disallowed_methods,
    reason = "tooling reads its configuration from its own command line and environment"
)]
fn arguments() -> Result<Mode, String> {
    let mut args = env::args().skip(1);
    let mut flags = std::collections::BTreeMap::new();
    let mut inputs = Vec::new();
    let mut shared = Vec::new();
    let mut details = Vec::new();
    let (mut acceptance, mut replay, mut matrix, mut provided) = (false, false, false, false);
    let (mut xtask, mut draft, mut register) = (false, false, false);
    let mut task_flags = Vec::new();
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--run-acceptance" => acceptance = true,
            "--replay-demonstrations" => replay = true,
            "--coverage-matrix" => matrix = true,
            "--provided-operations" => provided = true,
            "--register-service" => register = true,
            "--xtask-coverage" => xtask = true,
            "--draft" => draft = true,
            "--check" | "--refresh" => task_flags.push(flag),
            "--input" => {
                let name = args.next().ok_or("`--input` needs a name and a file")?;
                let path = args.next().ok_or("`--input` needs a name and a file")?;
                inputs.push((name, PathBuf::from(path)));
            }
            "--details" => details.push(args.next().ok_or("`--details` needs a row")?),
            "--shared" => {
                let path = args.next().ok_or("`--shared` needs a path")?;
                registry::pattern(&path)?;
                shared.push(path);
            }
            "--workflow" | "--step" | "--output" | "--contract" | "--evaluation"
            | "--service-links" | "--docs" | "--acceptance" => {
                let value = args.next().ok_or(format!("`{flag}` needs a value"))?;
                if flags.insert(flag.clone(), value).is_some() {
                    return Err(format!("`{flag}` is given twice"));
                }
            }
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    let command = acceptance || replay || matrix || provided || register;
    if xtask || !task_flags.is_empty() {
        let modes = command || draft || !flags.is_empty();
        let other = modes || !inputs.is_empty() || !shared.is_empty() || !details.is_empty();
        return xtask_mode(xtask, task_flags, other);
    }
    let links = flags.contains_key("--service-links");
    let contract = if links {
        1
    } else {
        contract(flags.remove("--contract"))?
    };
    let mut take = |flag: &str| flags.remove(flag).ok_or(format!("`{flag}` is required"));
    if (command || links) && (draft || !shared.is_empty()) {
        return Err("`--shared` and `--draft` apply only to a step check".to_owned());
    }
    if !matrix && !details.is_empty() {
        return Err("`--details` applies only to `--coverage-matrix`".to_owned());
    }
    let mode = if matrix {
        Mode::Matrix {
            inputs,
            details,
            contract,
        }
    } else if provided {
        provided_mode(&inputs)?
    } else if register {
        register_mode(&inputs)?
    } else if links {
        Mode::ServiceLinks {
            dir: take("--service-links")?.into(),
        }
    } else if replay {
        Mode::Replay {
            docs: take("--docs")?.into(),
            evaluation: take("--evaluation")?.into(),
            acceptance: take("--acceptance")?.into(),
            contract,
        }
    } else if acceptance {
        Mode::Acceptance {
            evaluation: take("--evaluation")?.into(),
            contract,
        }
    } else {
        Mode::Step {
            workflow: take("--workflow")?.into(),
            step: take("--step")?,
            output: take("--output")?.into(),
            contract,
            inputs,
            shared,
            draft,
        }
    };
    match flags.keys().next() {
        Some(flag) => Err(format!("`{flag}` doesn't apply here")),
        None => Ok(mode),
    }
}

/// The `--provided-operations` mode, given only the `select-scope` input.
fn provided_mode(inputs: &[(String, PathBuf)]) -> Result<Mode, String> {
    match inputs {
        [(name, scope)] if name == "select-scope" => Ok(Mode::Provided {
            scope: scope.clone(),
        }),
        _ => Err("`--provided-operations` needs `--input select-scope FILE`".to_owned()),
    }
}

/// The `--register-service` mode, given only the `select-scope` and `build-protocol-crates`
/// inputs.
fn register_mode(inputs: &[(String, PathBuf)]) -> Result<Mode, String> {
    let find = |name: &str| {
        inputs
            .iter()
            .find(|(given, _)| given == name)
            .map(|(_, path)| path.clone())
    };
    match (find("select-scope"), find("build-protocol-crates")) {
        (Some(scope), Some(crates)) if inputs.len() == 2 => Ok(Mode::Register { scope, crates }),
        _ => Err(
            "`--register-service` needs `--input select-scope FILE` and \
             `--input build-protocol-crates FILE`"
                .to_owned(),
        ),
    }
}

/// The contract `given` after `--contract`, or contract 1 when none is given.
fn contract(given: Option<String>) -> Result<u8, String> {
    match given {
        None => Ok(1),
        Some(given) => given
            .parse::<u8>()
            .ok()
            .filter(|n| (1..=CURRENT).contains(n))
            .ok_or(format!(
                "`--contract` is a contract from 1 to {CURRENT}, not `{given}`"
            )),
    }
}

/// The `--xtask-coverage` mode, given with at most one of the task's `flags`, `--check` or
/// `--refresh`, and no `other` mode, input, or value.
fn xtask_mode(xtask: bool, mut flags: Vec<String>, other: bool) -> Result<Mode, String> {
    if !xtask {
        return Err("`--check` and `--refresh` apply only to `--xtask-coverage`".to_owned());
    }
    if other {
        return Err("`--xtask-coverage` takes only `--check` or `--refresh`".to_owned());
    }
    if flags.len() > 1 {
        return Err("give one of `--check` and `--refresh`".to_owned());
    }
    Ok(Mode::XtaskCoverage { flag: flags.pop() })
}

/// Reads a file as one JSON value: an unreadable file is an error, unparsable text a defect.
pub(crate) fn read_json(path: &Path) -> Result<Result<Value, String>, String> {
    let bytes =
        fs::read(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    Ok(serde_json::from_slice(&bytes).map_err(|error| error.to_string()))
}

/// Reads each named input; an input that isn't JSON becomes a defect. The use case, the target
/// base, and the service request are text. An input with an empty path is absent.
fn read_inputs(
    inputs: &[(String, PathBuf)],
    defects: &mut Vec<Defect>,
) -> Result<Vec<(String, Value)>, String> {
    let mut read = Vec::new();
    for (name, path) in inputs {
        if path.as_os_str().is_empty() || path.as_os_str() == "none" {
            continue;
        }
        if name == "use-case" || name == "target-base" || name == "service" {
            let text = fs::read_to_string(path)
                .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
            read.push((name.clone(), Value::String(text)));
            continue;
        }
        match read_json(path)? {
            Ok(value) => read.push((name.clone(), value)),
            Err(error) => defects.push(defect("input-not-json", format!("{name}: {error}"))),
        }
    }
    Ok(read)
}

/// A routed step's output under its schema and content checks. A reply to a route back keeps
/// its earlier result, so a defect that result has too, under a check that changed after it
/// passed, stays with it.
fn judge_routed<'v>(
    step: &str,
    schema: &Path,
    output: &Value,
    workflow: &Path,
    contract: u8,
    input: &dyn Fn(&str) -> Option<&'v Value>,
) -> Result<Vec<Defect>, String> {
    // Discovery's questions for scope belong only to a run that routes them back, so any other
    // run's result that asks them fails the schema as it did before the route.
    let omitted = (step == scope::CLIENT_ASKER && !routes_clients(workflow, contract))
        .then_some("needs_evidence");
    let mut judged = schema::validate_without(schema, output, contract, omitted)?;
    judged.extend(routed(step, output, workflow, contract, input)?);
    if let Some(earlier) = input(step) {
        let mut before = schema::validate_without(schema, earlier, contract, omitted)?;
        before.extend(routed(step, earlier, workflow, contract, input)?);
        judged.retain(|found| !before.contains(found));
    }
    Ok(judged)
}

/// The defects in a routed step's clients. In a run that routes discovery back to scope, scope
/// answers discovery's questions and may drop a dependency library discovery asked about, and
/// no client step 2 of its prompt keeps; otherwise the step keeps every earlier client.
fn answer_clients<'v>(
    step: &str,
    output: &Value,
    workflow: &Path,
    contract: u8,
    input: &dyn Fn(&str) -> Option<&'v Value>,
) -> Vec<Defect> {
    let mut defects = Vec::new();
    let discovery = input(scope::CLIENT_ASKER)
        .filter(|_| step == "select-scope" && routes_clients(workflow, contract));
    let mut droppable = Vec::new();
    if let Some(discovery) = discovery {
        defects.extend(scope::answered(
            output,
            Some(discovery),
            step,
            contract >= 7,
        ));
        let (dropped, kept) = scope::dropped(output, discovery, input(step));
        droppable = dropped;
        defects.extend(kept);
    }
    defects.extend(scope::kept(output, input(step), &droppable));
    defects
}

/// Checks one step's output under `contract`; the defects, or an error that stops the check.
fn check_step(
    workflow: &Path,
    step: &str,
    output: &Path,
    contract: u8,
    inputs: &[(String, PathBuf)],
    shared: &[String],
    draft: bool,
) -> Result<Vec<Defect>, String> {
    let schema = workflow::output_schema(workflow, step)?;
    let mut defects = Vec::new();
    let retained = output;
    let output = match read_json(output)? {
        Ok(value) => value,
        Err(error) => return Ok(vec![defect("output-not-json", error)]),
    };
    if contract >= ROUTING {
        let text = fs::read_to_string(retained)
            .map_err(|error| format!("cannot read {}: {error}", retained.display()))?;
        defects.extend(numbers::exact(&text));
    }
    let read = read_inputs(inputs, &mut defects)?;
    let input = |name: &str| {
        read.iter()
            .find(|(given, _)| given == name)
            .map(|(_, value)| value)
    };
    if let Some(asked) = question::asked(&output, step, workflow, contract, &input)? {
        defects.extend(asked);
        return Ok(defects);
    }
    if !ROUTED.contains(&step) {
        defects.extend(schema::validate(&schema, &output, contract)?);
    }
    defects.extend(question::repeated(
        &output, step, workflow, contract, &input,
    )?);
    let current = contract >= 2;
    match step {
        step if ROUTED.contains(&step) => {
            defects.extend(judge_routed(
                step, &schema, &output, workflow, contract, &input,
            )?);
            for asker in askers(contract) {
                defects.extend(scope::answered(&output, input(asker), step, contract >= 7));
            }
            defects.extend(answer_clients(step, &output, workflow, contract, &input));
        }
        "write-and-validate-scenarios" => {
            defects.extend(write_scenarios(
                &output, workflow, contract, current, &input,
            )?);
        }
        // The crate check reads Git and runs Cargo, so it runs only for a well-formed report
        // with well-formed inputs.
        // From contract 16 the crates follow the public contracts the scope gives, so the scope
        // is a required input.
        "build-protocol-crates" if contract >= 16 && input("select-scope").is_none() => {
            defects.push(defect("input-missing", "select-scope"));
        }
        "build-protocol-crates" if defects.is_empty() => {
            defects.extend(crates::built(
                &output,
                input("discover-behavior"),
                official::crates_base(contract, &input),
                input("select-scope").filter(|_| contract >= 16),
                &workflow::root(workflow),
                draft,
            ));
        }
        "register-service" => {
            defects.extend(register::check(&output, &workflow::root(workflow), &input));
        }
        "build-the-fake" => {
            defects.extend(build_the_fake(
                &output, workflow, contract, &input, shared, draft,
            )?);
            if contract >= 10 {
                let built = builds_package(&output, contract, &input, draft);
                defects.extend(late::unlisted(&output, workflow, &defects, built));
            }
        }
        "check-and-repair" => defects.extend(check_and_repair(&output, retained, &input, contract)),
        "run-acceptance" => defects.extend(run_acceptance(&output, retained, &input)),
        "replay-demonstrations" => defects.extend(replay(&output, &input, workflow, contract)),
        step if version::STEPS.contains(&step) => {
            defects.extend(version::check(step, &output, workflow, contract, &input)?);
        }
        step if official::STEPS.contains(&step) => {
            let attempt = record::attempt(retained, step);
            defects.extend(official::check(
                step,
                &output,
                workflow,
                contract,
                &input,
                attempt.as_ref(),
            )?);
        }
        "write-service-docs" => {
            let registry = Registry::load(workflow)?;
            let place = operations::place(contract)?;
            let tasks = (!draft).then_some((place, contract >= operations::BUILD_IMAGE));
            defects.extend(docs::check(
                &registry, &output, workflow, contract, input, tasks,
            ));
            defects.extend(docs::setup(&output, workflow, contract));
        }
        "publish-results" => defects.extend(publish_results(&output, &input, contract)),
        _ => {}
    }
    Ok(defects)
}

/// The `publish-results` rules: the result reports what acceptance and the scenarios show, from
/// contract 15 the transports discovery recorded, and, under `both`, the official result
/// unchanged.
fn publish_results<'v>(
    output: &Value,
    input: &dyn Fn(&str) -> Option<&'v Value>,
    contract: u8,
) -> Vec<Defect> {
    let mut defects = late::publish(
        output,
        input("write-and-validate-scenarios"),
        input("run-acceptance"),
    );
    let discovery = input("discover-behavior");
    defects.extend(transports::published(contract, output, discovery));
    defects.extend(outcome::published(output, input("integrate-before-double")));
    defects
}

/// The `replay-demonstrations` rules from contract 6: the replay ran the accepted image under the
/// docs output's setup, and the page shows what each demonstration printed there.
fn replay<'v>(
    output: &Value,
    input: &dyn Fn(&str) -> Option<&'v Value>,
    workflow: &Path,
    contract: u8,
) -> Vec<Defect> {
    if contract < 6 {
        return Vec::new();
    }
    match (input("write-service-docs"), input("run-acceptance")) {
        (Some(docs), Some(acceptance)) => {
            docs::replayed(output, docs, acceptance, &workflow::root(workflow))
        }
        (docs, acceptance) => [("write-service-docs", docs), ("run-acceptance", acceptance)]
            .into_iter()
            .filter(|(_, given)| given.is_none())
            .map(|(name, _)| defect("input-missing", name))
            .collect(),
    }
}

/// The steps a build routes back to.
const ROUTED: [&str; 2] = ["select-scope", "discover-behavior"];

/// Whether discovery may ask scope about the clients it names: from contract
/// [`scope::CLIENT_ROUTE`], when `workflow` routes discover-behavior back to select-scope at
/// [`scope::CLIENT_QUESTIONS`]. A run on an earlier contract reads the current workflow, which
/// has the route back its pinned workflow lacks, so the contract keeps its verdicts.
fn routes_clients(workflow: &Path, contract: u8) -> bool {
    contract >= scope::CLIENT_ROUTE
        && workflow::route_backs(workflow, scope::CLIENT_ASKER)
            .unwrap_or_default()
            .iter()
            .any(|(to, when)| to == "select-scope" && when == scope::CLIENT_QUESTIONS)
}

/// The rules on the result of `step`, one of `ROUTED`, besides its schema and the answers to a
/// route back.
fn routed<'v>(
    step: &str,
    value: &Value,
    workflow: &Path,
    contract: u8,
    input: &dyn Fn(&str) -> Option<&'v Value>,
) -> Result<Vec<Defect>, String> {
    let mut defects = Vec::new();
    if step == "select-scope" {
        defects.extend(scope::select(value, &Registry::load(workflow)?));
        let request = input("service").and_then(Value::as_str);
        defects.extend(outcome::check(value, request));
        let use_case = input("use-case").and_then(Value::as_str);
        defects.extend(usecase::account(value, use_case, contract >= 3));
        if contract >= 16 {
            defects.extend(transports::contracted(value));
        }
    } else {
        let conditions = workflow::ambient_conditions(workflow)?;
        let registry = Registry::load(workflow)?;
        let scope = input("select-scope");
        // A run that routes discovery back to scope lets discovery ask about a dependency
        // library that sends no requests instead of analyzing it, and about no other client.
        let asked = if routes_clients(workflow, contract) {
            defects.extend(scope::refused(value, scope));
            scope::asked_clients(value)
        } else {
            Vec::new()
        };
        defects.extend(scope::discover(
            value,
            scope,
            &asked,
            &conditions,
            &registry,
        ));
        if contract >= 5 {
            defects.extend(forms::discovered(value, scope, &registry));
        }
        if contract >= 11 {
            defects.extend(transports::inventoried(value, scope));
        }
        if contract >= 16 {
            defects.extend(transports::chosen(value, scope));
        }
    }
    Ok(defects)
}

/// The `write-and-validate-scenarios` rules, which read the scope and discovery they build on
/// and, under `both`, the official result whose scenarios the double takes over. From contract 7
/// the selected-sender rule needs the scope, so an absent scope is a defect rather than a skipped
/// rule.
fn write_scenarios<'v>(
    output: &Value,
    workflow: &Path,
    contract: u8,
    current: bool,
    input: &dyn Fn(&str) -> Option<&'v Value>,
) -> Result<Vec<Defect>, String> {
    let mut defects = scenarios::check(
        output,
        input("references"),
        input("discover-behavior"),
        input("select-scope").filter(|_| contract >= 7),
        input("integrate-before-double"),
        contract >= ROUTING,
    );
    if contract >= 7 && input("select-scope").is_none() {
        defects.push(defect("input-missing", "select-scope"));
    }
    if contract >= 5 {
        defects.extend(scenarios::pack(output));
        defects.extend(forms::covered(output, input("discover-behavior")));
    }
    if let Some(scope) = input("select-scope") {
        if current {
            let registry = Registry::load(workflow)?;
            defects.extend(coverage::check(
                output,
                scope,
                input("discover-behavior"),
                &registry,
            ));
            if contract >= 12 {
                defects.extend(coverage::versions(
                    output,
                    scope,
                    input("discover-behavior"),
                    &registry,
                ));
            }
        }
        defects.extend(usecase::cover(output, scope));
        if contract >= 8 {
            defects.extend(rerun::kept(
                output,
                input("write-and-validate-scenarios"),
                scope,
                contract >= 12,
            ));
        }
    }
    defects.extend(outcome::takeover(
        output,
        input("select-scope"),
        input("integrate-before-double"),
    ));
    Ok(defects)
}

/// The build's defects: its base against the protocol crates, its scenarios against discovery,
/// from contract 4 the paths its commit changes, from contract 17 its listeners and the
/// runners it names, and from contract 38 the startup credentials its added lines read.
fn build_the_fake<'v>(
    output: &Value,
    workflow: &Path,
    contract: u8,
    input: &dyn Fn(&str) -> Option<&'v Value>,
    shared: &[String],
    draft: bool,
) -> Result<Vec<Defect>, String> {
    // From contract 21 the build starts from the registration, which holds the protocol crates.
    let (from, label) = if contract >= register::FROM {
        ("register-service", "registration's")
    } else {
        ("build-protocol-crates", "protocol crates'")
    };
    let mut defects = crates::based(
        output,
        input(from),
        label,
        &workflow::root(workflow),
        contract >= 4,
    );
    if contract >= register::FROM && input(from).is_none() {
        defects.push(defect("input-missing", from));
    }
    let checked = contract >= operations::PACKAGE_BUILD;
    defects.extend(late::build(
        output,
        input("write-and-validate-scenarios"),
        input("discover-behavior"),
        contract >= 2,
        checked,
    ));
    if contract >= 4 {
        let registry = Registry::load(workflow)?;
        if contract >= 17 {
            for name in ["select-scope", "discover-behavior"] {
                if input(name).is_none() {
                    defects.push(defect("input-missing", name));
                }
            }
            if let (Some(scope), Some(_)) = (input("select-scope"), input("discover-behavior")) {
                defects.extend(listeners::addressed(
                    output,
                    input("write-and-validate-scenarios"),
                    scope,
                    input("discover-behavior"),
                    &registry,
                ));
            }
        }
        // From contract 25 the shared files come from the registry, so a pinned workflow
        // that still passes `--shared` can't widen or narrow them.
        let registered = contract >= 25;
        if registered && !shared.is_empty() {
            return Err(
                "`--shared` isn't accepted from contract 25; list shared files under `shared` \
                 in docs/services/services.yaml"
                    .to_owned(),
            );
        }
        defects.extend(late::owned(
            output,
            input("write-and-validate-scenarios"),
            &registry,
            &workflow::root(workflow),
            if registered {
                registry.shared()
            } else {
                shared
            },
            if draft {
                None
            } else {
                Some(operations::place(contract)?)
            },
            builds_package(output, contract, input, draft),
        ));
        if contract >= credentials::FROM {
            defects.extend(credentials::sourced(output, &workflow::root(workflow)));
        }
    }
    if contract >= trailers::FROM {
        defects.extend(trailers::check(output, &workflow::root(workflow)));
    }
    Ok(defects)
}

/// Holds an evaluation to its scenarios and to the files its own attempt wrote.
fn check_and_repair<'v>(
    output: &Value,
    retained: &Path,
    input: &dyn Fn(&str) -> Option<&'v Value>,
    contract: u8,
) -> Vec<Defect> {
    let attempt = record::attempt(retained, "check-and-repair");
    let scenarios = input("write-and-validate-scenarios");
    late::evaluate(output, scenarios, attempt.as_ref(), contract)
}

/// Whether the build-the-fake check builds the package and runs its tests itself: from contract
/// [`operations::PACKAGE_BUILD`], outside a draft, unless a review or a question that waits for
/// a scenario lets the package fail.
fn builds_package<'v>(
    output: &Value,
    contract: u8,
    input: &dyn Fn(&str) -> Option<&'v Value>,
    draft: bool,
) -> bool {
    let scenarios = input("write-and-validate-scenarios");
    contract >= operations::PACKAGE_BUILD && !draft && !late::package_may_fail(output, scenarios)
}

/// The `run-acceptance` rules: every contract proves implemented claims. A pinned run passes no
/// inputs here, so the check reads what the run accepted from its record, and fails without it.
fn run_acceptance<'v>(
    output: &Value,
    retained: &Path,
    input: &dyn Fn(&str) -> Option<&'v Value>,
) -> Vec<Defect> {
    let mut defects = Vec::new();
    let needed = [
        "check-and-repair",
        "write-and-validate-scenarios",
        "build-the-fake",
    ];
    let given: Vec<&str> = needed.into_iter().filter(|n| input(n).is_none()).collect();
    let recorded = record::accepted(retained, &given);
    let find = |name: &str| {
        input(name).or_else(|| {
            recorded
                .iter()
                .find(|(step, _)| step == name)
                .map(|(_, value)| value)
        })
    };
    let absent: Vec<&str> = needed.into_iter().filter(|n| find(n).is_none()).collect();
    if !absent.is_empty() {
        defects.push(defect(
            "proof-inputs-missing",
            format!(
                "{}: pass each with `--input`, or validate the output where its run's \
                 record retains it",
                absent.join(", ")
            ),
        ));
    }
    let found = late::accept(
        output,
        find("check-and-repair"),
        find("write-and-validate-scenarios"),
    );
    if found.is_empty() && absent.is_empty() {
        defects.extend(proof::check(output, find("build-the-fake")));
    }
    defects.extend(found);
    defects
}

/// Prints the coverage matrix generated from the five inputs [`docs::INPUTS`] names.
fn coverage_matrix(
    inputs: &[(String, PathBuf)],
    details: &[String],
    contract: u8,
) -> Result<ExitCode, String> {
    let mut read = Vec::new();
    for name in docs::INPUTS {
        let (_, path) = inputs
            .iter()
            .find(|(given, _)| given == name)
            .ok_or(format!("`--coverage-matrix` needs `--input {name} FILE`"))?;
        read.push(read_json(path)?.map_err(|error| format!("{name}: {error}"))?);
    }
    let [scope, discovery, scenarios, build, acceptance] = read.as_slice() else {
        return Err("`--coverage-matrix` needs five inputs".to_owned());
    };
    let registry = Registry::read(Path::new(registry::PATH))?;
    let (table, unregistered) = docs::matrix(
        &registry,
        [scope, discovery, scenarios, build, acceptance],
        details,
        contract >= 16,
    );
    if !unregistered.is_empty() {
        return Ok(report("write-service-docs", unregistered, ""));
    }
    io::stdout()
        .lock()
        .write_all(table.as_bytes())
        .map_err(|error| format!("cannot write the matrix: {error}"))?;
    Ok(ExitCode::SUCCESS)
}

/// Prints the scope operations another service provides, from the `select-scope` input.
fn provided_operations(scope: &Path) -> Result<ExitCode, String> {
    let scope = read_json(scope)?.map_err(|error| format!("select-scope: {error}"))?;
    let registry = Registry::read(Path::new(registry::PATH))?;
    io::stdout()
        .lock()
        .write_all(provided::list(&scope, &registry).as_bytes())
        .map_err(|error| format!("cannot write the list: {error}"))?;
    Ok(ExitCode::SUCCESS)
}

/// Prints, on standard output, each check a draft run leaves out for `step` because it builds
/// crates or needs the build image under `contract`, so a clean draft is not read as a complete
/// check.
fn skipped(step: &str, contract: u8) {
    let tasks: &[(&str, &str)] = match step {
        "write-service-docs" => &[
            (
                "operations-check",
                "`cargo xtask coverage --check` on the page's operations table needs the build image",
            ),
            (
                "content-lint",
                "`cargo xtask lint-content` needs the build image",
            ),
        ],
        "build-the-fake" if contract >= operations::PACKAGE_BUILD => &[
            (
                "operations-check",
                "`cargo xtask coverage --check` on the build commit needs the build image",
            ),
            (
                "package-failed",
                "`cargo test --workspace --locked` on the build commit needs the build image",
            ),
        ],
        "build-the-fake" => &[(
            "operations-check",
            "`cargo xtask coverage --check` on the build commit needs the build image",
        )],
        "build-protocol-crates" => &[(
            "crates-built",
            "the checks that run cargo on the commit need cargo; the Git checks ran",
        )],
        _ => &[],
    };
    let mut stdout = io::stdout().lock();
    for (code, why) in tasks {
        let _ = writeln!(stdout, "{step}: skipped: {code}: {why}");
    }
}

/// Registers the scope's service in the working directory's repository and prints the step
/// output, or prints each reason it refuses as `register-service: CODE: DETAIL` and exits 1.
fn register_service(scope: &Path, crates: &Path) -> Result<ExitCode, String> {
    let scope = read_json(scope)?.map_err(|error| format!("select-scope: {error}"))?;
    let crates = read_json(crates)?.map_err(|error| format!("build-protocol-crates: {error}"))?;
    match register::run(Path::new("."), &scope, &crates)? {
        Ok(output) => {
            writeln!(io::stdout().lock(), "{output}")
                .map_err(|error| format!("cannot write the output: {error}"))?;
            Ok(ExitCode::SUCCESS)
        }
        Err(refused) => Ok(report("register-service", refused, "")),
    }
}

/// Prints each distinct defect as `step: code: detail`, or `passed`, and returns the exit status:
/// 3 when a `scenarios-unlisted` defect says that only the list describing committed work is
/// missing, otherwise 1.
fn report(step: &str, defects: Vec<Defect>, passed: &str) -> ExitCode {
    if defects.is_empty() {
        let _ = writeln!(io::stdout().lock(), "{passed}");
        return ExitCode::SUCCESS;
    }
    let unlisted = defects
        .iter()
        .any(|found| found.code == "scenarios-unlisted");
    let mut stderr = io::stderr().lock();
    for found in defects.into_iter().collect::<BTreeSet<_>>() {
        // Indenting the later lines of a detail keeps them with their finding when the factory
        // runner quotes the output.
        let detail = found.detail.replace('\n', "\n  ");
        let _ = writeln!(stderr, "{step}: {}: {detail}", found.code);
    }
    if unlisted {
        ExitCode::from(3)
    } else {
        ExitCode::FAILURE
    }
}

fn main() -> ExitCode {
    let result = arguments().and_then(|mode| match mode {
        Mode::Step {
            workflow,
            step,
            output,
            contract,
            inputs,
            shared,
            draft,
        } => check_step(&workflow, &step, &output, contract, &inputs, &shared, draft).map(
            |defects| {
                if draft {
                    skipped(&step, contract);
                }
                let kind = if draft { "draft" } else { "output" };
                report(
                    &step,
                    defects,
                    &format!("step `{step}` {kind} passed its checks"),
                )
            },
        ),
        Mode::Acceptance {
            evaluation,
            contract,
        } => run::acceptance(&evaluation, contract),
        Mode::Replay {
            docs,
            evaluation,
            acceptance,
            contract,
        } => run::replay(&docs, &evaluation, &acceptance, contract),
        Mode::Matrix {
            inputs,
            details,
            contract,
        } => coverage_matrix(&inputs, &details, contract),
        Mode::Provided { scope } => provided_operations(&scope),
        Mode::Register { scope, crates } => register_service(&scope, &crates),
        Mode::XtaskCoverage { flag } => operations::coverage(flag.as_deref()),
        Mode::ServiceLinks { dir } => docs::service_links(&dir).map(|defects| {
            let passed = format!("every link in {} resolves", dir.display());
            report("service-links", defects, &passed)
        }),
    });
    result.unwrap_or_else(|error| {
        let _ = writeln!(io::stderr().lock(), "prompts: {error}\n{USAGE}");
        ExitCode::from(2)
    })
}
