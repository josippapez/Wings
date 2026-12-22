//! What a Browser page does for the agent tools: it tells main who and where it is, and runs what main asks (load an address,
//! run the JavaScript helper, take a picture, pop out). Main picks the page; the page does the work, because only a page
//! can draw a `WebView` and run its commands. The tools themselves are in `agent_tools.rs`, in main.
//!
//! Each agent has a group of tabs in the page, found by the key main sends with every op (`caller`). An op acts on that
//! group's tab, never on the person's tabs or another agent's, and whatever tab is shown. A call with no key (the CLI) works in
//! the person's own tab. The one way a person's tab gets into a group is the person's yes: they let the agent borrow it (main asks
//! them, `access.rs`, and then asks this page to `grant` it) or gave it from the tab's menu (`browser_page.rs`). A borrowed tab
//! is the person's: an agent can't close, pop out or fake responses on it, and returns it (`tabs`).

use crate::{
    profile::Profile,
    agent_demo::{self, Recorder},
    agent_input,
    agent_js::{self, SNAPSHOT_MAX},
    agent_webmcp,
    address::{host_of, resolve},
    browser_page::{self, tabs_changed, with},
    settings,
    protocol::{ANNOUNCE, CLOSE_ALL, WAIT_POLL_MS, WHO, cmd_name},
    wait::within,
};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap};
use wings_plugin::{
    host, messages,
    task::{Sender, oneshot, spawn},
    ui::{Node, WebInput, WebNetwork, WebState, bar, button, card, dot, row, small, stack, title_with_context},
};

/// How long a page waits for what the web view answers to a script or a picture.
const RESULT_MS: u32 = 30_000;
/// How often a wait looks again: the page's state changes by itself, a script has to be asked.
const LOAD_POLL_MS: u32 = 100;
/// A load that hasn't started this long after its command is taken to be none (back with nowhere to go).
const LOAD_START_MS: f64 = 1000.0;
const LOAD_MAX_MS: f64 = 20_000.0;

/// How long a click waits for an element that is disabled, hidden or covered to come free.
const FREE_MS: f64 = 3000.0;
/// How long after a click, a key or a typed text what it did to the tab is looked at: a page it opened or went to, a dialog.
const AFTER_MS: u32 = 150;
/// How long an op waits for a page that is loading: one that loads for longer is asked as it is.
const READY_MS: f64 = 10_000.0;

/// What a tool that failed on a site agents are kept out of adds.
const KEPT_OUT: &str = "The person hasn't let agents use this site: browser__request_access asks them.";
const NO_TAB: &str = "You have no Browser tab yet. Call browser__open with an address first.";

#[derive(Default)]
struct Agent {
    id: String,
    /// In a window of its own, which the page learns from the args it was opened with.
    popped: bool,
    project: String,
    /// The tab (`tab-12`) of the agent this page was opened for, docked beside its chat: empty for any other page.
    opened_for: String,
    /// Where Wings says the page is drawn (`host::on_placed`): "pane" in its opener's page, "page" as a tab of its own, empty
    /// until it says.
    placed: String,
    /// The tab the page was opened for, as Wings tells a page of its own (`{ title, state }`), while that tab is open.
    opener: Value,
    /// What was last sent to main, so a change that doesn't matter to it isn't sent.
    sent: Option<Value>,
    /// The scripts and pictures the views are asked for, by token (one count for all the tabs), and the tab each is of.
    waiting: HashMap<u64, (String, Sender<Result<Value, String>>)>,
    handoff: Option<Handoff>,
    demo: Option<Demo>,
    /// The highest ref each tab's pages were given, which its next page goes on from.
    refs: HashMap<String, u64>,
}

/// The step the person was asked to do, while their agent waits for it.
struct Handoff {
    message: String,
    /// The agent that asked: the key its calls come with, and the name the banner gives.
    key: String,
    agent: String,
    /// Told that the step is done. Dropped without a word, it says that nobody waits for it any more.
    done: Sender<()>,
}

/// What the person was asked to show, while they show it.
struct Demo {
    message: String,
    /// The name of the agent that asked, which the banner gives.
    agent: String,
    /// The steps recorded so far, which the banner counts.
    steps: usize,
    /// Done (true) or Cancel (false) pressed.
    ended: Option<bool>,
}

thread_local! {
    static AGENT: RefCell<Agent> = RefCell::new(Agent::default());
}

fn agent<R>(change: impl FnOnce(&mut Agent) -> R) -> R {
    AGENT.with(|agent| change(&mut agent.borrow_mut()))
}

/// A page's id: the clock to the microsecond when it began, with the address and project it began in. Pages restored at launch
/// start in the same millisecond, so the clock alone isn't enough.
fn id_for(url: &str) -> String {
    let hash = url.bytes().fold(host::now().to_bits(), |hash, byte| hash.rotate_left(5) ^ u64::from(byte)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    format!("p{:x}", hash >> 20)
}

pub fn start(args: Option<&Value>) {
    agent(|agent| {
        agent.id = id_for(args.and_then(|args| args["url"].as_str()).unwrap_or_default());
        agent.popped = args.is_some_and(|args| args["window"] == true);
        agent.project = args.and_then(|args| args["project"].as_str()).unwrap_or_default().to_owned();
        agent.opened_for = args.and_then(|args| args["for"].as_str()).unwrap_or_default().to_owned();
    });
    let name = cmd_name(&agent(|agent| agent.id.clone()));
    messages::answer(&name, |op| async move { run(op).await });
    messages::on(WHO, |_| announce(true));
    messages::on(CLOSE_ALL, |_| crate::browser_page::close_page());
    host::on_focus(|_| announce(false));
    host::on_placed(|placed, opener| agent(|agent| (agent.placed, agent.opener) = (placed.to_owned(), opener.clone())));
    spawn(async {
        if agent(|agent| agent.project.is_empty())
            && let Ok(project) = host::project().await
        {
            agent(|agent| agent.project = project["id"].as_str().unwrap_or_default().to_owned());
        }
        announce(true);
    });
}

/// What a tab is as main wants it: who and where, and what it shows. Null for a tab that isn't there.
fn tab_status(tab: &str) -> Value {
    let (id, popped, project) = agent(|agent| (agent.id.clone(), agent.popped, agent.project.clone()));
    with(|page| {
        let Some(tab) = page.tabs.get(tab) else { return Value::Null };
        json!({
            "id": id, "project": project, "popped": popped, "tab": tab.id, "group": page.tabs.group_name(tab).unwrap_or_default(),
            "url": agent_url(&tab.state), "title": if tab.state.imported { "" } else { tab.state.title.as_str() },
            "loading": tab.state.loading, "canGoBack": tab.state.can_go_back, "canGoForward": tab.state.can_go_forward,
            "dialog": if tab.state.imported { Value::Null } else { json!(tab.state.dialog) }, "waiting": waiting_on(&tab.state).map(|(what, site)| json!({ "for": what, "site": site })), "blockedPopup": tab.blocked.as_deref().map(origin_of),
        })
    })
}

/// What the page waits on the person for, and the site: a certificate to choose about (the notice's buttons) or a name and a
/// password (Wings' sheet). No agent tool answers either or clicks through the page meanwhile.
fn waiting_on(state: &WebState) -> Option<(&'static str, String)> {
    match (&state.certificate, &state.auth) {
        (Some((site, _)), _) => Some(("certificate", site.clone())),
        (None, Some(site)) => Some(("auth", site.clone())),
        _ => None,
    }
}

/// The ops that only look at the page or move its window, which go on while it waits on the person.
const WHILE_WAITING: [&str; 8] = ["status", "screenshot", "wait_for", "handoff", "pop_out", "pop_in", "resize", "logs"];

/// The ops that don't ask the page, which answers nothing while it shows a dialog.
const IN_DIALOG: [&str; 7] = ["status", "dialog", "handoff", "logs", "network", "pop_out", "pop_in"];
/// How `dialog_words` begins, for a click that opened the dialog to say so as what it did.
const DIALOG: &str = "The page shows a dialog, ";

/// The ops an agent runs while it waits for the person, to see how far they are. Any other is the agent going on.
const LOOKS: [&str; 10] = ["status", "screenshot", "snapshot", "styles", "pdf", "wait_for", "handoff", "logs", "network", "downloads"];

/// The tools whose element a selector can name instead of a ref: `refs_for` gives it one.
const TARGETS: [&str; 9] = ["click", "hover", "fill", "type", "press", "select", "scroll", "drag", "styles"];

/// This page as main wants it: who, where, which groups it has, and what the person's own tab shows.
fn status() -> Value {
    let mut now = with(|page| page.tabs.target("")).map_or(Value::Null, |tab| tab_status(&tab));
    if now.is_null() {
        let (id, popped, project) = agent(|agent| (agent.id.clone(), agent.popped, agent.project.clone()));
        now = json!({ "id": id, "project": project, "popped": popped });
    }
    now["groups"] = with(|page| page.tabs.groups.iter().map(|group| json!(group.key)).collect::<Vec<_>>()).into();
    now["focused"] = json!(host::focused());
    now["for"] = json!(agent(|agent| agent.opened_for.clone()));
    now
}

/// Whether the page is drawn in the pane of the chat it was opened for, which gets the board's compact chrome.
pub fn in_pane() -> bool {
    agent(|agent| !agent.opened_for.is_empty() && agent.placed == "pane")
}

/// The chat this page was opened for, while it is shown as a tab of its own and that chat is open: its title, and whether its
/// agent works now. The page's toolbar leads back to it.
pub fn opener() -> Option<(String, bool)> {
    agent(|agent| {
        let title = agent.opener["title"].as_str().filter(|_| !agent.opened_for.is_empty() && agent.placed == "page")?;
        Some((title.to_owned(), agent.opener["state"] == "working"))
    })
}

/// The person takes the shown agent's tab (`on`), so its agent's calls on it wait, or gives it back. Not kept past a restart.
pub fn take_over(on: bool) {
    with(|page| page.tabs.active_mut().taken_over = on);
}

/// Whether this page was opened for an agent and is drawn beside its chat, which brings its own frame: no pop-out, and no
/// strip of tabs while its agent has the one.
/// Makes the page one opened for the tab `for_tab`, told it is `placed` there.
#[cfg(test)]
pub fn set_opened_for_test(for_tab: &str, placed: &str) {
    agent(|agent| (agent.opened_for, agent.placed, agent.opener) = (for_tab.to_owned(), placed.to_owned(), Value::Null));
}

/// Tells the page the tab it was opened for, as Wings does a page of its own.
#[cfg(test)]
pub fn set_opener_for_test(opener: Value) {
    agent(|agent| agent.opener = opener);
}

pub fn opened_for() -> bool {
    agent(|agent| !agent.opened_for.is_empty())
}

/// Tells main about this page, when it differs from the last time or when `force`d (main asked, or is new).
pub fn announce(force: bool) {
    let now = status();
    if agent(|agent| !force && agent.sent.as_ref() == Some(&now)) {
        return;
    }
    agent(|agent| agent.sent = Some(now.clone()));
    messages::tell(ANNOUNCE, &now);
}

/// A view's state changed. A page that shows a dialog answers nothing until it is answered, so what waits for that page hears
/// of the dialog instead: a click on a button that asks "Sure?" waited until the person pressed OK.
pub fn changed() {
    let stopped: Vec<(u64, String)> = agent(|agent| agent.waiting.iter().map(|(token, (tab, _))| (*token, tab.clone())).collect());
    for (token, tab) in stopped {
        if let Some(words) = dialog_words(&tab) {
            result(&json!({ "token": token, "error": words }));
        }
    }
    announce(false);
}

/// What the tab's page asks in a dialog that is open, and how to answer it.
fn dialog_words(tab: &str) -> Option<String> {
    let (dialog, imported) = with(|page| page.tabs.get(tab).and_then(|tab| Some((tab.state.dialog.clone()?, tab.state.imported))))?;
    // What a site the person keeps agents out of says is theirs.
    let message = if imported { String::new() } else { format!(": {:?}", dialog["message"].as_str().unwrap_or_default()) };
    Some(format!("{DIALOG}{}{message}. Answer it with browser__dialog: the page waits until then", match dialog["kind"].as_str() { Some(kind @ ("confirm" | "prompt")) => kind, _ => "alert" }))
}

/// A view's answer to a script or a picture, by its token.
pub fn result(event: &Value) {
    let Some(token) = event["token"].as_u64() else { return };
    let Some((_, sender)) = agent(|agent| agent.waiting.remove(&token)) else { return };
    sender.send(match event["error"].as_str() {
        Some(error) => Err(error.to_owned()),
        None => Ok(event["value"].clone()),
    });
}

/// A tab closed with these commands unanswered: their waiters hear it now, not after the wait is out.
pub fn closed(tokens: &[u64]) {
    for token in tokens {
        result(&json!({ "token": token, "error": "The tab was closed before it answered." }));
    }
}

/// What a command answers that got no answer in time. It may still be carried out.
const SLOW: &str = "The page took too long to answer. It may be busy loading: wait_for it, then try again.";

/// What `eval` answers when its script is still running at `RESULT_MS`: a script that polls the page, not a page that loads.
const EVAL_SLOW: &str = "The script ran past 30 s, so Wings stopped waiting for it. To wait for something on the page, use wait_for.";

/// How long a memory snapshot may take: a big page's is hundreds of MB.
const MEMORY_MS: u32 = 100_000;

/// Sends a tab's view a command made from its token and waits for what it answers.
async fn command(tab: &str, make: impl FnOnce(u64) -> Value) -> Result<Value, String> {
    command_in(RESULT_MS, tab, make).await
}

/// `command` that waits `ms` for its answer.
async fn command_in(ms: u32, tab: &str, make: impl FnOnce(u64) -> Value) -> Result<Value, String> {
    let (sender, receiver) = oneshot();
    let token = with(|page| page.tabs.run(tab, make)).ok_or("That tab is closed.")?;
    agent(|agent| agent.waiting.insert(token, (tab.to_owned(), sender)));
    let answer = within(ms, receiver).await;
    agent(|agent| agent.waiting.remove(&token));
    answer.ok_or(SLOW)?.ok_or_else(|| "The page closed before it answered.".to_owned())?
}

/// Runs a call of the JavaScript helper in the tab's isolated world.
async fn helper(tab: &str, func: &str, args: &[Value]) -> Result<Value, String> {
    let script = agent_js::body(func, args, agent(|agent| agent.refs.get(tab).copied().unwrap_or(0)));
    let answer = command(tab, |token| wings_plugin::ui::web_eval(&script, false, token)).await;
    let words = match &answer {
        Ok(Value::String(words)) | Err(words) => words.clone(),
        Ok(other) => other.to_string(),
    };
    if let Some(highest) = agent_js::refs_in(&words).max() {
        agent(|agent| {
            let known = agent.refs.entry(tab.to_owned()).or_default();
            *known = highest.max(*known);
        });
    }
    answer
}

/// What the app answers to real input on WebKit (`web::NEEDS_CHROMIUM`), and on a page that shows a password or card field
/// (`guard::SECRET_FIELDS`): the tool goes on with the helper, as it did before there was real input. WebKit gets no new
/// way to act: the helper is its fallback for reading and searching pages.
fn helper_instead(why: &str) -> bool {
    why.contains("needs the Chromium engine") || why.contains("password or card field")
}

/// Sends real input to the tab, or none when the page can't take it (`helper_instead`).
async fn real(tab: &str, events: Vec<WebInput>) -> Option<Result<Value, String>> {
    match command(tab, |token| wings_plugin::ui::web_input(&events, token)).await {
        Err(why) if helper_instead(&why) => None,
        other => Some(other),
    }
}

/// Where a ref's element is, once a click reaches it: one that is disabled, hidden or covered gets a moment to come free, and
/// then the answer says what keeps it, as a click there did nothing or something else and said "Clicked".
async fn free(tab: &str, reference: &str, op: &Value, hover: bool) -> Result<Value, String> {
    let begun = host::now();
    loop {
        let at = helper(tab, "locate", &[json!(reference)]).await?;
        if at["frame"] == true {
            return Err(format!("A frame of another site lies over {reference}, which no tool acts in."));
        }
        let Some(why) = at["why"].as_str() else { return Ok(at) };
        if op["force"] == true || (hover && why != "isn't shown") {
            return Ok(at);
        }
        if host::now() - begun >= FREE_MS {
            return Err(format!("{reference} {why}, so it was left alone. Take what is in the way off first, wait_for it, or pass force."));
        }
        host::sleep(LOAD_POLL_MS).await;
    }
}

/// `click` or `hover` of a ref or a point: the helper says where the element is (it is scrolled to first), and real input goes
/// there. What a real click would open a system picker or menu on, or an element with nothing to click, goes to the helper.
async fn pointer(tab: &str, tool: &str, op: &Value) -> Result<Value, String> {
    let hover = tool == "hover";
    let names: Vec<&str> = op["modifiers"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let (count, held) = (op["count"].as_u64().unwrap_or(1).clamp(1, 3) as u32, agent_input::held(&names)?);
    let events = |x, y| if hover { agent_input::hover(x, y) } else { agent_input::click(x, y, count, held) };
    let did = match (hover, count) {
        (true, _) => "Hovered",
        (false, 1) => "Clicked",
        (false, 2) => "Double-clicked",
        (false, _) => "Triple-clicked",
    };
    if let (Value::Null, Some(x), Some(y)) = (&op["ref"], op["x"].as_f64(), op["y"].as_f64()) {
        let what = helper(tab, "point", &[json!(x), json!(y)]).await?;
        return match real(tab, events(x, y)).await {
            Some(done) => done.map(|_| json!(format!("{did} {} at {x}, {y}", what.as_str().unwrap_or_default()))),
            None => Err("This page takes no real input (it shows a password or card field, or is a WebKit page): give a ref.".into()),
        };
    }
    let reference = text(op, "ref")?;
    let at = free(tab, reference, op, hover).await?;
    if op["button"] == "right" {
        return helper(tab, "context", &[json!(reference)]).await;
    }
    if let (true, Some(x), Some(y)) = (at["plain"] == true, at["x"].as_f64(), at["y"].as_f64())
        && let Some(done) = real(tab, events(x, y)).await
    {
        return done.map(|_| json!(format!("{did} {reference}")));
    }
    helper(tab, tool, &[json!(reference)]).await
}

/// `fill`: one field or several, each with a value or, for a checkbox, `checked`, and Enter in the last with `submit`.
async fn fill(tab: &str, op: &Value) -> Result<Value, String> {
    let one = [op.clone()];
    let fields = op["fields"].as_array().map_or(&one[..], Vec::as_slice);
    let mut said = Vec::new();
    for field in fields {
        let reference = text(field, "ref")?;
        let done = match (field["checked"].as_bool(), field["value"].as_str()) {
            (Some(wanted), _) => check(tab, reference, wanted).await,
            (None, Some(value)) => fill_one(tab, reference, value).await,
            (None, None) => Err(format!("{reference} needs a value, or checked for a checkbox")),
        };
        // The fields before it are filled, which the agent has to hear.
        said.push(done.map_err(|why| if said.is_empty() { why.clone() } else { format!("{}. Then: {why}", said.join(". ")) })?);
    }
    if op["submit"] == true {
        press_key(tab, "Enter").await?;
        said.push("Pressed Enter".into());
    }
    Ok(json!(said.join(". ")))
}

/// The field is focused and its content selected, then the value is typed over it, so the page sees the typing. A field that
/// then holds something else (it formats what is typed, or takes only so much) says what.
async fn fill_one(tab: &str, reference: &str, value: &str) -> Result<String, String> {
    let field = helper(tab, "focus_all", &[json!(reference)]).await?;
    if field["plain"] == true
        && let Some(done) = real(tab, agent_input::replace(value)).await
    {
        done?;
        let now = helper(tab, "now", &[json!(reference)]).await?;
        let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        return Ok(match now.as_str().filter(|now| words(now) != words(value)) {
            Some(now) => format!("Filled {reference}, which now holds {now:?}"),
            None => format!("Filled {reference}"),
        });
    }
    helper(tab, "fill", &[json!(reference), json!(value)]).await.map(said)
}

/// A checkbox, radio or switch is clicked when it isn't as wanted.
async fn check(tab: &str, reference: &str, wanted: bool) -> Result<String, String> {
    let is = async || helper(tab, "checked", &[json!(reference)]).await;
    let word = if wanted { "checked" } else { "not checked" };
    if is().await? == wanted {
        return Ok(format!("{reference} was {word} already"));
    }
    pointer(tab, "click", &json!({ "ref": reference })).await?;
    if is().await? != wanted {
        return Err(format!("{reference} was clicked and still isn't {word}"));
    }
    Ok(format!("{reference} is {word} now"))
}

/// What the helper says it did.
fn said(answer: Value) -> String {
    answer.as_str().unwrap_or_default().to_owned()
}

/// `type`: into what has the focus, or the ref given.
async fn type_text(tab: &str, op: &Value) -> Result<Value, String> {
    let typed = text(op, "text")?;
    let events = agent_input::type_text(typed)?;
    if let Some(reference) = op["ref"].as_str() {
        helper(tab, "focus", &[json!(reference)]).await?;
    }
    helper(tab, "focused", &[]).await?;
    let done = match real(tab, events).await {
        Some(done) => done.map(|_| json!(format!("Typed {} characters", typed.chars().count())))?,
        None => helper(tab, "type", &[json!(typed)]).await?,
    };
    if op["submit"] == true {
        press_key(tab, "Enter").await?;
        return Ok(json!(format!("{}. Pressed Enter", said(done))));
    }
    Ok(done)
}

/// `press`: a key, or several in order, as often as asked, in what has the focus or the ref given.
async fn press(tab: &str, op: &Value) -> Result<Value, String> {
    let keys: Vec<&str> = match &op["key"] {
        Value::String(key) => vec![key],
        Value::Array(keys) => keys.iter().filter_map(Value::as_str).collect(),
        _ => return Err("key is missing".into()),
    };
    if let Some(reference) = op["ref"].as_str() {
        helper(tab, "focus", &[json!(reference)]).await?;
    }
    let times = op["count"].as_u64().unwrap_or(1).clamp(1, 50);
    for _ in 0..times {
        for key in &keys {
            press_key(tab, key).await?;
        }
    }
    Ok(json!(format!("Pressed {}{}", keys.join(", "), if times > 1 { format!(" {times} times") } else { String::new() })))
}

/// A key the table knows is real input; any other goes to the helper.
async fn press_key(tab: &str, combo: &str) -> Result<Value, String> {
    if let Ok(events) = agent_input::press(combo) {
        if agent_input::opens_menus(&events) {
            helper(tab, "no_menu", &[]).await?;
        }
        if let Some(done) = real(tab, events).await {
            return done;
        }
    }
    helper(tab, "press", &[json!(combo)]).await
}

/// `drag` from one ref to another, or by `dx` and `dy` pixels (a slider's thumb), with the pointer, unless either has nothing
/// to point at or the source would start the system's own drag (a link, an image, anything `draggable`), which the helper's
/// page events do without.
async fn drag(tab: &str, op: &Value) -> Result<Value, String> {
    let from = text(op, "from")?;
    let a = free(tab, from, op, false).await?;
    let point = |at: &Value| Some((at["x"].as_f64()?, at["y"].as_f64()?));
    let Some(to) = op["to"].as_str() else {
        let by = |key: &str| op[key].as_f64().unwrap_or_default();
        let start = point(&a).ok_or("There is nothing to drag there")?;
        let end = (start.0 + by("dx"), start.1 + by("dy"));
        helper(tab, "point", &[json!(end.0), json!(end.1)]).await?;
        return real(tab, agent_input::drag(start, end)).await.ok_or("This page takes no real input: give a ref to drag to.")?.map(|_| json!(format!("Dragged {from} by {}, {}", by("dx"), by("dy"))));
    };
    let b = helper(tab, "locate", &[json!(to)]).await?;
    if b["frame"] == true {
        return Err(format!("A frame of another site lies over {to}, which no tool acts in."));
    }
    if let (true, true, false, Some(start), Some(end)) = (a["plain"] == true, b["plain"] == true, a["drag"] == true, point(&a), point(&b))
        && let Some(done) = real(tab, agent_input::drag(start, end)).await
    {
        return done.map(|_| json!(format!("Dragged {from} to {to}")));
    }
    helper(tab, "drag", &[json!(from), json!(to)]).await
}

/// A picture of what shows of the page, all of it, one element or a part, and where the page was.
async fn screenshot(tab: &str, op: &Value) -> Result<Value, String> {
    let clip = match op["ref"].as_str() {
        Some(reference) => helper(tab, "area", &[json!(reference)]).await?,
        None => op["clip"].clone(),
    };
    let mut shot = command(tab, |token| {
        let mut ask = json!({ "action": "snapshot", "token": token });
        for (key, value) in [("fullPage", &op["full_page"]), ("clip", &clip), ("path", &op["path"])] {
            if !value.is_null() && value != &json!(false) {
                ask[key] = value.clone();
            }
        }
        ask
    })
    .await?;
    shot["url"] = json!(with(|page| page.tabs.get(tab).map(|tab| agent_url(&tab.state)).unwrap_or_default()));
    Ok(shot)
}

/// How the page loaded and runs, after loading it again when asked.
async fn performance(tab: &str, op: &Value) -> Result<Value, String> {
    if op["reload"] == true {
        with(|page| page.tabs.send(tab, "reload", None));
        loaded(tab).await;
        // What comes in after the load event (a late largest paint, shifts) is measured too.
        host::sleep(1000).await;
    }
    helper(tab, "vitals", &[]).await
}

/// What a click, a key or typed text did to the caller's tab beyond itself: a dialog it opened, a tab, another address. Said in
/// its answer, so the agent neither looks for it nor goes on with refs of a page that is gone.
async fn and_then(tab: &str, key: &str, did: impl Future<Output = Result<Value, String>>) -> Result<Value, String> {
    let look = || with(|page| (page.tabs.get(tab).map(|tab| agent_url(&tab.state)).unwrap_or_default(), page.tabs.of(key).into_iter().map(|tab| tab.id.clone()).collect::<Vec<_>>()));
    let (url, tabs) = look();
    let mut words = match did.await {
        Err(why) if why.starts_with(DIALOG) => return Ok(json!(format!("Done, and {}", lower_first(&why)))),
        other => said(other?),
    };
    host::sleep(AFTER_MS).await;
    let (now, open) = look();
    if let Some(dialog) = dialog_words(tab) {
        words += &format!(". {dialog}");
    }
    for new in open.iter().filter(|id| !tabs.contains(id)) {
        let shown = with(|page| page.tabs.get(new).map(|tab| agent_url(&tab.state)).unwrap_or_default());
        words += &format!(". It opened tab {new} ({shown})");
        if with(|page| page.tabs.target(key)).as_deref() == Some(new.as_str()) {
            words += ", your active tab now";
        }
    }
    if now != url {
        words += &format!(". The page went to {now}");
    } else if with(|page| page.tabs.get(tab).is_some_and(|tab| tab.state.loading)) {
        words += ". The page is loading";
    }
    Ok(json!(words))
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |first| first.to_lowercase().chain(chars).collect())
}

/// Waits for a tab that is loading to finish, for a while: asked in the middle of it, an op failed and had to be sent again.
async fn ready(tab: &str) {
    let begun = host::now();
    while with(|page| page.tabs.get(tab).is_some_and(|tab| tab.state.loading)) && host::now() - begun < READY_MS {
        host::sleep(LOAD_POLL_MS).await;
    }
}

/// The page's requests, kept by Chromium; WebKit answers that it needs Chromium.
async fn network(tab: &str, op: &Value) -> Result<Value, String> {
    let wanted = WebNetwork {
        url: op["url"].as_str(),
        status: op["status"].as_str(),
        kind: op["type"].as_str(),
        since: op["since"].as_f64(),
        limit: op["limit"].as_u64().map(|limit| limit.min(500) as u32),
        detail: op["detail"].as_str(),
        body: op["body"] == true,
    };
    command(tab, |token| wings_plugin::ui::web_network(&wanted, token)).await
}

fn text<'a>(op: &'a Value, key: &str) -> Result<&'a str, String> {
    op[key].as_str().ok_or_else(|| format!("{key} is missing"))
}

