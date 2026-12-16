//! The ACP programs a plugin runs for the chat (`agy acp`, `opencode acp`, ...), one per session, and the provider calls that
//! start, feed and watch them. Each program speaks JSON-RPC over stdio: the client's requests carry ids like `prompt-3`, which
//! tell what an answer is to, and the agent's own requests (permission, questions) are answered with the id it asked under.
//!
//! Through a restart of Wings or of this plugin the program goes on and the next main takes it over (`adopt_left`). Wings
//! keeps what the program printed (this main never says it has heard it) and replays it to the next main, which runs it
//! through a fresh `Mapper` with what the person did in between (`Note::actions`, kept with the program), so it comes to
//! the same frames: those the chat already had (up to the kept `seq`) aren't sent again.

use crate::{
    mapper::{Mapper, iso_ms},
    profile::{Auth, Profile, SignIn},
};
use serde_json::{Value, json};
use std::{cell::{Cell, RefCell}, collections::{HashMap, VecDeque}, rc::Rc};
use wings_plugin::{
    host::{self, Process, ProcessInput, on_provider_call, send_frame},
    session_provider::NoticeLevel,
    task,
};

/// How long a program no chat page follows goes on before it is stopped, as Claude Code's does.
const RELEASE_GRACE_MS: u32 = 60_000;
/// ACP's error for a request that needs a sign-in (`Authentication required`).
const AUTH_REQUIRED: i64 = -32000;
/// How long a sign-in that ends when it is done may take, the most Wings lets a program wait.
const SIGN_IN_WAIT_MS: u32 = 300_000;
/// How long the chat's call may wait for it: Wings fails a provider call that hasn't answered in 60 s.
const CALL_WAIT_MS: u32 = 50_000;

type Waiter = task::Sender<Result<Value, String>>;
type Answer = task::Receiver<Result<Value, String>>;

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
    static PROFILE: Cell<Option<&'static Profile>> = const { Cell::new(None) };
    /// What the newest program said to `initialize`: what the agent offers.
    static AGENT: RefCell<Value> = const { RefCell::new(Value::Null) };
}

fn profile() -> &'static Profile {
    PROFILE.with(Cell::get).expect("start sets the profile")
}

pub fn start(profile: &'static Profile) {
    PROFILE.with(|slot| slot.set(Some(profile)));
    on_provider_call(|method, params| async move { call(&method, &params).await });
    task::spawn(adopt_left());
}

async fn call(method: &str, params: &Value) -> Result<Value, String> {
    let session = params["session"].as_str().unwrap_or_default();
    match method {
        "describe" => Ok(describe()),
        "start" => start_run(params).await,
        "resume" => resume(params).await,
        "fork" => fork(params).await,
        "send" => send(session, params).await,
        "interrupt" => interrupt(session).await,
        "answer" => answer(session, params).await,
        "set" => set(session, params).await,
        "models" => Ok(models()),
        "modes" => Ok(modes()),
        "commands" => Ok(with_run(session, |run| commands(&run.map.commands)).unwrap_or(json!([]))),
        "list_sessions" => list_sessions(params).await,
        "sign_in" => sign_in(params).await,
        "release" => Ok(release(session)),
        other => Err(format!("{}/{} has no {other}", profile().plugin, profile().id)),
    }
}

fn describe() -> Value {
    let profile = profile();
    let agent = AGENT.with(|agent| agent.borrow().clone());
    let offers = |what: &str| agent["agentCapabilities"]["sessionCapabilities"][what].is_object();
    json!({
        "id": profile.id,
        "name": profile.name,
        "icon": profile.icon,
        "version": env!("CARGO_PKG_VERSION"),
        "capabilities": {
            "fork": offers("fork"), "steer": false, "resume": true, "compact": false, "revert": false, "questions": profile.questions,
            "plans": profile.plans, "edit_before_allow": false, "limits": false, "cost": false, "transcript": false,
            "streams_tool_output": false, "turn_ids": "none"
        }
    })
}

