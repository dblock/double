import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { test } from "node:test";
import types from "azure-devops-node-api/interfaces/GitInterfaces.js";
import { client, createProject, instant, marker, push, start, zero } from "./scenario-client.js";

const main = "refs/heads/main";
const feature = "refs/heads/review-demo";
const reviewer = { id: "30000000-0000-4000-8000-000000000001", displayName: "Avery Green" };
const hash = (type, body) => createHash("sha1").update(`${type} ${Buffer.byteLength(body)}\0`).update(body).digest("hex");
const entry = (mode, name, id) => Buffer.concat([Buffer.from(`${mode} ${name}\0`), Buffer.from(id, "hex")]);
const identity = `Local Author <author@example.test> ${Date.parse(instant) / 1000} +0000`;
const commitHash = (tree, parents, comment) =>
  hash("commit", `tree ${tree}\n${parents.map(id => `parent ${id}\n`).join("")}author ${identity}\ncommitter ${identity}\n\n${comment}`);

async function setup(t) {
  const endpoints = await start(t, { clockInstant: instant });
  const api = client(endpoints.devOps);
  const core = await api.getCoreApi();
  const project = await createProject(core);
  const git = await api.getGitApi();
  const repository = await git.createRepository({ name: "review-demo", project: { id: project } }, project);
  return { ...endpoints, api, core, project, git, repository, id: repository.id };
}

async function history(git, id, project) {
  const initial = await git.createPush(push(main, zero, "Initialize", "/README.md", "Initial content\n"), id, project);
  const commit = initial.commits[0].commitId;
  const [branch] = await git.updateRefs([{ name: feature, oldObjectId: zero, newObjectId: commit }], id, project);
  assert.equal(branch.success, true);
  assert.equal(branch.updateStatus, types.GitRefUpdateStatus.Succeeded);
  return { initial, commit };
}

const item = (git, id, project, version, path = "/README.md") =>
  git.getItem(id, path, project, undefined, undefined, undefined, undefined, undefined,
    { version, versionType: types.GitVersionType.Commit }, true);

async function checkProjectList(core, id) {
  const projects = await core.getProjects();
  assert.deepEqual(projects.map(project => project.id), [id]);
  assert.equal(Object.hasOwn(projects[0], "capabilities"), false);
}

test("the released client lists only local projects without capabilities", { timeout: 30000 }, async (t) => {
  const { devOps } = await start(t);
  const fabrikam = await client(devOps, "fabrikam").getCoreApi();
  const contoso = await client(devOps, "contoso").getCoreApi();
  const first = await createProject(fabrikam);
  const second = await createProject(contoso);
  assert.notEqual(first, second);
  await checkProjectList(fabrikam, first);
  await checkProjectList(contoso, second);
});

test("the released client writes a reviewer vote by project name and reads it by ID only in that organization", { timeout: 30000 }, async (t) => {
  const { git, core, id, project, devOps } = await setup(t);
  await history(git, id, project);
  const { pullRequestId } = await git.createPullRequest({
    title: "Review the checklist", sourceRefName: feature, targetRefName: main,
  }, id, project);
  const { name } = await core.getProject(project);
  const other = client(devOps, "contoso");
  await createProject(await other.getCoreApi(), name);
  const vote = await git.createPullRequestReviewer({ ...reviewer, vote: 10 }, id, pullRequestId, reviewer.id, name);
  assert.equal(vote?.vote, 10, "the project name must address the pull request created by ID");
  const saved = await git.getPullRequestReviewer(id, pullRequestId, reviewer.id, project);
  assert.equal(saved.vote, 10);
  const otherGit = await other.getGitApi();
  assert.equal(await otherGit.getPullRequestReviewer(id, pullRequestId, reviewer.id, name), null);
});

