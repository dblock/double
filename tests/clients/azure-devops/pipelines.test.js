import assert from "node:assert/strict";
import { test } from "node:test";
import pipelineTypes from "azure-devops-node-api/interfaces/PipelinesInterfaces.js";
import { client, createProject, instant, start } from "./scenario-client.js";

const finished = "2030-01-02T03:14:05Z";

async function manage(portal, method, path, body) {
  const response = await fetch(new URL(`api/management/${path}`, portal), {
    method, headers: { "content-type": "application/json" }, body: JSON.stringify(body),
  });
  return { status: response.status, body: await response.json() };
}

async function moveClock(portal, to) {
  const clockUrl = new URL("api/management/time", portal);
  const clock = await fetch(clockUrl);
  const moved = await fetch(clockUrl, {
    method: "PUT", headers: { "content-type": "application/json", "if-match": clock.headers.get("etag") },
    body: JSON.stringify({ instant: to }),
  });
  assert.equal(moved.status, 200);
}

// Starts an instance with the pipeline `Validate` in one project and a second, empty project.
async function registered(t) {
  const endpoints = await start(t, { clockInstant: instant });
  const api = client(endpoints.devOps);
  const core = await api.getCoreApi();
  const project = await createProject(core);
  const other = await createProject(core, "Other Sandbox");
  const created = await manage(endpoints.portal, "POST", `devops/pipelines/fabrikam/${project}`, { name: "Validate" });
  assert.equal(created.status, 200, JSON.stringify(created.body));
  return { endpoints, api, project, other, pipelineId: created.body.id };
}

test("the released client reads the pipelines a test registers", { timeout: 20000 }, async (t) => {
  const endpoints = await start(t, { clockInstant: instant });
  const api = client(endpoints.devOps);
  const core = await api.getCoreApi();
  const project = await createProject(core);
  const other = await createProject(core, "Other Sandbox");
  const created = await manage(endpoints.portal, "POST", `devops/pipelines/fabrikam/${project}`, { name: "Validate" });
  assert.equal(created.status, 200, JSON.stringify(created.body));
  assert.equal(created.body.name, "Validate");
  const pipelineId = created.body.id;
  const duplicate = await manage(endpoints.portal, "POST", `devops/pipelines/fabrikam/${project}`, { name: "Validate" });
  assert.equal(duplicate.status, 409);

  const pipelines = await api.getPipelinesApi();
  const pipeline = await pipelines.getPipeline(project, pipelineId);
  assert.equal(pipeline.id, pipelineId);
  assert.equal(pipeline.name, "Validate");
  assert.equal(new URL(pipeline.url).origin, new URL(endpoints.devOps).origin);
  assert.deepEqual((await pipelines.listPipelines(project)).map(({ id }) => id), [pipelineId]);

  assert.deepEqual(await pipelines.listPipelines(other), []);
  const elsewhere = await pipelines.rest.get(
    new URL(`fabrikam/${other}/_apis/pipelines/${pipelineId}?api-version=7.1`, endpoints.devOps).href,
  );
  assert.equal(elsewhere.statusCode, 404);
  const missing = await pipelines.rest.get(
    new URL(`fabrikam/${project}/_apis/pipelines/${pipelineId + 1}?api-version=7.1`, endpoints.devOps).href,
  );
  assert.equal(missing.statusCode, 404);
  const ordered = await pipelines.rest.get(
    new URL(`fabrikam/${project}/_apis/pipelines?orderBy=name&api-version=7.1`, endpoints.devOps).href,
  ).catch((error) => error);
  assert.equal(ordered.statusCode, 501);
});

