import assert from "node:assert/strict";
import net from "node:net";
import { test } from "node:test";
import sdk from "azure-devops-node-api";
import { PullRequestStatus } from "azure-devops-node-api/interfaces/GitInterfaces.js";
import { client, createProject, createReviewWorkflow, marker, start } from "./scenario-client.js";

const demo = "10000000-0000-4000-8000-000000000001";
const other = "10000000-0000-4000-8000-000000000002";
const main = "refs/heads/main";
const name = "Review Sandbox";

function load(portal, project, repository, pullRequestId, status = "active", targetRefName = main) {
  const scenario = {
    actor: { id: "author-one", displayName: "Avery Author" },
    repository: { id: repository, name: `repository-${repository.at(-1)}` },
    pullRequest: {
      pullRequestId, title: `Change ${pullRequestId}`, status, targetRefName,
      sourceRefName: `refs/heads/topic-${pullRequestId}`, reviewers: [],
    },
  };
  return fetch(new URL(`api/management/devops/scenarios/fabrikam/${project}`, portal), {
    method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ scenario }),
  });
}

async function importPullRequest(...fixture) {
  const response = await load(...fixture);
  assert.equal(response.status, 200, await response.text());
}

// Imports fictional pull requests, so no Git repository is created through the API.
async function setup(t) {
  const { devOps, portal } = await start(t);
  const api = client(devOps);
  const project = await createProject(await api.getCoreApi(), name);
  await importPullRequest(portal, project, demo, 101);
  await importPullRequest(portal, project, demo, 102);
  await importPullRequest(portal, project, demo, 103);
  await importPullRequest(portal, project, demo, 104, "active", "refs/heads/release");
  await importPullRequest(portal, project, demo, 105, "completed");
  await importPullRequest(portal, project, demo, 106, "abandoned");
  await importPullRequest(portal, project, demo, 107, "active", "refs/heads/main-next");
  await importPullRequest(portal, project, other, 201);
  return { devOps, portal, project, git: await api.getGitApi() };
}

// Reads name the project, as a caller of the released client does.
const list = (git, targetRefName, skip, top, status = PullRequestStatus.Active) =>
  git.getPullRequests(demo, { status, targetRefName }, name, undefined, skip, top);
const connect = (devOps, handler) =>
  new sdk.WebApi(new URL("fabrikam/", devOps).href, handler, { allowRedirects: false, socketTimeout: 5000 });
const ids = items => items.map(item => item.pullRequestId).sort((a, b) => a - b);

test("the released client lists active pull requests on an exact target branch", { timeout: 30000 }, async t => {
  const { git } = await setup(t);
  // The client sends PullRequestStatus.Active as 1. The specification names the status "active".
  for (const status of [PullRequestStatus.Active, "active"]) {
    const listed = await list(git, main, undefined, undefined, status);
    assert.deepEqual(ids(listed), [101, 102, 103]);
    for (const item of listed) {
      assert.equal(item.status, PullRequestStatus.Active);
      assert.equal(item.targetRefName, main);
      assert.equal(item.repository.id, demo);
    }
  }
  assert.deepEqual(await list(git, "refs/heads/feature/none"), []);
  await assert.rejects(list(git, main, undefined, undefined, PullRequestStatus.Completed), { statusCode: 501 });
});

// The published contract states no page order, so this checks only that the pages add up.
test("the released client filters before it pages with $skip and $top", { timeout: 30000 }, async t => {
  const { git } = await setup(t);
  const pages = [];
  for (let skip = 0; skip < 4; skip += 1) pages.push(await list(git, main, skip, 1));
  assert.deepEqual(pages.map(page => page.length), [1, 1, 1, 0]);
  assert.deepEqual(ids(pages.flat()), [101, 102, 103]);
});

test("the released client reads a pull request by ID without its repository", { timeout: 30000 }, async t => {
  const { git } = await setup(t);
  for (const [id, repository] of [[101, demo], [201, other]]) {
    const read = await git.getPullRequestById(id, name);
    assert.equal(read.pullRequestId, id);
    assert.equal(read.status, PullRequestStatus.Active);
    assert.equal(read.targetRefName, main);
    assert.equal(read.repository.id, repository);
  }
});

