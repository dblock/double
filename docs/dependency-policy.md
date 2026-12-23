# Dependency policy

Every crate that Azure Double builds on becomes part of what its users run. The dependency policy keeps that set small, licensed for reuse, and free of known vulnerabilities. [deny.toml](../deny.toml) defines the policy, and `cargo xtask deny` checks every crate in `Cargo.lock` against it with [cargo-deny](https://github.com/EmbarkStudios/cargo-deny). The check includes the dependencies of optional features, so enabling a feature can't bring in a crate that the policy hasn't checked.

## What the policy checks

| Check | A crate fails when |
|---|---|
| Licenses | Its license expression can't be satisfied by MIT, Apache-2.0, ISC, BSD-3-Clause, Unicode-3.0, Zlib, or MIT-0. MIT is the workspace's own license. ISC and BSD-3-Clause cover crates that `azure-double-tls` uses for HTTPS: ring, untrusted, and rustls-webpki use ISC, and subtle uses BSD-3-Clause. `unicode-ident`, which serde's derive macros use, requires Unicode-3.0 beside MIT or Apache-2.0 for its tables derived from the Unicode Character Database. The ICU crates that the JSON Schema validator of the factory's prompts check and runner, `boon`, uses through `url` and `idna` (`icu_properties`, `zerovec`, `litemap`, and their dependencies) are licensed under Unicode-3.0 alone. `foldhash`, which the factory runner's YAML reader uses, is licensed under Zlib. `borrow-or-share`, which the JSON Schema validator of the factory's prompts check uses through `fluent-uri`, is licensed under MIT-0, which is MIT without the condition to include the copyright and permission notice in copies. |
| Bans | Two versions of one crate appear anywhere in the graph, including development and build dependencies, unless the policy lists the extra version as an [allowed duplicate](#allowed-duplicate-versions). A dependency also fails when it uses the version requirement `*`. Path dependencies between unpublished crates are exempt from the wildcard rule. |
| Sources | It comes from a registry other than crates.io, or from a Git repository. A published crates.io version never changes. |
| Advisories | The [RustSec advisory database](https://github.com/rustsec/advisory-db) lists a vulnerability for it, marks it unmaintained or unsound, or its version is yanked. |

The advisory check reads the database already on disk and never downloads it. The task prints the commit of the database it read, so each run records which advisories it checked. cargo-deny rejects a database downloaded more than 90 days ago.

The DevOps experiment reads local VSIX archives with `zip`. Its DEFLATE backend, `zlib-rs`, also uses the existing Zlib allowance. Its Git transport compresses pack objects with `flate2`, which `zip` and `xtask` already use.

## Allowed duplicate versions

Each extra version of a crate is one more crate to review and update, so the bans check rejects a second version. The `skip` list in the `[bans]` table of [deny.toml](../deny.toml) allows a few exact older versions beside a newer version of the same crate. Each entry names one crate at one version, so any other version of that crate, and a second version of any other crate, still fails the check. This section is the one place that explains each entry.

Version 0.9 of the [shuttle](https://docs.rs/shuttle) test scheduler and version 0.31 of the [stateright](https://docs.rs/stateright) model checker use different versions of `rand`. Shuttle is a development dependency for the [state store's linearizability tests](design/state-store.md#tests). The [executable runner model](factory/README.md#reference-models-and-generated-tests) uses stateright; no emulator crate depends on that model. The property tests use `rand` 0.10 through `proptest`. These releases cannot share one version. Version 0.17 of [ring](https://docs.rs/ring), a cryptography library, requires the last version below. ring declares `windows-sys` ^0.52 as a dependency only for 64-bit Arm Windows targets, and the bans check looks at the dependencies for every target, so a graph that includes ring has both 0.52 and 0.61.

| Allowed version | Required by | Newer version beside it |
|---|---|---|
| `rand` 0.8.8 | shuttle requires `rand` ^0.8.6. | `rand` 0.10 |
| `rand` 0.9.5 | stateright requires `rand` ^0.9. | `rand` 0.10 |
| `rand_chacha` 0.3.1 | shuttle's `rand` 0.8 requires `rand_chacha` ^0.3. | `rand_chacha` 0.9, used by stateright's `rand` 0.9 |
| `rand_core` 0.6.4 | shuttle requires `rand_core` ^0.6.4. | `rand_core` 0.10 |
| `rand_core` 0.9.5 | stateright's `rand` 0.9 requires `rand_core` ^0.9. | `rand_core` 0.10 |
| `getrandom` 0.2.17 | `rand_core` 0.6 and `ring` require `getrandom` ^0.2. | `getrandom` 0.4, also used by `zip` |
| `getrandom` 0.3.4 | `rand_core` 0.9 requires `getrandom` ^0.3. | `getrandom` 0.4 |
| `r-efi` 5.3.0 | `getrandom` 0.3 requires `r-efi` ^5.1 on UEFI. | `r-efi` 7, used by `getrandom` 0.4 |
| `windows-sys` 0.59.0 | shuttle requires `corosensei` ^0.3.1, which requires `windows-sys` ^0.59.0 on Windows. | `windows-sys` 0.61 |
| `windows-sys` 0.52.0 | ring requires `windows-sys` ^0.52 on 64-bit Arm Windows. | `windows-sys` 0.61 |

stateright requires one more older version.

| Allowed version | Required by | Newer version beside it |
|---|---|---|
| `hashbrown` 0.14.5 | stateright requires `dashmap` ^6, which requires `hashbrown` ^0.14. | `hashbrown` 0.17, which the factory runner's YAML reader uses through `hashlink` |

Version 0.6 of [boon](https://docs.rs/boon), the JSON Schema validator that the factory's checks use, requires one more older version. `factory-plugin-checks`, `factory-schemas`, and `factory-runner` use boon, and no emulator crate depends on them. Version 0.6.1 is the newest release of boon, and it requires `base64` ^0.22, which does not accept `base64` 0.23. `azure-double-tls` reads certificates with `pem` 4, and `pem` 4 requires `base64` ^0.23.

| Allowed version | Required by | Newer version beside it |
|---|---|---|
| `base64` 0.22.1 | boon 0.6.1 requires `base64` ^0.22. | `base64` 0.23, which `pem` 4 requires through `azure-double-tls` |

Version 9.9 of [zip](https://docs.rs/zip), which the DevOps experiment uses to read VSIX archives, requires one more older version. `zip` requires `zeroize` with its `derive` feature, and the newest `zeroize_derive`, 1.5.0, requires `syn` ^2. No newer release of `zip` or `zeroize_derive` accepts `syn` 3, which the rest of the graph uses.

| Allowed version | Required by | Newer version beside it |
|---|---|---|
| `syn` 2.0.119 | `zip` 9.9.0 requires `zeroize` with `derive`, which requires `zeroize_derive` 1.5.0, which requires `syn` ^2. | `syn` 3, which `serde_derive` and the `icu` crates that boon requires through `idna` use |

Allow a duplicate only when no newer version of the crate that needs it accepts the version the rest of the graph uses. To add an entry:

1. Run `cargo tree --locked --duplicates --target all` to see each duplicated crate and the crates that require each version.
2. Add `"<name>@<version>"` to the `skip` list, and add a row with the chain of requirements that needs it to the table for the crate that needs it.
3. Add the version to the [allowed-duplicates](../tests/deny-fixtures/allowed-duplicates) fixture, and run `cargo xtask deny` and the [tests](#test-the-check).
4. Remove the entry and its row when the crate that needs the older version moves to the newer one.

The allowed-duplicates fixture depends on each allowed version and the newer version beside it, and the check passes:

```console
$ cargo xtask deny --manifest-path tests/deny-fixtures/allowed-duplicates/Cargo.toml
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.02s
     Running `target/debug/xtask deny --manifest-path tests/deny-fixtures/allowed-duplicates/Cargo.toml`
warning[license-not-encountered]: license was not encountered
   ┌─ /tmp/work/deny.toml:27:6
   │
27 │     "Apache-2.0",
   │      ━━━━━━━━━━ unmatched license allowance

warning[license-not-encountered]: license was not encountered
   ┌─ /tmp/work/deny.toml:37:6
   │
37 │     "MIT-0",
   │      ━━━━━ unmatched license allowance

warning[license-not-encountered]: license was not encountered
   ┌─ /tmp/work/deny.toml:30:6
   │
30 │     "Unicode-3.0",
   │      ━━━━━━━━━━━ unmatched license allowance

warning[license-not-encountered]: license was not encountered
   ┌─ /tmp/work/deny.toml:33:6
   │
33 │     "Zlib",
   │      ━━━━ unmatched license allowance

advisories ok, bans ok, licenses ok, sources ok
Advisory database commit: 9af89d8dc6de67777f9d58b78106c8add835ea2b
$ echo "exit $?"
exit 0
```

## Run the check

The `deny` task runs `cargo deny check licenses bans sources advisories` against the policy in [deny.toml](../deny.toml) and prints the commit of the advisory database the check read. If a fetch changes the database during the check, the task runs the check again. The task and its tests need [cargo-deny](https://github.com/EmbarkStudios/cargo-deny) and Git.

The task never downloads anything, so prepare the workspace before the first run:

1. Run `cargo install cargo-deny --version 0.22.3 --locked`. Afterwards, `cargo deny --version` prints `cargo-deny 0.22.3`. Use the version pinned in [xtask/ci/prepare.sh](../xtask/ci/prepare.sh), and change both together.
2. Run `cargo deny fetch db` to download the [RustSec advisory database](https://github.com/rustsec/advisory-db). The command exits with status 0.
3. Run `cargo fetch --locked` to download every crate in `Cargo.lock`, including crates built only for other platforms. The command exits with status 0.

Run step 2 again when the task reports the database as stale or missing.

The `xtask` alias in [.cargo/config.toml](../.cargo/config.toml) runs `cargo run --package xtask`, and that Cargo builds the task before the task can pass `--offline` to cargo-deny. To keep the build offline as well, run the task in a prepared workspace through Cargo's offline flags:

```shell
cargo run --offline --locked --package xtask -- deny
```

Add `--manifest-path <path to Cargo.toml>` after `deny` to check another manifest's dependency graph against the same policy. The task runs cargo-deny in that manifest's directory, so the Cargo configuration beside the manifest applies. The tests use this option to run the task on fixtures in `tests/deny-fixtures` that break the policy.

Run the task from the repository root. When every crate passes, it prints the advisory database commit and one result per check, and exits with status 0:

```console
$ cargo xtask deny
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.02s
     Running `target/debug/xtask deny`
Advisory database commit: 9af89d8dc6de67777f9d58b78106c8add835ea2b
advisories ok, bans ok, licenses ok, sources ok
$ echo "exit $?"
exit 0
```

`--manifest-path` checks another manifest against the same policy. When a crate breaks the policy, cargo-deny names the crate, the rule, and the path that brought the crate in. The summary marks the failing check, and the task exits with status 1. This run checks a test fixture whose dependency uses the GPL-3.0 license:

```console
$ cargo xtask deny --manifest-path tests/deny-fixtures/disallowed-license/Cargo.toml
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.02s
     Running `target/debug/xtask deny --manifest-path tests/deny-fixtures/disallowed-license/Cargo.toml`
Advisory database commit: 9af89d8dc6de67777f9d58b78106c8add835ea2b
error[rejected]: failed to satisfy license requirements
  ┌─ /tmp/work/tests/deny-fixtures/disallowed-license/gpl-dependency/Cargo.toml:6:12
  │
6 │ license = "GPL-3.0-only"
  │            ━━━━━━━━━━━━
  │            │
  │            rejected: license is not explicitly allowed
  │
  ├ GPL-3.0-only - GNU General Public License v3.0 only:
  ├   - OSI approved
  ├   - FSF Free/Libre
  ├   - Copyleft
  ├ gpl-dependency v0.1.0
    └── disallowed-license v0.1.0

warning[license-not-encountered]: license was not encountered
   ┌─ /tmp/work/deny.toml:27:6
   │
27 │     "Apache-2.0",
   │      ━━━━━━━━━━ unmatched license allowance

warning[license-not-encountered]: license was not encountered
   ┌─ /tmp/work/deny.toml:37:6
   │
37 │     "MIT-0",
   │      ━━━━━ unmatched license allowance

warning[license-not-encountered]: license was not encountered
   ┌─ /tmp/work/deny.toml:30:6
   │
30 │     "Unicode-3.0",
   │      ━━━━━━━━━━━ unmatched license allowance

warning[license-not-encountered]: license was not encountered
   ┌─ /tmp/work/deny.toml:33:6
   │
33 │     "Zlib",
   │      ━━━━ unmatched license allowance

advisories ok, bans ok, licenses FAILED, sources ok
cargo deny check failed with exit status: 4
$ echo "exit $?"
exit 1
```

When the advisory database is missing, the task stops before the check and asks you to run `cargo deny fetch db`.

## Fix a failing check

The summary line marks the failing check, as in `licenses FAILED`. This table says how to fix each failure, and when to change `deny.toml` instead. Submit a change to `deny.toml` as [change the policy](#change-the-policy) describes.

| Failing check | Fix | Change `deny.toml` instead when |
|---|---|---|
| `licenses` | Use a crate, or a version of it, whose license the allowed licenses satisfy. | The dependency is needed and its license is permissive. Allow the license in the pull request that adds the dependency, with a comment naming that dependency. |
| `sources` | Depend on a published crates.io version instead of a Git repository or another registry. | Never. Every crate comes from crates.io, where a published version never changes. |
| `advisories` | Update to a version that the advisory lists as fixed, or to one that isn't yanked. If no such version exists, replace the crate. | The advisory can't affect how Azure Double uses the crate. Add its ID to `ignore` in the `[advisories]` table, with a comment that says why. |
| `bans`, two versions | Update the dependencies that bring in the older version so they agree on one. `cargo tree --duplicates` shows the paths that bring in each version. | No released versions agree. Add the older version to `skip` in the `[bans]` table, with a comment naming the dependency that needs it. |
| `bans`, wildcard | Give the dependency a version requirement. | Never. A `*` requirement accepts any future release. |

## Test the check

The tests in [xtask/tests/deny.rs](../xtask/tests/deny.rs) run the task on the workspace and on fixtures in [tests/deny-fixtures](../tests/deny-fixtures), one for each way a crate can break the policy. Two fixtures test the [allowed duplicate versions](#allowed-duplicate-versions): one with each allowed pair passes, and one with an unlisted older `rand` fails with a duplicate error that names `rand`. Each run gets a new directory under the system temporary directory, with its own Cargo home and a small advisory database and index built by the test, so the results don't depend on the database on your machine. Each fixture run copies `tests/deny-fixtures` into that directory and checks its copy of the fixture.

The workspace test copies every crate in `Cargo.lock` into its Cargo home with `cargo vendor`, so it needs the crates that `cargo fetch --locked` downloads. To check the workspace against the current advisory database, run the `deny` task.

Cargo and cargo-deny read `.cargo/config.toml` in every directory above the one they run in, so a file there can point crates.io at a mirror the test didn't build. When a directory above a run holds a `.cargo/config.toml`, the test fails with a message that names the file. Move the temporary directory with `TMPDIR`, or `TMP` on Windows, or move the checkout, so that no such file sits above it.

```console
$ cargo test --locked -p xtask --test deny
    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.58s
     Running tests/deny.rs (target/debug/build/xtask/5d8a803e6381f4b2/out/deny-5d8a803e6381f4b2)

running 17 tests
test deny_reports_missing_advisory_database ... ok
test deny_rejects_alternate_registry ... ok
test deny_rejects_git_source ... ok
test deny_rejects_advisory ... ok
test deny_allows_listed_duplicate_versions ... ok
test deny_rejects_disallowed_license ... ok
test deny_rejects_wildcard ... ok
test deny_rejects_unlisted_duplicate_version ... ok
test deny_accepts_relative_manifest_path ... ok
test deny_checks_optional_features ... ok
test deny_rejects_transitive_advisory ... ok
test deny_rejects_duplicate_versions ... ok
test deny_rejects_yanked_version ... ok
test deny_prints_the_commit_its_check_read_after_a_refresh ... ok
test deny_stops_when_the_database_changes_during_every_check ... ok
test overlapping_runs_of_one_fixture_both_complete ... ok
test deny_passes_on_workspace ... ok

test result: ok. 17 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.21s

$ echo "exit $?"
exit 0
```

## Release notices

A release carries the license and notice texts of the third-party code it ships in [THIRD-PARTY-NOTICES.txt](../THIRD-PARTY-NOTICES.txt). MIT, BSD, ISC, and Apache-2.0 all ask that copies of the code keep the copyright and license text, and Apache-2.0 also asks that copies keep the crate's NOTICE file. `cargo xtask notices` writes the file, and `cargo xtask ci` checks that it is current.

The file lists the crates that any build of `cargo xtask package` links, which includes the release executables. Those are the third-party crates that a package in `PACKAGES` in [xtask/src/release.rs](../xtask/src/release.rs) reaches through normal dependencies when built for a target in `BUILD_TARGETS` there, as `cargo tree --edges normal,no-proc-macro` reports them. Build dependencies and procedural macros run only while compiling, and development dependencies never reach a release, so the file leaves them out, along with the crates only they use. `BUILD_TARGETS` holds every target that `cargo xtask package` builds, so the notices cover each crate that at least one of its builds links. `STATIC_TARGETS` holds the targets whose builds a release ships, all of them but the local target. Every task that builds or describes a release reads these lists. Each entry names the crate, its version, the SPDX license expression it declares, and its repository, then copies each `LICENSE*`, `LICENCE*`, `COPYING*`, `COPYRIGHT*`, `NOTICE*`, and `UNLICENSE*` file, and each file whose name ends in `-LICENSE` or `-LICENCE`, such as `MIT-LICENSE`, from the crate's published source, and its `license-file`. A crate can also ship the license of some of its code or data beside it, as `regex-syntax` does for its Unicode tables, so the entry copies files with those names from the crate's subfolders too, each under its path in the crate. That search leaves out hidden folders, folders named `benches`, `examples`, `fixtures`, `target`, `test`, `testdata`, or `tests`, folders that hold another package's `Cargo.toml`, and `.rs` files. A file in a subfolder doesn't count as the crate's own license text: a crate with none at its root and no `license-file` still needs an override. The task changes a copied text only by converting line endings to LF and dropping trailing whitespace and blank lines at its start and end, so the file is the same on every platform and passes `git diff --check`.

The file starts with the notices of the portal's web assets, which aren't Rust crates. They come from [portal/THIRD-PARTY-NOTICES.txt](../portal/THIRD-PARTY-NOTICES.txt), so edit them there. The copyright file of musl comes next, because both static Linux executables, which [cargo xtask package](xtask.md#cargo-xtask-package) builds, link the musl C library. Each links the copy of musl that its Rust target ships, and [xtask/ci/prepare.sh](../xtask/ci/prepare.sh) builds the same musl version for its headers. [xtask/src/notices/musl-COPYRIGHT.txt](../xtask/src/notices/musl-COPYRIGHT.txt) holds that version's copyright file, unchanged from its release source. Replace it when the version changes. The generated section follows, starting at the line `Rust crates (generated by cargo xtask notices)`. The task writes the same text to `portal/dist/notices.txt`, which the executable embeds and the portal serves, so don't edit either output by hand.

| The check fails when | Fix |
|---|---|
| `THIRD-PARTY-NOTICES.txt` or `portal/dist/notices.txt` is missing or stale. The message names each file, each crate entry that was added, removed, or changed, and `portal/THIRD-PARTY-NOTICES.txt` when its notices changed. | Run `cargo xtask notices` and commit both files. |
| `portal/THIRD-PARTY-NOTICES.txt` is missing. | Restore it. Every release ships the portal's web assets, so their notices must be present. |
| A shipped crate has no license text. The message names the crate and its version. | Find the license text the crate's authors published, usually in its repository at the matching release tag. Add a reviewed `[[override]]` entry to `THIRD-PARTY-NOTICES.overrides.toml` in the repository root with `name`, `version`, `source` (the URL of the text), and `text`. The task never skips a crate silently. |
| An override names a crate version that now ships its own text, or that no release ships. | Remove the override. A new version of the crate needs its own reviewed entry. |

```toml
[[override]]
name = "example-crate"
version = "1.2.3"
source = "https://github.com/example/example-crate/blob/v1.2.3/LICENSE"
text = """
MIT License

Copyright (c) The example-crate authors
...
"""
```

## Windows factory programs

[cargo xtask factory-windows](xtask.md#cargo-xtask-factory-windows) builds the factory programs for `x86_64-pc-windows-gnu`, and each executable links three pieces of third-party runtime code statically that no crate brings in: the MinGW-w64 runtime (the C start-up code, `libmingw32`, `libmingwex`, and the import libraries such as `libmsvcrt`), winpthreads (`libpthread`), and GCC's `libgcc` and `libgcc_eh`. The dev container image installs them from Rust's `rust-mingw` component, as [the dev container page](dev-container.md#build-the-factory-programs-for-windows) describes, and copies no DLL. The MinGW-w64 runtime license and the winpthreads license ask that a binary copy keep their copyright and license texts. `libgcc` is under the GNU General Public License version 3 with the GCC Runtime Library Exception. The exception lets you ship a program that links `libgcc` under terms of your choice, consistent with the licenses of the program's other code, because rustc and LLVM, which aren't based on GCC, compile the program.

The executables also link every third-party crate their packages reach through normal dependencies on that target, whose licenses ask the same of a copy. The task writes `THIRD-PARTY-NOTICES.txt` beside the executables. It starts with the three runtime texts, unchanged from their sources except for trailing whitespace: [xtask/src/notices/mingw-w64-runtime-COPYING.txt](../xtask/src/notices/mingw-w64-runtime-COPYING.txt) is `COPYING.MinGW-w64-runtime/COPYING.MinGW-w64-runtime.txt`, and [xtask/src/notices/winpthreads-COPYING.txt](../xtask/src/notices/winpthreads-COPYING.txt) is `mingw-w64-libraries/winpthreads/COPYING`, both from the [mingw-w64](https://github.com/mingw-w64/mingw-w64) tag `v12.0.0`; [xtask/src/notices/gcc-COPYING.RUNTIME.txt](../xtask/src/notices/gcc-COPYING.RUNTIME.txt) is `COPYING.RUNTIME` from GCC 14.2.0. Rust's [install-mingw.sh](https://github.com/rust-lang/rust/blob/1.100.1/src/ci/scripts/install-mingw.sh) for the pinned toolchain installs that MinGW-w64 build, `x86_64-14.2.0-release-posix-seh-msvcrt-rt_v12-rev2`. When the toolchain moves to another MinGW-w64 or GCC version, replace the texts from that version's source. A section of crate entries follows. The task generates it the way [release notices](#release-notices) are generated, as `cargo xtask notices --package` and `--target` do, for the three factory packages on `x86_64-pc-windows-gnu`. It fails when a linked crate ships no license text and has no override. Keep the notices file with the programs when you copy them to another machine.

## Update dependencies

Dependabot proposes new versions of the crates the workspace depends on in pull requests. CI runs `cargo xtask deny` in its `cargo xtask lint` job on each proposal. When a Dependabot pull request fails `cargo xtask deny`, fix it as the [failing check table](#fix-a-failing-check) describes, or close it and say why in a comment. [Continuous integration](continuous-integration.md) describes its schedule.

## Change the policy

Submit a change to `deny.toml` in its own pull request. The exception is a newly allowed license: add it in the pull request that adds the dependency needing it, with a comment beside it naming that dependency.
