//! Runs a work order's agent through the Copilot command-line program.
//!
//! `runner run` starts this program with a work order as its last argument. The program gives
//! the order's prompt to the plugin agent the step names, limits the call to the step's
//! spending reservation, writes the JSON object the agent wrote to `result/result.json` beside the
//! order, or else the one that ends its reply, to the order's output file, keeps the whole
//! reply in `reply.md` beside the order, and reports on standard
//! output, which carries nothing else: `{"started": true}` once Copilot is running, before it
//! can spend, then `{"spending": UNITS}` each time Copilot's record of the session shows more
//! spent while it works, and then the AI credits the call used as the step's spending. The
//! call starts a new session with an ID of its own, unless its Copilot arguments pick one, so
//! it knows where that record is. When Copilot's logs
//! say it dropped events from the stream it prints the reply from, the printed reply can be
//! missing parts, so Copilot's own record of the session decides: a record that shows the
//! printed reply whole leaves it, a record that holds the session's last assistant message
//! whole gives that message as the reply in its place, and otherwise the call gives no output
//! and fails as `reply-incomplete`. A run is unattended, so no one answers a reply that ends
//! with a question, with or without a result before it. When the order lists route backs in
//! `route_back`, the question routes back: the output is a question result that asks the step
//! owning the answer, and the step runs again once that step answers. Otherwise the reply gives
//! no output, and the call fails as `reply-asks-question` with the question. A prompt too long
//! for a command line goes to `prompt/prompt.md` beside the order, which the agent may read, and
//! Copilot gets a short prompt that points to it; the report then names the file as `prompt`.
//! An order it refuses before Copilot starts reports
//! `{"started": false, "reason": ...}` instead, so the runner counts no attempt. Every option
//! it doesn't know goes to Copilot unchanged, except `--trust-folder`, which it refuses because
//! Copilot doesn't run it beside `--session-id`. `--model-for <agent>=<model>` gives one agent its
//! own model in place of any `--model` among those arguments, and `--repair-model <model>`
//! does the same for every repair attempt: an order that repeats its step or carries repair
//! tasks from a failed check.
//!
//! ```text
//! copilot-dispatch [--copilot <program>] [--plugin-dir <directory>]
//!                  [--credits-per-unit <credits>] [--model-for <agent>=<model>]...
//!                  [--repair-model <model>] [<Copilot argument>...] <work order>
//! ```
#[path = "copilot/model.rs"]
mod model;
#[path = "copilot/reply.rs"]
mod reply;
#[path = "copilot/stream.rs"]
mod stream;
#[path = "copilot/tally.rs"]
mod tally;

use azure_double_ambient::Randomness;
use model::{model, without_model};
use reply::{RouteBack, from_file, keep};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    ffi::OsString,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitCode, ExitStatus, Stdio},
    thread,
    time::Duration,
};
use tally::Tally;

const USAGE: &str = "usage: copilot-dispatch [--copilot <program>] [--plugin-dir <directory>] \
                     [--credits-per-unit <credits>] [--model-for <agent>=<model>]... \
                     [--repair-model <model>] [<Copilot argument>...] <work order>";

/// Where the agent writes its result, in a directory of its own beside the work order, so the
/// agent may write there without reaching the rest of the attempt's record.
const RESULT: [&str; 2] = ["result", "result.json"];

/// The sentences after the prompt that say how the agent returns its result. A large result can
/// be lost from the end of a reply, so the agent writes it to `file`; the reply's own ending
/// stays as a fallback for an agent with no tool that writes a file.
fn reply(file: &Path) -> String {
    format!(
        "When you finish, write the JSON object to the file `{}`, and end your reply with a \
         sentence that says you did. If you have no tool that writes a file, end your reply with \
         the JSON object instead, with nothing after it.",
        file.display()
    )
}