fn rpc(id: &str, method: &str, params: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string() + "\n"
}

/// The opening request of every program.
fn initialize() -> String {
    let capabilities = (profile().client_capabilities)();
    rpc("init-1", "initialize", json!({ "protocolVersion": 1, "clientCapabilities": capabilities, "clientInfo": { "name": "wings", "version": env!("CARGO_PKG_VERSION") } }))
}

/// What an error answer says to the person.
fn said(error: &Value) -> String {
    let profile = profile();
    if error["code"].as_i64() == Some(AUTH_REQUIRED) {
        return format!("{} isn't signed in. {}", profile.name, profile.sign_in_hint);
    }
    error["message"].as_str().map_or_else(|| format!("{} failed", profile.name), str::to_owned)
}

fn with_run<T>(session: &str, f: impl FnOnce(&mut Run) -> T) -> Option<T> {
    RUNS.with(|runs| runs.borrow_mut().iter_mut().find(|run| run.map.session == session).map(f))
}

fn with_key<T>(key: &str, f: impl FnOnce(&mut Run) -> T) -> Option<T> {
    RUNS.with(|runs| runs.borrow_mut().iter_mut().find(|run| run.key == key).map(f))
}

fn not_running(session: &str) -> String {
    format!("{} no longer runs session {session}. Open the chat again to go on with it.", profile().name)
}

