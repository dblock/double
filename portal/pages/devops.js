// The published SDK ships XDM separately but exports only its client entry point.
import { channelManager } from "../node_modules/azure-devops-extension-sdk/esm/XDM.js";
import { h, PREFIX, send, uid } from "./api.js";

const root = document.querySelector("#devops-app");
const parameters = new URLSearchParams(location.search);
const names = ["organization", "projectId", "repositoryId", "pullRequestId"];

async function local(path, options) {
  const response = await fetch(new URL(`.${path}`, document.baseURI), options);
  const value = await response.json();
  if (!response.ok) throw new Error(value.message ?? `Azure Double answered ${response.status}.`);
  return value;
}

function message(node, text, failed = false) {
  node.textContent = text;
  node.dataset.state = failed ? "error" : "ready";
}

function packageDocument(file) {
  if (file.size > 8 * 1024 * 1024) throw new Error("The local VSIX limit is 8 MiB compressed.");
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(new Error("Could not read the selected VSIX."));
    reader.onload = () => resolve({ base64: reader.result.slice(reader.result.indexOf(",") + 1) });
    reader.readAsDataURL(file);
  });
}

function contextForm() {
  const labels = ["Organization", "Project ID", "Repository ID", "Pull request number"];
  const inputs = names.map((name, index) => h("input", {
    name, id: `devops-${name}`, value: parameters.get(name) ?? "", required: true,
    type: index === 3 ? "number" : "text", ...(index === 3 ? { min: "1" } : {}),
  }));
  return h("form", { className: "panel", onsubmit: (event) => {
    event.preventDefault();
    const url = new URL(location.href);
    url.search = new URLSearchParams(inputs.map((input) => [input.name, input.value])).toString();
    location.assign(url.href);
  } },
  h("h2", {}, "Open a local pull request"),
  h("p", {}, "Create a project with the Core API and its repository, branches and pull request with the Git API. Alternatively, import a PR fixture with ",
    h("code", {}, "azure-double devops scenario import"), "."),
  inputs.map((input, index) => h("div", { className: "field" },
    h("label", { for: input.id }, labels[index]), input)),
  h("button", { type: "submit", className: "primary" }, "Open pull request"));
}

function extensionFrame(extension, hidden = false) {
  return h("iframe", {
    hidden, title: extension.displayName, className: "devops-extension",
    sandbox: "allow-scripts allow-same-origin", referrerpolicy: "no-referrer",
    allow: "camera 'none'; microphone 'none'; geolocation 'none'; payment 'none'",
  });
}