/// The longest prompt, in characters, given to Copilot as an argument. Windows limits a whole
/// command line to 32,767 UTF-16 units, quoting can double an argument's length, and the other
/// arguments need room, so a longer prompt goes to a file.
const INLINE: usize = 12_000;

/// Copilot reports AI credits in billionths.
const NANO: u64 = 1_000_000_000;

/// How often the call reads Copilot's record of the session while Copilot works.
const TICK: Duration = Duration::from_millis(500);

/// The Copilot options that pick the session to run, so the call doesn't start one of its own.
const PICKS: [&str; 4] = ["--session-id", "--resume", "-r", "--continue"];

/// The Copilot option this program refuses. Copilot 1.0.129 doesn't run with both
/// `--trust-folder` and `--session-id`, and the call adds `--session-id` to read its spending.
const TRUST: &str = "--trust-folder";

/// The exit code for a work order this program refuses before calling Copilot.
const REFUSED: u8 = 2;

/// The smallest `--max-ai-credits` Copilot accepts. Version 1.0.125 refuses a lower limit with
/// "Use at least 30 AI credits." and does no work.
const MINIMUM: u64 = 30;

struct Options {
    copilot: String,
    plugin: PathBuf,
    /// The AI credits one unit of the runner's budget stands for.
    per_unit: u64,
    /// Each agent's own model, by the agent's name in lower case.
    models: BTreeMap<String, String>,
    /// The model for every repair attempt, in place of the agent's usual model.
    repair: Option<String>,
    /// The arguments passed to Copilot unchanged.
    extra: Vec<String>,
    order: PathBuf,
}

/// A Copilot call, ready to start.
struct Call {
    args: Vec<OsString>,
    usage: PathBuf,
    /// Where Copilot writes its process logs.
    logs: PathBuf,
    /// Where the agent's whole reply is kept.
    reply: PathBuf,
    /// Where the agent writes its result, when it can write a file.
    result: PathBuf,
    /// Where the agent's result goes.
    output: PathBuf,
    /// The step's spending reservation, in the runner's units.
    reserved: u64,
    /// The file that holds the prompt, when it's too long to give as an argument.
    prompt: Option<PathBuf>,
    /// The step's route backs, where a question its agent asks goes.
    routes: Vec<RouteBack>,
    /// Copilot's record of the call's session, when the call picked the session.
    record: Option<PathBuf>,
}

