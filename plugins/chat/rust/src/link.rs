//! What writes to the Claude Code a chat runs. A chat starts Claude Code through the Claude Code plugin (`claude-code`),
//! whose main runs the program, writes to it and streams each line it prints back as an `x.claude.line` frame of the
//! session the chat follows (docs/session-providers.md). A chat whose Claude Code its own page started, before that
//! plugin existed, takes it over as it always did and runs it to its end (`reattach.rs`); so does a chat in a Wings
//! without the Claude Code plugin.

use std::{cell::RefCell, future::Future, pin::Pin};

use serde_json::{Value, json};
use wings_plugin::{
    host::{self, ProcessInput},
    task,
};

/// The provider that runs Claude Code, as `callProvider` addresses it.
pub const PROVIDER: &str = "claude-code/claude";

type Answer = Pin<Box<dyn Future<Output = Result<Value, String>>>>;

/// The Claude Code a chat writes to.
#[derive(Clone)]
pub enum Input {
    /// One the page itself runs.
    Here(ProcessInput),
    /// One the Claude Code plugin runs, by the session key it answered `start` with.
    Provider(String),
    /// A session of another provider, which streams `wings.session.v1` frames and answers the contract's calls itself
    /// (docs/session-providers.md): the provider (`<plugin>/<id>`) and the session's id.
    Session(String, String),
}

impl From<ProcessInput> for Input {
    fn from(input: ProcessInput) -> Self {
        Input::Here(input)
    }
}

impl Input {
    /// Writes `text`, with its own `\n` per line.
    pub fn write(&self, text: &str) -> Answer {
        match self {
            Input::Here(input) => Box::pin(input.write(text)),
            Input::Provider(key) => Box::pin(ext(key, "write", json!({ "text": text }))),
            // Such a provider takes calls, not Claude Code's lines.
            Input::Session(provider, _) => {
                let said = format!("{provider} takes no Claude Code input");
                Box::pin(async move { Err(said) })
            }
        }
    }

    /// Closes its input, which has Claude Code finish.
    pub fn stop(&self) {
        match self {
            Input::Here(input) => input.stop(),
            Input::Provider(key) => drop(ext(key, "stop", json!({}))),
            Input::Session(provider, session) => drop(host::unfollow_session(provider, session)),
        }
    }

    /// Lets the page write the message `text` later without a click (`ProcessInput::arm`). The Claude Code plugin writes
    /// without a click already, so there is nothing to hold for one it runs.
    pub fn arm(&self, text: Option<&str>, at: f64) -> Answer {
        match self {
            Input::Here(input) => Box::pin(input.arm(text, at)),
            Input::Provider(_) | Input::Session(..) => Box::pin(async { Ok(Value::Null) }),
        }
    }

    /// `arm` by the choice you made for `session` to go on by itself (`ProcessInput::arm_by_choice`).
    pub fn arm_by_choice(&self, session: &str, text: &str, at: f64) -> Answer {
        match self {
            Input::Here(input) => Box::pin(input.arm_by_choice(session, text, at)),
            Input::Provider(_) | Input::Session(..) => Box::pin(async { Ok(Value::Null) }),
        }
    }

    /// Keeps `note` with the program for the page that takes it over, and says the page has what it needs of the first
    /// `heard` lines it heard since it started or took the program over (`ProcessInput::note_session`).
    pub fn note_session(&self, note: &Value, heard: Option<u64>, claude_session: Option<&str>) {
        match self {
            Input::Here(input) => input.note_session(note, heard, claude_session),
            Input::Provider(key) => drop(ext(key, "note", json!({ "note": note, "heard": heard, "claude_session": claude_session }))),
            Input::Session(..) => {}
        }
    }

    /// The provider and session of a provider that answers the contract's calls itself. None for Claude Code.
    pub fn session(&self) -> Option<(&str, &str)> {
        match self {
            Input::Session(provider, session) => Some((provider, session)),
            _ => None,
        }
    }

    /// Calls `method` of the contract on the session of a provider that answers them itself, with `params` and the session.
    pub fn call(&self, method: &str, mut params: Value) -> Option<Answer> {
        let (provider, session) = self.session()?;
        params["session"] = session.into();
        Some(Box::pin(host::call_provider(provider, method, &params)))
    }
}

