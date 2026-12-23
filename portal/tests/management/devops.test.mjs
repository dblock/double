import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { fileURLToPath } from "node:url";
import axe from "axe-core";
import { cli, getJson, PREFIX, startInstance } from "./harness.mjs";
import { browserIn } from "./pages.mjs";
import { readonlyVsix } from "./devops-vsix.mjs";

const fixtures = new URL("../../../tests/clients/azure-devops/", import.meta.url);
const binary = process.env.AZURE_DOUBLE ?? fileURLToPath(new URL(
  `../../../target/debug/azure-double${process.platform === "win32" ? ".exe" : ""}`, import.meta.url,
));

const organization = "fabrikam";
const json = { "content-type": "application/json" };
const packageFile = new URL("fixtures/review-tab.vsix", fixtures);

function startDevOps(t) {
  return startInstance(t, ["--devops-port", "0"], binary);
}

async function createProject(devOps, name = "Portal Reviews") {
  const authorization = "Bearer azure-double-local";
  const queued = await fetch(new URL(`${organization}/_apis/projects?api-version=7.1`, devOps), {
    method: "POST", headers: { ...json, authorization }, body: JSON.stringify({
      name,
      capabilities: {
        versioncontrol: { sourceControlType: "Git" },
        processTemplate: { templateTypeId: "6b724908-ef14-45cf-84f8-768b5384da45" },
      },
    }),
  });
  assert.equal(queued.status, 202);
  const operation = await fetch(`${(await queued.json()).url}?api-version=7.1`, { headers: { authorization } });
  assert.equal(operation.status, 200);
  return (await operation.json()).resultUrl.resultUrl.split("/").at(-1);
}

async function reviewScenario() {
  return JSON.parse(await readFile(new URL("review-scenario.json", fixtures), "utf8"));
}

async function rejectConditionThenRetry(portal, path, input, readBack, initial) {
  const url = new URL(path, portal);
  const body = JSON.stringify(input);
  const post = (headers) => fetch(url, { method: "POST", headers, body });
  const rejected = await post({ ...json, "If-Match": "*" });
  assert.equal(rejected.status, 400, path);
  const { error } = await rejected.json();
  assert.equal(error.code, "InvalidInput", path);
  assert.match(error.message, /keeps no versions, so it takes no If-Match\. Send the request without it\./, path);
  assert.deepEqual(await readBack(), initial, `${path}: rejection changed state`);

  const retried = await post(json);
  assert.equal(retried.status, 200, path);
  return retried.json();
}

test("DevOps scenario import rejects If-Match without creating a fixture", async (t) => {
  const { portal, endpoints: { devOps } } = await startDevOps(t);
  const projectId = await createProject(devOps);
  const scenario = await reviewScenario();
  const { actor, repository, pullRequest } = scenario;
  const path = `${PREFIX}/devops/scenarios/${organization}/${projectId}`;
  const readBack = () => getJson(portal, `${path}/${repository.id}/${pullRequest.pullRequestId}`);
  const initial = await readBack();
  assert.equal(initial.status, 404);
  assert.equal(initial.body.error.code, "NotFound");

  const imported = await rejectConditionThenRetry(portal, path, { scenario }, readBack, initial);
  assert.equal(imported.projectId, projectId);
  assert.equal(imported.repositoryId, repository.id);
  assert.equal(imported.pullRequestId, pullRequest.pullRequestId);
  const shown = await readBack();
  assert.equal(shown.status, 200);
  assert.deepEqual(shown.body.scenario, {
    actor,
    repository,
    pullRequest: {
      ...pullRequest,
      reviewers: pullRequest.reviewers.map((reviewer) => ({
        isFlagged: false, isContainer: false, ...reviewer,
      })),
    },
  });
});

test("DevOps extension install rejects If-Match without installing a package", async (t) => {
  const { portal } = await startDevOps(t);
  const path = `${PREFIX}/devops/extensions/${organization}`;
  const readBack = () => getJson(portal, path);
  const initial = await readBack();
  assert.deepEqual(initial, { status: 200, body: [] });

  const base64 = (await readFile(packageFile)).toString("base64");
  const installed = await rejectConditionThenRetry(portal, path, { package: { base64 } }, readBack, initial);
  assert.equal(installed.displayName, "Synthetic Review");
  assert.equal(installed.version, "1.0.0");
  assert.equal(installed.tabName, "Fixture tab");
  assert.deepEqual(await readBack(), { status: 200, body: [installed] });
});

