<div align="center">

<img src="assets/azure-double.svg" alt="Azure Double mark: a blue tilted cube with a half-filled white circle" width="180">

# Azure Double

**Real tests. Fake cloud.**

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE.TXT)

</div>

> **Experimental.** Azure Double is an experimental project. Its commands, output, and behavior may change in any version.

**Local test doubles for Azure applications.**

Azure Double is a project for testing Azure applications locally, with control over identity, resource state, and failure scenarios. Its goal is a small, hermetic environment that published Azure clients can use through local endpoints.

The name comes from *test doubles*: substitutes for a dependency during testing. Azure Double focuses on **fakes**, which implement useful service behavior so an application can exercise its real interactions.

> **For development and testing only. Do not use in production or as a substitute for Azure services. Never enter production credentials.**

## Installation

Each [release of Azure Double](https://github.com/Azure/double/releases) has files for Linux on x86-64, macOS on Apple silicon, and Windows on x64. The steps below install azure-double 0.1.0, described in its [release notes](https://github.com/Azure/double/releases/tag/v0.1.0).

### Linux

These steps use [Azure Linux](https://learn.microsoft.com/en-us/azure/azure-linux/intro-azure-linux) 4. They work the same on other Linux distributions that have `curl` and `sha256sum`.

1. Download the installer and the checksums, then check the installer:

   ```bash
   curl -fsSLO https://github.com/Azure/double/releases/download/v0.1.0/azure-double-0.1.0-x86_64-unknown-linux-gnu-install.sh
   curl -fsSLO https://github.com/Azure/double/releases/download/v0.1.0/SHA256SUMS
   sha256sum --check --ignore-missing SHA256SUMS
   ```

   ```console
   azure-double-0.1.0-x86_64-unknown-linux-gnu-install.sh: OK
   ```

2. Run the installer. It copies `azure-double` to `~/.local/bin`:

   ```bash
   sh azure-double-0.1.0-x86_64-unknown-linux-gnu-install.sh
   ```

   ```console
   Installed azure-double 0.1.0 in /home/dev/.local/bin/azure-double.
   ```

   The installer installs only into a folder that is on `PATH`. If it says that `~/.local/bin` is not on `PATH` and that nothing was installed, add that folder to `PATH` and run the installer again. Run as root, it installs into `/usr/local/bin` instead.

### macOS

1. Download the archive and the checksums, then check the archive:

   ```bash
   curl -fsSLO https://github.com/Azure/double/releases/download/v0.1.0/azure-double-0.1.0-aarch64-apple-darwin.tar.gz
   curl -fsSLO https://github.com/Azure/double/releases/download/v0.1.0/SHA256SUMS
   shasum -a 256 --check --ignore-missing SHA256SUMS
   ```

   ```console
   azure-double-0.1.0-aarch64-apple-darwin.tar.gz: OK
   ```

2. Unpack the archive and copy `azure-double` to `/usr/local/bin`, which is on `PATH`:

   ```bash
   tar -xzf azure-double-0.1.0-aarch64-apple-darwin.tar.gz
   sudo mkdir -p /usr/local/bin
   sudo cp azure-double-0.1.0-aarch64-apple-darwin/bin/azure-double /usr/local/bin/
   ```

   Download with `curl` as shown. macOS blocks an executable that a browser downloaded.

### Windows

These steps use PowerShell 7.

1. Download the archive and the checksums, then check the archive:

   ```powershell
   curl.exe -fsSLO https://github.com/Azure/double/releases/download/v0.1.0/azure-double-0.1.0-x86_64-pc-windows-msvc.tar.gz
   curl.exe -fsSLO https://github.com/Azure/double/releases/download/v0.1.0/SHA256SUMS
   $file = 'azure-double-0.1.0-x86_64-pc-windows-msvc.tar.gz'
   $expected = (Select-String -Path SHA256SUMS -Pattern "  $file" -SimpleMatch).Line.Split(' ')[0]
   if ((Get-FileHash $file).Hash -eq $expected) { "${file}: OK" } else { throw "$file does not match SHA256SUMS." }
   ```

   ```console
   azure-double-0.1.0-x86_64-pc-windows-msvc.tar.gz: OK
   ```

2. Unpack the archive, copy `azure-double.exe` to a folder of your own, and add that folder to `PATH`:

   ```powershell
   tar -xzf $file
   $folder = "$env:LOCALAPPDATA\Programs\azure-double"
   New-Item -ItemType Directory -Force $folder | Out-Null
   Copy-Item azure-double-0.1.0-x86_64-pc-windows-msvc\bin\azure-double.exe $folder
   [Environment]::SetEnvironmentVariable('Path', [Environment]::GetEnvironmentVariable('Path', 'User') + ";$folder", 'User')
   $env:Path += ";$folder"
   ```

### Check the install

Print the version:

```bash
azure-double --version
```

```console
azure-double 0.1.0
```

The [CLI guide](docs/cli.md#install-the-cli) describes the release files. To build Azure Double from its source code, on Linux or on Windows, follow [Get started](docs/getting-started.md), which explains each step and shows what each command prints.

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
