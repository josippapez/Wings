//! What a plugin's scripts, pictures and logs do on a Chromium page, over the page's own DevTools channel (`devtools`),
//! by WebKit's rules (`web::guard`, `mac.rs`): the plugin's helper runs in a world of its own (`PLUGIN_WORLD`), an agent's
//! script in the page's own world only where the guard lets it, a picture has the secret fields painted over, and the
//! logs are the main frame's console and requests, never a site's signed in with imported cookies.
//!
//! Real input (`input`) and the page's requests (`network`, kept by `net` from the moment the page lives) are read and
//! acted on under the same rules as a script: not on a site signed in with imported cookies, and no input or response body
//! on a page that shows a secret field. What the page is told it shows on (`emulate`) and the CSS rules of an element
//! (`styles`) follow a script's rules in the plugin's world: they read and type nothing a field holds. A PDF of the page
//! (`pdf`) is a picture that can't have a field painted over, so a page that showed one isn't printed. A fake response
//! (`mock`) is only ever data the page's scripts asked for, never a script, style sheet or page of the agent's that would
//! run in the page's own world, and only on the site it was set on, never on a page that showed one either. A logpoint
//! (`logpoints`) is an agent's script in the page's own world each time it is hit, so it is set only in a document checked as
//! for one, and Wings takes it off once the page may not have it (`hold_logpoints`). A memory snapshot (`memory`) is of all
//! its process holds, so none is taken of a page that showed a secret field, and no text is kept of any (`web::heap`).
//!
//! The guard's watch runs in Wings' own world of every frame as it starts (`Page.addScriptToEvaluateOnNewDocument`),
//! the frames of other sites too, each in a process of its own that the page's session attaches to before it runs
//! (`Target.setAutoAttach`), and tells a binding only that world has (`Runtime.addBinding` by its name). Each script
//! runs in the context of the document it was meant for (`uniqueContextId`): one that went with its document fails
//! rather than run in the next one.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use base64::Engine;
use serde_json::{Map, Value, json};

use super::{
    devtools::{Channel, Incoming},
    emulate, input, logpoint, mock, net,
    page::{Shared, weak_of},
    styles,
};
use crate::{
    page::tree::{WebFile, WebInput, WebMemory, WebNetwork, WebPdf, WebRecord, WebShot},
    web::{
        diff, guard::{self, FUNCTIONS, WATCH_FUNCTION, WORLD},
        heap,
        mac::{LOGS_KEPT, MOVED_ON},
        policy::{self, Files},
        record::Recording,
        views::Heard,
    },
};

/// The plugin's own world, where its helper runs: it sees the page's document and none of its scripts.
pub const PLUGIN_WORLD: &str = "wings-plugin";
/// The bindings Wings' world and the page's tell.
const GUARD_BINDING: &str = "wingsGuard";

/// What a script returned that isn't JSON, as WebKit says it (`mac::json_of`).
const NOT_JSON: &str = "The script returned something that isn't JSON: return plain values, arrays and objects";
/// What Chromium answers a script that was still running when the page went to a new document or closed, word for word
/// (`content/browser/devtools/devtools_session.cc`), often before Wings hears of the new document.
const TARGET_CLOSED: &str = "Inspected target navigated or closed";

/// A page's side of the agent's commands.
#[derive(Default)]
pub struct Agent {
    channel: RefCell<Option<Rc<Channel>>>,
    /// The channel was readied whole (`setup`): without that, nothing reads or acts on the page.
    guarded: Cell<bool>,
    contexts: RefCell<Contexts>,
    /// The secret fields its documents showed, by `Contexts::doc`.
    seen: guard::Seen,
    /// The main frame's recent console lines and uncaught exceptions (`net::console_line`), the newest last.
    logs: RefCell<VecDeque<Value>>,
    /// Its recent requests, which a thread of their own fills (`net::feed`).
    net: net::Log,
    /// The page's recording, running or ended and not yet asked about (`record`).
    recording: RefCell<Option<Recording>>,
    /// Its frames waiting for a check of the page that began after them (`Held`).
    held: RefCell<Held>,
    /// Its pictures and changes of what it is told it shows on: two pictures at once came out wrong, and left the page
    /// shown at one's place for good, where what is painted over was elsewhere (measured in 158).
    pictures: Rc<Turns>,
    /// The picture under way.
    shooting: RefCell<Option<Rc<Shooting>>>,
    /// The `emulate` settings in force, and the identifier of the fake place's script among them, which goes before
    /// another comes (`emulate::requests`).
    emulated: RefCell<Map<String, Value>>,
    place_script: RefCell<Option<String>>,
    /// The fake responses in force (`mock`), and the site they answer on, and how many lists were set.
    mocks: RefCell<mock::Mocks>,
    mock_lists: Cell<u64>,
    /// The logpoints in force (`logpoints`), how many lists were set, and how often they were taken off, which ends what was
    /// setting some.
    logpoints: RefCell<logpoint::Points>,
    logpoint_lists: Cell<u64>,
    logpoints_off: Cell<u64>,
    /// Its `logpoints` lists, and its documents' checks for them, one at a time in the order they came.
    setting_logpoints: Rc<Turns>,
    /// Chromium's debugger was ever on for the page, and is on for logpoints now.
    debugged: Cell<bool>,
    debugger_on: Cell<bool>,
    /// The memory snapshot being taken.
    heap: RefCell<Option<Rc<heap::Taking>>>,
    /// Its `styles` commands: each turns the page's `DOM` and `CSS` domains on, which forget the other's element.
    reading: Rc<Turns>,
    /// The style sheets the one under way heard of.
    sheets: RefCell<styles::Sheets>,
}

/// Work that goes wrong when two of it overlap: one at a time, in the order asked.
#[derive(Default)]
struct Turns {
    busy: Cell<bool>,
    waiting: RefCell<VecDeque<Box<dyn FnOnce(Turn)>>>,
}

/// The turn of the work under way: the next begins once it is dropped.
struct Turn(Rc<Turns>);

impl Turns {
    fn take(self: &Rc<Self>, work: impl FnOnce(Turn) + 'static) {
        if self.busy.replace(true) {
            return self.waiting.borrow_mut().push_back(Box::new(work));
        }
        work(Turn(self.clone()));
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let next = self.0.waiting.borrow_mut().pop_front();
        match next {
            Some(work) => work(Turn(self.0.clone())),
            None => self.0.busy.set(false),
        }
    }
}

/// A recording's frames, held until a check of the page that began after each found no password or card field: only then
/// is a frame written, so a page that showed one is never in the video. Frames were written until a check ran, and none ran
/// in a page the recording went on to, which recorded a sign-in page's card field.
#[derive(Default)]
struct Held {
    /// When each came, its time in the video, and its picture, the oldest first.
    frames: VecDeque<(Instant, f64, Vec<u8>)>,
    checking: bool,
    last_check: Option<Instant>,
}

impl Held {
    /// Holds a frame that came `at`, the oldest going past `HELD_MOST`.
    fn hold(&mut self, at: Instant, at_ms: f64, jpeg: Vec<u8>) {
        self.frames.push_back((at, at_ms, jpeg));
        while self.frames.len() > HELD_MOST {
            self.frames.pop_front();
        }
    }

    /// The frames that came before a check that began `began` and found no secret field, to write; later ones wait.
    fn cleared_by(&mut self, began: Instant) -> Vec<(f64, Vec<u8>)> {
        let mut cleared = Vec::new();
        while let Some((_, at_ms, jpeg)) = self.frames.pop_front_if(|(came, _, _)| *came <= began) {
            cleared.push((at_ms, jpeg));
        }
        cleared
    }

    /// Drops the frames that came before a check that began `began` and couldn't clear them (the page moved).
    fn drop_before(&mut self, began: Instant) {
        self.frames.retain(|(came, _, _)| *came > began);
    }
}

/// How often a recording's page is checked for a password or card field, at most.
const HELD_CHECK_EVERY: Duration = Duration::from_millis(200);
/// The most frames held for a check: older ones go, unwritten.
const HELD_MOST: usize = 120;

impl Agent {
    /// The page closed: a recording of it ends, and its file is kept.
    pub fn page_closed(&self) {
        if let Some(recording) = self.recording.take() {
            recording.end("the page closed");
        }
        self.heap.take();
    }

    fn channel(&self) -> Option<Rc<Channel>> {
        self.channel.borrow().clone().filter(|_| self.guarded.get())
    }

    /// A new document came: its logs start empty.
    pub fn clear_logs(&self) {
        self.logs.borrow_mut().clear();
    }

    /// What a debug build's checks read of it (`debug`).
    #[cfg(debug_assertions)]
    pub fn describe(&self) -> String {
        let contexts = self.contexts.borrow();
        let main: Vec<String> = [Some(PLUGIN_WORLD), Some(WORLD), None].iter().map(|world| format!("{world:?}={}", contexts.of_main(*world).is_some())).collect();
        format!(
            "guarded {}, doc {}, main frame {:?}, contexts {}, main's {}, secret seen {}, logs {}",
            self.guarded.get(),
            contexts.doc,
            contexts.main_frame,
            contexts.all.len(),
            main.join(" "),
            self.seen.secret(contexts.doc),
            self.logs.borrow().len()
        )
    }
}

/// One JavaScript context of the page or of a frame of another site, as `Runtime.executionContextCreated` described it.
#[derive(Clone, Debug, PartialEq)]
pub struct Context {
    /// `uniqueId`: unique in all of Chromium, so a script sent to it never runs in another.
    pub unique: String,
    /// Its world's name, empty for the page's own.
    pub name: String,
    pub frame: String,
    /// The frame's own world.
    pub default: bool,
    pub origin: String,
    /// The main frame's document it came with (`Contexts::doc`).
    pub doc: u64,
    /// Which of those told of it was.
    told: u64,
}

/// The contexts alive now, by their session (none for the page's own) and id.
#[derive(Default)]
pub struct Contexts {
    all: HashMap<(Option<String>, i64), Context>,
    main_frame: Option<String>,
    /// Counts the main frame's documents, by the contexts of its own world each one made: the guard keeps what each
    /// showed by it. It comes over the same channel as what the document's scripts tell, in order.
    doc: u64,
    /// How many contexts were told of, and which came first after the main frame's document had gone, until its next is there.
    told: u64,
    gone: Option<u64>,
}

impl Contexts {
    pub fn doc(&self) -> u64 {
        self.doc
    }

    fn is_main(&self, session: Option<&str>, frame: &str) -> bool {
        session.is_none() && self.main_frame.as_deref() == Some(frame)
    }

    /// The main frame is `frame`: the document there now is a new one to the guard.
    pub fn main_frame_is(&mut self, frame: String) {
        self.doc += 1;
        let doc = self.doc;
        for ((session, _), context) in &mut self.all {
            if session.is_none() && context.frame == frame {
                context.doc = doc;
            }
        }
        self.main_frame = Some(frame);
    }

    /// A context was made, from its description: whether it is the main frame's, of a document that came back as it was.
    pub fn created(&mut self, session: Option<&str>, context: &Value) -> bool {
        let (Some(id), Some(unique)) = (context["id"].as_i64(), context["uniqueId"].as_str()) else { return false };
        let mut kept = false;
        let frame = context["auxData"]["frameId"].as_str().unwrap_or_default().to_owned();
        let default = context["auxData"]["isDefault"] == true;
        if default && self.is_main(session, &frame) {
            self.doc += 1;
            // Of a document that comes back as it was (Back) the other worlds are told before its own: those that came once
            // the one before had gone are its own, which no tool could reach until it loaded again.
            if let Some(gone) = self.gone.take() {
                let doc = self.doc;
                for context in self.all.values_mut().filter(|context| context.told >= gone && context.frame == frame) {
                    context.doc = doc;
                    kept = true;
                }
            }
        }
        self.told += 1;
        let context = Context {
            unique: unique.to_owned(),
            name: context["name"].as_str().unwrap_or_default().to_owned(),
            frame,
            default,
            origin: context["origin"].as_str().unwrap_or_default().to_owned(),
            doc: self.doc,
            told: self.told,
        };
        self.all.insert((session.map(str::to_owned), id), context);
        kept
    }

    pub fn destroyed(&mut self, session: Option<&str>, id: i64) {
        if self.all.remove(&(session.map(str::to_owned), id)).is_some_and(|context| context.default && self.is_main(session, &context.frame)) {
            self.gone = Some(self.told + 1);
        }
    }

    /// Every context of `session` went (`Runtime.executionContextsCleared`), or the session itself.
    pub fn cleared(&mut self, session: Option<&str>) {
        if session.is_none() {
            self.gone = Some(self.told + 1);
        }
        self.all.retain(|(of, _), _| of.as_deref() != session);
    }

    pub fn get(&self, session: Option<&str>, id: i64) -> Option<&Context> {
        self.all.get(&(session.map(str::to_owned), id))
    }

    /// The main frame's context of `world` (its own for none) in the document there now. An extension's content scripts
    /// run in worlds of their own too, named by the extension, which may be any name: those are never Wings'.
    pub fn of_main(&self, world: Option<&str>) -> Option<&Context> {
        self.all.iter().find_map(|((session, _), context)| {
            let wanted = match world {
                None => context.default,
                Some(name) => !context.default && context.name == name && !context.origin.starts_with("chrome-extension://"),
            };
            (wanted && context.doc == self.doc && self.is_main(session.as_deref(), &context.frame)).then_some(context)
        })
    }

    /// Whether `context` of `session` is in a frame of the page rather than its main frame, or isn't known: a frame of
    /// another site runs in a session of its own.
    fn in_frame(&self, session: Option<&str>, context: Option<&Context>) -> bool {
        context.is_none_or(|context| !self.is_main(session, &context.frame))
    }
}

/// `script`, the body of an async function, as an expression `Runtime.evaluate` runs: called at once, it answers what the
/// body returns.
pub fn expression(script: &str) -> String {
    format!("(async function () {{\n{script}\n}})()")
}

/// An agent's `script` for the page's own world: the check runs again first, in front of the function and outside it,
/// so a field that came after Wings' check refuses it too, whatever the script holds (`guard::checked_again`).
pub fn in_page(script: &str) -> String {
    guard::checked_again(&expression(script))
}

/// The check, which also answers where a picture shows what it found: how wide the page's viewport is in CSS pixels, how
/// many of the screen's pixels one is, how far the document is scrolled, and which part of the viewport shows, how much
/// larger, when a pinch or the page's `<meta name=viewport>` zooms it.
pub fn check() -> String {
    expression(&format!(
        "{FUNCTIONS}\nconst found = wingsScan(document);\nconst view = visualViewport;\nfound.width = innerWidth;\nfound.ratio = devicePixelRatio;\nfound.scroll = [scrollX, scrollY];\nfound.view = [view.offsetLeft, view.offsetTop, view.width, view.scale];\nreturn found;"
    ))
}

/// What every frame runs in Wings' world as it starts: the watch, telling the binding only that world has.
pub fn watch() -> String {
    format!(
        "(() => {{\nconst webkit = {{ messageHandlers: {{ {GUARD_BINDING}: {{ postMessage: () => globalThis.{GUARD_BINDING}(\"1\") }} }} }};\n{FUNCTIONS}\n{WATCH_FUNCTION}\n}})();"
    )
}

/// What readies a page's session, in order, before it loads anything: the main frame's id first, so the contexts that
/// come next are known by it. Chromium runs a new document's scripts in the page's own world only for a session that
/// enabled `Page` (measured in 156: the log script never ran without it).
pub fn setup() -> Vec<(&'static str, Value)> {
    vec![
        ("Page.getFrameTree", json!({})),
        ("Page.enable", json!({})),
        ("Runtime.enable", json!({})),
        // On for as long as the page lives, with the bodies it keeps for `Network.getResponseBody` bounded.
        ("Network.enable", json!({ "maxTotalBufferSize": net::BUFFER_TOTAL, "maxResourceBufferSize": net::BUFFER_ONE })),
        ("Runtime.addBinding", json!({ "name": GUARD_BINDING, "executionContextName": WORLD })),
        ("Page.addScriptToEvaluateOnNewDocument", json!({ "source": watch(), "worldName": WORLD, "runImmediately": true })),
        ("Page.addScriptToEvaluateOnNewDocument", json!({ "source": format!("//# sourceURL={PLUGIN_WORLD}"), "worldName": PLUGIN_WORLD, "runImmediately": true })),
        ("Target.setAutoAttach", auto_attach()),
    ]
}

/// A window a page opens (`window.open`, a link to a new one) waits for a debugger before it runs, which nothing attached
/// to it lets go: the opener's `window.open` never returned and the window never loaded until this did (measured in
/// Chromium 158, where Wings' sessions auto-attach to workers and frames with `waitForDebuggerOnStart`). Its own channel
/// sends it once the watch is in, so its first page is watched too.
pub fn popup_waits() -> (&'static str, Value) {
    ("Runtime.runIfWaitingForDebugger", json!({}))
}

/// What readies a frame of another site, waiting to start, before it runs: the watch, and the same for its own frames.
/// `Runtime.runIfWaitingForDebugger` follows, whatever these answer.
pub fn frame_setup() -> Vec<(&'static str, Value)> {
    vec![
        ("Page.enable", json!({})),
        ("Runtime.enable", json!({})),
        ("Runtime.addBinding", json!({ "name": GUARD_BINDING, "executionContextName": WORLD })),
        ("Page.addScriptToEvaluateOnNewDocument", json!({ "source": watch(), "worldName": WORLD, "runImmediately": true })),
        ("Target.setAutoAttach", auto_attach()),
    ]
}