test("the DevOps portal opens a local PR and runs the uploaded synthetic tab", { timeout: 60000 }, async (t) => {
  const { portal, endpoints: { devOps } } = await startDevOps(t);
  const projectId = await createProject(devOps);
  const scenario = await reviewScenario();
  const seeded = await fetch(new URL(`${PREFIX}/devops/scenarios/${organization}/${projectId}`, portal), {
    method: "POST", headers: json, body: JSON.stringify({ scenario }),
  });
  assert.equal(seeded.status, 200);

  const context = await browserIn(t);
  const origins = new Set([new URL(portal).origin, new URL(devOps).origin]);
  const outbound = [];
  await context.route("**/*", (route) => {
    const url = route.request().url();
    if (origins.has(new URL(url).origin)) return route.continue();
    outbound.push(url);
    return route.abort();
  });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  await page.goto(new URL("devops.html", portal).href);
  await page.getByLabel("Organization", { exact: true }).fill(organization);
  await page.getByLabel("Project ID", { exact: true }).fill(projectId);
  await page.getByLabel("Repository ID", { exact: true }).fill(scenario.repository.id);
  await page.getByLabel("Pull request number", { exact: true }).fill(String(scenario.pullRequest.pullRequestId));
  await page.getByRole("button", { name: "Open pull request" }).click();
  await page.getByRole("heading", { name: "Improve the release checklist - #42" }).waitFor();
  await page.getByText("Avery Green - Vote 10", { exact: true }).waitFor();
  assert.equal(await page.getByRole("tab", { name: "Fixture tab" }).count(), 0);

  await page.getByLabel("VSIX package").setInputFiles(fileURLToPath(packageFile));
  await page.getByRole("button", { name: "Install extension" }).click();
  await page.getByText("Synthetic Review 1.0.0 installed locally.", { exact: true }).waitFor();
  const tab = page.getByRole("tab", { name: "Fixture tab" });
  await tab.click();
  assert.equal(await tab.getAttribute("aria-selected"), "true");
  const frame = page.frameLocator('iframe[title="Synthetic Review"]');
  await frame.getByText("The fixture script ran.", { exact: true }).waitFor();
  assert.equal(await frame.locator("html").evaluate(() => location.origin), new URL(devOps).origin);

  await page.reload();
  await tab.click();
  await frame.getByText("The fixture script ran.", { exact: true }).waitFor();
  assert.deepEqual(outbound, []);
  assert.deepEqual(errors, []);
});

test("the DevOps installer rejects an unsupported feature override without installing the VSIX", async (t) => {
  const { portal } = await startDevOps(t);
  const path = `${PREFIX}/devops/extensions/${organization}`;
  const { status, body } = await getJson(portal, path);
  assert.equal(status, 200);
  assert.deepEqual(body, []);
  const rejected = await fetch(new URL(path, portal), {
    method: "POST", headers: json,
    body: JSON.stringify({ package: {
      base64: (await readonlyVsix({ overrideRules: [{ name: "Feature", value: true }] })).toString("base64"),
    } }),
  });
  assert.equal(rejected.status, 400, await rejected.text());
  assert.deepEqual(await getJson(portal, path), { status: 200, body: [] });
});