function host(frame, extension, contribution, data, { loaded, failed, showMessage }) {
  const frameOrigin = new URL(contribution.uri).origin;
  if (frameOrigin === location.origin) throw new Error("Extension assets must use the separate DevOps listener, not the management portal's origin.");
  const channel = channelManager.addChannel(frame.contentWindow, frameOrigin);
  const registry = channel.getObjectRegistry();
  const hasPullRequest = contribution.kind === "tab" || contribution.kind === "action";
  const repository = contribution.kind === "settings" ? null : data.pullRequest.repository;
  const route = hasPullRequest ? "pull-request" : repository ? "repos" : "project-settings";
  const initialConfig = {
    ...(repository && { repositoryId: repository.id }),
    ...(hasPullRequest && { pullRequestId: data.pullRequest.pullRequestId }),
  };
  const query = new URLSearchParams(parameters);
  if (!repository) query.delete("repositoryId");
  if (!hasPullRequest) query.delete("pullRequestId");
  registry.register("DevOps.HostControl", {
    initialHandshake(options) {
      if (options?.loaded !== false) loaded();
      return {
        contributionId: contribution.id,
        context: {
          extension: {
            id: `${extension.publisherId}.${extension.extensionId}`,
            publisherId: extension.publisherId, extensionId: extension.extensionId,
            version: extension.version, baseUri: extension.baseUri,
          },
          pageContext: { webContext: { project: data.project } },
          user: { ...data.actor, name: data.actor.uniqueName ?? data.actor.displayName },
          host: { id: data.organization, name: data.organization, type: 4, isHosted: true, serviceVersion: "7.1" },
        },
        initialConfig,
      };
    },
    getAccessToken() {
      return { token: extension.scopes.includes("vso.code_write") ? "azure-double-local" : "azure-double-local-read" };
    },
    getAppToken() { throw new Error("Azure Double doesn't issue extension app tokens."); },
    notifyLoadSucceeded: loaded,
    notifyLoadFailed(why) { failed(new Error(`The extension could not load: ${String(why)}`)); },
    resize() {},
  });
  registry.register("DevOps.ServiceManager", {
    getService(id) {
      if (id === "ms.vss-features.location-service") return {
        getResourceAreaLocation(resourceArea) {
          const area = data.resourceAreas.find(({ id }) => id === String(resourceArea).toLowerCase());
          if (!area) throw new Error(`Azure Double doesn't serve resource area ${resourceArea}.`);
          return area.locationUrl;
        },
        getServiceLocation(serviceInstanceType, hostType) {
          if (serviceInstanceType != null || hostType != null) {
            throw new Error("Only the default service location of the current organization is supported.");
          }
          return data.baseUrl;
        },
      };
      if (id === "ms.vss-features.host-navigation-service") return {
        getQueryParams() { return Object.fromEntries(query); },
        getPageRoute() {
          return { id: `azure-double.devops.${route}`, routeValues: {
            project: data.project.id,
            ...(repository && { GitRepositoryName: repository.id }),
            ...(hasPullRequest && { pullRequestId: String(initialConfig.pullRequestId) }),
          } };
        },
      };
      if (id === "ms.vss-tfs-web.tfs-page-data-service") return { getProject: () => data.project };
      if (id === "ms.vss-code-web.vc-repository-service") return { getCurrentGitRepository: () => repository };
      if (id === "ms.vss-features.host-page-layout-service") return {
        openMessageDialog(text, options) {
          if (options && Object.keys(options).some((key) => key !== "title")) {
            throw new Error("Only a title is supported for local message dialogs.");
          }
          showMessage(String(text), String(options?.title ?? extension.displayName));
        },
      };
      throw new Error(`Unsupported local extension host service: ${id}`);
    },
  });
  frame.src = contribution.uri;
  return channel;
}

