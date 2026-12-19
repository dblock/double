# Azure Double overview

Azure Double provides local test doubles for Azure applications. It has two parts. The emulators are local fakes of Azure services that an application's tests call in place of Azure. The factory builds each emulator and checks it with released Azure clients. This page is the entry point to the documentation for people who test an application with Azure Double. It says what the emulators are and links each user page and each service. People who change Azure Double start from the [contribution guide](../CONTRIBUTING.md#documentation-for-contributors).

[Why Azure Double?](motivation.md) explains why the project pairs local emulators with a factory that checks their behavior. [Supported functionality](supported-functionality.md) lists each emulated service and its status.

The [README](../README.md) shows how to install Azure Double and start it, and carries the warning that it is for development and testing only.

## The emulators

An emulator is a stateful local fake of one Azure service. Tests reach it through local endpoints with unmodified published Azure clients, without external network access. A test controls each input the emulator reads from its surroundings, such as the current time or the caller's location. The [project scope](#project-scope) names the first services.

| Page | What it covers |
|---|---|
| [Get started](getting-started.md) | Build and install Azure Double on Linux or Windows, start it, check that it runs, load a tenant, get an access token from the sign-in authority, send a Microsoft Graph group check with it, read the request log, and clean up. `cargo xtask guide-check` runs every Linux command on the page |
| [Run in a container](container-image.md) | Load a release image or build one locally, run it, export its root certificate, and import a tenant |
| [CLI guide](cli.md) | Find the task you need: [install or build the CLI](install-cli.md), [check a tenant document](check-tenant-document.md), [manage the installation root](manage-installation-root.md), or [read CLI output](cli-output.md) |
| [Start Azure Double](start-azure-double.md) | The listeners that `azure-double start` runs, their default ports, and the options that change them |
| [Manage Azure Double](management.md) | The management API and the commands it generates: how a person, a script, or an agent reads and changes tenants, fault rules, and the service time and reads the request log, how a provider declares its operations, and who may call them |
| [Management reference](management-reference.md) | Every management command with its HTTP request, options, and output, generated from the declarations |
| [Mail](mail.md) | The fake email system: why it speaks no mail protocol, how a provider sends a message to per-address inboxes through the Rust `Mailbox`, and what the mailbox covers on the five surfaces |
| [Portal](portal.md) | The local portal's launch path, live runtime status, navigation, keyboard use, and appearance, and the Management, Directory, and Faults pages that change what the services hold, and the Feature flags page that turns functionality in preview on or off, each action paired with its matching command |

### Services

Each emulated service has a page for test authors. It lists the operations the emulator serves, the released client setup, the acceptance scenarios, and the differences from Azure.

| Page | What it covers |
|---|---|
| [Microsoft Entra ID authority](services/entra/README.md) | [Pick a local test account](services/entra/README.md#local-sign-in), HTTPS sign-in, application tokens, signing keys, and local protocol tests |
| [Azure Resource Manager](services/arm/README.md) | Discover local service endpoints when registering a cloud with the Azure CLI |
| [Microsoft Graph](services/graph/README.md) | Directory reads, membership checks, and released-client coverage |
| [Azure Key Vault](services/key-vault/README.md) | Operation coverage, released-client coverage, and differences from Azure for Azure Key Vault |
| [Azure DevOps](services/azure-devops/README.md) | Opt-in project and Git workflows by organization and project, PR fixtures, and local extension hosting |

## Project scope

The project's plan has two parts:

- A local environment with one CLI and management experience for Azure control-plane and data-plane fakes.
- An installable Copilot plugin to help contributors research service contracts, build additional emulators, and verify them with real clients.

The compatibility goals are unmodified published [Azure SDKs](https://azure.github.io/azure-sdk/), [custom cloud registration](https://learn.microsoft.com/en-us/cli/azure/cloud#az-cloud-register) through [Azure CLI](https://learn.microsoft.com/en-us/cli/azure/what-is-azure-cli), HTTP where the client's security checks allow it and HTTPS where required, and operation without external network access.

The initial service focus is the required subsets of [Azure Resource Manager](https://learn.microsoft.com/en-us/azure/azure-resource-manager/management/overview) providers, [Microsoft Entra ID](https://learn.microsoft.com/en-us/entra/fundamentals/whatis), [Microsoft Graph](https://learn.microsoft.com/en-us/graph/overview), [Azure Key Vault](https://learn.microsoft.com/en-us/azure/key-vault/general/overview), and [managed identities for Azure resources](https://learn.microsoft.com/en-us/entra/identity/managed-identities-azure-resources/overview), where the [Azure Instance Metadata Service](https://learn.microsoft.com/en-us/azure/virtual-machines/instance-metadata-service?tabs=linux) issues tokens for a managed identity.

When Microsoft provides an emulator or local runtime, the factory is designed to integrate it. Examples include [Azurite](https://learn.microsoft.com/en-us/azure/storage/common/storage-use-azurite) for Azure Storage and the local host for Azure Functions.

## The factory

The factory builds each emulator and checks it with released Azure clients. Contributors run it. The [contribution guide](../CONTRIBUTING.md#the-factory) describes it and links its design, its workflows, and its checks.

## Principles and values

The [design principles](design/principles.md) decide Azure Double's design, the triage of feature requests, and pull request reviews. They're listed in priority order, and each has a test question. The [values](design/values.md) explain that order and show how conflicts between principles are resolved.

## Contributing

The [contribution guide](../CONTRIBUTING.md) says how to build and check the workspace and open a pull request. Its [documentation for contributors](../CONTRIBUTING.md#documentation-for-contributors) links the architecture, the design documents, and the development tasks.
