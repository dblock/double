<div align="center">

<img src="assets/azure-double.svg" alt="Azure Double mark: a blue tilted cube with a half-filled white circle" width="180">

# Azure Double

**Real tests. Fake cloud.**

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE.TXT)

</div>

> **Experimental.** Azure Double is an experimental project. Its commands, output, and behavior may change in any version.

**Local test doubles for Azure applications.**

Azure Double is a project for testing Azure applications locally, with control over identity, resource state, and failure scenarios. Its goal is a small, hermetic environment that published Azure clients can use through local endpoints. For more details on its motivation, see [Why Azure Double?](docs/motivation.md).

The name comes from *test doubles*: substitutes for a dependency during testing. Azure Double focuses on **fakes**, which implement useful service behavior so an application can exercise its real interactions.

> **For development and testing only. Do not use in production or as a substitute for Azure services. Never enter production credentials.**

## Installation

Azure Double has no published release. Build and install it from its source code on [Azure Linux](https://learn.microsoft.com/en-us/azure/azure-linux/intro-azure-linux) 4 with an x86-64 processor. On another version of Azure Linux or another Linux distribution, install the same packages with its package manager. On Windows, follow [Set up Windows](docs/getting-started.md#set-up-windows) and [Install on Windows](docs/getting-started.md#install-on-windows), or build in the [Azure Linux 4 dev container](CONTRIBUTING.md#use-the-dev-container). To build a Windows archive that runs without a Rust toolchain, see [Run the CLI on Windows](docs/install-cli.md#run-the-cli-on-windows). These steps are for Linux:

1. Install Git, the C compiler and linker that Rust uses, and curl. Then install [rustup](https://rustup.rs/), which installs Rust, and put its commands on the `PATH` of this terminal:

   ```bash
   sudo dnf install -y git gcc curl
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
   . "$HOME/.cargo/env"
   ```

2. Get the source code and go to its folder:

   ```bash
   git clone https://github.com/Azure/double.git "$HOME/double"
   cd ~/double
   ```

3. Build the installer. The first run installs the Rust version that the repository asks for and downloads the libraries:

   ```bash
   cargo xtask package
   ```

4. Run the installer. It copies `azure-double` to `~/.local/bin`:

   ```bash
   sh target/package/azure-double-0.1.0-x86_64-unknown-linux-gnu-install.sh
   ```

   ```console
   Installed azure-double 0.1.0 in /home/dev/.local/bin/azure-double.
   ```

   The installer installs only into a folder that is on `PATH`. If it says that `~/.local/bin` is not on `PATH` and that nothing was installed, add that folder to `PATH` and run the installer again.

[Get started](docs/getting-started.md) explains each step and shows what each command prints.

## Usage

1. Start Azure Double. It prints the address of the portal and of each fake, and runs until you press Ctrl+C:

   ```bash
   azure-double start
   ```

   ```console
   Azure Double is running on this machine. It never stands in for Azure in production.

     Portal             http://127.0.0.1:7400/
     Resource Manager   http://localhost:7401/
     Sign-in authority  http://localhost:7402/
     Microsoft Graph    http://localhost:7403/
     Key Vault          http://localhost:7404/
   ...
   ```

2. In a second terminal, ask the portal for its status. `"status":"ready"` means that Azure Double is ready for requests:

   ```bash
   curl -sS http://127.0.0.1:7400/api/status
   ```

   ```console
   {"status":"ready","version":"0.1.0","portal":{"status":"running","address":"http://127.0.0.1:7400/"},"capabilities":["directory check"]}
   ```

3. Run a first test. [Try it: check a group membership](docs/getting-started.md#try-it-check-a-group-membership) loads a tenant, gets an access token from the sign-in authority, and checks a group membership through Microsoft Graph.

To use Azure Double from your own application, open the [guide of the service](docs/overview.md#services) it calls. Each guide lists the operations the service answers and the client and endpoint settings that work. A listener that `azure-double start` prints doesn't by itself mean that a client can use it: a listener can run before any operation is emulated, and some released clients [refuse an endpoint that uses plain HTTP](docs/client-endpoints.md).

## Documentation

| Page | What it covers |
|---|---|
| [Why Azure Double?](docs/motivation.md) | Why test locally, how to judge a fake, and prior art |
| [Get started](docs/getting-started.md) | Build, install, and start Azure Double on Linux or Windows, and run a first request against it |
| [Supported functionality](docs/supported-functionality.md) | Each emulated service, its status, and its operations. Azure Double supports only what this page shows |
| [Services](docs/overview.md#services) | One folder for each emulated service: what it serves, how to point a released client at it, and its differences from Azure |
| [CLI guide](docs/cli.md) | Every `azure-double` command, HTTPS listeners, and exit statuses |
| [Start Azure Double](docs/start-azure-double.md) | The listeners that `azure-double start` runs and the options that change them |
| [Manage Azure Double](docs/management.md) | Read and change tenants, fault rules, and the service time, and read the request log, from a command, a script, or an agent |
| [Management reference](docs/management-reference.md) | Every management command with its HTTP request, options, and output |
| [Portal](docs/portal.md) | The local web page that shows status and changes what the services hold |
| [Overview](docs/overview.md) | What the emulators are, the project's scope, and every user page |

## Contributing

Read the [contribution guide](CONTRIBUTING.md) to build the workspace, run its checks, or open an issue or pull request. It links the pages for contributors: the architecture, the design documents, the development tasks, and the factory that builds the emulators.

This project follows the [Microsoft Open Source Code of Conduct](CODE_OF_CONDUCT.md).

## Support and security

See [support](SUPPORT.md) for questions and bug reports. Report security vulnerabilities privately using the instructions in [SECURITY.md](SECURITY.md). Never report one in a public issue.

## License

This project is licensed under the [MIT License](LICENSE.TXT).

## Trademarks

This project may contain trademarks or logos for projects, products, or services. Authorized use of Microsoft trademarks or logos is subject to and must follow [Microsoft's Trademark & Brand Guidelines](https://www.microsoft.com/legal/intellectualproperty/trademarks/usage/general). Use of Microsoft trademarks or logos in modified versions of this project must not cause confusion or imply Microsoft sponsorship. Any use of third-party trademarks or logos is subject to those third parties' policies.