/// Frames of other sites are attached to as they come, and wait to start until they are readied. Workers are attached to
/// as well, only to be let go (`attached`): the filter doesn't keep a worker from waiting for a debugger, only from being
/// told of, and Cloudflare's check never finished on the workers it starts in its frame (measured in Chromium 158).
fn auto_attach() -> Value {
    json!({ "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true, "filter": [{ "type": "iframe" }, { "type": "worker" }, { "exclude": true }] })
}

/// `Runtime.evaluate` of `expression` in the context `unique`, waiting for its promise and answering its value.
fn evaluate(expression: &str, unique: &str) -> Value {
    json!({ "expression": expression, "uniqueContextId": unique, "awaitPromise": true, "returnByValue": true })
}

/// What `Runtime.evaluate` answered, as a script's answer: its value as JSON, `null` for none, or why it failed.
pub fn value_of(answer: Result<Value, String>) -> Result<Value, String> {
    let answer = answer.map_err(|why| if why == TARGET_CLOSED { MOVED_ON.to_owned() } else { why })?;
    if let Some(details) = answer.get("exceptionDetails") {
        return Err(exception_text(details));
    }
    let result = &answer["result"];
    if result.get("unserializableValue").is_some() {
        return Err(NOT_JSON.into());
    }
    match (result["type"].as_str(), result["subtype"].as_str()) {
        (Some("undefined"), _) => Ok(Value::Null),
        (Some("string" | "number" | "boolean"), _) | (Some("object"), None | Some("array" | "null")) => Ok(result.get("value").cloned().unwrap_or(Value::Null)),
        _ => Err(NOT_JSON.into()),
    }
}

/// Why a script threw: its error's message, or what it threw.
fn exception_text(details: &Value) -> String {
    let exception = &details["exception"];
    if let Some(thrown) = exception["value"].as_str() {
        return thrown.to_owned();
    }
    // An error's description is its name, message and stack: the first line, without the plain `Error: `.
    if let Some(description) = exception["description"].as_str() {
        let line = description.lines().next().unwrap_or_default();
        return line.strip_prefix("Error: ").unwrap_or(line).to_owned();
    }
    details["text"].as_str().unwrap_or("The script threw").to_owned()
}

/// Opens `page`'s channel on `browser` and readies it (`setup`); `done` hears whether all of it took.
pub fn open(page: &Shared, browser: &cef::Browser, done: impl FnOnce(Result<(), String>) + 'static) {
    let Some(channel) = Channel::open(browser, weak_of(page)) else { return done(Err("Chromium's DevTools didn't open".into())) };
    let channel = Rc::new(channel);
    page.agent.channel.replace(Some(channel.clone()));
    let mut steps = setup();
    if page.is_popup() {
        steps.push(popup_waits());
    }
    let left = Rc::new(Cell::new(steps.len()));
    let failed: Rc<RefCell<Option<String>>> = Rc::default();
    let done: Rc<RefCell<Option<Box<dyn FnOnce(Result<(), String>)>>>> = Rc::new(RefCell::new(Some(Box::new(done))));
    for (method, params) in steps {
        let (left, failed, done, weak) = (left.clone(), failed.clone(), done.clone(), weak_of(page));
        channel.ask(None, method, params, move |answer| {
            match &answer {
                Ok(tree) if method == "Page.getFrameTree" => match (tree["frameTree"]["frame"]["id"].as_str(), weak.upgrade()) {
                    (Some(frame), Some(page)) => page.agent.contexts.borrow_mut().main_frame_is(frame.to_owned()),
                    _ => *failed.borrow_mut() = Some("no main frame".into()),
                },
                Ok(_) => {}
                Err(why) => *failed.borrow_mut() = Some(format!("{method}: {why}")),
            }
            left.set(left.get() - 1);
            if left.get() == 0 {
                let result = failed.borrow_mut().take().map_or(Ok(()), Err);
                if let Some(page) = weak.upgrade() {
                    page.agent.guarded.set(result.is_ok());
                }
                if let Some(done) = done.borrow_mut().take() {
                    done(result);
                }
            }
        });
    }
}

/// What the page's channel heard.
pub fn heard(page: &Shared, incoming: Incoming) {
    let session = match &incoming {
        Incoming::Answer { .. } => None,
        Incoming::Event { session, .. } => session.clone(),
    };
    let session = session.as_deref();
    match incoming {
        Incoming::Answer { id, result } => {
            let channel = page.agent.channel.borrow().clone();
            if let Some(channel) = channel {
                channel.answered(id, result);
            }
        }
        Incoming::Event { method, params, .. } => match method.as_str() {
            "Runtime.executionContextCreated" => {
                let before = page.agent.contexts.borrow().doc();
                let kept = page.agent.contexts.borrow_mut().created(session, &params["context"]);
                if kept {
                    page.agent.seen.again(page.agent.contexts.borrow().doc());
                }
                if page.agent.contexts.borrow().doc() != before {
                    interrupted(page);
                    page.agent.logpoints.borrow_mut().new_document();
                    if let Some(taking) = page.agent.heap.take() {
                        taking.end(Err(MOVED_ON.into()));
                    }
                }
                hold_logpoints(page);
                if params["context"]["name"] == WORLD {
                    rearm(page);
                }
            }
            "Runtime.executionContextDestroyed" => {
                if let Some(id) = params["executionContextId"].as_i64() {
                    page.agent.contexts.borrow_mut().destroyed(session, id);
                }
            }
            "Runtime.executionContextsCleared" => page.agent.contexts.borrow_mut().cleared(session),
            "Runtime.bindingCalled" => bound(page, session, &params),
            "Runtime.consoleAPICalled" => console(page, session, &params, net::console_line),
            "Runtime.exceptionThrown" => console(page, session, &params, net::exception_line),
            "Page.screencastFrame" => screencast_frame(page, session, &params),
            "Fetch.requestPaused" => paused(page, session, &params),
            "Debugger.scriptParsed" => script_parsed(page, session, &params),
            // Nothing of a logpoint's pauses the page (`logpoints`), but V8 pauses one about to run out of memory. A pause told
            // of while the debugger is turned on is the person's, in their inspector.
            "Debugger.paused" if page.agent.debugger_on.get() => {
                if let Some(channel) = page.agent.channel.borrow().clone() {
                    channel.ask(session, "Debugger.resume", json!({}), |_| {});
                }
            }
            "CSS.styleSheetAdded" => {
                if let Some((id, sheet)) = styles::sheet(&params["header"]).filter(|_| session.is_none()) {
                    page.agent.sheets.borrow_mut().insert(id, sheet);
                }
            }
            // On a turn of its own: Chromium tells of a frame waiting to start before it can hear that it may, so a
            // `Runtime.runIfWaitingForDebugger` sent while it tells is lost and the frame never loads (measured in 156).
            "Target.attachedToTarget" => {
                let weak = weak_of(page);
                super::next_turn(move || {
                    if let Some(page) = weak.upgrade() {
                        attached(&page, &params);
                    }
                });
            }
            "Target.detachedFromTarget" => {
                if let Some(gone) = params["sessionId"].as_str() {
                    page.agent.contexts.borrow_mut().cleared(Some(gone));
                }
            }
            _ => {}
        },
    }
}

/// A binding was called: the watch in a frame saw a secret field.
fn bound(page: &Shared, session: Option<&str>, params: &Value) {
    let (Some(name), Some(id)) = (params["name"].as_str(), params["executionContextId"].as_i64()) else { return };
    let contexts = page.agent.contexts.borrow();
    let context = contexts.get(session, id).cloned();
    match name {
        // Only Wings' world has it. Kept for the rest of the main frame's document, and apart when it is a frame in the
        // page, which may be of another origin, so the frames the check can't look into are painted over in a picture.
        GUARD_BINDING => {
            let (doc, in_frame) = (contexts.doc(), contexts.in_frame(session, context.as_ref()));
            drop(contexts);
            secret_seen(page, doc, in_frame);
            // A recording can't paint a field over: it ends where one shows.
            if let Some(recording) = page.agent.recording.borrow().as_ref() {
                recording.end(RECORDING_SECRET);
            }
        }
        _ => {}
    }
}

/// A console call or an uncaught exception of the page's main frame, in its own world, kept as `line` makes it. Nothing of a
/// frame of another site, a world of Wings or an extension, which have no say here; what is read goes through `gate`, which
/// refuses a site signed in with imported cookies, and a new document starts the lines again (`clear_logs`).
fn console(page: &Shared, session: Option<&str>, params: &Value, line: fn(&Value) -> Value) {
    if session.is_some() {
        return;
    }
    let id = params["executionContextId"].as_i64().or_else(|| params["exceptionDetails"]["executionContextId"].as_i64());
    if let Some(id) = id {
        let contexts = page.agent.contexts.borrow();
        if !contexts.get(None, id).is_some_and(|context| context.default && contexts.is_main(None, &context.frame)) {
            return;
        }
    }
    // Every value the page's requests showed to be a credential is out of its console too.
    let line = page.agent.net.lock().unwrap_or_else(std::sync::PoisonError::into_inner).console(line(params));
    let mut logs = page.agent.logs.borrow_mut();
    logs.push_back(line);
    while logs.len() > LOGS_KEPT * 2 {
        logs.pop_front();
    }
}

/// Hands a `Network` event's bytes to the thread that reads them (`net::feed`), off the main thread.
pub fn feed_net(page: &Shared, message: &[u8]) {
    net::feed(&page.agent.net, message);
}

/// A frame of another site, in a process of its own, or a worker waits to start: a frame gets the watch first. One that
/// couldn't be readied counts as holding a secret field, as nothing watches it.
fn attached(page: &Shared, params: &Value) {
    let (Some(session), Some(channel)) = (params["sessionId"].as_str(), page.agent.channel.borrow().clone()) else { return };
    if params["targetInfo"]["type"] == "iframe" {
        for (method, params) in frame_setup() {
            let weak = weak_of(page);
            channel.ask(Some(session), method, params, move |answer| {
                if answer.is_err()
                    && let Some(page) = weak.upgrade()
                {
                    let doc = page.agent.contexts.borrow().doc();
                    secret_seen(&page, doc, true);
                }
            });
        }
    }
    channel.ask(Some(session), "Runtime.runIfWaitingForDebugger", json!({}), |_| {});
}

/// A secret field was seen in the document `doc`, in a frame in the page if `foreign`: what of an agent's runs in the page's
/// own world goes at once.
fn secret_seen(page: &Shared, doc: u64, foreign: bool) {
    page.agent.seen.note(doc, foreign);
    hold_logpoints(page);
}

/// Whether the page moved on since a command started: another document committed, or came to its main frame.
fn moved(page: &Shared, generation: u64, doc: u64) -> bool {
    page.generation.get() != generation || page.agent.contexts.borrow().doc() != doc
}

/// Runs `script`, the body of an async function, in the plugin's own world, or in the page's (`in_page`) where the guard
/// lets it, and tells its answer as the command `token`'s.
pub fn eval(page: &Shared, script: &str, in_page_world: bool, token: u64) {
    let told = page.told.clone();
    let tell = move |result| told.tell(Heard::Result { token, result });
    let Some(channel) = page.agent.channel() else { return tell(Err(guard::UNCHECKED.into())) };
    let (generation, weak) = (page.generation.get(), weak_of(page));
    let (doc, unique) = {
        let contexts = page.agent.contexts.borrow();
        let unique = |world| contexts.of_main(world).map(|context| context.unique.clone());
        (contexts.doc(), [unique(Some(PLUGIN_WORLD)), unique(Some(WORLD)), unique(None)])
    };
    if !in_page_world {
        let [Some(world), _, _] = unique else { return tell(Err(crate::web::LOADING.into())) };
        return channel.ask(None, "Runtime.evaluate", evaluate(&expression(script), &world), move |answer| {
            let gone = weak.upgrade().is_none_or(|page| moved(&page, generation, doc));
            tell(if gone { Err(MOVED_ON.into()) } else { value_of(answer) });
        });
    }
    // The page's own world, where an agent's script runs: only on a page with no password, card or one-time code field
    // (`guard`), checked right before in Wings' world, and again by the script itself as it starts.
    let [_, Some(wings), Some(own)] = unique else { return tell(Err(crate::web::LOADING.into())) };
    let (script, started) = (in_page(script), Instant::now());
    let asked = channel.clone();
    channel.ask(None, "Runtime.evaluate", evaluate(&check(), &wings), move |found| {
        let Some(page) = weak.upgrade() else { return };
        let found = value_of(found);
        if found.as_ref().is_ok_and(|found| found["secret"] == true) {
            secret_seen(&page, doc, false);
        }
        let allowed = if moved(&page, generation, doc) { Err(MOVED_ON) } else { guard::may_run(&found, started.elapsed(), page.agent.seen.secret(doc)) };
        if let Err(why) = allowed {
            return tell(Err(why.into()));
        }
        let weak = weak_of(&page);
        asked.ask(None, "Runtime.evaluate", evaluate(&script, &own), move |answer| {
            let gone = weak.upgrade().is_none_or(|page| moved(&page, generation, doc));
            tell(if gone { Err(MOVED_ON.into()) } else { value_of(answer) });
        });
    });
}

/// A picture of the page (`WebShot`), as a PNG saved in its plugin's web folder or at its `path`, with its secret fields
/// painted over where they were just before and just after it was taken, and the frames the check can't look into too once
/// a frame in the page said it holds one.
pub fn screenshot(page: &Shared, wanted: &WebShot, token: u64) {
    let told = page.told.clone();
    // Checked before the picture is taken.
    let path = wanted.path.as_deref().map(|path| Files::of(&page.web_dir).output(path, policy::SCREENSHOTS)).transpose();
    let path = match path {
        Ok(path) => path,
        Err(why) => return told.tell(Heard::Result { token, result: Err(why) }),
    };
    let (area, longest) = match (wanted.clip, wanted.full_page) {
        (Some(clip), _) => (Area::Part(clip), crate::web::snapshot::LONGEST),
        (None, true) => (Area::Whole, crate::web::snapshot::LONGEST_PAGE),
        (None, false) => (Area::Shown, crate::web::snapshot::LONGEST),
    };
    let web = page.web_dir.clone();
    shoot(page, area, move |shot| {
        let result = shot.and_then(|Picture { png, cut, .. }| {
            let mut saved = match &path {
                Some(path) => {
                    let sides = image::ImageReader::with_format(std::io::Cursor::new(&png), image::ImageFormat::Png).into_dimensions();
                    let (width, height) = sides.map_err(|error| error.to_string())?;
                    Files::of(&web).write(path, &png)?;
                    json!({ "path": path, "width": width, "height": height })
                }
                None => crate::web::snapshot::save(&web.join(policy::SCREENSHOTS), &png, longest)?,
            };
            if cut {
                saved["cut"] = json!(true);
            }
            Ok(saved)
        });
        told.tell(Heard::Result { token, result });
    });
}

/// What of the page a picture is of.
#[derive(Clone, Copy, PartialEq)]
enum Area {
    /// What shows of it.
    Shown,
    /// All of it.
    Whole,
    /// `[x, y, width, height]`, in CSS pixels of the viewport.
    Part([f64; 4]),
}

/// A picture of the page, PNG as Chromium made it with the secret fields painted over.
struct Picture {
    png: Vec<u8>,
    /// How wide the page's viewport is in CSS pixels.
    wide: f64,
    /// It is cut at `PICTURE_MOST`.
    cut: bool,
}

/// What `shoot` hears: the picture, or why there is none.
type Shot = Result<Picture, String>;

/// The most pixels on a side of a picture: past these Chromium repeats it from its start (measured in 158), where nothing
/// is painted over.
const PICTURE_MOST: f64 = 16384.0;

/// The widest a scrollbar beside the page may be in a picture of what shows, in CSS pixels.
const SCROLLBAR_MOST: f64 = 100.0;

/// What a check found to paint over in a picture, and where the page was then (`check`).
#[derive(Clone, Debug, PartialEq)]
struct Found {
    /// In CSS pixels of the viewport.
    rects: Vec<[f64; 4]>,
    ratio: f64,
    scroll: [f64; 2],
    /// `[left, top, width, scale]` of the part of the viewport that shows.
    view: [f64; 4],
}

impl Found {
    fn of(check: &Result<Value, String>, foreign: bool) -> Result<Self, &'static str> {
        let rects = guard::rects(check, foreign)?;
        let check = check.as_ref().map_err(|_| guard::UNCHECKED)?;
        let number = |value: &Value| value.as_f64().filter(|number| number.is_finite()).ok_or(guard::UNCHECKED);
        let (scroll, view) = (&check["scroll"], &check["view"]);
        Ok(Self {
            rects,
            ratio: number(&check["ratio"]).and_then(|ratio| if ratio > 0.0 { Ok(ratio) } else { Err(guard::UNCHECKED) })?,
            scroll: [number(&scroll[0])?, number(&scroll[1])?],
            view: [number(&view[0])?, number(&view[1])?, number(&view[2])?, number(&view[3])?],
        })
    }
}

/// The part of the page a picture of more than what shows is of.
#[derive(Clone, Debug, PartialEq)]
struct Clip {
    /// `[x, y, width, height]` from the page's top left, in the pixels `Page.captureScreenshot` takes (CSS pixels times the
    /// page's zoom), whole ones so that a picture is exactly as many of the screen's.
    at: [f64; 4],
    /// The page's zoom.
    zoom: f64,
    cut: bool,
}

impl Clip {
    /// `area` of the page whose `Page.getLayoutMetrics` answered `metrics`, `wide` CSS pixels wide in the window and `ratio`
    /// of the screen's pixels to one: what of it is in the page, as Chromium ignores a clip that begins outside.
    fn of(area: Area, metrics: &Value, wide: f64, ratio: f64) -> Result<Self, String> {
        let number = |of: &str, key: &str| metrics[of][key].as_f64().filter(|number| number.is_finite()).ok_or("Chromium didn't say how large the page is");
        let zoom = number("cssVisualViewport", "zoom")?.max(0.01);
        // Its scrollbars go for the picture, and what was beside them with them.
        let (page_wide, page_high) = (number("cssContentSize", "width")?.max(wide), number("cssContentSize", "height")?);
        let [left, top, right, bottom] = match area {
            Area::Part([x, y, width, height]) => {
                let (x, y) = (x + number("cssLayoutViewport", "pageX")?, y + number("cssLayoutViewport", "pageY")?);
                [x.max(0.0), y.max(0.0), (x + width).min(page_wide), (y + height).min(page_high)]
            }
            Area::Shown | Area::Whole => [0.0, 0.0, page_wide, page_high],
        };
        if right <= left || bottom <= top {
            return Err("The clip is outside the page".into());
        }
        let (x, y) = ((left * zoom).floor(), (top * zoom).floor());
        let (width, height) = ((right * zoom).ceil() - x, (bottom * zoom).ceil() - y);
        let most = (PICTURE_MOST * zoom / ratio).floor();
        Ok(Self { at: [x, y, width.min(most), height.min(most)], zoom, cut: width > most || height > most })
    }
}

/// `png`, a picture of what shows of the page, with what the checks before and after it found painted over. Refused when a
/// pinch changed the page's view between them, or when the picture isn't as wide as that, beside a scrollbar: nothing could
/// be placed in it.
fn mask_shown(png: Vec<u8>, checks: &[Found]) -> Result<Vec<u8>, String> {
    if checks.iter().all(|found| found.rects.is_empty()) {
        return Ok(png);
    }
    let pinch = |found: &Found| [found.view[0], found.view[1], found.view[3], found.ratio];
    if checks.windows(2).any(|two| pinch(&two[0]) != pinch(&two[1])) {
        return Err(guard::MOVED.into());
    }
    let mut image = image::load_from_memory_with_format(&png, image::ImageFormat::Png).map_err(|error| error.to_string())?.into_rgba8();
    for found in checks {
        let [left, top, wide, scale] = found.view;
        let scale = scale * found.ratio;
        if !(-2.0..=SCROLLBAR_MOST * found.ratio).contains(&(f64::from(image.width()) - wide * scale)) {
            return Err(guard::UNCHECKED.into());
        }
        for [x, y, w, h] in &found.rects {
            guard::paint(&mut image, [(x - left) * scale, (y - top) * scale, w * scale, h * scale], 2.0 * scale);
        }
    }
    png_bytes(&image)
}

/// `png`, a picture of `clip` of the page, with what the checks found painted over: the one before it, the one while it was
/// taken, and the one after, the last in `checks`, when the document was scrolled to `page`. Refused when the last two
/// differ, as a field may have been anywhere between, and where the document's own scrolling says it doesn't begin at its
/// top left (written from right to left, and wider than the window).
fn mask_clip(png: Vec<u8>, clip: &Clip, checks: &[Found; 3], page: [f64; 2]) -> Result<Vec<u8>, String> {
    if checks.iter().all(|found| found.rects.is_empty()) {
        return Ok(png);
    }
    let [_, during, after] = checks;
    if during != after || !(0..2).all(|axis| (page[axis] - after.scroll[axis]).abs() <= 1.0) {
        return Err(guard::MOVED.into());
    }
    let mut image = image::load_from_memory_with_format(&png, image::ImageFormat::Png).map_err(|error| error.to_string())?.into_rgba8();
    let [x, y, width, height] = clip.at.map(|side| side * after.ratio / clip.zoom);
    let as_asked = |pixels: u32, wanted: f64| (f64::from(pixels) - wanted).abs() <= 2.0 && f64::from(pixels) <= PICTURE_MOST;
    if !as_asked(image.width(), width) || !as_asked(image.height(), height) {
        return Err(guard::UNCHECKED.into());
    }
    for found in checks {
        let ratio = found.ratio;
        for [left, top, w, h] in &found.rects {
            guard::paint(&mut image, [(left + found.scroll[0]) * ratio - x, (top + found.scroll[1]) * ratio - y, w * ratio, h * ratio], 2.0 * ratio);
        }
    }
    png_bytes(&image)
}

/// A picture under way.
struct Shooting {
    page: Weak<Shared>,
    channel: Rc<Channel>,
    /// The document it is of, and Wings' world there.
    generation: u64,
    doc: u64,
    wings: String,
    area: Area,
    /// What hears it, and its turn, until it ends.
    then: RefCell<Option<(Box<dyn FnOnce(Shot) + Send>, Turn)>>,
}

impl Shooting {
    /// Ends it once: the page's scrollbars are back, and what hears it is handed back, with its turn.
    fn end(&self) -> Option<(Box<dyn FnOnce(Shot) + Send>, Turn)> {
        let ended = self.then.take()?;
        if self.area != Area::Shown {
            self.channel.ask(None, "Emulation.setScrollbarsHidden", json!({ "hidden": false }), |_| {});
        }
        if let Some(page) = self.page.upgrade() {
            page.agent.shooting.take();
        }
        Some(ended)
    }

    fn fail(&self, why: impl Into<String>) {
        if let Some((then, _turn)) = self.end() {
            then(Err(why.into()));
        }
    }

    fn check(&self, then: impl FnOnce(Result<Value, String>) + 'static) {
        self.channel.ask(None, "Runtime.evaluate", evaluate(&check(), &self.wings), move |found| then(value_of(found)));
    }

    /// Takes it. One of more than what shows has the page's scrollbars hidden meanwhile, as Chromium hides them for it and
    /// the page lays out without them: a field measured beside a scrollbar was elsewhere in the picture.
    fn begin(self: Rc<Self>) {
        if self.area != Area::Shown {
            self.channel.ask(None, "Emulation.setScrollbarsHidden", json!({ "hidden": true }), |_| {});
        }
        let next = self.clone();
        self.check(move |before| {
            let found = match Found::of(&before, true) {
                Ok(found) => found,
                Err(why) => return next.fail(why),
            };
            if next.area == Area::Shown {
                return next.capture(before, None);
            }
            let wide = before.as_ref().ok().and_then(|found| found["width"].as_f64()).unwrap_or(0.0);
            let again = next.clone();
            next.channel.ask(None, "Page.getLayoutMetrics", json!({}), move |metrics| {
                match metrics.and_then(|metrics| Clip::of(again.area, &metrics, wide, found.ratio)) {
                    Ok(clip) => again.capture(before, Some(clip)),
                    Err(why) => again.fail(why),
                }
            });
        });
    }

    fn capture(self: Rc<Self>, before: Result<Value, String>, clip: Option<Clip>) {
        let mut params = json!({ "format": "png" });
        if let Some(Clip { at: [x, y, width, height], .. }) = clip {
            params["captureBeyondViewport"] = json!(true);
            params["clip"] = json!({ "x": x, "y": y, "width": width, "height": height, "scale": 1 });
        }
        let during: Rc<RefCell<Option<Result<Value, String>>>> = Rc::default();
        let (next, beyond, heard) = (self.clone(), clip.is_some(), during.clone());
        self.channel.ask(None, "Page.captureScreenshot", params, move |shot| {
            let Some(page) = next.page.upgrade() else { return };
            // As a script's answer: none of a page that came while it was taken, or one signed in with imports.
            let png = if moved(&page, next.generation, next.doc) {
                Err(MOVED_ON.to_owned())
            } else if crate::web::holds_imported(&page.web_dir, &page.committed.borrow()) {
                Err(crate::web::IMPORTED.to_owned())
            } else {
                shot.and_then(|shot| {
                    let data = shot["data"].as_str().ok_or("Chromium made no picture")?;
                    base64::engine::general_purpose::STANDARD.decode(data).map_err(|error| error.to_string())
                })
            };
            let png = match png {
                Ok(png) => png,
                Err(why) => return next.fail(why),
            };
            let last = next.clone();
            let after: Rc<RefCell<Option<Result<Value, String>>>> = Rc::default();
            let heard = after.clone();
            let Some(clip) = clip else {
                return next.check(move |after| last.finish(png, None, [before, after]));
            };
            next.check(move |found| drop(heard.replace(Some(found))));
            // Asked with that check, before anything else happens to the page.
            next.channel.ask(None, "Page.getLayoutMetrics", json!({}), move |metrics| {
                let unheard = || Err(guard::UNCHECKED.to_owned());
                let checks = [before, during.take().unwrap_or_else(unheard), after.take().unwrap_or_else(unheard)];
                let page = metrics.map(|metrics| ["pageX", "pageY"].map(|key| metrics["cssLayoutViewport"][key].as_f64().unwrap_or(f64::NAN)));
                match page {
                    Ok(page) => last.finish(png, Some((clip, page)), checks),
                    Err(why) => last.fail(why),
                }
            });
        });
        // Sent before the picture is made, and run with the page as it is for it.
        if beyond {
            self.check(move |found| drop(heard.replace(Some(found))));
        }
    }

    /// Paints the picture off the main thread, as a big one took the window's frames with it, and tells it there.
    fn finish<const N: usize>(&self, png: Vec<u8>, clip: Option<(Clip, [f64; 2])>, checks: [Result<Value, String>; N]) {
        let Some(page) = self.page.upgrade() else { return };
        // Any of them: one that came while the picture was taken counts for all.
        let foreign = page.agent.seen.foreign(self.doc);
        let wide = checks[0].as_ref().ok().and_then(|found| found["width"].as_f64()).unwrap_or(0.0);
        let Some((then, _turn)) = self.end() else { return };
        std::thread::spawn(move || {
            let found: Result<Vec<Found>, &str> = checks.iter().map(|check| Found::of(check, foreign)).collect();
            then(found.map_err(str::to_owned).and_then(|found| {
                let cut = clip.as_ref().is_some_and(|(clip, _)| clip.cut);
                let png = match clip {
                    Some((clip, page)) => mask_clip(png, &clip, &found.try_into().map_err(|_| guard::UNCHECKED)?, page)?,
                    None => mask_shown(png, &found)?,
                };
                Ok(Picture { png, wide, cut })
            }));
        });
    }
}

/// Takes the picture `screenshot` and `screenshot_diff` use. `then` hears it on a thread of its own; an error it hears on the
/// main thread, or there.
fn shoot(page: &Shared, area: Area, then: impl FnOnce(Shot) + Send + 'static) {
    if page.agent.channel().is_none() {
        return then(Err(guard::UNCHECKED.into()));
    }
    let (weak, generation, doc) = (weak_of(page), page.generation.get(), page.agent.contexts.borrow().doc());
    page.agent.pictures.take(move |turn| {
        let Some(page) = weak.upgrade() else { return };
        // The page it was asked of, whatever it waited for.
        if moved(&page, generation, doc) {
            return then(Err(MOVED_ON.into()));
        }
        let Some(channel) = page.agent.channel() else { return then(Err(guard::UNCHECKED.into())) };
        let Some(wings) = page.agent.contexts.borrow().of_main(Some(WORLD)).map(|context| context.unique.clone()) else {
            return then(Err(crate::web::LOADING.into()));
        };
        let shooting = Rc::new(Shooting { page: weak, channel, generation, doc, wings, area, then: RefCell::new(Some((Box::new(then), turn))) });
        page.agent.shooting.replace(Some(shooting.clone()));
        shooting.begin();
    });
}

/// Another document came while a picture was taken, which Chromium may never answer, leaving the page shown as it was for
/// the picture: a clip's place where the page's top left should be (measured in 158, for a page of the same site). Its view
/// is set again before anything else is asked of it.
fn interrupted(page: &Shared) {
    let Some(shooting) = page.agent.shooting.take() else { return };
    let (method, params) = emulate::view(&page.agent.emulated.borrow(), page.zoom_shown.get());
    shooting.channel.ask(None, method, params, |_| {});
    shooting.fail(MOVED_ON);
}

/// The error a file command answers when it can't have the page's own plugin world.
const NO_WORLD: &str = "The page's helper isn't ready: wait for the page to load";

/// What finds the element the helper's `reference` names, as `el`.
fn by_ref(reference: &str) -> String {
    format!(
        "const helper = globalThis.__wingsAgent;\nif (!helper || typeof helper.element !== 'function') throw new Error(\"The page's helper isn't loaded: take a snapshot first\");\nlet el = helper.element({});",
        serde_json::to_string(reference).expect("a string is JSON")
    )
}

/// What `upload` runs in the plugin's world to find the input: the element the helper's `ref` names, or the one `selector`
/// matches, a `<label>`'s control, which has to be a file input, one that takes `count` files.
pub fn upload_target(reference: Option<&str>, selector: Option<&str>, count: usize) -> String {
    let find = match (reference, selector) {
        (Some(reference), _) => by_ref(reference),
        (None, selector) => {
            let selector = serde_json::to_string(selector.unwrap_or_default()).expect("a string is JSON");
            format!(
                "const found = document.querySelectorAll({selector});\nif (found.length === 0) throw new Error('No element matches ' + {selector});\nif (found.length > 1) throw new Error(found.length + ' elements match ' + {selector} + ': use one that matches exactly one');\nlet el = found[0];"
            )
        }
    };
    format!(
        "(() => {{\n{find}\nif (el && el.tagName === 'LABEL' && el.control) el = el.control;\nif (!(el instanceof HTMLInputElement) || el.type !== 'file') throw new Error('That element is not a file input: ' + (el && el.tagName ? el.tagName.toLowerCase() : String(el)));\nif ({count} > 1 && !el.multiple) throw new Error('That file input takes one file, and {count} were given');\nreturn el;\n}})()"
    )
}

/// The object a script that returned one by its handle (`returnByValue: false`) answered, or why it has none.
fn object_of(answer: Result<Value, String>, none: &str) -> Result<String, String> {
    let answer = answer?;
    match answer.get("exceptionDetails") {
        Some(details) => Err(exception_text(details)),
        None => answer["result"]["objectId"].as_str().map(str::to_owned).ok_or_else(|| none.to_owned()),
    }
}

/// Puts files in a file input of the page: the paths checked, inline files written to the plugin's own folder, the input
/// found in the plugin's world, and Chromium's `DOM.setFileInputFiles` sets them (it fires `input` and `change` itself).
pub fn upload(page: &Shared, reference: Option<&str>, selector: Option<&str>, files: &[WebFile], token: u64) {
    let told = page.told.clone();
    let tell = move |result| told.tell(Heard::Result { token, result });
    let Some(channel) = page.agent.channel() else { return tell(Err(guard::UNCHECKED.into())) };
    // Written on this thread: at most 10 MB of inline files.
    let access = Files::of(&page.web_dir);
    let paths = files.iter().filter_map(|file| if let WebFile::Path(path) = file { Some(path.clone()) } else { None }).collect::<Vec<_>>();
    let inline = files.iter().filter_map(|file| if let WebFile::Inline { name, data } = file { Some((name.clone(), data.clone())) } else { None }).collect::<Vec<_>>();
    let found = access.uploads(&paths).and_then(|mut found| access.inline(&inline).map(|more| found.extend(more)).map(|()| found));
    let found: Vec<String> = match found {
        Ok(found) => found.iter().map(|path| path.to_string_lossy().into_owned()).collect(),
        Err(why) => return tell(Err(why)),
    };
    let (generation, weak) = (page.generation.get(), weak_of(page));
    let (doc, world) = {
        let contexts = page.agent.contexts.borrow();
        (contexts.doc(), contexts.of_main(Some(PLUGIN_WORLD)).map(|context| context.unique.clone()))
    };
    let Some(world) = world else { return tell(Err(NO_WORLD.into())) };
    let script = upload_target(reference, selector, found.len());
    let params = json!({ "expression": script, "uniqueContextId": world, "awaitPromise": false, "returnByValue": false });
    let asked = channel.clone();
    channel.ask(None, "Runtime.evaluate", params, move |answer| {
        let Some(page) = weak.upgrade() else { return };
        if moved(&page, generation, doc) {
            return tell(Err(MOVED_ON.into()));
        }
        let object = match object_of(answer, "The input wasn't found") {
            Ok(object) => object,
            Err(why) => return tell(Err(why)),
        };
        let (count, release, weak) = (found.len(), asked.clone(), weak_of(&page));
        let object_id = object.clone();
        asked.ask(None, "DOM.setFileInputFiles", json!({ "files": found, "objectId": object }), move |set| {
            release.ask(None, "Runtime.releaseObject", json!({ "objectId": object_id }), |_| {});
            let gone = weak.upgrade().is_none_or(|page| moved(&page, generation, doc));
            tell(if gone { Err(MOVED_ON.into()) } else { set.map(|_| json!({ "files": count })) });
        });
    });
}

/// Compares `png`, a picture of the page `css_wide` CSS pixels wide, cut to `clip` (CSS pixels) if it has one and fitted to
/// the size a saved picture is (`snapshot::LONGEST`), with the baseline `baseline_png`.
pub fn compare_pictures(baseline_png: &[u8], png: &[u8], css_wide: f64, clip: Option<[f64; 4]>, threshold: f64) -> Result<(diff::Diff, image::RgbaImage), String> {
    let baseline = image::load_from_memory(baseline_png).map_err(|error| format!("The baseline isn't a picture: {error}"))?.into_rgba8();
    let mut current = image::load_from_memory(png).map_err(|error| error.to_string())?.into_rgba8();
    if let Some([x, y, width, height]) = clip {
        let scale = f64::from(current.width()) / css_wide.max(1.0);
        let (left, top) = ((x * scale).round() as u32, (y * scale).round() as u32);
        if left >= current.width() || top >= current.height() {
            return Err("The clip is outside the page".into());
        }
        let (wide, high) = (((width * scale).round() as u32).min(current.width() - left).max(1), ((height * scale).round() as u32).min(current.height() - top).max(1));
        current = image::imageops::crop_imm(&current, left, top, wide, high).to_image();
    }
    let longest = crate::web::snapshot::LONGEST;
    if current.width().max(current.height()) > longest {
        current = image::DynamicImage::ImageRgba8(current).resize(longest, longest, image::imageops::FilterType::Triangle).into_rgba8();
    }
    diff::compare(&baseline, &current, threshold).map(|found| (found, current))
}

fn png_bytes(image: &image::RgbaImage) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).map_err(|error| error.to_string())?;
    Ok(bytes)
}