#[expect(
    clippy::disallowed_methods,
    reason = "tooling reads its configuration from its own command line and environment"
)]
fn main() -> ExitCode {
    let options = match options(env::args().skip(1).collect()) {
        Ok(options) => options,
        Err(error) => return refuse(&error),
    };
    let call = match call(&options) {
        Ok(call) => call,
        Err(error) => return refuse(&error),
    };
    // A usage file left from an earlier call would report someone else's spending, and a log
    // line left from one would describe someone else's stream.
    let _ = fs::remove_file(&call.usage);
    // A result file left from an earlier call would pass for this call's result.
    match fs::remove_file(&call.result) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            return refuse(&format!(
                "cannot remove the earlier result `{}`: {error}",
                call.result.display()
            ));
        }
        _ => {}
    }
    let logs = stream::Logs::before(&call.logs);
    let started = Command::new(&options.copilot)
        .args(&call.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn();
    let started = match started {
        Ok(started) => started,
        Err(error) => return refuse(&format!("cannot start `{}`: {error}", options.copilot)),
    };
    // Copilot can spend from here on, so the runner counts this attempt whatever follows.
    report(&json!({ "started": true }));
    let (status, stdout) = match watch(started, call.record.map(Tally::new), options.per_unit) {
        Ok(called) => called,
        Err(error) => {
            warn(&format!(
                "lost `{}` while it ran: {error}, so the call reports the step's whole \
                 reservation",
                options.copilot
            ));
            report(&json!({ "spent": call.reserved }));
            return ExitCode::FAILURE;
        }
    };
    let mut reply = String::from_utf8_lossy(&stdout).into_owned();
    // A reply printed after Copilot dropped events from its stream can parse without being
    // whole, so it gives the step nothing unless Copilot's record of the session shows it whole
    // or holds the whole reply in its place.
    let mut failure = None;
    // A result in the file the agent wrote doesn't depend on the rest of the reply, so a reply
    // that lost events or ends in a cut-off result doesn't fail the attempt. A question that ends
    // the reply still decides, as `keep` says, so a question that only Copilot's record of the
    // session holds counts when the record is available. Without the record, the file stands.
    let mut written = None;
    if status.success() {
        match from_file(&call.result) {
            Ok(found) => written = found,
            Err(error) => failure = Some(error),
        }
    }
    if status.success() && failure.is_none() {
        match logs.reply(&reply, home().as_deref()) {
            Ok(None) => {}
            Ok(Some(recorded)) => {
                warn(&recorded.note);
                reply = recorded.reply;
            }
            Err(incomplete) if written.is_some() => {
                warn(&format!(
                    "{incomplete}; the result file stands, but a question that ends the agent's \
                     reply may be missing"
                ));
            }
            Err(incomplete) => failure = Some(incomplete),
        }
    }
    // Standard output carries only the report the runner trusts, so the reply goes to a file.
    if let Err(error) = fs::write(&call.reply, reply.as_bytes()) {
        warn(&format!(
            "cannot keep the agent's reply in `{}`: {error}",
            call.reply.display()
        ));
    }
    if status.success() && failure.is_none() {
        failure = keep(&reply, written.as_deref(), &call.output, &call.routes).err();
    }
    let spent = spent(&call.usage, options.per_unit).unwrap_or_else(|| {
        warn(&format!(
            "Copilot reported no AI credits in `{}`, so the call reports the step's whole \
             reservation",
            call.usage.display()
        ));
        call.reserved
    });
    match &call.prompt {
        Some(prompt) => report(&json!({ "spent": spent, "prompt": prompt })),
        None => report(&json!({ "spent": spent })),
    }
    if let Some(failure) = failure {
        warn(&format!(
            "{failure}; the whole reply is in `{}`",
            call.reply.display()
        ));
        return ExitCode::FAILURE;
    }
    status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .map_or(ExitCode::FAILURE, ExitCode::from)
}

/// Reads this program's options. The last argument is the work order, and the first argument
/// that isn't one of this program's options starts the arguments passed to Copilot.
fn options(mut args: Vec<String>) -> Result<Options, String> {
    let order = args
        .pop()
        .filter(|order| !order.starts_with('-'))
        .ok_or_else(|| USAGE.to_owned())?;
    let mut options = Options {
        copilot: "copilot".to_owned(),
        plugin: PathBuf::from("factory"),
        per_unit: 10,
        models: BTreeMap::new(),
        repair: None,
        extra: Vec::new(),
        order: PathBuf::from(order),
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--copilot" => options.copilot = value(&mut args, &arg)?,
            "--plugin-dir" => options.plugin = PathBuf::from(value(&mut args, &arg)?),
            "--credits-per-unit" => {
                options.per_unit = value(&mut args, &arg)?
                    .parse()
                    .ok()
                    .filter(|credits| *credits > 0)
                    .ok_or("--credits-per-unit needs a whole number above 0")?;
            }
            "--model-for" => {
                let pair = value(&mut args, &arg)?;
                let (agent, model) = pair
                    .split_once('=')
                    .filter(|(agent, model)| !agent.is_empty() && !model.is_empty())
                    .ok_or_else(|| format!("--model-for needs <agent>=<model>, not `{pair}`"))?;
                options
                    .models
                    .insert(agent.to_lowercase(), model.to_owned());
            }
            "--repair-model" => options.repair = Some(value(&mut args, &arg)?),
            _ => {
                options.extra.push(arg);
                options.extra.extend(args);
                break;
            }
        }
    }
    if let Some(trust) = options
        .extra
        .iter()
        .find(|arg| *arg == TRUST || arg.starts_with(&format!("{TRUST}=")))
    {
        return Err(format!(
            "copilot-dispatch doesn't pass `{trust}` to Copilot, which doesn't run it beside \
             `--session-id`; list the folder in `trustedFolders` in `config.json` in the Copilot \
             home directory instead"
        ));
    }
    Ok(options)
}

