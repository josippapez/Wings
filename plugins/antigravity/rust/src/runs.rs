//! The `agy acp` programs this plugin runs for the chat, one per session, and the provider calls that start, feed and
//! watch them. Each program speaks JSON-RPC over stdio: the client's requests carry ids like `prompt-3`, which tell what
//! an answer is to, and the agent's own requests (permission) are answered with the id it asked under.
//!
//! Through a restart of Wings or of this plugin the program goes on and the next main takes it over (`adopt_left`). Wings
//! keeps what the program printed (this main never says it has heard it) and replays it to the next main, which runs it
//! through a fresh `Mapper` with what the person did in between (`Note::actions`, kept with the program), so it comes to
//! the same frames: those the chat already had (up to the kept `seq`) aren't sent again.

use crate::acp::Mapper;
use serde_json::{Value, json};
use std::{cell::{Cell, RefCell}, collections::{HashMap, VecDeque}};
use wings_plugin::{
    host::{self, Process, ProcessInput, on_provider_call, send_frame},
    session_provider::NoticeLevel,
    task,
};

/// How long a program no chat page follows goes on before it is stopped, as Claude Code's does.
const RELEASE_GRACE_MS: u32 = 60_000;
/// ACP's error for a request that needs a sign-in (agy's `Authentication required`).
const AUTH_REQUIRED: i64 = -32000;

type Waiter = task::Sender<Result<Value, String>>;

struct Run {
    /// What the program was spawned under, for Wings and the note.
    key: String,
    input: ProcessInput,
    map: Mapper,
    /// The answers a call waits for, by the request's id.
    waiters: HashMap<String, Waiter>,
    next: u64,
    /// Lines the program printed so far, from its start (with any Wings dropped for room).
    lines: u64,
    /// What the person did, each with `at`, the line count it came after: kept with the program for the next main.
    actions: Vec<Value>,
    /// Taking over a program: the lines still to be replayed, the actions to apply among them, and the last `seq` the chat
    /// had.
    replay: Option<Replay>,
    /// A `session/prompt` waits for its answer; the messages sent meanwhile wait in `queue` as their lines.
    prompting: bool,
    queue: VecDeque<String>,
    released: Option<u64>,
    /// Frames up to this `seq` were sent before this main took the program over.
    quiet: u64,
}

struct Replay {
    left: u64,
    actions: VecDeque<Value>,
}

thread_local! {
    static RUNS: RefCell<Vec<Run>> = const { RefCell::new(Vec::new()) };
    static MINTED: Cell<u64> = const { Cell::new(0) };
}

pub fn start() {
    on_provider_call(|method, params| async move { call(&method, &params).await });
    task::spawn(adopt_left());
}

async fn call(method: &str, params: &Value) -> Result<Value, String> {
    let session = params["session"].as_str().unwrap_or_default();
    match method {
        "describe" => Ok(describe()),
        "start" => start_run(params).await,
        "resume" => resume(params).await,
        "send" => send(session, params).await,
        "interrupt" => interrupt(session).await,
        "answer" => answer(session, params).await,
        "set" => set(session, params).await,
        "models" => Ok(models()),
        "modes" => Ok(modes()),
        "commands" => Ok(with_run(session, |run| commands(&run.map.commands)).unwrap_or(json!([]))),
        "release" => Ok(release(session)),
        other => Err(format!("antigravity/agy has no {other}")),
    }
}

fn describe() -> Value {
    json!({
        "id": "agy",
        "name": "Antigravity",
        "icon": "sparkles",
        "version": env!("CARGO_PKG_VERSION"),
        "capabilities": {
            "fork": false, "steer": false, "resume": true, "compact": false, "revert": false, "questions": false,
            "plans": false, "edit_before_allow": false, "limits": false, "cost": false, "transcript": false,
            "streams_tool_output": false, "turn_ids": "none"
        }
    })
}

fn rpc(id: &str, method: &str, params: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string() + "\n"
}

/// The opening request of every program: no client capabilities, so agy reads, writes and runs with its own tools.
fn initialize() -> String {
    rpc("init-1", "initialize", json!({ "protocolVersion": 1, "clientCapabilities": {}, "clientInfo": { "name": "wings", "version": env!("CARGO_PKG_VERSION") } }))
}

/// What an error answer says to the person.
fn said(error: &Value) -> String {
    if error["code"].as_i64() == Some(AUTH_REQUIRED) {
        return "Antigravity isn't signed in. Run agy in a terminal once to sign in, then try again.".into();
    }
    error["message"].as_str().unwrap_or("Antigravity failed").to_owned()
}

