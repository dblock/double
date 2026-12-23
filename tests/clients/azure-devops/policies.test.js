import assert from "node:assert/strict";
import { test } from "node:test";
import { GitPullRequestMergeStrategy, GitStatusState, PullRequestAsyncStatus, PullRequestStatus } from "azure-devops-node-api/interfaces/GitInterfaces.js";
import { PolicyEvaluationStatus } from "azure-devops-node-api/interfaces/PolicyInterfaces.js";
import { client, createProject, createReviewWorkflow, instant, marker, push, start, zero } from "./scenario-client.js";

const minimumReviewers = "fa4e907d-c16b-4a4c-9dfa-4906e5d171dd";
const status = "cbdc66da-9728-4af8-aada-9a5a32e4a226";
const build = "0609b952-1397-4640-95ec-e00a01b2c241";
const repositoryId = "10000000-0000-4000-8000-000000000001";

const reviewers = (count = 1) => ({
  isEnabled: true, isBlocking: true, type: { id: minimumReviewers },
  settings: {
    minimumApproverCount: count, creatorVoteCounts: false,
    scope: [{ repositoryId, refName: "refs/heads/main", matchKind: "exact" }],
  },
});
const check = {
  isEnabled: true, isBlocking: false, type: { id: status },
  settings: { statusName: "build", statusGenre: "ci", scope: [{ repositoryId: null, refName: "refs/heads/main", matchKind: "Exact" }] },
};

async function setup(t) {
  const { devOps } = await start(t, { clockInstant: instant });
  const api = client(devOps);
  const project = await createProject(await api.getCoreApi());
  return { devOps, api, project, policy: await api.getPolicyApi() };
}

const send = (devOps, project, path, method, body) => fetch(
  new URL(`fabrikam/${project}/_apis/policy/configurations${path}?api-version=7.1`, devOps),
  { method, headers: { authorization: `Bearer ${marker}`, "content-type": "application/json" }, body: body && JSON.stringify(body) },
);

test("the released client creates, reads, lists, updates and deletes policy configurations", { timeout: 30000 }, async t => {
  const { devOps, policy, project } = await setup(t);
  const created = await policy.createPolicyConfiguration(reviewers(), project);
  assert.deepEqual(
    [created.id, created.revision, created.isEnabled, created.isBlocking, created.isDeleted, created.type.id, created.type.displayName],
    [1, 1, true, true, false, minimumReviewers, "Minimum number of reviewers"],
  );
  assert.deepEqual(created.settings, {
    minimumApproverCount: 1, creatorVoteCounts: false,
    scope: [{ repositoryId, refName: "refs/heads/main", matchKind: "Exact" }],
  });
  assert.equal(created.createdBy.displayName, "Local Author");
  assert.equal(created.createdDate.toISOString(), "2030-01-02T03:04:05.000Z");
  assert.equal(created.url, new URL(`fabrikam/${project}/_apis/policy/configurations/1`, devOps).href);
  const named = await policy.createPolicyConfiguration(check, "Review Sandbox");
  assert.deepEqual([named.id, named.type.displayName, named.settings.scope[0].repositoryId], [2, "Status", null]);

  assert.deepEqual(await policy.getPolicyConfiguration(project, 1), created);
  assert.deepEqual((await policy.getPolicyConfigurations(project)).map(({ id }) => id), [1, 2]);
  assert.deepEqual((await policy.getPolicyConfigurations(project, undefined, status)).map(({ id }) => id), [2]);

  const updated = await policy.updatePolicyConfiguration({ ...reviewers(2), isBlocking: false }, project, 1);
  assert.deepEqual([updated.id, updated.revision, updated.isBlocking, updated.settings.minimumApproverCount], [1, 2, false, 2]);
  assert.equal(updated.createdDate.toISOString(), created.createdDate.toISOString());
  assert.deepEqual(await policy.getPolicyConfiguration(project, 1), updated);

  await policy.deletePolicyConfiguration(project, 1);
  // The released client resolves a 404 to null for every verb, so raw requests show the status.
  assert.equal(await policy.getPolicyConfiguration(project, 1), null);
  assert.deepEqual((await policy.getPolicyConfigurations(project)).map(({ id }) => id), [2]);
  assert.equal((await policy.createPolicyConfiguration(reviewers(), project)).id, 3);
  assert.equal((await send(devOps, project, "/1", "PUT", reviewers())).status, 404);
  assert.equal((await send(devOps, project, "/1", "DELETE")).status, 404);

  const other = await createProject(await client(devOps).getCoreApi(), "Other Sandbox");
  assert.deepEqual(await policy.getPolicyConfigurations(other), []);
  assert.equal(await policy.getPolicyConfiguration(other, 2), null);
});