test("the released client resolves project names within each local organization", { timeout: 30000 }, async (t) => {
  const { devOps } = await start(t);
  const name = "Review Sandbox";
  const scopes = [];
  for (const organization of ["fabrikam", "contoso"]) {
    const api = client(devOps, organization);
    const core = await api.getCoreApi();
    const id = await createProject(core, name);
    const git = await api.getGitApi();
    const repo = await git.createRepository({ name: "shared", project: { id } }, name);
    assert.equal(repo.project.id, id);
    assert.equal(repo.url, new URL(`${organization}/${id}/_apis/git/repositories/${repo.id}`, devOps).href);
    scopes.push({ core, git, id, repo });
  }
  assert.notEqual(scopes[0].id, scopes[1].id);
  for (const { core, git, id, repo } of scopes) {
    const other = scopes.find(scope => scope.id !== id);
    assert.equal((await core.getProject(name)).id, id);
    assert.equal(await core.getProject(other.id), null);
    await checkProjectList(core, id);
    const repositories = await git.getRepositories(name);
    assert.deepEqual(repositories.map(item => item.id), [repo.id]);
    assert.deepEqual(repositories, await git.getRepositories(id));
    assert.equal((await git.getRepository(repo.id, id)).id, repo.id);
    assert.equal(await git.getRepository(other.repo.id, name), null);
    await assert.rejects(git.createRepository({ name: "shared" }, id), { statusCode: 409 });
    const { commit } = await history(git, repo.id, name);
    assert.equal((await git.getCommit(commit, repo.id, id)).commitId, commit);
  }
});

test("the released Git SDK stores isolated repositories, canonical commits and immutable file versions", { timeout: 30000 }, async (t) => {
  const { git, id, project, repository, core, devOps } = await setup(t);
  assert.equal(repository.name, "review-demo");
  assert.equal(repository.project.id, project);
  assert.deepEqual((await git.getRepositories(project)).map(({ id }) => id), [id]);
  assert.equal((await git.getRepository(id, project)).id, id);
  const other = await createProject(core, "Another project");
  assert.deepEqual(await git.getRepositories(other), []);
  assert.equal(await git.getRepository(id, other), null);
  assert.equal(await (await client(devOps, "contoso").getGitApi()).getRepository(id, project), null);
  await assert.rejects(git.createRepository({ name: "REVIEW-DEMO" }, project), { statusCode: 409 });

  const { initial, commit } = await history(git, id, project);
  assert.match(commit, /^[0-9a-f]{40}$/);
  assert.equal(initial.date.toISOString(), new Date(instant).toISOString());
  const stored = await git.getCommit(commit, id, project);
  assert.equal(stored.comment, "Initialize");
  assert.deepEqual(stored.parents, []);
  const blob = hash("blob", "Initial content\n");
  const tree = hash("tree", Buffer.concat([Buffer.from("100644 README.md\0"), Buffer.from(blob, "hex")]));
  assert.equal(stored.treeId, tree, "tree IDs use the Git object format, not random hexadecimal identifiers");
  assert.equal(commit, hash("commit", `tree ${tree}\nauthor ${identity}\ncommitter ${identity}\n\nInitialize`));
  assert.equal((await item(git, id, project, commit)).content, "Initial content\n");

  const changed = await git.createPush(push(feature, commit, "Review changes", "/README.md", "Updated content\n", 2), id, project);
  const head = changed.commits[0].commitId;
  assert.deepEqual((await git.getCommit(head, id, project)).parents, [commit]);
  assert.equal((await item(git, id, project, commit)).content, "Initial content\n");
  assert.equal((await item(git, id, project, head)).content, "Updated content\n");
  const nestedInput = push(feature, head, "Add nested file", "/src/review notes.txt", "Review caf\u00e9\n");
  nestedInput.commits[0].changes.push(
    { changeType: 1, item: { path: "/src.txt" }, newContent: { content: "Before directory", contentType: 0 } },
    { changeType: 1, item: { path: "/src0.txt" }, newContent: { content: "After directory", contentType: 0 } },
  );
  const nested = await git.createPush(nestedInput, id, project);
  const latest = nested.commits[0].commitId;
  assert.equal((await item(git, id, project, latest, "/src/review notes.txt")).content, "Review caf\u00e9\n");
  const directory = hash("tree", entry("100644", "review notes.txt", hash("blob", "Review caf\u00e9\n")));
  const nestedTree = hash("tree", Buffer.concat([
    entry("100644", "README.md", hash("blob", "Updated content\n")),
    entry("100644", "src.txt", hash("blob", "Before directory")),
    entry("40000", "src", directory),
    entry("100644", "src0.txt", hash("blob", "After directory")),
  ]));
  assert.equal((await git.getCommit(latest, id, project)).treeId, nestedTree);
  assert.equal(latest, commitHash(nestedTree, [head], "Add nested file"), "parent headers and Git directory ordering affect the expected object ID");
  const refs = await git.getRefs(id, project, "heads/");
  assert.deepEqual(refs.map(({ name, objectId }) => [name, objectId]), [[main, commit], [feature, latest]]);
  assert.equal((await git.getRepository(id, project)).defaultBranch, main);
  const fetched = await git.getPush(id, changed.pushId, project, 1, true);
  assert.equal(fetched.commits[0].commitId, head);
  assert.equal(fetched.refUpdates[0].newObjectId, head);
  for (const value of [repository.url, stored.url, fetched.url]) {
    assert.equal(new URL(value).origin, new URL(devOps).origin);
  }
});