/// The Claude Code plugin's own call `name` on the session `key`.
fn ext(key: &str, name: &str, mut params: Value) -> impl Future<Output = Result<Value, String>> + use<> {
    params["session"] = key.into();
    params["name"] = name.into();
    host::call_provider(PROVIDER, "ext", &params)
}

/// Whether the Claude Code plugin is installed and on, to run Claude Code for the chat.
pub async fn provider_on() -> bool {
    let listed = host::providers().await.unwrap_or_default();
    listed.as_array().into_iter().flatten().any(|provider| provider["provider"] == PROVIDER)
}

/// The session of the Claude Code plugin the page follows, and the lines of it it hears.
struct Followed {
    run: u32,
    /// The provider that streams it: Claude Code's, or another that sends `wings.session.v1` frames.
    provider: String,
    key: String,
    /// The index of the next line to hear: a line the page already heard (`attach` gave it) comes again as a frame.
    from: u64,
    /// The page took the session over from a page before, and hears your messages Claude Code read as `reattach` does.
    taken_over: bool,
    /// Frames that came before the page knew where to go on from, kept until it does.
    held: Option<Vec<Value>>,
    ended: Option<task::Sender<Result<Value, String>>>,
}

thread_local! {
    static FOLLOWED: RefCell<Option<Followed>> = const { RefCell::new(None) };
    static PROVIDERS: RefCell<Vec<Listed>> = const { RefCell::new(Vec::new()) };
}

/// One session provider Wings lists: its `<plugin>/<id>`, and the name and icon its manifest gives it.
struct Listed {
    key: String,
    name: Option<String>,
    icon: Option<String>,
}

/// Hears the frames of the session the page follows, and which providers are installed. Once, as the page starts.
pub fn listen() {
    host::on_session_frames(|provider, frame| heard(provider, frame));
    host::on_providers(|listed| PROVIDERS.with(|providers| *providers.borrow_mut() = listed_of(listed)));
    task::spawn(async {
        let listed = host::providers().await.unwrap_or_default();
        PROVIDERS.with(|providers| *providers.borrow_mut() = listed_of(&listed));
    });
}

fn listed_of(listed: &Value) -> Vec<Listed> {
    let text = |provider: &Value, key: &str| provider[key].as_str().map(str::to_owned);
    listed
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|provider| Some(Listed { key: text(provider, "provider")?, name: text(provider, "name"), icon: text(provider, "icon") }))
        .collect()
}

/// Whether the provider `provider` (`<plugin>/<id>`) is installed and on, as Wings last listed them.
pub fn installed(provider: &str) -> bool {
    PROVIDERS.with(|providers| providers.borrow().iter().any(|known| known.key == provider))
}