/// A fresh picture of the page against the baseline's: the answer of the `screenshotDiff` command.
pub fn screenshot_diff(page: &Shared, baseline: &str, threshold: f64, clip: Option<[f64; 4]>, current: Option<&str>, diff_to: Option<&str>, token: u64) {
    let told = page.told.clone();
    let access = Files::of(&page.web_dir);
    // Every path is checked before the picture is taken.
    let paths = (|| {
        let baseline = access.input(baseline, policy::SCREENSHOTS)?;
        let current = current.map(|path| access.output(path, policy::SCREENSHOTS)).transpose()?;
        let diff_to = diff_to.map(|path| access.output(path, policy::SCREENSHOTS)).transpose()?;
        Ok::<_, String>((baseline, current, diff_to))
    })();
    let (baseline, current, diff_to) = match paths {
        Ok(paths) => paths,
        Err(why) => return told.tell(Heard::Result { token, result: Err(why) }),
    };
    let (web, shots) = (page.web_dir.clone(), page.web_dir.join(policy::SCREENSHOTS));
    shoot(page, Area::Shown, {
        let told = told.clone();
        move |shot| {
            let result = shot.and_then(|Picture { png, wide, .. }| {
                let access = Files::of(&web);
                let baseline_png = access.read(&baseline.to_string_lossy(), policy::SCREENSHOTS, policy::UPLOAD_MAX_BYTES)?;
                let (found, now) = compare_pictures(&baseline_png, &png, wide, clip, threshold)?;
                let saved_current = match &current {
                    Some(path) => {
                        access.write(path, &png_bytes(&now)?)?;
                        Some(path.clone())
                    }
                    None => None,
                };
                let saved_diff = if found.changed == 0 {
                    None
                } else if let Some(path) = &diff_to {
                    access.write(path, &png_bytes(&found.image)?)?;
                    Some(path.clone())
                } else {
                    let saved = crate::web::snapshot::save(&shots, &png_bytes(&found.image)?, crate::web::snapshot::LONGEST)?;
                    saved["path"].as_str().map(std::path::PathBuf::from)
                };
                Ok(json!({
                    "matches": found.changed == 0,
                    "changedPixels": found.changed,
                    "totalPixels": found.total,
                    "changedRatio": found.changed as f64 / found.total.max(1) as f64,
                    "width": found.image.width(),
                    "height": found.image.height(),
                    "diff": saved_diff,
                    "current": saved_current,
                }))
            });
            told.tell(Heard::Result { token, result });
        }
    });
}

const RECORDING_SECRET: &str = "the page showed a password or card field";
const NO_RECORDING: &str = "No recording is running";

fn stop_screencast(page: &Shared) {
    if let Some(channel) = page.agent.channel() {
        channel.ask(None, "Page.stopScreencast", json!({}), |_| {});
    }
}

/// Starts, asks about, stops or cancels the page's recording (`WebRecord`).
pub fn record(page: &Shared, record: &WebRecord, token: u64) {
    let told = page.told.clone();
    let tell = move |result| told.tell(Heard::Result { token, result });
    match record {
        WebRecord::Status => tell(Ok(page.agent.recording.borrow().as_ref().map_or_else(|| json!({ "recording": false, "durationMs": 0, "frames": 0 }), Recording::status))),
        WebRecord::Stop => match page.agent.recording.take() {
            Some(recording) => {
                // What no check has cleared yet, the last moments, isn't written.
                page.agent.held.take();
                stop_screencast(page);
                recording.stop(Box::new(tell));
            }
            None => tell(Err(NO_RECORDING.into())),
        },
        WebRecord::Cancel => match page.agent.recording.take() {
            Some(recording) => {
                page.agent.held.take();
                stop_screencast(page);
                recording.cancel();
                tell(Ok(json!({ "cancelled": true })));
            }
            None => tell(Err(NO_RECORDING.into())),
        },
        WebRecord::Start { path, fps, max_ms } => {
            if page.agent.recording.borrow().as_ref().is_some_and(|recording| !recording.ended()) {
                return tell(Err("The page is being recorded already: stop or cancel that first".into()));
            }
            let access = Files::of(&page.web_dir);
            let path = match access.output(path, policy::RECORDINGS).and_then(|path| access.prepare(&path).map(|_| path)) {
                Ok(path) => path,
                Err(why) => return tell(Err(why)),
            };
            let Some(channel) = page.agent.channel() else { return tell(Err(guard::UNCHECKED.into())) };
            let (generation, doc) = (page.generation.get(), page.agent.contexts.borrow().doc());
            let Some(wings) = page.agent.contexts.borrow().of_main(Some(WORLD)).map(|context| context.unique.clone()) else { return tell(Err(crate::web::LOADING.into())) };
            let (weak, asked, started) = (weak_of(page), channel.clone(), Instant::now());
            let (fps, max_ms) = (*fps, *max_ms);
            // A page that shows a password or card field isn't recorded, as no script runs on it.
            channel.ask(None, "Runtime.evaluate", evaluate(&check(), &wings), move |found| {
                let Some(page) = weak.upgrade() else { return };
                let found = value_of(found);
                if found.as_ref().is_ok_and(|found| found["secret"] == true) {
                    secret_seen(&page, doc, false);
                }
                let allowed = if moved(&page, generation, doc) { Err(MOVED_ON) } else { guard::may_run(&found, started.elapsed(), page.agent.seen.secret(doc)) };
                if let Err(why) = allowed {
                    return tell(Err(why.into()));
                }
                if page.agent.recording.borrow().as_ref().is_some_and(|recording| !recording.ended()) {
                    return tell(Err("The page is being recorded already: stop or cancel that first".into()));
                }
                page.agent.held.take();
                page.agent.recording.replace(Some(Recording::start(page.web_dir.clone(), path.clone(), fps, max_ms)));
                let (weak, again) = (weak_of(&page), asked.clone());
                // At the page's size in CSS pixels, as the browse MCP records an .mp4: frames at the screen's own pixels
                // made a 3012x1858 video of a window's page.
                asked.ask(None, "Page.getLayoutMetrics", json!({}), move |metrics| {
                    let viewport = metrics.ok().map(|metrics| metrics["cssVisualViewport"].clone()).unwrap_or_default();
                    let mut cast = json!({ "format": "jpeg", "quality": 90, "everyNthFrame": 1 });
                    if let (Some(width), Some(height)) = (viewport["clientWidth"].as_f64(), viewport["clientHeight"].as_f64()) {
                        cast["maxWidth"] = json!(width.round() as u64);
                        cast["maxHeight"] = json!(height.round() as u64);
                    }
                    again.ask(None, "Page.startScreencast", cast, move |started| match started {
                        Ok(_) => tell(Ok(json!({ "recording": true, "path": path }))),
                        Err(why) => {
                            if let Some(page) = weak.upgrade() {
                                page.agent.recording.take();
                            }
                            tell(Err(why));
                        }
                    });
                });
            });
        }
    }
}

/// One frame of the page's screencast: acknowledged at once, or Chromium sends no more, and given to the recording unless
/// that ended, or the page moved where it mustn't be recorded.
fn screencast_frame(page: &Shared, session: Option<&str>, params: &Value) {
    if session.is_some() {
        return;
    }
    if let (Some(channel), Some(id)) = (page.agent.channel(), params["sessionId"].as_i64()) {
        channel.ask(None, "Page.screencastFrameAck", json!({ "sessionId": id }), |_| {});
    }
    let borrowed = page.agent.recording.borrow();
    let Some(recording) = borrowed.as_ref() else { return };
    if !recording.ended() {
        let doc = page.agent.contexts.borrow().doc();
        if crate::web::holds_imported(&page.web_dir, &page.committed.borrow()) {
            recording.end(RECORDING_IMPORTED);
        } else if page.agent.seen.secret(doc) {
            recording.end(RECORDING_SECRET);
        } else if let Some(jpeg) = params["data"].as_str().and_then(|data| base64::engine::general_purpose::STANDARD.decode(data).ok()) {
            let at_ms = params["metadata"]["timestamp"].as_f64().map_or_else(|| recording.now_ms(), |seconds| seconds * 1000.0);
            drop(borrowed);
            page.agent.held.borrow_mut().hold(Instant::now(), at_ms, jpeg);
            check_held(page);
            return;
        }
    }
    drop(borrowed);
    page.agent.held.take();
    stop_screencast(page);
}

/// Checks the page for a password or card field, at most every `HELD_CHECK_EVERY`, and writes the frames that came before
/// the check began once it finds none; one found ends the recording with none of them. A check that can't answer (the page
/// is loading) writes nothing, and the next frame asks again.
fn check_held(page: &Shared) {
    let now = Instant::now();
    {
        let mut held = page.agent.held.borrow_mut();
        if held.checking || held.last_check.is_some_and(|last| now.duration_since(last) < HELD_CHECK_EVERY) {
            return;
        }
        held.checking = true;
        held.last_check = Some(now);
    }
    let (generation, doc) = (page.generation.get(), page.agent.contexts.borrow().doc());
    let wings = page.agent.contexts.borrow().of_main(Some(WORLD)).map(|context| context.unique.clone());
    let (Some(channel), Some(wings)) = (page.agent.channel(), wings) else {
        page.agent.held.borrow_mut().checking = false;
        return;
    };
    let weak = weak_of(page);
    channel.ask(None, "Runtime.evaluate", evaluate(&check(), &wings), move |found| {
        let Some(page) = weak.upgrade() else { return };
        page.agent.held.borrow_mut().checking = false;
        let found = value_of(found);
        if found.as_ref().is_ok_and(|found| found["secret"] == true) {
            secret_seen(&page, doc, false);
            page.agent.held.take();
            if let Some(recording) = page.agent.recording.borrow().as_ref() {
                recording.end(RECORDING_SECRET);
            }
            return stop_screencast(&page);
        }
        // The page moved while it was checked: what came before is of a page no check cleared.
        if moved(&page, generation, doc) {
            return page.agent.held.borrow_mut().drop_before(now);
        }
        if guard::may_run(&found, now.elapsed(), page.agent.seen.secret(doc)).is_err() {
            return;
        }
        let cleared = page.agent.held.borrow_mut().cleared_by(now);
        if let Some(recording) = page.agent.recording.borrow().as_ref().filter(|recording| !recording.ended()) {
            for (at_ms, jpeg) in cleared {
                recording.frame(jpeg, at_ms);
            }
        }
    });
}

const RECORDING_IMPORTED: &str = "the page is signed in with cookies you imported";

/// Whether `host` is of a site signed in with imported cookies, asked once for each host.
fn hider(page: &Shared) -> impl Fn(&str) -> bool + '_ {
    let known: RefCell<HashMap<String, bool>> = RefCell::default();
    move |host: &str| *known.borrow_mut().entry(host.to_owned()).or_insert_with(|| crate::web::holds_imported_host(&page.web_dir, host))
}

/// The main frame's recent console messages and requests, as WebKit answers `logs`.
pub fn logs(page: &Shared) -> Result<Value, String> {
    if page.agent.channel().is_none() {
        return Err(guard::UNCHECKED.into());
    }
    let net = page.agent.net.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // Scrubbed again as it is read: a credential learned after a line was kept (a response body read since) is out too.
    let console: Vec<Value> = page.agent.logs.borrow().iter().map(|line| net.console(line.clone())).collect();
    let network = net.legacy(&hider(page), LOGS_KEPT);
    Ok(json!({ "console": console, "network": network }))
}

fn now_ms() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |since| since.as_millis() as f64)
}

/// The page's requests: a list, or with `detail` one request's headers and, with `body`, its response body, which a page
/// that shows a secret field never gives (checked as a script's run is) and only for a text type up to 1 MB.
pub fn network(page: &Shared, wanted: &WebNetwork, token: u64) {
    let told = page.told.clone();
    let tell = move |result| told.tell(Heard::Result { token, result });
    let Some(channel) = page.agent.channel() else { return tell(Err(guard::UNCHECKED.into())) };
    let hide = hider(page);
    let log = page.agent.net.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(id) = wanted.detail.as_deref() else { return tell(Ok(log.list(wanted, &hide, now_ms()))) };
    let Some((request, mut shown)) = log.detail(id, &hide) else { return tell(Err(format!("No request with the id {id}: network lists them."))) };
    drop(log);
    if !wanted.body {
        return tell(Ok(shown));
    }
    if let Some(why) = net::body_refusal(&request) {
        return tell(Err(why.into()));
    }
    let (generation, weak) = (page.generation.get(), weak_of(page));
    let (doc, wings) = {
        let contexts = page.agent.contexts.borrow();
        (contexts.doc(), contexts.of_main(Some(WORLD)).map(|context| context.unique.clone()))
    };
    let Some(wings) = wings else { return tell(Err(crate::web::LOADING.into())) };
    let (started, asked) = (Instant::now(), channel.clone());
    channel.ask(None, "Runtime.evaluate", evaluate(&check(), &wings), move |found| {
        let Some(page) = weak.upgrade() else { return };
        let found = value_of(found);
        if found.as_ref().is_ok_and(|found| found["secret"] == true) {
            secret_seen(&page, doc, false);
        }
        let allowed = if moved(&page, generation, doc) { Err(MOVED_ON) } else { guard::may_run(&found, started.elapsed(), page.agent.seen.secret(doc)) };
        if let Err(why) = allowed {
            return tell(Err(why.into()));
        }
        let weak = weak_of(&page);
        asked.ask(None, "Network.getResponseBody", json!({ "requestId": request.id }), move |answer| {
            let body = answer.map_err(net::body_lost).and_then(|answer| net::body_text(&answer).map_err(str::to_owned));
            let Some(page) = weak.upgrade() else { return };
            // Its credential fields are scrubbed, by the type the response said, before it leaves.
            tell(body.map(|body| {
                shown["body"] = json!(page.agent.net.lock().unwrap_or_else(std::sync::PoisonError::into_inner).protect_body(&body, &request.mime));
                shown
            }));
        });
    });
}

