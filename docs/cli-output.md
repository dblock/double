# Read Azure Double CLI output

Use help to find commands and options. When running `azure-double` from a script, check what the command writes to standard output and standard error, and check its exit status. Run the installed command by name. The captures use `./target/debug/azure-double` from the repository root, which runs the same command after a debug build.

## Show help

Run `azure-double --help` or `azure-double` without arguments. Both print the same help and exit without starting an emulator or waiting for input.

The help starts with a notice that Azure Double never stands in for Azure in production. `Command groups` shows the syntax for grouped commands, and `Management commands` lists the commands that read or change a running instance. The excerpt below omits the management command list.

```console
$ ./target/debug/azure-double --help
Azure Double is a test double. It never stands in for Azure in production.

Usage: azure-double [--help | --version]

Commands:
  init    Create an editable tenant seed for the Azure CLI.
  start   Run Azure Double on this machine.
  status  Check that this machine is ready for the running Azure Double.
  Run 'azure-double start --help' for its options.

Command groups:
  certificate  Manage the installation root for HTTPS certificates.
  client       Run a client against an explicit test scenario in its own profile.
  cloud        Register Azure Double as a cloud in clients, or print client settings.
  directory    Check a tenant document.
  management   Print the reference for the management commands and API.
  portal       Run the Azure Double portal on this machine.
  Group syntax: azure-double <group> [<subgroup>] <command> [arguments]

Management commands:
...
  These read or change a running Azure Double.
  Run 'azure-double <command> --help' for a command's options.

Options:
  --help     Show this help.
  --version  Print the package name and version.
$ echo "exit $?"
exit 0
```

## Banner

When standard error is an interactive terminal, `azure-double` and `azure-double --help` write a small banner to standard error before the help. The banner shows the Azure Double mark, a blue cube tilted on its corner with a half-filled white circle, beside the name and a one-line description. It takes eight lines of art followed by one blank line before the help. The art is 16 columns wide, and the widest line, the one with the description, is 59 columns. The banner is written in one piece and never waits for input. Other invocations, including `--version` and usage errors, never show it, and standard output never contains the banner, color, or escape sequences.

The banner draws the cube in the 256-color palette's blue: index 32, which the standard xterm palette defines as `#0087D7`. The circle uses index 231, which that palette defines as `#FFFFFF`. The contrast ratios here assume the standard xterm palette, because a terminal theme can redefine both colors. The blue has a contrast ratio of 5.45:1 against a black terminal background, 4.32:1 against `#1E1E1E`, and 3.86:1 against white, above the 3:1 that [WCAG 2.1](https://www.w3.org/TR/WCAG21/#non-text-contrast) asks of graphics. The white circle always sits on the blue, at 3.86:1. The name and description use the terminal's own text color.

The banner and color follow where standard error goes, and the following table shows each case.

| Standard error | `NO_COLOR` | Result |
|---|---|---|
| Interactive terminal | Unset or empty | Banner in color |
| Interactive terminal | Any other value | Banner without color: the cube in the terminal's text color with the circle as a cutout, and no ANSI escape sequences |
| File, pipe, or closed | Any | Nothing on standard error |