test("the released client queues pipeline runs and reads their test-set results", { timeout: 20000 }, async (t) => {
  const { endpoints, api, project, other, pipelineId } = await registered(t);
  const pipelines = await api.getPipelinesApi();
  const self = { refName: "refs/heads/feature/merge", version: "a".repeat(40) };
  const first = await pipelines.runPipeline({
    resources: { repositories: { self } },
    variables: { mergeCheck: { value: "true", isSecret: false } },
    templateParameters: { target: "main" },
  }, project, pipelineId);
  assert.equal(first.state, pipelineTypes.RunState.InProgress);
  assert.equal(first.result, undefined);
  assert.equal(first.createdDate.toISOString(), new Date(instant).toISOString());
  assert.equal(first.name, "20300102.1");
  assert.deepEqual({ id: first.pipeline.id, name: first.pipeline.name }, { id: pipelineId, name: "Validate" });
  assert.deepEqual(first.resources.repositories.self, self);
  assert.deepEqual(first.variables, { mergeCheck: { value: "true", isSecret: false } });
  assert.deepEqual(first.templateParameters, { target: "main" });
  assert.equal(new URL(first._links.web.href).origin, new URL(endpoints.devOps).origin);
  assert.equal(new URL(first.url).origin, new URL(endpoints.devOps).origin);

  const second = await pipelines.runPipeline({ resources: { repositories: { self } } }, project, pipelineId);
  assert.equal(second.id, first.id + 1);
  assert.equal(second.name, "20300102.2");
  assert.deepEqual((await pipelines.listRuns(project, pipelineId)).map(({ id }) => id), [second.id, first.id]);
  assert.equal((await pipelines.getRun(project, pipelineId, first.id)).state, pipelineTypes.RunState.InProgress);

  await moveClock(endpoints.portal, finished);
  const runPath = (id) => `devops/pipelines/fabrikam/${project}/${pipelineId}/runs/${id}/complete`;
  const completed = await manage(endpoints.portal, "POST", runPath(first.id), { result: "succeeded" });
  assert.equal(completed.status, 200, JSON.stringify(completed.body));
  assert.equal((await manage(endpoints.portal, "POST", runPath(second.id), { result: "failed" })).status, 200);
  assert.equal((await manage(endpoints.portal, "POST", runPath(second.id), { result: "canceled" })).status, 409);
  assert.equal((await manage(endpoints.portal, "POST", runPath(first.id + 99), { result: "failed" })).status, 404);

  const succeeded = await pipelines.getRun(project, pipelineId, first.id);
  assert.equal(succeeded.state, pipelineTypes.RunState.Completed);
  assert.equal(succeeded.result, pipelineTypes.RunResult.Succeeded);
  assert.equal(succeeded.finishedDate.toISOString(), new Date(finished).toISOString());
  const failed = await pipelines.getRun(project, pipelineId, second.id);
  assert.equal(failed.result, pipelineTypes.RunResult.Failed);

  const runUrl = (inProject, id) => new URL(
    `fabrikam/${inProject}/_apis/pipelines/${pipelineId}/runs/${id}?api-version=7.1`, endpoints.devOps,
  ).href;
  assert.equal((await pipelines.rest.get(runUrl(project, second.id + 1))).statusCode, 404);
  assert.equal((await pipelines.rest.get(runUrl(other, first.id))).statusCode, 404);
  const otherProject = await manage(endpoints.portal, "POST", `devops/pipelines/fabrikam/${other}/${pipelineId}/runs/${first.id}/complete`, { result: "failed" });
  assert.equal(otherProject.status, 404);
  assert.equal((await pipelines.getRun(project, pipelineId, first.id)).result, pipelineTypes.RunResult.Succeeded);
});

test("a run accepts and ignores the undocumented versionType commit on the self repository", { timeout: 20000 }, async (t) => {
  const { endpoints, api, project, pipelineId } = await registered(t);
  const pipelines = await api.getPipelinesApi();
  const runs = new URL(`fabrikam/${project}/_apis/pipelines/${pipelineId}/runs?api-version=7.1`, endpoints.devOps).href;
  const self = { refName: "refs/heads/feature/merge", version: "b".repeat(40) };

  // The generated runPipeline types have no versionType, so the request goes through the same client's REST client.
  const queued = await pipelines.rest.create(runs, { resources: { repositories: { self: { ...self, versionType: "commit" } } } });
  assert.equal(queued.statusCode, 200);
  assert.deepEqual(queued.result.resources.repositories.self, self);
  assert.deepEqual((await pipelines.getRun(project, pipelineId, queued.result.id)).resources.repositories.self, self);

  for (const versionType of [1, "branch", "Commit"]) {
    const refused = await pipelines.rest.create(runs, { resources: { repositories: { self: { ...self, versionType } } } })
      .catch((error) => error);
    assert.equal(refused.statusCode, 501, JSON.stringify(versionType));
  }
  assert.deepEqual((await pipelines.listRuns(project, pipelineId)).map(({ id }) => id), [queued.result.id]);
});

