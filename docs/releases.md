# Releases

Maintainers release Azure Double through the [Release workflow](../.github/workflows/release.yml). It uses [rust-crate-release](https://github.com/dblock/rust-crate-release) to validate the source, prepare the version and changelog, push the release commit and tag, create a GitHub Release, and prepare the next development version.

This is a **GitHub-only source release**. It does not publish to crates.io, build installers, or attach compiled binaries. GitHub provides source archives for the release tag. The workspace's `publish = false` policy stays in place. The separate [packaging and artifact-check tasks](xtask.md#cargo-xtask-package) build and test installable Linux artifacts.

## Set up release access

The workflow runs only when a maintainer manually dispatches it on the default branch of `Azure/double`. Merge the release workflow and configuration onto that branch before using the Actions page or `gh workflow run`. Neither a pull request nor a tag push starts a release.

Create a GitHub environment called `release` in the repository settings and restrict it to the default branch. Configure required reviewers there when releases require approval. Allow the pinned `dblock/rust-crate-release` reusable workflow under the repository's Actions policy.

The release job needs permission to read its retained Actions artifacts and write repository contents. The reusable workflow also declares `id-token: write` for its crate-publishing mode; GitHub-only releases do not request a registry identity or token. Review branch and tag rules before the first release: the workflow must be allowed to push its release and next-development commits and create `vX.Y.Z` tags. A workflow token does not bypass rules that require pull requests. Do not disable branch protection to make a run pass; have a maintainer select an approved release identity or policy.

No crates.io account, registry token, or trusted publisher is needed. The workflow does not accept a personal access token or inherit repository secrets.

## Prepare a release

1. Review the changes on the default branch and the entries under `[Unreleased]` in [the changelog](../CHANGELOG.md). State the actual supported services, API versions, and released clients in the release notes; passing a build is not evidence of additional service coverage.
2. Set the intended stable version in `crates/azure-double/Cargo.toml` through a reviewed pull request. Run `cargo check` to update its local package entry, then review and commit `Cargo.lock` as well. Keep the existing dependency versions unchanged.
3. Check that the release-tool revision and its `tool-ref` in the workflow match. The toolchain input matches [rust-toolchain.toml](../rust-toolchain.toml); update both when the repository changes toolchain. The cargo-deny version matches the [CI workflow](../.github/workflows/ci.yml).
4. Merge the preparation changes, then dispatch the workflow from the default branch:

   ```shell
   gh workflow run release.yml --repo Azure/double --ref main
   ```

5. Approve the `release` environment when prompted. Inspect the workflow result, the `vX.Y.Z` tag, the dated changelog entry, the GitHub Release notes, and the next-development commit. The release tag points at the release version, not the next development version.

The manifest supplies the release version; dispatching does not guess whether the release should be major, minor, or patch. A successful release prepares the next patch development version, so review that version before the next release.

## Validation and publication

The workflow prepares the pinned Rust toolchain, locked Cargo and Portal dependencies, cargo-deny and its advisory database before validation. It runs `cargo xtask ci` against the prepared source. A failed check stops publication. The release tooling and checks run on the reusable workflow's Ubuntu host; this workflow does not establish Azure Linux runtime compatibility or additional emulator coverage.

The tool retains its recovery evidence before publication. It checks the source commit, version, tag, and GitHub Release rather than treating a completed upload or a previous run's status as proof.

The following sequence separates local preparation from changes to the GitHub repository:

```mermaid
sequenceDiagram
    actor Maintainer
    participant Actions as Release workflow
    participant Tool as rust-crate-release
    participant GitHub
    Maintainer->>Actions: Dispatch on default branch
    Actions->>Tool: Prepare version and changelog
    Tool->>Tool: Validate prepared source
    alt Validation fails
        Tool-->>Actions: Stop before publication
    else Validation passes
        Tool->>GitHub: Retain recovery evidence
        Tool->>GitHub: Push release commit and tag
        Tool->>GitHub: Create GitHub Release with notes
        Tool->>GitHub: Push next development version
    end
```

## Recover a failed run

A failed run can have pushed a tag or created a GitHub Release before a later step failed. Inspect its logs, retained artifacts, remote commits, tags, and the GitHub Release before retrying. Do not delete a published version, move its tag, or rerun blindly.

Follow the pinned release tool's [recovery procedure](https://github.com/dblock/rust-crate-release/blob/66f8abef1b8e7178deed51f69c30b8c4cf6e0858/docs/recovery.md). Resolve a branch-protection or Actions-policy failure through the repository's maintainers rather than weakening checks. A failure during next-development preparation does not mean the published version should be released again.