test("push reads omit commits and ref updates by default", { timeout: 30000 }, async (t) => {
  const { git, id, project } = await setup(t);
  const { initial } = await history(git, id, project);
  const defaults = await git.getPush(id, initial.pushId, project);
  assert.deepEqual(defaults.commits, []);
  assert.equal(Object.hasOwn(defaults, "refUpdates"), false);
  const refsOnly = await git.getPush(id, initial.pushId, project, undefined, true);
  assert.deepEqual(refsOnly.commits, []);
  assert.equal(refsOnly.refUpdates.length, 1);
  const commitsOnly = await git.getPush(id, initial.pushId, project, 1);
  assert.equal(commitsOnly.commits.length, 1);
  assert.equal(Object.hasOwn(commitsOnly, "refUpdates"), false);
});

test("the released client lists a repository's pushes newest first, from a date and with ref updates", { timeout: 30000 }, async (t) => {
  const { git, id, project, portal } = await setup(t);
  const { initial, commit } = await history(git, id, project);
  const later = "2030-01-02T04:04:05Z";
  const clockUrl = new URL("api/management/time", portal);
  const clock = await fetch(clockUrl);
  const moved = await fetch(clockUrl, {
    method: "PUT", headers: { "content-type": "application/json", "if-match": clock.headers.get("etag") },
    body: JSON.stringify({ instant: later }),
  });
  assert.equal(moved.status, 200);
  const second = await git.createPush(push(feature, commit, "Later change", "/README.md", "Later\n", 2), id, project);
  const listed = await git.getPushes(id, project);
  // The branch that history() creates through Refs - Update records no push here.
  assert.deepEqual(listed.map(({ pushId }) => pushId), [second.pushId, initial.pushId]);
  assert.deepEqual(listed.map(({ date }) => date.toISOString()), [new Date(later).toISOString(), new Date(instant).toISOString()]);
  for (const item of listed) {
    assert.equal(Object.hasOwn(item, "refUpdates"), false);
    assert.equal(Object.hasOwn(item, "commits"), false);
    assert.equal(item.repository.id, id);
  }
  assert.deepEqual((await git.getPushes(id, project, 0, 1)).map(({ pushId }) => pushId), [second.pushId]);
  assert.deepEqual((await git.getPushes(id, project, 1, 5)).map(({ pushId }) => pushId), [initial.pushId]);
  // The client sends a Date as an HTTP date with whole seconds.
  const recent = await git.getPushes(id, project, undefined, undefined, { fromDate: new Date(later) });
  assert.deepEqual(recent.map(({ pushId }) => pushId), [second.pushId]);
  assert.deepEqual(await git.getPushes(id, project, undefined, undefined, { fromDate: new Date("2030-01-03T00:00:00Z") }), []);
  const withRefs = await git.getPushes(id, project, undefined, undefined, { includeRefUpdates: true, includeLinks: false });
  assert.deepEqual(withRefs.map(({ refUpdates }) => refUpdates.map(({ name, newObjectId }) => [name, newObjectId])), [
    [[feature, second.commits[0].commitId]], [[main, commit]],
  ]);
  await assert.rejects(git.getPushes(id, project, undefined, undefined, { includeLinks: true }), { statusCode: 501 });
  await assert.rejects(git.getPushes(id, project, undefined, undefined, { toDate: new Date(later) }), { statusCode: 501 });
});