To keep color off, set `NO_COLOR` to any non-empty value, as the [NO_COLOR convention](https://no-color.org/) describes. For example, `NO_COLOR=1 azure-double --help` shows the banner without color. The CLI doesn't read `TERM`, so it still writes 256-color escape sequences when `TERM` is `dumb` or names a 16-color terminal. On a terminal that can't show those colors, set `NO_COLOR`. To hide the banner entirely, redirect standard error, as in `azure-double --help 2>/dev/null`. The help on standard output stays the same in every case.

This screenshot shows the banner in color, because the color carries meaning there. The console block after it shows the same run without color.

![Terminal running azure-double --help with the color banner above the help, callouts 1 to 4. No user data shown.](images/cli-banner.png)

1. The help command, run on an interactive terminal.
2. The banner on standard error: the mark in 256-color blue with a white circle, beside the name and description.
3. The help on standard output, the same as without a terminal.
4. The exit status.

To see the banner without color, set `NO_COLOR`. In this run, `script` gives the CLI a terminal, and `sed` trims the spaces that pad each line of the art. The excerpt omits the management command list:

```console
$ NO_COLOR=1 script -qec './target/debug/azure-double --help' /dev/null | sed 's/ *\r*$//'
        ▄▄█▄
   ▄▄▄▀▀▀▀██▄
▄███▀  ██▄▄▀█
 ██    ▀███▄ █    Azure Double
  █     ▀██▀ ██   Local test doubles for Azure applications
   █▄    ▀▀▄███▀
   ▀██▄▄▄▄▀▀▀
    ▀█▀▀

Azure Double is a test double. It never stands in for Azure in production.

Usage: azure-double [--help | --version]

Commands:
  init    Create an editable tenant seed for the Azure CLI.
  start   Run Azure Double on this machine.
  status  Check that this machine is ready for the running Azure Double.
  Run 'azure-double start --help' for its options.

Command groups:
  certificate  Manage the installation root for HTTPS certificates.
  client       Run a client against an explicit test scenario in its own profile.
  cloud        Register Azure Double as a cloud in clients, or print client settings.
  directory    Check a tenant document.
  management   Print the reference for the management commands and API.
  portal       Run the Azure Double portal on this machine.
  Group syntax: azure-double <group> [<subgroup>] <command> [arguments]

Management commands:
...
  These read or change a running Azure Double.
  Run 'azure-double <command> --help' for a command's options.

Options:
  --help     Show this help.
  --version  Print the package name and version.
$ echo "exit $?"
exit 0
```

With standard error redirected, the help starts on its first line:

```console
$ ./target/debug/azure-double --help 2>/dev/null | head -n 1
Azure Double is a test double. It never stands in for Azure in production.
$ echo "exit $?"
exit 0
```

To keep a screen reader from reading the art, run `azure-double --help 2>/dev/null`. The help is on standard output, so the screen reader reads only the help.

## Print the version

The version line has two fields separated by one space, so a script can split it. The second is the [build version](releases.md#build-versions): a release prints its version, such as `1.2.0`, and a build that isn't a release prints a development version of the version in `crates/azure-double/Cargo.toml`, such as `<version>-dev+3f2c9a1b4d5e` from `cargo xtask package`, or `<version>-dev` from a plain `cargo build`, which reads no Git. If that version already has a pre-release or build metadata, such as `1.2.0-next.3` or `1.2.0+local`, the build prints it exactly:

```console
$ ./target/debug/azure-double --version
azure-double <version>-dev
$ echo "exit $?"
exit 0
```

## Usage errors

The error names the unexpected argument in double quotes. Quotes, backslashes, and control characters in the argument are escaped, as in `"a\"b"`.

```console
$ ./target/debug/azure-double --verbose
Unknown command or option "--verbose". Run 'azure-double --help' for usage.
$ echo "exit $?"
exit 2
$ ./target/debug/azure-double --version now
Unexpected argument "now". Run 'azure-double --help' for usage.
$ echo "exit $?"
exit 2
```

The message goes to standard error only. Hiding standard error leaves no output, and hiding standard output leaves the message:

```console
$ ./target/debug/azure-double serve 2>/dev/null
$ echo "exit $?"
exit 2
$ ./target/debug/azure-double serve >/dev/null
Unknown command or option "serve". Run 'azure-double --help' for usage.
$ echo "exit $?"
exit 2
```

## Exit status

| Status | Meaning |
|---|---|
| `0` | Help or version was written to standard output, `directory check` found the tenant document valid, `init` wrote the seed, a `certificate` command finished or found nothing to change, `start` or `portal start` stopped after Ctrl+C, or a management command succeeded. |
| `1` | `directory check` found the file unreadable or the tenant document invalid, `init` couldn't create the directory or the seed, a `certificate` command couldn't use the state directory or change the trust store, `start` or `portal start` couldn't bind a listener, `start` couldn't import a seed, or Azure Double refused a management request or didn't answer it, and the CLI reported it on standard error; or the CLI couldn't write its output and printed no message. |
| `2` | Usage error. Standard error names the problem and where to find the syntax. |

`client run azure-cli` forwards the Azure CLI command's numeric exit status. Its own setup failures use `1`, and argument errors use `2`. Setup failure messages show control characters escaped, and print quotes and backslashes as they are.

Status `1` appears when standard output can't accept the text, as with a full device:

```console
$ ./target/debug/azure-double --version >/dev/full
$ echo "exit $?"
exit 1
```