/// Sends `requests` one after another, each once the one before was answered, and `done` hears how it went.
/// `still` says before each whether the page may still take it: one that went to another document, or showed a secret
/// field, while the earlier ones were sent stops the rest.
fn in_order(channel: Rc<Channel>, requests: VecDeque<(&'static str, Value)>, still: Rc<dyn Fn() -> Result<(), &'static str>>, done: Box<dyn FnOnce(Result<(), String>)>) {
    in_order_noting(channel, requests, still, Rc::new(|_, _| {}), done);
}

/// What hears each request's answer as it comes, by the request's method.
type Noted = Rc<dyn Fn(&'static str, &Result<Value, String>)>;

/// `in_order`, with `noted` hearing each answer.
fn in_order_noting(channel: Rc<Channel>, mut requests: VecDeque<(&'static str, Value)>, still: Rc<dyn Fn() -> Result<(), &'static str>>, noted: Noted, done: Box<dyn FnOnce(Result<(), String>)>) {
    let Some((method, params)) = requests.pop_front() else { return done(Ok(())) };
    if let Err(why) = still() {
        return done(Err(why.into()));
    }
    let next = channel.clone();
    channel.ask(None, method, params, move |answer| {
        noted(method, &answer);
        match answer {
            Ok(_) => in_order_noting(next, requests, still, noted, done),
            Err(why) => done(Err(why)),
        }
    });
}

/// Whether the page that was checked as the document `doc` of `generation` may still take input: it is that document yet
/// and showed no secret field since.
fn still_clear(page: &Shared, generation: u64, doc: u64) -> Result<(), &'static str> {
    if moved(page, generation, doc) {
        return Err(MOVED_ON);
    }
    if page.agent.seen.secret(doc) {
        return Err(guard::SECRET_FIELDS);
    }
    Ok(())
}

/// Real mouse and keyboard input (`input`), once the page is checked for a password, card or one-time code field as a
/// script in the page's own world is: trusted events could fill and submit one.
pub fn input(page: &Shared, events: &[WebInput], token: u64) {
    let told = page.told.clone();
    let tell = move |result| told.tell(Heard::Result { token, result });
    let Some(channel) = page.agent.channel() else { return tell(Err(guard::UNCHECKED.into())) };
    let (generation, weak) = (page.generation.get(), weak_of(page));
    let (doc, wings) = {
        let contexts = page.agent.contexts.borrow();
        (contexts.doc(), contexts.of_main(Some(WORLD)).map(|context| context.unique.clone()))
    };
    let Some(wings) = wings else { return tell(Err(crate::web::LOADING.into())) };
    let (requests, count, started, asked) = (input::requests(events).into_iter().collect::<VecDeque<_>>(), events.len(), Instant::now(), channel.clone());
    channel.ask(None, "Runtime.evaluate", evaluate(&check(), &wings), move |found| {
        let Some(page) = weak.upgrade() else { return };
        let found = value_of(found);
        if found.as_ref().is_ok_and(|found| found["secret"] == true) {
            secret_seen(&page, doc, false);
        }
        let allowed = if moved(&page, generation, doc) { Err(MOVED_ON) } else { guard::may_run(&found, started.elapsed(), page.agent.seen.secret(doc)) };
        if let Err(why) = allowed {
            return tell(Err(why.into()));
        }
        let weak = weak_of(&page);
        let still = Rc::new(move || weak.upgrade().map_or(Err(MOVED_ON), |page| still_clear(&page, generation, doc)));
        in_order(asked, requests, still, Box::new(move |done| tell(done.map(|()| json!({ "events": count })))));
    });
}

/// Has the page take itself to show on what `set` says, beside what is in force (`emulate::merged`), and answers all of it.
/// It holds for every page the view goes to, until it is set again or the view is closed. In a picture's turn, as a picture
/// sets the page's view and puts it back.
pub fn emulate(page: &Shared, set: &Map<String, Value>, token: u64) {
    let told = page.told.clone();
    let tell = move |result| told.tell(Heard::Result { token, result });
    let Some(channel) = page.agent.channel() else { return tell(Err(guard::UNCHECKED.into())) };
    let (weak, set) = (weak_of(page), set.clone());
    page.agent.pictures.take(move |turn| {
        let Some(page) = weak.upgrade() else { return };
        let now = match emulate::merged(&page.agent.emulated.borrow(), &set) {
            Ok(now) => now,
            Err(why) => return tell(Err(why)),
        };
        let zoomed = page.zoomed.get();
        let requests = emulate::requests(&set, &now, page.agent.place_script.borrow().as_deref(), zoomed).into();
        let (checked, asked, noted) = (weak.clone(), channel.clone(), place_noted(&page));
        // Not on a page it went to while it waited.
        let still = Rc::new(move || {
            let imported = checked.upgrade().is_none_or(|page| crate::web::holds_imported(&page.web_dir, &page.committed.borrow()));
            if imported { Err(crate::web::IMPORTED) } else { Ok(()) }
        });
        in_order_noting(channel, requests, still, noted.clone(), Box::new(move |done| {
            let _turn = turn;
            let Some(page) = weak.upgrade() else { return };
            if let Err(why) = done {
                // What some of them changed is as it was.
                let undo = emulate::requests(&set, &page.agent.emulated.borrow(), page.agent.place_script.borrow().as_deref(), page.zoom_shown.get());
                for (method, params) in undo {
                    let noted = noted.clone();
                    asked.ask(None, method, params, move |answer| noted(method, &answer));
                }
                return tell(Err(why));
            }
            if set.contains_key("viewport") || set.get("reset") == Some(&Value::Bool(true)) {
                page.zoom_shown.set(zoomed.filter(|_| !now.contains_key("viewport")));
            }
            page.agent.emulated.replace(now.clone());
            tell(Ok(Value::Object(now)));
            // The window's zoom may have changed while it was sent.
            follow_window(&page);
        }));
    });
}

/// Shows the page at the window's zoom (`Shared::zoomed`) once nothing else sets its view: no picture under way, and no
/// agent's viewport in force, which shows as it asked. Sent once for each zoom and size, none at all at 100%.
pub fn follow_window(page: &Shared) {
    let weak = weak_of(page);
    page.agent.pictures.take(move |_turn| {
        let Some(page) = weak.upgrade() else { return };
        let wanted = page.zoomed.get();
        if wanted == page.zoom_shown.get() || page.agent.emulated.borrow().contains_key("viewport") {
            return;
        }
        let (method, params) = emulate::view(&page.agent.emulated.borrow(), wanted);
        page.zoom_shown.set(wanted);
        // CEF keeps one DevTools session for a browser, so a page without a channel of its own (one whose plugin can't
        // run scripts in it) is set through the same session, and what is set there holds as long.
        match (page.agent.channel(), page.browser.borrow().as_ref()) {
            (Some(channel), _) => channel.ask(None, method, params, |_| {}),
            (None, Some(browser)) => super::devtools::once(browser, method, params, |_| {}),
            // Its browser isn't made yet: it is set once it is (`Shared::readied`).
            (None, None) => page.zoom_shown.set(None),
        }
    });
}

/// Keeps the identifier of the fake place's script as Chromium adds one or takes it away: a removal that failed found
/// none to take away.
fn place_noted(page: &Shared) -> Noted {
    let weak = weak_of(page);
    Rc::new(move |method, answer| {
        let Some(page) = weak.upgrade() else { return };
        match (method, answer) {
            ("Page.removeScriptToEvaluateOnNewDocument", _) => drop(page.agent.place_script.take()),
            ("Page.addScriptToEvaluateOnNewDocument", Ok(added)) => drop(page.agent.place_script.replace(added["identifier"].as_str().map(str::to_owned))),
            _ => {}
        }
    })
}

/// An element whose styles are read: let go, and the page's `DOM` and `CSS` domains off again, once this is dropped.
struct Reading {
    page: Weak<Shared>,
    channel: Rc<Channel>,
    object: String,
    _turn: Turn,
}

impl Drop for Reading {
    fn drop(&mut self) {
        for (method, params) in [("CSS.disable", json!({})), ("DOM.disable", json!({})), ("Runtime.releaseObject", json!({ "objectId": self.object }))] {
            self.channel.ask(None, method, params, |_| {});
        }
        if let Some(page) = self.page.upgrade() {
            page.agent.sheets.take();
        }
    }
}

/// What `styles` runs in the plugin's world to find the element.
pub fn styles_target(reference: &str) -> String {
    format!("(() => {{\n{}\nif (!(el instanceof Element)) throw new Error('That ref is not an element');\nreturn el;\n}})()", by_ref(reference))
}

/// The CSS rules that match the element the helper's `reference` names and its computed values (`styles::shaped`), read
/// without a change to the page: the element is found in the plugin's world, as `upload`'s input is.
pub fn styles(page: &Shared, reference: &str, properties: &[String], token: u64) {
    let told = page.told.clone();
    let tell = move |result| told.tell(Heard::Result { token, result });
    let Some(channel) = page.agent.channel() else { return tell(Err(guard::UNCHECKED.into())) };
    let (generation, weak) = (page.generation.get(), weak_of(page));
    let (doc, world) = {
        let contexts = page.agent.contexts.borrow();
        (contexts.doc(), contexts.of_main(Some(PLUGIN_WORLD)).map(|context| context.unique.clone()))
    };
    let Some(world) = world else { return tell(Err(NO_WORLD.into())) };
    let (script, properties) = (styles_target(reference), properties.to_vec());
    page.agent.reading.take(move |turn| {
        let of_page = weak.clone();
        let still: Rc<dyn Fn() -> Result<(), &'static str>> =
            Rc::new(move || if of_page.upgrade().is_none_or(|page| moved(&page, generation, doc)) { Err(MOVED_ON) } else { Ok(()) });
        if let Err(why) = still() {
            return tell(Err(why.into()));
        }
        let params = json!({ "expression": script, "uniqueContextId": world, "awaitPromise": false, "returnByValue": false });
        let asked = channel.clone();
        channel.ask(None, "Runtime.evaluate", params, move |answer| {
            let object = match still().map_err(str::to_owned).and_then(|()| object_of(answer, "The element wasn't found")) {
                Ok(object) => object,
                Err(why) => return tell(Err(why)),
            };
            let reading = Reading { page: weak, channel: asked.clone(), object: object.clone(), _turn: turn };
            // The style sheets are told while `CSS.enable` is answered, and a node is known only in a document asked for.
            let on = [("DOM.enable", json!({})), ("DOM.getDocument", json!({ "depth": 0 })), ("CSS.enable", json!({}))];
            in_order(asked.clone(), on.into(), still.clone(), Box::new(move |done| {
                if let Err(why) = done {
                    return tell(Err(why));
                }
                let next = asked.clone();
                asked.ask(None, "DOM.requestNode", json!({ "objectId": object }), move |node| {
                    let node = match node {
                        Ok(node) => json!({ "nodeId": node["nodeId"] }),
                        Err(why) => return tell(Err(why)),
                    };
                    let matched: Rc<RefCell<Result<Value, String>>> = Rc::new(RefCell::new(Err("Chromium didn't say which rules match".into())));
                    let heard = matched.clone();
                    next.ask(None, "CSS.getMatchedStylesForNode", node.clone(), move |found| drop(heard.replace(found)));
                    next.ask(None, "CSS.getComputedStyleForNode", node, move |computed| {
                        let Some(page) = reading.page.upgrade() else { return };
                        let matched = matched.replace(Ok(Value::Null));
                        let result = still().map_err(str::to_owned).and_then(|()| Ok(styles::shaped(&matched?, &computed?, &page.agent.sheets.borrow(), &properties)));
                        tell(result);
                    });
                });
            }));
        });
    });
}

/// Why a PDF isn't made of a page that showed a password, card or one-time-code field.
const PDF_SECRET: &str = "This page has shown a password, card or one-time-code field, and a PDF can't have them painted over as a picture does, so it isn't printed: take a snapshot instead";

/// The most bytes of a PDF Wings saves.
const PDF_MOST: usize = 50 * 1024 * 1024;

/// What a `pdf` command answers, of whether the page may be printed now: a refusal that names a secret field says why a
/// PDF, which a picture's guard can't paint over, is refused.
fn may_print(found: &Result<Value, String>, took: Duration, seen: bool) -> Result<(), &'static str> {
    guard::may_run(found, took, seen).map_err(|why| if why == guard::SECRET_FIELDS { PDF_SECRET } else { why })
}

/// The page printed to a PDF (`WebPdf`), saved at its `path` or beside the snapshots: `{ path, bytes }`. Only of a page
/// that never showed a password, card or one-time-code field, checked as a script in the page's own world is, and again
/// once it is printed. In a picture's turn, as printing lays the page out for paper meanwhile.
pub fn pdf(page: &Shared, wanted: &WebPdf, token: u64) {
    let told = page.told.clone();
    let tell = move |result| told.tell(Heard::Result { token, result });
    // Checked before it is printed.
    let (access, fresh) = (Files::of(&page.web_dir), crate::web::snapshot::name("pdf"));
    let path = match access.output(wanted.path.as_deref().unwrap_or(&fresh), policy::SCREENSHOTS) {
        Ok(path) => path,
        Err(why) => return tell(Err(why)),
    };
    let Some(channel) = page.agent.channel() else { return tell(Err(guard::UNCHECKED.into())) };
    let (generation, doc, weak, named) = (page.generation.get(), page.agent.contexts.borrow().doc(), weak_of(page), wanted.path.is_some());
    let params = json!({
        "landscape": wanted.landscape, "printBackground": wanted.background, "scale": wanted.scale,
        "pageRanges": wanted.page_ranges.as_deref().unwrap_or_default(), "preferCSSPageSize": true,
    });
    page.agent.pictures.take(move |turn| {
        let Some(page) = weak.upgrade() else { return };
        if moved(&page, generation, doc) {
            return tell(Err(MOVED_ON.into()));
        }
        let Some(wings) = page.agent.contexts.borrow().of_main(Some(WORLD)).map(|context| context.unique.clone()) else {
            return tell(Err(crate::web::LOADING.into()));
        };
        let (started, asked) = (Instant::now(), channel.clone());
        channel.ask(None, "Runtime.evaluate", evaluate(&check(), &wings), move |found| {
            let Some(page) = weak.upgrade() else { return };
            let found = value_of(found);
            if found.as_ref().is_ok_and(|found| found["secret"] == true) {
                secret_seen(&page, doc, false);
            }
            let allowed = if moved(&page, generation, doc) { Err(MOVED_ON) } else { may_print(&found, started.elapsed(), page.agent.seen.secret(doc)) };
            if let Err(why) = allowed {
                return tell(Err(why.into()));
            }
            asked.ask(None, "Page.printToPDF", params, move |printed| {
                let _turn = turn;
                let Some(page) = weak.upgrade() else { return };
                // As a picture's: none of a page that came while it was printed, one signed in with imports, or one that
                // showed a secret field meanwhile.
                let data = if moved(&page, generation, doc) {
                    Err(MOVED_ON.to_owned())
                } else if crate::web::holds_imported(&page.web_dir, &page.committed.borrow()) {
                    Err(crate::web::IMPORTED.to_owned())
                } else if page.agent.seen.secret(doc) {
                    Err(PDF_SECRET.to_owned())
                } else {
                    printed.and_then(|mut printed| match printed["data"].take() {
                        Value::String(data) => Ok(data),
                        _ => Err("Chromium made no PDF".to_owned()),
                    })
                };
                let web = page.web_dir.clone();
                // Decoded and written off the main thread: up to 50 MB.
                std::thread::spawn(move || {
                    let saved = data.and_then(|data| {
                        let too_big = || format!("The PDF is larger than {} MB: print fewer pages (pageRanges)", PDF_MOST / 1024 / 1024);
                        if data.len() / 4 * 3 > PDF_MOST + 2 {
                            return Err(too_big());
                        }
                        let pdf = base64::engine::general_purpose::STANDARD.decode(data).map_err(|error| error.to_string())?;
                        if pdf.len() > PDF_MOST {
                            return Err(too_big());
                        }
                        Files::of(&web).write(&path, &pdf)?;
                        if !named {
                            crate::web::snapshot::prune(&web.join(policy::SCREENSHOTS), "pdf", crate::web::snapshot::KEPT);
                        }
                        Ok(json!({ "path": path, "bytes": pdf.len() }))
                    });
                    tell(saved);
                });
            });
        });
    });
}

/// Why fake responses aren't set on a page with no site of its own.
const MOCK_NO_SITE: &str = "Fake responses hold for the site they are set on: open the site first";

/// Sets the tab's fake responses (`mock::parse`), all at once, or with none only answers which are in force, each with
/// the site it answers on and how many requests it answered since it was set. They answer the data requests of the
/// origin the page is on now (`may_mock`), as it moves within it, until they are set again or the view closes; an error
/// names each mock it can't take, and changes nothing.
pub fn mock(page: &Shared, set: Option<&[Map<String, Value>]>, token: u64) {
    let told = page.told.clone();
    let tell = move |result| told.tell(Heard::Result { token, result });
    let Some(set) = set else { return tell(Ok(mock::listed(&page.agent.mocks.borrow()))) };
    let Some(channel) = page.agent.channel() else { return tell(Err(guard::UNCHECKED.into())) };
    let list = match mock::parse(set) {
        Ok(list) => list,
        Err(why) => return tell(Err(why)),
    };
    let site = crate::web::origin(&page.committed.borrow()).filter(|_| !list.is_empty());
    if !list.is_empty() && site.is_none() {
        return tell(Err(MOCK_NO_SITE.into()));
    }
    let (method, params) = mock::enable(&list);
    let mocks = mock::Mocks { site, list };
    // In force before Chromium pauses a request for them, and off before it stops, so a removal holds whatever it answers.
    let (off, list) = (mocks.list.is_empty(), page.agent.mock_lists.get() + 1);
    page.agent.mock_lists.set(list);
    let before = page.agent.mocks.replace(mocks);
    let weak = weak_of(page);
    channel.ask(None, method, params, move |answer| {
        let Some(page) = weak.upgrade() else { return };
        if let Err(why) = answer {
            // Back as they were, but not over what came since: Chromium answers a removal before the list it took off, which
            // waits for a busy page.
            if !off && page.agent.mock_lists.get() == list {
                page.agent.mocks.replace(before);
            }
            return tell(Err(why));
        }
        tell(Ok(mock::listed(&page.agent.mocks.borrow())));
    });
}

/// Whether a fake response may answer the page's requests now: only on the origin it was set on (a site that took it, as
/// the page moves within it, never one the page goes on to), never on a site signed in with imported cookies, nor in a
/// document that showed a password, card or one-time-code field, which an agent's script in the page's world may not reach.
fn may_mock(page: &Shared) -> bool {
    let on_site = page.agent.mocks.borrow().site.as_deref().is_some_and(|site| page.on_origin(site));
    on_site && !page.on_imported_site() && !page.agent.seen.secret(page.agent.contexts.borrow().doc())
}

/// A request the tab's fake responses paused (`mock::answer`), answered at once: one never answered never loads. A
/// response Chromium won't take as it is (a status it has no reason phrase for) goes again with one.
fn paused(page: &Shared, session: Option<&str>, params: &Value) {
    let Some(channel) = page.agent.channel.borrow().clone() else { return };
    let may = may_mock(page);
    let Some((which, method, answer)) = mock::answer(&page.agent.mocks.borrow().list, params, may) else { return };
    if let Some(at) = which
        && let Some(mock) = page.agent.mocks.borrow_mut().list.get_mut(at)
    {
        mock.hits += 1;
    }
    let again = (method == "Fetch.fulfillRequest").then(|| answer.clone());
    let (weak, session_again) = (weak_of(page), session.map(str::to_owned));
    channel.ask(session, method, answer, move |done| {
        if let (Err(_), Some(mut again)) = (done, again)
            && let Some(channel) = weak.upgrade().and_then(|page| page.agent.channel.borrow().clone())
        {
            again["responsePhrase"] = json!(mock::PHRASE);
            channel.ask(session_again.as_deref(), method, again, |_| {});
        }
    });
}

/// Asks all of `requests` at once: `heard` each one's answer by its place, and `done` once all were answered.
fn all_at_once(channel: &Channel, requests: Vec<(&'static str, Value)>, heard: impl Fn(usize, Result<Value, String>) + 'static, done: impl FnOnce() + 'static) {
    if requests.is_empty() {
        return done();
    }
    let (left, heard, done) = (Rc::new(Cell::new(requests.len())), Rc::new(heard), Rc::new(Cell::new(Some(done))));
    for (at, (method, params)) in requests.into_iter().enumerate() {
        let (left, heard, done) = (left.clone(), heard.clone(), done.clone());
        channel.ask(None, method, params, move |answer| {
            heard(at, answer);
            left.set(left.get() - 1);
            if left.get() == 0
                && let Some(done) = done.take()
            {
                done();
            }
        });
    }
}

/// Why logpoints aren't set on a page with no site of its own, and why some weren't that were taken off meanwhile.
const LOGPOINT_NO_SITE: &str = "Logpoints hold for the site they are set on: open the site first";
const LOGPOINT_OFF: &str = "The logpoints were taken off before they were set";

/// What turns Chromium's debugger on for logpoints. The page skips every pause from before it is on, so a `debugger` statement
/// in it stops nothing, and a pause of the person's in their inspector is never resumed for them.
fn debugging() -> [(&'static str, Value); 3] {
    [("Debugger.setSkipAllPauses", json!({ "skip": true })), ("Debugger.enable", json!({})), ("Debugger.setBreakpointsActive", json!({ "active": true }))]
}

/// Whether the page may have logpoints of the origin `site`.
fn may_log(page: &Shared, site: &str) -> Result<(), &'static str> {
    if crate::web::origin(&page.committed.borrow()).as_deref() != Some(site) {
        return Err(MOVED_ON);
    }
    if page.on_imported_site() {
        return Err(crate::web::IMPORTED);
    }
    if page.agent.seen.secret(page.agent.contexts.borrow().doc()) {
        return Err(guard::SECRET_FIELDS);
    }
    Ok(())
}

/// Takes the tab's logpoints off once its page may not have them, with no agent asking: it is of another origin, or signed in
/// with imported cookies, or its document showed a secret field.
pub fn hold_logpoints(page: &Shared) {
    let held = page.agent.logpoints.borrow().site.as_deref().is_none_or(|site| may_log(page, site).is_ok());
    if !held {
        logpoints_off(page, |_| {});
    }
}

/// Takes the tab's logpoints off, and ends what was setting some; `then` hears once none can run.
fn logpoints_off(page: &Shared, then: impl FnOnce(Result<(), String>) + 'static) {
    page.agent.logpoints_off.set(page.agent.logpoints_off.get() + 1);
    unset_logpoints(page, then);
}

/// Stops every breakpoint, then takes each away and the debugger off. Chromium runs the first two in a page whose scripts keep
/// it busy, in the order they came with those that set them, and the last only once it is free: `then` hears of the first two.
fn unset_logpoints(page: &Shared, then: impl FnOnce(Result<(), String>) + 'static) {
    let points = page.agent.logpoints.take();
    page.agent.debugger_on.set(false);
    let channel = page.agent.channel.borrow().clone();
    let Some(channel) = channel.filter(|_| page.agent.debugged.get()) else { return then(Ok(())) };
    let mut requests = vec![("Debugger.setBreakpointsActive", json!({ "active": false }))];
    requests.extend(points.list.into_iter().flat_map(|point| point.bound).map(|id| ("Debugger.removeBreakpoint", json!({ "breakpointId": id }))));
    let stopped: Rc<RefCell<Result<(), String>>> = Rc::new(RefCell::new(Ok(())));
    let heard = stopped.clone();
    let hear = move |at, answer: Result<Value, String>| {
        // One that is there no more was taken away with its script.
        if at == 0 {
            drop(heard.replace(answer.map(drop)));
        }
    };
    all_at_once(&channel, requests, hear, move || then(stopped.replace(Ok(()))));
    channel.ask(None, "Debugger.disable", json!({}), |_| {});
}

/// Sets the tab's logpoints (`logpoint::parse`), all at once, takes them off with an empty list, or with none only answers
/// which are in force. They are an agent's code in the page's own world, so the page is checked as for a script there, and
/// they hold on the origin it is on now: another document of it has them once it has loaded and was checked too (`rearm`).
pub fn logpoints(page: &Shared, points: Option<&[Map<String, Value>]>, token: u64) {
    let told = page.told.clone();
    let tell = move |result| told.tell(Heard::Result { token, result });
    let Some(points) = points else { return tell(Ok(logpoint::listed(&page.agent.logpoints.borrow()))) };
    if points.is_empty() {
        return logpoints_off(page, move |off| tell(off.map(|()| json!([]))));
    }
    let Some(channel) = page.agent.channel() else { return tell(Err(guard::UNCHECKED.into())) };
    let list = match logpoint::parse(points) {
        Ok(list) => list,
        Err(why) => return tell(Err(why)),
    };
    let Some(site) = crate::web::origin(&page.committed.borrow()) else { return tell(Err(LOGPOINT_NO_SITE.into())) };
    let (weak, generation, doc, off) = (weak_of(page), page.generation.get(), page.agent.contexts.borrow().doc(), page.agent.logpoints_off.get());
    let (of_page, of_site) = (weak.clone(), site.clone());
    let still: Rc<dyn Fn() -> Result<(), &'static str>> = Rc::new(move || {
        let page = of_page.upgrade().ok_or(MOVED_ON)?;
        if page.agent.logpoints_off.get() != off {
            return Err(LOGPOINT_OFF);
        }
        if moved(&page, generation, doc) { Err(MOVED_ON) } else { may_log(&page, &of_site) }
    });
    page.agent.setting_logpoints.take(move |turn| {
        let Some(page) = weak.upgrade() else { return };
        if let Err(why) = still() {
            return tell(Err(why.into()));
        }
        let Some(wings) = page.agent.contexts.borrow().of_main(Some(WORLD)).map(|context| context.unique.clone()) else {
            return tell(Err(crate::web::LOADING.into()));
        };
        let (started, asked) = (Instant::now(), channel.clone());
        channel.ask(None, "Runtime.evaluate", evaluate(&check(), &wings), move |found| {
            let Some(page) = weak.upgrade() else { return };
            let found = value_of(found);
            if found.as_ref().is_ok_and(|found| found["secret"] == true) {
                secret_seen(&page, doc, false);
            }
            let allowed = if moved(&page, generation, doc) { Err(MOVED_ON) } else { guard::may_run(&found, started.elapsed(), page.agent.seen.secret(doc)).and_then(|()| still()) };
            if let Err(why) = allowed {
                return tell(Err(why.into()));
            }
            // The list before it goes.
            unset_logpoints(&page, |_| {});
            let set = page.agent.logpoint_lists.get() + 1;
            page.agent.logpoint_lists.set(set);
            page.agent.logpoints.replace(logpoint::Points { set, site: Some(site), list, ..Default::default() });
            page.agent.debugged.set(true);
            let again = still.clone();
            in_order(asked, debugging().into(), still, Box::new(move |done| {
                let Some(page) = weak.upgrade() else { return };
                if let Err(why) = done.and_then(|()| again().map_err(str::to_owned)) {
                    if page.agent.logpoints.borrow().set == set {
                        unset_logpoints(&page, |_| {});
                    }
                    return tell(Err(why));
                }
                let weak = weak_of(&page);
                arm(&page, set, doc, move || {
                    let _turn = turn;
                    let Some(page) = weak.upgrade() else { return };
                    tell(again().map_err(str::to_owned).map(|()| logpoint::listed(&page.agent.logpoints.borrow())));
                });
            }));
        });
    });
}

/// The document `doc` was checked: the points of the list `set` are set in its scripts, those told of and those to come.
/// `then` hears once the first are.
fn arm(page: &Shared, set: u64, doc: u64, then: impl FnOnce() + 'static) {
    page.agent.debugger_on.set(true);
    let scripts = {
        let mut points = page.agent.logpoints.borrow_mut();
        points.armed = Some(doc);
        points.scripts.clone()
    };
    set_in(page, set, doc, &scripts, then);
}

/// Sets the points of the list `set` in those of `scripts` they are in.
fn set_in(page: &Shared, set: u64, doc: u64, scripts: &[logpoint::Script], then: impl FnOnce() + 'static) {
    let Some(channel) = page.agent.channel() else { return then() };
    let (mut places, mut requests) = (Vec::new(), Vec::new());
    for script in scripts {
        for (at, point) in page.agent.logpoints.borrow().list.iter().enumerate().filter(|(_, point)| point.is_in(script)) {
            places.push(at);
            requests.push(("Debugger.setBreakpoint", point.request(script)));
        }
    }
    let weak = weak_of(page);
    let hear = move |at: usize, answer: Result<Value, String>| {
        let Some(page) = weak.upgrade() else { return };
        let Some(id) = answer.ok().and_then(|answer| answer["breakpointId"].as_str().map(str::to_owned)) else { return };
        let mut points = page.agent.logpoints.borrow_mut();
        if points.set == set && points.armed == Some(doc) {
            return points.list[places[at]].bound.push(id);
        }
        drop(points);
        // Set as they were taken off.
        if let Some(channel) = page.agent.channel.borrow().clone() {
            channel.ask(None, "Debugger.removeBreakpoint", json!({ "breakpointId": id }), |_| {});
        }
    };
    all_at_once(&channel, requests, hear, then);
}

/// A script of the page, which the debugger tells of as it is turned on and as more come. Only the main frame's own in the
/// document there now: never one of Wings' worlds, an extension's, or a frame's.
fn script_parsed(page: &Shared, session: Option<&str>, params: &Value) {
    let Some(script) = logpoint::Script::of(params).filter(|_| session.is_none()) else { return };
    let doc = {
        let contexts = page.agent.contexts.borrow();
        if !contexts.get(None, script.context).is_some_and(|context| context.default && context.doc == contexts.doc() && contexts.is_main(None, &context.frame)) {
            return;
        }
        contexts.doc()
    };
    let (set, armed) = {
        let mut points = page.agent.logpoints.borrow_mut();
        if !points.keep(&script) {
            return;
        }
        (points.set, points.armed)
    };
    if armed == Some(doc) {
        set_in(page, set, doc, &[script], || {});
    }
}

/// Another document of the site the logpoints hold on has loaded: they are set in its scripts once it is checked as their
/// first was. Not as it loads, when its password field may not be there yet and a logpoint of a script it shares with the
/// page before would run first.
pub fn rearm(page: &Shared) {
    let doc = page.agent.contexts.borrow().doc();
    let set = page.agent.logpoints.borrow().set;
    let wanted = move |page: &Shared| {
        let points = page.agent.logpoints.borrow();
        points.site.is_some() && points.set == set && points.armed.is_none() && page.settled() && page.agent.contexts.borrow().doc() == doc
    };
    if !wanted(page) {
        return;
    }
    let weak = weak_of(page);
    page.agent.setting_logpoints.take(move |turn| {
        let Some(page) = weak.upgrade().filter(|page| wanted(page)) else { return };
        hold_logpoints(&page);
        let wings = page.agent.contexts.borrow().of_main(Some(WORLD)).map(|context| context.unique.clone());
        let (Some(channel), Some(wings)) = (page.agent.channel().filter(|_| wanted(&page)), wings) else { return };
        let started = Instant::now();
        channel.ask(None, "Runtime.evaluate", evaluate(&check(), &wings), move |found| {
            let Some(page) = weak.upgrade() else { return };
            let found = value_of(found);
            if found.as_ref().is_ok_and(|found| found["secret"] == true) {
                secret_seen(&page, doc, false);
            }
            if wanted(&page) && guard::may_run(&found, started.elapsed(), page.agent.seen.secret(doc)).is_ok() {
                arm(&page, set, doc, move || drop(turn));
            }
        });
    });
}

