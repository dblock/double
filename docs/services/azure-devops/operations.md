# Azure DevOps operation coverage

The [provider](../../../crates/azure-double-devops/src/lib.rs) registers the following routes on `Host::DevOps`. Apart from the [agent routes](#self-hosted-agents-and-jobs), ordinary operations require API version `7.1` in the query string or `Accept` header, and [policy evaluations](#policy) require `7.1-preview.1`. The pull request status and update routes also accept `7.2-preview.2`, the version the Git 7.2 reference gives for [updating a pull request](https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-requests/update?view=azure-devops-rest-7.2) and for [listing](https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-request-statuses/list?view=azure-devops-rest-7.2), [creating](https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-request-statuses/create?view=azure-devops-rest-7.2) and [updating](https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-request-statuses/update?view=azure-devops-rest-7.2) its statuses. The six discovery `OPTIONS` routes also accept an omitted version, as sent by the released client. An explicit unsupported version returns `501`. Discovery advertises a maximum and released version of `7.1`, allowing the unmodified client to negotiate down from its generated `7.2-preview` requests. The policy location advertises a released version of `0.0`, so the client negotiates the preview version.

The suites use `azure-devops-node-api` 17.0.2. A separate extension suite, which requires the Request Review VSIX, checks some routes, and for some of them it is the only released-client check. Their evidence in [operations.yaml](operations.yaml) names it. The default project and Git suites do not run those checks. Apart from the agent routes and static assets, the routes accept the fictional marker or a [Microsoft Entra access token](projects.md#authenticate-with-a-microsoft-entra-token) for Azure DevOps from this instance's authority, which the [Entra suite](../../../tests/clients/azure-devops/entra.test.js) checks with the released client. A local client check is not a comparison with the live service; see [evidence and boundaries](evidence.md).

Literal path segments match in any ASCII case; see [routes](../../providers.md#routes).

## Status labels

Each row's details in [operations.yaml](operations.yaml) say more about its status.

<!-- table:statuses:start -->
| Status | Meaning |
| --- | --- |
| client-tested | A suite drives the route through the released `azure-devops-node-api` 17.0.2. |
| synthetic | Tests send synthetic requests rather than a released client's. |
| stock-git | Tests drive the route with stock Git. |
<!-- table:statuses:end -->

## Discovery and projects

Each path starts with `/{organization}`, the path of the organization URL.

<!-- table:discovery:start -->
| Route | Summary | Status | Details |
| --- | --- | --- | --- |
| `OPTIONS /{organization}/_apis/Location` | Advertises resource-area discovery. | client-tested | [Details](operations.yaml#L27) |
| `GET /{organization}/_apis/resourceAreas` | Lists the Core, Git, Policy, Pipelines and Build resource areas. | client-tested | [Details](operations.yaml#L33) |
| `OPTIONS /{organization}/_apis/core` | Advertises the projects route. | client-tested | [Details](operations.yaml#L39) |
| `OPTIONS /{organization}/_apis/git` | Advertises the Git routes the released client uses. | client-tested | [Details](operations.yaml#L45) |
| `OPTIONS /{organization}/_apis/policy` | Advertises the policy routes. | client-tested | [Details](operations.yaml#L51) |
| `OPTIONS /{organization}/_apis/pipelines` | Advertises the pipelines and runs routes. | client-tested | [Details](operations.yaml#L57) |
| `OPTIONS /{organization}/_apis/build` | Advertises the build tags route. | client-tested | [Details](operations.yaml#L63) |
| `POST /{organization}/_apis/projects` | Creates a project and returns a queued operation. | client-tested | [Details](operations.yaml#L69) |
| `GET /{organization}/_apis/operations/{operationId}` | Returns a completed project operation. | client-tested | [Details](operations.yaml#L75) |
| `GET /{organization}/_apis/projects` | Lists the organization's projects. | client-tested | [Details](operations.yaml#L81) |
| `GET /{organization}/_apis/projects/{projectId}` | Reads a project by ID or name. | client-tested | [Details](operations.yaml#L87) |
<!-- table:discovery:end -->

## Self-hosted agents and jobs

Each path starts with `/{organization}`, the path of the organization URL. The routes follow the [released agent source](https://github.com/microsoft/azure-pipelines-agent/tree/v5.282.0) and don't check `api-version`. A caller sends the fictional personal access token `azure-double-local` as a Basic password, or a token the organization issued, and gets `401` otherwise. Never send a real token. Issued tokens last one hour on the [service clock](../../management.md#service-time). Only the listener's token reaches sessions, messages and job requests, and only for its own agent. A job's token reads tasks and the pool routes, and only a job's token reaches the plan routes, and only for its own plan. Another agent's session or message returns `404`, and other refused combinations return `403`. A delivered job stays with its agent: `lockedUntil` reports the end of the lock, and nothing releases the job when that time passes. `devops task install` accepts a zip of up to 8 MiB compressed whose `task.json` is at most 1 MiB expanded, and refuses a task version that is already installed with `409`. The management commands `devops task install`, `devops job queue` and `devops job show` are in the [management reference](../../management-reference.md). The released agent tests are opt-in and don't compare with the live service; see [the agent walkthrough](agents.md). Connection data reports the deployment type `hosted`, which the [agent reads](https://github.com/microsoft/azure-pipelines-agent/blob/v5.282.0/src/Microsoft.VisualStudio.Services.Agent/Util/ServerUtil.cs) as Azure DevOps Services. Azure Double chooses these without a published source: the 300 seconds an assertion may start ahead of the service clock, `7.2` as the highest location version, `TaskAgentExistsException` with `409`, `400` for a `poolName` or `agentName` that isn't UTF-8, `403` for an issued token or another agent's job request, the 300-second job lock, `404` for another agent's session or message and for a task request without `Accept: application/zip`, the names of the error types, the 8 MiB package and 1 MiB `task.json` limits, `409` for an installed task version, `404` for an unknown plan, timeline or log, `409` for a report after completion, `400` for a report without the fields it needs, `501` for another plan event, how records merge by ignoring `null` fields, `logs/{id}` as the `path` an append returns, and `500` `RandomSourceUnavailable`.

### Registration

The source is [agent registration](../../../crates/azure-double-devops/src/agent/registration.rs).

<!-- table:agent-registration:start -->
| Route | Summary | Status | Details |
| --- | --- | --- | --- |
| `GET /{organization}/_apis/connectionData` | Returns service identities and the location service. | synthetic | [Details](operations.yaml#L96) |
| `OPTIONS /{organization}/_apis/` | Advertises the agent and worker routes. | synthetic | [Details](operations.yaml#L102) |
| `GET /{organization}/_apis/distributedtask/pools` | Returns the `Default` pool. | synthetic | [Details](operations.yaml#L108) |
| `GET /{organization}/_apis/distributedtask/pools/{poolId}/agents` | Lists registered agents. | synthetic | [Details](operations.yaml#L114) |
| `POST /{organization}/_apis/distributedtask/pools/{poolId}/agents` | Registers an agent and its public key. | synthetic | [Details](operations.yaml#L120) |
| `POST /{organization}/_apis/oauth2/token` | Issues an agent token for a signed JWT assertion. | synthetic | [Details](operations.yaml#L126) |
<!-- table:agent-registration:end -->

### Sessions, job messages and tasks

The source is [jobs](../../../crates/azure-double-devops/src/agent/jobs.rs).

<!-- table:agent-sessions:start -->
Paths are relative to `/{organization}/_apis/distributedtask`.

| Route | Summary | Status | Details |
| --- | --- | --- | --- |
| `POST /pools/{poolId}/sessions` | Opens an agent session. | synthetic | [Details](operations.yaml#L136) |
| `DELETE /pools/{poolId}/sessions/{sessionId}` | Closes the agent's session. | synthetic | [Details](operations.yaml#L142) |
| `GET /pools/{poolId}/messages` | Delivers the next job to the agent. | synthetic | [Details](operations.yaml#L148) |
| `DELETE /pools/{poolId}/messages/{messageId}` | Acknowledges a job message. | synthetic | [Details](operations.yaml#L154) |
| `PATCH /pools/{poolId}/jobrequests/{requestId}` | Renews the lock on a job request. | synthetic | [Details](operations.yaml#L160) |
| `GET /tasks/{taskId}` | Downloads a task, with the version in the query. | synthetic | [Details](operations.yaml#L166) |
| `GET /tasks/{taskId}/{versionString}` | Downloads an installed task version. | synthetic | [Details](operations.yaml#L172) |
<!-- table:agent-sessions:end -->

### Job reports

The source is [reports](../../../crates/azure-double-devops/src/agent/reports.rs). A wrong plan returns `404`. After the job completes, each of these routes returns `409`.

<!-- table:job-reports:start -->
Paths are relative to `/{organization}/{scopeIdentifier}/_apis/distributedtask/hubs/{hubName}/plans/{planId}`.

| Route | Summary | Status | Details |
| --- | --- | --- | --- |
| `PATCH /timelines/{timelineId}/records` | Merges timeline records into the job. | synthetic | [Details](operations.yaml#L182) |
| `POST /timelines/{timelineId}/records/{recordId}/feed` | Stores live console lines. | synthetic | [Details](operations.yaml#L188) |
| `POST /logs` | Creates a job log. | synthetic | [Details](operations.yaml#L194) |
| `POST /logs/{logId}` | Appends to a job log. | synthetic | [Details](operations.yaml#L200) |
| `POST /events` | Stores the job's result. | synthetic | [Details](operations.yaml#L206) |
<!-- table:job-reports:end -->

## Git and review

The [Git task](git.md) describes project addressing and the SDK sequence. For the separate Git transport, see [Clone and fetch over HTTPS](git.md#clone-and-fetch-over-https) and [Push over HTTPS](git.md#push-over-https), and the [Git transport](#git-transport) rows.

The [Git suite](../../../tests/clients/azure-devops/git.test.js) checks exact project names for repository creation and listing, push creation, branch ref updates, and writing one reviewer vote. It also checks that repository and reviewer reads by name return no result for the other fictional organization's fixture. Successful reads of one repository, one reviewer, and a commit use project IDs. Other rows have ID-only coverage where a project is supplied; their name variants are unverified. These checks do not compare with the live service.

<!-- table:repositories:start -->
Paths are relative to `/{organization}/{projectId}/_apis/git`.

| Route | Summary | Status | Details |
| --- | --- | --- | --- |
| `POST /repositories` | Creates an empty repository. | client-tested | [Details](operations.yaml#L216) |
| `GET /repositories` | Lists the project's repositories. | client-tested | [Details](operations.yaml#L222) |
| `GET /repositories/{repositoryId}` | Reads a repository by ID or name. | client-tested | [Details](operations.yaml#L228) |
| `POST /repositories/{repositoryId}/pushes` | Pushes commits to one branch atomically. | client-tested | [Details](operations.yaml#L234) |
| `GET /repositories/{repositoryId}/pushes/{pushId}` | Reads a push. | client-tested | [Details](operations.yaml#L240) |
| `GET /repositories/{repositoryId}/pushes` | Lists pushes newest first. | client-tested | [Details](operations.yaml#L246) |
| `GET /repositories/{repositoryId}/commits/{commitId}` | Reads a commit. | client-tested | [Details](operations.yaml#L252) |
| `GET /repositories/{repositoryId}/refs` | Lists branch heads. | client-tested | [Details](operations.yaml#L258) |
| `POST /repositories/{repositoryId}/refs` | Creates, moves or deletes a branch. | client-tested | [Details](operations.yaml#L264) |
| `GET /repositories/{repositoryId}/items` | Reads a text file at a version. | client-tested | [Details](operations.yaml#L270) |
| `POST /repositories/{repositoryId}/pullRequests` | Creates a pull request. | client-tested | [Details](operations.yaml#L276) |
| `GET /repositories/{repositoryId}/pullRequests` | Lists the repository's pull requests. | client-tested | [Details](operations.yaml#L282) |
| `GET /pullRequests` | Lists the project's pull requests across repositories. | client-tested | [Details](operations.yaml#L288) |
| `GET /pullRequests/{pullRequestId}` | Reads a pull request by ID without its repository. | client-tested | [Details](operations.yaml#L294) |
<!-- table:repositories:end -->

<!-- table:pull-requests:start -->
Paths are relative to `/{organization}/{projectId}/_apis/git/repositories/{repositoryId}/pullRequests`.

| Route | Summary | Status | Details |
| --- | --- | --- | --- |
| `GET /{pullRequestId}/statuses` | Lists pull request statuses. | client-tested | [Details](operations.yaml#L304) |
| `POST /{pullRequestId}/statuses` | Posts a pull request status. | client-tested | [Details](operations.yaml#L310) |
| `PATCH /{pullRequestId}/statuses` | Removes pull request statuses. | client-tested | [Details](operations.yaml#L316) |
| `GET /{pullRequestId}/labels` | Lists pull request labels. | client-tested | [Details](operations.yaml#L322) |
| `POST /{pullRequestId}/labels` | Adds a label. | client-tested | [Details](operations.yaml#L328) |
| `DELETE /{pullRequestId}/labels/{labelIdOrName}` | Removes a label. | client-tested | [Details](operations.yaml#L334) |
| `PATCH /{pullRequestId}` | Abandons, reactivates, completes or sets auto-complete. | client-tested | [Details](operations.yaml#L340) |
| `GET /{pullRequestId}/iterations` | Lists pull request iterations. | client-tested | [Details](operations.yaml#L346) |
| `GET /{pullRequestId}/iterations/{iterationId}` | Reads one iteration. | client-tested | [Details](operations.yaml#L352) |
| `GET /{pullRequestId}/reviewers` | Lists reviewers. | client-tested | [Details](operations.yaml#L358) |
| `POST /{pullRequestId}/reviewers` | Assigns a batch of reviewers. | client-tested | [Details](operations.yaml#L364) |
| `GET /{pullRequestId}/reviewers/{reviewerId}` | Reads one reviewer. | client-tested | [Details](operations.yaml#L370) |
| `PUT /{pullRequestId}/reviewers/{reviewerId}` | Assigns a reviewer or sets a vote. | client-tested | [Details](operations.yaml#L376) |
| `DELETE /{pullRequestId}/reviewers/{reviewerId}` | Removes a reviewer. | client-tested | [Details](operations.yaml#L382) |
| `GET /{pullRequestId}` | Reads a pull request and its reviewers. | client-tested | [Details](operations.yaml#L388) |
| `GET /{pullRequestId}/threads` | Lists comment threads. | client-tested | [Details](operations.yaml#L394) |
| `PATCH /{pullRequestId}/reviewers` | Resets reviewer votes. | client-tested | [Details](operations.yaml#L400) |
| `POST /{pullRequestId}/threads` | Creates a thread with one comment. | client-tested | [Details](operations.yaml#L406) |
| `GET /{pullRequestId}/threads/{threadId}` | Reads one thread. | client-tested | [Details](operations.yaml#L412) |
| `PATCH /{pullRequestId}/threads/{threadId}` | Changes a thread's status. | client-tested | [Details](operations.yaml#L418) |
| `POST /{pullRequestId}/threads/{threadId}/comments` | Adds a comment to a thread. | client-tested | [Details](operations.yaml#L424) |
| `PATCH /{pullRequestId}/threads/{threadId}/comments/{commentId}` | Edits a comment's content. | client-tested | [Details](operations.yaml#L430) |
| `PATCH /{pullRequestId}/reviewers/{reviewerId}` | Flags or unflags a reviewer. | client-tested | [Details](operations.yaml#L436) |
<!-- table:pull-requests:end -->

The by-ID route [takes no repository](https://github.com/MicrosoftDocs/vsts-rest-api-specs/blob/bbb87f6967ffbf35b1621aa7360c85c30b8ec728/specification/git/7.1/git.json#L757-L765), so a fixture that reuses an ID held by another repository of its organization is refused. Pull requests created through the API are numbered within their repository, so they can share an ID with each other or with an imported one.

Writes to inactive PRs return `409`, except an update that reactivates an abandoned PR and label writes, which [Pull Request Labels - Create](https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-request-labels/create?view=azure-devops-rest-7.1) and [Pull Request Labels - Delete](https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-request-labels/delete?view=azure-devops-rest-7.1) don't restrict by status. The service's response to a label write on a completed or abandoned PR is unresolved. A missing PR or reviewer returns `404` from this local subset, which the released client returns as `null`. No source this provider cites gives the service's response for an unknown PR ID. Other write shapes return `501`. Each successful request commits its state with a version check, including concurrent per-reviewer flag changes. Thread IDs increase within the PR. Comment IDs start at 1 in each thread, so a thread ID and a comment ID together select a comment. The published [Threads - List sample](https://github.com/MicrosoftDocs/vsts-rest-api-specs/blob/bbb87f6967ffbf35b1621aa7360c85c30b8ec728/specification/git/7.1/httpExamples/pullRequestThreads/GET__git_repositories__repositoryId__pullRequests__pullRequestId__threads.json) returns eight threads of one pull request, and each thread has a comment `1`. The published [`Comment` schema](https://github.com/MicrosoftDocs/vsts-rest-api-specs/blob/bbb87f6967ffbf35b1621aa7360c85c30b8ec728/specification/git/7.1/git.json#L10578-L10582) says comment IDs are unique to a pull request, which the sample contradicts. This provider follows the sample, and live-service comparison is unresolved. Comment content holds 1 to 16384 characters, counted as Unicode scalar values; no source this provider cites publishes a length limit, so 16384 is a local subset limit, and other lengths return `501`. The imported actor is the comment author, and dates come from the shared [service clock](../../management.md#service-time), including a stopped clock. The extension's three HTTP stages are separate writes: a later failure does not roll back an earlier reset or comment.

Microsoft describes [mention notifications](https://learn.microsoft.com/en-us/azure/devops/organizations/notifications/at-mentions?view=azure-devops). A local `@<identity-id>` mention in a new thread or a new comment records one notification per distinct imported actor or reviewer in that comment, atomically with the comment. Unknown or malformed mention identities fail without saving either effect. Each record contains `recipient` (`id` and `displayName`), `threadId`, `commentId`, and `createdDate` from the service clock. The **Azure DevOps** page shows them under **Local notifications**; **Refresh notifications** reads the latest state. The same records appear as `notifications` in `GET /api/devops/context/{organization}/{projectId}/{repositoryId}/{pullRequestId}`. No email leaves the process. Subscriptions, notification preferences, and delivery are outside this local subset.

## Git transport

These routes are on the HTTPS listener. [Clone and fetch over HTTPS](git.md#clone-and-fetch-over-https) and [Push over HTTPS](git.md#push-over-https) describe the client settings.

<!-- table:git-transport:start -->
Paths are relative to `/{organization}/{projectName}/_git/{repositoryName}`.

| Route | Summary | Status | Details |
| --- | --- | --- | --- |
| `GET /info/refs?service=git-upload-pack` | Advertises Git protocol version 2 for clone and fetch. | stock-git | [Details](operations.yaml#L446) |
| `POST /git-upload-pack` | Serves clone and fetch. | stock-git | [Details](operations.yaml#L452) |
| `GET /info/refs?service=git-receive-pack` | Advertises branches for a push. | stock-git | [Details](operations.yaml#L458) |
| `POST /git-receive-pack` | Stores a Git push. | stock-git | [Details](operations.yaml#L464) |
<!-- table:git-transport:end -->

## Policy

The [policy provider](../../../crates/azure-double-devops/src/policies.rs) stores branch policy configurations per project for two policy types: **Minimum number of reviewers** (`fa4e907d-c16b-4a4c-9dfa-4906e5d171dd`) and **Status** (`cbdc66da-9728-4af8-aada-9a5a32e4a226`). The [published configuration samples](https://github.com/MicrosoftDocs/vsts-rest-api-specs/tree/bbb87f6967ffbf35b1621aa7360c85c30b8ec728/specification/policy/7.1/httpExamples/configurations) give the minimum-reviewer type ID, its `minimumApproverCount` and `creatorVoteCounts` settings, and the `scope` entries of `repositoryId`, `refName` and `matchKind`. Microsoft's [Azure DevOps Terraform provider](https://github.com/microsoft/terraform-provider-azuredevops/blob/88270f52ecab22b725692d62d17c9b40a2741edc/azuredevops/internal/service/policy/branch/common.go#L28-L38) lists both type IDs. The display names come from the [Policy Types - List output that a third-party PowerShell module documents](https://github.com/msc365/az-devops-psmodule/blob/e09f5a64ae15ef936cd1ccac983aa38ab9d1b42e/docs/Get-AdoPolicyType.md), and older samples name the minimum-reviewer type "Minimum approval count", so both names are unresolved. Pull requests created through the API are evaluated against these configurations, and [auto-complete](#git-and-review) waits on their blocking and optional evaluations. The Status settings `statusName`, `statusGenre`, `defaultDisplayName`, `policyApplicability`, `authorId`, `filenamePatterns` and `invalidateOnSourceUpdate` follow the [Azure DevOps Terraform provider](https://github.com/microsoft/terraform-provider-azuredevops/blob/88270f52ecab22b725692d62d17c9b40a2741edc/azuredevops/internal/service/policy/branch/resource_branchpolicy_status_check.go). Other policy types, prefix and default-branch scopes, scope entries without `refName`, file-name filters, status authors, and the minimum-reviewer settings that reset or require votes after a new source push return `501`. An imported pull request's evaluation records are the ones its fixture seeds; the configurations don't evaluate it.

A configuration needs boolean `isEnabled` and `isBlocking`, a `type.id`, and `settings` with a nonempty `scope` array whose `refName` is a full branch name such as `refs/heads/main`. `matchKind` is matched in any ASCII case and returned as `Exact`, as the samples return it. `repositoryId` is a repository ID, or `null` for every repository in the project. A minimum-reviewer configuration needs a positive `minimumApproverCount`; `creatorVoteCounts` and `allowDownvotes` are optional booleans. A Status configuration needs a nonempty `statusName`; `statusGenre` and `defaultDisplayName` are optional text, `policyApplicability` is `null`, `0` or `1`, and `invalidateOnSourceUpdate` is an optional boolean. Other malformed input returns `400`. A stored configuration has `id`, `revision`, `url`, `type` with `id` and `displayName`, `isEnabled`, `isBlocking`, `isDeleted`, `settings`, `createdBy` (the local author) and `createdDate` from the service clock. IDs count up from 1 per project and aren't reused after a delete. A deleted configuration returns `404` `PolicyConfigurationNotFound`. The reference doesn't describe ID reuse, reads of deleted configurations, or an update that changes the type, so not reusing IDs, the `404`, and the `400` for a changed type are local choices and unresolved.

A pull request created through the API has one evaluation for each enabled configuration whose scope names its repository, or every repository, and its target branch, computed from the pull request's current reviewers and statuses whenever the evaluations are read or a completion checks them, so a configuration, a vote or a status changes it at once, where the service re-evaluates in the background. Its `evaluationId` is a GUID derived from the pull request and the configuration ID, so it stays the same across reads; the [Evaluations - List](https://learn.microsoft.com/en-us/rest/api/azure/devops/policy/evaluations/list?view=azure-devops-rest-7.1) reference doesn't say how the service assigns it. A minimum-reviewer evaluation is `rejected` while a reviewer votes to wait or reject (a negative vote) unless `allowDownvotes` is set, `approved` once `minimumApproverCount` reviewers approve with or without suggestions (a vote of 5 or 10), counting the pull request's creator only when `creatorVoteCounts` is set, and `queued` otherwise, following the [branch policies guide](https://learn.microsoft.com/en-us/azure/devops/repos/git/branch-policies?view=azure-devops). A Status evaluation follows the latest posted status whose `context.name` is `statusName` and whose `context.genre` is `statusGenre`: `succeeded` is `approved` and `notApplicable` is `notApplicable`, as the [pull request status guide](https://learn.microsoft.com/en-us/azure/devops/repos/git/pull-request-status?view=azure-devops) describes; `failed` and `error` are `rejected`; no matching status is `notApplicable` when `policyApplicability` is `1` (apply only when a status is posted) and otherwise `queued`, as is `pending` or `notSet`. The guides don't say which status makes a conditional Status policy apply, or whether a negative vote from the creator rejects when `creatorVoteCounts` is off, which the double does; counting only a matching status, rejecting on the creator's negative vote, reporting an unmet minimum-reviewer or Status policy as `queued` rather than `running`, and a failed or errored status as `rejected` are local choices and unresolved. A Status configuration with `invalidateOnSourceUpdate` set counts only the statuses of the pull request's latest iteration, so a REST or Git push to the source branch, or a completion that rebases it, records a new iteration and returns the evaluation to `queued` until a status is posted for that iteration; a conditional policy that had a matching status returns to `queued` rather than `notApplicable`, since the pull request status guide says a conditional policy applies once the first status is posted. The [Status policy guide](https://learn.microsoft.com/en-us/azure/devops/repos/git/pr-status-policy?view=azure-devops) says this setting resets the status when the source branch changes, and the [pull request status guide](https://learn.microsoft.com/en-us/azure/devops/repos/git/pull-request-status?view=azure-devops) says that with a reset policy the pull request can't merge until the latest iteration has a `succeeded` status, and that a status posted to an iteration applies only to that iteration's code. A status with an `iterationId` counts when it names the latest iteration. The guides don't say whether a status posted without an `iterationId` survives a reset; the double counts one only when it was posted after the latest iteration was recorded, which is a local choice and unresolved.

<!-- table:policy:start -->
Paths are relative to `/{organization}/{projectId}/_apis/policy`.

| Route | Summary | Status | Details |
| --- | --- | --- | --- |
| `POST /configurations` | Creates a policy configuration. | client-tested | [Details](operations.yaml#L474) |
| `GET /configurations` | Lists policy configurations. | client-tested | [Details](operations.yaml#L480) |
| `GET /configurations/{configurationId}` | Reads a policy configuration. | client-tested | [Details](operations.yaml#L486) |
| `PUT /configurations/{configurationId}` | Replaces a policy configuration. | client-tested | [Details](operations.yaml#L492) |
| `DELETE /configurations/{configurationId}` | Deletes a policy configuration. | client-tested | [Details](operations.yaml#L498) |
| `GET /evaluations` | Lists a pull request's policy evaluations. | client-tested | [Details](operations.yaml#L504) |
<!-- table:policy:end -->

## Pipelines and Build Tags

The source is [the pipelines module](../../../crates/azure-double-devops/src/pipelines.rs), and [the pipelines walkthrough](pipelines.md) shows the workflow. A pipeline exists only after `devops pipeline create` registers it, and a run completes only when `devops pipeline run complete` sets its result; both are in the [management reference](../../management-reference.md). No YAML runs and no agent job is queued. A pipeline, run or build in another project, or an ID that isn't a number, returns `404`. Azure Double chooses these without a published source: pipeline and run IDs that count up from `1` in each organization, a run's ID as its build ID, the run `name` `yyyyMMdd.N` counted per pipeline per day on the service clock, a `_links.web` URL that isn't served, `folder` `\` and `revision` `1` on every pipeline, the order of each list, tags kept once each in ordinal order, `409` for a duplicate pipeline name or a second completion, and the `typeKey` values `PipelineNotFoundException`, `PipelineRunNotFoundException` and `BuildNotFoundException`.

<!-- table:pipelines:start -->
Paths are relative to `/{organization}/{projectId}/_apis`.

| Route | Summary | Status | Details |
| --- | --- | --- | --- |
| `GET /pipelines` | Lists registered pipelines. | client-tested | [Details](operations.yaml#L514) |
| `GET /pipelines/{pipelineId}` | Reads a pipeline. | client-tested | [Details](operations.yaml#L520) |
| `POST /pipelines/{pipelineId}/runs` | Queues a run. | client-tested | [Details](operations.yaml#L526) |
| `GET /pipelines/{pipelineId}/runs` | Lists a pipeline's runs. | client-tested | [Details](operations.yaml#L532) |
| `GET /pipelines/{pipelineId}/runs/{runId}` | Reads a run. | client-tested | [Details](operations.yaml#L538) |
| `PUT /build/builds/{buildId}/tags/{tag}` | Adds a build tag. | client-tested | [Details](operations.yaml#L544) |
| `GET /build/builds/{buildId}/tags` | Lists a build's tags. | client-tested | [Details](operations.yaml#L550) |
<!-- table:pipelines:end -->

## Local Extension Hosting

These are Azure Double routes, not Azure DevOps REST APIs. They do not use `api-version` or a bearer marker. See [supported local packages](extensions.md#supported-local-packages) for the manifest and host subset and the [extension behavior matrix](evidence.md#extension-behavior-matrix) for the scope of the tests.

The portal listener serves these management routes:

<!-- table:extension-management:start -->
Paths are relative to `/api/management/devops/extensions`.

| Portal route | Summary | Details |
| --- | --- | --- |
| `POST /{organization}` | Installs a trusted VSIX. | [Details](operations.yaml#L560) |
| `GET /{organization}` | Lists installed extensions. | [Details](operations.yaml#L563) |
| `PUT /{organization}/{publisherId}/{extensionId}/projects/{projectId}/features/{featureId}` | Turns a declared feature on or off. | [Details](operations.yaml#L566) |
<!-- table:extension-management:end -->

The portal listener also serves the context an extension view reads:

<!-- table:extension-context:start -->
Paths are relative to `/api/devops/context`.

| Portal route | Summary | Details |
| --- | --- | --- |
| `GET /{organization}/{projectId}/{repositoryId}/{pullRequestId}` | Reads the context an extension view gets. | [Details](operations.yaml#L573) |
<!-- table:extension-context:end -->

The DevOps listener serves extension assets:

<!-- table:extension-assets:start -->
Paths are relative to `/{organization}/_extensions/{publisher}/{extension}/{version}`.

| DevOps route | Summary | Details |
| --- | --- | --- |
| `GET /{asset}` | Serves an extension asset. | [Details](operations.yaml#L580) |
| `GET /{folder}/{asset}` | Serves an extension asset. | [Details](operations.yaml#L583) |
| `GET /{folder}/{subfolder}/{asset}` | Serves an extension asset. | [Details](operations.yaml#L586) |
<!-- table:extension-assets:end -->
