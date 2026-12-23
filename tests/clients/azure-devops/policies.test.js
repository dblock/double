import assert from "node:assert/strict";
import { test } from "node:test";
import { PullRequestStatus } from "azure-devops-node-api/interfaces/GitInterfaces.js";
import { client, createProject, createReviewWorkflow, instant, marker, start } from "./scenario-client.js";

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
    [{ ...check, settings: { ...check.settings, invalidateOnSourceUpdate: true } }, 501],
    [{ ...check, settings: { ...check.settings, filenamePatterns: ["/src/*"] } }, 501],
    [{ ...reviewers(), isEnterpriseManaged: true }, 501],
    [{ ...reviewers(), settings: { ...reviewers().settings, minimumApproverCount: 0 } }, 400],
    [{ ...reviewers(), settings: { ...reviewers().settings, scope: [] } }, 400],
    [{ ...reviewers(), settings: { ...reviewers().settings, scope: [{ ...scope[0], refName: "main" }] } }, 400],
    [{ ...check, settings: { ...check.settings, statusName: "" } }, 400],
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

test("a pull request that an enabled blocking configuration applies to isn't completed", { timeout: 30000 }, async t => {
  const { api, policy, project } = await setup(t);
  const { repository: { id }, pullRequestId } = await createReviewWorkflow(api, project, {
    repository: { name: "created" },
    pullRequest: { title: "Created", sourceRefName: "refs/heads/topic", targetRefName: "refs/heads/main",
      reviewers: [{ id: "reviewer-one", displayName: "Riley Reviewer", vote: 0 }] },
  });
  const git = await api.getGitApi();
  const blocking = { ...reviewers(), settings: { ...reviewers().settings, scope: [{ repositoryId: id, refName: "refs/heads/main", matchKind: "exact" }] } };
  const { id: configurationId } = await policy.createPolicyConfiguration(blocking, project);
  const commitId = (await git.getPullRequest(id, pullRequestId, project)).lastMergeSourceCommit.commitId;
  const complete = () => git.updatePullRequest({ status: PullRequestStatus.Completed, lastMergeSourceCommit: { commitId } }, id, pullRequestId, project);
  await assert.rejects(complete(), { statusCode: 501 });
  assert.equal((await git.getPullRequest(id, pullRequestId, project)).status, PullRequestStatus.Active);

  await policy.updatePolicyConfiguration({ ...blocking, isBlocking: false }, project, configurationId);
  assert.equal((await complete()).status, PullRequestStatus.Completed);
});
