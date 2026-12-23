# Manage Azure Double

A running Azure Double holds data that a test needs to control: the tenants and users that sign in, and the faults that a client should run into. The *management API* is the one way to read and change that data. It's a set of HTTP routes on the portal listener under `/api/management`. The `azure-double` command line and the portal send the same requests to the same routes, so whatever a person does in the portal, a script or an agent can do from the command line or over HTTP, and the reverse.

Each management operation is declared once, in the provider that owns the data. That one declaration produces:

- the HTTP route, such as `PUT /api/management/faults/{name}`;
- the command, such as `azure-double fault set`, with one option for each input field;
- an entry in the listing at `GET /api/management`, from which the portal builds a form that sends the same request as the command;
- an entry in the [management reference](management-reference.md), which lists every operation with its route, command, and fields.

## Use the management API

Start Azure Double with `azure-double start`, or only the portal with `azure-double portal start`. Then run a management command from another terminal. Every command reads or changes the running instance at `http://127.0.0.1:7400/` unless `--portal <url>` names another loopback address.

```console
$ azure-double fault set --name users --path /v1.0/users --count 4 --retry-after 1
name        users
host        graph
path        /v1.0/users
count       4
remaining   4
retryAfter  1
etag        "1"
$ azure-double fault list
NAME   HOST   PATH         COUNT  REMAINING  RETRY-AFTER  ETAG
users  graph  /v1.0/users  4      4          1            "1"
```

`azure-double --help` lists every management command, and `azure-double <command> --help` lists a command's options and the request it sends. `azure-double management reference` prints the reference for this build, and `azure-double management reference --output json` prints the listing that `GET /api/management` returns.

Each command prints text for a person by default. With `--output json`, it prints the API's JSON response unchanged, so an agent reads the same data from the command as from the route. A command exits with status `0` when it succeeds, `1` when Azure Double refuses the request or isn't answering, and `2` when the command line is wrong.

The same change over HTTP:

```shell
curl -X PUT http://127.0.0.1:7400/api/management/faults/users \
  -H "Content-Type: application/json" \
  -d '{"path":"/v1.0/users","count":4,"retryAfter":1}'
```

A path field, such as `name`, goes in the path. A `GET` sends every other field in the query string, such as `?status=501`, and gets `400 InvalidInput` for a parameter the operation doesn't declare or one it sends twice. Other methods send every other field in a JSON object in the body, and a `DELETE` sends `{}` when it has no body fields.

### Versions and If-Match

Every item that a management operation returns has an *etag*: a version number in double quotes, such as `"2"`. The API sends it in the item's `etag` field and, for a single item, in the `ETag` response header. A change to an existing item must send the version it read, except when changing the [service clock](#service-time) or a [declared feature flag](#feature-flags). Those items always exist, and their changes accept an omitted version.

The HTTP header `If-Match: "2"` and the CLI option `--if-match 2` request the same version check. When a change sends a version and the item has changed since that read, the change fails with `412 PreconditionFailed` and changes nothing. The error names the current version; read the item again, check it, and retry with that version.

A create sends no `If-Match`. If the item already exists, the request fails with `428 VersionRequired`, which names the version to send. Azure Double takes no lock: each change is checked and applied in one step.

A write that keeps no versions, such as an import that only creates items or a store that returns no `etag`, names its `id` in `Provider::unversioned_operations`. The check would protect nothing there, so Azure Double offers none: the listing at `GET /api/management` says `"versioned": false`, the command has no `--if-match` option, the Management page has no **Version (if-match)** box, and the reference marks the operation with `Version check: none`. A request that sends an `If-Match` header to it, even `If-Match: *`, gets `400 InvalidInput` with no `ETag` header, and the operation doesn't run, so a sender never believes a version check guards a change that it doesn't. A read never takes `If-Match`, whether or not its `id` appears in `unversioned_operations`, so the listing always reports it as `"versioned": false` and a provider's reads need no entry there at all. For example, `azure-double devops scenario import` and `azure-double devops extension install` only create items, so their commands omit `--if-match` and their portal forms omit **Version (if-match)**. No version could make them replace an existing item, so instead of `428 VersionRequired` they answer `409` and change nothing: a different fixture at the same IDs gets `FixtureAlreadyExists`, and an extension that is already installed gets `ExtensionAlreadyInstalled`.

### Errors

Every error is JSON in the form `{"error":{"code":"...","message":"..."}}`, and the command prints it as `Code: message` on standard error. The message says what failed, why, and what to do, such as the command to run or the field to change:

```console
$ azure-double fault set --name x --path v1.0/users --count 1 --retry-after 1
InvalidInput: The path 'v1.0/users' must start with '/', such as /v1.0/users or /v1.0/users/*/memberOf.
```

