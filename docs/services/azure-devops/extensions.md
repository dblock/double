# Install and run Request Review

The **Azure DevOps** page at `devops.html` installs a genuine VSIX, the ZIP package an Azure DevOps extension ships in, into this process and hosts its original HTML, JavaScript and CSS. It is Azure Double's local UI, not a replica of Azure DevOps or the Marketplace. Only install extensions whose code is suitable to run locally.

## Watch the Demo

The recording shows a running Azure Double portal with a fictional pull request. After installation, the extension re-requests reviews from two people who already voted. Their requests are still visible after the page reloads. No email is sent.

![Azure Double installs Request Review 0.1.1, opens the Reviewers tab, and re-requests reviews from two fictional reviewers. Both requests are still visible after reloading.](images/request-review-demo.gif)

1. Choose the VSIX in **Local extension packages**, then select **Install extension**.
2. Select the new **Reviewers** tab once the portal confirms the install.
3. Select **Re-request from all who voted** and check the confirmation.

## Try It Locally

1. Download `dblock.request-review-v0.1.1.zip` from the [Request Review 0.1.1 release](https://github.com/dblock/ado-request-review/releases/tag/v0.1.1). Rename the file to `dblock.request-review-v0.1.1.vsix`. The release ZIP is already a VSIX; don't extract or edit it.
2. Start Azure Double with `--devops-port 0`, create a project, and use the [Git SDK sequence](git.md) to create a repository, main commit, changed feature branch, PR and reviewer votes. The [sample fixture import](fixtures.md) remains an alternative for testing only the extension.
3. Open **Azure DevOps** in the Portal. Enter `fabrikam` and the project, repository and PR IDs returned by the SDK. With the optional fixture import, use repository ID `20000000-0000-4000-8000-000000000001` and PR number `42` instead.
4. Choose the VSIX in **Local extension packages**, then select **Install extension**. The success message includes the package's actual display name and version; its contributed **Reviewers** tab appears.
5. Open **Reviewers** and select **Re-request from all who voted**. The real extension resets two votes, posts one closed mention thread, flags those reviewers, reloads the APIs, and shows its saved reviewer state. Reloading the page and reopening the tab reads that same state.

The local install is a declared management operation, `azure-double devops extension install --organization fabrikam --package <package.json> --portal <portal-url>`, also available on **Management**. Its package document is `{"base64": "<original VSIX bytes encoded as base64>"}`. The dedicated page reads the selected VSIX and sends that same document to `POST /api/management/devops/extensions/{organization}` as `{"package": <document>}`; the encoding changes no packaged file. The operation returns `200` with the installed contribution, local asset URLs and ETag. An invalid archive returns `400`; a duplicate publisher/extension returns `409` without replacement. The existing management boundary rejects browser writes from another origin with `403`.

Read installed packages with `azure-double devops extension list --organization fabrikam --portal <portal-url> --output json`, or `GET /api/management/devops/extensions/{organization}`. The list includes each installed package's metadata and local asset URLs, in stable order, and returns an empty array for an organization with no installations.

## Supported Local Packages

The supported subset follows Microsoft's [extension manifest reference](https://learn.microsoft.com/en-us/azure/devops/extend/develop/manifest?view=azure-devops). A package uses manifest version 1, no custom contribution types, and exactly one supported scope. A `vso.code_write` package can contribute one ungated PR tab, as Request Review does. A `vso.code` package can contribute up to 64 entries from the following set:

| Contribution | Manifest Target | Context in the Local Portal |
|---|---|---|
| `ms.vss-web.tab` | `ms.vss-code-web.pr-tabs` | PR tab with project, repository and pull request. |
| `ms.vss-web.hub` | `ms.vss-code-web.code-hub-group` | Repos hub with project and repository. |
| `ms.vss-web.hub` | `ms.vss-web.project-admin-hub-group` | Settings hub with project only. |
| `ms.vss-web.feature` | `ms.vss-web.managed-features` | Default-off project feature configured by the host, not by individual users. |
| `ms.vss-web.action` | `ms.vss-code-web.pull-request-action-menu` | PR action with project, repository and pull request. It opens the packaged HTML and calls `execute` on the SDK object named by `registeredObjectId`. |

Open a seeded or locally created PR to access these contributions. This page hosts Repos and settings hubs alongside PR tabs; it does not implement the full Azure DevOps navigation hierarchy. A view or action can have one `Feature` constraint referencing a feature declared in the same package. Azure Double rejects feature override rules. Toggle the feature under **Project extension features** to show or hide its contributions. The setting is isolated by project and survives a reload, but not a server restart. Use `azure-double devops extension-feature set` to change it from a script. Read the resulting state in a local PR's context or by reopening that PR in the portal; `extension list` does not return project state. See the [management reference](../../management-reference.md) for command arguments. Installed package metadata lists `scopes` and `contributions`; the first PR tab, if any, also supplies the existing top-level `contributionId`, `tabName` and `uri`.

Limits are 8 MiB compressed, 256 entries, 4 MiB per file and 16 MiB decompressed. The installer rejects traversal paths and duplicate file paths without extracting anything to disk. Entrypoints must be addressable HTML files. Addressable paths can contain up to three URL-safe segments, including the filename, so a relative reference such as `dist/assets/client.js` works unchanged. Azure Double serves only files marked addressable in the package. It does not interpret display ordering or replicate the live manifest validator. It does not connect to the Marketplace, upgrade installed packages or compare them with the live service. Installed packages and fixture state last only for this process.

Selecting the pull request's **Overview** tab reads its current context again, so vote resets made by the extension appear without reloading the page. The browser scenario checks that transition after the extension saves its reset, comment and flags. The released Node client and the Request Review extension are separate clients. A native run does not establish that the browser workflow passed in a network-disabled container.

The iframe uses the separate DevOps origin, `sandbox="allow-scripts allow-same-origin"`, a local-only content security policy, and no access to the portal's management DOM. The SDK host supplies contribution context, the fictional access marker, REST locations, navigation routes and query parameters, project and repository lookup, message dialogs, load notifications and resize acknowledgments. `getPageRoute()` supplies local IDs (`azure-double.devops.pull-request`, `azure-double.devops.repos`, and `azure-double.devops.project-settings`); these do not match Azure's route IDs. `openMessageDialog()` supports text and an optional title. The host rejects other dialog options, including confirmation buttons and callbacks. Browser alerts inside the frame are not supported. Other host services fail explicitly. `vso.code` gets `azure-double-local-read`, which works on supported Git and project reads; Azure Double refuses writes with that marker. `vso.code_write` retains `azure-double-local`. These markers model the difference for trusted extensions, not authorization or isolation from malicious packages. Extensions that hardcode a cloud service URL cannot use that URL here.

`getHost()` describes an Azure DevOps Services organization, as [`IHostContext`](https://learn.microsoft.com/en-us/javascript/api/azure-devops-extension-sdk/ihostcontext) defines it: `type` is `4` (`HostType.Organization`), `isHosted` is `true`, and `serviceVersion` is `7.1`. Azure Double uses the organization name for both `id` and `name`; Azure uses a GUID for `id`. The [location service](https://learn.microsoft.com/en-us/javascript/api/azure-devops-extension-api/ilocationservice) returns the organization URL on the DevOps listener, such as `https://localhost:7499/fabrikam/`, for the core, Git and policy resource areas, the same areas that `_apis/resourceAreas` lists, and for `getServiceLocation()` without arguments. That is how `getClient()` in `azure-devops-extension-api` finds its root path, so a client such as `GitRestClient` sends its requests to Azure Double with the access marker. Other resource areas, other service types or host levels, and `routeUrl()` fail explicitly, and `getAppToken()` fails because Azure Double issues no extension app tokens. The released REST client's generated methods send `7.2-preview` API versions, which Azure Double refuses with `501`; a request the extension issues through the client's `beginRequest()` with API version `7.1` reaches a supported route.

The sequence shows the extension's actual browser and server interactions:

```mermaid
sequenceDiagram
    participant User
    participant Portal as Azure Double Portal
    participant Frame as Unmodified VSIX iframe
    participant DevOps as Local DevOps listener
    User->>Portal: Install original VSIX bytes
    Portal->>Portal: Validate and store manifest and assets
    User->>Portal: Open contributed Reviewers tab
    Frame->>Portal: SDK handshake and host services via XDM
    Portal-->>Frame: Local project, PR, marker and Git location
    Frame->>DevOps: GET PR and threads
    User->>Frame: Re-request reviews
    Frame->>DevOps: PATCH reviewer collection to reset votes
    Frame->>DevOps: POST one closed mention thread
    Frame->>DevOps: PATCH selected reviewers to flag them
    Frame->>DevOps: GET PR and threads again
    DevOps-->>Frame: Persisted local votes, flags and comments
```

See [Verify the browser workflow](evidence.md#verify-the-browser-workflow).