test("policy configurations outside the served subset are refused", { timeout: 30000 }, async t => {
  const { devOps, api, policy, project } = await setup(t);
  const scope = [{ repositoryId, refName: "refs/heads/main", matchKind: "exact" }];
  for (const [body, statusCode] of [
    [{ ...reviewers(), type: { id: build }, settings: { buildDefinitionId: 5, scope } }, 501],
    [{ ...reviewers(), type: { id: "fd2167ab-b0be-447a-8ec8-39368250530e" } }, 501],
    [{ ...reviewers(), settings: { ...reviewers().settings, scope: [{ ...scope[0], matchKind: "prefix" }] } }, 501],
    [{ ...reviewers(), settings: { ...reviewers().settings, scope: [{ repositoryId: null }] } }, 501],
    [{ ...reviewers(), settings: { ...reviewers().settings, resetOnSourcePush: true } }, 501],
    [{ ...reviewers(), settings: { ...reviewers().settings, requireVoteOnLastIteration: true } }, 501],
    [{ ...check, settings: { ...check.settings, filenamePatterns: ["/src/*"] } }, 501],
    [{ ...reviewers(), isEnterpriseManaged: true }, 501],
    [{ ...reviewers(), settings: { ...reviewers().settings, minimumApproverCount: 0 } }, 400],
    [{ ...reviewers(), settings: { ...reviewers().settings, scope: [] } }, 400],
    [{ ...reviewers(), settings: { ...reviewers().settings, scope: [{ ...scope[0], refName: "main" }] } }, 400],
    [{ ...check, settings: { ...check.settings, statusName: "" } }, 400],
    [{ ...check, settings: { ...check.settings, invalidateOnSourceUpdate: "yes" } }, 400],
    [{ ...reviewers(), isBlocking: "yes" }, 400],
    [{ ...reviewers(), type: {} }, 400],
  ]) await assert.rejects(policy.createPolicyConfiguration(body, project), { statusCode }, JSON.stringify(body));
  assert.deepEqual(await policy.getPolicyConfigurations(project), []);

  await policy.createPolicyConfiguration(reviewers(), project);
  await assert.rejects(policy.updatePolicyConfiguration(check, project, 1), { statusCode: 400 });
  await assert.rejects(api.rest.get(`${new URL(`fabrikam/${project}/_apis/policy/configurations`, devOps)}?$top=1&api-version=7.1`),
    { statusCode: 501 });
  await assert.rejects(policy.getPolicyConfigurations(project, "scope"), { statusCode: 501 });
  assert.equal((await send(devOps, project, "/1", "GET")).status, 200);
  assert.equal((await send(devOps, "Missing Sandbox", "", "GET")).status, 404);
});

