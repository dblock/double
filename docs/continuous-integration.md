# Continuous integration

GitHub triggers the [CI workflow](../.github/workflows/ci.yml) for pull requests against any branch and for pushes to `main`. It holds no jobs of its own. It calls one [reusable workflow](https://docs.github.com/en/actions/how-tos/reuse-automations/reuse-workflows) for each group of jobs, so one CI run succeeds only when every job passes. The [release workflow](releases.md) relies on that.

| File | Jobs |
|---|---|
| [ci-xtask.yml](../.github/workflows/ci-xtask.yml) | `cargo xtask ci`, `cargo xtask ci --groups factory`, `cargo xtask lint` and `cargo xtask verus` |
| [ci-release-artifacts.yml](../.github/workflows/ci-release-artifacts.yml) | The release artifacts, for x86-64 and arm64 |
| [ci-runtime.yml](../.github/workflows/ci-runtime.yml) | The checks on the engine host |
| [ci-acceptance.yml](../.github/workflows/ci-acceptance.yml) | The acceptance suites |
| [ci-portal.yml](../.github/workflows/ci-portal.yml) | The built portal pages |
| [ci-trust-store.yml](../.github/workflows/ci-trust-store.yml) | The trust store tests |
| [ci-github-action.yml](../.github/workflows/ci-github-action.yml) | The repository's GitHub Action, on x86-64 and arm64 |

To add a job, add it to one of these files, or add a new `ci-*.yml` file and call it from `ci.yml`.

The matrix in `ci-xtask.yml` includes four parallel tasks, each in its own job. [cargo xtask ci](xtask.md#cargo-xtask-ci) runs the standard suite's `tests` and `portal` groups, with `--groups tests,portal`: the build, the tests outside the factory, the portal assets and the notices. A second job runs the `factory` group, the tests of the packages whose names start with `factory-`, so they run at the same time as the other tests. [cargo xtask lint](xtask.md#cargo-xtask-lint) runs the other steps, which report formatting, Clippy, rustdoc, content, coverage and dependency-policy failures without waiting for the tests, so no two jobs run the same step. [cargo xtask verus](#verus-proofs) checks the state store's write decision and the Microsoft Graph page range.

The trigger does not guarantee that every job starts. Runs for the same pull request share a [concurrency group](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/control-workflow-concurrency), so a new revision cancels the previous run. Each push to `main` has a group of its own, so its run, including its proof job, neither waits for another push's run nor is canceled by one. The [release workflow](releases.md#validation-and-publication) requires a successful CI run of the exact commit it releases.

The `GitHub Action` job runs the [repository's action](github-actions.md) on x86-64 and arm64 Ubuntu runners, directly on the runner and with a network. It pulls the release image that the action runs by default, so it tests the action with that release, not the commit's build. It checks that the services answer over HTTPS, that the Azure CLI signs in, that the action creates no container when the job sets its own certificate variables, and that the `image` input works. It also checks that a start fails and cleans up when the image exits or never becomes ready, or when a port is in use, and that it leaves another container with the same name alone.

Each of the other jobs checks out the commit under test on an Ubuntu runner and uses Podman to run an [Azure Linux](https://learn.microsoft.com/en-us/azure/azure-linux/) 4 container image pinned by digest, in two stages.

First, a networked container prepares everything the task needs. As root, it installs the C compiler and linker, Git, `script`, and the `dev` account, and receives a copy of the checkout. As `dev`, it verifies the SHA-256 checksum of `rustup-init`, installs the toolchain pinned in [rust-toolchain.toml](../rust-toolchain.toml) and cargo-deny, and downloads the advisory database and every crate in `Cargo.lock`. Cargo downloads crates from crates.io. Of these jobs, only `cargo xtask ci` needs Node.js and the portal's locked packages. A Podman volume holds the `dev` home directory, including the toolchain, crates and checkout. The job saves the system packages and account in a local image and removes the preparation container. The container, volume and image have names unique to the run, attempt and task. A final step removes them even if the job fails. The workflow caches nothing between runs.

Then a new container from that image, with the same volume, runs with `--network none`, so its only network interface is loopback. An isolation check opens a TCP connection to `192.0.2.1`, an address reserved for documentation. It passes only when the connection fails with `Network is unreachable`, and it prints that error. The container then runs the job's task as `dev` with `CARGO_NET_OFFLINE=true`. The job fails when the isolation check or any step of its task fails, and its log shows both results.

The `runtime` job runs the engine-isolation checks on the Ubuntu host with Podman, including concurrent workspace checks, then runs the workspace suite in an offline Azure Linux container. The failed check, failed cleanup, and concurrent worktrees jobs run only some steps, as the [isolated workspace checks](hermetic-runs.md#isolated-workspace-checks) describe. The acceptance run job runs the whole suite through the isolated run on a push to `main`. On a pull request it runs only `fmt`, because the jobs of `ci-xtask.yml` together already run the whole suite offline, and it still provisions the image, starts the offline container, saves the run's manifest and removes every resource. A change that breaks only the isolated run's heavier steps, such as a tool its offline provisioning leaves out, first fails on the push to `main`. The input cache job installs system and npm packages from an [input cache](hermetic-runs.md#input-cache) with no network. The acceptance build image job fills an input cache with the locked crates and the system packages, builds the dev container image from [.devcontainer/Containerfile](../.devcontainer/Containerfile), as the portal job does, and runs the [acceptance check](../factory/checks/acceptance/README.md#build-image) with `--build-image` on a real worktree, so both of the check's cargo commands run in the build image it provisions from that image and the cache; it then checks that the run leaves no labelled container, image, or volume. Last, it runs [cargo xtask factory-windows](xtask.md#cargo-xtask-factory-windows) in that image with the checkout mounted read-only. The task also fails when a program imports a DLL outside its list of Windows DLLs. A change that stops the image from building the factory programs for Windows, or that makes a program need a DLL Windows doesn't provide, fails the job. The [concurrent engine-host check](hermetic-runs.md#concurrent-engine-host-check) describes its requirements and evidence.

The two release artifacts jobs, for x86-64 and arm64, build the Linux release files and run [artifact-check](xtask.md#cargo-xtask-artifact-check) on them. On a pull request, [xtask/ci/artifact-scope.sh](../xtask/ci/artifact-scope.sh) lists the files that the merge commit changes against its base. When every one is under `docs/` or is a Markdown file, the jobs skip their preparation and test steps, and still pass so that their checks report. Any other change, and every push to `main`, builds and checks the artifacts.

The trust store job runs the [`trust_store` tests](local-checks.md#certificate-command-tests), which change the system trust store, so they run only as root in a disposable container, and `cargo xtask ci` only compiles them. The job builds the dev container image from [.devcontainer/Containerfile](../.devcontainer/Containerfile), as the portal job does, and fetches every crate in `Cargo.lock` in a networked container from that image. A new container from the image then runs with `--network none`, passes the same isolation check, and runs `cargo test --locked -p azure-double --features trust-store --test trust_store -- --test-threads=1` as root with the `dev` account's toolchain and crates. The checkout is mounted read-only, so the build stays in the container and is removed with it. A final step removes the job's image and crate volume.

The workflow can only read the repository contents. Each action it uses is pinned to a full commit SHA, with its version tag in a comment.

[Dependabot](https://docs.github.com/en/code-security/reference/supply-chain-security/dependabot-options-reference) checks weekly for new versions of the workflow's actions and of the crates the workspace depends on, as set in [.github/dependabot.yml](../.github/dependabot.yml). It proposes a version update only after that version has been public for 7 days, which gives others time to find and report a compromised release. Security updates don't wait. Action updates arrive together in one pull request, and each crate update arrives in its own. Action updates keep each action pinned to a full commit SHA with the version tag in a comment, as GitHub's [supported ecosystems page](https://docs.github.com/en/code-security/reference/supply-chain-security/supported-ecosystems-and-repositories#github-actions) describes.

The acceptance suite jobs run [cargo xtask acceptance-suite](xtask.md#cargo-xtask-acceptance-suite) for the `arm`, `event-hubs`, `event-hubs/python`, `graph`, `graph/python`, `key-vault`, `service-bus`, `service-bus/python`, `storage`, `storage/blob`, and `storage/javascript` suites under [tests/acceptance](../tests/acceptance), on the Ubuntu host with Podman. Each builds the executable and the suite's images from the checkout and runs the suite and its control run.

## Verus proofs

Only the `cargo xtask verus` job prepares Verus. With `CI_TASK=verus`, the `system` step of [prepare.sh](../xtask/ci/prepare.sh) installs `unzip`. The `tools` step checks the x86-64 archive against the [pinned checksum](../xtask/ci/verus.toml) before extraction. It then lists the proof manifests with [`cargo xtask verus --list-manifests`](xtask.md#cargo-xtask-verus), which reads the pins with the check's own parser, and fetches the locked crates of each one, such as the [state store proof's](../crates/azure-double-state/verus/Cargo.lock). So every proof that the check verifies gets its crates, however valid TOML writes its entry. The parser rejects a manifest path with a line break, which would read as two paths here, and the step stops when the listing fails or lists no proof.

The offline job sets `VERUS_Z3_PATH` to the bundled solver and runs [cargo xtask verus](xtask.md#cargo-xtask-verus). Look for each function listed in the [tool pins](../xtask/ci/verus.toml), such as `azure_double_state::Precondition::check` or `azure_double::graph::range::page`, under its root in the JSON report. A missing or failed proof of any listed function fails the job, even if the generated methods and the other functions pass. After a successful proof, the job runs [the fault cases](../xtask/tests/verus.rs) in a disposable checkout. The job fails if the checker accepts a fault. The standard suite runs [the input checks](../xtask/tests/verus_inputs.rs) without Verus.

[Reproduce the proofs and test the checker locally](local-checks.md#verify-the-verus-proofs). The [precondition proof boundary](design/state-store.md#precondition-proof) explains why the store tests and released-client checks still matter.

### Graph page range proof

The same job fetches the [Graph proof's lockfile](../crates/azure-double/verus/Cargo.lock) and verifies `azure_double::graph::range::page` under the `azure-double-graph-proof` root, after the state store root has compiled `vstd`. Its fault case, a page that offers a continuation after an exact final page, runs with the other fault cases. The [Graph routes page](services/graph/routes.md#routes-and-queries) describes the proof boundary, and the [local check](local-checks.md#graph-page-range-proof) gives its cost and when to repeat it.

## Samples

The [Samples workflow](../.github/workflows/samples.yml) checks the samples under `samples/`. It runs on a pull request or a push to `main` that touches a sample or something every sample builds on: the Rust crates, the pinned base image and toolchain, the `.cargo` settings, the factory, the portal's built pages, `xtask`, or the workflow itself. It also runs on demand from the Actions tab. A change that touches none of those runs no sample job.

Each sample is one entry in the workflow's matrix, and one job runs [`cargo xtask sample <name> infra`](xtask.md#cargo-xtask-sample) and [`cargo xtask sample <name> test`](xtask.md#cargo-xtask-sample) for it. The job installs a pinned Bicep CLI for `infra`, and checks the download against its SHA-256 checksum. To add a sample, add it to the table in [xtask/src/sample.rs](../xtask/src/sample.rs) and one entry to the matrix. A test checks that the two lists name the same samples.

For the Contoso Expenses sample, the task builds the sample's dev container image from its Containerfile, then runs the sample's tests in that image with no network. The image has no browser, so the browser tests skip there and the HTTP tests run.

## Test coverage

The [Coverage workflow](../.github/workflows/coverage.yml) measures four test runs with `cargo llvm-cov`, combines them into one report, keeps the report as the `coverage` artifact, and sends it to [Coveralls](https://coveralls.io/github/Azure/double), which the badge in the README reads. It measures the crates under `crates/`, and leaves out the factory, the samples, and `xtask`. A failing test fails the job, and so does a report that Coveralls rejects or doesn't receive, but the coverage number doesn't. The job runs on the runner rather than in the offline container that `cargo xtask ci` uses, because it installs its tools and sends the report over the network. The job summary gives the line coverage without Coveralls. The badge shows the last report from `main` that Coveralls accepted.

The first run is the crates' default tests, which `cargo xtask ci` also runs.

The second run is the tests that set up a client to use Azure Double: the [certificate command tests](local-checks.md#certificate-command-tests) for curl, .NET, and a browser profile, and the [cloud registration tests](../crates/azure-double/tests/cloud_register.rs) for the Azure CLI and Azure PowerShell. They build only with the `engine` feature, and they run only on Linux. They use the newest [.NET](https://learn.microsoft.com/en-us/dotnet/) SDK on the runner image, and its [PowerShell](https://learn.microsoft.com/en-us/powershell/) with the `Az.Accounts` module, besides the Azure CLI, Node.js, and curl.

The third run is the tests that send requests from released clients: the [Azure DevOps Node client scenarios](services/azure-devops/evidence.md#run-the-client-tests), the [Git scenarios](../tests/acceptance/azure-devops/README.md), and the [Azure CLI tests](../crates/azure-double/tests/client.rs). They also build only with the `engine` feature, because they need the [Azure CLI](https://learn.microsoft.com/en-us/cli/azure/what-is-azure-cli), [Node.js](https://nodejs.org/), [Microsoft Edge](https://learn.microsoft.com/en-us/microsoft-edge/), [Git](https://git-scm.com/), and [curl](https://curl.se/). The job uses the versions that the runner image has, and installs the scenarios' locked npm packages, without running their install scripts, through the `devops-client` step of [xtask/ci/prepare.sh](../xtask/ci/prepare.sh). The ignored Azure Pipelines agent tests don't run in this job.

The fourth run is the [`trust_store` tests](local-checks.md#certificate-command-tests), which the trust store job of the CI workflow also runs. The runner builds them with coverage, and Cargo starts the test program through Podman, as root in a new container from the pinned Azure Linux image, with `--network none`. The checkout is mounted read-only, and `target` is mounted writable so that the coverage counters stay after the container is removed. The fourth run happens at the same time as the second and third, and the job fails when any of them does. The three runs enable both features, `engine` and `trust-store`, so that they share one `azure-double` program: a build with other features would replace the program while the other run's tests start it. The third run stays after the second for the same reason. Its Git scenarios start Cargo from a test, with the package variables that Cargo sets for the test, and the build script of the `ring` crate depends on those variables. The next build after that compiles `ring` and `azure-double` again, so no build may follow while the `trust_store` tests run.

A process writes its coverage counters when it exits, and a killed process writes none. `cargo llvm-cov` sets `LLVM_PROFILE_FILE`, and when it's set, the [test helper](../crates/azure-double/tests/support/child.rs) that starts Azure Double sends SIGTERM and waits up to 10 seconds for the server to exit before it kills it. Windows has no SIGTERM, so the helper always kills there, and a report measured on Windows misses what those servers ran. Start a server through the helper so that its counters are kept.

The workflow sends Coveralls this data:

- The name of each measured file, its line hit counts, and an MD5 digest, but not its source.
- The hash, subject, author, and committer of the checked-out commit, with their email addresses. On a pull request, that commit is the merge commit that GitHub creates.
- The repository and branch names, the pull request number, the commit that started the run, the run, attempt, and job identifiers, a link to the run, and the time.
- The job's read-only token.

The workflow downloads the [Coveralls reporter](https://github.com/coverallsapp/coverage-reporter) and the released `cargo llvm-cov` program at pinned versions, and checks the SHA-256 of each before it runs. The program that reads the token, and the one that measures the coverage, change only when a commit changes the version and checksum in the workflow.

To measure it on your machine, install [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov), the Azure CLI, Node.js, Microsoft Edge, Git, and curl. On Linux, the second run also needs the .NET 10 SDK or later, and PowerShell with the `Az.Accounts` module. To use another Chromium browser instead of Edge, set `PORTAL_BROWSER` to its executable. Then run these commands from the repository root:

```bash
bash xtask/ci/prepare.sh devops-client
cargo llvm-cov clean --workspace
cargo llvm-cov --package 'azure-double*' --locked --no-report
cargo llvm-cov --package azure-double --locked --features engine --no-report --test certificate_env_curl --test certificate_env_dotnet --test certificate_browser_profile --test cloud_register
cargo llvm-cov --package azure-double --locked --features engine --no-report --test main --test devops_node --test devops_git -- client::engine:: released_node_client_scenarios released_git_scenarios
cargo llvm-cov report --package 'azure-double*' --open
```

The `clean` command removes the counters of earlier runs, which the report would include. To measure only the default tests, skip the first command and the second and third test runs.

The fourth run needs an x86-64 Linux host with Podman. Run these commands before the `report` command:

```bash
image=$(cat xtask/ci/azure-linux-image)
podman pull "$image"
CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER="podman run --rm --network none --volume $PWD:$PWD:ro --volume $PWD/target:$PWD/target --workdir $PWD --env LLVM_PROFILE_FILE $image" \
  cargo llvm-cov --package azure-double --locked --features trust-store --no-report --test trust_store -- --test-threads=1
```

After a source change, run the `clean` command and then every run you want in the report. Process IDs start again in each container, so a new counter file can have the name of an old one, and the new counters are then lost.

## Branch rules

[.github/rulesets/protect-main-history.json](../.github/rulesets/protect-main-history.json) holds the one ruleset for `main`. It requires linear history and blocks deleting and force pushing `main`, and has no bypass actor. No ruleset requires a pull request, a review, or a passing check, so a maintainer can push to `main` with none of them. The [release workflow](releases.md) pushes only a tag, on a commit that `main` already has, so a ruleset that requires a pull request for `main` wouldn't block a release. Write access belongs to maintainers, so an outside contributor can't push to `main` or run a workflow with a token that writes contents. A workflow that a maintainer pushes on a branch runs with that trust: if a job grants `contents: write`, it can push to `main` too. Only the release job gets it. The `build` job of [next-pre-release.yml](../.github/workflows/next-pre-release.yml) also grants it, because it calls the release workflow and a called job can't get more than its caller grants. A change that gives it to another job is a change to this security boundary. Contributors propose changes in pull requests, and [CONTRIBUTING](../CONTRIBUTING.md#how-a-pull-request-merges) says when one merges, but the rules don't enforce it.

[Importing a ruleset](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/managing-rulesets-for-a-repository#importing-a-ruleset) adds a second one and GitHub [applies both](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/about-rulesets#about-rule-layering), so a repository admin replaces an existing ruleset with the file instead. `gh api repos/Azure/double/rulesets` lists the rulesets and their IDs. From a checkout of `main`, with the ID of the history ruleset in place of `<id>`, this command replaces its name, conditions, bypass list, enforcement, and every rule with the file's:

```sh
gh api --method PUT repos/Azure/double/rulesets/<id> --input .github/rulesets/protect-main-history.json
```

A repository without that ruleset creates it with `gh api --method POST repos/Azure/double/rulesets --input .github/rulesets/protect-main-history.json`. The file itself doesn't change the rules in effect until an admin runs one of these commands. A stacked pull request targets another branch, so these rules apply to it only after it's retargeted to `main`. `gh api repos/Azure/double/rules/branches/main` shows the rules in effect.