// Refs - Update's GitRefUpdateStatus: succeededNonExistentRef means the delete completed but the ref didn't exist.
test("the released client deletes a branch only when its old object ID matches", { timeout: 30000 }, async (t) => {
  const { git, id, project } = await setup(t);
  const { commit } = await history(git, id, project);
  const [stale] = await git.updateRefs([{ name: feature, oldObjectId: "f".repeat(40), newObjectId: zero }], id, project);
  assert.equal(stale.success, false);
  assert.equal(stale.updateStatus, types.GitRefUpdateStatus.StaleOldObjectId);
  assert.deepEqual((await git.getRefs(id, project)).map(({ name }) => name), [main, feature]);
  const [deleted] = await git.updateRefs([{ name: feature, oldObjectId: commit, newObjectId: zero }], id, project);
  assert.equal(deleted.success, true);
  assert.equal(deleted.updateStatus, types.GitRefUpdateStatus.Succeeded);
  assert.equal(deleted.newObjectId, zero);
  assert.deepEqual((await git.getRefs(id, project)).map(({ name, objectId }) => [name, objectId]), [[main, commit]]);
  assert.equal((await git.getPushes(id, project)).length, 1, "the deletion records no push");
  const [again] = await git.updateRefs([{ name: feature, oldObjectId: commit, newObjectId: zero }], id, project);
  assert.equal(again.success, true);
  assert.equal(again.updateStatus, types.GitRefUpdateStatus.SucceededNonExistentRef);
  assert.deepEqual((await git.getRefs(id, project)).map(({ name }) => name), [main]);
  await assert.rejects(git.updateRefs([{ name: feature, oldObjectId: zero, newObjectId: zero }], id, project), { statusCode: 501 });
  const [recreated] = await git.updateRefs([{ name: feature, oldObjectId: zero, newObjectId: commit }], id, project);
  assert.equal(recreated.success, true);
});

test("deleting the repository's default branch is refused", { timeout: 30000 }, async (t) => {
  const { git, id, project } = await setup(t);
  const { commit } = await history(git, id, project);
  assert.equal((await git.getRepository(id, project)).defaultBranch, main);
  await assert.rejects(git.updateRefs([{ name: main, oldObjectId: commit, newObjectId: zero }], id, project), { statusCode: 501 });
  assert.deepEqual((await git.getRefs(id, project)).map(({ name }) => name), [main, feature]);
});

// The published sources don't say what happens to a pull request whose branch is deleted.
test("deleting a branch that an active pull request names as its source or target is refused", { timeout: 30000 }, async (t) => {
  const { git, id, project } = await setup(t);
  const { commit } = await history(git, id, project);
  const release = "refs/heads/release";
  const [created] = await git.updateRefs([{ name: release, oldObjectId: zero, newObjectId: commit }], id, project);
  assert.equal(created.success, true);
  const pr = await git.createPullRequest({ title: "Hold both branches", sourceRefName: feature, targetRefName: release }, id, project);
  for (const name of [feature, release]) {
    await assert.rejects(git.updateRefs([{ name, oldObjectId: commit, newObjectId: zero }], id, project), { statusCode: 501 });
  }
  assert.deepEqual((await git.getRefs(id, project)).map(({ name }) => name), [main, release, feature]);
  assert.deepEqual(await git.getPullRequest(id, pr.pullRequestId, project), pr);
});
test("item links retain their resolved revision after the default branch moves", { timeout: 30000 }, async (t) => {
  const { git, id, project } = await setup(t);
  const path = "/src/caf\u00e9 notes.txt";
  const initial = await git.createPush(push(main, zero, "Initial link", path, "Before\n"), id, project);
  const original = await git.getItem(id, path, project);
  await git.createPush(push(main, initial.commits[0].commitId, "Move branch", path, "After\n", 2), id, project);
  assert.notEqual((await git.getItem(id, path, project)).objectId, original.objectId);
  const followed = await git.rest.get(original.url);
  assert.equal(followed.statusCode, 200);
  assert.equal(followed.result.commitId, original.commitId);
  assert.equal(followed.result.objectId, original.objectId);
  assert.equal(followed.result.path, path);
});

