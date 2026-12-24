# Continuous integration

GitHub triggers the [CI workflow](../.github/workflows/ci.yml) for pull requests against any branch and for pushes to `main`. It holds no jobs of its own. It calls one [reusable workflow](https://docs.github.com/en/actions/how-tos/reuse-automations/reuse-workflows) for each group of jobs, so one CI run succeeds only when every job passes. The [release workflow](releases.md) relies on that.

| File | Jobs |
|---|---|
| [ci-xtask.yml](../.github/workflows/ci-xtask.yml) | `cargo xtask ci`, `cargo xtask lint` and `cargo xtask verus` |
| [ci-release-artifacts.yml](../.github/workflows/ci-release-artifacts.yml) | The release artifacts, for x86-64 and arm64 |
| [ci-runtime.yml](../.github/workflows/ci-runtime.yml) | The checks on the engine host |
| [ci-portal.yml](../.github/workflows/ci-portal.yml) | The built portal pages |
| [ci-trust-store.yml](../.github/workflows/ci-trust-store.yml) | The trust store tests |
| [ci-github-action.yml](../.github/workflows/ci-github-action.yml) | The repository's GitHub Action, on x86-64 and arm64 |

To add a job, add it to one of these files, or add a new `ci-*.yml` file and call it from `ci.yml`.

The matrix in `ci-xtask.yml` includes three parallel tasks, each in its own job. [cargo xtask ci](xtask.md#cargo-xtask-ci) runs the standard suite's `tests` and `portal` groups, with `--groups tests,portal`: the build, the tests, the portal assets and the notices. [cargo xtask lint](xtask.md#cargo-xtask-lint) runs the other steps, which report formatting, Clippy, rustdoc, content, coverage and dependency-policy failures without waiting for the tests, so the two jobs don't run the same step. [cargo xtask verus](#state-store-proof) checks the state store's write decision.

The trigger does not guarantee that every job starts. Runs for the same pull request share a [concurrency group](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/control-workflow-concurrency), so a new revision cancels the previous run. Pushes to `main` share a separate group. A new push can replace a waiting run, including its proof job, without canceling the active run.

The `GitHub Action` job runs the [repository's action](github-actions.md) on x86-64 and arm64 Ubuntu runners, directly on the runner and with a network. It pulls the release image that the action names, so it tests the action with that release, not the commit's build. It checks that the services answer over HTTPS, that the Azure CLI signs in, that the job's own certificates stay trusted, that the `image` input works, and that an image that exits fails the step.

Each of the other jobs checks out the commit under test on an Ubuntu runner and uses Podman to run an [Azure Linux](https://learn.microsoft.com/en-us/azure/azure-linux/) 4 container image pinned by digest, in two stages.

First, a networked container prepares everything the task needs. As root, it installs the C compiler and linker, Git, `script`, and the `dev` account, and receives a copy of the checkout. As `dev`, it verifies the SHA-256 checksum of `rustup-init`, installs the toolchain pinned in [rust-toolchain.toml](../rust-toolchain.toml) and cargo-deny, and downloads the advisory database and every crate in `Cargo.lock`. Cargo downloads crates from crates.io. Of these jobs, only `cargo xtask ci` needs Node.js and the portal's locked packages. A Podman volume holds the `dev` home directory, including the toolchain, crates and checkout. The job saves the system packages and account in a local image and removes the preparation container. The container, volume and image have names unique to the run, attempt and task. A final step removes them even if the job fails. The workflow caches nothing between runs.

Then a new container from that image, with the same volume, runs with `--network none`, so its only network interface is loopback. An isolation check opens a TCP connection to `192.0.2.1`, an address reserved for documentation. It passes only when the connection fails with `Network is unreachable`, and it prints that error. The container then runs the job's task as `dev` with `CARGO_NET_OFFLINE=true`. The job fails when the isolation check or any step of its task fails, and its log shows both results.

The `runtime` job runs the engine-isolation checks on the Ubuntu host with Podman, including concurrent workspace checks, then runs the workspace suite in an offline Azure Linux container. The failed check, failed cleanup, and concurrent worktrees jobs run only some steps, as the [isolated workspace checks](hermetic-runs.md#isolated-workspace-checks) describe. The acceptance run job runs the whole suite through the isolated run on a push to `main`. On a pull request it runs only `fmt`, because the `cargo xtask ci` and `cargo xtask lint` jobs together already run the whole suite offline, and it still provisions the image, starts the offline container, saves the run's manifest and removes every resource. A change that breaks only the isolated run's heavier steps, such as a tool its offline provisioning leaves out, first fails on the push to `main`. The input cache job installs system and npm packages from an [input cache](hermetic-runs.md#input-cache) with no network. The acceptance build image job fills an input cache with the locked crates and the system packages, builds the dev container image from [.devcontainer/Containerfile](../.devcontainer/Containerfile), as the portal job does, and runs the [acceptance check](../factory/checks/acceptance/README.md#build-image) with `--build-image` on a real worktree, so both of the check's cargo commands run in the build image it provisions from that image and the cache; it then checks that the run leaves no labelled container, image, or volume. Last, it runs [cargo xtask factory-windows](xtask.md#cargo-xtask-factory-windows) in that image with the checkout mounted read-only. The task also fails when a program imports a DLL outside its list of Windows DLLs. A change that stops the image from building the factory programs for Windows, or that makes a program need a DLL Windows doesn't provide, fails the job. The [concurrent engine-host check](hermetic-runs.md#concurrent-engine-host-check) describes its requirements and evidence.

The two release artifacts jobs, for x86-64 and arm64, build the Linux release files and run [artifact-check](xtask.md#cargo-xtask-artifact-check) on them. On a pull request, [xtask/ci/artifact-scope.sh](../xtask/ci/artifact-scope.sh) lists the files that the merge commit changes against its base. When every one is under `docs/` or is a Markdown file, the jobs skip their preparation and test steps, and still pass so that their checks report. Any other change, and every push to `main`, builds and checks the artifacts.

The trust store job runs the [`trust_store` tests](local-checks.md#certificate-command-tests), which change the system trust store, so they run only as root in a disposable container, and `cargo xtask ci` only compiles them. The job builds the dev container image from [.devcontainer/Containerfile](../.devcontainer/Containerfile), as the portal job does, and fetches every crate in `Cargo.lock` in a networked container from that image. A new container from the image then runs with `--network none`, passes the same isolation check, and runs `cargo test --locked -p azure-double --features trust-store --test trust_store -- --test-threads=1` as root with the `dev` account's toolchain and crates. The checkout is mounted read-only, so the build stays in the container and is removed with it. A final step removes the job's image and crate volume.

The workflow can only read the repository contents. Each action it uses is pinned to a full commit SHA, with its version tag in a comment.

[Dependabot](https://docs.github.com/en/code-security/reference/supply-chain-security/dependabot-options-reference) checks weekly for new versions of the workflow's actions and of the crates the workspace depends on, as set in [.github/dependabot.yml](../.github/dependabot.yml). It proposes a version update only after that version has been public for 7 days, which gives others time to find and report a compromised release. Security updates don't wait. Action updates arrive together in one pull request, and each crate update arrives in its own. Action updates keep each action pinned to a full commit SHA with the version tag in a comment, as GitHub's [supported ecosystems page](https://docs.github.com/en/code-security/reference/supply-chain-security/supported-ecosystems-and-repositories#github-actions) describes.

## State store proof

Only the `cargo xtask verus` job prepares Verus. With `CI_TASK=verus`, the `system` step of [prepare.sh](../xtask/ci/prepare.sh) installs `unzip`. The `tools` step checks the x86-64 archive against the [pinned checksum](../xtask/ci/verus.toml) before extraction and fetches the [proof workspace's locked crates](../crates/azure-double-state/verus/Cargo.lock).

The offline job sets `VERUS_Z3_PATH` to the bundled solver and runs [cargo xtask verus](xtask.md#cargo-xtask-verus). Look for `azure_double_state::Precondition::check` in the JSON report. A missing or failed proof fails the job, even if the generated methods pass. After a successful proof, the job runs [the fault cases](../xtask/tests/verus.rs) in a disposable checkout. The job fails if the checker accepts a fault. The standard suite runs [the input checks](../xtask/tests/verus_inputs.rs) without Verus.

[Reproduce the proof and test the checker locally](local-checks.md#verify-the-state-store-precondition). The [proof boundary](design/state-store.md#precondition-proof) explains why the store tests and released-client checks still matter.

## Samples

The [Samples workflow](../.github/workflows/samples.yml) checks the samples under `samples/`. It runs on a pull request or a push to `main` that touches a sample or something every sample builds on: the Rust crates, the pinned base image and toolchain, the `.cargo` settings, the factory, the portal's built pages, `xtask`, or the workflow itself. It also runs on demand from the Actions tab. A change that touches none of those runs no sample job.

Each sample is one entry in the workflow's matrix, and one job runs [`cargo xtask sample <name> infra`](xtask.md#cargo-xtask-sample) and [`cargo xtask sample <name> test`](xtask.md#cargo-xtask-sample) for it. The job installs a pinned Bicep CLI for `infra`, and checks the download against its SHA-256 checksum. To add a sample, add it to the table in [xtask/src/sample.rs](../xtask/src/sample.rs) and one entry to the matrix. A test checks that the two lists name the same samples.

For the Contoso Expenses sample, the task builds the sample's dev container image from its Containerfile, then runs the sample's tests in that image with no network. The image has no browser, so the browser tests skip there and the HTTP tests run.

## Test coverage

The [Coverage workflow](../.github/workflows/coverage.yml) runs `cargo llvm-cov --package 'azure-double*' --locked`, keeps the report as the `coverage` artifact, and sends it to [Coveralls](https://coveralls.io/github/Azure/double), which the badge in the README reads. It measures the crates under `crates/`, and leaves out the factory, the samples, and `xtask`. A failing test fails the job, and so does a report that Coveralls rejects or doesn't receive, but the coverage number doesn't. The job runs on the runner rather than in the offline container that `cargo xtask ci` uses, because it installs its tools and sends the report over the network. The job summary gives the line coverage without Coveralls. The badge shows the last report from `main` that Coveralls accepted.

The workflow sends Coveralls this data:

- The name of each measured file, its line hit counts, and an MD5 digest, but not its source.
- The hash, subject, author, and committer of the checked-out commit, with their email addresses. On a pull request, that commit is the merge commit that GitHub creates.
- The repository and branch names, the pull request number, the commit that started the run, the run, attempt, and job identifiers, a link to the run, and the time.
- The job's read-only token.

The workflow downloads the [Coveralls reporter](https://github.com/coverallsapp/coverage-reporter) at a pinned version and checks its SHA-256 before it runs, so the program that reads the token changes only when a commit changes the version and checksum in the workflow.

To measure it on your machine, install [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov) and run the same command, with `--open` to read the report in a browser.

## Branch rules

[.github/rulesets/protect-main-history.json](../.github/rulesets/protect-main-history.json) holds the one ruleset for `main`. It requires linear history and blocks deleting and force pushing `main`, and has no bypass actor. No ruleset requires a pull request, a review, or a passing check, so a maintainer can push to `main` with none of them, and the [release workflow](releases.md) pushes its release commit and its next-development commit straight to it. Write access belongs to maintainers, so an outside contributor can't push to `main` or run a workflow with a token that writes contents. A workflow that a maintainer pushes on a branch runs with that trust: if a job grants `contents: write`, it can push to `main` too. Only the release job grants it, and a change that adds it to another job is a change to this security boundary. GitHub rejects the GitHub Actions app as a bypass actor on a repository ruleset (`Actor GitHub Actions integration must be part of the ruleset source or owner organization`), so a repository ruleset that requires a pull request would block that push. An organization ruleset may accept the app, and nobody tried one. A bypass actor that is an organization-owned GitHub App that only the release job uses would limit direct pushes to the release, and so would a release that opens a pull request. Maintainers decided that creating and managing such an app costs more than this risk is worth. Contributors propose changes in pull requests, and [CONTRIBUTING](../CONTRIBUTING.md#how-a-pull-request-merges) says when one merges, but the rules don't enforce it.

[Importing a ruleset](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/managing-rulesets-for-a-repository#importing-a-ruleset) adds a second one and GitHub [applies both](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/about-rulesets#about-rule-layering), so a repository admin replaces an existing ruleset with the file instead. `gh api repos/Azure/double/rulesets` lists the rulesets and their IDs. From a checkout of `main`, with the ID of the history ruleset in place of `<id>`, this command replaces its name, conditions, bypass list, enforcement, and every rule with the file's:

```sh
gh api --method PUT repos/Azure/double/rulesets/<id> --input .github/rulesets/protect-main-history.json
```

A repository without that ruleset creates it with `gh api --method POST repos/Azure/double/rulesets --input .github/rulesets/protect-main-history.json`. The file itself doesn't change the rules in effect until an admin runs one of these commands. A stacked pull request targets another branch, so these rules apply to it only after it's retargeted to `main`. `gh api repos/Azure/double/rules/branches/main` shows the rules in effect.
