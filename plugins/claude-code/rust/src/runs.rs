//! The `claude -p` programs this plugin runs for the chat, and the provider calls that start, feed and watch them.
//!
//! Every line a program prints goes to the chat as an `x.claude.line` frame, and is kept here until the chat says it has
//! it (`ext note`), so a chat that comes back after a restart of Wings or of its own plugin can ask for the rest
//! (`ext attach`). Beside each line go the neutral frames it makes (`neutral.rs`), and beside each write the frames of
//! what it says.
//!
//! Counting lines. Each line has an absolute index for its program: 0 for the first it printed, going on across
//! restarts of this main. `Run::base` is the absolute index of `lines[0]`. The chat counts what it has heard since its
//! last start or attach, so the absolute count it has acknowledged is `attach_base + heard`. Wings lets go of the lines a
//! main has heard when that main passes `heard` to `processNote`, and replays the rest to the next main; that count is
//! of lines this main heard, so it is the acknowledged count minus the absolute index of the first line this main heard
//! (`main_start`, plus the lines Wings dropped for room before this main took the program over, `lost`, which nobody
//! here heard). The note keeps the absolute count (`acked`) for the next main: the lines it is replayed start there.

use serde_json::{Value, json};
use crate::neutral::Neutral;
use std::{cell::{Cell, RefCell}, collections::{HashMap, VecDeque}};
use wings_plugin::{
    host::{self, Account, Process, ProcessInput, on_provider_call, send_frame},
    task,
};

/// What every program is started with, in this order.
const BASE_ARGS: [&str; 9] = [
    "-p",
    "--input-format=stream-json",
    "--output-format=stream-json",
    "--verbose",
    "--include-partial-messages",
    "--include-hook-events",
    "--permission-prompt-tool=stdio",
    "--replay-user-messages",
    "--prompt-suggestions=true",
];
const PROGRAMS: [&str; 2] = ["claude", "claude-rtk"];
/// The lines kept for a chat that hasn't acknowledged them. Past this the oldest go, as a chat that is this far behind
/// reads its session's transcript instead.
const MAX_LINES: usize = 20_000;
/// About the most text of the kept lines in one answer. Wings stops a main whose turn runs too long, with every Claude it
/// runs, and 20 MB of a long turn's lines in the one answer to a chat that attached did.
const PIECE: usize = 4_000_000;
/// The most frames on their way to Wings at once. Wings stops a frame that makes a call while 4,096 of its calls are
/// unanswered, and the answers wait behind the lines it replays after a restart: a long turn's stopped this main.
const FRAMES_OUT: usize = 1_000;
/// How long a program no chat page follows goes on before it is stopped: long enough for the page that opens in place of
/// a closed one after an update of the chat to follow it again.
const RELEASE_GRACE_MS: u32 = 60_000;

/// The id of the request that has Claude Code load the mod this plugin ships (`with_mod`).
const MOD: &str = "wings-direct";

struct Run {
    input: ProcessInput,
    claude_session: Option<String>,
    note: Value,
    /// The lines the chat hasn't acknowledged.
    lines: VecDeque<Value>,
    /// The absolute index of `lines[0]`.
    base: u64,
    /// What `base` was when the chat last attached: its `heard` counts from there.
    attach_base: u64,
    /// The absolute index of the first line this main could hear (0 when it started the program).
    main_start: u64,
    /// The lines Wings dropped for room before this main took the program over.
    lost: u64,
    seq: u64,
    /// What the lines and the writes say as `wings.session.v1` frames.
    neutral: Neutral,
    /// The generation of the last release (`release`), counting up from 0 with each one, while no chat page follows the
    /// program: it stops once `RELEASE_GRACE_MS` has passed since that release, if none has come since. None once a chat
    /// attaches.
    release_generation: Option<u64>,
    /// The chat stopped it (`ext stop`): it no longer holds its session, which a chat may start again while Wings ends it.
    stopped: bool,
    program: String,
    args: Vec<String>,
    cwd: String,
}

impl Run {
    /// A program of `program` with `args` in `cwd`, whose first line this main hears is the one numbered `first` (0 for one
    /// it started itself).
    fn new(input: ProcessInput, program: String, args: Vec<String>, cwd: String, first: u64) -> Self {
        Run {
            input,
            claude_session: None,
            note: Value::Null,
            lines: VecDeque::new(),
            base: first,
            attach_base: first,
            main_start: first,
            lost: 0,
            seq: first,
            neutral: Neutral::new(&cwd),
            release_generation: None,
            stopped: false,
            program,
            args,
            cwd,
        }
    }
}

thread_local! {
    static RUNS: RefCell<HashMap<String, Run>> = RefCell::new(HashMap::new());
    static MINTED: Cell<u64> = const { Cell::new(0) };
    /// The frames waiting for room among the `FRAMES_OUT`, oldest first, and how many are on their way.
    static WAITING: RefCell<VecDeque<Value>> = const { RefCell::new(VecDeque::new()) };
    static OUT: Cell<usize> = const { Cell::new(0) };
    /// While this main takes over the programs the main before it left, the calls waiting for that: a chat that asked for
    /// its run in that moment heard it wasn't running, started Claude Code again and was refused.
    static ADOPTING: RefCell<Option<Vec<task::Sender<()>>>> = const { RefCell::new(None) };
}

pub fn start() {
    ADOPTING.with(|adopting| *adopting.borrow_mut() = Some(Vec::new()));
    on_provider_call(|method, params| async move { call(&method, &params).await });
    task::spawn(async {
        adopt_left().await;
        adopted();
    });
}

/// The programs left are taken over: the calls that waited go on.
fn adopted() {
    for waiting in ADOPTING.with(|adopting| adopting.borrow_mut().take()).unwrap_or_default() {
        waiting.send(());
    }
}

