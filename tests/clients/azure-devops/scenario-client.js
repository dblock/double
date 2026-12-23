import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import sdk from "azure-devops-node-api";

export const marker = "azure-double-local";
export const instant = "2030-01-02T03:04:05Z";
export const zero = "0".repeat(40);
export const binary = process.env.AZURE_DOUBLE_BIN ?? fileURLToPath(
  new URL("../../../target/debug/azure-double" + (process.platform === "win32" ? ".exe" : ""), import.meta.url),
);

export async function start(t, { clockInstant } = {}) {
  const child = spawn(binary, [
    "start", "--output", "json", "--portal-port", "0", "--resource-manager-port", "0",
    "--authority-port", "0", "--graph-port", "0", "--key-vault-port", "0", "--devops-port", "0",
  ], { env: unseeded(), stdio: ["ignore", "pipe", "pipe"] });
  let errors = "";
  child.stderr.setEncoding("utf8").on("data", (chunk) => { errors += chunk; });
  const exited = once(child, "exit");
  t.after(async () => { if (child.exitCode === null && child.signalCode === null) child.kill(); await exited; });
  const lines = createInterface({ input: child.stdout });
  t.after(() => lines.close());
  const ready = JSON.parse(await Promise.race([
    once(lines, "line").then(([line]) => line),
    exited.then(([code]) => { throw new Error(`Azure Double exited ${code}: ${errors}`); }),
  ]));
  assert.equal(ready.ready, true);
  const { devOps, portal } = ready.endpoints;
  assert.equal(new URL(devOps).hostname, "127.0.0.1");
  assert.equal(new URL(portal).hostname, "127.0.0.1");
  if (clockInstant !== undefined) await setClock(portal, clockInstant);
  return ready.endpoints;
}

// This process's environment without AZURE_DOUBLE_SEED, which a developer's shell may set so that
// each `start` imports tenant documents; a seed there would change what the scenarios see.
function unseeded() {
  const env = { ...process.env };
  delete env.AZURE_DOUBLE_SEED;
  return env;
}

export async function setClock(portal, instant) {
  const clockUrl = new URL("api/management/time", portal);
  const clock = await fetch(clockUrl);
  assert.equal(clock.status, 200);
  const stopped = await fetch(new URL("stop", `${clockUrl}/`), {
    method: "POST", headers: { "content-type": "application/json", "if-match": clock.headers.get("etag") }, body: "{}",
  });
  assert.equal(stopped.status, 200);
  const set = await fetch(clockUrl, {
    method: "PUT", headers: { "content-type": "application/json", "if-match": stopped.headers.get("etag") },
    body: JSON.stringify({ instant }),
  });
  assert.equal(set.status, 200);
}

export function client(endpoint, organization = "fabrikam") {
  return new sdk.WebApi(new URL(`${organization}/`, endpoint).href, sdk.getBearerHandler(marker), {
    allowRedirects: false, socketTimeout: 5000,
  });
}

export async function createProject(core, name = "Review Sandbox") {
  const reference = await core.queueCreateProject({
    name, visibility: "private",
    capabilities: {
      versioncontrol: { sourceControlType: "Git" },
      processTemplate: { templateTypeId: "6b724908-ef14-45cf-84f8-768b5384da45" },
    },
  });
  const operation = await core.rest.get(`${reference.url}?api-version=7.1`);
  assert.equal(operation.result.status, "succeeded");
  return operation.result.resultUrl.resultUrl.split("/").at(-1);
}

export function push(branch, oldObjectId, comment, path, content, changeType = 1) {
  return {
    refUpdates: [{ name: branch, oldObjectId }],
    commits: [{ comment, changes: [{ changeType, item: { path }, newContent: { content, contentType: 0 } }] }],
  };
}

export async function createReviewWorkflow(api, project, scenario) {
  const git = await api.getGitApi();
  const repository = await git.createRepository({ name: scenario.repository.name }, project);
  const { sourceRefName, targetRefName, title, description, reviewers } = scenario.pullRequest;
  const initial = await git.createPush(
    push(targetRefName, zero, "Initialize checklist", "/README.md", "Release checklist\n"), repository.id, project,
  );
  const parent = initial.commits[0].commitId;
  const refs = await git.updateRefs([{ name: sourceRefName, oldObjectId: zero, newObjectId: parent }], repository.id, project);
  assert.equal(refs[0].success, true);
  await git.createPush(
    push(sourceRefName, parent, "Improve the release checklist", "/README.md", "Release checklist\n- Request a review\n", 2),
    repository.id, project,
  );
  const pr = await git.createPullRequest({ title, description, sourceRefName, targetRefName }, repository.id, project);
  await git.createPullRequestReviewers(
    reviewers.map(({ id, displayName, uniqueName }) => ({ id, displayName, uniqueName })),
    repository.id, pr.pullRequestId, project,
  );
  for (const { id, vote } of reviewers) {
    if (vote !== 0) await git.createPullRequestReviewer({ id, vote }, repository.id, pr.pullRequestId, id, project);
  }
  return git.getPullRequest(repository.id, pr.pullRequestId, project);
}