test("identical commit objects retain their original metadata across branches", { timeout: 30000 }, async (t) => {
  const { git, id, project, portal } = await setup(t);
  const initial = await git.createPush(push(main, zero, "Identical commit", "/README.md", "Same\n"), id, project);
  const commit = initial.commits[0].commitId;
  const original = await git.getCommit(commit, id, project);
  const clockUrl = new URL("api/management/time", portal);
  const clock = await fetch(clockUrl);
  const updated = await fetch(clockUrl, {
    method: "PUT", headers: { "content-type": "application/json", "if-match": clock.headers.get("etag") },
    body: JSON.stringify({ instant: instant.replace("Z", ".500Z") }),
  });
  assert.equal(updated.status, 200);
  const duplicate = await git.createPush(push(feature, zero, "Identical commit", "/README.md", "Same\n"), id, project);
  assert.equal(duplicate.commits[0].commitId, commit, "Git hashes use the same whole-second timestamp");
  assert.deepEqual(await git.getCommit(commit, id, project), original);
  assert.deepEqual(duplicate.commits[0], original, "the push also returns the original commit metadata");
});

test("Git compare-and-swap and validation reject stale or partial writes without corrupting history", { timeout: 30000 }, async (t) => {
  const { git, id, project } = await setup(t);
  const { commit } = await history(git, id, project);
  const outcomes = await Promise.allSettled(["Left", "Right"].map(text =>
    git.createPush(push(feature, commit, text, "/README.md", text, 2), id, project)));
  assert.equal(outcomes.filter(({ status }) => status === "fulfilled").length, 1);
  assert.equal(outcomes.find(({ status }) => status === "rejected").reason.statusCode, 409);
  const winner = outcomes.find(({ status }) => status === "fulfilled").value;
  const head = winner.commits[0].commitId;
  const lost = winner.commits[0].comment === "Left" ? "Right" : "Left";
  const lostTree = hash("tree", entry("100644", "README.md", hash("blob", lost)));
  assert.equal(await git.getCommit(commitHash(lostTree, [commit], lost), id, project), null,
    "a stale push must not publish its losing commit as an orphan");
  const before = await git.getRefs(id, project);
  const invalid = push(feature, head, "Never stored", "/new.txt", "Must not survive");
  invalid.commits.push({ comment: "Invalid second commit", changes: [
    { changeType: 2, item: { path: "/missing.txt" }, newContent: { content: "Invalid", contentType: 0 } },
  ] });
  await assert.rejects(git.createPush(invalid, id, project), { statusCode: 400 });
  assert.deepEqual(await git.getRefs(id, project), before);
  assert.equal(await item(git, id, project, head, "/new.txt"), null);
  const unpublishedTree = hash("tree", Buffer.concat([
    entry("100644", "README.md", hash("blob", winner.commits[0].comment)),
    entry("100644", "new.txt", hash("blob", "Must not survive")),
  ]));
  assert.equal(await git.getCommit(commitHash(unpublishedTree, [head], "Never stored"), id, project), null,
    "a failed later commit must not publish its earlier valid commit as an orphan");
  const [stale] = await git.updateRefs([{ name: feature, oldObjectId: commit, newObjectId: head }], id, project);
  assert.equal(stale.success, false);
  assert.equal(stale.updateStatus, types.GitRefUpdateStatus.StaleOldObjectId);
  const [missing] = await git.updateRefs([{ name: "refs/heads/missing", oldObjectId: zero, newObjectId: "f".repeat(40) }], id, project);
  assert.equal(missing.success, false);
  assert.equal(missing.updateStatus, types.GitRefUpdateStatus.UnresolvableToCommit);
  const bad = push(feature, head, "Unsupported", "/README.md", "No change", 2);
  bad.commits[0].author = { name: "Ignored metadata would be a bug" };
  await assert.rejects(git.createPush(bad, id, project), { statusCode: 501 });
  const final = await git.createPush(push(feature, head, "Valid follow-up", "/README.md", "Final", 2), id, project);
  assert.equal(final.pushId, winner.pushId + 1, "failed writes do not consume push IDs");
  const duplicate = await Promise.allSettled([1, 2].map(() => git.createRepository({ name: "simultaneous" }, project)));
  assert.equal(duplicate.filter(({ status }) => status === "fulfilled").length, 1);
  assert.equal(duplicate.find(({ status }) => status === "rejected").reason.statusCode, 409);
});