async fn call(method: &str, params: &Value) -> Result<Value, String> {
    let wait = ADOPTING.with(|adopting| {
        adopting.borrow_mut().as_mut().map(|waiting| {
            let (sender, receiver) = task::oneshot();
            waiting.push(sender);
            receiver
        })
    });
    if let Some(wait) = wait {
        let _ = wait.await;
    }
    match method {
        "describe" => Ok(describe()),
        "start" => {
            let folder = host::plugin_folder().await?;
            start_run(params, &format!("{folder}/mod"))
        }
        "ext" => ext(params).await,
        "release" => Ok(release(params["session"].as_str().unwrap_or_default())),
        other => Err(format!("claude-code/claude has no {other}")),
    }
}

fn describe() -> Value {
    json!({
        "id": "claude",
        "name": "Claude Code",
        "icon": "terminal",
        "version": env!("CARGO_PKG_VERSION"),
        "capabilities": {
            "fork": true, "steer": true, "resume": true, "compact": true, "revert": true, "questions": true,
            "plans": true, "edit_before_allow": true, "limits": true, "cost": true, "transcript": true,
            "streams_tool_output": true, "turn_ids": "none"
        }
    })
}

/// `input`, what Claude Code reads as it starts, with a request after its `initialize` line to load the mod in the folder
/// `shipped`, which takes a chat's message straight to a subagent. A request and not `--plugin-dir` or
/// `CLAUDE_CODE_PLUGIN_DIRS`: under a managed `disableSideloadFlags` Claude Code doesn't start with either, and only refuses
/// the request. The chat then has its Claude pass the message on.
fn with_mod(input: &str, shipped: &str) -> String {
    let Some((initialize, rest)) = input.split_once('\n').filter(|(line, _)| serde_json::from_str::<Value>(line).is_ok_and(|line| line["request"]["subtype"] == "initialize")) else {
        return input.to_owned();
    };
    let load = json!({ "type": "control_request", "request_id": MOD, "request": { "subtype": "reload_plugins", "add_plugins": [{ "type": "local", "path": shipped }] } });
    format!("{initialize}\n{load}\n{rest}")
}

fn start_run(params: &Value, shipped: &str) -> Result<Value, String> {
    let folder = params["folder"].as_str().filter(|folder| !folder.is_empty()).ok_or("start needs a folder")?;
    let program = params["program"].as_str().unwrap_or("claude");
    if !PROGRAMS.contains(&program) {
        return Err(format!("Claude Code is not started as {program}."));
    }
    let mut flags = Vec::new();
    for flag in params["flags"].as_array().into_iter().flatten() {
        let flag = flag.as_str().ok_or("flags are text")?;
        if !flag.starts_with("--") && !BASE_ARGS.contains(&flag) {
            return Err(format!("{flag} is not a flag Claude Code is started with."));
        }
        if !BASE_ARGS.contains(&flag) {
            flags.push(flag);
        }
    }
    let wanted = params["resume"].as_str();
    let forks = flags.contains(&"--fork-session");
    let running = RUNS.with(|runs| {
        let runs = runs.borrow();
        let (key, run) = runs.iter().find(|(_, run)| wanted.is_some() && !run.stopped && run.claude_session.as_deref() == wanted)?;
        Some((key.clone(), run.release_generation.is_some()))
    });
    match running {
        // No chat follows it, as one a page started before it was replaced, or whose tab closed: the chat follows that
        // one instead of starting a second. Its opening was said already.
        Some((key, true)) if !forks => return Ok(json!({ "session": key, "running": true })),
        Some(_) => return Err("Claude Code is already running this session elsewhere in Wings.".into()),
        None => {}
    }
    let account = &params["account"];
    let (session, name) = (account["session"].as_str(), account["name"].as_str());
    let account = match (account["pick"] == true, account["bring"] == true) {
        (false, _) => Account::of_session(session),
        (true, false) => Account::picked(session, name),
        (true, true) => Account::picked_bringing(session, name),
    };
    let key = format!("claude-{}-{}", host::now() as u64, MINTED.with(|minted| minted.replace(minted.get() + 1) + 1));
    let args: Vec<&str> = BASE_ARGS.iter().copied().chain(flags).collect();
    let heard_key = key.clone();
    let input = with_mod(params["input"].as_str().unwrap_or(""), shipped);
    let process = host::spawn_for_session(Some(&account), &key, program, &args, folder, &input, move |line| heard(&heard_key, line));
    let mut run = Run::new(process.input(), program.to_owned(), args.iter().map(|arg| (*arg).to_owned()).collect(), folder.to_owned(), 0);
    // It holds the session from its start, not once its init line names it: a second start in that second ran it too. A
    // fork goes on in a session of its own.
    if !forks {
        run.claude_session = wanted.map(str::to_owned);
    }
    // What it starts with is the first message, which no write says.
    let opening = run.neutral.written(params["input"].as_str().unwrap_or(""), host::now() as u64);
    RUNS.with(|runs| runs.borrow_mut().insert(key.clone(), run));
    // Until a chat attaches, as one does as soon as it started it: one a page started just before it was replaced ran on
    // with nothing to stop it.
    release(&key);
    emit_neutral(&key, opening);
    watch(key.clone(), process);
    Ok(json!({ "session": key }))
}

/// Takes over the `claude -p` programs a main before this one left, by the key its note kept.
async fn adopt_left() {
    let Ok(left) = host::processes().await else { return };
    for left in left {
        let Some(key) = left.note["key"].as_str().map(str::to_owned) else { continue };
        if !left.program.starts_with("claude") || !left.args.iter().any(|arg| arg == "-p") {
            continue;
        }
        let acked = left.note["acked"].as_u64().unwrap_or(0);
        let heard_key = key.clone();
        let process = host::adopt(&left.id, move |line| heard(&heard_key, line));
        let mut run = Run::new(process.input(), left.program, left.args, left.cwd, acked);
        run.claude_session = left.session;
        run.note = left.note["note"].clone();
        RUNS.with(|runs| runs.borrow_mut().insert(key.clone(), run));
        // Until the tab that opens again follows it: one no tab follows any more ran on after Wings restarted. A tab that
        // stayed open, as when only this plugin restarts, hears this and says so (`ext follow`).
        release(&key);
        emit(&key, json!({ "session": key, "type": "x.claude.adopted" }));
        watch(key, process);
    }
}

