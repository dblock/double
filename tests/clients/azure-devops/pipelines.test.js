import assert from "node:assert/strict";
import { test } from "node:test";
import { client, createProject, instant, start } from "./scenario-client.js";

async function manage(portal, method, path, body) {
  const response = await fetch(new URL(`api/management/${path}`, portal), {
    method, headers: { "content-type": "application/json" }, body: JSON.stringify(body),
  });
  return { status: response.status, body: await response.json() };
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
