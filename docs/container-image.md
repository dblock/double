# Run Azure Double in a Container

Azure Double runs in a container image of one file, the Linux executable. The image is about 11 MB for arm64 and 13 MB for x86-64.

The image has no shell, libraries, or other tool. It needs no network when it runs, runs as a non-root user, and works with a read-only root file system.

## The Containerfile

[`container/Containerfile`](../container/Containerfile) has these instructions:

```dockerfile
# The image holds only the executable: no shell, no libraries, no certificates, no other tool.
FROM scratch

COPY --chmod=0755 azure-double /usr/local/bin/azure-double
ENV XDG_STATE_HOME=/tmp
USER 65532:65532
EXPOSE 7400 7401 7402 7403 7404
ENTRYPOINT ["/usr/local/bin/azure-double"]
CMD ["start", "--bind", "0.0.0.0", "--portal-bind", "0.0.0.0", "--resource-manager-origin", "https://localhost:7401", "--authority-origin", "https://localhost:7402", "--graph-origin", "https://localhost:7403", "--key-vault-origin", "https://localhost:7404"]
```

Each line is there for a reason:

- `FROM scratch` starts from an empty image, so the image is the executable and nothing else. The executable is static, so it needs no libraries. With no shell in the image, `podman exec double sh` fails, and every `podman exec` command in this guide runs `azure-double`.
- `COPY` puts the executable in `/usr/local/bin` with mode `0755`. The image adds no other file.
- `ENV XDG_STATE_HOME=/tmp` moves the installation root, where Azure Double keeps its state, to `/tmp/azure-double`. The default location is under the user's home directory, which is read-only or absent in a container. The image has no `/tmp`, because it holds only the executable, so a container needs a writable one for user 65532. Podman mounts a writable memory file system on `/tmp` when the root file system is read-only, so `--read-only` is enough. Without `--read-only`, add `--tmpfs /tmp`. A container with neither exits with status 1 and logs `cannot access /tmp/azure-double: Permission denied`. The state lasts as long as the container, and removing the container removes it.
- `USER 65532:65532` runs the executable as an unprivileged user and group, so the process has no root rights in the container.
- `EXPOSE` documents the portal's port, 7400, and the four ports that serve the emulated services: 7401 Resource Manager, 7402 sign-in authority, 7403 Microsoft Graph and 7404 Key Vault.
- `ENTRYPOINT` makes the container the executable, so arguments after the image name are `azure-double` arguments.
- `CMD` is the default arguments. `--bind 0.0.0.0 --portal-bind 0.0.0.0` makes the portal and the services listen on every address in the container, which is what lets a published port reach them. `--resource-manager-origin`, `--authority-origin`, `--graph-origin` and `--key-vault-origin` serve Resource Manager, the sign-in authority, Microsoft Graph and Key Vault over HTTPS at `localhost`, which the Azure CLI and other clients that refuse plain HTTP need. The portal stays on plain HTTP. Without a default command the executable prints its help and exits, and the container stops at once.

The image needs no network when it runs: the services are in the executable, and the container starts with `--network none`.

## Pull a release image