/// A line the program printed (or Wings replays): keep it, then pass it on.
fn heard(key: &str, line: &Value) {
    let frames = RUNS.with(|runs| {
        let mut runs = runs.borrow_mut();
        // A line of a program no run here goes with says nothing: nothing numbers it.
        let run = runs.get_mut(key)?;
        // Wings dropped lines for room before this one: they come first, and nobody here heard them.
        if let Some(dropped) = line["wingsDropped"].as_u64() {
            run.base += dropped;
            run.lost += dropped;
            return Some((json!({ "session": key, "type": "x.claude.line", "line": line }), Vec::new()));
        }
        if line["type"] == "system" && line["subtype"] == "init" {
            if let Some(id) = line["session_id"].as_str() {
                run.claude_session = Some(id.to_owned());
            }
        }
        let n = run.base + run.lines.len() as u64;
        run.lines.push_back(line.clone());
        if run.lines.len() > MAX_LINES {
            run.lines.pop_front();
            run.base += 1;
        }
        let neutral = run.neutral.line(line, host::now() as u64);
        Some((json!({ "session": key, "type": "x.claude.line", "line": line, "n": n }), neutral))
    });
    if let Some((frame, neutral)) = frames {
        emit(key, frame);
        emit_neutral(key, neutral);
    }
}

/// Sends the neutral `frames` of the program `key` after the line or the write that made them: they go under its key, which
/// is the session the chat follows, whatever session id they were made with.
fn emit_neutral(key: &str, frames: Vec<Value>) {
    // The pictures they name go to Wings first.
    claude_code_parse::images::flush();
    for mut frame in frames {
        frame["session"] = key.into();
        emit(key, frame);
    }
}

/// Sends `frame` with the run's next `seq`.
fn emit(key: &str, mut frame: Value) {
    frame["seq"] = RUNS.with(|runs| runs.borrow_mut().get_mut(key).map_or(0, |run| {
        run.seq += 1;
        run.seq
    })).into();
    WAITING.with(|waiting| waiting.borrow_mut().push_back(frame));
    send_waiting();
}

/// Sends the frames that wait, in order, as far as there is room: each answer makes room for the next.
fn send_waiting() {
    while OUT.get() < FRAMES_OUT {
        let Some(frame) = WAITING.with(|waiting| waiting.borrow_mut().pop_front()) else { return };
        OUT.set(OUT.get() + 1);
        let sent = send_frame(&frame);
        task::spawn(async move {
            let _ = sent.await;
            OUT.set(OUT.get() - 1);
            send_waiting();
        });
    }
}

/// Tells the chat how the program ended, and forgets it.
fn watch(key: String, process: Process) {
    task::spawn(async move {
        let result = ended(&key, process).await;
        // What it said of the session's end, before the program is gone.
        let error = match &result {
            Ok(exit) => exit["code"].as_i64().filter(|code| *code != 0).map(|code| format!("Claude Code exited with code {code}")),
            Err(error) => Some(error.clone()),
        };
        let closing = RUNS.with(|runs| runs.borrow_mut().get_mut(&key).map(|run| run.neutral.ended(error))).unwrap_or_default();
        emit_neutral(&key, closing);
        let mut frame = json!({ "session": key, "type": "x.claude.exit" });
        match result {
            Ok(exit) => frame["exit"] = exit,
            Err(error) => frame["error"] = error.into(),
        }
        emit(&key, frame);
        RUNS.with(|runs| runs.borrow_mut().remove(&key));
    });
}

#[cfg(not(test))]
async fn ended(_key: &str, process: Process) -> Result<Value, String> {
    process.await
}

/// The fake host answers a spawn at once, which would end every program in a test: a test ends one with `end`.
#[cfg(test)]
async fn ended(key: &str, process: Process) -> Result<Value, String> {
    drop(process);
    let (end, ended) = task::oneshot();
    tests::ENDS.with(|ends| ends.borrow_mut().insert(key.to_owned(), end));
    ended.await.unwrap_or_else(|| Err("never ended".into()))
}

async fn ext(params: &Value) -> Result<Value, String> {
    let key = params["session"].as_str().unwrap_or_default();
    let name = params["name"].as_str().ok_or("ext needs a name")?;
    if name == "attach" {
        return Ok(attach(key));
    }
    let input = RUNS.with(|runs| runs.borrow().get(key).map(|run| run.input.clone())).ok_or_else(|| format!("No Claude Code runs session {key}"))?;
    match name {
        "lines" => Ok(RUNS.with(|runs| runs.borrow().get(key).map(|run| piece(run, params["from"].as_u64().unwrap_or(0)))).unwrap_or_default()),
        "write" => {
            let text = params["text"].as_str().ok_or("write needs text")?;
            input.write(text).await?;
            let neutral = RUNS.with(|runs| runs.borrow_mut().get_mut(key).map(|run| run.neutral.written(text, host::now() as u64)));
            emit_neutral(key, neutral.unwrap_or_default());
            Ok(Value::Null)
        }
        "stop" => {
            input.stop();
            RUNS.with(|runs| {
                if let Some(run) = runs.borrow_mut().get_mut(key) {
                    run.stopped = true;
                }
            });
            Ok(Value::Null)
        }
        "follow" => {
            RUNS.with(|runs| {
                if let Some(run) = runs.borrow_mut().get_mut(key) {
                    run.release_generation = None;
                }
            });
            Ok(Value::Null)
        }
        "note" => {
            note(key, params, &input)?;
            Ok(Value::Null)
        }
        other => Err(format!("claude-code/claude has no ext {other}")),
    }
}

