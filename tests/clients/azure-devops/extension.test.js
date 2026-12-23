import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { test } from "node:test";
import { promisify } from "node:util";
import gitTypes from "azure-devops-node-api/interfaces/GitInterfaces.js";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import { strToU8, zipSync } from "fflate";
import { chromium } from "playwright-core";
import { launchBrowser } from "../../../portal/browser.mjs";
import yauzl from "yauzl";
import { binary, client, createProject, createReviewWorkflow, instant, marker, start } from "./scenario-client.js";

const authorization = `Bearer ${marker}`;
const fixture = JSON.parse(await readFile(new URL("review-scenario.json", import.meta.url), "utf8"));
const repositoryId = fixture.repository.id;
const reviewerIds = fixture.pullRequest.reviewers.map(({ id }) => id);

async function seed(portal, organization, projectId, scenario) {
  const response = await fetch(new URL(`api/management/devops/scenarios/${organization}/${projectId}`, portal), {
    method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ scenario }),
  });
  assert.equal(response.status, 200, await response.text());
}

function originalAssets(archive, paths) {
  return new Promise((resolve, reject) => {
    yauzl.fromBuffer(archive, { lazyEntries: true }, (error, zip) => {
      if (error) return reject(error);
      const assets = new Map();
      const wanted = new Set(paths);
      const fail = (why) => { zip.close(); reject(why); };
      zip.on("error", fail);
      zip.on("end", () => {
        try { assert.equal(assets.size, wanted.size, "the package includes all expected assets"); resolve(assets); }
        catch (why) { reject(why); }
      });
      zip.on("entry", (entry) => {
        if (!wanted.has(entry.fileName)) return zip.readEntry();
        if (entry.uncompressedSize > 4 * 1024 * 1024) return fail(new Error("An original asset exceeds the local VSIX limit."));
        zip.openReadStream(entry, (why, stream) => {
          if (why) return fail(why);
          const chunks = [];
          stream.on("data", (chunk) => chunks.push(chunk));
          stream.on("error", fail);
          stream.on("end", () => { assets.set(entry.fileName, Buffer.concat(chunks)); zip.readEntry(); });
        });
      });
      zip.readEntry();
    });
  });
}

