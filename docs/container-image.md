# Run Azure Double in a container

Azure Double runs in a container image built on Azure Linux 4 core from the one Linux executable.

The image needs no network when it runs, runs as a non-root user, and works with a read-only root file system.

## The Containerfile

[`container/Containerfile`](../container/Containerfile) has these instructions:

```dockerfile
FROM mcr.microsoft.com/azurelinux/core:4-2026120601@sha256:a240a9f782f535099cbf4d60d0e5876914c225d17d5953928cd0b32e826644d5

COPY --chmod=0755 azure-double /usr/local/bin/azure-double
ENV XDG_STATE_HOME=/tmp
USER 65532:65532
EXPOSE 7401 7402 7403 7404
ENTRYPOINT ["/usr/local/bin/azure-double"]
CMD ["start", "--bind", "0.0.0.0"]
```

Each line is there for a reason:

- `FROM` pins the Azure Linux 4 core image by tag and digest, so a rebuild starts from the same layers. The image holds a shell, `cat` and `stat`, which is all that the checks below use.
- `COPY` puts the executable in `/usr/local/bin` with mode `0755`. The image adds no other file.
- `ENV XDG_STATE_HOME=/tmp` moves the installation root, where Azure Double keeps its state, to `/tmp/azure-double`. The default location is under the user's home directory, which is read-only or absent in a container. Podman mounts a writable memory file system on `/tmp` when the root file system is read-only, so the state has a place to live. It lasts as long as the container, and removing the container removes it.
- `USER 65532:65532` runs the executable as an unprivileged user and group, so the process has no root rights in the container.
- `EXPOSE` documents the four ports that serve the emulated services: 7401 Resource Manager, 7402 sign-in authority, 7403 Microsoft Graph and 7404 Key Vault.
- `ENTRYPOINT` makes the container the executable, so arguments after the image name are `azure-double` arguments.
- `CMD` is the default arguments. `start --bind 0.0.0.0` makes the services listen on every address in the container, which is what lets a published port reach them. Without a default command the executable prints its help and exits, and the container stops at once.

The image needs no network when it runs: the services are in the executable, and the test runs the image with `--network none`.

## Run a release image

Each GitHub Release of Azure Double holds the image for each Linux architecture: `azure-double-<version>-linux-amd64.tar.gz` for x86-64 and `azure-double-<version>-linux-arm64.tar.gz` for arm64. Each file is the image that the Containerfile above builds around the release's static executable for that architecture, saved with `podman save --format docker-archive` and compressed with gzip. Inside, the image is named `localhost/azure-double:<version>`. The release doesn't push the image to a registry.