fn with_run<T>(session: &str, f: impl FnOnce(&mut Run) -> T) -> Option<T> {
    RUNS.with(|runs| runs.borrow_mut().iter_mut().find(|run| run.map.session == session).map(f))
}

fn with_key<T>(key: &str, f: impl FnOnce(&mut Run) -> T) -> Option<T> {
    RUNS.with(|runs| runs.borrow_mut().iter_mut().find(|run| run.key == key).map(f))
}

fn not_running(session: &str) -> String {
    format!("Antigravity no longer runs session {session}. Open the chat again to go on with it.")
}

/// Spawns `agy acp` in `folder` writing `opening` first, and waits for the answer to the request `wait`.
fn spawn(folder: &str, map: Mapper, opening: &str, wait: &str) -> (String, task::Receiver<Result<Value, String>>) {
    let key = format!("agy-{}-{}", host::now() as u64, MINTED.with(|minted| minted.replace(minted.get() + 1) + 1));
    let heard_key = key.clone();
    let process = host::spawn_for_session(None, &key, "agy", &["acp"], folder, opening, move |line| heard(&heard_key, line));
    let (waiter, answer) = task::oneshot();
    let run = Run {
        key: key.clone(),
        input: process.input(),
        map,
        waiters: HashMap::from([(wait.to_owned(), waiter)]),
        next: 3,
        lines: 0,
        actions: Vec::new(),
        replay: None,
        prompting: false,
        queue: VecDeque::new(),
        released: None,
        quiet: 0,
    };
    RUNS.with(|runs| runs.borrow_mut().push(run));
    watch(key.clone(), process);
    (key, answer)
}

/// Waits for `answer`, and stops the program `key` when it fails.
async fn settled(key: &str, answer: task::Receiver<Result<Value, String>>) -> Result<Value, String> {
    let result = answer.await.unwrap_or_else(|| Err("Antigravity stopped as it started".into()));
    if result.is_err() {
        let input = with_key(key, |run| run.input.clone());
        input.inspect(ProcessInput::stop);
    }
    result
}

async fn start_run(params: &Value) -> Result<Value, String> {
    let folder = params["folder"].as_str().filter(|folder| !folder.is_empty()).ok_or("start needs a folder")?;
    let opening = initialize() + &rpc("new-2", "session/new", json!({ "cwd": folder, "mcpServers": [] }));
    let (key, answer) = spawn(folder, Mapper::new("", folder), &opening, "new-2");
    let result = settled(&key, answer).await?;
    let session = result["sessionId"].as_str().ok_or("Antigravity started no session")?.to_owned();
    with_key(&key, |run| {
        run.map.session = session.clone();
        run.map.configure(&result);
        note(run);
    });
    // `session.started` waits for the chat's first call on the session: it follows the session only once this answers.
    Ok(json!({ "session": session }))
}

/// Goes on with `session`: a chat that follows it anew is told what it holds, from the program that runs it or from one
/// that loads it (`session/load`, which replays the conversation). The chat follows before it calls this.
async fn resume(params: &Value) -> Result<Value, String> {
    let session = params["session"].as_str().filter(|session| !session.is_empty()).ok_or("resume needs a session")?;
    let told = with_run(session, |run| {
        run.released = None;
        run.map.start();
        run.map.out.clear();
        run.map.replay()
    });
    if let Some(frames) = told {
        frames.iter().for_each(|frame| drop(send_frame(frame)));
        return Ok(json!({ "session": session }));
    }
    let folder = params["folder"].as_str().filter(|folder| !folder.is_empty()).ok_or("Antigravity goes on with a session in its folder, and the chat named none")?;
    let mut map = Mapper::new(session, folder);
    map.start();
    let opening = initialize() + &rpc("load-2", "session/load", json!({ "sessionId": session, "cwd": folder, "mcpServers": [] }));
    let (key, answer) = spawn(folder, map, &opening, "load-2");
    flush(&key);
    let result = settled(&key, answer).await?;
    with_key(&key, |run| {
        run.map.close();
        run.map.configure(&result);
        note(run);
    });
    flush(&key);
    Ok(json!({ "session": session }))
}

/// Writes `text` to the program of `session`.
async fn write(session: &str, text: String) -> Result<(), String> {
    let input = with_run(session, |run| run.input.clone()).ok_or_else(|| not_running(session))?;
    input.write(&text).await.map(drop)
}

