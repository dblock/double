# Emulator architecture

This page describes the code of the Azure Double emulators and Portal as it exists in the repository: the Rust workspace, its crates, and how they relate. The [factory design](factory/README.md) describes the factory that builds the emulators. The [README](../README.md#documentation) links the pages for people who use Azure Double.

## Workspace

The [Resource Manager provider](../crates/azure-double-arm/src/lib.rs) builds [cloud metadata](services/arm/README.md) from the running listeners. Registration precedes sign-in, so this public route needs neither a token nor a tenant. Its [subscription list](services/arm/README.md#list-subscriptions) and [read](services/arm/README.md#read-a-subscription) check the caller's token with the shared bearer check below and read only the verified tenant.

The [Microsoft Graph provider](services/graph/routes.md) in [src/graph.rs](../crates/azure-double/src/graph.rs) reads the same `Arc<Directory>` as the management API. Each request retains one tenant snapshot. [Graph's authentication module](../crates/azure-double/src/graph/auth.rs) selects the authority and applies [Graph's audience and caller rules](services/graph/routes.md#local-authentication). The [shared bearer check](../crates/azure-double-bearer/src/lib.rs) reads discovery metadata and signing keys over HTTP with `Origins::fetch_metadata`, the transport Key Vault also uses, rather than calling the identity provider's Rust code. It verifies the signature, issuer, audience and lifetime using the service clock. Synchronous provider calls run on blocking workers so a provider can request another listener without stopping the listener runtime.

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
        storage["azure-double-storage<br/>Azure Storage provider, Blob and Queue hosts with no routes"]
        embedded["Embedded Portal assets"]
        xtask["xtask<br/>development tasks"]
        state["azure-double-state<br/>versioned state engine"]
        flags["azure-double-flags<br/>feature flag declaration and state"]
        ambient["azure-double-ambient<br/>time, space, and randomness sources"]
        guid["azure-double-guid<br/>GUID text format"]
        cloud["azure-double-cloud<br/>cloud profile"]
        tls["azure-double-tls<br/>installation root and TLS configuration"]
        portalext["azure-double-portal-extension<br/>what providers add to the portal"]
        serviceregistry["azure-double-service-registry<br/>service registry reader"]
        markdown["azure-double-markdown<br/>Markdown headings and anchors"]
    end
    fixtures["tests/lint-fixtures<br/>excluded from the workspace"]
    portal["portal<br/>static pages, built with Node.js"]
    policy["Cargo.toml and clippy.toml<br/>lint policy"]
    xtask -- "runs Clippy on" --> fixtures
    xtask -- "builds" --> portal
    xtask -- "reads the service registry with" --> serviceregistry
    xtask -- "finds the anchors of Markdown headings with" --> markdown
    cli --> server
    cli -- "resolves the selected services and their needs with the registry in" --> contract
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
    storage -- "implements" --> contract
    cli -- "shares one directory with providers" --> directory
    mail -- "keeps inboxes in" --> state
    mail -- "implements" --> contract
    mail -- "reads the time from" --> ambient
    cli -- "manages the installation root with" --> tls
    server -- "serves HTTPS with certificates from" --> tls
    contract -- "carries the cloud profile from" --> cloud
    contract -- "keeps the resource index in" --> state
    tls -- "names the installation leaf from" --> cloud
    xtask -- "reads the public cloud's hosts from" --> cloud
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
    ambient -- "generates values of the GUID type in" --> guid
    directory -- "reads tenant and object GUIDs with" --> guid
    server -- "reads correlation GUIDs with" --> guid
    policy -- "applies to" --> guid
    flags -- "keeps whether each flag is on in" --> state
    xtask -- "checks the flag declaration and the reads in the code with" --> flags
```

| Crate | Path | Role |
|---|---|---|
| `azure-double-arm` | [crates/azure-double-arm](../crates/azure-double-arm) | The Azure Resource Manager provider. It serves the cloud metadata that `az cloud register` reads, the [subscription list](services/arm/README.md#list-subscriptions) and [read](services/arm/README.md#read-a-subscription), and [creates, reads, checks, lists and deletes resource groups](services/arm/README.md#create-and-read-resource-groups). It keeps the groups and their delete operations in versioned stores in memory, created with the instance and gone when it stops; a deleted group and its operation stay there, as entries that read as gone, until then; it doesn't implement other resource operations. |
| `azure-double-bearer` | [crates/azure-double-bearer](../crates/azure-double-bearer) | The bearer token check that Microsoft Graph, Resource Manager and Azure DevOps share. It checks a token against a tenant the directory already holds. The provider supplies the authority and its accepted audiences. Microsoft Graph and Resource Manager also pass their host, and `audiences` adds that host's local origin with and without the final `/`. Each provider applies its own caller rules. |
| `azure-double` | [crates/azure-double](../crates/azure-double) | The command line and server. [build.rs](../crates/azure-double/build.rs) finds provider declarations in Cargo manifests. [assembly.rs](../crates/azure-double/src/assembly.rs) starts the selected services through the [registry](registry.md), shares the service clock, [feature flags](../crates/azure-double/src/flags.rs), and request log, and adds the [service report](../crates/azure-double/src/service.rs). The [CLI](../crates/azure-double/src/cli.rs) and [Portal HTTP listener](../crates/azure-double/src/server/manage.rs) use the same [management catalog](../crates/azure-double/src/management.rs). The [server](../crates/azure-double/src/server.rs) serves the provider routes and portal on loopback by default. The managed identity listener uses its own HTTP address so released clients can reach it at the Azure Instance Metadata Service address. |
| `azure-double-provider` | [crates/azure-double-provider](../crates/azure-double-provider) | The contract between the server and the providers that emulate Azure services: the `Provider` trait, routes, hosts, command groups, management operations, the [authorization gate](../crates/azure-double-provider/src/authorization.rs), and the [registry](../crates/azure-double-provider/src/registry.rs) that reads each service's declaration and decides what starts and in what order. [Providers](providers.md) describes it. The [control plane design](design/arm-control-plane.md) proposes how providers declare resource types. |
| `azure-double-directory` | [crates/azure-double-directory](../crates/azure-double-directory) | The Microsoft Entra tenant store that every provider which reads the directory shares: tenants made of Microsoft Graph resources and their Azure Resource Manager subscriptions, imported as one document and changed through the `tenant` management commands. [Manage Azure Double](management.md#tenants) describes it. |
| `azure-double-mail` | [crates/azure-double-mail](../crates/azure-double-mail) | The [fake email system](mail.md). A `Mailbox` handle keeps per-address inboxes in the state engine and stamps each message with the service clock. A provider can take a clone of the handle in its constructor and call `deliver` to send mail, and the `Mail` provider declares the [management operations](mail.md#the-mail-provider) that list, read, and delete messages and import and export inboxes through the same handle. |
| `azure-double-entra` | [crates/azure-double-entra](../crates/azure-double-entra) | The [authority provider](services/entra/README.md). Its [account picker](../crates/azure-double-entra/src/pages.rs) reads immutable snapshots through `DirectoryRead` and `TenantRead` from the same directory as the management provider. Its own versioned stores retain per-tenant signing keys, codes, refresh grants, and browser sessions. It selects application permissions from resource-specific assignments and checks registered client credentials on each confidential grant. The `aws-lc-rs` dependency generates RSA key material; `ring` signs RS256 tokens, verifies PS256 client assertions, and computes S256 challenges and certificate thumbprints. |
| `azure-double-keyvault` | [crates/azure-double-keyvault](../crates/azure-double-keyvault) | The [Key Vault secrets provider](services/key-vault/README.md), with versioned secret state, local authority discovery and bearer validation. It reads the runtime's shared directory to resolve callers and declares its listener configuration through the management contract. |
| `azure-double-managed-identity` | [crates/azure-double-managed-identity](../crates/azure-double-managed-identity) | The managed identity provider. It declares the `managed-identity` service and serves no route, so the [managed identity listener](start-azure-double.md#run-the-managed-identity-listener) returns `501` for token requests that pass its header checks at the Instance Metadata Service and App Service token paths. |
| `azure-double-provider-example` | [crates/azure-double-provider-example](../crates/azure-double-provider-example) | A provider that exists to test the contract, and the `azure-double-example` executable that serves it. Its tests start that executable and check each route over HTTP. |
| `azure-double-devops` | [crates/azure-double-devops](../crates/azure-double-devops) | The [Azure DevOps provider](services/azure-devops/README.md) resolves project names to IDs within the requested organization before Git and review operations. It shares SDK-created or imported PR state with the reviewer and thread APIs, and serves the original addressable VSIX assets from the optional DevOps listener. |
| `azure-double-storage` | [crates/azure-double-storage](../crates/azure-double-storage) | The Azure Storage provider. It declares the `storage` service on the Blob Storage and Queue Storage hosts with no routes, so the Blob Storage listener, which runs only with `--blob-port` or `--blob-origin`, and the Queue Storage listener, which runs only with `--queue-port` or `--queue-origin`, answer `501`. |
| `azure-double-tls` | [crates/azure-double-tls](../crates/azure-double-tls) | [src/root.rs](../crates/azure-double-tls/src/root.rs) manages the installation root, a certificate authority unique to one installation and limited to `localhost` and the loopback addresses. [src/host_certificate.rs](../crates/azure-double-tls/src/host_certificate.rs) checks operator-supplied host certificates, and [src/resolver.rs](../crates/azure-double-tls/src/resolver.rs) selects a certificate for each TLS handshake. The [certificates design](design/certificates.md) describes these parts, and the [CLI guide](cli.md#manage-the-installation-root) shows the commands that manage the root. |
| `azure-double-ambient` | [crates/azure-double-ambient](../crates/azure-double-ambient) | The sources that one environment's services read for ambient conditions: the clock, the location, the Azure region, the caller's network address, and seeded identifiers. Its `ServiceClock`, in [src/service_clock.rs](../crates/azure-double-ambient/src/service_clock.rs), is an instance's one service clock, kept as one entry in an `azure-double-state` store. [Ambient sources](ambient-sources.md) describes each source and how to test with it. |
| `azure-double-portal-extension` | [crates/azure-double-portal-extension](../crates/azure-double-portal-extension) | What an installed provider adds to the portal: [src/declaration.rs](../crates/azure-double-portal-extension/src/declaration.rs) declares the tabs, the pages, the header action, the search providers, and the files, and [src/registry.rs](../crates/azure-double-portal-extension/src/registry.rs) checks the declarations of the installed providers, leaves out and reports a provider whose declaration breaks a rule, builds the descriptor the portal reads, and looks up the files to serve. [src/host.rs](../crates/azure-double-portal-extension/src/host.rs) embeds the extension host that [portal/extensions](../portal/extensions) builds. The [portal extensions design](design/portal-extensions.md) describes the declarations, and the [portal extension host design](design/portal-extension-host.md) describes the host. |
| `azure-double-cloud` | [crates/azure-double-cloud](../crates/azure-double-cloud) | The one definition of the cloud whose identities Azure Double serves. `CloudProfile::public` holds the public cloud's name and identities: Resource Manager's audiences, Microsoft Graph's resource and application IDs, and Key Vault's audience and application ID. It holds no addresses: each service is at its running origin. The crate also names `azure-double.localhost`, the suffix of Azure Double's own names, and the wildcard vault name under it. The cloud metadata endpoint, the printed `az cloud register` command, the audiences Resource Manager and Microsoft Graph accept, the Key Vault audience and application ID that every vault accepts and the suffix under which each vault at `<vault>.vault.<suffix>` challenges for `vault.<suffix>`, and the installation leaf's Key Vault name read it. `Origins` carries the profile to every provider. `init` names Resource Manager's service principal in its seed for the audiences of the profile that `--addressing` chooses, and the cloud name rule of [cargo xtask lint-content](xtask.md#cargo-xtask-lint-content) reads the public cloud's hosts from `CloudProfile::public`. It has no dependencies. |
| `azure-double-guid` | [crates/azure-double-guid](../crates/azure-double-guid) | The shipped crates' one parser and formatter of the GUID text that Azure uses for object, tenant, and correlation identifiers: 32 hexadecimal digits in groups of 8, 4, 4, 4, and 12, separated by hyphens. `Guid` reads either case, writes lowercase, and converts to and from `u128`. It has no dependencies. The directory import reads tenant, object, and key IDs with it, the request log reads correlation IDs with it, the monitor writes correlation IDs and the Activity Log's event and fallback correlation IDs with it, the Azure DevOps pull request list reads `searchCriteria.repositoryId` with it, and `Randomness` in `azure-double-ambient` generates values of its type. Test fixtures and the `xtask` benchmark still write a few fixed GUIDs as literal text. |
| `azure-double-state` | [crates/azure-double-state](../crates/azure-double-state) | The versioned state engine: one environment's entries, written under HTTP-style preconditions without locks. The [state engine](#state-engine) section below describes it. |
| `azure-double-flags` | [crates/azure-double-flags](../crates/azure-double-flags) | The one declaration of every [feature flag](design/feature-flags.md), with its description, versions, and remove-by version, and `Flags`, which holds whether each flag is on in one instance and keeps each flag in an `azure-double-state` store. [cargo xtask flags](xtask.md#cargo-xtask-flags) checks the declaration against the workspace version and the code that reads each flag. |
| `azure-double-service-registry` | [crates/azure-double-service-registry](../crates/azure-double-service-registry) | Reads the [service registry](services/services.yaml): its list of services, and each service's `paths` and `provider_crate`, with whether a file matches them. The factory's `prompts` check and [cargo xtask coverage](xtask.md#cargo-xtask-coverage) read the registry with it, so both accept the same file and patterns and match a file the same way. No shipped crate depends on it. |
| `azure-double-markdown` | [crates/azure-double-markdown](../crates/azure-double-markdown) | Reads a Markdown page as CommonMark as `pulldown-cmark` implements it, with GitHub's tables and footnotes, plus GitHub's slug rule for anchors, for the checks that follow links: which lines of a page are outside a code block, what a line says outside its inline code, the target of a link reference definition, in `anchors`, the anchor of each heading and each element `id`, and, in `decoded` and `names`, a link's fragment with its `%` escapes decoded and whether it names an anchor, and, in `tables`, a page's tables with the number of cells each row has as written, and, in `cell_texts`, the text each table cell shows. Its [crate documentation](../crates/azure-double-markdown/src/lib.rs) lists the cases its tests establish and the cases it doesn't handle. The link rule of [cargo xtask lint-content](xtask.md#cargo-xtask-lint-content) and the factory's `prompts --service-links` check find anchors and decode fragments with it, so both agree on which heading a fragment names. The table rule of the same task and the reference tests of `azure-double` and the example provider read tables with it. It depends only on `pulldown-cmark`, which the evidence check already uses, `percent-encoding`, which the Key Vault crate already uses, and `regex-syntax`, whose Unicode word characters the slug keeps and which the prompts check already builds through `boon`, and `unicase`, which `pulldown-cmark` already uses to match link labels in any case, and no shipped crate depends on it outside its tests. |
| `xtask` | [xtask](../xtask) | Development tasks, run as `cargo xtask <task>`. The [xtask page](xtask.md) describes each task. [src/ci.rs](../xtask/src/ci.rs) runs the standard CI suite, which the [CI workflow](../.github/workflows/ci.yml) runs on every pull request. [src/run.rs](../xtask/src/run.rs) gives each check a [hermetic run](hermetic-runs.md) whose Podman resources and directories cleanup removes without touching anything else. |
| `lint-fixtures` | [tests/lint-fixtures](../tests/lint-fixtures) | Deliberately incorrect code that proves each lint in the policy fires. |

The `ci_concurrent` engine-host test starts two detached worktrees at the same commit and checks that their acceptance containers run concurrently without sharing run-owned names, ports, or manifests. The [hermetic runs guide](hermetic-runs.md#concurrent-engine-host-check) documents its command and host requirements.

The [portal](../portal) folder sits outside the Cargo workspace. Its `build.mjs` renders static pages, bundles the services, management, directory, fault, and feature flag page scripts, writes the Fluent 2 light and dark theme tokens into `shell.css`, and bundles the [Fluent UI](https://github.com/microsoft/fluentui) link and switch components; the tracked `portal/dist` output is embedded in the executable. The server in [src/server.rs](../crates/azure-double/src/server.rs) binds a listener for each port its hosts use, on `127.0.0.1` except for the managed identity listener, which listens on its origin's address. `--bind` moves every listener but the portal's and the managed identity listener to the addresses it names, `--portal-bind` moves the portal's listener, and the server makes each IPv6 socket accept only IPv6 connections through [socket2](https://docs.rs/socket2), so that a listener can bind both `0.0.0.0` and `::` on one port. A listener serves plain HTTP unless `start` gives it an HTTPS origin, through [Tokio rustls](https://github.com/rustls/tokio-rustls) and a certificate from `azure-double-tls`. HTTPS hosts whose origins give the same port share one listener, which routes each request to a host by the TLS server name (SNI) the client sent and the request's `Host` header, as [src/server/hosts.rs](../crates/azure-double/src/server/hosts.rs) does. A request is answered only by the routes of its host, as [src/server/routes.rs](../crates/azure-double/src/server/routes.rs) matches them. On the Portal listener, a request under `/api/management` goes to the management API; any other request that no route matches gets the fixed asset table or `/api/status`, which reports the active version, address, and capabilities, and, in its `providers` field, the [registry](registry.md)'s report of the running services, why each runs, the integrations, and the services that aren't running. The server binds the configured listeners regardless of which services run. When a request's path matches a route on its host but its method doesn't, the request gets `405` with an `Allow` header that lists the methods the path accepts. When no route on a host outside the portal matches the path, the request gets `503` with the `ServiceNotStarted` code and a message that names the `--service` option that starts the service if a service that wasn't started declares the host and no running service serves it, as the roster's `not_started_on` in [registry.rs](../crates/azure-double-provider/src/registry.rs) decides, and `501` otherwise. A management path of a service that wasn't started gets the same `503` on the portal listener. A [fault rule](management.md#fault-rules) can intercept a matching request before any route does. [src/server/respond.rs](../crates/azure-double/src/server/respond.rs) answers each request. The server hands each connection to the same request handling whatever byte stream carries it, so a TLS listener changes only how a connection is accepted. It uses [Hyper](https://hyper.rs/) for HTTP and [Tokio](https://tokio.rs/) for the runtime, signals, and listeners instead of implementing HTTP parsing itself. The [Portal guide](portal.md) describes the user experience, and the [portal README](../portal/README.md) describes building and checking its assets.

The workspace pins its toolchain in [rust-toolchain.toml](../rust-toolchain.toml) and its formatting in [rustfmt.toml](../rustfmt.toml).

The [release workflow](releases.md) uses rust-crate-release for version, generated release notes, tag, and GitHub Release changes. Its configuration invokes the existing `cargo xtask ci` checks or [reuses successful CI on the exact source commit](releases.md#validation-and-publication); the release tool is not a dependency of the shipped executable. Jobs before it build the release files: `cargo xtask package` builds the installers and archives, `cargo xtask image` builds the container images, and `cargo xtask artifact-check` checks the files. The release tool attaches those files. [Release files](releases.md#release-files) describes the jobs and their order.

The [samples](../samples) folder holds apps outside the Cargo workspace. Each sample is an app that runs against the `azure-double` executable with released Azure clients, in its own dev container that builds Azure Double from the checkout. [samples/contoso-dotnet](../samples/contoso-dotnet) holds the [Contoso Expenses sample](samples/contoso-dotnet.md), an [ASP.NET Core](https://learn.microsoft.com/en-us/aspnet/core/) app, and [its acceptance test](../tests/acceptance/contoso-dotnet-sample/README.md) signs in and out through the sample in a browser. The sample's launcher, [samples/contoso-dotnet/launcher](../samples/contoso-dotnet/launcher), is a workspace member so that CI builds, lints and tests it; the sample's image builds it, and the app stays outside the workspace.

## Building blocks

Some jobs recur across the code, the build, and the test infrastructure. This catalog names the home of each one: the code that does it. A second way to do a job drifts from the first, so a fix or a rule reaches only one of them. [Do each job one way](../CONTRIBUTING.md#do-each-job-one-way) says how a change uses and extends a home, and when it adds a row.

A row that names an issue has a second way to do its job in the code, and the issue asks a maintainer to choose one. Until the issue is decided, use the home the row names. A row with no shared home does its job in several places. A change to that job keeps the way the code it changes already uses and adds no other. The Guard column names the behavior test or code-analysis lint, such as a Clippy disallowed method, that fails when code does the job another way. Documentation that repeats a fact is not a row: the change that edits the fact updates its documentation in review.

| Job | Home | Guard |
|---|---|---|
| Read the service time | `ServiceClock` in [azure-double-ambient/src/service_clock.rs](../crates/azure-double-ambient/src/service_clock.rs). The `clock` declaration in [assembly.rs](../crates/azure-double/src/assembly.rs) creates the instance's one clock and offers it as the `CLOCK` dependency, as [Service clock](#service-clock) describes. | [clippy.toml](../clippy.toml) disallows `SystemTime::now`, `Instant::now`, their `elapsed` methods, and the `time` and `chrono` crates' `now` functions. |
| Generate an identifier a test can reproduce | `Randomness` in [azure-double-ambient/src/randomness.rs](../crates/azure-double-ambient/src/randomness.rs). [Ambient sources](ambient-sources.md) describes how a test seeds it. | [clippy.toml](../clippy.toml) disallows `RandomState::new`, the `rand` crate's global generators, `getrandom`, `ring`'s `SystemRandom::new`, and the `uuid` crate's `new_v4` and time-based constructors. Keys and secrets read the operating system's source under an exception. |
| Generate a URL-safe code or token | `opaque` in [azure-double-provider/src/secret.rs](../crates/azure-double-provider/src/secret.rs), which reads the operating system's random source | [clippy.toml](../clippy.toml) disallows `ring`'s `SystemRandom::new` outside a scoped exception. |
| Read the environment and declared configuration | `Environment` in [azure-double/src/environment.rs](../crates/azure-double/src/environment.rs), which the command line reads once at startup, and `graph_settings` in [azure-double/src/main.rs](../crates/azure-double/src/main.rs) for Microsoft Graph's two settings. Tests take their environment, arguments, and scratch directories from the test harness. | [clippy.toml](../clippy.toml) disallows `std::env::var`, `var_os`, `vars`, `vars_os`, `args`, `args_os`, `temp_dir`, `home_dir`, and `current_dir`. |
| Read the location, the Azure region, or the caller's network address | `Space` in [azure-double-ambient/src/space.rs](../crates/azure-double-ambient/src/space.rs) | |
| Keep state that a write changes under a precondition | `Store` in [azure-double-state/src/lib.rs](../crates/azure-double-state/src/lib.rs), as [State engine](#state-engine) describes | [clippy.toml](../clippy.toml) disallows `Mutex`, `RwLock`, `Condvar`, `OnceLock`, and `LazyLock`. |
| Verify the state store's write decision | [cargo xtask verus](../xtask/src/verus.rs) checks the [proof manifest](../crates/azure-double-state/verus/Cargo.toml) against the production library and runs the [pinned verifier](../xtask/ci/verus.toml). | [Offline CI job](continuous-integration.md#state-store-proof) and [local checks](local-checks.md#verify-the-state-store-precondition) |
| Declare and read a feature flag | [azure-double-flags/src/lib.rs](../crates/azure-double-flags/src/lib.rs) | [cargo xtask flags](xtask.md#cargo-xtask-flags) |
| Report which operations of a pinned REST specification a service implements | The `spec` pins in [services.yaml](services/services.yaml), which `cargo xtask coverage` and the factory read with [azure-double-service-registry](../crates/azure-double-service-registry/src/lib.rs), the operations snapshot in [specs.json](services/specs.json), the `operation` field of `Route` in [azure-double-provider/src/lib.rs](../crates/azure-double-provider/src/lib.rs), and `// covers:` comments in HTTP tests | [cargo xtask coverage](xtask.md#cargo-xtask-coverage) |
| Generate a documentation page from its sources | A `Page` in `PAGES` in [xtask/src/pages.rs](../xtask/src/pages.rs), whose `render` reads the sources and returns the whole page, prose included. For reference tables on a hand-written service page, the rows go in the YAML file beside it, and [xtask/src/operations.rs](../xtask/src/operations.rs) writes only the tables between their markers. `cargo xtask coverage` writes only the operations table between the markers of each hand-written service page. | [cargo xtask pages](xtask.md#cargo-xtask-pages) writes each page, and [cargo xtask lint-content](xtask.md#cargo-xtask-lint-content) fails on a page that differs from what its sources give. |
| Name a cloud's identities or hosts | `CloudProfile` in [azure-double-cloud/src/lib.rs](../crates/azure-double-cloud/src/lib.rs), which `Origins` carries to every provider | The cloud name rule of [`cargo xtask lint-content`](xtask.md#cargo-xtask-lint-content) reports a public cloud host written as a literal in product code. |
| Hold Microsoft Entra tenants | `Directory` in [azure-double-directory/src/lib.rs](../crates/azure-double-directory/src/lib.rs) | |
| Write the editable tenant seed for the Azure CLI | `init` in [azure-double/src/cli/init.rs](../crates/azure-double/src/cli/init.rs), called before service assembly. The existing `start --seed` importer loads the resulting tenant document. | [Create a seed for the Azure CLI](cli.md#create-a-seed-for-the-azure-cli) |
| Run Azure CLI with an explicit seed and private profile | [azure-double/src/cli/client.rs](../crates/azure-double/src/cli/client.rs) validates the scenario and binds its private profile. It reuses `cloud` registration and subprocess opt-outs, `start` HTTPS-origin parsing, and the TLS crate's public-root validation and private certificate publication. | [Run a client scenario](cli.md#run-a-client-scenario) |
| Deliver an email | `Mailbox` in [azure-double-mail/src/mailbox.rs](../crates/azure-double-mail/src/mailbox.rs) | |
| Create or select a certificate for HTTPS | [azure-double-tls](../crates/azure-double-tls): [src/root.rs](../crates/azure-double-tls/src/root.rs) for the installation root and [src/resolver.rs](../crates/azure-double-tls/src/resolver.rs) for each handshake | |
| Match a request path against a route template | `capture` in [azure-double-provider/src/lib.rs](../crates/azure-double-provider/src/lib.rs), which `Route::capture` and `Operation::capture` call | |
| Read the sign-in authority's metadata from another listener | `Origins::fetch` in [azure-double-provider/src/fetch.rs](../crates/azure-double-provider/src/fetch.rs). Key Vault reads it through its own transport in [authority.rs](../crates/azure-double-keyvault/src/authority.rs), and [#149](https://github.com/Azure/double/issues/149) moves it to the shared one. | |
| Check a bearer token for a provider in the executable | [azure-double-bearer/src/lib.rs](../crates/azure-double-bearer/src/lib.rs) | |
| Answer a management API request with an error | `ManagementError` in [azure-double-provider/src/management.rs](../crates/azure-double-provider/src/management.rs) | |
| Answer an Azure request with the error body `{"error":{"code":...,"message":...}}` | No shared home. The Resource Manager, Key Vault, the example provider, the fault rules, and the server each build this body themselves. Microsoft Graph adds `innerError` in `Failure` in [graph.rs](../crates/azure-double/src/graph.rs). | |
| Answer a sign-in request with an OAuth error body | `coded_error` in [azure-double-entra/src/respond.rs](../crates/azure-double-entra/src/respond.rs) | |
| Answer an Azure DevOps request with an error body | `error` in [azure-double-devops/src/protocol.rs](../crates/azure-double-devops/src/protocol.rs) | |
| Answer an Azure DevOps OAuth token request with an error | `oauth_error` in [azure-double-devops/src/protocol.rs](../crates/azure-double-devops/src/protocol.rs) | |
| Decode a form-encoded request body | `fields` in [azure-double-provider/src/form.rs](../crates/azure-double-provider/src/form.rs) | [`decodes_spaces_and_escapes`](../crates/azure-double-provider/src/form.rs) |
| Build a JSON response | `json` in [azure-double-provider/src/response.rs](../crates/azure-double-provider/src/response.rs) serializes the body, sets the status, and adds `Content-Type: application/json`. Callers add service-specific headers; Resource Manager changes the content type, Entra and management add cache or security headers, and Key Vault adds a request ID. | [`json_sets_status_body_and_content_type`](../crates/azure-double-provider/src/response.rs) |
| Report a command-line usage error | `usage_error` in [azure-double-provider/src/lib.rs](../crates/azure-double-provider/src/lib.rs) | |
| Start an instance from a Rust test | `Instance` in [azure-double/tests/support/instance.rs](../crates/azure-double/tests/support/instance.rs) for the `azure-double` tests that need every service on a free port. `Instance` also sends a request to a listener (`send`, `graph`, `call`) and runs a generated command (`run`, `run_json`). `start_command` builds the `start` command with every listener on a free port, and `run_start` runs it to its exit, for a test of a `start` that stops before it is ready. `stderr` reads a command's standard error. A test that needs its own command line starts it through `Child` in [azure-double/tests/support/child.rs](../crates/azure-double/tests/support/child.rs), which `Instance` builds on. It reads both outputs on threads of its own. Waiting for a line, which is how a test waits for readiness, has a limit; waiting for an exit has one limit that covers both the exit and the end of both outputs afterward, so a process the child started can't hold the wait open. When a wait runs out, it kills and reaps the process and reads standard error for at most the same limit again. The wait fails the test with that error, or returns it from `try_line_within` when the caller can retry. `stop` kills and reaps the process and reads standard error for at most ten seconds. Dropping the helper kills and reaps the process too, and when the test is failing, it reports the standard error that no earlier failure or call returned, reading it for at most ten seconds if no earlier call already read it to the end or to its deadline. `Server` in [azure-double-provider-example/tests/support/https.rs](../crates/azure-double-provider-example/tests/support/https.rs) uses `Child` for readiness and to check the refusal on systems that do not serve HTTPS. The example provider's `activity_log.rs` and `token_lifetime.rs` include `Instance` and `Child` by path. | |
| Build a Microsoft Graph test tenant and get its tokens | `Graph` in [azure-double/tests/support/graph.rs](../crates/azure-double/tests/support/graph.rs). A test adds its own roles, applications, and cases to the base tenant before it's imported. | |
| Start a server for a portal test or script | `startPortal` in [portal/launch.mjs](../portal/launch.mjs). [#323](https://github.com/Azure/double/issues/323) chooses between it and the two other launchers. | |
| Launch the portal's browser | No shared home. The pinned Microsoft Edge in [portal/Containerfile.test](../portal/Containerfile.test) is the browser, named by `PORTAL_BROWSER`. [#325](https://github.com/Azure/double/issues/325) chooses one launcher. | |
| Find the anchor of a Markdown heading | `anchors` in [azure-double-markdown/src/anchors.rs](../crates/azure-double-markdown/src/anchors.rs), which reads the page as CommonMark as `pulldown-cmark` implements it and, by GitHub's slug rule, gives each heading the anchor of the text a reader sees, in the cases its crate documentation lists. The link rule in [xtask/src/content/links.rs](../xtask/src/content/links.rs) checks the links of every tracked page with it, and `service_links` in [factory/checks/prompts/src/docs.rs](../factory/checks/prompts/src/docs.rs) checks the links of a service page that a factory run wrote with it. Both compare a fragment, as written or with its `%` escapes decoded, with `names` from the same crate, so they agree on which heading a fragment names. | `service_links_follow_github_anchors` in [factory/checks/prompts/tests/prompts/docs.rs](../factory/checks/prompts/tests/prompts/docs.rs) runs `prompts --service-links` against a fixture page and checks it against a listed set of anchors: it accepts links to headings with emphasis marks, a character reference, or a reference link, a heading above a line of `-`, an element `id` (with spaces around its `=` too), a heading in a block quote, `foo__bar`, a heading after a fence in a list item, an `id` after an HTML comment, an `id` whose element has `<!--` in a quoted attribute value and one on the next line, an `id` in lowercase, an element beside an image, a `%`-escaped fragment, a fragment with `%+A`, which is no escape, `#setup-2` for a third `Setup` after `Setup` and `Setup-1`, `#-off` for `½ off`, and `#case1` for `Case[^NOTE]` with a `[^note]` definition, and it rejects a `#` line in a fence inside a block quote, text above a line of `-` after a block quote, an `id` inside an HTML comment or inside another attribute's value, an `id` after a `-->` that ends a comment inside a quoted value, an `id` in an image's description, a suffix that no heading took (`#setup-3`), a footnote's label in place of its number (`#casenote`), and a missing anchor. The unit tests in [azure-double-markdown/src/anchors.rs](../crates/azure-double-markdown/src/anchors.rs) cover the reader directly. |
| Read the tables of a Markdown page | `tables` and `cell_texts` in [azure-double-markdown/src/tables.rs](../crates/azure-double-markdown/src/tables.rs), which reads the page as GitHub renders tables and counts the cells of each row as written, splitting at each `\|` without a backslash before it, even in inline code. `cell_texts` gives each cell's rendered text to the cell length rule in [xtask/src/content/cell_length.rs](../xtask/src/content/cell_length.rs). The table rule in [xtask/src/content/tables.rs](../xtask/src/content/tables.rs) checks every tracked page with it, and `uneven_rows` in [azure-double/tests/support/markdown_tables.rs](../crates/azure-double/tests/support/markdown_tables.rs) checks the generated management reference. | The unit tests in [azure-double-markdown/src/tables.rs](../crates/azure-double-markdown/src/tables.rs) and [xtask/src/content/tables.rs](../xtask/src/content/tables.rs), and [xtask/src/content/cell_length.rs](../xtask/src/content/cell_length.rs). |
| Name the Azure Linux base image and the Rust toolchain | [xtask/ci/azure-linux-image](../xtask/ci/azure-linux-image) and the `channel` in [rust-toolchain.toml](../rust-toolchain.toml). The xtask tasks read the image with `include_str!`, and the artifact check runs its probes in it. Four recipes take the image as the `AZURE_LINUX_IMAGE` build argument with no default: [.devcontainer/Containerfile](../.devcontainer/Containerfile), [samples/contoso-dotnet/.devcontainer/Containerfile](../samples/contoso-dotnet/.devcontainer/Containerfile), [factory/checks/acceptance/Containerfile](../factory/checks/acceptance/Containerfile), and [portal/Containerfile.test](../portal/Containerfile.test). The acceptance client recipes under `tests/acceptance/` build on their own client images. Only the recipes that install Rust, the dev container, the Contoso Expenses sample, and the acceptance tools image, also take the toolchain as `RUST_TOOLCHAIN`, with no default. The portal test image takes only the image; the portal test image builds in the dev container image, which already has the toolchain. [xtask/ci/build-args.sh](../xtask/ci/build-args.sh) prints both values for the build commands, the workflows, and the dev containers. [xtask/ci/provision.sh](../xtask/ci/provision.sh) reads the image by the same rule to key the [input cache](hermetic-runs.md#input-cache)'s system packages, because the container that fills them holds only `xtask/ci`. | A build that leaves out the image fails at its `FROM` line, and one that leaves out the toolchain fails at its first `RUN`. |
| Pin the base image of an acceptance-test Containerfile | A registry tag plus digest, as in [factory/checks/acceptance/Containerfile](../factory/checks/acceptance/Containerfile). [#322](https://github.com/Azure/double/issues/322) chooses one form. | |
| Restore the portal's npm packages | The `portal` step of [xtask/ci/prepare.sh](../xtask/ci/prepare.sh), which restores from the public npm registry or from the registry that `NPM_REGISTRY` names. The `tools` step and [portal/Containerfile.test](../portal/Containerfile.test) run it. | `every_portal_restore_goes_through_the_portal_step` in [xtask/tests/prepare_script.rs](../xtask/tests/prepare_script.rs) fails when the test image or a workflow runs `npm ci` or `npm install` itself. |
| Allow a script | The list in [xtask/src/content/scripts.rs](../xtask/src/content/scripts.rs) | [cargo xtask lint-content](xtask.md#cargo-xtask-lint-content) |
| Allow a long table cell | The list in [xtask/src/content/cell_length.rs](../xtask/src/content/cell_length.rs) | [cargo xtask lint-content](xtask.md#cargo-xtask-lint-content) |
| Isolate a check's containers, ports, and directories | [xtask/src/run.rs](../xtask/src/run.rs), as [Hermetic runs](hermetic-runs.md) describes | |
| Add an integration test to a crate | A module of the crate's one test executable, where it has one: a file beside [azure-double/tests/main.rs](../crates/azure-double/tests/main.rs), declared there with `mod <file>;`. Cargo builds and links a separate executable for each test file it finds itself, so one executable keeps the suite quick to build as tests are added. A test that needs a tool outside the Rust toolchain is its own `[[test]]` target with `required-features`. | The layout rules of [`cargo xtask lint-content`](xtask.md#cargo-xtask-lint-content) |
| Depend on an external crate | Its version is in `[workspace.dependencies]` of the root [Cargo.toml](../Cargo.toml) once two manifests use it, and each one says `workspace = true` and adds its own features. A crate that one manifest uses keeps its version there. | The layout rules of [`cargo xtask lint-content`](xtask.md#cargo-xtask-lint-content) |

## Service clock

Each executable passes its [service declarations](registry.md) to [`azure_double::run`](../crates/azure-double/src/lib.rs). The [assembly](../crates/azure-double/src/assembly.rs) starts one `ServiceClock` and offers it as the `CLOCK` dependency. A service that uses time declares that dependency and reads the clock from its build handles. The fault rules, DevOps, and the example provider use the same clock as the built-in `time` operations. The clock keeps its mode and instant as one entry in an `azure-double-state` store, so a change with a stale `If-Match` fails without a lock. [Manage Azure Double](management.md#service-time) describes the commands.

The clock also keeps, beside its mode and instant, the latest instant it showed before each change, so `ServiceClock::progress` can say whether a deadline was reached since some version: work timed on the clock stays finished when the clock moves back. The assembly also supplies one `Resources` index through the `RESOURCES` platform handle, defined in [azure-double-provider/src/resources.rs](../crates/azure-double-provider/src/resources.rs) and kept in an `azure-double-state` store. Key Vault registers its vaults there, and the Resource Manager asks it whether a group still holds a resource before it deletes the group and again when the delete would finish. The Resource Manager also registers its groups there as `Scopes`, and the server gives each call's `Gate` the index, so the gate refuses a Resource Manager `PUT` into a group whose delete is in progress for every provider, after the authorizer allows it. A provider publishes through `Resources::commit`, which ties the resource to the group incarnation that admitted it, asks the groups after the publish, marks the resource confirmed, and asks once more. A delete finishes at its end without waiting for writes. Only the group's entry records the outcome: the first request that reads the group at or after the end, a poll or a write's question alike, settles the delete with one compare-and-swap on that entry, counting only confirmed resources of the group's incarnation whose write has told the group so, and the operation copies the outcome from it. The entry notes each write between its question after the publish and its last question, so a write that confirms after the end never keeps the group. An update of a confirmed resource keeps the resource's admission and asks under it, so the update's first question ends the note of the write that confirmed the resource, and the update keeps the group if it asks before the end. A write whose incarnation is gone by either question is refused, and the provider takes back exactly the version it wrote. A write admitted under an earlier incarnation than the resource it would replace writes nothing and is refused, so it can't replace a resource of a group created again. `Resources::reachable` shows a resource only when a write confirmed it and the group heard so, from that write or from an update that keeps its admission, and its incarnation lives, so a resource admitted under a deleted group is never readable, even in a group created again with the same name. `resources::group_of` and `resources::is_under` read a group from a path the same way in every check: each segment percent-decoded and compared without regard to ASCII case.

The assembly also supplies one `Flags` store through the `FEATURE_FLAGS` platform handle. The built-in `flag` operations and providers that need the handle share the same store. [Feature flags](design/feature-flags.md) describes the design and [Manage Azure Double](management.md#feature-flags) the commands.

## State engine

The standalone `azure-double-state` crate provides the state engine's `Store`, in [crates/azure-double-state/src/lib.rs](../crates/azure-double-state/src/lib.rs). The example provider keeps its items in it, the tenant store keeps its tenants in it, the server keeps its fault rules in it, and the service clock keeps its one entry in it. A store maps keys to values, and each successful put gets a new version, the way a service issues an `ETag`. Every write carries a precondition on the entry's current version, so a write based on a stale read fails with `PreconditionFailed` and changes nothing. A snapshot captures the whole store, and restore or reset replaces it in one step.

The [simulation depth proposal](design/simulation-depth.md) explains how a test distinguishes a change in stored state from an operation that runs locally. The [state store design](design/state-store.md) describes the engine:

- [Why the store keeps its state in memory](design/state-store.md#decision), measured against SQLite.
- [Versions and preconditions](design/state-store.md#versions-and-preconditions), with the HTTP header each precondition matches.
- [Precondition proof](design/state-store.md#precondition-proof): what Verus checks for every input.
- [Concurrency](design/state-store.md#concurrency): how a write proceeds without locks.
- [Tests](design/state-store.md#tests): what each test checks.

The crate's API documentation is in its source, and `cargo doc -p azure-double-state --open` renders it. The `Store` documentation has an example that creates a store, writes with a precondition, and reads the entry back. The example runs as a doc test.

## Test the state engine

The reference model in [support/model.rs](../crates/azure-double-state/tests/support/model.rs) specifies sequences of store operations. When the engine and the model disagree, fix the engine.

Run `cargo test --locked -p azure-double-state` from the repository root. Check that the [unit test, conditional writes, concurrent histories, generated sequences and documentation example](design/state-store.md#tests) all pass with no ignored tests. This command runs ordinary Rust without Verus. [Run the proof](local-checks.md#verify-the-state-store-precondition) to check the decision over the full range of versions.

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
- **[Tests control every input](design/principles.md#p7-tests-control-every-input).** Code reads time, generated values, and configuration only from the sources an instance injects, so these are disallowed:
  - Time: `SystemTime::now`, `Instant::now`, their `elapsed` methods, and the `time` and `chrono` crates' `now` functions. Code reads the [service clock](#service-clock).
  - Randomness and identifiers: `RandomState::new`, the `rand` crate's global generators, `getrandom`, `ring`'s `SystemRandom::new`, and the `uuid` crate's `new_v4` and time-based constructors. Code draws from a seeded `Randomness`; keys and secrets alone read the operating system's random source.
  - Environment and locations: `std::env::var`, `var_os`, `vars`, `vars_os`, `args`, `args_os`, `temp_dir`, `home_dir`, and `current_dir`. Code reads the declared configuration in `Environment`, or Microsoft Graph's settings from `graph_settings`.

  Each entry's reason names the source to use instead. [Ambient sources](ambient-sources.md) lists the few places that read the host under a narrowly scoped `#[expect]` attribute, and why.
- **[Don't repeat yourself](design/principles.md#p14-dont-repeat-yourself-dry).** `u128::from_str_radix` is disallowed as a workspace convention, because rebuilding a GUID parser by hand usually ends in that call. Parse GUID text with `Guid` from `azure-double-guid`, the one place where the shipped crates parse and format GUIDs. `Guid` reads only the hyphenated form, so it isn't a parser for plain hexadecimal numbers. Code that reads other 128-bit integer text adds `#[expect(clippy::disallowed_methods, reason = "...")]` on the narrowest item, with a reason that names the format it reads. Smaller integer types keep their `from_str_radix`.

### The one crate with unsafe code

[`azure-double-windows-security`](../crates/azure-double-windows-security/src/lib.rs) is the only crate that may contain `unsafe` code. It builds only on Windows. The installation root's key must be readable only by the user who created it, and on Windows that rule lives in the file's access list. The standard library can't read a file's owner or access list, and it can't create a file or directory with an access list of its own: `std::os::windows::fs::OpenOptionsExt::security_qos_flags` sets only impersonation flags. Each of those needs a Win32 call through `windows-sys`.

The crate's public API is safe and does only these three things:

- open a path without following a symbolic link or junction;
- read the owner and access list of an open file;
- create a file or directory with a protected access list.

[`azure-double-tls`](../crates/azure-double-tls/src/windows_storage.rs) decides what access is acceptable and keeps `unsafe_code = "forbid"`, as every other crate does. The crate repeats the workspace lints instead of inheriting them, because Cargo doesn't let a member that inherits the workspace lints change one of them. It also denies `unsafe_op_in_unsafe_fn`, `clippy::undocumented_unsafe_blocks`, and `clippy::multiple_unsafe_ops_per_block`, so each `unsafe` block makes one call and has a `SAFETY` comment that cites the Microsoft Learn page for that call.

The [Windows integration tests](../crates/azure-double-tls/tests/windows_root_access.rs) exercise these calls on disk. They read back access lists with `icacls`, check that private files and directories exclude entries inherited from a shared parent, and verify that private file creation refuses to replace an existing file. The manifest lint check does not exercise access control.

The [dependency policy](dependency-policy.md) in [deny.toml](../deny.toml) covers the crates the workspace depends on: their licenses, versions, sources, and security advisories. The [design principles](design/principles.md) define both principles. The `cargo xtask lint-fixtures` task proves that each lint in the policy still fires; the [xtask page](xtask.md#cargo-xtask-lint-fixtures) shows its output.

## Tech stack

The planned implementation uses this stack:

- [Rust](https://www.rust-lang.org/) is the implementation language.
- [Podman](https://podman.io/) is the container runtime. Azure Double uses it for its own development and testing and wherever it starts a container for a person.
- [Azure Linux](https://learn.microsoft.com/en-us/azure/azure-linux/) 4 is the primary build and test platform. The `cargo xtask ci` entry of the `ci` job in [.github/workflows/ci.yml](../.github/workflows/ci.yml) runs the workspace checks that the `lint` entry doesn't in an Azure Linux 4 container with networking disabled. Other Azure Linux major versions aren't targeted for building and testing.
- The [container image](container-image.md) is the main way to run Azure Double. It's built from the x86-64 Linux executable and checked with Podman. The `azure-double` command-line tool also runs natively on x86-64 Linux. Releases build and check it in Azure Linux 4, and other distributions, including [Windows Subsystem for Linux (WSL)](https://learn.microsoft.com/windows/wsl/about), use a source build. The Windows code paths described above stay in the libraries, and no released build uses them. Other operating systems aren't targeted for support.
- [#315](https://github.com/Azure/double/issues/315) tracks the planned targets. The container image is planned for x86-64 and arm64 Linux hosts, and for the Linux virtual machine that Podman or Docker runs on Windows and macOS. Static x86-64 and arm64 Linux executables are planned to run on any distribution. The macOS archive that releases attach is planned for removal, so Windows and macOS have no native build. Docker is an engine that users may run the image with. The project itself uses only Podman.
- A [dev container](dev-container.md) based on Azure Linux 4, run as the `dev` account, is the development environment for building and checking Azure Double. It's also the planned environment for running the complete local end-to-end experience.
- [OpenTelemetry](https://opentelemetry.io/) is the planned instrumentation. The [design principles](design/principles.md#p2-no-telemetry-leaves-the-machine) require Azure Double's logs, traces, and metrics to stay on the machine.
- The standalone `azure-double-state` crate keeps state in process memory, as an immutable map behind an atomic pointer from [arc-swap](https://docs.rs/arc-swap). The example provider, the shared Microsoft Entra tenant store in `azure-double-directory`, and the fault rules keep their data in it. The [state-store design](design/state-store.md) records the SQLite comparison and the decision.
- [rustls](https://github.com/rustls/rustls), [rcgen](https://github.com/rustls/rcgen), and [ring](https://github.com/briansmith/ring) create and select the certificates Azure Double uses for HTTPS. The [certificates design](design/certificates.md) describes them.
