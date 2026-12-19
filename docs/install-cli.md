# Install or build the Azure Double CLI

Use the Linux installer to run `azure-double` by name on an x86-64 or arm64 machine, or build a debug executable from the repository root. For a first run with the installed command, follow [Get started](getting-started.md).

## Install the CLI

The Linux installer comes as three files, which [cargo xtask package](xtask.md#cargo-xtask-package) builds:

| File | What it holds |
|---|---|
| `azure-double-<version>-<target>-install.sh` | The installer: a shell script followed by the files it installs |
| `azure-double-<version>-<target>.tar.gz` | The same files in a `tar.gz` archive |
| `SHA256SUMS` | The SHA-256 checksum of the other two files |

The target in the file names says which CPU and which C library the executable uses:

- A [GitHub Release](https://github.com/Azure/double/releases) holds the files for `x86_64-unknown-linux-musl`, for x86-64 machines, and for `aarch64-unknown-linux-musl`, for arm64 machines. `uname -m` prints `x86_64` or `aarch64`, the first word of the target for your machine. Their executables link the musl C library statically, so they need no C library on the machine, and the distribution's C library version doesn't matter. Before a release ships, [cargo xtask artifact-check](xtask.md#cargo-xtask-artifact-check) installs and starts each one in clean containers of Azure Linux 4, Ubuntu 22.04, Debian 12, and Alpine 3.25, on a machine of its architecture.
- A local build from a source checkout writes the files for `x86_64-unknown-linux-gnu`. Its executable links the GNU C library of the machine that built it, so it runs there and on machines with the same or a newer GNU C library.

Both install the same files under a prefix: the executable `bin/azure-double`, and `share/doc/azure-double/LICENSE` and `share/doc/azure-double/THIRD-PARTY-NOTICES.txt`.

To make the three files from a source checkout on x86-64, follow the build step in [Install on Linux](getting-started.md#install-on-linux). On arm64 Linux, build them with `cargo xtask package --target aarch64-unknown-linux-musl` after you install musl's C compiler, as [cargo xtask package](xtask.md#cargo-xtask-package) describes, and run the commands below from `target/package` with that target in the file names. Run the checks and installer below from `target/package`, or from the directory that holds all three files if you already have them. The installer needs no network, compiler, or container engine. It needs only `sh` and the core utilities `id`, `mkdir`, `tail`, `head`, `wc`, `chmod`, `mv`, and `rm`, so it also works where `tar` and `gzip` aren't installed, as in the [Azure Linux](https://learn.microsoft.com/en-us/azure/azure-linux/) 4 core image. Then run `azure-double` in the same shell.

A GitHub Release of Azure Double also holds `azure-double-<version>-aarch64-apple-darwin.tar.gz`, the same files built for macOS on Apple silicon, and a container image for each Linux architecture, which [Run a release image](container-image.md#run-a-release-image) describes. Its `SHA256SUMS` lists that archive, the images, and the files of both Linux targets. When you downloaded only the Linux files for your machine from a release, check them with `grep -- "-$(uname -m)-unknown-linux-musl" SHA256SUMS | sha256sum -c` in place of the first command below, and confirm that both Linux files print `OK` before you run the installer. It checks only the lines of those files, so it doesn't fail on the files you didn't download, and it also works with BusyBox's `sha256sum` in Alpine. The commands below show the files of a local x86-64 build. Replace the target in the file names with the target you built or downloaded:

```console
$ sha256sum --check SHA256SUMS
azure-double-0.1.0-x86_64-unknown-linux-gnu-install.sh: OK
azure-double-0.1.0-x86_64-unknown-linux-gnu.tar.gz: OK
$ sh azure-double-0.1.0-x86_64-unknown-linux-gnu-install.sh
Installed azure-double 0.1.0 in /home/dev/.local/bin/azure-double.
$ azure-double --version
azure-double 0.1.0
```

Where the installer puts the files depends on the account that runs it:

- As root, it installs under `/usr/local`, so `azure-double` is in `/usr/local/bin`, which is on the default `PATH` of every account.
- As any other account, it installs under `~/.local`, so `azure-double` is in `~/.local/bin`. On Azure Linux, the `~/.bashrc` that a new account gets from `/etc/skel` puts `~/.local/bin` on the `PATH` of every Bash login shell.

The installer installs only into a directory that's already on `PATH`, so the command works by name right away. When `~/.local/bin` isn't on `PATH`, it installs nothing, names the directory, and exits with status `1`:

```console
$ sh azure-double-0.1.0-x86_64-unknown-linux-gnu-install.sh
azure-double: /home/dev/.local/bin is not on PATH, so nothing was installed.
Add /home/dev/.local/bin to PATH and run this installer again, or run it as root to install into /usr/local/bin.
$ echo "exit $?"
exit 1
```

Run the installer from a file, as `sh <file>`. It reads the files it installs from itself, so it refuses to run from standard input, as in `sh < <file>` or a pipe. It writes each file beside its destination and checks its length, and it replaces the installed files only when every one is complete. An incomplete installer exits with status `1`, says that nothing was installed, and leaves an installed `azure-double` as it was. Running a complete installer again replaces the installed files. To uninstall, delete `bin/azure-double` and the `share/doc/azure-double` directory under the prefix.

On a machine with `tar`, the archive unpacks into a prefix in one command. It holds one directory, named like the archive without `.tar.gz`, and `--strip-components=1` drops that directory's name:

```shell
tar -xzf azure-double-0.1.0-x86_64-unknown-linux-gnu.tar.gz -C /usr/local --strip-components=1
```

[cargo xtask artifact-check](xtask.md#cargo-xtask-artifact-check) checks the files and runs the installer in a clean Azure Linux 4 container, as root and as another account, and checks where it installs and what it prints. For a release, it also installs and starts `azure-double` in the other distributions above. It runs the Linux build that matches the machine running Podman, and checks the files of the other build without running them, so a release runs it on an x86-64 machine and on an arm64 machine.

## Run the CLI on macOS

On a Mac with Apple silicon, download the macOS archive and `SHA256SUMS` from the GitHub Release with `gh release download` or `curl`. The executable isn't signed with an Apple Developer ID. Check the archive, unpack it, and run `azure-double` from the directory it creates. Replace `0.1.0` in the commands below with the version you downloaded:

```console
$ shasum -a 256 --check --ignore-missing SHA256SUMS
azure-double-0.1.0-aarch64-apple-darwin.tar.gz: OK
$ tar -xzf azure-double-0.1.0-aarch64-apple-darwin.tar.gz
$ ./azure-double-0.1.0-aarch64-apple-darwin/bin/azure-double --version
azure-double 0.1.0
```

To run it by name, copy `bin/azure-double` into a directory on your `PATH`. [cargo xtask artifact-check](xtask.md#cargo-xtask-artifact-check) checks the files in the macOS archive but doesn't run its executable.

## Build the CLI

The [Rust workspace](../CONTRIBUTING.md#build-and-check-the-rust-workspace) builds the executable. From the repository root:

1. Build the package.

   ```console
   $ cargo build --locked -p azure-double
       Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.01s
   $ echo "exit $?"
   exit 0
   ```

   The first build also prints a `Compiling` line for each crate.

2. Run the executable from `target/debug`, as the examples linked from the [CLI guide](cli.md) do. To run it by name, add `target/debug` to your `PATH`.
