# State store

Each Azure Double environment keeps its service state in memory. The decision draws on a comparison with SQLite across five criteria: atomic snapshot consistency, reset cost, portability, isolation, and startup.

## Decision

The chosen store keeps each environment's state in process memory, as an immutable map behind an atomic pointer. A write publishes a new map with a compare-and-swap, and a snapshot shares the map it captures. The [`arc-swap`](https://docs.rs/arc-swap) crate provides the atomic pointer.

The in-memory store does as well as SQLite or better on all five criteria:

| Criterion | In memory | SQLite |
|---|---|---|
| Atomic snapshot consistency | No inconsistent snapshot in 6 runs. A snapshot takes 0.1 µs. | No inconsistent snapshot in 6 runs. A snapshot takes 7 to 66 µs under write load. |
| Reset cost | Resets 1,000 entries in 51 to 80 µs, and restores them in 13 to 18 µs. | Resets 1,000 entries in 231 to 605 µs, and restores them in 3.3 to 10 ms. |
| Portability | Compiles no C code; links with the system `cc`. Checks for every target tried. 3 crates. | Needs a C compiler for every target. 15 crates. |
| Isolation | No leaked keys during parallel writes and a reset. No files or file descriptors per environment. | No leaked keys during parallel writes and a reset. 3 files and 5 file descriptors per environment. |
| Startup | Creates an environment and serves a request in 0.7 to 1.0 µs. | Creates an environment and serves a request in 0.48 to 2.4 ms. |

Each criterion's [results](#results) lead to the decision this way:

- **Atomic snapshot consistency.** Neither store produces an inconsistent snapshot in any run, so consistency alone leaves both in. An in-memory snapshot takes 0.1 µs, and a SQLite snapshot takes 7 to 66 µs under write load, so the snapshot cost favors memory.
- **Reset cost.** At every measured size, an in-memory restore is 250 to 1,000 times faster than a SQLite restore, and an in-memory reset is 1.7 to 9 times faster than a SQLite reset. This criterion favors memory.
- **Portability.** The in-memory store compiles no C code and needs only the system `cc` as its linker, and its check for every other target tried succeeds without a cross compiler. SQLite compiles its bundled C source, so it needs a C compiler for each target, and every check for another target fails without one. This criterion favors memory.
- **Isolation.** Neither store leaks a key between environments during parallel writes and a reset of one environment, so leaks leave both in. The experiment doesn't check for leaks after a restore. An in-memory environment holds no files or file descriptors, and a SQLite environment holds 3 files and 5 file descriptors, which parallel environments have to keep on separate paths. This criterion favors memory.
- **Startup.** An in-memory environment creates and serves its first request in 0.7 to 1.0 µs, and a SQLite environment takes 0.48 to 2.4 ms. This criterion favors memory.

Request cost isn't one of the five criteria, and it's the one measurement where SQLite does better. At 1,000 entries on tmpfs, and from 10,000 entries on both filesystems, a SQLite write is faster than an in-memory write, which copies the map. This cost is the in-memory store's main limit, and [Limits](#limits) describes how a persistent map reduces it.

## Candidates