async function createdPullRequest(t) {
  const context = await setup(t);
  const created = await createReviewWorkflow(context.api, context.project, {
    repository: { name: "created" },
    pullRequest: { title: "Created", sourceRefName: "refs/heads/topic", targetRefName: "refs/heads/main",
      reviewers: [{ id: "reviewer-one", displayName: "Riley Reviewer", vote: 0 }, { id: "reviewer-two", displayName: "Rowan Reviewer", vote: 0 }] },
  });
  const { repository: { id }, pullRequestId } = created;
  const git = await context.api.getGitApi();
  const artifact = `vstfs:///CodeReview/CodeReviewId/${context.project}/${pullRequestId}`;
  return {
    ...context, git, created, id, pullRequestId,
    scope: [{ repositoryId: id, refName: "refs/heads/main", matchKind: "exact" }],
    evaluations: all => context.policy.getPolicyEvaluations(context.project, artifact, all),
    post: (state, name = "build", genre = "ci") => git.createPullRequestStatus({ state, context: { name, genre } }, id, pullRequestId, context.project),
    vote: (reviewer, vote) => git.createPullRequestReviewer({ id: reviewer, vote }, id, pullRequestId, reviewer, context.project),
    complete: commitId => git.updatePullRequest({ status: PullRequestStatus.Completed, lastMergeSourceCommit: { commitId } }, id, pullRequestId, context.project),
  };
}

test("a pull request created through the API is evaluated against the configurations that apply to it", { timeout: 30000 }, async t => {
  const { policy, project, created, scope, evaluations, post, vote } = await createdPullRequest(t);
  const { Queued, Approved, Rejected, NotApplicable } = PolicyEvaluationStatus;
  const required = await policy.createPolicyConfiguration({ ...reviewers(2), settings: { ...reviewers(2).settings, scope } }, project);
  const build = await policy.createPolicyConfiguration({ ...check, isBlocking: true }, project);
  const lint = await policy.createPolicyConfiguration({ ...check, settings: { ...check.settings, statusName: "lint", policyApplicability: 1 } }, project);
  await policy.createPolicyConfiguration({ ...check, isEnabled: false }, project);
  await policy.createPolicyConfiguration({ ...check, settings: { ...check.settings, scope: [{ ...scope[0], refName: "refs/heads/release" }] } }, project);
  await policy.createPolicyConfiguration({ ...check, settings: { ...check.settings, scope: [{ ...scope[0], repositoryId: "10000000-0000-4000-8000-000000000009" }] } }, project);
  const states = async all => (await evaluations(all)).map(({ configuration, status }) => [configuration.id, status]);

  const [first] = await evaluations(true);
  assert.equal(first.artifactId, `vstfs:///CodeReview/CodeReviewId/${project}/${created.pullRequestId}`);
  assert.match(first.evaluationId, /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/);
  assert.deepEqual(first.configuration, required);
  assert.deepEqual(await states(true), [[required.id, Queued], [build.id, Queued], [lint.id, NotApplicable]]);
  assert.deepEqual(await states(), [[required.id, Queued], [build.id, Queued]]);

  await post(GitStatusState.Pending);
  await post(GitStatusState.Succeeded, "lint");
  assert.deepEqual(await states(), [[required.id, Queued], [build.id, Queued], [lint.id, Approved]]);
  await post(GitStatusState.Succeeded, "build", "other");
  assert.deepEqual((await states())[1], [build.id, Queued]);
  await post(GitStatusState.Succeeded);
  assert.deepEqual((await states())[1], [build.id, Approved]);
  await post(GitStatusState.Failed);
  assert.deepEqual((await states())[1], [build.id, Rejected]);
  await post(GitStatusState.Succeeded);
  await post(GitStatusState.Error);
  assert.deepEqual((await states())[1], [build.id, Rejected]);
  await post(GitStatusState.NotApplicable);
  assert.deepEqual(await states(), [[required.id, Queued], [lint.id, Approved]]);

  await vote(created.createdBy.id, 10);
  await vote("reviewer-one", 10);
  assert.deepEqual((await states())[0], [required.id, Queued]);
  await vote("reviewer-two", 5);
  assert.deepEqual((await states())[0], [required.id, Approved]);
  await vote("reviewer-two", -5);
  assert.deepEqual((await states())[0], [required.id, Rejected]);
  const allowing = { ...required, settings: { ...required.settings, allowDownvotes: true } };
  await policy.updatePolicyConfiguration(allowing, project, required.id);
  assert.deepEqual((await states())[0], [required.id, Queued]);
  await policy.updatePolicyConfiguration({ ...allowing, settings: { ...allowing.settings, creatorVoteCounts: true } }, project, required.id);
  assert.deepEqual((await states())[0], [required.id, Approved]);
  assert.equal((await evaluations())[0].evaluationId, first.evaluationId);
});

