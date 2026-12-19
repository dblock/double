# Install or build the Azure Double CLI

Use the Linux x86-64 installer to run `azure-double` by name, or build a debug executable from the repository root. For a first run with the installed command, follow [Get started](getting-started.md).

## Install the CLI

A local build of the Linux x86-64 release produces three files, which [cargo xtask package](xtask.md#cargo-xtask-package) builds:

| File | What it holds |
|---|---|
| `azure-double-<version>-x86_64-unknown-linux-gnu-install.sh` | The installer: a shell script followed by the files it installs |
| `azure-double-<version>-x86_64-unknown-linux-gnu.tar.gz` | The same files in a `tar.gz` archive |
| `SHA256SUMS` | The SHA-256 checksum of the other two files |

Both install the same files under a prefix: the executable `bin/azure-double`, and `share/doc/azure-double/LICENSE` and `share/doc/azure-double/THIRD-PARTY-NOTICES.txt`.

To make the three files from a source checkout, follow the build step in [Install on Linux](getting-started.md#install-on-linux). Run the checks and installer below from `target/package`, or from the directory that holds all three files if you already have them. The installer needs no network, compiler, or container engine. It needs only `sh` and the core utilities `id`, `mkdir`, `tail`, `head`, `wc`, `chmod`, `mv`, and `rm`, so it also works where `tar` and `gzip` aren't installed, as in the [Azure Linux](https://learn.microsoft.com/en-us/azure/azure-linux/) 4 core image. Then run `azure-double` in the same shell.

A [GitHub Release](https://github.com/Azure/double/releases) of Azure Double also holds `azure-double-<version>-aarch64-apple-darwin.tar.gz`, built for macOS on Apple silicon, and `azure-double-<version>-x86_64-pc-windows-msvc.zip`, built for x86-64 Windows. Each holds the same files, and `SHA256SUMS` lists both. When you downloaded only the Linux files from a release, check them with `sha256sum --check --ignore-missing SHA256SUMS` in place of the first command below, and confirm that both Linux files print `OK` before you run the installer. Without `--ignore-missing`, the check fails on each listed file you didn't download. For the files in `target/package`, run the commands as shown:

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

[cargo xtask artifact-check](xtask.md#cargo-xtask-artifact-check) checks the files and runs the installer in a clean Azure Linux 4 container, as root and as another account, and checks where it installs and what it prints.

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

## Run the CLI on Windows

On an x86-64 Windows machine, download the Windows archive and `SHA256SUMS` from the [GitHub Release](https://github.com/Azure/double/releases) in a browser, or with `gh release download v0.1.0 --repo Azure/double --pattern "*-x86_64-pc-windows-msvc.zip" --pattern SHA256SUMS`. Running `cargo xtask package --target x86_64-pc-windows-msvc` from the repository root also writes the archive and a separate `SHA256SUMS` file to `target\package`, as [Development tasks](xtask.md#cargo-xtask-package) describes. The executable isn't signed with an [Authenticode](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/authenticode) certificate. Check that the archive matches the `SHA256SUMS` from the same GitHub Release or build; this check doesn't verify a publisher signature. In [PowerShell](https://learn.microsoft.com/en-us/powershell/scripting/overview), from the folder that holds both files, check the archive against `SHA256SUMS`, unpack it into the `azure-double` folder in your home folder, and run `azure-double.exe` from there. Replace `0.1.0` in the `gh` command and in the commands below with the version you downloaded or built:

```powershell
& {
    $ErrorActionPreference = "Stop"
    $name = "azure-double-0.1.0-x86_64-pc-windows-msvc.zip"
    $rows = @(Get-Content SHA256SUMS | Where-Object { $_ -cmatch '^[0-9a-f]{64}  (.+)$' -and $Matches[1] -ceq $name })
    if ($rows.Count -ne 1) { throw "SHA256SUMS doesn't list $name exactly once." }
    $listed = $rows[0].Substring(0, 64)
    if ((Get-FileHash -Algorithm SHA256 $name).Hash -ne $listed) { throw "$name doesn't match SHA256SUMS." }
    Expand-Archive $name -DestinationPath "$HOME\azure-double" -Force
    & "$HOME\azure-double\azure-double-0.1.0-x86_64-pc-windows-msvc\bin\azure-double.exe" --version
    if ($LASTEXITCODE -ne 0) { throw "azure-double.exe exited with $LASTEXITCODE." }
}
```

[`Get-FileHash`](https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.utility/get-filehash) prints uppercase hexadecimal, and PowerShell's `-ne` ignores case. The commands run as one block, which stops when a check fails or `azure-double.exe` exits with an error. When the archive is damaged or isn't the one that `SHA256SUMS` lists, the block stops with `doesn't match SHA256SUMS`, or `SHA256SUMS doesn't list` when its list has no line for exactly that file name, such as when the two files are of different versions, before anything is unpacked: delete both files, and download or build them again. [`Expand-Archive`](https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.archive/expand-archive) unpacks the archive there, outside the folder that `cargo xtask package` writes, into a folder named like the archive, and `-Force` replaces the files of an earlier unpacking. The `--version` command prints `azure-double 0.1.0`. To run it by name, add the `bin` folder to your `PATH`. The archive holds the same `LICENSE` and `THIRD-PARTY-NOTICES.txt` under `share\doc\azure-double`. [cargo xtask artifact-check](xtask.md#cargo-xtask-artifact-check) checks the Windows archive among the release files, and doesn't run the Windows executable. The `windows` job in [continuous integration](../CONTRIBUTING.md#continuous-integration) builds the archive and runs these checks on each pull request.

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
