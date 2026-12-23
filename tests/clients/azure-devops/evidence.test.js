import assert from "node:assert/strict";
import net from "node:net";
import { test } from "node:test";
import sdk from "azure-devops-node-api";
import { GitPullRequestMergeStrategy, GitStatusState, PullRequestAsyncStatus, PullRequestStatus } from "azure-devops-node-api/interfaces/GitInterfaces.js";
import { PolicyEvaluationStatus } from "azure-devops-node-api/interfaces/PolicyInterfaces.js";
import { client, createProject, createReviewWorkflow, instant, marker, start } from "./scenario-client.js";

const repository = "10000000-0000-4000-8000-000000000001";
const approved = "30000000-0000-4000-8000-000000000001";
const skipped = "30000000-0000-4000-8000-000000000002";
const first = "1".repeat(40);
const second = "2".repeat(40);
const context = { name: "build", genre: "ci" };
const name = "Review Sandbox";

const evidence = {
  iterations: [
    { id: 1, sourceRefCommit: { commitId: first } },
    { id: 2, sourceRefCommit: { commitId: second } },
  ],
  statuses: [
    { iterationId: 1, state: "succeeded", context },
    { iterationId: 2, state: "pending", context },
  ],
  policyEvaluations: [
    { evaluationId: approved, status: "approved" },
    { evaluationId: skipped, status: "notApplicable" },
  ],
};

const scenario = (seeded = evidence, pullRequestId = 101) => ({
  actor: { id: "author-one", displayName: "Avery Author" },
  repository: { id: repository, name: "evidence-demo" },
  pullRequest: {
    pullRequestId, title: `Change ${pullRequestId}`, status: "active", targetRefName: "refs/heads/main",
    sourceRefName: "refs/heads/topic", reviewers: [],
  },
  ...seeded,
});

async function setup(t, pullRequestId = 101, options = {}) {
  const { devOps, portal } = await start(t, options);
  const api = client(devOps);
  const project = await createProject(await api.getCoreApi(), name);
  const management = `api/management/devops/scenarios/fabrikam/${project}`;
  const load = document => fetch(new URL(management, portal), {
    method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ scenario: document }),
  });
  const response = await load(scenario(evidence, pullRequestId));
  assert.equal(response.status, 200, await response.text());
  const exported = async () => (await fetch(new URL(`${management}/${repository}/101`, portal))).json();
  const artifact = `vstfs:///CodeReview/CodeReviewId/${project}/${pullRequestId}`;
  return { devOps, portal, api, project, load, exported, artifact };
}

const connect = (devOps, handler) =>
  new sdk.WebApi(new URL("fabrikam/", devOps).href, handler, { allowRedirects: false, socketTimeout: 5000 });
const passwords = () => [sdk.getPersonalAccessTokenHandler(marker), sdk.getBasicHandler("dev", marker)];

// Reads name the project, as a caller of the released client does.
async function checkGitEvidence(git) {
  const iterations = await git.getPullRequestIterations(repository, 101, name, false);
  assert.deepEqual(iterations.map(({ id, sourceRefCommit }) => [id, sourceRefCommit.commitId]), [[1, first], [2, second]]);
  assert.deepEqual(await git.getPullRequestIteration(repository, 101, 2, name), iterations[1]);
  const statuses = await git.getPullRequestStatuses(repository, 101, name);
  assert.deepEqual(
    statuses.map(({ id, iterationId, state, context }) => [id, iterationId, state, context]),
    [[1, 1, GitStatusState.Succeeded, context], [2, 2, GitStatusState.Pending, context]],
  );
  return { iterations, statuses };
}

test("the released client tells the current check from a stale one", { timeout: 30000 }, async t => {
  const { api } = await setup(t);
  const git = await api.getGitApi();
  const { iterations, statuses } = await checkGitEvidence(git);
  const current = Math.max(...iterations.map(({ id }) => id));
  assert.deepEqual(statuses.filter(status => status.iterationId === current).map(({ state }) => state), [GitStatusState.Pending]);
  await assert.rejects(git.getPullRequestIterations(repository, 101, name, true), { statusCode: 501 });
});