/// Waits for the tab's view to start loading what a command asked for, and to finish it.
async fn loaded(tab: &str) {
    let loads = || with(|page| page.tabs.get(tab).map_or(0, |tab| tab.loads));
    let (before, begun) = (loads(), host::now());
    loop {
        host::sleep(LOAD_POLL_MS).await;
        let (changed, loading) = (loads() > before, with(|page| page.tabs.get(tab).is_some_and(|tab| tab.state.loading)));
        let waited = host::now() - begun;
        if (changed || waited > LOAD_START_MS) && !loading || waited > LOAD_MAX_MS {
            return;
        }
    }
}

/// The caller's key and name: an empty key for the person and the CLI, who have no group.
fn caller(op: &Value) -> (String, String) {
    let key = op["caller"]["key"].as_str().unwrap_or_default().to_owned();
    let name = op["caller"]["name"].as_str().filter(|name| !name.is_empty()).unwrap_or("Agent").to_owned();
    (key, name)
}

/// The browser profile a caller (or a page's `group` args) names, if it names one.
pub fn profile_of(caller: &Value) -> Option<Profile> {
    let profile = &caller["profile"];
    Some(Profile { partition: profile["partition"].as_str().filter(|key| !key.is_empty())?.to_owned(), account: profile["account"].as_str().map(str::to_owned) })
}

/// What an agent's call on a tab the person has taken over is told.
pub const TAKEN_OVER: &str = "The person has taken over this tab. Wait for them to give it back, or ask them.";

/// Whether the person has taken over the tab a call from `key` works in.
fn taken_over(key: &str) -> bool {
    !key.is_empty() && with(|page| page.tabs.target(key).and_then(|id| page.tabs.get(&id).map(|tab| tab.taken_over))).unwrap_or(false)
}

/// The tab a call from `key` works in, or the answer for one that has no tab yet.
fn target(key: &str) -> Result<String, String> {
    with(|page| page.tabs.target(key)).ok_or_else(|| NO_TAB.to_owned())
}

async fn navigate(op: &Value, key: &str, name: &str) -> Result<Value, String> {
    let tab = match (op["url"].as_str(), op["action"].as_str()) {
        (Some(url), None) => {
            let url = resolve(url, settings::engine().get()).ok_or("That isn't an address or words to search for.")?;
            let (new_tab, group) = (op["new_tab"] == true, (!key.is_empty()).then_some((key, name)));
            let profile = profile_of(&op["caller"]);
            with(|page| {
                let known = if new_tab { None } else { page.tabs.target(key) };
                match known {
                    Some(tab) => {
                        page.tabs.send(&tab, "load", Some(&url));
                        if group.is_some() {
                            page.tabs.ensure_group(key, name);
                            page.tabs.follow(&tab);
                        }
                        tab
                    }
                    None => page.tabs.open_with(group, Some(&url), profile),
                }
            })
        }
        (None, Some("reload")) if op["ignoreCache"] == true => {
            let tab = target(key)?;
            with(|page| page.tabs.run(&tab, |token| json!({ "action": "reload", "ignoreCache": true, "token": token })));
            tab
        }
        (None, Some(action @ ("back" | "forward" | "reload"))) => {
            let tab = target(key)?;
            with(|page| page.tabs.send(&tab, action, None));
            tab
        }
        _ => return Err("navigate takes a url, or an action of back, forward or reload, not both".into()),
    };
    with(|page| page.tabs.touch(&tab, host::now()));
    tabs_changed();
    loaded(&tab).await;
    Ok(tab_status(&tab))
}

async fn wait_for(tab: &str, op: &Value) -> Result<Value, String> {
    let asked: Vec<(&str, &str)> = [("text", "text"), ("gone", "text gone"), ("selector", "selector"), ("ref", "ref"), ("url", "an address with")].into_iter().filter(|(key, _)| op[*key].is_string()).collect();
    if asked.is_empty() && op["settle"] != true {
        return Err("wait_for takes text, gone, selector, ref, url or settle".into());
    }
    let in_page = op["settle"] == true || asked.iter().any(|(key, _)| *key != "url");
    let limit = op["timeout_ms"].as_f64().unwrap_or(10_000.0);
    let begun = host::now();
    loop {
        let there = op["url"].as_str().is_none_or(|url| with(|page| page.tabs.get(tab).is_some_and(|tab| agent_url(&tab.state).contains(url))));
        if there {
            let wanted = json!({ "text": op["text"], "gone": op["gone"], "selector": op["selector"], "ref": op["ref"], "state": op["state"], "settle": op["settle"] });
            // A page that is loading has no document to ask yet, so a failed ask is "not yet".
            match if in_page { helper(tab, "has", &[wanted]).await } else { Ok(json!(true)) } {
                Ok(found) if found == true => return Ok(tab_status(tab)),
                Err(why) if why.starts_with(DIALOG) => return Err(why),
                _ => {}
            }
        }
        if host::now() - begun >= limit {
            let mut what: Vec<String> = asked.iter().map(|(key, words)| format!("{words} {:?}", op[*key].as_str().unwrap_or_default())).collect();
            if let Some(state) = op["state"].as_str() {
                what.push(format!("to be {state}"));
            }
            if op["settle"] == true {
                what.push("the page to settle".into());
            }
            return Err(format!("Timed out after {} s waiting for {}.", limit / 1000.0, what.join(" and ")));
        }
        host::sleep(WAIT_POLL_MS).await;
    }
}