test("SDK-created pull requests and reviewer votes share state with the extension's existing REST operations", { timeout: 30000 }, async (t) => {
  const { git, id, project, devOps, portal } = await setup(t);
  await history(git, id, project);
  const body = { title: "Review SDK-created changes", description: "Created without importing a PR fixture", sourceRefName: feature, targetRefName: main };
  const pr = await git.createPullRequest(body, id, project);
  assert.equal(pr.status, types.PullRequestStatus.Active);
  assert.equal(pr.repository.id, id);
  assert.equal(pr.creationDate.toISOString(), new Date(instant).toISOString());
  assert.deepEqual(pr.reviewers, []);
  await assert.rejects(git.createPullRequest(body, id, project), { statusCode: 409 });
  await assert.rejects(git.createPullRequest({ ...body, targetRefName: feature }, id, project), { statusCode: 400 });
  const listed = await git.rest.get(
    new URL(`fabrikam/${project}/_apis/git/repositories/${id}/pullRequests?api-version=7.1`, devOps).href,
  );
  assert.equal(listed.statusCode, 200);
  assert.deepEqual(listed.result.value.map(({ pullRequestId }) => pullRequestId), [pr.pullRequestId]);
  await assert.rejects(git.getPullRequests(id, {}, project), { statusCode: 501 });

  const added = await git.createPullRequestReviewer({ ...reviewer, vote: 0 }, id, pr.pullRequestId, reviewer.id, project);
  assert.equal(added.displayName, reviewer.displayName);
  await git.createPullRequestReviewer({ vote: 10 }, id, pr.pullRequestId, reviewer.id, project);
  const second = { id: "30000000-0000-4000-8000-000000000002", displayName: "Casey Reed" };
  await git.createPullRequestReviewers([second], id, pr.pullRequestId, project);
  await git.createPullRequestReviewer({ vote: -5 }, id, pr.pullRequestId, second.id, project);
  const before = await git.getPullRequestReviewers(id, pr.pullRequestId, project);
  assert.deepEqual(before.map(({ vote }) => vote), [10, -5]);
  await assert.rejects(git.createPullRequestReviewer({ vote: 6 }, id, pr.pullRequestId, reviewer.id, project), { statusCode: 400 });
  await assert.rejects(git.createPullRequestReviewers([{ id: "never-added" }, { id: "" }], id, pr.pullRequestId, project), { statusCode: 400 });
  assert.deepEqual(await git.getPullRequestReviewers(id, pr.pullRequestId, project), before);
  const root = new URL(`fabrikam/${project}/_apis/git/repositories/${id}/pullRequests/${pr.pullRequestId}`, devOps);
  const removed = await git.rest.del(`${root}/reviewers/${second.id}?api-version=7.1`);
  assert.equal(removed.statusCode, 200);
  assert.equal(removed.result, null);
  assert.equal((await git.getPullRequestReviewers(id, pr.pullRequestId, project)).length, 1);
  assert.equal((await git.getPullRequestReviewer(id, pr.pullRequestId, reviewer.id, project)).vote, 10);

  assert.equal(await git.updatePullRequestReviewers([{ id: reviewer.id }], id, pr.pullRequestId, project), null);
  const thread = await git.createThread({
    comments: [{ parentCommentId: 0, commentType: "text", content: `@<${reviewer.id}> Please review.` }],
    status: "closed",
  }, id, pr.pullRequestId, project);
  await git.updatePullRequestReviewer({ isFlagged: true }, id, pr.pullRequestId, reviewer.id, project);
  assert.deepEqual(await git.getThreads(id, pr.pullRequestId, project), [thread]);
  assert.equal((await git.getPullRequest(id, pr.pullRequestId, project)).reviewers[0].vote, 0);
  const context = await (await fetch(new URL(`api/devops/context/fabrikam/${project}/${id}/${pr.pullRequestId}`, portal))).json();
  assert.equal(context.pullRequest.title, body.title);
  assert.equal(context.actor.displayName, "Local Author");
  assert.equal(context.pullRequest.reviewers[0].isFlagged, true);
  assert.deepEqual(context.notifications, [{
    recipient: reviewer, threadId: 1, commentId: 1, createdDate: instant,
  }]);
  assert.equal((await fetch(root, { headers: { authorization: `Bearer ${marker}` } })).status, 501);
  assert.equal((await fetch(`${root}?api-version=7.1`)).status, 401);
});