fn attach(key: &str) -> Value {
    RUNS.with(|runs| match runs.borrow_mut().get_mut(key) {
        None => json!({ "running": false }),
        Some(run) => {
            run.attach_base = run.base;
            run.release_generation = None;
            let mut answer = piece(run, run.base);
            answer.as_object_mut().unwrap().extend([
                ("running".to_owned(), true.into()),
                ("claude_session".to_owned(), json!(run.claude_session)),
                ("note".to_owned(), run.note.clone()),
                ("heard".to_owned(), run.base.into()),
                ("program".to_owned(), json!(run.program)),
                ("args".to_owned(), json!(run.args)),
                ("cwd".to_owned(), json!(run.cwd)),
            ]);
            answer
        }
    })
}

/// The kept lines from the one numbered `from` on, as many as fit a `PIECE` and at least one, and whether there are `more`.
fn piece(run: &Run, from: u64) -> Value {
    let mut room = PIECE;
    let mut lines = Vec::new();
    let mut left = run.lines.iter().skip(from.saturating_sub(run.base) as usize).peekable();
    while let Some(line) = left.next_if(|line| lines.is_empty() || size(line) <= room) {
        room = room.saturating_sub(size(line));
        lines.push(line.clone());
    }
    json!({ "lines": lines, "more": left.peek().is_some() })
}

/// About how much text `value` is as JSON.
fn size(value: &Value) -> usize {
    match value {
        Value::String(text) => text.len() + 2,
        Value::Array(items) => items.iter().map(size).sum::<usize>() + 2,
        Value::Object(fields) => fields.iter().map(|(name, value)| name.len() + 4 + size(value)).sum::<usize>() + 2,
        _ => 8,
    }
}

/// Wings says no chat page follows the session `key` any more: its tab closed. The program stops after
/// `RELEASE_GRACE_MS` unless a page attaches meanwhile.
fn release(key: &str) -> Value {
    let Some(generation) = RUNS.with(|runs| {
        let mut runs = runs.borrow_mut();
        let run = runs.get_mut(key)?;
        let generation = run.release_generation.map_or(0, |last| last + 1);
        run.release_generation = Some(generation);
        Some(generation)
    }) else {
        return Value::Null;
    };
    let key = key.to_owned();
    task::spawn(async move {
        host::sleep(RELEASE_GRACE_MS).await;
        stop_if_released(&key, generation);
    });
    Value::Null
}

/// Stops the program of `key` when the release `generation` is still the last and no page attached since.
fn stop_if_released(key: &str, generation: u64) {
    let input = RUNS.with(|runs| runs.borrow().get(key).filter(|run| run.release_generation == Some(generation)).map(|run| run.input.clone()));
    if let Some(input) = input {
        input.stop();
    }
}

