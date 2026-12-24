# Build one service

The [service-build workflow](../../../factory/workflows/service-build.yaml) runs this procedure. Each agent step follows its [step prompt](../../../factory/prompts/service-build).

**Start:** The plugin receives a bounded single-service build request, a [plan](planning.md) dispatches a service, or a [version check](version-update.md) identifies behavior that needs changing. The input names the service, client use case, target base, and required versions, and for a service with an official emulator, the outcome (`official`, `double`, or `both`) the person picked, on a line of its own such as `Outcome: both`.

The first line of the `target-base` input, blank lines aside, names the commit the build starts from. Put that commit, such as its full ID, alone on the line. Any lines after it are notes for the run's agents, such as facts about the base and rules for the build.

**Location:** Research and authoring run in the service's Git worktree. Acceptance runs the packaged product and released clients together [without external network access](../README.md#acceptance-environment).

| Step | Checked result and next step |
|---|---|
| Select scope | Record the operations, with their method and path and each API version the pinned clients send them at, and the client versions the use case needs. Quote each paragraph, list item, table row, and code block of the use case as a requirement with the fields and behaviors it names, or set it aside with a reason. An operation that a released client calls on another service, or that this service sends to another service, records that service's registered short name in `provided_by`; that service's run writes the operation's scenarios and implements it. The [select-scope prompt](../../../factory/prompts/service-build/select-scope.md) sets `official_implementation` to `true` when Microsoft publishes and supports an emulator or local runtime for the service, even one that serves only some of the selected operations, and keeps each operation it doesn't serve in the scope. For an official emulator, record the outcome the person running the factory picked, as [Services with an official emulator](../../design/official-emulators.md#how-the-factory-produces-each-side) describes: for `official`, call [official integration](official-integration.md) and return its result; for `both`, call official integration, then discover behavior for the double; for `double`, discover behavior. For a local runtime, call official integration and return its result. Otherwise discover behavior. When the request names no outcome the service can take, such as no outcome for a service with an official emulator, hold the run with a block that gives the cause, names the `service` input, and says which `Outcome:` line clears it; a new `service` input resumes the run at this step, and `runner next` shows that block. |
| Discover behavior | Build a specification pack from the service contract, released clients, and observed behavior. Record every form of credential, token, or assertion the pinned clients send each in-scope operation, with the client source that builds it. List every transport each client can use on each plane. Record each transport variant this service will not serve under `left_out`, with its reason and sources. Operations another service answers do not select transports for this service. Identify inputs that change what the client sees, then write scenarios. From contract 28, a dependency library in scope that sends no requests to the service, with no call shapes and no transports, routes back to select scope under `needs_evidence`: scope drops it, or keeps it and answers with the requests it sends, and discovery runs again against the answered scope. |
| Write and validate scenarios | Validate each required case against Azure, or reuse a recorded successful Azure run for the same behavior, versions, and conditions. From contract 22, a case locks from an authorized reference run only with the expected result that run records for it, cited with the run's ID, date, and artifact; every authorized run counts, whatever order the references list them in, so a pass without a recorded answer doesn't hide another run's answer, and answers that differ, in one run or across runs, leave the case open, as does a pass without any recorded answer. A run on an earlier contract locks a case from the first authorized run that passed it. When no reference run is authorized, lock the case from the service contract, documentation, and released-client analysis, report its Azure validation as open, and continue. A case whose authorized reference run has no result holds the build until its result arrives. Lock the expectations before building the fake. Every in-scope operation and experience has a scenario that covers it, with its API versions recorded as [API versions](../../../factory/prompts/service-build/write-and-validate-scenarios.md#api-versions) says from contract 12, or an `unsupported` entry with its sources. Every use-case requirement has a required scenario whose action or expected result mentions each field and behavior it lists, or an `unsupported` entry for what no scenario asserts. Every credential form discovery records is sent by a locked or required scenario that names it on each operation that receives it, or has an `unsupported` entry with its sources. Every case passes the pack validator acceptance runs before any client starts. A rerun reads the scenarios it replaces and keeps their coverage, or gives a sourced reason for each required scenario whose coverage goes, from contract 8. A fact or choice that scope or discovery should have recorded goes back to that step as a question in `needs_evidence`, or as a question the reply ends with, the same way the build's questions do, and the scenarios run again with the answer. Under the `both` outcome, take over each required scenario that `integrate-before-double`'s checked result reports the official implementation didn't pass: keep it required, with that result's `cases` entry as its case, unchanged in every field, including its starting state, conditions, API version, action, expected result, and source, which may be a location discovery didn't read, and leave it out of `unsupported`. Cover each selected operation that result lists in `unsupported` with a required scenario, and leave the operation out of the double's `unsupported`. A taken-over case locks only when its expected result is settled, so acceptance runs the same test against the double. While its authorized reference run has no result it stays unlocked and unchanged, and the build holds. When the official case's expected result is a question and an authorized reference run passed the case and records its answer, that answer settles the question, as the only change, and the case locks. When no reference run passed it or recorded an answer, when the answers passing runs record differ, in one run or across runs, when the answer contradicts the official case's expected result, or when no reference run covers it and the sources disagree, it stays open, with the question as its only change, and the build leaves it out and reports why. |
| Build protocol crates | For each protocol other than HTTP that a discovered operation uses and the emulator's server speaks, name the shared crate that implements it, or build the crate when none exists, so a missing protocol never stops the build, and reuse the crate that already serves a protocol instead of building another. A protocol whose every scope operation sets `served_in` to the existing file outside the server that answers it, such as a portal page that answers messages between browser frames, needs no crate. When no protocol needs a crate, return the commit the step starts from unchanged. Start from the target base, or under `both` from the official integration's commit from contract 39, change only those crates and the workspace's `Cargo.toml` and `Cargo.lock`, and record the license and maintainer of every registry package the lockfile adds; each license must be one `deny.toml` allows. Build each crate from the public contract the scope gives for its protocol. Every service that speaks the protocol reuses the crate. |
| Register the service | Without an agent, run `prompts --register-service` in the service worktree at the protocol crates' commit. For a service the [service registry](../../services/services.yaml) doesn't serve, it appends the service's entry with its short name, name, provider crate, and the four standard paths, adds the provider crate with a declaration that serves no route, links the crate from `crates/azure-double`, adds the empty executable test module, and commits those files. A registered service needs no commit when its entry lists `tests/acceptance/<short>/**`; otherwise the command adds that path and commits the registry. A second run returns the first run's commit. A short name, crate, or test module another service has, a short name that starts with a digit or is a Rust keyword, or a worktree that has moved or has changes, refuses the step and blocks the run. The check requires the entry to list the acceptance path. It accepts only that added path, or the registration files and one appended, well-formed entry, each file exactly as the command generates it from the protocol crates' commit. The step runs on each route that builds the double, after the protocol crates and before the build, under `double` and under `both` after official integration returns; the `official` outcome and a local runtime end at official integration and register nothing. |
| Build the fake | Starting from the registration's commit, implement request and state changes against the locked scenarios. Back each implemented scenario with named tests that run it through the released client against the fake, and list each scenario left unimplemented with its reason and the source that shows it. A requirement the use case states doesn't lock a scenario by itself: when no source supports it, its scenario stays open, the build leaves it unimplemented and lists the requirement as unresolved, and builds everything else. The build never declines. A question its reply asks the operator routes back to scope or discovery like any other question, as [Questions route back](../README.md#questions-route-back) says, and fails the attempt with the question named only when that step answered it or recorded a gap and the build asks again. Use the file that an operation's `served_in` names to answer it. Serve each protocol other than HTTP that an implemented scenario and the emulator's server both speak as the [listener rule](../README.md#prompts-check-rules) describes: on a default port a served client transport lists, under `<service>.azure-double.localhost`, and over TLS with the development certificate when that transport requires TLS, without it when the transport has none, and either way when its TLS is optional. If none of the served transports for a protocol lists a default network port, such as a local command, omit the listener. Record the runner for each scenario whose tests need privileges, such as mounting a file system; acceptance doesn't select a runner from that record. Information the build needs that scope or discovery should have recorded, such as how the service treats an empty list or a paging token goes back to that step as questions in `needs_evidence`; when the build asks both, scope answers first and then discovery. Each step answers each of its questions in `evidence_answers`, with an answer or a gap and the sources read, and the check fails a reply that leaves one out. Each returns its earlier result otherwise unchanged, because the scenarios rest on it: the check fails a reply that changes the selected operations, client versions, or any other field besides its answers and gaps, or that drops an earlier answer or gap. A defect the check also finds in the earlier result, as when a newer check put in place during the run rejects it, stays with that result and doesn't fail the reply that keeps it. The build runs again without redoing the scenarios. After three route backs, another question blocks the run with every open question named. When the scope cites a REST specification, pin it in the service registry, name each route's `operation`, mark each covering HTTP test with `// covers: <short> <OperationId>`, and mark the page's operations table. The step's check runs [cargo xtask coverage](../../xtask.md#cargo-xtask-coverage) in the pinned build image, refreshes the snapshot and writes the table there when a finding calls for it, and the build commits those changes. Keep the tests and documentation with the change and commit it. From contract 27 the step's check builds the package and runs its tests itself, with `cargo test --workspace --locked` on the committed tree in the pinned build image, and fails with `package-failed` and what the command printed; the build doesn't build the package with the host's tools and records that command as the one it expects the check to run. Change only the service's registered paths and the files every service build shares. Serve a credential a released client needs through an API that creates and returns it, never from the process environment, startup configuration, or a constant other than a published emulator key that cites its publisher's page, as [credentials.md](../../../factory/prompts/service-build/credentials.md) says; from contract 38 the check fails a line the build adds outside tests that reads the environment or command line, as `environment-read`, a constant that holds other key material, as `credential-constant`, or a published key without its citation, as `credential-uncited`. |
| Check and repair | Build the package and run the affected checks. Test each implemented claim against its documented behavior, and write the acceptance suite and specification pack. A generated value fails as `generated-value-seen` when a string or number field of the locked scenarios equals it, or holds it with no letter or digit directly before or after it; field names aren't searched. The same characters inside a longer run of letters and digits don't fail, such as `18` in `0B18`, while `18` in `2021-04-18` does. A copy is therefore also missed where it touches a letter or digit, as in `18ms`; where it follows a percent escape, such as `vault7f3` in `%3Dvault7f3`; and where it ends in punctuation and the text goes on, such as `https://x.test/` in `https://x.test/secrets`. Return a failure to the agent responsible for the defect; repeat the affected checks. Continue to acceptance when they pass. |
| Run acceptance | Run all required scenarios against the package with unchanged released clients, then against a control product that closes every connection. A failed, missing, or unexpectedly skipped case, an implemented claim whose named tests didn't run and pass, or a scenario without a recorded failure under control, whether it passed, was skipped, had an error, or has no result, returns to check and repair. When every required case passes, write the service docs. |
| Write service docs | Write the service's root page `docs/services/<short>/README.md`, in the folder named by its entry in the service registry `docs/services/services.yaml`, link it from the services page, and paste in the coverage matrix that `prompts --coverage-matrix` generates from the scope, discovery, scenarios, build, and acceptance results. Show a command that writes data and one that reads it back, with the output each printed. Capture each Portal page the scope lists in `portal_pages` in the light and dark themes from the built product, headless and offline, or record that the scope lists none. Record in `setup` the variables a reader sets first, such as `export ENDPOINT=...`, each a literal value for a variable a demonstration on the page expands. A page whose matrix, screenshots, commands, or links don't match the record returns to this step. When the check passes, replay the page's demonstrations. |
| Replay demonstrations | Without an agent, start the image that acceptance accepted with the suite's product command and no external network, give a fresh container from that image, with a read-only file system and a new empty working and home directory, only the variables the recorded `setup` assigns, then run each command the page shows in a `console` block, in page order, and record each one's exit status and output. A page command that fails, a command the replay never reached, or output the page shows that the accepted build didn't print returns to the write-service-docs step with the replay's transcript. The rule applies from contract 6, as [Evidence decides](../../design/principles.md#p13-evidence-decides) requires: the page's output comes from the accepted build, not from the agent that wrote the page. When every demonstration matches, publish results. |
| Publish results | Record the tested commit, versions, required count, outcomes, and gaps, including the requirements the build leaves unresolved, and include the service's page and screenshots in the change. Under the `both` outcome, copy `integrate-before-double`'s checked result unchanged into `official`, so the result reports the official side's coverage beside the double's. Hand the result to the caller for [delivery](README.md#from-a-request-to-a-stack). |

The build check reads file permissions from the [service registry](../../services/services.yaml). A service's registered `provider_crate` is writable only if the build's starting commit contains its package manifest and a direct entry for that package under `[dependencies]` in `crates/azure-double/Cargo.toml` with exactly `path = "../<crate>"`, where `<crate>` is the registered crate directory name. The entry must omit `optional` or set `optional = false`. If the build changes the registered crate and the check cannot read or parse a relevant manifest, it reports `provider-manifest` with the affected path. The register-service step registers and links a new service's provider crate before the build starts, so a new service's build owns its crate without a hand commit. The registry also lists service-specific executable files, documentation (including `docs/services/<short>/images/`), and acceptance suites. These paths do not grant access to another service or to shared code beyond the files named in the workflow.

The published `azure_validated_open` list comes from the scenarios, not from offline acceptance outcomes. It includes cases excluded from offline acceptance when they still lack Azure validation. If the list differs, `prompts` reports which IDs to add or remove.

The `official-integration` and `integrate-before-double` steps are call steps: the runner runs [official integration](official-integration.md#workflow-contract)'s steps in the same run and worktree, then checks the result its last step returns with the call step's check. From contract 39 that check holds the result's `commit` to the integration committed on the target base, with the worktree at it and nothing uncommitted, as official integration's return-result step checks first, and under `both` build-protocol-crates starts from that commit, so the double builds on the integration. The run takes official integration's `package-decisions` and `test-decisions` inputs, so a run started for a service with an official implementation supplies `{"decisions": []}` for each.

A run keeps the workflow it started with. A run whose workflow passes select-scope no build request routes by `official_implementation` alone: a scope with an official implementation goes to official integration and any other scope to the double. The `prompts` check accepts only a scope that route honors, with no outcome or, for an official implementation, `official`, and otherwise names `factory/workflows/service-build.yaml` as the workflow for a new run.

**Budget:** A run started without `--budget` gets 200 units. [The service build's budget](../copilot-dispatch.md#the-service-builds-budget) says what a unit costs and how to change the budget.

**Return:** A coverage report and tested change for the selected scope, or the specific evidence or input still needed. The [service diagram](../README.md#building-a-service) shows the same sequence.

In select-scope, record the client version as published. For example, use `"version": "1.0.0b1"` for a Python client published with that version. In discover-behavior, record each client dependency's version the same way. The [shared release schema](../../../factory/workflows/schemas/common.schema.json) checks both version strings.

## Document a finished run

A service-build run whose pinned workflow predates the write-service-docs step finishes without a service page. Its page is written afterwards by a separate run, [`service-docs.yaml`](../../../factory/workflows/service-docs.yaml), in the same state folder. That run dispatches the production prompt, applies the production check, and replays the page's demonstrations on the image the finished run accepted, so the page meets the same rules as one written in a full run. Its check and replay pass `--contract 14`, so the check's `cargo xtask coverage` and `cargo xtask lint-content` and the replay's acceptance cargo commands run in the pinned build image, never with the host's cargo; the check applies every rule up to contract 14, including the docs output's `setup` field. The accepted image must still be in the local image store, and `acceptance` must be on `PATH` beside `prompts`.

1. Commit the current `factory/workflows/`, `factory/schemas/`, `factory/prompts/`, and `docs/services/services.yaml` to the finished run's working-directory branch, so the runner finds the docs prompt and schema there and the check and `prompts --coverage-matrix` resolve each provider through the registry. Build `prompts` from a commit that contains the write-service-docs check, not from the finished run's older check source, and put it on `PATH`. An older `prompts` checks only the page's schema.
2. Run `runner status --state STATE --run RUN`. For each of select-scope, discover-behavior, write-and-validate-scenarios, build-the-fake, check-and-repair, and run-acceptance, take the `output` of the last `results[]` entry for that step with `passed: true`. The path is relative to `STATE`.

   ![The first lines of runner status for a run that stopped before finishing: the run name, a status of running at build-the-fake, the input versions, the budget, and the first recorded result up to its passed field.](../../images/factory-runner-status-in-progress.png)

   For a run that stopped before finishing, `runner status` prints the status and current step, the latest version of each input, the budget, and then each recorded result, up to the `passed` field in the first one.

   <details>
   <summary>Text of the output</summary>

   ```console
   $ runner status --state state --run app-configuration-3 | sed -e '3,4c\  ...' -e '/"validation": \[/,/^      \],/c\      "validation": [ ... ],' -e '/"passed"/{p;s/.*/      .../;q}'
   {
     "run": "app-configuration-3",
     ...
     "status": "running",
     "current": "build-the-fake",
     "inputs": {
       "references": 1,
       "service": 1,
       "target-base": 2,
       "use-case": 1,
       "versions": 1
     },
     "budget": {
       "authorized": 800,
       "spent": 62,
       "reserved": 0
     },
     "pending": null,
     "blocked": null,
     "results": [
       {
         "step": "select-scope",
         "attempt": 1,
         "inputs": {
           "service": "runs/app-configuration-3/inputs/service/1",
           "use-case": "runs/app-configuration-3/inputs/use-case/1",
           "versions": "runs/app-configuration-3/inputs/versions/1"
         },
         "output": "runs/app-configuration-3/steps/select-scope/1",
         "prompt": "runs/app-configuration-3/dispatch/select-scope/1/prompt.md",
         "prompt_file": "runs/app-configuration-3/dispatch/select-scope/1/prompt/prompt.md",
         "validation": [ ... ],
         "passed": true,
         ...
   ```

   </details>

   ![The first lines of runner status for a finished service-docs run: a status and current step of complete, the input versions, the budget, and the first recorded result up to its passed field.](../../images/factory-runner-status-completed.png)

   For a finished service-docs run, `runner status` prints `complete` as both the status and the current step. Its `authorized` budget is 60 while the `--budget` in its summary is 45, because the summary lists only the commands the record kept, and none of them raised the authorization.

   <details>
   <summary>Text of the output</summary>

   ```console
   $ runner status --state state --run graph-user-roles-2-docs-2 | sed -e '3,4c\  ...' -e '/"validation": \[/,/^      \],/c\      "validation": [ ... ],' -e '/"passed"/{p;s/.*/      .../;q}'
   {
     "run": "graph-user-roles-2-docs-2",
     ...
     "status": "complete",
     "current": "complete",
     "inputs": {
       "build-the-fake": 1,
       "discover-behavior": 1,
       "run-acceptance": 1,
       "select-scope": 2,
       "write-and-validate-scenarios": 1
     },
     "budget": {
       "authorized": 60,
       "spent": 30,
       "reserved": 0
     },
     "pending": null,
     "blocked": null,
     "results": [
       {
         "step": "write-service-docs",
         "attempt": 1,
         "inputs": {
           "build-the-fake": "runs/graph-user-roles-2-docs-2/inputs/build-the-fake/1",
           "discover-behavior": "runs/graph-user-roles-2-docs-2/inputs/discover-behavior/1",
           "run-acceptance": "runs/graph-user-roles-2-docs-2/inputs/run-acceptance/1",
           "select-scope": "runs/graph-user-roles-2-docs-2/inputs/select-scope/1",
           "write-and-validate-scenarios": "runs/graph-user-roles-2-docs-2/inputs/write-and-validate-scenarios/1"
         },
         "output": "runs/graph-user-roles-2-docs-2/steps/write-service-docs/1",
         "prompt": "runs/graph-user-roles-2-docs-2/dispatch/write-service-docs/1/prompt.md",
         "validation": [ ... ],
         "passed": false,
         ...
   ```

   </details>

   Both outputs come from real local runs of `runner` built from `main`, run with a relative `--state`. Each `...` line marks a cut: the `workflow` and `workdir` fields, the `validation` command, and everything after the first result's `passed` field.

3. Start the docs run under a new run name:

   ```text
   runner run --state STATE --run RUN-docs --workflow factory/workflows/service-docs.yaml --budget UNITS --workdir DIR \
     --input select-scope=STATE/OUTPUT --input discover-behavior=STATE/OUTPUT \
     --input write-and-validate-scenarios=STATE/OUTPUT --input build-the-fake=STATE/OUTPUT \
     --input check-and-repair=STATE/OUTPUT --input run-acceptance=STATE/OUTPUT -- PROGRAM [ARG]...
   ```

   A page that fails the check or the replay returns to the step within its attempt limit, as in a full run. The [step prompt](../../../factory/prompts/service-build/write-service-docs.md) says what the agent does when a provider isn't in the service registry.
4. When the docs run completes, commit the page and its images, then record the commit on the finished run with `runner act --state STATE --run RUN --by WHO --action WHAT --reason WHY --commit COMMIT`. The page ships in the same pull request as the emulator change.