test("base64 text and deletion preserve historical files while invalid binary and file-directory collisions leave refs unchanged", { timeout: 30000 }, async (t) => {
  const { git, id, project } = await setup(t);
  const path = "/src/caf\u00e9 notes.txt";
  const text = "Review caf\u00e9\n";
  const initial = push(main, zero, "Base64 text", path, Buffer.from(text).toString("base64"));
  initial.commits[0].changes[0].newContent.contentType = types.ItemContentType.Base64Encoded;
  const created = await git.createPush(initial, id, project);
  const head = created.commits[0].commitId;
  const file = await item(git, id, project, head, path);
  assert.equal(file.content, text);
  assert.equal(file.objectId, hash("blob", text));
  assert.equal((await git.getItem(id, path, project, undefined, undefined, undefined, undefined, undefined, undefined, true)).content, text);
  await assert.rejects(git.createPush(push(main, head, "Invalid collision", "/src", "Not a directory"), id, project), { statusCode: 400 });
  const binary = push(main, head, "Unsupported binary", "/binary.dat", "/w==");
  binary.commits[0].changes[0].newContent.contentType = types.ItemContentType.Base64Encoded;
  await assert.rejects(git.createPush(binary, id, project), { statusCode: 501 });
  assert.equal((await git.getRefs(id, project))[0].objectId, head);
  const deleted = await git.createPush({
    refUpdates: [{ name: main, oldObjectId: head }],
    commits: [{ comment: "Delete text", changes: [{ changeType: types.VersionControlChangeType.Delete, item: { path } }] }],
  }, id, project);
  const after = deleted.commits[0].commitId;
  assert.equal(await item(git, id, project, after, path), null);
  assert.equal((await item(git, id, project, head, path)).content, text);
  assert.equal((await git.getCommit(after, id, project)).treeId, hash("tree", Buffer.alloc(0)));
});

// A fixture's repository and a created repository share the project's names and IDs, as Azure DevOps
// keeps one repository for each name without regard to case.
test("the released client reads a created repository by name and keeps names unique across fixtures", { timeout: 30000 }, async (t) => {
  const { git, portal, project, id } = await setup(t);
  const fixture = (repository) => fetch(new URL(`api/management/devops/scenarios/fabrikam/${project}`, portal), {
    method: "POST", headers: { "content-type": "application/json" },
    body: JSON.stringify({ scenario: {
      actor: { id: "author-one", displayName: "Avery Author" }, repository,
      pullRequest: { pullRequestId: 401, title: "Change", status: "active", targetRefName: main, sourceRefName: feature, reviewers: [] },
    } }),
  });
  for (const name of ["review-demo", "REVIEW-DEMO"]) assert.equal((await git.getRepository(name, project)).id, id);
  const { commit } = await history(git, "Review-Demo", project);
  assert.equal((await git.getRefs("review-demo", project, "heads/main"))[0].objectId, commit);

  for (const repository of [{ id: "imported-one", name: "Review-Demo" }, { id, name: "renamed-demo" }]) {
    const refused = await fixture(repository);
    assert.equal(refused.status, 409, await refused.text());
  }
  // An ID wins over a name: this fixture's ID is another repository's name.
  const imported = await fixture({ id: "fixture-name", name: "imported-demo" });
  assert.equal(imported.status, 200, await imported.text());
  await assert.rejects(git.createRepository({ name: "IMPORTED-DEMO", project: { id: project } }, project), { statusCode: 409 });
  const named = await git.createRepository({ name: "fixture-name", project: { id: project } }, project);
  assert.equal((await git.getRepository("fixture-name", project)).name, "imported-demo");
  assert.equal((await git.getRepository(named.id, project)).name, "fixture-name");
  assert.deepEqual((await git.getRepositories(project)).map(item => item.name).sort(), ["fixture-name", "imported-demo", "review-demo"]);
});