test("evidence reads take the marker as a Basic password", { timeout: 30000 }, async t => {
  const { devOps, artifact } = await setup(t);
  for (const handler of passwords()) {
    const api = connect(devOps, handler);
    await checkGitEvidence(await api.getGitApi());
    const records = await (await api.getPolicyApi()).getPolicyEvaluations(name, artifact);
    assert.deepEqual(records.map(record => record.evaluationId), [approved]);
  }
});

test("evidence reads send traffic to the loopback listener only", { timeout: 30000 }, async t => {
  const { devOps, artifact } = await setup(t);
  const hosts = new Set();
  const socketConnect = net.Socket.prototype.connect;
  net.Socket.prototype.connect = function (...args) {
    const [target] = Array.isArray(args[0]) ? args[0] : args;
    hosts.add(typeof target === "object" ? target.host ?? target.path : args[1]);
    return socketConnect.apply(this, args);
  };
  t.after(() => { net.Socket.prototype.connect = socketConnect; });
  const api = client(devOps);
  await checkGitEvidence(await api.getGitApi());
  await (await api.getPolicyApi()).getPolicyEvaluations(name, artifact);
  assert.deepEqual([...hosts], [new URL(devOps).hostname]);
});

test("the released client lists the policy evaluations on one pull request", { timeout: 30000 }, async t => {
  const { api, artifact, load } = await setup(t);
  const running = { evaluationId: "30000000-0000-4000-8000-000000000003", status: "running" };
  assert.equal((await load(scenario({ policyEvaluations: [running] }, 102))).status, 200);
  const policy = await api.getPolicyApi();
  // Configurations don't evaluate an imported pull request, which keeps its seeded records.
  await policy.createPolicyConfiguration({
    isEnabled: true, isBlocking: true, type: { id: "fa4e907d-c16b-4a4c-9dfa-4906e5d171dd" },
    settings: { minimumApproverCount: 1, scope: [{ repositoryId: repository, refName: "refs/heads/main", matchKind: "exact" }] },
  }, name);
  const applicable = await policy.getPolicyEvaluations(name, artifact);
  assert.deepEqual(applicable.map(record => [record.evaluationId, record.status, record.artifactId]),
    [[approved, PolicyEvaluationStatus.Approved, artifact]]);
  const all = await policy.getPolicyEvaluations(name, artifact, true);
  assert.deepEqual(all.map(record => record.evaluationId), [approved, skipped]);
  // An artifact that names no local pull request has no records.
  assert.deepEqual(await policy.getPolicyEvaluations(name, artifact.replace(/101$/, "999")), []);
  await assert.rejects(policy.getPolicyEvaluations(name, artifact, false, 1), { statusCode: 501 });
});

test("policy evaluation requests outside the served shape are refused", { timeout: 30000 }, async t => {
  const { devOps, api, project, artifact } = await setup(t);
  const route = new URL(`fabrikam/${project}/_apis/policy/evaluations`, devOps);
  await assert.rejects(api.rest.get(`${route}?api-version=7.1-preview.1`), { statusCode: 501 });
  const url = new URL(`fabrikam/${project}/_apis/policy/evaluations`, devOps);
  url.searchParams.set("artifactId", artifact);
  assert.equal((await api.rest.get(`${url}&api-version=7.1-preview.1`)).result.count, 1);
  await assert.rejects(api.rest.get(`${url}&includeNotApplicable=maybe&api-version=7.1-preview.1`), { statusCode: 501 });
  await assert.rejects(api.rest.get(`${url}&api-version=7.1`), { statusCode: 501 });
});

// The released client resolves a 404 to null instead of throwing.
test("reads of an unknown pull request ID return nothing", { timeout: 30000 }, async t => {
  const { api } = await setup(t);
  const git = await api.getGitApi();
  assert.equal(await git.getPullRequest(repository, 999, name), null);
  assert.equal(await git.getPullRequestById(999, name), null);
  assert.equal(await git.getPullRequestStatuses(repository, 999, name), null);
  assert.equal(await git.getPullRequestIterations(repository, 999, name, false), null);
});

