# Development tasks

`cargo xtask` runs the repository's development tasks. The alias in [.cargo/config.toml](../.cargo/config.toml) runs the [xtask](../xtask) crate, so the tasks need no extra install. This page has one section for each task.

## Run a task

Run `cargo xtask <task>` from the repository root. Without a task name, `cargo xtask` prints the list of tasks and exits with status 1:

```console
$ cargo xtask
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.03s
     Running `target/debug/xtask`
Usage: cargo xtask <task>

Tasks:
  ai-scan        Run AI-Scan on every portal page in each theme; needs Node.js,
                 the portal's npm packages, and PORTAL_BROWSER
  artifact-check Install the release in a clean Azure Linux 4 container with
                 Podman and check the CLI and each listener, and check
                 every file against SHA256SUMS. It runs the Linux build
                 for the engine's architecture.
                 --dir <directory>, --version <version>
  bench          Time the startup and requests of an optimized azure-double
                 and the state store's operations, and print a summary.
                 --exe <path> times another build, --samples <count> sets
                 the samples per measurement (default 100)
  ci             Run every check that continuous integration runs, in order,
                 and name each step that fails
  deny           Check dependency licenses, bans, sources, and advisories
                 against deny.toml and print the advisory database commit.
                 --manifest-path <Cargo.toml> checks another manifest
  dev-container-pins [<file>]
                 Check that the version pins in .devcontainer/Containerfile,
                 or in <file>, and the release workflow's container match
                 the files CI reads them from
  flags [<root>] Check the feature flags against the workspace version and
                 the code that reads them, in this workspace or the one at
                 <root>; docs/design/feature-flags.md has the rules
  guide-check    Run each command in docs/getting-started.md, or in the given
                 guide, on a fresh Azure Linux 4 machine with Podman, and check
                 its output against the guide
  image [--dir <directory>]
                 Build the container image around the static Linux executable
                 for the engine's architecture, from the checked archive in
                 target/package or <directory>, save it as a gzip-compressed
                 docker-archive there, and add it to SHA256SUMS
  lint [--staged]
                 Run the lint steps of ci, which build no executable and run
                 no test: fmt, clippy, doc, lint-fixtures, lint-map, content,
                 and deny. --staged runs only the content rules, on the files
                 staged for the next commit
  lint-content [--staged]
                 Check that text files end with a newline, the wording of the
                 documentation, and that each script is on the allowed list,
                 in the tracked files, or with --staged in the staged files
  lint-fixtures  Check that Clippy reports exactly the expected lints for each
                 fixture in tests/lint-fixtures
  lint-map [<file>]
                 Check that the guideline-to-lint map in the contribution-review
                 Rust reference, or in <file>, lists exactly the lints in
                 [workspace.lints] and that no link in the review checklist's
                 Source column also appears in the map's Source column
  notices        Write THIRD-PARTY-NOTICES.txt and portal/dist/notices.txt
                 from the portal's notices and the dependency graph.
                 --check fails when either committed file is stale
  package        Build the release installer, archive, and SHA256SUMS in
                 target/package, or in --out-dir <directory>.
                 --target aarch64-apple-darwin builds only the macOS archive
                 and SHA256SUMS, and --include <directory> --built-from
                 <commit> adds the other targets' files to the
                 x86_64-unknown-linux-musl build
  portal-assets  Build the static portal in portal/dist. --check builds it
                 and fails naming any file it adds, removes, or changes,
                 leaving portal/dist as it found it either way
  run            Manage one worktree's hermetic run (cargo xtask run for usage)
$ echo "exit $?"
exit 1
```

## cargo xtask ai-scan