async function setup(t, { importFixture = false } = {}) {
  const organization = "fabrikam";
  const { portal, devOps } = await start(t, { clockInstant: instant });
  const api = client(devOps, organization);
  const core = await api.getCoreApi();
  const projectId = await createProject(core, "Review Sandbox");
  let review;
  if (importFixture) {
    await seed(portal, organization, projectId, fixture);
    review = { ...fixture.pullRequest, repository: fixture.repository, createdBy: fixture.actor };
  } else {
    review = await createReviewWorkflow(api, projectId, fixture);
  }
  const { pullRequestId, repository: { id }, createdBy: actor } = review;
  const root = new URL(`${organization}/${projectId}/_apis/git/repositories/${id}/pullRequests/${pullRequestId}`, devOps);
  const request = (suffix = "", method = "GET", body, query = "api-version=7.1") =>
    fetch(`${root}${suffix}?${query}`, {
      method, headers: { authorization, "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  return { portal, devOps, projectId, organization, request, core, git: await api.getGitApi(),
    root, api, actor, repositoryId: id, pullRequestId };
}

test("reviewer writes are stateful, scoped and reject invalid batches without partial mutation", { timeout: 30000 }, async (t) => {
  const { request, devOps, portal, projectId, core, git } = await setup(t, { importFixture: true });
  const before = await git.getPullRequest(repositoryId, 42, projectId);
  assert.equal(before.repository.id, repositoryId);
  assert.deepEqual(before.reviewers.map((reviewer) => reviewer.vote), [10, -5, 0]);
  assert.equal(await git.updatePullRequestReviewers([{ id: reviewerIds[0] }, { id: "missing" }], repositoryId, 42, projectId), null);
  assert.equal((await request("/reviewers", "PATCH", [{ id: reviewerIds[0] }, { id: "missing" }])).status, 404);
  assert.deepEqual(await git.getPullRequest(repositoryId, 42, projectId), before);
  await assert.rejects(git.updatePullRequestReviewers([{ id: reviewerIds[0], vote: 10 }], repositoryId, 42, projectId), { statusCode: 501 });
  assert.equal(await git.updatePullRequestReviewers(reviewerIds.slice(0, 2).map((id) => ({ id })), repositoryId, 42, projectId), null);
  const reset = await request("/reviewers", "PATCH", reviewerIds.slice(0, 2).map((id) => ({ id })));
  assert.equal(reset.status, 200);
  assert.equal(await reset.text(), "");
  const thread = await git.createThread({
    comments: [{ parentCommentId: 0, commentType: "text", content: `@<${reviewerIds[0]}> Please review this pull request again.` }],
    status: "closed",
  }, repositoryId, 42, projectId);
  assert.equal(thread.status, gitTypes.CommentThreadStatus.Closed);
  assert.equal(thread.comments[0].author.displayName, fixture.actor.displayName);
  assert.equal(thread.comments[0].publishedDate.toISOString(), "2030-01-02T03:04:05.000Z");
  await Promise.all(reviewerIds.slice(0, 2).map(async (id) => {
    assert.equal((await git.updatePullRequestReviewer({ isFlagged: true }, repositoryId, 42, id, projectId)).isFlagged, true);
  }));
  const after = await git.getPullRequest(repositoryId, 42, projectId);
  assert.deepEqual(after.reviewers.map(({ vote, isFlagged }) => [vote, isFlagged]), [[0, true], [0, true], [0, false]]);
  assert.deepEqual(await git.getThreads(repositoryId, 42, projectId), [thread]);
  const contextUrl = new URL(`api/devops/context/fabrikam/${projectId}/${repositoryId}/42`, portal);
  const context = await (await fetch(contextUrl)).json();
  assert.deepEqual(context.notifications, [{
    recipient: { id: reviewerIds[0], displayName: fixture.pullRequest.reviewers[0].displayName },
    threadId: 1, commentId: 1, createdDate: "2030-01-02T03:04:05Z",
  }]);
  await assert.rejects(git.createThread({
    comments: [{ parentCommentId: 0, commentType: "text", content: `@<${reviewerIds[0]}> @<unknown> Review.` }],
    status: "closed",
  }, repositoryId, 42, projectId), { statusCode: 501 });
  assert.deepEqual(await (await fetch(contextUrl)).json(), context, "a rejected mention saves neither a thread nor a notification");
  await git.createThread({
    comments: [{ parentCommentId: 0, commentType: "text", content: `@<${reviewerIds[0]}> @<${reviewerIds[0]}> Review.` }],
    status: "closed",
  }, repositoryId, 42, projectId);
  assert.equal((await (await fetch(contextUrl)).json()).notifications.length, 2, "one recipient gets one notification per comment");
  assert.equal((await request("", "GET", undefined, "api-version=7.2")).status, 501);
  assert.equal((await fetch(new URL(`contoso/${projectId}/_apis/git/repositories/${repositoryId}/pullRequests/42?api-version=7.1`, devOps), {
    headers: { authorization },
  })).status, 404);
  assert.equal((await fetch(new URL(`fabrikam/${projectId}/_apis/git/repositories/${repositoryId}/pullRequests/42?api-version=7.1`, devOps))).status, 401);
  const otherProject = await createProject(core, "Independent reviews");
  for (const [project, repository, number] of [
    [otherProject, repositoryId, 42],
    [projectId, "20000000-0000-4000-8000-000000000002", 44],
    [projectId, repositoryId, 43],
  ]) {
    const scenario = structuredClone(fixture);
    scenario.repository.id = repository;
    if (repository !== repositoryId) scenario.repository.name = "review-demo-two";
    scenario.pullRequest.pullRequestId = number;
    await seed(portal, "fabrikam", project, scenario);
    const untouched = await git.getPullRequest(repository, number, project);
    assert.deepEqual(untouched.reviewers.map(({ vote }) => vote), [10, -5, 0]);
    assert.deepEqual(await git.getThreads(repository, number, project), []);
  }
  assert.deepEqual(await git.getPullRequest(repositoryId, 42, projectId), after, "other fixtures never overwrite the changed PR");
});

async function moveClock(portal, to) {
  const clockUrl = new URL("api/management/time", portal);
  const clock = await fetch(clockUrl);
  const moved = await fetch(clockUrl, {
    method: "PUT", headers: { "content-type": "application/json", "if-match": clock.headers.get("etag") },
    body: JSON.stringify({ instant: to }),
  });
  assert.equal(moved.status, 200, await moved.text());
}

test("the released client edits an imported pull request's threads and comments", { timeout: 30000 }, async (t) => {
  const { request, portal, projectId, git, root } = await setup(t, { importFixture: true });
  const { Active, Closed } = gitTypes.CommentThreadStatus;
  const later = "2030-01-03T04:05:06.000Z";
  const created = await git.createThread({
    comments: [{ parentCommentId: 0, commentType: "text", content: "Please check the release notes." }],
    status: "active",
  }, repositoryId, 42, projectId);
  assert.equal(created.status, Active);
  await moveClock(portal, later);
  const closed = await git.updateThread({ status: "closed" }, repositoryId, 42, created.id, projectId);
  assert.equal(closed.status, Closed);
  assert.equal(closed.publishedDate.toISOString(), new Date(instant).toISOString());
  assert.equal(closed.lastUpdatedDate.toISOString(), later);
  const reopened = await git.updateThread({ status: "active" }, repositoryId, 42, created.id, projectId);
  assert.equal(reopened.status, Active);
  const reply = await git.createComment({
    parentCommentId: 0, commentType: "text", content: `@<${reviewerIds[1]}> The notes are updated.`,
  }, repositoryId, 42, created.id, projectId);
  assert.equal(reply.id, 2);
  assert.equal(reply.author.id, fixture.actor.id);
  assert.equal(reply.publishedDate.toISOString(), later);
  assert.equal(reply.lastContentUpdatedDate, undefined, "a new comment has no content edit");
  const edited = await git.updateComment({ content: "The release notes are updated." }, repositoryId, 42, created.id, 1, projectId);
  assert.equal(edited.content, "The release notes are updated.");
  assert.equal(edited.publishedDate.toISOString(), new Date(instant).toISOString());
  assert.equal(edited.lastUpdatedDate.toISOString(), later);
  assert.equal(new Date(edited.lastContentUpdatedDate).toISOString(), later);
  const read = await git.getPullRequestThread(repositoryId, 42, created.id, projectId);
  assert.equal(read.status, Active);
  assert.deepEqual(read.comments.map(({ id, content }) => [id, content]), [
    [1, "The release notes are updated."], [2, `@<${reviewerIds[1]}> The notes are updated.`],
  ]);
  assert.deepEqual(await git.getThreads(repositoryId, 42, projectId), [read]);
  const context = await (await fetch(new URL(`api/devops/context/fabrikam/${projectId}/${repositoryId}/42`, portal))).json();
  assert.deepEqual(context.notifications.map(({ recipient, threadId, commentId }) => [recipient.id, threadId, commentId]), [
    [reviewerIds[1], 1, 2],
  ]);
  for (const [suffix, method, body, code] of [
    ["/threads/9", "PATCH", { status: "closed" }, "ThreadNotFound"],
    ["/threads/9", "GET", undefined, "ThreadNotFound"],
    ["/threads/9/comments", "POST", { parentCommentId: 0, commentType: "text", content: "Hello." }, "ThreadNotFound"],
    ["/threads/1/comments/9", "PATCH", { content: "Hello." }, "CommentNotFound"],
  ]) {
    const response = await request(suffix, method, body);
    assert.equal(response.status, 404, `${method} ${suffix}`);
    assert.equal((await response.json()).typeKey, code);
  }
  for (const [suffix, method, body] of [
    ["/threads/1", "PATCH", { status: "fixed" }],
    ["/threads/1", "PATCH", { status: "closed", comments: [] }],
    ["/threads/1/comments", "POST", { parentCommentId: 1, commentType: "text", content: "Hello." }],
    ["/threads/1/comments/1", "PATCH", { content: "" }],
  ]) {
    assert.equal((await request(suffix, method, body)).status, 501, `${method} ${suffix}`);
  }
  for (const query of ["$iteration=1", "$baseIteration=1"]) {
    assert.equal((await request("/threads/1", "GET", undefined, `api-version=7.1&${query}`)).status, 501, query);
  }
  assert.deepEqual(await git.getPullRequestThread(repositoryId, 42, created.id, projectId), read, "refused edits change nothing");
  const completed = structuredClone(fixture);
  completed.pullRequest.pullRequestId = 43;
  completed.pullRequest.status = "completed";
  await seed(portal, "fabrikam", projectId, completed);
  const inactive = await fetch(`${root.href.replace(/42$/, "43")}/threads/1?api-version=7.1`, {
    method: "PATCH", headers: { authorization, "content-type": "application/json" }, body: JSON.stringify({ status: "closed" }),
  });
  assert.equal(inactive.status, 409);
  const comment = { parentCommentId: 0, commentType: "text", content: "Noted." };
  for (let id = 3; id <= 500; id += 1) {
    assert.equal((await request("/threads/1/comments", "POST", comment)).status, 200, `comment ${id}`);
  }
  assert.equal((await request("/threads/1/comments", "POST", comment)).status, 501, "a thread holds at most 500 comments");
  assert.equal((await git.getPullRequestThread(repositoryId, 42, created.id, projectId)).comments.length, 500);
  for (const [length, status] of [[16384, 200], [16385, 501]]) {
    const response = await request("/threads/1/comments/1", "PATCH", { content: "é".repeat(length) });
    assert.equal(response.status, status, `content of ${length} two-byte characters`);
  }
});

test("scenario show and import round-trip a reviewer assigned by the released SDK", { timeout: 30000 }, async (t) => {
  const { portal, projectId, core, git } = await setup(t, { importFixture: true });
  const named = { id: reviewerIds[0], displayName: "Avery Green", uniqueName: "avery@example.test" };
  await git.createPullRequestReviewer(named, repositoryId, 42, named.id, projectId);
  await git.updatePullRequestReviewer({ isFlagged: true }, repositoryId, 42, reviewerIds[0], projectId);
  await git.updatePullRequestReviewers([{ id: reviewerIds[0] }], repositoryId, 42, projectId);
  const args = ["--portal", portal, "--output", "json"];
  const shown = JSON.parse((await promisify(execFile)(binary, [
    "devops", "scenario", "show", "--organization", "fabrikam", "--project-id", projectId,
    "--repository-id", repositoryId, "--pull-request-id", "42", ...args,
  ])).stdout);
  assert.equal(shown.scenario.pullRequest.reviewers[0].vote, 0);
  assert.equal(shown.scenario.pullRequest.reviewers[0].isFlagged, true);
  assert.equal(shown.scenario.pullRequest.reviewers[0].uniqueName, named.uniqueName);
  assert.equal(Object.hasOwn(shown.scenario.pullRequest.reviewers[1], "uniqueName"), false);
  const temporary = await mkdtemp(join(tmpdir(), "azure-double-scenario-"));
  t.after(() => rm(temporary, { recursive: true, force: true }));
  const document = join(temporary, "scenario.json");
  await writeFile(document, JSON.stringify(shown.scenario));
  const reimported = JSON.parse((await promisify(execFile)(binary, [
    "devops", "scenario", "import", "--organization", "fabrikam", "--project-id", projectId,
    "--scenario", document, ...args,
  ])).stdout);
  assert.equal(reimported.etag, shown.etag, "an identical import keeps the stored version");
  const otherProject = await createProject(core, "Round trip");
  await promisify(execFile)(binary, [
    "devops", "scenario", "import", "--organization", "fabrikam", "--project-id", otherProject,
    "--scenario", document, ...args,
  ]);
  const again = JSON.parse((await promisify(execFile)(binary, [
    "devops", "scenario", "show", "--organization", "fabrikam", "--project-id", otherProject,
    "--repository-id", repositoryId, "--pull-request-id", "42", ...args,
  ])).stdout);
  assert.deepEqual(again.scenario, shown.scenario);
  assert.deepEqual((await git.getPullRequest(repositoryId, 42, otherProject)).reviewers, shown.scenario.pullRequest.reviewers);
  const listed = JSON.parse((await promisify(execFile)(binary, [
    "devops", "extension", "list", "--organization", "contoso", ...args,
  ])).stdout);
  assert.deepEqual(listed, []);
});

test("a synthetic VSIX installs, serves unchanged assets and stays organization-scoped", { timeout: 30000 }, async (t) => {
  const organization = "fabrikam";
  const { portal, devOps } = await start(t);
  const path = `api/management/devops/extensions/${organization}`;
  const archive = await readFile(new URL("fixtures/review-tab.vsix", import.meta.url));
  const install = (base64) => fetch(new URL(path, portal), {
    method: "POST", headers: { "content-type": "application/json" },
    body: JSON.stringify({ package: { base64 } }),
  });
  assert.equal((await install(Buffer.from("not a VSIX").toString("base64"))).status, 400);
  const response = await install(archive.toString("base64"));
  assert.equal(response.status, 200);
  const installed = await response.json();
  assert.equal(installed.displayName, "Synthetic Review");
  assert.equal(installed.tabName, "Fixture tab");
  assert.equal(new URL(installed.uri).origin, new URL(devOps).origin);
  const originals = await originalAssets(archive, ["assets/tab.html", "assets/tab.js"]);
  for (const [name, type] of [["tab.html", /text\/html/], ["tab.js", /javascript/]]) {
    const asset = await fetch(new URL(name, installed.uri));
    assert.equal(asset.status, 200);
    assert.match(asset.headers.get("content-type"), type);
    assert.deepEqual(Buffer.from(await asset.arrayBuffer()), originals.get(`assets/${name}`));
  }
  assert.deepEqual(await (await fetch(new URL(path, portal))).json(), [installed]);
  assert.deepEqual(await (await fetch(new URL("api/management/devops/extensions/contoso", portal))).json(), []);
  assert.equal((await fetch(installed.uri.replace(`/${organization}/`, "/contoso/"))).status, 404);
  assert.equal((await install(archive.toString("base64"))).status, 409);
});

// The extension bundles the released SDK and REST client packages unchanged, as a published
// extension does, and reports what the host gave it.
async function releasedClientVsix() {
  const { outputFiles: [{ contents }] } = await build({
    stdin: {
      resolveDir: fileURLToPath(new URL(".", import.meta.url)),
      contents: `
import * as SDK from "azure-devops-extension-sdk";
import { getClient } from "azure-devops-extension-api";
import { BuildRestClient } from "azure-devops-extension-api/Build";
import { CoreRestClient } from "azure-devops-extension-api/Core";
import { GitRestClient } from "azure-devops-extension-api/Git";
import { PolicyRestClient } from "azure-devops-extension-api/Policy";
const failure = (promise) => promise.then(() => "resolved", (error) => error?.message ?? String(error));
class PullRequestClient extends GitRestClient {
  pullRequest(project, repositoryId, pullRequestId) {
    return this.beginRequest({
      apiVersion: "7.1", routeTemplate: "{project}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}",
      routeValues: { project, repositoryId, pullRequestId },
    });
  }
}
async function report() {
  await SDK.init();
  const { repositoryId, pullRequestId } = SDK.getConfiguration();
  const project = (await (await SDK.getService("ms.vss-tfs-web.tfs-page-data-service")).getProject()).id;
  const locations = await SDK.getService("ms.vss-features.location-service");
  const git = getClient(PullRequestClient);
  const pullRequest = await git.pullRequest(project, repositoryId, pullRequestId);
  return {
    host: SDK.getHost(), organization: SDK.HostType.Organization,
    git: await locations.getResourceAreaLocation(GitRestClient.RESOURCE_AREA_ID),
    core: await locations.getResourceAreaLocation(CoreRestClient.RESOURCE_AREA_ID),
    policy: await locations.getResourceAreaLocation(PolicyRestClient.RESOURCE_AREA_ID),
    service: await locations.getServiceLocation(),
    deployment: await failure(locations.getServiceLocation(undefined, 1)),
    build: await failure(locations.getResourceAreaLocation(BuildRestClient.RESOURCE_AREA_ID)),
    appToken: await failure(SDK.getAppToken()),
    pullRequest: { id: pullRequest.pullRequestId, title: pullRequest.title, repository: pullRequest.repository.id },
    releasedVersion: await git.getPullRequestById(pullRequestId, project).then(() => "resolved", (error) => error.status),
  };
}
report().catch((error) => ({ error: error?.message ?? String(error) }))
  .then((value) => { document.querySelector("output").value = JSON.stringify(value); });`,
    },
    bundle: true, format: "esm", write: false,
  });
  const files = {
    "extension.vsixmanifest": `<PackageManifest><Metadata><Identity Publisher="fabrikam" Id="host-context" Version="1.0.0"/>
<DisplayName>Host context</DisplayName></Metadata><Assets><Asset Addressable="true" Path="dist/index.html"/>
<Asset Addressable="true" Path="dist/client.js"/></Assets></PackageManifest>`,
    "extension.vsomanifest": JSON.stringify({
      manifestVersion: 1, scopes: ["vso.code"], contributions: [{
        id: "context-tab", type: "ms.vss-web.tab", targets: ["ms.vss-code-web.pr-tabs"],
        properties: { name: "Host context", uri: "dist/index.html" },
      }],
    }),
    "dist/index.html": '<output></output><script type="module" src="client.js"></script>',
    "dist/client.js": contents,
  };
  return Buffer.from(zipSync(Object.fromEntries(Object.entries(files).map(([path, value]) =>
    [path, typeof value === "string" ? strToU8(value) : value]))));
}

test("an extension built with the released SDK and REST client reaches its organization through the host", {
  timeout: 60000,
}, async (t) => {
  const { portal, devOps, projectId, organization, repositoryId: localRepository, pullRequestId } =
    await setup(t, { importFixture: true });
  const installed = await fetch(new URL(`api/management/devops/extensions/${organization}`, portal), {
    method: "POST", headers: { "content-type": "application/json" },
    body: JSON.stringify({ package: { base64: (await releasedClientVsix()).toString("base64") } }),
  });
  assert.equal(installed.status, 200, await installed.text());
  const browser = await launchBrowser(chromium);
  t.after(() => browser.close());
  const page = await browser.newPage();
  page.setDefaultTimeout(15000);
  const failures = [];
  page.on("pageerror", (error) => failures.push(error.message));
  const url = new URL("devops.html", portal);
  url.search = new URLSearchParams({ organization, projectId, repositoryId: localRepository, pullRequestId }).toString();
  await page.goto(url.href);
  await page.getByRole("tab", { name: "Host context", exact: true }).click();
  const output = page.frameLocator('iframe[title="Host context"]').locator("output");
  await output.filter({ hasText: /\S/ }).waitFor();
  const reported = JSON.parse(await output.textContent());
  const organizationUrl = new URL(`${organization}/`, devOps).href;
  assert.deepEqual(reported, {
    host: { id: organization, name: organization, type: 4, isHosted: true, serviceVersion: "7.1" },
    organization: 4,
    git: organizationUrl, core: organizationUrl, policy: organizationUrl, service: organizationUrl,
    deployment: "Only the default service location of the current organization is supported.",
    build: "Azure Double doesn't serve resource area 965220d5-5bb9-42cf-8d67-9b146df2a5a4.",
    appToken: "Azure Double doesn't issue extension app tokens.",
    pullRequest: { id: pullRequestId, title: fixture.pullRequest.title, repository: localRepository },
    releasedVersion: 501,
  });
  assert.deepEqual(failures, []);
});

test("the genuine VSIX installs and its unchanged SDK and reviewer UI save the full workflow", {
  timeout: 90000,
  skip: process.env.ADO_EXTENSION_VSIX ? false : "Set ADO_EXTENSION_VSIX to run the external-package check",
}, async (t) => {
  const archive = process.env.ADO_EXTENSION_VSIX;
  assert.ok(archive, "Set ADO_EXTENSION_VSIX to the genuine locally packaged Request Review VSIX.");
  const packageBytes = await readFile(archive);
  const originals = await originalAssets(packageBytes, [
    "dist/reviewers.html", "dist/reviewers.js", "dist/reviewers.css", "LICENSE", "extension.vsomanifest",
  ]);
  const {
    portal, devOps, projectId, organization, root: prUrl, api, actor, repositoryId: actualRepositoryId, pullRequestId,
  } = await setup(t);
  const git = await api.getGitApi();
  const prepared = await git.getPullRequest(actualRepositoryId, pullRequestId, projectId);
  assert.ok(await git.getRepository(prepared.repository.id, projectId),
    "the browser's pull request must belong to a real SDK-created repository, not an imported fixture");
  assert.notEqual(prepared.repository.id, fixture.repository.id);
  assert.equal(prepared.createdBy.displayName, "Local Author");
  const source = await git.getCommit(prepared.lastMergeSourceCommit.commitId, prepared.repository.id, projectId);
  assert.deepEqual(source.parents, [prepared.lastMergeTargetCommit.commitId], "the feature branch contains an actual new commit");
  const target = await git.getCommit(prepared.lastMergeTargetCommit.commitId, prepared.repository.id, projectId);
  assert.notEqual(source.treeId, target.treeId, "the feature commit changes repository files");
  const packageBody = JSON.stringify({ package: { base64: packageBytes.toString("base64") } });
  const temporary = await mkdtemp(join(tmpdir(), "azure-double-vsix-"));
  t.after(() => rm(temporary, { recursive: true, force: true }));
  const packageFile = join(temporary, "package.json");
  await writeFile(packageFile, JSON.stringify(JSON.parse(packageBody).package));
  const beforeInstall = await fetch(new URL(`api/management/devops/extensions/${organization}`, portal), {
    method: "POST", headers: { "content-type": "application/json", origin: "https://example.com" },
    body: packageBody,
  });
  assert.equal(beforeInstall.status, 403, "another origin cannot install executable extension assets");
  const invalid = await fetch(new URL(`api/management/devops/extensions/${organization}`, portal), {
    method: "POST", headers: { "content-type": "application/json" },
    body: JSON.stringify({ package: { base64: Buffer.from("not a VSIX").toString("base64") } }),
  });
  assert.equal(invalid.status, 400);
  const browser = await launchBrowser(chromium);
  t.after(() => browser.close());
  const directory = process.env.ADO_DEMO_VIDEO_DIR;
  if (directory) await mkdir(directory, { recursive: true });
  const context = await browser.newContext({
    viewport: { width: 1280, height: 840 }, colorScheme: "light", locale: "en-US", timezoneId: "UTC",
    serviceWorkers: "block",
    ...(directory ? { recordVideo: { dir: directory, size: { width: 1280, height: 840 } } } : {}),
  });
  t.after(() => context.close());
  const localOrigins = new Set([new URL(portal).origin, new URL(devOps).origin]);
  const outbound = [];
  await context.route("**/*", async (route) => {
    if (localOrigins.has(new URL(route.request().url()).origin)) await route.continue();
    else { outbound.push(route.request().url()); await route.abort(); }
  });
  const page = await context.newPage();
  page.setDefaultTimeout(15000);
  const failures = [];
  const writes = [];
  page.on("pageerror", (error) => failures.push(error.message));
  page.on("console", (message) => { if (message.type() === "error") failures.push(message.text()); });
  page.on("request", (request) => {
    const url = new URL(request.url());
    if (url.origin === prUrl.origin && url.pathname.startsWith(prUrl.pathname)
        && ["POST", "PATCH"].includes(request.method())) {
      writes.push({ method: request.method(), suffix: url.pathname.slice(prUrl.pathname.length), body: request.postDataJSON() });
    }
  });
  const url = new URL("devops.html", portal);
  url.search = new URLSearchParams({ organization, projectId, repositoryId: actualRepositoryId, pullRequestId }).toString();
  await page.goto(url.href);
  await page.getByRole("button", { name: "Install extension", exact: true }).waitFor();
  if (directory) await page.waitForTimeout(1000);
  await page.getByLabel("VSIX package").setInputFiles(archive);
  if (directory) await page.screenshot({ path: join(directory, "install.png") });
  const installation = page.waitForResponse((response) =>
    response.request().method() === "POST" && new URL(response.url()).pathname === `/api/management/devops/extensions/${organization}`);
  await page.getByRole("button", { name: "Install extension", exact: true }).click();
  const installed = await (await installation).json();
  assert.equal(installed.publisherId, "dblock");
  assert.equal(installed.extensionId, "request-review");
  assert.equal(installed.version, "0.1.1");
  const listed = JSON.parse((await promisify(execFile)(binary, [
    "devops", "extension", "list", "--organization", organization, "--portal", portal, "--output", "json",
  ])).stdout);
  assert.equal(listed.length, 1);
  assert.equal(listed[0].extensionId, installed.extensionId);
  for (const [path, original] of originals) {
    const asset = await fetch(new URL(path, installed.baseUri));
    assert.equal(asset.status, 200);
    assert.deepEqual(Buffer.from(await asset.arrayBuffer()), original, `${path} is served byte-for-byte, never patched`);
  }
  await page.getByText("Request Review 0.1.1 installed locally.", { exact: true }).waitFor();
  await page.getByText("Avery Green - Vote 10", { exact: true }).waitFor();
  if (directory) await page.waitForTimeout(1500);
  await page.getByRole("tab", { name: "Reviewers", exact: true }).click();
  const frame = page.frameLocator('iframe[title="Request Review"]');
  await frame.getByRole("button", { name: "Re-request from all who voted", exact: true }).waitFor();
  assert.equal(await frame.getByRole("alert").count(), 0);
  assert.equal(await frame.locator("html").evaluate(() => location.origin), new URL(devOps).origin);
  assert.equal(await frame.locator("html").evaluate(() => window._AzureDevOpsSDKVersion), 5);
  if (directory) await page.screenshot({ path: join(directory, "reviewers.png") });
  if (directory) await page.waitForTimeout(2000);
  await frame.getByRole("button", { name: "Re-request from all who voted", exact: true }).click();
  await frame.getByRole("status").filter({ hasText: "Review re-requested from Avery Green and Casey Reed." }).waitFor();
  assert.equal(await frame.getByText(`Review requested by ${actor.displayName}`).count(), 2);
  if (directory) await page.screenshot({ path: join(directory, "requested.png") });
  if (directory) await page.waitForTimeout(2500);
  const saved = await git.getPullRequest(actualRepositoryId, pullRequestId, projectId);
  assert.deepEqual(saved.reviewers.map(({ vote, isFlagged }) => [vote, isFlagged]), [[0, true], [0, true], [0, false]]);
  const threads = await git.getThreads(actualRepositoryId, pullRequestId, projectId);
  assert.equal(threads.length, 1);
  assert.equal(threads[0].status, gitTypes.CommentThreadStatus.Closed);
  assert.equal(threads[0].comments[0].author.id, actor.id);
  assert.equal(threads[0].comments[0].publishedDate.toISOString(), new Date(instant).toISOString());
  assert.equal(threads[0].comments[0].content,
    `@<${reviewerIds[0]}> @<${reviewerIds[1]}> Please review this pull request again.`);
  await page.getByRole("button", { name: "Refresh notifications", exact: true }).click();
  const notifications = page.getByRole("region", { name: "Local notifications", exact: true });
  await notifications.getByText("Avery Green", { exact: false }).waitFor();
  await notifications.getByText("Casey Reed", { exact: false }).waitFor();
  const savedContext = await (await fetch(new URL(`api/devops/context/${organization}/${projectId}/${actualRepositoryId}/${pullRequestId}`, portal))).json();
  assert.deepEqual(savedContext.notifications.map(({ recipient, threadId, commentId, createdDate }) => [
    recipient.id, threadId, commentId, createdDate,
  ]), reviewerIds.slice(0, 2).map((id) => [id, 1, 1, "2030-01-02T03:04:05Z"]));
  assert.deepEqual(writes.slice(0, 2), [
    { method: "PATCH", suffix: "/reviewers", body: reviewerIds.slice(0, 2).map((id) => ({ id })) },
    { method: "POST", suffix: "/threads", body: {
      comments: [{ parentCommentId: 0, commentType: "text", content: threads[0].comments[0].content }], status: "closed",
    } },
  ], "the unchanged extension resets votes before posting its one comment");
  assert.deepEqual(writes.slice(2).sort((a, b) => a.suffix.localeCompare(b.suffix)),
    reviewerIds.slice(0, 2).map((id) => ({ method: "PATCH", suffix: `/reviewers/${id}`, body: { isFlagged: true } })),
    "flags are sent only after the comment");
  await page.getByRole("tab", { name: "Overview", exact: true }).click();
  await page.getByText("Avery Green - No vote", { exact: true }).waitFor();
  assert.deepEqual(await page.locator("#devops-tab-panel li").allTextContents(),
    fixture.pullRequest.reviewers.map(({ displayName }) => `${displayName} - No vote`),
    "returning to Overview reads the saved vote reset without reloading");
  await page.reload();
  await page.getByRole("tab", { name: "Reviewers", exact: true }).click();
  await frame.getByRole("button", { name: "Request again from Avery Green", exact: true }).waitFor();
  assert.equal(await frame.getByText(`Review requested by ${actor.displayName}`).count(), 2);
  assert.equal(await frame.getByRole("alert").count(), 0);
  if (directory) await page.waitForTimeout(2500);
  const duplicate = await fetch(new URL(`api/management/devops/extensions/${organization}`, portal), {
    method: "POST", headers: { "content-type": "application/json" }, body: packageBody,
  });
  assert.equal(duplicate.status, 409);
  const otherAsset = installed.uri.replace(`/${organization}/`, "/contoso/");
  assert.equal((await fetch(otherAsset)).status, 404, "installation is organization-scoped");
  const command = await promisify(execFile)(binary, [
    "devops", "extension", "install", "--organization", "contoso", "--package", packageFile,
    "--portal", portal, "--output", "json",
  ]);
  assert.equal(JSON.parse(command.stdout).version, "0.1.1");
  const asset = await fetch(otherAsset);
  assert.equal(asset.status, 200);
  assert.match(asset.headers.get("content-security-policy"), /connect-src 'self'/);
  assert.deepEqual(outbound, [], "the browser never contacted Azure, Marketplace, or an external asset host");
  assert.deepEqual(failures, []);
  await context.close();
  if (directory) console.log(`Recorded verified extension demo: ${await page.video().path()}`);
});