// The double numbers pull requests created through the API within their repository.
test("a created pull request that shares an imported ID never borrows its evidence", { timeout: 30000 }, async t => {
  const { api, project, artifact } = await setup(t, 1);
  const created = await createReviewWorkflow(api, project, {
    repository: { name: "created" },
    pullRequest: {
      title: "Created", sourceRefName: "refs/heads/topic", targetRefName: "refs/heads/main",
      reviewers: [{ id: "reviewer-one", displayName: "Riley Reviewer", vote: 0 }],
    },
  });
  assert.equal(created.pullRequestId, 1);
  const git = await api.getGitApi();
  await assert.rejects((await api.getPolicyApi()).getPolicyEvaluations(name, artifact), { statusCode: 501 });
  assert.deepEqual((await git.getPullRequestIterations(created.repository.id, 1, name, false)).map(iteration => iteration.id), [1]);
  assert.deepEqual(await git.getPullRequestStatuses(created.repository.id, 1, name), []);
  assert.equal((await git.getPullRequestIterations(repository, 1, name, false)).length, 2);
});

test("seeded evidence exports unchanged and invalid evidence is refused", { timeout: 30000 }, async t => {
  const { load, exported } = await setup(t);
  const document = (await exported()).scenario;
  for (const field of Object.keys(evidence)) assert.deepEqual(document[field], evidence[field]);
  assert.equal((await load(document)).status, 200);
  const iteration = evidence.iterations[0];
  const invalid = [
    { iterations: [iteration, iteration] },
    { iterations: [{ id: 1, sourceRefCommit: { commitId: "short" } }] },
    { statuses: [{ iterationId: 1, state: "succeeded", context }] },
    { iterations: [iteration], statuses: [{ iterationId: 1, state: "passed", context }] },
    { policyEvaluations: [{ evaluationId: approved, status: "done" }] },
    { policyEvaluations: [{ evaluationId: approved, status: "approved", extra: true }] },
  ];
  for (const seeded of invalid) assert.equal((await load(scenario(seeded))).status, 400, JSON.stringify(seeded));
  assert.deepEqual((await exported()).scenario, document);
});