/// The page's address as an agent may hear it: on a site signed in with imported cookies only its origin, as the rest
/// (an account's name, a code in a redirect) is the person's.
fn agent_url(state: &wings_plugin::ui::WebState) -> String {
    if !state.imported {
        return state.url.clone();
    }
    let Some((scheme, rest)) = state.url.split_once("://") else { return String::new() };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    format!("{scheme}://{}", host.rsplit_once('@').map_or(host, |(_, host)| host))
}

/// The scheme and host of `url`, all an agent hears of a window a page opened by itself or a file it downloaded on a site
/// signed in with imported cookies.
fn origin_of(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else { return String::new() };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    format!("{scheme}://{}", host.rsplit_once('@').map_or(host, |(_, host)| host))
}

/// The caller's downloads, newest first: what each is, where it was saved, and how far it is.
fn downloads(key: &str) -> Value {
    with(|page| {
        let list = page.downloads.of(key).into_iter().map(|download| {
            // As its tab was when it began, or is now: a closed tab doesn't show the agent the whole address.
            let imported = download.imported || page.tabs.get(&download.tab).is_some_and(|tab| tab.state.imported);
            let event = &download.event;
            json!({
                "name": event.name, "path": event.path, "state": event.state, "received": event.received, "total": event.total,
                "error": event.error, "url": if imported { origin_of(&event.url) } else { event.url.clone() }, "tab": download.tab,
            })
        });
        Value::Array(list.collect())
    })
}

/// Closing the tab or window ends this frame, so the answer to main goes out first.
fn close_soon() {
    spawn(async {
        host::sleep(100).await;
        drop(host::close_tab().await);
    });
}

/// Closes the window once the answer is out, unless the person has begun to use the blank tab it was left with.
fn close_window_left_blank() {
    let Some(blank) = with(|page| page.tabs.only_blank().map(str::to_owned)) else { return };
    spawn(async move {
        host::sleep(100).await;
        if with(|page| page.tabs.only_blank() == Some(&blank)) {
            drop(host::close_tab().await);
        }
    });
}

fn size_of(op: &Value) -> Option<(f64, f64)> {
    Some((op["width"].as_f64()?, op["height"].as_f64()?))
}

/// What the tab reopens with: the address it shows, or none for one that shows nothing yet, and its group.
fn reopen_args(tab: &str, extra: Value) -> Value {
    let (url, group) = with(|page| {
        let tab = page.tabs.get(tab);
        // A borrowed tab is the person's own, so what opens from it is too.
        let group = tab.filter(|tab| !tab.borrowed).and_then(|tab| {
            let mut group = json!({ "key": tab.group.as_deref()?, "name": page.tabs.group_name(tab)? });
            if let Some(profile) = &tab.profile {
                group["profile"] = json!({ "partition": profile.partition, "account": profile.account });
            }
            Some(group)
        });
        (tab.map(|tab| tab.url().to_owned()).unwrap_or_default(), group)
    });
    let mut args = json!({ "url": url });
    if let Some(group) = group {
        args["group"] = group;
        args["project"] = json!(agent(|agent| agent.project.clone()));
    }
    if let (Some(args), Some(extra)) = (args.as_object_mut(), extra.as_object()) {
        args.extend(extra.clone());
    }
    args
}

/// Opens the tab's address in a window of its own and takes it out of this page: when it was the page's last tab the Wings tab
/// closes too. The same cookie store keeps the person signed in; the back and forward history doesn't come along. The answer
/// says whether the page is gone, for main to know whether to look for it.
pub async fn pop_out(tab: &str, size: Option<(f64, f64)>) -> Result<Value, String> {
    if agent(|agent| agent.popped) {
        return Err("This page is already in a window of its own.".into());
    }
    let mut answer = host::open_window("browser", &reopen_args(tab, json!({ "window": true })), size).await?;
    let last = with(|page| page.tabs.list.len() <= 1);
    if last {
        close_soon();
    } else {
        browser_page::close_tab(tab);
    }
    match answer.as_object_mut() {
        Some(answer) => drop(answer.insert("closed".into(), json!(last))),
        None => answer = json!({ "closed": last }),
    }
    Ok(answer)
}

/// Opens the tab's address as a tab and takes it out of the window, which closes with its last one: the others went with it.
/// The answer says whether it did.
pub async fn pop_in(tab: &str) -> Result<Value, String> {
    if !agent(|agent| agent.popped) {
        return Err("This page is in a tab already.".into());
    }
    host::open_view_with("browser", "tab", &reopen_args(tab, json!({}))).await?;
    let last = with(|page| page.tabs.list.len() <= 1);
    if last {
        close_soon();
    } else {
        browser_page::close_tab(tab);
    }
    Ok(json!({ "closed": last }))
}

async fn resize(size: Option<(f64, f64)>) -> Result<Value, String> {
    let (width, height) = size.ok_or("resize takes a width and a height")?;
    if !agent(|agent| agent.popped) {
        return Err("This page is in a tab, which has no window of its own to resize. Call pop_out first.".into());
    }
    host::resize_window(width, height).await
}

/// Sends the tab's fake responses or logpoints (`list`, null to list them) and counts those on it. They count from before they
/// are asked for, and still do when no answer came: a page kept busy answers late, and what is put on it then has to come off
/// before the person works there (`as_sent`).
async fn put_on(tab: &str, action: &str, key: &str, list: &Value, count: impl Fn(&mut crate::tabs::Tab) -> &mut usize) -> Result<Value, String> {
    let set = |n: usize| with(|page| page.tabs.get_mut(tab).map(|tab| std::mem::replace(count(tab), n)));
    let before = with(|page| page.tabs.get_mut(tab).map_or(0, |tab| *count(tab)));
    set(before.max(list.as_array().map_or(0, Vec::len)));
    let now = command(tab, |token| {
        let mut ask = json!({ "action": action, "token": token });
        ask[key] = list.clone();
        ask
    })
    .await;
    match &now {
        Ok(now) => drop(set(now.as_array().map_or(0, Vec::len))),
        Err(why) if why == SLOW => {}
        Err(_) => drop(set(before)),
    }
    now
}

/// Takes an agent's fake responses and logpoints off its tab before the person works in it (`handoff`, `demonstrate`): a
/// page they sign in to runs as the site sent it. Nothing is asked of them when that fails.
async fn as_sent(tab: &str) -> Result<(), String> {
    let (mocked, logged) = with(|page| page.tabs.get(tab).map_or((0, 0), |tab| (tab.mocked, tab.logged)));
    let off = |what: &'static str| move |why| format!("The tab's {what} couldn't be taken off, so nothing was asked of the person: {why}");
    if mocked > 0 {
        command(tab, |token| json!({ "action": "mock", "mocks": [], "token": token })).await.map_err(off("fake responses"))?;
        with(|page| page.tabs.get_mut(tab).into_iter().for_each(|tab| tab.mocked = 0));
    }
    if logged > 0 {
        command(tab, |token| json!({ "action": "logpoints", "points": [], "token": token })).await.map_err(off("logpoints"))?;
        with(|page| page.tabs.get_mut(tab).into_iter().for_each(|tab| tab.logged = 0));
    }
    Ok(())
}

/// Asks the person for a step (a sign-in, a captcha) in a banner on the page, and waits for them to press Done. It needs the
/// person, so the agent's tab comes forward.
async fn handoff(tab: &str, op: &Value, key: &str, name: &str) -> Result<Value, String> {
    let message = text(op, "message")?.to_owned();
    as_sent(tab).await?;
    let (done, receiver) = oneshot();
    with(|page| page.tabs.activate(tab));
    tabs_changed();
    drop(agent(|agent| agent.handoff.replace(Handoff { message, key: key.to_owned(), agent: name.to_owned(), done })));
    match within(op["timeout_ms"].as_f64().unwrap_or(120_000.0) as u32, receiver).await {
        Some(Some(())) => Ok(tab_status(tab)),
        Some(None) => Err("The person hasn't pressed Done: you went on with the page or another step was asked of them, so the banner is gone.".into()),
        None => {
            drop(agent(|agent| agent.handoff.take()));
            Err("The person didn't press Done in time. Ask them again, or carry on without that step.".into())
        }
    }
}

/// The agent acts on the page while the person is asked for a step, so it no longer waits for them: its call gave up (the
/// link to Wings did after five minutes, and the banner stayed) or it never waited.
fn went_on(key: &str) {
    drop(agent(|agent| agent.handoff.take_if(|handoff| handoff.key == key)));
}

/// The caller's tabs, for `browser__tabs`: the borrowed ones say so.
fn tab_list(key: &str) -> Value {
    let (now, mine) = with(|page| {
        let mine = page.tabs.of(key).into_iter().map(|tab| (tab.id.clone(), agent_url(&tab.state), tab.state.title.clone(), tab.borrowed, page.tabs.group(key).map(|group| group.name.clone())));
        (page.tabs.target(key), mine.collect::<Vec<_>>())
    });
    Value::Array(mine.into_iter().map(|(id, url, title, borrowed, group)| json!({ "id": id, "url": url, "title": title, "active": now.as_deref() == Some(id.as_str()), "borrowed": borrowed, "group": group })).collect())
}

/// The person's own tabs an agent may ask to borrow: those showing a web page that isn't on a site signed in with imported
/// cookies. Main leaves out the sites the person keeps agents from.
fn yours() -> Value {
    with(|page| {
        let tabs = page.tabs.of("").into_iter().filter(|tab| !tab.blank && !tab.state.imported && (tab.url().starts_with("https://") || tab.url().starts_with("http://")));
        tabs.map(|tab| json!({ "id": tab.id, "url": tab.url(), "title": tab.state.title })).collect::<Vec<_>>().into()
    })
}

/// What `browser__tabs` answers: the caller's tabs, and a sentence about what just happened when something did.
fn tabs_answer(key: &str, note: Option<String>) -> Result<Value, String> {
    Ok(json!({ "tabs": tab_list(key), "note": note }))
}

/// Moves the person's tab `id` into the caller's group, once the person said yes for the site it showed then: it may have gone
/// elsewhere while they decided.
fn grant(key: &str, name: &str, id: &str, site: &str) -> Result<Value, String> {
    let still = with(|page| {
        page.tabs.get(id).filter(|tab| tab.group.is_none() && !tab.blank && !tab.state.imported).and_then(|tab| host_of(tab.url()))
    });
    if still.as_deref() != Some(site) {
        return Err(format!("Tab {id} isn't the person's tab on {site} any more, so it wasn't lent. Ask again from browser__tabs list."));
    }
    with(|page| {
        page.tabs.lend(id, key, name);
        page.tabs.touch(id, host::now());
    });
    tabs_changed();
    tabs_answer(key, Some(format!("The person lent you their tab {id}. It is your active tab now: return it with browser__tabs return when you are done.")))
}

/// Lists, selects, returns or closes the caller's own tabs, never anyone else's: a borrowed tab is the person's, so closing it
/// returns it. `yours` and `grant` are main's alone: `grant` is what it asks once the person said yes.
async fn tabs(op: &Value, key: &str, name: &str) -> Result<Value, String> {
    let action = op["action"].as_str().unwrap_or("list");
    // A caller with no tab group yet may still look at the person's tabs and be lent one.
    if !key.is_empty() && with(|page| page.tabs.group(key).is_none()) && !matches!(action, "list" | "yours" | "grant") {
        return Err(NO_TAB.into());
    }
    let own = |id: &str| with(|page| page.tabs.get(id).is_some_and(|tab| tab.group.as_deref().unwrap_or_default() == key));
    match action {
        "list" => {}
        "yours" if !key.is_empty() => return Ok(yours()),
        "grant" if !key.is_empty() => return grant(key, name, text(op, "tab")?, text(op, "site")?),
        action @ ("select" | "close" | "return") => {
            let id = text(op, "tab").map_err(|_| format!("{action} takes the tab's id: browser__tabs list shows them."))?;
            if !own(id) {
                return Err(format!("You have no tab {id}: browser__tabs list shows yours."));
            }
            let borrowed = with(|page| page.tabs.get(id).is_some_and(|tab| tab.borrowed));
            if action == "return" && !borrowed {
                return Err(format!("Tab {id} is yours, not one you borrowed: close it to close it."));
            }
            if action == "select" {
                with(|page| {
                    page.tabs.select(id);
                    page.tabs.touch(id, host::now());
                });
                tabs_changed();
            } else if borrowed {
                // The person's tab is theirs: whatever an agent put on it comes off, and it goes back as it is.
                drop(as_sent(id).await);
                with(|page| page.tabs.give_back(id));
                tabs_changed();
                let said = if action == "close" { format!("Tab {id} is the person's, so it was returned to them and not closed.") } else { format!("Returned tab {id} to the person.") };
                return tabs_answer(key, Some(said));
            } else {
                let last = with(|page| page.tabs.list.len() == 1);
                browser_page::close_tab(id);
                // The window of an agent that is done has nothing left to show: it stayed, blank, until the person closed it.
                if popped() && last {
                    close_window_left_blank();
                }
            }
        }
        other => return Err(format!("tabs takes an action of list, select, close, borrow or return, not {other}.")),
    }
    tabs_answer(key, None)
}

/// `op` with each selector it has as the ref of the one element it matches (`refOf`), so an element the snapshot gave no
/// ref, like a heading, can be named, and one can be acted on without a snapshot first.
async fn refs_for(tab: &str, op: &Value) -> Result<Value, String> {
    let mut op = op.clone();
    for (selector, reference) in [("selector", "ref"), ("fromSelector", "from"), ("toSelector", "to")] {
        if let Some(selector) = op[selector].as_str().map(str::to_owned) {
            op[reference] = helper(tab, "refOf", &[json!(selector)]).await?;
        }
    }
    for at in 0..op["fields"].as_array().map_or(0, Vec::len) {
        if let Some(selector) = op["fields"][at]["selector"].as_str().map(str::to_owned) {
            op["fields"][at]["ref"] = helper(tab, "refOf", &[json!(selector)]).await?;
        }
    }
    Ok(op)
}

