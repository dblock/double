# Releases

Maintainers release Azure Double through the [Release workflow](../.github/workflows/release.yml). It uses [rust-crate-release](https://github.com/dblock/rust-crate-release) to validate the source, prepare the version and changelog, build and check the release files, push the release commit and tag, create a GitHub Release with the files attached, and prepare the next development version.

A release is published on GitHub only. It does not publish to crates.io, and the workspace's `publish = false` policy stays in place. Each GitHub Release attaches the files that [cargo xtask package](xtask.md#cargo-xtask-package) builds, which the [CLI guide](cli.md#install-the-cli) describes:

| File | What it holds |
|---|---|
| `azure-double-<version>-x86_64-unknown-linux-gnu-install.sh` | The installer for Linux on x86-64 |
| `azure-double-<version>-x86_64-unknown-linux-gnu.tar.gz` | The same files in a `tar.gz` archive |
| `azure-double-<version>-aarch64-apple-darwin.tar.gz` | The files for macOS on Apple silicon |
| `azure-double-<version>-x86_64-pc-windows-msvc.tar.gz` | The files for Windows on x64 |
| `SHA256SUMS` | The SHA-256 checksum of the installer and each archive |
| `azure-double-<version>.assets.json` | The version, the commit the files were built from, and each file's size and SHA-256 checksum, which rust-crate-release writes |

GitHub also provides source archives for the release tag.

## Set up release access

The workflow starts only by manual dispatch, and its job runs only on the default branch of `Azure/double`. Anyone with write access to the repository can dispatch it. Merge the release workflow and configuration onto that branch before using the Actions page or `gh workflow run`. Neither a pull request nor a tag push starts a release.

The release job runs in a GitHub environment called `release`. Azure Double doesn't require that environment to be protected. GitHub [creates a missing environment](https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments) with no protection when a workflow first names it, so the first release creates `release` and no one approves the job. The release goes to GitHub only and the job inherits no secrets, so the environment guards no registry credential, and the workflow already runs only on the default branch. Maintainers who want a second person to approve each release add required reviewers to the environment in the repository settings, which takes admin access. The approval then holds the release job, not the dispatch. `gh api repos/Azure/double/environments/release --jq .protection_rules` prints the rules in effect. Allow the pinned `dblock/rust-crate-release` action under the repository's Actions policy.

The release job needs permission to read its retained Actions artifacts and write repository contents. It also grants `id-token: write`, which the action uses only in its crate-publishing mode. The jobs that build the macOS and Windows files only read the repository. GitHub-only releases do not request a registry identity or token. The workflow pushes its release commit and its next-development commit straight to the default branch and creates the `vX.Y.Z` tag. A workflow token does not bypass branch or tag rules. The [checked-in rules for `main`](../.github/rulesets/protect-main.json) require a pull request and passing status checks for every change and name no bypass actor. **When rules like these are in effect, the release push fails.** The file shows what maintainers import, not what is in effect, so read the live rules before the first release: `gh api repos/Azure/double/rules/branches/main` lists the rules that apply to `main`, and `gh api repos/Azure/double/rulesets` lists the rulesets, including any for tags. When they block the push, maintainers decide how a release may push, for example a bypass actor for the release identity, and change the ruleset through a reviewed pull request. Do not disable branch protection to make a run pass.

No crates.io account, registry token, or trusted publisher is needed. The workflow does not accept a personal access token or inherit repository secrets.

## Prepare a release

1. Review the changes on the default branch and the entries under `[Unreleased]` in [the changelog](../CHANGELOG.md). State the actual supported services, API versions, and released clients in the release notes; passing a build is not evidence of additional service coverage.
2. Set the intended stable version in `crates/azure-double/Cargo.toml` through a reviewed pull request. Run `cargo check` to update its local package entry, then review and commit `Cargo.lock` as well. Keep the existing dependency versions unchanged. Run `cargo xtask doc-version development --version <version>` with the same version, so the [getting-started guide](getting-started.md) shows the version that it builds.
3. Check that the commit in the workflow's `uses:` line and its `tool-ref` match. The toolchain input matches [rust-toolchain.toml](../rust-toolchain.toml); update both when the repository changes toolchain. The cargo-deny version matches the [CI workflow](../.github/workflows/ci.yml).
4. Merge the preparation changes, then dispatch the workflow from the default branch:

   ```shell
   gh workflow run release.yml --repo Azure/double --ref main
   ```

5. If the `release` environment has required reviewers, one of them approves the job when GitHub prompts. Inspect the workflow result, the `vX.Y.Z` tag, the dated changelog entry, the GitHub Release notes and its six files, the installation steps in the [README](../README.md#installation), and the next-development commit. The release tag points at the release version, not the next development version. The first release also replaces the changelog's `[Unreleased]` link to the branch history with a comparison from the new tag, and links the new version to its release page.

The manifest supplies the release version; dispatching does not guess whether the release should be major, minor, or patch. A successful release prepares the next patch development version, so review that version before the next release.

## Keep the version in the guides current

The guides show the version of Azure Double in commands, file names, download URLs, and output. [cargo xtask doc-version](xtask.md#cargo-xtask-doc-version) sets it, and the release runs it twice, as `prepare-command` and `bump-command` in [rcr.toml](../rcr.toml):

| When | Command | Pages it changes |
|---|---|---|
| After the release version is set, in the release commit | `cargo xtask doc-version release` | The [README](../README.md), the [CLI guide](cli.md), and the [getting-started guide](getting-started.md), to the release version |
| After the next development version is set, in the next-development commit | `cargo xtask doc-version development` | Only the getting-started guide, to the next development version |

The README and the CLI guide download a published release, so on the default branch they show the latest release, and their download URLs work. The getting-started guide builds from source, so it shows the version that the source has, which [cargo xtask guide-check](xtask.md#cargo-xtask-guide-check) checks.

## Validation and publication

The workflow first builds the macOS and Windows files, each on a GitHub runner of that system, from the dispatched commit. Each job runs `cargo xtask package --target <target>`, unpacks the archive, and runs the executable: it checks that `--version` prints the version and that `--help` works, and starts it until it reports that it's ready. Each job uploads its archive as a workflow artifact. The release job starts only when both pass.

The release job downloads those archives, then prepares the pinned Rust toolchain, locked Cargo and Portal dependencies, cargo-deny and its advisory database before validation. It runs `cargo xtask ci` against the prepared source. A failed check stops publication.

After the release commit is prepared, the tool runs `package-command`, which builds the release files into an empty `target/release-assets` folder with `cargo xtask package`. On GitHub Actions it adds the downloaded archives with `--include` and lists them in `SHA256SUMS`. It checks each one holds the executable for its system, and `--built-from` stops the release if the release commit changed anything but the changelog, the guides, and the release configuration since the dispatched commit, so the archives match the released source. It copies the files that `assets` names into its own storage, unchanged, and writes the `.assets.json` inventory. Then it runs `artifact-check-command`: [cargo xtask artifact-check](xtask.md#cargo-xtask-artifact-check) installs the stored files in a clean Azure Linux 4 container with Podman and checks the CLI and every listener, using the version the release built. A failed check stops publication. The Linux build runs on the release job's Ubuntu host, and only the artifact check runs on Azure Linux 4. Passing these checks is not evidence of more emulator coverage.

Before it pushes, the tool uploads the prepared release commit and the release files as a workflow artifact, so that a failed run can be recovered from them. When a run is retried, the tool checks the source commit, version, tag, and GitHub Release themselves. It does not trust a previous run's status.

The following sequence separates local preparation from changes to the GitHub repository:

```mermaid
sequenceDiagram
    actor Maintainer
    participant Actions as Release workflow
    participant Tool as rust-crate-release
    participant GitHub
    Maintainer->>Actions: Dispatch on default branch
    Actions->>Actions: Build and run the macOS and Windows files
    Actions->>Tool: Prepare version, changelog, and guides
    Tool->>Tool: Validate prepared source
    Tool->>Tool: Build and check release files
    alt Validation or a check fails
        Tool-->>Actions: Stop before publication
    else Everything passes
        Tool->>GitHub: Retain recovery evidence and release files
        Tool->>GitHub: Push release commit and tag
        Tool->>GitHub: Create GitHub Release with notes and files
        Tool->>GitHub: Push next development version
    end
```

## Recover a failed run

A failed run can have pushed a tag or created a GitHub Release before a later step failed. Inspect its logs, retained artifacts, remote commits, tags, and the GitHub Release before retrying. Do not delete a published version, move its tag, or rerun blindly.

Follow the pinned release tool's [recovery procedure](https://github.com/dblock/rust-crate-release/blob/9b2691c4af26db2fdb3b1a9cea0fb2a6507adeab/docs/recovery.md). Resolve a branch-protection or Actions-policy failure through the repository's maintainers rather than weakening checks. A failure during next-development preparation does not mean the published version should be released again.