test("the released client reads the details a fixture seeds for a pull request, its statuses and policies", { timeout: 30000 }, async t => {
  const { api, project, load, exported, portal } = await setup(t);
  const author = { id: "author-one", displayName: "Avery Author" };
  const required = { id: "reviewer-one", displayName: "Riley Reviewer", vote: 0, isRequired: true };
  const configuration = {
    id: 7, isEnabled: true, isBlocking: true,
    type: { id: "fa4e907d-c16b-4a4c-9dfa-4906e5d171dd", displayName: "Minimum number of reviewers" },
    settings: { minimumApproverCount: 1 },
  };
  const detailed = scenario({
    iterations: [{ id: 1, sourceRefCommit: { commitId: first } }],
    statuses: [{
      iterationId: 1, state: "failed", context, description: "Build failed",
      targetUrl: "https://ci.example.test/runs/1", createdBy: author, creationDate: "2030-01-02T03:04:05Z",
    }],
    policyEvaluations: [{ evaluationId: approved, status: "rejected", configuration, context: { buildId: 1 } }],
  }, 102);
  Object.assign(detailed.pullRequest, {
    reviewers: [required], isDraft: true, labels: [{ name: "ready" }],
    lastMergeSourceCommit: { commitId: first }, lastMergeTargetCommit: { commitId: second },
    autoCompleteSetBy: author, completionOptions: { mergeStrategy: "squash", deleteSourceBranch: true },
  });
  assert.equal((await load(detailed)).status, 200);

  const git = await api.getGitApi();
  const read = await git.getPullRequestById(102, name);
  assert.equal(read.isDraft, true);
  assert.deepEqual(read.labels, [{ name: "ready", active: true }]);
  assert.equal(read.lastMergeSourceCommit.commitId, first);
  assert.equal(read.lastMergeTargetCommit.commitId, second);
  assert.equal(read.reviewers[0].isRequired, true);
  assert.equal(read.autoCompleteSetBy.displayName, author.displayName);
  assert.equal(read.completionOptions.mergeStrategy, GitPullRequestMergeStrategy.Squash);
  assert.equal(read.completionOptions.deleteSourceBranch, true);
  const [status] = await git.getPullRequestStatuses(repository, 102, name);
  assert.equal(status.description, "Build failed");
  assert.equal(status.targetUrl, "https://ci.example.test/runs/1");
  assert.equal(status.createdBy.id, author.id);
  assert.equal(status.creationDate.toISOString(), "2030-01-02T03:04:05.000Z");
  const [evaluation] = await (await api.getPolicyApi()).getPolicyEvaluations(name, `vstfs:///CodeReview/CodeReviewId/${project}/102`);
  assert.equal(evaluation.status, PolicyEvaluationStatus.Rejected);
  assert.equal(evaluation.configuration.isBlocking, true);
  assert.equal(evaluation.configuration.type.displayName, configuration.type.displayName);
  assert.deepEqual(evaluation.configuration.settings, configuration.settings);
  assert.deepEqual(evaluation.context, { buildId: 1 });
  const plain = await git.getPullRequestById(101, name);
  for (const field of ["isDraft", "labels", "lastMergeSourceCommit", "autoCompleteSetBy", "completionOptions"]) assert.equal(field in plain, false, field);

  const management = `api/management/devops/scenarios/fabrikam/${project}`;
  const shown = (await (await fetch(new URL(`${management}/${repository}/102`, portal))).json()).scenario;
  assert.deepEqual(shown.pullRequest.labels, read.labels);
  assert.equal(shown.pullRequest.completionOptions.mergeStrategy, "squash");
  assert.equal((await load(shown)).status, 200);
  assert.deepEqual((await (await fetch(new URL(`${management}/${repository}/102`, portal))).json()).scenario, shown);
  const invalid = [
    { statuses: [{ ...detailed.statuses[0], targetUrl: "ftp://ci.example.test/1" }] },
    { statuses: [{ ...detailed.statuses[0], creationDate: "yesterday" }] },
    { statuses: [{ ...detailed.statuses[0], createdBy: { id: "", displayName: "" } }] },
    { policyEvaluations: [{ evaluationId: approved, status: "approved", configuration: { ...configuration, id: 0 } }] },
  ];
  for (const seeded of invalid) {
    assert.equal((await load(scenario({ iterations: detailed.iterations, ...seeded }, 103))).status, 400, JSON.stringify(seeded));
  }
  for (const pullRequest of [{ completionOptions: { mergeStrategy: "fastForward" } }, { labels: [{ name: "ready", color: "red" }] }]) {
    const document = scenario({}, 103);
    Object.assign(document.pullRequest, pullRequest);
    assert.equal((await load(document)).status, 400, JSON.stringify(pullRequest));
  }
  assert.equal("isDraft" in (await exported()).scenario.pullRequest, false);
});

// Sends one request outside the released client, to read a status code the client turns into null or to
// choose an API version.
const send = (devOps, project, suffix, method, body, version = "7.1", pullRequestId = 101) => fetch(
  new URL(`fabrikam/${project}/_apis/git/repositories/${repository}/pullRequests/${pullRequestId}${suffix}?api-version=${version}`, devOps),
  { method, headers: { authorization: `Bearer ${marker}`, "content-type": "application/json" }, body: body && JSON.stringify(body) },
);

