//! `copilot-dispatch` turns a work order into one Copilot call and reports what it spent.
use crate::{
    stand_in::value,
    support::{PLAN, PLUGIN, Scratch, options, same, started_then_spent, text},
};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Output};

/// The sentences the dispatch program adds after the prompt to say how to return the result, for
/// an attempt whose directory is `dir`.
fn reply(dir: &Path) -> String {
    format!(
        "When you finish, write the JSON object to the file `{}`, and end your reply with a \
         sentence that says you did. If you have no tool that writes a file, end your reply with \
         the JSON object instead, with nothing after it.",
        dir.join("result").join("result.json").display()
    )
}

/// Every `flag` value in `args`, in order.
fn values<'a>(args: &'a [String], flag: &str) -> Vec<&'a str> {
    args.windows(2)
        .filter(|pair| pair[0] == flag)
        .map(|pair| pair[1].as_str())
        .collect()
}

/// The runner's agent step reaches Copilot as the plugin's agent, with the expanded prompt, a
/// spending limit, and read access to its inputs. The JSON object that ends the agent's reply
/// becomes the step's output, and Copilot's usage comes back as the step's spending.
pub(crate) fn runs_the_step_agent_with_its_prompt() {
    let scratch = Scratch::new("agent");
    scratch.prompt("Plan the work for `{input:scope}`.\n\n## Output\n\nReturn one JSON object.\n");
    scratch.answer(&json!({ "output": PLAN, "nano": 25_000_000_000_u64 }));
    let extra = [
        "--credits-per-unit",
        "10",
        "--model",
        "stand-in",
        "--allow-all",
    ];
    let out = scratch.run("agent", &extra);
    assert!(out.status.success(), "{}", text(&out.stderr));

    let calls = scratch.calls();
    assert_eq!(calls.len(), 1, "{calls:?}");
    let args = &calls[0];
    assert_eq!(value(args, "--agent"), format!("{PLUGIN}:sage"));
    let plugin = Path::new(value(args, "--plugin-dir"));
    assert!(plugin.is_absolute(), "{}", plugin.display());
    assert!(same(plugin, &scratch.work.join("plugin")));

    let (body, last) = value(args, "-p").rsplit_once("\n\n").unwrap();
    let scope = body.split('`').nth(1).unwrap();
    assert_eq!(fs::read_to_string(scope).unwrap(), "widgets\n");
    let expected = format!("Plan the work for `{scope}`.\n\n## Output\n\nReturn one JSON object.");
    assert_eq!(body, expected);

    let usage = Path::new(value(args, "--usage-output-file"));
    assert_eq!(usage.file_name().unwrap(), "usage.json");
    let dir = usage.parent().unwrap();
    assert_eq!(dir.file_name().unwrap(), "1");
    assert_eq!(last, reply(dir));
    let logs = Path::new(value(args, "--log-dir"));
    assert_eq!(logs.file_name().unwrap(), "copilot-logs");
    assert!(same(logs.parent().unwrap(), dir));
    assert_eq!(value(args, "--max-ai-credits"), "40");
    // The agent reads its input's directory and writes its result in a directory of its own, and
    // doesn't need to reach the rest of the run's record.
    let added = values(args, "--add-dir");
    let parent = Path::new(scope).parent().unwrap();
    assert!(
        added.iter().any(|path| same(Path::new(path), parent)),
        "{} isn't in {added:?}",
        parent.display()
    );
    assert!(
        added
            .iter()
            .any(|path| same(Path::new(path), &dir.join("result"))),
        "{added:?}"
    );
    assert!(
        !added.iter().any(|path| same(Path::new(path), dir)),
        "{added:?}"
    );
    // Copilot 1.0.125 documents `--disable-client-telemetry` in `copilot --help`.
    for flag in ["--no-ask-user", "-s", "--disable-client-telemetry"] {
        assert!(
            args.iter().any(|arg| arg == flag),
            "{flag} isn't in {args:?}"
        );
    }
    assert_eq!(
        args[args.len() - 3..],
        ["--model", "stand-in", "--allow-all"]
    );

    // The step's check passes only if the output is exactly the object the agent returned.
    let status = scratch.status("agent");
    assert_eq!(status["status"], "complete");
    // 25 AI credits at 10 credits per unit is 2.5 units, rounded up.
    let budget = json!({ "authorized": 20, "spent": 3, "reserved": 0 });
    assert_eq!(status["budget"], budget);
}