/// The chat keeps `note`, and, once a turn has ended, says it has what it needs of the `heard` lines it heard since it
/// last attached: drop them here, and tell Wings what it may let go of (see the top of this file). Without `heard` only
/// the note changes.
fn note(key: &str, params: &Value, input: &ProcessInput) -> Result<(), String> {
    let heard = params["heard"].as_u64();
    let (note, acked, here, session) = RUNS.with(|runs| {
        let mut runs = runs.borrow_mut();
        let run = runs.get_mut(key)?;
        run.note = params["note"].clone();
        if let Some(session) = params["claude_session"].as_str() {
            run.claude_session = Some(session.to_owned());
        }
        let first_heard = run.main_start + run.lost;
        let here = heard.map(|heard| {
            let acked = (run.attach_base + heard).max(first_heard);
            let drop = (acked.saturating_sub(run.base) as usize).min(run.lines.len());
            run.lines.drain(..drop);
            run.base += drop as u64;
            acked - first_heard
        });
        Some((run.note.clone(), run.base, here, run.claude_session.clone()))
    }).ok_or_else(|| format!("No Claude Code runs session {key}"))?;
    input.note_session(&json!({ "key": key, "note": note, "acked": acked }), here, session.as_deref());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;
    use wings_plugin::{host::testing, task::block_on};

    type Ends = RefCell<HashMap<String, task::Sender<Result<Value, String>>>>;
    type Calls = Rc<RefCell<Vec<(String, Value)>>>;

    thread_local! {
        pub(super) static ENDS: Ends = RefCell::new(HashMap::new());
    }

    /// Answers every call with null, except `processes`, and keeps them.
    fn record(left: Value) -> Calls {
        let calls = Calls::default();
        let kept = calls.clone();
        testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            Ok(match method {
                "processes" => left.clone(),
                "pluginFolder" => json!("/plugins/claude-code"),
                _ => Value::Null,
            })
        });
        calls
    }

    fn run(method: &str, params: Value) -> Result<Value, String> {
        let method = method.to_owned();
        block_on(async move { call(&method, &params).await })
    }

    fn call_ok(method: &str, params: Value) -> Value {
        run(method, params).unwrap()
    }

    fn ext_ok(key: &str, name: &str, more: Value) -> Value {
        let mut params = json!({ "session": key, "name": name });
        params.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap_or_default());
        call_ok("ext", params)
    }

    fn started(input: &str) -> String {
        let params = json!({ "folder": "/repo", "flags": ["--resume=s1"], "input": input, "account": { "session": "s1", "name": null, "pick": false, "bring": false } });
        call_ok("start", params)["session"].as_str().unwrap().to_owned()
    }

    #[test]
    fn claude_code_loads_the_mod_right_after_initialize_and_before_the_first_message() {
        let calls = record(json!([]));
        let first = json!({ "type": "control_request", "request_id": "initialize", "request": { "subtype": "initialize" } });
        started(&format!("{first}\n{{\"type\":\"user\"}}\n"));
        let input = calls.borrow().iter().find(|(name, _)| name == "spawn").unwrap().1["input"].as_str().unwrap().to_owned();
        let lines: Vec<Value> = input.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!((&lines[0], &lines[2]), (&first, &json!({ "type": "user" })));
        assert_eq!(lines[1]["request"], json!({ "subtype": "reload_plugins", "add_plugins": [{ "type": "local", "path": "/plugins/claude-code/mod" }] }));
    }

    /// The call a process's token names, as the id Wings sends its output under.
    fn id_of(calls: &Calls, method: &str) -> u32 {
        let calls = calls.borrow();
        let token = calls.iter().find(|(name, _)| name == method).unwrap().1["token"].as_str().unwrap().to_owned();
        token.trim_start_matches("process-").parse().unwrap()
    }

    /// Wings hands the frame a line the program printed, as it does a real one.
    fn print(id: u32, line: &Value) {
        testing::deliver("output", id, line);
    }

    fn end(key: &str, result: Result<Value, String>) {
        ENDS.with(|ends| ends.borrow_mut().remove(key)).unwrap().send(result);
        // Runs what the end woke.
        block_on(async {});
    }

    fn frames(calls: &Calls) -> Vec<Value> {
        calls.borrow().iter().filter(|(method, _)| method == "sendFrame").map(|(_, params)| params["frame"].clone()).collect()
    }

    /// The `x.claude.*` frames, the lines and the end.
    fn claude_frames(calls: &Calls) -> Vec<Value> {
        frames(calls).into_iter().filter(|frame| frame["type"].as_str().is_some_and(|kind| kind.starts_with("x.claude.") && kind != "x.claude.adopted")).collect()
    }

    /// Wings replays a long turn's lines faster than it answers, and stopped this main at 4,096 unanswered calls.
    #[test]
    fn a_long_replay_waits_for_answers_and_sends_every_line_in_order() {
        let calls = record(Value::Null);
        let key = started("");
        block_on(async {});
        let before = frames(&calls).len();
        for n in 0..5_000 {
            heard(&key, &json!({ "type": "stream_event", "n": n }));
        }
        assert_eq!(frames(&calls).len() - before, FRAMES_OUT);
        block_on(async {});
        let lines: Vec<u64> = claude_frames(&calls).iter().map(|frame| frame["n"].as_u64().unwrap()).collect();
        assert_eq!(lines, (0..5_000).collect::<Vec<_>>());
        let seqs: Vec<u64> = frames(&calls).iter().map(|frame| frame["seq"].as_u64().unwrap()).collect();
        assert!(seqs.is_sorted_by(|a, b| a < b), "in the order they were made");
    }

    #[test]
    fn a_start_spawns_the_program_for_the_session_and_answers_its_key() {
        let calls = record(Value::Null);
        let key = started("{\"hello\":1}\n");
        assert_eq!(key, "claude-0-1");
        let (_, spawn) = calls.borrow().iter().find(|(method, _)| method == "spawn").unwrap().clone();
        let mut args: Vec<Value> = BASE_ARGS.iter().map(|arg| json!(arg)).collect();
        args.push(json!("--resume=s1"));
        assert_eq!(
            (spawn["program"].clone(), spawn["args"].clone(), spawn["cwd"].clone(), spawn["input"].clone()),
            (json!("claude"), json!(args), json!("/repo"), json!("{\"hello\":1}\n"))
        );
        assert_eq!((&spawn["survive"], &spawn["session"], &spawn["account"]), (&json!(true), &json!(key), &json!({ "session": "s1" })));
        assert!(run("start", json!({ "folder": "/repo", "flags": ["-x"], "account": {} })).is_err());
        assert!(run("start", json!({ "folder": "/repo", "program": "sh", "flags": [], "account": {} })).is_err());
    }

    #[test]
    fn a_printed_line_becomes_a_numbered_frame_and_the_init_line_names_the_session() {
        let calls = record(Value::Null);
        let key = started("");
        let id = id_of(&calls, "spawn");
        print(id, &json!({ "type": "system", "subtype": "init", "session_id": "abc" }));
        print(id, &json!({ "type": "assistant" }));
        // The init line's neutral frame comes right after it, and the seq counts both.
        let sent: Vec<Value> = claude_frames(&calls).into_iter().filter(|frame| frame["type"] == "x.claude.line").collect();
        assert_eq!((&sent[0]["type"], &sent[0]["seq"], &sent[0]["n"]), (&json!("x.claude.line"), &json!(1), &json!(0)));
        assert_eq!((&sent[1]["n"], &sent[1]["line"]), (&json!(1), &json!({ "type": "assistant" })));
        // The init line's neutral frame, then what is Claude Code's own of it, come right after it.
        let all = frames(&calls);
        let after: Vec<(&str, u64)> = all.iter().skip(1).take(2).map(|frame| (frame["type"].as_str().unwrap(), frame["seq"].as_u64().unwrap())).collect();
        assert_eq!(after, [("session.started", 2), ("x.claude.session", 3)]);
        let attached = ext_ok(&key, "attach", json!({}));
        assert_eq!((&attached["running"], &attached["claude_session"]), (&json!(true), &json!("abc")));
    }

    #[test]
    fn a_write_reaches_the_program_and_a_note_drops_what_the_chat_heard() {
        let calls = record(Value::Null);
        let key = started("");
        let id = id_of(&calls, "spawn");
        ext_ok(&key, "write", json!({ "text": "{\"a\":1}\n" }));
        assert_eq!(calls.borrow().iter().find(|(method, _)| method == "processWrite").unwrap().1["text"], "{\"a\":1}\n");
        for n in 0..3 {
            print(id, &json!({ "n": n }));
        }
        assert_eq!(ext_ok(&key, "attach", json!({}))["lines"].as_array().unwrap().len(), 3);
        ext_ok(&key, "note", json!({ "note": { "queued": 1 }, "heard": 2 }));
        let attached = ext_ok(&key, "attach", json!({}));
        assert_eq!((&attached["heard"], &attached["lines"], &attached["note"]), (&json!(2), &json!([{ "n": 2 }]), &json!({ "queued": 1 })));
        // The chat heard one more since it attached: 2 + 1 lines are acknowledged.
        ext_ok(&key, "note", json!({ "note": {}, "heard": 1 }));
        let noted: Vec<Value> = calls.borrow().iter().filter(|(method, _)| method == "processNote").map(|(_, params)| params.clone()).collect();
        assert_eq!((&noted[0]["note"], &noted[0]["heard"]), (&json!({ "key": key, "note": { "queued": 1 }, "acked": 2 }), &json!(2)));
        assert_eq!((&noted[1]["note"]["acked"], &noted[1]["heard"]), (&json!(3), &json!(3)));
    }

    #[test]
    fn a_line_for_a_key_no_run_has_is_sent_to_nobody() {
        let calls = record(Value::Null);
        heard("claude-9-9", &json!({ "type": "assistant" }));
        assert!(frames(&calls).is_empty());
    }

    #[test]
    fn a_session_a_run_already_goes_on_with_is_not_started_again() {
        let calls = record(Value::Null);
        let key = started("");
        print(id_of(&calls, "spawn"), &json!({ "type": "system", "subtype": "init", "session_id": "s1" }));
        ext_ok(&key, "attach", json!({}));
        let again = run("start", json!({ "folder": "/repo", "flags": [], "resume": "s1", "account": {} }));
        assert_eq!(again, Err("Claude Code is already running this session elsewhere in Wings.".into()));
    }

    /// A second start before Claude Code's init line named the session started a second program on it, which no chat
    /// followed. Now the start gets the one no chat follows, and is refused one a chat follows.
    #[test]
    fn a_start_on_a_running_session_gets_the_program_no_chat_follows() {
        record(Value::Null);
        let resume = |flags: Value| run("start", json!({ "folder": "/repo", "flags": flags, "resume": "s1", "account": {} }));
        let fork = resume(json!(["--resume=s1", "--fork-session"])).unwrap()["session"].clone();
        let first = resume(json!(["--resume=s1"])).unwrap()["session"].clone();
        assert_ne!(first, fork, "a fork goes on in a session of its own");
        assert_eq!(resume(json!(["--resume=s1"])), Ok(json!({ "session": first, "running": true })));
        let key = first.as_str().unwrap();
        ext_ok(key, "attach", json!({}));
        assert_eq!(resume(json!(["--resume=s1"])), Err("Claude Code is already running this session elsewhere in Wings.".into()));
        ext_ok(key, "stop", json!({}));
        assert_ne!(resume(json!(["--resume=s1"])).unwrap()["session"], first, "a stopped one lets go of it as it ends");
    }

    /// One a page started just before it was replaced, or one Wings kept through a restart that no tab followed again,
    /// ran on with nothing to stop it.
    #[test]
    fn a_program_no_chat_attaches_to_stops_after_the_grace() {
        let calls = record(json!([{ "id": "left-0", "program": "claude", "args": ["-p"], "cwd": "/repo", "note": { "key": "claude-5-1" } }]));
        block_on(adopt_left());
        started("");
        let followed = started("");
        ext_ok(&followed, "attach", json!({}));
        testing::fire_timers();
        testing::settle();
        let stops = calls.borrow().iter().filter(|(method, _)| method == "processStop").count();
        assert_eq!(stops, 2, "the one left and the one started, not the one a chat follows");
    }

    /// A chat that asks for its run while this main still takes over what the main before it left waits for that, and
    /// hears its run is running: answered at once, it heard it wasn't, and started a second Claude Code on its session.
    #[test]
    fn a_chat_asking_while_the_runs_left_are_taken_over_hears_its_run() {
        record(Value::Null);
        ADOPTING.with(|adopting| *adopting.borrow_mut() = Some(Vec::new()));
        let answer = Rc::new(RefCell::new(None));
        let heard = answer.clone();
        task::spawn(async move { *heard.borrow_mut() = Some(call("ext", &json!({ "session": "claude-5-1", "name": "attach" })).await) });
        testing::settle();
        assert!(answer.borrow().is_none(), "it waits for the runs left: {:?}", answer.borrow());
        let process = host::adopt("left-0", |_| {});
        let mut run = Run::new(process.input(), "claude".into(), vec!["-p".into()], "/repo".into(), 0);
        run.claude_session = Some("s1".into());
        RUNS.with(|runs| runs.borrow_mut().insert("claude-5-1".into(), run));
        adopted();
        testing::settle();
        let answered = answer.borrow().clone().expect("answered once they are taken over").unwrap();
        assert_eq!((&answered["running"], &answered["claude_session"]), (&json!(true), &json!("s1")));
    }

    #[test]
    fn a_program_left_by_the_main_before_is_taken_over_with_its_replayed_lines() {
        let left = json!([
            { "id": "left-0", "program": "claude", "args": ["-p"], "cwd": "/repo", "kept": 2, "session": "s1", "note": { "key": "claude-5-1", "note": { "queued": 1 }, "acked": 4 } },
            { "id": "left-1", "program": "claude", "args": ["-p"], "cwd": "/repo", "note": {} }
        ]);
        let calls = record(left);
        block_on(adopt_left());
        let id = id_of(&calls, "adopt");
        print(id, &json!({ "wingsDropped": 3 }));
        print(id, &json!({ "type": "assistant" }));
        let attached = ext_ok("claude-5-1", "attach", json!({}));
        assert_eq!(
            (&attached["running"], &attached["claude_session"], &attached["note"], &attached["heard"], &attached["lines"]),
            (&json!(true), &json!("s1"), &json!({ "queued": 1 }), &json!(7), &json!([{ "type": "assistant" }]))
        );
        // The dropped marker still reaches the chat, and the line after it is number 7.
        let sent = claude_frames(&calls);
        assert_eq!((&sent[0]["line"], sent[0].get("n"), &sent[1]["n"]), (&json!({ "wingsDropped": 3 }), None, &json!(7)));
        // The chat has now heard 8 of 8: the 3 Wings dropped were never heard here, so this main heard 1 line.
        ext_ok("claude-5-1", "note", json!({ "note": {}, "heard": 1 }));
        let noted = calls.borrow().iter().find(|(method, _)| method == "processNote").unwrap().1.clone();
        assert_eq!((&noted["note"]["acked"], &noted["heard"]), (&json!(8), &json!(1)));
    }

    /// A program no chat page follows stops once the grace has passed, unless a page attached meanwhile.
    #[test]
    fn a_released_program_stops_after_the_grace_unless_a_chat_attaches() {
        let calls = record(Value::Null);
        let key = started("");
        assert_eq!(run("release", json!({ "session": key })), Ok(Value::Null));
        ext_ok(&key, "attach", json!({}));
        stop_if_released(&key, 0);
        assert!(!calls.borrow().iter().any(|(method, _)| method == "processStop"), "a chat follows it again");
        assert_eq!(run("release", json!({ "session": key })), Ok(Value::Null));
        stop_if_released(&key, 0);
        assert!(calls.borrow().iter().any(|(method, _)| method == "processStop"));
    }

    #[test]
    fn an_ended_program_sends_its_exit_and_is_forgotten() {
        let calls = record(Value::Null);
        let key = started("");
        end(&key, Ok(json!({ "code": 0, "stderr": "" })));
        let sent = frames(&calls);
        let exit = sent.last().unwrap();
        assert_eq!((&exit["type"], &exit["exit"], &exit["session"]), (&json!("x.claude.exit"), &json!({ "code": 0, "stderr": "" }), &json!(key)));
        assert_eq!(ext_ok(&key, "attach", json!({})), json!({ "running": false }));
        assert!(run("ext", json!({ "session": key, "name": "stop" })).is_err());
    }

    /// The recorded Claude Code streams the chat's tests read (`claude-code-parse/tests`), each one a program.
    const FIXTURES: [(&str, &str); 9] = [
        ("turn", include_str!("../../parse/tests/turn.jsonl")),
        ("image_turn", include_str!("../../parse/tests/image_turn.jsonl")),
        ("handback", include_str!("../../parse/tests/handback.jsonl")),
        ("failed_command", include_str!("../../parse/tests/failed_command.jsonl")),
        ("replies", include_str!("../../parse/tests/replies.jsonl")),
        ("notices", include_str!("../../parse/tests/notices.jsonl")),
        ("plugins", include_str!("../../parse/tests/plugins.jsonl")),
        ("setup", include_str!("../../parse/tests/setup.jsonl")),
        ("mods_probe", include_str!("../../parse/tests/mods_probe.jsonl")),
    ];

    /// The ids of the programs spawned so far, as Wings sends their output under.
    fn spawned_ids(calls: &Calls) -> Vec<u32> {
        let ids = calls.borrow().iter().filter(|(method, _)| method == "spawn").map(|(_, params)| params["token"].as_str().unwrap().trim_start_matches("process-").parse().unwrap()).collect();
        ids
    }

    /// What the neutral frames and Claude Code's own (`x.claude.*` but the lines and the end) of every fixture come to, as `fixtures/frames.jsonl` holds them, in the order they were sent.
    /// `WINGS_UPDATE_FRAMES=1` writes it anew; read the diff before keeping it.
    #[test]
    fn the_recorded_streams_come_to_the_frames_the_golden_holds() {
        let calls = record(Value::Null);
        for (_, stream) in FIXTURES {
            let key = started("");
            let id = *spawned_ids(&calls).last().unwrap();
            for line in stream.lines().filter(|line| !line.trim().is_empty()) {
                print(id, &serde_json::from_str(line).unwrap());
            }
            end(&key, Ok(json!({ "code": 0, "stderr": "" })));
        }
        let made: String = frames(&calls).iter().filter(|frame| !matches!(frame["type"].as_str().unwrap(), "x.claude.line" | "x.claude.exit")).map(|frame| frame.to_string() + "\n").collect();
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/frames.jsonl");
        if std::env::var_os("WINGS_UPDATE_FRAMES").is_some() {
            std::fs::write(path, &made).unwrap();
        }
        assert_eq!(made, std::fs::read_to_string(path).unwrap_or_default());
    }

    /// The neutral frames come under the key of the program, in the one numbering with the lines, and say what the chat
    /// wrote, which no line says: its message, Stop and the answer to a card.
    #[test]
    fn a_write_is_a_message_a_stop_or_an_answer_in_the_neutral_frames() {
        let calls = record(Value::Null);
        let key = started("");
        let id = id_of(&calls, "spawn");
        print(id, &json!({ "type": "system", "subtype": "init", "session_id": "abc", "model": "claude-opus-5-5", "permissionMode": "default" }));
        let ask = json!({ "type": "control_request", "request_id": "r1", "request": { "subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": "c1", "input": { "command": "ls" }, "permission_suggestions": [{ "rule": 1 }] } });
        print(id, &ask);
        let before = frames(&calls).len();
        let message = json!({ "type": "user", "message": { "role": "user", "content": "run it" }, "parent_tool_use_id": null, "uuid": "u1" });
        let allow = json!({ "type": "control_response", "response": { "subtype": "success", "request_id": "r1", "response": { "behavior": "allow", "updatedInput": {}, "updatedPermissions": [{ "rule": 1 }] } } });
        ext_ok(&key, "write", json!({ "text": format!("{message}\n{allow}\n") }));
        let sent = frames(&calls);
        let made: Vec<(&str, Value)> = sent[before..].iter().map(|frame| (frame["type"].as_str().unwrap(), frame["session"].clone())).collect();
        assert_eq!(made, [("turn.started", json!(key)), ("item.updated", json!(key)), ("request.closed", json!(key))]);
        assert_eq!((&sent[before + 1]["item"]["kind"], &sent[before + 1]["item"]["id"], &sent[before + 1]["item"]["text"]), (&json!("user_message"), &json!("u1"), &json!("run it")));
        assert_eq!((&sent[before + 2]["id"], &sent[before + 2]["outcome"], &sent[before + 2]["option"]), (&json!("r1"), &json!("answered"), &json!("always")));
        assert!(sent.windows(2).all(|pair| pair[1]["seq"].as_u64() > pair[0]["seq"].as_u64()));
    }

    /// A tab that stayed open while this main was started again followed on, and its Claude Code was stopped a minute later.
    #[test]
    fn a_program_taken_over_goes_on_for_the_chat_that_says_it_still_follows_it() {
        let calls = record(json!([{ "id": "left-0", "program": "claude", "args": ["-p"], "cwd": "/repo", "session": "abc", "note": { "key": "claude-5-1", "note": {}, "acked": 0 } }]));
        block_on(adopt_left());
        assert_eq!((&frames(&calls)[0]["type"], &frames(&calls)[0]["session"]), (&json!("x.claude.adopted"), &json!("claude-5-1")));
        let stopped = || calls.borrow().iter().any(|(method, _)| method == "processStop");
        ext_ok("claude-5-1", "follow", json!({}));
        stop_if_released("claude-5-1", 0);
        assert!(!stopped());
        release("claude-5-1");
        stop_if_released("claude-5-1", 0);
        assert!(stopped());
    }

    /// A long turn's lines in one answer ran this main past its turn, and Wings stopped it with every Claude it ran.
    #[test]
    fn an_attaching_chat_gets_a_long_turns_lines_in_pieces() {
        let _calls = record(Value::Null);
        let key = started("");
        let output = "x".repeat(PIECE / 3);
        for n in 0..7 {
            heard(&key, &json!({ "type": "user", "n": n, "message": { "content": output } }));
        }
        let mut answer = ext_ok(&key, "attach", json!({}));
        let (mut got, mut pieces) = (Vec::new(), 1);
        loop {
            got.extend(answer["lines"].as_array().unwrap().iter().map(|line| line["n"].as_u64().unwrap()));
            assert!(size(&answer["lines"]) <= PIECE + 100);
            if answer["more"] != true {
                break;
            }
            answer = ext_ok(&key, "lines", json!({ "from": got.len() }));
            pieces += 1;
        }
        assert_eq!((got, pieces), ((0..7).collect(), 4));
        // One line larger than a piece still goes.
        heard(&key, &json!({ "type": "user", "n": 7, "message": { "content": "x".repeat(PIECE * 2) } }));
        assert_eq!(ext_ok(&key, "lines", json!({ "from": 7 }))["lines"].as_array().unwrap().len(), 1);
    }

    /// The program's end is a status of the session, and a turn it cut short ends with it.
    #[test]
    fn an_ended_program_says_the_session_is_idle_or_failed_before_its_exit() {
        let calls = record(Value::Null);
        let key = started("");
        print(id_of(&calls, "spawn"), &json!({ "type": "system", "subtype": "status", "status": "requesting" }));
        end(&key, Ok(json!({ "code": 1, "stderr": "boom" })));
        let sent = frames(&calls);
        let tail: Vec<(&str, Option<&str>)> = sent[sent.len() - 3..].iter().map(|frame| (frame["type"].as_str().unwrap(), frame["status"].as_str().or(frame["state"].as_str()))).collect();
        assert_eq!(tail, [("turn.done", Some("failed")), ("session.status", Some("error")), ("x.claude.exit", None)]);
    }

    /// A subagent's own lines are frames of its own session, under the call that started it.
    #[test]
    fn a_subagents_lines_are_its_own_frames_under_its_call() {
        let calls = record(Value::Null);
        started("");
        let id = id_of(&calls, "spawn");
        print(id, &json!({ "type": "assistant", "parent_tool_use_id": "call1", "message": { "id": "s1", "content": [{ "type": "text", "text": "inside" }] } }));
        let sent: Vec<Value> = frames(&calls).into_iter().filter(|frame| frame["type"] == "x.claude.subagent").collect();
        assert_eq!((&sent[0]["call"], &sent[0]["frame"]["type"], &sent[0]["frame"]["item"]["text"]), (&json!("call1"), &json!("item.updated"), &json!("inside")));
    }

    /// Lines per second through the main, which now reads each line as well as keeping and sending it: `cargo test --release
    /// -p claude-code --all-features -- --ignored --nocapture lines_per_second`.
    #[test]
    #[ignore]
    fn lines_per_second() {
        let calls = record(Value::Null);
        started("");
        let id = id_of(&calls, "spawn");
        let lines: Vec<Value> = FIXTURES[0].1.lines().filter(|line| !line.trim().is_empty()).map(|line| serde_json::from_str(line).unwrap()).collect();
        let mut count = 0;
        let start = std::time::Instant::now();
        while count < 20_000 {
            for line in &lines {
                print(id, line);
                count += 1;
            }
        }
        let took = start.elapsed().as_secs_f64();
        println!("{count} lines in {took:.3}s: {:.0} lines/s, {} frames sent", count as f64 / took, frames(&calls).len());
    }
}
