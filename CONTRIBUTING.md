# Contributing

Thank you for your interest in Azure Double. The [README](README.md#documentation) links the pages for people who use Azure Double, [Documentation for contributors](#documentation-for-contributors) links the pages for people who change it, and the [agent instructions](AGENTS.md) hold the rules for people and coding agents who change the repository.

## Before you start

Search [existing issues](https://github.com/Azure/double/issues) and [pull requests](https://github.com/Azure/double/pulls) before opening a new one. Use the issue templates for bug reports, feature requests, and documentation feedback. Discuss significant changes in an issue before starting work.

Do not post credentials, private customer data, or security vulnerabilities in issues or pull requests. Follow [SECURITY.md](SECURITY.md) for private vulnerability reporting.

## Do each job one way

Before you write code, read the [building blocks](docs/architecture.md#building-blocks) catalog. It names one home for each job that recurs in the repository, such as reading the service time, building an error body, starting a test instance, launching the portal's browser, or naming the base image. When your change needs one of those jobs, or a job that existing code already does, use that home. When the home lacks something your change needs, extend it in the same pull request. Don't add a second way to do the job. When your change adds a job that other code is likely to need, add its row to the catalog in the same pull request. A [weekly audit](docs/consistency-audit.md) finds jobs that the code does in more than one way and opens an issue for a maintainer to decide each one.

## Documentation for contributors

These pages are for people who change Azure Double.

### The emulators

| Page | What it covers |
|---|---|
| [Providers](docs/providers.md) | The contract a provider implements to emulate an Azure service: its hosts, routes, calls, command group, and management operations, and how to add one |
| [Service registry](docs/registry.md) | How a provider declares its hosts, dependencies, and services, and how the runtime selects providers |
| [Resource provider control plane](docs/design/arm-control-plane.md) | How Resource Manager handles resource operations and how a test starts with defaults or restores a local environment directly |
| [Provider dispatch design](docs/design/arm-provider-dispatch.md) | How Resource Manager learns which provider owns a resource type, calls it in-process as the caller, checks access once, and what the deployments service builds on |
| [Emulator architecture](docs/architecture.md) | The Rust workspace, its crates and how they relate, the building blocks catalog that names one home for each recurring job, the portal server and assets, the state engine, the HTTPS certificates crate, and the lint policy |
| [Portal extensions design](docs/design/portal-extensions.md) | The tabs, pages, header actions, and search providers an installed provider can add |
| [Portal extension host design](docs/design/portal-extension-host.md) | How the browser loads provider pages and what happens when it refuses an extension |
| [Portal service catalog design](docs/design/portal-service-catalog.md) | The evidence and version records the portal catalog displays, and the records it refuses |
| [State store design](docs/design/state-store.md) | Why each environment's state lives in memory, how the state engine checks writes, and [how to run `cargo xtask verus`](docs/local-checks.md#state-store-proof) |
| [Verus verification proposal](docs/design/verus-verification.md) | Which Rust decisions benefit from a proof, what each proof covers, and how one check can report several results |
| [Simulation depth](docs/design/simulation-depth.md) | How the proposed design distinguishes simulated resource state from local execution in test results |
| [Services with an official emulator](docs/design/official-emulators.md) | The three outcomes the factory offers for a service with an official Microsoft emulator, how the catalog reports each implementation, and how `azure-double start` selects one |
| [Certificates design](docs/design/certificates.md) | How the `azure-double-tls` crate creates and stores the installation root, issues the `localhost` certificate, checks operator-supplied host certificates, and selects one for each TLS handshake |
| [Ambient sources](docs/ambient-sources.md) | The `azure-double-ambient` sources for time, location, region, network address, and identifiers, and how to test behavior that reads them |
| [Ambient conditions](docs/design/ambient-conditions.md) | The design for the inputs a test controls, such as time, location, and randomness |
| [Feature flags](docs/design/feature-flags.md) | How a flag keeps functionality in preview off by default, how code declares and reads it, and the lifetime rule `cargo xtask flags` enforces |

### The factory

The factory reads published Azure specifications, service documentation, and the behavior that released clients expect. It writes behavioral tests, checks them against real Azure, and builds an emulator that passes them. Contributors run the factory as a Copilot plugin, and it delivers each service as a [stack of pull requests](docs/factory/README.md#delivering-services-in-a-pull-request-stack), which merge as [how a pull request merges](#how-a-pull-request-merges) describes.

| Page | What it covers |
|---|---|
| [Factory design](docs/factory/README.md) | The factory architecture: its components, how a service is built and checked, and the acceptance environment |
| [Build a missing feature in one run](docs/factory/one-shot.md) | How to have the factory build something Azure Double lacks from one request, with an example |
| [Find pull requests ready for review](docs/factory/checks/pr-dispatch.md) | How to list review candidates without posting to GitHub |
| [Review pull requests as they become ready](docs/factory/pr-watch.md) | How to run a watcher that reviews each ready pull request with Copilot or Claude and posts the review, alongside other people's watchers |
| [Factory workflows](docs/factory/workflows/README.md) | How the factory chooses a workflow, and one page for each workflow |
| [Link-local addresses](docs/factory/checks/link-local-addresses.md) | How an acceptance suite lists the fixed link-local addresses that released clients call by default, how the check adds them with no route off the host, and what the report records about the container that adds them |
| [Source-similarity check](docs/factory/checks/source-similarity.md) | How to run the check that reports code spans matching reference sources, what counts as a match, and how to read its report |
| [Agent dispatch](docs/factory/agent-dispatch.md) | How `runner run` carries out each agent step with one call to an agent program, how to choose each agent's model, and how the call's cost becomes the step's spending |
| [Copilot dispatch](docs/factory/agent-dispatch/copilot.md) | What `agent-dispatch` does when the agent program is the GitHub Copilot command-line program, and how the call's AI credits become the step's spending |
| [Claude Code dispatch](docs/factory/agent-dispatch/claude.md) | What `agent-dispatch` does when the agent program is Claude Code: how it builds each agent from its definition, and how the call's cost in dollars becomes the step's spending |
| [Client endpoint probes](docs/client-endpoints.md) | Which released Azure clients accept plain-HTTP endpoints, the settings each needs, the exact error when a client refuses, and how to run the probes |

The factory design describes the intended design. It links to the code for each part that's built.

### Development

| Page | What it covers |
|---|---|
| [Release notes](https://github.com/Azure/double/releases) | The changes generated from merged pull requests for each release |
| [Dependency policy](docs/dependency-policy.md) | The rules every dependency meets, how `cargo xtask deny` checks them, and its output |
| [Development tasks](docs/xtask.md) | The `cargo xtask` tasks, with their output, including `cargo xtask ci`, the standard CI suite |
| [Releases](docs/releases.md) | Release access, version preparation, the manual GitHub-only release workflow, and failure recovery |
| [Run the checks locally](docs/local-checks.md) | The tests that need a program outside the Rust toolchain, with what each needs and its command, and the pre-commit hook |
| [Run acceptance suites against Azure](docs/run-suites-against-azure.md) | How a maintainer checks an acceptance suite's expected answers against Azure, what a run creates and deletes, and how to clean up after an interrupted run |
| [Dev container](docs/dev-container.md) | The supported development environment, how it is provisioned, and how to build it and run the checks from a terminal |
| [Continuous integration](docs/continuous-integration.md) | What the CI workflow runs and how it isolates each job, how Dependabot proposes updates, and the branch rules for `main` |
| [Hermetic runs](docs/hermetic-runs.md) | How `cargo xtask run` isolates resources, and how the isolated workspace and concurrent engine-host checks run |
| [Agent instructions](AGENTS.md) | The rules for people and coding agents who change the repository, with links to the instructions for each task |
| [Documentation instructions](.github/instructions/documentation.instructions.md) | Where pages live and how to write them, including diagrams, screenshots, and terminal output |
| [Design principles](docs/design/principles.md) | The principles that decide Azure Double's design, the triage of feature requests, and pull request reviews, in priority order |
| [Values](docs/design/values.md) | Why the principles have that order, and how conflicts between them are resolved |

## Build and check the Rust workspace

Run `cargo xtask ci` from the repository root on [Azure Linux](https://learn.microsoft.com/en-us/azure/azure-linux/) 4 using the Rust toolchain pinned in [rust-toolchain.toml](rust-toolchain.toml). It runs the standard suite of the [CI workflow](.github/workflows/ci.yml). The [state store proof](docs/continuous-integration.md#verus-proofs) runs in a separate job, so the standard suite needs no Verus installation. The [dev container](docs/dev-container.md) supplies the standard environment. The [cargo xtask ci](docs/xtask.md#cargo-xtask-ci) section lists where the checks are defined, shows the task's output, and explains how to add a check.

The `portal-assets` step (and the `xtask` package's own tests) need Node.js on `PATH` and the portal's locked packages installed: run `bash xtask/ci/prepare.sh portal` from the workspace root first, as the [portal README](portal/README.md#build-and-open-the-portal) describes. Without them, `cargo xtask ci` and `cargo test -p xtask` fail naming the missing prerequisite instead of skipping the check.

To run the suite against the committed checkout in an offline Azure Linux container, use `cargo xtask ci --runtime podman`. Podman is the only supported runtime. See the [hermetic runs guide](docs/hermetic-runs.md) for how the command isolates each run. Keep credentials out of any Cargo configuration file used for provisioning.

The integration tests of `azure-double` build as one executable. [tests/main.rs](crates/azure-double/tests/main.rs) declares each test file as a module, and the helpers that the tests share live in [tests/support](crates/azure-double/tests/support). To add a test file, declare it in `main.rs`. To run one file, run `cargo test --locked -p azure-double --test main <file>::`. The filter matches any part of a test's name, so `time::` also runs `entra_service_time::`. To run one test, give its full name and `--exact`, after `--`. A test file that needs a program outside the Rust toolchain is its own target in [Cargo.toml](crates/azure-double/Cargo.toml) with `required-features`, as [Run the checks locally](docs/local-checks.md) describes. The tests share one process, so a test must not change process-wide state, such as an environment variable or the current directory, and must choose its ports and file names at run time. The one test that binds fixed ports is in [tests/addressing.rs](crates/azure-double/tests/addressing.rs), and it explains why.

Some changes need a step that the suite doesn't take for you:

| When you change | Do this |
|---|---|
| `Cargo.lock` or the portal's notices | Run `cargo xtask notices` and commit both notice files in the same pull request, as [release notices](docs/dependency-policy.md#release-notices) describes. |
| `deny.toml` | Submit the change in its own pull request, as [change the policy](docs/dependency-policy.md#change-the-policy) describes. |
| A pin in [xtask/ci/prepare.sh](xtask/ci/prepare.sh), or a copy of one | Change the pin and its copies in the same commit, as the [dev container](docs/dev-container.md) page says. [cargo xtask dev-container-pins](docs/xtask.md#cargo-xtask-dev-container-pins) fails, naming the pin, when a copy differs. |
| A lint in `[workspace.lints]` | Update the lint map and the lint fixtures, as [cargo xtask lint-map](docs/xtask.md#cargo-xtask-lint-map) and [cargo xtask lint-fixtures](docs/xtask.md#cargo-xtask-lint-fixtures) describe. |
| A generated page, such as [client endpoint probes](docs/client-endpoints.md), the [CLI guide](docs/cli.md), or the [crate table](docs/architecture.md#workspace), or its sources, such as the options of `azure-double cloud` or a crate's `description` | Change the sources, run [cargo xtask pages](docs/xtask.md#cargo-xtask-pages), and commit the page with them. `cargo xtask lint-content` fails, naming the page and the command, when a page differs from what its sources give. |
| A route's `operation`, a `// covers:` comment, or a `spec` pin in the [service registry](docs/services/services.yaml) | Run [cargo xtask coverage](docs/xtask.md#cargo-xtask-coverage) and commit the pages it writes. For a changed `spec` pin, run `cargo xtask coverage --refresh` instead, which reads the pinned files from GitHub, and also commit the snapshot, `docs/services/specs.json`. `cargo xtask lint` fails, naming the page, when a table is stale. |
| A management operation | Regenerate both management references and commit them with the change, as [Manage Azure Double](docs/management.md#declare-management-operations-in-a-provider) describes. |
| A table that a service page takes from the YAML file beside it | Edit the YAML, run [cargo xtask pages](docs/xtask.md#tables-from-yaml-files), and commit both. |
| Code that a test checks with a program outside the Rust toolchain, such as the help banner, the listeners, the certificates, the release files, or the container image | Run the matching test in [Run the checks locally](docs/local-checks.md). The suite compiles some of these tests but doesn't run them. |
| The [build guide](docs/building.md), the release, or what a command in the guide prints | Run [cargo xtask guide-check](docs/xtask.md#cargo-xtask-guide-check). |
| The portal | Follow the [local portal guide](portal/README.md) to build the static assets, check them in a browser, and [check accessibility](portal/README.md#check-accessibility). |

## Check each commit

The pre-commit hook in [.githooks/pre-commit](.githooks/pre-commit) runs rustfmt, Clippy, and the content rules on the staged files and stops the commit when a check fails. Git doesn't run hooks from a fresh clone, so run `cargo xtask hooks` once for each clone, before your first commit, unless yours is a [documentation-only contribution](#submitting-a-pull-request). [Pre-commit hook](docs/local-checks.md#pre-commit-hook) describes what it does when you already use hooks of your own.

## Releases

Maintainers use the [release workflow](docs/releases.md) to validate the source, generate release notes from merged pull requests, build the Linux release files and container images, and create a Git tag and a GitHub Release with the files attached.

## Submitting a pull request

1. Fork the repository and create a branch for your change. If you have [push access](https://docs.github.com/en/organizations/managing-user-access-to-your-organizations-repositories/managing-repository-roles/repository-roles-for-an-organization) to `Azure/double`, create the branch there instead of in a fork.
2. Give the change one purpose, follow the [pull request instructions](.github/instructions/pull-requests.instructions.md) on size, and update related documentation.
3. Check spelling, Markdown rendering, and any links you add or change. Preview issue forms on GitHub when changing them.
4. Run `cargo xtask hooks` and then [cargo xtask lint](docs/xtask.md#cargo-xtask-lint) on your committed change, and fix what they report, before you open the pull request and before each later push.
5. [Review your change with the contribution review agent](#review-your-change-with-the-contribution-review-agent), as the pull request instructions require.
6. Open an independent pull request against `Azure/double`'s `main` branch. In a [factory stack](docs/factory/README.md#delivering-services-in-a-pull-request-stack), target the preceding branch so reviewers see only your change. If you work from a fork, target `main` and say in each description which pull request is below it; maintainers retarget stacked pull requests. Don't run `gh stack link` from a fork, because [stacked pull requests](https://docs.github.com/en/pull-requests/reference/stacked-pull-requests) need every branch in the same repository. With push access, stack your branches in `Azure/double` and link them with `gh stack link`. When the pull request below yours merges, retarget yours to `main` and rebase. Describe the motivation, summarize the changes, link related issues, and explain how you validated the change.
7. Write a descriptive pull request title. The release workflow generates notes from merged pull requests; no separate changelog entry or follow-up push is required.

A documentation-only contribution needs no build dependencies installed, so it can skip the hook setup and step 4 and leave the lint steps to CI. It still needs the contribution review, and the pull request instructions say what to do when you can't run an AI agent.

### How a pull request merges

The contribution review decides whether a pull request needs a person. A pull request merges when all of these hold:

- The latest contribution review names the current head and base. Either it reports `no problems found`, or every undisputed [required finding](.github/skills/contribution-review/SKILL.md#return-the-report) is fixed, and a maintainer other than the author records a decision on each disputed required finding and answers each open question on the current head, then approves that head. [Post the report](.github/skills/contribution-review/SKILL.md#post-the-report) says which review event each result gets and who can approve.
- If a maintainer asked to review, that maintainer approved the current head.
- The CLA check and the CI checks pass, and the branch is up to date with its base.

After the first review, each later review is a *re-review* that checks only the fixes. The [re-review rules](.github/skills/contribution-review/SKILL.md#review-the-contribution) say what it covers, which problems become linked follow-up issues instead of blocking the merge, and which findings block in any round.

When a pull request is ready for review, [CODEOWNERS](.github/CODEOWNERS) on its target branch has GitHub request a review from the `@Azure/double` team. That request doesn't block the merge. Only people with write access merge, and they check the conditions above. A contributor without write access asks a maintainer to merge.

[Branch rules](docs/continuous-integration.md#branch-rules) lists the rules for `main` and says how a repository admin applies them.

## Review your change with the contribution review agent

The [pull request instructions](.github/instructions/pull-requests.instructions.md) say when a pull request needs this review and what to do with its findings. An AI agent runs it: River, the `azure-double:river` agent in the [factory plugin](factory/README.md), reviews a pull request, a local change, a feature request, or selected Rust files against the repository's rules. It returns a report to you and doesn't post comments or change files. The [contribution review skill](.github/skills/contribution-review/SKILL.md) lists what it checks and the report format.

The review also reads changes you haven't committed. Before the review of a change you're about to push, commit that change and leave nothing else uncommitted in the worktree.

To review a local change, save your proposed title and description in a file outside the worktree, so the review doesn't treat the file as part of your change. Then run [GitHub Copilot CLI](https://docs.github.com/en/copilot/concepts/copilot-surfaces/copilot-cli) from the root of the worktree. `--plugin-dir factory` loads the agent from the worktree, so you don't need to install the plugin. Replace `origin` with the remote that holds the pull request's target, `main` with the preceding branch for a stacked branch, and `../description.md` with your file:

```shell
git fetch origin main && base=$(git rev-parse FETCH_HEAD) && description=$(cat ../description.md) && [ -n "$description" ] && copilot --plugin-dir factory --agent azure-double:river --no-ask-user --silent --deny-tool='write' --prompt "Start a new review. Review my local change against commit $base, using the review instructions from that commit. My proposed title and description follow.

$description"
```

The command fetches the target branch and names the fetched commit in the request, so the review compares against that commit and takes its rules from it, not from a local `main` that can be out of date. It stops before it starts the agent when the fetch fails or when the file is missing or empty. It grants the agent no tools and can't ask for permission, so the agent runs only the commands that Copilot CLI treats as read-only, such as `git diff` and `git show`. The command denies the tools that create and change files. The agent can't run the content rules or the changed behavior this way. Run `cargo xtask lint-content` yourself from the repository's root, and put the command and its result in your description.

The report's heading line is `Contribution review: <result>`, sometimes after `###`. A script can find that line with `grep -E '^(### )?Contribution review: '`. The heading alone doesn't say whether you can ask for a review: read the rows under **What to fix**, and check the two commits the report names. The reviewed head is the commit you mean to push, and the base is the commit you fetched.

To review in a session instead, fetch the target, run `copilot --plugin-dir factory --agent azure-double:river` from the root of your worktree, and ask for the review, naming the commit you fetched, for example "Review my local change against commit 0123abc, using the review instructions from that commit." Paste your proposed title and description after the request. For a stacked branch, fetch and name the preceding branch's commit. Start a new session for each review. Don't reuse the session that wrote the change. A session can ask for your permission to run a command, so use one to have the review run the behavior of your own change. The skill's [review steps](.github/skills/contribution-review/SKILL.md#review-the-contribution) limit how to run another person's change.

### The review on GitHub

Run the contribution review locally, as [the steps above](#review-your-change-with-the-contribution-review-agent) describe; that is the review that works.

A [GitHub Agentic Workflow](https://github.github.com/gh-aw/), [contribution-review-command.md](.github/workflows/contribution-review-command.md), is a trial of the same review as a `/contribution-review` command from someone with write access. Under the repository's integrity policy it publishes nothing: the policy withholds every pull request's diff, so a deterministic job skips the agent and the command spends no AI credits. [What it can read](docs/contribution-review-workflows.md#what-it-can-read) explains why. Nothing runs automatically, so opening or updating a pull request can't spend the project's AI budget. The hosted command is unverified until the trial runs in [contribution review workflow](docs/contribution-review-workflows.md#check-the-workflow) are linked there; that page also describes what it may do and spend.

If you can't run an AI agent, follow the draft procedure in the [pull request instructions](.github/instructions/pull-requests.instructions.md), and ask a maintainer to run the contribution review locally on the draft and after each push.

After you edit the workflow, install [GitHub Agentic Workflows](https://github.github.com/gh-aw/setup/quick-start/) v1.4.8 (`gh extension install github/gh-aw --pin v1.4.8`; `gh aw version` confirms it), run `gh aw compile --strict`, and commit the regenerated `.lock.yml` file with it.

## Contributor License Agreement

All contributions must be made subject to Microsoft's [Contributor License Agreement (CLA)](https://cla.opensource.microsoft.com/), declaring that you have the right to, and actually do, grant us the rights to use your contribution.

When you submit a pull request, the CLA bot determines whether you need to sign the CLA and decorates the pull request appropriately. Follow any instructions provided by the bot before your contribution can be accepted. You generally only need to sign once across repositories using Microsoft's CLA.

## Code of conduct

This project has adopted the [Microsoft Open Source Code of Conduct](CODE_OF_CONDUCT.md). For more information, see the [Code of Conduct FAQ](https://opensource.microsoft.com/codeofconduct/faq/) or contact [opencode@microsoft.com](mailto:opencode@microsoft.com) with questions or comments.