test("the released client's runs refuse what Azure Double doesn't model and leave the runs unchanged", { timeout: 20000 }, async (t) => {
  const { endpoints, api, project, other, pipelineId } = await registered(t);
  const pipelines = await api.getPipelinesApi();
  const queued = await pipelines.runPipeline({}, project, pipelineId);
  const runs = (inProject) => new URL(`fabrikam/${inProject}/_apis/pipelines/${pipelineId}/runs?api-version=7.1`, endpoints.devOps).href;
  const queue = (inProject, body) => pipelines.rest.create(runs(inProject), body).catch((error) => error);
  const self = { refName: "refs/heads/main" };

  for (const body of [
    { variables: { token: { value: "hidden", isSecret: true } } },
    { resources: { repositories: { tools: self } } },
    { resources: { repositories: { self, tools: self } } },
    { previewRun: true },
  ]) {
    assert.equal((await queue(project, body)).statusCode, 501, JSON.stringify(body));
  }
  assert.equal((await queue(other, {})).statusCode, 404);
  const missing = await pipelines.rest.create(
    new URL(`fabrikam/${project}/_apis/pipelines/${pipelineId + 99}/runs?api-version=7.1`, endpoints.devOps).href,
    {},
  );
  assert.equal(missing.statusCode, 404);
  assert.deepEqual((await pipelines.listRuns(project, pipelineId)).map(({ id }) => id), [queued.id]);
  assert.equal((await pipelines.rest.get(runs(other))).statusCode, 404);
});

test("the released client tags a run's build", { timeout: 20000 }, async (t) => {
  const { endpoints, api, project, other, pipelineId } = await registered(t);
  const pipelines = await api.getPipelinesApi();
  const first = await pipelines.runPipeline({}, project, pipelineId);
  const second = await pipelines.runPipeline({}, project, pipelineId);

  const build = await api.getBuildApi();
  assert.deepEqual(await build.addBuildTag(project, first.id, "merge-validated"), ["merge-validated"]);
  assert.deepEqual(await build.addBuildTag(project, first.id, "Release candidate"), ["Release candidate", "merge-validated"]);
  assert.deepEqual(await build.addBuildTag(project, first.id, "merge-validated"), ["Release candidate", "merge-validated"]);
  assert.deepEqual(await build.getBuildTags(project, first.id), ["Release candidate", "merge-validated"]);
  assert.deepEqual(await build.getBuildTags(project, second.id), []);

  const tagUrl = (inProject, id, tag) => new URL(
    `fabrikam/${inProject}/_apis/build/builds/${id}/tags/${tag}?api-version=7.1`, endpoints.devOps,
  ).href;
  const put = (url) => build.rest.replace(url, null).catch((error) => error);
  assert.equal((await put(tagUrl(project, first.id, "%20"))).statusCode, 400);
  assert.equal((await put(tagUrl(project, first.id, "%FF"))).statusCode, 400);
  assert.equal((await put(tagUrl(project, second.id + 1, "merge-validated"))).statusCode, 404);
  assert.equal((await put(tagUrl(other, first.id, "merge-validated"))).statusCode, 404);
  const tagsUrl = (inProject, id) => new URL(
    `fabrikam/${inProject}/_apis/build/builds/${id}/tags?api-version=7.1`, endpoints.devOps,
  ).href;
  assert.equal((await build.rest.get(tagsUrl(other, first.id))).statusCode, 404);
  assert.equal((await build.rest.get(tagsUrl(project, second.id + 1))).statusCode, 404);
  assert.deepEqual(await build.getBuildTags(project, first.id), ["Release candidate", "merge-validated"]);
});
