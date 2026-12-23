# Create repositories and pull requests

Configure `WebApi` with the [local organization URL and fictional marker](projects.md). For the `dev.azure.com/{organization}/{project}` address format, replace the service origin with the local listener and pass the project separately to Git methods. The client discovers Git and negotiates API version `7.1` through `OPTIONS /{organization}/_apis/git`.

For example, with `http://127.0.0.1:<port>/fabrikam/` as the organization URL, `git.getRepositories("Review Sandbox")` reads `/fabrikam/Review%20Sandbox/_apis/git/repositories` on that listener.

Pass either the exact project name or its Core ID. Both forms use the same repository and review state and return links with the project ID. For example, you can record a reviewer vote by project name and read it by ID. A project with the same name in another organization has separate state. The tests don't cover a project name that matches another project's ID.

Repository names are unique within a project, compared without ASCII case. Creation accepts `name` and an optional matching `project: {id}`; other fields fail explicitly. A push accepts one `refUpdates` entry with `name` and `oldObjectId`, and 1 to 16 `commits`. Each commit has a nonempty `comment` up to 4096 bytes and 1 to 256 file `changes`. The supported change types are add, edit and delete. Add/edit supply `newContent` with raw text or base64-encoded UTF-8 text. Files are limited to 1 MiB each; a snapshot holds at most 1024 files and 16 MiB. Paths are absolute repository paths without traversal segments or `.git` directories.

Commits contain immutable file snapshots, a canonical Git tree ID, and a canonical SHA-1 Git commit ID. Nested trees use Git's directory ordering and file modes. Hashing reuses `ring`, already used for TLS, rather than a custom hash implementation; SDK query strings use `percent-encoding` for UTF-8 paths. All commit authors and pushers use the fictional `Local Author <author@example.test>` identity, and timestamps come from the shared service clock. Repeated commit IDs preserve their original stored metadata even when a later push has a different fractional-second timestamp; each push retains its own date. Item links include API version `7.1` and the resolved commit, so following a link after its branch moves still reads that revision. The objects stay in memory; these REST operations do not start a Git process, create files on disk or provide clone/fetch/push transport.

Repository state is keyed separately by organization, project ID and repository ID. A push copies and version-checks only that repository, not every repository in the process. Repository creation checks name uniqueness atomically with insertion. Stored commits share immutable snapshot maps, and new snapshots share unchanged text allocations rather than copying all file contents for every commit. New snapshots still copy their bounded path index and hash their tree.

The zero object ID, `"0".repeat(40)`, creates a branch. A normal push must supply its current head; a stale head returns `409` without storing any commits, files or push IDs. Ref-update responses instead carry the SDK's per-ref `success` and `updateStatus`, including `staleOldObjectId` and `unresolvableToCommit`. A ref update with a zero `newObjectId` deletes the branch when `oldObjectId` names its head, reports `staleOldObjectId` otherwise and reports `succeededNonExistentRef` when the branch does not exist. Deleting the repository's default branch or a branch that an active pull request names as its source or target, or an update whose IDs are both zero, returns `501`. Non-fast-forward updates and multi-ref updates fail explicitly. A push validates its entire commit sequence before publishing one version-checked state change, so a failed later commit cannot leave an earlier one behind.

The released SDK can build the review scenario without a PR import:

```javascript
const git = await api.getGitApi(); // api is WebApi configured with the local organization URL
const repository = await git.createRepository({ name: "review-demo" }, projectId);
const zero = "0".repeat(40);
const initial = await git.createPush({
  refUpdates: [{ name: "refs/heads/main", oldObjectId: zero }],
  commits: [{
    comment: "Initialize",
    changes: [{
      changeType: 1,
      item: { path: "/README.md" },
      newContent: { content: "Review demo\n", contentType: 0 },
    }],
  }],
}, repository.id, projectId);
await git.updateRefs([{
  name: "refs/heads/review-demo",
  oldObjectId: zero,
  newObjectId: initial.commits[0].commitId,
}], repository.id, projectId);
await git.createPush({
  refUpdates: [{ name: "refs/heads/review-demo", oldObjectId: initial.commits[0].commitId }],
  commits: [{
    comment: "Update the checklist",
    changes: [{
      changeType: 2,
      item: { path: "/README.md" },
      newContent: { content: "Updated review checklist\n", contentType: 0 },
    }],
  }],
}, repository.id, projectId);
const pr = await git.createPullRequest({
  title: "Review the checklist",
  sourceRefName: "refs/heads/review-demo",
  targetRefName: "refs/heads/main",
}, repository.id, projectId);
const reviewers = [
  { id: "30000000-0000-4000-8000-000000000001", displayName: "Avery Green", vote: 10 },
  { id: "30000000-0000-4000-8000-000000000002", displayName: "Casey Reed", vote: -5 },
  { id: "30000000-0000-4000-8000-000000000003", displayName: "Jordan Lee", vote: 0 },
];
await git.createPullRequestReviewers(
  reviewers.map(({ id, displayName }) => ({ id, displayName })),
  repository.id, pr.pullRequestId, projectId,
);
for (const { id, vote } of reviewers) {
  if (vote !== 0) await git.createPullRequestReviewer({ id, vote }, repository.id, pr.pullRequestId, id, projectId);
}
```

PR creation accepts `title`, optional `description`, `sourceRefName` and `targetRefName`. PR numbers increase within each repository, so two repositories can hold the same number, and a [read by ID](operations.md#git-and-review) of a shared number returns `501`; duplicate active source/target pairs return `409`. Reviewer assignment accepts `id`, optional `displayName`/`uniqueName`, and, for individual `PUT`, `vote`. Votes are `-10`, `-5`, `0`, `5` or `10`. Names are supplied local identity metadata, not a directory lookup or permission check. Existing reviewer names and flags survive vote-only writes. Invalid batch assignments commit nothing. [Completing](operations.md#git-and-review) a pull request whose target branch lacks its source commit merges the branches: a three-way merge against the single merge base produces the merged files, merging a file both branches changed line by line, the `noFastForward` and `rebaseMerge` strategies store a commit with two parents, and the commit ancestry that fast-forward checks follow includes every parent. A conflict or a stale source commit changes nothing. The original reviewer-reset, thread and flag APIs read and modify this same PR state, and the Portal context can open SDK-created PRs.

The [Git scenarios](../../../tests/clients/azure-devops/git.test.js) run the built product through the unmodified released SDK. They independently recompute Git object IDs with Node's crypto library, check historical file contents and nested/encoded paths, race stale pushes and duplicate names, reject partial multi-commit writes, exercise reviewer assignment/voting/removal, and read the resulting PR through the Portal context. They also check default push reads, follow item links after branch moves, and repeat identical commits with a controlled fractional-second clock change. They delete branches by compare-and-swap, repeat a deletion, and refuse the default branch and the branches of an active pull request. They complete pull requests with each merge strategy, recompute the merge, squash and rebased commit IDs, read the merged files and parents, merge different lines of one file with each strategy, fast-forward a rebase onto an unmoved target, fast-forward a branch from the source commit through a merge commit, and check that overlapping lines, a file against a directory, a stale source commit, each unsupported history or message, or deleting a branch another active pull request names leaves the branches and the pull request unchanged. The pinned SDK's generated `getPullRequests` requires a criteria object and serializes an empty one as `searchCriteria=[object Object]`. That undocumented request returns `501`, so the no-criteria list check uses the same released SDK's public REST client. With `{status: PullRequestStatus.Active, targetRefName}`, the generated method sends `searchCriteria.status=1` and `searchCriteria.targetRefName`, which the list serves, as the [reads suite](../../../tests/clients/azure-devops/reads.test.js) checks. The list and the project-wide `getPullRequestsByProject` also filter by any status, source branch, reviewer and, across the project, repository. Imported pull requests carry no creation date, so `minTime` returns `501`. Both lists truncate each `description` to 400 characters, as both references state. The generated `getPushes` lists pushes newest first, as the Pushes - List sample orders them. Other search filters and unrelated query options fail explicitly. See [Run the client tests](evidence.md#run-the-client-tests).

See [Git and reviewer operation coverage](operations.md#git-and-review).