test("a pull request isn't completed until its blocking policies are approved", { timeout: 30000 }, async t => {
  const { git, policy, project, created, id, pullRequestId, scope, post, vote, complete } = await createdPullRequest(t);
  const target = async () => (await git.getRefs(id, project, "heads/main"))[0].objectId;
  const before = await target();
  const refused = { statusCode: 409, message: /blocking branch policy/ };
  await policy.createPolicyConfiguration({ ...reviewers(1), settings: { ...reviewers(1).settings, scope } }, project);
  await policy.createPolicyConfiguration({ ...check, isBlocking: true }, project);
  await policy.createPolicyConfiguration({ ...check, settings: { ...check.settings, statusName: "lint" } }, project);
  const commitId = created.lastMergeSourceCommit.commitId;
  await assert.rejects(complete(commitId), refused);
  await vote("reviewer-one", 10);
  await post(GitStatusState.Failed);
  await assert.rejects(complete(commitId), refused);
  assert.equal((await git.getPullRequest(id, pullRequestId, project)).status, PullRequestStatus.Active);
  assert.equal(await target(), before);

  await post(GitStatusState.Succeeded);
  assert.equal((await complete(commitId)).status, PullRequestStatus.Completed);
});

test("a pull request with auto-complete completes once its blocking and optional policies pass", { timeout: 30000 }, async t => {
  const { git, policy, project, created, id, pullRequestId, scope, post, vote } = await createdPullRequest(t);
  await policy.createPolicyConfiguration({ ...reviewers(1), settings: { ...reviewers(1).settings, scope } }, project);
  await policy.createPolicyConfiguration({ ...check, isBlocking: true }, project);
  await policy.createPolicyConfiguration({ ...check, settings: { ...check.settings, statusName: "lint" } }, project);
  const [main] = await git.getRefs(id, project, "heads/main");
  const set = await git.updatePullRequest({
    autoCompleteSetBy: { id: created.createdBy.id },
    completionOptions: { mergeStrategy: GitPullRequestMergeStrategy.Squash, deleteSourceBranch: true, mergeCommitMessage: "Squash the checklist" },
  }, id, pullRequestId, project);
  assert.deepEqual([set.status, set.autoCompleteSetBy.id, set.autoCompleteSetBy.displayName],
    [PullRequestStatus.Active, created.createdBy.id, created.createdBy.displayName]);
  await post(GitStatusState.Succeeded);
  assert.equal((await git.getPullRequest(id, pullRequestId, project)).status, PullRequestStatus.Active);
  // Auto-complete also waits for the optional lint policy.
  await post(GitStatusState.Succeeded, "lint");
  assert.equal((await git.getPullRequest(id, pullRequestId, project)).status, PullRequestStatus.Active);

  // The vote that makes the policies pass returns the reviewer, and completes the pull request.
  const reviewer = await vote("reviewer-one", 10);
  assert.deepEqual([reviewer.id, reviewer.vote], ["reviewer-one", 10]);
  const completed = await git.getPullRequest(id, pullRequestId, project);
  assert.deepEqual([completed.status, completed.mergeStatus, completed.autoCompleteSetBy.id],
    [PullRequestStatus.Completed, PullRequestAsyncStatus.Succeeded, created.createdBy.id]);
  const [target] = await git.getRefs(id, project, "heads/main");
  assert.equal(completed.lastMergeCommit.commitId, target.objectId);
  const commit = await git.getCommit(target.objectId, id, project);
  assert.deepEqual([commit.parents, commit.comment], [[main.objectId], "Squash the checklist"]);
  assert.deepEqual(await git.getRefs(id, project, "heads/topic"), []);
});

