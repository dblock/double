# Create repositories and pull requests

Configure `WebApi` with the [local organization URL and fictional marker](projects.md). For the `dev.azure.com/{organization}/{project}` address format, replace the service origin with the local listener and pass the project separately to Git methods. The client discovers Git and negotiates API version `7.1` through `OPTIONS /{organization}/_apis/git`.

For example, with `http://127.0.0.1:<port>/fabrikam/` as the organization URL, `git.getRepositories("Review Sandbox")` reads `/fabrikam/Review%20Sandbox/_apis/git/repositories` on that listener.

Pass either the exact project name or its Core ID. Both forms use the same repository and review state and return links with the project ID. For example, you can record a reviewer vote by project name and read it by ID. A project with the same name in another organization has separate state. The tests don't cover a project name that matches another project's ID.

Repository names are unique within a project, compared without ASCII case. Creation accepts `name` and an optional matching `project: {id}`; other fields fail explicitly. A push accepts one `refUpdates` entry with `name` and `oldObjectId`, and 1 to 16 `commits`. Each commit has a nonempty `comment` up to 4096 bytes and 1 to 256 file `changes`. The supported change types are add, edit and delete. Add/edit supply `newContent` with raw text or base64-encoded UTF-8 text. Files are limited to 1 MiB each; a snapshot holds at most 1024 files and 16 MiB. Paths are absolute repository paths without traversal segments or `.git` directories.

Commits contain immutable file snapshots, a canonical Git tree ID, and a canonical SHA-1 Git commit ID. Nested trees use Git's directory ordering and file modes. Hashing reuses `ring`, already used for TLS, rather than a custom hash implementation; SDK query strings use `percent-encoding` for UTF-8 paths. All commit authors and pushers use the fictional `Local Author <author@example.test>` identity, and timestamps come from the shared service clock. Repeated commit IDs preserve their original stored metadata even when a later push has a different fractional-second timestamp; each push retains its own date. Item links include API version `7.1` and the resolved commit, so following a link after its branch moves still reads that revision. The objects stay in memory, and REST writes start no Git process and create no files on disk.

Repository state is keyed separately by organization, project ID and repository ID. A push copies and version-checks only that repository, not every repository in the process. Repository creation checks name uniqueness atomically with insertion. Stored commits share immutable snapshot maps, and new snapshots share unchanged text allocations rather than copying all file contents for every commit. New snapshots still copy their bounded path index and hash their tree.