/// Without `--credits-per-unit`, one unit of the runner's budget is 10 AI credits: a 4-unit
/// reservation lets Copilot spend 40, and 25 AI credits of usage is charged as 3 units.
pub(crate) fn a_unit_is_ten_ai_credits_by_default() {
    let scratch = Scratch::new("per-unit");
    scratch.prompt("Plan the work for `{input:scope}`.\n");
    scratch.answer(&json!({ "output": PLAN, "nano": 25_000_000_000_u64 }));
    let out = scratch.run("per-unit", &["--model", "stand-in"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let calls = scratch.calls();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(value(&calls[0], "--max-ai-credits"), "40");
    let budget = json!({ "authorized": 20, "spent": 3, "reserved": 0 });
    assert_eq!(scratch.status("per-unit")["budget"], budget);
}

/// Windows limits a command line to 32,767 characters, and a step's prompt with its repair
/// tasks can be longer. A long prompt goes to a file in the attempt's directory, in a directory
/// the agent may read, and Copilot gets a short prompt that points to it. The dispatch report
/// names the file, so the attempt's record says where the prompt went.
pub(crate) fn long_prompt_goes_to_a_file() {
    let scratch = Scratch::new("long");
    let filler = "Keep every scenario's evidence. ".repeat(1_250);
    scratch.prompt(&format!(
        "Plan the work for `{{input:scope}}`.\n\n{filler}\n"
    ));
    scratch.answer(&json!({ "output": PLAN, "nano": 30_000_000_000_u64 }));
    let out = scratch.run("long", &["--credits-per-unit", "10"]);
    assert!(out.status.success(), "{}", text(&out.stderr));

    let calls = scratch.calls();
    assert_eq!(calls.len(), 1);
    let args = &calls[0];
    let given = value(args, "-p");
    assert!(
        given.len() < 1_000,
        "Copilot got {} characters",
        given.len()
    );
    let file = Path::new(given.split('`').nth(1).unwrap());
    let attempt = file.parent().unwrap().parent().unwrap();
    assert!(given.ends_with(&reply(attempt)), "{given}");
    let full = fs::read_to_string(file).unwrap();
    assert!(full.starts_with("Plan the work for `"), "{}", &full[..80]);
    assert!(full.contains(filler.trim_end()));
    assert!(full.ends_with(&format!("\n\n{}", reply(attempt))));
    // The agent reads the file through a directory it was given.
    assert_eq!(scratch.read(), full);

    let dir = Path::new(value(args, "--usage-output-file"))
        .parent()
        .unwrap();
    assert!(same(file.parent().unwrap().parent().unwrap(), dir));
    let added = values(args, "--add-dir");
    assert!(
        added
            .iter()
            .any(|path| same(Path::new(path), &dir.join("result"))),
        "{added:?}"
    );
    assert!(
        !added.iter().any(|path| same(Path::new(path), dir)),
        "{added:?}"
    );
    let report = fs::read_to_string(dir.join("stdout.log")).unwrap();
    let report: Value = serde_json::from_str(report.lines().last().unwrap()).unwrap();
    assert!(same(Path::new(report["prompt"].as_str().unwrap()), file));
    let status = scratch.status("long");
    assert_eq!(status["status"], "complete");
    // The attempt's result cites the file, relative to the state directory like its others.
    let cited = &status["results"][0]["prompt_file"];
    assert_eq!(
        cited, "runs/long/dispatch/plan/1/prompt/prompt.md",
        "{status}"
    );
    assert!(same(&scratch.state.join(cited.as_str().unwrap()), file));
}
/// Without a usage file, the dispatch program reports no spending, so the runner charges the
/// step's whole reservation rather than an invented amount.
pub(crate) fn missing_usage_charges_the_reservation() {
    let scratch = Scratch::new("usage");
    scratch.prompt("Plan the work for `{input:scope}`.\n");
    scratch.answer(&json!({ "output": PLAN }));
    let out = scratch.run("usage", &["--credits-per-unit", "10"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(scratch.calls().len(), 1);
    let budget = json!({ "authorized": 20, "spent": 4, "reserved": 0 });
    assert_eq!(scratch.status("usage")["budget"], budget);
}

/// A failed Copilot call still spent credits. The dispatch program reports that it started
/// Copilot, before Copilot can spend anything, and then the credits, as its only standard
/// output. It keeps the agent's reply beside the work order and exits with Copilot's exit code.
pub(crate) fn failed_copilot_still_reports_its_spending() {
    let scratch = Scratch::new("failed");
    let prompt = scratch.root.join("prompt.md");
    fs::write(&prompt, "Plan.\n").unwrap();
    scratch.answer(&json!({ "nano": 15_000_000_000_u64, "exit": 3 }));
    let out = scratch.dispatch(&scratch.order(Some(&prompt)), &options());
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), started_then_spent(2));
    assert_eq!(scratch.reply(), "done.");
    assert_eq!(scratch.calls().len(), 1);
}

/// A reply without a JSON object gives the step no output. The dispatch program
/// says so, still reports the call's spending, and exits with a failure.
pub(crate) fn reply_without_json_fails() {
    let scratch = Scratch::new("reply");
    let prompt = scratch.root.join("prompt.md");
    fs::write(&prompt, "Plan.\n").unwrap();
    scratch.answer(&json!({ "nano": 1_000_000_000_u64 }));
    let order = scratch.order(Some(&prompt));
    let out = scratch.dispatch(&order, &options());
    assert_eq!(out.status.code(), Some(1));
    let stderr = text(&out.stderr);
    assert!(stderr.contains("reply has no JSON object"), "{stderr}");
    assert_eq!(text(&out.stdout), started_then_spent(1));
    assert!(!Path::new(order["output"].as_str().unwrap()).exists());
}

/// The runner trusts the dispatch program's standard output, so the agent's reply stays out of
/// it. A reply that claims the call spent nothing, or never started, changes nothing: without a
/// usage report, the dispatch program reports the whole reservation.
pub(crate) fn agent_reply_stays_out_of_the_report() {
    let scratch = Scratch::new("claim");
    let prompt = scratch.root.join("prompt.md");
    fs::write(&prompt, "Plan.\n").unwrap();
    let claim = "{\"started\": false, \"spent\": 0}";
    scratch.answer(&json!({ "output": claim }));
    let order = scratch.order(Some(&prompt));
    let out = scratch.dispatch(&order, &options());
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), started_then_spent(30));
    let reply = scratch.reply();
    assert!(
        reply.ends_with(&format!("```json\n{claim}\n```\n")),
        "{reply}"
    );
    let output = fs::read_to_string(order["output"].as_str().unwrap()).unwrap();
    assert_eq!(output, format!("{claim}\n"));
}

