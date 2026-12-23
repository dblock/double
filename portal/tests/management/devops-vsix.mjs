import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import { strToU8, zipSync } from "fflate";

const feature = "fabrikam.offline-review.preview";

function contribution(id, type, target, properties, gated = false) {
  return {
    id, type: `ms.vss-web.${type}`, targets: [target], properties,
    ...(gated ? { constraints: [{ name: "Feature", properties: { featureId: feature } }] } : {}),
  };
}

export async function readonlyVsix(featureProperties = {}) {
  const { outputFiles: [{ contents }] } = await build({
    stdin: {
      resolveDir: fileURLToPath(new URL("../../", import.meta.url)),
      contents: `
import * as SDK from "azure-devops-extension-sdk";
SDK.register("review", () => ({
  async execute() {
    const layout = await SDK.getService("ms.vss-features.host-page-layout-service");
    try {
      await layout.openMessageDialog("Unsupported confirmation", { showCancel: true });
      throw new Error("A confirmation must not look like a supported dialog.");
    } catch (error) {
      if ((error?.message ?? String(error)) !== "Only a title is supported for local message dialogs.") throw error;
    }
    await layout.openMessageDialog("The fictional action ran.", { title: "Test action" });
    const finished = await fetch(new URL("?action=complete", location.href));
    if (!finished.ok) throw new Error("The completion request failed.");
  },
}));
await SDK.init({ loaded: false });
const id = SDK.getContributionId();
const project = SDK.getPageContext().webContext.project;
const navigation = await SDK.getService("ms.vss-features.host-navigation-service");
const projectData = await SDK.getService("ms.vss-tfs-web.tfs-page-data-service");
const repositories = await SDK.getService("ms.vss-code-web.vc-repository-service");
const [{ mode, repositoryId, pullRequestId }, { id: route, routeValues }, serviceProject, repository] = await Promise.all([
  navigation.getQueryParams(), navigation.getPageRoute(), projectData.getProject(), repositories.getCurrentGitRepository(),
]);
const config = SDK.getConfiguration();
const context = config.pullRequestId ? "pull-request" : config.repositoryId ? "repos" : "project-settings";
if (route !== "azure-double.devops." + context || serviceProject.id !== project.id || routeValues.project !== project.id ||
    repository?.id !== config.repositoryId || repositoryId !== config.repositoryId ||
    routeValues.GitRepositoryName !== config.repositoryId ||
    routeValues.pullRequestId !== config.pullRequestId?.toString() || pullRequestId !== routeValues.pullRequestId) {
  throw new Error("Contribution services disagreed about the current scope.");
}
const state = document.querySelector("output");
state.value = [id, project.name, config.repositoryId, config.pullRequestId, mode].join("|");
state.dataset.token = await SDK.getAccessToken();
await SDK.notifyLoadSucceeded();`,
    },
    bundle: true, format: "esm", write: false,
  });
  const manifest = {
    manifestVersion: 1, scopes: ["vso.code"],
    contributions: [
      contribution("tab", "tab", "ms.vss-code-web.pr-tabs", { name: "Offline tab", uri: "dist/index.html" }),
      contribution("hub", "hub", "ms.vss-code-web.code-hub-group", { name: "Offline hub", uri: "dist/index.html" }),
      contribution("preview", "feature", "ms.vss-web.managed-features", {
        name: "Offline preview", hostConfigurable: true, hostScopes: ["project"], userConfigurable: false, defaultState: false,
        ...featureProperties,
      }),
      contribution("settings", "hub", "ms.vss-web.project-admin-hub-group", { name: "Offline settings", uri: "dist/index.html" }, true),
      contribution("action", "action", "ms.vss-code-web.pull-request-action-menu", {
        text: "Offline action", uri: "dist/index.html", registeredObjectId: "review",
      }, true),
    ],
  };
  const assets = {
    "dist/index.html": '<link rel="stylesheet" href="assets/theme.css"><output></output><script type="module" src="assets/client.js"></script>',
    "dist/assets/client.js": contents,
    "dist/assets/theme.css": "output { color: rgb(10, 20, 30) }",
    "dist/assets/icon.svg": '<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>',
    "dist/assets/font.woff2": Uint8Array.of(0x77, 0x4f, 0x46, 0x32, 0xff),
  };
  const entries = {
    "extension.vsixmanifest": `<PackageManifest><Metadata><Identity Publisher="fabrikam" Id="offline-review" Version="1.0.0"/>
<DisplayName>Offline review</DisplayName></Metadata><Assets>
${Object.keys(assets).map((path) => `<Asset Addressable="true" Path="${path}"/>`).join("")}</Assets></PackageManifest>`,
    "extension.vsomanifest": JSON.stringify(manifest),
    ...assets,
    "dist/assets/internal.txt": "not addressable",
  };
  return Buffer.from(zipSync(Object.fromEntries(Object.entries(entries).map(([path, value]) =>
    [path, typeof value === "string" ? strToU8(value) : value])), { mtime: new Date("2020-01-01T12:00:00Z") }));
}
