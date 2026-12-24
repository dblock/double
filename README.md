<div align="center">

<img src="assets/azure-double.svg" alt="Azure Double mark: a blue tilted cube with a half-filled white circle" width="180">

# Azure Double

**Real tests. Fake cloud.**

[![Coverage](https://coveralls.io/repos/github/Azure/double/badge.svg?branch=main)](https://coveralls.io/github/Azure/double?branch=main)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE.TXT)

</div>

> **Experimental, for development and testing only.** All commands, output, and behavior may change in any version. Don't use in production or as a substitute for Azure services, and never enter production credentials.

**Local test doubles for Azure applications.**

Azure Double lets you test Azure applications locally, with control over identity, resource state, and failure scenarios. Its goal is a small, hermetic environment that published Azure clients can use through local endpoints. For more details on its motivation, see [Why Azure Double?](docs/motivation.md).

The name comes from *test doubles*: substitutes for a dependency during testing. Azure Double focuses on **fakes**, which implement useful service behavior so an application can exercise its real interactions.

## Installation

Azure Double runs in a container. Install [Podman](https://podman.io/docs/installation) ([or Docker](docs/docker.md)). On a Mac or Windows, run `podman machine init` once, then `podman machine start`.

Pushes to `main` that pass CI also publish [next pre-releases](docs/releases.md#next-pre-releases) on the [releases page](https://github.com/Azure/double/releases), which the block below never pulls. To build Azure Double from its source code or run its command-line tool on your machine instead, follow [Build Azure Double from Source](docs/building.md).

To pull the latest release and start it, paste this in Bash or PowerShell. Paste it again later to replace it with a newer release. That removes the running Azure Double and everything it holds.

```shell
podman rm -f --ignore double
podman run -d --name double --read-only --pull=newer -p 127.0.0.1:7400-7404:7400-7404 ghcr.io/azure/double:latest
podman logs double
```

Open http://127.0.0.1:7400/ to access the Azure Double portal. Stop Azure Double with `podman rm -f double`.

## Usage

The [Azure CLI](https://learn.microsoft.com/cli/azure/) can sign in to Azure Double as a fictional test app and list the test tenant's subscription. With Azure Double running, paste this in Bash or PowerShell. It adds a fictional tenant to the container, starts the Azure CLI from Microsoft's container image on Azure Double's network, and signs in. You need no Azure CLI of your own, and one you installed stays unchanged:

```shell
podman exec double azure-double init --directory /tmp/seed
podman exec double azure-double tenant import --document /tmp/seed/tenant.json
podman run --detach --replace --name az --network container:double -e AZURE_CORE_INSTANCE_DISCOVERY=false -e REQUESTS_CA_BUNDLE=/tmp/root.pem mcr.microsoft.com/azure-cli:2.94.1@sha256:32a819682322c5479caff119b47bf5d74ee2c745f779220b719046560c37903a sleep infinity
podman exec double azure-double certificate export | podman exec -i az sh -c 'cat > /tmp/root.pem'
podman exec az az cloud register --name AzureDouble --endpoint-resource-manager https://localhost:7401/ --endpoint-active-directory https://localhost:7402 --endpoint-active-directory-resource-id https://management.core.windows.net/ --endpoint-microsoft-graph-resource-id https://localhost:7403/ --skip-endpoint-discovery
podman exec az az cloud set --name AzureDouble
podman exec az az login --service-principal --username 33333333-3333-4333-8333-333333333333 --password not-a-real-secret --tenant 11111111-1111-4111-8111-111111111111 --output none
podman exec az az account list --output table
```

The last command prints the subscription `Contoso Test`. Run other `az` commands the same way, with `podman exec az az`, and remove the Azure CLI container with `podman rm -f az`. [Getting Started](docs/getting-started.md) shows an Azure CLI on your machine and your own application.

## Documentation

The pages run from why to reference. Read down the list, or jump to the one you need.

| Page | What it covers |
|---|---|
| [Why Azure Double?](docs/motivation.md) | Why test locally, how to judge a fake, what Azure Double covers, and prior art |
| [Getting Started](docs/getting-started.md) | Run other Azure CLI commands, sign in with an Azure CLI on your machine in Bash or PowerShell, and point your own application at a service |
| [Services](docs/services.md) | Each emulated service, its status, and its operations. Each service has a folder that covers what it serves, how to point a released client at it, and its differences from Azure. Azure Double supports only what this page shows |
| [Samples](docs/samples/contoso-dotnet.md) | Small apps that sign a user in against Azure Double with released Azure clients, each started with one command in its own dev container |
| [Run Azure Double in a Container](docs/container-image.md) | Pin a version, check a release image against its checksums, build the image locally, and import a tenant |
| [Run Azure Double with Docker](docs/docker.md) | Pull and run the release image with Docker in place of Podman |
| [Run Azure Double in GitHub Actions](docs/github-actions.md) | Start Azure Double in a job with one step, choose its version, and sign in with the Azure CLI |
| [Build Azure Double from Source](docs/building.md) | Build, install, and start Azure Double on Linux or Windows, and run a first request against it |
| [Start Azure Double](docs/start-azure-double.md) | The listeners that `azure-double start` runs and the options that change them |
| [Manage Azure Double](docs/management.md) | Read and change tenants, fault rules, and the service time, and read the request log, from a command, a script, or an agent |
| [Mail](docs/mail.md) | The fake email system: why it speaks no mail protocol, how a provider sends a message to per-address inboxes, and what the mailbox covers on the five surfaces |
| [Portal](docs/portal.md) | The local web page that shows status and changes what the services hold |
| [CLI guide](docs/cli.md) | Every `azure-double` command, HTTPS listeners, and exit statuses |
| [Management reference](docs/management-reference.md) | Every management command with its HTTP request, options, and output |

## Contributing

Read the [contribution guide](CONTRIBUTING.md) to build the workspace, run its checks, or open an issue or pull request. It links the pages for contributors: the architecture, the design documents, the development tasks, and the factory that builds the emulators.

This project follows the [Microsoft Open Source Code of Conduct](CODE_OF_CONDUCT.md).

## Support and security

See [support](SUPPORT.md) for questions and bug reports. Report security vulnerabilities privately using the instructions in [SECURITY.md](SECURITY.md). Never report one in a public issue.

## License

This project is licensed under the [MIT License](LICENSE.TXT).

## Trademarks

This project may contain trademarks or logos for projects, products, or services. Authorized use of Microsoft trademarks or logos is subject to and must follow [Microsoft's Trademark & Brand Guidelines](https://www.microsoft.com/legal/intellectualproperty/trademarks/usage/general). Use of Microsoft trademarks or logos in modified versions of this project must not cause confusion or imply Microsoft sponsorship. Any use of third-party trademarks or logos is subject to those third parties' policies.
