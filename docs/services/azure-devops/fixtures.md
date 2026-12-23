# Import or export a local pull request

The `azure-double devops scenario import` management command creates one repository and PR fixture in an existing project. It is an Azure Double fixture loader, not an implementation of repository creation, branch pushes, commits or PR creation in Azure DevOps. Its [sample document](../../../tests/clients/azure-devops/review-scenario.json) contains fictional identities, a repository, and PR 42 with three different reviewer votes.

Create the project with the Core client first, then run this command from the repository root with `PROJECT_ID` set to the returned project ID and `PORTAL_URL` to this instance's Portal URL:

```bash
azure-double devops scenario import --organization fabrikam --project-id "$PROJECT_ID" --scenario tests/clients/azure-devops/review-scenario.json --portal "$PORTAL_URL"
```

The same operation appears as a form on **Management** and as `POST /api/management/devops/scenarios/{organization}/{projectId}` with `{"scenario": <document>}`. The response includes the project, repository and PR IDs and an ETag. Import only creates fixtures, so it keeps no versions and takes no `If-Match` (no `--if-match`). It accepts an identical document again without changing the fixture or its version. A different document at the same repository and PR IDs returns `409 FixtureAlreadyExists` and never replaces votes, comments, or notifications already stored. Use another repository or PR ID for a different scenario.

Read the current fixture with `azure-double devops scenario show --organization fabrikam --project-id <project-id> --repository-id <repository-id> --pull-request-id 42 --portal <portal-url> --output json`, or `GET /api/management/devops/scenarios/{organization}/{projectId}/{repositoryId}/{pullRequestId}`. Save the response's `scenario` field as a document for `import`. Reviewer names, votes, and flags round-trip. Threads and notification history are separate runtime effects, not fixture fields, and are not exported or overwritten.

The document has `actor`, `repository`, and `pullRequest`. The actor has `id`, `displayName`, and optional `uniqueName`; the repository has `id` and `name`. The PR has `pullRequestId`, `title`, `status`, `sourceRefName`, `targetRefName`, and `reviewers`. Status is `active`, `completed`, or `abandoned`; branch references start with `refs/heads/`. Each reviewer has `id`, `displayName`, and `vote`, with optional string `uniqueName` and optional boolean `isFlagged`, `isContainer`, and `isRequired`; reads return `isRequired` only when it is `true`. Votes are `-10`, `-5`, `0`, `5`, or `10`, and reviewer IDs are distinct. Organization and identity/repository IDs use letters, digits, hyphens or underscores; the PR number is positive. The PR may also have these optional fields. Reads return each one only when the fixture seeds it, and `isDraft` only when it is `true`:

- `isDraft`, a boolean that defaults to `false`.
- `labels`, each with a nonempty `name` and an optional boolean `active` that defaults to `true`.
- `lastMergeSourceCommit` and `lastMergeTargetCommit`, each with a 40-digit hexadecimal `commitId`.
- `autoCompleteSetBy`, an identity with `id`, `displayName`, and optional `uniqueName`.
- `completionOptions`, with optional `mergeStrategy` (`noFastForward`, `squash`, `rebase`, or `rebaseMerge`), `deleteSourceBranch`, `transitionWorkItems`, and `mergeCommitMessage`.

The document may also seed [pull request evidence](#seed-pull-request-evidence). Unknown fields fail the import. Unknown management operations return `404 UnknownOperation` without importing a fixture.

## Seed Pull Request Evidence

The document may also carry `iterations`, `statuses`, and `policyEvaluations` for its pull request. Each one is optional and defaults to empty. The [evidence suite](../../../tests/clients/azure-devops/evidence.test.js) seeds them and reads them through the released Node client.

- Each iteration has a distinct positive `id` and a `sourceRefCommit` with a 40-digit hexadecimal `commitId`.
- Each status has a `state` of `notSet`, `pending`, `succeeded`, `failed`, `error`, or `notApplicable`, and a `context` with a nonempty `name` and an optional `genre`. It may also have the `iterationId` of a seeded iteration, a `description`, a `targetUrl` that starts with `http://` or `https://`, a `createdBy` identity with an `id` of letters, digits, hyphens, or underscores, a nonempty `displayName`, and an optional `uniqueName`, and a `creationDate` and `updatedDate` in RFC 3339. The statuses read returns them numbered from `1` in fixture order, followed by the statuses a client posts.
- Each policy evaluation has a distinct `evaluationId` of letters, digits, hyphens, or underscores and a `status` of `queued`, `running`, `approved`, `rejected`, `notApplicable`, or `broken`. Its `artifactId` is `vstfs:///CodeReview/CodeReviewId/{projectId}/{pullRequestId}`, built from the project and pull request the fixture imports into. An evaluation may also have a `context` object, returned as seeded, and the `configuration` of the policy it checks: a positive `id`, `isEnabled`, `isBlocking`, a `type` with an `id` of letters, digits, hyphens, or underscores and a nonempty `displayName`, and optional `revision` (default `1`), `isDeleted` (default `false`), and `settings` object (default empty).

```json
{
  "iterations": [
    { "id": 1, "sourceRefCommit": { "commitId": "1111111111111111111111111111111111111111" } },
    { "id": 2, "sourceRefCommit": { "commitId": "2222222222222222222222222222222222222222" } }
  ],
  "statuses": [
    { "iterationId": 1, "state": "succeeded", "context": { "name": "build", "genre": "ci" } },
    { "iterationId": 2, "state": "pending", "context": { "name": "build", "genre": "ci" } }
  ],
  "policyEvaluations": [
    { "evaluationId": "30000000-0000-4000-8000-000000000001", "status": "approved" }
  ]
}
```

A client tells the current check from a stale one by taking the highest iteration ID and keeping the statuses with that `iterationId`. `scenario show` exports the seeded and posted statuses with the other evidence and fields, without status IDs, so the document imports again with the statuses renumbered from `1`.

An evaluation seeded without a `configuration` returns none. A pull request created through the API takes posted statuses, its policy evaluations come from the project's [policy configurations](operations.md#policy), and its [iterations](operations.md#git-and-review) come from its branches. An imported pull request has no Git repository, so completing it returns `501`; see [operations](operations.md).

A pull request ID names one pull request in its organization, so a fixture that reuses an ID held by another repository of the organization is refused. An imported repository answers the pull request list without a Git repository created through the API.

For reviewer and thread behavior, see [Git and review coverage](operations.md#git-and-review).