test("auto-complete waits on a failing status and is cancelled with the empty GUID", { timeout: 30000 }, async t => {
  const { git, policy, project, created, id, pullRequestId, post } = await createdPullRequest(t);
  await policy.createPolicyConfiguration({ ...check, isBlocking: true }, project);
  const update = body => git.updatePullRequest(body, id, pullRequestId, project);
  const author = { id: created.createdBy.id };
  for (const body of [
    { autoCompleteSetBy: { id: "someone-else" } },
    { autoCompleteSetBy: null },
    { autoCompleteSetBy: author, status: PullRequestStatus.Completed },
  ]) await assert.rejects(update(body), { statusCode: 501 }, JSON.stringify(body));

  await update({ autoCompleteSetBy: { id: "reviewer-one" } });
  await post(GitStatusState.Failed);
  const waiting = await git.getPullRequest(id, pullRequestId, project);
  assert.deepEqual([waiting.status, waiting.autoCompleteSetBy.displayName], [PullRequestStatus.Active, "Riley Reviewer"]);
  const cancelled = await update({ autoCompleteSetBy: { id: "00000000-0000-0000-0000-000000000000" } });
  assert.equal("autoCompleteSetBy" in cancelled, false);
  await post(GitStatusState.Succeeded);
  assert.equal((await git.getPullRequest(id, pullRequestId, project)).status, PullRequestStatus.Active);

  // Setting auto-complete on a pull request whose policies already pass completes it at once.
  const completed = await update({ autoCompleteSetBy: author });
  assert.deepEqual([completed.status, completed.mergeStatus], [PullRequestStatus.Completed, PullRequestAsyncStatus.Succeeded]);
});

test("auto-complete that meets a merge conflict leaves the pull request active", { timeout: 30000 }, async t => {
  const { git, project, created, id, pullRequestId } = await createdPullRequest(t);
  const [main] = await git.getRefs(id, project, "heads/main");
  await git.createPush(push("refs/heads/main", main.objectId, "Change the checklist", "/README.md", "Release checklist\n- Ship it\n", 2), id, project);
  const waiting = await git.updatePullRequest({ autoCompleteSetBy: { id: created.createdBy.id } }, id, pullRequestId, project);
  assert.deepEqual([waiting.status, waiting.mergeStatus, waiting.autoCompleteSetBy.id],
    [PullRequestStatus.Active, PullRequestAsyncStatus.Conflicts, created.createdBy.id]);
  assert.notEqual((await git.getRefs(id, project, "heads/topic")).length, 0);
});

test("auto-complete that fails other than on a conflict fails the triggering write", { timeout: 30000 }, async t => {
  const { git, policy, project, created, id, pullRequestId, scope, vote } = await createdPullRequest(t);
  await policy.createPolicyConfiguration({ ...reviewers(1), settings: { ...reviewers(1).settings, scope } }, project);
  const [main] = await git.getRefs(id, project, "heads/main");
  await git.updateRefs([{ name: "refs/heads/release", oldObjectId: zero, newObjectId: main.objectId }], id, project);
  await git.createPullRequest({ title: "Release", sourceRefName: "refs/heads/topic", targetRefName: "refs/heads/release" }, id, project);
  const set = await git.updatePullRequest({ completionOptions: { deleteSourceBranch: true }, autoCompleteSetBy: { id: created.createdBy.id } }, id, pullRequestId, project);
  assert.equal(set.status, PullRequestStatus.Active);
  await assert.rejects(vote("reviewer-one", 10), { statusCode: 501 });
  const unchanged = await git.getPullRequest(id, pullRequestId, project);
  assert.deepEqual([unchanged.status, unchanged.reviewers.find(({ id }) => id === "reviewer-one").vote], [PullRequestStatus.Active, 0]);
  assert.deepEqual((await git.getRefs(id, project, "heads/main"))[0].objectId, main.objectId);
  assert.equal((await git.getRefs(id, project, "heads/topic")).length, 1);
});