test("the released client adds, lists and removes pull request labels", { timeout: 30000 }, async t => {
  const { devOps, api, project, exported } = await setup(t);
  const git = await api.getGitApi();
  assert.deepEqual(await git.getPullRequestLabels(repository, 101, name), []);
  assert.deepEqual(await git.createPullRequestLabel({ name: "Needs Review" }, repository, 101, name), { name: "Needs Review", active: true });
  // A name that matches without ASCII case returns the label the pull request already has.
  assert.deepEqual(await git.createPullRequestLabel({ name: "needs review" }, repository, 101, name), { name: "Needs Review", active: true });
  await git.createPullRequestLabel({ name: "ready" }, repository, 101, name);
  assert.deepEqual((await git.getPullRequestLabels(repository, 101, name)).map(label => label.name), ["Needs Review", "ready"]);
  assert.deepEqual((await git.getPullRequestById(101, name)).labels.map(label => label.name), ["Needs Review", "ready"]);
  assert.deepEqual((await exported()).scenario.pullRequest.labels, [{ name: "Needs Review", active: true }, { name: "ready", active: true }]);

  await git.deletePullRequestLabels(repository, 101, "NEEDS REVIEW", name);
  assert.deepEqual(await git.getPullRequestLabels(repository, 101, name), [{ name: "ready", active: true }]);
  assert.equal((await send(devOps, project, "/labels/needs%20review", "DELETE")).status, 404);
  await git.deletePullRequestLabels(repository, 101, "ready", name);
  assert.deepEqual(await git.getPullRequestLabels(repository, 101, name), []);
  assert.equal("labels" in (await exported()).scenario.pullRequest, false);

  assert.equal((await send(devOps, project, "/labels", "POST", { name: "" })).status, 400);
  assert.equal((await send(devOps, project, "/labels", "POST", { name: "ready", active: false })).status, 501);
});

test("the released client adds and removes labels on completed and abandoned pull requests", { timeout: 30000 }, async t => {
  const { devOps, api, project, load } = await setup(t);
  for (const [number, status] of [[102, "completed"], [103, "abandoned"]]) {
    const document = scenario(evidence, number);
    Object.assign(document.pullRequest, { status, labels: [{ name: "ready" }] });
    assert.equal((await load(document)).status, 200);
  }
  const git = await api.getGitApi();
  for (const [number, status] of [[102, PullRequestStatus.Completed], [103, PullRequestStatus.Abandoned]]) {
    assert.deepEqual(await git.createPullRequestLabel({ name: "late" }, repository, number, name), { name: "late", active: true });
    assert.deepEqual(await git.getPullRequestLabels(repository, number, name), [{ name: "ready", active: true }, { name: "late", active: true }]);
    await git.deletePullRequestLabels(repository, number, "READY", name);
    const pullRequest = await git.getPullRequestById(number, name);
    assert.deepEqual([pullRequest.status, pullRequest.labels], [status, [{ name: "late", active: true }]]);
    // Removing an absent label returns 404, which the released client returns as null.
    assert.equal((await send(devOps, project, "/labels/ready", "DELETE", undefined, "7.1", number)).status, 404);
    // Other writes to an inactive pull request return 409.
    await assert.rejects(git.createPullRequestStatus({ state: GitStatusState.Succeeded, context }, repository, number, name), { statusCode: 409 });
  }
});

