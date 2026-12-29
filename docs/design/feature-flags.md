# Feature flags

This page describes the design of feature flags, which keep Azure Double functionality in preview off until a test turns it on, and the rule that limits how long each flag lives. [crates/azure-double-flags/src/lib.rs](../../crates/azure-double-flags/src/lib.rs) holds the declaration and the `Flags` type, and [xtask/src/flags.rs](../../xtask/src/flags.rs) implements `cargo xtask flags`. The [instance assembly](../../crates/azure-double/src/assembly.rs) creates one `Flags` value. [crates/azure-double/src/flags.rs](../../crates/azure-double/src/flags.rs) holds the [management operations and CLI commands](../management.md#feature-flags) that list flags and turn them on or off. The Management page and the dedicated [Feature flags page](../portal.md#feature-flags) use the same operations. [portal/pages/flags.js](../../portal/pages/flags.js) implements the dedicated page. Every surface reads and changes the same state.

## Why flags have a lifetime

A flag lets a release ship functionality that is still in preview. The functionality stays off by default, a test that needs it turns its flag on, and every other test runs as before. Each flag is also a branch in the code: every read is a second path to test, and code with many long-lived branches is hard to read, test, and change, as [Maintainable code](principles.md#p11-maintainable-code) describes. Each flag declares the version by which it and the code it guards are removed. At that version, `cargo xtask flags` and the `test` step of `cargo xtask ci` fail if the flag remains.

## Declare a flag

[`FLAGS`](../../crates/azure-double-flags/src/lib.rs) declares every flag once, following [Don't repeat yourself (DRY)](principles.md#p14-dont-repeat-yourself-dry). Everything that lists, reads, or checks flags reads this declaration. Each entry has these fields:

| Field | Value |
|---|---|
| `name` | Lowercase ASCII letters, digits, and hyphens, starting with a letter, such as `test`. Code, and every surface that lists or changes flags, uses this name. |
| `description` | What the flag guards, in one or two sentences. |
| `added` | The workspace version in the change that adds the flag. |
| `on_by_default` | The workspace version in the change that turns the flag on by default, or `None` while it's off by default. |
| `remove_by` | The version by which the flag and the code it guards are removed. |

The declaration has one flag, `test`. It guards no functionality, so tests and people can turn it on and off to try the flag system.

## Read a flag

Code reads a flag with `flags.is_on("name")`, where `flags` is the instance's `Flags` value. Name the flag with a string literal so `cargo xtask flags` finds the read. An undeclared flag reads as off. Each instance calls `Flags::new()` for its own store, with flags initialized to their declared defaults. A clone shares the store's flag values and versions. A change affects only that instance and lasts until it stops.

Each flag is one entry in a [state engine](state-store.md#state-engine) store. A change can require the version its caller last read, as `If-Match` does, and a change at an older version fails and changes nothing. No change takes a lock, following [No locks](principles.md#p9-no-locks).

## The lifetime rule

The *workspace version* is the `version` of the `azure-double` package in [crates/azure-double/Cargo.toml](../../crates/azure-double/Cargo.toml), unless `AZURE_DOUBLE_VERSION` gives another one. A [release](../releases.md#release-files) sets that variable to its own version and runs the flag check before it builds. A release tag on the checked-out commit doesn't change the workspace version. A pre-release or build suffix is dropped, so `1.0.0-rc.1` and the development version `1.0.0-dev+3f2c9a1b4d5e` count as `1.0.0` and the check fails while a release candidate is prepared, before the release ships. Versions compare as numbers, by major version, then minor version, then patch version, so `0.10.0` is later than `0.9.3`.

The flag check fails when any of these holds:

- The workspace version is equal to or later than the flag's `remove_by`. The release numbered `remove_by` never contains the flag.
- The flag is on by default, and its `remove_by` is later than the bound: `on_by_default` with its minor version raised by two and its patch set to `0`. A flag on by default at `0.4.0` or `0.4.3` has the bound `0.6.0`. Patch versions don't count as releases here: a patch release fixes defects without changing which functionality is on. A major release also ends the window: a flag on by default at `0.9.0` has the bound `0.11.0`, so the flag check fails at `1.0.0`.
- `added` or `on_by_default` is later than the workspace version, or `on_by_default` is earlier than `added`.
- The name is declared twice or isn't lowercase letters, digits, and hyphens starting with a letter, or the description is empty or contains only whitespace.

A flag that's off by default has no bound beyond its own `remove_by`. Choose the earliest version by which the preview either turns on by default or is dropped. A later `remove_by` is a reviewed change to the declaration with its reason, and a flag that's on by default can't move its `remove_by` past the bound.

This diagram shows how a flag moves through releases and which rule ends each state:

```mermaid
stateDiagram-v2
    [*] --> Off: a change declares the flag with on_by_default None
    Off --> On: a change sets on_by_default to the workspace version
    Off --> Removed: the preview is dropped by remove_by
    On --> Removed: by remove_by, at most two minor versions after on_by_default
    Removed --> [*]
```

## Stale references

The flag check also fails when the code and the declaration disagree. The check tokenizes every Rust source under [crates](../../crates) and finds the name `is_on` or its raw identifier spelling `r#is_on` followed by arguments in parentheses, at any depth. It reads tokens, not text, so a comment, a doc comment, or a string literal that mentions `is_on` isn't a read. It skips the whole declaration crate, [crates/azure-double-flags](../../crates/azure-double-flags), because that crate defines `is_on` and its tests read fixture flags.

- A read that names a flag the declaration doesn't have fails, with its file and line.
- A read with anything other than one string literal and an optional trailing comma fails. The check compares the literal's decoded value with the declared names, so equivalent plain, escaped, and raw strings name the same flag.
- A source the check can't tokenize fails, with its file and line, so the check never skips a read.
- A declared flag that no code reads fails, because it guards nothing. The `test` flag is the exception: it guards nothing by design.

## Run the flag check

`cargo xtask flags` runs every check on this page. The [xtask page](../xtask.md#cargo-xtask-flags) shows its output. The task's tests in [xtask/tests/flags.rs](../../xtask/tests/flags.rs) run it on the workspace, so a finding also fails the `test` step of `cargo xtask ci`. Plain `cargo build` does not run the flag check.

## Remove a flag

1. Remove each read. For a flag that's on by default, keep the code that runs when the flag is on and remove the other path. For a dropped preview, remove the code the flag guards.
2. Remove the flag's entry from `FLAGS` and its name constant, if it has one.
3. Update tests, fixtures, and examples that require the flag, including store, management API, CLI, and portal tests. Keep coverage of behavior that remains after the flag is gone.
4. Run `cargo xtask flags`. It prints one `ok:` line when every check in the validator passes. Run the tests for the affected surfaces as well.

When removing `test`, also remove the checker's exception for flags with no readers and its test for that exception. The checker's lifetime and literal-spelling fixtures use synthetic declarations and do not need the `test` flag.
