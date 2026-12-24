# Development tasks

`cargo xtask` runs the repository's development tasks. The alias in [.cargo/config.toml](../.cargo/config.toml) runs the [xtask](../xtask) crate, so the tasks need no extra install. This page has one section for each task.

## Run a task

Run `cargo xtask <task>` from the repository root. Without a task name, `cargo xtask` prints the list of tasks, which `USAGE` in [xtask/src/main.rs](../xtask/src/main.rs) holds, and exits with status 1.

## cargo xtask acceptance-suite

```console
cargo xtask acceptance-suite <suite> [--executable <file> | --azure <subscription> --test-tenant <tenant-id>]
```

Builds one acceptance suite's images from this checkout and runs the [acceptance check](../factory/checks/acceptance/README.md) on them, with its control run. `<suite>` is a directory under [tests/acceptance](../tests/acceptance) that holds a `suite.toml`: `arm`, `event-hubs`, `event-hubs/python`, `graph`, `graph/python`, `key-vault`, `managed-identity`, `service-bus`, `service-bus/python`, `storage`, `storage/blob`, or `storage/javascript`. It needs x86_64 Linux and rootless Podman, because the suites pin x86_64 base images. It downloads base images and packages while it builds.

The task builds a static `azure-double`, which needs the musl target and C compiler that `bash xtask/ci/prepare.sh musl` installs. `--executable` names a static executable to test instead. It then builds the check's tools image, the suite's product image, and its client images, and runs the check on a copy of the suite file that holds the IDs of those images in place of the `localhost/` names, so the suite files hold no image IDs and another build on the same engine can't change what a run tests. For the Graph suites it has the Graph test program make a test certificate authority, and for Key Vault it compiles the .NET harness, both in the SDK image the suite's Containerfile pins. The report is `target/acceptance-suite/<suite>/report.json`, with a `/` in the suite's name written as `-`. The task exits with the check's status.

A suite that adds link-local addresses runs its tools image with `NET_ADMIN`, so the check needs that image approved by name and digest. The task sets `ACCEPTANCE_TOOLS_IMAGE` to the tools image it built, under a tag of its own for each checkout.

### Run a suite against Azure

`--azure` runs the suite's client tests against temporary Azure resources instead of Azure Double, to check that Azure gives the answers the suite expects. `<subscription>` is the ID or name of the subscription. `<tenant-id>` is the ID of a Microsoft Entra tenant for tests. Every suite requires it, and the task creates nothing unless the subscription is in that tenant. [Run acceptance suites against Azure](run-suites-against-azure.md) gives the suites that support it, the steps, the outcomes, the report, and what a run creates and deletes.

## cargo xtask ai-scan

