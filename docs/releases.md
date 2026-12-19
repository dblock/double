# Releases

Maintainers release Azure Double through the [Release workflow](../.github/workflows/release.yml). The workflow builds and checks the release files. It uses [rust-crate-release](https://github.com/dblock/rust-crate-release) to validate the source, prepare the version and generated notes, push the release source and tag, create a GitHub Release with the checked files attached, and prepare the next development version.

This is a **GitHub-only release**. It does not publish to crates.io, and the workspace's `publish = false` policy stays in place. GitHub provides source archives for the release tag. The release attaches the files that [cargo xtask package](xtask.md#cargo-xtask-package) builds, as [Release files](#release-files) describes: the Linux x86-64 and arm64 installers and archives, whose executables are static as the [CLI guide](install-cli.md) describes, the macOS arm64 archive, `SHA256SUMS`, and the release tool's list of the files.

## Set up release access

The workflow starts only by manual dispatch. Dispatch it from the repository's default branch. Only `Azure/double` can publish a release. A fork can run a dry run on its own default branch, to rehearse a change to the workflow before it merges. Anyone with write access to the repository can dispatch it. Merge the release workflow and configuration onto that branch before using the Actions page or `gh workflow run`. Neither a pull request nor a tag push starts a release.

The pinned reusable workflow runs its job in a GitHub environment called `release`. Azure Double doesn't require that environment to be protected. GitHub [creates a missing environment](https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments) with no protection when a workflow first names it, so the first dispatch, dry run or real, creates `release` and no one approves the job. The release goes to GitHub only and the job inherits no secrets, so the environment guards no registry credential, and the workflow already runs only on the default branch. Maintainers who want a second person to approve each release add required reviewers to the environment in the repository settings, which takes admin access. The approval then holds the release job, not the dispatch. `gh api repos/Azure/double/environments/release --jq .protection_rules` prints the rules in effect. Allow the pinned `dblock/rust-crate-release` reusable workflow under the repository's Actions policy.

The release job needs permission to read the run's Actions artifacts and write repository contents. Its package command reads the checked release files, and the release tool reads its retained files, with the job's token. The workflow's other jobs, which build and check the files, only read the repository. The reusable workflow also declares `id-token: write` for its crate-publishing mode. GitHub does not start a called workflow that declares a permission its caller does not grant, as its [reusable workflow reference](https://docs.github.com/en/actions/reference/workflows-and-actions/reusing-workflow-configurations) describes, so this workflow grants it. GitHub-only releases do not request a registry identity or token. The workflow pushes its release commit and its next-development commit straight to the default branch and creates the `vX.Y.Z` tag. A workflow token does not bypass branch or tag rules. The [checked-in rules for `main`](../.github/rulesets/protect-main.json) require a pull request and passing status checks for every change and name no bypass actor. **When rules like these are in effect, the release push fails.** The file shows what maintainers import, not what is in effect, so read the live rules before the first release: `gh api repos/Azure/double/rules/branches/main` lists the rules that apply to `main`, and `gh api repos/Azure/double/rulesets` lists the rulesets, including any for tags. When they block the push, maintainers decide how a release may push, for example a bypass actor for the release identity, and change the ruleset through a reviewed pull request. Do not disable branch protection to make a run pass.

No crates.io account, registry token, or trusted publisher is needed. The workflow does not accept a personal access token or inherit repository secrets.

## Prepare a release

1. Review the merged pull requests on the default branch since the previous release. The workflow uses [GitHub's automatically generated release notes](https://docs.github.com/en/repositories/releasing-projects-on-github/automatically-generated-release-notes), which list merged pull requests and contributors rather than individual commits. It supplies the highest reachable stable `vX.Y.Z` tag as the baseline, or lets GitHub choose its default baseline when no stable tag exists. Check the [service coverage](supported-functionality.md) rather than inferring supported services, API versions, or released clients from the notes.
2. Set the intended stable version in `crates/azure-double/Cargo.toml` through a reviewed pull request. Run `cargo check` to update its local package entry, then review and commit `Cargo.lock` as well. Keep the existing dependency versions unchanged.
3. Check that the commit in the workflow's `uses:` line and its `tool-ref` match. A matching pin is not evidence that the revision has been reviewed or published: a maintainer must inspect that exact upstream revision and approve its use, including a development revision. Confirm that the Actions policy allows it. Do not dispatch, even a dry run, until these checks pass. The toolchain input matches [rust-toolchain.toml](../rust-toolchain.toml); update both when the repository changes toolchain. To change the image, update [xtask/ci/azure-linux-image](../xtask/ci/azure-linux-image), which CI reads, the release workflow's `container` input, and `FROM` in [.devcontainer/Containerfile](../.devcontainer/Containerfile) in the same commit. `cargo xtask dev-container-pins` fails until all three match.
4. Merge the preparation changes, then dispatch a dry run from the default branch. A dry run is the default:

   ```shell
   gh workflow run release.yml --repo Azure/double --ref main
   ```

   A dry run isn't read-only: it runs setup, validation, and release preparation, and uploads the prepared release files as a workflow artifact named `rcr-release-<run-id>-<attempt>`. It then stops before it pushes, tags, or creates the release. A dry run uses the `release` environment too, so the environment's required reviewers, if any, approve it. Find the run ID and download the artifact, then read the generated notes in its `source-inputs.json`:

   ```shell
   gh run list --workflow release.yml --repo Azure/double --limit 1 --json databaseId,createdAt
   gh api repos/Azure/double/actions/runs/<run-id>/artifacts --jq '.artifacts[].name'
   gh run download <run-id> --repo Azure/double --name rcr-release-<run-id>-<attempt> --dir dry-run
   ```

   Check that `createdAt` matches the dispatch you just made. The second command lists the run's artifacts. Use the attempt whose result you checked in `gh run view`. The attempt is 1 unless the run was rerun, and an attempt that failed before its `release` job uploaded files has no `rcr-release` artifact. The artifact also holds the [release files](#release-files) that the real release attaches. Check that `SHA256SUMS` lists both Linux installers, the three archives, and both container images with the version you set in step 2, and that the run's `Build and check the release files` job passed:

   ```shell
   gh run view <run-id> --repo Azure/double
   cat dry-run/SHA256SUMS
   (cd dry-run && sha256sum --check --strict SHA256SUMS)
   ```

5. When the dry run passes, including its check of the release files, and its notes list the merged pull requests you reviewed in step 1, confirm that the release identity can push the default branch and create the tag under the live rules. Keep protections intact; do not dispatch the real release until this check passes. The real release generates its notes again from the default branch, so merge nothing between the dry run and the real release, or run another dry run. Then dispatch it:

   ```shell
   gh workflow run release.yml --repo Azure/double --ref main -f dry-run=false
   ```

6. If the `release` environment has required reviewers, one of them approves the job when GitHub prompts. Inspect the workflow result, the `vX.Y.Z` tag, the [GitHub Release notes](https://github.com/Azure/double/releases) and attached files, and the next-development commit. Download the published installers and archives, and check them against the release's `SHA256SUMS`:

   ```shell
   gh release download vX.Y.Z --repo Azure/double --dir published
   cd published && sha256sum --check --strict SHA256SUMS
   ```

   The release tag points at the prepared source with the release version, not the next development version. When preparation needs no tracked edit, the tool tags the captured source directly; it does not create an empty release commit.

The manifest supplies the release version; dispatching does not guess whether the release should be major, minor, or patch. A successful release prepares the next patch development version, so review that version before the next release.

The [release configuration](../rcr.toml) selects PR-based notes without creating or changing a changelog file. GitHub supplies the PR titles and contributor attribution; reviewers do not maintain a separate changelog section in PR descriptions. The tool generates notes during preparation and retains their text in `source-inputs.json`. A command deliberately supplied those original inputs reuses that text, subject to the source and recovery checks. A new Actions run or attempt prepares fresh inputs and can generate different notes. A generation failure stops before publication.

### Preserve history for the first release

The [last handwritten changelog snapshot](https://github.com/Azure/double/blob/56c0b9185c1676c4998b888d70bbc12da02cf544/CHANGELOG.md) preserves the pre-release descriptions, PR links, and contributor credit. It records Unreleased work, not a separate list of shipped behavior. Before the first real release, compare the notes in the dry run's `source-inputs.json` with this snapshot. GitHub's default first-release baseline can omit PRs delivered through stacked branches; a successful dry run does not prove that every handwritten entry appears.

Keep the snapshot as a companion to the first release, including entries and credit omitted by GitHub's list. After publication, a maintainer attaches the unchanged snapshot with the commands below, from a temporary directory outside the checkout. Replace `v0.1.0` with the actual first release tag. The commands stop at the first failure and compare the downloaded attachment with the original:

```shell
gh api --hostname github.com "repos/Azure/double/contents/CHANGELOG.md?ref=56c0b9185c1676c4998b888d70bbc12da02cf544" --header "Accept: application/vnd.github.raw+json" > pre-release-history.md &&
gh release upload v0.1.0 pre-release-history.md --repo Azure/double &&
gh release download v0.1.0 --pattern pre-release-history.md --output verified-history.md --repo Azure/double &&
git diff --no-index -- pre-release-history.md verified-history.md
```

An exit status of zero from the final comparison confirms that the attachment preserves the original descriptions and credit. If the attachment already exists, download and compare it instead of overwriting it. Do not edit the generated release body to add history: recovery compares that body with the captured notes. This is a one-time maintainer attachment outside the release tool's recovery inventory, not a new checked-in changelog or a step for later releases.

## Validation and publication

The release job and the [CI workflow](../.github/workflows/ci.yml) both use `ubuntu-24.04` runners and the same pinned Azure Linux 4 container image. Before checkout, the release job installs what checkout, the Cargo cache, the release tool, and the package command's download need: CA certificates, Git, `tar`, `gzip`, `jq`, `unzip`, the C compiler and linker, and the C library development files. After checkout, it runs [xtask/ci/prepare.sh](../xtask/ci/prepare.sh), the same preparation script as CI. The script installs the remaining system packages and the pinned rustup, Rust toolchain, and cargo-deny. [Its retries](../CONTRIBUTING.md#use-the-dev-container) cover network failures. It then fetches the advisory database and the locked Cargo and Portal dependencies. The workflow then runs `cargo xtask ci` against the prepared source. A failed check stops publication. Unlike CI, the checks run as the container's root user with the network available.

Before it pushes, the tool uploads the prepared release files as a workflow artifact. A dry run stops after that upload. Retain the artifact for the original run and attempt when investigating a failure. Recovery checks the source commit, version, tag, and GitHub Release themselves; a previous run's status does not authorize skipping a step.

The following sequence separates local preparation from changes to the GitHub repository:

```mermaid
sequenceDiagram
    actor Maintainer
    participant Actions as Release workflow
    participant Mac as macOS job
    participant Arm as Linux arm64 job
    participant Files as Release-files job
    participant Tool as rust-crate-release
    participant GitHub
    Maintainer->>Actions: Dispatch on default branch
    par macOS archive
        Actions->>Mac: Build the macOS archive
        Mac->>GitHub: Upload binary-aarch64-apple-darwin
    and Linux arm64 files
        Actions->>Arm: Build and check the Linux arm64 files
        Arm->>Arm: Build the arm64 files and image, run artifact-check
        Arm->>GitHub: Upload linux-arm64-files
    end
    Actions->>Files: Build and check the release files
    Files->>GitHub: Download binary-aarch64-apple-darwin and linux-arm64-files
    Files->>Files: Build the Linux x86-64 files and image, run artifact-check
    Files->>GitHub: Upload release-files
    Actions->>Tool: Prepare version
    Tool->>GitHub: Generate PR-based notes for captured source
    GitHub-->>Tool: Return notes without creating a release
    Tool->>Tool: Retain notes for recovery
    Tool->>Tool: Validate prepared source
    Tool->>GitHub: Download release-files
    Tool->>Tool: Check the files against SHA256SUMS
    alt Preparation or validation fails
        Tool-->>Actions: Stop before publication
    else Dry run, the default, passes
        Tool->>GitHub: Upload release files as a workflow artifact
        Tool-->>Actions: Stop before pushing, tagging, or releasing
    else Real release (dry-run=false) passes
        Tool->>GitHub: Retain recovery evidence
        Tool->>GitHub: Push prepared source and tag
        Tool->>GitHub: Create GitHub Release with notes and files
        Tool->>GitHub: Push next development version
    end
```

## Release files

The release workflow runs four jobs. The macOS and Linux arm64 jobs run side by side, and each later job starts only when the jobs before it pass, so the release attaches only files that passed every check:

1. `Build the macOS archive` runs on a `macos-26` runner, which has Apple silicon. It checks out the dispatched commit and runs `cargo xtask package --target aarch64-apple-darwin`. It unpacks the archive and checks that its `azure-double --version` prints the manifest's version. The runner image includes rustup, which installs the toolchain in [rust-toolchain.toml](../rust-toolchain.toml). The job uploads the archive as a workflow artifact named `binary-aarch64-apple-darwin`.
2. `Build and check the Linux arm64 files` runs on an `ubuntu-24.04-arm` runner, which has an arm64 CPU. In the arm64 variant of the pinned Azure Linux 4 image, it runs the `system`, `tools`, and `musl` steps of [xtask/ci/prepare.sh](../xtask/ci/prepare.sh), then `cargo xtask package --target aarch64-unknown-linux-musl`. That builds the static arm64 installer and archive, and their `SHA256SUMS`. On the runner, the job runs [cargo xtask image](xtask.md#cargo-xtask-image), which builds the arm64 [container image](container-image.md) around the executable of the checked archive and adds `azure-double-<version>-linux-arm64.tar.gz` to `SHA256SUMS`. It then runs [cargo xtask artifact-check](xtask.md#cargo-xtask-artifact-check), which installs and runs the arm64 files with Podman, in the arm64 variants of the pinned Azure Linux 4 image and of the other distribution images that `xtask/ci/distribution-images` pins, and loads and runs the arm64 image. The job uploads the four files as a workflow artifact named `linux-arm64-files`.
3. `Build and check the release files` runs on an `ubuntu-24.04` runner. It checks the arm64 files against the `SHA256SUMS` that their job checked. In the pinned Azure Linux 4 image, it runs the `system`, `tools`, and `musl` steps of [xtask/ci/prepare.sh](../xtask/ci/prepare.sh), then `cargo xtask package --target x86_64-unknown-linux-musl --include <directory> --built-from <dispatched commit>`, with the macOS archive and the arm64 installer, archive, and image in the directory. That builds the static x86-64 installer and archive, checks the other files, and writes `SHA256SUMS` for the six files. The `musl` step builds the musl C library from its release source, pinned by version and SHA-256, for the C code in ring and aws-lc-sys. On the runner, the job runs `cargo xtask image`, which builds the x86-64 image and adds `azure-double-<version>-linux-amd64.tar.gz` to `SHA256SUMS`. It then runs [cargo xtask artifact-check](xtask.md#cargo-xtask-artifact-check), which installs and runs the x86-64 files with Podman, in the pinned Azure Linux 4 image and in the other distribution images, loads and runs the x86-64 image, and checks the files of the other targets without running them. A separate step runs `azure-double --version` from the unpacked x86-64 archive in the pinned image and compares it with the manifest's version. The job uploads the eight files as a workflow artifact named `release-files`.
4. `release` runs rust-crate-release in the Azure Linux 4 container. After it prepares the release source, it runs the `package-command` from the [release configuration](../rcr.toml). The command downloads `release-files` through the [GitHub REST API for artifacts](https://docs.github.com/en/rest/actions/artifacts), with the token that the release tool passes to it, into an empty `target/release-assets`. It builds nothing. The `assets` setting selects every file in that directory, and the release tool adds `azure-double-<version>.assets.json`, which lists their sizes and SHA-256 checksums. Its `artifact-check-command` checks that the files the release tool retained match `SHA256SUMS`, and that `SHA256SUMS` lists exactly the two installers, the three archives, and the two images of the release version.

The files come from the dispatched commit, and the release tool releases the manifest's version from the same commit, because the workflow passes it no version. When preparation changes a version line, the release job's check stops the release, since the file names carry the old version.

If you rerun only `release`, it downloads the existing `release-files` artifact from that run. Rerunning the build jobs replaces their earlier uploads. A new dispatch builds and checks new files.

The macOS, Linux arm64, and release-files jobs run on dry runs too, so a dry run's `rcr-release` artifact holds both installers, the three archives, both images, and `SHA256SUMS`, the same eight files as the run's `release-files` artifact. The `rcr-release` artifact also holds the release tool's inventory and recovery files.

## Recover a failed run

A failed run can have pushed a tag or created a GitHub Release before a later step failed. Do not delete a published version, move its tag, or rerun blindly.

1. Inspect the failed step and release version in the run's logs. Check the remote default-branch head, the `vX.Y.Z` tag and its commit, and the GitHub Release body. A hosting failure can follow a successful tag push; a next-development failure can follow successful publication.
2. Download `rcr-release-<run-id>-<attempt>` and `rcr-diagnostics-<run-id>-<attempt>` outside the checkout using the pinned tool's [artifact download instructions](https://github.com/dblock/rust-crate-release/blob/2273ef5f1d131a59772920b94d008fcbc3b964ef/docs/actions.md#download-and-verify-release-files). Preserve the original bundle, `source-inputs.json`, and diagnostics. Inspect the receipt, but do not use it to skip checks.
3. Choose recovery from the actual outputs. A controlled `rcr release --inputs PATH` retry uses the deliberately supplied original source inputs and reconciles matching outputs without regenerating notes. Those inputs remain subject to source, ref, and GitHub run/attempt checks; copying them into another attempt does not authorize resuming it.
4. Treat **Re-run jobs**, a new dispatch, or a new Actions attempt as fresh preparation, not exact-note recovery. It captures new inputs and can select a different version or baseline after partial publication. Inspect and resolve the partial release before choosing it.

Follow the pinned release tool's [recovery procedure](https://github.com/dblock/rust-crate-release/blob/2273ef5f1d131a59772920b94d008fcbc3b964ef/docs/recovery.md). Resolve a branch-protection or Actions-policy failure through the repository's maintainers rather than weakening checks. A failure during next-development preparation does not mean the published version should be released again.