test("auto-complete that rebases the source branch records its new iteration", { timeout: 30000 }, async t => {
  const { git, project, created, id, pullRequestId } = await createdPullRequest(t);
  const [main] = await git.getRefs(id, project, "heads/main");
  await git.createPush(push("refs/heads/main", main.objectId, "Add notes", "/NOTES.md", "Notes\n"), id, project);
  const completed = await git.updatePullRequest({
    completionOptions: { mergeStrategy: GitPullRequestMergeStrategy.Rebase },
    autoCompleteSetBy: { id: created.createdBy.id },
  }, id, pullRequestId, project);
  const [topic] = await git.getRefs(id, project, "heads/topic");
  const iterations = await git.getPullRequestIterations(id, pullRequestId, project);
  assert.deepEqual([completed.status, iterations.length, iterations.at(-1).sourceRefCommit.commitId],
    [PullRequestStatus.Completed, 2, topic.objectId]);
});

test("a status policy that resets on source updates counts only the statuses of the latest iteration", { timeout: 30000 }, async t => {
  const { git, policy, project, id, pullRequestId, evaluations, post } = await createdPullRequest(t);
  const { Queued, Approved, NotApplicable } = PolicyEvaluationStatus;
  const reset = settings => ({ ...check, isBlocking: true, settings: { ...check.settings, ...settings, invalidateOnSourceUpdate: true } });
  const build = await policy.createPolicyConfiguration(reset({}), project);
  const docs = await policy.createPolicyConfiguration(reset({ statusName: "docs", policyApplicability: 1 }), project);
  const lint = await policy.createPolicyConfiguration({ ...check, settings: { ...check.settings, statusName: "lint" } }, project);
  assert.equal(build.settings.invalidateOnSourceUpdate, true);
  const states = async () => (await evaluations(true)).map(({ configuration, status }) => [configuration.id, status]);
  const bound = (iterationId, name = "build") => git.createPullRequestStatus(
    { state: GitStatusState.Succeeded, context: { name, genre: "ci" }, iterationId }, id, pullRequestId, project);
  const update = async n => {
    const [topic] = await git.getRefs(id, project, "heads/topic");
    await git.createPush(push("refs/heads/topic", topic.objectId, `Update ${n}`, `/update-${n}.md`, "Update\n"), id, project);
  };
  assert.deepEqual(await states(), [[build.id, Queued], [docs.id, NotApplicable], [lint.id, Queued]]);

  await bound(1);
  await post(GitStatusState.Succeeded, "docs");
  await post(GitStatusState.Succeeded, "lint");
  assert.deepEqual(await states(), [[build.id, Approved], [docs.id, Approved], [lint.id, Approved]]);

  // A push records iteration 2: the statuses bound to iteration 1 or posted before it no longer count.
  await update(2);
  assert.equal((await git.getPullRequestIterations(id, pullRequestId, project)).length, 2);
  assert.deepEqual(await states(), [[build.id, Queued], [docs.id, Queued], [lint.id, Approved]]);
  await bound(1);
  assert.deepEqual(await states(), [[build.id, Queued], [docs.id, Queued], [lint.id, Approved]]);
  await bound(2);
  await post(GitStatusState.Succeeded, "docs");
  assert.deepEqual(await states(), [[build.id, Approved], [docs.id, Approved], [lint.id, Approved]]);

  await update(3);
  assert.deepEqual(await states(), [[build.id, Queued], [docs.id, Queued], [lint.id, Approved]]);
  await bound(3, "docs");
  await post(GitStatusState.Succeeded);
  assert.deepEqual(await states(), [[build.id, Approved], [docs.id, Approved], [lint.id, Approved]]);
});
