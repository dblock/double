# Emulator architecture

This page describes the code of the Azure Double emulators and Portal as it exists in the repository: the Rust workspace, its crates, and how they relate. The [factory design](factory/README.md) describes the factory that builds the emulators. The [documentation overview](overview.md) links to every other page.

## Workspace

The [Resource Manager provider](../crates/azure-double-arm/src/lib.rs) builds [cloud metadata](services/arm/README.md) from the running listeners. Registration precedes sign-in, so this public route needs neither a token nor a tenant.

The [Microsoft Graph provider](services/graph/routes.md) in [src/graph.rs](../crates/azure-double/src/graph.rs) reads the same `Arc<Directory>` as the management API. Each request retains one tenant snapshot. [Graph's authentication module](../crates/azure-double/src/graph/auth.rs) selects the authority and applies [Graph's audience and caller rules](services/graph/routes.md#local-authentication). The [shared bearer check](../crates/azure-double/src/bearer.rs) fetches discovery metadata and signing keys over HTTP rather than calling the identity provider's Rust code. It verifies the signature, issuer, audience and lifetime using the service clock. Synchronous provider calls run on blocking workers so a provider can request another listener without stopping the listener runtime.

The server gives each provider call a gate over the instance's authorizer. Graph and Key Vault send the results of their own checks through that gate. The standard authorizer keeps each provider's decision and response unchanged.

The root [Cargo.toml](../Cargo.toml) lists the members of Azure Double's Cargo workspace. The [lint fixtures](../tests/lint-fixtures) crate sits outside the workspace, so its deliberate lint violations never fail a workspace build.

The graph shows how the emulator crates, Portal build, and lint fixtures fit together:

```mermaid
graph LR
    subgraph workspace["Cargo workspace"]
        cli["azure-double<br/>command-line program"]
        server["HTTP server<br/>one listener per port, HTTP or HTTPS;<br/>HTTPS hosts on one port share it,<br/>routed by SNI and Host"]
        contract["azure-double-provider<br/>provider contract"]
        example["azure-double-provider-example<br/>contract test provider"]
        directory["azure-double-directory<br/>shared Microsoft Entra tenant store"]
        mail["azure-double-mail<br/>fake email system"]
        entra["azure-double-entra<br/>authority provider"]
        keyvault["azure-double-keyvault<br/>Key Vault secrets provider"]
        devops["azure-double-devops<br/>experimental DevOps provider"]
        embedded["Embedded Portal assets"]
        xtask["xtask<br/>development tasks"]
        state["azure-double-state<br/>versioned state engine"]
        flags["azure-double-flags<br/>feature flag declaration and state"]
        ambient["azure-double-ambient<br/>time, space, and randomness sources"]
        tls["azure-double-tls<br/>installation root and TLS configuration"]
        portalext["azure-double-portal-extension<br/>what providers add to the portal"]
    end
    fixtures["tests/lint-fixtures<br/>excluded from the workspace"]
    portal["portal<br/>static pages, built with Node.js"]
    policy["Cargo.toml and clippy.toml<br/>lint policy"]
    xtask -- "runs Clippy on" --> fixtures
    xtask -- "builds" --> portal
    cli --> server
    cli -- "lists providers for" --> contract
    server -- "dispatches routes through" --> contract
    server -- "serves management operations through" --> contract
    server -- "keeps fault rules in" --> state
    example -- "implements" --> contract
    example -- "keeps its items in" --> state
    directory -- "implements" --> contract
    directory -- "keeps tenants in" --> state
    entra -- "reads tenant snapshots from" --> directory
    entra -- "implements" --> contract
    entra -- "keeps signing keys and grants in" --> state
    keyvault -- "reads tenant snapshots from" --> directory
    keyvault -- "implements" --> contract
    keyvault -- "keeps secrets and deleted secrets in" --> state
    keyvault -- "reads the service clock from" --> ambient
    devops -- "implements" --> contract
    devops -- "keeps projects and Git state in" --> state
    devops -- "reads the service clock from" --> ambient
    cli -- "shares one directory with providers" --> directory
    mail -- "keeps inboxes in" --> state
    mail -- "implements" --> contract
    mail -- "reads the time from" --> ambient
    cli -- "manages the installation root with" --> tls
    server -- "serves HTTPS with certificates from" --> tls
    server --> embedded
    portal -- "build output embedded in" --> embedded
    portal -- "extension host embedded in" --> portalext
    xtask -- "reads workspace lints from" --> policy
    policy -- "applies to" --> cli
    policy -- "applies to" --> contract
    policy -- "applies to" --> xtask
    policy -- "applies to" --> state
    policy -- "applies to" --> flags
    policy -- "applies to" --> directory
    policy -- "applies to" --> mail
    policy -- "applies to" --> ambient
    policy -- "applies to" --> tls
    policy -- "applies to" --> portalext
    cli -- "creates the one service clock with" --> ambient
    cli -- "creates the one set of feature flags and serves the flag commands with" --> flags
    example -- "runs its executable through" --> cli
    server -- "dates throttling errors and serves the time commands with" --> ambient
    example -- "issues and checks token lifetimes with" --> ambient
    ambient -- "keeps the service clock in" --> state
    flags -- "keeps whether each flag is on in" --> state
    xtask -- "checks the flag declaration and the reads in the code with" --> flags
```

| Crate | Path | Role |
|---|---|---|
| `azure-double-arm` | [crates/azure-double-arm](../crates/azure-double-arm) | The Azure Resource Manager provider. It serves the cloud metadata that `az cloud register` reads; it doesn't implement resource operations. |
| `azure-double` | [crates/azure-double](../crates/azure-double) | The command line and server. [build.rs](../crates/azure-double/build.rs) finds provider declarations in Cargo manifests. [assembly.rs](../crates/azure-double/src/assembly.rs) starts the selected services through the [registry](registry.md), shares the service clock, [feature flags](../crates/azure-double/src/flags.rs), and request log, and adds the [service report](../crates/azure-double/src/service.rs). The [CLI](../crates/azure-double/src/cli.rs) and [Portal HTTP listener](../crates/azure-double/src/server/manage.rs) use the same [management catalog](../crates/azure-double/src/management.rs). [src/bearer.rs](../crates/azure-double/src/bearer.rs) checks a bearer token for a provider in the executable against a tenant the directory already holds; the provider supplies the authority and audiences and applies its own caller rules. The [server](../crates/azure-double/src/server.rs) serves the provider routes and portal on loopback by default. The managed identity listener uses its own HTTP address so released clients can reach it at the Azure Instance Metadata Service address. |
| `azure-double-provider` | [crates/azure-double-provider](../crates/azure-double-provider) | The contract between the server and the providers that emulate Azure services: the `Provider` trait, routes, hosts, command groups, management operations, and the [authorization gate](../crates/azure-double-provider/src/authorization.rs). [Providers](providers.md) describes it. The [control plane design](design/arm-control-plane.md) proposes how providers declare resource types. |
| `azure-double-directory` | [crates/azure-double-directory](../crates/azure-double-directory) | The Microsoft Entra tenant store that every provider which reads the directory shares: tenants made of Microsoft Graph resources and their Azure Resource Manager subscriptions, imported as one document and changed through the `tenant` management commands. [Manage Azure Double](management.md#tenants) describes it. |
| `azure-double-mail` | [crates/azure-double-mail](../crates/azure-double-mail) | The [fake email system](mail.md). A `Mailbox` handle keeps per-address inboxes in the state engine and stamps each message with the service clock. A provider can take a clone of the handle in its constructor and call `deliver` to send mail, and the `Mail` provider declares the [management operations](mail.md#the-mail-provider) that list, read, and delete messages and import and export inboxes through the same handle. |
| `azure-double-entra` | [crates/azure-double-entra](../crates/azure-double-entra) | The [authority provider](services/entra/README.md). Its [account picker](../crates/azure-double-entra/src/pages.rs) reads immutable snapshots through `DirectoryRead` and `TenantRead` from the same directory as the management provider. Its own versioned stores retain per-tenant signing keys, codes, refresh grants, and browser sessions. It selects application permissions from resource-specific assignments and checks registered client credentials on each confidential grant. The `aws-lc-rs` dependency generates RSA key material; `ring` signs RS256 tokens, verifies PS256 client assertions, and computes S256 challenges and certificate thumbprints. |
| `azure-double-keyvault` | [crates/azure-double-keyvault](../crates/azure-double-keyvault) | The [Key Vault secrets provider](services/key-vault/README.md), with versioned secret state, local authority discovery and bearer validation. It reads the runtime's shared directory to resolve callers and declares its listener configuration through the management contract. |
| `azure-double-provider-example` | [crates/azure-double-provider-example](../crates/azure-double-provider-example) | A provider that exists to test the contract, and the `azure-double-example` executable that serves it. Its tests start that executable and check each route over HTTP. |
| `azure-double-devops` | [crates/azure-double-devops](../crates/azure-double-devops) | The [Azure DevOps provider](services/azure-devops/README.md) resolves project names to IDs within the requested organization before Git and review operations. It shares SDK-created or imported PR state with the reviewer and thread APIs, and serves the original addressable VSIX assets from the optional DevOps listener. |
| `azure-double-tls` | [crates/azure-double-tls](../crates/azure-double-tls) | [src/root.rs](../crates/azure-double-tls/src/root.rs) manages the installation root, a certificate authority unique to one installation and limited to `localhost` and the loopback addresses. [src/host_certificate.rs](../crates/azure-double-tls/src/host_certificate.rs) checks operator-supplied host certificates, and [src/resolver.rs](../crates/azure-double-tls/src/resolver.rs) selects a certificate for each TLS handshake. The [certificates design](design/certificates.md) describes these parts, and the [CLI guide](cli.md#manage-the-installation-root) shows the commands that manage the root. |
| `azure-double-ambient` | [crates/azure-double-ambient](../crates/azure-double-ambient) | The sources that one environment's services read for ambient conditions: the clock, the location, the Azure region, the caller's network address, and seeded identifiers. Its `ServiceClock`, in [src/service_clock.rs](../crates/azure-double-ambient/src/service_clock.rs), is an instance's one service clock, kept as one entry in an `azure-double-state` store. [Ambient sources](ambient-sources.md) describes each source and how to test with it. |
| `azure-double-portal-extension` | [crates/azure-double-portal-extension](../crates/azure-double-portal-extension) | What an installed provider adds to the portal: [src/declaration.rs](../crates/azure-double-portal-extension/src/declaration.rs) declares the tabs, the pages, the header action, the search providers, and the files, and [src/registry.rs](../crates/azure-double-portal-extension/src/registry.rs) checks the declarations of the installed providers, leaves out and reports a provider whose declaration breaks a rule, builds the descriptor the portal reads, and looks up the files to serve. [src/host.rs](../crates/azure-double-portal-extension/src/host.rs) embeds the extension host that [portal/extensions](../portal/extensions) builds. The [portal extensions design](design/portal-extensions.md) describes the declarations, and the [portal extension host design](design/portal-extension-host.md) describes the host. |
| `azure-double-state` | [crates/azure-double-state](../crates/azure-double-state) | The versioned state engine: one environment's entries, written under HTTP-style preconditions without locks. The [state engine](#state-engine) section below describes it. |
| `azure-double-flags` | [crates/azure-double-flags](../crates/azure-double-flags) | The one declaration of every [feature flag](design/feature-flags.md), with its description, versions, and remove-by version, and `Flags`, which holds whether each flag is on in one instance and keeps each flag in an `azure-double-state` store. [cargo xtask flags](xtask.md#cargo-xtask-flags) checks the declaration against the workspace version and the code that reads each flag. |
| `xtask` | [xtask](../xtask) | Development tasks, run as `cargo xtask <task>`. The [xtask page](xtask.md) describes each task. [src/ci.rs](../xtask/src/ci.rs) runs the standard CI suite, which the [CI workflow](../.github/workflows/ci.yml) runs on every pull request. [src/run.rs](../xtask/src/run.rs) gives each check a [hermetic run](hermetic-runs.md) whose Podman resources and directories cleanup removes without touching anything else. |
| `lint-fixtures` | [tests/lint-fixtures](../tests/lint-fixtures) | Deliberately incorrect code that proves each lint in the policy fires. |

The `ci_concurrent` engine-host test starts two detached worktrees at the same commit and checks that their acceptance containers run concurrently without sharing run-owned names, ports, or manifests. The [hermetic runs guide](hermetic-runs.md#concurrent-engine-host-check) documents its command and host requirements.

The [portal](../portal) folder sits outside the Cargo workspace. Its `build.mjs` renders static pages, bundles the management, directory, fault, and feature flag page scripts, writes the Fluent 2 light and dark theme tokens into `shell.css`, and bundles the [Fluent UI](https://github.com/microsoft/fluentui) link and switch components; the tracked `portal/dist` output is embedded in the executable. The server in [src/server.rs](../crates/azure-double/src/server.rs) binds a listener for each port its hosts use, on `127.0.0.1` except for the managed identity listener, which listens on its origin's address. `--bind` moves every listener but the portal's and the managed identity listener to the addresses it names, and the server makes each IPv6 socket accept only IPv6 connections through [socket2](https://docs.rs/socket2), so that a listener can bind both `0.0.0.0` and `::` on one port. A listener serves plain HTTP unless `start` gives it an HTTPS origin, through [Tokio rustls](https://github.com/rustls/tokio-rustls) and a certificate from `azure-double-tls`. HTTPS hosts whose origins give the same port share one listener, which routes each request to a host by the TLS server name (SNI) the client sent and the request's `Host` header, as [src/server/hosts.rs](../crates/azure-double/src/server/hosts.rs) does. A request is answered only by the routes of its host, as [src/server/routes.rs](../crates/azure-double/src/server/routes.rs) matches them. On the Portal listener, a request under `/api/management` goes to the management API; any other request that no route matches gets the fixed asset table or `/api/status`, which reports the active version, address, and capabilities. A [fault rule](management.md#fault-rules) can intercept a matching request before any route does. [src/server/respond.rs](../crates/azure-double/src/server/respond.rs) answers each request. The server hands each connection to the same request handling whatever byte stream carries it, so a TLS listener changes only how a connection is accepted. It uses [Hyper](https://hyper.rs/) for HTTP and [Tokio](https://tokio.rs/) for the runtime, signals, and listeners instead of implementing HTTP parsing itself. The [Portal guide](portal.md) describes the user experience, and the [portal README](../portal/README.md) describes building and checking its assets.

The workspace pins its toolchain in [rust-toolchain.toml](../rust-toolchain.toml) and its formatting in [rustfmt.toml](../rustfmt.toml).

The [release workflow](releases.md) uses rust-crate-release for version, generated release notes, tag, and GitHub Release changes. Its configuration invokes the existing `cargo xtask ci` checks; the release tool is not a dependency of the shipped executable. Two jobs before it build the macOS and Linux release files with `cargo xtask package` and check them with `cargo xtask artifact-check`, and the release tool attaches those files, as [Release files](releases.md#release-files) describes.

## Service clock

Each executable passes its [service declarations](registry.md) to [`azure_double::run`](../crates/azure-double/src/lib.rs). The [assembly](../crates/azure-double/src/assembly.rs) starts one `ServiceClock` and offers it as the `CLOCK` dependency. A service that uses time declares that dependency and reads the clock from its build handles. The fault rules, DevOps, and the example provider use the same clock as the built-in `time` operations. The clock keeps its mode and instant as one entry in an `azure-double-state` store, so a change with a stale `If-Match` fails without a lock. [Manage Azure Double](management.md#service-time) describes the commands.

The assembly also supplies one `Flags` store through the `FEATURE_FLAGS` platform handle. The built-in `flag` operations and providers that need the handle share the same store. [Feature flags](design/feature-flags.md) describes the design and [Manage Azure Double](management.md#feature-flags) the commands.

## State engine

The standalone `azure-double-state` crate provides the state engine's `Store`, in [crates/azure-double-state/src/lib.rs](../crates/azure-double-state/src/lib.rs). The example provider keeps its items in it, the tenant store keeps its tenants in it, the server keeps its fault rules in it, and the service clock keeps its one entry in it. A store maps keys to values, and each successful put gets a new version, the way a service issues an `ETag`. Every write carries a precondition on the entry's current version, so a write based on a stale read fails with `PreconditionFailed` and changes nothing. A snapshot captures the whole store, and restore or reset replaces it in one step.

The [simulation depth proposal](design/simulation-depth.md) explains how a test distinguishes a change in stored state from an operation that runs locally. The [state store design](design/state-store.md) describes the engine:

- [Why the store keeps its state in memory](design/state-store.md#decision), measured against SQLite.
- [Versions and preconditions](design/state-store.md#versions-and-preconditions), with the HTTP header each precondition matches.
- [Concurrency](design/state-store.md#concurrency): how a write proceeds without locks.
- [Tests](design/state-store.md#tests): what each test checks.

The crate's API documentation is in its source, and `cargo doc -p azure-double-state --open` renders it. The `Store` documentation has an example that creates a store, writes with a precondition, and reads the entry back. The example runs as a doc test.

## Test the state engine

The reference model in [support/model.rs](../crates/azure-double-state/tests/support/model.rs) is the specification. When the engine and the model disagree, fix the engine.

Run the crate's tests from the repository root. [state_conditional_write.rs](../crates/azure-double-state/tests/state_conditional_write.rs) checks each precondition, restores, a snapshot from another store, and concurrent writers, [linearizability.rs](../crates/azure-double-state/tests/linearizability.rs) checks concurrent histories under thousands of thread schedules, and [reference_model.rs](../crates/azure-double-state/tests/reference_model.rs) compares the store with a [model](../crates/azure-double-state/tests/support/model.rs) of the same behavior over 1024 generated operation sequences. This run is shortened after the command; the cut lines compile the dependencies:

```console
$ cargo test --locked -p azure-double-state
...
    Finished `test` profile [unoptimized + debuginfo] target(s) in 8.03s
     Running unittests src/lib.rs (target/debug/build/azure-double-state/79d65cfe827e8c2f/out/azure_double_state-79d65cfe827e8c2f)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

     Running tests/linearizability.rs (target/debug/build/azure-double-state/bfdd62177aaa5441/out/linearizability-bfdd62177aaa5441)

running 3 tests
test unconditional_writes_to_different_keys_are_linearizable ... ok
test conditional_writes_on_one_version_are_linearizable ... ok
test restore_and_reset_during_writes_are_linearizable ... ok

test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.92s

     Running tests/reference_model.rs (target/debug/build/azure-double-state/290a951185743619/out/reference_model-290a951185743619)

running 1 test
test store_matches_the_reference_model ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.00s

     Running tests/state_conditional_write.rs (target/debug/build/azure-double-state/19a536e3ca925256/out/state_conditional_write-19a536e3ca925256)

running 8 tests
test absent_precondition_fails_when_the_entry_exists ... ok
test exists_and_matches_fail_when_the_entry_is_absent ... ok
test saved_version_matches_immediately_after_restore ... ok
test store_rejects_a_snapshot_of_another_store ... ok
test version_discarded_by_a_restore_never_matches_a_later_write ... ok
test matching_version_writes_and_issues_a_new_version ... ok
test stale_version_fails_and_leaves_state_unchanged ... ok
test concurrent_writers_with_one_version_have_one_winner ... ok

test result: ok. 8 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

   Doc-tests azure_double_state

running 1 test
test crates/azure-double-state/src/lib.rs - Store (line 195) ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

all doctests ran in 0.30s; merged doctests compilation took 0.29s
$ echo "exit $?"
exit 0
```

A failing reference-model sequence is reduced to a minimal one and printed, and a failing linearizability run prints the schedule that reproduces it. Both tests start from a fixed seed. To check other sequences, set `PROPTEST_RNG_SEED` to another number, and to check other schedules, set `SHUTTLE_RANDOM_SEED`.

## Replay a failing schedule

A failing linearizability test prints the schedule that failed, as a hexadecimal string after `failing schedule:`, and the history that no order of the operations explains. To reproduce that one failure:

1. Copy the string after `failing schedule:` from the failing run.
2. Run the failing test alone, on the same code, with that string in `LINEARIZABILITY_SCHEDULE`. The test runs only that schedule and fails with the same history.

   ```sh
   LINEARIZABILITY_SCHEDULE=<schedule> cargo test --locked -p azure-double-state --test linearizability <test> -- --exact
   ```

3. Fix the engine, then run the tests without `LINEARIZABILITY_SCHEDULE`. Every test passes.

The run below replays a schedule from a store that publishes each write without the compare-and-swap, so a write can overwrite another write. Its history is the same, line for line, as the history the full run printed. The output is shortened inside the history:

```console
$ LINEARIZABILITY_SCHEDULE=910221fdb5b6fef2ac8d9ae401002009842592964cd026610300 cargo test --locked -p azure-double-state --test linearizability conditional_writes_on_one_version_are_linearizable -- --exact
    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.05s
     Running tests/linearizability.rs (target/debug/build/azure-double-state/bfdd62177aaa5441/out/linearizability-bfdd62177aaa5441)

running 1 test
test conditional_writes_on_one_version_are_linearizable ... FAILED

failures:

---- conditional_writes_on_one_version_are_linearizable stdout ----
Task failed, serializing schedule
test panicked in task 'main-thread'
failing schedule:
"
910221fdb5b6fef2ac8d9ae401002009842592964cd026610300
"
pass that string to `shuttle::replay` to replay the failure

thread 'conditional_writes_on_one_version_are_linearizable' (1475) panicked at crates/azure-double-state/tests/linearizability.rs:115:5:
history is not linearizable: [
    Event {
        started: 0,
        returned: 1,
...
]
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
test panicked in task 'main-thread'


failures:
    conditional_writes_on_one_version_are_linearizable

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 2 filtered out; finished in 0.00s

error: test failed, to rerun pass `-p azure-double-state --test linearizability`
$ echo "exit $?"
exit 101
```

A schedule records the thread switches of the code that printed it. After the fix, the same schedule fails with `scheduled task is not runnable`, because the fixed code switches threads at other points. That message means the schedule no longer applies, so check the fix with step 3.

## Lint policy

The `[workspace.lints]` table in [Cargo.toml](../Cargo.toml) applies to every member. It forbids unsafe code, warns on missing documentation, and turns on the Clippy `pedantic` and `cargo` groups plus selected restriction lints. The continuous integration build treats every warning as an error.

[clippy.toml](../clippy.toml) bans types and methods that break a design principle:

- **[No locks](design/principles.md#p9-no-locks).** `Mutex`, `RwLock`, `Condvar`, `OnceLock`, and `LazyLock` are disallowed types. Shared state uses ownership, a channel, or an atomic version check.
- **[Tests control every input](design/principles.md#p7-tests-control-every-input).** `SystemTime::now`, `Instant::now`, and their `elapsed` methods are disallowed. Code reads time from an injected clock.

### The one crate with unsafe code

[`azure-double-windows-security`](../crates/azure-double-windows-security/src/lib.rs) is the only crate that may contain `unsafe` code. It builds only on Windows. The installation root's key must be readable only by the user who created it, and on Windows that rule lives in the file's access list. The standard library can't read a file's owner or access list, and it can't create a file or directory with an access list of its own: `std::os::windows::fs::OpenOptionsExt::security_qos_flags` sets only impersonation flags. Each of those needs a Win32 call through `windows-sys`.

The crate's public API is safe and does only these three things:

- open a path without following a symbolic link or junction;
- read the owner and access list of an open file;
- create a file or directory with a protected access list.

[`azure-double-tls`](../crates/azure-double-tls/src/windows_storage.rs) decides what access is acceptable and keeps `unsafe_code = "forbid"`, as every other crate does. The crate repeats the workspace lints instead of inheriting them, because Cargo doesn't let a member that inherits the workspace lints change one of them. It also denies `unsafe_op_in_unsafe_fn`, `clippy::undocumented_unsafe_blocks`, and `clippy::multiple_unsafe_ops_per_block`, so each `unsafe` block makes one call and has a `SAFETY` comment that cites the Microsoft Learn page for that call.

The [Windows integration tests](../crates/azure-double-tls/tests/windows_root_access.rs) exercise these calls on disk. They read back access lists with `icacls`, resolve account aliases in them to security identifiers with PowerShell, check that private files and directories exclude entries inherited from a shared parent, and verify that private file creation refuses to replace an existing file. The manifest lint check does not exercise access control.

The [dependency policy](dependency-policy.md) in [deny.toml](../deny.toml) covers the crates the workspace depends on: their licenses, versions, sources, and security advisories. The [design principles](design/principles.md) define both principles. The `cargo xtask lint-fixtures` task proves that each lint in the policy still fires; the [xtask page](xtask.md#cargo-xtask-lint-fixtures) shows its output.

## Tech stack

The planned implementation uses this stack:

- [Rust](https://www.rust-lang.org/) is the implementation language.
- [Podman](https://podman.io/) is the container runtime. Azure Double uses it for its own development and testing and wherever it starts a container for a person.
- [Azure Linux](https://learn.microsoft.com/en-us/azure/azure-linux/) 4 is the primary build and test platform. The main product test runs `cargo xtask ci` there with networking disabled. Other Azure Linux major versions aren't targeted for building and testing.
- The `azure-double` command-line tool targets x86-64 Linux, Windows on x86-64, and macOS on Apple silicon. Developers run the Azure SDKs, MSAL, and Azure CLI they test with on these systems, and a native tool there runs beside them with no container engine. Other operating systems aren't targeted for support.
- A [dev container](../CONTRIBUTING.md#use-the-dev-container) based on Azure Linux 4, run as the `dev` account, is the development environment for building and checking Azure Double. It's also the planned environment for running the complete local end-to-end experience.
- [OpenTelemetry](https://opentelemetry.io/) is the planned instrumentation. The [design principles](design/principles.md#p2-no-telemetry-leaves-the-machine) require Azure Double's logs, traces, and metrics to stay on the machine.
- The standalone `azure-double-state` crate keeps state in process memory, as an immutable map behind an atomic pointer from [arc-swap](https://docs.rs/arc-swap). The example provider, the shared Microsoft Entra tenant store in `azure-double-directory`, and the fault rules keep their data in it. The [state-store design](design/state-store.md) records the SQLite comparison and the decision.
- [rustls](https://github.com/rustls/rustls), [rcgen](https://github.com/rustls/rcgen), and [ring](https://github.com/briansmith/ring) create and select the certificates Azure Double uses for HTTPS. The [certificates design](design/certificates.md) describes them.