fn value(args: &mut impl Iterator<Item = String>, option: &str) -> Result<String, String> {
    args.next()
        .ok_or_else(|| format!("{option} needs a value\n{USAGE}"))
}

/// The Copilot call for the work order: its agent, prompt, spending limit, files, and logs.
#[expect(
    clippy::disallowed_methods,
    reason = "tooling reads its configuration from its own command line and environment"
)]
fn call(options: &Options) -> Result<Call, String> {
    let read = |path: &Path| {
        fs::read(path).map_err(|error| format!("cannot read `{}`: {error}", path.display()))
    };
    let order: Value = serde_json::from_slice(&read(&options.order)?)
        .map_err(|error| format!("the work order isn't JSON: {error}"))?;
    let field = |name: &str| {
        order[name]
            .as_str()
            .ok_or_else(|| format!("the work order has no `{name}`"))
    };
    let step = field("step")?;
    let agent = field("agent")?;
    let Some(prompt) = order["prompt"].as_str() else {
        return Err(format!(
            "step `{step}` has no prompt to give its agent; the runner looks for its template \
             in `factory/prompts/<workflow>/<step>.md` under the working directory, named for \
             the workflow that defines the step"
        ));
    };
    let prompt = String::from_utf8(read(Path::new(prompt))?)
        .map_err(|error| format!("the prompt isn't UTF-8: {error}"))?;
    let output = PathBuf::from(field("output")?);
    let reserved = order["reserved"]
        .as_u64()
        .ok_or("the work order has no spending reservation")?;
    let credits = reserved
        .checked_mul(options.per_unit)
        .ok_or("the step's spending limit is too large")?;
    if credits < MINIMUM {
        let fix = if reserved == 0 {
            String::new()
        } else {
            format!("set --credits-per-unit {} or ", MINIMUM.div_ceil(reserved))
        };
        return Err(format!(
            "step `{step}` may spend {credits} AI credits, and Copilot needs a limit of at least \
             {MINIMUM}; {fix}raise the step's spending limit"
        ));
    }
    let current = env::current_dir()
        .map_err(|error| format!("cannot read the working directory: {error}"))?;
    let plugin = current.join(&options.plugin);
    let manifest: Value = serde_json::from_slice(&read(&plugin.join("plugin.json"))?)
        .map_err(|error| format!("the plugin manifest isn't JSON: {error}"))?;
    let name = manifest["name"]
        .as_str()
        .ok_or("the plugin manifest has no `name`")?;
    let dir = current.join(options.order.parent().unwrap_or(Path::new(".")));
    let usage = dir.join("usage.json");
    let logs = dir.join("copilot-logs");
    let result = result_file(&dir)?;
    let (prompt, file) = given(prompt.trim_end(), &dir, &result)?;

    let mut args: Vec<OsString> = vec![
        "-p".into(),
        prompt.into(),
        "--agent".into(),
        format!("{name}:{}", agent.to_lowercase()).into(),
        "--plugin-dir".into(),
        plugin.into(),
        "--no-ask-user".into(),
        "-s".into(),
        "--disable-client-telemetry".into(),
        "--max-ai-credits".into(),
        credits.to_string().into(),
        "--usage-output-file".into(),
        usage.clone().into(),
        "--log-dir".into(),
        logs.clone().into(),
    ];
    for added in readable(&order, file.as_deref(), &result) {
        args.extend(["--add-dir".into(), added.into()]);
    }
    let record = session(&options.extra, home().as_deref(), &mut args);
    match model(options, &order, step, agent) {
        Some(model) => {
            args.push("--model".into());
            args.push(model.into());
            args.extend(without_model(&options.extra).map(OsString::from));
        }
        None => args.extend(options.extra.iter().map(OsString::from)),
    }
    Ok(Call {
        args,
        usage,
        logs,
        result,
        reply: dir.join("reply.md"),
        output,
        reserved,
        prompt: file,
        routes: routes(&order),
        record,
    })
}

