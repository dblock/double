# Find pull requests ready for review

The pull request dispatcher lists pull requests for a maintainer to review. It runs once, keeps no state, and doesn't start an agent, post a review, or change the checkout. Its code is in [factory/checks/pr-dispatch](../../../factory/checks/pr-dispatch).

From the checkout root, with [GitHub CLI](https://cli.github.com/) signed in to `github.com`, run `cargo run --locked -p factory-pr-dispatch`. For example, a run against the public repository prints a queue like the following one. The queue changes as pull requests open, close, and finish their checks.

```console
$ cargo run --locked -p factory-pr-dispatch
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.03s
     Running `target/debug/pr-dispatch`
[{"number":274,"head":"3ae9f2ca2ee9d60303f954ad8c62d0bd4a3f75ea","checks":"failed"},{"number":273,"head":"fa39baf2398e517aa3f2e9cacef2772caab5fc08","checks":"passed"},{"number":267,"head":"adc3cc1b79b10119dbbdcd9381aa974c819d2e59","checks":"failed"},{"number":266,"head":"6799fd98a9d103ec11a3d4fcfb96f7058c71cf16","checks":"failed"},{"number":265,"head":"669d9a306c5ceb85e56995d301ae730094c9b0f2","checks":"failed"},{"number":264,"head":"467bb6016f470b9ed9db64203df6e57271da0fc7","checks":"passed"},{"number":263,"head":"a218bd7d0522595896a882f174ad41575b1539ed","checks":"passed"},{"number":260,"head":"ff2496c8850ca335ec03dddba2a309c37b79e0f7","checks":"passed"},{"number":259,"head":"0f3363ee53120637e26d711f60e20f074504382e","checks":"passed"},{"number":255,"head":"06ca2cd1504b39d9fc993985561c4179720974ac","checks":"passed"},{"number":252,"head":"bd91aaf620f0a38dbe2e3f4fdf31ec8ed86c802b","checks":"failed"},{"number":249,"head":"ec8e952db6e55f527ac36de75dc8e1a93937206d","checks":"failed"},{"number":248,"head":"6501dcf7bfeacc38c1e4377b90c2fed8082d9030","checks":"passed"},{"number":222,"head":"401077ad8f38fbd85dcefa4a4e77fdf1df9e59ec","checks":"passed"},{"number":212,"head":"932099a8518dd020f9f24b48f5c38822859a7d1d","checks":"passed"}]
```

The command makes two read requests through GitHub CLI: one for the signed-in login and one for up to 100 open pull requests in `Azure/double`. Both calls set `GH_PROMPT_DISABLED=1`, which turns off prompts, and `GH_TELEMETRY=0`, the telemetry opt-out that the [GitHub CLI environment documentation](https://cli.github.com/manual/gh_help_environment) describes. GitHub CLI [release 2.91.0](https://github.com/cli/cli/releases/tag/v2.91.0) and later collect telemetry unless it's turned off. The dispatcher takes no arguments, so it can't read another repository.

The dispatcher prints a compact JSON array with each eligible pull request's `number`, `head` commit SHA, and `checks` result. The result is `passed` when every completed check run concluded with `SUCCESS`, `NEUTRAL`, or `SKIPPED` and every commit status is `SUCCESS`, and `failed` otherwise. An empty queue is `[]`. The result reflects the checks GitHub reports at the time of the request, not whether branch protection permits a merge.

The dispatcher leaves a pull request out of the queue in these cases:

| Pull request | Reason |
|---|---|
| A draft | It isn't ready for review. |
| Opened by the signed-in login, ignoring letter case | A maintainer doesn't review their own pull request. |
| No identified author | The queue can't tell whose pull request it is. |
| A head that isn't a 40-digit hexadecimal SHA | A review needs the exact head commit. |
| A head with no checks or with a pending check | Its check result isn't final. |
| A head with 100 or more reported checks | GitHub CLI [asks GitHub for the first 100 checks](https://github.com/cli/cli/blob/v2.91.0/api/query_builder.go#L232-L242) of a head and may have left some out. |

The queue can miss candidates in two cases, and the command warns on standard error in each while standard output still holds the JSON array. A warning that can't be written is dropped, and the queue is still written.

| Case | Warning on standard error |
|---|---|
| The read returned 100 open pull requests, so older ones may not have been read. | `warning: the command reads at most 100 open pull requests, so older pull requests may be missing from the queue.` |
| A candidate's head has 100 or more reported checks, so the command skipped it. | `warning: pull request #<number> has 100 or more checks, the most GitHub CLI reports, so it isn't in the queue.` |

| Exit code | Meaning |
|---|---|
| 0 | The queue is on standard output. Standard error holds any warnings. |
| 1 | A GitHub CLI request failed, GitHub CLI couldn't start, its output wasn't the expected JSON, or GitHub returned no login. The reason is on standard error, such as `GitHub CLI failed with exit code 4.`, and nothing is on standard output. The command also exits with 1 when it can't write the queue to standard output. Then the last line on standard error starts with `cannot write the queue:`, and standard output may hold part of the queue. |
| 2 | An argument was given. The usage line is on standard error, and no request was made. |

Use the [contribution review agent](../../../CONTRIBUTING.md#review-your-change-with-the-contribution-review-agent) to draft a review for a selected pull request. Before posting it, run `gh pr view <number> --repo Azure/double --json headRefOid` and check that its `headRefOid` matches the queue's `head`.

Run the dispatcher's tests with `cargo test --locked -p factory-pr-dispatch`. The unit tests cover each selection rule. A unit test starts GitHub CLI from a path that doesn't exist and checks the error. The command tests run the built dispatcher against a stand-in `gh` that answers from files the test writes, so no test can start a `gh` installed on the host or call GitHub. The comment at the top of [tests/dispatch.rs](../../../factory/checks/pr-dispatch/tests/dispatch.rs) explains how the tests make the dispatcher find the stand-in. The tests check the two exact read requests and their environment, the JSON output, the empty queue, both warnings, the rejected argument, a failed request, output that isn't JSON, a queue that can't be written, and a warning that can't be written. In the two write tests, the stand-in holds its reply until the test closes the dispatcher's standard output or standard error, so the write always fails.
