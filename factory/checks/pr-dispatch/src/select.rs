//! Chooses the pull requests a maintainer can review now, from what GitHub CLI reports.
use serde::{Deserialize, Serialize};

/// GitHub CLI reports at most this many checks for a head, without saying whether it cut more.
const CHECK_LIMIT: usize = 100;

/// Check results that don't fail a head.
const PASSING: [&str; 3] = ["SUCCESS", "NEUTRAL", "SKIPPED"];

/// Status context states that are final.
const FINAL_STATES: [&str; 3] = ["SUCCESS", "FAILURE", "ERROR"];

/// One open pull request as `gh pr list --json` reports it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Pull {
    number: u64,
    #[serde(default)]
    is_draft: Option<bool>,
    #[serde(default)]
    author: Option<Author>,
    #[serde(default)]
    head_ref_oid: Option<String>,
    #[serde(default)]
    status_check_rollup: Option<Vec<Check>>,
}

#[derive(Debug, Deserialize)]
struct Author {
    #[serde(default)]
    login: Option<String>,
}

/// A check run, which has a status and a conclusion, or a status context, which has a state.
#[derive(Debug, Deserialize)]
struct Check {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    state: Option<String>,
}

/// A pull request ready for review: its number, its head commit, and its checks' result.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Ready {
    number: u64,
    head: String,
    checks: &'static str,
}

/// The most open pull requests the command asks GitHub CLI for.
pub(crate) const PULL_LIMIT: usize = 100;

/// The pull requests ready for review, and a warning for each way the queue may miss some.
#[derive(Debug)]
pub(crate) struct Selection {
    pub(crate) queue: Vec<Ready>,
    pub(crate) warnings: Vec<String>,
}

/// Keeps, in order, each pull request that another author opened, that isn't a draft, and
/// whose head has between 1 and 99 checks, all finished. Warns when the read filled its window
/// of `PULL_LIMIT` pull requests and when it skips a candidate at the check limit.
pub(crate) fn queue(pulls: &[Pull], login: &str) -> Selection {
    let mut warnings = Vec::new();
    if pulls.len() >= PULL_LIMIT {
        warnings.push(format!(
            "warning: the command reads at most {PULL_LIMIT} open pull requests, so older pull requests may be missing from the queue."
        ));
    }
    let mut queue = Vec::new();
    for pull in pulls {
        let Some((head, checks)) = candidate(pull, login) else {
            continue;
        };
        if checks.len() >= CHECK_LIMIT {
            warnings.push(format!(
                "warning: pull request #{} has {CHECK_LIMIT} or more checks, the most GitHub CLI reports, so it isn't in the queue.",
                pull.number
            ));
        } else if let Some(checks) = outcome(checks) {
            queue.push(Ready {
                number: pull.number,
                head: head.to_owned(),
                checks,
            });
        }
    }
    Selection { queue, warnings }
}

/// Returns the head and checks of a pull request that another author opened, that isn't a
/// draft, and whose head is a full commit SHA with at least one check.
fn candidate<'a>(pull: &'a Pull, login: &str) -> Option<(&'a str, &'a [Check])> {
    if pull.is_draft.unwrap_or(false) {
        return None;
    }
    let author = pull.author.as_ref()?.login.as_deref()?;
    if author.is_empty() || author.eq_ignore_ascii_case(login) {
        return None;
    }
    let head = pull
        .head_ref_oid
        .as_deref()
        .filter(|head| is_commit_sha(head))?;
    let checks = pull.status_check_rollup.as_deref()?;
    (!checks.is_empty()).then_some((head, checks))
}

/// Returns `passed` or `failed` when every check finished, or `None` while one is pending.
fn outcome(checks: &[Check]) -> Option<&'static str> {
    let results: Vec<&str> = checks.iter().map(result).collect::<Option<_>>()?;
    let passed = results.iter().all(|result| one_of(result, &PASSING));
    Some(if passed { "passed" } else { "failed" })
}