Download the file for your machine's architecture and `SHA256SUMS` from the release. A release has no macOS executable, so this image is how a Mac runs a release. On a Mac, Podman and Docker run containers in a Linux virtual machine, so start one first: run `podman machine init` once and `podman machine start`, as [Podman's macOS guide](https://podman.io/docs/installation#macos) describes, or start Docker Desktop. A Mac with Apple silicon runs arm64 Linux containers, so it uses the arm64 file, and an Intel Mac uses the amd64 file. Set the version you downloaded and your architecture once, then check the file before you load it:

```shell
version=1.2.3
arch=amd64
grep -- "-$version-linux-$arch.tar.gz" SHA256SUMS | sha256sum -c
```

Replace `1.2.3` with the release's version, and use `arch=arm64` on an arm64 machine. On macOS, use `shasum -a 256 -c` in place of `sha256sum -c`. Either command must print the file name and `OK`. Then load the image and run it with a read-only root file system, with the four service ports published on the loopback address of the host:

```shell
podman load -i "azure-double-$version-linux-$arch.tar.gz"
podman run -d --name double --read-only --pull=never -p 127.0.0.1:7401-7404:7401-7404 "localhost/azure-double:$version"
```

`podman load` prints `Loaded image: localhost/azure-double:<version>`. The rest of this page applies to the release image as well as to one you build.

`--pull=never` makes the command fail rather than contact a registry if the image isn't loaded. Docker loads the same file. With Docker, add `--tmpfs /tmp`, where Azure Double keeps its state, since the root file system is read-only:

```shell
docker load -i "azure-double-$version-linux-$arch.tar.gz"
docker run -d --name double --read-only --tmpfs /tmp --pull=never -p 127.0.0.1:7401-7404:7401-7404 "localhost/azure-double:$version"
```

## Build the image

Stage the Linux x86-64 executable in an empty folder and build from it:

```console
$ mkdir context
$ cp target/release/azure-double context/
$ podman build --network none --file container/Containerfile --tag azure-double context
...
Successfully tagged localhost/azure-double:latest
```

`--network none` is optional, and it shows that the build needs nothing beyond the base image.

## Run the image

Run it with a read-only root file system and publish the four service ports on the loopback address of the host:

```console
$ podman run --detach --name double --read-only --publish 127.0.0.1:7401-7404:7401-7404 azure-double
```

Naming `127.0.0.1` keeps the ports reachable from the host only. A `--publish` without a host address, or with `0.0.0.0`, exposes the sign-in authority, Microsoft Graph, Key Vault and Resource Manager emulators to every machine that reaches the host, and any of those machines can call them, so publish on a wider address only on purpose.

Add `--network none` and the container still starts, and nothing outside it can reach it.

The log lists the endpoints and one warning:

```console
$ podman logs double
Azure Double is running on this machine. It never stands in for Azure in production.

  Portal             http://127.0.0.1:7400/
  Resource Manager   http://127.0.0.1:7401/
  Sign-in authority  http://127.0.0.1:7402/
  Microsoft Graph    http://127.0.0.1:7403/
  Key Vault          http://127.0.0.1:7404/
...
Warning: --bind 0.0.0.0 lets any machine that reaches this address call the emulated services. The portal and the management API stay on 127.0.0.1.
```

The portal and the management API always listen on `127.0.0.1` inside the container, so they are never published. Run the portal and management commands in the container with `podman exec`.

## Check that it is ready

The readiness endpoint is `GET /api/status` on the portal. It answers `200` with `"status":"ready"` when the services are up. The image has no `curl`, so the probe uses the shell's `/dev/tcp`.

```console
$ podman exec double bash -c 'exec 3<>/dev/tcp/127.0.0.1/7400; printf "GET /api/status HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n" >&3; cat <&3'
HTTP/1.0 200 OK
content-type: application/json
...
```

The response body includes the provider roster:

```json
{
  "status": "ready",
  "version": "0.1.0",
  "portal": {"status": "running", "address": "http://127.0.0.1:7400/"},
  "capabilities": ["directory check"],
  "providers": {
    "integrations": [],
    "notStarted": [],
    "running": [
      {"name": "clock", "reason": "core", "summary": "The instance's one service clock."},
      {"name": "arm", "reason": "asked", "summary": "Azure Resource Manager cloud metadata."},
      {"name": "devops", "reason": "asked", "summary": "The Azure DevOps emulator."},
      {"name": "directory", "reason": "asked", "summary": "The tenant store, and the tenant management operations."},
      {"name": "authority", "reason": "asked", "summary": "The Microsoft Entra sign-in authority."},
      {"name": "key-vault", "reason": "asked", "summary": "Azure Key Vault secrets."},
      {"name": "mail", "reason": "asked", "summary": "The fake mail system."},
      {"name": "monitor", "reason": "asked", "summary": "The request view and the Activity Log."},
      {"name": "graph", "reason": "asked", "summary": "Microsoft Graph v1.0 reads."},
      {"name": "faults", "reason": "core", "summary": "The instance's fault rules."}
    ]
  }
}
```

A script polls until the answer arrives.

## Export the root certificate

Export the root certificate from the running container, to give it to a client on the host:

```console
$ podman exec double azure-double certificate export > azure-double-root.pem
$ head -1 azure-double-root.pem
-----BEGIN CERTIFICATE-----
```

The command creates the installation root, `/tmp/azure-double`, owned by `65532:65532` with mode `0700`, if the container doesn't already have it.

## Import a tenant

The management commands run in the container, so the tenant seed document has to reach it. Copy it in and import it:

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

The [`container_image`](../xtask/tests/container_image.rs) test builds this image, runs it with `--network none` and a read-only root file system, waits for the readiness answer, and checks that the container runs as `65532:65532`, answers a management operation, and writes the installation root under `XDG_STATE_HOME`. See [Contributing](../CONTRIBUTING.md) for the command.
