# How the Azure Double factory builds an emulator

The factory starts with published Azure specifications, service documentation, and the behavior expected by released clients. It writes behavioral tests, validates them against real Azure or reuses applicable Azure-validated scenarios, and builds a stateful local fake that passes the required scenarios. The same scenarios exercise the packaged product with released clients in an environment without external network access.

This page is the factory architecture. It describes the factory's intended design and links to the code for each part that's built.

The [principles](../design/principles.md) guide decisions about what to build and what counts as evidence. The [values](../design/values.md) explain why those principles matter.

With the factory plugin loaded, a contributor can ask, "Build emulators for Service Bus and Key Vault." The plugin starts a plan because the request spans two services. The runner can integrate Microsoft's Service Bus emulator in one worktree while a second worktree builds the Key Vault operations the application needs. The plan brings the tested changes together in a [pull request stack](#delivering-services-in-a-pull-request-stack) for review. [From a request to a stack](workflows/README.md#from-a-request-to-a-stack) follows that request through both runs.

## Building a service

The [service build](workflows/service-build.md) takes one service from a customer use case to a published coverage report. If Microsoft provides an emulator or a local runtime, the factory [uses it](workflows/official-integration.md) rather than rebuilding the service.

```mermaid
flowchart TD
    Scope["Select scope"] --> Discover["Discover behavior"]
    Discover --> Scenarios["Write and validate scenarios"]
    Scenarios --> Build["Build the fake"]
    Build --> Check["Check and repair"]
    Check --> Acceptance["Run acceptance"]
    Acceptance -->|Required scenario fails| Check
    Acceptance -->|All required scenarios pass| Docs["Write service docs"]
    Docs --> Publish["Publish results"]
```