/// Where Copilot keeps its records of sessions: the `COPILOT_HOME` Copilot inherits, or
/// `.copilot` in the user's home.
#[expect(
    clippy::disallowed_methods,
    reason = "tooling reads its configuration from its own command line and environment"
)]
fn home() -> Option<PathBuf> {
    env::var_os("COPILOT_HOME").map(PathBuf::from).or_else(|| {
        env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(|home| PathBuf::from(home).join(".copilot"))
    })
}

/// The prompt to give Copilot as an argument: `prompt` itself, or, when it's longer than
/// `INLINE`, a short prompt that points to `prompt/prompt.md` in `dir`, which holds it, with that
/// file.
fn given(prompt: &str, dir: &Path, result: &Path) -> Result<(String, Option<PathBuf>), String> {
    let prompt = format!("{prompt}\n\n{}", reply(result));
    if prompt.chars().count() <= INLINE {
        return Ok((prompt, None));
    }
    let file = dir.join("prompt").join("prompt.md");
    file.parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::write(&file, prompt))
        .map_err(|error| format!("cannot write the prompt to `{}`: {error}", file.display()))?;
    let pointer = format!(
        "Your instructions are too long for a command line, so they are in the file `{}`. \
         Read that whole file first, and follow it as your prompt.\n\n{}",
        file.display(),
        reply(result)
    );
    Ok((pointer, Some(file)))
}

/// The work order's route backs, each a step that answers and the output pointer that asks it.
fn routes(order: &Value) -> Vec<RouteBack> {
    let routes = order["route_back"].as_array().into_iter().flatten();
    routes
        .filter_map(|route| {
            Some(RouteBack {
                to: route["to"].as_str()?.to_owned(),
                when: route["when"].as_str()?.to_owned(),
            })
        })
        .collect()
}

/// The file the agent writes its result to for the attempt in `dir`, in a directory made for it.
fn result_file(dir: &Path) -> Result<PathBuf, String> {
    let made = dir.join(RESULT[0]);
    fs::create_dir_all(&made).map_err(|error| {
        format!(
            "cannot make `{}` for the agent's result: {error}",
            made.display()
        )
    })?;
    Ok(made.join(RESULT[1]))
}

/// The directories the agent reaches beyond the working directory: those it reads, the one that
/// holds the prompt file, when there is one, and the one it writes its result in.
fn readable(order: &Value, prompt: Option<&Path>, result: &Path) -> BTreeSet<PathBuf> {
    let mut dirs = reachable(order);
    dirs.extend(prompt.and_then(Path::parent).map(Path::to_path_buf));
    dirs.extend(result.parent().map(Path::to_path_buf));
    dirs
}

/// The directories the agent reads beyond the working directory: each input directory, or the
/// directory holding each input file.
fn reachable(order: &Value) -> BTreeSet<PathBuf> {
    let inputs = order["inputs"].as_object().into_iter().flatten();
    let inputs = inputs.filter_map(|(_, path)| path.as_str()).map(Path::new);
    let mut dirs: BTreeSet<PathBuf> = inputs
        .filter_map(|path| {
            if path.is_dir() {
                Some(path)
            } else {
                path.parent()
            }
        })
        .map(Path::to_path_buf)
        .collect();
    dirs.retain(|dir| !dir.as_os_str().is_empty());
    dirs
}