/// A refused order's report says the work never started, and why, with no spending.
pub(crate) fn refusal(out: &Output) -> String {
    assert_eq!(out.status.code(), Some(2), "{}", text(&out.stderr));
    let report: Value = serde_json::from_str(&text(&out.stdout)).unwrap();
    assert_eq!(report["started"], false, "{report}");
    assert!(report.get("spent").is_none(), "{report}");
    report["reason"].as_str().unwrap().to_owned()
}

/// A step without a prompt template has no instructions to give an agent, so the dispatch
/// program refuses it without calling Copilot, and reports that nothing was spent.
pub(crate) fn step_without_a_prompt_is_refused() {
    let scratch = Scratch::new("prompt");
    scratch.answer(&json!({ "output": PLAN }));
    let out = scratch.dispatch(&scratch.order(None), &options());
    let stderr = text(&out.stderr);
    assert!(stderr.contains("step `plan` has no prompt"), "{stderr}");
    let reason = refusal(&out);
    assert!(reason.contains("step `plan` has no prompt"), "{reason}");
    assert_eq!(scratch.calls(), Vec::<Vec<String>>::new());
}

/// When Copilot can't be started, the work never started, and the reason names the program.
pub(crate) fn missing_copilot_spends_nothing() {
    let scratch = Scratch::new("missing");
    let prompt = scratch.root.join("prompt.md");
    fs::write(&prompt, "Plan.\n").unwrap();
    let absent = scratch.root.join("absent-copilot");
    let options = [
        "--copilot",
        absent.to_str().unwrap(),
        "--plugin-dir",
        "plugin",
    ]
    .map(str::to_owned);
    let out = scratch.dispatch(&scratch.order(Some(&prompt)), &options);
    let stderr = text(&out.stderr);
    assert!(stderr.contains("cannot start"), "{stderr}");
    let reason = refusal(&out);
    assert!(reason.contains("cannot start"), "{reason}");
    assert!(reason.contains("absent-copilot"), "{reason}");
}