test("the released client posts and removes pull request statuses", { timeout: 30000 }, async t => {
  const { devOps, api, project, load, exported } = await setup(t, 101, { clockInstant: instant });
  const git = await api.getGitApi();
  const lint = { name: "lint", genre: "ci" };
  const posted = await git.createPullRequestStatus({
    state: GitStatusState.Failed, description: "Lint failed", targetUrl: "https://ci.example.test/runs/3",
    iterationId: 2, context: lint,
  }, repository, 101, name);
  assert.deepEqual(
    [posted.id, posted.iterationId, posted.state, posted.description, posted.targetUrl, posted.context, posted.createdBy.id],
    [3, 2, GitStatusState.Failed, "Lint failed", "https://ci.example.test/runs/3", lint, "author-one"],
  );
  assert.equal(posted.creationDate.toISOString(), "2030-01-02T03:04:05.000Z");
  assert.equal(posted.updatedDate.toISOString(), "2030-01-02T03:04:05.000Z");
  const whole = await git.createPullRequestStatus({ state: "succeeded", context: { name: "review" } }, repository, 101, name);
  assert.deepEqual([whole.id, "iterationId" in whole, whole.state], [4, false, GitStatusState.Succeeded]);
  assert.deepEqual((await git.getPullRequestStatuses(repository, 101, name)).map(({ id }) => id), [1, 2, 3, 4]);

  const preview = await send(devOps, project, "/statuses", "POST", { state: "pending", context: lint }, "7.2-preview.2");
  assert.equal(preview.status, 200, await preview.clone().text());
  assert.equal((await preview.json()).id, 5);
  for (const [body, status] of [
    [{ state: "pending", iterationId: 9, context: lint }, 400],
    [{ state: "passed", context: lint }, 400],
    [{ state: "pending", context: { name: "" } }, 400],
    [{ state: "pending", context: lint, targetUrl: "ftp://ci.example.test/1" }, 400],
    [{ context: lint }, 400],
    [{ state: "pending" }, 400],
    [{ state: "pending", context: { name: 7 } }, 400],
    [{ state: "pending", context: lint, description: 7 }, 400],
    [{ state: "pending", context: lint, properties: { weight: 1 } }, 501],
    [{ state: "pending", context: { ...lint, weight: 1 } }, 501],
  ]) assert.equal((await send(devOps, project, "/statuses", "POST", body)).status, status, JSON.stringify(body));

  // An unknown status ID removes nothing.
  const unknown = await send(devOps, project, "/statuses", "PATCH", [{ op: "remove", path: "/1" }, { op: "remove", path: "/9" }]);
  assert.equal(unknown.status, 404);
  assert.equal((await send(devOps, project, "/statuses", "PATCH", [{ op: "replace", path: "/1", value: {} }])).status, 501);
  await git.updatePullRequestStatuses(null, [{ op: "remove", path: "/1" }, { op: "remove", path: "/3" }], repository, 101, name);
  const removed = await send(devOps, project, "/statuses", "PATCH", [{ op: "remove", path: "/5" }], "7.2-preview.2");
  assert.equal(removed.status, 204);
  assert.deepEqual((await git.getPullRequestStatuses(repository, 101, name)).map(({ id }) => id), [2, 4]);
  const listed = await send(devOps, project, "/statuses", "GET", undefined, "7.2-preview.2");
  assert.equal(listed.status, 200);
  assert.deepEqual((await listed.json()).value.map(({ id }) => id), [2, 4]);

  const document = (await exported()).scenario;
  assert.deepEqual(document.statuses.map(({ context, updatedDate }) => [context.name, updatedDate]),
    [["build", undefined], ["review", "2030-01-02T03:04:05Z"]]);
  document.pullRequest.pullRequestId = 104;
  assert.equal((await load(document)).status, 200);
  assert.deepEqual((await git.getPullRequestStatuses(repository, 104, name)).map(({ id, context }) => [id, context.name]),
    [[1, "build"], [2, "review"]]);
});

test("a pull request created through the API takes statuses for its iterations", { timeout: 30000 }, async t => {
  const { api, project } = await setup(t);
  const created = await createReviewWorkflow(api, project, {
    repository: { name: "created" },
    pullRequest: { title: "Created", sourceRefName: "refs/heads/topic", targetRefName: "refs/heads/main",
      reviewers: [{ id: "reviewer-one", displayName: "Riley Reviewer", vote: 0 }] },
  });
  const git = await api.getGitApi();
  const posted = await git.createPullRequestStatus({ state: "pending", context: { name: "build" } }, created.repository.id, created.pullRequestId, name);
  assert.deepEqual([posted.id, posted.state, "iterationId" in posted, posted.createdBy.id], [1, GitStatusState.Pending, false, created.createdBy.id]);
  // Creating the pull request records its first iteration, and only that one.
  const first = await git.createPullRequestStatus({ iterationId: 1, state: "succeeded", context: { name: "build" } }, created.repository.id, created.pullRequestId, name);
  assert.deepEqual([first.id, first.iterationId], [2, 1]);
  await assert.rejects(
    git.createPullRequestStatus({ iterationId: 2, state: "pending", context: { name: "build" } }, created.repository.id, created.pullRequestId, name),
    { statusCode: 400 },
  );
  assert.equal((await git.getPullRequestIterations(created.repository.id, created.pullRequestId, name)).length, 1);
  await git.updatePullRequestStatuses(null, [{ op: "remove", path: "/1" }, { op: "remove", path: "/2" }], created.repository.id, created.pullRequestId, name);
  assert.deepEqual(await git.getPullRequestStatuses(created.repository.id, created.pullRequestId, name), []);
});

