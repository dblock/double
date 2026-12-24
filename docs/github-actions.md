# Run Azure Double in GitHub Actions

The repository is a [GitHub Action](https://docs.github.com/en/actions) that starts Azure Double in a job, waits until it is ready, and makes later steps trust its certificate. It runs on x86-64 and arm64 Linux runners that have [Podman](https://podman.io/), such as the Ubuntu runners that GitHub hosts.

```yaml
steps:
  - uses: Azure/double@main
  - run: curl -sS http://127.0.0.1:7400/api/status
```

`@main` takes the newest version of the action. To keep the action unchanged between runs, name a full commit SHA in its place.

## Choose the Azure Double Version

The action runs one release image, which the `image` default in [action.yml](../action.yml) pins by digest, so a new release doesn't change a job until the action changes. To run another [release](releases.md), give the `image` input its tag and digest. The input also takes an image that an earlier step built:

```yaml
- uses: Azure/double@main
  with:
    image: localhost/azure-double:dev
```

## Use the Services

Later steps reach the services at the addresses in the table. Each address is also an output of the step.

| Output | Value |
|---|---|
| `portal-url` | `http://127.0.0.1:7400/` |
| `resource-manager-url` | `https://localhost:7401/` |
| `authority-url` | `https://localhost:7402` |
| `graph-url` | `https://localhost:7403/` |
| `key-vault-url` | `https://localhost:7404` |
| `certificate` | The path of the root certificate |
| `ca-bundle` | The path of the [bundle](#certificate-variables) |
| `container-id` | The ID of the container that the step created |

The container is named `azure-double`, so `podman exec azure-double azure-double` runs the [management commands](management.md). To sign in with the [Azure CLI](https://learn.microsoft.com/en-us/cli/azure/), import a tenant and register the cloud:

```yaml
- uses: Azure/double@main
- env:
    AZURE_CORE_INSTANCE_DISCOVERY: 'false'
    AZURE_CONFIG_DIR: ${{ runner.temp }}/azure-cli
  run: |
    podman exec azure-double azure-double init --directory /tmp/seed
    podman exec azure-double azure-double tenant import --document /tmp/seed/tenant.json
    az cloud register --name AzureDouble --endpoint-resource-manager https://localhost:7401/ --endpoint-active-directory https://localhost:7402 --endpoint-active-directory-resource-id https://management.core.windows.net/ --endpoint-microsoft-graph-resource-id https://localhost:7403/ --skip-endpoint-discovery
    az cloud set --name AzureDouble
    az login --service-principal --username 33333333-3333-4333-8333-333333333333 --password not-a-real-secret --tenant 11111111-1111-4111-8111-111111111111 --output none
    az account list --output table
```

`AZURE_CORE_INSTANCE_DISCOVERY=false` also turns off authority validation in the Azure CLI (see [Instance discovery](services/entra/README.md#instance-discovery)), so the action doesn't set it for the job. Every later step that runs `az` against Azure Double needs it, and needs the same `AZURE_CONFIG_DIR`, which holds the sign-in:

```yaml
- env:
    AZURE_CORE_INSTANCE_DISCOVERY: 'false'
    AZURE_CONFIG_DIR: ${{ runner.temp }}/azure-cli
  run: az group list --output table
```

## Certificate Variables

The action sets three variables for the rest of the job. It changes no trust store.

| Variable | Value | Read by |
|---|---|---|
| `SSL_CERT_FILE` | The bundle | curl, and OpenSSL programs such as Python and [.NET](https://learn.microsoft.com/en-us/dotnet/) on Linux |
| `REQUESTS_CA_BUNDLE` | The bundle | The Azure CLI and Python's requests |
| `NODE_EXTRA_CA_CERTS` | The root certificate | Node.js |

A job that already sets `REQUESTS_CA_BUNDLE`, `SSL_CERT_FILE`, or `NODE_EXTRA_CA_CERTS` keeps those certificates in the new files. The bundle also holds the runner's public certificate authorities, unless the job sets both `REQUESTS_CA_BUNDLE` and `SSL_CERT_FILE`. Java reads its own keystore, so import the file that the `certificate` output names with `keytool`.

## When It Fails

The step stops when Azure Double isn't ready after 60 tries, one second apart, or when its container exits. It prints the container's log and removes the container. It removes only a container that it created. The start fails when a container named `azure-double` already exists, or when another process or container uses a port from 7400 to 7404. To run the action twice in one job, remove the first container before the second step. A failed step leaves nothing to remove.

## Remove Azure Double

A self-hosted runner outlives the job, so remove the container at the end of the job. Remove it by the ID that the step returns, not by name. After a failed start, the name `azure-double` can belong to a container that another job created:

```yaml
- uses: Azure/double@main
  id: double
- run: curl -sS http://127.0.0.1:7400/api/status
- if: always() && steps.double.outputs.container-id
  env:
    CONTAINER: ${{ steps.double.outputs.container-id }}
  run: podman rm --force --ignore "$CONTAINER"
```
