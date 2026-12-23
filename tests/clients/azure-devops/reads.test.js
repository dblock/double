import assert from "node:assert/strict";
import net from "node:net";
import { test } from "node:test";
import sdk from "azure-devops-node-api";
import { PullRequestStatus, PullRequestTimeRangeType } from "azure-devops-node-api/interfaces/GitInterfaces.js";
import { client, createProject, createReviewWorkflow, marker, push, setClock, start, zero } from "./scenario-client.js";

const demo = "10000000-0000-4000-8000-000000000001";
const other = "10000000-0000-4000-8000-000000000002";
const main = "refs/heads/main";
const name = "Review Sandbox";

function load(portal, project, repository, pullRequestId, status = "active", targetRefName = main, reviewers = []) {
  const scenario = {
    actor: { id: "author-one", displayName: "Avery Author" },
    repository: { id: repository, name: `repository-${repository.at(-1)}` },
    pullRequest: {
      pullRequestId, title: `Change ${pullRequestId}`, status, targetRefName,
      sourceRefName: `refs/heads/topic-${pullRequestId}`, reviewers,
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
});

// The client sends each PullRequestStatus as its number: 1 active, 2 abandoned, 3 completed, 4 all.
test("the released client lists a repository's pull requests by status, source branch and reviewer", { timeout: 30000 }, async t => {
  const { git, portal, project } = await setup(t);
  await importPullRequest(portal, project, demo, 108, "active", main, [{ id: "reviewer-one", displayName: "Riley Reviewer", vote: 0 }]);
  const search = criteria => git.getPullRequests(demo, criteria, name);
  assert.deepEqual(ids(await search({ status: PullRequestStatus.Completed })), [105]);
  assert.deepEqual(ids(await search({ status: PullRequestStatus.Abandoned })), [106]);
  assert.deepEqual(ids(await search({ status: PullRequestStatus.All })), [101, 102, 103, 104, 105, 106, 107, 108]);
  assert.deepEqual(ids(await search({ status: "all", targetRefName: main })), [101, 102, 103, 105, 106, 108]);
  assert.deepEqual(ids(await search({ status: PullRequestStatus.All, sourceRefName: "refs/heads/topic-105" })), [105]);
  assert.deepEqual(ids(await search({ status: PullRequestStatus.Active, reviewerId: "reviewer-one" })), [108]);
  assert.deepEqual(ids(await search({ status: PullRequestStatus.Active, targetRefName: main, includeLinks: false })), [101, 102, 103, 108]);
  await assert.rejects(search({ status: PullRequestStatus.Active, includeLinks: true }), { statusCode: 501 });
  await assert.rejects(search({ status: PullRequestStatus.NotSet }), { statusCode: 501 });
});

test("the released client lists a project's pull requests across repositories", { timeout: 30000 }, async t => {
  const { devOps, git, portal, project } = await setup(t);
  await importPullRequest(portal, project, other, 202, "active", main, [{ id: "reviewer-one", displayName: "Riley Reviewer", vote: 0 }]);
  const created = await createReviewWorkflow(client(devOps), project, {
    repository: { name: "created" },
    pullRequest: { title: "Created", sourceRefName: "refs/heads/topic", targetRefName: main, reviewers: [{ id: "reviewer-two", displayName: "Casey Reed", vote: 0 }] },
  });
  const search = (criteria, skip, top) => git.getPullRequestsByProject(name, criteria, undefined, skip, top);
  const active = await search({ status: PullRequestStatus.Active });
  // The Get Pull Requests By Project sample lists pull requests 22, 21 and 1, newest first.
  assert.deepEqual(active.map(item => item.pullRequestId), [202, 201, 107, 104, 103, 102, 101, 1]);
  assert.equal(active.find(item => item.pullRequestId === 1).repository.id, created.repository.id);
  assert.deepEqual(ids(await search({ status: PullRequestStatus.All })), [1, 101, 102, 103, 104, 105, 106, 107, 201, 202]);
  assert.deepEqual(ids(await search({ status: PullRequestStatus.Completed })), [105]);
  assert.deepEqual(ids(await search({ status: PullRequestStatus.Abandoned })), [106]);
  assert.deepEqual(ids(await search({ status: PullRequestStatus.Active, repositoryId: other })), [201, 202]);
  assert.deepEqual(ids(await search({ status: PullRequestStatus.Active, targetRefName: main })), [1, 101, 102, 103, 201, 202]);
  assert.deepEqual(ids(await search({ status: PullRequestStatus.Active, sourceRefName: "refs/heads/topic-102" })), [102]);
  assert.deepEqual(ids(await search({ status: PullRequestStatus.Active, reviewerId: "reviewer-one" })), [202]);
  assert.deepEqual(ids(await search({ status: PullRequestStatus.Active, repositoryId: demo, includeLinks: false })), [101, 102, 103, 104, 107]);
  assert.deepEqual(ids(await git.getPullRequestsByProject(project, { status: PullRequestStatus.Active, repositoryId: other })), [201, 202]);
  const pages = [];
  for (let skip = 0; skip < 9; skip += 2) pages.push(await search({ status: PullRequestStatus.Active }, skip, 2));
  assert.deepEqual(pages.map(page => page.length), [2, 2, 2, 2, 0]);
  assert.deepEqual(pages.flat().map(item => item.pullRequestId), active.map(item => item.pullRequestId));
  // The reference types repositoryId as a GUID, so a repository name is refused rather than matching nothing.
  await assert.rejects(search({ status: PullRequestStatus.Active, repositoryId: "repository-1" }), { statusCode: 400 });
  // .NET reads a GUID in braces or parentheses or without hyphens too; the double serves only the hyphenated form.
  for (const spelling of [`{${demo}}`, `(${demo})`, demo.replaceAll("-", "")]) {
    await assert.rejects(search({ status: PullRequestStatus.Active, repositoryId: spelling }), { statusCode: 501 }, spelling);
  }
  await assert.rejects(search({ status: PullRequestStatus.Active, repositoryId: `{${demo})` }), { statusCode: 400 });
  await assert.rejects(search({ status: PullRequestStatus.Active, includeLinks: true }), { statusCode: 501 });
  await assert.rejects(search({}), { statusCode: 501 });
  assert.equal(await git.getPullRequestsByProject("Missing Project", { status: PullRequestStatus.Active }), null);
});

// The references filter pull requests "created/closed after" minTime and "before" maxTime, by creation unless
// queryTimeRangeType says closed. The released client sends each Date as its UTC string, and the range type as a number.
test("the released client lists pull requests created or closed in a time range", { timeout: 30000 }, async t => {
  const { devOps, portal } = await start(t);
  const api = client(devOps);
  const project = await createProject(await api.getCoreApi(), name);
  await importPullRequest(portal, project, demo, 101);
  const git = await api.getGitApi();
  const repository = await git.createRepository({ name: "timed" }, project);
  const initial = await git.createPush(push(main, zero, "Start", "/README.md", "Start\n"), repository.id, project);
  const base = initial.commits[0].commitId;
  const times = ["2030-01-01T00:00:00Z", "2030-01-02T00:00:00Z", "2030-01-03T00:00:00Z", "2030-01-04T00:00:00Z"];
  const created = [];
  for (const [index, time] of times.slice(0, 3).entries()) {
    const sourceRefName = `refs/heads/topic-${index}`;
    await git.createPush(push(sourceRefName, base, `Change ${index}`, "/README.md", `Change ${index}\n`, 2), repository.id, project);
    await setClock(portal, time);
    const pr = await git.createPullRequest({ title: `Timed ${index}`, sourceRefName, targetRefName: main }, repository.id, project);
    assert.equal(pr.creationDate.toISOString(), new Date(time).toISOString());
    created.push(pr.pullRequestId);
  }
  await setClock(portal, times[3]);
  const abandoned = await git.updatePullRequest({ status: PullRequestStatus.Abandoned }, repository.id, created[0], project);
  assert.equal(abandoned.closedDate.toISOString(), new Date(times[3]).toISOString());

  const search = criteria => git.getPullRequestsByProject(project, { status: PullRequestStatus.All, ...criteria });
  const at = index => new Date(times[index]);
  assert.deepEqual(ids(await search({})), [...created, 101]);
  assert.deepEqual(ids(await search({ minTime: at(0) })), created.slice(1));
  assert.deepEqual(ids(await search({ minTime: at(0), queryTimeRangeType: PullRequestTimeRangeType.Created })), created.slice(1));
  assert.deepEqual(ids(await search({ maxTime: at(2) })), created.slice(0, 2));
  assert.deepEqual(ids(await search({ minTime: at(0), maxTime: at(2) })), [created[1]]);
  assert.deepEqual(ids(await search({ minTime: at(2), queryTimeRangeType: PullRequestTimeRangeType.Closed })), [created[0]]);
  assert.deepEqual(ids(await search({ maxTime: at(3), queryTimeRangeType: PullRequestTimeRangeType.Closed })), []);
  assert.deepEqual(ids(await search({ queryTimeRangeType: PullRequestTimeRangeType.Closed })), [...created, 101]);
  const byRepository = await git.getPullRequests(repository.id, { status: PullRequestStatus.Active, minTime: at(1) }, project);
  assert.deepEqual(ids(byRepository), [created[2]]);

  // The specification types both times as date-time, so RFC 3339 text and the range type's name work too.
  const raw = query => git.rest.get(new URL(
    `fabrikam/${project}/_apis/git/pullrequests?searchCriteria.status=all&${query}&api-version=7.1`, devOps,
  ).href).catch(error => error);
  const listed = await raw("searchCriteria.minTime=2030-01-02T00:00:00Z&searchCriteria.queryTimeRangeType=created");
  assert.deepEqual(ids(listed.result.value), [created[2]]);
  assert.deepEqual(ids((await raw("searchCriteria.maxTime=2030-01-05T00:00:00Z&searchCriteria.queryTimeRangeType=closed")).result.value), [created[0]]);
  for (const query of ["searchCriteria.minTime=yesterday", "searchCriteria.maxTime=2030-01-05T00:00:00Z&searchCriteria.queryTimeRangeType=merged"]) {
    assert.equal((await raw(query)).statusCode, 501, query);
  }
});

// Get Pull Requests and Get Pull Requests By Project: the description "will be truncated up to 400 symbols in the result".
test("the released client reads a listed pull request's description truncated to 400 characters", { timeout: 30000 }, async t => {
  const { devOps } = await start(t);
  const api = client(devOps);
  const project = await createProject(await api.getCoreApi(), name);
  const description = `${"\u00e9".repeat(10)}${"x".repeat(440)}`;
  const created = await createReviewWorkflow(api, project, {
    repository: { name: "described" },
    pullRequest: { title: "Described", description, sourceRefName: "refs/heads/topic", targetRefName: main, reviewers: [{ id: "reviewer-one", displayName: "Riley Reviewer", vote: 0 }] },
  });
  assert.equal(created.description, description);
  const git = await api.getGitApi();
  const criteria = { status: PullRequestStatus.Active };
  const [byRepository] = await git.getPullRequests(created.repository.id, criteria, project);
  assert.equal(byRepository.description, description.slice(0, 400));
  const [byProject] = await git.getPullRequestsByProject(project, criteria);
  assert.equal(byProject.description, description.slice(0, 400));
  assert.equal((await git.getPullRequest(created.repository.id, created.pullRequestId, project)).description, description);
});

// The Get Pull Requests sample lists pull requests 22, 21 and 1, newest first.
test("the released client filters before it pages with $skip and $top", { timeout: 30000 }, async t => {
  const { git } = await setup(t);
  const pages = [];
  for (let skip = 0; skip < 4; skip += 1) pages.push(await list(git, main, skip, 1));
  assert.deepEqual(pages.map(page => page.length), [1, 1, 1, 0]);
  assert.deepEqual(pages.flat().map(item => item.pullRequestId), [103, 102, 101]);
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