test("the released client abandons and reactivates a pull request and records its completion details", { timeout: 30000 }, async t => {
  const { devOps, api, project, exported } = await setup(t, 101, { clockInstant: instant });
  const git = await api.getGitApi();
  const abandoned = await git.updatePullRequest({ status: PullRequestStatus.Abandoned }, repository, 101, name);
  assert.equal(abandoned.status, PullRequestStatus.Abandoned);
  assert.equal(abandoned.closedDate.toISOString(), "2030-01-02T03:04:05.000Z");
  await assert.rejects(git.createPullRequestStatus({ state: GitStatusState.Succeeded, context }, repository, 101, name), { statusCode: 409 });
  const reactivated = await git.updatePullRequest({ status: PullRequestStatus.Active }, repository, 101, name);
  assert.deepEqual([reactivated.status, "closedDate" in reactivated], [PullRequestStatus.Active, false]);

  for (const [body, status] of [
    [{ title: "Renamed" }, 501],
    [{ status: "all" }, 501],
    [{ status: "completed", lastMergeSourceCommit: { commitId: "short" } }, 400],
    [{ status: "completed", completionOptions: { mergeStrategy: "fastForward" } }, 400],
    [{ status: "completed", completionOptions: { bypassPolicy: true } }, 501],
    // Auto-complete needs a Git repository, which an imported pull request lacks.
    [{ autoCompleteSetBy: { id: "author-one" } }, 501],
    // The commit only checks a completion.
    [{ lastMergeSourceCommit: { commitId: second } }, 501],
    // An imported pull request has no Git repository to check the merge against.
    [{ status: "completed", lastMergeSourceCommit: { commitId: second } }, 501],
  ]) assert.equal((await send(devOps, project, "", "PATCH", body)).status, status, JSON.stringify(body));
  assert.equal((await git.getPullRequestById(101, name)).status, PullRequestStatus.Active);

  const preview = await send(devOps, project, "", "PATCH", { completionOptions: { deleteSourceBranch: false } }, "7.2-preview.2");
  assert.equal(preview.status, 200, await preview.clone().text());
  assert.deepEqual((await preview.json()).completionOptions, { deleteSourceBranch: false });
  const recorded = await git.updatePullRequest({
    completionOptions: { mergeStrategy: GitPullRequestMergeStrategy.Squash, deleteSourceBranch: true },
  }, repository, 101, name);
  assert.equal(recorded.status, PullRequestStatus.Active);
  assert.equal(recorded.completionOptions.mergeStrategy, GitPullRequestMergeStrategy.Squash);
  const document = (await exported()).scenario.pullRequest;
  assert.deepEqual(document.completionOptions, { mergeStrategy: "squash", deleteSourceBranch: true });
  assert.equal("lastMergeSourceCommit" in document, false);
});