async fn send(session: &str, params: &Value) -> Result<Value, String> {
    let text = params["text"].as_str().ok_or("send needs text")?.to_owned();
    let files: Vec<String> = params["files"].as_array().into_iter().flatten().filter_map(|file| file.as_str().map(str::to_owned)).collect();
    let (item, line) = with_run(session, |run| {
        run.map.start();
        // Minted before the note `act` keeps, so the next main goes on from past it.
        let id = run.mint("prompt");
        let item = run.map.sent(&text);
        run.act(json!({ "do": "sent", "text": text }));
        let mut prompt = vec![json!({ "type": "text", "text": text })];
        prompt.extend(files.iter().map(|path| json!({ "type": "resource_link", "uri": format!("file://{path}"), "name": path.rsplit('/').next().unwrap_or(path) })));
        let line = rpc(&id, "session/prompt", json!({ "sessionId": session, "prompt": prompt }));
        let now = match run.prompting {
            true => {
                run.queue.push_back(line);
                None
            }
            false => {
                run.prompting = true;
                Some(line)
            }
        };
        (item, now)
    }).ok_or_else(|| not_running(session))?;
    flush_session(session);
    if let Some(line) = line {
        write(session, line).await?;
    }
    Ok(json!({ "item": item }))
}

async fn interrupt(session: &str) -> Result<Value, String> {
    let answers = with_run(session, |run| {
        run.queue.clear();
        let answers = run.map.cancel();
        run.act(json!({ "do": "cancelled" }));
        answers
    }).ok_or_else(|| not_running(session))?;
    flush_session(session);
    let mut text: String = answers.iter().map(|answer| answer.to_string() + "\n").collect();
    text += &(json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": session } }).to_string() + "\n");
    write(session, text).await.map(|_| Value::Null)
}

async fn answer(session: &str, params: &Value) -> Result<Value, String> {
    let request = params["request"].as_str().ok_or("answer needs a request")?;
    let option = params["option"].as_str().ok_or("answer needs an option")?;
    let answer = with_run(session, |run| {
        let answer = run.map.answer(request, option)?;
        run.act(json!({ "do": "answered", "request": request, "option": option }));
        Ok::<_, String>(answer)
    }).ok_or_else(|| not_running(session))??;
    flush_session(session);
    write(session, answer.to_string() + "\n").await.map(|_| Value::Null)
}

/// The mode with `session/set_mode`, the model and thinking level with `session/set_config_option` (agy's config
/// options `model` and `thought_level`).
async fn set(session: &str, params: &Value) -> Result<Value, String> {
    let lines = with_run(session, |run| {
        run.map.start();
        let mut lines = String::new();
        if let Some(mode) = params["mode"].as_str() {
            let id = run.mint("mode");
            lines += &rpc(&id, "session/set_mode", json!({ "sessionId": session, "modeId": mode }));
        }
        for (key, config) in [("model", "model"), ("effort", "thought_level")] {
            if let Some(value) = params[key].as_str() {
                let id = run.mint("config");
                lines += &rpc(&id, "session/set_config_option", json!({ "sessionId": session, "configId": config, "value": value }));
            }
        }
        note(run);
        lines
    }).ok_or_else(|| not_running(session))?;
    flush_session(session);
    write(session, lines).await.map(|_| Value::Null)
}

/// The models and thinking levels agy offered its newest session, from its config options.
fn models() -> Value {
    let config = RUNS.with(|runs| runs.borrow().last().map(|run| run.map.config.clone())).unwrap_or_default();
    let option = |id: &str| config.as_array().and_then(|options| options.iter().find(|option| option["id"] == id)).cloned().unwrap_or_default();
    let (model, effort) = (option("model"), option("thought_level"));
    let efforts: Vec<Value> = effort["options"].as_array().into_iter().flatten().map(|level| level["value"].clone()).collect();
    let listed = model["options"].as_array().into_iter().flatten().map(|choice| {
        json!({ "id": choice["value"], "label": choice["name"], "efforts": efforts, "default_effort": effort["currentValue"], "default": choice["value"] == model["currentValue"] })
    });
    Value::Array(listed.collect())
}

/// The modes agy offered its newest session (Default, Accept edits, Auto, Plan).
fn modes() -> Value {
    let modes = RUNS.with(|runs| runs.borrow().last().map(|run| run.map.modes["availableModes"].clone())).unwrap_or_default();
    let listed = modes.as_array().into_iter().flatten().map(|mode| json!({ "id": mode["id"], "label": mode["name"], "description": mode["description"] }));
    Value::Array(listed.collect())
}

fn commands(listed: &Value) -> Value {
    let listed = listed.as_array().into_iter().flatten().map(|command| json!({ "name": command["name"], "description": command["description"], "hint": command["input"]["hint"] }));
    Value::Array(listed.collect())
}

impl Run {
    fn mint(&mut self, what: &str) -> String {
        self.next += 1;
        format!("{what}-{}", self.next - 1)
    }

    /// Keeps what the person did (and the mapper took in), at the line it came after, for the next main to do again.
    fn act(&mut self, mut action: Value) {
        action["at"] = self.lines.into();
        self.actions.push(action);
        note(self);
    }

    /// Does again what the person did, in a replay.
    fn apply(&mut self, action: &Value) {
        let text = |key: &str| action[key].as_str().unwrap_or_default().to_owned();
        match action["do"].as_str() {
            Some("sent") => drop(self.map.sent(&text("text"))),
            Some("answered") => drop(self.map.answer(&text("request"), &text("option"))),
            Some("cancelled") => drop(self.map.cancel()),
            _ => {}
        }
    }

    /// Applies the replayed actions that came before the line about to be heard, or all of them once the replay ends.
    fn catch_up(&mut self) {
        let Some(replay) = &mut self.replay else { return };
        let mut due = Vec::new();
        while replay.actions.front().is_some_and(|action| replay.left == 0 || action["at"].as_u64().unwrap_or(0) <= self.lines) {
            due.extend(replay.actions.pop_front());
        }
        if replay.left == 0 {
            self.replay = None;
            self.prompting = self.map.working();
        }
        for action in &due {
            self.apply(action);
        }
    }
}

/// What the next main needs to take the program over.
fn note(run: &Run) {
    let map = &run.map;
    let note = json!({
        "key": run.key, "session": map.session, "folder": map.folder, "model": map.model, "mode": map.mode, "modes": map.modes,
        "config": map.config, "seq": map.seq.max(run.quiet), "next": run.next, "actions": run.actions
    });
    // debt: the actions grow with the session (each message's text); a note holds 1 MB, a long chat's worth.
    run.input.note_session(&note, None, Some(&map.session).filter(|session| !session.is_empty()).map(String::as_str));
}

/// Sends the frames the program `key`'s mapper queued, but those the chat had before this main took it over.
fn flush(key: &str) {
    let frames = with_key(key, |run| {
        let quiet = run.quiet;
        run.map.out.drain(..).filter(|frame| frame["seq"].as_u64().unwrap_or(0) > quiet).collect::<Vec<_>>()
    });
    frames.into_iter().flatten().for_each(|frame| drop(send_frame(&frame)));
}

fn flush_session(session: &str) {
    if let Some(key) = with_run(session, |run| run.key.clone()) {
        flush(&key);
    }
}

/// A line the program printed, or Wings replays.
fn heard(key: &str, line: &Value) {
    let mut wake = None;
    let mut writes = String::new();
    let mut ended_turn = false;
    let known = with_key(key, |run| {
        if let Some(dropped) = line["wingsDropped"].as_u64() {
            run.lines += dropped;
            return;
        }
        run.catch_up();
        run.lines += 1;
        let replaying = run.replay.is_some();
        if let Some(replay) = &mut run.replay {
            replay.left = replay.left.saturating_sub(1);
        }
        let id = line["id"].as_str().map(str::to_owned).or_else(|| line["id"].as_u64().map(|id| id.to_string()));
        match (line["method"].as_str(), id) {
            (Some("session/update"), _) => run.map.update(&line["params"]["update"]),
            (Some("session/request_permission"), Some(_)) => run.map.permission(&line["id"], &line["params"]),
            // A client method we didn't offer (no fs or terminal capabilities).
            (Some(method), Some(_)) if !replaying => {
                writes += &(json!({ "jsonrpc": "2.0", "id": line["id"], "error": { "code": -32601, "message": format!("Wings doesn't offer {method}") } }).to_string() + "\n");
            }
            (None, Some(id)) => {
                let answer = match &line["error"] {
                    Value::Null => Ok(line["result"].clone()),
                    error => Err(said(error)),
                };
                if id.starts_with("prompt-") {
                    run.map.turn_done(answer.as_ref().map_err(Clone::clone));
                    run.prompting = false;
                    ended_turn = true;
                    if let Some(next) = run.queue.pop_front() {
                        run.prompting = true;
                        run.map.turn_started();
                        writes += &next;
                    }
                } else if let Err(error) = &answer
                    && (id.starts_with("mode-") || id.starts_with("config-"))
                {
                    run.map.notice(NoticeLevel::Error, error);
                }
                wake = run.waiters.remove(&id).map(|waiter| (waiter, answer));
            }
            _ => {}
        }
        run.catch_up();
        if ended_turn && !replaying {
            note(run);
        }
    });
    if known.is_none() {
        return;
    }
    flush(key);
    if let Some((waiter, answer)) = wake {
        waiter.send(answer);
    }
    if !writes.is_empty() {
        let input = with_key(key, |run| run.input.clone());
        input.inspect(|input| drop(input.write(&writes)));
    }
}

/// Takes over the `agy acp` programs a main before this one left, by the note it kept.
async fn adopt_left() {
    let Ok(left) = host::processes().await else { return };
    for left in left {
        let note = &left.note;
        let Some(key) = note["key"].as_str().map(str::to_owned) else { continue };
        if left.program != "agy" || left.args != ["acp"] {
            continue;
        }
        let text = |field: &str| note[field].as_str().unwrap_or_default().to_owned();
        let mut map = Mapper::new(&text("session"), &text("folder"));
        (map.model, map.mode, map.modes, map.config) = (text("model"), text("mode"), note["modes"].clone(), note["config"].clone());
        let heard_key = key.clone();
        let process = host::adopt(&left.id, move |line| heard(&heard_key, line));
        let actions: VecDeque<Value> = note["actions"].as_array().cloned().unwrap_or_default().into();
        let mut run = Run {
            key: key.clone(),
            input: process.input(),
            map,
            waiters: HashMap::new(),
            next: note["next"].as_u64().unwrap_or(3),
            lines: 0,
            actions: actions.iter().cloned().collect(),
            replay: Some(Replay { left: left.kept, actions }),
            prompting: false,
            queue: VecDeque::new(),
            released: None,
            quiet: note["seq"].as_u64().unwrap_or(0),
        };
        // The chat already knows the session; what the replay sends past `quiet` is what it missed.
        run.map.start();
        run.catch_up();
        RUNS.with(|runs| runs.borrow_mut().push(run));
        flush(&key);
        watch(key, process);
    }
}

/// Tells the chat how the program ended, and forgets it.
fn watch(key: String, process: Process) {
    task::spawn(async move {
        let result = ended(&key, process).await;
        let why = match &result {
            Ok(exit) if exit["code"] == 0 => None,
            Ok(exit) => Some(match exit["stderr"].as_str().map(str::trim).filter(|stderr| !stderr.is_empty()) {
                Some(stderr) => format!("Antigravity stopped: {}", stderr.lines().last().unwrap_or(stderr)),
                None => format!("Antigravity stopped (exit code {}).", exit["code"]),
            }),
            Err(error) => Some(format!("Antigravity stopped: {error}")),
        };
        let run = RUNS.with(|runs| {
            let mut runs = runs.borrow_mut();
            let at = runs.iter().position(|run| run.key == key)?;
            Some(runs.remove(at))
        });
        let Some(mut run) = run else { return };
        if why.is_some() || run.map.working() {
            run.map.ended(why.as_deref().unwrap_or("Antigravity stopped."));
        }
        run.map.out.drain(..).for_each(|frame| drop(send_frame(&frame)));
        for (_, waiter) in run.waiters.drain() {
            waiter.send(Err(why.clone().unwrap_or_else(|| "Antigravity stopped.".into())));
        }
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

/// Wings says no chat page follows `session` any more: its tab closed. The program stops after `RELEASE_GRACE_MS` unless
/// a page goes on with it meanwhile.
fn release(session: &str) -> Value {
    let Some(release) = with_run(session, |run| {
        let release = run.released.map_or(0, |n| n + 1);
        run.released = Some(release);
        release
    }) else {
        return Value::Null;
    };
    let session = session.to_owned();
    task::spawn(async move {
        host::sleep(RELEASE_GRACE_MS).await;
        stop_if_released(&session, release);
    });
    Value::Null
}

fn stop_if_released(session: &str, release: u64) {
    let input = with_run(session, |run| (run.released == Some(release)).then(|| run.input.clone())).flatten();
    input.inspect(ProcessInput::stop);
}

#[cfg(test)]
#[path = "runs_tests.rs"]
mod tests;