/// Copilot refuses a spending limit under 30 AI credits without doing any work. The dispatch
/// program refuses the order first, so the runner charges nothing for a call that never ran.
pub(crate) fn limit_under_copilot_minimum_is_refused() {
    let scratch = Scratch::new("minimum");
    let prompt = scratch.root.join("prompt.md");
    fs::write(&prompt, "Plan.\n").unwrap();
    scratch.answer(&json!({ "output": PLAN }));
    let mut order = scratch.order(Some(&prompt));
    order["reserved"] = json!(5);
    let mut options = options();
    options.extend(["--credits-per-unit", "5"].map(str::to_owned));
    let out = scratch.dispatch(&order, &options);
    let stderr = text(&out.stderr);
    assert!(stderr.contains("25 AI credits"), "{stderr}");
    let reason = refusal(&out);
    assert!(reason.contains("at least 30"), "{reason}");
    assert!(reason.contains("--credits-per-unit 6"), "{reason}");
    assert_eq!(scratch.calls(), Vec::<Vec<String>>::new());
}

/// Copilot 1.0.129 refuses `--trust-folder` beside the `--session-id` the dispatch program
/// adds, without doing any work. The dispatch program refuses the order first and points to
/// `trustedFolders`, so the runner charges nothing for a call that never ran.
pub(crate) fn trust_folder_is_refused() {
    for trust in ["--trust-folder", "--trust-folder=."] {
        let scratch = Scratch::new("trust-folder");
        let prompt = scratch.root.join("prompt.md");
        fs::write(&prompt, "Plan.\n").unwrap();
        scratch.answer(&json!({ "output": PLAN }));
        let mut options = options();
        options.push(trust.to_owned());
        let out = scratch.dispatch(&scratch.order(Some(&prompt)), &options);
        let reason = refusal(&out);
        assert!(reason.contains("--trust-folder"), "{trust}: {reason}");
        assert!(reason.contains("trustedFolders"), "{trust}: {reason}");
        assert_eq!(scratch.calls(), Vec::<Vec<String>>::new(), "{trust}");
    }
}

/// A dispatch program that can't start Copilot uses none of the step's attempts. The runner
/// releases the reservation and stops with the reason, and the run continues from the same
/// step once Copilot can start, although the step allows one attempt.
pub(crate) fn missing_copilot_uses_no_attempt() {
    let scratch = Scratch::new("unstarted");
    scratch.prompt("Plan the work for `{input:scope}`.\n");
    scratch.answer(&json!({ "output": PLAN, "nano": 30_000_000_000_u64 }));
    let absent = scratch.root.join("absent-copilot");
    let absent = [
        "--credits-per-unit",
        "10",
        "--copilot",
        absent.to_str().unwrap(),
    ];
    let out = scratch.run("unstarted", &absent);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stdout));
    let stderr = text(&out.stderr);
    assert!(stderr.contains("didn't start the work"), "{stderr}");
    assert!(stderr.contains("absent-copilot"), "{stderr}");
    let status = scratch.status("unstarted");
    assert_eq!(status["status"], "running");
    assert!(status["pending"].is_null(), "{status}");
    assert_eq!(status["results"], json!([]));
    let budget = json!({ "authorized": 20, "spent": 0, "reserved": 0 });
    assert_eq!(status["budget"], budget);

    let out = scratch.resume("unstarted", &["--credits-per-unit", "10"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let status = scratch.status("unstarted");
    assert_eq!(status["status"], "complete");
    assert_eq!(status["results"][0]["attempt"], 1);
    assert_eq!(scratch.calls().len(), 1);
}