/// Runs one thing main asked.
pub async fn run(op: Value) -> Result<Value, String> {
    let (key, name) = caller(&op);
    let name_of = op["op"].as_str().unwrap_or_default();
    // The person drives the tab: nothing the agent asks of it runs, only where it stands.
    if taken_over(&key) && name_of != "status" && !(name_of == "tabs" && op["action"].as_str().unwrap_or("list") == "list") {
        return Err(TAKEN_OVER.into());
    }
    if !LOOKS.contains(&name_of) && !(name_of == "tabs" && op["action"].as_str().unwrap_or("list") == "list") {
        went_on(&key);
    }
    // Main's own look at the page has no caller; a tool's look is at the caller's tab.
    match name_of {
        "status" if op.get("caller").is_none() => return Ok(status()),
        "navigate" => return navigate(&op, &key, &name).await,
        "tabs" => return tabs(&op, &key, &name).await,
        "downloads" => return Ok(downloads(&key)),
        _ => {}
    }
    let tab = target(&key)?;
    with(|page| page.tabs.touch(&tab, host::now()));
    let borrowed = with(|page| page.tabs.get(&tab).is_some_and(|tab| tab.borrowed));
    let waiting = with(|page| page.tabs.get(&tab).and_then(|tab| waiting_on(&tab.state)));
    if let (Some((what, _)), false) = (&waiting, WHILE_WAITING.contains(&name_of)) {
        return Err(match *what {
            "certificate" => "The page waits for the person to choose about its certificate. Use handoff to ask them, and don't click through it.".into(),
            _ => "The page waits for the person to type a name and a password in the sheet over the window. Use handoff to ask them.".into(),
        });
    }
    if !IN_DIALOG.contains(&name_of) {
        if let Some(words) = dialog_words(&tab) {
            return Err(words);
        }
        if !WHILE_WAITING.contains(&name_of) && name_of != "emulate" {
            ready(&tab).await;
        }
    }
    let op = if TARGETS.contains(&name_of) { refs_for(&tab, &op).await? } else { op.clone() };
    let string = |key: &str| text(&op, key).map(|value| json!(value));
    let done = match name_of {
        "status" => Ok(tab_status(&tab)),
        "screenshot" => screenshot(&tab, &op).await,
        "snapshot" => helper(&tab, "snapshot", &[json!(SNAPSHOT_MAX), json!({ "find": op["find"], "within": op["within"], "interactive": op["interactive"], "diff": op["diff"], "from": op["from"] })]).await,
        "click" => and_then(&tab, &key, pointer(&tab, "click", &op)).await,
        "hover" => pointer(&tab, "hover", &op).await,
        "fill" => and_then(&tab, &key, fill(&tab, &op)).await,
        "type" => and_then(&tab, &key, type_text(&tab, &op)).await,
        "press" => and_then(&tab, &key, press(&tab, &op)).await,
        "select" => and_then(&tab, &key, helper(&tab, "select", &[string("ref")?, op["values"].clone()])).await,
        "performance" => performance(&tab, &op).await,
        "styles" => command(&tab, |token| json!({ "action": "styles", "ref": op["ref"], "properties": op["properties"], "token": token })).await,
        "pdf" => command(&tab, |token| {
            json!({ "action": "pdf", "path": op["path"], "landscape": op["landscape"], "background": op["background"], "scale": op["scale"], "pageRanges": op["pageRanges"], "token": token })
        })
        .await,
        "mock_network" if key.is_empty() || borrowed => Err("mock_network is for an agent's own tab, not the person's.".into()),
        "mock_network" => put_on(&tab, "mock", "mocks", &op["mocks"], |tab| &mut tab.mocked).await,
        "logpoints" if key.is_empty() || borrowed => Err("logpoints is for an agent's own tab, not the person's.".into()),
        "logpoints" => put_on(&tab, "logpoints", "points", &op["points"], |tab| &mut tab.logged).await,
        "memory" if key.is_empty() || borrowed => Err("memory is for an agent's own tab, not the person's.".into()),
        "memory" => {
            command_in(MEMORY_MS, &tab, |token| {
                json!({ "action": "memory", "do": op["action"], "path": op["path"], "before": op["before"], "after": op["after"], "name": op["name"], "limit": op["limit"], "token": token })
            })
            .await
        }
        "emulate" if key.is_empty() || borrowed => Err("emulate is for an agent's own tab, not the person's.".into()),
        "emulate" => {
            let now = command(&tab, |token| json!({ "action": "emulate", "set": op["set"], "token": token })).await;
            if let Ok(now) = &now {
                let set = now.as_object().is_some_and(|set| !set.is_empty()).then(|| now.clone());
                with(|page| page.tabs.get_mut(&tab).into_iter().for_each(|tab| tab.emulated = set.clone()));
            }
            now
        }
        "scroll" => helper(&tab, "scroll", &[json!({ "ref": op["ref"], "to": op["to"], "x": op["x"], "y": op["y"] })]).await,
        "drag" => and_then(&tab, &key, drag(&tab, &op)).await,
        "network" => network(&tab, &op).await,
        "eval" => command(&tab, |token| wings_plugin::ui::web_eval(&agent_js::returning(op["script"].as_str().unwrap_or_default()), true, token))
            .await
            .map_err(|why| if why == SLOW { EVAL_SLOW.to_owned() } else { why }),
        "logs" => command(&tab, |token| json!({ "action": "logs", "token": token })).await,
        "dialog" => {
            let accept = op["accept"].as_bool().ok_or("dialog takes accept: true for OK or false for Cancel")?;
            // Asked of the page while its dialog is open, which ends every other wait (`changed`).
            let (sender, receiver) = oneshot();
            let token = with(|page| page.tabs.run(&tab, |token| json!({ "action": "dialog", "accept": accept, "text": op["text"], "token": token }))).ok_or("That tab is closed.")?;
            agent(|agent| agent.waiting.insert(token, (String::new(), sender)));
            within(RESULT_MS, receiver).await.flatten().unwrap_or_else(|| Err("The page took too long to answer.".into()))
        }
        "wait_for" => wait_for(&tab, &op).await,
        "pop_out" | "pop_in" if borrowed => Err("This tab is the person's, which they lent you: it can't be moved to a window. Return it with browser__tabs when you are done.".into()),
        "pop_out" => pop_out(&tab, size_of(&op)).await,
        "pop_in" => pop_in(&tab).await,
        "resize" => resize(size_of(&op)).await,
        "handoff" => handoff(&tab, &op, &key, &name).await,
        "upload" => command(&tab, |token| json!({ "action": "upload", "ref": op["ref"], "selector": op["selector"], "files": op["files"], "token": token })).await,
        "screenshot_diff" => command(&tab, |token| json!({ "action": "screenshotDiff", "baseline": op["baseline"], "threshold": op["threshold"], "clip": op["clip"], "current": op["current"], "diff": op["diff"], "token": token })).await,
        "recording" => command(&tab, |token| json!({ "action": "record", "do": op["do"], "path": op["path"], "fps": op["fps"], "maxMs": op["maxMs"], "token": token })).await,
        "demonstrate" => demonstrate(&tab, &op, &name).await,
        "webmcp" => webmcp(&tab, &op).await,
        other => Err(format!("The page doesn't know {other}")),
    };
    let kept_out = with(|page| page.tabs.get(&tab).is_some_and(|tab| tab.state.imported));
    done.map_err(|error| if kept_out { format!("{error}. {KEPT_OUT}") } else { error })
}

/// Done pressed on the banner.
fn done() {
    if let Some(handoff) = agent(|agent| agent.handoff.take()) {
        handoff.done.send(());
    }
}

/// Done (`send` true) or Cancel pressed on the banner of a demonstration.
fn demo_end(send: bool) {
    agent(|agent| {
        if let Some(demo) = agent.demo.as_mut() {
            demo.ended.get_or_insert(send);
        }
    });
}

/// The person shows the agent a flow in the tab, which comes forward with a banner and Done and Cancel buttons. What they do
/// is recorded (`agent_demo.rs`) by asking the tab's page for it twice a second, until they press one or the time is out.
async fn demonstrate(tab: &str, op: &Value, name: &str) -> Result<Value, String> {
    let message = text(op, "message")?.to_owned();
    if agent(|agent| agent.demo.is_some()) {
        return Err("The person is already showing something in this page: try again once they have pressed Done.".into());
    }
    as_sent(tab).await?;
    let limit = op["timeout_ms"].as_f64().unwrap_or(600_000.0);
    let url_of = || with(|page| page.tabs.get(tab).map(|tab| agent_url(&tab.state)));
    let mut recorder = Recorder::new(&url_of().unwrap_or_default());
    with(|page| page.tabs.activate(tab));
    tabs_changed();
    agent(|agent| agent.demo = Some(Demo { message, agent: name.to_owned(), steps: 0, ended: None }));
    let begun = host::now();
    let (mut ended, mut refused) = (None, None);
    loop {
        host::sleep(agent_demo::POLL_MS).await;
        let Some(url) = url_of() else {
            ended = Some("the tab was closed");
            break;
        };
        let pressed = agent(|agent| agent.demo.as_ref().is_none_or(|demo| demo.ended.is_some()));
        let late = host::now() - begun >= limit;
        // The last ask also ends the recorder, so it stops listening in the page.
        let last = pressed || late;
        let script = agent_demo::script(last);
        match within(3000, command(tab, |token| wings_plugin::ui::web_eval(&script, false, token))).await {
            Some(Ok(events)) => recorder.events(&events),
            // A page with a password field runs no script, so its steps go unseen: the agent hears why.
            Some(Err(why)) => refused = Some(why),
            None => {}
        }
        recorder.navigated(&url);
        agent(|agent| agent.demo.iter_mut().for_each(|demo| demo.steps = recorder.steps().len()));
        with(|page| page.tabs.touch(tab, host::now()));
        if last {
            if !pressed {
                ended = Some("the time was out");
            }
            break;
        }
    }
    if agent(|agent| agent.demo.take().is_some_and(|demo| demo.ended == Some(false))) {
        return Err("The person pressed Cancel: they didn't show you this. Ask them what they'd like, or carry on another way.".into());
    }
    let mut answer = recorder.answer();
    if let Some(why) = ended {
        answer["endedBecause"] = json!(why);
    }
    if let Some(why) = refused {
        answer["notRecorded"] = json!(format!("Some steps in the page couldn't be recorded: {why}"));
    }
    Ok(answer)
}

/// The tools a page offers through WebMCP, or one run by name. The tab's isolated world is asked first, which is where a
/// browser's own WebMCP is; a page that defines `modelContext` itself (a polyfill) is only seen from its own world.
async fn webmcp(tab: &str, op: &Value) -> Result<Value, String> {
    let action = op["action"].as_str().unwrap_or("list");
    let name = op["name"].as_str().unwrap_or_default();
    let timeout = op["timeout"].as_u64().unwrap_or(agent_webmcp::TIMEOUT_MS);
    let script = agent_webmcp::script(action, name, &op["input"], op["frame"].as_str(), timeout);
    let ask = |page_world: bool| {
        let script = script.clone();
        command(tab, move |token| wings_plugin::ui::web_eval(&script, page_world, token))
    };
    let first = ask(false).await?;
    if !webmcp_wants_page_world(action, &first) {
        return Ok(first);
    }
    // A page that refuses the page world (a site signed in with imported cookies) leaves what the isolated world said.
    match ask(true).await {
        Ok(second) if !webmcp_wants_page_world(action, &second) || (action == "list" && second["available"] == true) => Ok(second),
        _ if action == "call" => Err(format!("No WebMCP tool named {name}: webmcp with action list shows what the page offers.")),
        _ => Ok(first),
    }
}

/// Whether the isolated world's answer is not the whole story: no WebMCP there, or no such tool.
fn webmcp_wants_page_world(action: &str, answer: &Value) -> bool {
    if action == "call" { answer["found"] != true } else { answer["tools"].as_array().is_none_or(|tools| tools.is_empty()) }
}

/// The banner over an agent's tab while it waits on the person: to show it a flow (`demonstrate`), which is recorded until
/// they press Done, or to do a step only they can (`handoff`). It says which agent asks, as its tab group is named.
pub fn handoff_banner() -> Option<Node> {
    // In a bar, which sets it in from the page's sides as the toolbar is: a row alone met the page's edge.
    let banner = |key: &'static str, tone: &str, title: &str, context: String, message: String, note: String, buttons: Vec<Node>| {
        let heading = row().prop("gap", "s").prop("align", "center").child(dot().prop("tone", tone)).child(title_with_context(title, &context));
        let words = stack().prop("grow", true).prop("gap", "xs").child(heading).child(wings_plugin::ui::text(message)).child(small(note).prop("tone", "muted"));
        bar("bottom", [card().child(row().prop("gap", "m").prop("align", "center").child(words).children(buttons))]).key(key)
    };
    let demo = agent(|agent| agent.demo.as_ref().filter(|demo| demo.ended.is_none()).map(|demo| (demo.message.clone(), demo.agent.clone(), demo.steps)));
    if let Some((message, name, steps)) = demo {
        let count = match steps {
            0 => "Nothing recorded yet.".to_owned(),
            1 => "1 step recorded.".to_owned(),
            n => format!("{n} steps recorded."),
        };
        let note = format!("{count} Do it in the page below, then press Done. Passwords are never recorded.");
        let buttons = vec![button("Cancel", "ghost", false, || demo_end(false)), button("Done", "default", false, || demo_end(true))];
        return Some(banner("demo", "danger", "Recording your steps", format!("for {name}"), message, note, buttons));
    }
    let (message, name) = agent(|agent| agent.handoff.as_ref().map(|handoff| (handoff.message.clone(), handoff.agent.clone())))?;
    let note = "Do it in the page below, then press Done.".to_owned();
    Some(banner("handoff", "warn", "Your turn", format!("{name} is waiting"), message, note, vec![button("Done", "default", false, done)]))
}

/// Pop out, or put back when this page is a window: its toolbar button, for the tab shown.
pub fn pop_button_action() {
    spawn(async {
        let (popped, tab) = (agent(|agent| agent.popped), with(|page| page.active_id()));
        if let Err(error) = if popped { pop_in(&tab).await } else { pop_out(&tab, None).await } {
            browser_page::problem(error);
        }
    });
}