function pullRequest(data, status, contextPath) {
  const pr = data.pullRequest;
  const content = h("div", { className: "devops-tab-content", id: "devops-tab-panel", role: "tabpanel", "aria-labelledby": "devops-overview" });
  const tabs = h("div", { className: "actions", role: "tablist", "aria-label": "Pull request tabs" });
  const hubs = h("div", { className: "actions", role: "group", "aria-label": "Local hubs", hidden: true });
  const actions = h("div", { className: "actions", role: "group", "aria-label": "Pull request actions", hidden: true });
  const features = h("fieldset", { hidden: true }, h("legend", {}, "Project extension features"));
  const dialogTitle = h("h2", { id: "devops-message-title" });
  const dialogText = h("p");
  const dialog = h("dialog", { "aria-labelledby": dialogTitle.id },
    dialogTitle, dialogText, h("form", { method: "dialog" }, h("button", {}, "Close")));
  let active;
  let viewChannel;
  let running;
  let messageTrigger;
  dialog.addEventListener("close", () => {
    messageTrigger?.focus();
    messageTrigger = undefined;
  });

  function showMessage(text, title, trigger = document.activeElement) {
    dialogTitle.textContent = title;
    dialogText.textContent = text;
    if (!dialog.open) {
      messageTrigger = trigger;
      dialog.showModal();
    }
  }

  function select(button) {
    if (viewChannel) channelManager.removeChannel(viewChannel);
    viewChannel = undefined;
    active = button;
    for (const tab of tabs.children) {
      tab.setAttribute("aria-selected", String(tab === button));
      tab.tabIndex = tab === button || (tab === overview && !tabs.contains(button)) ? 0 : -1;
    }
    for (const hub of hubs.children) hub.setAttribute("aria-pressed", String(hub === button));
    content.setAttribute("role", tabs.contains(button) ? "tabpanel" : "region");
    content.setAttribute("aria-labelledby", button.id);
  }
  const overview = h("button", {
    type: "button", role: "tab", id: "devops-overview", "aria-selected": "true", "aria-controls": content.id,
    async onclick() {
      select(overview);
      content.replaceChildren(h("p", {}, "Refreshing pull request..."));
      try {
        const current = await local(contextPath);
        if (active === overview) showOverview(current.pullRequest.reviewers);
      } catch (error) { message(status, error.message, true); }
    },
  }, "Overview");
  function showOverview(reviewers) {
    content.replaceChildren(
      h("p", {}, `${reviewers.length} reviewers.`),
      h("ul", {}, reviewers.map((reviewer) => h("li", {}, `${reviewer.displayName} - ${reviewer.vote === 0 ? "No vote" : `Vote ${reviewer.vote}`}`))),
    );
  }
  tabs.append(overview);
  active = overview;
  async function runAction(button, extension, contribution) {
    if (running) return;
    const frame = extensionFrame(extension, true);
    const ready = Promise.withResolvers();
    const deadline = Promise.withResolvers();
    running = { button, cancel: () => deadline.reject(new Error("The project feature was disabled.")) };
    button.setAttribute("aria-disabled", "true");
    const timer = setTimeout(() => deadline.reject(new Error("The local extension action timed out.")), 15000);
    let channel;
    content.after(frame);
    try {
      channel = host(frame, extension, contribution, data, {
        loaded: () => ready.resolve(), failed: ready.reject,
        showMessage: (text, title) => showMessage(text, title, button),
      });
      await Promise.race([deadline.promise, (async () => {
        await ready.promise;
        const action = await channel.getRemoteObjectProxy(contribution.objectId);
        await action.execute({ pullRequestId: pr.pullRequestId, repositoryId: pr.repository.id });
      })()]);
      message(status, `${contribution.name} finished locally.`);
    } catch (error) {
      message(status, error.message ?? String(error), true);
    } finally {
      clearTimeout(timer);
      if (channel) channelManager.removeChannel(channel);
      frame.remove();
      running = undefined;
      button.removeAttribute("aria-disabled");
    }
  }

  function addExtension(extension) {
    const enabled = new Map(extension.contributions.filter((item) => item.kind === "feature")
      .map((item) => [item.id, item.enabled ?? false]));
    const controls = [];
    for (const item of extension.contributions) {
      if (item.kind === "feature") {
        const checkbox = h("input", { type: "checkbox", checked: enabled.get(item.id), onchange: async () => {
          checkbox.disabled = true;
          const [organization, publisher, id, project, feature] = [data.organization, extension.publisherId, extension.extensionId,
            data.project.id, item.id].map(encodeURIComponent);
          try {
            const result = await send("PUT", `${PREFIX}/devops/extensions/${organization}/${publisher}/${id}/projects/${project}/features/${feature}`,
              { enabled: checkbox.checked });
            enabled.set(item.id, result.enabled);
            refresh();
            message(status, `${item.name} ${result.enabled ? "enabled" : "disabled"} for this project.`);
          } catch (error) {
            checkbox.checked = enabled.get(item.id);
            message(status, error.message, true);
          } finally {
            checkbox.disabled = false;
          }
        } });
        features.append(h("div", {}, h("label", {}, checkbox, ` ${item.name}`)));
        features.hidden = false;
        continue;
      }
      const isTab = item.kind === "tab";
      const isAction = item.kind === "action";
      const button = h("button", { type: "button", id: uid("devops-contribution"),
        ...(isTab ? { role: "tab", tabIndex: -1, "aria-selected": "false" }
          : !isAction ? { "aria-pressed": "false" } : {}),
        "aria-controls": isAction ? undefined : content.id,
        onclick() {
          if (isAction) return runAction(button, extension, item);
          select(button);
          message(status, `Loading ${item.name}...`);
          const frame = extensionFrame(extension);
          content.replaceChildren(frame);
          try {
            viewChannel = host(frame, extension, item, data, {
              loaded: () => message(status, `${extension.displayName} is running locally. No email is sent.`),
              failed: (error) => message(status, error.message, true), showMessage,
            });
          } catch (error) {
            message(status, error.message, true);
          }
        },
      }, item.name);
      (isTab ? tabs : isAction ? actions : hubs).append(button);
      controls.push([item, button]);
    }
    function refresh() {
      for (const [item, button] of controls) {
        button.hidden = Boolean(item.featureId && !enabled.get(item.featureId));
        if (!button.hidden) continue;
        if (active === button) overview.click();
        if (running?.button === button) running.cancel();
      }
      for (const group of [hubs, actions]) group.hidden = [...group.children].every((button) => button.hidden);
    }
    refresh();
  }
  tabs.addEventListener("keydown", (event) => {
    const list = [...tabs.children].filter((tab) => !tab.hidden);
    const index = list.indexOf(document.activeElement);
    if (index < 0 || !["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    const next = event.key === "Home" ? 0 : event.key === "End" ? list.length - 1
      : (index + (event.key === "ArrowRight" ? 1 : -1) + list.length) % list.length;
    list[next].focus();
    list[next].click();
  });
  data.extensions.forEach(addExtension);
  showOverview(pr.reviewers);
  return {
    section: h("section", { className: "panel devops-pr", "aria-labelledby": "devops-pr-title" },
      h("p", { className: "hint" }, `${data.organization} / ${data.project.name} / ${pr.repository.name}`),
      h("h2", { id: "devops-pr-title" }, `${pr.title} - #${pr.pullRequestId}`),
      h("p", { className: "hint" }, `${pr.status} - ${pr.sourceRefName.replace("refs/heads/", "")} -> ${pr.targetRefName.replace("refs/heads/", "")}`),
      features, hubs, actions, tabs, content, dialog),
    addExtension,
  };
}

async function open() {
  if (!names.every((name) => parameters.get(name))) {
    root.replaceChildren(contextForm());
    return;
  }
  const status = h("p", { role: "status", "aria-live": "polite" }, "Loading the local pull request...");
  root.replaceChildren(status);
  try {
    const parts = names.map((name) => encodeURIComponent(parameters.get(name)));
    const contextPath = `/api/devops/context/${parts.join("/")}`;
    const data = await local(contextPath);
    const pr = pullRequest(data, status, contextPath);
    const notifications = h("ul", {});
    function showNotifications(items) {
      notifications.replaceChildren(...items.map((item) => h("li", {},
        `${item.recipient.displayName} - thread ${item.threadId}, comment ${item.commentId} - ${item.createdDate}`)));
      if (!items.length) notifications.append(h("li", {}, "No local notifications."));
    }
    showNotifications(data.notifications);
    const notificationSection = h("section", { className: "panel", "aria-labelledby": "devops-notifications" },
      h("h2", { id: "devops-notifications" }, "Local notifications"),
      h("p", {}, "Mention notifications stay in this process. No email is sent."),
      h("button", { type: "button", onclick: async () => {
        try {
          const current = await local(contextPath);
          showNotifications(current.notifications);
          message(status, "Local notifications refreshed.");
        } catch (error) { message(status, error.message, true); }
      } }, "Refresh notifications"),
      notifications);
    const file = h("input", { type: "file", id: "devops-vsix", accept: ".vsix", required: true });
    const button = h("button", { type: "submit", className: "primary" }, "Install extension");
    const form = h("form", { className: "panel", onsubmit: async (event) => {
      event.preventDefault();
      if (!file.files[0]) return;
      button.disabled = true;
      try {
        const extension = await send("POST", `${PREFIX}/devops/extensions/${parts[0]}`, {
          package: await packageDocument(file.files[0]),
        });
        pr.addExtension(extension);
        installation.open = false;
        message(status, `${extension.displayName} ${extension.version} installed locally.`);
      } catch (error) {
        message(status, error.message, true);
      } finally {
        button.disabled = false;
      }
    } },
    h("h2", {}, "Install a local VSIX"),
    h("p", { className: "hint" }, "Trusted extensions only. Runs packaged code locally; no Marketplace connection or real Azure credentials."),
    h("div", { className: "field" }, h("label", { for: file.id }, "VSIX package"), file),
    button);
    const installation = h("details", { open: data.extensions.length === 0 },
      h("summary", {}, "Local extension packages"), form);
    root.replaceChildren(installation, status, pr.section, notificationSection);
    message(status, data.extensions.length ? "Installed extensions are ready." : "Install a trusted VSIX to add local extension views.");
  } catch (error) {
    message(status, error.message, true);
    root.append(contextForm());
  }
}

open();