This task checks every [portal](portal.md) page in the light, dark, and high contrast themes. It builds `azure-double` and runs the portal's `ai-scan.mjs`, which starts the portal on a free loopback port and uses Playwright and axe-core. It needs Node.js, the portal's npm packages, and `PORTAL_BROWSER` set to a Chromium-based browser such as Microsoft Edge. The [portal README](../portal/README.md#check-accessibility) describes the report and the review it leaves for a person.

The task prints the axe-core version and one line per page and theme. Each line counts the page's failures and names the checks that need manual review. When every page passes, the task exits with status 0. This run is shortened in the build output and between the first and last page:

```console
$ cargo xtask ai-scan
...
     Running `target/debug/xtask ai-scan`
...
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 9.24s
Portal accessibility check with axe-core 4.11.3
light /: 0 failures; needs review: color-contrast
...
high contrast /index.html: 0 failures; needs review: color-contrast
$ echo "exit $?"
exit 0
```

When a page has a violation, a page can't be opened, or the scanner reports an error, the task prints `AI-Scan check failed:` and exits with status 1.

The portal's scanner tests serve local fixtures with an image that has no alternative text and a page that returns an HTTP error. They require the `image-alt` violation in every theme and status 1 from the same summary check the command uses. A separate test starts `node ai-scan.mjs` with a missing browser and requires its process to exit with status 1 and record scanner errors.

## cargo xtask artifact-check

This task checks a release the way a user installs it. It runs the pinned Azure Linux 4 core image unchanged in a container with no network, no source tree, no compiler, no `tar` or `gzip`, and no container-engine socket, and adds a `dev` account with the home directory a new account gets. It copies in the files that [cargo xtask package](#cargo-xtask-package) wrote, installs them as the [install section of the CLI guide](cli.md#install-the-cli) describes, and checks the installed CLI and every listener that `azure-double start` runs. For a static Linux build, it then installs the files as root in a clean container of each image that [xtask/ci/distribution-images](../xtask/ci/distribution-images) pins by digest, also with no network, and checks that the CLI runs there. It runs the Linux build for the architecture of Podman's machine, `x86_64` or `aarch64`, which it reads from `podman info`. Each pinned image is a multi-architecture image, so Podman runs the variant for its own machine. The task checks the files of any other Linux build without running them. [xtask/src/artifact_check.rs](../xtask/src/artifact_check.rs) holds the Azure Linux 4 image digest and the checks.

The task reads the files from `target/package`, or from the directory after `--dir`. The files and the installed CLI must have the version of the `azure-double` package, or the version after `--version`, such as `--version 1.2.3`. `--version` checks a release whose version differs from the manifest's, such as a release checked again after the manifest moved to the next development version. The task runs Podman from `PATH`. It checks the files against `SHA256SUMS` before it looks for Podman, and stops when Podman isn't there. It pulls each image by digest only when Podman doesn't have it.

Before it runs any Podman command, the task checks the files against `SHA256SUMS`, and stops when they don't match. `SHA256SUMS` must list every other file in the directory, and only files of the version: the installer and the archive of each Linux build, and the archive of each other target in [xtask/src/release.rs](../xtask/src/release.rs) that the directory holds. A published release contains both static builds, for `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`. The task also accepts a single static build for the machine running Podman, and a local build has one build for `x86_64-unknown-linux-gnu`. One Linux build must be for the architecture of Podman's machine, and the task runs that one. Each file must have the SHA-256 that `SHA256SUMS` lists. Each archive must hold exactly the files that [cargo xtask package](#cargo-xtask-package) writes for its target, and the same `LICENSE` and `THIRD-PARTY-NOTICES.txt` as the archive of the build the task runs. Each installer must be, byte for byte, the installer that the package task writes for the files of its archive, so a build that the task doesn't run still installs the checked files. The task reads only the headers of each executable: its file signature and CPU field must name a 64-bit Mach-O file for arm64 for macOS, or an ELF file for the target's CPU, x86-64 or arm64, for Linux. For a static target, the ELF file must also be a complete static executable: its program headers lie in the file and include a loadable segment, it names no program interpreter, and its dynamic section, if it has one, lists no shared library. It doesn't run the macOS executable. Every tar header's checksum must match its bytes, as a standard `tar` reader requires. The container runs only the Linux build for its architecture, but the task copies every file into it, so the `archive` check covers them all. For each other Linux build, the task prints `skip <target>: the engine runs <architecture> containers, so the check reads these files without running them`.

`SHA256SUMS` may also list the container image of each static build, which [cargo xtask image](#cargo-xtask-image) writes. The task checks each image's contents against the executable of its build's archive, as that task describes. When the directory holds the image for the build the task runs, the task loads it and runs it after the distribution checks. It fails the `image-load` check when Podman already has an image named `localhost/azure-double:<version>`, so it never confuses another image with the release's.

Each check prints `ok <check>` or `FAILED <check>: <reason>`. The task runs every check even after one fails, and exits with status 1 when any check fails.

| Check | What it checks |
|---|---|
| `environment` | The checks run as `dev`, on the CPU of the build they run, as `uname -m` reports it, with only the loopback network interface, no compiler, `tar`, or `gzip`, no Unix socket under `/run`, and no `azure-double` installed |
| `archive` | `sha256sum --check --strict SHA256SUMS` passes in the container |
| `install-refused` | With `~/.local/bin` not on `PATH`, the installer exits with status 1, names the directory, and installs nothing |
| `install` | In one login shell, `sh <installer>` installs into `~/.local`, then `azure-double --version` runs from `~/.local/bin` with no other step |
| `install-damaged` | The installer run from standard input, and the installer without its last 100 bytes, each exit with status 1, say why, and leave the installed `azure-double` byte for byte as it was |
| `install-root` | As root, the installer installs into `/usr/local`, and `azure-double` runs from `/usr/local/bin` |
| `version`, `help`, `unknown-command` | `--version`, `--help`, and an unknown command print what the [CLI guide](cli.md) documents and exit with status 0, 0, and 2 |
| `headless` | With standard input closed and no terminal, the CLI exits within 5 seconds and writes no ANSI escape codes, also with `NO_COLOR=1` |
| `portal` | `azure-double portal start --port 0` serves the portal page on `127.0.0.1` only and exits with status 0 after SIGINT |
| `start` | `azure-double start --output json` advertises the portal at `127.0.0.1` and the four services at `localhost`, and each advertised endpoint answers as the [CLI guide](cli.md#start-azure-double) documents. The portal serves its page, `/api/status`, and `/notices.txt` with the installed notices. Each service answers a path that no provider serves with the `501` `NotImplemented` error that the [provider guide](providers.md#matching-order) documents. Every listener binds to `127.0.0.1` only, and the command exits with status 0 after SIGINT |
| `image-load` | `podman load` reads the checked bytes of the image from standard input, and `podman image inspect` reports the image ID of the file's configuration, the build's architecture, Linux, and the user `65532:65532` |
| `image-start` | The image's default command runs with `--read-only` and `--network none`. `/api/status` reports ready with the release version, each service port answers a path that no provider serves with `501`, sent from inside the container, and `/proc/net/tcp` shows each one listening on every address in the container, which `--publish` needs |
| `image-version` | `azure-double --version` in the container prints the release version |
| `image-user` | Process 1 runs with user and group IDs 65532, not as root |
| `image-read-only` | `/proc/self/mounts` mounts `/` with `ro`, a write to it fails with `Read-only file system`, and `azure-double certificate export` creates `/tmp/azure-double`, owned by the image's user with mode `700` |
| One per distribution image | One check for each image in `xtask/ci/distribution-images`, named for its repository and tag, such as `ubuntu:22.04`. In a container of the image, `uname -m` names the CPU of the build, the installer installs into `/usr/local` as root, `azure-double --version` prints the version, and `azure-double start --output json` prints its readiness line, answers `azure-double service show`, and exits with status 0 after SIGINT |

The distribution checks run only for a static build. For a local build, the task prints `skip <check>: x86_64-unknown-linux-gnu links the C library of the machine that built it` for each one instead, because that build needs a GNU C library at least as new as the newest `GLIBC_` version its executable requires, which depends on the machine that built it.

The `start` check also prints `cold-start-ms <milliseconds>`: the time from launching `azure-double start` to its readiness line, which it prints once every listener accepts connections. The number is a measurement, and no check compares it with a limit.

The task records each container in `target/hermetic/<run>/manifest.json` before creating it, labels it `org.azure.double.run=<run>`, and removes exactly those containers when the checks end, whether they pass or fail. It records the release image it loads in the manifest too, and removes it after the containers with `podman rmi` and no `--force`. It removes no other image, and `--no-prune` keeps the layers the image shares with others. Two runs of the same version on the same Podman can still meet on the image's name, since both check the name before they load it, so don't run them at the same time. If a run stops before cleanup, remove what it left with `podman rm --force double-<run>-image` and `podman rmi --no-prune localhost/azure-double:<version>`. `cargo xtask ci` doesn't run this task, since a CI step needs no container engine.

This run checks the arm64 files of a release, in `target/package-arm64`, on an arm64 machine:

```console
$ cargo xtask artifact-check --dir target/package-arm64
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.51s
     Running `target/debug/xtask artifact-check --dir target/package-arm64`
run c0e45d157e3add39
engine podman
arch aarch64
image mcr.microsoft.com/azurelinux/core@sha256:a240a9f782f535099cbf4d60d0e5876914c225d17d5953928cd0b32e826644d5
sha256 55906effb976ebfa78e7d7dc8ca59db672e923474367d7a317e6e45562c82488  azure-double-0.1.0-aarch64-unknown-linux-musl-install.sh
sha256 7892812b48d5fb12c5a716c6f33308b7307d3df72cdaeb5a2b8b39097604b4f6  azure-double-0.1.0-aarch64-unknown-linux-musl.tar.gz
ok environment
ok archive
ok install-refused
ok install
ok install-damaged
ok install-root
ok version
ok help
ok unknown-command
ok headless
ok portal
cold-start-ms 15
ok start
ok ubuntu:22.04
ok debian:12
ok alpine:3.25
$ echo "exit $?"
exit 0
```

The [artifact tests](../xtask/tests/artifact.rs) build a release and run this task with Podman, and fail when Podman isn't on `PATH`. They build the static files for the host's architecture, with `--target x86_64-unknown-linux-musl` or `--target aarch64-unknown-linux-musl`, and need musl's C compiler, which `bash xtask/ci/prepare.sh musl` installs. One of them, `artifact_check_with_podman`, also builds the host's container image with [cargo xtask image](#cargo-xtask-image), checks that the task refuses to write it twice and leaves no image in Podman, and checks that `artifact-check` passes the image checks and removes the image it loaded. Another, `static_build_with_musl`, runs no container. It checks with `readelf` that the static executable is for the host's CPU, names no interpreter, and needs no library. It runs the installer as the test's account, which must not be root, checks that it installs the archive's executable, and runs it. Run it alone with `cargo test --locked -p xtask --features engine --test artifact static_build_with_musl`. One of them builds a local `x86_64-unknown-linux-gnu` release and checks that the task skips the other distributions for it. One of them also packs a stand-in macOS archive with GNU `tar`, around a file with an arm64 Mach-O header, and builds the arm64 Linux files around a stand-in arm64 executable, with a stand-in for Cargo that reports it. It adds them with `cargo xtask package --include <directory> --built-from <commit>`, and checks the result with `--version` while a stand-in for Cargo reports the next version as the manifest's. That test needs a working tree that matches `HEAD`. The tests that build the local target or use `--include` compile only on x86-64. They build only with the `engine` feature of `xtask`. CI runs them in its `runtime (release artifacts)` job on an x86-64 runner, and in its `runtime (release artifacts, arm64)` job on an arm64 runner. Each job prepares an Azure Linux 4 container for its runner's architecture with [xtask/ci/prepare.sh](../xtask/ci/prepare.sh) like the `cargo xtask` jobs, adds its `musl` step, and checks each cached crate archive against its `Cargo.lock` checksum. It pulls the pinned images, then runs the tests offline in that container with no network, as `dev`. The container has the Podman remote client, and reaches the runner's Podman through a socket. `artifact-check` runs its checks in the pinned images with no network:

```shell
cargo test --locked -p xtask --features engine --test artifact
```

## cargo xtask bench

This task is a measurement tool. It builds `azure-double` with the release profile for the host, and times how fast it starts and answers requests. It also times the [state store](design/state-store.md)'s operations. It takes each measurement the number of times `--samples` sets, 100 by default, and prints one row per measurement with the median, the 90th percentile, the minimum, and the maximum. It doesn't compare a timing with a budget. It exits with status 1 only when a measurement can't be taken, and never because a measurement is slow. A measurement can't be taken when the executable doesn't start, or doesn't print a ready line that ends with a line terminator and lists its listeners within 10 seconds; when importing a fictional tenant fails; when a request gets no complete response within 10 seconds, or gets an incomplete response or an unexpected status; when the release build or the benchmark's build fails; or when the store benchmark fails a check of its results, exits with an error, or prints other rows than one of each per sample.

| Measurement | What it times |
|---|---|
| `startup: ready line` | Starting `azure-double start --output json` with each default listener's port set to `0`, until its whole ready line, with the line terminator, arrives |
| `startup: first response` | The same start, through parsing the ready line and sending `GET /api/status`, until the portal closes the connection after its response, which answers 200 |
| `request: portal status` | `GET /api/status` on the portal, which answers 200 |
| `request: authority OpenID configuration` | `GET /<tenant>/v2.0/.well-known/openid-configuration` on the authority for a fictional tenant the task imports first, which answers 200 |
| `request: authority signing keys` | `GET /<tenant>/discovery/v2.0/keys` on the authority for that tenant, after one untimed request for the same keys, which answers 200 |
| `request: Graph without a token` | `GET /v1.0/users` on [Microsoft Graph](https://learn.microsoft.com/en-us/graph/overview) without a token, which answers 401 |
| `request: Key Vault without a token` | `GET /secrets/sample-secret?api-version=7.5` on [Azure Key Vault](https://learn.microsoft.com/en-us/azure/key-vault/general/overview) without a token, which answers 401 |
| `request: Resource Manager without a route` | `GET /` on [Azure Resource Manager](https://learn.microsoft.com/en-us/azure/azure-resource-manager/management/overview), which no provider routes, so it answers 501 |
| `request: authority signing keys, first for a new tenant` | The first `GET /<tenant>/discovery/v2.0/keys` for a fictional tenant the task imports just before it, which answers 200 |
| `store: put` | One write to a store holding 1,000 entries of 1 KiB |
| `store: get` | One read from that store |
| `store: snapshot` | Taking a snapshot of that store |
| `store: restore after one write` | Restoring that snapshot after one write |
| `store: reset` | Emptying the store of its 1,000 entries |

Each request opens a new connection on loopback and sends `Connection: close`. A timed request includes connecting, sending the request, and reading the whole response until the listener closes the connection, and the time ends at that close. The task accepts a response only when it is complete: its body is as long as its `Content-Length` declares, or ends with the last chunk of a chunked body, any trailer fields, and the empty line after them, with nothing after that line, or the response declares neither and ends when the connection closes. The task also checks the status, so a row never times an incomplete response or an error the request wasn't meant to get. A request that gets no complete response in 10 seconds fails the task. The startup rows start a new process for each sample. Both startup rows start their time as the task starts the process. The ready line row ends when the ready line's terminator arrives, so it excludes parsing the line's JSON. The first response row includes parsing that JSON to find the portal's port, connecting, and sending the request, and ends when the portal closes the connection. Neither row includes checking the response's framing and status after that close. The request rows share one running process, which takes one sample of each request in turn, so the slower first requests after the process starts fall in the first sample of every row, not only in the first row's samples. Before the first sample, the task requests the tenant's signing keys once without timing it, so whatever work the first request for a tenant's keys does, the `request: authority signing keys` row never includes it. The `request: authority signing keys, first for a new tenant` row runs in a process of its own and imports a new tenant before each sample. It times the first request for that tenant's keys, and doesn't show whether the executable creates the tenant's signing key during that request or earlier.

The store rows come from the `store` benchmark in [crates/azure-double-state/benches/store.rs](../crates/azure-double-state/benches/store.rs). `cargo bench --no-run` builds it with optimizations, and the task then runs it. The benchmark uses one store for the whole run. Each sample loads the 1,000 entries into it again before it times the five operations, so every sample after the first refills the store that the previous sample reset. Reset doesn't rewind the store's version counter, so the versions keep increasing from sample to sample. The benchmark drops the snapshot before it times the reset, so the reset frees the entries rather than leaving the snapshot holding them. The rows time the `Store` type in the benchmark's own process. They don't time a request to a running `azure-double`, so they don't show how long the packaged executable takes to reset or restore its state.

The benchmark checks each result outside the timed intervals: the put stores its value at the version it returns, the read returns the loaded value, the snapshot holds every entry with its value, the write before the restore changes its entry, the restore brings that entry back, and the reset leaves no entry. When a check fails, the benchmark exits with an error before it prints that sample's timings, and the task fails without printing a summary. The task also fails unless each sample prints the five rows once each, in the order of the table, and the benchmark prints exactly the number of samples it was asked for. A `--samples` count too large for the task to count its rows is an argument error, which the task reports before it builds or starts anything.

The timer is the platform's monotonic clock, read through Rust's `std::time::Instant`. Its resolution depends on the platform. On the Apple silicon machine that printed the following output, it advances in steps of about 42 ns, which is why readings such as 42 ns, 83 ns, and 125 ns repeat. A reading of 0 ns means that the operation finished within one step, not that it costs nothing.

To time another build, such as one from another branch, pass its executable with `--exe <path>`. On Linux, the host build links the GNU C library, while a release ships the static `x86_64-unknown-linux-musl` build. To time the executable that ships, pass the unpacked release's `bin/azure-double` with `--exe`. `--exe` changes only the startup and request rows. The store rows always come from the checkout the task runs in, whose store benchmark the task still builds. To compare the store rows of two revisions, run the task in a checkout of each.

The following output comes from a run on macOS 27 on an Apple silicon Mac, at the commit that added this output, with 20 samples after the release executable and the benchmark were already built. A first run also compiles them:

```console
$ cargo xtask bench --samples 20
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.03s
     Running `target/debug/xtask bench --samples 20`
    Finished `release` profile [optimized] target(s) in 0.05s
    Finished `bench` profile [optimized] target(s) in 0.04s
benchmark                                                samples     median        p90        min        max
startup: ready line                                           20    2.17 ms    3.04 ms    1.77 ms  106.79 ms
startup: first response                                       20    2.54 ms    3.50 ms    2.12 ms  107.60 ms
request: portal status                                        20   118.5 µs   204.4 µs    86.3 µs   278.0 µs
request: authority OpenID configuration                       20   142.1 µs   206.3 µs   102.2 µs   249.2 µs
request: authority signing keys                               20   142.9 µs   203.1 µs   102.0 µs   236.6 µs
request: Graph without a token                                20   146.0 µs   214.2 µs   102.1 µs   247.9 µs
request: Key Vault without a token                            20   159.6 µs   246.5 µs   105.8 µs   288.0 µs
request: Resource Manager without a route                     20   119.5 µs   172.3 µs    84.6 µs   196.1 µs
request: authority signing keys, first for a new tenant       20   39.52 ms   99.03 ms   13.09 ms  134.13 ms
store: put                                                    20     9.9 µs    10.5 µs     9.5 µs    12.7 µs
store: get                                                    20     125 ns     250 ns      83 ns     334 ns
store: snapshot                                               20      42 ns      42 ns       0 ns      83 ns
store: restore after one write                                20     5.6 µs     6.1 µs     5.3 µs     6.2 µs
store: reset                                                  20    37.9 µs    38.7 µs    37.4 µs    40.5 µs
$ echo "exit $?"
exit 0
```

Timings depend on the machine and on what else it runs, and one run's spread doesn't show whether two revisions differ. [Compare two revisions](#compare-two-revisions) describes how to compare them. Continuous integration doesn't run this task, because shared runners vary too much for their timings to compare.

The task's argument tests run with the other `xtask` tests. The tests that build `azure-double` or the optimized benchmark, or stand in for it, run only with the `bench` feature: `cargo test --locked -p xtask --features bench --test bench`. One runs the task end to end against a debug build and checks its 14 rows. Another reads the request log of the `azure-double` it times and checks that the tenant's signing keys were requested once, with status 200, before the first timed round. Another runs the benchmark with `--omit load`, `--omit put`, `--omit restore`, and `--omit reset`, which leave out that operation, and checks that each failed check ends the benchmark with status 1 and its error before any timing. The last gives the task a stand-in benchmark whose first sample succeeds and whose second fails, and checks that the task exits with status 1 and prints no summary.

### Compare two revisions

This comparison shows whether a change makes a row slower than the base revision. The [code instructions](../.github/instructions/code.instructions.md) ask for it when a change touches startup, a provider's request path, or the state store, and only a slowdown that it flags calls for a fix.

1. Use one idle machine, and keep it idle through every run. For a pull request, use an Azure Linux 4 environment with the pinned toolchain.
2. Run the task in a checkout of each revision, because `--exe` changes only the startup and request rows. Use the same options in every run.
3. Run the task five times in each checkout, alternating between them and starting with the base: base, change, base, change, and so on. Each run prints one median for each row.
4. Compare a row only when both revisions measure the same workload for it. Each checkout defines its own workloads, so the same command and row name can measure different work, such as when the change edits a benchmark's fixture or requests. Mark such a row as not comparable, say what differs, and flag no slowdown for it.
5. Flag a slowdown for a comparable row when each of the change's five medians is slower than each of the base's five medians. A single run of each revision, or the spread within one run, flags no slowdown.
6. Report the ten outputs in the order they ran, with both commit SHAs and the commands that produced them. When no row exercises the changed path, say so.

The comparison doesn't check a timing against a budget.

## cargo xtask ci

To run only the CLI and directory suites, see [Test the CLI](test-cli.md).

This task runs the standard CI suite, the checks listed in `STEPS` in [xtask/src/ci.rs](../xtask/src/ci.rs), in that order. The [CI workflow](../.github/workflows/ci.yml) runs the same task, so a local run checks what continuous integration checks. To add a check, add a step to `STEPS`. A CI step must run offline, need no container engine, and give the same result on each run. Set the step's `lint` field to `true` only when the step builds no executable, runs no test, and needs neither Node.js nor the portal's packages, because [cargo xtask lint](#cargo-xtask-lint) then runs it too.

The `portal-assets` step needs Node.js on `PATH` and the portal's locked packages installed first: run `npm ci --prefix portal` (or follow the [portal README](../portal/README.md#build-and-open-the-portal)) before the first `cargo xtask ci` run. When Node.js or `portal/node_modules` is missing, that step fails naming the missing prerequisite instead of being skipped.

Every step runs with `CARGO_BUILD_WARNINGS=deny`, so a compiler, Clippy, or rustdoc warning fails its step. The task runs every step even after one fails, so one run reports every failure. Before each step, it prints `==> <step>: <command>`. After the step's own output, it prints `ok <step>`, or `FAILED <step>: <exit status>`. To run one step alone, run the command it prints.

The suite includes both `portal-assets` and `notices`. When all eleven steps pass, the task exits with status 0. This output is shortened after the first step and before the summary:

```console
$ cargo xtask ci
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.03s
     Running `target/debug/xtask ci`
==> fmt: cargo fmt --all -- --check
ok fmt
...
==> deny: cargo xtask deny
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.03s
     Running `target/debug/xtask deny`
Advisory database commit: 9af89d8dc6de67777f9d58b78106c8add835ea2b
advisories ok, bans ok, licenses ok, sources ok
ok deny
==> portal-assets: cargo xtask portal-assets --check
ok portal-assets
...
$ echo "exit $?"
exit 0
```

When a step fails, the task still runs the rest, names each failed step on its last line, and exits with status 1. This run follows a change that adds a second space before `->` in `xtask/src/main.rs`, and it is shortened inside the formatting diff and after the failed step:

```console
$ cargo xtask ci
   Compiling xtask v0.1.0 (/tmp/work/xtask)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.38s
     Running `target/debug/xtask ci`
==> fmt: cargo fmt --all -- --check
Diff in /tmp/work/xtask/src/main.rs:27:
...
-fn main()  -> ExitCode {
+fn main() -> ExitCode {
     let mut args = env::args_os().skip(1);
     let task = args.next();
     let result = match task.as_ref().and_then(|task| task.to_str()) {
FAILED fmt: exit status: 1
...
==> deny: cargo xtask deny
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.03s
     Running `target/debug/xtask deny`
Advisory database commit: 9af89d8dc6de67777f9d58b78106c8add835ea2b
advisories ok, bans ok, licenses ok, sources ok
ok deny
...
$ echo "exit $?"
exit 1
```

The tests of the [isolated workspace checks](hermetic-runs.md#isolated-workspace-checks) check the run's containers, exit status, and cleanup, so they run only some steps. They set `DOUBLE_TEST_CI_STEPS` to step names separated by commas and run `cargo xtask ci --runtime podman`. The isolated run checks the names before it starts and passes them to the acceptance container as `cargo xtask ci --steps`, which runs only those steps, in suite order. Spaces around a name are ignored. It first prints how many it runs, and when one step passes it ends with `the 1 step passed`. A name that isn't a step or an empty name fails the task before it runs a step, and the error lists the step names. A value that isn't Unicode fails with `DOUBLE_TEST_CI_STEPS takes step names, and its value isn't Unicode`. Plain `cargo xtask ci` ignores the variable and runs the whole suite, so a shell that still has it set can't shorten an ordinary run. This output is shortened inside the `doc` step:

```console
$ cargo xtask ci --steps fmt,doc
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.56s
     Running `target/debug/xtask ci --steps fmt,doc`
Runs 2 of 11 steps.
==> fmt: cargo fmt --all -- --check
ok fmt
==> doc: cargo doc --workspace --no-deps --locked
...
ok doc
all 2 steps passed
$ DOUBLE_TEST_CI_STEPS=docs cargo xtask ci --runtime podman
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.03s
     Running `target/debug/xtask ci --runtime podman`
DOUBLE_TEST_CI_STEPS takes step names separated by commas, from fmt, build, test, clippy, doc, lint-fixtures, lint-map, content, deny, portal-assets, notices; not 'docs'
$ echo "exit $?"
exit 1
```

The suite doesn't run the real-engine lane, because the `hermetic_engine` test target needs Podman and the `engine` feature. The `clippy` step uses `--all-features`, so it still lints that target. The [hermetic runs page](hermetic-runs.md#check-cleanup-scope-with-podman) shows how to run the lane.

To run the same checks inside an isolated container, use `cargo xtask ci --runtime podman`, with `DOUBLE_TEST_CI_STEPS` unset so that it runs the whole suite. It provisions the pinned image and dependencies before running the check list without network access or host mounts. The [isolated workspace checks](hermetic-runs.md#isolated-workspace-checks) section describes this command.
## cargo xtask deny

This task checks every crate in `Cargo.lock` against the [dependency policy](dependency-policy.md) in [deny.toml](../deny.toml). To check another manifest against the same policy, add `--manifest-path <path to Cargo.toml>` after `deny`. The policy page shows its output and the tests that cover it. The task runs cargo-deny with `--color never`, because it reads cargo-deny's log. The output has no colors, even when `CARGO_TERM_COLOR` asks for them.

## cargo xtask dev-container-pins

The [dev container's Containerfile](../.devcontainer/Containerfile) repeats five pins, because a Containerfile can't read its base image or build arguments from another file. This task compares each copy with its source. The `FROM` image must match [xtask/ci/azure-linux-image](../xtask/ci/azure-linux-image), `RUST_TOOLCHAIN` must match `channel` in [rust-toolchain.toml](../rust-toolchain.toml), and `RUSTUP_VERSION`, `RUSTUP_SHA256`, and `CARGO_DENY_VERSION` must match the variables of the same names in [xtask/ci/prepare.sh](../xtask/ci/prepare.sh), which prepares the CI and release containers. The task also checks the `container` input of the [release workflow](../.github/workflows/release.yml) against xtask/ci/azure-linux-image, because that input can't read a file. CI's own jobs read the image from the file. To check an edited copy of the Containerfile, pass its path: `cargo xtask dev-container-pins <file>`.

When every pin matches, the task prints one `ok:` line with the number of Containerfile pins, confirms that the release image matches, and exits with status 0. Otherwise it prints one line for each pin that is missing or differs, naming the pin and both values, and exits with status 1. The `dev_container` tests run the task on the workspace's Containerfile, so a mismatch also fails the `test` step of `cargo xtask ci`.

## cargo xtask flags

This task checks the [feature flag](design/feature-flags.md) declaration in [crates/azure-double-flags](../crates/azure-double-flags) against the workspace version and the code that reads each flag. It runs every check that the design's [lifetime rule](design/feature-flags.md#the-lifetime-rule) and [stale references](design/feature-flags.md#stale-references) sections describe. To check another folder laid out like the workspace, pass its path: `cargo xtask flags <root>`. The task then reads the workspace version from `<root>/crates/azure-double/Cargo.toml` and the Rust sources under `<root>/crates`, and checks them against the declaration it was built with.

When every check passes, the task prints one `ok:` line and exits with status 0:

```console
$ cargo xtask flags
...
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 10.15s
     Running `target/debug/xtask flags`
ok: workspace version 0.1.0, declared flags: 1, flag reads: 0; no flag is at its remove-by version, and every read names a declared flag
```

Otherwise it prints one line for each finding and exits with status 1. In this run, `/tmp/flags-example/crates/azure-double/Cargo.toml` sets the version `1.0.0`, and `/tmp/flags-example/crates/azure-double/src/main.rs` reads a flag that the declaration doesn't have:

```console
$ cargo xtask flags /tmp/flags-example
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.11s
     Running `target/debug/xtask flags /tmp/flags-example`
flag test: the workspace version 1.0.0 is at or past its remove-by version 1.0.0, so remove the flag and the code it guards
crates/azure-double/src/main.rs:2: reads the flag preview, which FLAGS in crates/azure-double-flags doesn't declare
```

The `flags` tests run the task on the workspace, so a finding also fails the `test` step of `cargo xtask ci`.

## cargo xtask guide-check

This task runs the commands in a guide the way a reader runs them, and fails when a command fails or prints other output than the guide shows, so the guide can't drift from the product. Without an argument, it checks the [getting-started guide](getting-started.md). To check another guide, give its path relative to the repository root. The task needs Podman, so `cargo xtask ci` doesn't run it.

The task reads each fenced block whose info string has the word `runnable` after the language. Such a block holds one command, without a `$ ` prompt, so a reader can copy the block as it is, and a line that ends with `\` continues the command on the next line. A block whose info string is `console output`, right after it, holds the output that the guide shows. A `...` line stands for any number of lines, as in shortened output, and `[..]` within a line stands for any text, such as a time that differs on every run. Every other line and character must match exactly. A command without an output block must print nothing. Every command must exit with status 0. The task stops at the first command that fails, because later steps build on earlier ones.

A block may be indented, as it is in a numbered step. The task then reads each line of the block without the fence's indentation, as Markdown does. A guide must have at least one `runnable` block, so a guide whose blocks the task can't read fails instead of passing without running anything.

This guide step passes when `azure-double --version` prints exactly `azure-double 0.1.0`:

````markdown
```bash runnable
azure-double --version
```

```console output
azure-double 0.1.0
```
````

One more word in the info string chooses where a block's command runs:

| Word | Where the command runs |
|---|---|
| None | On the *machine*: a container of the pinned Azure Linux 4 core image with no network. The commands run as a `dev` account, with the home directory a new account gets, in one Bash login shell that starts in `/home/dev/double`, the folder where a reader keeps the repository. Variables and the working directory carry over from block to block, as in a terminal. |
| `build` | On this computer, in the repository root, in one Bash shell without `CARGO_TARGET_DIR`. With `copy=<directory>`, the task then copies each file in that directory to the same directory under the machine's `/home/dev/double`. |
| `azure-cli` | In a container of the pinned Azure CLI image that shares the machine's network, so `127.0.0.1` reaches the same listeners. |
| `background` | On the machine, for one command that keeps running, such as `azure-double start`. Its output block is required. The task waits about 30 seconds at most for the command to print that output, then runs the next blocks, as a reader does in a second terminal. Before the next `background` block, and after the last block, it sends SIGINT, as Ctrl+C does, and expects exit status 0. |

A block with `file=<name>` and no other word in its info string, such as `json file=seed.json`, is written to that file in the machine's `/home/dev/double`. A block with the word `windows`, such as `powershell windows`, holds a command for Windows: the task doesn't run it, prints `skip` with its guide line, and accepts an output block after it. The task doesn't act on a block with only a language, and such a block has no output block. Every other word must be one this section names, and a block with words after its language must have `runnable`, `file=`, or `windows`. The task stops with an error otherwise, so a misspelled word, such as `bash runable`, can't skip a check. GitHub reads only the first word of an info string, so the other words don't change how the page looks.

The containers belong to a [hermetic run](hermetic-runs.md), and the task removes them when it finishes, whether or not the guide passes. It prints the run ID first; if the task is interrupted, `cargo xtask run --runtime podman cleanup <ID>` removes them, as [Recover after interruption](hermetic-runs.md#recover-after-interruption) describes. The task pulls each image by digest only when Podman doesn't have it. [xtask/src/guide_check.rs](../xtask/src/guide_check.rs) holds both image digests.

The task prints `ok` with the guide line of each command it runs and each file it writes, and `skip` with the guide line of each `windows` block. When every command passes, it exits with status 0. This run is shortened after the start:

```console
$ cargo xtask guide-check
   Compiling xtask v0.1.0 (/work/xtask)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 6.51s
     Running `target/debug/xtask guide-check`
run 1f92008dc8753ba3-aa7ea2835cae9f9e
guide docs/getting-started.md
image mcr.microsoft.com/azurelinux/core:4-2026120601@sha256:a240a9f782f535099cbf4d60d0e5876914c225d17d5953928cd0b32e826644d5
ok docs/getting-started.md:108 $ cargo xtask package
ok copy target/package: SHA256SUMS azure-double-0.1.0-x86_64-unknown-linux-gnu-install.sh azure-double-0.1.0-x86_64-unknown-linux-gnu.tar.gz
ok docs/getting-started.md:122 $ sh target/package/azure-double-0.1.0-x86_64-unknown-linux-gnu-install.sh
skip docs/getting-started.md:136 windows
ok docs/getting-started.md:151 $ azure-double --version
ok docs/getting-started.md:163 $ azure-double start (running)
...
ok docs/getting-started.md:163 stopped with status 0
```

When a command fails, or prints other output than the guide shows, the task prints `FAILED`, the guide line, and the reason, removes the containers, and exits with status 1. In this run, a copy of the guide shows the version `"2"` for the Testers group, but the group has version `"3"`:

```console
$ cargo xtask guide-check docs/guide-mismatch.md
...
ok docs/guide-mismatch.md:290 $ azure-double tenant import --document seed.json
FAILED docs/guide-mismatch.md:314 $ azure-double tenant resource list --tenant 975b7a10-c962-476d-89ce-5bbafa8c8941 --collection groups: the guide shows
    ID                                    DISPLAY-NAME  ETAG
    902b6599-9375-4980-b410-a52ae1d34de9  Testers       "2"
but the command printed
    ID                                    DISPLAY-NAME  ETAG
    902b6599-9375-4980-b410-a52ae1d34de9  Testers       "3"
```

## cargo xtask image

This task builds the release's container image for one architecture. It reads `target/package`, or the directory after `--dir`, which [cargo xtask package](#cargo-xtask-package) wrote. It picks the static Linux target for the architecture of Podman's machine, `x86_64-unknown-linux-musl` or `aarch64-unknown-linux-musl`, and checks that target's archive against `SHA256SUMS` and the archive checks of the package task. It copies the archive's executable into an empty context directory under `target/image` and runs `podman build --network none --platform linux/<architecture>` with [container/Containerfile](../container/Containerfile), tagged `localhost/azure-double:<version>`. It saves the image with `podman save --format docker-archive`, removes the name from Podman with `podman rmi --no-prune` and no `--force`, and compresses the archive with gzip at the default level 6 and time 0.

The task writes `azure-double-<version>-linux-amd64.tar.gz` or `azure-double-<version>-linux-arm64.tar.gz` and adds its line to `SHA256SUMS`. It prints that line, then `image localhost/azure-double:<version> <image ID>`, then the directory. The [container image guide](container-image.md#run-a-release-image) shows how to load and run the file.

`podman load` and `docker load` read the compressed file as it is.

Before it writes the file, the task checks it the way [cargo xtask artifact-check](#cargo-xtask-artifact-check) and the package task's `--include` do. The file must be a gzip stream with nothing after it, holding a tar archive of one image named `localhost/azure-double:<version>`. The configuration and each layer must have the SHA-256 that their file names and the configuration give them. The configuration must name the target's architecture, Linux, the user `65532:65532`, and `/usr/local/bin/azure-double` as the entry point. The last layer must hold only that file, with mode `0755`, byte for byte the executable of the archive, and its parent directories, `usr`, `usr/local`, and `usr/local/bin`.

The task fails when the directory already holds the image file or its `SHA256SUMS` line, when the archive doesn't match `SHA256SUMS`, and when Podman already has an image named `localhost/azure-double:<version>`, so it never removes an image it didn't build. Podman pulls the pinned base image when it doesn't have it. The package task refuses an output directory that holds a file it doesn't write, so build the package into a new directory before you run this task again.

```shell
cargo xtask package --target x86_64-unknown-linux-musl
cargo xtask image
cargo xtask artifact-check
```

## cargo xtask lint

This task runs the lint steps of the [standard CI suite](#cargo-xtask-ci): `fmt`, `clippy`, `doc`, `lint-fixtures`, `lint-map`, `content`, and `deny`, in that order. A step is a lint step when its entry in `STEPS` in [xtask/src/ci.rs](../xtask/src/ci.rs) sets `lint` to `true`. The lint steps build no executable, run no test, and need neither Node.js nor the portal's packages, so the task finishes sooner than `cargo xtask ci`. Use it for a quick check while editing. It doesn't replace `cargo xtask ci` before a commit, because it skips the build, the tests, and the `portal-assets` and `notices` steps.

The task runs each step with the command that `cargo xtask ci` runs and prints the same lines before and after it. It runs every step even after one fails. When all seven steps pass, the last line is `all 7 steps passed` and the task exits with status 0. When a step fails, the last line names each failed step and the task exits with status 1.

`cargo xtask lint --staged` runs only the rules of [cargo xtask lint-content](#cargo-xtask-lint-content), on the files staged for the next commit. It skips the other lint steps. The [pre-commit hook](../CONTRIBUTING.md#check-each-commit) runs it.

The [CI workflow](../.github/workflows/ci.yml) runs this task in its own job, at the same time as the job that runs `cargo xtask ci`. Neither job waits for the other, so the lint job reports a formatting, Clippy, rustdoc, content, or dependency-policy failure without waiting for the whole suite.

## cargo xtask lint-content

This task checks rules about the repository's text content. It lists every file that Git tracks, in the repository that contains the current directory, and reads each file that a rule covers, as the working tree holds it. With `--staged`, it lists only the files staged for the next commit and reads them as the index holds them, so unstaged edits don't change the result. It uses no network, so it runs in the offline CI lint job. It prints one line per finding, with the file, the line, and the fix, then a summary line. It exits with status 1 when it finds a problem, and with status 0 otherwise.

The task reports a text file that doesn't end with a newline when [.editorconfig](../.editorconfig) sets `insert_final_newline = true` for it. With `--staged`, it reads `.editorconfig` and `.gitattributes` as the index holds them. The last section of `.editorconfig` that matches the file's name and sets the property decides, and `unset` there means no newline is required. Property names and values ignore case. The task supports the section forms `*`, `?`, and one `{a,b}` group without `/`, and fails on any other form rather than guess what it matches. The rules read the contents of regular files only, and skip symbolic links and submodules. The script rule also matches a symbolic link by its name, without reading its target. They also skip a path that isn't UTF-8, which Git allows, because they name files as text. The final newline rule skips an empty file, a file with a NUL byte, and a file whose [.gitattributes](../.gitattributes) entry sets `-text`, `-whitespace`, or `linguist-generated`. Those attributes mark binary files, byte-for-byte copies, and files that a tool writes, such as NuGet's `packages.lock.json`. The task reads them as `git check-attr` does, so `.git/info/attributes`, a personal attributes file, and the system one count too. A setting there can skip a file in the hook that CI still checks.

The wording rules apply to the pages that the [documentation instructions](../.github/instructions/documentation.instructions.md) cover: Markdown under `docs/`, each `README.md`, `CONTRIBUTING.md`, and `AGENTS.md`, except files under a `fixtures` folder, which hold test data. They skip fenced code blocks, inline code, and lines that start with `>`, and read the rest of each line, including link targets and HTML comments. A line fails when it has:

- One of the words `yet`, `currently`, `for now`, or `today`, in any case. The documentation instructions say to describe the product as it is, in present tense, and not to describe temporary conditions.
- A sentence that opens with `There is`, `There's`, or `There are`, which the [contribution review](../.github/skills/contribution-review/SKILL.md#review-the-contribution) lists among the writing rules.
- A curly quote, which the same writing rules exclude.

The script rule reports a script that isn't on the list in [xtask/src/content/scripts.rs](../xtask/src/content/scripts.rs). A path is a script when it has one of the extensions `.sh`, `.bash`, `.zsh`, `.ksh`, `.csh`, `.fish`, `.ps1`, `.psm1`, `.psd1`, `.cmd`, or `.bat`, in upper or lower case, even as a symbolic link. A regular file without an extension is also a script when its first line starts with `#!`. A name whose only dot is its first character, such as `.sh` or `.gitignore`, has no extension. The rule reads the first line of such a file only when it's a regular file, and reads neither a symbolic link nor its target. The list holds each allowed script and its reason; [AGENTS.md](../AGENTS.md#conventions) says when a file may be a script. The full check, without `--staged`, also reports a listed script that Git no longer tracks, so the list shrinks when a script goes. It does this only when Git tracks the list's own file, `xtask/src/content/scripts.rs`, so it applies to this repository. The staged check sees only the staged files, so it doesn't report a listed script that's gone.

In this run, a staged page doesn't end with a newline, so the staged check fails:

```console
$ cargo xtask lint --staged
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.04s
     Running `target/debug/xtask lint --staged`
error: docs/scratch.md:2: The file doesn't end with a newline, which .editorconfig requires. Add one after the last line.
The staged files break the content rules in 1 place.
$ echo "exit $?"
exit 1
```

## cargo xtask lint-fixtures
The [lint policy](architecture.md#lint-policy) works only while each lint in it still fires. This task proves that it does. It runs Clippy with the workspace lint configuration on the [lint fixtures](../tests/lint-fixtures), a crate of deliberately incorrect code outside the workspace. Each fixture file names every lint it expects on its own `// expect-lint:` line. The task fails when Clippy reports a different set for any file, so a missing lint is a failure even when another file produces the same lint.

When every fixture matches, the task prints one `ok` line per file and exits with status 0:

```console
$ cargo xtask lint-fixtures
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.02s
     Running `target/debug/xtask lint-fixtures`
ok src/async_everywhere.rs: clippy::unused_async
ok src/clone_habit.rs: clippy::clone_on_ref_ptr, clippy::implicit_clone
ok src/condvar.rs: clippy::disallowed_types
...
ok src/unit_error.rs: clippy::result_unit_err
$ echo "exit $?"
exit 0
```

When a fixture and Clippy disagree, the task marks the file `FAILED`, prints one finding per difference, and exits with status 1. In this run the `expect-lint` line was deleted from `src/mutex.rs`:

```console
$ sed -i '/expect-lint/d' tests/lint-fixtures/src/mutex.rs
$ echo "exit $?"
exit 0
$ cargo xtask lint-fixtures
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.03s
     Running `target/debug/xtask lint-fixtures`
...
ok src/mode_flags.rs: clippy::fn_params_excessive_bools
FAILED src/mutex.rs
ok src/namespace_mirror.rs: clippy::module_inception
...
  src/mutex.rs: the fixture expects no lint
  src/mutex.rs: Clippy reported clippy::disallowed_types, which the fixture doesn't expect
2 lint fixture findings
$ echo "exit $?"
exit 1
```

To add a lint to the policy:

1. Turn the lint on in the `[workspace.lints]` table of [Cargo.toml](../Cargo.toml), or ban the type or method in [clippy.toml](../clippy.toml).
2. Add a fixture file under [tests/lint-fixtures/src](../tests/lint-fixtures/src) with code that triggers the lint, and declare its module in [src/lib.rs](../tests/lint-fixtures/src/lib.rs).
3. Name the lint on an `// expect-lint:` line in the new file.
4. Run `cargo xtask lint-fixtures`. The task prints an `ok` line for the new file and exits with status 0. If you delete the `// expect-lint:` line, the task marks the file `FAILED` and exits with status 1, as in the run above.

## cargo xtask lint-map

The [Rust conventions reference](../.github/skills/contribution-review/references/rust-conventions.md#lints-that-decide-a-convention) maps each review guideline that a lint decides to the lints that decide it. This task checks that map against `[workspace.lints]` in [Cargo.toml](../Cargo.toml). It fails, naming the lint, when the map omits a configured lint or lists one the workspace doesn't configure. It also fails, naming the source, when a link in the Source column of the reference's review checklist also appears in the Source column of the map, because the checklist covers only the conventions that no lint decides. The check reads no other checklist column. To check an edited copy of the reference, pass its path: `cargo xtask lint-map <file>`.

When the map matches, the task prints one `ok:` line with the number of configured lints and exits with status 0. Otherwise it prints one line for each finding and exits with status 1.

## cargo xtask notices

This task writes [THIRD-PARTY-NOTICES.txt](../THIRD-PARTY-NOTICES.txt), which a release carries, and the same text to `portal/dist/notices.txt`, which the executable embeds. The text starts with the notices of the portal's web assets from [portal/THIRD-PARTY-NOTICES.txt](../portal/THIRD-PARTY-NOTICES.txt), then the copyright file of musl, which the `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` executables link, then lists the license and notice texts of every Rust crate that any build of [cargo xtask package](#cargo-xtask-package) links, read from the dependency graph. That covers each release target and the other targets the task builds, so the same notices hold for every build. Run it after any change to `Cargo.lock` or to the portal's notices, and commit both files. With `--check`, the task leaves both notices files unchanged and fails when either file differs from what it would write, naming the file and each crate entry that was added, removed, or changed. `cargo xtask ci` runs the check. The [dependency policy](dependency-policy.md#release-notices) says which crates the file lists and what to do when a crate ships no license text. Add `--manifest-path <path to Cargo.toml>` to write or check the notices of another workspace. The task reads the packages that `release.rs` names in that workspace, for each target in its `BUILD_TARGETS`, and adds musl's copyright file there too.

Before generating or checking the notices, the task runs `cargo fetch --locked` on the selected manifest. Cargo uses its configured package sources and offline setting. A fresh cache can download the locked dependencies when network access is enabled; an offline run needs those dependencies cached first. The task then reads the graph with `cargo metadata` and `cargo tree`, both with `--locked` and `--offline`. `--check` leaves both notices files unchanged; fetching can populate Cargo's cache.

The [notices tests](../xtask/tests/notices.rs) run the built task against isolated fixture workspaces. Eleven tests cover the shipped crate set, declared `license-file`, byte-stable output, stale or missing files, and overrides. A twelfth creates a local Git dependency and starts both generation and checking with an empty Cargo home. Its fetch reads only that repository on disk, so the test needs no network.

```console
$ cargo xtask notices
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.03s
     Running `target/debug/xtask notices`
Wrote THIRD-PARTY-NOTICES.txt and portal/dist/notices.txt: 23 Rust crates listed.
```

## cargo xtask package

This task builds the release profile of `azure-double`, the package that [xtask/src/release.rs](../xtask/src/release.rs) lists, for `x86_64-unknown-linux-gnu`, and writes three files to `target/package`, or to the directory after `--out-dir`: the installer, the `tar.gz` archive, and `SHA256SUMS`. This local build links the GNU C library of the machine that builds it, so it runs on machines whose GNU C library is at least as new as the newest `GLIBC_` version it requires, which depends on that machine. A release builds `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` instead, as described below. The [install section of the CLI guide](cli.md#install-the-cli) describes the files and how to install them. [xtask/src/package.rs](../xtask/src/package.rs) writes them.

The task runs in this order: it fetches the workspace's locked dependencies with `cargo fetch --locked`, reads the notices, offline, from the dependency graph that fetch just populated, and only then builds the release. Fetching first means the task works on a fresh checkout whose Cargo cache holds none of the workspace's crates, since [cargo xtask notices](#cargo-xtask-notices) reads `cargo metadata` and `cargo tree` with `--offline` and fails without a populated cache. When the task can't read a line of the build's output, or can't parse it as a Cargo message, it stops Cargo, waits for it to exit, and fails with `could not read cargo's messages while building azure-double: <error>`, where `<error>` is the reason the line couldn't be read or parsed.

The release ships `LICENSE.TXT` as `LICENSE`, and the text that [cargo xtask notices](#cargo-xtask-notices) writes as `THIRD-PARTY-NOTICES.txt`, with LF line endings. The task stops before the build when the committed notices are stale. Every archive entry is owned by root with time 0, so building the same commit again gives the same bytes. The task stops before the build when the output directory holds any file that this run doesn't write, such as an earlier version's archive, and names the files. It removes nothing. Building again into the same directory with the same version and options works. Use a new or empty `--out-dir` for another version, another target, or `--include`. The task prints `SHA256SUMS`, then the output directory:

```console
$ cargo xtask package --out-dir target/package
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 3.74s
     Running `target/debug/xtask package --out-dir target/package`
    Finished `release` profile [optimized] target(s) in 13.98s
ff6026cfbf665845922fa8454e905cd409766c762d82b18973656cc5ca452ca7  azure-double-0.1.0-x86_64-unknown-linux-gnu-install.sh
56bae951bef2d572015cddb85a861f98f72449a8981cca079e6cbb8c2b041962  azure-double-0.1.0-x86_64-unknown-linux-gnu.tar.gz
target/package
```

`--target x86_64-unknown-linux-musl` builds the release's Linux x86-64 files, the first target that `release.rs` lists, and `--target aarch64-unknown-linux-musl` builds its Linux arm64 files: the same three files, named for each target. Their executables link the musl C library statically, so they need no C library on the machine that runs them. [cargo xtask artifact-check](#cargo-xtask-artifact-check) installs and starts each one in each distribution image, on a machine of its architecture. Build each one on Linux on its own architecture, x86-64 or arm64, since the task sets up no cross compiler. The build compiles the C code in ring and aws-lc-sys with musl's C compiler, against musl's headers. Azure Linux has no musl package, so on Azure Linux 4, run `bash xtask/ci/prepare.sh musl` after the script's `system` step, which installs `make`, and its `tools` step, then put Cargo's `bin` folder on `PATH` before you run `cargo xtask package`. It builds musl for the machine's architecture from its release source, pinned by version and SHA-256, at the version that Rust's musl targets link, so the C code compiles against the headers of the library it links. It installs its compiler as `x86_64-linux-musl-gcc` or `aarch64-linux-musl-gcc` in Cargo's `bin` folder, and adds Rust's musl target for the machine. When `CC_<target>`, such as `CC_x86_64_unknown_linux_musl` or `CC_x86_64-unknown-linux-musl`, names another compiler, that compiler must run instead. The value can name a wrapper before the compiler, such as `ccache x86_64-linux-musl-gcc`. A relative path in it becomes absolute, because the build scripts run in other folders. The `cc` crate splits the value at spaces, so a path can't hold one. Without a compiler that runs, the task stops before it runs Cargo, and the error names the command that failed. The task passes the compiler it checked to Cargo in both variables, which the `cc` crate reads before `TARGET_CC` and `CC`. After the build, the task checks how the executable links. It must be an ELF file, the executable format of Linux, for the target's CPU, x86-64 or arm64, of the executable or position-independent executable type. Its program headers must have the size the loader reads, lie in the file, and include a loadable segment of code. It must name no program interpreter, and its dynamic section, if it has one, must list no shared library.

`--target aarch64-apple-darwin` builds for the macOS target that `release.rs` lists, and writes only the macOS `tar.gz` archive and `SHA256SUMS`. Run it on a Mac with Apple silicon, since the task sets up no cross compiler. `--target x86_64-unknown-linux-gnu` is the same as no `--target`. The archive holds the same files under a folder named like the archive. An unknown target stops the task before it builds:

```console
$ cargo xtask package --target aarch64-apple-darwin --out-dir target/package-macos
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.64s
     Running `target/debug/xtask package --target aarch64-apple-darwin --out-dir target/package-macos`
    Finished `release` profile [optimized] target(s) in 3.57s
09ad1b241f6b313c6d47914d7cc3cedb2caad26a5877bf9150231f9e1d23e303  azure-double-0.1.0-aarch64-apple-darwin.tar.gz
target/package-macos
$ cargo xtask package --target riscv64gc-unknown-linux-gnu
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.04s
     Running `target/debug/xtask package --target riscv64gc-unknown-linux-gnu`
--target must be one of x86_64-unknown-linux-gnu, x86_64-unknown-linux-musl, aarch64-unknown-linux-musl, aarch64-apple-darwin, not riscv64gc-unknown-linux-gnu.
$ echo "exit $?"
exit 1
```

`--include <directory> --built-from <commit>` adds the files that other machines built, the macOS archive and the Linux arm64 installer and archive, to the build of the first target that `release.rs` lists, `x86_64-unknown-linux-musl`. The two options go together, and only for that target. Before it builds, the task fails unless the working tree matches the current commit, with no changed, staged, or untracked file that Git doesn't ignore, and no file marked assume-unchanged or skip-worktree in the index, because Cargo builds the working tree. Keep the included and output directories outside the checkout, or in an ignored directory such as `target`. The task also fails unless the current commit differs from `<commit>`, the full SHA of a commit in the repository's object format, only in what release preparation changes: the version of `azure-double` in its manifest, [crates/azure-double/Cargo.toml](../crates/azure-double/Cargo.toml), and in its own `[[package]]` entry in `Cargo.lock`. `<commit>` must name a commit. Another changed file, another changed line in those two files, or a changed file mode fails the task, and the error names each one. Then the directory must hold this version's archive for each other release target, `aarch64-unknown-linux-musl` and `aarch64-apple-darwin`, the installer for `aarch64-unknown-linux-musl`, and no other `.tar.gz` or `-install.sh` file than the arm64 container image that [cargo xtask image](#cargo-xtask-image) writes, `azure-double-<version>-linux-arm64.tar.gz`, which the directory may hold. Each archive must hold exactly the files this task writes for its target, with an executable whose file signature and CPU field match the target, as [cargo xtask artifact-check](#cargo-xtask-artifact-check) describes, and the same `LICENSE` and `THIRD-PARTY-NOTICES.txt` as this build. The installer must be, byte for byte, the one this task writes for the files of its archive. The image must pass the image checks that [cargo xtask image](#cargo-xtask-image) describes, around the executable of the arm64 archive. The task copies the files into the output directory, and `SHA256SUMS` lists every other file it writes. [cargo xtask artifact-check](#cargo-xtask-artifact-check) checks all of them. It checks every file, and runs the Linux build for the architecture of Podman's machine.

## cargo xtask portal-assets

This task builds the static [portal](portal.md) into `portal/dist`. It runs the portal's `build.mjs` with Node.js, so install the portal's packages first, as the [portal README](../portal/README.md#build-and-open-the-portal) describes. [`cargo xtask ci`](#cargo-xtask-ci) and `cargo test -p xtask` both need Node.js on `PATH` and `portal/node_modules` installed (run `npm ci --prefix portal` first); when either is missing, the task and its tests fail with a message naming the missing prerequisite instead of skipping. When the build fails for another reason, the task prints `portal asset build failed:` and the build's exit status, and exits with status 1.

Most of the [portal asset tests](../xtask/tests/portal_assets.rs) need Node.js and `portal/node_modules` installed, and check `--check` against the real build: it passes on the committed `portal/dist`, fails and leaves a CRLF-converted or corrupted file untouched when one is stale, then passes again once the original content is restored. They run the real build against a throwaway copy of `portal/dist` (set with the `XTASK_PORTAL_DIST` environment variable the task reads), so a killed test run can't corrupt the real `portal/dist`. The two missing-prerequisite tests point the task at a stand-in `portal` directory (`XTASK_PORTAL_DIR`) instead, so neither needs the real checkout: one stand-in has an empty `node_modules`, proving the missing-Node.js message without Node.js installed; the other has no `node_modules` at all, proving the missing-`node_modules` message. The failed-build test hard-links the built task runner as `node`, which rejects `build.mjs`. No test opens that executable for writing while tests launch commands in parallel.

When `node` isn't on the `PATH`, the task can't start the build:

```console
$ command -v node
$ echo "exit $?"
exit 1
$ cargo xtask portal-assets
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.02s
     Running `target/debug/xtask portal-assets`
could not start node; check that Node.js is on PATH: No such file or directory (os error 2)
$ echo "exit $?"
exit 1
```

`--check` rebuilds `portal/dist` the same way, then compares the result byte-for-byte with what was there before the build. `portal/dist` is marked `-text` in [.gitattributes](../.gitattributes) and embedded verbatim at compile time, so even a line-ending-only difference (such as one a tool reintroduces on a Windows checkout) counts as stale. It restores what was there before the build either way, writing back only the files that actually changed so an unchanged file keeps its original mtime, and it never leaves `portal/dist` changed. It fails and names every file the build adds, removes, or writes differently, telling you to run `cargo xtask portal-assets` and commit the result. [`cargo xtask ci`](#cargo-xtask-ci) runs `cargo xtask portal-assets --check` as its `portal-assets` step, so a stale `portal/dist` fails continuous integration.

```console
$ cargo xtask portal-assets --check
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.02s
     Running `target/debug/xtask portal-assets --check`
portal/dist is stale; building the portal sources now produces different output for: shell.css (the build writes different content). Run `cargo xtask portal-assets` and commit portal/dist.
$ echo "exit $?"
exit 1
```

## cargo xtask run

This task gives a check its own [hermetic run](hermetic-runs.md): a run ID, and containers, networks, volumes, image tags, and scratch directories that belong to that run alone. Without an operation, it prints its usage and exits with status 1:

```console
$ cargo xtask run
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.03s
     Running `target/debug/xtask run`
Usage: cargo xtask run --runtime podman <operation>
  start                              Print a new run ID
  create ID directory|network|volume ROLE
                                     Create and print a run-created name
  reserve ID container|image ROLE    Record and print a name before create or build
  publish ID ROLE PORT IMAGE [-- COMMAND ...]
                                     Start a container on its own internal network
                                     and print its loopback TCP port
  cleanup ID                         Remove only resources the run created
$ echo "exit $?"
exit 1
```

Every operation needs `--runtime podman`. Azure Double uses Podman as its container runtime, and the task rejects any other runtime before the run changes.

`start` prints a new run ID, `create` makes a resource for a role and prints its name, and `cleanup` removes only the resources the run created. This run creates one directory. A role uses lowercase letters, digits, and interior hyphens, so `create` rejects `Client` and exits with status 1. After cleanup, the run's manifest stays:

```console
$ run=$(cargo xtask run start --runtime podman)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.03s
     Running `target/debug/xtask run start --runtime podman`
$ echo "exit $?"
exit 0
$ echo "$run"
037c3efbeab2bdc9-fa11b3e3878b9f4a
$ echo "exit $?"
exit 0
$ cargo xtask run create "$run" directory client --runtime podman
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.03s
     Running `target/debug/xtask run create 037c3efbeab2bdc9-fa11b3e3878b9f4a directory client --runtime podman`
double-037c3efbeab2bdc9-fa11b3e3878b9f4a-client
$ echo "exit $?"
exit 0
$ ls target/hermetic/"$run"
double-037c3efbeab2bdc9-fa11b3e3878b9f4a-client
manifest
$ echo "exit $?"
exit 0
$ cargo xtask run create "$run" directory Client --runtime podman
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.03s
     Running `target/debug/xtask run create 037c3efbeab2bdc9-fa11b3e3878b9f4a directory Client --runtime podman`
use 1 to 32 lowercase letters or digits, with optional interior hyphens
$ echo "exit $?"
exit 1
$ cargo xtask run cleanup "$run" --runtime podman
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.03s
     Running `target/debug/xtask run cleanup 037c3efbeab2bdc9-fa11b3e3878b9f4a --runtime podman`
$ echo "exit $?"
exit 0
$ ls target/hermetic/"$run"
manifest
$ echo "exit $?"
exit 0
```

The [hermetic runs page](hermetic-runs.md) describes the Podman resources, published ports, which commands can run at the same time, how cleanup recovers after an interruption, and the tests.
