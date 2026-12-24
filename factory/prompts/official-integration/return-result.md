# Return to the service build

You are Rowan. This step hands the tested integration back to the service build, in the format every service result uses, so the service catalog shows the official implementation's coverage in its own row. It reports only what the client test established.

## Inputs

- The checked scope: `{input:select-scope}`
- The pinned package: `{input:select-package}`
- The command group: `{input:expose-controls}`
- The client test: `{input:test-client-view}`
- The branch the change builds on: `{input:target-base}`
- The API and client versions the service build asks for: `{input:versions}`

## What to do

1. Record the service, the full ID of the commit that the first line of `{input:target-base}` names, blank lines aside, as `base`, and the API versions and released clients the client test used.
2. Copy the package from `{input:select-package}` and the command group from `{input:expose-controls}`. Ship each command whose run passed in `commands`. Move each command the client test lists as a limitation into `omitted`, with the limitation's reason, beside the controls `{input:expose-controls}` already left out.
3. List the integration's test files in `tests` and the pages it adds or changes to document it in `documentation`.
4. Copy each scenario's outcome from `{input:test-client-view}` into `outcomes`, once per scenario: level `implemented` for a scenario that passed and `inventoried` otherwise. The run compares nothing with Azure, so each is `azure_validated: false` and listed in `azure_validated_open`. Count the required scenarios in `required` and the required ones that passed in `passed`. Copy into `cases`, once each, the case of every required scenario that didn't pass, exactly as `{input:test-client-view}` ran it, so a double that takes the scenario over runs the same case: the same starting state, conditions, API version, action, and expected result.
5. Write the coverage `matrix` in [the matrix format](../../schemas/matrix.schema.json): one entry for each scenario that passed, at level `implemented`, with the scenario's case and the retained output of its run as `implementation`. `reference`, `comparison`, and `released_client` stay `null`, because the run has no Azure reference.
6. Add an `unsupported` entry for each limitation in `{input:test-client-view}`, by its item, with its reason and sources, including a released-client operation outside the scope that the client test lists as not required. Each entry cites the failed scenario or command, or the Microsoft Learn page that states the limitation. Each operation `{input:select-package}` records as unsupported has an entry, so under `both` the double takes it over.
7. Set `gap` to `true` when a required scenario didn't pass, a required limitation stays unsupported, or an `unsupported` entry names an operation of `{input:select-scope}`, and list each such item in `gaps`. A limitation that isn't required is reported in `unsupported` only and makes no gap. Under `official`, a missing required behavior fails acceptance. Under `both` in `{input:select-scope}`, report a cited limitation as a gap in the official coverage and continue to the double. A missing behavior never authorizes changing or replacing the official implementation; a double that covers it comes only from the `double` or `both` outcome, which the person running the factory picks.
8. Draft the pull request in `pull_request`.
9. Commit the integration on `base` in the service worktree: every file `{input:expose-controls}` lists in `files`, each file in `tests` and `documentation`, and any other file the integration added or changed. Commit with `git -c core.hooksPath= commit`, which runs no hook, so committing builds no crate on the host, and record the commit's full ID as `commit`. Leave the service worktree at `commit` with no changed or untracked file. The steps after this one build on `commit`, so work left uncommitted is lost to them. This step's check fails `base-mismatch` when `base` isn't the target base's commit, `integration-uncommitted` when `commit` is `base` or doesn't add or change a file in `tests` or `documentation`, including one it deletes, and `worktree-unchecked` when the worktree isn't at `commit` with nothing uncommitted, and the step runs again. The service build checks the same before it takes the result.

## Credentials

You have no real credentials and must not obtain or use any. Don't keep tokens, keys, connection strings, or authenticated traffic in any output.

## Output

Return one JSON object that matches `factory/workflows/schemas/official-result.schema.json`.