1. **Select scope.** Identify the service, operations, API versions, released clients, and real use cases. Check whether Microsoft provides an official emulator or local runtime, and [choose what to emulate](#choosing-what-to-emulate) for each experience users will test.
2. **Discover behavior.** Read the sources, identify client expectations and inputs that affect responses, and record the gaps.
3. **Write and validate scenarios.** Create executable positive, negative, and state-transition tests from documentation, examples, client behavior, and relevant reference observations. Before implementing the corresponding fake behavior, validate each required behavioral scenario against real Azure or establish that a recorded successful Azure run applies. When no reference run is authorized, lock the scenario from the service contract, documentation, and released-client analysis, and report its Azure validation as open.
4. **Build the fake.** Implement the selected operations using request data and environment state. Where a configuration service is in scope, tests create, update, list, and read values with varied names and inputs, then verify deletion and absence.
5. **Check and repair.** Build the actual package, run the checks and scenarios, route failures to repair, and repeat the affected checks.
6. **Run acceptance.** Start the packaged product and released clients together in the isolated environment. Require every in-scope scenario to pass, with zero unexpected skips or errors.
7. **Write service docs.** Write the service's root page in its folder under `docs/services/` from the checked results: what it emulates, with a Microsoft Learn link for each operation or a link to the REST specification file and commit the scope cites for it; how to point each pinned client at it with documented settings only, each linked to a page of the client's documentation that discovery recorded; the coverage matrix that `prompts --coverage-matrix` generates from the scope, discovery, scenarios, build, and acceptance outputs, written into the page unchanged; how to seed and inspect its data through the Portal and the CLI or API, with a write command and a read command shown with the output they printed, each naming its operation's method and path; and its differences from Azure: one for each Unsupported and Not implemented matrix row, and any other only with a source the scope or discovery records. Capture each Portal page the scope lists in `portal_pages`, in the light and dark themes, from the built product, headless and offline, and record each image's checksum.
8. **Publish results.** Report the checked results, including the service page from step 7 and the coverage matrix it holds. Unsupported behavior and out-of-scope cases remain visible; neither changes the denominator for required scenarios.

## Components

The design makes the factory an installable Copilot plugin that conforms to the [Agent Plugins](https://agent-plugins.org/specification) standard, so a contributor starts a service or client-version run with one command. A person can use Azure Double without installing or running the factory.

The plugin package is built. [`factory/plugin.json`](../../factory/plugin.json) is the plugin manifest, and [`.github/plugin/marketplace.json`](../../.github/plugin/marketplace.json) lets Copilot CLI install the plugin from a checkout. The [factory plugin guide](../../factory/README.md) gives the installation commands. The [installation tests](../../factory/checks/plugin/plugin.rs) check the manifest against the Agent Plugins schema and install the plugin in an offline container with a fresh Copilot profile.

| Component | Purpose |
|---|---|
| Workflow | A declarative definition of steps, inputs, checks, transitions, limits, and restart behavior for one kind of work. |
| Runner | Runs each step, checks its output, records the result, and selects the next step. |
| Agent | A named model-assisted role that performs a judgment task or repairs an artifact when the runner dispatches it. |
| Model provider | The service or local model used by an agent. Its connection belongs to the agent host and is separate from the acceptance environment. |
| Specification pack | The selected contracts, source references, client analysis, and test expectations for a run. |
| Coverage matrix | The supported behavior, client versions, evidence, and acceptance results for each area in scope. |
| Service documentation | The folder `docs/services/<short>/` for each emulated service, with its root page `README.md` linked from `docs/overview.md`, a page for each larger aspect, and its images, where `<short>` is the service's entry in the registry `docs/services/services.yaml`. The registry lists each service's short name, Microsoft display name and source, and the other names step outputs already use for it. Each root page holds, unchanged, the coverage matrix that `prompts --coverage-matrix` generates, and Portal screenshots in `docs/services/<short>/images/`. The [docs step's](../../factory/prompts/service-build/write-service-docs.md) output records the matrix hash, each screenshot's checksum and alt text, the capture command, and each link it checked. |
| Acceptance environment | An isolated container containing the packaged product, released clients, and test runner. |
| Run record | The runner's durable state for one workflow execution: inputs, completed step results, checks, repair tasks, transitions, and spending. It is stored in the factory's state directory, outside the repository. |
| Factory view | A read-only view of the run record and coverage matrix, including replay of a recorded run. |

The structural diagram shows how the runner relates to the inputs, agents, and checks.

```mermaid
flowchart LR
    Operator["Contributor"] --> Workflow["Workflow"]
    Workflow --> Runner["Runner"]
    Sources["Specifications and reference evidence"] --> Pack["Specification pack"]
    Pack --> Runner
    Runner --> Agent["Agent"]
    Agent --> Provider["Model provider"]
    Runner --> Acceptance["Acceptance environment"]
    Acceptance --> Product["Packaged Azure Double"]
    Acceptance --> Client["Released clients"]
    Runner --> Record["Run record"]
    Runner --> Matrix["Coverage matrix"]
    Record --> View["Factory view"]
    Matrix --> View
```

The view reports the current step, active agents, check results, produced artifacts, and coverage counts with their denominators. It has no chat interface, Model Context Protocol server, or shipped binary. A locally built viewer can display a live run or replay a recorded one.

## Workflow execution

The runner uses the same workflow representation for service construction, planning, release and data upgrades, SDK and API version updates, official-emulator integration, and scheduled audits. Agents supply analysis, design judgment, and repair within declared steps. The runner dispatches them and decides transitions from check results.

Each step specifies its identifier, kind, input artifacts, output schema, validation command, success and failure transitions, time and attempt limits, authorized spending, and behavior after interruption. A step can run a command, request agent work, or invoke another workflow. The runner checks actual outputs; an agent's statement that work succeeded does not advance a step.

Workflow validation is built. [`runner validate`](../../factory/runner/README.md#validate-a-workflow-definition) checks a definition against the [workflow schema](../../factory/runner/src/schema/workflow.schema.json) before any step runs. It rejects ambiguous YAML, an unknown field, a step without these fields or with a zero limit, an unknown input or transition target, a failure transition to `complete`, an unreachable step, and any path to `complete` that skips a required check. The [service build fixture](../../factory/runner/tests/fixtures/service-build.yaml) expresses [Build one service](workflows/service-build.md) in this format. The [validation tests](../../factory/runner/tests/validate.rs) break each rule in a copy of the fixture and check that the validator, and the schema where JSON Schema can express the rule, rejects it. The [service-build workflow](../../factory/workflows/service-build.yaml) runs [Build one service](workflows/service-build.md), and each of its agent steps follows a [step prompt](../../factory/prompts/service-build).

To find a path that skips a required check, the validator searches for `complete` without following transitions that pass that check. It visits each step at most once per check, even when paths join or return to an earlier step.

The runner takes the next step whose inputs are ready, checks its output, and saves the result. A failed check sends the work straight to the role that can fix it. Other steps with valid inputs continue.

A blocked run records what prevents the next step and what would let it proceed. It spends nothing retrying the same blocked work. New evidence, a corrected input, or additional spending authorization can unblock the same run. For example, a missing client package blocks only the scenarios that use it. An incomplete report lists the missing results; it neither closes the run nor counts as acceptance.

Step transitions are built. [`runner next` and `submit`](../../factory/runner/README.md#run-a-workflow) take steps until the run needs agent work, is blocked, or is complete. Each attempt is recorded before its command or dispatch, and only the step's validation command selects its transition, so an agent's own claim of success doesn't advance a step. A blocked run records its cause and what lets the same run continue: a missing input, a used attempt limit on the same inputs, a failure transition to `blocked`, an interrupted step whose outcome stays unknown after its verification, or a path to `complete` without every required check. Supplying a changed input lifts the block. A step's time limit bounds its command and its validation command, and a program still running at the limit is stopped and fails the check. The [state machine](../../factory/runner/src/run/machine.rs) applies these rules, and the [run tests](../../factory/runner/tests/run.rs) check them, including a branch that sends a wrong test expectation to scenario review.

A failed check creates a **repair task** in the run record with the failing input, expected and actual results, artifacts, and responsible role. A wrong test expectation goes to scenario review; the implementer cannot change it to make a test pass. Transient errors have bounded retries. An expert investigates when a repair produces the same failure without progress or when [the outcome of an interrupted action](#recovery-and-spending) cannot be determined. Only a spending increase requires an operator decision. A repair task is never a repository file or a GitHub issue for uncommitted work.

Repair tasks are built. A failed check adds a [repair task](../../factory/runner/README.md#run-a-workflow) with the attempt's inputs, the expected result, the validator's exit status and output, the retained output, and the responsible role. Supplying a changed input walks the run again from its start step and reuses each passing result whose inputs still match, so only the steps that depend on the change run again. The [run tests](../../factory/runner/tests/run.rs) check both.

Revalidation is built. When a check program changes, [`runner revalidate`](../../factory/runner/README.md#check-passed-steps-again) runs the checks of a run's passed steps again on their retained outputs, with the program files the run pinned, and repeats no work. A changed program needs [`runner pin`](../../factory/runner/README.md#upgrade-a-check-program) before `revalidate`, which refuses a program that differs from its pin. The record keeps the command with each check program's file and SHA-256 and each step's result. A step whose check now fails goes to repair as if its first check had failed: a repair task, its failure transition, and a next attempt under its own limits. Earlier steps keep their results, and later passed steps that read the rejected output go back to pending. The runner guide lists its exit statuses. The [dispatch tests](../../factory/runner/tests/dispatch/revalidate.rs) check each case.

A run's checks use the program files it pinned. `start` records each check program's file and SHA-256. Before a step begins and before a result is checked, the runner finds the program again; a file with a different SHA-256 blocks the run with cause `check-binary-changed` and judges nothing, so a stale program found earlier in the search order can't decide a step. The runner starts the file it compared with the pin, not one found again by name. On Windows it holds that file open until the check has started; on Linux and macOS a file replaced between the comparison and the start isn't detected. [`runner pin`](../../factory/runner/README.md#upgrade-a-check-program) accepts the files found now and records each pin before and after. Work that finished while its check waited keeps its result and is checked after the pin without another dispatch. The [pin tests](../../factory/runner/tests/dispatch/pins.rs) check each case.

The runner doesn't start [Microsoft Conductor](https://github.com/microsoft/conductor) itself. `runner run` starts the dispatch program the operator names as `PROGRAM`, and that program passes each work order to an agent host, such as Conductor, and returns its result. Conductor can [rerun parallel work on resume](https://github.com/microsoft/conductor/blob/5e37ac7c09d0c37e0192285d2ab1530e85e57424/docs/cli-reference.md#conductor-resume) and [start a new budget window](https://github.com/microsoft/conductor/blob/5e37ac7c09d0c37e0192285d2ab1530e85e57424/src/conductor/engine/limits.py), so the runner keeps its own validated results, attempt limits, and cumulative spending across restarts, whichever host does the work.

Unattended runs are built. [`runner run`](../../factory/runner/README.md#run-to-completion) starts or resumes a run and takes its steps without a person between commands. For each agent or child-workflow step, it starts a dispatch program with the work order, stops that program and every process it started at the step's time limit, and checks the output with the step's validation command. When a run resumes, work that was dispatched when the runner stopped is settled by its `after_interruption` rule, and `--stop-before` pauses a run where a step would begin a new attempt. [`runner summary`](../../factory/runner/README.md#show-what-happened-in-a-pull-request) prints a run's commands, terminal state, and later actions for a pull request. The [dispatch tests](../../factory/runner/tests/dispatch/main.rs) drive `runner run` with a stand-in dispatch program that answers from a script.

Dispatch through Copilot is built. [`copilot-dispatch`](copilot-dispatch.md) is a dispatch program for machines without Conductor. It carries out each agent step with one call to the Copilot command-line program, with the step's agent loaded from the factory's plugin. It limits the call to the step's reservation and reports the AI credits the call used as the step's spending, or the whole reservation without a usage report. A reply that doesn't end in a JSON result fails the step at once. So does a reply Copilot printed after its logs report that it dropped events from the stream the reply comes from; the attempt is charged what the call spent. `--model-for` gives an agent that produces work its own model, and `--repair-model` runs repair attempts on a stronger one. The [Copilot dispatch tests](../../factory/runner/tests/copilot/main.rs) run it with a stand-in for Copilot.

## Sources and expected behavior

The factory discovers operations and client expectations from these sources:

| Source | Use |
|---|---|
| [Azure REST API specifications](https://github.com/Azure/azure-rest-api-specs) and [TypeSpec](https://typespec.io/) | Resource operations, API versions, request and response schemas, and documented errors. |
| [Azure documentation](https://learn.microsoft.com/azure/) and [Microsoft Entra documentation](https://learn.microsoft.com/entra/) | Service behavior, examples, limits, authentication, and scenarios beyond schema shape. |
| Released SDK and client source, such as [Azure SDK for .NET](https://github.com/Azure/azure-sdk-for-net) | Responses that change application-visible behavior, including retries, pagination, typed errors, and follow-up calls. |
| Published SDK test recordings, including [Azure SDK assets](https://github.com/Azure/azure-sdk-assets) | Previously observed requests and responses when their version and conditions answer the scenario's question. |
| Separately authorized real-Azure tests | Expected behavior that the other sources do not settle. |

Discovery doesn't assume that every surface is HTTP or follows the Azure Resource Manager shape. It records each surface's transport and shape from the client source and documentation. A service that began outside Azure, or that keeps a separate surface with its own API, records that origin and the surface's API, authentication, and versioning as sourced facts, and lists what it can't confirm as unknown.

The pack records each source's location, applicable license, and version or commit; for unversioned documentation, it retains the relevant content and retrieval date. A scenario states its initial state, request or client action, expected result, and supporting source. Generated identifiers, time, and other variable fields have explicit comparison rules. A scenario is Azure-validated when it passes in a successful reference execution or when an existing successful Azure run covers the same scenario under applicable versions and conditions. Documentation alone does not establish that status. The pack records the applicable reference result; missing validation remains visible and the scenario cannot count as complete. When sources disagree or do not determine an expected result, the matrix records the uncertainty and routes investigation; an unsupported guess cannot become an acceptance expectation.

The specification pack checker is built. [`factory/schemas`](../../factory/schemas/README.md) reads a pack in the [pack schema](../../factory/schemas/pack.schema.json), rejects a scenario without a source, a version or retained content, or a reference run for a different case, and writes the coverage matrix in the [matrix schema](../../factory/schemas/matrix.schema.json) as JSON or a Markdown table. Each matrix cell reports the highest evidence level its cited run outputs support, and an undetermined or disputed expected result carries its investigation instead of a level. Its [tests](../../factory/schemas/tests/evidence.rs) check each rejection and each level, and check the shipped example pack and generated matrices against both schemas.

The factory prefers existing evidence when it answers the question. A real-Azure test requires a specific unresolved question, an estimated cost, an operator-provided target, and a spending authorization that covers the cost. The operator uses existing authenticated tools outside the agents' context. Factory agents do not receive real credentials. The factory does not store or manage real credentials in code, configuration, prompts, or results, read authentication caches, or retain authenticated traffic. Any observation admitted to the pack contains only the approved test facts needed for comparison, without authentication material.

Client analysis examines the selected application-facing operations at a pinned release and their reachable core, identity, transport, and generated-client dependencies. Syntax-aware searches and focused source reading identify response handling for errors, retries, pagination, polling, authentication challenges, and token acquisition. The client analyst groups paths by observable expectation and records source locations, resolved dependency versions, analysis settings, and unresolved dynamic dispatch or infeasible paths. Existing lockfiles and package-integrity checks verify the dependencies. Static analysis does not establish that all paths are known.

Scenarios exercise the expectations without requiring a permanent public matrix row for every source branch. A separate instrumented coverage run checks which identified branches run; acceptance uses the unmodified released client. A relevant dependency, source, API version, or configuration change invalidates the affected analysis and tests. Matching request shapes across API versions does not establish matching behavior.

## Choosing what to emulate

A double emulates the Azure-specific surface that applications and tools see: Azure Resource Manager resources, the service's own endpoints, and the platform values an application reads. It does not reimplement a general-purpose runtime that already runs locally, and where Microsoft ships an emulator or local runtime for the service, the build routes to official integration instead.

The [select-scope prompt](../../factory/prompts/service-build/select-scope.md) lists each experience a user will want to test, such as a deployment script, the application itself, a scaling rule firing, or a notification, and records one choice for each with its trade-offs and sources:

| Choice | Meaning |
|---|---|
| `emulate` | The double serves the Azure-specific surface. |
| `local-runtime` | An existing local runtime serves the experience; the double emulates only the Azure surface around it. |
| `official` | A Microsoft emulator or local runtime for the service serves it, and the [service-build workflow](../../factory/workflows/service-build.yaml) routes to official integration. |
| `review-surface` | A side effect that cannot happen in a hermetic environment and that neither the data plane nor the control plane shows, such as an email, is recorded for review in the portal, the CLI, and the API. |
| `not-emulated` | The experience is left out, and the trade-offs say why. |

For Azure App Service, the `Microsoft.Web/sites` resource, Kudu's [zip deploy endpoint](https://learn.microsoft.com/azure/app-service/deploy-zip) used by `az webapp deploy`, and the [environment variables](https://learn.microsoft.com/azure/app-service/reference-app-settings) an application reads are emulated. The application runs on its local runtime, and an [action group](https://learn.microsoft.com/azure/azure-monitor/alerts/action-groups) email gets a review surface. The [discover-behavior prompt](../../factory/prompts/service-build/discover-behavior.md) then records sourced findings for every experience the double emulates, runs on a local runtime, or records for review, and the `prompts` check refuses a discovery that leaves one out.

## Checking service behavior

Independent evaluation challenges the scenarios and implementation using varied inputs, invalid examples, and state transitions. It runs separately from the authoring step and uses the preserved acceptance criteria. At execution time, the evaluator generates new valid names and values and records them for reproduction. Independent clients verify creation, update, reading, listing, deletion, and absence where those operations apply. Expected results derive from the contract and qualified reference evidence. The evaluator does not need secret tests. A canned response that passes one example but ignores a changed request or prior state fails the varied-input scenarios.

Tests vary resource names, values, tenant, principal, and operation order where relevant. A second client observes state changes, and rejected conditional writes or authorization attempts leave state and notification effects unchanged. Negative scenarios come from documented error behavior, such as a rejected token, a wrong tenant, or a failed precondition: each sends the rejected request through the released client and checks the documented status and body.

A structural check can't tell a stub from behavior, so an implemented claim must show that it reaches the product. Each implemented claim meets the rule in [Implemented means tested through the released client](../../factory/prompts/service-build/build-the-fake.md#implemented-means-tested-through-the-released-client), which also records the library that validates token signatures as a pinned `validator`. The prompt names each test as `<file>::<test>`, never a crate-wide command, and explains why a client's own token handling isn't a signature check. Each implemented claim names a test of its own: a test that two implemented claims cite is evidence for at most one of them, so the `prompts` check fails it at the build step. Run acceptance then runs the suite two ways: against the product, where every required scenario passes and reports the tests it ran; and against a control product that accepts and closes every connection, where no required scenario may pass. The `prompts` check fails a claim whose named tests are missing from the passing results or that also passes under control.

Every in-scope item has a scenario. The [write-and-validate-scenarios prompt](../../factory/prompts/service-build/write-and-validate-scenarios.md) records the operations and experiences each scenario `covers`, and lists any item the build won't serve under `unsupported` with its sources. Discovery and scope join by the published operation ID, or else by the same HTTP method and path, because some protocols, such as OAuth 2.0 and OpenID Connect, publish no operation IDs. A scenario that cites a released client's file uses the blob URL composed from the client's recorded repository and commit. An operation that a released client calls on another service, such as a token request to Microsoft Entra ID, is recorded with `provided_by` set to that service and with the client file that sends it. It needs no scenario in this run, and this build doesn't implement it; the providing service's run writes its scenarios and implements it. A request this service itself sends to another service, such as a resource server fetching the authority's signing keys from the `jwks_uri` to validate an access token, has no released client to cite. Discovery records it under `dependencies` with the Microsoft Learn page or REST specification file that says the service sends it, and it too is the provider's to implement. That page must be the one select-scope cites as the operation's `source`. The check compares the two locations, so a reviewer confirms that the page says the service sends the request. Each `provided_by` is the providing service's short name in the [service registry](../services/services.yaml), which lists each service's short name, name, and the other names step outputs use for it. The `prompts` check fails a provider the registry doesn't list, or one that resolves to the service the run builds. An operation leaves this run only when select-scope's `provided_by` and discovery's entry for it resolve to the same registered service. When they don't, discovery fails with `provider-mismatch` and the scenarios must cover the operation. Whether the provider implements the operation is for the provider's run to show.

Every item the use case puts in scope is accounted for, so a scenarios step can't drop an item, or a field or behavior the item names, without an `unsupported` entry that says why. The [select-scope prompt](../../factory/prompts/service-build/select-scope.md) quotes each paragraph, list item, table row, and code block of the use case as a requirement, with each field, header, or behavior it names, or sets it aside with a reason. The `prompts` check reads the use case and fails a block that no requirement or set-aside entry quotes, a quote that isn't one whole block, and a code span the requirement doesn't classify. Each requirement then needs a required scenario that lists it in `covers` and whose action or expected result mentions every name the requirement lists, or an `unsupported` entry with the names no scenario can assert. A name that appears only in a scenario's initial state, comparison rules, or conditions doesn't count. The check matches text, so it confirms that each name appears in what a covering scenario does or expects; it doesn't prove that the scenario asserts the name. A requirement with neither fails as uncovered, and a name with neither fails as narrowed.

The step contract has a version. The workflow passes `--contract 5` to every step check. A run that started under an earlier workflow keeps the contract it started with: its pinned workflow passes no version, so the check applies contract 1. Contract 1 requires every field the base step check requires, and none of the fields and rules a later contract adds, such as the `requirements` and `set_aside` fields and the use case input from contract 3, build-the-fake's `base` and owned paths, the scope's `portal_pages` field, and each discovered client's `documentation` from contract 4, and the `credential_forms` field and the pack validation of the written scenarios from contract 5. A scope without `portal_pages` leaves the docs step to capture the Portal pages it records, in both themes, and a client without `documentation` lets the docs page link any of its documentation for the setting. Rules that apply under every contract still apply to such a run: the method-and-path join, composed citations, a client release for each locked or required case, a named test of its own for each implemented claim, the recording of other services' operations, and the coverage of any requirements a scope records. A run on contract 1 or 2 passed select-scope without requirements, so the use-case coverage needs a new run to apply. A run on contract 4 or earlier passed discover-behavior without credential forms, so its scenarios need no `credential_form`, and the credential-form rules apply only to a run that starts under contract 5. A run on contract 4 or earlier also keeps its scenarios check without the pack validator, so a case acceptance would refuse still reaches acceptance there.

Every form of a credential that the pinned released clients send is tested or declared unsupported, so a build can't pass on the one form its scenarios happened to use and then reject a client that sends another. A form differs from another when a service could accept one and reject the other: a client secret against a certificate assertion, a signing algorithm and key-identifier header that change with the authority type, a claim one client release encodes differently from the next, a request resent after a claims challenge, or a token request a managed identity client builds two ways. The [discover-behavior prompt](../../factory/prompts/service-build/discover-behavior.md) records each form under `credential_forms`, with the client release that sends it, the operations that receive it, and the client source lines that build it, read at the pinned commit. The [write-and-validate-scenarios prompt](../../factory/prompts/service-build/write-and-validate-scenarios.md) names, in `credential_form`, the form each locked or required scenario's client sends when that client sends one to an operation the scenario covers, and lists a form the build won't accept under `unsupported` with its sources. The [`prompts` check](../../factory/checks/prompts/src/forms.rs) fails a form whose client discovery didn't analyze, whose operation the scope doesn't give this service, or whose sources aren't files that client's analysis read. It also fails a scenario that leaves its form out, names one discovery didn't record, or runs another client release, and a form that no locked or required scenario sends on an operation and no `unsupported` entry for the form or the whole operation explains. An `unsupported` form appears on the service page as an Unsupported row. The check applies these rules from contract 5.

The scenarios a step writes pass the same pack validator acceptance runs, from contract 5. Acceptance checks the specification pack with [`factory/schemas`](../../factory/schemas/src/lib.rs) before any client starts, so a case it refuses there, such as a disputed expected result whose `conflicting_sources` repeat the case's own source, would otherwise pass the scenarios step and cost a check-and-repair attempt. The [`prompts` check](../../factory/checks/prompts/src/scenarios.rs) calls that validator on the write-and-validate-scenarios output's cases and reports its message under `pack-invalid`. A locked or required case with no client release already fails the scenarios step as `client-missing` under every contract, before acceptance refuses it as naming no client release.

A build changes only its service's files and the files every service build shares. The [service registry](../services/services.yaml) lists, under each service's `paths`, the files its code, documentation, and tests occupy, as exact paths or directories ending in `/**`. The build-the-fake `validation` in [service-build.yaml](../../factory/workflows/service-build.yaml) passes each shared file as `--shared <path>`: `crates/azure-double/src/main.rs`, `crates/azure-double/Cargo.toml`, and `Cargo.lock`. A maintainer adds a shared file by adding another `--shared` pair there. Under contract 4 the build returns `base`, the commit it started from. The check takes the service from the scenarios' `service`, resolves it through the registry, lists the files that `git diff --name-only <base>...<commit>` reports in the repository, and fails the step with `path-not-owned` for each file outside the service's paths and the shared files. A run on an earlier contract returns no `base`, and the check skips the path check for it.

A run in progress can take newer prompts and checks without starting again. The [runner README](../../factory/runner/README.md#run-to-completion) says what the run keeps and what it reads again. To move a service-build run in progress to newer prompts and checks:

1. Commit the newer `factory/workflows/`, `factory/schemas/`, `factory/prompts/`, and `factory/checks/` to the branch checked out in the run's working directory, with the files the `prompts` check reads from outside `factory/`: `docs/design/ambient-conditions.md` and `docs/services/services.yaml`. A prompt can cite a check's README as the format for a file the step writes, as the check-and-repair prompt does for the acceptance suite, so the README must match the checks the run uses.
2. Build the `prompts` and `acceptance` checks from that commit and put them where the runner finds them in place of the earlier ones. On Windows the runner searches for a bare program name in its own directory first, then the system directories, then `PATH`, so replace a copy beside `runner.exe` rather than only one on `PATH`.
3. Run `runner pin --state STATE --run RUN`. The run pinned each check program's file and SHA-256 when it started, and it blocks with cause `check-binary-changed` rather than run a different file, so it uses the newer checks only after [`pin`](../../factory/runner/README.md#upgrade-a-check-program) records them.
4. Run `runner revalidate --state STATE --run RUN` to check the steps that already passed with the newer checks. A step that fails goes to repair, and each later step that read its output goes back to pending.
5. Continue the run with `runner run --state STATE --run RUN -- PROGRAM [ARG]...`.

The next attempt of each step that hasn't passed gets the newer prompt, and the newer check judges it under the run's own contract. Without step 4, a step that already passed is reused on its input versions and isn't checked again.

Coverage distinguishes inventoried operations, implemented stateful behavior, reference comparison, and successful released-client execution under [Support only proven behavior](../design/principles.md#p3-support-only-proven-behavior). The report states the suite version, required scenario count, passes, failures, skips, errors, and exclusions. A missing result, a skipped required scenario, or unsupported required behavior is a failure under [Evidence decides](../design/principles.md#p13-evidence-decides) and returns the work to check and repair.

## Delivering services in a pull request stack

The factory builds services in parallel and publishes them in dependency order. Each agent has its own Git branch and worktree outside the main checkout. A pull request normally covers one service. If a service is too large to review at once, each pull request covers a set of operations a client can use and test together. A change that several services need gets its own pull request below them. Each pull request in the stack follows the [evidence and testing instructions](../../.github/instructions/evidence.md).

The first pull request targets the project's base branch. Each later pull request targets the preceding branch, so reviewers see only that change. Agents can prepare later changes before earlier ones merge. Permission to open a stack does not authorize merging it.

A service pull request shows how the factory built it. For each workflow run, its description includes the output of `runner summary`: the runner commands in the order they ran, the state the run ended in, and each action taken after it ended with the commit that action produced. The [evidence check](../../factory/checks/evidence/README.md) compares the description with the run's record and the pull request's commits.

To see how the [summary interprets recorded program paths](../../factory/runner/README.md#show-what-happened-in-a-pull-request), copy the [sample record](../../factory/checks/evidence/tests/fixtures/blocked-record.json) into a temporary state directory. From the repository root, run:

```bash
state=$(mktemp -d) &&
  mkdir -p "$state/runs/queue-messages-1/record" &&
  cp factory/checks/evidence/tests/fixtures/blocked-record.json \
    "$state/runs/queue-messages-1/record/1.json"
```

In the copy, set `invocations[1].command[0]` to `"D:\\build\\tools\\runner.exe"` (JSON doubles the backslashes). Leave the other values unchanged. With `runner` on your `PATH`, print the summary:

```bash
runner summary --state "$state" --run queue-messages-1
```

The second command appears without the Windows folder:

```console
...
   `runner run --state STATE --run queue-messages-1 -- <path> (2 arguments not shown)`
...
```

During a build and before publishing a dependent change, the runner reads pull request comments, reviews, and conversations on individual lines. It records new or edited feedback in the run record. The responsible agent checks the feedback against the service contract and the [design principles](../design/principles.md). It records which changes are affected, or why the feedback calls for no change. A review comment does not grant permission to run a command or change the project's rules.

For example, a reviewer points out that a shared error response omits a field a released client reads. The factory adds a failing client test, fixes the response, and documents the field in the shared pull request. It updates each service branch that uses the response, including branches with no open pull request. Each affected service reruns its client scenarios on the new base. The runner records the passing commit before publishing that layer. If the base changes again or the runner cannot read the latest feedback, it holds that publication. Other services continue building.

## Acceptance environment

Research, dependency acquisition, and code authoring can use the network. The acceptance environment starts from prepared images and packages. It runs the packaged product, client programs, and test runner together without external network access. The runner checks that local communication works and that an external connection attempt fails. The acceptance environment receives no host credential directories or container-engine socket.

The boundary prevents a scenario from succeeding by reaching real Azure. It does not show whether a third-party component attempted to send telemetry or whether that component disabled telemetry. Azure Double's own behavior and the documented controls of managed tools follow [Stay on the machine](../design/principles.md#p1-stay-on-the-machine) and [No telemetry leaves the machine](../design/principles.md#p2-no-telemetry-leaves-the-machine); a separate observation is required to assess attempted outbound traffic.

Released clients and application code remain unmodified. Scenarios record the documented endpoint and certificate settings they use and keep production security checks enabled under [Work with the clients customers ship](../design/principles.md#p4-work-with-the-clients-customers-ship). A client that cannot connect under those conditions remains a coverage gap.

For example, the [Microsoft Authentication Library for .NET uses instance discovery](https://learn.microsoft.com/en-us/entra/msal/dotnet/advanced/custom-authority-aliases) to validate an authority. An identity scenario starts the application with its usual authority builder and an empty cache, blocks external network access, and attempts to acquire a token. If that path needs a public endpoint, the matrix names the client version and the operation that could not complete offline. A different builder that works in a sample does not establish support for the application's original path.

**Testing is hermetic.** Several worktrees can run checks at the same time, each with its own acceptance container. Each run derives its container and network names, volumes, temporary directories, and state from its run, and chooses its ports at run time. A run never reads, changes, or removes another run's resources, and it never changes host-wide settings. Cleanup removes only what the run created.

**Checks run in parallel.** The [CI workflow](../../.github/workflows/ci.yml) gives each engine-host check its own job, so a pull request waits for the slowest check, not for the sum of all of them. Each job has its own engine host and its own acceptance container, so splitting a check shares nothing between runs. A new check joins the workflow as its own job unless it needs another check's result. A new push to a pull request cancels the run it replaces, which keeps a stack of pull requests from queuing work nobody will read.

## State, ambient conditions, and asynchronous behavior

The factory derives state transitions from service evidence and tests different valid requests and operation sequences.

The standalone `azure-double-state` crate is a state store that changes through optimistic concurrency and supports snapshot, restore, and reset. The example provider, the shared tenant store in `azure-double-directory`, and the server's fault rules keep their data in it. [State store](../design/state-store.md) describes the store and the experiment that chose it.

A service also reads **ambient conditions**, inputs from its surroundings such as the time, the caller's location, or a sign-in policy's outcome. [Ambient conditions](../design/ambient-conditions.md) defines each condition, how tests control it, and how the factory decides which conditions a service reads.

For example, a test uses a released client to create an [Azure Monitor metric alert rule](https://learn.microsoft.com/azure/azure-monitor/alerts/alerts-overview): fire when average CPU usage exceeds 80 percent over five minutes. It attaches an [action group](https://learn.microsoft.com/azure/azure-monitor/alerts/action-groups) with an email recipient.

The test supplies timestamped CPU samples through the test-control API and sets the clock to the next evaluation. A five-minute average of 70 percent leaves the alert inactive and produces no message. When the average reaches 90 percent, the rule fires. In Azure, the action group sends email to its configured recipient. In Azure Double, the same action creates a synthetic message for that recipient in the local environment. A person can read it in the portal or CLI; a test can read the same message through the API. No email leaves the machine.

A separate test enables an [alert processing rule](https://learn.microsoft.com/azure/azure-monitor/alerts/alerts-processing-rules) that suppresses the action group. The alert still fires and remains visible, but no message appears, even after suppression ends. Another test checks that a stateful alert recovers after the documented consecutive evaluations below the threshold and can fire again on a later breach. These tests cover evaluation of supplied samples; they do not establish Azure Monitor ingestion compatibility.

The local message belongs to the test tenant and identifies the recipient, event, resource, rule, simulated time, and structured payload. Messages use Azure Double's own visual identity and local links and do not copy Microsoft email templates.

## Reference models and generated tests

Azure service behavior has no formal model. Observed Azure behavior is the authority on expected behavior, and a formal specification would only restate the team's interpretation of it.

**Service behavior** is checked against a reference model:

- Each stateful resource has an **executable reference model** in plain Rust. Qualified reference evidence validates the model's transitions.
- Generated operation sequences from [`proptest`](https://docs.rs/proptest) and [`proptest-state-machine`](https://docs.rs/proptest-state-machine) compare the emulator with the model across varied inputs.
- When a sequence fails, the test runner reduces it and records the reduced sequence, initial state, expected and actual results, and the seed needed to rerun it. The reduced failure becomes a repair task in the run record.

**Concurrency** is checked from externally observed histories:

- Concurrency checks independently observe invocation, completion, reads, failures, and effects. Each observed history must be linearizable against the reference model: every operation appears to take effect at one instant between its invocation and its completion. An implementation's own commit order cannot establish a valid history by itself.
- [`shuttle`](https://docs.rs/shuttle) explores thread schedules. [`loom`](https://docs.rs/loom) checks only small custom atomic primitives. Both support [No locks](../design/principles.md#p9-no-locks).

**Save and restore, and scheduled evaluations,** are checked with generated metamorphic properties and an injected clock. A metamorphic property states that two ways of reaching a state give the same result. These properties come from the [time checks](../design/ambient-conditions.md#time-checks):

- Setting the clock once to an instant beyond several boundaries produces the same result as setting it to each boundary in order.
- Restoring a saved environment reproduces its state, clock, and pending work.
- Crossing a completed evaluation's instant again never repeats that evaluation.

**The factory runner's crash, restart, retry, and spending protocol** is the only formal model. The factory designs this protocol itself, its state space is small, and its defects depend on exact crash interleavings that sampled tests miss.

- [`stateright`](https://docs.rs/stateright) checks the model exhaustively in Rust within bounds of about 3 steps, 1 side-effecting step, 2 crashes, and 1 budget increase.
- The same model drives `proptest-state-machine` conformance tests of the real runner. A fake provider and a fake filesystem inject a crash at every durable write.
- Reachability checks confirm that the crash-after-charge and unknown-outcome states occur.

The model checks these properties. A spending reservation is budget committed to work already dispatched.

- Provider charges plus outstanding reservations never exceed total authorized spending.
- A run never reaches **Complete** without every required check passing.
- An increased authorization never resets recorded spending.
- A failed result write blocks the next paid dispatch.
- A side-effecting step whose outcome is unknown is never repeated until diagnosis establishes the outcome or the workflow's declared recovery procedure allows the repeat.

The protocol model is built. The [`factory-runner-model`](../../factory/runner/model/src/lib.rs) crate models a workflow of three steps, one of them a side-effecting command, and its [model tests](../../factory/runner/model/tests/model.rs) use `stateright` to explore every interleaving of two crashes, one failed record write, and one budget increase, from a budget that runs short and one that covers a passing run. The five properties hold in every reachable state, also at four crashes, two failed writes, and three budget increases from budgets of 0 to 4 units, a search of about 59,000 states. The search reaches a crash after a charge, an unknown outcome, a spending block, and a completed run. It also reaches the case each property guards: a spending block and spending up to the authorization, a failing required check, a budget increase and a crash after a charge, a failing write before a dispatch, and a restart that verifies an interrupted command. A property that held only because its case never occurred would show nothing. The model charges interrupted agent work its whole reservation and leaves out the spending a dispatch program reports before the runner stops; the dispatch test `interrupted_work_is_charged_its_saved_report` checks that charge. `cargo test -p factory-runner-model` runs the search. No test drives the real runner through the model's transitions.

A model check covers only its stated bounds, and a sampled test is not an exhaustive proof. The tech stack excludes TLA+, Lean, the [P language](https://p-org.github.io/P/), and Kani.

## Recovery and spending

The runner writes each completed step's validated result before advancing. The run record identifies the workflow revision, expanded prompt or command, each completed step's inputs and retained outputs, validation result, transitions, attempts, and cumulative authorized spending. It uses existing immutable identifiers, such as commits, package versions, and image digests, where they are available, and checksums only for unversioned local artifacts whose contents must stay unchanged for reuse. The runner retains completed outputs and outstanding reservations across process restarts and budget increases.

The run record stores each completed step's retained outputs at `runs/<run-id>/<output>` under the factory's state directory, and execution evidence cites an output by that path.

The run record store is built. [`runner start`, `supply`, and `status`](../../factory/runner/README.md#run-a-workflow) start a run of a valid definition, keep the workflow text and each version of a supplied input in the record, and print the latest record. The [record store](../../factory/runner/src/run/record.rs) writes each change as a new numbered version and never rewrites one, and `start` refuses a state directory inside a Git working tree. The [run tests](../../factory/runner/tests/run.rs) check that refusal and that a failed write leaves the record as it was.

Spending is built. A run starts with a budget, and [`runner next`](../../factory/runner/README.md#run-a-workflow) reserves a step's authorized spending before it dispatches or runs the step. Only a step whose authorized spending is more than the remaining budget asks the operator for a decision, and `runner authorize` adds to the budget without changing recorded spending or outstanding reservations. A command step that stopped mid-run is charged its reservation, then runs again or is verified as its `after_interruption` mode says; a verification result that is neither yes nor no blocks the step for diagnosis. When a run resumes, agent and workflow work that was dispatched when the runner stopped is settled the same way. `runner settle` does the same when an operator must change an input first. The work is charged what its dispatch program reported before the runner stopped. Without a saved report, it's charged its whole reservation, because a possible charge the runner can't recover counts as spent. A dispatch program reports `{"started": true}` before it starts anything that can spend, so one that the runner watched exit without that report, any spending, or an output never started the work: it's charged nothing and uses no attempt, and the run stops with its error output. An interrupted attempt that was charged something is bounded by the budget; one charged nothing counts toward the step's attempt limit, so its reruns stay bounded too. The [spending ledger](../../factory/runner/src/run/spending.rs) keeps these totals, and the [run tests](../../factory/runner/tests/run.rs) check the decision, the authorization increase, and that a failed write stops a paid dispatch.

On restart, the runner reuses results whose inputs and outputs still match. Changed inputs invalidate only the steps that depend on them. Before an action that changes something outside the run, the runner records what it is about to do and how to check the result. For example, if it loses the response to a request to open a pull request, it looks for the expected head and base before trying again. A match lets the step continue without opening a second pull request. The runner retries only when it can establish that doing so is safe. If the result is still ambiguous, it holds that step for bounded investigation rather than repeating the action. A failed result write prevents another paid dispatch; a budget increase preserves prior spending.

A provider request may incur cost immediately before a crash even when no response is durably received. The runner records that uncertainty and reconciles it through the provider when supported. When the result cannot be recovered, the runner counts the possible charge as spent and retries only when the remaining budget covers the retry. The factory does not promise to recover a response that was never saved.

## Agents and session start

Agent names identify roles in the plugin. Definitions state each agent's expertise, inputs, outputs, and tools.

| Agent | Role |
|---|---|
| Linden | Reads service contracts and documentation. |
| Marin | Analyzes released clients and their response-dependent behavior. |
| Sage | Writes scenarios and identifies missing reference evidence. |
| Rowan | Builds the fake and repairs implementation or workflow defects identified by a check. |
| Ellis | Independently evaluates scenarios, artifacts, and check results. |
| Dana | Reviews reference models, the runner model, assumptions, and generated state-machine tests. |
| Noor | Diagnoses repeated ineffective repairs and interrupted steps with unknown outcomes, and identifies remedies. |
| Avery | Reviews sign-in protocols, tokens, and identity behavior. |
| Iris | Reviews portal and CLI behavior and accessibility. |
| Quinn | Reviews Rust implementation and state-engine design. |

The plugin's routing table lists the agents and their roles. Session-start hooks provide the table and the factory launch command as context on Windows, macOS, and Linux. The hooks do not start a model turn. A consistency check compares agent definitions with the table and runs both the PowerShell and shell hooks to verify their output.

The agents and their routing are built. The [agent definitions](../../factory/com.github.copilot/agents) and the [routing table](../../factory/com.github.copilot/hooks/routing.md) are part of the plugin, and [hooks.json](../../factory/com.github.copilot/hooks/hooks.json) runs [session-start.ps1](../../factory/com.github.copilot/hooks/session-start.ps1) or [session-start.sh](../../factory/com.github.copilot/hooks/session-start.sh) when a session starts. The table also gives the `runner start` command that starts a factory run. The [`agent-routing` check](../../factory/checks/agent-routing/src/main.rs) is the consistency check. Its [routing tests](../../factory/checks/agent-routing/tests/routing.rs) cover added, removed, and renamed agents, field and tool limits, hook output, and that the hooks start no model turn. Its [session tests](../../factory/checks/agent-routing/tests/session.rs) start real Copilot sessions to check that a new session receives the table and can give the launch command, that no agent reads planted credentials, and that the builder agent adds no behavior without a source. The [factory plugin guide](../../factory/README.md#check-the-agents-and-routing-table) gives the commands.

The plugin includes one self-contained writing skill. Every agent uses it for text that people read: pull request titles and descriptions, commit messages, issue and review comments, reports, documentation, CLI help and errors, and portal text. The skill states its writing rules and gives a procedure for each kind of text, including the documentation procedures. Its checker reports mechanical rule breaks on Windows, macOS, and Linux without network access. A different agent then reads the text as its intended reader and confirms that the reader learns what they need on the first read.

## Other workflows

The [workflow directory](workflows/README.md) maps contributor requests, upstream releases, and scheduled jobs to their entry points. Each definition gives the caller, inputs, execution environment, steps, and result. These are the contracts for the runner's YAML definitions.

[`factory/workflows/version-update.yaml`](../../factory/workflows/version-update.yaml) runs the [SDK or API version check](workflows/version-update.md). Its step prompts are in [`factory/prompts/version-update/`](../../factory/prompts/version-update/), and the `prompts` check holds each step's output to its schema and to the rules in [`version.rs`](../../factory/checks/prompts/src/version.rs). The `resolve-difference` step runs the service build as a child workflow: the runner hands it to the dispatch program as a work order that names `service-build` and its inputs. No dispatch program in the repository runs a child workflow. `copilot-dispatch` runs only agent steps and refuses this one, so a live run can't complete `resolve-difference`. The tests run that step with a stand-in dispatch program.

## Checks and required artifacts

The [pull request dispatcher](checks/pr-dispatch.md) lists review candidates for maintainers. It runs separately from the service build workflows. It isn't a check: it exits with 0 whenever it prints the queue, including pull requests whose checks failed.

Each factory check writes machine-readable results, except `runner validate`, which prints one `<file>: <finding>` line per finding to standard error. It returns zero only when all required cases pass. A failure or a missing result gives a nonzero exit code.

| Required artifact | Invocation contract and result |
|---|---|
| `factory/workflows/service-build.yaml` and the other workflow definitions | `factory/runner validate --workflow <workflow>` checks inputs, output schemas, transitions, limits, and restart behavior. Invalid or missing definitions produce an error. The [validator](../../factory/runner/src/validate.rs) is built. |
| [`factory/checks/workflows`](../../factory/checks/workflows/README.md) | `workflows --workflow <workflow> --fixtures <fixtures> [--runner <file>]` plays each case file in the fixtures directory against the factory runner: it starts a run, takes the case's actions, and compares each runner answer, the recorded transitions, and the recorded repair tasks with the case. The [delivery cases](../../factory/fixtures/workflows/delivery/) cover success, failure, repair, interruption, restart, a changed input, a budget increase, a completed side effect, safe recovery, and an unknown outcome that goes to diagnosis. A case also fails when a retained output changes after the runner records it. The JSON report lists each case's transitions and each reused paid result with its attempt and cost, and each failed case gets one line on standard error that names it. |
| [`factory/checks/prompts`](../../factory/checks/prompts/src/main.rs) | `prompts --workflow <workflow> --step <step> --output <file> [--contract <n>] [--input <name> <file>]... [--shared <path>]...` checks one step's returned output against the step's output schema in the workflow and the rules its [prompt](../../factory/prompts/service-build/) states, which [Prompts check rules](#prompts-check-rules) lists. It prints `<step>: <code>: <detail>` for each defect and exits 1, or exits 2 when it can't run. `prompts --run-acceptance --evaluation <file>` runs `factory/checks/acceptance` on the image and suite that an evaluation records, with the control run, and prints its report. `prompts --coverage-matrix --input <step> <file>...` prints a service page's coverage matrix from the `select-scope`, `discover-behavior`, `write-and-validate-scenarios`, `build-the-fake`, and `run-acceptance` outputs. `prompts --service-links <dir>` checks the service pages at the top of a published stack. |
| [`factory/checks/agent-routing`](../../factory/checks/agent-routing/src/main.rs) | `factory/checks/agent-routing --agents <directory> --table <file> --hooks <directory>` compares definitions and the routing table, detects added, removed, and renamed agents and an agent listed twice, and runs both startup hooks. The hook context must match the table. |
| [`factory/checks/evidence`](../../factory/checks/evidence/README.md) | `factory/checks/evidence --body <file> --state <directory> --run <run-id> --base <revision> --head <revision>` reads the newest version of the run's record. It passes only when the pull request description shows, under the run's heading and as `runner summary` prints them, each recorded runner command in the order it ran, the run's terminal state, and each action taken after the run ended in the order it was taken, or the line that says the record keeps none. Each action's commit must be one the head contains and the base doesn't. A run still marked running fails. The JSON report names each missing piece and the lines the description needs. |
| [`.github/skills/contribution-review/SKILL.md`](../../.github/skills/contribution-review/SKILL.md) | The `contribution-review` custom agent follows this skill for a base and head revision. Its report flags changes to agent definitions, `AGENTS.md`, agent instructions, permissions, and project rules for maintainer review. |
| [`factory/checks/contribution-review`](checks/contribution-review.md) | `factory/checks/contribution-review --base <revision> --head <revision>` compares head with its merge base. Its Markdown report has a fixed layout, the same headings in the same order and one line for each file, so agents read it as reliably as people do. It lists each changed file that sets rules for agents or contributors, such as agent definitions, `AGENTS.md`, agent instructions, CI workflows, and contributor guidelines, first for maintainer review. It names each changed package without a test update or a documentation update and exits nonzero when either is missing. A reviewer still decides whether the updates cover the changed behavior. The check's [guide](checks/contribution-review.md#read-the-report) holds the complete list of rule-file paths, which [`classify.rs`](../../factory/checks/contribution-review/src/classify.rs) applies; step 4 of the skill above names the same kinds of rule files in general terms and changes with it. The check is built, and its [tests](../../factory/checks/contribution-review/tests/review.rs) run it on revision pairs in a temporary Git repository. |
| [`factory/checks/acceptance`](../../factory/checks/acceptance/README.md) | `cargo run --locked -p factory-acceptance-check -- --image <product image> --suite <suite file> --report <report file> [--timeout <seconds>] [--control]` runs the `acceptance` binary. A report of `-` goes to standard output only. With `--evaluation <file> --report <report file>` in place of `--image` and `--suite`, it reads the image and suite from a check-and-repair evaluation and runs the control. It first validates the suite's specification pack and traces each required scenario to a pack case with a settled expected result, a source with a location, a license, and either a version or a retrieval date with the cited content, and a client release that a suite client declares. If a required scenario doesn't trace, it writes the report and exits 1 before it starts a container. Otherwise it starts the packaged product and released clients with no external network, checks the network boundary and readiness, and counts each required scenario's result. Once the product passes, `--control` runs the suite again against a control product that accepts and closes every connection on the product's port, and a required scenario that passes under control fails the check. It exits 0 only when every required scenario passes and none passes under control, 1 when the run isn't accepted, and 2 when it can't run. The service-build workflow's run-acceptance step runs it as `prompts --run-acceptance --evaluation <file>`, on the image and suite that the evaluation records, with the control run, and `prompts` then checks the report against the locked scenarios. |
| `factory/checks/models` | `factory/checks/models --model <file> --fixtures <fixtures> --report <file>` runs `stateright` model checking of the runner protocol, including its reachability checks, and runs conformance tests that compare the emulator with each reference model. The runner protocol's model check is built as the [`factory-runner-model`](../../factory/runner/model/src/lib.rs) crate, and `cargo test -p factory-runner-model` runs it. The `factory/checks/models` command and the conformance tests are not built. |
| [`factory/checks/security`](../../factory/checks/security/README.md) | `factory/checks/security --artifact <package> --fixtures <fixtures> --report <file>` runs the selected authentication, authorization, and tenant-isolation cases against the built package and reports failures. Each case names the documentation, API contract, or client source that establishes its expected responses. The check is built, and its [tests](../../factory/checks/security/tests/security.rs) run it on a fixture package, which must pass every case. |
| [`factory/checks/source-similarity`](checks/source-similarity.md) | `factory/checks/source-similarity --source <directory> --references <sources> --report <file>` reports matching exact or normalized code spans with their source locations for maintainer review. A match does not decide whether copying occurred. The check is built, and its [tests](../../factory/checks/source-similarity/tests/similarity.rs) confirm that a report names both locations of each span and carries no copying verdict. |
| `.github/workflows/weekly-re-audit.md` | `gh aw compile weekly-re-audit --strict` compiles the scheduled and manually dispatched workflow. The generated workflow runs acceptance, retains results, and opens or updates a GitHub issue for each failure. |

The implementation also runs these checks:

- Each contract in the table has an executable command, with tests of its exit status and output and documented prerequisites.
- `cargo xtask ci` runs the standard CI suite that the [development tasks page](../xtask.md#cargo-xtask-ci) describes. Its `deny` step checks the [dependency policy](../dependency-policy.md) against a recorded advisory database revision.
- Configured GitHub secret scanning and security review provide separate evidence about secrets. No agent decides whether a suspected secret is real.
- A `factory/checks/source-similarity` finding starts a maintainer review and does not prove copying.
- The [AI-Scan CLI](https://github.com/microsoft/accessibility-insights-service/blob/main/packages/cli/README.md) checks each portal page, and the run records its version and results.
- Human interaction review follows [Beautiful, accessible interface](../design/principles.md#p12-beautiful-accessible-interface).

Prompt inspection alone cannot establish that a workflow works. Generated workflows also run against fixtures that exercise successful and failing checks, missing artifacts, repair, restart, and budget changes. Invalid inputs must make the corresponding checks fail. The runner reports missing evidence rather than accepting an agent-authored success field.

### Prompts check rules

`prompts --workflow` applies each rule a step's prompt states and its schema can't:

- Every ambient condition in [Ambient conditions](../design/ambient-conditions.md) has a source.
- The clients and operations are analyzed, and the experiences are discovered.
- Scenarios are validated and locked, and their expectations stay unchanged.
- Every in-scope item has a scenario or a sourced `unsupported` entry.
- From contract 5, each credential form the pinned clients send is recorded from the client source that builds it, and sent by a locked or required scenario that names it or listed in a sourced `unsupported` entry. The scenarios pass the pack validator acceptance runs.
- Every use-case block is quoted as a requirement or set aside. Each requirement, and each name it lists, is covered by a required scenario or a sourced `unsupported` entry.
- Each operation another service provides names a registered providing service. It cites the released client source that calls it or, for a request the service sends itself, the Microsoft documentation that says it does.
- A build changes only its service's registered paths and the shared files each `--shared` gives.
- Each unimplemented scenario has a sourced reason. Each implemented one has named released-client tests that pass against the product and fail against the control.
- The acceptance suite requires every locked required scenario, and the acceptance trace's source, client release, API version, and expected result match each locked scenario.
- The service page holds the generated coverage matrix: a Supported row for each implemented scenario, the reason for each unimplemented one, and a Provided by row for each operation another service provides that names the registered service and links its page.
- Each operation on the service page links Microsoft Learn or the REST specification file at the commit the scope cites for it, and each pinned client's setting links a page of the client's documentation that discovery recorded.
- The page shows a write command and a read command with the output each printed. Each command names its scope operation's HTTP method and sends a path that the operation's path template matches. Its differences from Azure name each Unsupported and Not implemented matrix row, and any other difference links a source the scope or discovery records.
- Each Portal page the scope lists has screenshots in both themes that match their recorded checksums and carry alt text that says the values are fictional. Every relative link resolves.
- Published results match acceptance.

`prompts --service-links <dir>` checks that the registry names no service twice, that each folder belongs to a registered service and holds its root page, that no page is left beside the folders, and that every relative link in the folder's pages resolves to a file and, in a Markdown page, to the heading its fragment names, including a Provided by link to a page that a later pull request in the same stack adds. `cargo xtask ci` runs it on the repository's `docs/services` through the prompts check's tests, so every commit, including the top of a stack, fails on a service page link whose target is missing.