/// Spawns the program in `folder` writing `opening` first, and waits for the answer to the request `wait`.
fn spawn(folder: &str, map: Mapper, opening: &str, wait: &str) -> (String, Answer) {
    let profile = profile();
    let key = format!("{}-{}-{}", profile.id, host::now() as u64, MINTED.with(|minted| minted.replace(minted.get() + 1) + 1));
    let heard_key = key.clone();
    let process = host::spawn_for_session(None, &key, profile.program, profile.args, folder, opening, move |line| heard(&heard_key, line));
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

/// Starts the program and puts `request` (a `session/new`, `session/load`, `session/fork` or `session/list`) to it, once it
/// has initialised and, for an agent that wants it, authenticated. An agent that needs nothing in between gets all of it at
/// once; the others get each step after the answer to the one before. The answer to `request`.
fn open(folder: &str, map: Mapper, id: &str, method: &str, params: Value) -> (String, Answer) {
    if matches!(profile().auth, Auth::None) {
        return spawn(folder, map, &(initialize() + &rpc(id, method, params)), id);
    }
    let (key, init) = spawn(folder, map, &initialize(), "init-1");
    let (done, answer) = task::oneshot();
    let (steps_key, id, method) = (key.clone(), id.to_owned(), method.to_owned());
    task::spawn(async move { done.send(authenticated(&steps_key, init, &id, &method, params).await) });
    (key, answer)
}

/// The steps after `initialize` for an agent that wants `authenticate` first.
async fn authenticated(key: &str, init: Answer, id: &str, method: &str, params: Value) -> Result<Value, String> {
    let profile = profile();
    let init = init.await.unwrap_or_else(|| Err(format!("{} stopped as it started", profile.name)))?;
    let listed = |method: &str| init["authMethods"].as_array().into_iter().flatten().any(|listed| listed["id"] == method);
    let method_id = match profile.auth {
        Auth::None => None,
        Auth::Method(method) => Some(method),
        Auth::Listed if listed("cached_token") => Some("cached_token"),
        Auth::Listed => init["_meta"]["defaultAuthMethodId"].as_str().filter(|default| *default != "cached_token"),
    };
    if method_id.is_none() && matches!(profile.auth, Auth::Listed) {
        return Err(format!("{} isn't signed in. {}", profile.name, profile.sign_in_hint));
    }
    if let Some(method_id) = method_id {
        let meta = if matches!(profile.auth, Auth::Listed) { json!({ "headless": true }) } else { Value::Null };
        ask(key, "auth-1", "authenticate", json!({ "methodId": method_id, "_meta": meta }))?.await.unwrap_or_else(|| Err(format!("{} stopped as it started", profile.name)))?;
    }
    ask(key, id, method, params)?.await.unwrap_or_else(|| Err(format!("{} stopped as it started", profile.name)))
}

/// Puts a request to the program `key`, which answers on the receiver.
fn ask(key: &str, id: &str, method: &str, params: Value) -> Result<Answer, String> {
    let (waiter, answer) = task::oneshot();
    let input = with_key(key, |run| {
        run.waiters.insert(id.to_owned(), waiter);
        run.input.clone()
    }).ok_or_else(|| format!("{} stopped as it started", profile().name))?;
    drop(input.write(&rpc(id, method, params)));
    Ok(answer)
}

/// Waits for `answer`, and stops the program `key` when it fails.
async fn settled(key: &str, answer: Answer) -> Result<Value, String> {
    let result = answer.await.unwrap_or_else(|| Err(format!("{} stopped as it started", profile().name)));
    if result.is_err() {
        stop(key);
    }
    result
}

fn stop(key: &str) {
    let input = with_key(key, |run| run.input.clone());
    input.inspect(ProcessInput::stop);
}

async fn start_run(params: &Value) -> Result<Value, String> {
    let folder = params["folder"].as_str().filter(|folder| !folder.is_empty()).ok_or("start needs a folder")?;
    new_session(folder, "new-2", "session/new", json!({ "cwd": folder, "mcpServers": [] }), None).await
}

/// A program for a session the agent makes (`session/new`, or `session/fork` from `parent`).
async fn new_session(folder: &str, id: &str, method: &str, params: Value, parent: Option<String>) -> Result<Value, String> {
    let mut map = Mapper::new(profile().name, "", folder);
    map.parent = parent;
    let (key, answer) = open(folder, map, id, method, params);
    let result = settled(&key, answer).await?;
    let session = result["sessionId"].as_str().ok_or_else(|| format!("{} started no session", profile().name))?.to_owned();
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
    let name = profile().name;
    let folder = params["folder"].as_str().filter(|folder| !folder.is_empty()).ok_or_else(|| format!("{name} goes on with a session in its folder, and the chat named none"))?;
    let mut map = Mapper::new(name, session, folder);
    map.start();
    let (key, answer) = open(folder, map, "load-2", "session/load", json!({ "sessionId": session, "cwd": folder, "mcpServers": [] }));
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

/// A new session that goes on from `session` (`session/fork`), in a program of its own.
async fn fork(params: &Value) -> Result<Value, String> {
    let name = profile().name;
    let session = params["session"].as_str().filter(|session| !session.is_empty()).ok_or("fork needs a session")?;
    if params["before"].as_str().is_some() {
        return Err(format!("{name} forks the whole conversation, not up to a message"));
    }
    let folder = params["folder"].as_str().map(str::to_owned).or_else(|| with_run(session, |run| run.map.folder.clone())).filter(|folder| !folder.is_empty()).ok_or_else(|| format!("{name} forks a session in its folder, and the chat named none"))?;
    new_session(&folder, "fork-2", "session/fork", json!({ "sessionId": session, "cwd": folder, "mcpServers": [] }), Some(session.to_owned())).await
}

/// The sessions the agent keeps, from a program started for the question and stopped after it.
async fn list_sessions(params: &Value) -> Result<Value, String> {
    let folder = params["folder"].as_str().filter(|folder| !folder.is_empty()).ok_or("list_sessions needs a folder")?;
    let mut asked = json!({ "cwd": folder });
    if let Some(cursor) = params["cursor"].as_str() {
        asked["cursor"] = cursor.into();
    }
    let (key, answer) = open(folder, Mapper::new(profile().name, "", folder), "list-2", "session/list", asked);
    let result = settled(&key, answer).await;
    stop(&key);
    let result = result?;
    let search = params["search"].as_str().map(str::to_lowercase);
    let limit = params["limit"].as_u64().unwrap_or(50) as usize;
    let sessions: Vec<Value> = result["sessions"].as_array().into_iter().flatten()
        .filter(|listed| search.as_ref().is_none_or(|search| listed["title"].as_str().unwrap_or_default().to_lowercase().contains(search)))
        .take(limit)
        .map(|listed| json!({
            "id": listed["sessionId"],
            "title": listed["title"].as_str().unwrap_or_default(),
            "folder": listed["cwd"].as_str().unwrap_or(folder),
            "updated": listed["updatedAt"].as_str().and_then(iso_ms).unwrap_or(0),
        }))
        .collect();
    let mut out = json!({ "sessions": sessions });
    if let Some(cursor) = result["nextCursor"].as_str() {
        out["cursor"] = cursor.into();
    }
    Ok(out)
}

/// Signs in: `agy acp --login` ends when it is done, so the plugin runs it and waits, for as long as a provider call may
/// (`CALL_WAIT_MS`), then leaves it running and says so; the others are interactive, so they open in a terminal in the chat's
/// folder, which the person sees. When no terminal can open, it says the command to run.
async fn sign_in(params: &Value) -> Result<Value, String> {
    let profile = profile();
    match profile.sign_in {
        SignIn::Exec(args) => {
            // Whichever ends first: the program, or the wait. The program goes on after the wait.
            let (first, finished) = task::oneshot();
            let first = Rc::new(RefCell::new(Some(first)));
            let waited = first.clone();
            task::spawn(async move {
                let out = host::exec_timeout(profile.program, args, SIGN_IN_WAIT_MS).await;
                if let Some(first) = first.borrow_mut().take() {
                    first.send(Some(out));
                }
            });
            task::spawn(async move {
                host::sleep(CALL_WAIT_MS).await;
                if let Some(first) = waited.borrow_mut().take() {
                    first.send(None);
                }
            });
            let Some(out) = finished.await.flatten() else {
                return Ok(json!({ "done": false, "notice": format!("Still signing in to {}. Pick {} again once it is done.", profile.name, profile.name) }));
            };
            let out = out?;
            if out["code"] == 0 {
                return Ok(json!({ "done": true }));
            }
            let last = ["stderr", "stdout"].iter().find_map(|key| out[key].as_str()?.lines().rev().find(|line| !line.trim().is_empty()).map(|line| line.trim().to_owned()));
            Err(last.unwrap_or_else(|| format!("{} didn't finish signing in", profile.name)))
        }
        SignIn::Terminal(args) => {
            let command = format!("{} {}", profile.program, args.join(" "));
            let opened = match params["folder"].as_str().filter(|folder| !folder.is_empty()) {
                Some(folder) => host::call("openPane", json!({ "command": command, "args": [], "cwd": folder, "placement": "tab" })).await.map(drop),
                None => Err("no folder".to_owned()),
            };
            Ok(match opened {
                Ok(()) => json!({ "done": false, "notice": format!("Sign in to {} in the terminal that opened, then pick {} again.", profile.name, profile.name) }),
                Err(_) => json!({ "done": false, "notice": format!("Run `{command}` in a terminal to sign in to {}, then pick {} again.", profile.name, profile.name) }),
            })
        }
    }
}

/// Writes `text` to the program of `session`.
async fn write(session: &str, text: String) -> Result<(), String> {
    let input = with_run(session, |run| run.input.clone()).ok_or_else(|| not_running(session))?;
    input.write(&text).await.map(drop)
}

async fn send(session: &str, params: &Value) -> Result<Value, String> {
    let text = params["text"].as_str().ok_or("send needs text")?.to_owned();
    let files: Vec<String> = params["files"].as_array().into_iter().flatten().filter_map(|file| file.as_str().map(str::to_owned)).collect();
    let pictures: Vec<&Value> = params["pictures"].as_array().into_iter().flatten().collect();
    // An agent may be sent an image block only when its `initialize` said it takes them.
    let takes_pictures = AGENT.with(|agent| agent.borrow()["agentCapabilities"]["promptCapabilities"]["image"] == true);
    if !pictures.is_empty() && !takes_pictures {
        return Err(format!("{} doesn't take pictures", profile().name));
    }
    let ids: Vec<String> = pictures.iter().filter_map(|picture| picture["id"].as_str().map(str::to_owned)).collect();
    let (item, line) = with_run(session, |run| {
        run.map.start();
        // Minted before the note `act` keeps, so the next main goes on from past it.
        let id = run.mint("prompt");
        let item = run.map.sent(&text, &ids);
        run.act(json!({ "do": "sent", "text": text, "pictures": ids }));
        let mut prompt: Vec<Value> = (!text.is_empty() || pictures.is_empty()).then(|| json!({ "type": "text", "text": text })).into_iter().collect();
        prompt.extend(pictures.iter().map(|picture| json!({ "type": "image", "mimeType": picture["media_type"], "data": picture["data"] })));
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
    let (feedback, values) = (params["feedback"].as_str(), params.get("values").filter(|values| !values.is_null()));
    let answer = with_run(session, |run| {
        let answer = run.map.answer(request, option, feedback, values)?;
        run.act(json!({ "do": "answered", "request": request, "option": option, "feedback": feedback, "values": values }));
        Ok::<_, String>(answer)
    }).ok_or_else(|| not_running(session))??;
    flush_session(session);
    write(session, answer.to_string() + "\n").await.map(|_| Value::Null)
}

/// The mode with `session/set_mode` when the agent lists modes, else through its `mode` config option; the model, thinking
/// level and mode of an agent that has config options with `session/set_config_option`, by the option's own id.
async fn set(session: &str, params: &Value) -> Result<Value, String> {
    let name = profile().name;
    let lines = with_run(session, |run| {
        run.map.start();
        let mut lines = String::new();
        if let Some(mode) = params["mode"].as_str() {
            let id = run.mint("mode");
            lines += &match (run.map.modes["availableModes"].is_array(), run.map.option("mode")) {
                (true, _) => rpc(&id, "session/set_mode", json!({ "sessionId": session, "modeId": mode })),
                (false, Some(option)) => rpc(&id, "session/set_config_option", json!({ "sessionId": session, "configId": option["id"], "value": mode })),
                (false, None) => return Err(format!("{name} offers no modes")),
            };
        }
        for (key, category) in [("model", "model"), ("effort", "thought_level")] {
            let Some(value) = params[key].as_str() else { continue };
            let id = run.mint("config");
            lines += &match (run.map.option(category), key) {
                (Some(option), _) => rpc(&id, "session/set_config_option", json!({ "sessionId": session, "configId": option["id"], "value": value })),
                (None, "model") if run.map.models["availableModels"].is_array() => rpc(&id, "session/set_model", json!({ "sessionId": session, "modelId": value })),
                (None, _) => return Err(format!("{name} has no {key} to set")),
            };
        }
        note(run);
        Ok(lines)
    }).ok_or_else(|| not_running(session))??;
    flush_session(session);
    write(session, lines).await.map(|_| Value::Null)
}

/// The choices of a config option, groups opened: `{value, name, description?}`.
fn choices(option: &Value) -> Vec<Value> {
    option["options"].as_array().into_iter().flatten().flat_map(|choice| if choice["options"].is_array() { choices(choice) } else { vec![choice.clone()] }).collect()
}

/// The newest session's mapper, which knows what the agent offered.
fn newest<T>(f: impl FnOnce(&Mapper) -> T) -> Option<T> {
    RUNS.with(|runs| runs.borrow().last().map(|run| f(&run.map)))
}

/// The models and thinking levels the agent offered its newest session, from its config options, else from its `models`.
fn models() -> Value {
    let (model, effort, available) = newest(|map| (map.option("model").cloned().unwrap_or_default(), map.option("thought_level").cloned().unwrap_or_default(), map.models.clone())).unwrap_or_default();
    let efforts: Vec<Value> = choices(&effort).iter().map(|level| level["value"].clone()).collect();
    let listed: Vec<Value> = if model.is_null() {
        available["availableModels"].as_array().into_iter().flatten().map(|choice| {
            json!({ "id": choice["modelId"], "label": choice["name"], "efforts": [], "default": choice["modelId"] == available["currentModelId"] })
        }).collect()
    } else {
        choices(&model).iter().map(|choice| {
            json!({ "id": choice["value"], "label": choice["name"], "efforts": efforts, "default_effort": effort["currentValue"], "default": choice["value"] == model["currentValue"] })
        }).collect()
    };
    Value::Array(listed)
}

/// The modes the agent offered its newest session: its `modes`, else its `mode` config option (OpenCode's agents).
fn modes() -> Value {
    let (modes, option) = newest(|map| (map.modes["availableModes"].clone(), map.option("mode").cloned().unwrap_or_default())).unwrap_or_default();
    let listed: Vec<Value> = if modes.is_array() {
        modes.as_array().into_iter().flatten().map(|mode| json!({ "id": mode["id"], "label": mode["name"], "description": mode["description"] })).collect()
    } else {
        choices(&option).iter().map(|mode| json!({ "id": mode["value"], "label": mode["name"], "description": mode["description"] })).collect()
    };
    Value::Array(listed)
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
            Some("sent") => {
                let pictures: Vec<String> = action["pictures"].as_array().into_iter().flatten().filter_map(|id| id.as_str().map(str::to_owned)).collect();
                drop(self.map.sent(&text("text"), &pictures));
            }
            Some("answered") => drop(self.map.answer(&text("request"), &text("option"), action["feedback"].as_str(), action.get("values").filter(|values| !values.is_null()))),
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
        "models": map.models, "config": map.config, "seq": map.seq.max(run.quiet), "next": run.next, "actions": run.actions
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

fn answer_line(id: &Value, result: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string() + "\n"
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
            (Some(method), id) => match run.map.call(method, &line["id"], &line["params"]) {
                Some(Some(result)) if id.is_some() && !replaying => writes += &answer_line(&line["id"], result),
                Some(_) => {}
                // A client method we didn't offer (no fs or terminal capabilities).
                None if id.is_some() && !replaying => {
                    writes += &(json!({ "jsonrpc": "2.0", "id": line["id"], "error": { "code": -32601, "message": format!("Wings doesn't offer {method}") } }).to_string() + "\n");
                }
                None => {}
            },
            (None, Some(id)) => {
                let answer = match &line["error"] {
                    Value::Null => Ok(line["result"].clone()),
                    error => Err(said(error)),
                };
                if id == "init-1"
                    && let Ok(init) = &answer
                {
                    AGENT.with(|agent| *agent.borrow_mut() = init.clone());
                }
                if id.starts_with("prompt-") {
                    run.map.turn_done(answer.as_ref().map_err(Clone::clone));
                    run.prompting = false;
                    ended_turn = true;
                    if let Some(next) = run.queue.pop_front() {
                        run.prompting = true;
                        run.map.turn_started();
                        writes += &next;
                    }
                } else if id.starts_with("mode-") || id.starts_with("config-") || id.starts_with("model-") {
                    match &answer {
                        Err(error) => run.map.notice(NoticeLevel::Error, error),
                        // The new values of the options come back with the answer.
                        Ok(result) if result["configOptions"].is_array() => run.map.reconfigure(&result["configOptions"]),
                        Ok(_) => {}
                    }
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

/// Takes over the programs a main before this one left, by the note it kept.
async fn adopt_left() {
    let Ok(left) = host::processes().await else { return };
    let profile = profile();
    for left in left {
        let note = &left.note;
        let Some(key) = note["key"].as_str().map(str::to_owned) else { continue };
        if left.program != profile.program || left.args != profile.args {
            continue;
        }
        let text = |field: &str| note[field].as_str().unwrap_or_default().to_owned();
        let mut map = Mapper::new(profile.name, &text("session"), &text("folder"));
        (map.model, map.mode, map.modes, map.models, map.config) = (text("model"), text("mode"), note["modes"].clone(), note["models"].clone(), note["config"].clone());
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
        let name = profile().name;
        let result = ended(&key, process).await;
        let why = match &result {
            Ok(exit) if exit["code"] == 0 => None,
            Ok(exit) => Some(match exit["stderr"].as_str().map(str::trim).filter(|stderr| !stderr.is_empty()) {
                Some(stderr) => format!("{name} stopped: {}", stderr.lines().last().unwrap_or(stderr)),
                None => format!("{name} stopped (exit code {}).", exit["code"]),
            }),
            Err(error) => Some(format!("{name} stopped: {error}")),
        };
        let run = RUNS.with(|runs| {
            let mut runs = runs.borrow_mut();
            let at = runs.iter().position(|run| run.key == key)?;
            Some(runs.remove(at))
        });
        let Some(mut run) = run else { return };
        if why.is_some() || run.map.working() {
            run.map.ended(why.as_deref().unwrap_or(&format!("{name} stopped.")));
        }
        run.map.out.drain(..).for_each(|frame| drop(send_frame(&frame)));
        for (_, waiter) in run.waiters.drain() {
            waiter.send(Err(why.clone().unwrap_or_else(|| format!("{name} stopped."))));
        }
    });
}

#[cfg(not(any(test, feature = "test-support")))]
async fn ended(_key: &str, process: Process) -> Result<Value, String> {
    process.await
}

/// The fake host answers a spawn at once, which would end every program in a test: a test ends one with `testing::end`.
#[cfg(any(test, feature = "test-support"))]
async fn ended(key: &str, process: Process) -> Result<Value, String> {
    drop(process);
    let (end, ended) = task::oneshot();
    testing::ENDS.with(|ends| ends.borrow_mut().insert(key.to_owned(), end));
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

/// What a plugin's tests reach into: its programs, which the fake host never ends by itself.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use super::*;

    type Ends = RefCell<HashMap<String, task::Sender<Result<Value, String>>>>;

    thread_local! {
        pub(super) static ENDS: Ends = RefCell::new(HashMap::new());
    }

    pub async fn call(method: &str, params: &Value) -> Result<Value, String> {
        super::call(method, params).await
    }

    pub async fn adopt_left() {
        super::adopt_left().await;
    }

    pub fn stop_if_released(session: &str, release: u64) {
        super::stop_if_released(session, release);
    }

    pub fn not_running(session: &str) -> String {
        super::not_running(session)
    }

    /// The key of the first program that runs.
    pub fn first_key() -> String {
        RUNS.with(|runs| runs.borrow()[0].key.clone())
    }

    /// The program `key` ends with `result`.
    pub fn end(key: &str, result: Result<Value, String>) {
        ENDS.with(|ends| ends.borrow_mut().remove(key)).unwrap().send(result);
        wings_plugin::task::block_on(async {});
    }

    /// The main that ran them is gone, and with it what watched its programs.
    pub fn forget_runs() {
        let ends = ENDS.with(|ends| std::mem::take(&mut *ends.borrow_mut()));
        std::mem::forget(ends);
        RUNS.with(|runs| runs.borrow_mut().clear());
    }

    /// The profile a test runs under.
    pub fn use_profile(profile: &'static Profile) {
        PROFILE.with(|slot| slot.set(Some(profile)));
    }
}