This task checks every [portal](portal.md) page in the light, dark, and high contrast themes. It builds `azure-double` and runs the portal's `ai-scan.mjs`, which starts the portal on a free loopback port and uses Playwright and axe-core. It needs Node.js, the portal's npm packages, and Microsoft Edge or another browser that `PORTAL_BROWSER` names, as the [portal README](../portal/README.md) describes. The [portal README](../portal/README.md#check-accessibility) describes the report and the review it leaves for a person.

The task prints the axe-core version and one line per page and theme. Each line counts the page's failures and names the checks that need manual review. When every page passes, the task exits with status 0. This run is shortened in the build output and between the first and last page:

```console
$ cargo xtask ai-scan
...
     Running `target/debug/xtask ai-scan`
...
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 9.24s
Portal accessibility check with axe-core 4.14.1
light /: 0 failures; needs review: color-contrast
...
high contrast /index.html: 0 failures; needs review: color-contrast
$ echo "exit $?"
exit 0
```

When a page has a violation, a page can't be opened, or the scanner reports an error, the task prints `AI-Scan check failed:` and exits with status 1.

The [scanner tests](../portal/tests/ai-scan.test.mjs) check these failures against local fixtures.

## cargo xtask artifact-check

This task checks a release the way a user installs it. It runs the pinned Azure Linux 4 core image unchanged in a container with no network, no source tree, no compiler, no `tar` or `gzip`, and no container-engine socket, and adds a `dev` account with the home directory a new account gets. It copies in the files that [cargo xtask package](#cargo-xtask-package) wrote, installs them as the [install section of the CLI guide](cli.md#install-the-cli) describes, and checks the installed CLI and every listener that `azure-double start` runs. For a static Linux build, it then installs the files as root in a clean container of each image that [xtask/ci/distribution-images](../xtask/ci/distribution-images) pins by digest, also with no network, and checks that the CLI runs there. It runs the Linux build for the architecture of Podman's machine, `x86_64` or `aarch64`, which it reads from `podman info`. Each pinned image is a multi-architecture image, so Podman runs the variant for its own machine. The task checks the files of any other Linux build without running them. [xtask/src/artifact_check.rs](../xtask/src/artifact_check.rs) holds the Azure Linux 4 image digest and the checks.

The task reads the files from `target/package`, or from the directory after `--dir`. The files and the installed CLI must have the [build version](releases.md#build-versions) of the checkout, which [cargo xtask version](#cargo-xtask-version) prints, or the version after `--version`, such as `--version 1.2.3`, the pre-release `--version 0.1.0-next.3`, or the development version `--version <version>-dev+3f2c9a1b4d5e`. `--version` checks a release whose version differs from the checkout's, such as a release checked from another commit. The task runs Podman from `PATH`. It checks the files against `SHA256SUMS` before it looks for Podman, and stops when Podman isn't there. It pulls each image by digest only when Podman doesn't have it.

Before it runs any Podman command, the task checks the files against `SHA256SUMS`, and stops when they don't match, or when `SHA256SUMS` or a listed file isn't a regular file, such as a symbolic link. `SHA256SUMS` must list every other file in the directory, and only files of the version: the installer and the archive of each Linux build, and the container image of each static build that the directory holds. A published release contains both static builds, for `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`. The task also accepts a single static build for the machine running Podman, and a local build has one build for `x86_64-unknown-linux-gnu`. One Linux build must be for the architecture of Podman's machine, and the task runs that one. Each file must have the SHA-256 that `SHA256SUMS` lists. Each archive must hold exactly the files that [cargo xtask package](#cargo-xtask-package) writes for its target, and the same `LICENSE` and `THIRD-PARTY-NOTICES.txt` as the archive of the build the task runs. Each installer must be, byte for byte, the installer that the package task writes for the files of its archive, so a build that the task doesn't run still installs the checked files. The task reads only the headers of each executable: its file signature and CPU field must name an ELF file for the target's CPU, x86-64 or arm64. For a static target, the ELF file must also be a complete static executable: its program headers lie in the file and include a loadable segment, it names no program interpreter, and its dynamic section, if it has one, lists no shared library. Every tar header's checksum must match its bytes, as a standard `tar` reader requires. The container runs only the Linux build for its architecture, but the task copies every file into it, so the `archive` check covers them all. For each other Linux build, the task prints `skip <target>: the engine runs <architecture> containers, so the check reads these files without running them`.

`SHA256SUMS` may also list the container image of each static build, which [cargo xtask image](#cargo-xtask-image) writes. The task checks each image's contents against the executable of its build's archive, as that task describes. When the directory holds the image for the build the task runs, the task loads it and runs it after the distribution checks. It fails the `image-load` check when Podman already has an image named `localhost/azure-double:<tag>`, so it never confuses another image with the release's.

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
| `image-start` | The image's default command runs with `--read-only` and `--network none`. `/api/status` reports ready with the release version, and each service port answers a path that no provider serves with `501` over HTTPS, verified against the root that `azure-double certificate export` prints in the container. The image holds no shell or other tool, so a helper container, the pinned Azure Linux 4 image with `curl`, joins the container's network with `--network container:` and sends each request. The helper also reads `/proc/net/tcp`, which shows the portal port and each service port listening on every address in the container, which `--publish` needs |
| `image-version` | `azure-double --version` in the container prints the release version |
| `image-user` | `podman inspect` reports the user `65532:65532` for the container, and `podman top` shows that every process of the container runs with user and group 65532, not as root |
| `image-read-only` | `podman inspect` reports a read-only root file system and `XDG_STATE_HOME=/tmp`, and `azure-double certificate export` prints the root that HTTPS startup created under it |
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
image mcr.microsoft.com/azurelinux/core:4-2026120601@sha256:a240a9f782f535099cbf4d60d0e5876914c225d17d5953928cd0b32e826644d5
sha256 55906effb976ebfa78e7d7dc8ca59db672e923474367d7a317e6e45562c82488  azure-double-<version>-aarch64-unknown-linux-musl-install.sh
sha256 7892812b48d5fb12c5a716c6f33308b7307d3df72cdaeb5a2b8b39097604b4f6  azure-double-<version>-aarch64-unknown-linux-musl.tar.gz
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

The [artifact tests](../xtask/tests/artifact.rs) build a release and run this task with Podman, and fail when Podman isn't on `PATH`. They build the static files for the host's architecture, with `--target x86_64-unknown-linux-musl` or `--target aarch64-unknown-linux-musl`, and need musl's C compiler, which `bash xtask/ci/prepare.sh musl` installs. One of them, `static_build_with_musl`, runs no container. It reads the static executable with `readelf` and runs the installer as the test's account, which must not be root. Run it alone with `cargo test --locked -p xtask --features engine --test artifact static_build_with_musl`. The tests that build a local `x86_64-unknown-linux-gnu` release or use `--merge` compile only on x86-64. They build only with the `engine` feature of `xtask`. CI runs them in its `runtime (release artifacts)` job on an x86-64 runner, and in its `runtime (release artifacts, arm64)` job on an arm64 runner. Each job prepares an Azure Linux 4 container for its runner's architecture with [xtask/ci/prepare.sh](../xtask/ci/prepare.sh) like the `cargo xtask` jobs, adds its `musl` step, and checks each cached crate archive against its `Cargo.lock` checksum. It pulls the pinned images, then runs the tests offline in that container with no network, as `dev`. The container has the Podman remote client, and reaches the runner's Podman through a socket. `artifact-check` runs its checks in the pinned images with no network:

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
| `request: Key Vault with a token, first` | The first `GET /secrets/sample-secret?api-version=7.5` on Key Vault after the executable starts, with a valid token, which reads the authority's metadata and answers 404 because the vault holds no such secret |
| `request: Key Vault with a token, second` | The same request again, which reads no metadata, because Key Vault keeps it for 300 seconds, and answers 404 |
| `request: Graph with a token, first` | The first `GET /v1.0/users/<user>` on Microsoft Graph after the executable starts, with a valid token, which reads the authority's metadata and answers 200 |
| `request: Graph with a token, second` | The same request again, which reads the metadata again, because Microsoft Graph reads it for every request, and answers 200 |
| `store: put` | One write to a store holding 1,000 entries of 1 KiB |
| `store: get` | One read from that store |
| `store: snapshot` | Taking a snapshot of that store |
| `store: restore after one write` | Restoring that snapshot after one write |
| `store: reset` | Emptying the store of its 1,000 entries |

Each request opens a new connection on loopback and sends `Connection: close`. A timed request includes connecting, sending the request, and reading the whole response until the listener closes the connection, and the time ends at that close. The task accepts a response only when it is complete: its body is as long as its `Content-Length` declares, or ends with the last chunk of a chunked body, any trailer fields, and the empty line after them, with nothing after that line, or the response declares neither and ends when the connection closes. The task also checks the status, so a row never times an incomplete response or an error the request wasn't meant to get. The startup rows start a new process for each sample. Both startup rows start their time as the task starts the process. The ready line row ends when the ready line's terminator arrives, so it excludes parsing the line's JSON. The first response row includes parsing that JSON to find the portal's port, connecting, and sending the request, and ends when the portal closes the connection. Neither row includes checking the response's framing and status after that close. The request rows share one running process, which takes one sample of each request in turn, so the slower first requests after the process starts fall in the first sample of every row, not only in the first row's samples. Before the first sample, the task requests the tenant's signing keys once without timing it, so whatever work the first request for a tenant's keys does, the `request: authority signing keys` row never includes it. The `request: authority signing keys, first for a new tenant` row runs in a process of its own and imports a new tenant before each sample. It times the first request for that tenant's keys, and doesn't show whether the executable creates the tenant's signing key during that request or earlier.

The four rows with a token run in a new process for each sample, after the request rows. Before it times anything, each sample imports a fictional tenant whose client holds Microsoft Graph's `User.Read.All` application permission, points the vault at the process's authority with a grant to read secrets, and gets a client-credentials token for Key Vault and one for Microsoft Graph from that authority, so no timed request signs in or creates a signing key. It then sends the two Key Vault requests and the two Microsoft Graph requests in the order of the table. The first Key Vault request and both Microsoft Graph requests fetch the authority's discovery document and signing keys, the way each provider checks a token. The second Key Vault request fetches nothing, because Key Vault keeps the metadata for 300 seconds and each sample's process is new, so its first Key Vault request always fetches. These rows time the path a signed-in client takes. Each first row also includes whatever else the provider does only for its first request after the process starts.

The store rows come from the `store` benchmark in [crates/azure-double-state/benches/store.rs](../crates/azure-double-state/benches/store.rs). `cargo bench --no-run` builds it with optimizations, and the task then runs it. The benchmark uses one store for the whole run. Each sample loads the 1,000 entries into it again before it times the five operations, so every sample after the first refills the store that the previous sample reset. Reset doesn't rewind the store's version counter, so the versions keep increasing from sample to sample. The benchmark drops the snapshot before it times the reset, so the reset frees the entries rather than leaving the snapshot holding them. The rows time the `Store` type in the benchmark's own process. They don't time a request to a running `azure-double`, so they don't show how long the packaged executable takes to reset or restore its state.

The benchmark checks each result outside the timed intervals: the put stores its value at the version it returns, the read returns the loaded value, the snapshot holds every entry with its value, the write before the restore changes its entry, the restore brings that entry back, and the reset leaves no entry. When a check fails, the benchmark exits with an error before it prints that sample's timings, and the task fails without printing a summary. The task also fails unless each sample prints the five rows once each, in the order of the table, and the benchmark prints exactly the number of samples it was asked for. A `--samples` count too large for the task to count its rows is an argument error, which the task reports before it builds or starts anything.

The timer is the platform's monotonic clock, read through Rust's `std::time::Instant`. Its resolution depends on the platform. A reading of 0 ns means that the operation finished within one step of the clock, not that it costs nothing.

To time another build, such as one from another branch, pass its executable with `--exe <path>`. On Linux, the host build links the GNU C library, while a release ships the static `x86_64-unknown-linux-musl` build. To time the executable that ships, pass the unpacked release's `bin/azure-double` with `--exe`. `--exe` changes only the startup and request rows. The store rows always come from the checkout the task runs in, whose store benchmark the task still builds. To compare the store rows of two revisions, run the task in a checkout of each.

The following output comes from a run on macOS 27 on an Apple silicon Mac, with 20 samples after the release executable and the benchmark were already built. A first run also compiles them:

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

The task's argument tests run with the other `xtask` tests. The tests that build `azure-double` or the optimized benchmark, or stand in for it, run only with the `bench` feature: `cargo test --locked -p xtask --features bench --test bench`. One runs the benchmark with `--omit load`, `--omit put`, `--omit restore`, and `--omit reset`, which leave out that operation, and checks that each failed check ends the benchmark with status 1 and its error before any timing.

### Compare two revisions

This comparison shows whether a change makes a row slower than the base revision. The [code instructions](../.github/instructions/code.instructions.md) ask for it when a change touches startup, a provider's request path, or the state store, and only a slowdown that it flags calls for a fix.

1. Use one idle machine, and keep it idle through every run. For a pull request, prefer an Azure Linux 4 environment with the pinned toolchain, the primary build and test platform, so reports from different pull requests compare.
2. Run the task in a checkout of each revision, because `--exe` changes only the startup and request rows. Use the same options in every run.
3. Run the task five times in each checkout, alternating between them and starting with the base: base, change, base, change, and so on. Each run prints one median for each row.
4. Compare a row only when both revisions measure the same workload for it. Each checkout defines its own workloads, so the same command and row name can measure different work, such as when the change edits a benchmark's fixture or requests. Mark such a row as not comparable, say what differs, and flag no slowdown for it.
5. Flag a slowdown for a comparable row when each of the change's five medians is slower than each of the base's five medians. A single run of each revision, or the spread within one run, flags no slowdown.
6. Report the ten outputs in the order they ran, with both commit SHAs, the commands that produced them, and the operating system and toolchain they ran on. When no row exercises the changed path, say so.

The comparison doesn't check a timing against a budget.

## cargo xtask ci

To run only the CLI and directory suites, see [Test the CLI](test-cli.md).

This task runs the standard CI suite, the checks listed in `STEPS` in [xtask/src/ci.rs](../xtask/src/ci.rs), in that order. The [CI workflow](../.github/workflows/ci.yml) runs the [state store proof](#cargo-xtask-verus) in a separate job. To add a check to the standard suite, add a step to `STEPS`. A CI step must run offline, need no container engine, and give the same result on each run. Each step has a group: `tests` for steps that build, run the tests outside the factory or check generated files, `factory` for the step that runs the factory's tests, `lint` for steps that check the code, the documentation and the dependencies, and `portal` for steps that need Node.js and the portal's locked packages. A plain run runs every group. `cargo xtask ci --groups tests,portal` runs only the steps of the groups it names, in suite order, and the CI workflow gives each job the groups it runs, so no two jobs run the same step. A name that isn't a group fails the task before it runs a step, and the error lists the groups. Give a step the `lint` group only when it builds no executable, runs no test, and needs neither Node.js nor the portal's packages, because [cargo xtask lint](#cargo-xtask-lint) then runs it too.

The `portal-assets` step needs Node.js on `PATH` and the portal's locked packages installed first: run `bash xtask/ci/prepare.sh portal` (or follow the [portal README](../portal/README.md#build-and-open-the-portal)) before the first `cargo xtask ci` run. When Node.js or `portal/node_modules` is missing, that step fails naming the missing prerequisite instead of being skipped.

The `factory-test` step runs the tests of the packages whose names start with `factory-`, and the `test` step runs the tests of every other package in the workspace. A new package's tests run in one of the two without a change to the steps.

The `test` step runs the [concurrent check's engine-free tests](hermetic-runs.md#concurrent-engine-host-check), which need `rustc`, `sh`, `git`, `mkfifo`, `sleep`, and GNU `timeout` with `--kill-after` on `PATH`, and `ps` on hosts other than Linux. On macOS, install GNU `timeout` with Homebrew's `coreutils` package.

Every step runs with `CARGO_BUILD_WARNINGS=deny`, so a compiler, Clippy, or rustdoc warning fails its step. The task runs every step even after one fails, so one run reports every failure. Before each step, it prints `==> <step>: <command>`. After the step's own output, it prints `ok <step>`, or `FAILED <step>: <exit status>`. To run one step alone, run the command it prints.

The suite includes both `portal-assets` and `notices`. When all thirteen steps pass, the task exits with status 0. This output is shortened after the first step and before the summary:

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
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.05s
     Running `target/debug/xtask portal-assets --check`
The extension build output is current: 5 files match a clean build.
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

The tests of the [isolated workspace checks](hermetic-runs.md#isolated-workspace-checks) check the run's containers, exit status, and cleanup, so they run only some steps. They set `DOUBLE_TEST_CI_STEPS` to step names separated by commas and run `cargo xtask ci --runtime podman`. The isolated run checks the names before it starts and passes them to the acceptance container as `cargo xtask ci --steps`, which runs only those steps, in suite order. Spaces around a name are ignored. It first prints how many it runs, and when one step passes it ends with `the 1 step passed`. A name that isn't a step or an empty name fails the task before it runs a step, and the error lists the step names. A value that isn't Unicode fails with `DOUBLE_TEST_CI_STEPS takes step names, and its value isn't Unicode`. Plain `cargo xtask ci` ignores the variable and runs the whole suite, so a shell that still has it set can't shorten an ordinary run.

The suite doesn't run the real-engine lane, because the `hermetic_engine` test target needs Podman and the `engine` feature. The `clippy` step uses `--all-features`, so it still lints that target. The [hermetic runs page](hermetic-runs.md#check-cleanup-scope-with-podman) shows how to run the lane.

To run the same checks inside an isolated container, use `cargo xtask ci --runtime podman`, with `DOUBLE_TEST_CI_STEPS` unset so that it runs the whole suite. It provisions the pinned image and dependencies before running the check list without network access or host mounts. The [isolated workspace checks](hermetic-runs.md#isolated-workspace-checks) section describes this command.

## cargo xtask client-endpoints

This task runs the [client endpoint probes](client-endpoints.md): released Azure clients in a Podman pod with no network, pointed at a plain-HTTP stand-in. It checks that each probe's outcome, detail, and client versions match [cases.json](../tests/acceptance/client-endpoints/cases.json). [Run the probes](client-endpoints.md#run-the-probes) describes the options, the output, and the files a run writes. [xtask/src/client_endpoints.rs](../xtask/src/client_endpoints.rs) holds the task.

The task builds the probe images from released packages and pulls the Azure CLI image, so it needs Podman and network access, and `cargo xtask ci` doesn't run it. It runs Podman from `PATH`, and stops before it builds an image when Podman isn't there. The run's pod is named `client-endpoints-` followed by eight hexadecimal digits unique to the run. [Run the probes](client-endpoints.md#run-the-probes) says which pod the task removes and when. For Ctrl+C, before it builds the images, the task starts a watcher, an `sh` process in its own process group, so the interrupt that Ctrl+C sends doesn't reach it. After it creates the pod, it gives the watcher the pod's ID. When the task removes the pod itself, it tells the watcher to end. When the task ends first, the watcher runs `podman pod rm --force --ignore` with that ID.

The stand-in has 30 seconds to report that it is ready. The task reads the stand-in's log, and checks the limit between reads, 250 milliseconds apart, so a read that Podman doesn't finish can hold the task past the limit.

The boundary check tries Azure Resource Manager by name and by the IPv4 address the host's lookup gives. The task passes the port and the address to the check's script as arguments. `DOUBLE_TEST_RESOURCE_MANAGER_ADDRESS` sets that address in place of the lookup. Its value must be an IPv4 address or empty. An empty value skips the check by address. Any other value stops the task with an error before it builds an image. The tests set the variable, so they make no DNS query.

The tests in [xtask/tests/client_endpoints.rs](../xtask/tests/client_endpoints.rs) run the task against a stand-in `podman` that each test writes to a temporary directory on `PATH`. They don't run Podman, the images, or the clients, so they don't show that Podman removes a real pod.

## cargo xtask contoso-sample

This task is the [Contoso Expenses sample's acceptance test](../tests/acceptance/contoso-dotnet-sample/README.md). It runs the sample's one command, `contoso-expenses-sample`, in the sample's dev container image, signs both fictional users in through Microsoft Edge in the portal check image, and checks Adele's sign-out, in one Podman pod with no network. Then it starts the sample in two more offline pods, one with port 5000 busy and one without a prepared package, and checks that each start stops with an error that names the cause. The test's README describes how to build both images, what the browser checks, and each outcome. [xtask/src/contoso_sample.rs](../xtask/src/contoso_sample.rs) holds the runner.

```shell
cargo xtask contoso-sample --browser-image <image> --sample-image <image> [--output-directory <directory>]
```

The test's README also describes `--output-directory` and the task's exit statuses: 0, 1 (`FAIL`), and 2 (`ERROR`). `cargo xtask ci` runs the runner's [unit tests](../xtask/src/contoso_sample.rs), which need no images, but not the browser or startup checks.

## cargo xtask coverage

This task writes the operations table of each service whose entry in the [service registry](services/services.yaml) has a `spec` pin: a commit of [azure-rest-api-specs](https://github.com/Azure/azure-rest-api-specs), the API version Azure Double emulates, and the specification files. When a provider emulates several API versions, the pin names the newest one. The Key Vault pin names `2026-04-01`, and the provider also serves `7.4` and `7.5`. The pin's files include the Key Vault resource-manager file at `2026-05-15`, whose `Vaults_CreateOrUpdate`, `Vaults_Get` and `Vaults_Delete` the Resource Manager listener answers. The table lists each operation of the pinned files, its method and path, whether Azure Double implements it, and the tests that cover it. A sentence above the table gives the count, such as `Azure Double implements 2 of 7 operations`, and names the newest stable version when the pinned specifications publish one newer than the pin's version beside the files at that version. When the pinned files sit in folders of different versions, the sentence also gives each file's count at that file's own version and names the surface that serves it, data plane or Resource Manager, from the file's path. The task writes the table into `docs/services/<short>/README.md` between the `<!-- operations:start -->` and `<!-- operations:end -->` comments and changes nothing else on the page. It also writes the table in [API Coverage](services.md#api-coverage) between the `<!-- coverage:start -->` and `<!-- coverage:end -->` comments. Each pinned file has one row, with its service, API, surface, and version, and the count of its operations that Azure Double implements. The API's name comes from the folder that holds the file's `stable` or `preview` folder, so `Microsoft.BlobStorage` becomes `Blob Storage`. [xtask/src/coverage.rs](../xtask/src/coverage.rs) holds the task. The factory's check steps run it in the pinned build image instead of with the host's cargo, and a maintainer runs it the same way as `prompts --xtask-coverage [--check | --refresh]` from the repository root, as the [factory's acceptance environment](factory/README.md#acceptance-environment) describes.

An operation counts as implemented when a route names it and a test covers it. A route names the operation it answers in the `operation` field of a [`Route`](../crates/azure-double-provider/src/lib.rs) expression, as `operation: Some("GetSecret")`, or in the `operation` argument of a `#[route]` in a [`routes!`](../crates/azure-double-provider/src/routes.rs) declaration, as `operation = "GetSecret"`. The task reads both, including a path such as `provider::Route { ... }`, from the Rust sources under each `src` folder in `crates`. It skips every file under a `tests` folder, and it does read `#[cfg(test)]` modules in a `src` file, so a unit test that writes a `Route` with an operation counts as a route. It reads tokens, so a comment, a string, another struct's field, or a `Route { ... }` pattern doesn't count, including one nested in a tuple or an `Option` in a `match` arm, a `let`, an `if let`, a `for` loop, or a function parameter. A route belongs to the service whose `provider_crate` or `paths` contain its file, which the task reads with the factory's rules from [azure-double-service-registry](../crates/azure-double-service-registry/src/lib.rs).

The method of a `Route` expression must be written as `Method::<NAME>`, or a path that ends in it. A `routes!` declaration writes it as `<NAME>`. It must be the operation's method. The route's path must be a string literal, and the template must match the operation's path segment by segment. The literal text of each segment must be the same, and on the Resource Manager host it compares without regard to ASCII case. A `{capture}` matches a capture at the same place in the segment whatever its name, so `/items(key={id})` matches `/items(key={key})` but not `/items(id={key})`. A template can't hold a `?` query, because the server matches only the URI path, and the task compares it with the operation's path without its query, such as `?comp=list`. Some specifications put the first part of the request path in the host template. The `{url}` of the Azure Storage specifications holds the account, or the account and the queue. A pin's `endpoint_paths` gives that part for each operation group. A group is the text of the operation ID before its first `_`. The task puts the part before the operation's path. With `Service: /{account}` and `Queue: /{account}/{queue}`, `GET /{account}` answers `Service_GetQueues` at `?comp=list`, `PUT /{account}/{queue}` answers `Queue_Create` at `/`, and `POST /{account}/{queue}/messages` answers `Queue_SendMessage` at `/messages`. Each endpoint path starts with `/` and has no trailing `/` or query. A pin's `optional_version` lists the operations whose final capture a route may leave out, or leave empty with a trailing `/`, because such a route answers the latest version. The capture must end the operation's path in the specification, so a route can't leave out a capture that comes from an endpoint path. The Key Vault pin lists `GetSecret` and `UpdateSecret` for the clients that send those shapes.

A test covers an operation when a `// covers: <short> <OperationId>` comment comes before its `#[test]` function and the test sends that request over HTTP to a running Azure Double. `<short>` is the service's short name in the registry, so two services can share an operation ID. The task reads those comments from the Rust sources under each `tests` folder in `crates`. Write one comment per operation; a test that covers several operations has several comments. Mark a test that sends the path the table lists, after the operation's endpoint path if the pin gives one, not only an alias, at the pinned API version. The task reads only the comments: reviewers, not the task, check that a marked test sends the operation over HTTP. The task fails on a marker before a test with an `#[ignore]` attribute, which a test run skips, and on a marker in a Rust source outside a `tests` folder. The table's `Implemented` status means a route names the operation and a marked test covers it; it claims no released-client evidence.

The operations of each pinned file live in [docs/services/specs.json](services/specs.json), so the task needs no network. Each entry there holds the service's `short` name, the `commit`, `api_version`, and `files` it was read at, the `newest_stable` version beside the pinned files at the pin's `api_version`, which the page's sentence names when it is newer than the pin's version, and its `operations`, each with its `id`, `method`, `path`, `file`, and the `line` of its `operationId`. `--check` compares the `short`, `commit`, `api_version`, and `files` with the pin, and each operation's `file` with the pin's files. With `--refresh`, the task first reads each pinned file at its commit from `raw.githubusercontent.com`, and the stable versions beside each file at the pin's `api_version` from the GitHub contents API, with `curl`, and writes the snapshot again. Each file must sit in a `stable/<version>/` or `preview/<version>/` folder; its version may differ from the pin's, as the Key Vault resource-manager file's does. A pin names a preview file when the released clients send its preview API version, such as `2026-05-01-preview`. For a file in a `stable/<version>/` folder, the newest stable version is the newest folder in that `stable` folder. For a file in a `preview/<version>/` folder, it is the newest folder in the `stable` folder beside that `preview` folder, and when the surface has no `stable` folder, it is the pin's `api_version`, so the page names no newer version. A preview version is newer than each stable version with an earlier date and older than the stable version with the same date, so `2026-05-01-preview` is newer than `2026-04-01` and older than `2026-05-01`. Run `--refresh` after adding or changing a pin, and commit the snapshot with the pin.

With `--check`, the task writes nothing and fails with one line for each finding. A finding is one of these:

- A table is stale, a pinned service has no page, `docs/services.md` doesn't exist, or a page lacks the two comments around its table.
- A page has an operations table, but its service has no pin.
- The snapshot has no entry for a pin, or more than one.
- The snapshot's entry was read at another commit, API version, or set of files than its pin.
- An operation in the entry comes from a file the pin doesn't list.
- The snapshot holds a service without a pin.
- A pin's `optional_version` names an operation that the pinned files don't define with a path that ends in a capture.
- A pin's `endpoint_paths` names a group that no operation ID in the pinned files starts with.
- A route names an operation that the pinned files don't define, or answers another method or path than the operation, or its template holds a query.
- A route names an operation, but its path isn't a string literal, or the method of its `Route` expression isn't written as `Method::<NAME>`.
- A route names an operation that more than one of the service's pinned files define, so the task can't tell which one it answers. Set `operation: None` in that `Route` expression, or leave `operation` out of the `#[route]`.
- A route outside every pinned service names an operation, or the files of more than one pinned service contain the route's file.
- A named operation has no `// covers:` comment for its service.
- A `// covers:` comment names a service without a pin or an operation that none of the service's routes name, no `#[test]` function follows it, the test it marks is ignored, or it sits outside a `tests` folder.

[cargo xtask lint](#cargo-xtask-lint) runs the check. After a change to a route, a covering test, or a pin, run the task without options and commit the pages it writes.

```console
$ cargo xtask coverage --check
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.04s
     Running `target/debug/xtask coverage --check`
The operations tables of 3 services and the API coverage table are current.
```

This run follows a change that removes the `// covers: arm Subscriptions_Get` comment from the subscription tests:

```console
$ cargo xtask coverage --check
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.05s
     Running `target/debug/xtask coverage --check`
crates/azure-double-arm/src/lib.rs:633 names the operation Subscriptions_Get, but no test has a `// covers: arm Subscriptions_Get` marker. Mark the HTTP test that sends it.
docs/services/arm/README.md has a stale operations table. Run `cargo xtask coverage`.
$ echo "exit $?"
exit 1
```

The task takes the workspace root as an optional last argument, which the [coverage tests](../xtask/tests/coverage.rs) use to run it on a small workspace.

## cargo xtask deny

This task checks every crate in `Cargo.lock` against the [dependency policy](dependency-policy.md) in [deny.toml](../deny.toml). To check another manifest against the same policy, add `--manifest-path <path to Cargo.toml>` after `deny`. The policy page shows its output and the tests that cover it. The task runs cargo-deny with `--color never`, because it reads cargo-deny's log. The output has no colors, even when `CARGO_TERM_COLOR` asks for them.

## cargo xtask dev-container-pins

The [dev container's Containerfile](../.devcontainer/Containerfile) repeats four pins of [xtask/ci/prepare.sh](../xtask/ci/prepare.sh), which prepares the CI and release containers: `RUSTUP_VERSION`, `RUSTUP_SHA256`, `RUSTUP_AARCH64_SHA256`, and `CARGO_DENY_VERSION`. This task compares each copy with the variable of the same name in the script. The [Contoso Expenses sample's Containerfile](../samples/contoso-dotnet/.devcontainer/Containerfile) and the [acceptance tools image's Containerfile](../factory/checks/acceptance/Containerfile) repeat the same pins except `CARGO_DENY_VERSION`, and the task checks them too. No file has a copy of its base image or Rust toolchain: both are build arguments with no default, which [xtask/ci/build-args.sh](../xtask/ci/build-args.sh) reads from [xtask/ci/azure-linux-image](../xtask/ci/azure-linux-image) and [rust-toolchain.toml](../rust-toolchain.toml). The task also checks that the [release workflow](../.github/workflows/release.yml) names one rust-crate-release revision in the release job's `uses:` line and `tool-ref` input and in the source job's `RCR_REF`. To check an edited copy of one of these Containerfiles, pass its path: `cargo xtask dev-container-pins <file>`. A copy whose path ends with the path of the sample's or the acceptance image's Containerfile has that file's pins, and any other copy has the dev container's.

When every pin matches, the task prints one `ok:` line for each Containerfile with the number of pins, one that confirms that the release tool revisions match, and exits with status 0. Otherwise it prints each finding and exits with status 1. The `dev_container` tests run the task on the workspace's Containerfiles, so a mismatch also fails the `test` step of `cargo xtask ci`.

## cargo xtask factory-windows

This task builds the four factory programs for Windows on Linux, so a Windows machine runs the factory without a Windows linker of its own. It builds `runner` and `agent-dispatch` from `factory-runner`, `prompts` from `factory-prompts-check`, and `acceptance` from `factory-acceptance-check` with `cargo build --release --locked --target x86_64-pc-windows-gnu`. It copies `runner.exe`, `agent-dispatch.exe`, `prompts.exe`, and `acceptance.exe` to `target/factory-windows` in the workspace, or to the folder after `--out-dir`, replacing an earlier copy, and writes `THIRD-PARTY-NOTICES.txt` there. It then prints the path of each file it wrote. The folder is in the workspace rather than in Cargo's target directory, so a container that mounts the checkout and sets `CARGO_TARGET_DIR` elsewhere still writes the files where the Windows machine sees them.

The task runs in the [dev container image](dev-container.md#build-the-factory-programs-for-windows), which has the target's standard library, the MinGW-w64 libraries the programs link statically, and the linker settings. Elsewhere the build fails, and the task names the image. Each executable links the MinGW-w64 runtime, winpthreads, and the GCC runtime libraries statically and loads only DLLs that Windows provides, so the folder needs no other file. `THIRD-PARTY-NOTICES.txt` holds the license texts of that runtime code and of every third-party crate the programs link on that target, generated as [cargo xtask notices](#cargo-xtask-notices) generates them, as [Windows factory programs](dependency-policy.md#windows-factory-programs) describes. After each build, the task reads the executable's import and delay-load import tables, prints each DLL it imports, and fails when one is outside its list of DLLs that Windows provides, `WINDOWS_DLLS` in [xtask/src/factory_windows.rs](../xtask/src/factory_windows.rs), and isn't a core API set (`api-ms-win-core-*`). The task's unit tests check its arguments, the files it writes, and that check, which they run on small executables they build in memory, one of which imports `libwinpthread-1.dll` and is refused. The CI `runtime (acceptance build image)` job runs the task in the image it builds from [.devcontainer/Containerfile](../.devcontainer/Containerfile).

## cargo xtask flags

This task checks the [feature flag](design/feature-flags.md) declaration in [crates/azure-double-flags](../crates/azure-double-flags) against the workspace version and the code that reads each flag. It runs every check that the design's [lifetime rule](design/feature-flags.md#the-lifetime-rule) and [stale references](design/feature-flags.md#stale-references) sections describe. The workspace version is the manifest's, whatever release tags the checkout has. With a nonempty `AZURE_DOUBLE_VERSION`, the task checks the flags against that version instead, as the [release workflow](releases.md#release-files) does. To check another folder laid out like the workspace, pass its path: `cargo xtask flags <root>`. The task then reads the workspace version from `<root>/crates/azure-double/Cargo.toml` and the Rust sources under `<root>/crates`, and checks them against the declaration it was built with.

When every check passes, the task prints one `ok:` line and exits with status 0:

```console
$ cargo xtask flags
...
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 10.15s
     Running `target/debug/xtask flags`
ok: workspace version <version>, declared flags: 1, flag reads: 0; no flag is at its remove-by version, and every read names a declared flag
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

This task runs the commands in a guide the way a reader runs them, and fails when a command fails or prints other output than the guide shows, so the guide can't drift from the product. Without an argument, it checks the [build guide](building.md). To check another guide, give its path relative to the repository root. The task needs Podman, so `cargo xtask ci` doesn't run it.

The task reads each fenced block whose info string has the word `runnable` after the language. Such a block holds one command, without a `$ ` prompt, so a reader can copy the block as it is, and a line that ends with `\` continues the command on the next line. A block whose info string is `console output`, right after it, holds the output that the guide shows. A `...` line stands for any number of lines, as in shortened output, and `[..]` within a line stands for any text, such as a time that differs on every run. Every other line and character must match exactly. A command without an output block must print nothing. Every command must exit with status 0. The task stops at the first command that fails, because later steps build on earlier ones.

A block may be indented, as it is in a numbered step. The task then reads each line of the block without the fence's indentation, as Markdown does. A guide must have at least one `runnable` block, so a guide whose blocks the task can't read fails instead of passing without running anything.

This guide step passes when `azure-double --version` prints exactly `azure-double 1.2.3`:

````markdown
```bash runnable
azure-double --version
```

```console output
azure-double 1.2.3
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
guide docs/building.md
image mcr.microsoft.com/azurelinux/core:4-2026120601@sha256:a240a9f782f535099cbf4d60d0e5876914c225d17d5953928cd0b32e826644d5
ok docs/building.md:108 $ rm -rf target/package && cargo xtask package
ok copy target/package: SHA256SUMS azure-double-<version>-dev+3f2c9a1b4d5e-x86_64-unknown-linux-gnu-install.sh azure-double-<version>-dev+3f2c9a1b4d5e-x86_64-unknown-linux-gnu.tar.gz
ok docs/building.md:122 $ sh target/package/azure-double-*-x86_64-unknown-linux-gnu-install.sh
skip docs/building.md:135 windows
ok docs/building.md:150 $ azure-double --version
ok docs/building.md:162 $ azure-double start (running)
...
ok docs/building.md:162 stopped with status 0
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

This task builds the release's container image for one architecture. It reads `target/package`, or the directory after `--dir`, which [cargo xtask package](#cargo-xtask-package) wrote. It picks the static Linux target for the architecture of Podman's machine, `x86_64-unknown-linux-musl` or `aarch64-unknown-linux-musl`, and checks that target's archive against `SHA256SUMS` and the archive checks of the package task. It copies the archive's executable into an empty context directory under `target/image` and runs `podman build --network none --platform linux/<architecture>` with [container/Containerfile](../container/Containerfile), tagged `localhost/azure-double:<tag>`, where `<tag>` is the version with `-` in place of any `+`, because an image tag can't hold `+`. It saves the image with `podman save --format docker-archive`, removes the name from Podman with `podman rmi --no-prune` and no `--force`, and compresses the archive with gzip at the default level 6 and time 0.

The task writes `azure-double-<version>-linux-amd64.tar.gz` or `azure-double-<version>-linux-arm64.tar.gz` and adds its line to `SHA256SUMS`. It prints that line, then `image localhost/azure-double:<tag> <image ID>`, then the directory. The [container image guide](container-image.md#run-a-release-image) shows how to load and run the file.

`podman load` and `docker load` read the compressed file as it is.

Before it writes the file, the task checks it the way [cargo xtask artifact-check](#cargo-xtask-artifact-check) and the package task's `--merge` do. The file must be a gzip stream with nothing after it, holding a tar archive of one image named `localhost/azure-double:<tag>`. The configuration and each layer must have the SHA-256 that their file names and the configuration give them. The configuration must name the target's architecture, Linux, the user `65532:65532`, and `/usr/local/bin/azure-double` as the entry point. The last layer must hold only that file, with mode `0755`, byte for byte the executable of the archive, and its parent directories, `usr`, `usr/local`, and `usr/local/bin`.

The task fails when the directory already holds the image file or its `SHA256SUMS` line, when the archive doesn't match `SHA256SUMS`, and when Podman already has an image named `localhost/azure-double:<tag>`, so it never removes an image it didn't build. Podman pulls the pinned base image when it doesn't have it. The package task refuses an output directory that holds a file it doesn't write, so build the package into a new directory before you run this task again.

```shell
cargo xtask package --target x86_64-unknown-linux-musl
cargo xtask image
cargo xtask artifact-check
```

## cargo xtask hooks

This task turns on the [pre-commit hook](local-checks.md#pre-commit-hook) for the clone that contains the current directory, by setting `core.hooksPath` to `.githooks` in the clone's own configuration. Linked worktrees share that configuration, and Git reads the path from each worktree's root. Run it once for each clone.

The task prints `The pre-commit hook is on for this clone and its worktrees.`, or `The pre-commit hook is already on.` when the setting is already there, and exits with status 0. It also keeps a path, such as an absolute one, that names one checkout's `.githooks` directory, and exits with status 0. Its message then says that every worktree of the clone runs the hook in that directory, not its own copy, and how to change that. It changes nothing and exits with status 1 when any configuration file, including your global one, sets `core.hooksPath` to a directory outside the clone's worktrees' `.githooks`, or when the clone's default hook directory holds a file that Git can run as a hook, because the setting would turn that hook off. Git's samples, hidden files, and on Unix files that aren't executable don't count. Its message gives the line that calls this repository's hook and runs it only in this clone and its worktrees, and names the directory whose `pre-commit` hook takes the line. Append the line to that shell script, or create it as an executable file, and leave the other hooks there. The message also says how to use only this repository's hooks in the clone. The line needs Git 2.31 or later. With an older Git, the message gives only the reason. The line names the clone's Git directory, so after you move the clone, run the task again and replace the line.

## cargo xtask input-cache

This task fills the input cache that `DOUBLE_INPUT_CACHE` names for [isolated workspace checks](hermetic-runs.md#input-cache). It downloads the locked crates with the account's Cargo settings, the portal's locked npm packages with the account's npm settings, the cargo-deny releases that `xtask/ci/prepare.sh` pins, the advisory database with the account's Git settings, and the system packages from the pinned image's repositories, and stores each file by its digest, after checking the digest that its lockfile or pin records, where one does. It names each package the configured source can't supply and asks no other registry for the crates, npm packages, and system packages. The `deny` part downloads the cargo-deny archives from GitHub whatever the account's mirror settings are, so on a machine that reaches only a mirror, pass `crates npm system`. `--manifest-path <path to Cargo.toml>` reads another workspace. Pass `crates`, `deny`, `npm`, or `system` after the directory to fill only those kinds of input; without one, the task fills all four.

## cargo xtask lint

This task runs the lint steps of the [standard CI suite](#cargo-xtask-ci): `fmt`, `clippy`, `doc`, `lint-fixtures`, `lint-map`, `content`, `coverage`, and `deny`, in that order. A step is a lint step when its entry in `STEPS` in [xtask/src/ci.rs](../xtask/src/ci.rs) sets `lint` to `true`. The lint steps build no executable, run no test, and need neither Node.js nor the portal's packages, so the task finishes sooner than `cargo xtask ci`. Use it for a quick check while editing. It doesn't replace `cargo xtask ci` before a commit, because it skips the build, the tests, and the `portal-assets` and `notices` steps.

The task runs each step with the command that `cargo xtask ci` runs and prints the same lines before and after it. It runs every step even after one fails. When all eight steps pass, the last line is `all 8 steps passed` and the task exits with status 0. When a step fails, the last line names each failed step and the task exits with status 1.

`cargo xtask lint --staged` runs only the rules of [cargo xtask lint-content](#cargo-xtask-lint-content), on the files staged for the next commit. It skips the other lint steps. The [pre-commit hook](local-checks.md#pre-commit-hook) runs it.

[Continuous integration](continuous-integration.md) runs this task in its own job, at the same time as the jobs that run the suite's other groups.

## cargo xtask lint-content

This task checks rules about the repository's text content. It lists every file that Git tracks, in the repository that contains the current directory, and reads each file that a rule covers, as the working tree holds it. With `--staged`, it lists only the files staged for the next commit and reads them as the index holds them, so unstaged edits don't change the result. It uses no network, so it runs in the offline CI lint job. It prints one line per finding, with the file, the line, and the fix, then a summary line. It exits with status 1 when it finds a problem, and with status 0 otherwise.

The task reports a text file that doesn't end with a newline when [.editorconfig](../.editorconfig) sets `insert_final_newline = true` for it. With `--staged`, it reads `.editorconfig` and `.gitattributes` as the index holds them. The last section of `.editorconfig` that matches the file's name and sets the property decides, and `unset` there means no newline is required. Property names and values ignore case. The task supports the section forms `*`, `?`, and one `{a,b}` group without `/`, and fails on any other form rather than guess what it matches. The rules read the contents of regular files only, and skip symbolic links and submodules. The script rule also matches a symbolic link by its name, without reading its target. They also skip a path that isn't UTF-8, which Git allows, because they name files as text. The final newline rule skips an empty file, a file with a NUL byte, and a file whose [.gitattributes](../.gitattributes) entry sets `-text`, `-whitespace`, or `linguist-generated`. Those attributes mark binary files, byte-for-byte copies, and files that a tool writes, such as NuGet's `packages.lock.json`. The task reads them as `git check-attr` does, so `.git/info/attributes`, a personal attributes file, and the system one count too. A setting there can skip a file in the hook that CI still checks.

The wording rules apply to the pages that the [documentation instructions](../.github/instructions/documentation.instructions.md) cover: Markdown under `docs/`, each `README.md`, `CONTRIBUTING.md`, and `AGENTS.md`, except files under a `fixtures` folder, which hold test data. They skip fenced code blocks, inline code, and lines that start with `>`, and read the rest of each line, including HTML comments. The two word rules leave out link targets, URLs, and paths, so a link to a file named `fold.rs` passes. A line fails when it has:

- One of the words `yet`, `currently`, `for now`, or `today`, in any case. The documentation instructions say to describe the product as it is, in present tense, and not to describe temporary conditions.
- One of the words that the documentation instructions avoid: `truth`, `honest`, `earn`, or `fold`, in any case and in each form, such as `earned` or `folding`. A word joined to another by `-`, `_`, or `.`, as in `two-fold` or `fold_left`, is another word, so it passes. The instructions also list `trust` and the verb `shape`. The rule leaves both out, because a certificate's trust and the shape of a response are the plain names of those things, and a word list can't tell them from a claim. A reviewer checks those two words and the "not X, but Y" contrast pair.
- A sentence that opens with `There is`, `There's`, or `There are`, which the [documentation instructions](../.github/instructions/documentation.instructions.md#writing-rules) list among the writing rules.
- A curly quote, which the same writing rules exclude.
- An em dash outside a quotation, which the same writing rules exclude. A quotation is the text between two straight double quotes on the line. On a line with an odd number of straight double quotes, the rule reports only an em dash before the first one.

The link rule applies to every tracked Markdown file, except files under a `fixtures` folder. It reads each inline link, image, and link reference definition. It skips fenced and indented code blocks, inline code, HTML comments, and a bracket after a backslash. It skips a target with a scheme, such as `https:` or `mailto:`, so it needs no network. Each other target has to name a file or a folder that Git tracks, counted from the linking file's folder, or from the repository's root when it starts with `/`. Names match by case, as they do on Linux and on GitHub. A line that starts with a label and `:` is a link reference definition only when one target follows, with at most a title in quotes or parentheses. With other text there, the line is prose, and the rule reads its inline links.

A target with a `#fragment` into a tracked Markdown file also has to name an anchor there. The rule reads the file's anchors with `anchors` from [azure-double-markdown](../crates/azure-double-markdown/src/lib.rs), which reads the file as CommonMark as `pulldown-cmark` implements it, with GitHub's tables and footnotes turned on, and gives each heading an anchor by GitHub's slug rule. A heading's anchor is its text as a reader sees it, in lowercase, with each space as `-`, and without any character other than `-` and a Unicode word character (a letter, a mark, a decimal digit, a connector such as `_`, or a joiner). A repeated anchor gets the smallest `-1`, `-2`, and so on that no heading above took, so `Setup`, `Setup-1`, `Setup` give `setup`, `setup-1`, `setup-2`. The `id` of an HTML element and the `name` of an `<a>` element are anchors too. The crate's documentation lists the cases its tests establish, such as headings in list items and block quotes, fences that end with their container, and `#` lines in code and HTML blocks, and the cases it doesn't handle. The rule claims nothing beyond those cases. It compares a fragment after it decodes each `%` escape with `decoded` from the same crate. The `lint-content` link rule skips line references such as `#L10` and `#L3-L9`, and fragments after a query. It also skips the fragment `top` and a fragment into a folder or into another kind of file. It doesn't read a link written as HTML, or a link in a Rust documentation comment. A link names another file, which the staged check may not see, so only the full check, without `--staged`, runs this rule.

The factory's `prompts --service-links` check shares only the anchor lookup and the fragment decoding with this rule: it finds anchors with `anchors` and compares a fragment, as written or decoded, with `names`, so the two agree on which anchors a page has and which anchor a fragment names. Its other link handling is its own, and [factory/README.md](factory/README.md#prompts-check-rules) describes it. It reads a link's path as written, it treats a query as part of the path, and it checks a line reference such as `#L10` as an anchor, so it rejects one unless the page has an anchor with that name.

The table rule applies to the same Markdown files as the link rule. It reads the tables with `tables` from [azure-double-markdown](../crates/azure-double-markdown/src/tables.rs), which reads a page as the [GitHub Flavored Markdown tables extension](https://github.github.com/gfm/#tables-extension-) defines: a table is a header row followed by a delimiter row, such as `|---|---|`, with as many cells, and the rows after them up to an empty line or another block, such as a heading or a fence. A table in a list item or a block quote counts. Each line that starts with `|` outside a code block has to be in a table. Otherwise GitHub renders the line as text with its pipes, as it does when an empty line splits a table, and the rule reports the first line of each such block. The rule also reports a row with another number of cells than its table's header, because GitHub drops the extra cells and leaves missing ones empty. Like GitHub, it splits a row at each `|` without a backslash before it, even in inline code, so write `\|` for a pipe inside a cell. The rule is in [xtask/src/content/tables.rs](../xtask/src/content/tables.rs).

The cell length rule applies to the Markdown files in `docs/services`, and reports each table cell there that shows more than 80 characters, because a longer cell is hard to read in a column. A cell that is only a method and a path may be longer, and so may the tables between the `operations`, `operations-matrix` and `coverage-matrix` markers, which other tools read cell by cell. It counts the characters of the rendered text, which it reads with `cell_texts` from [azure-double-markdown](../crates/azure-double-markdown/src/tables.rs). A link's target, an image, an HTML tag or comment, and the marks of emphasis and inline code don't count, and a table in a code block is no table. Each header cell counts too. The finding names the file, the line, and the length. To fix it, move the detail into a section below the table or into the code's documentation.

The pinned source rule applies to every tracked Rust and Markdown file. It reads each link whose target is a `blob` or `tree` URL on `github.com` with a full 40-digit commit, and whose text has the URL's repository and a short commit, such as `azure-rest-api-specs@fa06e2af`. The repository may come with its owner, in emphasis or code marks, or after other words. The URL's commit has to start with the commit in the text. A reader checks the text and opens the URL, so the two have to agree. The rule skips a link to a branch or a tag, and text with another name before the `@`, such as a file name or a version.

The package registry rule keeps committed files on the public registry of their ecosystem, `https://registry.npmjs.org/` for npm, crates.io for Rust, `https://api.nuget.org/v3/index.json` for NuGet, and PyPI for Python. It parses lockfiles, Cargo configuration, and `nuget.config`, so their formatting doesn't change the result, and it reports one that doesn't parse. It reports the `resolved` URL of a package record in a `package-lock.json` or `npm-shrinkwrap.json`, and the `source` of a package in a `Cargo.lock`. In a `.cargo/config.toml` or `.cargo/config`, it reports each `source` or `registries` entry other than `crates-io`, each key under `source.crates-io`, and `registries.crates-io.index`, so other settings for crates.io pass. In a `nuget.config`, it reports a source URL under `packageSources`, and it ignores comments and other sections. It also reports a `registry` setting or a `//` host line in a `.npmrc`, and any URL outside a comment in `requirements*.txt`, `constraints*.txt`, `pip.conf`, or `pip.ini` that names another source. It skips `tests/deny-fixtures`, which names other sources to test `cargo xtask deny`. Another registry can ask for authentication, so a build or a documented command that restores from it fails for a reader without access. If your environment requires another registry, set it when you run the command. The rule is in [xtask/src/content/registries.rs](../xtask/src/content/registries.rs).

The named pipe rule keeps `mkfifo` in one place. A test that needs a named pipe makes it with `Pipe::make` from [xtask/tests/support/pipe.rs](../xtask/tests/support/pipe.rs). The guard removes the pipe when it goes out of scope, including during panic unwinding. A test that is killed runs no guard. A leftover pipe can block a tool that opens it for reading in blocking mode. The rule reports each line of another tracked `.rs` file that contains `"mkfifo"` as a quoted string, even in a comment. The rule is in [xtask/src/content/pipes.rs](../xtask/src/content/pipes.rs).

The pinned version rule asks that container images, actions, and runners are named exactly, so that they change only through a commit. It skips generated `.lock.yml` workflows, whose pins `gh aw compile` writes, and `fixtures` folders.

It reports an image from `mcr.microsoft.com`, `ghcr.io`, `docker.io`, `quay.io`, `gcr.io`, `registry.k8s.io`, `public.ecr.aws`, `registry.access.redhat.com`, `registry.fedoraproject.org`, or an `azurecr.io` registry that has no digest, where these name it outside a comment line:

- Containerfiles, workflows, actions, shell and PowerShell scripts, the hooks, dev container configurations, and VHS tapes.
- The frontmatter of agentic workflows, and the fenced code blocks of Markdown pages.

It also reports an image without a digest that names no registry, such as `debian:12`, only in these places:

- A workflow's `container` and `services` images, a `docker://` action, and an action's `runs.image`.
- In a Containerfile, `FROM`, `COPY --from`, `RUN --mount`, the `syntax` directive, and an `ARG` default that `FROM` names.
- The image lists under `xtask/ci`.

A digest is `@sha256:` and 64 lowercase hex characters, and it ends the image's name. Only closing quotes and brackets and the punctuation of a sentence or a command may follow it.

In a workflow, an action, or agentic frontmatter, it reports:

- An action or reusable workflow without a full commit and a version comment.
- One that the rule's `ACTIONS` list doesn't name, because a pinned action can still download a tool at its latest release.
- A `latest` runner in `runs-on` or in a matrix.

The rule has limits:

- It checks no install commands, such as `cargo install`, `pip install`, or `npm install`, and no requirements files or tool versions.
- It doesn't see a short image name in a script, a Markdown page, a tape, or a dev container's `image`.
- It can't tell a command from text, so an image in an `echo` or a trailing comment is reported too.
- It leaves a name that a variable or a placeholder completes to whatever fills it in.
- It doesn't check a value where a YAML alias repeats it, only where its anchor is.
- It reads no Rust, so an image that code names isn't checked.

A `localhost/` image is built on the machine, and `contoso.azurecr.io` is Microsoft's example registry, so both pass. Any other name from one of these registries in an example, including one that a command pushes to, needs a digest or a placeholder. The `ALLOWED` list names each image that some files may name without a digest, such as the latest release in the installation steps, with the reason, and the full check reports a file or an action that no longer needs its entry. The rule is in [xtask/src/content/versions.rs](../xtask/src/content/versions.rs).

The layout rules keep the workspace quick to build and test as crates and tests are added, and only the full check runs them, because they compare several files. They read the members that the root [Cargo.toml](../Cargo.toml) lists, without the folders it excludes and without a member that is a workspace of its own, and they report a manifest that isn't valid TOML. The first rule reports a member that gives an external crate a version itself when the root manifest has it in `[workspace.dependencies]`, or when another member pins it too. A renamed dependency counts as the package it names. The finding names the manifest and line and says to write `workspace = true`. A crate that only one manifest uses may keep its version there, and a path dependency isn't external. The second rule applies to a crate that builds its integration tests as one executable, `tests/main.rs`: it reports a `.rs` file beside it that `main.rs` doesn't declare with `mod`, or name in a `#[path]` attribute, and that the manifest doesn't name as a `[[test]]` target. With `autotests = false`, Cargo never builds such a file, so its tests would pass by never running, and otherwise Cargo builds it as one more executable. The rules are in [xtask/src/content/layout.rs](../xtask/src/content/layout.rs).

The cloud name rule keeps the public cloud's hosts out of product code. Each of a cloud's names comes from the cloud profile that Azure Double runs under, which [azure-double-cloud](../crates/azure-double-cloud/src/lib.rs) defines, so a host written into the code would stay the public cloud's under [Azure Double's own cloud](start-azure-double.md#choose-the-addressing). The rule reads every tracked Rust file under a crate's `src` folder, except that crate's files. It reads the file as Rust tokens and reports each literal, such as a string, that holds a public cloud host or a name under one, in any letter case. The hosts come from the public profile: the host of each Resource Manager audience, Microsoft Graph's host, Key Vault's host, the v1.0 issuer host, and the instance discovery host, `management.core.windows.net`, `management.azure.com`, `graph.microsoft.com`, `vault.azure.net`, `sts.windows.net`, and `login.microsoftonline.com`. A name with more labels after the host, such as `management.azure.com.example`, or a longer label before it, such as `my-graph.microsoft.com`, doesn't name it. The rule skips doc comments, each item behind a `cfg` condition that is false outside tests, such as `#[cfg(test)]` or `#[cfg(all(test))]`, and the module files that only test code loads. It finds the file each `mod <name>;` declaration loads as the compiler does: from the module's name, or from a `path` attribute, including one that a `cfg_attr` whose condition holds in a production build applies. Inside an inline module, a declaration's file is under the folder named for that module, or under the folder that the inline module's own `path` attribute names, which is relative to the declaring file's folder for the outermost inline module, even in a file that isn't a crate root or `mod.rs`, and to the folder of the inline module around it for any other. A file, under `src` or outside it, is test-only only when a test-only declaration loads it, or it is under the folder of a test-only module found by name, no other declaration that the rule reads may load it, and it isn't a Cargo target's root. A declaration in a test-only file is test-only, so a chain of modules that only test code loads stays test-only through files outside `src`, and the rule skips each file under `src` in it. A declaration that isn't test-only keeps every file it may load read, so production wins when production and test code load the same file. The roots are the files Cargo compiles in production whatever else loads them: each crate's `src/lib.rs`, `src/main.rs`, the files in `src/bin`, each `main.rs` one folder below it and `build.rs`, which Cargo finds itself, and each library, binary or build script root that the crate's `Cargo.toml` names. A root that the manifest names replaces the one Cargo would find for the same target, as Cargo does: a `[lib]` `path` replaces `src/lib.rs`, a `[[bin]]` `path` replaces `src/bin/<name>.rs` and `src/bin/<name>/main.rs`, and also `src/main.rs` when the name is the package's, and a `build` value replaces `build.rs`. The rule reads the `mod` declarations of every file under `src` and of each root outside `src`, such as a build script, and follows each declaration that isn't test-only into every Rust file outside `src` that it may load, whose declarations it reads in turn. Modules can leave `src` and come back this way. A file outside `src` is production when a root or a declaration that isn't test-only in a production file loads it, and only then do its declarations keep the files they load read. It reports no literals outside `src`. When a declaration's file isn't settled, the rule reads every file it may load: a `path` that a `cfg_attr` with an unsettled condition may apply, on the declaration or on an inline module around it, leaves both the file or folder found by name and the one that path names read, and the modules of a file that a `path` attribute loads may be in either of two folders, so neither is skipped. A `path` whose value isn't a plain string, or that leaves the repository, could load any file, so the rule reads every file in that crate, and so does a crate whose manifest doesn't parse, names a root that way, or sets `autolib` or `autobins` to `false`, or whose root or module file outside `src` the rule can't read as Rust tokens. The rule sees only `mod` declarations, so a file that production code reaches another way, such as through `include!` or a macro that writes a `mod` declaration, can still be skipped when a test-only declaration loads it. Test code may name public hosts to check how Azure Double handles them. The rule finds a test module's file from the file that declares it, which the staged check may not see, so only the full check runs this rule. It doesn't check names under `.localhost`. The rule is in [xtask/src/content/cloud_names.rs](../xtask/src/content/cloud_names.rs).

The generated page rule reports each page that [cargo xtask pages](#cargo-xtask-pages) writes when the page differs from what its sources give. Only the full check runs it, because a page's sources lie across the repository. For [tables from a YAML file](#tables-from-yaml-files), it reports a marker or a YAML entry that stops a table from being written, at its line.

The test owner rule checks that each file under `crates/azure-double/tests/` has exactly one owner, and only the full check runs it. A service build may change only its service's `paths` in the [service registry](services/services.yaml) and the registry's top-level `shared` list, so a test file that no entry matches fails the build that must change it with `path-not-owned`. The rule reads the registry, and reports each tracked file under that folder that neither a service's `paths` nor `shared` matches, or that more than one of them matches. The finding names the file and, for a file with several owners, each owner, with `shared` for the list. A repository without the registry has no owners to check. The rule is in [xtask/src/content/owners.rs](../xtask/src/content/owners.rs).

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
4. Run `cargo xtask lint-fixtures`. The task prints an `ok` line for the new file and exits with status 0.

## cargo xtask lint-map

The [Rust conventions reference](../.github/skills/contribution-review/references/rust-conventions.md#lints-that-decide-a-convention) maps each review guideline that a lint decides to the lints that decide it. This task checks that map against `[workspace.lints]` in [Cargo.toml](../Cargo.toml). It fails, naming the lint, when the map omits a configured lint or lists one the workspace doesn't configure. It also fails, naming the source, when a link in the Source column of the reference's review checklist also appears in the Source column of the map, because the checklist covers only the conventions that no lint decides. The check reads no other checklist column. To check an edited copy of the reference, pass its path: `cargo xtask lint-map <file>`.

When the map matches, the task prints one `ok:` line with the number of configured lints and exits with status 0. Otherwise it prints one line for each finding and exits with status 1.

## cargo xtask notices

This task writes [THIRD-PARTY-NOTICES.txt](../THIRD-PARTY-NOTICES.txt), which a release carries, and the same text to `portal/dist/notices.txt`, which the executable embeds. The text starts with the notices of the portal's web assets from [portal/THIRD-PARTY-NOTICES.txt](../portal/THIRD-PARTY-NOTICES.txt), then the copyright file of musl, which the `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` executables link, then lists the license and notice texts of every Rust crate that any build of [cargo xtask package](#cargo-xtask-package) links, read from the dependency graph. That covers each release target and the other targets the task builds, so the same notices hold for every build. Run it after any change to `Cargo.lock` or to the portal's notices, and commit both files. With `--check`, the task leaves both notices files unchanged and fails when either file differs from what it would write, naming the file and each crate entry that was added, removed, or changed. `cargo xtask ci` runs the check. The [dependency policy](dependency-policy.md#release-notices) says which crates the file lists and what to do when a crate ships no license text. Add `--manifest-path <path to Cargo.toml>` to write or check the notices of another workspace. The task reads the packages that `release.rs` names in that workspace, for each target in its `BUILD_TARGETS`, and adds musl's copyright file there too.

With `--package <name>` and `--target <triple>`, each given once or more, and `--output <file>`, the task writes only the generated section, for builds of those packages on those targets, to that file. It leaves the release notices alone, doesn't take `--check`, and doesn't fail on an override those builds don't use, because the overrides serve the release. [cargo xtask factory-windows](#cargo-xtask-factory-windows) uses the same generation for the factory programs.

Before generating or checking the notices, the task runs `cargo fetch --locked` on the selected manifest. Cargo uses its configured package sources and offline setting. A fresh cache can download the locked dependencies when network access is enabled; an offline run needs those dependencies cached first. The task then reads the graph with `cargo metadata` and `cargo tree`, both with `--locked` and `--offline`. `--check` leaves both notices files unchanged; fetching can populate Cargo's cache.

The [notices tests](../xtask/tests/notices.rs) run the built task against isolated fixture workspaces. One selects the fixture's package on `x86_64-pc-windows-gnu` and checks that a crate only that target links is listed with its license text. One creates a local Git dependency and starts both generation and checking with an empty Cargo home. Its fetch reads only that repository on disk, so the test needs no network.

```console
$ cargo xtask notices
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.03s
     Running `target/debug/xtask notices`
Wrote THIRD-PARTY-NOTICES.txt and portal/dist/notices.txt: 23 Rust crates listed.
```

## cargo xtask package

This task builds the release profile of `azure-double`, the package that [xtask/src/release.rs](../xtask/src/release.rs) lists, for `x86_64-unknown-linux-gnu`, and writes three files to `target/package`, or to the directory after `--out-dir`: the installer, the `tar.gz` archive, and `SHA256SUMS`. This local build links the GNU C library of the machine that builds it, so it runs on machines whose GNU C library is at least as new as the newest `GLIBC_` version it requires, which depends on that machine. A release builds `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` instead, as described below. The [install section of the CLI guide](cli.md#install-the-cli) describes the files and how to install them. [xtask/src/package.rs](../xtask/src/package.rs) writes them.

The task runs in this order: it fetches the workspace's locked dependencies with `cargo fetch --locked`, reads the notices, offline, from the dependency graph that fetch just populated, and only then builds the release. Fetching first means the task works on a fresh checkout whose Cargo cache holds none of the workspace's crates, since [cargo xtask notices](#cargo-xtask-notices) reads `cargo metadata` and `cargo tree` with `--offline` and fails without a populated cache. When the task can't read a line of the build's output, or can't parse it as a Cargo message, it stops Cargo, waits for it to exit, and fails with `could not read cargo's messages while building azure-double: <error>`, where `<error>` is the reason the line couldn't be read or parsed.

The release ships `LICENSE.TXT` as `LICENSE`, and the text that [cargo xtask notices](#cargo-xtask-notices) writes as `THIRD-PARTY-NOTICES.txt`, with LF line endings. The task stops before the build when the committed notices are stale. Every archive entry is owned by root with time 0, so building the same commit again gives the same bytes. The task stops before the build when the output directory holds any file that this run doesn't write, such as an earlier version's archive, and names the files. It removes nothing. Building again into the same directory with the same version and options works. The version of an unreleased checkout changes with every commit, and gains `.dirty` when a tracked file differs from the commit. `.dirty` marks the checkout as modified, not which edits it holds, so a package of another edit to an already modified checkout gets the same version and file names and replaces the earlier files in the same directory; use a separate `--out-dir` to keep both. Remove the earlier files, or use a new or empty `--out-dir`, for another version, another target, or `--merge`. The files carry the [build version](releases.md#build-versions) of the checkout, which [cargo xtask version](#cargo-xtask-version) prints, such as `<version>-dev+3f2c9a1b4d5e` for a commit that no release tag names. The task prints `SHA256SUMS`, then the output directory:

```console
$ cargo xtask package --out-dir target/package
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 3.74s
     Running `target/debug/xtask package --out-dir target/package`
    Finished `release` profile [optimized] target(s) in 13.98s
ff6026cfbf665845922fa8454e905cd409766c762d82b18973656cc5ca452ca7  azure-double-<version>-dev+3f2c9a1b4d5e-x86_64-unknown-linux-gnu-install.sh
56bae951bef2d572015cddb85a861f98f72449a8981cca079e6cbb8c2b041962  azure-double-<version>-dev+3f2c9a1b4d5e-x86_64-unknown-linux-gnu.tar.gz
target/package
```

`--target x86_64-unknown-linux-musl` builds the release's Linux x86-64 files, the first target that `release.rs` lists, and `--target aarch64-unknown-linux-musl` builds its Linux arm64 files: the same three files, named for each target. Their executables link the musl C library statically, so they need no C library on the machine that runs them. [cargo xtask artifact-check](#cargo-xtask-artifact-check) installs and starts each one in each distribution image, on a machine of its architecture. Build each one on Linux on its own architecture, x86-64 or arm64, since the task sets up no cross compiler. The build compiles the C code in ring and aws-lc-sys with musl's C compiler, against musl's headers. Azure Linux has no musl package, so on Azure Linux 4, run `bash xtask/ci/prepare.sh musl` after the script's `system` step, which installs `make`, and its `tools` step, then put Cargo's `bin` folder on `PATH` before you run `cargo xtask package`. It builds musl for the machine's architecture from its release source, pinned by version and SHA-256, at the version that Rust's musl targets link, so the C code compiles against the headers of the library it links. It downloads the source from musl.libc.org, or, when that download or its checksum fails, from Debian's archive, which keeps the same release tarball. The checksum is the same for both. It installs its compiler as `x86_64-linux-musl-gcc` or `aarch64-linux-musl-gcc` in Cargo's `bin` folder, and adds Rust's musl target for the machine. When `CC_<target>`, such as `CC_x86_64_unknown_linux_musl` or `CC_x86_64-unknown-linux-musl`, names another compiler, that compiler must run instead. The value can name a wrapper before the compiler, such as `ccache x86_64-linux-musl-gcc`. A relative path in it becomes absolute, because the build scripts run in other folders. The `cc` crate splits the value at spaces, so a path can't hold one. Without a compiler that runs, the task stops before it runs Cargo, and the error names the command that failed. The task passes the compiler it checked to Cargo in both variables, which the `cc` crate reads before `TARGET_CC` and `CC`. After the build, the task checks how the executable links. It must be an ELF file, the executable format of Linux, for the target's CPU, x86-64 or arm64, of the executable or position-independent executable type. Its program headers must have the size the loader reads, lie in the file, and include a loadable segment of code. It must name no program interpreter, and its dynamic section, if it has one, must list no shared library.

`--target x86_64-unknown-linux-gnu` is the same as no `--target`. The task builds only these Linux targets. An unknown target stops the task before it builds:

```console
$ cargo xtask package --target riscv64gc-unknown-linux-gnu
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.04s
     Running `target/debug/xtask package --target riscv64gc-unknown-linux-gnu`
--target must be one of x86_64-unknown-linux-gnu, x86_64-unknown-linux-musl, aarch64-unknown-linux-musl, not riscv64gc-unknown-linux-gnu.
$ echo "exit $?"
exit 1
```

`--merge <directory> --merge <directory>` doesn't rebuild Azure Double or run Podman. It combines the files that the release workflow's two build jobs built and checked, one directory for each static target that `release.rs` lists, `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`, and takes no `--target`. Each directory holds one static build: its installer, its archive, `SHA256SUMS`, and optionally its container image, and nothing else. `SHA256SUMS` lists every other file in the directory, as [cargo xtask artifact-check](#cargo-xtask-artifact-check) reads it, and the files must have the checksums it lists, so the release holds the bytes that each build's own check passed. No file may be in both directories. The files together must be this version's release, with the installer and archive of each static target, and may hold each target's container image. They must pass the file checks that [cargo xtask artifact-check](#cargo-xtask-artifact-check) runs before it starts a container. `SHA256SUMS` and every file must be regular files, so the task refuses symbolic links and other special files. The output directory must be new or empty, and outside the input directories, so the merge never changes the files it reads, even when an output file would be a hard link to an input. The task refuses an output directory whose missing part holds `..`. Pass `--out-dir` when an input is `target/package`. The task writes the files unchanged into the output directory, with one `SHA256SUMS` that lists them in the order the build jobs write them: each target's installer, archive, and image. Each line is the line of that file in its directory's `SHA256SUMS`.

## cargo xtask pages

This task writes each documentation page that Azure Double generates from its sources, so the page shows what its sources hold. The pages are in `PAGES` in [xtask/src/pages.rs](../xtask/src/pages.rs). [Client endpoint probes](client-endpoints.md) comes from [cases.json](../tests/acceptance/client-endpoints/cases.json), which gives each results row its client package and outcomes and the text its client versions, and from [xtask/src/client_endpoints/page.rs](../xtask/src/client_endpoints/page.rs), which holds the rest of the page's text and rows. The [CLI guide](cli.md) comes from [xtask/src/cli_guide.rs](../xtask/src/cli_guide.rs), which holds its text and rows, and from [options.json](../crates/azure-double/src/cli/cloud/options.json), which declares the options of `azure-double cloud` for its option table and for `azure-double cloud --help`. The [crate table](architecture.md#workspace) of the architecture page comes from the root [Cargo.toml](../Cargo.toml) and each crate's manifest, as [xtask/src/crate_table.rs](../xtask/src/crate_table.rs) reads them: a row for each workspace member outside `factory` and `samples`, in path order, then for each crate the workspace excludes, with the crate's `description` as its role, or its `[package.metadata.architecture] role` when the description serves something else. Each is one plain sentence on one line, of at most 80 characters, and the task fails on a longer one or one with a line break, naming the manifest. Put a crate's detail in the `//!` documentation of its `lib.rs` or `main.rs`. For the crate table, the task writes only the text between the `<!-- crates:start -->` and `<!-- crates:end -->` comments. To change a generated page, change its sources, run the task, and commit the page with them. The task takes the workspace root as an optional argument, which the [pages tests](../xtask/tests/pages.rs) use to run it on a small workspace. It prints one line for each page, `Wrote <page>.` when it changed the page and `<page> is current.` otherwise:

```console
$ cargo xtask pages
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 9.81s
     Running `target/debug/xtask pages`
docs/client-endpoints.md is current.
docs/cli.md is current.
docs/architecture.md is current.
```

`--check` writes nothing and fails on a page that differs from what its sources give, or whose sources it can't render, such as a probe in `cases.json` that no results row shows or a crate without a `description` or with a long one, naming each such page; otherwise it prints `The generated pages are current.` [cargo xtask lint-content](#cargo-xtask-lint-content) runs the same check. It is a content rule, so the `content` step of [cargo xtask ci](#cargo-xtask-ci) and [cargo xtask lint](#cargo-xtask-lint) run it without a step of their own. The finding names the page and the command:

```console
$ cargo xtask lint-content
...
error: docs/client-endpoints.md:1: The page differs from what its sources give. Run `cargo xtask pages` and commit the result.
The tracked files break the content rules in 1 place.
$ echo "exit $?"
exit 1
```

### Tables from YAML files

A service page can keep its reference tables in YAML while its prose stays in Markdown. A `.yaml` file directly in a service's folder under [docs/services](services), such as [docs/services/azure-devops/operations.yaml](services/azure-devops/operations.yaml), holds the tables of the page with the same name beside it, such as `operations.md`, except that `reference.yaml` holds the tables of `README.md`. Write the page by hand, and mark where each table goes:

```markdown
<!-- table:reads:start -->
<!-- table:reads:end -->
```

The task writes the table between its markers and changes nothing else on the page. It ignores a marker inside a fenced code block, so a page can show one as an example. To change a row, edit the YAML file, run the task and commit both files. [xtask/src/operations.rs](../xtask/src/operations.rs) and its modules write these tables, and the task finds each YAML file, so a new one needs no code.

The YAML file holds status labels and entries grouped by their kind, and the task fails, naming the file and line, on any other key:

- `statuses`: a list of status labels, each with a `label` and its `meaning`. The table that lists them goes between the markers named `statuses`. Keep each meaning short: the rule on [table cells](#cargo-xtask-lint-content) limits a cell to 80 characters.
- `operations`, `cases`, `behaviors`, `scenarios`, `clients`, `settings`, `dependencies` and `contributions`: each a mapping from each table's name to the items of that kind that it shows.

Each table has a `heading` for its first column, an optional `prefix`, which the page names before the table as the start of each path in it, and `items`. Each kind of item has a schema, a type in [xtask/src/operations/schema.rs](../xtask/src/operations/schema.rs), which refuses a field that it doesn't declare and an item without a field that it requires:

| Kind | Item | Optional fields |
|---|---|---|
| `operations` | `method` and `path`, `name`, or all | `anchor`, `also`, `status`, `in_full`, and notes |
| `cases` | `request` | `in_full`, `answer`, `source` |
| `behaviors` | `behavior` | `status`, `in_full`, and notes |
| `scenarios` | `scenario` | `status`, `in_full`, `behavior`, `source`, and notes |
| `clients` | `name` | `in_full`, `version`, `setting`, `request`, `source` |
| `settings` | `name` | `in_full`, and what the setting holds or accepts |
| `dependencies` | `dependency` | None. `use` is required |
| `contributions` | `contribution` | None. `target` and `context` are required |

Every item needs a one-line `summary`, and what the first column shows must be one line of text too. An operation under [docs/services/azure-devops](services/azure-devops) also needs a `behavior`. The YAML file also holds other fields, such as the `behavior` of an operation or the `evidence` for it, each a string or a list of strings, except `also`. A `method` can list several methods, and `also` adds further methods and paths to an operation. The page shows one line per item, with its item, the summary, the status when any item in the table has one, and a `Details` link to the item's first line in the YAML file, such as `operations.yaml#L43`. A table that another program reads in its own layout, such as the portal's service catalog, adds a `contract` with a `summary`, an optional `marker`, and `columns`, each mapping a heading to a field of the items, with at least one column. The `item` column shows what the page's table shows, or `in_full` for an item that is shortened there. The task writes that table, with all its items, under a collapsed `<details>` element, between `<!-- <marker>:start -->` and `<!-- <marker>:end -->` comments when the contract names a marker.

The YAML file is plain YAML without anchors, aliases, tags, or several documents, and its comments are for its readers. A link to a heading on the page names the page, such as `operations.md#policy`, so that it works in the YAML file, and a table on the page shows it as a fragment, such as `#policy`. The wording and link rules of [cargo xtask lint-content](#cargo-xtask-lint-content) apply to the YAML file as they apply to Markdown under `docs/`.

The task refuses a page or a YAML file that is a link or isn't a regular file, or that sits under a linked folder, including a page with no YAML file. It replaces a changed page with a new file rather than writing into the old one.

The task assumes a trusted checkout in a workspace that only your own account can change. Its link checks aren't a security boundary for a workspace that others can write to.

Each table in the file needs its markers on the page, and each pair of markers needs its table. A page with markers and no YAML file fails too, so deleting or renaming the file can't leave old tables behind. With `--check`, the task fails on each page whose tables differ from what its YAML file gives, naming the page, the YAML file and the command that writes it, and at the line of a marker or a YAML entry that stops a table from being written. In this run, a table was edited by hand:

```console
$ cargo xtask pages --check
docs/services/azure-devops/operations.md: The tables differ from what docs/services/azure-devops/operations.yaml gives. Make the change in docs/services/azure-devops/operations.yaml and run `cargo xtask pages`.
$ echo "exit $?"
exit 1
```

The Azure DevOps provider's unit tests also read [operations.yaml](services/azure-devops/operations.yaml), and fail when a registered route has no operation or an operation names a route that the provider doesn't register.

## cargo xtask portal-assets

This task builds the static [portal](portal.md) into `portal/dist`. It runs the portal's `build.mjs` with Node.js, so install the portal's packages first, as the [portal README](../portal/README.md#build-and-open-the-portal) describes. [`cargo xtask ci`](#cargo-xtask-ci) and `cargo test -p xtask` both need Node.js on `PATH` and `portal/node_modules` installed (run `bash xtask/ci/prepare.sh portal` first); when either is missing, the task and its tests fail with a message naming the missing prerequisite instead of skipping. When the build fails for another reason, the task prints `portal asset build failed:` and the build's exit status, and exits with status 1.

Most of the [portal asset tests](../xtask/tests/portal_assets.rs) need Node.js and `portal/node_modules` installed. They run the real build against a throwaway copy of `portal/dist` (set with the `XTASK_PORTAL_DIST` environment variable the task reads), so a killed test run can't corrupt the real `portal/dist`. The stale module test does the same with a copy of `portal/extensions/modules`, set with `XTASK_PORTAL_MODULES`. The two missing-prerequisite tests point the task at a stand-in `portal` directory (`XTASK_PORTAL_DIR`) instead, so neither needs the real checkout.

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

When `portal/dist` is current, `--check` also runs `node extensions/build.mjs --check` in `portal`. That check builds the [portal extension host](design/portal-extension-host.md#check-the-host) and its modules in memory and names each file under `portal/extensions/dist` and `portal/extensions/modules` that differs. The modules hold the service catalog, which is built from each service's page and acceptance suite, so a change to either can make it stale. To update it, run `npm run build` in `portal` and commit the result.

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

`start` prints a new run ID, `create` makes a resource for a role and prints its name, and `cleanup` removes only the resources the run created. `create` rejects a role that breaks the [role rule](hermetic-runs.md#start-a-run-and-create-resources), such as `Client`, and exits with status 1.

The [hermetic runs page](hermetic-runs.md) describes the Podman resources, published ports, which commands can run at the same time, how cleanup recovers after an interruption, and the tests.

## cargo xtask sample

`cargo xtask sample <name> build` builds the dev container image of one sample under `samples/` from its Containerfile with Podman. `cargo xtask sample <name> test` builds it and then runs the sample's tests in that image with no network, as the sample's offline dev container does. `cargo xtask sample <name> run` builds it and then starts the sample in it with its browser ports published on this machine's loopback address, as [Run the sample on your machine](samples/contoso-dotnet.md#run-the-sample-on-your-machine) describes. The task needs only Podman and the Rust toolchain, and it builds the image for x86-64 or Arm machines without emulation. The sample's page says which hosts it was run on. The build context is the workspace, and the base image and Rust toolchain come from [xtask/ci/build-args.sh](../xtask/ci/build-args.sh), which the task reads itself and passes to the build as `--build-arg` flags, so it needs no shell. The image keeps the tag `localhost/<name>-sample:ci`, so a later run reuses its layers.

`cargo xtask sample <name> infra` compiles the sample's Bicep file with the Bicep CLI, which it takes from the `BICEP` variable or the `PATH`, and needs no Podman. It turns the CLI's telemetry off. It fails on any warning, and on a resource type or API version that the compiled template declares and that Azure Double's Resource Manager doesn't serve. A module compiles to a deployment, which Azure Double doesn't serve either, so the check reads the module's nested template and leaves the deployment itself out.

The [Samples workflow](../.github/workflows/samples.yml) runs `infra` and then `test` for each sample in its matrix. The Contoso Expenses sample's tests run its HTTP tests, and its browser tests skip because the image has no browser. A name that isn't in the table in [xtask/src/sample.rs](../xtask/src/sample.rs) is an error that lists the samples.

## cargo xtask sbom

`cargo xtask sbom --output <file>` writes the software bill of materials of a release build of the checkout, as an SPDX 2.3 JSON document. It lists the crates that the static executables of a release link, the portal's npm packages that aren't development dependencies, the Rust standard library, and musl. The [release workflow](releases.md#verify-a-release) attaches it to each release and signs it for a dispatched one.

## cargo xtask version

This task prints the [build version](releases.md#build-versions) of the checkout: the version that `azure-double --version` prints in the files that [cargo xtask package](#cargo-xtask-package) builds, and that names those files and the image. It reads the version of `azure-double` from `cargo metadata`, `AZURE_DOUBLE_VERSION`, and Git. For a commit that no release tag names, it prints the development version that names the commit:

```console
$ cargo xtask version
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.04s
     Running `target/debug/xtask version`
<version>-dev+3f2c9a1b4d5e
```

A changed tracked file adds `.dirty`, such as `<version>-dev+3f2c9a1b4d5e.dirty`, and a checkout without Git prints `<version>-dev`. `<version>` is the version in `crates/azure-double/Cargo.toml`. An `AZURE_DOUBLE_VERSION` that isn't a release version, such as `1.2.0` or `1.2.0-next.3`, or a development version of the manifest's version stops the task with an error that names the variable.

## cargo xtask verus

This task checks each listed executable function against its current `ensures` clause. The task cannot tell whether a clause is correct or strong enough to specify the intended behavior. Compare the state store's clause with the [precondition proof](design/state-store.md#precondition-proof), and the Graph page range's clause with the [Graph page contract](services/graph/routes.md#routes-and-queries).

The [CI workflow](continuous-integration.md#verus-proofs) runs it separately from `cargo xtask ci`. Ordinary builds and tests need no Verus installation. [Prepare the pinned tools and run the proofs offline](local-checks.md#verify-the-verus-proofs).

The `[[proofs]]` list in the [tool pins](../xtask/ci/verus.toml) names each proof package, its production package and source, and the full production paths of the executable functions it verifies:

```toml
[[proofs]]
manifest = "crates/azure-double-state/verus/Cargo.toml"
package = "azure-double-state-proof"
production = "azure-double-state"
source = "crates/azure-double-state/src/lib.rs"
functions = ["azure_double_state::Precondition::check"]
```

The listed manifests must be exactly the ones outside `tests/` that set `package.metadata.verus.verify = true`. Each proof package must build its library from the listed source. The production package's library or one of its binaries must compile that source as its crate root or as a module that `mod` declarations reach. The task reads those declarations as Rust tokens, as the [cloud name rule](#cargo-xtask-lint-content) does, so comments, doc comments, inline modules and attributes split across lines read as the compiler reads them. A `cfg` condition is evaluated as a production build sets it: `test` is false, and `all`, `any` and `not` combine their conditions. A `cfg_attr` applies its attributes when its condition holds there and none when it is false, so `cfg_attr(not(test), cfg(test))` makes a module test code. A module behind a condition that is false there, such as `cfg(test)` or `cfg(all(test))`, or whose file a `path` attribute names, doesn't count, and `cfg(not(test))` keeps a module. A declaration on the way to the source behind any other condition, such as a feature or a target, stops the task with its file, line and condition, because the task can't settle whether a production build compiles it. So does a `cfg_attr` whose condition is unsettled and whose attributes include `cfg`, `cfg_attr` or `path`, and a `cfg_attr` that applies a `path`. Each function must be in that source, named by the crate that compiles it: a binary's crate name is its target name with `-` replaced by `_`. The Graph page range, for example, is `azure_double::graph::range::page` because the `azure-double` binary declares `mod graph;` and `graph.rs` declares `mod range;`. A manifest, package or source listed twice, or a function listed twice in one proof, stops the task.

`cargo xtask verus --list-manifests` prints each listed proof's manifest, one per line, read with the same parser as the check, and verifies nothing. Because the list is one path per line, the parser rejects a manifest path that contains a line feed or carriage return, and both the listing and the check stop with an error that names the proof's package. [Preparation](continuous-integration.md#verus-proofs) fetches the proofs' locked crates from that list.

The task checks each proof's own locked dependencies with [cargo xtask deny](#cargo-xtask-deny), then runs Verus on each proof package, the **root**, in turn. The roots share one fresh build folder, so the first one compiles and verifies `vstd` and the others reuse that build: in one local run the state store root took 77,250 milliseconds and the Graph root 1,851. No root reuses a result from an earlier run. The task rejects a root's partial or empty result or a verifier error. Each listed function needs exactly one successful result in executable mode in its own root's report. A missing, duplicate or failed result, or a result from another root, fails the task even when every other function passes. The separate `vstd` result and generated methods cannot establish a proof.

Keep the checkout unchanged during verification. The task reads the manifests, the listed sources and the module files that reach them, the proof lockfiles, the tool pins and the dependency policy before and after the check. It fails if those reads differ. It cannot detect an edit that another process undoes between the two reads.

On success the task exits with status 0. After the dependency reports, the last line is JSON, shown here on several lines:

```json
{
  "duration_ms": 79104,
  "errors": 0,
  "roots": [
    {
      "duration_ms": 77250,
      "manifest": "crates/azure-double-state/verus/Cargo.toml",
      "package": "azure-double-state-proof",
      "source": "crates/azure-double-state/src/lib.rs",
      "targets": [
        {"function": "azure_double_state::Precondition::check", "mode": "exec", "success": true}
      ],
      "verified": 15
    },
    {
      "duration_ms": 1851,
      "manifest": "crates/azure-double/verus/Cargo.toml",
      "package": "azure-double-graph-proof",
      "source": "crates/azure-double/src/graph/range.rs",
      "targets": [
        {"function": "azure_double::graph::range::page", "mode": "exec", "success": true}
      ],
      "verified": 8
    }
  ],
  "verified": 23,
  "verus": "0.2026.12.13.c2ee748"
}
```

| Field | Meaning |
|---|---|
| `verus` | The verifier version |
| `verified` | The functions verified across all roots |
| `errors` | The verification errors, always 0 on success |
| `duration_ms` | All verifier runs in milliseconds, including dependencies |
| `roots[].package`, `manifest`, `source` | The proof package, its manifest and the production source it builds |
| `roots[].verified` | The functions verified in that root |
| `roots[].duration_ms` | That root's verifier run in milliseconds; the first root includes `vstd` |
| `roots[].targets[]` | Each listed function by its production path, with its mode and result |

On failure the task exits with status 1 and prints the cause to standard error. Each verification failure starts with the root's package and manifest, such as `azure-double-state-proof (crates/azure-double-state/verus/Cargo.toml):`. The task still runs the other roots, so it reports every failing root at once.