/// Whether `head` is a full 40-digit hexadecimal commit SHA.
fn is_commit_sha(head: &str) -> bool {
    head.len() == 40 && head.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Returns a finished check's conclusion or state, or `None` while it's pending.
fn result(check: &Check) -> Option<&str> {
    let completed = check
        .status
        .as_deref()
        .is_some_and(|status| status.eq_ignore_ascii_case("COMPLETED"));
    let conclusion = check
        .conclusion
        .as_deref()
        .filter(|value| !value.is_empty());
    match conclusion {
        Some(conclusion) if completed => Some(conclusion),
        _ => check
            .state
            .as_deref()
            .filter(|state| one_of(state, &FINAL_STATES)),
    }
}

fn one_of(value: &str, values: &[&str]) -> bool {
    values.iter().any(|known| value.eq_ignore_ascii_case(known))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const LOGIN: &str = "reviewer";

    fn head(number: u64) -> String {
        format!("{number:040x}")
    }

    fn success() -> Value {
        json!({ "status": "COMPLETED", "conclusion": "SUCCESS" })
    }

    fn pull(number: u64, checks: &Value) -> Value {
        json!({
            "number": number,
            "isDraft": false,
            "author": { "login": "contributor" },
            "headRefOid": head(number),
            "statusCheckRollup": checks,
        })
    }

    fn selection(pulls: &[Value]) -> Selection {
        let pulls: Vec<Pull> = serde_json::from_value(json!(pulls)).unwrap();
        queue(&pulls, LOGIN)
    }

    fn select(pulls: &[Value]) -> Vec<Ready> {
        selection(pulls).queue
    }

    fn numbers(pulls: &[Value]) -> Vec<u64> {
        select(pulls).iter().map(|ready| ready.number).collect()
    }

    fn checks(rollup: &Value) -> Option<&'static str> {
        select(&[pull(1, rollup)]).first().map(|ready| ready.checks)
    }

    #[test]
    fn a_finished_pull_request_from_another_author_is_listed_with_its_head() {
        assert_eq!(
            select(&[pull(1, &json!([success()]))]),
            [Ready {
                number: 1,
                head: head(1),
                checks: "passed"
            }]
        );
    }

    #[test]
    fn the_queue_is_a_compact_json_array_in_the_order_github_lists_pull_requests() {
        let queue = select(&[
            pull(7, &json!([success()])),
            pull(3, &json!([{ "state": "FAILURE" }])),
        ]);
        assert_eq!(
            serde_json::to_string(&queue).unwrap(),
            format!(
                r#"[{{"number":7,"head":"{}","checks":"passed"}},{{"number":3,"head":"{}","checks":"failed"}}]"#,
                head(7),
                head(3)
            )
        );
    }

    #[test]
    fn an_empty_queue_is_an_empty_json_array() {
        assert_eq!(serde_json::to_string(&select(&[])).unwrap(), "[]");
        let skipped = select(&[pull(1, &json!([]))]);
        assert_eq!(serde_json::to_string(&skipped).unwrap(), "[]");
    }

    #[test]
    fn neutral_and_skipped_checks_pass() {
        let rollup = json!([
            success(),
            { "status": "COMPLETED", "conclusion": "NEUTRAL" },
            { "status": "COMPLETED", "conclusion": "SKIPPED" },
            { "state": "SUCCESS" },
        ]);
        assert_eq!(checks(&rollup), Some("passed"));
    }

    #[test]
    fn any_other_finished_result_fails() {
        for failed in [
            json!({ "status": "COMPLETED", "conclusion": "FAILURE" }),
            json!({ "status": "COMPLETED", "conclusion": "CANCELLED" }),
            json!({ "status": "COMPLETED", "conclusion": "TIMED_OUT" }),
            json!({ "status": "COMPLETED", "conclusion": "ACTION_REQUIRED" }),
            json!({ "state": "FAILURE" }),
            json!({ "state": "ERROR" }),
        ] {
            assert_eq!(
                checks(&json!([success(), failed])),
                Some("failed"),
                "{failed}"
            );
        }
    }

    #[test]
    fn a_pending_check_skips_the_pull_request() {
        for pending in [
            json!({ "status": "IN_PROGRESS" }),
            json!({ "status": "QUEUED", "conclusion": "" }),
            json!({ "status": "COMPLETED", "conclusion": "" }),
            json!({ "status": "COMPLETED" }),
            json!({ "state": "PENDING" }),
            json!({ "state": "EXPECTED" }),
            json!({}),
        ] {
            assert_eq!(checks(&json!([success(), pending])), None, "{pending}");
        }
    }

    #[test]
    fn a_pending_check_skips_even_beside_a_failure() {
        let rollup = json!([{ "state": "FAILURE" }, { "status": "IN_PROGRESS" }]);
        assert_eq!(checks(&rollup), None);
    }

    #[test]
    fn a_head_without_checks_is_skipped() {
        assert_eq!(checks(&json!([])), None);
        assert_eq!(checks(&Value::Null), None);
        let mut missing = pull(1, &json!([]));
        missing.as_object_mut().unwrap().remove("statusCheckRollup");
        assert_eq!(numbers(&[missing]), [0; 0]);
    }

    #[test]
    fn a_head_with_100_or_more_checks_is_skipped() {
        let finished = |count: usize| json!(vec![success(); count]);
        assert_eq!(checks(&finished(99)), Some("passed"));
        assert_eq!(checks(&finished(100)), None);
        let mut failing = vec![success(); 99];
        failing.push(json!({ "state": "FAILURE" }));
        assert_eq!(checks(&json!(failing)), None);
        assert_eq!(checks(&finished(101)), None);
    }

    #[test]
    fn a_candidate_skipped_at_the_check_limit_is_warned_about() {
        let mut draft = pull(2, &json!(vec![success(); 100]));
        draft["isDraft"] = json!(true);
        let chosen = selection(&[
            pull(1, &json!(vec![success(); 100])),
            draft,
            pull(3, &json!(vec![success(); 99])),
        ]);
        assert_eq!(
            chosen
                .queue
                .iter()
                .map(|ready| ready.number)
                .collect::<Vec<_>>(),
            [3]
        );
        assert_eq!(
            chosen.warnings,
            [
                "warning: pull request #1 has 100 or more checks, the most GitHub CLI reports, so it isn't in the queue."
            ]
        );
    }

    #[test]
    fn a_full_window_of_pull_requests_is_warned_about() {
        let full: Vec<Value> = (1..=100)
            .map(|number| pull(number, &json!([success()])))
            .collect();
        let chosen = selection(&full);
        assert_eq!(chosen.queue.len(), 100);
        assert_eq!(
            chosen.warnings,
            [
                "warning: the command reads at most 100 open pull requests, so older pull requests may be missing from the queue."
            ]
        );
        assert_eq!(selection(&full[..99]).warnings, [""; 0]);
    }

    #[test]
    fn drafts_are_skipped() {
        let mut draft = pull(1, &json!([success()]));
        draft["isDraft"] = json!(true);
        let mut unmarked = pull(2, &json!([success()]));
        unmarked.as_object_mut().unwrap().remove("isDraft");
        assert_eq!(numbers(&[draft, unmarked]), [2]);
    }

    #[test]
    fn the_signed_in_accounts_own_pull_requests_are_skipped_in_any_case() {
        let mut own = pull(1, &json!([success()]));
        own["author"]["login"] = json!("REVIEWER");
        let mut exact = pull(2, &json!([success()]));
        exact["author"]["login"] = json!(LOGIN);
        assert_eq!(numbers(&[own, exact, pull(3, &json!([success()]))]), [3]);
    }

    #[test]
    fn a_pull_request_without_an_author_is_skipped() {
        let authors = [
            json!(null),
            json!({}),
            json!({ "login": null }),
            json!({ "login": "" }),
        ];
        let pulls: Vec<Value> = authors
            .into_iter()
            .map(|author| {
                let mut pull = pull(1, &json!([success()]));
                pull["author"] = author;
                pull
            })
            .collect();
        assert_eq!(numbers(&pulls), [0; 0]);
    }

    #[test]
    fn a_head_that_isnt_a_full_commit_sha_is_skipped() {
        let heads = [
            json!("not-a-commit"),
            json!(head(1)[1..]),
            json!(format!("{}0", head(1))),
            json!(format!("{}g", &head(1)[1..])),
            json!(""),
            json!(null),
        ];
        let pulls: Vec<Value> = heads
            .into_iter()
            .map(|head| {
                let mut pull = pull(1, &json!([success()]));
                pull["headRefOid"] = head;
                pull
            })
            .collect();
        assert_eq!(numbers(&pulls), [0; 0]);
    }
}