The server sends an error, or any other answer, after it reads and discards the rest of the request body, up to 64 MiB, as it does for a request that [no provider route](providers.md#matching-order) receives. A client that sends its body after the headers gets the error instead of a reset connection, and a client that sends `Expect: 100-continue` gets the error without sending the body.

### Who can call it

The management API changes data on this machine, and any web page open in a browser can send requests to a loopback port. So the server checks every request before it runs an operation:

- The request must be addressed to `127.0.0.1`, `localhost`, or `[::1]`. This refuses *DNS rebinding*, in which a page points its own host name at this machine.
- A change must come from the portal's own page or from a program that isn't a browser. Browsers name the sending page in the `Origin` and `Sec-Fetch-Site` headers, and the server refuses a change from any other page.
- A change must send its body as `Content-Type: application/json`. Before a page on another origin can send JSON, the browser asks the server for permission, a *CORS preflight*, and the server never grants it.

The portal's listener, which serves the API, binds `127.0.0.1` unless `--portal-bind` names another address, even when `--bind` moves the other listeners ([CLI guide](start-azure-double.md#choose-the-addresses-that-listeners-bind)), so by default programs on other machines can't reach the API. The [container image](container-image.md#run-the-image) uses `--portal-bind 0.0.0.0` and publishes the port only on the host's loopback address.

## Declare management operations in a provider

A provider declares its operations in `Provider::management` and runs them in `Provider::manage`, both in the [`azure-double-provider`](../crates/azure-double-provider/src/management.rs) crate. `management` returns one `Operation` for each operation:

| Field | Meaning |
|---|---|
| `id` | Names the operation. `manage` receives it as `call.operation`. |
| `summary` | One sentence for the help, the reference, and the portal. |
| `noun`, `verb` | The command, such as `fault` and `set` for `azure-double fault set`. A noun may have two words, such as `tenant resource`. |
| `method`, `path` | The request. The path is relative to `/api/management`, such as `/faults/{name}`. A `{name}` segment takes the input field of that name. |
| `input` | The input fields. Each `Field` has a name, a kind, whether it's required, and a summary. |
| `output` | `Output::Item(fields)`, `Output::List(fields)`, or `Output::Nothing`. |

A write keeps its versions unless the provider names its `id` in `Provider::unversioned_operations`, a second, additive method on `Provider` for the writes that keep none (see [Versions and If-Match](#versions-and-if-match)). Most providers don't implement it and get the default, an empty list, so every write they declare keeps versions and every existing `Operation` literal still compiles unchanged.

A field's kind is `Kind::Text`, `Kind::Integer`, `Kind::Boolean`, `Kind::Document`, `Kind::Pairs`, or `Kind::List`. A document is a JSON object, such as a whole tenant. The command reads it from a file, from inline JSON when the option's value starts with `{`, or from standard input when the value is `-`. *Pairs* are names with text values, such as HTTP headers. The API takes them as a JSON object whose values are strings, and the command takes each one as `name=value` and lets the option repeat, as in `--header x-ms-a=1 --header x-ms-b=2`. A *list* is a JSON array, such as the recipients of a message. It is for output fields: the command's table of results leaves it out, the Portal's table of results shows it as one line of JSON, and the item view and `--output json` show it in full. The listing at `GET /api/management` names these kinds `string`, `integer`, `boolean`, `object`, `object`, and `array`, the JSON types they accept. Each listed input also has `repeats`: `true` when the command line takes the option once per `name=value` pair, which is so for pairs alone, and `false` otherwise. The command line refuses every other option given twice.

Before `manage` runs, the server checks the input against the declaration: it refuses a missing required field, a field of the wrong kind, and a field the operation doesn't declare. `manage` returns a `Reply` or a `ManagementError`. `ManagementError::invalid_input`, `not_found`, and `stale` build the common errors; `stale` writes the `412` and `428` messages from the version the caller sent and the current one. A provider keeps its data in an `azure-double-state` `Store`, whose conditional writes give each item its version.

Azure Double reads every declaration when it starts. It refuses to start, and names the operation and the problem, when a declaration breaks one of these rules:

- No two operations share a command or a request, and no command starts with another one.
- A noun doesn't start with a built-in command, such as `start` or `portal`.
- Each `{name}` in a path is a required `Kind::Text` input field.
- A `GET` sends no body, so every input field of a `GET` operation is in its path.
- No input field is a `Kind::List`, because the command line and the portal can't write an array.
- `Provider::unversioned_operations` names only the `id`s of operations that provider declares.
- No input field takes the option of a common one, such as `--portal` or `--if-match`, and no output field is named `etag`, which Azure Double adds itself.
- No provider declares a portal route under `/api/management`. The [example provider](../crates/azure-double-provider-example/src/manage.rs) declares five operations, and its [tests](../crates/azure-double-provider-example/tests/management.rs) check every operation through both the API and the command line.

A `GET` never takes `If-Match`: a provider's `unversioned_operations` can name a `GET`'s `id`, but Azure Double ignores it there, since a read already keeps no version check to turn off, and always lists a `GET` as `"versioned": false`.

After you add or change an operation, regenerate the reference with `UPDATE_REFERENCE=1 cargo test --locked -p azure-double --test main management::reference_page`, and commit [management-reference.md](management-reference.md). `UPDATE_REFERENCE=1 cargo test --locked -p azure-double-provider-example --test management reference_page` regenerates the example provider's [management reference](../crates/azure-double-provider-example/management-reference.md). The `reference_page` tests fail when either page is stale.

## Tenants

The [Microsoft Entra](https://learn.microsoft.com/entra/fundamentals/whatis) directory, the tenants with their users, groups, applications, and service principals, lives in the `azure-double-directory` crate. [main.rs](../crates/azure-double/src/main.rs) creates one `Directory`, and the management operations hold it. Code that reads it takes one `Arc<Tenant>` per request with `Directory::tenant(id)` or `Directory::tenant_by_domain(name)`, so a request sees one consistent version of the tenant.

`azure-double tenant import --document tenant.json` creates a tenant from a *tenant document*, and `POST /api/management/tenants` with the body `{"document": {...}}` does the same. When the command exits with status `0`, or the request returns `200`, the tenant is stored, and every later read of the directory sees it. To replace a tenant, send the version you read with `--if-match`. `azure-double directory check tenant.json` runs the same check without a running Azure Double, including the 16 MiB limit on a management request's body, and names the field to fix and its reference page; [Check a tenant document](cli.md#check-a-tenant-document) shows it.

`azure-double start --seed <document>`, or the `AZURE_DOUBLE_SEED` environment variable, gives the tenant documents that `start` imports before any listener starts. [Load tenants at start](start-azure-double.md#load-tenants-at-start) describes them.

A tenant document is a JSON object with up to eight keys. Each holds resources in the shape that [Microsoft Graph](https://learn.microsoft.com/graph/overview) v1.0 or Azure Resource Manager publishes for that resource type, with the IDs you choose:

| Key | Holds |
|---|---|
| `organization` | One [organization](https://learn.microsoft.com/en-us/graph/api/resources/organization). Its `id` is the tenant ID, and its `verifiedDomains` are the domains users sign in with. Required. |
| `users` | [Users](https://learn.microsoft.com/en-us/graph/api/resources/user), members and guests. |
| `groups` | [Groups](https://learn.microsoft.com/en-us/graph/api/resources/group). |
| `applications` | [Applications](https://learn.microsoft.com/en-us/graph/api/resources/application), the app registrations. |
| `servicePrincipals` | [Service principals](https://learn.microsoft.com/en-us/graph/api/resources/serviceprincipal), each application's identity in the tenant. |
| `appRoleAssignments` | [App role assignments](https://learn.microsoft.com/en-us/graph/api/resources/approleassignment), which give a user, group, or service principal an app role. |
| `oauth2PermissionGrants` | [Delegated permission grants](https://learn.microsoft.com/en-us/graph/api/resources/oauth2permissiongrant), the consent for a client to call an API for users. |
| `subscriptions` | Azure Resource Manager [subscriptions](https://learn.microsoft.com/en-us/rest/api/resources/subscriptions/get?view=rest-resources-2022-12-01) whose home is this tenant. [Subscriptions](#subscriptions) describes them. |

The Learn pages above aren't version-pinned. The full v1.0 shape for every resource type in the table is pinned at commit [`17df136`](https://github.com/microsoftgraph/msgraph-metadata/blob/17df1363424c607c4cfa6a8bc4936541838aaf26/schemas/v1.0-Prod.csdl) of the `msgraph-metadata` CSDL schema.

The import keeps a property it doesn't otherwise recognize, and doesn't check its JSON type. A document can carry a property Microsoft Graph v1.0 doesn't publish for that resource type, or a value of the wrong shape, and the import stores it as sent; nothing here refuses it.

A document also holds a few values that Microsoft Graph accepts when it creates a resource but never returns:

- A user's `passwordProfile.password` and an application's `passwordCredentials[].secretText`. Azure Double keeps them to check a sign-in.
- A group's `members@odata.bind`: a list of references to its users, groups, and service principals. A group may contain another group. Each reference ends in a collection (`directoryObjects`, `users`, `groups`, or `servicePrincipals`) and an ID. Azure Double accepts the address that Microsoft Graph's [Add members](https://learn.microsoft.com/en-us/graph/api/group-post-members) shows, `https://graph.microsoft.com/v1.0/directoryObjects/<id>`, the same path on Azure Double's Microsoft Graph listener, and `directoryObjects/<id>`. It stores `directoryObjects/<id>`, a relative reference that resolves against the address of the request that carries it, as [OData JSON 4.01](https://docs.oasis-open.org/odata/odata-json-format/v4.01/os/odata-json-format-v4.01-os.html#sec_RelativeURLs) allows for bind values, so a document read back from Azure Double holds no address in the cloud.
- A guest's home tenant, in the annotation `@azureDouble.homeTenantId`, because no Microsoft Graph v1.0 user property holds it.

An application's `keyCredentials[].key` takes a public certificate, as PEM text or as base64 of its DER bytes. Azure Double stores base64 DER, the form the [keyCredential](https://learn.microsoft.com/en-us/graph/api/resources/keycredential) resource defines, and fills `customKeyIdentifier` with the certificate's SHA-1 thumbprint when the document leaves it out, as Microsoft Graph does. It refuses a private key. Each credential needs its own `keyId`. Azure Double never chooses an ID, so the same document always makes the same directory. An application keeps its `web.redirectUris`, `spa.redirectUris`, and `publicClient.redirectUris` as the document gives them.

The import never drops a field, but it stores some fields in another form than the document sent. The reply lists each one in `changes`, by its path in the document, with `changed` or `added`. `changes` is empty when the tenant holds the document as sent:

| Field | Change |
|---|---|
| Each `id`, `appId`, and credential `keyId`, and the `principalId`, `resourceId`, `appRoleId`, and `clientId` of an assignment or grant | `changed`: lowercased. |
| `keyCredentials[].key` | `changed`: PEM text becomes base64 DER. |
| `keyCredentials[].customKeyIdentifier` | `added`: the certificate's SHA-1 thumbprint, when the document leaves it out. |
| `passwordCredentials[].hint` | `added`: the first three characters of `secretText`, as the [passwordCredential](https://learn.microsoft.com/en-us/graph/api/resources/passwordcredential) resource defines it, when the document leaves it out. |
| `members@odata.bind[]` | `changed`: an address becomes `directoryObjects/<id>`. |
| A subscription's `subscriptionId`, `id`, `tenantId`, and `managedByTenants[].tenantId` | `changed`: lowercased. |
| A subscription's `id`, `tenantId`, and `state` | `added`: `/subscriptions/<subscriptionId>`, the tenant's ID, and `Enabled`, when the document leaves them out, as [Subscriptions](#subscriptions) describes. |

Importing the harness seed, [contoso.json](../crates/azure-double-directory/tests/seed/contoso.json), changes its certificate and its member addresses:

```console
$ azure-double tenant import --document contoso.json
tenant                  96105bea-7666-4165-8e4e-220407addb9b
displayName             Contoso Harness
users                   4
groups                  4
applications            2
servicePrincipals       3
appRoleAssignments      2
oauth2PermissionGrants  1
subscriptions           0
etag                    "1"

changes:
  {
    "applications[0].keyCredentials[0].customKeyIdentifier": "added",
    "applications[0].keyCredentials[0].key": "changed",
    "groups[0].members@odata.bind[0]": "changed",
    "groups[0].members@odata.bind[1]": "changed",
    "groups[1].members@odata.bind[0]": "changed",
    "groups[2].members@odata.bind[0]": "changed",
    "groups[2].members@odata.bind[1]": "changed",
    "groups[3].members@odata.bind[0]": "changed"
  }
```

With `--output json`, `changes` is an object in the reply. A document read back with `tenant show` imports with no changes.

An application's `federatedIdentityCredentials` hold up to 20 [federated identity credentials](https://learn.microsoft.com/en-us/graph/api/resources/federatedidentitycredential), following the [limits Microsoft Entra publishes](https://learn.microsoft.com/en-us/entra/workload-id/workload-identity-federation-considerations):

- `id`: a GUID, required, because Azure Double never chooses one.
- `name`: 3 to 120 characters, starting with a letter or a digit, then only letters, digits, hyphens, and underscores. Each name is unique within the application.
- `issuer` and `subject`: required, at most 600 characters each. Each issuer and subject pair is unique within the application.
- `audiences`: exactly one audience of at most 600 characters, normally `api://AzureADTokenExchange`.
- `description`: optional, at most 600 characters.

A document that breaks one of these rules is refused with `400 InvalidInput` and a message that names the field. Microsoft Graph v1.0 reads federated identity credentials from the application's [relationship of that name](https://learn.microsoft.com/en-us/graph/api/resources/application), `/applications/{id}/federatedIdentityCredentials`, not from the application itself, so an application's `resource` form leaves them out and its `document` form keeps them. Azure Double stores the credentials; the token endpoint doesn't accept a federated `client_assertion`, so a workload identity federation sign-in fails.

Each resource reads back in two forms. `resource` is the resource as Microsoft Graph returns it, without the values in the list above. `document` is the resource as a tenant document holds it, with those values, so a document read back with `tenant show` or edited from `document` imports the same tenant. Tenant documents hold test credentials only: never put a real password or secret in one.

`azure-double tenant resource list --tenant <id> --collection <key>` lists one kind of resource, such as `users`. `tenant resource show`, `set`, and `delete` also take `--id <id>` and read or change one resource at a time. `azure-double tenant show --tenant <id>` prints the whole tenant as a tenant document. A resource that another resource refers to, such as a user in a group, can't be deleted until the reference is removed.

### Subscriptions

The `subscriptions` key holds the tenant's subscriptions, in the `Subscription` shape of the [Microsoft.Resources 2022-12-01 specification](https://github.com/Azure/azure-rest-api-specs/blob/66d4f18b07af5a38c8841c9e9494e97573f928b2/specification/resources/resource-manager/Microsoft.Resources/subscriptions/stable/2022-12-01/subscriptions.json). They live in the same directory as the tenant, so every provider that reads the tenant sees the subscriptions that `tenant import` and the management API manage. The portal's [Directory](portal.md#directory) page lists and edits them through the same management API.

```json
"subscriptions": [
  {
    "subscriptionId": "f0c2d8a4-6c1e-4a52-9a43-2a4b0d1c7e01",
    "displayName": "Contoso Test",
    "tenantId": "975b7a10-c962-476d-89ce-5bbafa8c8941",
    "subscriptionPolicies": { "quotaId": "PayAsYouGo_2014-09-01", "spendingLimit": "Off" },
    "tags": { "env": "test" }
  }
]
```

A subscription takes the properties the specification publishes: `id`, `subscriptionId`, `displayName`, `state`, `tenantId`, `subscriptionPolicies` (`locationPlacementId`, `quotaId`, `spendingLimit`), `authorizationSource`, `managedByTenants` (each `{"tenantId": "<GUID>"}`), and `tags`. Azure Double refuses any other property. The rules:

- `subscriptionId` is required and is a GUID. Azure Double stores it in lowercase, and it is the subscription's ID in the management API and the commands, such as `--id` in `tenant resource show`.
- No two subscriptions share a `subscriptionId`, in the same tenant or across tenants.
- `id`, when given, is `/subscriptions/<subscriptionId>`. Azure Double fills it when the document leaves it out.
- `tenantId`, when given, is the tenant the document creates. Azure Double fills it when the document leaves it out.
- `state` is one of `Enabled`, `Warned`, `PastDue`, `Disabled`, and `Deleted`, the values the specification lists. When the document leaves it out, Azure Double uses `Enabled`, the state of an active subscription in [Azure subscription states](https://learn.microsoft.com/en-us/azure/cost-management-billing/manage/subscription-states) and in each example of the specification. The specification sets no default.
- `spendingLimit` is one of `On`, `Off`, and `CurrentPeriodOff`.

Azure Double fills no other property.

Each subscription reads back with the same `resource` and `document`. A `subscriptionId` belongs to one tenant, as in Azure, where [Subscriptions - Get](https://learn.microsoft.com/en-us/rest/api/resources/subscriptions/get?view=rest-resources-2022-12-01) names a subscription by its ID alone. An import or a management API write that adds a subscription another tenant has is refused with `400 InvalidInput`, which names the subscription and the tenant that has it, even when the two changes run at the same moment.

## Listener names

`azure-double request list --help` and `azure-double fault set --help` list every accepted `--host` name, including listeners that start only when requested. These names match the endpoint keys in `azure-double start --output json` when those listeners are running. The `host` inputs in `GET /api/management` publish the same inventory as `choices` with a `value` and a display `label` for each listener. The portal's Faults page uses those choices.

## Fault rules

A *fault rule* makes Azure Double answer chosen requests with an error before the request reaches a provider route, so a test can check how a client copes. `azure-double` registers `Faults` alongside `Management`; an executable that doesn't register `Faults` doesn't get fault rules. A rule names:

- the [listener](#listener-names) whose requests it answers, with `--host`. Without `--host`, the rule answers Microsoft Graph.
- the requests it answers, with `--path`, and optionally `--method` and `--principal`;
- the answer, with `--status`, `--body`, `--header`, and `--retry-after`;
- how many matching requests it answers, with `--count`.

A rule matches the listener a request arrives on, not how it arrives, so it answers over plain HTTP and over HTTPS alike. On the portal listener, a rule never answers the management API under `/api/management`, so a rule can always be changed or deleted; `fault set` refuses such a path.

### Throttle Microsoft Graph

Without `--status` and `--body`, a rule answers with `429 Too Many Requests`, the status Microsoft Graph sends when it [throttles](https://learn.microsoft.com/en-us/graph/throttling) a client:

```console
$ azure-double fault set --name users --path /v1.0/users --count 4 --retry-after 1
```

The next 4 requests to `/v1.0/users` on the Microsoft Graph listener get the throttling response. Then requests reach the Microsoft Graph routes again. The response has `Retry-After: 1` and the body from the [sample response](https://learn.microsoft.com/en-us/graph/throttling#sample-response) in Microsoft Graph's throttling guidance, with the time of the response in `date` and a new `request-id`:

```json
{"error":{"code":"TooManyRequests","innerError":{"code":"429","date":"2026-12-12T03:38:40","message":"Please retry after","request-id":"ff4f5eab-a09e-42b4-83c7-2489bca01337","status":"429"},"message":"Please retry again later."}}
```

By default, the date follows the host clock and request IDs come from a randomly seeded sequence for the instance. An executable embedding Azure Double can supply a [controlled clock and identifier seed](ambient-sources.md) when it constructs `Faults`. Its tests can then reproduce `innerError.date` and the sequence of `innerError.request-id` values. No CLI command or management route changes these inputs.

A test that stops and sets the [service time](#service-time) first checks the exact `innerError.date`: after `time stop` and `time set --instant 2030-01-02T03:04:05Z`, the date is `2030-01-02T03:04:05`, as [`providers_answer_in_service_time`](../crates/azure-double/tests/time.rs) checks. A test can't pin `innerError.request-id`: each one is a new random GUID, and no command or management route sets the instance's random seed. Microsoft Graph's [throttling sample response](https://learn.microsoft.com/en-us/graph/throttling#sample-response) and its [error response](https://learn.microsoft.com/en-us/graph/errors#error-resource-type) show `date` as the time of the response and `request-id` as the ID of the request, and the error response says to code against the `code` properties. So a test checks only the format of `request-id`, a GUID, as `assert_throttled` in [the fault tests](../crates/azure-double/tests/fault.rs) does.

Without `--retry-after`, the response has no `Retry-After` header. The same guidance tells a client what to do then: "If no `Retry-After` header is provided by the response, we recommend implementing an exponential backoff retry policy."

The [raw HTTP integration test](../crates/azure-double/tests/fault.rs) sends four requests for each rule without an SDK. With `--count 3`, it checks that the first three requests get `429` and the fourth gets through the rule to routing. With `--count 4`, it checks that all four get `429`. The test does not verify that a Graph operation runs or that an SDK retries.

### Answer with any error

`--status` takes any error status from 400 to 599, and `--body` the JSON object to answer with: a file, inline JSON that starts with `{`, or `-` for standard input. `--header name=value` adds a header and repeats for more than one:

```console
$ azure-double fault set --name arm-busy --host resourceManager --path '/subscriptions/*/resourceGroups' --status 503 --body '{"error":{"code":"ServiceUnavailable","message":"The service is unavailable."}}' --header x-ms-ratelimit-remaining-subscription-reads=0 --retry-after 5 --count 2
name        arm-busy
host        resourceManager
path        /subscriptions/*/resourceGroups
status      503
header      {"x-ms-ratelimit-remaining-subscription-reads":"0"}
count       2
remaining   2
retryAfter  5
etag        "2"

body:
  {
    "error": {
      "code": "ServiceUnavailable",
      "message": "The service is unavailable."
    }
  }
```

The next 2 requests for the resource groups of any subscription on the Resource Manager listener get this answer, whatever their query string:

```http
HTTP/1.1 503 Service Unavailable
content-type: application/json
retry-after: 5
x-ms-ratelimit-remaining-subscription-reads: 0

{"error":{"code":"ServiceUnavailable","message":"The service is unavailable."}}
```

Azure Resource Manager's [common error schema](https://github.com/Azure/azure-rest-api-specs/blob/6c9cbe1b656158821552dcc822fd366d018680a7/specification/common-types/resource-management/v5/types.json#L125) defines `code` and `message` as properties of `error`, and Resource Manager's [throttling guidance](https://learn.microsoft.com/en-us/azure/azure-resource-manager/management/request-limits-and-throttling#remaining-requests) lists the `x-ms-ratelimit-remaining-subscription-reads` response header, which it returns on read operations with the number of reads the subscription has left. The code, message, and header value in this example are made up, because Azure Double knows no `503` body that Microsoft documents for it.

Azure Double never makes up an error body. So it answers without `--body` only for Microsoft Graph's `429`, whose body Microsoft documents. For any other status or listener, a rule must name its body, and `fault set` refuses one that doesn't:

```console
$ azure-double fault set --name vault --host keyVault --path '/secrets/*' --status 503 --count 1
InvalidInput: Azure Double knows no error body that Microsoft documents for status 503 on keyVault. Give the JSON object to answer with in --body.
```

The answer carries the body as the same JSON value, but not always the same text, because Azure Double writes the JSON again: its spacing and the order of its keys can differ. Every answer has `Content-Type: application/json` unless `--header content-type=...` replaces it. A rule can't set `Retry-After` with `--header`, because `--retry-after` sets it, or a header that the server sets for each connection and body, such as `Content-Length` or `Transfer-Encoding`.

### Choose the requests

A rule matches the request path one segment at a time, ignoring the letter case and the query string. A `*` segment matches any one segment, so `/v1.0/users/*/memberOf` matches the groups of every user. `--method GET` limits the rule to one method. `--principal <object ID>` limits it to one caller: the user or service principal whose ID is in the `oid` claim of the request's bearer token. The [access token claims reference](https://learn.microsoft.com/en-us/entra/identity-platform/access-token-claims-reference) describes `oid` as the requestor's immutable identifier, which Microsoft Graph returns as the user's `id`. A request without a token doesn't match a rule with a principal. When several rules match, the one whose name sorts first answers.

A rule also answers a route that no provider serves, so a test can fake an error there instead of the `501` that a service listener otherwise answers, as [Routes](providers.md#routes) describes.

### Watch and change rules

`azure-double fault show` and `fault list` show each rule's `remaining` count. Each answered request lowers it, which also changes the rule's etag, so read a rule again before you change or delete it. When requests race for a rule's last answers, exactly `count` of them get the error. Changing a rule with `fault set --if-match` starts its count again.

```console
$ azure-double fault list
NAME      HOST             PATH                             STATUS  HEADER                                               COUNT  REMAINING  RETRY-AFTER  ETAG
arm-busy  resourceManager  /subscriptions/*/resourceGroups  503     {"x-ms-ratelimit-remaining-subscription-reads":"0"}  2      2          5            "2"
users     graph            /v1.0/users                                                                                   4      4          1            "1"
```

## Service time

Every instance has one *service clock*. The host owns it and shares it with every provider it serves and with the fault rules, so the tokens a provider issues, the lifetimes a provider checks, and the `date` in a throttling answer all read the same time. Until a command changes it, the service clock follows the host's clock, so an instance that no one sets behaves as if it had no clock of its own. The `azure-double time` commands implement the [clock operations](design/ambient-conditions.md#clock-operations) in the design:

| Command | Route | Clock operation | Effect |
|---|---|---|---|
| `azure-double time show` | `GET /api/management/time` | Read | Prints the service instant and mode. |
| `azure-double time set --instant <UTC>` | `PUT /api/management/time` | Set | Moves the service time to any instant, earlier or later, and keeps the clock running or stopped. |
| `azure-double time stop` | `POST /api/management/time/stop` | Stop | Stops the service time at its current instant. |
| `azure-double time run` | `POST /api/management/time/run` | Run | Resumes a stopped clock from the instant it stopped at. A running clock is unchanged. |
| `azure-double time synchronize` | `POST /api/management/time/synchronize` | Synchronize | Follows the host's clock again, running. |

Each command prints the clock as `show` does. `mode` is `systemSynchronized` while the clock follows the host, `overriddenRunning` while it advances from a set instant at the host's rate, and `overriddenStopped` while it stays at one instant:

```console
$ azure-double time stop
instant  2026-12-12T17:33:35.340Z
mode     overriddenStopped
etag     "2"
$ azure-double time set --instant 2030-01-02T03:04:05Z
instant  2030-01-02T03:04:05.000Z
mode     overriddenStopped
etag     "3"
$ azure-double time synchronize
instant  2026-12-12T17:33:35.634Z
mode     systemSynchronized
etag     "5"
```

`--instant` takes a UTC time written `YYYY-MM-DDTHH:MM:SSZ`, with up to three fraction digits, from `1970-01-01T00:00:00Z` through `9999-12-31T23:59:59.999Z`, and sets the clock to exactly that instant. Any other text, a fourth fraction digit, an offset such as `+00:00`, a date that doesn't exist, or an instant outside that range answers `400 InvalidInput` and leaves the clock unchanged. The API takes the same value as `{"instant":"2030-01-02T03:04:05Z"}`; `stop`, `run`, and `synchronize` take an empty object, `{}`.

See [Versions and If-Match](#versions-and-if-match) for how to make a clock change conditional.

The service clock moves only the time Azure Double reads. It never changes the host's clock, and [released clients keep their own clocks](design/ambient-conditions.md#released-clients): an SDK still checks a token's expiry and refreshes it with its own time, and a browser checks certificates with its own. `azure-double time synchronize` removes the offset between the issuer's clock and the host's: the tokens a provider issues afterward carry `iat`, `nbf`, and `exp` measured from the host's time. It establishes nothing else: whether a client authenticates or accepts a token still depends on everything else that client checks.

Token lifetimes are where this matters most. The authority's token responses carry `expires_in`, a duration in seconds from issuance, and moving the service clock does not change the duration in `expires_in`. The managed identity responses carry timestamps on the service clock: the IMDS response carries `expires_on` and `not_before` beside `expires_in`, and the App Service response carries `expires_on` alone. A token's own `nbf` and `exp` claims are timestamps on the service clock too. A released SDK checks expiry against its own wall clock, so while the service clock is away from the host's, a client that compares those timestamps with its own clock sees the token start or expire early or late. Moving the clock doesn't change the timestamps in a token that was already issued, so a test that uses a released client after moving the service clock runs `azure-double time synchronize` before it obtains a fresh token.

### Reproduce token expiry without waiting

A test that checks how a provider refuses an expired token, code, or session doesn't wait for it to expire. It moves the service time past the lifetime instead:

1. Get the token, code, or session from the provider while the clock follows the host.
2. Run `azure-double time stop`, then `azure-double time set --instant <later>` with an instant at or after the expiry. A token whose `exp` is that instant is already expired, as [RFC 7519](https://www.rfc-editor.org/rfc/rfc7519#section-4.1.4) defines.
3. Send the token. The provider reads the service time and refuses it with the error it documents for an expired token.
4. Run `azure-double time synchronize`. The issuer's clock offset goes away: new tokens carry `iat` and `nbf` near the host's time again.

The [example provider](../crates/azure-double-provider-example/tests/token_lifetime.rs) checks these steps through the CLI as a lifetime check: its managed identity token is refused with `401` and `WWW-Authenticate: Bearer error="invalid_token", error_description="The token expired"` once the service time reaches its `exp`, and after `time synchronize` a new token carries `iat` and `nbf` between the host times read before and after and passes the example's lifetime check. No released client signs in, so the example checks lifetimes only. A test that needs host time to run on, such as one that also uses a released client, can set a running clock instead of a stopped one: `time set` keeps the mode it finds.

A provider that issues or checks anything with a lifetime takes the shared clock as a `ServiceClock` and reads `clock.now()` wherever it would read the time, as [Providers](providers.md) and the example's `Example::with_clock` show.

## Feature flags

A feature flag keeps functionality in preview off until a test turns it on. Every instance has one set of flags, which [crates/azure-double-flags/src/lib.rs](../crates/azure-double-flags/src/lib.rs) declares, and each flag starts on only when the declaration says it's on by default. The `azure-double flag` commands list the flags and turn one on or off in the running instance:

| Command | Route | Effect |
|---|---|---|
| `azure-double flag list` | `GET /api/management/flags` | Lists every flag: what it guards, its versions, and whether it's on. |
| `azure-double flag show --name <name>` | `GET /api/management/flags/{name}` | Prints one flag. |
| `azure-double flag set --name <name> --on <true\|false>` | `PUT /api/management/flags/{name}` | Turns the flag on or off. |

```console
$ azure-double flag list
NAME  DESCRIPTION                                                                           ADDED  REMOVE-BY  ON     ETAG
test  Guards no functionality. Tests and people turn it on and off to try the flag system.  0.1.0  1.0.0      false  "1"
$ azure-double flag set --name test --on true
name         test
description  Guards no functionality. Tests and people turn it on and off to try the flag system.
added        0.1.0
removeBy     1.0.0
on           true
etag         "2"
```

`added` is the version that added the flag, `onByDefault` the version that turned it on by default, and `removeBy` the version by which the flag and the code it guards are removed. A flag that's off by default has no `onByDefault`. [Feature flags](design/feature-flags.md) explains how long a flag lives. The `test` flag guards no functionality, so turning it on changes nothing but the flag.

The API takes the same change as `{"on":true}`. A change lasts until the instance stops, and every instance starts from the declaration. See [Versions and If-Match](#versions-and-if-match) for how to make a flag change conditional. A name that no flag has answers `404 NotFound`. The portal's [Feature flags](portal.md#feature-flags) page shows the same flags, with a switch for each.

## Request log

Each listener records every request it answers: the portal and its management API, Resource Manager, the sign-in authority, Microsoft Graph, and Key Vault. When a client fails against Azure Double, the log shows which of its requests arrived, where they went, and what answered them.

```console
$ azure-double request list
TIME                      HOST             METHOD  PATH                                QUERY                                            STATUS  DURATION-MS  ANSWERED-BY
2026-12-12T08:52:42.822Z  resourceManager  GET     /subscriptions/0000/resourceGroups  api-version=2021-04-01                           501     0            unrouted
2026-12-12T08:52:43.028Z  graph            GET     /v1.0/me                            $select=REDACTED                                 501     0            unrouted
2026-12-12T08:52:43.200Z  authority        GET     /common/discovery/instance          api-version=1.1&authorization_endpoint=REDACTED  501     0            unrouted
2026-12-12T08:52:43.364Z  portal           PUT     /api/management/faults/arm-busy                                                      200     0            management
2026-12-12T08:52:43.533Z  resourceManager  GET     /subscriptions/0000/resourceGroups  api-version=2021-04-01                           503     0            fault:arm-busy
```

Each entry has these fields:

| Field | What it holds |
|---|---|
| `time` | When the request arrived, in UTC to the millisecond, read from the host's clock. |
| `host` | The [listener](#listener-names) that answered. |
| `method` and `path` | The request's method and path, without the query string. |
| `query` | The query string with only the value of `api-version` kept. Every other value reads `REDACTED`, because a query can carry a code, a secret, or a token. A parameter that isn't a plain name, `=`, and a value, such as a bare token, a name with no value, or a percent-encoded name, reads `REDACTED` whole, and so does an `api-version` whose value doesn't look like a version. An empty string when the request had no query. |
| `status` | The HTTP status code of the answer. |
| `durationMs` | Whole milliseconds from arrival to answer. |
| `answeredBy` | `route:<id>` for a provider route, by the route's ID; `fault:<name>` for a [fault rule](#fault-rules), by its name; `interceptor` for another provider interceptor; `management` for the management API; `portal` for the portal's pages and `/api/status`; `identity-header` when the [managed identity listener](start-azure-double.md#run-the-managed-identity-listener) refuses an App Service token request without its secret; `metadata-header` when it refuses an IMDS request without `Metadata: true`; `unrouted` when nothing serves the path or the method; or `misdirected` when an HTTPS listener answers `421 Misdirected Request` ([RFC 9110, section 15.5.20](https://www.rfc-editor.org/rfc/rfc9110#section-15.5.20)) because no host on it has the name the request names, or the name differs from the TLS handshake's ([CLI guide](start-azure-double.md#share-a-port-among-https-services)). A `misdirected` entry's `host` is the host whose name the client sent in the handshake, or else the first host on that listener. |

The log never records headers, bodies, tokens, or credentials.

A request appears when its answer is ready, so the list is in the order requests were answered, oldest first, and a slow request can follow one that arrived after it. A request whose client disconnects before the answer is ready isn't recorded. A `request list` call doesn't see itself; the next call does.

### Read the Activity Log

`azure-double monitor activity-log list` lists the Resource Manager writes in the request log as events in [Azure Monitor's Activity Log](https://learn.microsoft.com/en-us/azure/azure-monitor/fundamentals/activity-log), oldest first. A request becomes an event when it is a `PUT`, `PATCH`, or `DELETE` on the Resource Manager listener, it names a resource group or a resource, and it wasn't refused for want of a route or a listener. A read, a write that nothing served (`unrouted`), and a `421` (`misdirected`) are in the request log and not in the Activity Log. An event dates from the [service time](#service-time) at which the write ended, and its `correlationId` is the `x-ms-correlation-request-id` the response carried when that was a GUID. Each event's `properties.requestSequence` is the number of its request in the log, which `--after` takes to read the next page, and `azure-double request show --sequence <n>` returns that request. [Azure Monitor emulation](providers/monitor/README.md) lists what the events hold and what they leave out.

### Choose the entries

Every option narrows the list, and they combine:

- `--host <listener>` keeps the requests to one [listener](#listener-names).
- `--status <code>` keeps the requests answered with one status, such as `501`.
- `--since <time>` keeps the requests that arrived at or after a UTC time, such as `2026-01-31T09:30:00Z` or an entry's `time`.
- `--limit <n>` keeps the newest `n` entries that match, or with `--after`, the oldest `n`.
- `--after <sequence>` keeps the requests after the one with that sequence, as [Follow the log](#follow-the-log) explains.

```console
$ azure-double request list --status 501 --limit 1 --output json
[{"answeredBy":"unrouted","durationMs":0,"host":"authority","method":"GET","path":"/common/discovery/instance","query":"api-version=1.1&authorization_endpoint=REDACTED","status":501,"time":"2026-12-12T08:52:43.200Z"}]
```

The same list over HTTP is `GET /api/management/requests?status=501&limit=1`. A listener name that doesn't exist, a status outside 100 to 599, a time that isn't UTC, a limit below 1, or an `after` below 0 gets `400 InvalidInput`.

### Follow the log

A reader that follows the log, such as a view that draws each request as it's answered, reads it forward by sequence. Each request has a sequence: its number in the log, counting from 1, the same number an Activity Log event's `properties.requestSequence` gives. With `--after <sequence>`, the list holds the requests after that one, oldest first, and each entry adds its `sequence` and, when the answer carried a GUID in `x-ms-correlation-request-id`, its `correlationId`. Start with `--after 0`, then pass the sequence of the last entry you read. If a page is empty, poll again with the same cursor.

A request takes its sequence when its answer is ready and enters the log a moment later. A page stops before an earlier request that can still enter the log. Filters can omit entries, and polling can't recover entries the ring has overwritten: once a request leaves the log, the next page starts at the oldest one the log still holds.

To read two pages, start Azure Double with a port option for each listener. A port option serves its listener over plain HTTP, so `curl` needs no certificate:

```shell
azure-double start --portal-port 7400 --resource-manager-port 7401 --authority-port 7402 --graph-port 7403 --key-vault-port 7404
```

From another terminal, read `/v1.0/me` from Microsoft Graph without a token, add a fault rule named `arm-busy` that answers a resource group `PUT` with `409` and an `x-ms-correlation-request-id` header, send that `PUT`, and read the log forward two requests at a time:

```shell
curl -s -o /dev/null -w '%{http_code}\n' 'http://localhost:7403/v1.0/me?$select=displayName'
azure-double fault set --name arm-busy --host resourceManager --method PUT --path '/subscriptions/*/resourceGroups/*' --status 409 --body '{"error":{"code":"Conflict","message":"The resource group is busy."}}' --header x-ms-correlation-request-id=3f2c8a5e-0000-4000-8000-000000000001 --count 1
curl -s -o /dev/null -w '%{http_code}\n' -X PUT 'http://localhost:7401/subscriptions/00000000-0000-0000-0000-000000000001/resourceGroups/rg1?api-version=2021-04-01'
azure-double request list --after 0 --limit 2 --output json
azure-double request list --after 2 --limit 2 --output json
curl -s 'http://127.0.0.1:7400/api/management/requests?after=2&limit=2'
```

The first page holds requests 1 and 2: the Graph read, which `route:me` answered with `401`, and the `fault set` call, a `PUT` on the `portal` host that `management` answered with `200`. The second page holds request 3 and request 4. Request 3 is the resource group `PUT`, with `status` `409`, `answeredBy` `fault:arm-busy`, and the rule's header value as its `correlationId`. Request 4 is the first `request list` call. The last `curl` reads the same second page over HTTP. Each entry also has the fields that every list shows, such as `time` and `durationMs`.

`azure-double request show --sequence <n>`, or `GET /api/management/requests/<n>`, returns the one request with that sequence, with its `sequence` and `correlationId` as `--after` shows them. A sequence that isn't a whole number from 1 gets `400 InvalidInput`, and one the log no longer holds, or hasn't reached, gets `404 NotFound`.

### How much it keeps

Azure Double keeps the newest 1,000 entries in memory. When a 1,001st request is answered, the oldest entry goes. Nothing is written to disk unless you ask, and the log empties when Azure Double stops.

To keep every entry, start Azure Double with `--request-log <path>`. It appends each entry to that file as one line of JSON, with the fields that a list without `--after` returns and in the same order as the API, and creates the file if it's missing. On Linux and macOS it creates the file readable and writable only by its owner; on Windows the new file takes the permissions of its folder. An existing file keeps its permissions and its earlier lines. If the file can't be opened, `azure-double start` stops before it binds any listener. If a later write fails, Azure Double warns once on standard error, stops writing the file, and keeps the in-memory log.

```shell
azure-double start --request-log requests.jsonl
```

### Troubleshoot a failing client

When a client fails against Azure Double, start with the request log:

1. Run `azure-double request list --status 501`. An `unrouted` entry there is a request for a path that Azure Double doesn't serve. Its host, method, and path show whether the client sent it to the wrong listener or used a route that Azure Double doesn't emulate. `--status 405` lists the requests whose method the route doesn't accept.
2. Look for the client's requests at all. If none arrived, the client never reached Azure Double: check its endpoint settings, the `az cloud` registration, host names, and certificates for HTTPS.
3. Check `answeredBy` on the errors. A `fault:<name>` entry came from a fault rule that's still set; `azure-double fault list` shows it.
4. Compare `api-version` with the versions the provider serves, and `time` with the client's own log, to match each failure to its request.
5. For a long run, or one that ends before you look, start with `--request-log <path>` and read the file afterward.