pub fn popped() -> bool {
    agent(|agent| agent.popped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    use wings_plugin::host::testing;

    fn record() -> Rc<RefCell<Vec<(String, Value)>>> {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let kept = calls.clone();
        testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            Ok(if method == "openView" { json!({ "width": 390, "height": 844 }) } else { Value::Null })
        });
        calls
    }

    fn run_op(op: Value) -> Rc<RefCell<Option<Result<Value, String>>>> {
        let out = Rc::new(RefCell::new(None));
        let slot = out.clone();
        spawn(async move { *slot.borrow_mut() = Some(run(op).await) });
        testing::settle();
        out
    }

    fn shown(url: &str, popped: bool) {
        with(|page| page.tabs.active_mut().state.url = url.into());
        agent(|agent| agent.popped = popped);
    }

    #[test]
    fn popping_out_opens_the_same_address_in_a_window_of_that_size_and_only_then_closes_the_tab() {
        let calls = record();
        shown("https://a.com/x", false);
        let out = run_op(json!({ "op": "pop_out", "width": 390.0, "height": 844.0 }));
        assert_eq!(out.borrow().clone(), Some(Ok(json!({ "width": 390, "height": 844, "closed": true }))));
        assert_eq!(*calls.borrow(), [("openView".to_owned(), json!({ "id": "browser", "as": "window", "args": { "url": "https://a.com/x", "window": true }, "newTab": false, "width": 390.0, "height": 844.0 }))]);
        // The answer is out before the tab goes, which ends the frame.
        testing::fire_timers();
        testing::settle();
        assert_eq!(calls.borrow().last().map(|call| call.0.as_str()), Some("closeTab"));
    }

    #[test]
    fn putting_back_opens_a_tab_with_the_address_then_closes_the_window_and_a_tab_cant_be_put_back() {
        let calls = record();
        shown("https://a.com/x", true);
        assert_eq!(run_op(json!({ "op": "pop_in" })).borrow().clone(), Some(Ok(json!({ "closed": true }))));
        assert_eq!(calls.borrow()[0], ("openView".to_owned(), json!({ "id": "browser", "as": "tab", "args": { "url": "https://a.com/x" }, "newTab": false })));
        testing::fire_timers();
        testing::settle();
        assert_eq!(calls.borrow().last().map(|call| call.0.as_str()), Some("closeTab"));
        assert!(run_op(json!({ "op": "pop_out" })).borrow().clone().unwrap().unwrap_err().contains("already in a window"));
        shown("https://a.com/x", false);
        assert!(run_op(json!({ "op": "pop_in" })).borrow().clone().unwrap().is_err());
    }

    /// An agent's window opened while you look at another project was that project's, so the agent lost it at once.
    #[test]
    fn a_page_an_agent_opens_is_its_projects_whatever_project_is_on_screen() {
        testing::answer(|method, _| Ok(if method == "project" { json!({ "id": "/on-screen" }) } else { Value::Null }));
        start(Some(&json!({ "url": "https://a.com/", "window": true, "group": { "key": "a", "name": "Agent" }, "project": "/agents" })));
        testing::settle();
        assert_eq!(agent(|agent| agent.project.clone()), "/agents");
        start(Some(&json!({ "url": "https://a.com/" })));
        testing::settle();
        assert_eq!(agent(|agent| agent.project.clone()), "/on-screen");
    }

    #[test]
    fn putting_back_one_tab_of_several_keeps_the_window_with_the_others() {
        let calls = record();
        with(|page| {
            page.tabs = crate::tabs::Tabs::new(Some("https://mine.com/"), None);
            page.tabs.open(Some(("a", "Agent")), Some("https://a.com/"));
        });
        agent(|agent| (agent.popped, agent.project) = (true, "/p".into()));
        let out = run_op(json!({ "op": "pop_in", "caller": { "key": "a", "name": "Agent" } }));
        assert_eq!(out.borrow().clone(), Some(Ok(json!({ "closed": false }))));
        testing::fire_timers();
        testing::settle();
        assert_eq!(calls.borrow()[0].1["args"], json!({ "url": "https://a.com/", "group": { "key": "a", "name": "Agent" }, "project": "/p" }));
        assert!(calls.borrow().iter().all(|call| call.0 != "closeTab"));
        assert_eq!(with(|page| page.tabs.list.iter().map(|tab| tab.url().to_owned()).collect::<Vec<_>>()), ["https://mine.com/"]);
    }

    #[test]
    fn closing_the_last_tab_of_a_window_closes_the_window_and_leaves_one_that_holds_the_persons_tab() {
        // Popped out, with the person's tab, with the person typing in the blank tab before the window closes.
        for (popped, own, typing, closes) in [(true, Some(Some("https://mine.com/")), false, false), (true, Some(None), false, false), (true, None, false, true), (true, None, true, false), (false, None, false, false)] {
            let calls = record();
            let agents = with(|page| {
                page.tabs = crate::tabs::Tabs::new(own.flatten(), None);
                let id = page.tabs.open(Some(("a", "Agent")), Some("https://a.com/"));
                if own.is_none() {
                    page.tabs.close("t1");
                }
                id
            });
            agent(|agent| agent.popped = popped);
            let out = run_op(json!({ "op": "tabs", "action": "close", "tab": agents, "caller": { "key": "a", "name": "Agent" } }));
            assert_eq!(out.borrow().clone(), Some(Ok(json!({ "tabs": [], "note": null }))), "it has no tab left");
            if typing {
                with(|page| page.tabs.active_mut().typed = Some("wiki".into()));
            }
            testing::fire_timers();
            testing::settle();
            assert_eq!(calls.borrow().iter().any(|call| call.0 == "closeTab"), closes, "popped {popped}, own {own:?}, typing {typing}");
        }
    }

    #[test]
    fn resize_sizes_a_window_and_says_a_tab_has_none() {
        let calls = record();
        shown("https://a.com/", false);
        assert!(run_op(json!({ "op": "resize", "width": 500.0, "height": 600.0 })).borrow().clone().unwrap().unwrap_err().contains("pop_out"));
        shown("https://a.com/", true);
        run_op(json!({ "op": "resize", "width": 500.0, "height": 600.0 }));
        assert_eq!(*calls.borrow(), [("resizeWindow".to_owned(), json!({ "width": 500.0, "height": 600.0 }))]);
    }

    #[test]
    fn an_agent_hears_only_the_origin_and_no_title_of_a_page_signed_in_with_imported_cookies() {
        let state = |imported: bool| wings_plugin::ui::WebState {
            url: "https://me@mail.example.com:8443/u/0/inbox?code=secret".into(),
            title: "Inbox (3) - ana@example.com".into(),
            imported,
            ..Default::default()
        };
        assert_eq!(agent_url(&state(true)), "https://mail.example.com:8443");
        assert_eq!(agent_url(&state(false)), state(false).url);
        record();
        with(|page| page.tabs.active_mut().state = state(true));
        let told = status();
        assert_eq!((told["url"].as_str(), told["title"].as_str()), (Some("https://mail.example.com:8443"), Some("")));
    }

    /// A script that polls the page past the wait was told the page might be loading, and wrote the same loop again.
    #[test]
    fn a_script_still_running_at_the_wait_says_it_ran_too_long_and_points_at_wait_for() {
        record();
        let out = run_op(json!({ "op": "eval", "script": "for (;;) await new Promise(r => setTimeout(r, 2000));" }));
        testing::fire_timers();
        testing::settle();
        assert_eq!(out.borrow().clone(), Some(Err(EVAL_SLOW.into())));
    }

    #[test]
    fn a_script_runs_as_a_command_with_a_token_and_its_result_comes_back_by_that_token() {
        record();
        let out = run_op(json!({ "op": "eval", "script": "return 1" }));
        let command = with(|page| page.tabs.active_tab().commands.last().cloned()).unwrap();
        assert_eq!(command["action"], "eval");
        assert_eq!(command["world"], "page");
        assert!(out.borrow().is_none(), "waiting for the view");
        result(&json!({ "token": command["token"], "value": 1 }));
        testing::settle();
        assert_eq!(out.borrow().clone(), Some(Ok(json!(1))));
        // The helper's calls run in the isolated world, and a failure is the view's error: a click asks where the element is.
        let out = run_op(json!({ "op": "click", "ref": "e1" }));
        let command = with(|page| page.tabs.active_tab().commands.last().cloned()).unwrap();
        assert!(command.get("world").is_none() && command["script"].as_str().unwrap().ends_with("return w.locate(\"e1\");"));
        result(&json!({ "token": command["token"], "error": "Ref e1 is stale" }));
        testing::settle();
        assert_eq!(out.borrow().clone(), Some(Err("Ref e1 is stale".into())));
    }

    #[test]
    fn an_op_without_what_it_needs_or_unknown_is_an_error_and_a_navigation_takes_one_of_url_or_action() {
        record();
        assert!(run_op(json!({ "op": "click" })).borrow().clone().unwrap().is_err());
        assert!(run_op(json!({ "op": "nope" })).borrow().clone().unwrap().unwrap_err().contains("doesn't know"));
        assert!(run_op(json!({ "op": "navigate", "url": "a.com", "action": "back" })).borrow().clone().unwrap().is_err());
        assert!(run_op(json!({ "op": "wait_for" })).borrow().clone().unwrap().is_err());
    }

    #[test]
    fn a_handoff_shows_the_banner_until_done_is_pressed_and_gives_up_when_time_is_out() {
        record();
        let out = run_op(json!({ "op": "handoff", "message": "Sign in", "timeout_ms": 5000 }));
        assert!(handoff_banner().is_some());
        done();
        testing::settle();
        assert!(out.borrow().clone().unwrap().is_ok() && handoff_banner().is_none());
        let out = run_op(json!({ "op": "handoff", "message": "Sign in", "timeout_ms": 5000 }));
        testing::fire_timers();
        testing::settle();
        assert!(out.borrow().clone().unwrap().unwrap_err().contains("didn't press Done"));
    }

    #[test]
    fn a_handoff_ends_when_its_agent_goes_on_without_it_and_not_when_it_only_looks() {
        record();
        person_at("https://mine.com/");
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
        navigate_as("ses-b", "B", "https://b.com/", false).unwrap();
        let ask = |key: &str, name: &str| run_op(json!({ "op": "handoff", "message": format!("{name}'s step"), "timeout_ms": 600000, "caller": caller_for(key, name) }));
        let out = ask("ses-a", "A");
        for op in ["status", "screenshot", "snapshot", "logs", "network", "downloads"] {
            run_op(json!({ "op": op, "caller": caller_for("ses-a", "A") }));
        }
        run_op(json!({ "op": "tabs", "action": null, "caller": caller_for("ses-a", "A") }));
        run_op(json!({ "op": "click", "ref": "e1", "caller": caller_for("ses-b", "B") }));
        assert!(handoff_banner().is_some() && out.borrow().is_none(), "looking, and another agent's click, leave it");
        // The link to Wings gave up on the call, and the agent filled in the form: the banner stayed over the page.
        run_op(json!({ "op": "select", "ref": "e1", "values": ["x"], "caller": caller_for("ses-a", "A") }));
        assert!(handoff_banner().is_none());
        assert!(out.borrow().clone().unwrap().unwrap_err().contains("you went on"));
        // Another step asked takes the place of the one before, whose end leaves the new one.
        let (first, second) = (ask("ses-a", "A"), ask("ses-b", "B"));
        assert!(first.borrow().clone().unwrap().is_err() && second.borrow().is_none());
        assert!(wings_plugin::ui::tree_json(handoff_banner().unwrap()).to_string().contains("B's step"));
        done();
        testing::settle();
        assert!(second.borrow().clone().unwrap().is_ok() && handoff_banner().is_none());
    }

    #[test]
    fn a_key_that_opens_a_selects_menu_asks_first_whether_a_select_has_the_focus() {
        record();
        person_at("https://mine.com/");
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
        for key in ["ArrowDown", "ArrowUp", "Space", "Shift+ArrowDown", "Down", "up", " ", "Alt+Down", "f4"] {
            let out = run_op(json!({ "op": "press", "key": key, "caller": caller_for("ses-a", "A") }));
            let asked = with(|page| page.tabs.get("t2").unwrap().commands.last().cloned()).unwrap();
            assert!(asked["script"].as_str().unwrap().ends_with("return w.no_menu();"), "{key}");
            result(&json!({ "token": asked["token"], "error": "The focus is on e1, a select" }));
            testing::settle();
            assert!(out.borrow().clone().unwrap().unwrap_err().contains("a select"), "{key} isn't sent");
            assert_eq!(with(|page| page.tabs.get("t2").unwrap().commands.last().cloned()).unwrap()["token"], asked["token"]);
        }
        run_op(json!({ "op": "press", "key": "Enter", "caller": caller_for("ses-a", "A") }));
        assert_eq!(with(|page| page.tabs.get("t2").unwrap().commands.last().cloned()).unwrap()["action"], "input", "any other key goes out at once");
    }

    #[test]
    fn a_tool_that_fails_on_a_kept_out_site_says_how_to_ask() {
        record();
        with(|page| page.tabs.active_mut().state.imported = true);
        let out = run_op(json!({ "op": "eval", "script": "return 1" }));
        let command = with(|page| page.tabs.active_tab().commands.last().cloned()).unwrap();
        result(&json!({ "token": command["token"], "error": "no plugin reads or acts on it" }));
        testing::settle();
        assert_eq!(out.borrow().clone().unwrap().unwrap_err(), format!("no plugin reads or acts on it. {KEPT_OUT}"));
    }

    fn caller_for(key: &str, name: &str) -> Value {
        json!({ "key": key, "name": name })
    }

    /// Runs `op` as `key` and lets the load it starts finish, as the view's state events and the clock would.
    fn run_loaded(op: Value) -> Result<Value, String> {
        let out = run_op(op);
        testing::set_now(host::now() + 2000.0);
        testing::fire_timers();
        testing::settle();
        let done = out.borrow().clone();
        done.expect("the op finished")
    }

    fn navigate_as(key: &str, name: &str, url: &str, new_tab: bool) -> Result<Value, String> {
        run_loaded(json!({ "op": "navigate", "url": url, "new_tab": new_tab, "caller": caller_for(key, name) }))
    }

    /// The person's tab t1 is showing a page.
    fn person_at(url: &str) {
        with(|page| {
            *page = browser_page::Page::default();
            page.tabs.send("t1", "load", Some(url));
            page.tabs.active_mut().state.url = url.into();
        });
    }

    #[test]
    fn two_agents_each_get_a_tab_group_of_their_own_and_the_persons_tab_is_left_alone() {
        record();
        person_at("https://mine.com/");
        let a = navigate_as("ses-a", "Fix login bug", "https://a.com/", false).unwrap();
        let b = navigate_as("ses-b", "Write docs", "https://b.com/", false).unwrap();
        assert_eq!((a["tab"].as_str(), a["group"].as_str(), b["tab"].as_str(), b["group"].as_str()), (Some("t2"), Some("Fix login bug"), Some("t3"), Some("Write docs")));
        assert_eq!(with(|page| page.tabs.active.clone()), "t1", "the person still sees their own tab");
        // Another address for A goes to A's tab, not B's and not the person's.
        navigate_as("ses-a", "Fix login bug", "https://a.com/next", false).unwrap();
        let starts = with(|page| page.tabs.list.iter().map(|tab| (tab.id.clone(), tab.start.clone(), tab.commands.last().map(|command| command["url"].clone()))).collect::<Vec<_>>());
        assert_eq!(starts[0], ("t1".into(), "https://mine.com/".into(), None));
        assert_eq!(starts[1], ("t2".into(), "https://a.com/".into(), Some(json!("https://a.com/next"))));
        assert_eq!(starts[2], ("t3".into(), "https://b.com/".into(), None));
        // The page tells main about its groups.
        assert_eq!(status()["groups"], json!(["ses-a", "ses-b"]));
    }

    #[test]
    fn a_call_with_no_key_works_in_the_persons_own_tab_as_before() {
        record();
        person_at("https://mine.com/");
        navigate_as("ses-a", "Agent", "https://a.com/", false).unwrap();
        let out = run_loaded(json!({ "op": "navigate", "url": "https://next.com/" }));
        assert_eq!(out.unwrap()["tab"], "t1");
        assert_eq!(with(|page| page.tabs.get("t1").unwrap().commands.last().map(|command| command["url"].clone())), Some(json!("https://next.com/")));
        // And a tab shown that is an agent's doesn't move the person's tab for it.
        with(|page| page.tabs.activate("t2"));
        assert_eq!(with(|page| page.tabs.target("")), Some("t1".into()));
    }

    #[test]
    fn a_call_from_a_key_with_no_group_is_told_to_open_one_except_an_open_which_makes_it() {
        record();
        person_at("https://mine.com/");
        let nobody = caller_for("ses-x", "Agent");
        for op in [json!({ "op": "snapshot" }), json!({ "op": "click", "ref": "e1" }), json!({ "op": "status" }), json!({ "op": "navigate", "action": "reload" }), json!({ "op": "tabs", "action": "select", "tab": "t1" }), json!({ "op": "eval", "script": "1" }), json!({ "op": "screenshot" })] {
            let mut op = op;
            op["caller"] = nobody.clone();
            assert_eq!(run_op(op.clone()).borrow().clone(), Some(Err(NO_TAB.into())), "{op}");
        }
        assert_eq!(with(|page| page.tabs.list.len()), 1, "none of them made a tab");
        // Listing is allowed, so such a caller can see what it could ask for.
        let mut list = json!({ "op": "tabs", "action": "list" });
        list["caller"] = nobody.clone();
        assert_eq!(run_op(list).borrow().clone(), Some(Ok(json!({ "tabs": [], "note": null }))));
        assert!(navigate_as("ses-x", "Agent", "https://x.com/", false).is_ok());
        assert_eq!(with(|page| page.tabs.list.len()), 2);
    }

    #[test]
    fn an_op_acts_on_the_callers_tab_whichever_tab_is_shown() {
        record();
        person_at("https://mine.com/");
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
        navigate_as("ses-b", "B", "https://b.com/", false).unwrap();
        let out = run_op(json!({ "op": "click", "ref": "e1", "caller": caller_for("ses-b", "B") }));
        let sent = |id: &str| with(|page| page.tabs.get(id).unwrap().commands.last().cloned());
        assert!(sent("t3").is_some_and(|command| command["script"].as_str().unwrap().contains("e1")), "B's tab got it");
        assert!(sent("t2").is_none(), "A's tab did not");
        assert!(sent("t1").is_none(), "nor the person's");
        drop(out);
    }

    #[test]
    fn results_come_back_to_the_tab_and_the_waiter_that_asked_in_any_order() {
        record();
        person_at("https://mine.com/");
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
        navigate_as("ses-b", "B", "https://b.com/", false).unwrap();
        let one = run_op(json!({ "op": "eval", "script": "return 'a'", "caller": caller_for("ses-a", "A") }));
        let two = run_op(json!({ "op": "eval", "script": "return 'b'", "caller": caller_for("ses-b", "B") }));
        let token = |id: &str| with(|page| page.tabs.get(id).unwrap().commands.last().unwrap()["token"].as_u64().unwrap());
        let (a, b) = (token("t2"), token("t3"));
        assert_ne!(a, b, "one count for all the tabs");
        assert_eq!(with(|page| (page.tabs.tab_of_token(a).map(str::to_owned), page.tabs.tab_of_token(b).map(str::to_owned))), (Some("t2".into()), Some("t3".into())));
        result(&json!({ "token": b, "value": "from b" }));
        testing::settle();
        assert_eq!((one.borrow().clone(), two.borrow().clone()), (None, Some(Ok(json!("from b")))));
        result(&json!({ "token": a, "value": "from a" }));
        testing::settle();
        assert_eq!(one.borrow().clone(), Some(Ok(json!("from a"))));
    }

    #[test]
    fn closing_a_tab_ends_what_waited_on_it_at_once() {
        record();
        person_at("https://mine.com/");
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
        let waiting = run_op(json!({ "op": "eval", "script": "return 1", "caller": caller_for("ses-a", "A") }));
        assert!(waiting.borrow().is_none());
        browser_page::close_tab("t2");
        testing::settle();
        assert!(waiting.borrow().clone().unwrap().unwrap_err().contains("tab was closed"));
    }

    #[test]
    fn open_goes_to_the_current_tab_or_with_new_tab_to_another_of_the_callers_group_and_follows_only_where_watched() {
        record();
        person_at("https://mine.com/");
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
        navigate_as("ses-b", "B", "https://b.com/", false).unwrap();
        assert_eq!(with(|page| page.tabs.list.len()), 3);
        // A new tab in A's group; the person watches their own, so it stays behind.
        let more = navigate_as("ses-a", "A", "https://a.com/two", true).unwrap();
        assert_eq!((more["tab"].as_str(), with(|page| page.tabs.active.clone()).as_str()), (Some("t4"), "t1"));
        assert_eq!(with(|page| page.tabs.target("ses-a")), Some("t4".into()), "the new tab is A's current one");
        // The person looks at A's group: its next new tab comes forward, B's does not.
        with(|page| page.tabs.activate("t4"));
        navigate_as("ses-b", "B", "https://b.com/two", true).unwrap();
        assert_eq!(with(|page| page.tabs.active.clone()), "t4");
        navigate_as("ses-a", "A", "https://a.com/three", true).unwrap();
        assert_eq!(with(|page| page.tabs.active.clone()), "t6");
    }

    #[test]
    fn tabs_lists_selects_and_closes_only_the_callers_own_tabs() {
        record();
        person_at("https://mine.com/");
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
        navigate_as("ses-a", "A", "https://a.com/two", true).unwrap();
        navigate_as("ses-b", "B", "https://b.com/", false).unwrap();
        let tabs = |key: &str, extra: Value| {
            let mut op = json!({ "op": "tabs", "caller": caller_for(key, "X") });
            op.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            run_op(op).borrow().clone().unwrap()
        };
        let listed = tabs("ses-a", json!({ "action": "list" })).unwrap()["tabs"].clone();
        assert_eq!(listed.as_array().unwrap().iter().map(|tab| (tab["id"].as_str().unwrap(), tab["active"].as_bool().unwrap())).collect::<Vec<_>>(), [("t2", false), ("t3", true)]);
        assert!(tabs("ses-a", json!({ "action": "select", "tab": "t4" })).unwrap_err().contains("no tab t4"), "B's tab is not A's");
        assert!(tabs("ses-a", json!({ "action": "close", "tab": "t1" })).is_err(), "nor the person's");
        assert_eq!(with(|page| page.tabs.list.len()), 4);
        let selected = tabs("ses-a", json!({ "action": "select", "tab": "t2" })).unwrap();
        assert_eq!(selected["tabs"][0]["active"], true);
        assert_eq!(with(|page| page.tabs.target("ses-a")), Some("t2".into()));
        assert_eq!(with(|page| page.tabs.active.clone()), "t1", "selecting does not move the person");
        tabs("ses-a", json!({ "action": "close", "tab": "t2" })).unwrap();
        assert_eq!(with(|page| page.tabs.target("ses-a")), Some("t3".into()));
        // The person's own list, for a call with no key.
        let mine = tabs("", json!({ "action": "list" })).unwrap();
        assert_eq!(mine["tabs"].as_array().unwrap().len(), 1);
        assert!(tabs("ses-a", json!({ "action": "nope" })).is_err());
    }

    fn tabs_op(key: &str, extra: Value) -> Result<Value, String> {
        let mut op = json!({ "op": "tabs", "caller": caller_for(key, "A") });
        op.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        run_op(op).borrow().clone().unwrap()
    }

    /// The person's t1 at mine.com, and an agent A with its own tab t2.
    fn person_and_agent() {
        record();
        person_at("https://mine.com/x");
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
    }

    #[test]
    fn a_tab_main_grants_becomes_the_callers_active_tab_and_its_ops_act_on_it() {
        person_and_agent();
        let granted = tabs_op("ses-a", json!({ "action": "grant", "tab": "t1", "site": "mine.com" })).unwrap();
        assert_eq!((granted["tabs"][0]["id"].as_str(), granted["tabs"][0]["borrowed"].as_bool(), granted["tabs"][0]["active"].as_bool()), (Some("t1"), Some(true), Some(true)));
        assert!(granted["note"].as_str().unwrap().contains("lent you their tab t1"));
        assert_eq!(with(|page| page.tabs.target("ses-a")), Some("t1".into()));
        let status = run_op(json!({ "op": "status", "caller": caller_for("ses-a", "A") })).borrow().clone().unwrap().unwrap();
        assert_eq!(status["tab"], "t1", "the next op acts on the borrowed tab");
        let nav = run_op(json!({ "op": "navigate", "action": "reload", "caller": caller_for("ses-a", "A") }));
        testing::set_now(host::now() + 2000.0);
        testing::fire_timers();
        testing::settle();
        assert!(nav.borrow().clone().unwrap().is_ok());
        assert_eq!(with(|page| page.tabs.get("t1").unwrap().commands.last().map(|command| command["action"].clone())), Some(json!("reload")));
    }

    #[test]
    fn a_tab_the_person_didnt_lend_is_never_the_callers_and_only_their_own_tabs_are_offered() {
        person_and_agent();
        with(|page| {
            page.tabs.open(None, Some("https://signed-in.test/"));
            page.tabs.get_mut("t3").unwrap().state.imported = true;
            page.tabs.open(None, None);
            page.tabs.open(None, Some("file:///a.html"));
        });
        let listed = tabs_op("ses-a", json!({ "action": "yours" })).unwrap();
        assert_eq!(listed, json!([{ "id": "t1", "url": "https://mine.com/x", "title": "" }]), "not its own, not on a kept-out site, not blank, not a file");
        // Not another agent's, a kept-out site's or one whose page moved while the person decided.
        navigate_as("ses-b", "B", "https://b.com/", false).unwrap();
        let other = with(|page| page.tabs.target("ses-b")).unwrap();
        for (id, site) in [(other.as_str(), "b.com"), ("t3", "signed-in.test"), ("t1", "other.com"), ("t2", "a.com"), ("t99", "x")] {
            assert!(tabs_op("ses-a", json!({ "action": "grant", "tab": id, "site": site })).unwrap_err().contains("wasn't lent"), "{id}");
        }
        assert_eq!(with(|page| page.tabs.get("t1").unwrap().group.clone()), None);
        // The CLI has no group to lend to.
        assert!(tabs_op("", json!({ "action": "grant", "tab": "t1", "site": "mine.com" })).is_err());
        assert!(tabs_op("", json!({ "action": "yours" })).is_err());
    }

    #[test]
    fn a_tab_that_was_not_lent_stays_out_of_reach_of_the_callers_ops() {
        person_and_agent();
        assert_eq!(with(|page| page.tabs.target("ses-a")), Some("t2".into()));
        assert!(tabs_op("ses-a", json!({ "action": "select", "tab": "t1" })).unwrap_err().contains("no tab t1"));
        assert!(tabs_op("ses-a", json!({ "action": "close", "tab": "t1" })).is_err());
        assert!(tabs_op("ses-a", json!({ "action": "return", "tab": "t1" })).is_err());
        assert_eq!(with(|page| page.tabs.list.iter().filter(|tab| tab.group.is_none()).count()), 1);
    }

    #[test]
    fn close_on_a_borrowed_tab_returns_it_and_return_gives_it_back_with_its_page() {
        person_and_agent();
        tabs_op("ses-a", json!({ "action": "grant", "tab": "t1", "site": "mine.com" })).unwrap();
        let closed = tabs_op("ses-a", json!({ "action": "close", "tab": "t1" })).unwrap();
        assert!(closed["note"].as_str().unwrap().contains("not closed"), "{closed}");
        let (group, borrowed, url) = with(|page| page.tabs.get("t1").map(|tab| (tab.group.clone(), tab.borrowed, tab.url().to_owned()))).expect("still open");
        assert_eq!((group, borrowed, url.as_str()), (None, false, "https://mine.com/x"));
        assert_eq!(closed["tabs"].as_array().unwrap().len(), 1, "the agent has its own tab left");
        assert!(tabs_op("ses-a", json!({ "action": "return", "tab": "t1" })).unwrap_err().contains("no tab t1"), "it is the person's again");
        // Returned on purpose, and the agent's own tab can't be "returned".
        tabs_op("ses-a", json!({ "action": "grant", "tab": "t1", "site": "mine.com" })).unwrap();
        assert!(tabs_op("ses-a", json!({ "action": "return", "tab": "t2" })).unwrap_err().contains("not one you borrowed"));
        let back = tabs_op("ses-a", json!({ "action": "return", "tab": "t1" })).unwrap();
        assert!(back["note"].as_str().unwrap().contains("Returned tab t1"));
        assert_eq!(with(|page| page.tabs.get("t1").map(|tab| tab.group.clone())), Some(None));
    }

    #[test]
    fn returning_a_borrowed_tab_takes_off_what_the_agent_put_on_it() {
        person_and_agent();
        tabs_op("ses-a", json!({ "action": "grant", "tab": "t1", "site": "mine.com" })).unwrap();
        with(|page| page.tabs.get_mut("t1").unwrap().mocked = 2);
        let out = run_op(json!({ "op": "tabs", "action": "return", "tab": "t1", "caller": caller_for("ses-a", "A") }));
        let command = with(|page| page.tabs.get("t1").unwrap().commands.last().cloned()).expect("asked the view to drop the fake responses");
        assert_eq!((command["action"].clone(), command["mocks"].clone()), (json!("mock"), json!([])));
        result(&json!({ "token": command["token"], "value": [] }));
        testing::settle();
        assert!(out.borrow().clone().unwrap().is_ok());
        assert_eq!(with(|page| page.tabs.get("t1").unwrap().mocked), 0);
    }

    #[test]
    fn a_borrowed_tab_cant_be_popped_out_or_given_fake_responses_by_the_agent() {
        let calls = person_and_agent_calls();
        tabs_op("ses-a", json!({ "action": "grant", "tab": "t1", "site": "mine.com" })).unwrap();
        for op in [json!({ "op": "pop_out" }), json!({ "op": "pop_in" }), json!({ "op": "mock_network", "mocks": [] }), json!({ "op": "emulate", "set": {} }), json!({ "op": "logpoints", "points": [] }), json!({ "op": "memory", "action": "take" })] {
            let mut op = op;
            op["caller"] = caller_for("ses-a", "A");
            assert!(run_op(op.clone()).borrow().clone().unwrap().is_err(), "{op}");
        }
        assert!(calls.borrow().iter().all(|call| call.0 != "openView"), "no window was opened for the person's tab");
        assert!(with(|page| page.tabs.get("t1").is_some()));
    }

    fn person_and_agent_calls() -> Rc<RefCell<Vec<(String, Value)>>> {
        let calls = record();
        person_at("https://mine.com/x");
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
        calls
    }

    #[test]
    fn a_popped_out_borrowed_tab_opens_for_the_person_and_not_in_the_agents_group() {
        person_and_agent();
        tabs_op("ses-a", json!({ "action": "grant", "tab": "t1", "site": "mine.com" })).unwrap();
        assert_eq!(reopen_args("t1", json!({ "window": true })), json!({ "url": "https://mine.com/x", "window": true }));
        assert_eq!(reopen_args("t2", json!({}))["group"]["key"], "ses-a");
    }

    #[test]
    fn a_handoff_brings_the_agents_tab_forward_for_the_person() {
        record();
        person_at("https://mine.com/");
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
        assert_eq!(with(|page| page.tabs.active.clone()), "t1");
        let out = run_op(json!({ "op": "handoff", "message": "Sign in", "timeout_ms": 5000, "caller": caller_for("ses-a", "A") }));
        assert_eq!(with(|page| page.tabs.active.clone()), "t2");
        assert!(handoff_banner().is_some());
        done();
        testing::settle();
        assert!(out.borrow().clone().unwrap().is_ok());
    }

    #[test]
    fn popping_out_one_tab_of_several_moves_only_it_and_keeps_the_page_and_the_agents_group() {
        let calls = record();
        person_at("https://mine.com/");
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
        let out = run_op(json!({ "op": "pop_out", "width": 390.0, "height": 844.0, "caller": caller_for("ses-a", "A") }));
        assert_eq!(out.borrow().clone(), Some(Ok(json!({ "width": 390, "height": 844, "closed": false }))));
        assert_eq!(calls.borrow().iter().find(|call| call.0 == "openView").unwrap().1["args"], json!({ "url": "https://a.com/", "window": true, "group": { "key": "ses-a", "name": "A" }, "project": "" }));
        assert_eq!(with(|page| page.tabs.list.iter().map(|tab| tab.id.clone()).collect::<Vec<_>>()), ["t1"], "the tab left this page");
        assert!(with(|page| page.tabs.group("ses-a").is_none()));
        testing::fire_timers();
        testing::settle();
        assert!(calls.borrow().iter().all(|call| call.0 != "closeTab"), "the page still has the person's tab");
    }

    #[test]
    fn putting_a_window_page_back_reopens_its_address_with_no_group_for_the_person() {
        let calls = record();
        shown("https://a.com/x", true);
        with(|page| page.tabs.active_mut().group = None);
        assert_eq!(run_op(json!({ "op": "pop_in", "caller": caller_for("", "") })).borrow().clone(), Some(Ok(json!({ "closed": true }))));
        assert_eq!(calls.borrow()[0].1["args"], json!({ "url": "https://a.com/x" }));
    }

    /// The last command sent to `tab`, answered with `value`.
    fn answer_last(tab: &str, value: Value) -> Value {
        let command = with(|page| page.tabs.get(tab).unwrap().commands.last().cloned()).unwrap();
        result(&json!({ "token": command["token"], "value": value }));
        testing::settle();
        command
    }

    #[test]
    fn upload_diff_and_recording_send_the_view_the_commands_the_app_takes_and_return_its_answer() {
        record();
        person_at("https://mine.com/");
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
        let a = caller_for("ses-a", "A");
        let files = json!(["/tmp/a.png", { "name": "b.png", "data": "AAAA" }]);
        let out = run_op(json!({ "op": "upload", "ref": "e12", "selector": null, "files": files, "caller": a }));
        let sent = answer_last("t2", json!({ "files": 2 }));
        assert_eq!((sent["action"].clone(), sent["ref"].clone(), sent["selector"].clone(), sent["files"].clone()), (json!("upload"), json!("e12"), json!(null), files));
        assert_eq!(out.borrow().clone(), Some(Ok(json!({ "files": 2 }))));
        let out = run_op(json!({ "op": "screenshot_diff", "baseline": "/p/base.png", "threshold": 0.2, "clip": { "x": 0, "y": 0, "width": 10, "height": 10 }, "current": null, "diff": "/p/d.png", "caller": a }));
        let sent = answer_last("t2", json!({ "matches": true }));
        assert_eq!((sent["action"].clone(), sent["baseline"].clone(), sent["diff"].clone(), sent["threshold"].clone()), (json!("screenshotDiff"), json!("/p/base.png"), json!("/p/d.png"), json!(0.2)));
        assert_eq!(out.borrow().clone(), Some(Ok(json!({ "matches": true }))));
        let out = run_op(json!({ "op": "recording", "do": "start", "path": "/p/r.mp4", "fps": 30, "maxMs": 900000, "caller": a }));
        let sent = answer_last("t2", json!({ "recording": true }));
        assert_eq!((sent["action"].clone(), sent["do"].clone(), sent["fps"].clone(), sent["maxMs"].clone()), (json!("record"), json!("start"), json!(30), json!(900000)));
        assert!(out.borrow().clone().unwrap().is_ok());
        // None of them reached the person's tab or anyone else's.
        assert!(with(|page| page.tabs.get("t1").unwrap().commands.is_empty()));
    }

    #[test]
    fn a_demonstration_shows_a_banner_on_the_agents_tab_records_until_done_and_answers_steps_and_a_summary() {
        record();
        person_at("https://mine.com/");
        navigate_as("ses-a", "A", "https://a.com/login", false).unwrap();
        let out = run_op(json!({ "op": "demonstrate", "message": "Show me how to sign in", "timeout_ms": 60000, "caller": caller_for("ses-a", "A") }));
        assert_eq!(with(|page| page.tabs.active.clone()), "t2", "the tab comes forward");
        assert!(handoff_banner().is_some());
        // A second demonstration waits.
        assert!(run_op(json!({ "op": "demonstrate", "message": "x", "caller": caller_for("ses-a", "A") })).borrow().clone().unwrap().is_err());
        testing::fire_timers();
        testing::settle();
        let ask = answer_last("t2", json!([{ "t": "fill", "selector": "#pw", "role": "textbox", "name": "Password", "value": "hunter2", "inputType": "password" }]));
        assert!(ask["script"].as_str().unwrap().ends_with("return d.drain(false);"), "recording goes on");
        with(|page| page.tabs.get_mut("t2").unwrap().state.url = "https://a.com/home".into());
        // The banner says it records, for which agent, what it asked and how much it has.
        let banner = wings_plugin::ui::tree_json(handoff_banner().unwrap()).to_string();
        for words in ["Recording your steps", "for A", "Show me how to sign in", "1 step recorded.", "Cancel", "Done"] {
            assert!(banner.contains(words), "{words}: {banner}");
        }
        demo_end(true);
        assert!(handoff_banner().is_none(), "Done takes the banner away at once");
        testing::fire_timers();
        testing::settle();
        let last = answer_last("t2", json!([{ "t": "click", "selector": "#go", "role": "button", "name": "Sign in" }]));
        assert!(last["script"].as_str().unwrap().ends_with("return d.drain(true);"), "the last ask ends the recorder");
        let answer = out.borrow().clone().unwrap().unwrap();
        assert_eq!(answer["summary"], "1. fill textbox \"Password\" (#pw) with \"(hidden)\"\n2. click button \"Sign in\" (#go)\n3. go to https://a.com/home");
        assert!(!answer.to_string().contains("hunter2") && answer.get("endedBecause").is_none());
        assert!(handoff_banner().is_none());
    }

    #[test]
    fn cancel_on_a_demonstration_ends_the_recorder_and_tells_the_agent_nothing_was_shown() {
        record();
        person_at("https://mine.com/");
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
        let out = run_op(json!({ "op": "demonstrate", "message": "Show me", "caller": caller_for("ses-a", "A") }));
        demo_end(false);
        assert!(handoff_banner().is_none(), "Cancel takes the banner away at once");
        testing::fire_timers();
        testing::settle();
        let last = answer_last("t2", json!([{ "t": "click", "selector": "#go", "role": "button", "name": "Go" }]));
        assert!(last["script"].as_str().unwrap().ends_with("return d.drain(true);"), "the recorder stops");
        let said = out.borrow().clone().unwrap().unwrap_err();
        assert!(said.contains("Cancel") && !said.contains("#go"), "{said}");
        // The next demonstration may start.
        assert!(agent(|agent| agent.demo.is_none()));
    }

    #[test]
    fn a_handoff_banner_names_the_agent_waiting_and_done_ends_it() {
        record();
        person_at("https://mine.com/");
        navigate_as("ses-a", "Fix login", "https://a.com/", false).unwrap();
        let out = run_op(json!({ "op": "handoff", "message": "Sign in, then press Done.", "caller": caller_for("ses-a", "Fix login") }));
        let banner = wings_plugin::ui::tree_json(handoff_banner().unwrap()).to_string();
        for words in ["Your turn", "Fix login is waiting", "Sign in, then press Done.", "Done"] {
            assert!(banner.contains(words), "{words}: {banner}");
        }
        done();
        testing::settle();
        assert!(out.borrow().clone().unwrap().is_ok() && handoff_banner().is_none());
    }

    #[test]
    fn a_demonstration_ends_itself_when_the_time_is_out() {
        record();
        person_at("https://mine.com/");
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
        let out = run_op(json!({ "op": "demonstrate", "message": "Show me", "timeout_ms": 5000, "caller": caller_for("ses-a", "A") }));
        testing::set_now(host::now() + 6000.0);
        testing::fire_timers();
        testing::settle();
        answer_last("t2", json!([]));
        assert_eq!(out.borrow().clone().unwrap().unwrap()["endedBecause"], "the time was out");
        assert!(handoff_banner().is_none());
    }

    #[test]
    fn webmcp_asks_the_isolated_world_first_and_the_pages_own_world_when_it_finds_nothing() {
        record();
        person_at("https://mine.com/");
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
        let a = caller_for("ses-a", "A");
        let out = run_op(json!({ "op": "webmcp", "action": "list", "caller": a }));
        let first = answer_last("t2", json!({ "available": false, "tools": [] }));
        assert!(first.get("world").is_none() && first["script"].as_str().unwrap().contains(r#""action":"list""#));
        let second = answer_last("t2", json!({ "available": true, "tools": [{ "name": "addTodo", "frame": "https://a.com/" }] }));
        assert_eq!(second["world"], "page");
        assert_eq!(out.borrow().clone().unwrap().unwrap()["tools"][0]["name"], "addTodo");
        // A tool found in the first world is not asked for again.
        let out = run_op(json!({ "op": "webmcp", "action": "call", "name": "addTodo", "input": { "text": "x" }, "timeout": 2000, "caller": a }));
        let sent = answer_last("t2", json!({ "found": true, "result": "ok" }));
        assert!(sent.get("world").is_none() && sent["script"].as_str().unwrap().contains(r#""timeout":2000"#));
        assert_eq!(out.borrow().clone().unwrap().unwrap()["result"], "ok");
        // No such tool in either world says so.
        let out = run_op(json!({ "op": "webmcp", "action": "call", "name": "nope", "caller": a }));
        answer_last("t2", json!({ "found": false }));
        answer_last("t2", json!({ "found": false }));
        assert!(out.borrow().clone().unwrap().unwrap_err().contains("No WebMCP tool named nope"));
    }

    /// An agent hears its own group's downloads and the window its page didn't open, never the person's downloads, and only
    /// the origin of one from a site signed in with imported cookies.
    #[test]
    fn an_agent_hears_its_own_downloads_and_the_window_its_page_could_not_open() {
        record();
        person_at("https://mine.com/");
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
        let download = |id: u64, url: &str| wings_plugin::ui::WebDownload { id, url: url.into(), name: format!("f{id}.pdf"), path: format!("/Users/me/Downloads/f{id}.pdf"), state: "done".into(), received: 5, total: Some(5), error: None };
        with(|page| {
            page.downloads.heard("t1", None, false, None, download(1, "https://mine.com/private.pdf"));
            page.downloads.heard("t2", Some("ses-a"), false, None, download(2, "https://a.com/report.pdf?token=1"));
        });
        let heard = run_op(json!({ "op": "downloads", "caller": caller_for("ses-a", "A") })).borrow().clone().unwrap().unwrap();
        assert_eq!(heard, json!([{ "name": "f2.pdf", "path": "/Users/me/Downloads/f2.pdf", "state": "done", "received": 5, "total": 5, "error": null, "url": "https://a.com/report.pdf?token=1", "tab": "t2" }]));
        with(|page| page.tabs.get_mut("t2").unwrap().state.imported = true);
        let heard = run_op(json!({ "op": "downloads", "caller": caller_for("ses-a", "A") })).borrow().clone().unwrap().unwrap();
        assert_eq!(heard[0]["url"], "https://a.com", "only the origin on a site signed in with imported cookies");
        // Begun on such a site, it stays that way once its tab is gone.
        with(|page| page.downloads.heard("t9", Some("ses-a"), true, None, download(3, "https://b.com/secret.pdf?token=2")));
        let heard = run_op(json!({ "op": "downloads", "caller": caller_for("ses-a", "A") })).borrow().clone().unwrap().unwrap();
        assert_eq!(heard[0]["url"], "https://b.com");
        with(|page| page.tabs.get_mut("t2").unwrap().blocked = Some("https://ads.example/x?y".into()));
        let status = run_op(json!({ "op": "status", "caller": caller_for("ses-a", "A") })).borrow().clone().unwrap().unwrap();
        assert_eq!(status["blockedPopup"], "https://ads.example");
    }

    #[test]
    fn an_op_routed_to_a_tab_counts_as_using_it() {
        record();
        person_at("https://mine.com/");
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
        testing::set_now(host::now() + 5000.0);
        run_op(json!({ "op": "snapshot", "caller": caller_for("ses-a", "A") }));
        assert_eq!(with(|page| page.tabs.get("t2").unwrap().used), Some(host::now()));
    }

    /// The last command sent to `tab`, answered with the error `why`.
    fn fail_last(tab: &str, why: &str) -> Value {
        let command = with(|page| page.tabs.get(tab).unwrap().commands.last().cloned()).unwrap();
        result(&json!({ "token": command["token"], "error": why }));
        testing::settle();
        command
    }

    fn last_command(tab: &str) -> Value {
        with(|page| page.tabs.get(tab).unwrap().commands.last().cloned()).unwrap()
    }

    fn kinds_of(command: &Value) -> Vec<String> {
        command["events"].as_array().unwrap().iter().map(|event| event["type"].as_str().unwrap_or("text").to_owned()).collect()
    }

    /// The moment an op looks at what it did passes.
    fn moment() {
        testing::fire_timers();
        testing::settle();
    }

    /// On a Chromium page a click is the helper finding the element, then real mouse events at its centre, and the answer is
    /// the helper's own words; the helper's synthetic click isn't sent.
    #[test]
    fn a_click_finds_the_element_then_sends_real_mouse_events_at_its_centre() {
        record();
        person_at("https://mine.com/");
        let out = run_op(json!({ "op": "click", "ref": "e1" }));
        assert!(last_command("t1")["script"].as_str().unwrap().ends_with("return w.locate(\"e1\");"));
        answer_last("t1", json!({ "x": 120.5, "y": 44.0, "plain": true, "drag": false }));
        let sent = last_command("t1");
        assert_eq!(sent["action"], "input");
        assert_eq!(kinds_of(&sent), ["mouseMoved", "mousePressed", "mouseReleased"]);
        assert_eq!((sent["events"][1]["x"].clone(), sent["events"][1]["y"].clone(), sent["events"][1]["clickCount"].clone()), (json!(120.5), json!(44.0), json!(1)));
        answer_last("t1", json!({ "events": 3 }));
        moment();
        assert_eq!(out.borrow().clone(), Some(Ok(json!("Clicked e1"))));
        let out = run_op(json!({ "op": "hover", "ref": "e1" }));
        answer_last("t1", json!({ "x": 1.0, "y": 2.0, "plain": true }));
        assert_eq!(kinds_of(&last_command("t1")), ["mouseMoved"]);
        answer_last("t1", json!({ "events": 1 }));
        assert_eq!(out.borrow().clone(), Some(Ok(json!("Hovered e1"))));
    }

    /// A click on a disabled or covered button said "Clicked", and the cover got the click.
    #[test]
    fn a_click_waits_for_what_is_in_the_way_then_says_so_and_clicks_nothing() {
        record();
        person_at("https://mine.com/");
        let out = run_op(json!({ "op": "click", "ref": "e1" }));
        answer_last("t1", json!({ "x": 1.0, "y": 2.0, "plain": true, "why": "is covered by [e8] div \"Veil\"" }));
        assert!(out.borrow().is_none(), "it gets a moment to come free");
        moment();
        answer_last("t1", json!({ "x": 1.0, "y": 2.0, "plain": true }));
        assert_eq!(last_command("t1")["action"], "input", "free now");
        answer_last("t1", json!({ "events": 3 }));
        moment();
        assert_eq!(out.borrow().clone(), Some(Ok(json!("Clicked e1"))));
        let out = run_op(json!({ "op": "click", "ref": "e1" }));
        testing::set_now(host::now() + FREE_MS);
        answer_last("t1", json!({ "x": 1.0, "y": 2.0, "plain": true, "why": "is disabled" }));
        assert!(out.borrow().clone().unwrap().unwrap_err().starts_with("e1 is disabled, so it was left alone"));
        assert!(last_command("t1")["action"] != "input");
        // Forced, it is clicked; but never through another site's frame.
        run_op(json!({ "op": "click", "ref": "e1", "force": true }));
        answer_last("t1", json!({ "x": 1.0, "y": 2.0, "plain": true, "why": "is disabled" }));
        assert_eq!(last_command("t1")["action"], "input");
        let out = run_op(json!({ "op": "click", "ref": "e1", "force": true }));
        answer_last("t1", json!({ "x": 1.0, "y": 2.0, "plain": true, "frame": true, "why": "is covered by [e9] iframe" }));
        assert!(out.borrow().clone().unwrap().unwrap_err().contains("another site"));
    }

    /// A click that opened a confirm waited until the person answered it, and every look at the page hung.
    #[test]
    fn a_click_that_opens_a_dialog_says_so_and_the_page_is_asked_nothing_else_until_it_is_answered() {
        record();
        person_at("https://mine.com/");
        let out = run_op(json!({ "op": "click", "ref": "e1" }));
        answer_last("t1", json!({ "x": 1.0, "y": 2.0, "plain": true }));
        with(|page| page.tabs.get_mut("t1").unwrap().state.dialog = Some(json!({ "kind": "confirm", "message": "Delete it?" })));
        changed();
        testing::settle();
        let said = out.borrow().clone().unwrap().unwrap();
        assert!(said.as_str().unwrap().starts_with("Done, and the page shows a dialog, confirm: \"Delete it?\". Answer it with browser__dialog"), "{said}");
        let before = last_command("t1");
        let out = run_op(json!({ "op": "snapshot" }));
        assert!(out.borrow().clone().unwrap().unwrap_err().contains("browser__dialog"));
        assert_eq!(last_command("t1"), before, "the page wasn't asked");
        // The answer's own wait isn't ended by the dialog it answers.
        let out = run_op(json!({ "op": "dialog", "accept": true }));
        changed();
        testing::settle();
        assert!(out.borrow().is_none());
        answer_last("t1", Value::Null);
        assert_eq!(out.borrow().clone(), Some(Ok(Value::Null)));
        // On a site the person keeps agents out of, its words stay theirs.
        with(|page| page.tabs.get_mut("t1").unwrap().state.imported = true);
        assert!(!dialog_words("t1").unwrap().contains("Delete"));
        assert_eq!(tab_status("t1")["dialog"], Value::Null);
    }

    /// A click that opened a tab or went to another page said only "Clicked".
    #[test]
    fn a_click_says_which_tab_it_opened_and_where_it_went() {
        record();
        person_at("https://mine.com/");
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
        with(|page| page.tabs.get_mut("t2").unwrap().state.url = "https://a.com/".into());
        let click = || run_op(json!({ "op": "click", "ref": "e1", "caller": caller_for("ses-a", "A") }));
        let out = click();
        answer_last("t2", json!({ "x": 1.0, "y": 2.0, "plain": true }));
        answer_last("t2", json!({ "events": 3 }));
        with(|page| page.tabs.get_mut("t2").unwrap().state.url = "https://a.com/next".into());
        moment();
        assert_eq!(out.borrow().clone(), Some(Ok(json!("Clicked e1. The page went to https://a.com/next"))));
        let out = click();
        answer_last("t2", json!({ "x": 1.0, "y": 2.0, "plain": true }));
        answer_last("t2", json!({ "events": 3 }));
        let new = with(|page| page.tabs.open(Some(("ses-a", "A")), Some("https://b.com/")));
        moment();
        let said = out.borrow().clone().unwrap().unwrap();
        assert!(said.as_str().unwrap().starts_with(&format!("Clicked e1. It opened tab {new} (")), "{said}");
    }

    #[test]
    fn a_double_click_a_point_and_a_right_click_are_sent_as_such() {
        record();
        person_at("https://mine.com/");
        run_op(json!({ "op": "click", "ref": "e1", "count": 2, "modifiers": ["Shift"] }));
        answer_last("t1", json!({ "x": 1.0, "y": 2.0, "plain": true }));
        let sent = last_command("t1");
        assert_eq!(kinds_of(&sent), ["mouseMoved", "mousePressed", "mouseReleased", "mousePressed", "mouseReleased"]);
        assert_eq!((sent["events"][4]["clickCount"].clone(), sent["events"][4]["modifiers"].clone()), (json!(2), json!(8)));
        let out = run_op(json!({ "op": "click", "x": 30.0, "y": 40.0 }));
        assert!(last_command("t1")["script"].as_str().unwrap().ends_with("return w.point(30.0, 40.0);"));
        answer_last("t1", json!("[e4] canvas"));
        answer_last("t1", json!({ "events": 3 }));
        moment();
        assert_eq!(out.borrow().clone(), Some(Ok(json!("Clicked [e4] canvas at 30, 40"))));
        let out = run_op(json!({ "op": "click", "x": 30.0, "y": 40.0 }));
        fail_last("t1", "A frame of another site is at that point, which no tool acts in.");
        assert!(out.borrow().clone().unwrap().is_err(), "no real click is sent there");
        run_op(json!({ "op": "click", "ref": "e1", "button": "right" }));
        answer_last("t1", json!({ "x": 1.0, "y": 2.0, "plain": true }));
        assert!(last_command("t1")["script"].as_str().unwrap().ends_with("return w.context(\"e1\");"), "the browser's own menu never opens");
    }

    #[test]
    fn fill_takes_several_fields_ticks_a_checkbox_only_when_it_isnt_as_wanted_and_says_what_it_filled_before_one_that_failed() {
        record();
        person_at("https://mine.com/");
        let out = run_op(json!({ "op": "fill", "fields": [{ "ref": "e1", "checked": true }, { "ref": "e2", "checked": true }, { "ref": "e3", "value": "x" }] }));
        answer_last("t1", json!(true));
        answer_last("t1", json!(false));
        answer_last("t1", json!({ "x": 1.0, "y": 2.0, "plain": true }));
        answer_last("t1", json!({ "events": 3 }));
        answer_last("t1", json!(true));
        fail_last("t1", "e3 is read-only.");
        assert_eq!(out.borrow().clone(), Some(Err("e1 was checked already. e2 is checked now. Then: e3 is read-only.".into())));
    }

    /// Refs began at e1 again in each page, so a ref of the page before was another element of the next.
    #[test]
    fn a_tabs_next_page_goes_on_from_the_refs_of_the_one_before() {
        record();
        person_at("https://mine.com/");
        agent(|agent| agent.refs.clear());
        run_op(json!({ "op": "snapshot" }));
        assert!(last_command("t1")["script"].as_str().unwrap().contains(" N = 0;"));
        answer_last("t1", json!("- button [e7] \"Save\"\n- combobox [e41] \"Kind\" options: [e42] \"A\""));
        run_op(json!({ "op": "snapshot" }));
        assert!(last_command("t1")["script"].as_str().unwrap().contains(" N = 42;"));
        // A smaller one named later, and another tab's, leave it.
        fail_last("t1", "e3 is covered by [e8] div");
        run_op(json!({ "op": "snapshot" }));
        assert!(last_command("t1")["script"].as_str().unwrap().contains(" N = 42;"));
    }

    #[test]
    fn an_op_on_a_tab_that_is_loading_waits_for_it() {
        record();
        person_at("https://mine.com/");
        with(|page| page.tabs.get_mut("t1").unwrap().state.loading = true);
        let sent = || with(|page| page.tabs.get("t1").unwrap().commands.len());
        let before = sent();
        run_op(json!({ "op": "snapshot" }));
        assert_eq!(sent(), before, "not asked in the middle of it");
        with(|page| page.tabs.get_mut("t1").unwrap().state.loading = false);
        moment();
        assert!(last_command("t1")["script"].as_str().unwrap().contains("return w.snapshot(12000, "));
    }

    #[test]
    fn a_picture_of_an_element_is_of_its_place_and_emulation_is_for_an_agents_own_tab() {
        record();
        person_at("https://mine.com/");
        run_op(json!({ "op": "screenshot", "ref": "e1", "path": "/tmp/x/a.png" }));
        answer_last("t1", json!([10.0, 900.0, 80.0, 20.0]));
        let sent = last_command("t1");
        assert_eq!((sent["action"].clone(), sent["clip"].clone(), sent["path"].clone(), sent.get("fullPage")), (json!("snapshot"), json!([10.0, 900.0, 80.0, 20.0]), json!("/tmp/x/a.png"), None));
        run_op(json!({ "op": "screenshot", "full_page": true }));
        assert_eq!(last_command("t1")["fullPage"], true);
        let out = run_op(json!({ "op": "emulate", "set": { "colorScheme": "dark" } }));
        assert!(out.borrow().clone().unwrap().unwrap_err().contains("agent's own tab"));
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
        run_op(json!({ "op": "emulate", "set": { "colorScheme": "dark" }, "caller": caller_for("ses-a", "A") }));
        assert_eq!((last_command("t2")["action"].clone(), last_command("t2")["set"].clone()), (json!("emulate"), json!({ "colorScheme": "dark" })));
        // The tab says so to the person, until nothing is emulated.
        let emulated = || with(|page| page.tabs.get("t2").unwrap().emulated.clone());
        answer_last("t2", json!({ "colorScheme": "dark" }));
        assert_eq!(emulated(), Some(json!({ "colorScheme": "dark" })));
        run_op(json!({ "op": "emulate", "set": { "reset": true }, "caller": caller_for("ses-a", "A") }));
        answer_last("t2", json!({}));
        assert_eq!(emulated(), None);
    }

    /// A faked script on a page the person signs in to could read what they type: an agent's fake responses come off its
    /// tab before the person is asked for a step there, and nothing is asked when they don't.
    #[test]
    fn fake_responses_come_off_before_the_person_works_in_the_tab() {
        record();
        navigate_as("ses-a", "A", "https://a.com/", false).unwrap();
        let caller = caller_for("ses-a", "A");
        let out = run_op(json!({ "op": "mock_network", "mocks": [{ "url": "*/items*", "status": 200, "body": "[]" }], "caller": caller.clone() }));
        answer_last("t2", json!([{ "url": "*/items*", "status": 200, "hits": 0 }]));
        assert!(out.borrow().clone().unwrap().is_ok() && with(|page| page.tabs.get("t2").unwrap().mocked) == 1);
        let asked = run_op(json!({ "op": "handoff", "message": "Sign in", "timeout_ms": 5000, "caller": caller.clone() }));
        assert_eq!((last_command("t2")["action"].clone(), last_command("t2")["mocks"].clone()), (json!("mock"), json!([])));
        assert!(handoff_banner().is_none(), "not before they are off");
        answer_last("t2", json!([]));
        assert!(handoff_banner().is_some() && with(|page| page.tabs.get("t2").unwrap().mocked) == 0);
        done();
        testing::settle();
        assert!(asked.borrow().clone().unwrap().is_ok());
        // So do its logpoints, which run the agent's code in the page.
        run_op(json!({ "op": "logpoints", "points": [{ "url": "app.js", "line": 3, "expression": "x" }], "caller": caller.clone() }));
        answer_last("t2", json!([{ "url": "app.js", "line": 3, "expression": "x", "bound": 1 }]));
        assert_eq!(with(|page| page.tabs.get("t2").unwrap().logged), 1);
        let asked = run_op(json!({ "op": "handoff", "message": "Sign in", "timeout_ms": 5000, "caller": caller.clone() }));
        assert_eq!((last_command("t2")["action"].clone(), last_command("t2")["points"].clone(), handoff_banner().is_none()), (json!("logpoints"), json!([]), true));
        answer_last("t2", json!([]));
        assert!(handoff_banner().is_some() && with(|page| page.tabs.get("t2").unwrap().logged) == 0);
        done();
        testing::settle();
        assert!(asked.borrow().clone().unwrap().is_ok());
        // A page kept busy past the wait may put them on later: they come off all the same.
        let late = run_op(json!({ "op": "logpoints", "points": [{ "url": "app.js", "line": 3, "expression": "x" }], "caller": caller.clone() }));
        testing::fire_timers();
        testing::settle();
        assert_eq!(late.borrow().clone(), Some(Err(SLOW.into())));
        let asked = run_op(json!({ "op": "handoff", "message": "Sign in", "timeout_ms": 5000, "caller": caller.clone() }));
        assert_eq!((last_command("t2")["points"].clone(), handoff_banner().is_none()), (json!([]), true));
        answer_last("t2", json!([]));
        done();
        testing::settle();
        assert!(asked.borrow().clone().unwrap().is_ok());
        // When they can't be taken off, the person isn't asked.
        run_op(json!({ "op": "mock_network", "mocks": [{ "url": "*/items*", "status": 200, "body": "[]" }], "caller": caller.clone() }));
        answer_last("t2", json!([{ "url": "*/items*", "status": 200, "hits": 0 }]));
        let asked = run_op(json!({ "op": "handoff", "message": "Sign in", "timeout_ms": 5000, "caller": caller }));
        let token = last_command("t2")["token"].clone();
        result(&json!({ "token": token, "error": "The page closed" }));
        testing::settle();
        assert!(asked.borrow().clone().unwrap().unwrap_err().contains("couldn't be taken off") && handoff_banner().is_none());
    }

    #[test]
    fn wait_for_holds_out_for_all_it_was_given_and_says_what_it_waited_for() {
        record();
        person_at("https://mine.com/");
        let out = run_op(json!({ "op": "wait_for", "gone": "Loading", "url": "mine", "timeout_ms": 500 }));
        assert!(last_command("t1")["script"].as_str().unwrap().contains("\"gone\":\"Loading\""));
        testing::set_now(host::now() + 500.0);
        answer_last("t1", json!(false));
        assert_eq!(out.borrow().clone(), Some(Err("Timed out after 0.5 s waiting for text gone \"Loading\" and an address with \"mine\".".into())));
    }

    /// WebKit says it needs Chromium, and a page with a password field refuses real input: the helper clicks, as before.
    /// An element a real click would open a picker on, or that shows nowhere, goes to the helper without asking.
    #[test]
    fn a_click_the_page_cant_take_as_real_input_is_the_helpers_as_before() {
        for why in ["This needs the Chromium engine: turn it on in Browser settings.", "This page has a password or card field, so scripts can't run on it. Use handoff for sign-ins."] {
            record();
            person_at("https://mine.com/");
            let out = run_op(json!({ "op": "click", "ref": "e1" }));
            answer_last("t1", json!({ "x": 5.0, "y": 5.0, "plain": true }));
            fail_last("t1", why);
            assert!(last_command("t1")["script"].as_str().unwrap().ends_with("return w.click(\"e1\");"), "{why}");
            answer_last("t1", json!("Clicked e1"));
            moment();
            assert_eq!(out.borrow().clone(), Some(Ok(json!("Clicked e1"))));
        }
        record();
        person_at("https://mine.com/");
        let out = run_op(json!({ "op": "click", "ref": "e3" }));
        answer_last("t1", json!({ "x": 5.0, "y": 5.0, "plain": false }));
        assert!(last_command("t1")["script"].as_str().unwrap().ends_with("return w.click(\"e3\");"), "a select or a file input: no real click");
        answer_last("t1", json!("Clicked e3"));
        moment();
        assert!(out.borrow().clone().unwrap().is_ok());
        // An error that isn't one of those two is the answer.
        let out = run_op(json!({ "op": "click", "ref": "e1" }));
        answer_last("t1", json!({ "x": 5.0, "y": 5.0, "plain": true }));
        fail_last("t1", "Wings couldn't check this page for password and card fields, so nothing ran: try again");
        assert!(out.borrow().clone().unwrap().unwrap_err().contains("try again"));
    }

    #[test]
    fn fill_selects_the_field_then_types_over_it_and_type_and_press_send_text_and_keys() {
        record();
        person_at("https://mine.com/");
        let out = run_op(json!({ "op": "fill", "ref": "e2", "value": "ana@example.com" }));
        assert!(last_command("t1")["script"].as_str().unwrap().ends_with("return w.focus_all(\"e2\");"));
        answer_last("t1", json!({ "plain": true }));
        assert_eq!(last_command("t1")["events"], json!([{ "t": "text", "text": "ana@example.com" }]));
        answer_last("t1", json!({ "events": 1 }));
        assert!(last_command("t1")["script"].as_str().unwrap().ends_with("return w.now(\"e2\");"));
        answer_last("t1", json!("ana@example.com"));
        moment();
        assert_eq!(out.borrow().clone(), Some(Ok(json!("Filled e2"))));
        // A field that holds something else after the typing says what.
        let out = run_op(json!({ "op": "fill", "ref": "e2", "value": "12345678" }));
        answer_last("t1", json!({ "plain": true }));
        answer_last("t1", json!({ "events": 1 }));
        answer_last("t1", json!("1234-5678"));
        moment();
        assert_eq!(out.borrow().clone(), Some(Ok(json!("Filled e2, which now holds \"1234-5678\""))));
        // A field real typing can't fill (a date) is filled by the helper.
        let out = run_op(json!({ "op": "fill", "ref": "e4", "value": "2026-01-02" }));
        answer_last("t1", json!({ "plain": false }));
        assert!(last_command("t1")["script"].as_str().unwrap().ends_with("return w.fill(\"e4\", \"2026-01-02\");"));
        answer_last("t1", json!("Filled e4"));
        moment();
        assert!(out.borrow().clone().unwrap().is_ok());
        // Typing needs a focused element first, then inserts the text.
        let out = run_op(json!({ "op": "type", "text": "héllo" }));
        assert!(last_command("t1")["script"].as_str().unwrap().ends_with("return w.focused();"));
        answer_last("t1", json!(true));
        assert_eq!(last_command("t1")["events"], json!([{ "t": "text", "text": "héllo" }]));
        answer_last("t1", json!({ "events": 1 }));
        moment();
        assert_eq!(out.borrow().clone(), Some(Ok(json!("Typed 5 characters"))));
        let out = run_op(json!({ "op": "type", "text": "x" }));
        fail_last("t1", "Nothing has focus: click or fill a field first");
        assert!(out.borrow().clone().unwrap().unwrap_err().contains("Nothing has focus"));
        // A key goes down and up; a combo with a modifier holds it between; one the table doesn't know is the helper's.
        let out = run_op(json!({ "op": "press", "key": "Control+a" }));
        assert_eq!(kinds_of(&last_command("t1")), ["rawKeyDown", "rawKeyDown", "keyUp", "keyUp"]);
        answer_last("t1", json!({ "events": 4 }));
        moment();
        assert_eq!(out.borrow().clone(), Some(Ok(json!("Pressed Control+a"))));
        run_op(json!({ "op": "press", "key": "Control+Enterr" }));
        assert!(last_command("t1")["script"].as_str().unwrap().ends_with("return w.press(\"Control+Enterr\");"));
    }

    /// A drag between two plain elements is the pointer's; one from a link, an image or a draggable would start the system's
    /// own drag, so it is the helper's.
    #[test]
    fn a_drag_is_the_pointers_unless_the_source_would_start_the_systems_own_drag() {
        record();
        person_at("https://mine.com/");
        let out = run_op(json!({ "op": "drag", "from": "e1", "to": "e2" }));
        answer_last("t1", json!({ "x": 10.0, "y": 10.0, "plain": true, "drag": false }));
        answer_last("t1", json!({ "x": 90.0, "y": 50.0, "plain": true, "drag": false }));
        let kinds = kinds_of(&last_command("t1"));
        assert_eq!((kinds.first().map(String::as_str), kinds.get(1).map(String::as_str), kinds.last().map(String::as_str)), (Some("mouseMoved"), Some("mousePressed"), Some("mouseReleased")));
        answer_last("t1", json!({ "events": kinds.len() }));
        moment();
        assert_eq!(out.borrow().clone(), Some(Ok(json!("Dragged e1 to e2"))));
        run_op(json!({ "op": "drag", "from": "e1", "to": "e2" }));
        answer_last("t1", json!({ "x": 10.0, "y": 10.0, "plain": true, "drag": true }));
        answer_last("t1", json!({ "x": 90.0, "y": 50.0, "plain": true, "drag": false }));
        assert!(last_command("t1")["script"].as_str().unwrap().ends_with("return w.drag(\"e1\", \"e2\");"));
    }

    /// The network tool asks the app with its filters, and WebKit's answer that it needs Chromium is the tool's.
    #[test]
    fn network_asks_the_app_with_its_filters_and_passes_its_answer_on() {
        record();
        person_at("https://mine.com/");
        let out = run_op(json!({ "op": "network", "url": "/api", "status": "4xx", "type": "XHR", "since": 5.0, "limit": 20, "detail": null, "body": false }));
        let sent = last_command("t1");
        assert_eq!((sent["action"].clone(), sent["url"].clone(), sent["status"].clone(), sent["type"].clone(), sent["since"].clone(), sent["limit"].clone()), (json!("network"), json!("/api"), json!("4xx"), json!("XHR"), json!(5.0), json!(20)));
        answer_last("t1", json!({ "requests": [], "matching": 0, "kept": 0, "now": 1.0 }));
        assert_eq!(out.borrow().clone().unwrap().unwrap()["matching"], 0);
        let out = run_op(json!({ "op": "network", "detail": "1.1", "body": true }));
        assert_eq!(last_command("t1")["detail"], "1.1");
        fail_last("t1", "This needs the Chromium engine: turn it on in Browser settings.");
        assert!(out.borrow().clone().unwrap().unwrap_err().contains("needs the Chromium engine"));
    }

    /// While the person drives a tab, what its agent asks of it is refused and does nothing; their other tabs and the agent's
    /// reading of where things stand go on; giving it back lets the agent in again.
    #[test]
    fn take_over_pauses_agent_ops() {
        let calls = record();
        with(|page| {
            page.tabs = crate::tabs::Tabs::new(Some("https://mine.com/"), None);
            let tab = page.tabs.open(Some(("a", "Agent")), Some("https://a.com/"));
            page.tabs.get_mut(&tab).unwrap().state.url = "https://a.com/".into();
        });
        let caller = json!({ "key": "a", "name": "Agent" });
        let op = |op: Value| {
            let mut op = op;
            op["caller"] = caller.clone();
            run_op(op).borrow().clone()
        };
        with(|page| page.tabs.activate("t2"));
        take_over(true);
        for asked in [json!({ "op": "navigate", "url": "https://b.com/" }), json!({ "op": "click", "ref": "e1" }), json!({ "op": "eval", "script": "1" }), json!({ "op": "scroll", "y": 10 })] {
            assert_eq!(op(asked.clone()), Some(Err(TAKEN_OVER.to_owned())), "{asked}");
        }
        assert_eq!(with(|page| page.tabs.get("t2").unwrap().commands.len()), 0, "nothing was sent to the view");
        assert_eq!(with(|page| page.tabs.get("t2").unwrap().start.clone()), "https://a.com/");
        assert!(calls.borrow().is_empty());
        assert!(op(json!({ "op": "status" })).is_some_and(|status| status.is_ok()), "where things stand is still answered");
        // The person's own tabs aren't the agent's: a call with no group works as ever.
        assert_ne!(run_op(json!({ "op": "tabs", "action": "list" })).borrow().clone(), Some(Err(TAKEN_OVER.to_owned())));
        take_over(false);
        assert_ne!(op(json!({ "op": "navigate", "url": "https://b.com/" })), Some(Err(TAKEN_OVER.to_owned())));
        assert!(with(|page| page.tabs.get("t2").unwrap().commands.len() > 0), "it reached the view again");
    }
}