A stable release also publishes its image to the GitHub Container Registry as one image for both architectures, so the engine pulls the one that matches the machine. A [next pre-release](releases.md#next-pre-releases) publishes none. Pull `latest`, or the version or `<major>.<minor>` of a [release](https://github.com/Azure/double/releases/latest), and run it with the registry's name in place of `localhost/azure-double`:

```shell
podman pull ghcr.io/azure/double:latest
podman run -d --name double --read-only -p 127.0.0.1:7400-7404:7400-7404 ghcr.io/azure/double:latest
```

[Container registry](releases.md#container-registry) describes how a release publishes it. To check the file you run, use the release's files below instead.

## Run a release image

Each GitHub Release of Azure Double holds the image for each Linux architecture: `azure-double-<version>-linux-amd64.tar.gz` for x86-64 and `azure-double-<version>-linux-arm64.tar.gz` for arm64. Each file is the image that the Containerfile above builds around the release's static executable for that architecture, saved with `podman save --format docker-archive` and compressed with gzip. Inside, the image is named `localhost/azure-double:<version>`. A [next pre-release](releases.md#next-pre-releases) pushes no image to a registry. A [next pre-release](releases.md#next-pre-releases) holds the same files with its build version, such as `0.1.0-next.3`.

Set up the container engine as [Installation](../README.md#installation) describes, or use [Docker](docker.md). The image to download is for the CPU of the machine that runs your containers, which the engine reports. A Mac with Apple silicon runs arm64 Linux containers, and an Intel Mac runs amd64 ones. In Bash, set the version and the architecture, download the image file and `SHA256SUMS`, then check the file before you load it:

```shell
version=1.2.3
arch=$(podman info --format '{{.Host.Arch}}')
gh release download "v$version" --repo Azure/double --pattern "*-$version-linux-$arch.tar.gz" --pattern SHA256SUMS
grep -- "-$version-linux-$arch.tar.gz" SHA256SUMS | sha256sum -c
```

Replace `1.2.3` with the version of the [latest release](https://github.com/Azure/double/releases/latest). On macOS, use `shasum -a 256 -c` in place of `sha256sum -c`. Either command must print the file name and `OK`. In PowerShell, set `$version = '1.2.3'` and `$arch = podman info --format '{{.Host.Arch}}'`, run the same `gh release download` line, then compare `(Get-FileHash "azure-double-$version-linux-$arch.tar.gz").Hash` with the file's line in `SHA256SUMS`, ignoring letter case. Then load the image and run it with a read-only root file system, with the portal and the four service ports published on the loopback address of the host:

```shell
podman load -i "azure-double-$version-linux-$arch.tar.gz"
podman run -d --name double --read-only --pull=never -p 127.0.0.1:7400-7404:7400-7404 "localhost/azure-double:$version"
```

`podman load` prints `Loaded image: localhost/azure-double:<version>`. The rest of this page applies to the release image as well as to one you build.

`--pull=never` makes the command fail rather than contact a registry if the image isn't loaded.

## Build the image

Stage the Linux x86-64 executable in an empty folder and build from it:

```console
$ mkdir context
$ cp target/release/azure-double context/
$ podman build --network none --file container/Containerfile --tag azure-double context
...
Successfully tagged localhost/azure-double:latest
```

`--network none` is optional, and it shows that the build needs nothing: the Containerfile copies one file into an empty image.

## Run the image

Run it with a read-only root file system, which also gives it a writable `/tmp`, and publish the portal and the four service ports on the loopback address of the host:

```console
$ podman run --detach --name double --read-only --publish 127.0.0.1:7400-7404:7400-7404 azure-double
```

Naming `127.0.0.1` keeps the ports reachable from the host only. A `--publish` without a host address, or with `0.0.0.0`, exposes the portal and the sign-in authority, Microsoft Graph, Key Vault and Resource Manager emulators to every machine that reaches the host, and any of those machines can call them, so publish on a wider address only on purpose.

Add `--network none` and the container still starts, and nothing outside it can reach it.

`podman logs double` lists the endpoints and two warnings about `0.0.0.0`.

The image's command binds `0.0.0.0`, because inside a container `127.0.0.1` is the container's own loopback address, which a published port can't reach. Open the portal at `http://127.0.0.1:7400/` on the host. The management API has no authentication, so publish port 7400 only on the host's loopback address. That limits the host's side. Another container on the same container network reaches the container's own address directly, so don't run untrusted containers on its network. [Choose the addresses that listeners bind](start-azure-double.md#choose-the-addresses-that-listeners-bind) explains both options.

## Check that it is ready

The readiness endpoint is `GET /api/status` on the portal. It answers `200` with `"status":"ready"` when the services are up. From the host, through the published port:

```console
$ curl -sS -o /dev/null -w '%{http_code}\n' http://127.0.0.1:7400/api/status
200
```

The response body includes the provider roster:

```json
{
  "capabilities": ["directory check"],
  "portal": {"address": "http://127.0.0.1:7400/", "status": "running"},
  "providers": {
    "integrations": [
      {"consumer": "devops", "handle": "directory.store", "present": true, "provider": "directory"},
      {"consumer": "devops", "handle": "authority.app-token-issuer", "present": true, "provider": "authority"}
    ],
    "notStarted": [],
    "running": [
      {"name": "clock", "reason": "core", "summary": "The instance's one service clock."},
      {"name": "app-configuration", "reason": "asked", "summary": "The Azure App Configuration emulator."},
      {"name": "directory", "reason": "asked", "summary": "The tenant store, and the tenant management operations."},
      {"name": "arm", "reason": "asked", "summary": "Azure Resource Manager cloud metadata, subscription reads, the tenant list and resource groups."},
      {"name": "authority", "reason": "asked", "summary": "The Microsoft Entra sign-in authority."},
      {"name": "devops", "reason": "asked", "summary": "The Azure DevOps emulator."},
      {"name": "key-vault", "reason": "asked", "summary": "Azure Key Vault secrets."},
      {"name": "mail", "reason": "asked", "summary": "The fake mail system."},
      {"name": "managed-identity", "reason": "asked", "summary": "Managed identities for Azure resources."},
      {"name": "monitor", "reason": "asked", "summary": "The request view and the Activity Log."},
      {"name": "storage", "reason": "asked", "summary": "Serves Blob Storage and Queue Storage for storage accounts created through Resource Manager."},
      {"name": "graph", "reason": "asked", "summary": "Microsoft Graph v1.0 reads."},
      {"name": "faults", "reason": "core", "summary": "The instance's fault rules."}
    ]
  },
  "status": "ready",
  "version": "<version>"
}
```

A container with `--network none` has no published port, and the image has no HTTP client to ask from inside it. Read `podman logs double` instead: it lists the endpoints once every listener accepts connections.

A script polls until the answer arrives.

## Export the root certificate

Export the root certificate from the running container, to give it to a client on the host:

```console
$ podman exec double azure-double certificate export > azure-double-root.pem
$ head -1 azure-double-root.pem
-----BEGIN CERTIFICATE-----
```

The installation root is `/tmp/azure-double`, owned by `65532:65532` with mode `0700`. The image's command serves HTTPS, so `start` creates it.

The services present a certificate for `localhost` from that root. A client on the host that trusts the root reaches them through the published ports:

```console
$ curl -sS -o /dev/null -w '%{http_code}\n' --cacert azure-double-root.pem https://localhost:7403/
501
```

`501` is the answer for a path no provider serves, so the handshake worked. Each container makes its own root, so export it again after you replace the container. The [Azure CLI](https://learn.microsoft.com/cli/azure/use-azure-cli-successfully-troubleshooting#work-behind-a-proxy) reads one bundle of trusted certificates, named by `REQUESTS_CA_BUNDLE`, in place of the system's, so give it the public certificate authorities and this root together. On Debian or Ubuntu, for one shell:

```console
$ cat /etc/ssl/certs/ca-certificates.crt azure-double-root.pem > azure-double-bundle.pem
$ export REQUESTS_CA_BUNDLE="$PWD/azure-double-bundle.pem"
```

On macOS, use `/etc/ssl/cert.pem` in place of `/etc/ssl/certs/ca-certificates.crt`. To sign in with the Azure CLI, follow [Sign in with the Azure CLI](services/arm/README.md#sign-in-with-the-azure-cli).

## Import a tenant

The image holds the `azure-double` command, so `podman exec` runs the management commands without installing anything on the host. The command in the container reaches the portal at `127.0.0.1:7400`, and the tenant seed document has to reach the container. Copy it in and import it:

```console
$ podman cp contoso.json double:/tmp/contoso.json
$ podman exec double azure-double tenant import --document /tmp/contoso.json
tenant                  96105bea-7666-4165-8e4e-220407addb9b
displayName             Contoso Harness
users                   4
...
```

Reading the document from standard input works too: `podman exec -i double azure-double tenant import --document /dev/stdin < contoso.json`. A tenant that already exists needs the version you read, and the command says so: it answers `VersionRequired` and shows the `--if-match` value to send. The [management guide](management.md) describes the other management commands.

## The behavior test

The [`container_image`](../xtask/tests/container_image.rs) test builds this image, runs it with a read-only root file system and the portal's port published on loopback, waits for the readiness answer, and checks that the container runs as `65532:65532`, answers a management operation, and keeps the installation root under `XDG_STATE_HOME`. See [Run the checks locally](local-checks.md#container-image-test) for the command.