/// The call's AI credits in the runner's units, rounded up, from Copilot's usage file.
fn spent(usage: &Path, per_unit: u64) -> Option<u64> {
    let usage: Value = serde_json::from_slice(&fs::read(usage).ok()?).ok()?;
    units(usage.get("totalNanoAiu")?.as_u64()?, per_unit)
}

/// AI credits in billionths, in the runner's units, rounded up.
fn units(nano: u64, per_unit: u64) -> Option<u64> {
    Some(nano.div_ceil(NANO.checked_mul(per_unit)?))
}

/// Starts the call as a new session of its own: adds `--session-id` with a new ID to `args`, and
/// returns the path of Copilot's record of that session under `home`. Adds nothing when the
/// arguments passed to Copilot already pick a session or no home locates the records. An ID
/// already in use would resume that session, so the ID has no record yet.
fn session(extra: &[String], home: Option<&Path>, args: &mut Vec<OsString>) -> Option<PathBuf> {
    let picks = |arg: &String| {
        PICKS
            .iter()
            .any(|flag| arg == flag || arg.starts_with(&format!("{flag}=")))
    };
    if extra.iter().any(picks) {
        return None;
    }
    let sessions = home?.join("session-state");
    let mut randomness = Randomness::new();
    let id = (0..8)
        .map(|_| randomness.next_guid().to_string())
        .find(|id| !sessions.join(id).exists())?;
    let record = sessions.join(&id).join("events.jsonl");
    args.extend(["--session-id".into(), id.into()]);
    Some(record)
}

/// Waits for Copilot to exit and returns its exit status and reply. While it works, reports
/// `{"spending": UNITS}` each time Copilot's record of the session shows more units spent, so
/// a call stopped before Copilot writes its usage report still says what it spent.
fn watch(
    mut copilot: Child,
    mut tally: Option<Tally>,
    per_unit: u64,
) -> io::Result<(ExitStatus, Vec<u8>)> {
    let stdout = copilot.stdout.take();
    // Copilot can print more than a pipe holds before it exits, so a thread reads the reply.
    let reader = thread::spawn(move || {
        let mut reply = Vec::new();
        if let Some(mut stdout) = stdout {
            stdout.read_to_end(&mut reply)?;
        }
        Ok::<_, io::Error>(reply)
    });
    let mut reported = 0;
    let status = loop {
        if let Some(status) = copilot.try_wait()? {
            break status;
        }
        match tally.as_mut().map(Tally::nano) {
            Some(Some(nano)) => {
                if let Some(spending) = units(nano, per_unit)
                    && spending > reported
                {
                    reported = spending;
                    report(&json!({ "spending": spending }));
                }
            }
            // The record was rewritten, so what it said is withdrawn and the call is charged
            // as if it had reported no spending.
            Some(None) => {
                if reported > 0 {
                    report(&json!({ "spending": null }));
                }
                tally = None;
            }
            None => {}
        }
        thread::sleep(TICK);
    };
    let reply = reader
        .join()
        .map_err(|_panic| io::Error::other("the thread that read the reply failed"))??;
    Ok((status, reply))
}

/// Writes one line of the report the runner reads on standard output.
fn report(report: &Value) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{report}");
    let _ = stdout.flush();
}

/// Refuses the work order before Copilot starts. The report says the work never started, and
/// why, so the runner releases the reservation and counts no attempt.
fn refuse(error: &str) -> ExitCode {
    warn(error);
    report(&json!({ "started": false, "reason": error }));
    ExitCode::from(REFUSED)
}

fn warn(message: &str) {
    let _ = writeln!(io::stderr().lock(), "copilot-dispatch: {message}");
}

/// A failing check's output on one line, cut to its first 400 characters.
fn brief(actual: &str) -> String {
    let line = actual.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(400) {
        Some((at, _)) => format!("{}...", &line[..at]),
        None => line,
    }
}