// The Git specification writes `pullrequests` in these paths, and `pullRequests` in others.
test("pull request reads accept the specification's spelling of each path", { timeout: 30000 }, async t => {
  const { devOps } = await setup(t);
  const read = async path => {
    const response = await fetch(new URL(`fabrikam/${encodeURIComponent(name)}/_apis/git/${path}`, devOps), {
      headers: { authorization: `Bearer ${marker}`, accept: "application/json" },
    });
    assert.equal(response.status, 200, `${path}: ${response.status}`);
    return response.json();
  };
  const query = new URLSearchParams({ "searchCriteria.status": "active", "searchCriteria.targetRefName": main, "api-version": "7.1" });
  assert.deepEqual(ids((await read(`repositories/${demo}/pullrequests?${query}`)).value), [101, 102, 103]);
  assert.equal((await read("pullrequests/101?api-version=7.1")).pullRequestId, 101);
  assert.equal((await read(`repositories/${demo}/PULLREQUESTS/101?api-version=7.1`)).pullRequestId, 101);
});

test("the released client reads and lists an imported fixture's repositories by ID or name", { timeout: 30000 }, async t => {
  const { git, project } = await setup(t);
  for (const repository of [demo, "repository-1", "REPOSITORY-1"]) {
    const read = await git.getRepository(repository, name);
    assert.equal(read.id, demo);
    assert.equal(read.name, "repository-1");
    assert.equal(read.project.id, project);
    assert.match(read.url, new RegExp(`/_apis/git/repositories/${demo}$`));
  }
  const listed = await git.getRepositories(name);
  assert.deepEqual(listed.map(item => item.name).sort(), ["repository-1", "repository-2"]);
  assert.equal((await git.getPullRequests("repository-1", { status: PullRequestStatus.Active, targetRefName: main }, name)).length, 3);
  assert.equal(await git.getRepository("repository-9", name), null);
});

test("a fixture cannot reuse another repository's pull request ID", { timeout: 30000 }, async t => {
  const { git, project, portal } = await setup(t);
  const refused = await load(portal, project, other, 101);
  assert.equal(refused.status, 400);
  assert.match(await refused.text(), /Another repository of this organization holds pull request ID 101/);
  assert.equal((await git.getPullRequestById(101, name)).repository.id, demo);
});

// The double numbers pull requests created through the API within their repository.
test("a by-ID read of an ID that a created pull request shares is refused", { timeout: 30000 }, async t => {
  const { devOps, portal } = await start(t);
  const api = client(devOps);
  const project = await createProject(await api.getCoreApi(), name);
  await importPullRequest(portal, project, demo, 1);
  const created = await createReviewWorkflow(api, project, {
    repository: { name: "created" },
    pullRequest: { title: "Created", sourceRefName: "refs/heads/topic", targetRefName: main, reviewers: [{ id: "reviewer-one", displayName: "Riley Reviewer", vote: 0 }] },
  });
  assert.equal(created.pullRequestId, 1);
  const git = await api.getGitApi();
  await assert.rejects(git.getPullRequestById(1, name), /numbered within their repository/);
  assert.equal((await git.getPullRequest(created.repository.id, 1, name)).title, "Created");
});

test("project and Git operations take the marker as a Basic password", { timeout: 30000 }, async t => {
  const { devOps } = await setup(t);
  for (const [index, handler] of [sdk.getPersonalAccessTokenHandler(marker), sdk.getBasicHandler("dev", marker)].entries()) {
    const api = connect(devOps, handler);
    const git = await api.getGitApi();
    assert.deepEqual(ids(await list(git, main)), [101, 102, 103]);
    assert.equal((await git.getPullRequestById(101, name)).pullRequestId, 101);
    // One check guards every project and Git operation, so writes take the password too.
    const written = await createProject(await api.getCoreApi(), `Written ${index}`);
    assert.equal((await git.createRepository({ name: "written" }, written)).name, "written");
  }
  const wrong = connect(devOps, sdk.getPersonalAccessTokenHandler("another-token"));
  await assert.rejects(async () => (await wrong.getGitApi()).getPullRequestById(101, name), /fictional marker/);
});

test("pull request reads send traffic to the loopback listener only", { timeout: 30000 }, async t => {
  const { devOps } = await setup(t);
  const hosts = new Set();
  const socketConnect = net.Socket.prototype.connect;
  net.Socket.prototype.connect = function (...args) {
    const [target] = Array.isArray(args[0]) ? args[0] : args;
    hosts.add(typeof target === "object" ? target.host ?? target.path : args[1]);
    return socketConnect.apply(this, args);
  };
  t.after(() => { net.Socket.prototype.connect = socketConnect; });
  const git = await client(devOps).getGitApi();
  assert.deepEqual(ids(await list(git, main)), [101, 102, 103]);
  assert.equal((await git.getPullRequestById(101, name)).pullRequestId, 101);
  assert.deepEqual([...hosts], [new URL(devOps).hostname]);
});