test("the DevOps portal hosts a read-only VSIX with nested assets and project-gated contributions", { timeout: 60000 }, async (t) => {
  const { portal, endpoints: { devOps } } = await startDevOps(t);
  const scenario = await reviewScenario();
  const projectId = await createProject(devOps);
  const otherProject = await createProject(devOps, "Other Reviews");
  for (const id of [projectId, otherProject]) {
    const seed = await fetch(new URL(`${PREFIX}/devops/scenarios/${organization}/${id}`, portal), {
      method: "POST", headers: json, body: JSON.stringify({ scenario }),
    });
    assert.equal(seed.status, 200);
  }
  const install = await fetch(new URL(`${PREFIX}/devops/extensions/${organization}`, portal), {
    method: "POST", headers: json,
    body: JSON.stringify({ package: { base64: (await readonlyVsix()).toString("base64") } }),
  });
  const installed = await install.json();
  assert.equal(install.status, 200, JSON.stringify(installed));
  assert.deepEqual(installed.scopes, ["vso.code"]);
  const hidden = await fetch(new URL("dist/assets/internal.txt", installed.baseUri));
  assert.equal(hidden.status, 404);
  const style = await fetch(new URL("dist/assets/theme.css", installed.baseUri));
  assert.match(style.headers.get("content-type"), /^text\/css/);
  assert.equal(await style.text(), "output { color: rgb(10, 20, 30) }");
  const icon = await fetch(new URL("dist/assets/icon.svg", installed.baseUri));
  assert.equal(icon.headers.get("content-type"), "image/svg+xml");
  assert.equal(await icon.text(), '<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>');
  const font = await fetch(new URL("dist/assets/font.woff2", installed.baseUri));
  assert.equal(font.headers.get("content-type"), "font/woff2");
  assert.deepEqual([...new Uint8Array(await font.arrayBuffer())], [0x77, 0x4f, 0x46, 0x32, 0xff]);
  const foreign = new URL("/other/_extensions/fabrikam/offline-review/1.0.0/dist/assets/client.js", installed.baseUri);
  assert.equal((await fetch(foreign)).status, 404);

  const context = await browserIn(t);
  const origins = new Set([new URL(portal).origin, new URL(devOps).origin]);
  const outbound = [];
  const completionRequested = Promise.withResolvers();
  const finishAction = Promise.withResolvers();
  t.after(() => finishAction.resolve());
  await context.route("**/*", async (route) => {
    const request = new URL(route.request().url());
    if (!origins.has(request.origin)) {
      outbound.push(request.origin);
      return route.abort();
    }
    if (request.searchParams.get("action") === "complete") {
      completionRequested.resolve();
      await finishAction.promise;
    }
    return route.continue();
  });
  const page = await context.newPage();
  await page.addInitScript({ content: axe.source });
  const url = (project) => {
    const address = new URL("devops.html", portal);
    address.search = new URLSearchParams({
      organization, projectId: project, repositoryId: scenario.repository.id, pullRequestId: "42", mode: "offline",
    });
    return address.href;
  };
  const frame = page.frameLocator('iframe[title="Offline review"]:visible');
  const output = frame.locator("output");
  const waitFor = async (tail) => {
    await frame.getByText(`fabrikam.offline-review.${tail}`, { exact: true }).waitFor();
    assert.equal(await output.evaluate((node) => getComputedStyle(node).color), "rgb(10, 20, 30)");
  };
  await page.goto(url(projectId));
  await page.getByRole("tab", { name: "Offline tab" }).click();
  await waitFor(`tab|Portal Reviews|${scenario.repository.id}|42|offline`);
  const marker = await output.getAttribute("data-token");
  const api = new URL(`${organization}/${projectId}/_apis/git/repositories/${scenario.repository.id}/pullRequests/42`, devOps);
  api.search = "api-version=7.1";
  const headers = { ...json, authorization: `Bearer ${marker}` };
  assert.equal((await fetch(api, { headers })).status, 200);
  api.pathname += "/threads";
  assert.equal((await fetch(api, { method: "POST", headers, body: "{}" })).status, 403);

  await page.getByRole("button", { name: "Offline hub" }).click();
  await waitFor(`hub|Portal Reviews|${scenario.repository.id}||offline`);
  const settings = page.getByRole("button", { name: "Offline settings" });
  const action = page.getByRole("button", { name: "Offline action" });
  assert.equal(await settings.count(), 0);
  assert.equal(await action.count(), 0);
  const feature = page.getByRole("checkbox", { name: "Offline preview" });
  const changed = await cli([
    "devops", "extension-feature", "set", "--organization", organization, "--publisher-id", "fabrikam",
    "--extension-id", "offline-review", "--project-id", projectId, "--feature-id", "fabrikam.offline-review.preview",
    "--enabled", "true", "--output", "json",
  ], portal, binary);
  assert.equal(changed.code, 0, changed.stderr);
  assert.equal(JSON.parse(changed.stdout).enabled, true);
  await page.reload();
  await action.waitFor();
  assert.equal(await feature.isChecked(), true);
  await settings.click();
  await waitFor("settings|Portal Reviews|||offline");
  await action.press("Enter");
  await page.getByText("The fictional action ran.", { exact: true }).waitFor();
  await completionRequested.promise;
  const close = page.getByRole("button", { name: "Close", exact: true });
  assert.equal(await close.evaluate((button) => button === document.activeElement), true);
  const violations = await page.evaluate(async () =>
    (await window.axe.run("dialog", { runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"] } }))
      .violations.map(({ id }) => id));
  assert.deepEqual(violations, []);
  await close.press("Escape");
  await page.getByRole("dialog").waitFor({ state: "hidden" });
  await page.waitForFunction((id) => document.activeElement?.id === id, await action.getAttribute("id"));
  finishAction.resolve();
  await page.getByText("Offline action finished locally.", { exact: true }).waitFor();
  assert.equal(await page.locator('iframe[title="Offline review"]').count(), 1);
  await page.reload();
  await action.waitFor();
  await page.goto(url(otherProject));
  await page.getByRole("button", { name: "Offline hub" }).waitFor();
  assert.equal(await settings.count(), 0);
  assert.equal(await action.count(), 0);
  await page.goto(url(projectId));
  await settings.click();
  await waitFor("settings|Portal Reviews|||offline");
  await page.getByRole("checkbox", { name: "Offline preview" }).uncheck();
  await page.getByRole("tab", { name: "Overview", selected: true }).waitFor();
  assert.equal(await frame.locator("output").count(), 0);
  assert.equal(await action.count(), 0);
  assert.deepEqual(outbound, []);
});