test("the released client completes a pull request whose target branch contains its source commit", { timeout: 30000 }, async t => {
  const { api, project } = await setup(t, 101, { clockInstant: instant });
  const created = await createReviewWorkflow(api, project, {
    repository: { name: "created" },
    pullRequest: { title: "Created", sourceRefName: "refs/heads/topic", targetRefName: "refs/heads/main",
      reviewers: [{ id: "reviewer-one", displayName: "Riley Reviewer", vote: 0 }] },
  });
  const git = await api.getGitApi();
  const { repository: { id }, pullRequestId } = created;
  const heads = async () => Object.fromEntries((await git.getRefs(id, project, "heads/")).map(ref => [ref.name, ref.objectId]));
  const statusOf = async number => (await git.getPullRequest(id, number, project)).status;
  const before = await heads();
  const base = before["refs/heads/main"];
  const source = before["refs/heads/topic"];
  const deleting = commitId => ({
    status: PullRequestStatus.Completed, lastMergeSourceCommit: { commitId },
    completionOptions: { mergeStrategy: GitPullRequestMergeStrategy.NoFastForward, deleteSourceBranch: true },
  });
  assert.deepEqual(Object.keys(await heads()), ["refs/heads/main", "refs/heads/topic"]);

  // A completion never deletes the default branch.
  const [release] = await git.updateRefs([{ name: "refs/heads/release", oldObjectId: "0".repeat(40), newObjectId: base }], id, project);
  assert.equal(release.success, true);
  const fromMain = await git.createPullRequest({ title: "Release", sourceRefName: "refs/heads/main", targetRefName: "refs/heads/release" }, id, project);
  await assert.rejects(git.updatePullRequest(deleting(base), id, fromMain.pullRequestId, project),
    { statusCode: 501, message: "Deleting the repository's default branch is outside this Git scenario." });
  assert.equal(await statusOf(fromMain.pullRequestId), PullRequestStatus.Active);
  await git.updatePullRequest({ status: PullRequestStatus.Abandoned }, id, fromMain.pullRequestId, project);

  // A completion never deletes a branch that another active pull request names.
  const toRelease = await git.createPullRequest({ title: "Backport", sourceRefName: "refs/heads/topic", targetRefName: "refs/heads/release" }, id, project);
  const [moved] = await git.updateRefs([{ name: "refs/heads/main", oldObjectId: base, newObjectId: source }], id, project);
  assert.equal(moved.success, true);
  await assert.rejects(git.updatePullRequest(deleting(source), id, pullRequestId, project),
    { statusCode: 501, message: "Deleting a branch that an active pull request names as its source or target is outside this Git scenario." });
  assert.equal(await statusOf(pullRequestId), PullRequestStatus.Active);
  assert.deepEqual(await heads(), { "refs/heads/main": source, "refs/heads/release": base, "refs/heads/topic": source });

  // The source branch has moved past the commit the release branch contains, so it stays.
  const backported = await git.updatePullRequest(deleting(base), id, toRelease.pullRequestId, project);
  assert.equal(backported.status, PullRequestStatus.Completed);
  assert.equal(backported.lastMergeSourceCommit.commitId, source);
  assert.deepEqual(await heads(), { "refs/heads/main": source, "refs/heads/release": base, "refs/heads/topic": source });

  await git.createPullRequestLabel({ name: "ready" }, id, pullRequestId, project);
  const completed = await git.updatePullRequest(deleting(source), id, pullRequestId, project);
  assert.equal(completed.status, PullRequestStatus.Completed);
  assert.equal(completed.closedDate.toISOString(), "2030-01-02T03:04:05.000Z");
  assert.equal(completed.lastMergeSourceCommit.commitId, source);
  // Nothing merges, so the target head the completion found is also its merge commit.
  assert.equal(completed.mergeStatus, PullRequestAsyncStatus.Succeeded);
  assert.equal(completed.completionQueueTime.toISOString(), "2030-01-02T03:04:05.000Z");
  assert.equal(completed.lastMergeTargetCommit.commitId, source);
  assert.equal(completed.lastMergeCommit.commitId, source);
  assert.deepEqual(completed.labels, [{ name: "ready", active: true }]);
  assert.deepEqual(await heads(), { "refs/heads/main": source, "refs/heads/release": base });
  assert.deepEqual((await git.getPullRequests(id, { status: PullRequestStatus.Completed }, project)).map(pr => pr.pullRequestId),
    [toRelease.pullRequestId, pullRequestId]);
  await assert.rejects(git.updatePullRequest({ status: PullRequestStatus.Active }, id, pullRequestId, project), { statusCode: 409 });
  await git.createPullRequestLabel({ name: "merged" }, id, pullRequestId, project);
  await git.deletePullRequestLabels(id, pullRequestId, "ready", project);
  assert.deepEqual(await git.getPullRequestLabels(id, pullRequestId, project), [{ name: "merged", active: true }]);
});