The zero object ID, `"0".repeat(40)`, creates a branch. In a push, an existing commit's ID also creates a branch that doesn't exist and starts it from that commit, as the [sample that saves a change in a new branch](https://github.com/MicrosoftDocs/vsts-rest-api-specs/blob/bbb87f6967ffbf35b1621aa7360c85c30b8ec728/specification/git/7.1/httpExamples/pushes/POST__git_repositories__tempRepoId__pushes8.json) does; a ref update still needs the zero ID. A normal push must supply its current head; a stale head returns `409` without storing any commits, files or push IDs. Ref-update responses instead carry the SDK's per-ref `success` and `updateStatus`, including `staleOldObjectId` and `unresolvableToCommit`. A ref update with a zero `newObjectId` deletes the branch when `oldObjectId` names its head, reports `staleOldObjectId` otherwise and reports `succeededNonExistentRef` when the branch does not exist. Deleting the repository's default branch or a branch that an active pull request names as its source or target, or an update whose IDs are both zero, returns `501`. Non-fast-forward updates and multi-ref updates fail explicitly. A push validates its entire commit sequence before publishing one version-checked state change, so a failed later commit cannot leave an earlier one behind.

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

PR creation accepts `title`, optional `description`, `sourceRefName` and `targetRefName`. PR numbers increase within each repository, so two repositories can hold the same number, and a [read by ID](operations.md#git-and-review) of a shared number returns `501`; duplicate active source/target pairs return `409`. Reviewer assignment accepts `id`, optional `displayName`/`uniqueName`, and, for individual `PUT`, `vote`. Votes are `-10`, `-5`, `0`, `5` or `10`. Names are supplied local identity metadata, not a directory lookup or permission check. Existing reviewer names and flags survive vote-only writes. Invalid batch assignments commit nothing. [Completing](operations.md#git-and-review) a pull request whose target branch lacks its source commit merges the branches: a three-way merge against the single merge base produces the merged files, merging a file both branches changed line by line, the `noFastForward` and `rebaseMerge` strategies store a commit with two parents, and the commit ancestry that fast-forward checks follow includes every parent. A conflict or a stale source commit changes nothing. A push records a merge commit when a commit's `parents` lists the branch head, or the commit before it in the push, followed by other commits in the repository. When a push creates a branch, its first commit's `parents` can list existing commits; the commit records them as its parents, so the new branch's history includes theirs. An active pull request gains an [iteration](operations.md#git-and-review) when it's created and each time a push, a ref update or a completion moves its source branch to a new head. The original reviewer-reset, thread and flag APIs read and modify this same PR state, and the Portal context can open SDK-created PRs.

The [Git scenarios](../../../tests/clients/azure-devops/git.test.js) run the built product through the unmodified released SDK. They independently recompute Git object IDs with Node's crypto library, check historical file contents and nested/encoded paths, race stale pushes and duplicate names, reject partial multi-commit writes, push merge commits that name their parents and refuse a first parent other than the branch head, create branches from the commit that `oldObjectId` names or from the parents that their first commit names, exercise reviewer assignment/voting/removal, and read the resulting PR through the Portal context. They also check default push reads, follow item links after branch moves, and repeat identical commits with a controlled fractional-second clock change. They delete branches by compare-and-swap, repeat a deletion, and refuse the default branch and the branches of an active pull request. They complete pull requests with each merge strategy, recompute the merge, squash and rebased commit IDs, read the merged files and parents, merge different lines of one file with each strategy, fast-forward a rebase onto an unmoved target, fast-forward a branch from the source commit through a merge commit, list the iterations that creation, pushes, ref updates and completions give pull requests, and check that overlapping lines, a file against a directory, a stale source commit, each unsupported history or message, or deleting a branch another active pull request names leaves the branches and the pull request unchanged. The pinned SDK's generated `getPullRequests` requires a criteria object and serializes an empty one as `searchCriteria=[object Object]`. That undocumented request returns `501`, so the no-criteria list check uses the same released SDK's public REST client. With `{status: PullRequestStatus.Active, targetRefName}`, the generated method sends `searchCriteria.status=1` and `searchCriteria.targetRefName`, which the list serves, as the [reads suite](../../../tests/clients/azure-devops/reads.test.js) checks. The list and the project-wide `getPullRequestsByProject` also filter by any status, source branch, reviewer and, across the project, repository. Both lists also take a time range, `minTime` and `maxTime`, on the date that `queryTimeRangeType` names. API-created pull requests carry a creation date, and any pull request completed or abandoned through the API carries a closed date. An imported pull request carries no creation date, so a created range never lists it, and it carries a closed date only once it is closed through the API. Both lists truncate each `description` to 400 characters, as both references state. The generated `getPushes` lists pushes newest first, as the Pushes - List sample orders them. Other search filters and unrelated query options fail explicitly. See [Run the client tests](evidence.md#run-the-client-tests).

See [Git and reviewer operation coverage](operations.md#git-and-review).

## Clone and fetch over HTTPS

Use the [Azure Repos clone URL format](https://learn.microsoft.com/en-us/azure/devops/repos/git/clone?view=azure-devops#get-the-clone-url-of-an-azure-repos-git-repo) on the local [Azure DevOps HTTPS listener](agents.md#start-the-listener-over-https). Create the project and repository through REST, then push at least one commit through REST. For a project named `Workshop` and a repository named `Library`, the clone URL is `https://localhost:7499/fabrikam/Workshop/_git/Library`. Use the project and repository names and URL-encode spaces as `%20`.

Give Git the installation root through `http.sslCAInfo` and keep certificate verification enabled. Use `protocol.version=2` and send only the fictional marker `azure-double-local`, either as the [HTTP Basic password](https://learn.microsoft.com/en-us/azure/devops/repos/git/auth-overview?view=azure-devops#personal-access-tokens-alternative-option) or as a bearer token, the same check the REST API makes. Git can supply the Basic password after a challenge, send it proactively with `http.proactiveAuth=basic`, or take an `Authorization: Basic` or `Authorization: Bearer` header from `http.extraHeader`. A request without the marker gets `401` with a `WWW-Authenticate: Basic` challenge. Keep these settings local to the test process and never send a real credential.

The [acceptance driver](../../../tests/acceptance/azure-devops/git_smart_http.rs) targets Git 2.98.0. The scenarios below were also checked by hand with Git 2.56.1 on Windows.

| Scenario | Local behavior | Source |
|---|---|---|
| Clone by project and repository name | Git reads the default branch and other branch tips from the same state as REST. | [Azure Repos clone URL](https://learn.microsoft.com/en-us/azure/devops/repos/git/clone?view=azure-devops) and [Git wire v2](https://github.com/git/git/blob/v2.98.0/Documentation/gitprotocol-v2.adoc) |
| Clone or fetch with a large request | Git compresses a request body larger than 1024 bytes with gzip, as it does for a repository with many branches or a fetch with many local commits. The listener decompresses a `Content-Encoding: gzip` body up to the 16 MiB request limit, answers `413` above it, and answers `415` for any other encoding. | [Git's remote-curl request encoding](https://github.com/git/git/blob/v2.98.0/remote-curl.c) |
| Clone with `--no-checkout --no-tags --filter=blob:none` | The server does not advertise filtering. Git receives a complete pack and can read the blobs without another request. | [Git's filter negotiation](https://github.com/git/git/blob/v2.98.0/fetch-pack.c) |
| Fetch by branch or by commit ID | After a REST update, a branch fetch sees the new tip. An exact-ID fetch can read a non-tip commit reachable from a branch. The pack leaves out the commits reachable from the commits Git reports with `have`, and the trees and blobs in the snapshots of the newest of those commits, so a fetch after new commits carries only the new objects. | [Azure Repos fetch](https://learn.microsoft.com/en-us/azure/devops/repos/git/pulling?view=azure-devops#download-changes-with-fetch) and [Git wire v2 fetch](https://github.com/git/git/blob/v2.98.0/Documentation/gitprotocol-v2.adoc#fetch) |
| Fetch a completed pull request's merge commit | After a pull request completes with a merge commit, a fetch reads the merge commit and both parents' histories, and the client's `git fsck --strict` passes. Reachability and the commits left out of a pack follow every parent. | [Git wire v2 fetch](https://github.com/git/git/blob/v2.98.0/Documentation/gitprotocol-v2.adoc#fetch) |
| Missing or incorrect marker | The local listener returns `401` with a Basic challenge. Git can retry with the fictional password. | [Git HTTP authentication](https://github.com/git/git/blob/v2.98.0/Documentation/gitprotocol-http.adoc#authentication) |
| Git wire protocol version 0 or 1 | Upload-pack discovery or an upload-pack request without `Git-Protocol: version=2` returns `501` with `AzureDoubleUnsupported`. [Push](#push-over-https) uses version 0 for every client. | [Git wire v2](https://github.com/git/git/blob/v2.98.0/Documentation/gitprotocol-v2.adoc#http-transport) |
| Missing project or repository | The local listener returns `404`. The response does not model an Azure-specific error body. | [Git HTTP request processing](https://github.com/git/git/blob/v2.98.0/Documentation/gitprotocol-http.adoc#general-request-processing) |

The [acceptance driver](../../../tests/acceptance/azure-devops/git_smart_http.rs) compares stock Git's checkout, objects, and refs with REST readback. The scope excludes ID-based clone URLs, non-HTTPS Git transports, shallow clones, and Git LFS. The local `404` does not establish the response Azure Repos sends for a missing project or repository.

## Push over HTTPS

Push to the same clone URL with the same certificate and marker settings. Git's receive-pack has no wire protocol version 2, so the listener advertises branches in the version 0 form even when Git asks for version 2. It advertises `report-status`, `delete-refs`, `side-band-64k`, `quiet`, `atomic` and `ofs-delta`. A push stores its commits in the repository state that REST pushes use, so REST refs, commits, items and pushes, and later clones and fetches, read them. Each push that updates at least one branch records one push, numbered after the REST pushes, with `pushedBy` set to the fictional local identity that REST uses. Unlike a REST push, each commit keeps the author, committer, dates and message that Git wrote, and its ID is the ID Git computed.

| Scenario | Local behavior | Source |
|---|---|---|
| New branch with several commits | Git sends a thin pack whose deltas can name objects the repository already has. The listener resolves each delta once its base is ready, checks the pack checksum, computes each object's ID from its content, and rebuilds each commit's tree from the stored snapshot and compares its ID with the pushed tree's ID before it reports `ok` for the branch. | [Git pack format](https://github.com/git/git/blob/v2.98.0/Documentation/gitformat-pack.adoc) and [receive-pack](https://github.com/git/git/blob/v2.98.0/Documentation/gitprotocol-pack.adoc#pushing-data-to-a-server) |
| Merge commit | The listener stores a commit with every parent Git wrote, so a `git merge --no-ff` result reads back through REST with both parents and a fresh clone passes `git fsck --strict`. Its change counts compare it with its first parent, as a pull request merge commit's do. | [Git merge](https://github.com/git/git/blob/v2.98.0/Documentation/git-merge.adoc) |
| Fast-forward and forced push | The listener applies a fast-forward and, after `git push --force`, a non-fast-forward update. Without `--force`, Git rejects a non-fast-forward update itself and sends no request. | [Git push](https://github.com/git/git/blob/v2.98.0/Documentation/git-push.adoc) |
| Branch moved since Git read it | When the branch no longer has the old object ID that Git sends, for example after a REST push, the listener reports `ng` with `the branch moved; fetch and push again` and changes nothing. With `atomic`, every other branch in the push reports `atomic push failure`. | [report-status](https://github.com/git/git/blob/v2.98.0/Documentation/gitprotocol-pack.adoc#report-status) |
| Large push | Git sends a body larger than `http.postBuffer` in chunks, after a probe request that holds only a flush packet. The listener answers the probe with an empty result. Git doesn't compress push bodies, but the listener accepts a `Content-Encoding: gzip` body. A body or decompressed body over the 16 MiB request limit returns `413`, and a pack whose objects expand beyond 16 MiB reports an unpack error. | [Git's remote-curl request encoding](https://github.com/git/git/blob/v2.98.0/remote-curl.c) |
| Branch deletion | `git push --delete` removes the branch when it still has the old object ID that Git sends, under the rules of a REST ref update: the listener reports `ng` and keeps the repository's default branch and a branch that an active pull request names as its source or target. A deletion records no push, as a REST ref update records none; whether the service records a push for either is unresolved. | [Azure DevOps Refs - Update Refs](https://learn.microsoft.com/en-us/rest/api/azure/devops/git/refs/update-refs?view=azure-devops-rest-7.1) and [report-status](https://github.com/git/git/blob/v2.98.0/Documentation/gitprotocol-pack.adoc#report-status) |
| Pull request source branch | A push that moves the source branch of an active pull request gives the pull request an [iteration](operations.md#git-and-review) at the new head, as a REST push does. | [GitPullRequestIteration](https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-request-iterations/list?view=azure-devops-rest-7.1#gitpullrequestiteration) |
| Content the store can't hold | The listener reports `ng` with a reason for that branch and stores nothing for it: tags, refs outside `refs/heads`, annotated tags, executable files, symbolic links, submodules, empty directories, a tree that names an entry twice or out of Git's order, paths or file content that aren't UTF-8, and snapshots beyond the REST limits on files, sizes and paths. The listener stops reading a tree as soon as it passes those limits. | [report-status](https://github.com/git/git/blob/v2.98.0/Documentation/gitprotocol-pack.adoc#report-status) |

The [acceptance driver](../../../tests/acceptance/azure-devops/git_smart_http.rs) pushes with stock Git and reads the result back through REST and a fresh clone checked with `git fsck --strict`. Its `pre-push` hook moves a branch through REST between Git's discovery and its push, so an atomic push meets a moved branch. Azure Repos requires the Force push permission for a forced push and for a branch deletion. The listener checks no permissions. Push options, signed pushes, and Git LFS are outside the scope.