/// What the chat calls the agent it runs, for its words ("Reply to Antigravity…"): Claude for Claude Code's own, else the
/// name the provider's manifest gives, or its plugin's id with a capital until Wings has listed it.
pub fn agent_name(provider: Option<&str>) -> String {
    let Some(provider) = provider else { return "Claude".to_owned() };
    if let Some(name) = PROVIDERS.with(|providers| providers.borrow().iter().find(|known| known.key == provider).and_then(|known| known.name.clone())) {
        return name;
    }
    let plugin = provider.split('/').next().unwrap_or(provider);
    let mut letters = plugin.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

/// The icon the provider's manifest names, if it has one.
pub fn agent_icon(provider: &str) -> Option<String> {
    PROVIDERS.with(|providers| providers.borrow().iter().find(|known| known.key == provider).and_then(|known| known.icon.clone()))
}

/// The provider that runs Google's Antigravity CLI, which a chat can run instead of Claude Code.
pub const ANTIGRAVITY: &str = "antigravity/agy";

fn heard(provider: &str, frame: &Value) {
    let ours = FOLLOWED.with(|followed| {
        let mut followed = followed.borrow_mut();
        let followed = followed.as_mut().filter(|followed| followed.provider == provider && frame["session"] == followed.key.as_str())?;
        if let Some(held) = &mut followed.held {
            held.push(frame.clone());
            return None;
        }
        Some((followed.run, followed.taken_over))
    });
    let Some((run, taken_over)) = ours else { return };
    match frame["type"].as_str() {
        Some("x.claude.line") => {
            let n = frame["n"].as_u64().unwrap_or(0);
            let new = FOLLOWED.with(|followed| {
                let mut followed = followed.borrow_mut();
                let followed = followed.as_mut()?;
                (n >= followed.from).then(|| followed.from = n + 1)
            });
            if new.is_some() {
                hear(run, &frame["line"], taken_over);
            }
        }
        Some("x.claude.exit") => {
            let ended = FOLLOWED.with(|followed| followed.borrow_mut().as_mut().and_then(|followed| followed.ended.take()));
            if let Some(ended) = ended {
                ended.send(match frame["error"].as_str() {
                    Some(error) => Err(error.to_owned()),
                    None => Ok(frame["exit"].clone()),
                });
            }
        }
        // A provider's own frames another chat would know: none here but Claude Code's.
        Some(kind) if kind.starts_with("x.") => {}
        _ => crate::chat::hear_frame(run, frame),
    }
}

fn hear(run: u32, line: &Value, taken_over: bool) {
    let heard = taken_over.then(|| crate::chat::with(|c| crate::reattach::as_heard(&c.session, line))).flatten();
    crate::chat::hear(run, heard.as_ref().unwrap_or(line));
}

/// What the Claude Code plugin answers `attach` of a session whose Claude Code runs.
pub struct Attached {
    pub claude_session: Option<String>,
    pub note: Value,
    /// The lines the page before had what it needed of, which `lines` starts after.
    pub heard: u64,
    pub lines: Vec<Value>,
    pub args: Vec<String>,
}

/// Follows the session `key` and asks what of it the page needs: the lines its Claude Code printed that no page said it
/// had what it needed of. None when it no longer runs. The frames that come meanwhile wait for `go`.
pub async fn attach(key: &str) -> Option<Attached> {
    FOLLOWED.with(|followed| *followed.borrow_mut() = Some(Followed { run: 0, provider: PROVIDER.to_owned(), key: key.to_owned(), from: 0, taken_over: false, held: Some(Vec::new()), ended: None }));
    // Following first, so that a line printed after `attach` answers comes as a frame.
    host::follow_session(PROVIDER, key).await.ok()?;
    let answer = ext(key, "attach", json!({})).await.ok().filter(|answer| answer["running"] == true)?;
    let texts = |value: &Value| value.as_array().into_iter().flatten().filter_map(|text| text.as_str().map(str::to_owned)).collect();
    Some(Attached {
        claude_session: answer["claude_session"].as_str().map(str::to_owned),
        note: answer["note"].clone(),
        heard: answer["heard"].as_u64().unwrap_or(0),
        lines: answer["lines"].as_array().cloned().unwrap_or_default(),
        args: texts(&answer["args"]),
    })
}

/// Hears the session `key` for the start `run`, from line `from` on, with the frames that waited: the end of its Claude
/// Code once it ends.
pub fn go(run: u32, key: &str, from: u64, taken_over: bool) -> impl Future<Output = Result<Value, String>> + use<> {
    let (ended, end) = task::oneshot();
    let held = FOLLOWED.with(|followed| {
        let mut followed = followed.borrow_mut();
        let followed = followed.as_mut().filter(|followed| followed.key == key)?;
        (followed.run, followed.from, followed.taken_over, followed.ended) = (run, from, taken_over, Some(ended));
        followed.held.take()
    });
    let provider = FOLLOWED.with(|followed| followed.borrow().as_ref().map(|followed| followed.provider.clone())).unwrap_or_default();
    held.into_iter().flatten().for_each(|frame| heard(&provider, &frame));
    async move { end.await.unwrap_or_else(|| Err("Claude Code stopped".into())) }
}

/// Starts Claude Code `program` with `flags` beside the chat's own, in `cwd`, reading `opening` first, going on with
/// `resume`, under the account `account` says (`account_params`): the session key the Claude Code plugin runs it as.
pub async fn start(program: &str, flags: &[String], cwd: &str, opening: &str, resume: Option<&str>, account: Value) -> Result<String, String> {
    let params = json!({ "folder": cwd, "program": program, "flags": flags, "input": opening, "resume": resume, "account": account });
    let answer = host::call_provider(PROVIDER, "start", &params).await?;
    answer["session"].as_str().map(str::to_owned).ok_or_else(|| "The Claude Code plugin started no session".into())
}

/// Starts a session of `provider`, one that answers the contract's calls itself, in `folder`, or goes on with `resume`,
/// and follows it for the start `run`: its input, and what ends the following (a later start does).
pub async fn start_session(run: u32, provider: &str, folder: &str, resume: Option<&str>) -> Result<(Input, impl Future<Output = Result<Value, String>> + use<>), String> {
    let follow = |session: &str| {
        FOLLOWED.with(|followed| *followed.borrow_mut() = Some(Followed { run, provider: provider.to_owned(), key: session.to_owned(), from: 0, taken_over: false, held: None, ended: None }));
        host::follow_session(provider, session)
    };
    let session = match resume {
        // Followed first: a provider tells what the session holds as it goes on with it (Antigravity's `session/load`
        // replays the conversation), and the folder lets it load one it doesn't run.
        Some(session) => {
            follow(session).await?;
            host::call_provider(provider, "resume", &json!({ "session": session, "folder": folder })).await?;
            session.to_owned()
        }
        None => {
            let answer = host::call_provider(provider, "start", &json!({ "folder": folder })).await?;
            let session = answer["session"].as_str().ok_or_else(|| format!("{provider} started no session"))?.to_owned();
            follow(&session).await?;
            session
        }
    };
    let (ended, end) = task::oneshot();
    FOLLOWED.with(|followed| followed.borrow_mut().as_mut().map(|followed| followed.ended = Some(ended)));
    Ok((Input::Session(provider.to_owned(), session), async move { end.await.unwrap_or_else(|| Err("The session ended".into())) }))
}

/// The session key of the Claude Code plugin's the chat follows, for the tab to keep.
pub fn key(input: &Option<Input>) -> Option<&str> {
    match input {
        Some(Input::Provider(key)) => Some(key),
        _ => None,
    }
}

/// For tests of a chat that starts Claude Code: Wings' answers with the Claude Code plugin on, and its `start` calls as the
/// spawns they come to.
#[cfg(test)]
pub mod testing {
    use serde_json::{Value, json};

    /// What the fake Wings answers `method` with for the Claude Code plugin, if it is one of its: the plugin is listed,
    /// `start` answers the key `k1` and `attach` that Claude Code runs and printed nothing yet.
    pub fn answer(method: &str, params: &Value) -> Option<Value> {
        match (method, params["method"].as_str(), params["params"]["name"].as_str()) {
            ("providers", ..) => Some(json!([{ "provider": super::PROVIDER, "plugin": "claude-code", "id": "claude", "name": "Claude Code" }])),
            ("callProvider", Some("start"), _) => Some(json!({ "session": "k1" })),
            ("callProvider", Some("ext"), Some("attach")) => Some(json!({ "running": true, "heard": 0, "lines": [], "args": [] })),
            _ => None,
        }
    }

    /// Each `start` among `calls` (method, params) as the spawn it comes to in the Claude Code plugin: `program`, `args`
    /// (its own and the chat's flags), `cwd`, `input` and the `account` params.
    pub fn spawned(calls: &[(String, Value)]) -> Vec<Value> {
        calls
            .iter()
            .filter(|(method, params)| method == "callProvider" && params["method"] == "start")
            .map(|(_, params)| {
                let start = &params["params"];
                let mut args: Vec<Value> = BASE.iter().map(|arg| json!(arg)).collect();
                args.extend(start["flags"].as_array().cloned().unwrap_or_default());
                json!({ "program": start["program"], "args": args, "cwd": start["folder"], "input": start["input"], "account": start["account"] })
            })
            .collect()
    }

    /// The arguments the Claude Code plugin starts every Claude Code with, before the chat's flags.
    const BASE: [&str; 9] = ["-p", "--input-format=stream-json", "--output-format=stream-json", "--verbose", "--include-partial-messages", "--include-hook-events", "--permission-prompt-tool=stdio", "--replay-user-messages", "--prompt-suggestions=true"];
}
