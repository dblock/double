# Releases

Maintainers release Azure Double through the [Release workflow](../.github/workflows/release.yml). The workflow builds and checks the release files. It uses [rust-crate-release](https://github.com/dblock/rust-crate-release) to validate the source, generate the notes, push the release tag, and create a GitHub Release with the checked files attached. A release is a [tag-only release](https://github.com/dblock/rust-crate-release/blob/v0.9.1/docs/cli.md#tag-the-source-commit): the tag points at the commit of `main` that the files were built from, and the release writes no file and pushes no commit.

This is a **GitHub-only release**. It does not publish to crates.io, and the workspace's `publish = false` policy stays in place. GitHub provides source archives for the release tag. The release attaches the Linux x86-64 and arm64 installers and archives, whose executables are static as the [CLI guide](install-cli.md) describes, the Linux x86-64 and arm64 [container images](container-image.md), `SHA256SUMS`, the release tool's list of the files, and `sbom.cdx.json`, a [bill of materials](#verify-a-release). [Release files](#release-files) describes the steps that build them. A release has no Windows or macOS files. On a Mac, run a container image, as [Run a release image](container-image.md#run-a-release-image) describes.

The [Next pre-release workflow](../.github/workflows/next-pre-release.yml) calls the same workflow to publish [next pre-releases](#next-pre-releases) of pushes to `main` that pass CI, with the same files and checks.

## Set up release access

Start a stable release by dispatching the workflow from the repository's default branch. A [next pre-release](#next-pre-releases) starts after CI passes and pushes only a tag. Only `Azure/double` can publish a release. A fork can run a dry run on its own default branch, to rehearse a change to the workflow before it merges. A fork starts no next pre-release. Anyone with write access to the repository can dispatch the workflow. Merge the release workflow and configuration onto that branch before using the Actions page or `gh workflow run`. Neither a pull request nor a tag push starts a release.

The pinned reusable workflow runs its job in a GitHub environment called `release`. Azure Double doesn't require that environment to be protected. GitHub [creates a missing environment](https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments) with no protection when a workflow first names it, so the first dispatch, dry run or real, creates `release` and no one approves the job. The release goes to GitHub only and the job inherits no secrets, so the environment guards no registry credential, and the workflow already runs only on the default branch. Maintainers who want a second person to approve each release add required reviewers to the environment in the repository settings, which takes admin access. The approval then holds the release job, not the dispatch. `gh api repos/Azure/double/environments/release --jq .protection_rules` prints the rules in effect. Allow the pinned `dblock/rust-crate-release` reusable workflow under the repository's Actions policy.

The release job needs permission to read the run's Actions artifacts, write repository contents, write packages, and sign [attestations](#verify-a-release). The release tool reads the checked release files and its retained files with the job's token. It pushes the container image to the registry with the same token, which is why the job can write packages. It signs with `attestations: write` and `id-token: write`, and neither permission publishes to a package registry here. The merge job also reads Actions runs to check that CI passed. The workflow's other jobs, which build and check the files, only read the repository. The pinned reusable workflow declares no permissions, so its job gets exactly the ones the workflow grants. No other job can sign. The release job also runs this repository's code, such as the package command, with those permissions. The workflow creates the `vX.Y.Z` tag and pushes nothing to a branch, so a ruleset that requires a pull request, a review or a status check for `main` doesn't block it. A workflow token does not bypass tag rules, so a ruleset that restricts creating `v*` tags does. The [history ruleset](../.github/rulesets/protect-main-history.json) stays active, and no push can rewrite or delete `main`. The file shows what maintainers import, not what is in effect, so read the live rules before a release: `gh api repos/Azure/double/rules/branches/main` lists the rules that apply to `main`, and `gh api repos/Azure/double/rulesets` lists the rulesets, including any for tags.

No crates.io account, registry token, or trusted publisher is needed. The workflow does not accept a personal access token or inherit repository secrets. The release job logs in to the GitHub Container Registry with the run's own `GITHUB_TOKEN`.

## Prepare a release

1. Review the merged pull requests on the default branch since the previous release. The workflow uses [GitHub's automatically generated release notes](https://docs.github.com/en/repositories/releasing-projects-on-github/automatically-generated-release-notes), which list merged pull requests and contributors rather than individual commits. It supplies the highest reachable stable `vX.Y.Z` tag as the baseline, or lets GitHub choose its default baseline when no stable tag exists. Check the [service catalog](services.md) and each service's page rather than inferring supported services, API versions, or released clients from the notes.
2. Choose the version, `X.Y.Z`. It must be higher than the [latest release](https://github.com/Azure/double/releases/latest). No file needs a change, unless the version is at or past a [feature flag's](design/feature-flags.md) remove-by version. Remove such a flag in a pull request first, because the x86-64 build stops while it exists. `AZURE_DOUBLE_VERSION=X.Y.Z cargo xtask flags` checks a version before you dispatch it. `Select the source` refuses anything but a stable version before a build starts, but only the `release` job, after the builds, refuses a version that isn't higher.
3. Check that the commit in the workflow's `uses:` line, its `tool-ref`, and `RCR_REF` in its `source` job match. `cargo xtask dev-container-pins` fails when they differ. A matching pin is not evidence that the revision has been reviewed or published: a maintainer must inspect that exact upstream revision and approve its use, including a development revision. Confirm that the Actions policy allows it. Do not dispatch, even a dry run, until these checks pass. The release job's `toolchain` and `container` inputs come from the `release-files` job, which reads them with [xtask/ci/build-args.sh](../xtask/ci/build-args.sh) from the released commit. To change the toolchain, change the channel in [rust-toolchain.toml](../rust-toolchain.toml). To change the image, change [xtask/ci/azure-linux-image](../xtask/ci/azure-linux-image). CI, the release workflow, the xtask tasks, and the five Containerfiles that build on Azure Linux, which [docs/architecture.md](architecture.md) lists, read that one file.
4. Dispatch a dry run from the default branch. A dry run is the default:

   ```shell
   gh workflow run release.yml --repo Azure/double --ref main -f version=X.Y.Z
   ```

   A dry run isn't read-only: it runs setup, validation, and release preparation, and uploads the prepared release files as a workflow artifact named `rcr-release-<run-id>-<attempt>`. It then stops before it pushes, tags, or creates the release. A dry run uses the `release` environment too, so the environment's required reviewers, if any, approve it. Find the run ID and download the artifact, then read the generated notes in its `source-inputs.json`:

   ```shell
   gh run list --workflow release.yml --repo Azure/double --event workflow_dispatch --branch main --limit 1 --json databaseId,createdAt
   gh api repos/Azure/double/actions/runs/<run-id>/artifacts --jq '.artifacts[].name'
   gh run download <run-id> --repo Azure/double --name rcr-release-<run-id>-<attempt> --dir dry-run
   ```

   Use the ID of the dispatch you started, and check that `createdAt` matches it. The second command lists the run's artifacts. Use the attempt whose result you checked in `gh run view`. The attempt is 1 unless the run was rerun, and an attempt that failed before its `release` job uploaded files has no `rcr-release` artifact. The artifact also holds the [release files](#release-files) that the real release attaches. Check that `SHA256SUMS` lists both Linux installers, both archives, and both container images with the version you gave, and that the run's `Merge the release files` job passed:

   ```shell
   gh run view <run-id> --repo Azure/double
   cat dry-run/SHA256SUMS
   (cd dry-run && sha256sum --check --strict SHA256SUMS)
   ```

5. When the dry run passes, including its check of the release files, and its notes list the merged pull requests you reviewed in step 1, confirm that the release identity can create the tag under the live rules. Keep protections intact; do not dispatch the real release until this check passes. The real release generates its notes again from the default branch, so merge nothing between the dry run and the real release, or run another dry run. The commit also needs a [successful CI run](#validation-and-publication), which the release waits for. Then dispatch it:

   ```shell
   gh workflow run release.yml --repo Azure/double --ref main -f version=X.Y.Z -f dry-run=false
   ```

6. If the `release` environment has required reviewers, one of them approves the job when GitHub prompts. Inspect the workflow result, the `vX.Y.Z` tag, the [GitHub Release notes](https://github.com/Azure/double/releases) and attached files. Download the published installers and archives, and check them against the release's `SHA256SUMS`:

   ```shell
   gh release download vX.Y.Z --repo Azure/double --dir published
   cd published && sha256sum --check --strict SHA256SUMS
   ```

   Then [verify](#verify-a-release) one downloaded file.

   The release tag points at the dispatched commit of `main`.

The `version` input is the only source of the release's version. The version in `crates/azure-double/Cargo.toml` is a development version: it names the [builds that no release names](#build-versions), CI compares it with each flag's remove-by version through [cargo xtask flags](xtask.md#cargo-xtask-flags), and a release neither reads nor changes it, because it compares its own version. Raise it in an ordinary pull request, with `Cargo.lock`, when `main` starts on a new minor or major version. [Next pre-releases](#next-pre-releases) then count toward that version. Without a change, they count toward the patch after the latest release.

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

The release job and the [CI workflow](../.github/workflows/ci.yml) both use `ubuntu-24.04` runners and the same pinned Azure Linux 4 container image. Before checkout, the release job installs what checkout, the Cargo cache, the release tool, and the artifact check need: CA certificates, Git, `tar`, `gzip`, `jq`, the C compiler and linker, and the C library development files. After checkout, it runs [xtask/ci/prepare.sh](../xtask/ci/prepare.sh), the same preparation script as CI. The script installs the remaining system packages and the pinned rustup, Rust toolchain, and cargo-deny. [Its retries](dev-container.md) cover network failures. It then fetches the advisory database and the locked Cargo and Portal dependencies.

A release needs a successful CI run of the exact commit it releases. After both architecture builds finish, the merge job's `Require successful CI` step asks the [GitHub REST API for workflow runs](https://docs.github.com/en/rest/actions/workflow-runs#list-workflow-runs-for-a-workflow) for CI runs of a push of that commit to the default branch of the same repository. A pull request run or a run of another commit, branch, repository, or workflow doesn't count. The release never runs `cargo xtask ci` itself.

| CI run of the commit | Real release | Dry run |
| --- | --- | --- |
| Passed | Continues | Continues |
| Queued or running | Looks again every 30 seconds, for up to 30 minutes, then fails | Continues with a warning |
| Failed, canceled, or skipped | Fails | Continues with a warning |
| Missing | Fails | Continues with a warning |
| Can't be read, because the API request fails | Looks again every 30 seconds, for up to 30 minutes, then fails | Continues with a warning |

The time that the API requests take counts toward the 30 minutes, and a success that arrives later doesn't count. A dry run doesn't wait for CI, so read its warnings: a dry run that passes with one doesn't show that the commit passes CI. When a real release fails at this step, nothing is published. Rerun the commit's CI run if the failure came from outside the code. After it passes, rerun the release run's failed jobs, which keeps the files that the build jobs built. If this commit has no CI run to rerun, dispatch a new release after a later default-branch commit passes CI.

A [next pre-release](#next-pre-releases) starts from the CI run that passed, so it skips the step. In every case, the release tool then runs `cargo metadata --locked --format-version 1` against the released commit in place of the full suite. The build jobs still build and check both architectures' files, and the package command still requires the released commit to be the one that the files were built from. A failed check stops publication. Unlike CI, the release checks run as the container's root user with the network available.

Run `cargo test --locked -p xtask --test release_validation` to check the step without a release or network access. The tests run its Bash and `jq` code with controlled API responses and a clock that doesn't wait. The standard [preparation script](../xtask/ci/prepare.sh) installs `jq` for these tests.

Before it pushes, the tool uploads the prepared release files as a workflow artifact. A dry run stops after that upload. Retain the artifact for the original run and attempt when investigating a failure. Recovery checks the source commit, version, tag, and GitHub Release themselves; a previous run's status does not authorize skipping a step.

The following sequence separates local preparation from changes to the GitHub repository:

```mermaid
sequenceDiagram
    actor Maintainer
    participant Actions as Release workflow
    participant Source as Source job
    participant Arm as Linux arm64 job
    participant X86 as Linux x86-64 job
    participant Files as Release-files job
    participant Tool as rust-crate-release
    participant GitHub
    Maintainer->>Actions: Dispatch on default branch
    Actions->>Source: Select the dispatched commit
    par On an arm64 runner
        Actions->>Arm: Build and check the Linux arm64 files
        Arm->>Arm: Build the arm64 files and image, run artifact-check
        Arm->>GitHub: Upload linux-arm64-files
    and On an x86-64 runner
        Actions->>X86: Build and check the Linux x86-64 files
        X86->>X86: Build the x86-64 files and image, run artifact-check
        X86->>GitHub: Upload linux-x86-64-files
    end
    Actions->>Files: Merge the release files
    Files->>GitHub: Download both builds' files
    Files->>Files: Check them against their SHA256SUMS, write one SHA256SUMS
    Files->>GitHub: Upload release-files and sbom
    loop Once for a dry run, or until CI finishes or 30 minutes pass
        Files->>GitHub: Look for successful CI on the dispatched commit
        GitHub-->>Files: Return the commit's CI runs
    end
    break Real release without successful CI
        Files-->>Actions: Stop before publication
    end
    Actions->>Tool: Release the version
    Tool->>GitHub: Generate PR-based notes for captured source
    GitHub-->>Tool: Return notes without creating a release
    Tool->>Tool: Retain notes for recovery
    Tool->>Tool: Validate the source
    Tool->>GitHub: Download release-files and sbom
    Tool->>Tool: Check that the files were built from this commit
    Tool->>Tool: Check the files against SHA256SUMS
    alt Preparation or validation fails
        Tool-->>Actions: Stop before publication
    else Dry run, the default, passes
        Tool->>GitHub: Upload release files as a workflow artifact
        Tool-->>Actions: Stop before pushing, tagging, or releasing
    else Real release (dry-run=false) passes
        Tool->>GitHub: Retain recovery evidence
        Tool->>GitHub: Sign the files, the image, and the SBOM
        Tool->>GitHub: Push the tag
        Tool->>GitHub: Create GitHub Release with notes and files
    end
```

## Release files

The release workflow runs five jobs. The two build jobs run at the same time, each on a runner of its own architecture. Every other job starts only when the jobs it needs pass, so the release attaches only files that passed every check:

1. `Select the source` checks that the run may release: a dispatch on the default branch, by `Azure/double` or as a dry run. It selects the commit, and the version: the `version` input of a dispatch, which must be a stable `X.Y.Z`, or the channel's next version for a [next pre-release](#next-pre-releases).
2. `Build and check the Linux arm64 files` runs on an `ubuntu-24.04-arm` runner, which has an arm64 CPU. In the arm64 variant of the pinned Azure Linux 4 image, it runs the `system`, `tools`, and `musl` steps of [xtask/ci/prepare.sh](../xtask/ci/prepare.sh), then `cargo xtask package --target aarch64-unknown-linux-musl`. That builds the static arm64 installer and archive, and their `SHA256SUMS`. On the runner, the job runs [cargo xtask image](xtask.md#cargo-xtask-image), which builds the arm64 [container image](container-image.md) around the executable of the checked archive and adds `azure-double-<version>-linux-arm64.tar.gz` to `SHA256SUMS`. It then runs [cargo xtask artifact-check](xtask.md#cargo-xtask-artifact-check), which installs and runs the arm64 files with Podman, in the arm64 variants of the pinned Azure Linux 4 image and of the other distribution images that `xtask/ci/distribution-images` pins, and loads and runs the arm64 image. The job uploads the four files as a workflow artifact named `linux-arm64-files`.
3. `Build and check the Linux x86-64 files` runs on an `ubuntu-24.04` runner, at the same time as the arm64 job. It first runs [cargo xtask flags](xtask.md#cargo-xtask-flags), which fails if the release's version is at or past a [feature flag's](design/feature-flags.md#the-lifetime-rule) `remove_by`. In the pinned Azure Linux 4 image, it runs the same steps of [xtask/ci/prepare.sh](../xtask/ci/prepare.sh), then `cargo xtask package --target x86_64-unknown-linux-musl`. The `musl` step builds the musl C library from its release source, pinned by version and SHA-256, for the C code in ring and aws-lc-sys. On the runner, the job runs `cargo xtask image`, which builds the x86-64 image and adds `azure-double-<version>-linux-amd64.tar.gz` to `SHA256SUMS`. It then runs [cargo xtask artifact-check](xtask.md#cargo-xtask-artifact-check), which installs and runs the x86-64 files with Podman, in the pinned Azure Linux 4 image and in the other distribution images, and loads and runs the x86-64 image. A separate step runs `azure-double --version` from the unpacked x86-64 archive in the pinned image and compares it with the release's version. The job uploads the four files as a workflow artifact named `linux-x86-64-files`.
4. `Merge the release files` runs on an `ubuntu-24.04` runner after both build jobs pass. It downloads both artifacts and runs `cargo xtask package --merge <directory> --merge <directory>`, which doesn't rebuild Azure Double or run Podman. It checks each directory's files against the `SHA256SUMS` that its job checked, then checks the six files together with the file checks that `artifact-check` runs before it starts a container: each archive, installer, and image, and the same license and notices in both archives. It writes the six files unchanged with one `SHA256SUMS`, whose line for each file is the line its build job checked. The job uploads the seven files as a workflow artifact named `release-files`. It also runs [cargo xtask sbom](xtask.md#cargo-xtask-sbom) and `npm sbom`, with the npm 11.21.3 of the Node.js 24.24.0 that the job installs, because npm chooses the CycloneDX version it writes. The job fails unless that version is one the release tool merges, 1.4 through 1.6, and the portal's entry has the release's version. No tracked file holds that version, so the job sets it in its own copy of the portal's package files before it runs `npm sbom`, and [xtask/tests/release_portal.rs](../xtask/tests/release_portal.rs) runs both the `npm sbom` step and the check of the list. It uploads both files as a workflow artifact named `sbom`. The release job downloads them into `target/sbom/`, where the `include` paths of the `sbom` setting name them.
5. `release` runs rust-crate-release in the Azure Linux 4 container. It downloads `release-files` into an empty `target/release-assets` and `sbom` into an empty `target/sbom`, as the [`[[download]]` tables](https://github.com/dblock/rust-crate-release/blob/v0.9.1/docs/cli.md#download-files-built-elsewhere) of the [release configuration](../rcr.toml) say. It builds nothing. Then its `package-command` stops unless the commit it releases is the one that the files were built from: the dispatched commit, or for a next pre-release the commit that CI tested. So the tag holds the source of the files. The `assets` setting selects every file in that directory, and the release tool adds the bill of materials and `azure-double-<version>.assets.json`, which lists their sizes and SHA-256 checksums. Its `artifact-check-command` checks that the files the release tool retained match `SHA256SUMS`, and that `SHA256SUMS` lists exactly the two installers, the two archives, and the two images of the release version.

Each build job and the merge job set `AZURE_DOUBLE_VERSION` to the version that `Select the source` selected, so the files and the executable carry the release's exact version, though no release tag points at the commit when they build. Without it, they would carry the [build version](#build-versions) of an untagged commit. The workflow passes the same version to the release tool.

If you rerun only `release`, it downloads the existing `release-files` and `sbom` artifacts from that run. Rerunning the build jobs replaces their earlier uploads. A new dispatch builds and checks new files.

The build and release-files jobs run on dry runs too, so a dry run's `rcr-release` artifact holds both installers, both archives, both images, and `SHA256SUMS`, the same seven files as the run's `release-files` artifact. The `rcr-release` artifact also holds the bill of materials and the release tool's inventory and recovery files.

## Container registry

A stable release also publishes its container image to `ghcr.io/azure/double`. rust-crate-release does it, as the `[[containers]]` table of [rcr.toml](../rcr.toml) configures, after it creates the GitHub Release. It takes the two image files that the build jobs built and `artifact-check` ran, `azure-double-<version>-linux-amd64.tar.gz` and `-arm64.tar.gz`, from the files the release retains, so the registry gets the images the release attaches, not a rebuild. The release tool's [container image documentation](https://github.com/dblock/rust-crate-release/blob/v0.9.1/docs/cli.md#container-images) describes the configuration. It pushes them as one multi-architecture image under three tags: the version, such as `0.1.0`, its `<major>.<minor>`, such as `0.1`, and `latest`.

The README's and the Docker page's installation blocks pull `ghcr.io/azure/double:latest`, which only a stable release moves, so a release changes no installation block and a next pre-release is never pulled. `<major>.<minor>` and `latest` stay where they are when the registry already holds a higher version, and a version's own tag is never replaced. A [next pre-release](#next-pre-releases) publishes no image. A dry run reads both image files and the registry's tags without writing, so it finds an unreadable image or a version tag that already holds another image before the real release creates a tag.

The [GitHub Action](github-actions.md) runs the release image set by the `image` default in [action.yml](../action.yml). A release doesn't change it, so after a stable release, set it to the new version and its digest through a pull request.

The first push creates the package. Check in the repository's package settings that it is public and linked to the repository, and ask an organization owner when it isn't. If the push fails after the GitHub Release exists, follow [Recover a failed run](#recover-a-failed-run): rerunning publishes only what the registry lacks.

## Verify a release

A dispatched release is signed with GitHub [artifact attestations](https://docs.github.com/en/actions/security-for-github-actions/using-artifact-attestations/using-artifact-attestations-to-establish-provenance-for-builds). Build provenance says which repository, workflow, and run published a file or image. A software bill of materials in [CycloneDX](https://cyclonedx.org/) lists the container images and the third-party code of a release. The release tool writes it and attaches it as `sbom.cdx.json`. It lists the images and the dependencies of the `azure-double` crate. Those are its dependencies for all platforms with default features, including build dependencies, so it lists more crates than the executables link, such as crates that only a Windows build uses. A scanner's finding for a listed crate therefore doesn't mean that a released file contains it. The release adds what the tool doesn't find: the portal's npm packages, from `npm sbom`, and the Rust standard library and musl, from `cargo xtask sbom`. Verification needs a signed-in [GitHub CLI](https://cli.github.com/). Releases published before the workflow signed releases, such as 0.1.0, aren't signed, so only `SHA256SUMS` checks their files.

The release tool signs every file of the release, including `SHA256SUMS`, the bill of materials, and the list of the files, and a stable release's GHCR image. It signs before it publishes anything, so a release that can't be signed publishes nothing. Its reusable workflow is the signer, so name it. Replace `<file>` with a downloaded release file, and `<version>` with a stable release:

```shell
gh attestation verify <file> --repo Azure/double --signer-workflow dblock/rust-crate-release/.github/workflows/release.yml
gh attestation verify oci://ghcr.io/azure/double:<version> --repo Azure/double --signer-workflow dblock/rust-crate-release/.github/workflows/release.yml
```

Each command checks the build provenance. Add `--predicate-type https://cyclonedx.org/bom` to check the bill of materials. Verification uses the digest of the file or image, so a changed one fails.

To read the bill of materials of a file, name its predicate type and print the predicate:

```shell
gh attestation verify <file> --repo Azure/double --signer-workflow dblock/rust-crate-release/.github/workflows/release.yml --predicate-type https://cyclonedx.org/bom --format json --jq '.[0].verificationResult.statement.predicate'
```

Build provenance names the dispatched commit, which the release tags. A [next pre-release](#next-pre-releases) attaches the bill of materials but isn't signed, because the provenance would name the newest commit of `main`, which can be later than the commit that CI tested. A dry run signs nothing.

## Next pre-releases

A push to `main` whose [CI workflow](../.github/workflows/ci.yml) run passes publishes a pre-release build of the next version, on the release tool's `next` [pre-release channel](https://github.com/dblock/rust-crate-release/blob/v0.9.1/docs/cli.md#pre-release-channels). The end of the CI run starts the [Next pre-release workflow](../.github/workflows/next-pre-release.yml) through its `workflow_run` trigger, which GitHub runs from the workflow file on the default branch. Its `Check the tested commit` job decides whether the commit gets a build, and its `Build` job calls the Release workflow. A build starts without a dispatch or a preparation pull request. Use a pre-release to try a change before it ships in a release.

| Fact | Value |
| --- | --- |
| Version | The next release's version with `-next.<n>`, such as `0.1.0-next.3`. The next release is the manifest's version when it is higher than the latest release, and otherwise the patch after the latest release. `<n>` is one more than the highest `v0.1.0-next.<n>` tag, starting at 1. |
| Tag | `v<version>`, such as `v0.1.0-next.3`. It points at the commit of `main` that CI tested. |
| Files | The release's files, named for the build's version, such as `azure-double-0.1.0-next.3-linux-amd64.tar.gz`. Each image is named `localhost/azure-double:0.1.0-next.3`, and `azure-double --version` prints `azure-double 0.1.0-next.3`. |
| GitHub Release | Marked **Pre-release**, never **Latest**, with notes that GitHub generates since the highest stable tag. |
| Kept | The newest 20 builds, through the channel's [`keep` setting](https://github.com/dblock/rust-crate-release/blob/v0.9.1/docs/cli.md#pre-release-channels). After each build, the release tool deletes the pre-releases and tags of older builds. It never deletes a stable release, and it keeps the newest build of each release version, such as the last `0.1.0-next.<n>` after builds of `0.1.1` start. |
| Starts for | A successful CI run of a push to `main` in `Azure/double`. A pull request, a fork, a failed CI run, or a push to another branch starts no build. Neither does a commit whose `release.yml` differs from the one on `main`, or a commit that passes CI after a newer push has passed. A commit without the code of the latest stable release fails in `Select the source`, because its build would offer older code than the release. |

After a release of `0.1.0`, builds count from `v0.1.1-next.1`, with no change to the manifest.

A build runs the same jobs as a [release](#release-files), with three differences:

1. `Select the source` checks out the commit that CI tested, which can be behind `main`. It installs the release tool at the pinned revision and runs `rcr channel next`, which reads the release tags and prints the build's version. It changes no file.
2. The `release` job passes the build's version to the release tool, which fails if another build took the version. It skips the `Require successful CI` step, because the CI run that passed starts the build, as [Validation and publication](#validation-and-publication) explains.
3. The build isn't signed, as [Verify a release](#verify-a-release) explains.

A CI run can finish for a commit from before a change of `release.yml`, after that change merges. The commit's `rcr.toml` and `xtask` are then written for the earlier workflow, and can fail with the new one. `Check the tested commit` therefore compares that commit's `release.yml` with its own. When they differ, it reports the commit in a notice, and the commit gets no build. [xtask/tests/release_tool.rs](../xtask/tests/release_tool.rs) runs the step against an identical file and against different ones.

CI runs of different pushes overlap, so an older push can pass CI after a newer one. A build of the older push would take a higher version than the newer code. The check job therefore looks for a successful CI run of a newer push. When it finds one, it reports the older commit in a notice, and that commit gets no build. The check sees only the newer pushes whose success GitHub reports at that moment, and it doesn't guarantee the order of the builds. When a newer push passes after the check, both pushes get a build, and the jobs of the older push can start later. The older push can then get the higher version, or replace the newer push's waiting build. The next push that passes CI corrects either one. If the lookup fails, the check job fails and builds nothing. Rerun it, or wait for the next push that passes CI.

Builds run one at a time, and a running build always finishes. GitHub keeps one waiting build, so when a newer push passes CI while a build is waiting, the newer build replaces it and the earlier push gets no pre-release. A run enters this queue only after the check, so a run that builds nothing never replaces a waiting build. When another build takes the version first, the build stops before it publishes. When a stable release takes the base version first, the build still publishes its version. Builds use the `release` environment, so publication waits for approval if maintainers add required reviewers to it. If a build fails after it pushed a tag, inspect the tag and the GitHub Release before deciding whether to rerun it, and follow [Recover a failed run](#recover-a-failed-run). The next push that passes CI starts a new build either way.

GitHub's latest release skips pre-releases, so `https://github.com/Azure/double/releases/latest` never points to a build. The [releases page](https://github.com/Azure/double/releases) lists the builds, marked Pre-release. To find the newest build and check its files:

```shell
gh release list --repo Azure/double --exclude-drafts --limit 100 --json tagName,isPrerelease,createdAt --jq '[.[] | select(.isPrerelease and (.tagName | test("^v[0-9]+\\.[0-9]+\\.[0-9]+-next\\.[0-9]+$")))] | max_by(.createdAt) | .tagName'
gh release download v0.1.0-next.3 --repo Azure/double --dir next
cd next && sha256sum --check --strict SHA256SUMS
```

Replace `v0.1.0-next.3` with the tag that the first command prints. Every line must end in `OK`. Then load an image as [Run a release image](container-image.md#run-a-release-image) describes, with `version` set to the tag you downloaded without its leading `v`.

## Build versions

Every build reports one version, from one rule in [crates/azure-double/build/version.rs](../crates/azure-double/build/version.rs). `azure-double --version` prints it, `/api/status` reports it as `version`, and [cargo xtask package](xtask.md#cargo-xtask-package), [cargo xtask image](xtask.md#cargo-xtask-image), and [cargo xtask artifact-check](xtask.md#cargo-xtask-artifact-check) name the release files with it. [cargo xtask version](xtask.md#cargo-xtask-version) prints the version of a build of the checkout. When the manifest's version is a plain `X.Y.Z`, a build with no stable release tag and no nonempty `AZURE_DOUBLE_VERSION` says that no release names it, so it can't pass for a release. The release workflow sets `AZURE_DOUBLE_VERSION` to the release's version, because no file holds it and the release pushes its tag only after the builds.

The rule takes the first case that applies, where `X.Y.Z` stands for the version in `crates/azure-double/Cargo.toml`:

| Build | Version |
| --- | --- |
| `AZURE_DOUBLE_VERSION` is set and not empty | Its value. It must be a release version, such as `1.2.0` or `1.2.0-next.3`, the manifest's version, or a development version of a plain `X.Y.Z` manifest version, such as `X.Y.Z-dev+local`, or the build fails. |
| The manifest's version has a pre-release or build metadata, such as `1.2.3-next.4` or `1.2.3+local` | The manifest's version, exactly. |
| No Git commit, such as a source archive, a folder inside another repository, or a checkout that Git refuses to read | `X.Y.Z-dev` |
| A commit with the tag of a stable release, such as `v1.2.0`, with no changed tracked file | That release's version, whatever the manifest's is, or the highest of several |
| Any other commit, with no changed tracked file | `X.Y.Z-dev+<commit>`, such as `X.Y.Z-dev+3f2c9a1b4d5e` |
| Any other commit, with a changed tracked file | `X.Y.Z-dev+<commit>.dirty`, such as `X.Y.Z-dev+3f2c9a1b4d5e.dirty` |

`<commit>` is the first 12 hex digits of the checked-out commit. When the manifest's version is a plain `X.Y.Z`, the tag of a next pre-release doesn't change the version of its commit: only the published files report the pre-release. The commits of older `-next.<n>` tags set the pre-release in the manifest, so their builds report it exactly. A clean commit without a stable release tag gets the same version in every clone, shallow or full, on a laptop or in CI. The tag case depends on the clone: a shallow clone without the `v1.2.0` tag gives the tagged commit `X.Y.Z-dev+<commit>`, while a full clone that has the tag gives it `1.2.0`. A staged or unstaged change to a tracked file makes the build dirty. An untracked file doesn't. The `-dev` pre-release sorts before the release `X.Y.Z` and its `-next.<n>` builds.

A container image tag can't hold `+`, so the image of a development version has the tag of its version with `-` in place of `+`, such as `localhost/azure-double:X.Y.Z-dev-3f2c9a1b4d5e`. The image file keeps the version, such as `azure-double-X.Y.Z-dev+3f2c9a1b4d5e-linux-amd64.tar.gz`.

The executable's build script reads no Git, so it uses `AZURE_DOUBLE_VERSION` or the cases without a commit. `cargo xtask package` sets `AZURE_DOUBLE_VERSION` to the version that names its files, so the executable it packages reports the same version. Without a nonempty `AZURE_DOUBLE_VERSION`, a plain `cargo build`, `cargo run`, `cargo test`, or `cargo install` reports `X.Y.Z-dev` when the manifest's version is a plain `X.Y.Z`. When it has a pre-release or build metadata, they report the manifest's version exactly. So `cargo install --git` from a release tag whose manifest has a plain version builds the development version of that manifest and not the release's version. Set `AZURE_DOUBLE_VERSION` to the release's version to build it with that version.

## Recover a failed run

A failed run can have pushed a tag or created a GitHub Release before a later step failed. Do not delete a published version, move its tag, or rerun blindly.

1. Inspect the failed step and release version in the run's logs. Check the `vX.Y.Z` tag and its commit, and the GitHub Release body. A hosting failure can follow a successful tag push.
2. Download `rcr-release-<run-id>-<attempt>` and `rcr-diagnostics-<run-id>-<attempt>` outside the checkout using the pinned tool's [artifact download instructions](https://github.com/dblock/rust-crate-release/blob/v0.9.1/docs/actions.md#download-and-verify-release-files). Preserve the original bundle, `source-inputs.json`, and diagnostics. Inspect the receipt, but do not use it to skip checks.
3. Choose recovery from the actual outputs. A controlled `rcr release --inputs PATH` retry uses the deliberately supplied original source inputs and reconciles matching outputs without regenerating notes. Those inputs remain subject to source, ref, and GitHub run/attempt checks; copying them into another attempt does not authorize resuming it.
4. Treat **Re-run jobs**, a new dispatch, or a new Actions attempt as fresh preparation, not exact-note recovery. It captures new inputs and can select a different baseline after partial publication. Inspect the partial release before choosing it. **Re-run failed jobs** keeps the run's commit, version, and built files, and finishes a release whose tag is already on that commit. A new dispatch with the same version finishes it only while the tagged commit is still the head of `main`.
5. When a next pre-release fails because another build took its version, use **Re-run all jobs**, which selects a new version and builds the files with it, or wait for the next push that passes CI. If a newer push has passed CI, the rerun skips the build. Check that push's pre-release run, or wait for a later push.

Follow the pinned release tool's [recovery procedure](https://github.com/dblock/rust-crate-release/blob/v0.9.1/docs/recovery.md). Resolve a branch-protection or Actions-policy failure through the repository's maintainers rather than weakening checks.