/// Why no memory snapshot is taken of a page that showed a secret field, or while one is.
const HEAP_SECRET: &str = "This page has shown a password, card or one-time-code field, and a memory snapshot holds what was typed in it, so none is taken";
const HEAP_BUSY: &str = "A memory snapshot of this page is being taken already: wait for it";

/// Takes a memory snapshot of the page, or answers what is in one (`web::heap`).
pub fn memory(page: &Shared, wanted: &WebMemory, token: u64) {
    let (told, web) = (page.told.clone(), page.web_dir.clone());
    let tell = move |result| told.tell(Heard::Result { token, result });
    match wanted.clone() {
        WebMemory::Take { path } => take_memory(page, path.as_deref(), tell),
        WebMemory::Compare { before, after } => drop(std::thread::spawn(move || tell(heap::compare(&Files::of(&web), &before, &after)))),
        WebMemory::Retainers { path, name, limit } => drop(std::thread::spawn(move || tell(heap::retainers(&Files::of(&web), &path, &name, limit)))),
    }
}

/// Takes one into `path`, or beside the snapshots: `{ path, bytes, summary }`. Only of a page that never showed a secret
/// field, checked as for a script in its own world, and again once Chromium sent all of it.
fn take_memory(page: &Shared, path: Option<&str>, tell: impl FnOnce(Result<Value, String>) + Send + 'static) {
    let (named, fresh) = (path.is_some(), crate::web::snapshot::name("heapsnapshot"));
    let path = match Files::of(&page.web_dir).output(path.unwrap_or(&fresh), policy::SCREENSHOTS) {
        Ok(path) => path,
        Err(why) => return tell(Err(why)),
    };
    let Some(channel) = page.agent.channel() else { return tell(Err(guard::UNCHECKED.into())) };
    let (generation, weak) = (page.generation.get(), weak_of(page));
    let (doc, wings) = {
        let contexts = page.agent.contexts.borrow();
        (contexts.doc(), contexts.of_main(Some(WORLD)).map(|context| context.unique.clone()))
    };
    let Some(wings) = wings else { return tell(Err(crate::web::LOADING.into())) };
    let (started, asked) = (Instant::now(), channel.clone());
    channel.ask(None, "Runtime.evaluate", evaluate(&check(), &wings), move |found| {
        let Some(page) = weak.upgrade() else { return };
        let found = value_of(found);
        if found.as_ref().is_ok_and(|found| found["secret"] == true) {
            secret_seen(&page, doc, false);
        }
        let may = || guard::may_run(&found, started.elapsed(), page.agent.seen.secret(doc)).map_err(|why| if why == guard::SECRET_FIELDS { HEAP_SECRET } else { why });
        let allowed = if moved(&page, generation, doc) { Err(MOVED_ON) } else if page.agent.heap.borrow().is_some() { Err(HEAP_BUSY) } else { may() };
        if let Err(why) = allowed {
            return tell(Err(why.into()));
        }
        let taking = Rc::new(heap::Taking::start(&page.web_dir, path, named, tell));
        page.agent.heap.replace(Some(taking.clone()));
        asked.ask(None, "HeapProfiler.enable", json!({}), |_| {});
        let weak = weak_of(&page);
        // Its chunks all come before its answer.
        asked.ask(None, "HeapProfiler.takeHeapSnapshot", json!({ "reportProgress": false, "captureNumericValue": false }), move |taken| {
            let Some(page) = weak.upgrade() else { return };
            if page.agent.heap.borrow().as_ref().is_some_and(|now| Rc::ptr_eq(now, &taking)) {
                page.agent.heap.take();
            }
            if let Some(channel) = page.agent.channel() {
                channel.ask(None, "HeapProfiler.disable", json!({}), |_| {});
            }
            taking.end(if moved(&page, generation, doc) {
                Err(MOVED_ON.into())
            } else if page.on_imported_site() {
                Err(crate::web::IMPORTED.into())
            } else if page.agent.seen.secret(doc) {
                Err(HEAP_SECRET.into())
            } else {
                taken.map(drop)
            });
        });
    });
}

