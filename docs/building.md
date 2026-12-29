# Build and run Azure Double from source

> **Experimental.** Azure Double is an experimental project. Its commands, output, and behavior may change in any version.

<!-- cargo xtask guide-check runs each runnable block on this page and compares what the command prints with the console output block after it. docs/xtask.md#cargo-xtask-guide-check describes the format. -->

Azure Double runs local *fakes* of Azure services, small working stand-ins that an application's tests call in place of Azure. In this guide, you build and install Azure Double from its source code, start it, check that it runs, load a test directory with a user, a group, and an application, get an access token for the application, and send a group-membership check to its fake of Microsoft Graph. It takes about 15 minutes, most of it for the first build.

## How to read this guide

- Each step is one action. Run its command in a terminal, in the `double` folder that you get in [Before you begin](#before-you-begin), unless the step says otherwise.
- The block after a command shows what the command prints. A `...` line stands for lines left out, and `[..]` stands for text that differs on every run, such as a time. A command without such a block prints nothing.
- Where Linux and Windows differ, a step has a Bash command for Linux and a PowerShell command for Windows. Every other command is the same in both.
- `cargo xtask guide-check` runs every Linux command on this page and compares what it prints with the block after it.
- The runs shown here use an account named `dev`, so their paths start with `/home/dev` on Linux and `C:\Users\dev` on Windows. Yours start with your own home folder.

## Before you begin

You need:

- A computer with an x86-64 processor that runs Linux, such as [Azure Linux](https://learn.microsoft.com/en-us/azure/azure-linux/intro-azure-linux) 4 on the [Windows Subsystem for Linux (WSL)](https://learn.microsoft.com/en-us/windows/wsl/about), or Windows. By default, the service listeners bind to loopback, so only local programs can connect. An explicit [`--bind`](start-azure-double.md#choose-the-addresses-that-listeners-bind) can expose some service listeners beyond loopback. The portal and management API stay on loopback unless [`--portal-bind`](start-azure-double.md#choose-the-addresses-that-listeners-bind) moves them, as the container image does.
- About 3 GB of free disk space for Rust and the build.
- Internet access to download Rust, the source code, and the libraries that the build uses.
- A GitHub account with read access to the [Azure/double](https://github.com/Azure/double) repository. The repository is private, so `git clone` asks you to sign in. On Linux, it asks for your GitHub user name and a password, and the password is a [personal access token](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/managing-your-personal-access-tokens) that can read the repository. On Windows, Git for Windows opens a GitHub sign-in window instead.
- On Windows, [PowerShell 7](https://learn.microsoft.com/en-us/powershell/scripting/install/installing-powershell-on-windows) or later. Windows PowerShell 5.1 runs a different command for `curl`.

### Set up Linux

These commands are for Azure Linux 4. On another version of Azure Linux or another distribution, install the same packages with its package manager.

1. Install [Git](https://git-scm.com/), the C compiler and linker that Rust uses, and [curl](https://curl.se/). The command ends with `Complete!`, or with `Nothing to do.` when the packages are already installed:

   ```bash
   sudo dnf install -y git gcc curl
   ```

   ```console
   ...
   Complete!
   ```

2. Install [rustup](https://rustup.rs/), which installs Rust. `-y` accepts the standard installation without a question. `Rust is installed now. Great!` means that it worked. Some versions of rustup then print lines such as `cargo:rerun-if-env-changed=CC` and `CC = None`, which aren't errors:

   ```bash
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
   ```

   ```console
   ...
   Rust is installed now. Great!
   ...
   ```

3. Put Rust's commands, such as `cargo`, on the `PATH` of this terminal. New terminals have them without this step:

   ```bash
   . "$HOME/.cargo/env"
   ```

4. Get the source code. `git clone` copies the repository into the `double` folder in your home folder. It first asks for your GitHub user name and token, and then shows its progress:

   ```bash
   git clone https://github.com/Azure/double.git "$HOME/double"
   ```

   ```console
   Cloning into '/home/dev/double'...
   ...
   ```

5. Go to the `double` folder:

   ```bash
   cd ~/double
   ```

### Set up Windows

1. Install [Git for Windows](https://git-scm.com/downloads/win).
2. Install rustup and the Microsoft C++ Build Tools that Rust uses, as [Windows (MSVC)](https://rust-lang.github.io/rustup/installation/windows-msvc.html) describes.
3. Open PowerShell 7, and get the source code. `git clone` copies the repository into the `double` folder in your home folder. It opens a GitHub sign-in window the first time, and then shows its progress:

   ```powershell
   git clone https://github.com/Azure/double.git "$HOME\double"
   ```

   ```console
   Cloning into 'C:\Users\dev\double'...
   ...
   ```

4. Go to the `double` folder:

   ```powershell
   cd ~/double
   ```

The repository names its Rust version as the `channel` in `rust-toolchain.toml`, and the first `cargo` command in the `double` folder installs that version.

## Install

To run a published build in a container, follow [Installation](../README.md#installation). This guide builds Azure Double from its source code instead.

### Install on Linux

1. Build the installer. `cargo xtask package` builds Azure Double and writes the installer to `target/package`. The first run installs the Rust version in `rust-toolchain.toml`, with two `warn:` lines saying that rustup auto-installed it, downloads the libraries, and takes several minutes. The task ends with the checksum of each file it wrote and the folder's path. Each file name carries the [build version](releases.md#build-versions), which names the checked-out commit, such as `<version>-dev+3f2c9a1b4d5e`, because no release names it. `<version>` is the version in `crates/azure-double/Cargo.toml`. If that version already has a pre-release or build metadata, such as `1.2.0-next.3` or `1.2.0+local`, the build uses it exactly. Otherwise, the name changes with every commit, and gains `.dirty` when a tracked file differs from the commit. `.dirty` marks the checkout as modified, not which edits it holds, so a package of another edit to an already modified checkout gets the same names and replaces the earlier one; to keep both, give each its own `--out-dir`. The task refuses a folder that holds files it doesn't write, so the step first removes the files of an earlier build:

   ```bash runnable build copy=target/package
   rm -rf target/package && cargo xtask package
   ```

   ```console output
   ...
       Finished `release` profile [optimized] target(s) in [..]
   [..]  azure-double-[..]-dev+[..]-x86_64-unknown-linux-gnu-install.sh
   [..]  azure-double-[..]-dev+[..]-x86_64-unknown-linux-gnu.tar.gz
   [..]/target/package
   ```

2. Run the installer. It copies `azure-double` to `~/.local/bin`. No host-name or machine trust change is needed:

   ```bash runnable
   sh target/package/azure-double-*-x86_64-unknown-linux-gnu-install.sh
   ```

   ```console output
   Installed azure-double [..]-dev+[..] in /home/dev/.local/bin/azure-double.
   ```

   If it says instead that `~/.local/bin` isn't on `PATH`, add that folder to `PATH` and run the installer again, as [Install the CLI](cli.md#install-the-cli) describes.

### Install on Windows

1. Build and install Azure Double. `cargo install` builds it and copies `azure-double.exe` to `.cargo\bin` in your home folder, which rustup put on `PATH`. It starts with a `warning:` that `rust-toolchain.toml` overrides your default toolchain. That's expected, because the repository needs the Rust version in `rust-toolchain.toml`, so don't follow its hint to use `cargo +stable install`. The first run installs that version, downloads the libraries, and takes several minutes. It ends with an `Installed package` line:

   ```powershell windows
   cargo install --locked --path crates/azure-double
   ```

   ```console output
   ...
     Installing C:\Users\dev\.cargo\bin\azure-double.exe
      Installed package `azure-double v[..] (C:\Users\dev\double\crates\azure-double)` (executable `azure-double.exe`)
   ```

### Check the install

1. Print the version. The Linux build prints the version in its file names, such as `azure-double <version>-dev+3f2c9a1b4d5e`. `cargo install` on Windows reads no Git, so its build prints `azure-double <version>-dev`:

   ```bash runnable
   azure-double --version
   ```

   ```console output
   azure-double [..]-dev[..]
   ```

## Start Azure Double

1. Start Azure Double. It runs in this terminal until you stop it, so leave the terminal open. When it's ready, it prints the address of the portal, a web page that shows its status, and of each fake. Each address is a *listener*, a port on `127.0.0.1` where one fake answers. The Azure CLI lines are for later, and [Next steps](#next-steps) links to them:

   ```bash runnable background
   azure-double start
   ```

   ```console output
   Azure Double is running on this machine. It never stands in for Azure in production.

     Portal             http://127.0.0.1:7400/
     Resource Manager   https://localhost:7401/
     Sign-in authority  https://localhost:7402/
     Microsoft Graph    https://localhost:7403/
     Key Vault          http://localhost:7404/

   To use the Azure CLI with Azure Double, register it as a cloud and select it:

     az cloud register --name AzureDouble --endpoint-resource-manager https://localhost:7401/ --endpoint-active-directory https://localhost:7402 --endpoint-active-directory-resource-id https://management.core.windows.net/ --endpoint-microsoft-graph-resource-id https://localhost:7403/ --skip-endpoint-discovery
     az cloud set --name AzureDouble

   Press Ctrl+C to stop.
   ```

## Check that it runs

1. Open a second terminal, and go to the `double` folder:

   ```bash runnable
   cd ~/double
   ```

2. Ask the portal for its status. `"status":"ready"` means that Azure Double is ready for requests. `version` is the build version from step 1. The keys come in alphabetical order, and the output shows the cloud endpoints and the running services as `[..]`:

   ```bash runnable
   curl -sS http://127.0.0.1:7400/api/status
   ```

   ```console output
   {"addressing":"localhost","capabilities":["directory check"],[..],"portal":{"address":"http://127.0.0.1:7400/","status":"running"},"providers":[..],"status":"ready","version":"[..]-dev+[..]"}
   ```

3. Trust Azure Double's certificate in this terminal. The portal speaks plain HTTP, but Resource Manager, the sign-in authority, and Microsoft Graph speak HTTPS with a certificate from a root that Azure Double created on this computer when it started. `azure-double certificate env` prints the variables that make curl and other clients trust that root, and `eval` sets them in this terminal only. It changes no trust store, and prints nothing:

   ```bash runnable
   eval "$(azure-double certificate env)"
   ```

## Try it: check a group membership

A *tenant* is one [Microsoft Entra ID](https://learn.microsoft.com/en-us/entra/fundamentals/whatis) directory: an organization with its users, groups, and applications. [Microsoft Graph](https://learn.microsoft.com/en-us/graph/overview) is the web API that applications use to read a tenant. In these steps, you load a test tenant into Azure Double, get an access token for an application from Azure Double's sign-in authority, and then ask its Microsoft Graph listener whether a user is in a group. The last step gets a token for Azure Resource Manager, as the Azure CLI does when it signs in.

1. Create a file named `seed.json` in the `double` folder, with this content. It's a *tenant document*, which describes a tenant, and each resource in it has the fields that Microsoft Graph uses for it. It holds:

   - the fictional Contoso organization;
   - the user Avery Fox, and the group Testers, whose one member is Avery;
   - the *application* Membership Checker, a program registered in the tenant. Its *client secret*, `not-a-real-secret`, is the password it signs in with;
   - three *service principals*, which are applications' identities in this tenant: one for Membership Checker, one for Microsoft Graph that lists the permissions Microsoft Graph offers, its `appRoles`, and one for [Azure Resource Manager](https://learn.microsoft.com/en-us/azure/azure-resource-manager/management/overview), the resource that the Azure CLI requests a token for when it signs in. Its `appId` and name are the ones Microsoft listed for [first-party applications](https://github.com/MicrosoftDocs/SupportArticles-docs/blob/4d3e713353ecd290d8615487c486df4b5649501c/support/entra/entra-id/governance/verify-first-party-apps-sign-in.md?plain=1#L216), and Conditional Access still names it [Windows Azure Service Management API](https://learn.microsoft.com/en-us/entra/identity/conditional-access/concept-conditional-access-cloud-apps#windows-azure-service-management-api);
   - two *app role assignments*, which give Membership Checker the two permissions that a group check needs: `User.ReadBasic.All` and `GroupMember.Read.All`.

   ```json file=seed.json
   {
     "organization": {
       "id": "975b7a10-c962-476d-89ce-5bbafa8c8941",
       "displayName": "Contoso",
       "verifiedDomains": [
         { "name": "contoso.example", "isDefault": true, "isInitial": true, "type": "Managed" }
       ]
     },
     "users": [
       {
         "id": "6c59d957-25f0-4222-b959-c738fcc2598e",
         "accountEnabled": true,
         "displayName": "Avery Fox",
         "mailNickname": "avery",
         "userPrincipalName": "avery@contoso.example",
         "userType": "Member"
       }
     ],
     "groups": [
       {
         "id": "902b6599-9375-4980-b410-a52ae1d34de9",
         "displayName": "Testers",
         "groupTypes": [],
         "mailEnabled": false,
         "mailNickname": "testers",
         "securityEnabled": true,
         "members@odata.bind": ["directoryObjects/6c59d957-25f0-4222-b959-c738fcc2598e"]
       }
     ],
     "applications": [
       {
         "id": "b9ebbb2b-3194-4564-95e3-e0c451ab11c0",
         "appId": "f89f4970-a34c-4772-b37d-6d3a55269bdc",
         "displayName": "Membership Checker",
         "passwordCredentials": [
           { "keyId": "c47026a7-fd65-485c-9a75-4c9de1fb6689", "displayName": "guide", "secretText": "not-a-real-secret" }
         ]
       }
     ],
     "servicePrincipals": [
       {
         "id": "9edaf957-94d7-4603-a190-2ad567a90f49",
         "appId": "f89f4970-a34c-4772-b37d-6d3a55269bdc",
         "displayName": "Membership Checker"
       },
       {
         "id": "0f0c19dd-0873-451c-8a91-2aebc34e2ce2",
         "appId": "00000003-0000-0000-c000-000000000000",
         "displayName": "Microsoft Graph",
         "servicePrincipalNames": ["https://graph.microsoft.com"],
         "appRoles": [
           { "id": "97235f07-e226-4f63-ace3-39588e11d3a1", "value": "User.ReadBasic.All", "allowedMemberTypes": ["Application"], "isEnabled": true },
           { "id": "98830695-27a2-44f7-8c18-0c3ebc9698f6", "value": "GroupMember.Read.All", "allowedMemberTypes": ["Application"], "isEnabled": true }
         ]
       },
       {
         "id": "ffe75dee-c65b-47d7-9423-dd84f5a31433",
         "appId": "797f4846-ba00-4fd7-ba43-dac1f8f63013",
         "displayName": "Windows Azure Service Management API",
         "servicePrincipalNames": [
           "797f4846-ba00-4fd7-ba43-dac1f8f63013",
           "https://management.core.windows.net/", "https://management.core.windows.net",
           "https://management.azure.com/", "https://management.azure.com"
         ]
       }
     ],
     "appRoleAssignments": [
       {
         "id": "47d03915-4fb9-4e3f-8641-7e9ada0c70d7",
         "principalId": "9edaf957-94d7-4603-a190-2ad567a90f49",
         "resourceId": "0f0c19dd-0873-451c-8a91-2aebc34e2ce2",
         "appRoleId": "97235f07-e226-4f63-ace3-39588e11d3a1"
       },
       {
         "id": "c4396f16-781d-4dbc-bea3-2a1b4eba2e22",
         "principalId": "9edaf957-94d7-4603-a190-2ad567a90f49",
         "resourceId": "0f0c19dd-0873-451c-8a91-2aebc34e2ce2",
         "appRoleId": "98830695-27a2-44f7-8c18-0c3ebc9698f6"
       }
     ]
   }
   ```

2. Load the tenant into the running Azure Double. The command prints how many resources of each kind the tenant holds, and the tenant's version, `etag`. `changes` lists each field that Azure Double added or stored in another form. Here, it added the secret's `hint`, its first three characters, as Microsoft Graph does:

   ```bash runnable
   azure-double tenant import --document seed.json
   ```

   ```console output
   tenant                  975b7a10-c962-476d-89ce-5bbafa8c8941
   displayName             Contoso
   users                   1
   groups                  1
   applications            1
   servicePrincipals       3
   appRoleAssignments      2
   oauth2PermissionGrants  0
   subscriptions           0
   etag                    "1"

   changes:
     {
       "applications[0].passwordCredentials[0].hint": "added"
     }
   ```

3. List the tenant's groups. `975b7a10-c962-476d-89ce-5bbafa8c8941` is the tenant's ID, the organization's `id` in `seed.json`:

   ```bash runnable
   azure-double tenant resource list --tenant 975b7a10-c962-476d-89ce-5bbafa8c8941 --collection groups
   ```

   ```console output
   ID                                    DISPLAY-NAME  ETAG
   902b6599-9375-4980-b410-a52ae1d34de9  Testers       "3"
   ```

4. Get an access token for Membership Checker. An *access token* is a signed statement of who's calling, and Microsoft Graph accepts a request only with one. Membership Checker asks the sign-in authority listener for a token with its ID, the `appId` in `seed.json`, and its client secret. `scope=https://graph.microsoft.com/.default` asks for a token for Microsoft Graph that carries every permission assigned to the application. `-o token.json` saves the answer in a file, so the command prints only the HTTP status, `200`, which means that the authority issued the token:

   ```bash runnable
   curl -sS -o token.json -w '%{http_code}\n' https://localhost:7402/975b7a10-c962-476d-89ce-5bbafa8c8941/oauth2/v2.0/token -d grant_type=client_credentials -d client_id=f89f4970-a34c-4772-b37d-6d3a55269bdc -d client_secret=not-a-real-secret -d scope=https://graph.microsoft.com/.default
   ```

   ```console output
   200
   ```

5. Copy the token from `token.json` into the variable `token`, which the next step sends. The token is the value of the file's `access_token` field. On Linux, `grep` finds that field, and `cut` keeps the text between its third and fourth quotation marks:

   ```bash runnable
   token=$(grep -o '"access_token":"[^"]*"' token.json | cut -d '"' -f 4)
   ```

   On Windows:

   ```powershell windows
   $token = (Get-Content token.json | ConvertFrom-Json).access_token
   ```

6. Create a file named `body.json` in the `double` folder, with this content. It's the body of a *group check*, a Microsoft Graph request that asks which of the listed groups a user belongs to. It lists the ID of Testers:

   ```json file=body.json
   {"groupIds":["902b6599-9375-4980-b410-a52ae1d34de9"]}
   ```

7. Send the group check for Avery to the Microsoft Graph listener. `-H "Authorization: Bearer $token"` sends the access token, and `--data '@body.json'` sends the file as the request body. `-w '\n'` ends the output with a line break, which the answer doesn't have. The answer lists Testers, because Avery is a member:

   ```bash runnable
   curl -sS -w '\n' -X POST https://localhost:7403/v1.0/users/6c59d957-25f0-4222-b959-c738fcc2598e/checkMemberGroups -H 'Content-Type: application/json' -H "Authorization: Bearer $token" --data '@body.json'
   ```

   ```console output
   {"@odata.context":"https://localhost:7403/v1.0/$metadata#Collection(Edm.String)","value":["902b6599-9375-4980-b410-a52ae1d34de9"]}
   ```

8. List the requests that reached the Microsoft Graph listener. The *request log* shows each request that Azure Double answered, and what answered it: here, the group-check route, `route:user-check`, with `200`. `[..]` stands for the time and the duration:

   ```bash runnable
   azure-double request list --host graph
   ```

   ```console output
   TIME                      HOST   METHOD  PATH                                                                QUERY  STATUS  DURATION-MS  ANSWERED-BY
   [..]  graph  POST    /v1.0/users/6c59d957-25f0-4222-b959-c738fcc2598e/checkMemberGroups         200     [..]  route:user-check
   ```

9. Get a token for Azure Resource Manager the way the Azure CLI does when it signs in. The scope is `https://management.core.windows.net/`, one of the `servicePrincipalNames` of Resource Manager's service principal in `seed.json`, followed by `/.default`. Without that service principal, the sign-in authority answers `400` with `invalid_scope`:

   ```bash runnable
   curl -sS -o token.json -w '%{http_code}\n' https://localhost:7402/975b7a10-c962-476d-89ce-5bbafa8c8941/oauth2/v2.0/token -d grant_type=client_credentials -d client_id=f89f4970-a34c-4772-b37d-6d3a55269bdc -d client_secret=not-a-real-secret -d scope=https://management.core.windows.net//.default
   ```

   ```console output
   200
   ```

Azure Double stores [Azure Key Vault](https://learn.microsoft.com/en-us/azure/key-vault/general/overview) secrets locally on its Key Vault listener, as the [Key Vault provider guide](services/key-vault/README.md) describes. This guide doesn't use that provider.

## Clean up

1. In the first terminal, press Ctrl+C. Azure Double stops without printing more, and the prompt returns.

2. In the second terminal, delete the three files. On Linux:

   ```bash runnable
   rm seed.json body.json token.json
   ```

   On Windows:

   ```powershell windows
   Remove-Item seed.json, body.json, token.json
   ```

3. Uninstall Azure Double. On Linux, delete `bin/azure-double` and `share/doc/azure-double` under the [install prefix](cli.md#install-the-cli). This guide installs under `~/.local`:

   ```bash runnable
   rm -f -- "$HOME/.local/bin/azure-double" && rm -rf -- "$HOME/.local/share/doc/azure-double"
   ```

   On Windows:

   ```powershell windows
   cargo uninstall azure-double
   ```

   ```console output
       Removing C:\Users\dev\.cargo\bin\azure-double.exe
   ```

4. To remove the source code and the build output too, delete the `double` folder.

## Next steps

- [CLI guide](cli.md): every `azure-double` command, HTTPS listeners and the certificate that clients need for them, and registering Azure Double's local endpoints as a cloud in the [Azure CLI](https://learn.microsoft.com/en-us/cli/azure/what-is-azure-cli).
- [Run Azure Double in a Container](container-image.md): build the container image and run Azure Double in it with Podman, with no network and a read-only root file system.
- [Manage Azure Double](management.md): read and change tenants, fault rules, and the service time, and read the request log, from the command line or a script.
- [Microsoft Entra ID authority](services/entra/README.md): the sign-in flows and tokens that the sign-in authority listener serves, and how to point a client at it.
- [Microsoft Graph](services/graph/README.md): the Microsoft Graph requests that Azure Double answers, and how a test sends them with an access token.
- [Portal](portal.md): the web page at `http://127.0.0.1:7400/` while Azure Double runs.
- [Documentation](../README.md#documentation): every user page, in reading order.