Both candidates store keys and 1 KiB values for one environment, and both follow [No locks](principles.md#p9-no-locks).

**In memory.** The state is an immutable `BTreeMap` behind an `ArcSwap` pointer. A write clones the map, changes the clone, and publishes it with a compare-and-swap. If another write published first, the write retries against the newer map. A snapshot clones the pointer, so it copies no entries. Restore and reset swap in another map, then drop the map they replaced.

**SQLite.** Each environment is one database file, opened through [`rusqlite`](https://docs.rs/rusqlite) with the bundled [SQLite](https://sqlite.org/) 3.54.1. The database uses [write-ahead logging](https://sqlite.org/wal.html), `synchronous = OFF`, and one connection per thread. Each operation is one short transaction, which [No locks](principles.md#p9-no-locks) allows. A snapshot copies the database into an in-memory database through the [online backup API](https://sqlite.org/backup.html), and a restore copies it back. A reset deletes every row. These settings favor speed over durability, because a test environment's live state doesn't need to survive a power loss.

## Method

The [archived harness](https://github.com/Azure/double/tree/29a4c96/experiments/state-store) runs each workload against both candidates and prints the option, criterion, metric, and value for each measurement. Azure Double removed the harness from the repository after choosing the in-memory store.

**Environment.** The measurements run in the [acceptance environment](../factory/README.md#acceptance-environment): a container from `mcr.microsoft.com/azurelinux/core:4-2026120601@sha256:a240a9f782f535099cbf4d60d0e5876914c225d17d5953928cd0b32e826644d5` with Rust 1.100.1 and GCC 15.3.1 added, running as user `dev` with `--network none` and `--pull=never`. Crates and packages come in during a separate provisioning step, so the measurement container has no network.

**Hardware.** An AMD Ryzen AI 7 PRO 350 (8 cores, 16 threads) with 32 GB of memory runs Podman 5.8.10 in a WSL 2 virtual machine with 16 CPUs, 15.2 GiB of memory, and Linux 6.18.58.1. Other workloads share the host, and the 1-minute load average is between 9.3 and 18.9 at the start and end of each run. Each option therefore runs three times on each filesystem, and every table lists all three results in ascending order, so the middle value is the median.

**Filesystems.** Three runs keep SQLite's files on the container's overlay root filesystem, and three keep them on a 4 GiB tmpfs. The `TMPDIR` variable selects the filesystem.

**Workloads.**

- **Consistency.** Four writer threads move one unit between random pairs of 64 accounts for 2 seconds, each move in one atomic operation. A reader takes snapshots in a loop, and every consistent snapshot sums to the starting total. After each snapshot, the reader also sums the accounts one key at a time outside a snapshot. That sum is a negative control: it shows that the workload produces inconsistent reads when no snapshot protects them.
- **Reset cost.** An environment loads 100, 1,000, 10,000, or 100,000 entries of 1 KiB under Azure Resource Manager resource IDs. The workload records the median of 201, 201, 51, or 11 repetitions of each operation: write one entry, read one entry, take a snapshot, restore a snapshot after one write, and reset after reloading every entry.
- **Portability.** A clean release build of each option alone, the same build with `CC` and `CXX` set to `false` so that no build script can compile C or C++, and `cargo check` for two other Linux targets, `aarch64-unknown-linux-gnu` and `x86_64-unknown-linux-musl`, with no cross compiler installed. The portability comparison checks Linux targets; [Tech stack](../architecture.md#tech-stack) lists the supported platforms. The crate count is the number of distinct crates each option builds, including the harness.
- **Isolation.** Eight environments each get two writer threads, and all sixteen threads write 1,000 keys of 1 KiB at the same time. Environment 0 is then reset, and every environment lists its keys. A key outside the environment's own prefix is a leak. A key count other than 1,000, or 0 for the reset environment, is a wrong count. Environment 0 is then restored, and only its key count is checked again: anything other than 1,000 is a wrong count. The workload also records the files, open file descriptors, and resident memory each environment adds.
- **Startup.** The median of 50 in-process runs that create an environment, write one entry, and read it back. The median of 20 child processes that do the same and then report that they are ready, next to 20 child processes that report without creating anything.

## Results

Each section covers one criterion, and the last covers request cost. Where a table has a column per option and filesystem, each cell lists the three runs in ascending order.

### Atomic snapshot consistency

The table counts transfers, snapshots, and wrong totals in each 2-second run, and gives snapshot times in microseconds.

| Measurement | Memory, overlay | Memory, tmpfs | SQLite, overlay | SQLite, tmpfs |
|---|--:|--:|--:|--:|
| Transfers committed in 2 s | 408,791 / 485,135 / 489,519 | 419,572 / 429,641 / 430,668 | 26,211 / 30,479 / 44,001 | 38,869 / 41,260 / 49,234 |
| Snapshots taken | 106,641 / 129,871 / 244,706 | 155,259 / 207,020 / 217,554 | 2,491 / 5,957 / 7,849 | 2,529 / 2,770 / 3,404 |
| Snapshots with a wrong total | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 |
| Key-by-key reads with a wrong total | 31,488 / 51,373 / 60,943 | 48,942 / 52,218 / 61,169 | 1,208 / 1,393 / 1,398 | 1,443 / 1,533 / 2,182 |
| Snapshot p50 (µs) | 0.1 / 0.1 / 0.1 | 0.1 / 0.1 / 0.1 | 7.0 / 10.4 / 65.8 | 46.5 / 50.9 / 60.5 |
| Snapshot p99 (µs) | 0.2 / 0.2 / 0.3 | 0.2 / 0.2 / 0.2 | 134.3 / 187.2 / 381.7 | 213.6 / 312.7 / 408.3 |

Both stores produce only consistent snapshots, while the negative control finds inconsistent totals in every run. Comparing medians on the same filesystem, an in-memory snapshot is 100 to 500 times faster, and writers commit 10 to 16 times as many transfers.

### Reset cost

Each cell is the median time of one operation, in microseconds.

| Measurement | Memory, overlay | Memory, tmpfs | SQLite, overlay | SQLite, tmpfs |
|---|--:|--:|--:|--:|
| Snapshot, 100 entries | 0.0 / 0.0 / 0.0 | 0.0 / 0.0 / 0.1 | 23.8 / 32.0 / 46.9 | 25.6 / 50.4 / 67.1 |
| Snapshot, 1,000 entries | 0.0 / 0.0 / 0.0 | 0.0 / 0.0 / 0.0 | 1,845.6 / 2,094.9 / 3,061.1 | 1,569.4 / 1,958.5 / 2,957.0 |
| Snapshot, 10,000 entries | 0.0 / 0.0 / 0.0 | 0.0 / 0.0 / 0.0 | 24,394.1 / 34,275.8 / 78,070.7 | 14,876.4 / 18,938.6 / 27,329.6 |
| Snapshot, 100,000 entries | 0.0 / 0.1 / 0.1 | 0.0 / 0.0 / 0.1 | 400,835.1 / 406,128.7 / 587,392.3 | 335,959.6 / 463,665.4 / 646,106.9 |
| Restore, 100 entries | 1.4 / 1.7 / 1.8 | 1.4 / 1.8 / 2.3 | 482.7 / 521.9 / 695.9 | 241.8 / 460.8 / 506.4 |
| Restore, 1,000 entries | 12.8 / 15.2 / 18.1 | 13.5 / 17.2 / 18.2 | 7,757.2 / 10,034.6 / 10,074.6 | 3,293.6 / 4,558.6 / 7,246.6 |
| Restore, 10,000 entries | 114.9 / 159.1 / 191.6 | 143.3 / 171.0 / 181.6 | 134,118.6 / 170,744.5 / 200,572.8 | 46,432.8 / 62,829.6 / 67,599.7 |
| Restore, 100,000 entries | 2,149.2 / 3,113.5 / 3,716.5 | 1,952.2 / 2,082.3 / 2,281.0 | 771,818.2 / 1,062,142.1 / 1,067,599.6 | 523,496.7 / 672,022.5 / 1,642,895.6 |
| Reset, 100 entries | 5.3 / 6.6 / 8.0 | 5.5 / 7.2 / 8.8 | 26.1 / 29.9 / 47.9 | 21.7 / 29.0 / 43.5 |
| Reset, 1,000 entries | 51.0 / 62.2 / 79.9 | 53.5 / 74.3 / 77.0 | 447.4 / 576.8 / 604.9 | 230.5 / 400.0 / 492.1 |
| Reset, 10,000 entries | 604.4 / 1,360.3 / 2,705.5 | 641.9 / 958.1 / 1,149.6 | 4,693.5 / 5,463.8 / 5,554.7 | 2,494.2 / 2,500.7 / 4,040.9 |
| Reset, 100,000 entries | 15,034.1 / 17,550.9 / 35,526.3 | 12,868.6 / 15,680.3 / 16,432.8 | 26,515.3 / 29,799.6 / 30,755.9 | 23,506.6 / 29,678.0 / 51,137.4 |

An in-memory snapshot costs the same at every size. In-memory restore and reset grow with the size of the map they drop, and stay faster than SQLite at every size. Comparing medians on the same filesystem, restore is 250 to 1,000 times faster and reset is 1.7 to 9 times faster.

### Portability

The table compares a build of each option alone, a build in which no build script can compile C, and checks for other targets. Every build that succeeds links with the system `cc`.

| Measurement | In memory | SQLite |
|---|---|---|
| Clean release build | 11.5 s | 161.9 s |
| Release binary | 719,576 bytes | 2,905,984 bytes |
| Crates built, including the harness | 3 | 15 |
| Build with `CC` and `CXX` set to `false` | Succeeds | Fails: the `libsqlite3-sys` build script can't compile SQLite |
| `cargo check` for `aarch64-unknown-linux-gnu` | Succeeds | Fails: `aarch64-linux-gnu-gcc` not found |
| `cargo check` for `x86_64-unknown-linux-musl` | Succeeds | Fails: `x86_64-linux-musl-gcc` not found |

The build times come from one run each, under the same host load as the other measurements. Both options run on the overlay filesystem and on tmpfs. SQLite's write-ahead log also needs shared memory between connections, which [doesn't work over a network filesystem](https://sqlite.org/wal.html).

### Isolation

The table counts leaked keys and wrong key counts, and the resources each environment adds.

| Measurement | Memory, overlay | Memory, tmpfs | SQLite, overlay | SQLite, tmpfs |
|---|--:|--:|--:|--:|
| Keys from another environment | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 |
| Environments with a wrong key count | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 |
| Files per environment | 0 / 0 / 0 | 0 / 0 / 0 | 3 / 3 / 3 | 3 / 3 / 3 |
| Open file descriptors per environment | 0 / 0 / 0 | 0 / 0 / 0 | 5 / 5 / 5 | 5 / 5 / 5 |
| Resident memory per environment (KiB) | 1,348 / 1,400 / 1,415 | 1,322 / 1,352 / 1,402 | 2,526 / 2,580 / 2,753 | 154 / 2,788 / 2,845 |

Both stores keep environments apart during parallel writes and after a reset of one environment, and the restore brings back all 1,000 of the restored environment's keys. The experiment doesn't list the other environments or check key prefixes after the restore, so it shows no isolation result for the restore. An in-memory environment holds no files or descriptors, so parallel runs can't collide on a path. Resident memory is the change in the process total, so one run can differ widely from the others, as in the 154 KiB SQLite run.

### Startup

Each cell is a median time in microseconds.

| Measurement | Memory, overlay | Memory, tmpfs | SQLite, overlay | SQLite, tmpfs |
|---|--:|--:|--:|--:|
| Create and serve, in process | 0.8 / 0.9 / 1.0 | 0.7 / 0.8 / 0.8 | 897.7 / 1,211.6 / 2,422.6 | 479.5 / 535.2 / 881.2 |
| Start a process, create and serve | 1,343.2 / 2,179.9 / 2,722.5 | 1,416.2 / 1,535.9 / 1,706.7 | 3,427.7 / 3,603.5 / 7,197.6 | 1,616.9 / 2,214.9 / 2,325.9 |
| Start a process that does nothing | 1,307.1 / 1,501.0 / 2,577.4 | 1,331.2 / 1,379.5 / 1,688.4 | 1,479.4 / 1,848.1 / 2,886.9 | 934.6 / 1,576.3 / 1,707.3 |

An in-memory environment starts in about a microsecond, and in a new process its cost is within the variation of starting an empty process. SQLite takes 0.48 to 2.4 ms in process to create and configure the database file and serve the request.

### Request cost

Request cost isn't one of the five criteria, but [Fast](principles.md#p10-fast) budgets requests too. Each cell is a median time in microseconds, except the load rows, which time one load of every entry.

| Measurement | Memory, overlay | Memory, tmpfs | SQLite, overlay | SQLite, tmpfs |
|---|--:|--:|--:|--:|
| Write, 100 entries | 2.7 / 3.3 / 3.7 | 2.9 / 3.7 / 4.6 | 8.1 / 14.4 / 24.1 | 7.4 / 14.4 / 19.4 |
| Write, 1,000 entries | 26.3 / 34.6 / 38.0 | 27.5 / 34.7 / 45.1 | 35.1 / 43.5 / 57.5 | 26.1 / 27.0 / 27.8 |
| Write, 10,000 entries | 234.9 / 334.7 / 414.7 | 303.0 / 343.9 / 348.1 | 51.4 / 54.5 / 114.5 | 32.4 / 51.1 / 57.3 |
| Write, 100,000 entries | 3,575.6 / 6,343.9 / 14,116.2 | 4,394.6 / 4,881.3 / 6,929.7 | 70.9 / 75.7 / 80.3 | 53.8 / 54.0 / 87.6 |
| Read, 100 entries | 0.1 / 0.1 / 0.1 | 0.1 / 0.1 / 0.1 | 3.4 / 3.6 / 5.2 | 3.0 / 5.3 / 6.1 |
| Read, 1,000 entries | 0.1 / 0.3 / 0.6 | 0.1 / 0.4 / 0.5 | 11.3 / 12.2 / 18.9 | 9.1 / 9.8 / 10.5 |
| Read, 10,000 entries | 0.3 / 1.0 / 1.2 | 1.0 / 1.1 / 1.4 | 18.9 / 19.5 / 52.3 | 10.2 / 19.3 / 24.1 |
| Read, 100,000 entries | 2.9 / 4.8 / 5.8 | 2.3 / 3.4 / 5.2 | 22.1 / 22.7 / 25.1 | 15.1 / 18.7 / 29.9 |
| Load 100 entries | 59.7 / 74.3 / 93.3 | 60.2 / 97.3 / 99.2 | 1,297.7 / 1,336.3 / 1,616.7 | 651.0 / 1,249.0 / 1,330.8 |
| Load 1,000 entries | 717.1 / 1,077.7 / 1,249.8 | 699.5 / 1,991.3 / 2,007.5 | 20,171.6 / 40,674.2 / 44,381.9 | 13,911.5 / 15,855.0 / 16,479.0 |
| Load 10,000 entries | 7,627.9 / 10,634.8 / 21,119.4 | 12,682.5 / 13,208.4 / 14,926.9 | 448,613.0 / 677,154.3 / 2,057,366.4 | 394,459.7 / 399,919.3 / 404,253.1 |
| Load 100,000 entries | 104,490.5 / 249,912.4 / 482,936.8 | 122,424.1 / 123,604.3 / 182,807.0 | 6,424,282.9 / 6,490,911.2 / 27,108,588.9 | 3,917,638.5 / 4,928,651.7 / 14,905,519.8 |

In-memory reads are faster at every size. In-memory writes are faster at 100 entries on both filesystems and at 1,000 entries on the overlay filesystem. At 1,000 entries on tmpfs, SQLite writes are faster: the in-memory median is 34.7 µs and SQLite's is 27.0 µs. From 10,000 entries, SQLite writes are faster on both filesystems, because each in-memory write copies the map.

## Limits

- **Write cost grows with the environment.** An in-memory write copies the map, so its median cost is about 3.5 µs at 100 entries, 35 µs at 1,000, 340 µs at 10,000, and 4.9 to 6.3 ms at 100,000. A persistent map, which shares unchanged nodes between versions, makes a write's cost grow with the logarithm of the size instead. The [state engine](#state-engine)'s interface doesn't expose its map type, so such a map can replace it without changing any caller.
- **State lives in the process.** The store holds an environment's live state in memory. An environment that outlives its process needs a saved snapshot written to disk, which the store itself doesn't write.

## Budget inputs

[Fast](principles.md#p10-fast) sets each budget by experiment. For an environment of up to 1,000 entries, the in-memory medians in these runs are at most 0.1 µs for a snapshot, 18.2 µs for a restore, 79.9 µs for a reset, 45.1 µs for a write, 0.6 µs for a read, and 1.0 µs to create an environment and serve its first request.

## State engine

The [`azure-double-state`](../../crates/azure-double-state) crate implements the chosen store. A `Store` holds one environment's entries, each a value with the version of the write that stored it.

### Versions and preconditions

Each successful put increments the store's version by exactly one, across all keys, and the first gets version 1. A put whose precondition fails, a delete, a restore, and a reset leave the version unchanged, so a later write never reissues a version that an earlier write in the same store used. A restore brings back each entry at the version it had when the snapshot was taken, so a version saved in the snapshot matches its entry again. A store restores only its own snapshots and returns `ForeignSnapshot` for another store's, because that store's versions come from another counter. A version maps to an HTTP `ETag`.

Every write carries a precondition on the entry's current version:

| Precondition | HTTP equivalent | Holds when |
|---|---|---|
| `None` | No condition header | Always |
| `Absent` | `If-None-Match: *` | The entry is absent |
| `Exists` | `If-Match: *` | The entry exists |
| `Matches(version)` | `If-Match` with an `ETag` | The entry exists at that version |

A write whose precondition fails returns `PreconditionFailed` with the entry's current version, and the store is unchanged. A delete of an absent entry whose precondition holds returns `false` and publishes nothing.

### Concurrency

The store follows [No locks](principles.md#p9-no-locks). A write never waits for another caller, so a paused or crashed caller can't stall it:

```mermaid
flowchart TD
    Yield1["Yield point"] --> Load["Load the current state"]
    Load --> Check{"Precondition holds?"}
    Check -- No --> Fail["Return PreconditionFailed"]
    Check -- Yes --> Change{"Anything to publish?"}
    Change -- No --> Same["Return without publishing"]
    Change -- Yes --> Build["Build the next map and version"]
    Build --> Yield2["Yield point"]
    Yield2 --> Swap{"Compare-and-swap succeeds?"}
    Swap -- Yes --> Done["Return the result"]
    Swap -- No --> Yield1
```

A snapshot loads the current map and shares it, so later writes leave the snapshot unchanged. Restore and reset publish a different map with the same compare-and-swap loop. A restore first checks that the snapshot shares the store's identity, which each store allocates when it's created and passes to its snapshots.

A store from `Store::with_yield_point` calls the given function at the two yield points in the flowchart, where another change can interleave: before the loop loads the current state, and before the compare-and-swap. The linearizability tests pass the yield of their thread scheduler there. Without those calls, the scheduler switches threads only between whole operations, and a store that loses an update still passes. `Store::with_yield_point` is a scheduling hook for concurrency tests. Production code uses `Store::new`, which passes a function that does nothing.

### Dependencies

[`arc-swap`](https://docs.rs/arc-swap) 1.9.5, under MIT or Apache-2.0, provides the atomic pointer to the current state. The standard library has no atomic pointer to an `Arc` with lock-free loads, and building one on raw pointers needs `unsafe` code, which the workspace forbids. `arc-swap` uses [`rustversion`](https://docs.rs/rustversion) 1.0.23, under MIT or Apache-2.0, at build time.

### Tests

The tests run the engine itself:

- The example in the `Store` documentation runs as a doc test. It creates a store, writes with `Absent` and then `Matches`, reads the entry back, and checks that a write at the earlier version fails.
- [`state_conditional_write`](../../crates/azure-double-state/tests/state_conditional_write.rs) checks that a write with a stale version fails with `PreconditionFailed` and leaves every entry and the version unchanged, so the next successful put gets the previous put's version plus one. It also checks that `Absent`, `Exists`, and `Matches` fail when they should, that a version discarded by a restore or reset never matches a later write, that a saved version matches immediately after its restore, that a store rejects another store's snapshot and stays unchanged, and that eight threads writing against one version produce exactly one winner.
- [`reference_model`](../../crates/azure-double-state/tests/reference_model.rs) generates sequences of up to 39 operations with [`proptest-state-machine`](https://docs.rs/proptest-state-machine) and runs each sequence on a store and on a plain-Rust [model](../../crates/azure-double-state/tests/support/model.rs) of the same behavior. Operations are get, put and delete under each precondition, list, snapshot, restore of an earlier snapshot, and reset, over three keys. After every operation, the store's result and its entries must equal the model's. A failing sequence is reduced to a minimal one. The test runs 1024 sequences from a fixed seed, so every run checks the same sequences, and `PROPTEST_RNG_SEED` selects another seed. Failures aren't saved to a file, so an earlier failure can't change which sequences a later run checks.
- [`linearizability`](../../crates/azure-double-state/tests/linearizability.rs) runs two or three operations on each of three threads against one store under [`shuttle`](https://docs.rs/shuttle), which controls the thread schedule. Each test explores 2000 random schedules and 2000 schedules from the probabilistic concurrency testing scheduler at depth 3. Every run records when each operation starts and returns, then searches for an order of the operations that keeps every operation that returned before another started ahead of it and in which the reference model gives every recorded result. A save records the keys, values, and versions in the snapshot it took, so a snapshot that disagrees with the model fails the same way. A run with no such order fails. The three tests cover conditional writes against one version, unconditional writes to different keys, and restore and reset during writes.

The schedules come from a fixed seed, so every run checks the same ones. A failure prints the history and the one schedule that failed, as a hexadecimal string after `failing schedule:`. Run the tests again in one of two ways:

- **Rerun with another seed.** `SHUTTLE_RANDOM_SEED` replaces the fixed seed, and each test runs a whole different series of schedules. Use it to look for failures the fixed seed misses. A seed can't pick out one schedule in a series.
- **Replay one schedule.** `LINEARIZABILITY_SCHEDULE` holds a printed schedule, and the test runs exactly that schedule once, in place of the series. Name the failing test, because each test has its own schedules, and replay on the same code, because a schedule records thread switches in the code that printed it:

  ```sh
  LINEARIZABILITY_SCHEDULE=<schedule> cargo test --locked -p azure-double-state --test linearizability <test> -- --exact
  ```

The reference-model test uses [`proptest`](https://docs.rs/proptest) 1.12.0 and `proptest-state-machine` 0.9.0, both under MIT or Apache-2.0, as development dependencies only. `proptest-state-machine` is the state-machine testing crate the factory's [reference models](../factory/README.md#reference-models-and-generated-tests) use, and `proptest` generates and reduces the cases. Every crate either of them brings in is available under MIT, Apache-2.0, or both.

The linearizability tests use `shuttle` 0.9.11, under Apache-2.0, as a development dependency only. It is the schedule-exploration crate the factory's [reference models](../factory/README.md#reference-models-and-generated-tests) name for code that follows [No locks](principles.md#p9-no-locks). Every crate it brings in is available under MIT, Apache-2.0, or both.