/// Hands a part of a memory snapshot to the thread that writes it.
pub fn feed_heap(page: &Shared, message: &[u8]) {
    if let Some(taking) = page.agent.heap.borrow().as_ref() {
        taking.chunk(message);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn context(id: i64, unique: &str, frame: &str, default: bool, name: &str) -> Value {
        json!({ "id": id, "uniqueId": unique, "name": name, "origin": "http://127.0.0.1:8765", "auxData": { "frameId": frame, "isDefault": default } })
    }

    /// After Back to a page Chromium had kept, every tool said it was still loading until it loaded again: its other worlds
    /// are told before its own, and were taken for the page's before.
    #[test]
    fn a_page_that_comes_back_as_it_was_has_its_worlds() {
        let mut contexts = Contexts::default();
        contexts.created(None, &context(1, "u1", "MAIN", true, ""));
        contexts.main_frame_is("MAIN".into());
        // Back to a document that was kept: the one there goes, and the other worlds of the one that comes are told before
        // its own.
        contexts.cleared(None);
        contexts.created(None, &context(8, "u8", "MAIN", false, WORLD));
        contexts.created(None, &context(9, "u9", "SUB", false, PLUGIN_WORLD));
        let before = contexts.doc();
        assert!(contexts.created(None, &context(10, "u10", "MAIN", true, "")), "kept");
        assert_eq!(contexts.doc(), before + 1);
        assert_eq!(contexts.of_main(Some(WORLD)).map(|context| context.unique.as_str()), Some("u8"));
        assert_eq!(contexts.of_main(Some(PLUGIN_WORLD)), None, "a frame's");
        // Told one by one that they went, the same; and what came while the document was still there isn't the next one's.
        contexts.created(None, &context(11, "u11", "MAIN", false, PLUGIN_WORLD));
        contexts.destroyed(None, 10);
        contexts.created(None, &context(12, "u12", "MAIN", false, WORLD));
        contexts.created(None, &context(13, "u13", "MAIN", true, ""));
        assert_eq!(contexts.of_main(Some(WORLD)).map(|context| context.unique.as_str()), Some("u12"));
        assert_eq!(contexts.of_main(Some(PLUGIN_WORLD)), None, "the document before's");
    }

    /// A document's own world and Wings' worlds are found by the main frame's id, each of the document there now: those of
    /// a frame in the page, or of the document before, are never used.
    #[test]
    fn the_main_frames_contexts_are_those_of_its_document_now() {
        let mut contexts = Contexts::default();
        // The first document's contexts, reported before the main frame was known.
        contexts.created(None, &context(1, "u1", "MAIN", true, ""));
        contexts.main_frame_is("MAIN".into());
        contexts.created(None, &context(2, "u2", "MAIN", false, WORLD));
        contexts.created(None, &context(3, "u3", "SUB", true, ""));
        contexts.created(None, &context(4, "u4", "SUB", false, PLUGIN_WORLD));
        assert_eq!(contexts.of_main(None).map(|context| context.unique.as_str()), Some("u1"));
        assert_eq!(contexts.of_main(Some(WORLD)).map(|context| context.unique.as_str()), Some("u2"));
        assert_eq!(contexts.of_main(Some(PLUGIN_WORLD)), None, "only a frame in the page has it");
        let first = contexts.doc();
        // The next document: its own world comes first, and Wings' world of the last one isn't its.
        assert!(!contexts.created(None, &context(5, "u5", "MAIN", true, "")), "a new one");
        assert_eq!(contexts.doc(), first + 1);
        assert_eq!(contexts.of_main(None).map(|context| context.unique.as_str()), Some("u5"));
        assert_eq!(contexts.of_main(Some(WORLD)), None, "Wings' world of the document before");
        // An extension's content scripts, in a world named as Wings' is.
        let mut extension = context(7, "x7", "MAIN", false, WORLD);
        extension["origin"] = json!("chrome-extension://nngceckbapebfimnlniiiahkandclblb");
        contexts.created(None, &extension);
        assert_eq!(contexts.of_main(Some(WORLD)), None, "an extension's world is never Wings'");
        contexts.created(None, &context(6, "u6", "MAIN", false, WORLD));
        assert_eq!(contexts.of_main(Some(WORLD)).map(|context| context.unique.as_str()), Some("u6"));
        // A frame of another site has the same frame id in a session of its own: never the main frame.
        contexts.created(Some("F1"), &context(1, "f1", "MAIN", true, ""));
        assert!(contexts.in_frame(Some("F1"), contexts.get(Some("F1"), 1)));
        assert!(!contexts.in_frame(None, contexts.get(None, 6)));
        assert!(contexts.in_frame(None, contexts.get(None, 3)), "a frame of the page's own process");
        assert!(contexts.in_frame(None, None), "a context it doesn't know");
        contexts.destroyed(None, 6);
        assert_eq!(contexts.of_main(Some(WORLD)), None);
        contexts.cleared(Some("F1"));
        assert_eq!(contexts.get(Some("F1"), 1), None);
    }

    /// The guard's binding is only in Wings' world, the watch runs there in every frame, frames of other sites are
    /// attached to and wait until they are readied the same way, and all of it is set before the page loads anything.
    #[test]
    fn a_page_and_each_frame_of_another_site_are_readied_with_the_watch_in_wings_world() {
        let steps = setup();
        assert_eq!(steps[0].0, "Page.getFrameTree", "the main frame is known before its contexts come");
        let guard_binding = steps.iter().find(|(method, params)| *method == "Runtime.addBinding" && params["name"] == GUARD_BINDING).unwrap();
        assert_eq!(guard_binding.1["executionContextName"], WORLD, "the page's world can't reach it");
        let watch_step = steps.iter().find(|(_, params)| params["worldName"] == WORLD).unwrap();
        assert_eq!((watch_step.0, watch_step.1["source"].as_str()), ("Page.addScriptToEvaluateOnNewDocument", Some(watch().as_str())));
        assert!(steps.iter().any(|(_, params)| params["worldName"] == PLUGIN_WORLD));
        let attach = steps.iter().find(|(method, _)| *method == "Target.setAutoAttach").unwrap();
        assert_eq!((attach.1["waitForDebuggerOnStart"].as_bool(), attach.1["flatten"].as_bool()), (Some(true), Some(true)));
        // A worker waits as a frame does, told of or not, so it is told of and let go: Cloudflare's check hung otherwise.
        for attach in [&attach.1, &frame_setup().last().unwrap().1] {
            assert_eq!(attach["filter"], json!([{ "type": "iframe" }, { "type": "worker" }, { "exclude": true }]));
        }
        let frame: Vec<&str> = frame_setup().iter().map(|(method, _)| *method).collect();
        assert_eq!(frame, ["Page.enable", "Runtime.enable", "Runtime.addBinding", "Page.addScriptToEvaluateOnNewDocument", "Target.setAutoAttach"]);
        assert!(steps.iter().any(|(method, _)| *method == "Page.enable"), "a new document's scripts run in its own world only then");
        assert!(frame_setup().iter().any(|(_, params)| params["source"].as_str() == Some(watch().as_str()) && params["worldName"] == WORLD));
        // The requests are kept from the start, with the bodies they keep bounded.
        let network = steps.iter().find(|(method, _)| *method == "Network.enable").unwrap();
        assert_eq!((network.1["maxTotalBufferSize"].as_u64(), network.1["maxResourceBufferSize"].as_u64()), (Some(net::BUFFER_TOTAL), Some(net::BUFFER_ONE)));
        assert!(!steps.iter().any(|(_, params)| params["name"] == "wingsLog"), "the console comes over the protocol, no script of the page's own world");
    }

    /// An agent's script in the page's own world has the check in front of the function it runs in: a script that closes
    /// that function early can't get ahead of it.
    #[test]
    fn the_check_runs_before_an_agents_script_whatever_the_script_holds() {
        let breaks_out = "}); window.evil = 1; (async function () {";
        let script = in_page(breaks_out);
        let check_at = script.find("throw new Error(").unwrap();
        assert!(check_at < script.find(breaks_out).unwrap(), "{script}");
        assert!(script.starts_with("if ((() => {") && script.ends_with(&format!("(async function () {{\n{breaks_out}\n}})()")));
        assert!(check().contains("wingsScan(document)") && check().contains("innerWidth"));
    }

    #[test]
    fn a_scripts_answer_is_its_json_value_and_anything_else_says_why() {
        let answer = |result: Value| value_of(Ok(json!({ "result": result })));
        assert_eq!(answer(json!({ "type": "string", "value": "Docs" })), Ok(json!("Docs")));
        assert_eq!(answer(json!({ "type": "object", "value": { "a": [1] } })), Ok(json!({ "a": [1] })));
        assert_eq!(answer(json!({ "type": "object", "subtype": "null", "value": null })), Ok(Value::Null));
        assert_eq!(answer(json!({ "type": "undefined" })), Ok(Value::Null));
        for odd in [json!({ "type": "number", "unserializableValue": "NaN" }), json!({ "type": "object", "subtype": "node", "value": {} }), json!({ "type": "function" })] {
            assert_eq!(answer(odd.clone()), Err(NOT_JSON.into()), "{odd}");
        }
        let threw = |exception: Value| value_of(Ok(json!({ "result": {}, "exceptionDetails": { "text": "Uncaught", "exception": exception } })));
        assert_eq!(threw(json!({ "type": "object", "description": format!("Error: {}\n    at <anonymous>:3:9", guard::SECRET_FIELDS) })), Err(guard::SECRET_FIELDS.into()));
        assert_eq!(threw(json!({ "type": "object", "description": "TypeError: x is not a function\n    at f" })), Err("TypeError: x is not a function".into()));
        assert_eq!(threw(json!({ "type": "string", "value": "plain" })), Err("plain".into()));
        assert_eq!(value_of(Err("Cannot find context with specified id".into())), Err("Cannot find context with specified id".into()));
        assert_eq!(value_of(Err(TARGET_CLOSED.into())), Err(MOVED_ON.into()), "a reload mid-script says so in plain words");
    }

    #[test]
    fn the_upload_script_finds_one_file_input_by_ref_or_selector() {
        let by_ref = upload_target(Some("e12"), None, 1);
        assert!(by_ref.contains(r#"helper.element("e12")"#) && by_ref.contains("el.control") && by_ref.contains("el.type !== 'file'"), "{by_ref}");
        assert!(by_ref.contains("if (1 > 1 && !el.multiple)"));
        let by_selector = upload_target(None, Some("input[name=\"a\"]"), 3);
        assert!(by_selector.contains(&format!("querySelectorAll({})", serde_json::to_string("input[name=\"a\"]").unwrap())), "{by_selector}");
        assert!(by_selector.contains("found.length > 1") && by_selector.contains("found.length === 0"));
        assert!(by_selector.contains("if (3 > 1 && !el.multiple)"));
    }

    fn png(image: &image::RgbaImage) -> Vec<u8> {
        png_bytes(image).unwrap()
    }

    #[test]
    fn a_picture_is_compared_whole_or_cut_to_a_clip_in_css_pixels() {
        let flat = |width, height| image::RgbaImage::from_pixel(width, height, image::Rgba([10, 20, 30, 255]));
        let mut changed = flat(40, 20);
        changed.put_pixel(30, 5, image::Rgba([250, 20, 30, 255]));
        // A page 20 CSS pixels wide, in a picture twice as wide.
        let (found, _) = compare_pictures(&png(&flat(40, 20)), &png(&changed), 20.0, None, 0.1).unwrap();
        assert_eq!((found.changed, found.total), (1, 800));
        let (found, now) = compare_pictures(&png(&flat(20, 10)), &png(&changed), 20.0, Some([0.0, 0.0, 10.0, 5.0]), 0.1).unwrap();
        assert_eq!((found.changed, now.dimensions()), (0, (20, 10)), "the clip (10x5 CSS pixels) is 20x10 pixels and holds no change");
        let (found, _) = compare_pictures(&png(&flat(10, 10)), &png(&changed), 20.0, Some([11.0, 0.0, 5.0, 5.0]), 0.1).unwrap();
        assert_eq!(found.changed, 1, "a clip over the changed pixel");
        assert!(compare_pictures(&png(&flat(40, 21)), &png(&changed), 20.0, None, 0.1).err().unwrap().contains("40x21"));
        assert!(compare_pictures(&png(&flat(4, 4)), &png(&changed), 20.0, Some([100.0, 0.0, 5.0, 5.0]), 0.1).err().unwrap().contains("outside"));
        assert!(compare_pictures(b"not a picture", &png(&changed), 20.0, None, 0.1).err().unwrap().contains("baseline"));
    }

    /// Runs `script` after a made-up document of one field of `kind`, in JavaScriptCore (`osascript`), and answers what the
    /// binding heard.
    fn watched(kind: &str, then: &str) -> Value {
        let fake = format!(
            r#"
            const field = {{ tagName: "INPUT", type: "{kind}", nodeType: 1, children: [], getAttribute: () => null, getClientRects: () => [] }};
            const document = {{ nodeType: 9, children: [field], querySelectorAll(sel) {{ return sel === "*" ? [field] : [field]; }} }};
            const told = [], observed = [];
            globalThis.{GUARD_BINDING} = (m) => told.push(m);
            class MutationObserver {{ constructor(heard) {{ observed.push(heard); }} observe() {{}} disconnect() {{}} }}
            const addEventListener = () => {{}}, removeEventListener = () => {{}};
            "#
        );
        let script = format!("{fake}\n{}\n{then}\nJSON.stringify(told)", watch());
        let mut run = std::process::Command::new("osascript")
            .args(["-l", "JavaScript", "-"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        std::io::Write::write_all(&mut run.stdin.take().unwrap(), script.as_bytes()).unwrap();
        let out = run.wait_with_output().unwrap();
        serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    /// Chromium's watch tells its binding, as WebKit's tells its handler: once for a page that holds a password field, and
    /// once a field turns into one.
    #[test]
    fn chromiums_watch_tells_its_binding_of_a_secret_field() {
        assert_eq!(watched("password", ""), json!(["1"]));
        assert_eq!(watched("text", ""), json!([]));
        assert_eq!(watched("text", "field.type = 'password'; observed[0]([{ type: 'attributes', target: field, addedNodes: [] }]);"), json!(["1"]));
    }

    /// A recording's frame is written only once a check of the page that began after it cleared it: frames that came later
    /// wait for the next check, and a page that moved under a check drops what came before it.
    #[test]
    fn a_recordings_frames_wait_for_a_check_that_began_after_them() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut held = Held::default();
        held.hold(at(0), 0.0, vec![1]);
        held.hold(at(10), 10.0, vec![2]);
        held.hold(at(30), 30.0, vec![3]);
        assert_eq!(held.cleared_by(at(20)), [(0.0, vec![1]), (10.0, vec![2])]);
        assert_eq!(held.cleared_by(at(20)), [], "nothing twice");
        held.hold(at(40), 40.0, vec![4]);
        held.drop_before(at(35));
        assert_eq!(held.cleared_by(at(50)), [(40.0, vec![4])], "the frame of a page no check cleared is gone");
        for ms in 0..(HELD_MOST as u64 + 5) {
            held.hold(at(100 + ms), ms as f64, vec![]);
        }
        assert_eq!(held.frames.len(), HELD_MOST);
    }

    fn metrics(page_x: f64, page_y: f64, content: [f64; 2], zoom: f64) -> Value {
        json!({ "cssLayoutViewport": { "pageX": page_x, "pageY": page_y }, "cssContentSize": { "x": 0, "y": 0, "width": content[0], "height": content[1] }, "cssVisualViewport": { "zoom": zoom } })
    }

    #[test]
    fn a_clip_is_whole_pixels_of_the_page_cut_to_it_and_to_what_chromium_can_picture() {
        let of = |area, metrics: &Value, ratio| Clip::of(area, metrics, 800.0, ratio);
        let page = metrics(0.0, 500.0, [785.0, 3000.0], 1.0);
        assert_eq!(of(Area::Whole, &page, 2.0), Ok(Clip { at: [0.0, 0.0, 800.0, 3000.0], zoom: 1.0, cut: false }), "as wide as the window without its scrollbar");
        assert_eq!(of(Area::Part([10.5, -100.0, 20.2, 50.0]), &page, 1.0).unwrap().at, [10.0, 400.0, 21.0, 50.0], "the viewport is 500 down the page");
        // A clip that begins outside the page is ignored whole by Chromium: the part in the page, or none.
        assert_eq!(of(Area::Part([-30.0, -600.0, 100.0, 200.0]), &page, 1.0).unwrap().at, [0.0, 0.0, 70.0, 100.0]);
        assert_eq!(of(Area::Part([700.0, 2400.0, 900.0, 900.0]), &page, 1.0).unwrap().at, [700.0, 2900.0, 100.0, 100.0]);
        assert!(of(Area::Part([-30.0, 0.0, 20.0, 20.0]), &page, 1.0).is_err_and(|why| why.contains("outside the page")));
        assert!(of(Area::Part([0.0, 9000.0, 20.0, 20.0]), &page, 1.0).is_err());
        // Zoomed, in the pixels Chromium takes, and no more of the screen's than it can picture: past them it repeats itself.
        assert_eq!(of(Area::Part([10.0, 0.0, 100.0, 100.0]), &metrics(0.0, 100.0, [523.0, 5000.0], 1.5), 3.0).unwrap(), Clip { at: [15.0, 150.0, 150.0, 150.0], zoom: 1.5, cut: false });
        let long = of(Area::Whole, &metrics(0.0, 0.0, [785.0, 40_000.0], 1.1), 2.2).unwrap();
        assert_eq!((long.at[3], long.cut), (8192.0, true), "16384 of the screen's pixels");
        assert!(long.at[3] * 2.2 / 1.1 <= PICTURE_MOST);
        assert!(of(Area::Whole, &metrics(0.0, 0.0, [785.0, 8192.0], 1.0), 2.0).is_ok_and(|clip| !clip.cut));
        assert!(of(Area::Whole, &json!({}), 1.0).is_err());
    }

    fn found(rects: &[[f64; 4]], scroll: [f64; 2], view: [f64; 4], ratio: f64) -> Found {
        Found { rects: rects.to_vec(), ratio, scroll, view }
    }

    const GREY: image::Rgba<u8> = image::Rgba([128, 128, 128, 255]);
    const WHITE: image::Rgba<u8> = image::Rgba([255, 255, 255, 255]);

    fn white(width: u32, height: u32) -> Vec<u8> {
        png(&image::RgbaImage::from_pixel(width, height, WHITE))
    }

    fn opened(bytes: &[u8]) -> image::RgbaImage {
        image::load_from_memory(bytes).unwrap().into_rgba8()
    }

    /// A page pinched to twice its size, or one whose `<meta name=viewport>` says so, was painted over at the field's place
    /// in the page as it is, and the field itself showed.
    #[test]
    fn a_picture_of_a_pinched_page_is_painted_over_where_its_field_shows() {
        let field = [40.0, 100.0, 100.0, 30.0];
        // The part that shows begins 10, 50 in, 392.5 wide at twice the size, in a window 800 wide with a scrollbar.
        let pinched = found(&[field], [0.0, 2900.0], [10.0, 50.0, 392.5, 2.0], 1.0);
        let out = opened(&mask_shown(white(800, 513), &[pinched.clone(), pinched]).unwrap());
        for (x, y) in [(61, 101), (258, 158)] {
            assert_eq!(*out.get_pixel(x, y), GREY, "{x},{y} inside the field");
        }
        for (x, y) in [(50, 90), (270, 130), (100, 170)] {
            assert_eq!(*out.get_pixel(x, y), WHITE, "{x},{y} outside it");
        }
        // As it is, on a screen of twice the pixels, beside a scrollbar or not.
        for (wide, view) in [(1600, 785.0), (1600, 800.0)] {
            let out = opened(&mask_shown(white(wide, 1026), &[found(&[field], [0.0, 0.0], [0.0, 0.0, view, 1.0], 2.0)]).unwrap());
            assert_eq!((*out.get_pixel(81, 201), *out.get_pixel(278, 258), *out.get_pixel(70, 190)), (GREY, GREY, WHITE));
        }
        // It was pinched, or moved about in, between the checks.
        for view in [[10.0, 50.0, 785.0, 1.0], [10.0, 51.0, 392.5, 2.0]] {
            let one = |view| found(&[field], [0.0, 0.0], view, 1.0);
            assert_eq!(mask_shown(white(800, 513), &[one([10.0, 50.0, 392.5, 2.0]), one(view)]).unwrap_err(), guard::MOVED);
        }
        // A picture of another size than the view's can't be placed in.
        for wide in [400, 1200] {
            assert_eq!(mask_shown(white(wide, 513), &[found(&[field], [0.0, 0.0], [0.0, 0.0, 800.0, 1.0], 1.0)]).unwrap_err(), guard::UNCHECKED);
        }
        assert!(mask_shown(white(400, 10), &[found(&[], [0.0, 0.0], [0.0, 0.0, 800.0, 1.0], 1.0)]).is_ok(), "with nothing to paint over");
    }

    #[test]
    fn a_clips_fields_are_painted_at_their_place_in_the_document_and_only_where_they_surely_are() {
        let clip = Clip { at: [0.0, 0.0, 300.0, 4500.0], zoom: 1.5, cut: false };
        let view = [0.0, 0.0, 523.3, 1.0];
        let (before, after) = (found(&[[40.0, 2000.0, 100.0, 30.0]], [0.0, 1000.0], view, 1.5), found(&[[60.0, 1990.0, 100.0, 30.0]], [0.0, 1000.0], view, 1.5));
        let checks = |during: &Found, after: &Found| [before.clone(), during.clone(), after.clone()];
        let out = opened(&mask_clip(white(300, 4500), &clip, &checks(&after, &after), [0.0, 1000.0]).unwrap());
        for (x, y) in [(91, 4486), (200, 4499), (61, 4499)] {
            // 2990 down the document, at 1.5 times its size: the picture ends a little below its top.
            assert_eq!(*out.get_pixel(x, y), GREY, "{x},{y} inside the field, where either check found it");
        }
        assert_eq!((*out.get_pixel(91, 3000), *out.get_pixel(20, 4499)), (WHITE, WHITE));
        // A clip further down, whose fields begin above it.
        let part = Clip { at: [10.0, 4490.0, 100.0, 60.0], zoom: 1.5, cut: false };
        let out = opened(&mask_clip(white(100, 60), &part, &checks(&after, &after), [0.0, 1000.0]).unwrap());
        assert_eq!((*out.get_pixel(81, 0), *out.get_pixel(81, 38), *out.get_pixel(30, 59)), (GREY, GREY, WHITE));
        // It moved, or the page scrolled, between the check while the picture was taken and the one after.
        for moved in [found(&[[60.0, 1991.0, 100.0, 30.0]], [0.0, 1000.0], view, 1.5), found(&[[60.0, 1990.0, 100.0, 30.0]], [0.0, 1001.0], view, 1.5), found(&[], [0.0, 1000.0], view, 1.5)] {
            assert_eq!(mask_clip(white(300, 4500), &clip, &checks(&moved, &after), [0.0, 1000.0]).unwrap_err(), guard::MOVED);
        }
        // A document from right to left, 2200 wider than the window: what it says it is scrolled is from its other side.
        assert_eq!(mask_clip(white(300, 4500), &clip, &checks(&after, &after), [2200.0, 1000.0]).unwrap_err(), guard::MOVED);
        assert_eq!(mask_clip(white(300, 4500), &clip, &checks(&after, &after), [f64::NAN, 1000.0]).unwrap_err(), guard::MOVED);
        // A picture of another size, or one Chromium repeats itself in.
        assert_eq!(mask_clip(white(300, 4400), &clip, &checks(&after, &after), [0.0, 1000.0]).unwrap_err(), guard::UNCHECKED);
        let long = Clip { at: [0.0, 0.0, 4.0, 16_400.0], zoom: 1.5, cut: false };
        assert_eq!(mask_clip(white(4, 16_400), &long, &checks(&after, &after), [0.0, 1000.0]).unwrap_err(), guard::UNCHECKED);
        let none = found(&[], [0.0, 0.0], view, 1.5);
        let checks = [none.clone(), found(&[], [0.0, 7.0], view, 1.5), none];
        assert!(mask_clip(white(300, 4400), &clip, &checks, [0.0, 9.0]).is_ok(), "with nothing to paint over the page may move");
    }

    #[test]
    fn a_check_without_where_the_page_was_paints_nothing_it_could_miss() {
        let whole = json!({ "secret": false, "rects": [], "foreign": [], "width": 800, "ratio": 2, "scroll": [0, 10], "view": [0, 0, 785, 1] });
        assert_eq!(Found::of(&Ok(whole.clone()), false).unwrap().scroll, [0.0, 10.0]);
        for key in ["rects", "foreign", "ratio", "scroll", "view"] {
            let mut part = whole.clone();
            part.as_object_mut().unwrap().remove(key);
            assert_eq!(Found::of(&Ok(part), true).unwrap_err(), guard::UNCHECKED, "{key}");
        }
        let mut none = whole;
        none["ratio"] = json!(0);
        assert_eq!(Found::of(&Ok(none), false).unwrap_err(), guard::UNCHECKED);
        assert!(check().contains("devicePixelRatio") && check().contains("visualViewport") && check().contains("[scrollX, scrollY]"));
    }

    /// A page with no browser: what its channel is asked is kept, and answered by hand.
    #[cfg(feature = "test-support")]
    mod flow {
        use super::*;
        use crate::web::{self, Profile};

        struct Rig {
            page: Rc<Shared>,
            sent: Rc<RefCell<VecDeque<Value>>>,
            heard: async_channel::Receiver<(gpui::SharedString, Heard)>,
            dir: tempfile::TempDir,
        }

        fn rig() -> Rig {
            let dir = tempfile::tempdir().unwrap();
            let profile = Profile::of("browser", "s", &dir.path().join("plugin-storage"));
            let (tell, heard) = web::testing::tell();
            let page = Shared::new(tell, &profile, false, true, None, None);
            let sent: Rc<RefCell<VecDeque<Value>>> = Rc::default();
            let into = sent.clone();
            let channel = Channel::to(move |message| {
                into.borrow_mut().push_back(serde_json::from_slice(message).unwrap());
                true
            });
            page.agent.channel.replace(Some(Rc::new(channel)));
            page.agent.guarded.set(true);
            page.agent.contexts.borrow_mut().main_frame_is("MAIN".into());
            page.committed.replace("https://a.example/".into());
            let rig = Rig { page, sent, heard, dir };
            rig.document(10);
            rig
        }

        impl Rig {
            /// A document's worlds come, numbered from `id`.
            fn document(&self, id: i64) {
                for (id, default, name) in [(id, true, ""), (id + 1, false, WORLD), (id + 2, false, PLUGIN_WORLD)] {
                    let params = json!({ "context": context(id, &format!("u{id}"), "MAIN", default, name) });
                    heard(&self.page, Incoming::Event { method: "Runtime.executionContextCreated".into(), params, session: None });
                }
            }

            /// The next requests, which are all there are: their methods, and the first's parameters.
            fn asked(&self) -> Vec<(String, Value, u64)> {
                let sent = std::mem::take(&mut *self.sent.borrow_mut());
                sent.into_iter().map(|one| (one["method"].as_str().unwrap().to_owned(), one["params"].clone(), one["id"].as_u64().unwrap())).collect()
            }

            fn answer(&self, id: u64, result: Result<Value, String>) {
                heard(&self.page, Incoming::Answer { id, result });
            }

            /// The answer of a check that found `rects`, in a page 200 wide scrolled `scroll` down, on a screen of twice the
            /// pixels.
            fn checked(&self, id: u64, rects: Value, scroll: f64) {
                let secret = rects != json!([]);
                let found = json!({ "secret": secret, "rects": rects, "foreign": [[0, 900, 50, 10]], "width": 200, "ratio": 2, "scroll": [0, scroll], "view": [0, 0, 200, 1] });
                self.answer(id, Ok(json!({ "result": { "type": "object", "value": found } })));
            }

            fn pictured(&self, id: u64, width: u32, height: u32) {
                self.answer(id, Ok(json!({ "data": base64::engine::general_purpose::STANDARD.encode(white(width, height)) })));
            }

            /// What the plugin was told, as a picture is painted on a thread of its own.
            fn told(&self) -> (u64, Result<Value, String>) {
                let until = Instant::now() + Duration::from_secs(20);
                while Instant::now() < until {
                    if let Ok((_, Heard::Result { token, result })) = self.heard.try_recv() {
                        return (token, result);
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                panic!("nothing was told");
            }
        }

        fn methods(asked: &[(String, Value, u64)]) -> Vec<&str> {
            asked.iter().map(|(method, _, _)| method.as_str()).collect()
        }

        /// Has a whole page's picture taken up to its check after, and answers what is left to answer: that check, and the
        /// metrics with it.
        fn whole_to_the_last_check(rig: &Rig, rects: Value, during: Value) -> [u64; 2] {
            let asked = rig.asked();
            assert_eq!(methods(&asked), ["Emulation.setScrollbarsHidden", "Runtime.evaluate"]);
            assert_eq!((&asked[0].1, &asked[1].1["uniqueContextId"]), (&json!({ "hidden": true }), &json!("u11")), "in Wings' world");
            rig.checked(asked[1].2, rects, 100.0);
            let asked = rig.asked();
            assert_eq!(methods(&asked), ["Page.getLayoutMetrics"]);
            rig.answer(asked[0].2, Ok(metrics(0.0, 100.0, [200.0, 3000.0], 1.0)));
            let asked = rig.asked();
            assert_eq!(methods(&asked), ["Page.captureScreenshot", "Runtime.evaluate"], "the check runs with the page as it is for the picture");
            assert_eq!(asked[0].1, json!({ "format": "png", "captureBeyondViewport": true, "clip": { "x": 0.0, "y": 0.0, "width": 200.0, "height": 3000.0, "scale": 1 } }));
            rig.checked(asked[1].2, during, 100.0);
            rig.pictured(asked[0].2, 400, 6000);
            let asked = rig.asked();
            assert_eq!(methods(&asked), ["Runtime.evaluate", "Page.getLayoutMetrics"]);
            [asked[0].2, asked[1].2]
        }

        const FULL: fn() -> WebShot = || WebShot { full_page: true, ..Default::default() };

        #[test]
        fn a_whole_page_has_its_field_below_what_shows_painted_over_at_its_place_in_the_document() {
            let rig = rig();
            screenshot(&rig.page, &FULL(), 7);
            let field = json!([[20, 1900, 100, 30]]);
            // It is elsewhere before, with the page's scrollbar.
            let [check, page] = whole_to_the_last_check(&rig, json!([[10, 1900, 100, 30]]), field.clone());
            rig.checked(check, field, 100.0);
            rig.answer(page, Ok(metrics(0.0, 100.0, [200.0, 3000.0], 1.0)));
            assert_eq!(rig.asked().iter().map(|(method, params, _)| (method.clone(), params.clone())).collect::<Vec<_>>(), [("Emulation.setScrollbarsHidden".to_owned(), json!({ "hidden": false }))]);
            let (token, saved) = rig.told();
            let saved = saved.unwrap();
            assert_eq!((token, saved["width"].as_u64(), saved["height"].as_u64(), saved.get("cut")), (7, Some(400), Some(6000), None), "a whole page keeps up to 8000");
            let path = saved["path"].as_str().unwrap();
            assert!(web::snapshot::attach(&rig.page.web_dir, path).is_ok());
            let out = opened(&std::fs::read(path).unwrap());
            for (x, y) in [(41, 4001), (238, 4058), (21, 4030)] {
                assert_eq!(*out.get_pixel(x, y), GREY, "{x},{y}: 2000 down the document, on a screen of twice the pixels");
            }
            for (x, y) in [(41, 3801), (41, 100), (300, 4030), (41, 4080)] {
                assert_eq!(*out.get_pixel(x, y), WHITE, "{x},{y}");
            }
            assert_eq!(*out.get_pixel(10, 2010), WHITE, "a frame that holds none");
        }

        /// A frame of another site that said it holds one is painted whole, also when it says so as the picture is taken.
        #[test]
        fn a_whole_pages_frames_of_other_sites_are_painted_over_once_one_holds_a_secret_field() {
            let rig = rig();
            screenshot(&rig.page, &FULL(), 1);
            let [check, page] = whole_to_the_last_check(&rig, json!([]), json!([]));
            rig.page.agent.seen.note(rig.page.agent.contexts.borrow().doc(), true);
            rig.checked(check, json!([]), 100.0);
            rig.answer(page, Ok(metrics(0.0, 100.0, [200.0, 3000.0], 1.0)));
            let saved = rig.told().1.unwrap();
            let out = opened(&std::fs::read(saved["path"].as_str().unwrap()).unwrap());
            assert_eq!((*out.get_pixel(10, 2010), *out.get_pixel(10, 1980)), (GREY, WHITE), "900 down the viewport, 1000 down the document");
        }

        #[test]
        fn a_whole_page_is_refused_when_its_fields_cant_be_placed() {
            let field = json!([[20, 1900, 100, 30]]);
            let refused = |during: Value, last: &dyn Fn(&Rig, [u64; 2])| {
                let rig = rig();
                screenshot(&rig.page, &FULL(), 1);
                let left = whole_to_the_last_check(&rig, field.clone(), during);
                last(&rig, left);
                assert!(rig.asked().iter().any(|(method, params, _)| method == "Emulation.setScrollbarsHidden" && params["hidden"] == false), "its scrollbars are back");
                rig.told().1.unwrap_err()
            };
            let page = || Ok(metrics(0.0, 100.0, [200.0, 3000.0], 1.0));
            let moved = refused(json!([[20, 1910, 100, 30]]), &|rig, [check, at]| {
                rig.checked(check, field.clone(), 100.0);
                rig.answer(at, page());
            });
            assert_eq!(moved, guard::MOVED, "it moved as the picture was taken");
            let unchecked = refused(field.clone(), &|rig, [check, at]| {
                rig.answer(check, Err("Cannot find context with specified id".into()));
                rig.answer(at, page());
            });
            assert_eq!(unchecked, guard::UNCHECKED);
            let unplaced = refused(field.clone(), &|rig, [check, at]| {
                rig.checked(check, field.clone(), 100.0);
                rig.answer(at, Ok(metrics(1300.0, 100.0, [3000.0, 3000.0], 1.0)));
            });
            assert_eq!(unplaced, guard::MOVED, "a document that begins at its right");
            let unknown = refused(field.clone(), &|rig, [check, at]| {
                rig.checked(check, field.clone(), 100.0);
                rig.answer(at, Err("no metrics".into()));
            });
            assert_eq!(unknown, "no metrics");
        }

        #[test]
        fn no_picture_is_taken_of_a_page_the_check_cant_look_at() {
            for shot in [WebShot::default(), FULL()] {
                let rig = rig();
                screenshot(&rig.page, &shot, 1);
                let check = rig.asked().pop().unwrap().2;
                rig.answer(check, Ok(json!({ "result": { "type": "object", "value": { "secret": false } } })));
                assert_eq!(rig.told().1, Err(guard::UNCHECKED.into()));
                let after = rig.asked();
                assert!(!methods(&after).contains(&"Page.captureScreenshot"), "{after:?}");
                // The next one may begin.
                screenshot(&rig.page, &WebShot::default(), 2);
                assert_eq!(methods(&rig.asked()), ["Runtime.evaluate"]);
            }
            let rig = rig();
            rig.page.agent.guarded.set(false);
            screenshot(&rig.page, &FULL(), 1);
            assert_eq!((rig.told().1, rig.asked().len()), (Err(guard::UNCHECKED.into()), 0));
        }

        #[test]
        fn a_picture_of_what_shows_is_asked_for_as_it_was_and_none_of_an_imported_site_is_told() {
            let rig = rig();
            screenshot(&rig.page, &WebShot::default(), 3);
            let asked = rig.asked();
            assert_eq!(methods(&asked), ["Runtime.evaluate"]);
            rig.checked(asked[0].2, json!([[20, 50, 100, 30]]), 0.0);
            let asked = rig.asked();
            assert_eq!((methods(&asked), &asked[0].1), (vec!["Page.captureScreenshot"], &json!({ "format": "png" })));
            rig.pictured(asked[0].2, 400, 600);
            let asked = rig.asked();
            assert_eq!(methods(&asked), ["Runtime.evaluate"]);
            rig.checked(asked[0].2, json!([]), 0.0);
            assert!(rig.asked().is_empty());
            let saved = rig.told().1.unwrap();
            let out = opened(&std::fs::read(saved["path"].as_str().unwrap()).unwrap());
            assert_eq!((*out.get_pixel(41, 101), *out.get_pixel(300, 101)), (GREY, WHITE));

            // The page is one signed in with imports by the time the picture came.
            screenshot(&rig.page, &WebShot::default(), 4);
            rig.checked(rig.asked()[0].2, json!([]), 0.0);
            web::note_imported(&rig.page.web_dir, ["a.example".to_owned()]).unwrap();
            rig.pictured(rig.asked()[0].2, 400, 600);
            assert_eq!(rig.told(), (4, Err(web::IMPORTED.into())));
        }

        /// Two pictures at once came out wrong and left the page shown at one's place (measured in 158).
        #[test]
        fn pictures_take_turns_and_one_that_waited_is_of_the_page_it_was_asked_of() {
            let rig = rig();
            screenshot(&rig.page, &WebShot::default(), 1);
            let first = rig.asked();
            screenshot(&rig.page, &FULL(), 2);
            screenshot(&rig.page, &WebShot::default(), 3);
            assert!(rig.asked().is_empty(), "they wait");
            rig.checked(first[0].2, json!([]), 0.0);
            rig.pictured(rig.asked()[0].2, 400, 600);
            rig.checked(rig.asked()[0].2, json!([]), 0.0);
            assert_eq!(rig.told().0, 1);
            assert_eq!(methods(&rig.asked()), ["Emulation.setScrollbarsHidden", "Runtime.evaluate"], "the next begins");
            // Its document goes: it is told off, and so is the one that waits, of a page that isn't there.
            rig.document(20);
            assert_eq!((rig.told(), rig.told()), ((2, Err(MOVED_ON.into())), (3, Err(MOVED_ON.into()))));
            rig.asked();
            screenshot(&rig.page, &WebShot::default(), 4);
            assert_eq!(methods(&rig.asked()), ["Runtime.evaluate"]);
        }

        /// Chromium never answers a clip's picture of a page that goes to another of its site, and leaves the page shown at
        /// the clip's place, where the next picture's fields aren't (measured in 158).
        #[test]
        fn a_new_document_in_the_middle_of_a_picture_puts_the_pages_view_back() {
            let rig = rig();
            for viewport in [None, Some(json!({ "width": 390, "height": 844, "mobile": true, "touch": true }))] {
                rig.page.agent.emulated.borrow_mut().extend(viewport.clone().map(|viewport| ("viewport".to_owned(), viewport)));
                screenshot(&rig.page, &WebShot { clip: Some([0.0, 0.0, 50.0, 50.0]), ..Default::default() }, 1);
                let asked = rig.asked();
                rig.checked(asked[1].2, json!([]), 100.0);
                rig.answer(rig.asked()[0].2, Ok(metrics(0.0, 100.0, [200.0, 3000.0], 1.0)));
                let taking = rig.asked();
                assert_eq!(taking[0].1["clip"], json!({ "x": 0.0, "y": 100.0, "width": 50.0, "height": 50.0, "scale": 1 }));
                rig.document(if viewport.is_none() { 20 } else { 30 });
                assert_eq!(rig.told().1, Err(MOVED_ON.into()));
                let after = rig.asked();
                let view = if viewport.is_none() { "Emulation.clearDeviceMetricsOverride" } else { "Emulation.setDeviceMetricsOverride" };
                assert_eq!(methods(&after), [view, "Emulation.setScrollbarsHidden"]);
                // An answer that comes after all is no one's.
                rig.pictured(taking[0].2, 100, 100);
                assert!(rig.asked().is_empty() && rig.heard.try_recv().is_err());
            }
        }

        #[test]
        fn a_picture_with_a_path_is_checked_first_and_saved_there_at_its_own_resolution() {
            let rig = rig();
            screenshot(&rig.page, &WebShot { path: Some("/etc/page.png".into()), ..Default::default() }, 1);
            assert!(rig.told().1.is_err_and(|why| why.contains("outside the file roots")));
            assert!(rig.asked().is_empty(), "before anything is asked of the page");

            let path = std::fs::canonicalize(rig.dir.path()).unwrap().join("out/page.png");
            screenshot(&rig.page, &WebShot { full_page: true, path: Some(path.to_string_lossy().into_owned()), ..Default::default() }, 2);
            let asked = rig.asked();
            rig.checked(asked[1].2, json!([]), 0.0);
            rig.answer(rig.asked()[0].2, Ok(metrics(0.0, 0.0, [200.0, 9000.0], 1.0)));
            let asked = rig.asked();
            assert_eq!(asked[0].1["clip"]["height"], 8192.0, "what Chromium can picture");
            rig.checked(asked[1].2, json!([]), 0.0);
            rig.pictured(asked[0].2, 400, 16_384);
            let asked = rig.asked();
            rig.checked(asked[0].2, json!([]), 0.0);
            rig.answer(asked[1].2, Ok(metrics(0.0, 0.0, [200.0, 9000.0], 1.0)));
            assert_eq!(rig.told().1, Ok(json!({ "path": path, "width": 400, "height": 16_384, "cut": true })));
            assert_eq!(opened(&std::fs::read(&path).unwrap()).dimensions(), (400, 16_384));
            assert!(web::snapshot::attach(&rig.page.web_dir, &path.to_string_lossy()).is_err(), "no tool's image");
        }

        fn set(value: Value) -> Map<String, Value> {
            value.as_object().unwrap().clone()
        }

        /// The window's zoom shows on the page over its site's own zoom, which stays as the person set it: Chromium keeps
        /// that for every tab of the site and the next run, so a window at 150% left every site at 150% after it.
        #[test]
        fn a_page_shows_at_the_windows_zoom_without_changing_its_sites_zoom() {
            let rig = rig();
            let site_zoom = |rig: &Rig| {
                rig.page.tell();
                std::iter::from_fn(|| rig.heard.try_recv().ok()).filter_map(|(_, heard)| if let Heard::State(state) = heard { Some(state.zoom) } else { None }).last()
            };
            let before = site_zoom(&rig);
            let at = |zoom| emulate::Zoomed::of(900.0, 600.0, zoom);
            rig.page.show_zoomed(at(1.5));
            let asked = rig.asked();
            assert_eq!(asked.iter().map(|(method, params, _)| (method.as_str(), params.clone())).collect::<Vec<_>>(), [(
                "Emulation.setDeviceMetricsOverride",
                json!({ "width": 600, "height": 400, "deviceScaleFactor": 0, "mobile": false, "scale": 1.5 })
            )]);
            rig.page.show_zoomed(at(1.5));
            assert!(rig.asked().is_empty(), "sent once for each zoom and size");
            assert_eq!(site_zoom(&rig).or(before), before, "the site's zoom is as it was");

            // An agent's viewport shows as it asked, and the window's zoom comes back with it gone.
            emulate(&rig.page, &set(json!({ "viewport": { "width": 390, "height": 844 } })), 1);
            let asked = rig.asked();
            assert_eq!((asked[0].0.as_str(), asked[0].1["width"].clone()), ("Emulation.setDeviceMetricsOverride", json!(390)));
            rig.answer(asked[0].2, Ok(json!({})));
            rig.answer(rig.asked()[0].2, Ok(json!({})));
            rig.told();
            rig.page.show_zoomed(at(2.0));
            assert!(rig.asked().is_empty(), "nothing while the agent's viewport is in force");
            emulate(&rig.page, &set(json!({ "viewport": null })), 2);
            let asked = rig.asked();
            assert_eq!(asked[0].1, json!({ "width": 450, "height": 300, "deviceScaleFactor": 0, "mobile": false, "scale": 2.0 }));
            rig.answer(asked[0].2, Ok(json!({})));
            rig.answer(rig.asked()[0].2, Ok(json!({})));
            rig.told();
            assert!(rig.asked().is_empty(), "already at the window's zoom");

            // Back at 100% the page is as Chromium shows it, and stays so.
            rig.page.show_zoomed(at(1.0));
            assert_eq!(methods(&rig.asked()), ["Emulation.clearDeviceMetricsOverride"]);
            rig.page.show_zoomed(None);
            assert!(rig.asked().is_empty());
            assert_eq!(site_zoom(&rig).or(before), before);
        }

        #[test]
        fn an_emulation_is_sent_in_order_kept_and_told_whole() {
            let rig = rig();
            emulate(&rig.page, &set(json!({ "viewport": { "width": 390, "height": 844, "mobile": true }, "colorScheme": "dark" })), 1);
            for method in ["Emulation.setDeviceMetricsOverride", "Emulation.setTouchEmulationEnabled", "Emulation.setEmulatedMedia"] {
                let asked = rig.asked();
                assert_eq!(methods(&asked), [method], "one after the other");
                rig.answer(asked[0].2, Ok(json!({})));
            }
            let viewport = json!({ "width": 390, "height": 844, "mobile": true, "touch": false });
            assert_eq!(rig.told(), (1, Ok(json!({ "viewport": viewport, "colorScheme": "dark" }))));
            // Two at once: the second is of what the first put in force.
            emulate(&rig.page, &set(json!({ "reducedMotion": "reduce" })), 2);
            emulate(&rig.page, &set(json!({ "colorScheme": null, "contrast": "more" })), 3);
            let asked = rig.asked();
            assert_eq!(asked.len(), 1);
            assert_eq!(asked[0].1["features"], json!([{ "name": "prefers-color-scheme", "value": "dark" }, { "name": "prefers-reduced-motion", "value": "reduce" }]));
            rig.answer(asked[0].2, Ok(json!({})));
            let asked = rig.asked();
            assert_eq!(asked[0].1["features"], json!([{ "name": "prefers-reduced-motion", "value": "reduce" }, { "name": "prefers-contrast", "value": "more" }]));
            rig.answer(asked[0].2, Ok(json!({})));
            assert_eq!(rig.told().0, 2);
            assert_eq!(rig.told(), (3, Ok(json!({ "viewport": viewport, "reducedMotion": "reduce", "contrast": "more" }))));
            // Another page comes: they hold, so nothing is sent again.
            rig.document(20);
            assert!(rig.asked().is_empty());
            emulate(&rig.page, &set(json!({})), 4);
            assert_eq!(rig.told(), (4, Ok(json!({ "viewport": viewport, "reducedMotion": "reduce", "contrast": "more" }))));
        }

        #[test]
        fn an_emulation_that_cant_be_changes_nothing() {
            let rig = rig();
            emulate(&rig.page, &set(json!({ "colorScheme": "dark", "nonsense": 1 })), 1);
            assert!(rig.told().1.is_err_and(|why| why.contains("there is no nonsense")));
            assert!(rig.asked().is_empty());
            // Chromium refuses a later one: the first is as it was again.
            emulate(&rig.page, &set(json!({ "colorScheme": "dark", "cpu": 4 })), 2);
            rig.answer(rig.asked()[0].2, Ok(json!({})));
            rig.answer(rig.asked()[0].2, Err("no".into()));
            assert_eq!(rig.told(), (2, Err("no".into())));
            let undone: Vec<_> = rig.asked().into_iter().map(|(method, params, _)| (method, params)).collect();
            assert_eq!(undone, [("Emulation.setEmulatedMedia".to_owned(), json!({ "media": "", "features": [] })), ("Emulation.setCPUThrottlingRate".to_owned(), json!({ "rate": 1 }))]);
            assert!(rig.page.agent.emulated.borrow().is_empty());
            // It waits for a picture, which sets the page's view, and is refused on the page signed in with imports it is then.
            screenshot(&rig.page, &WebShot::default(), 3);
            let picture = rig.asked();
            emulate(&rig.page, &set(json!({ "cpu": 4 })), 4);
            assert!(rig.asked().is_empty());
            web::note_imported(&rig.page.web_dir, ["a.example".to_owned()]).unwrap();
            rig.answer(picture[0].2, Err("gone".into()));
            assert_eq!((rig.told(), rig.told()), ((3, Err(guard::UNCHECKED.into())), (4, Err(web::IMPORTED.into()))));
            assert!(rig.page.agent.emulated.borrow().is_empty());
        }

        /// A fake place is the page's own script, kept by its identifier, which goes before the next comes and when it is
        /// taken off; the permission is never granted, as Chromium keeps a grant for the site in the person's profile.
        #[test]
        fn a_fake_places_script_is_kept_by_its_identifier_and_goes_before_the_next() {
            let rig = rig();
            let place = |latitude: f64| set(json!({ "geolocation": { "latitude": latitude, "longitude": 15.98 } }));
            let mut all = Vec::new();
            let mut answer = |method: &str, answer: Result<Value, String>| {
                let asked = rig.asked();
                assert_eq!(methods(&asked), [method], "one after the other");
                all.push(method.to_owned());
                rig.answer(asked[0].2, answer);
                asked[0].1.clone()
            };
            emulate(&rig.page, &place(45.8), 1);
            assert_eq!(answer("Emulation.setGeolocationOverride", Ok(json!({}))), json!({ "latitude": 45.8, "longitude": 15.98, "accuracy": 10.0 }));
            let script = answer("Page.addScriptToEvaluateOnNewDocument", Ok(json!({ "identifier": "9" })));
            assert_eq!((&script["runImmediately"], script.get("worldName")), (&json!(true), None), "the page's own world, the document open now too");
            assert_eq!(rig.told(), (1, Ok(json!({ "geolocation": { "latitude": 45.8, "longitude": 15.98, "accuracy": 10.0 } }))));
            assert_eq!(rig.page.agent.place_script.borrow().as_deref(), Some("9"));
            emulate(&rig.page, &place(-33.9), 2);
            assert_eq!(answer("Page.removeScriptToEvaluateOnNewDocument", Ok(json!({}))), json!({ "identifier": "9" }));
            answer("Emulation.setGeolocationOverride", Ok(json!({})));
            answer("Page.addScriptToEvaluateOnNewDocument", Ok(json!({ "identifier": "10" })));
            assert_eq!((rig.told().0, rig.page.agent.place_script.borrow().clone()), (2, Some("10".into())));
            // Chromium refuses the next one after the script went: the place before is back, by a script of its own.
            emulate(&rig.page, &place(10.0), 3);
            answer("Page.removeScriptToEvaluateOnNewDocument", Ok(json!({})));
            answer("Emulation.setGeolocationOverride", Err("no".into()));
            assert_eq!(rig.told(), (3, Err("no".into())));
            let undone = rig.asked();
            assert_eq!(methods(&undone), ["Emulation.setGeolocationOverride", "Page.addScriptToEvaluateOnNewDocument"]);
            assert_eq!(undone[0].1["latitude"], -33.9);
            rig.answer(undone[1].2, Ok(json!({ "identifier": "11" })));
            assert_eq!(rig.page.agent.place_script.borrow().as_deref(), Some("11"));
            emulate(&rig.page, &set(json!({ "geolocation": null })), 4);
            assert_eq!(answer("Page.removeScriptToEvaluateOnNewDocument", Ok(json!({}))), json!({ "identifier": "11" }));
            answer("Emulation.clearGeolocationOverride", Ok(json!({})));
            assert_eq!((rig.told(), rig.page.agent.place_script.borrow().clone()), ((4, Ok(json!({}))), None));
            assert!(all.iter().all(|method| !method.contains("Permission")), "{all:?}");
        }

        fn requested(rig: &Rig, id: &str, url: &str, kind: &str) {
            let params = json!({ "requestId": id, "frameId": "MAIN", "resourceType": kind, "request": { "url": url, "method": "GET", "headers": {} } });
            heard(&rig.page, Incoming::Event { method: "Fetch.requestPaused".into(), params, session: None });
        }

        /// Each data request a mock paused is answered at once and counted; a script or a page itself never is, and none is
        /// on a page that showed a password or on a site signed in with imported cookies.
        #[test]
        fn mocks_pause_their_data_requests_answer_each_and_count_them() {
            let rig = rig();
            let mocks = vec![set(json!({ "url": "https://api.test/*", "status": 599, "body": "{}" })), set(json!({ "url": "*.png", "fail": true }))];
            mock(&rig.page, Some(&mocks), 1);
            let asked = rig.asked();
            assert_eq!((methods(&asked), &asked[0].1["patterns"][1]), (vec!["Fetch.enable"], &json!({ "urlPattern": "*.png", "resourceType": "XHR", "requestStage": "Request" })));
            rig.answer(asked[0].2, Ok(json!({})));
            assert_eq!(rig.told().1.unwrap()[1], json!({ "url": "*.png", "site": "https://a.example", "fail": true, "hits": 0 }));
            requested(&rig, "r1", "https://api.test/users", "XHR");
            let asked = rig.asked();
            assert_eq!((methods(&asked), &asked[0].1["requestId"], &asked[0].1["responseCode"]), (vec!["Fetch.fulfillRequest"], &json!("r1"), &json!(599)));
            // Chromium has no reason phrase for that status, and takes the response only with one.
            rig.answer(asked[0].2, Err("Invalid http status code or phrase".into()));
            let again = rig.asked();
            assert_eq!((methods(&again), &again[0].1["responsePhrase"], &again[0].1["body"]), (vec!["Fetch.fulfillRequest"], &json!(mock::PHRASE), &asked[0].1["body"]));
            for (id, kind) in [("r2", "Document"), ("r3", "Script"), ("r4", "Stylesheet")] {
                requested(&rig, id, "https://api.test/app", kind);
                assert_eq!(methods(&rig.asked()), ["Fetch.continueRequest"], "a {kind} is the site's own");
            }
            // They hold on the next page of the site.
            rig.page.committed.replace("https://a.example/next".into());
            rig.document(20);
            requested(&rig, "r5", "https://cdn.test/a.png", "XHR");
            assert_eq!(methods(&rig.asked()), ["Fetch.failRequest"]);
            mock(&rig.page, None, 2);
            let listed = rig.told().1.unwrap();
            assert_eq!((&listed[0]["hits"], &listed[1]["hits"], &listed[0]["site"]), (&json!(1), &json!(1), &json!("https://a.example")));
            assert!(rig.asked().is_empty(), "listing changes nothing");
            // Not in a document that showed a password field.
            rig.page.agent.seen.note(rig.page.agent.contexts.borrow().doc(), false);
            requested(&rig, "r6", "https://api.test/users", "XHR");
            assert_eq!(methods(&rig.asked()), ["Fetch.continueRequest"]);
            rig.document(30);
            requested(&rig, "r7", "https://api.test/users", "XHR");
            assert_eq!(methods(&rig.asked()), ["Fetch.fulfillRequest"], "the next document is answered again");
            // Not on a site signed in with imported cookies.
            web::note_imported(&rig.page.web_dir, ["a.example".to_owned()]).unwrap();
            requested(&rig, "r8", "https://api.test/users", "XHR");
            assert_eq!(methods(&rig.asked()), ["Fetch.continueRequest"]);
        }

        /// Mocks set on one site answer nothing once the tab is on another, which never asked for them, and count nothing
        /// there; back on their site they answer again.
        #[test]
        fn mocks_answer_only_on_the_site_they_were_set_on() {
            let rig = rig();
            mock(&rig.page, Some(&[set(json!({ "url": "https://api.test/*", "body": "{}" }))]), 1);
            rig.answer(rig.asked()[0].2, Ok(json!({})));
            assert_eq!(rig.told().1.unwrap()[0]["site"], "https://a.example");
            for other in ["https://b.example/", "http://a.example/", "https://a.example:8443/", "about:blank"] {
                rig.page.committed.replace(other.into());
                requested(&rig, "r1", "https://api.test/users", "XHR");
                assert_eq!(methods(&rig.asked()), ["Fetch.continueRequest"], "{other}");
            }
            rig.page.committed.replace("https://a.example/again".into());
            requested(&rig, "r2", "https://api.test/users", "XHR");
            assert_eq!(methods(&rig.asked()), ["Fetch.fulfillRequest"]);
            mock(&rig.page, None, 2);
            assert_eq!(rig.told().1.unwrap()[0]["hits"], 1, "only the one on its site");
            // Set again on another site, they are that site's.
            rig.page.committed.replace("https://b.example/".into());
            mock(&rig.page, Some(&[set(json!({ "url": "*" }))]), 3);
            rig.answer(rig.asked()[0].2, Ok(json!({})));
            assert_eq!(rig.told().1.unwrap()[0]["site"], "https://b.example");
            // A page with no site of its own takes none.
            rig.page.committed.replace("about:blank".into());
            mock(&rig.page, Some(&[set(json!({ "url": "*" }))]), 4);
            assert_eq!(rig.told(), (4, Err(MOCK_NO_SITE.into())));
            assert!(rig.asked().is_empty());
            assert_eq!(rig.page.agent.mocks.borrow().site.as_deref(), Some("https://b.example"), "the ones before are in force");
        }

        #[test]
        fn mocks_chromium_wont_take_change_nothing_and_none_turn_the_domain_off() {
            let rig = rig();
            let one = vec![set(json!({ "url": "*" }))];
            mock(&rig.page, Some(&one), 1);
            rig.answer(rig.asked()[0].2, Ok(json!({})));
            assert_eq!(rig.told().0, 1);
            mock(&rig.page, Some(&[set(json!({ "url": "*" })), set(json!({ "url": "" }))]), 2);
            assert!(rig.told().1.is_err_and(|why| why.contains("mocks[1]: url")));
            assert!(rig.asked().is_empty(), "nothing is asked of a list it can't take");
            mock(&rig.page, Some(&[set(json!({ "url": "*.js" }))]), 3);
            rig.answer(rig.asked()[0].2, Err("no".into()));
            assert_eq!(rig.told(), (3, Err("no".into())));
            assert_eq!(rig.page.agent.mocks.borrow().list[0].url, "*", "the ones before are in force");
            // None hold for no site, on any page.
            rig.page.committed.replace("about:blank".into());
            mock(&rig.page, Some(&[]), 4);
            let asked = rig.asked();
            assert_eq!(methods(&asked), ["Fetch.disable"]);
            rig.answer(asked[0].2, Ok(json!({})));
            assert_eq!((rig.told(), rig.page.agent.mocks.borrow().clone()), ((4, Ok(json!([]))), mock::Mocks::default()));
        }

        /// Chromium answers a removal before the list it took off, which waits for a page kept busy: what that list was put
        /// over is never back on, whatever it answers.
        #[test]
        fn a_removal_of_mocks_holds_though_the_list_it_took_off_answers_after_it() {
            let rig = rig();
            mock(&rig.page, Some(&[set(json!({ "url": "https://api.test/first" }))]), 1);
            rig.answer(rig.asked()[0].2, Ok(json!({})));
            assert!(rig.told().1.is_ok());
            mock(&rig.page, Some(&[set(json!({ "url": "https://api.test/*" }))]), 2);
            mock(&rig.page, Some(&[]), 3);
            let asked = rig.asked();
            assert_eq!(methods(&asked), ["Fetch.enable", "Fetch.disable"], "in the order they came");
            requested(&rig, "r1", "https://api.test/first", "XHR");
            assert_eq!(methods(&rig.asked()), ["Fetch.continueRequest"], "nothing answers from the moment it was sent");
            assert!(rig.heard.is_empty(), "told once Chromium took it");
            rig.answer(asked[1].2, Ok(json!({})));
            assert_eq!(rig.told(), (3, Ok(json!([]))));
            rig.answer(asked[0].2, Err("no".into()));
            assert_eq!((rig.told(), rig.page.agent.mocks.borrow().clone()), ((2, Err("no".into())), mock::Mocks::default()));
            // One Chromium refuses leaves nothing on either.
            mock(&rig.page, Some(&[set(json!({ "url": "*" }))]), 4);
            rig.answer(rig.asked()[0].2, Ok(json!({})));
            mock(&rig.page, Some(&[]), 5);
            rig.answer(rig.asked()[0].2, Err("gone".into()));
            assert!(rig.page.agent.mocks.borrow().list.is_empty());
        }

        fn points(url: &str) -> Vec<Map<String, Value>> {
            vec![set(json!({ "url": url, "line": 3, "expression": "user.id" }))]
        }

        fn parsed(rig: &Rig, id: &str, context: i64, url: &str) {
            let params = json!({ "scriptId": id, "url": url, "executionContextId": context, "startLine": 0, "endLine": 99, "scriptLanguage": "JavaScript" });
            heard(&rig.page, Incoming::Event { method: "Debugger.scriptParsed".into(), params, session: None });
        }

        /// The next request, which is all there is.
        fn next(rig: &Rig, method: &str) -> (Value, u64) {
            let asked = rig.asked();
            assert_eq!(methods(&asked), [method]);
            (asked[0].1.clone(), asked[0].2)
        }

        /// Has a list checked and the debugger turned on, which tells of `scripts` on the way: what is asked then.
        fn turned_on(rig: &Rig, scripts: &[(&str, i64)]) -> Vec<(String, Value, u64)> {
            rig.checked(next(rig, "Runtime.evaluate").1, json!([]), 0.0);
            // What the list before it left is taken off first, and not waited for.
            let mut asked = rig.asked();
            let skip = asked.pop().unwrap();
            assert_eq!((skip.0.as_str(), &skip.1), ("Debugger.setSkipAllPauses", &json!({ "skip": true })), "before it is on");
            rig.answer(skip.2, Ok(json!({})));
            let on = next(rig, "Debugger.enable").1;
            for (id, context) in scripts {
                parsed(rig, id, *context, "https://a.example/app.js");
            }
            rig.answer(on, Ok(json!({})));
            let (active, id) = next(rig, "Debugger.setBreakpointsActive");
            assert_eq!(active, json!({ "active": true }));
            rig.answer(id, Ok(json!({})));
            asked
        }

        /// One logpoint on, bound as `b1`, in the document whose contexts are 10 to 12.
        fn logging() -> Rig {
            let rig = rig();
            logpoints(&rig.page, Some(&points("app.js")), 1);
            assert!(turned_on(&rig, &[("7", 10)]).is_empty());
            rig.answer(next(&rig, "Debugger.setBreakpoint").1, Ok(json!({ "breakpointId": "b1" })));
            assert_eq!(rig.told().1.unwrap()[0]["bound"], 1);
            rig
        }

        fn off(rig: &Rig) -> Vec<(String, Value)> {
            rig.asked().into_iter().map(|(method, params, _)| (method, params)).collect()
        }

        /// What takes `b1` off: first all at once, which reaches a page kept busy.
        fn taken_off() -> Vec<(String, Value)> {
            vec![
                ("Debugger.setBreakpointsActive".into(), json!({ "active": false })),
                ("Debugger.removeBreakpoint".into(), json!({ "breakpointId": "b1" })),
                ("Debugger.disable".into(), json!({})),
            ]
        }

        /// A logpoint is an agent's code in the page's own world. It is set only in scripts of that world, in the main frame's
        /// document that was checked: never in Wings' worlds, an extension's, or a frame's.
        #[test]
        fn logpoints_are_set_in_the_checked_documents_own_scripts_alone() {
            let rig = rig();
            let mut extension = context(40, "x40", "MAIN", false, "Password manager");
            extension["origin"] = json!("chrome-extension://nngceckbapebfimnlniiiahkandclblb");
            for made in [extension, context(41, "f41", "SUB", true, "")] {
                heard(&rig.page, Incoming::Event { method: "Runtime.executionContextCreated".into(), params: json!({ "context": made }), session: None });
            }
            logpoints(&rig.page, Some(&points("app.js")), 1);
            let check = rig.asked();
            assert_eq!((methods(&check), &check[0].1["uniqueContextId"]), (vec!["Runtime.evaluate"], &json!("u11")), "in Wings' world");
            rig.sent.borrow_mut().push_back(json!({ "id": check[0].2, "method": "Runtime.evaluate", "params": {} }));
            // The page's own, Wings' and the plugin's worlds, an extension's, a frame's, and none that is known.
            assert!(turned_on(&rig, &[("7", 10), ("8", 11), ("9", 12), ("10", 40), ("11", 41), ("12", 99)]).is_empty());
            let (set_there, id) = next(&rig, "Debugger.setBreakpoint");
            assert_eq!(set_there["location"], json!({ "scriptId": "7", "lineNumber": 2 }));
            assert!(set_there["condition"].as_str().unwrap().contains("[logpoint app.js:3]"));
            assert!(rig.heard.is_empty(), "told once it is set");
            rig.answer(id, Ok(json!({ "breakpointId": "b1" })));
            assert_eq!(rig.told(), (1, Ok(json!([{ "url": "app.js", "line": 3, "column": null, "expression": "user.id", "site": "https://a.example", "bound": 1 }]))));
            // A script that comes later, one of another address, and one V8 can't set it in.
            parsed(&rig, "20", 10, "https://a.example/lazy/app.js");
            rig.answer(next(&rig, "Debugger.setBreakpoint").1, Err("Could not resolve breakpoint".into()));
            parsed(&rig, "21", 10, "https://a.example/other.js");
            parsed(&rig, "22", 11, "https://a.example/app.js");
            assert!(rig.asked().is_empty());
            logpoints(&rig.page, None, 2);
            assert_eq!((rig.told().1.unwrap()[0]["bound"].clone(), rig.asked().len()), (json!(1), 0), "listing changes nothing");
        }

        #[test]
        fn a_list_of_logpoints_replaces_the_one_before_and_an_empty_one_takes_them_off() {
            let rig = logging();
            logpoints(&rig.page, Some(&points("other.js")), 2);
            let before: Vec<(String, Value)> = turned_on(&rig, &[]).into_iter().map(|(method, params, _)| (method, params)).collect();
            assert_eq!(before, taken_off(), "the one before goes first");
            assert_eq!(rig.told().1.unwrap()[0], json!({ "url": "other.js", "line": 3, "column": null, "expression": "user.id", "site": "https://a.example", "bound": 0 }));
            // One it can't take, one on a page with no site: the one before stays.
            logpoints(&rig.page, Some(&[set(json!({ "url": "a.js", "line": 0, "expression": "1" }))]), 3);
            assert!(rig.told().1.is_err_and(|why| why.contains("points[0]: line")));
            assert!(rig.asked().is_empty());
            assert_eq!(rig.page.agent.logpoints.borrow().list[0].url, "other.js");
            logpoints(&rig.page, Some(&[]), 4);
            let asked = rig.asked();
            assert_eq!(methods(&asked), ["Debugger.setBreakpointsActive", "Debugger.disable"]);
            assert!(rig.heard.is_empty(), "told once none can run");
            rig.answer(asked[0].2, Ok(json!({})));
            assert_eq!(rig.told(), (4, Ok(json!([]))), "not waiting for what a busy page does only once it is free");
            assert!(rig.page.agent.logpoints.borrow().site.is_none());
            // Chromium refuses the debugger: none are on.
            logpoints(&rig.page, Some(&points("app.js")), 5);
            rig.checked(next(&rig, "Runtime.evaluate").1, json!([]), 0.0);
            rig.answer(rig.asked().last().unwrap().2, Err("no".into()));
            assert_eq!(rig.told(), (5, Err("no".into())));
            assert!(rig.page.agent.logpoints.borrow().list.is_empty());
            rig.asked();
            rig.page.committed.replace("about:blank".into());
            logpoints(&rig.page, Some(&points("app.js")), 6);
            assert_eq!(rig.told(), (6, Err(LOGPOINT_NO_SITE.into())));
        }

        /// As an agent's script in the page's own world: not on a page that shows a password field, has shown one, or is on a
        /// site signed in with imported cookies, and not once the check came late.
        #[test]
        fn logpoints_are_refused_where_a_script_in_the_pages_world_is() {
            let rig = rig();
            logpoints(&rig.page, Some(&points("app.js")), 1);
            rig.checked(next(&rig, "Runtime.evaluate").1, json!([[10, 10, 100, 20]]), 0.0);
            assert_eq!((rig.told(), rig.asked().len()), ((1, Err(guard::SECRET_FIELDS.into())), 0));
            logpoints(&rig.page, Some(&points("app.js")), 2);
            assert_eq!((rig.told(), rig.asked().len()), ((2, Err(guard::SECRET_FIELDS.into())), 0), "one it showed before");
            rig.document(20);
            logpoints(&rig.page, Some(&points("app.js")), 3);
            let check = next(&rig, "Runtime.evaluate").1;
            rig.document(30);
            rig.checked(check, json!([]), 0.0);
            assert_eq!((rig.told(), rig.asked().len()), ((3, Err(MOVED_ON.into())), 0));
            web::note_imported(&rig.page.web_dir, ["a.example".to_owned()]).unwrap();
            logpoints(&rig.page, Some(&points("app.js")), 4);
            assert_eq!((rig.told(), rig.asked().len()), ((4, Err(web::IMPORTED.into())), 0));
        }

        /// Wings takes them off with no agent asking: as a frame's watch says it holds a password field, as a check finds one, as
        /// the page goes to another origin or its site is signed in with imported cookies, and as a document that showed one
        /// comes back.
        #[test]
        fn logpoints_come_off_as_soon_as_the_page_may_not_have_them() {
            let told_of = |rig: &Rig| heard(&rig.page, Incoming::Event { method: "Runtime.bindingCalled".into(), params: json!({ "name": GUARD_BINDING, "payload": "1", "executionContextId": 11 }), session: None });
            let rig = logging();
            told_of(&rig);
            assert_eq!(off(&rig), taken_off(), "a field showed");
            logpoints(&rig.page, None, 9);
            assert_eq!(rig.told(), (9, Ok(json!([]))));
            parsed(&rig, "30", 10, "https://a.example/app.js");
            assert!(rig.asked().is_empty(), "and no script that comes gets one");

            let rig = logging();
            input(&rig.page, &[WebInput::Text("a".into())], 2);
            rig.checked(next(&rig, "Runtime.evaluate").1, json!([[10, 10, 100, 20]]), 0.0);
            assert_eq!(off(&rig), taken_off(), "a check found one");

            for other in ["https://b.example/", "http://a.example/", "https://a.example:8443/", "about:blank"] {
                let rig = logging();
                rig.page.committed(other.into());
                assert_eq!(off(&rig), taken_off(), "{other}");
            }
            let rig = logging();
            rig.page.committed("https://a.example/next".into());
            assert!(off(&rig).is_empty(), "the same site");

            let rig = logging();
            web::note_imported(&rig.page.web_dir, ["a.example".to_owned()]).unwrap();
            super::super::super::page::tell_all(&rig.page.profile);
            assert_eq!(off(&rig), taken_off(), "its site is signed in with imported cookies now");

            // Back to a document kept since: which it was isn't known.
            let rig = logging();
            rig.page.agent.seen.note(rig.page.agent.contexts.borrow().doc() - 1, false);
            let event = |method: &str, params: Value| heard(&rig.page, Incoming::Event { method: method.into(), params, session: None });
            event("Runtime.executionContextsCleared", json!({}));
            event("Runtime.executionContextCreated", json!({ "context": context(51, "u51", "MAIN", false, WORLD) }));
            event("Runtime.executionContextCreated", json!({ "context": context(50, "u50", "MAIN", true, "") }));
            assert!(rig.page.agent.logpoints.borrow().site.is_none(), "it may have shown one");
        }

        /// A logpoint of a script two pages share ran in a sign-in page as that loaded, before its password field was there for
        /// anything to find: none is set in another document until it has loaded and was checked, as an agent's script isn't run.
        #[test]
        fn the_next_document_of_the_site_has_them_once_it_has_loaded_and_was_checked() {
            let rig = logging();
            rig.page.committed("https://a.example/next".into());
            rig.document(20);
            parsed(&rig, "60", 20, "https://a.example/app.js");
            assert!(rig.asked().is_empty(), "not as it loads");
            logpoints(&rig.page, None, 2);
            assert_eq!(rig.told().1.unwrap()[0]["bound"], 0);
            rearm(&rig.page);
            assert!(rig.asked().is_empty(), "it is still loading");
            rig.page.settle("https://a.example/next");
            rearm(&rig.page);
            let check = rig.asked();
            assert_eq!((methods(&check), &check[0].1["uniqueContextId"]), (vec!["Runtime.evaluate"], &json!("u21")));
            rig.checked(check[0].2, json!([]), 0.0);
            let (there, id) = next(&rig, "Debugger.setBreakpoint");
            assert_eq!(there["location"]["scriptId"], "60");
            rig.answer(id, Ok(json!({ "breakpointId": "b2" })));
            parsed(&rig, "61", 20, "https://a.example/lazy/app.js");
            rig.answer(next(&rig, "Debugger.setBreakpoint").1, Ok(json!({ "breakpointId": "b3" })));
            rearm(&rig.page);
            assert!(rig.asked().is_empty(), "once");
            logpoints(&rig.page, None, 3);
            assert_eq!(rig.told().1.unwrap()[0]["bound"], 2);
            // One with a password field: none are set, and they are off.
            rig.document(30);
            parsed(&rig, "70", 30, "https://a.example/app.js");
            rearm(&rig.page);
            rig.checked(next(&rig, "Runtime.evaluate").1, json!([[10, 10, 100, 20]]), 0.0);
            assert_eq!(off(&rig).iter().map(|(method, _)| method.as_str()).collect::<Vec<_>>(), ["Debugger.setBreakpointsActive", "Debugger.disable"]);
            assert!(rig.page.agent.logpoints.borrow().site.is_none());
        }

        /// An agent kept its page busy, so that the check for its logpoints waited, and the person was asked to sign in: the
        /// removal sent meanwhile holds, whatever of the list it took off is answered later, and is told once none can run.
        #[test]
        fn a_removal_of_logpoints_holds_though_the_list_it_took_off_is_still_being_set() {
            // While it is checked.
            let rig = rig();
            logpoints(&rig.page, Some(&points("app.js")), 1);
            let check = next(&rig, "Runtime.evaluate").1;
            logpoints(&rig.page, Some(&[]), 2);
            assert_eq!(rig.told(), (2, Ok(json!([]))), "nothing was on");
            rig.checked(check, json!([]), 0.0);
            assert_eq!((rig.told(), rig.asked().len()), ((1, Err(LOGPOINT_OFF.into())), 0));

            // While the debugger is turned on.
            logpoints(&rig.page, Some(&points("app.js")), 3);
            rig.checked(next(&rig, "Runtime.evaluate").1, json!([]), 0.0);
            rig.answer(next(&rig, "Debugger.setSkipAllPauses").1, Ok(json!({})));
            let on = next(&rig, "Debugger.enable").1;
            logpoints(&rig.page, Some(&[]), 4);
            let stop = rig.asked();
            assert_eq!(methods(&stop), ["Debugger.setBreakpointsActive", "Debugger.disable"]);
            assert_eq!((&stop[0].1, rig.heard.is_empty()), (&json!({ "active": false }), true));
            rig.answer(stop[0].2, Ok(json!({})));
            assert_eq!(rig.told(), (4, Ok(json!([]))));
            parsed(&rig, "7", 10, "https://a.example/app.js");
            rig.answer(on, Ok(json!({})));
            assert_eq!((rig.told(), rig.asked().len()), ((3, Err(LOGPOINT_OFF.into())), 0), "nothing is made active again");

            // While they are set: what is set as they are taken off goes too.
            logpoints(&rig.page, Some(&points("app.js")), 5);
            turned_on(&rig, &[("8", 10)]);
            let there = next(&rig, "Debugger.setBreakpoint").1;
            logpoints(&rig.page, Some(&[]), 6);
            let stop = rig.asked();
            rig.answer(there, Ok(json!({ "breakpointId": "b9" })));
            assert_eq!(next(&rig, "Debugger.removeBreakpoint").0, json!({ "breakpointId": "b9" }));
            assert_eq!(rig.told(), (5, Err(LOGPOINT_OFF.into())));
            rig.answer(stop[0].2, Ok(json!({})));
            assert_eq!((rig.told(), rig.page.agent.logpoints.borrow().list.len()), ((6, Ok(json!([]))), 0));

            // A second removal isn't told before the first was carried out either, and one Chromium can't do says so.
            logpoints(&rig.page, Some(&[]), 7);
            let again = rig.asked();
            assert_eq!((methods(&again)[0], rig.heard.is_empty()), ("Debugger.setBreakpointsActive", true));
            rig.answer(again[0].2, Err("gone".into()));
            assert_eq!(rig.told(), (7, Err("gone".into())));
        }

        /// Two lists are set one after the other, in the order they came, and the page's own removal ends both.
        #[test]
        fn lists_of_logpoints_are_set_in_the_order_they_came() {
            let rig = rig();
            logpoints(&rig.page, Some(&points("first.js")), 1);
            logpoints(&rig.page, Some(&points("second.js")), 2);
            turned_on(&rig, &[]);
            assert_eq!(rig.told().1.unwrap()[0]["url"], "first.js");
            turned_on(&rig, &[]);
            assert_eq!((rig.told().1.unwrap()[0]["url"].clone(), rig.page.agent.logpoints.borrow().list.len()), (json!("second.js"), 1));
            logpoints(&rig.page, Some(&points("third.js")), 3);
            logpoints(&rig.page, Some(&points("fourth.js")), 4);
            let check = next(&rig, "Runtime.evaluate").1;
            rig.page.committed("https://b.example/".into());
            rig.asked();
            rig.checked(check, json!([]), 0.0);
            assert!(rig.told().1.is_err() && rig.told().1.is_err());
            assert!(rig.asked().is_empty() && rig.page.agent.logpoints.borrow().list.is_empty());
        }

        /// V8 pauses a page about to run out of memory for any debugger: it goes on. A pause told of while the debugger is turned
        /// on is the person's, in their inspector, and stays.
        #[test]
        fn a_page_with_logpoints_never_stays_paused_and_the_persons_own_pause_does() {
            let rig = rig();
            let paused = || heard(&rig.page, Incoming::Event { method: "Debugger.paused".into(), params: json!({ "reason": "OOM", "callFrames": [] }), session: None });
            logpoints(&rig.page, Some(&points("app.js")), 1);
            rig.checked(next(&rig, "Runtime.evaluate").1, json!([]), 0.0);
            rig.answer(next(&rig, "Debugger.setSkipAllPauses").1, Ok(json!({})));
            let on = next(&rig, "Debugger.enable").1;
            paused();
            assert!(rig.asked().is_empty());
            rig.answer(on, Ok(json!({})));
            rig.answer(next(&rig, "Debugger.setBreakpointsActive").1, Ok(json!({})));
            paused();
            assert_eq!(methods(&rig.asked()), ["Debugger.resume"]);
            logpoints(&rig.page, Some(&[]), 2);
            rig.asked();
            paused();
            assert!(rig.asked().is_empty());
        }

        /// Feeds a small snapshot as Chromium sends one.
        fn chunks(rig: &Rig) {
            let file = heap::tests::file(&[("synthetic", "", 0, &[("shortcut", "window", 1)]), ("object", "Row", 56, &[("property", "text", 2)]), ("string", "hunter2", 900, &[])]);
            for part in file.as_bytes().chunks(50) {
                let event = json!({ "method": "HeapProfiler.addHeapSnapshotChunk", "params": { "chunk": String::from_utf8_lossy(part) } });
                feed_heap(&rig.page, event.to_string().as_bytes());
            }
        }

        /// Has one taken up to Chromium's answer: the request that waits for it.
        fn snapshot_to(rig: &Rig, path: &std::path::Path, token: u64) -> u64 {
            memory(&rig.page, &WebMemory::Take { path: Some(path.to_string_lossy().into_owned()) }, token);
            rig.checked(next(rig, "Runtime.evaluate").1, json!([]), 0.0);
            let asked = rig.asked();
            assert_eq!(methods(&asked), ["HeapProfiler.enable", "HeapProfiler.takeHeapSnapshot"]);
            assert_eq!(asked[1].1, json!({ "reportProgress": false, "captureNumericValue": false }));
            asked[1].2
        }

        #[test]
        fn a_memory_snapshot_is_taken_once_the_page_is_checked_and_holds_none_of_its_text() {
            let rig = rig();
            let folder = std::fs::canonicalize(rig.dir.path()).unwrap().join("out");
            let path = folder.join("a.heapsnapshot");
            memory(&rig.page, &WebMemory::Take { path: Some("/etc/a.heapsnapshot".into()) }, 1);
            assert!(rig.told().1.is_err_and(|why| why.contains("outside the file roots")));
            assert!(rig.asked().is_empty());
            let taken = snapshot_to(&rig, &path, 2);
            chunks(&rig);
            memory(&rig.page, &WebMemory::Take { path: None }, 3);
            rig.checked(next(&rig, "Runtime.evaluate").1, json!([]), 0.0);
            assert_eq!(rig.told(), (3, Err(HEAP_BUSY.into())));
            rig.answer(taken, Ok(json!({})));
            assert_eq!(methods(&rig.asked()), ["HeapProfiler.disable"]);
            let saved = rig.told().1.unwrap();
            assert_eq!((saved["path"].as_str(), &saved["summary"]["classes"][1]), (path.to_str(), &json!({ "name": "Row", "count": 1, "selfSize": 56 })));
            assert!(!std::fs::read_to_string(&path).unwrap().contains("hunter2"));
            // What it says is read of the file.
            let path = path.to_string_lossy().into_owned();
            memory(&rig.page, &WebMemory::Retainers { path: path.clone(), name: "Row".into(), limit: 3 }, 4);
            assert_eq!(rig.told().1.unwrap()["paths"][0]["steps"][1], json!({ "class": "Row", "edge": "window" }));
            memory(&rig.page, &WebMemory::Compare { before: path.clone(), after: path }, 5);
            assert_eq!(rig.told().1.unwrap()["classes"], json!([]));
            // With no path, beside the snapshots.
            memory(&rig.page, &WebMemory::Take { path: None }, 6);
            rig.checked(next(&rig, "Runtime.evaluate").1, json!([]), 0.0);
            let taken = rig.asked()[1].2;
            chunks(&rig);
            rig.answer(taken, Ok(json!({})));
            let saved = std::path::PathBuf::from(rig.told().1.unwrap()["path"].as_str().unwrap());
            let shots = std::fs::canonicalize(rig.page.web_dir.join(policy::SCREENSHOTS)).unwrap();
            assert_eq!((saved.parent(), saved.extension()), (Some(shots.as_path()), Some("heapsnapshot".as_ref())));
        }

        #[test]
        fn no_memory_snapshot_is_kept_of_a_page_that_showed_a_secret_field_or_moved() {
            let rig = rig();
            let folder = std::fs::canonicalize(rig.dir.path()).unwrap().join("out");
            let path = folder.join("a.heapsnapshot");
            let nothing = || std::fs::read_dir(&folder).map_or(true, |mut files| files.next().is_none());
            memory(&rig.page, &WebMemory::Take { path: Some(path.to_string_lossy().into_owned()) }, 1);
            rig.checked(next(&rig, "Runtime.evaluate").1, json!([[10, 10, 100, 20]]), 0.0);
            assert_eq!((rig.told(), rig.asked().len()), ((1, Err(HEAP_SECRET.into())), 0), "never taken");
            // A field shows while it is taken.
            rig.document(20);
            let taken = snapshot_to(&rig, &path, 2);
            chunks(&rig);
            rig.page.agent.seen.note(rig.page.agent.contexts.borrow().doc(), true);
            rig.answer(taken, Ok(json!({})));
            assert_eq!((rig.told(), nothing()), ((2, Err(HEAP_SECRET.into())), true));
            rig.asked();
            // Another document comes, which Chromium may never answer for: the next can be taken.
            rig.document(30);
            let late = snapshot_to(&rig, &path, 3);
            chunks(&rig);
            rig.document(40);
            assert_eq!((rig.told(), nothing()), ((3, Err(MOVED_ON.into())), true));
            let taken = snapshot_to(&rig, &path, 4);
            rig.answer(late, Ok(json!({})));
            rig.asked();
            chunks(&rig);
            rig.answer(taken, Ok(json!({})));
            assert!(rig.told().1.is_ok() && path.exists(), "the one before didn't end it");
            rig.asked();
            std::fs::remove_file(&path).unwrap();
            // Committed, and its document not told of yet.
            let taken = snapshot_to(&rig, &path, 5);
            chunks(&rig);
            rig.page.committed("https://a.example/next".into());
            rig.answer(taken, Ok(json!({})));
            assert_eq!((rig.told(), nothing()), ((5, Err(MOVED_ON.into())), true));
            rig.asked();
            let taken = snapshot_to(&rig, &path, 6);
            chunks(&rig);
            web::note_imported(&rig.page.web_dir, ["a.example".to_owned()]).unwrap();
            rig.answer(taken, Ok(json!({})));
            assert_eq!((rig.told(), nothing()), ((6, Err(web::IMPORTED.into())), true));
        }

        /// Has a PDF printed up to Chromium's answer: the request that waits for it.
        fn printed(rig: &Rig, wanted: &WebPdf, token: u64) -> u64 {
            pdf(&rig.page, wanted, token);
            let asked = rig.asked();
            assert_eq!(methods(&asked), ["Runtime.evaluate"]);
            rig.checked(asked[0].2, json!([]), 0.0);
            let asked = rig.asked();
            assert_eq!(methods(&asked), ["Page.printToPDF"]);
            asked[0].2
        }

        const PLAIN: fn() -> WebPdf = || WebPdf { path: None, landscape: false, background: false, scale: 1.0, page_ranges: None };

        #[test]
        fn a_pdf_is_printed_once_the_page_is_checked_and_saved_where_it_was_asked() {
            let rig = rig();
            pdf(&rig.page, &WebPdf { path: Some("/etc/page.pdf".into()), ..PLAIN() }, 1);
            assert!(rig.told().1.is_err_and(|why| why.contains("outside the file roots")));
            assert!(rig.asked().is_empty(), "before anything is asked of the page");

            let path = std::fs::canonicalize(rig.dir.path()).unwrap().join("out/page.pdf");
            let wanted = WebPdf { path: Some(path.to_string_lossy().into_owned()), landscape: true, background: true, scale: 0.5, page_ranges: Some("1-2".into()) };
            pdf(&rig.page, &wanted, 2);
            let check = rig.asked();
            assert_eq!(check[0].1["uniqueContextId"], "u11", "checked in Wings' world");
            rig.checked(check[0].2, json!([]), 0.0);
            let asked = rig.asked();
            assert_eq!(asked[0].1, json!({ "landscape": true, "printBackground": true, "scale": 0.5, "pageRanges": "1-2", "preferCSSPageSize": true }));
            rig.answer(asked[0].2, Ok(json!({ "data": base64::engine::general_purpose::STANDARD.encode(b"%PDF-1.7 two pages") })));
            assert_eq!(rig.told(), (2, Ok(json!({ "path": path, "bytes": 18 }))));
            assert_eq!(std::fs::read(&path).unwrap(), b"%PDF-1.7 two pages");

            // With no path, beside the snapshots.
            let print = printed(&rig, &PLAIN(), 3);
            rig.answer(print, Ok(json!({ "data": base64::engine::general_purpose::STANDARD.encode(b"%PDF") })));
            let (_, saved) = rig.told();
            let saved = std::path::PathBuf::from(saved.unwrap()["path"].as_str().unwrap());
            let shots = std::fs::canonicalize(rig.page.web_dir.join(policy::SCREENSHOTS)).unwrap();
            assert_eq!((saved.parent(), saved.extension()), (Some(shots.as_path()), Some("pdf".as_ref())));
            assert_eq!(std::fs::read(&saved).unwrap(), b"%PDF");
        }

        /// A PDF can't have a password, card or one-time-code field painted over as a picture does: a page that showed one,
        /// before or while it was printed, isn't printed, and says why.
        #[test]
        fn no_pdf_is_made_of_a_page_that_showed_a_secret_field() {
            let rig = rig();
            pdf(&rig.page, &PLAIN(), 1);
            rig.checked(rig.asked()[0].2, json!([[10, 10, 100, 20]]), 0.0);
            assert_eq!(rig.told(), (1, Err(PDF_SECRET.into())));
            assert!(rig.asked().is_empty(), "never printed");
            assert_eq!(may_print(&Ok(json!({ "secret": false })), Duration::ZERO, true), Err(PDF_SECRET), "one it showed before");
            assert_eq!(may_print(&Err("gone".into()), Duration::ZERO, false), Err(guard::UNCHECKED));

            rig.document(20);
            let print = printed(&rig, &PLAIN(), 2);
            // A field shows while it is printed.
            rig.page.agent.seen.note(rig.page.agent.contexts.borrow().doc(), true);
            rig.answer(print, Ok(json!({ "data": base64::engine::general_purpose::STANDARD.encode(b"%PDF") })));
            assert_eq!(rig.told(), (2, Err(PDF_SECRET.into())));
            let shots = rig.page.web_dir.join(policy::SCREENSHOTS);
            assert!(std::fs::read_dir(&shots).map_or(true, |mut files| files.next().is_none()), "nothing is written");
        }

        const OFF: [&str; 3] = ["CSS.disable", "DOM.disable", "Runtime.releaseObject"];

        /// Answers the requests of a `styles` command up to the element's node.
        fn read_to_the_node(rig: &Rig) -> u64 {
            let asked = rig.asked();
            assert_eq!(methods(&asked), ["Runtime.evaluate"]);
            assert_eq!((&asked[0].1["uniqueContextId"], &asked[0].1["returnByValue"]), (&json!("u12"), &json!(false)), "in the plugin's world");
            assert!(asked[0].1["expression"].as_str().unwrap().contains(r#"helper.element("e12")"#));
            rig.answer(asked[0].2, Ok(json!({ "result": { "type": "object", "subtype": "node", "objectId": "o1" } })));
            for (method, params) in [("DOM.enable", json!({})), ("DOM.getDocument", json!({ "depth": 0 })), ("CSS.enable", json!({}))] {
                let asked = rig.asked();
                assert_eq!((methods(&asked), &asked[0].1), (vec![method], &params));
                if method == "CSS.enable" {
                    let header = json!({ "header": { "styleSheetId": "s1", "sourceURL": "https://a.example/css/main.css?v=2", "isInline": false, "startLine": 0 } });
                    heard(&rig.page, Incoming::Event { method: "CSS.styleSheetAdded".into(), params: header, session: None });
                }
                rig.answer(asked[0].2, Ok(json!({})));
            }
            let asked = rig.asked();
            assert_eq!((methods(&asked), &asked[0].1), (vec!["DOM.requestNode"], &json!({ "objectId": "o1" })));
            asked[0].2
        }

        #[test]
        fn styles_are_read_of_the_refs_element_and_the_domains_are_off_again_before_the_next() {
            let rig = rig();
            styles(&rig.page, "e12", &["color".into()], 5);
            styles(&rig.page, "e12", &[], 6);
            let node = read_to_the_node(&rig);
            rig.answer(node, Ok(json!({ "nodeId": 41 })));
            let asked = rig.asked();
            assert_eq!(methods(&asked), ["CSS.getMatchedStylesForNode", "CSS.getComputedStyleForNode"]);
            assert_eq!((&asked[0].1, &asked[1].1), (&json!({ "nodeId": 41 }), &json!({ "nodeId": 41 })));
            let style = json!({ "cssProperties": [{ "name": "color", "value": "red", "text": "color: red;" }], "range": { "startLine": 4 } });
            rig.answer(asked[0].2, Ok(json!({ "matchedCSSRules": [{ "rule": { "origin": "regular", "styleSheetId": "s1", "selectorList": { "text": ".a" }, "style": style } }] })));
            rig.answer(asked[1].2, Ok(json!({ "computedStyle": [{ "name": "color", "value": "rgb(255, 0, 0)" }, { "name": "display", "value": "block" }] })));
            assert_eq!(
                rig.told(),
                (5, Ok(json!({
                    "computed": { "color": "rgb(255, 0, 0)", "display": "block" },
                    "rules": [{ "selector": ".a", "source": "main.css:5", "declarations": [{ "name": "color", "value": "red" }] }],
                })))
            );
            let asked = rig.asked();
            assert_eq!(methods(&asked), [OFF[0], OFF[1], OFF[2], "Runtime.evaluate"], "then the next one's element");
            assert_eq!(asked[2].1, json!({ "objectId": "o1" }));
            assert!(rig.page.agent.sheets.borrow().is_empty());
        }

        #[test]
        fn styles_that_fail_leave_the_domains_off_and_none_come_of_a_page_that_moved_on() {
            let rig = rig();
            // A ref the page dropped: nothing was turned on.
            styles(&rig.page, "e12", &[], 1);
            rig.answer(rig.asked()[0].2, Ok(json!({ "result": {}, "exceptionDetails": { "exception": { "description": "Error: Ref e12 is stale\n    at x" } } })));
            assert_eq!((rig.told().1, rig.asked().len()), (Err("Ref e12 is stale".into()), 0));
            styles(&rig.page, "e12", &[], 2);
            let node = read_to_the_node(&rig);
            rig.answer(node, Err("no node".into()));
            assert_eq!((rig.told().1, methods(&rig.asked())), (Err("no node".into()), OFF.to_vec()));
            // Another document came before it answered.
            styles(&rig.page, "e12", &[], 3);
            let node = read_to_the_node(&rig);
            rig.answer(node, Ok(json!({ "nodeId": 41 })));
            let asked = rig.asked();
            rig.document(20);
            rig.answer(asked[0].2, Ok(json!({ "matchedCSSRules": [] })));
            rig.answer(asked[1].2, Ok(json!({ "computedStyle": [] })));
            assert_eq!((rig.told().1, methods(&rig.asked())), (Err(MOVED_ON.into()), OFF.to_vec()));
            // One asked of the last document, or with no plugin's world.
            rig.page.agent.contexts.borrow_mut().destroyed(None, 22);
            styles(&rig.page, "e12", &[], 4);
            assert_eq!(rig.told().1, Err(NO_WORLD.into()));
        }
    }
}
