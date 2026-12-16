# Contributing

Thank you for your interest in Azure Double. The [documentation overview](docs/overview.md) links to every page, and the [agent instructions](AGENTS.md) hold the rules for people and coding agents who change the repository.

## Before you start

Search [existing issues](https://github.com/Azure/double/issues) and [pull requests](https://github.com/Azure/double/pulls) before opening a new one. Use the issue templates for bug reports, feature requests, and documentation feedback. Discuss significant changes in an issue before starting work.

Do not post credentials, private customer data, or security vulnerabilities in issues or pull requests. Follow [SECURITY.md](SECURITY.md) for private vulnerability reporting.

## Documentation for contributors

The [README](README.md) and the [overview](docs/overview.md) link the pages for people who use Azure Double. These pages are for people who change it.

### The emulators

| Page | What it covers |
|---|---|
| [Providers](docs/providers.md) | The contract a provider implements to emulate an Azure service: its hosts, routes, calls, command group, and management operations, and how to add one |
| [Emulator architecture](docs/architecture.md) | The Rust workspace, its crates and how they relate, the portal server and assets, the state engine, the HTTPS certificates crate, and the lint policy |
| [State store design](docs/design/state-store.md) | Why each environment's state lives in memory, and how the state engine versions and checks every write |
| [Certificates design](docs/design/certificates.md) | How the `azure-double-tls` crate creates and stores the installation root, issues the `localhost` certificate, checks operator-supplied host certificates, and selects one for each TLS handshake |
| [Ambient sources](docs/ambient-sources.md) | The `azure-double-ambient` sources for time, location, region, network address, and identifiers, and how to test behavior that reads them |
| [Ambient conditions](docs/design/ambient-conditions.md) | The design for the inputs a test controls, such as time, location, and randomness |

### The factory

The factory reads published Azure specifications, service documentation, and the behavior that released clients expect. It writes behavioral tests, checks them against real Azure, and builds an emulator that passes them. Contributors run the factory as a Copilot plugin, and it delivers each service as a [stack of small pull requests](docs/design/factory.md#delivering-services-in-a-pull-request-stack) for maintainers to review.

| Page | What it covers |
|---|---|
| [Factory design](docs/design/factory.md) | The factory architecture: its components, how a service is built and checked, and the acceptance environment |
| [Factory workflows](docs/design/workflows/README.md) | How the factory chooses a workflow, and one page for each workflow |
| [Source-similarity check](docs/factory/checks/source-similarity.md) | How to run the check that reports code spans matching reference sources, what counts as a match, and how to read its report |
| [Copilot dispatch](docs/factory/copilot-dispatch.md) | How `runner run` carries out each agent step with one call to the GitHub Copilot command-line program, how to choose each agent's model, and how the call's AI credits become the step's spending |
| [Client endpoint probes](docs/client-endpoints.md) | Which released Azure clients accept plain-HTTP endpoints, the settings each needs, the exact error when a client refuses, and how to run the probes |

The factory design describes the intended design. It links to the code for each part that's built.

### Development

| Page | What it covers |
|---|---|
| [Changelog](CHANGELOG.md) | The notable changes in each release, with the pull request and contributor for each entry |
| [Dependency policy](docs/dependency-policy.md) | The rules every dependency meets, how `cargo xtask deny` checks them, and its output |
| [Development tasks](docs/xtask.md) | The `cargo xtask` tasks, with their output, including `cargo xtask ci`, the standard CI suite |
| [Releases](docs/releases.md) | Release access, version preparation, the manual GitHub-only release workflow, and failure recovery |
| [Hermetic runs](docs/hermetic-runs.md) | How `cargo xtask run` isolates resources, and how the isolated workspace and concurrent engine-host checks run |
| [Agent instructions](AGENTS.md) | The rules for people and coding agents who change the repository, with links to the instructions for each task |
| [Documentation instructions](.github/instructions/documentation.instructions.md) | Where pages live and how to write them, including diagrams, screenshots, and terminal output |
| [Design principles](docs/design/principles.md) | The principles that decide Azure Double's design, the triage of feature requests, and pull request reviews, in priority order |
| [Values](docs/design/values.md) | Why the principles have that order, and how conflicts between them are resolved |

## Build and check the Rust workspace

Run `cargo xtask ci` from the repository root on [Azure Linux](https://learn.microsoft.com/en-us/azure/azure-linux/) 4 using the Rust toolchain pinned in [rust-toolchain.toml](rust-toolchain.toml). It runs the standard CI suite, the same checks that the [CI workflow](.github/workflows/ci.yml) runs. The [cargo xtask ci](docs/xtask.md#cargo-xtask-ci) section lists where the checks are defined, shows the task's output, and explains how to add a check.

The `portal-assets` step (and the `xtask` package's own tests) need Node.js on `PATH` and the portal's locked packages installed: run `npm ci --prefix portal` first, as the [portal README](portal/README.md#build-and-open-the-portal) describes. Without them, `cargo xtask ci` and `cargo test -p xtask` fail naming the missing prerequisite instead of skipping the check.

The version test starts the built executable and checks its output against the package version. The `lint-fixtures` task runs Clippy on deliberately incorrect examples outside the workspace. It checks which warnings each example produces, so a missing warning is a failure even if another example produces the same warning.

The `lint-map` task compares the guideline-to-lint map in the [Rust conventions reference](.github/skills/contribution-review/references/rust-conventions.md#lints-that-decide-a-convention) with `[workspace.lints]` in [Cargo.toml](Cargo.toml). It fails, naming the lint, when the map omits a configured lint or lists one the workspace doesn't configure. It also fails, naming the source, when a link in the Source column of the review checklist in that reference also appears in the Source column of the map, because the checklist covers only the conventions no lint decides. The check reads no other checklist column. To check an edited copy of the reference, pass its path: `cargo xtask lint-map <file>`.

The `deny` task runs `cargo deny check licenses bans sources advisories` against the [dependency policy](docs/dependency-policy.md) in [deny.toml](deny.toml) and prints the commit of the advisory database the check read. If a fetch changes the database during the check, the task runs the check again. The task and its tests need [cargo-deny](https://github.com/EmbarkStudios/cargo-deny) and Git.

The task never downloads anything, so prepare the workspace before the first run:

1. Run `cargo install cargo-deny --version 0.22.3 --locked`. Afterwards, `cargo deny --version` prints `cargo-deny 0.22.3`. Use the version pinned in [.github/workflows/ci.yml](.github/workflows/ci.yml), and change both together.
2. Run `cargo deny fetch db` to download the [RustSec advisory database](https://github.com/rustsec/advisory-db). The command exits with status 0.
3. Run `cargo fetch --locked` to download every crate in `Cargo.lock`, including crates built only for other platforms. The command exits with status 0.

Run step 2 again when the task reports the database as stale or missing.

The `xtask` alias in [.cargo/config.toml](.cargo/config.toml) runs `cargo run --package xtask`, and that Cargo builds the task before the task can pass `--offline` to cargo-deny. To keep the build offline as well, run the task in a prepared workspace through Cargo's offline flags:

```shell
cargo run --offline --locked --package xtask -- deny
```

Add `--manifest-path <path to Cargo.toml>` after `deny` to check another manifest's dependency graph against the same policy. The task runs cargo-deny in that manifest's directory, so the Cargo configuration beside the manifest applies. The tests use this option to run the task on fixtures in `tests/deny-fixtures` that break the policy.

The `notices` task writes [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt) and its copy `portal/dist/notices.txt` from the portal's notices in `portal/THIRD-PARTY-NOTICES.txt` and the dependency graph, with the license and notice texts of every Rust crate a release ships. After a change to `Cargo.lock` or to the portal's notices, run `cargo xtask notices` and commit both files in the same pull request. `cargo xtask ci` runs `cargo xtask notices --check`, which fails when either file is stale or a shipped crate has no license text. The [dependency policy](docs/dependency-policy.md#release-notices) explains each failure.

Each test run gets its own Cargo home with a small advisory database built by the test, so no test reads the advisory database on your machine. The workspace test copies every crate in `Cargo.lock` into its Cargo home with `cargo vendor`, so it needs the crates that `cargo fetch --locked` downloads. To check the workspace against the current advisory database, run the `deny` task.

Submit a change to `deny.toml` in its own pull request. The exception is a newly allowed license: add it in the pull request that adds the dependency needing it, with a comment beside it naming that dependency.

On Linux, the [CLI tests](crates/azure-double/tests/cli.rs) whose names start with `terminal::` run the executable on a pseudo-terminal to check the help banner. They create the pseudo-terminal with the `script` command from util-linux. Before you run them, check that `script --version` prints a line that starts with `script from util-linux`. To run only these tests, run `cargo test --locked -p azure-double --test cli terminal::`.

If `script` isn't on the `PATH`, each of these tests fails with a panic message that starts with `script from util-linux starts:` and names the error. The `cargo test` command then exits with status 101. On other operating systems, Cargo doesn't compile these tests, so `cargo test` neither runs nor lists them. To check the banner from another operating system, run them on Linux, such as in a Linux container.

The [OpenSSL certificate tests](crates/azure-double-tls/tests/name_constraint_openssl.rs) check the installation root with the `openssl` command. They build only with the `engine` feature of `azure-double-tls`. `cargo xtask ci` compiles them for Clippy but doesn't run them. When `openssl` isn't on the `PATH`, each test fails with a panic message that starts with `could not start openssl`. To run them, run this command from the repository root:

```shell
cargo test --locked -p azure-double-tls --features engine --test name_constraint_openssl
```

With OpenSSL 3.0, the target reports `test result: ok. 5 passed`. The [certificates design](docs/design/certificates.md#tests) explains what the tests check.

The tests in the following table check the [certificate commands](docs/cli.md#manage-the-installation-root) with programs outside the Rust toolchain, so each one builds only with a feature of `azure-double`. `cargo xtask ci` compiles them for Clippy but doesn't run them. A test fails, rather than being skipped, when a program it needs is missing.

| Test target | Feature | Needs | What it shows |
|---|---|---|---|
| [`certificate_env_curl`](crates/azure-double/tests/certificate_env_curl.rs) | `engine` | `sh` and `curl` | curl connects with certificate checks on, using the `env` settings or the `export` file, and no trust store changes. |
| [`certificate_env_dotnet`](crates/azure-double/tests/certificate_env_dotnet.rs) | `engine` | `sh` and the .NET 10 SDK | A .NET `HttpClient` connects with the `env` settings, still trusts the system's roots, and no trust store changes. It restores no packages, so it runs without a network. |
| [`trust_store`](crates/azure-double/tests/trust_store.rs) | `trust-store` | An Azure Linux 4 container, run as root | `trust`, `untrust`, and `rotate` change the system trust store only as they say, `untrust` restores it, and `rotate` leaves one root. |

Run the first two from the repository root:

```shell
cargo test --locked -p azure-double --features engine --test certificate_env_curl --test certificate_env_dotnet
```

The `trust_store` tests change the trust store of the system they run on, so run them only inside a disposable container, never on your own machine. They refuse to run outside a container or as a user other than root, and they must run one at a time:

```shell
cargo test --locked -p azure-double --features trust-store --test trust_store -- --test-threads=1
```

Each target prints its test totals. Check that the run reports no failed or ignored tests.

See the [local portal guide](portal/README.md) to build the static assets, check them in a browser, and [check accessibility with AI-Scan](portal/README.md#check-accessibility-with-ai-scan).

The [management reference](docs/management-reference.md) and the example provider's [management reference](crates/azure-double-provider-example/management-reference.md) are generated from the management declarations, and the `reference_page` tests fail when either is stale. After you add or change a management operation, regenerate them from the repository root and commit them with the change:

```shell
UPDATE_REFERENCE=1 cargo test --locked -p azure-double --test management reference_page
UPDATE_REFERENCE=1 cargo test --locked -p azure-double-provider-example --test management reference_page
```

[Manage Azure Double](docs/management.md#declare-management-operations-in-a-provider) describes how a provider declares its operations.

To run those checks against the committed checkout in an offline Azure Linux container, use `cargo xtask ci --runtime podman`. Podman is the only supported runtime. See the [hermetic runs guide](docs/hermetic-runs.md) for how the command isolates each run. Keep credentials out of any Cargo configuration file used for provisioning.

`cargo xtask package` builds the Linux release of `azure-double`: an installer, a `tar.gz` archive, and `SHA256SUMS`, in `target/package`. `cargo xtask artifact-check` then installs that release in a clean Azure Linux 4 container, with no network, source tree, or compiler, and checks the installed CLI and every listener of `azure-double start`. The check needs Podman on the `PATH`, so `cargo xtask ci` doesn't run it. The [release workflow](docs/releases.md#validation-and-publication) also builds the macOS and Windows archives, with `cargo xtask package --target`, and runs them on those systems. Run both after a change to the release, the installer, or what the CLI prints or serves:

```shell
cargo xtask package
cargo xtask artifact-check
```

The check prints `ok` for each of its 12 checks and exits with status 0. [Development tasks](docs/xtask.md#cargo-xtask-artifact-check) lists the checks and shows the output, and the [CLI guide](docs/cli.md#install-the-cli) describes the release files and how users install them. The [artifact tests](xtask/tests/artifact.rs) build only with the `engine` feature of `xtask`. They run the check with Podman, and fail when Podman isn't on the `PATH`:

```shell
cargo test --locked -p xtask --features engine --test artifact
```

After a change to the [getting-started guide](docs/getting-started.md), the release, or what a command in the guide prints, run [cargo xtask guide-check](docs/xtask.md#cargo-xtask-guide-check), which runs each command in the guide and checks that it prints what the guide shows.

## Use the dev container

The [dev container](https://containers.dev/) in [.devcontainer](.devcontainer/devcontainer.json) is the supported development environment, and [Podman](https://podman.io/) is the container runtime. Its [Containerfile](.devcontainer/Containerfile) starts from an [Azure Linux](https://learn.microsoft.com/en-us/azure/azure-linux/) 4 base image pinned by digest. It installs Git, `script`, and the C compiler and linker from the Azure Linux package repositories, then the Rust toolchain pinned in [rust-toolchain.toml](rust-toolchain.toml) with Clippy and rustfmt, and cargo-deny. The container runs as the `dev` account. To open the repository in it from Visual Studio Code, set the Dev Containers extension's `dev.containers.dockerPath` setting to `podman`; the extension then builds the image and runs `cargo fetch --locked` and `cargo deny fetch db` once after it creates the container.

Provisioning and checking are separate. Building the image downloads the system packages, the toolchain, and cargo-deny. Fetching the locked crates and the advisory database into Cargo's home is the only other step that uses the network. `cargo xtask ci` then runs with the network off. The `RUST_TOOLCHAIN` argument in the Containerfile matches the channel in `rust-toolchain.toml`; when the two differ, the offline checks fail because rustup can't download the other toolchain. A Containerfile can't read its base image or build arguments from another file, so the Containerfile repeats the base image in [xtask/ci/azure-linux-image](xtask/ci/azure-linux-image), the toolchain channel, and the rustup and cargo-deny pins in the [CI workflow](.github/workflows/ci.yml). `cargo xtask dev-container-pins` fails, naming the pin, when a copy differs from its source. The workspace tests run it, so `cargo xtask ci` fails too. Change both copies in the same commit. To download crates through a mirror of crates.io, set `CARGO_REGISTRY_MIRROR` to the mirror's sparse index URL, such as `sparse+https://example.com/index/`, before opening the container, or pass it with `--build-arg` as below.

To build the image and run the checks from a terminal, run these commands from the repository root in Bash. The workspace runs from a volume that holds a clone of the repository, so build output stays out of your working tree.

```shell
podman build --tag azure-double-dev --build-arg "CARGO_REGISTRY_MIRROR=${CARGO_REGISTRY_MIRROR:-}" --file .devcontainer/Containerfile .devcontainer
podman run --rm --network none azure-double-dev sh -c 'grep -E "^(ID|VERSION_ID)=" /etc/os-release && id -un'
podman volume create azure-double-workspace
podman volume create azure-double-registry
podman volume create azure-double-advisory-dbs
podman run --rm --volume "$PWD:/source:ro" --volume azure-double-workspace:/workspaces/double azure-double-dev git -c safe.directory='*' clone --quiet /source /workspaces/double
set -- --volume azure-double-workspace:/workspaces/double --volume azure-double-registry:/home/dev/.cargo/registry --volume azure-double-advisory-dbs:/home/dev/.cargo/advisory-dbs --workdir /workspaces/double
podman run --rm "$@" azure-double-dev sh -c 'cargo fetch --locked && cargo deny fetch db'
podman run --rm --network none --env CARGO_NET_OFFLINE=true "$@" azure-double-dev cargo xtask ci
```

The second command prints `ID=azurelinux`, a `VERSION_ID` that starts with `4`, and `dev`. The last command runs every check with the network off and exits with status 0 when they pass. To remove what these commands created, run `podman volume rm azure-double-workspace azure-double-registry azure-double-advisory-dbs` and `podman image rm azure-double-dev`.

## Check each commit

The pre-commit hook in [.githooks/pre-commit](.githooks/pre-commit) runs rustfmt and Clippy at the workspace lint levels before each commit and stops the commit when either check fails. Clippy runs with the same arguments as the `clippy` step of `cargo xtask ci`. The hook checks a copy of the staged files in `target/pre-commit/staged`, so unstaged edits and untracked files don't change the result. It builds in that clone's `target/pre-commit` and ignores `CARGO_TARGET_DIR`, because a build directory shared with another clone can hold a newer result for the same path and hide a finding. It uses the toolchain pinned in [rust-toolchain.toml](rust-toolchain.toml).

Git doesn't run hooks from a fresh clone. To turn on the hook for one clone, run this command from the repository root:

```shell
git config core.hooksPath .githooks
```

The setting applies only to that clone. To turn the hook off, run `git config --unset core.hooksPath`. The hook's tests in [xtask/tests/commit_hook.rs](xtask/tests/commit_hook.rs) commit in small scratch repositories inside the test run's temporary directory and never change your Git configuration. Each repository holds one crate under this workspace's lint levels and lint configuration, so the hook applies the workspace's rules without building the workspace.

## Continuous integration

The CI workflow runs on every pull request, whatever its base branch, and on every push to `main`. Its job checks out the commit under test on an Ubuntu runner and uses Podman to run an [Azure Linux](https://learn.microsoft.com/en-us/azure/azure-linux/) 4 container image pinned by digest, in two stages.

First, a networked container prepares everything the suite needs. As root, it installs the C compiler and linker, Git, `script`, and the `dev` account, and receives a copy of the checkout. As `dev`, it verifies the SHA-256 checksum of `rustup-init`, installs the toolchain pinned in [rust-toolchain.toml](rust-toolchain.toml) and cargo-deny, and downloads the advisory database and every crate in `Cargo.lock`. Cargo downloads crates from crates.io. The job saves the container as a local image and removes it. The workflow caches nothing between runs.

Then a new container from that image runs with `--network none`, so its only network interface is loopback. An isolation check opens a TCP connection to `192.0.2.1`, an address reserved for documentation. It passes only when the connection fails with `Network is unreachable`, and it prints that error. The container then runs `cargo xtask ci` as `dev` with `CARGO_NET_OFFLINE=true`. The job fails when the isolation check or any step of `cargo xtask ci` fails, and its log shows both results.

The `runtime` job runs the engine-isolation checks on the Ubuntu host with Podman, including concurrent workspace checks, then runs the workspace suite in an offline Azure Linux container. The [concurrent engine-host check](docs/hermetic-runs.md#concurrent-engine-host-check) describes its requirements and evidence.

The workflow can only read the repository contents. Each action it uses is pinned to a full commit SHA, with its version tag in a comment. Adding a check changes only `xtask`.

[Dependabot](https://docs.github.com/en/code-security/reference/supply-chain-security/dependabot-options-reference) checks weekly for new versions of the workflow's actions and of the crates the workspace depends on, as set in [.github/dependabot.yml](.github/dependabot.yml). It proposes a version update only after that version has been public for 7 days, which gives others time to find and report a compromised release. Security updates don't wait. Action updates arrive together in one pull request, and each crate update arrives in its own. Action updates keep each action pinned to a full commit SHA with the version tag in a comment, as GitHub's [supported ecosystems page](https://docs.github.com/en/code-security/reference/supply-chain-security/supported-ecosystems-and-repositories#github-actions) describes.

## Releases

Maintainers use the [release workflow](docs/releases.md) to validate the source, update the version and changelog, and create a Git tag and GitHub Release.

## Submitting a pull request

1. Fork the repository and create a branch for your change.
2. Keep the change focused and update related documentation.
3. Check spelling, Markdown rendering, and any links you add or change. Preview issue forms on GitHub when changing them.
4. Open an independent pull request against `Azure/double`'s `main` branch. In a [factory stack](docs/design/factory.md#delivering-services-in-a-pull-request-stack), target the preceding branch so reviewers see only your change. If you work from a fork, target `main`; maintainers retarget stacked pull requests. When the pull request below yours merges, retarget yours to `main` and rebase. Describe the motivation, summarize the changes, link related issues, and explain how you validated the change.
5. Add an entry for your change under `## [Unreleased]` in [CHANGELOG.md](CHANGELOG.md), in the format its introduction describes. The [contribution review](.github/skills/contribution-review/SKILL.md#review-the-contribution) describes how reviewers check it. You know the pull request number only after you open the pull request, so add the changelog entry in a second push.

The review rules for `main` live in [.github/rulesets/protect-main.json](.github/rulesets/protect-main.json). Maintainers apply them by importing that file as a branch ruleset, as GitHub's [Importing a ruleset](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/managing-rulesets-for-a-repository#importing-a-ruleset) describes.

No dependencies need to be installed for documentation-only contributions. Follow the repository's `.editorconfig` settings and keep Markdown prose paragraphs on one line.

## Review your change with the contribution review agent

The `contribution-review` custom agent reviews a pull request, a local change, a feature request, or selected Rust files against the repository's rules. It returns a report to you and doesn't post comments or change files. The [contribution review skill](.github/skills/contribution-review/SKILL.md) lists what it checks and the report format.

To review a local change with [GitHub Copilot CLI](https://docs.github.com/en/copilot/concepts/copilot-surfaces/copilot-cli):

1. In your worktree, run `copilot --agent contribution-review`. In a session that's already running, enter `/agent contribution-review` instead. Copilot CLI starts with the contribution review agent selected.
2. Ask for the review and name the base, for example "Review my local change against main." For a stacked branch, name the preceding branch. The agent replies with a report headed `Contribution review: <result>`, where the result is `changes needed`, `ready for maintainer review`, or `no problems found`.
3. Fix each row under **What to fix**, then ask for the review again. The report says `no problems found`, or `ready for maintainer review` when a maintainer still needs to look at the change.

## Contributor License Agreement

All contributions must be made subject to Microsoft's [Contributor License Agreement (CLA)](https://cla.opensource.microsoft.com/), declaring that you have the right to, and actually do, grant us the rights to use your contribution.

When you submit a pull request, the CLA bot determines whether you need to sign the CLA and decorates the pull request appropriately. Follow any instructions provided by the bot before your contribution can be accepted. You generally only need to sign once across repositories using Microsoft's CLA.

## Code of conduct

This project has adopted the [Microsoft Open Source Code of Conduct](CODE_OF_CONDUCT.md). For more information, see the [Code of Conduct FAQ](https://opensource.microsoft.com/codeofconduct/faq/) or contact [opencode@microsoft.com](mailto:opencode@microsoft.com) with questions or comments.
