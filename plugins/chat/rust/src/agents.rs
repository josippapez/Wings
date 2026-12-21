//! The agent a chat runs: which ones a new chat can start with, the one it starts with, and the picker that changes it until
//! the first message. The message box's picker and the empty screen's choice are the same choice (`pick`), and the header's
//! +, the menus and the shortcut start a chat with `chat::new_chat`.
//!
//! The agents are the ones Wings ships a plugin for (`KNOWN`). One whose plugin runs is listed by Wings (`link::installed`);
//! one that doesn't, because it isn't installed or is off, shows as "Add <agent> plugin", which opens Settings, Plugins at it.
//! Claude Code's sign-in is read from its account (`Chat::accounts`) and the others' can't be: a provider has no status call yet,
//! so they count as signed in until a session of one fails for want of it (`note_failed`). Their sign-in is the provider's own
//! `sign_in` call.

use std::cell::RefCell;

use serde_json::{Value, json};
use wings_plugin::{
    host,
    ui::{Node, icon, icon_named, icons, menu, muted, row, stack, text},
};

use crate::{
    chat::{self, Chat, State},
    link,
    session::Model,
    signin,
};

pub use crate::agent_list::{KNOWN, Known};

/// What a session of an agent says when nobody is signed in to it (`packages/acp`'s `said`).
const NOT_SIGNED_IN: &str = "isn't signed in";

thread_local! {
    /// The providers a session failed to start for want of a sign-in, until a sign-in works.
    static SIGNED_OUT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// A sign-in that runs.
    static SIGNING_IN: RefCell<bool> = const { RefCell::new(false) };
    /// Why the last pick couldn't go on, said under the empty screen's choice until the next pick. A line of the conversation
    /// would end the choice, as the agent is fixed once there is one.
    static NOTE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Where an agent stands in the picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Its plugin runs and nothing says it isn't signed in.
    Ready,
    /// Its plugin runs, and nobody is signed in to it: picking it signs in and doesn't switch.
    SignedOut,
    /// Its plugin isn't installed or isn't on: picking it opens Settings, Plugins at it.
    Missing,
}

/// The provider the chat runs, Claude Code's when it names none.
pub fn current(c: &Chat) -> &str {
    c.provider.as_deref().unwrap_or(link::PROVIDER)
}

fn known(provider: &str) -> Option<&'static Known> {
    KNOWN.iter().find(|known| known.provider == provider)
}

/// What the picker calls the agent: its manifest's name, else ours.
fn name_of(provider: &str) -> String {
    match provider {
        link::PROVIDER => "Claude Code".to_owned(),
        _ => known(provider).map_or_else(|| link::agent_name(Some(provider)), |known| known.name.to_owned()),
    }
}

/// Whether nobody is signed in to the agent `provider`, as far as the chat can tell.
fn signed_out(c: &Chat, provider: &str) -> bool {
    if provider == link::PROVIDER {
        let account = c.accounts.iter().find(|account| account.current);
        return account.is_some_and(|account| !account.signed_in) || (current(c) == provider && matches!(&c.state, State::Failed(why) if signin::needed(why)));
    }
    SIGNED_OUT.with(|out| out.borrow().iter().any(|signed_out| signed_out == provider))
}

pub fn standing(c: &Chat, provider: &str) -> Standing {
    match (link::installed(provider), signed_out(c, provider)) {
        (false, _) => Standing::Missing,
        (true, true) => Standing::SignedOut,
        (true, false) => Standing::Ready,
    }
}

/// Whether the chat has no message yet, so its agent can still change: nothing said, nothing working. The same moment the
/// agent type menu has (`view::pickers`).
pub fn fresh(c: &Chat) -> bool {
    c.session.walk().end == 0 && c.session.live.is_empty() && !c.session.working
}

/// The agent the last chat sent its first message to. Outside Wings nothing is kept in storage, so tests keep it here.
fn last() -> String {
    #[cfg(test)]
    return LAST.with(|last| last.borrow().clone());
    #[cfg(not(test))]
    crate::prefs::last_agent().get()
}

fn keep_last(provider: String) {
    #[cfg(test)]
    LAST.with(|last| *last.borrow_mut() = provider);
    #[cfg(not(test))]
    drop(crate::prefs::last_agent().set(provider));
}

#[cfg(test)]
thread_local! {
    static LAST: RefCell<String> = const { RefCell::new(String::new()) };
}

/// The provider a new chat starts with, `None` for Claude Code: the one your last chat sent a message to, while it is installed
/// and on (`installed` says so), else Claude Code.
pub fn choose(last: &str, installed: impl Fn(&str) -> bool) -> Option<String> {
    Some(last).filter(|last| *last != link::PROVIDER && known(last).is_some() && installed(last)).map(str::to_owned)
}

/// `choose` as the page knows the installed agents now.
pub fn default_provider() -> Option<String> {
    choose(&last(), link::installed)
}

/// `default_provider` as Wings lists the agents, for a chat that opens before the page has heard the list.
pub async fn default_provider_listed() -> Option<String> {
    let last = last();
    let listed = host::providers().await.unwrap_or_default();
    choose(&last, |provider| listed.as_array().into_iter().flatten().any(|listed| listed["provider"] == provider))
}

/// Keeps the agent of the chat as the one the next new chat starts with. Once a first message goes.
pub fn remember(c: &Chat) {
    let provider = current(c).to_owned();
    if last() != provider {
        keep_last(provider);
    }
}

/// A session of `provider` failed to start with `error`: when it says nobody is signed in, the picker offers Sign in.
pub fn note_failed(provider: &str, error: &str) {
    if error.contains(NOT_SIGNED_IN) {
        SIGNED_OUT.with(|out| {
            let mut out = out.borrow_mut();
            if !out.iter().any(|signed_out| signed_out == provider) {
                out.push(provider.to_owned());
            }
        });
    }
}

/// The picker's rows and the empty screen's chips: an agent's key in the picker is `agent:<provider>`.
const AGENT: &str = "agent";

/// A pick in the picker or the choice: `value` is `agent:<provider>`. An agent that runs switches the chat to it, until the
/// first message; one nobody is signed in to signs in first; one that isn't there opens Settings, Plugins at it.
pub fn pick(provider: &str) {
    let Some(known) = known(provider) else { return };
    NOTE.with(|note| note.borrow_mut().take());
    match chat::with(|c| (standing(c, provider), fresh(c) && current(c) != provider)) {
        (Standing::Missing, _) => {
            let opening = host::open_plugin(known.plugin);
            // A Wings before 0.2.204 doesn't know the call: say where to go instead.
            wings_plugin::task::spawn(async move {
                if opening.await.is_err() {
                    say(format!("{} isn't on. Install or turn it on in Settings, Plugins.", known.name));
                }
            });
        }
        (Standing::SignedOut, _) => sign_in(provider),
        (Standing::Ready, true) => switch(provider),
        (Standing::Ready, false) => {}
    }
}

/// Starts the chat again with `provider`, in its tab, with the draft you typed.
fn switch(provider: &str) {
    chat::with(|c| {
        c.provider = Some(provider.to_owned()).filter(|provider| provider != link::PROVIDER);
        c.agent_type = None;
    });
    chat::launch(None);
    // The sidebar's Agents wears the new agent's mark now, not once its first message goes.
    chat::report_agent();
}

/// Signs in to `provider`, then starts the chat again with it. Claude Code's goes through the chat's own sign-in, which opens
/// the browser; the others' is the provider's `sign_in` call, which answers `done` once the person is signed in (Antigravity's
/// `agy acp --login`, which ends when it has), or a notice that says where to finish it (a terminal the provider opened, or the
/// command to run), after which picking the agent again tries it.
pub fn sign_in(provider: &str) {
    if provider == link::PROVIDER {
        return signin::start();
    }
    if SIGNING_IN.with(|busy| busy.replace(true)) {
        return;
    }
    let provider = provider.to_owned();
    let folder = chat::with(|c| c.cwd.clone());
    wings_plugin::task::spawn(async move {
        let result = host::call_provider(&provider, "sign_in", &json!({ "folder": folder })).await;
        SIGNING_IN.with(|busy| busy.replace(false));
        match result {
            Ok(out) => {
                SIGNED_OUT.with(|out| out.borrow_mut().retain(|signed_out| *signed_out != provider));
                match (out["done"] == true, out["notice"].as_str()) {
                    (true, _) if chat::with(|c| fresh(c)) => switch(&provider),
                    (true, _) => {}
                    (false, notice) => say(notice.map_or_else(|| format!("Finish signing in to {}, then pick it again.", name_of(&provider)), str::to_owned)),
                }
            }
            Err(error) => say(error),
        }
    });
}

fn say(note: String) {
    NOTE.with(|said| *said.borrow_mut() = Some(note));
}

/// The models a provider's `models` call answers (`[{id, label, efforts[], default_effort?, default}]`) as the chat's model
/// menu has them, with the one it says is the default and its effort.
pub fn models_of(answer: &Value) -> (Vec<Model>, Option<(String, Option<String>)>) {
    let text = |value: &Value| value.as_str().map(str::to_owned);
    let listed: Vec<&Value> = answer.as_array().into_iter().flatten().collect();
    let models = listed
        .iter()
        .filter_map(|model| {
            let id = text(&model["id"])?;
            let efforts = model["efforts"].as_array().into_iter().flatten().filter_map(text).collect();
            Some(Model { name: text(&model["label"]).unwrap_or_else(|| id.clone()), resolved: id.clone(), value: id, efforts, fast: false, description: String::new(), overflow: false })
        })
        .collect();
    let default = listed.iter().find(|model| model["default"] == true).and_then(|model| Some((text(&model["id"])?, text(&model["default_effort"]))));
    (models, default)
}

/// Asks the provider of the chat's session for its models, which the model menu lists. Its session runs by now, which is
/// when an agent says what it offers.
pub fn load_models(run: u32, provider: String) {
    wings_plugin::task::spawn(async move {
        let Ok(answer) = host::call_provider(&provider, "models", &json!({})).await else { return };
        let (models, default) = models_of(&answer);
        chat::with(|c| {
            if c.run != run || models.is_empty() {
                return;
            }
            c.session.models = models;
            if let Some((model, effort)) = default {
                c.session.model.get_or_insert(model);
                if c.session.effort.is_none() {
                    c.session.effort = effort;
                }
            }
        });
    });
}

/// The name Wings draws the mark of the plugin that runs `provider` (`<plugin>/<id>`) by: the Claude spark, Antigravity's arch and the
/// others' marks, in their colours, from the app's one table of provider marks. None for an agent Wings ships no mark for.
pub fn icon_name(provider: &str) -> Option<&'static str> {
    match provider.split('/').next()? {
        "claude-code" => Some("claude"),
        "antigravity" => Some("antigravity"),
        "opencode" => Some("opencode"),
        "cursor" => Some("cursor"),
        "grok" => Some("grok"),
        _ => None,
    }
}

/// A mark in a square of `size` points: the agent's own, else a dot.
pub fn mark(provider: &str, size: u32) -> Node {
    match icon_name(provider) {
        Some(name) => icon_named(name, size as u8),
        None => Node::new("Svg").prop("viewBox", "0 0 24 24").prop("size", size).prop("fill", "currentColor").prop("shapes", vec![json!(["circle", { "cx": 12, "cy": 12, "r": 4.5 }])]),
    }
}

/// What an agent's row says under its name in the picker.
fn caption(standing: Standing, last: bool) -> &'static str {
    match (standing, last) {
        (Standing::Missing, _) => "Not installed. Opens Plugins",
        (Standing::SignedOut, _) => "Not signed in. Click to sign in",
        (Standing::Ready, true) => "Last used",
        (Standing::Ready, false) => "",
    }
}

/// The first button of the message box's bottom row, before the model: the agent the chat runs, with a menu of every agent
/// there is. Only until the first message, as the agent is fixed then: its mark, the tab's and the placeholder say which.
pub fn picker(c: &Chat) -> Option<Node> {
    if c.home.is_some() || !fresh(c) || !link::installed(current(c)) {
        return None;
    }
    let provider = current(c);
    let last = last();
    let trigger = Node::new("Button")
        .prop("variant", "ghost")
        .prop("size", "sm")
        .prop("label", "Agent")
        .prop("title", "Run this chat with another agent. Fixed once you send the first message")
        .child(mark(provider, 14))
        .child(text(name_of(provider)).prop("truncate", true))
        .child(icon(24, 2.0, &icons::CHEVRON_DOWN).prop("size", 12).prop("tone", "muted"));
    let items = KNOWN.iter().map(|known| {
        let standing = standing(c, known.provider);
        let picked = known.provider;
        let label = if standing == Standing::Missing { format!("Add {} plugin", known.name) } else { known.name.to_owned() };
        let item = Node::new("Button")
            .key(format!("{AGENT}:{}", known.provider))
            .prop("pressed", known.provider == provider)
            .on("onClick", move |_| pick(picked))
            .child(mark(known.provider, 16))
            .text(label);
        match caption(standing, known.provider == last || (last.is_empty() && known.provider == link::PROVIDER)) {
            "" => item,
            said => item.prop("description", said),
        }
    });
    Some(Node::new("Menu").key("agent-picker").child(trigger).child(wings_plugin::ui::menu_heading("Run this chat with")).children(items))
}

/// The empty screen's choice under its title: a chip for each agent you have, the one the chat runs lit, then a menu of those
/// whose plugin isn't on. The same choice as the picker's.
pub fn choice(c: &Chat) -> Option<Node> {
    if !fresh(c) || !link::installed(current(c)) {
        return None;
    }
    let (missing, have): (Vec<_>, Vec<_>) = KNOWN.iter().map(|known| (known, standing(c, known.provider))).partition(|(_, standing)| *standing == Standing::Missing);
    let chips = have.into_iter().map(|(known, standing)| {
        let picked = known.provider;
        let label = if standing == Standing::SignedOut { format!("{} · Sign in", known.name) } else { known.name.to_owned() };
        Node::new("Button")
            .key(format!("choice:{}", known.provider))
            .prop("chip", true)
            .prop("pressed", known.provider == current(c))
            .on("onClick", move |_| pick(picked))
            .child(mark(known.provider, 14))
            .child(text(label))
    });
    let add = (!missing.is_empty()).then(|| {
        let trigger = Node::new("Button")
            .prop("variant", "ghost")
            .prop("size", "sm")
            .prop("label", "Add an agent")
            .prop("title", "Agents Wings has a plugin for that isn't on")
            .child(icon(24, 2.0, &icons::PLUS).prop("size", 14))
            .child(text("Add an agent"));
        let items = missing.into_iter().map(|(known, _)| {
            let picked = known.provider;
            Node::new("Button").key(format!("add:{}", known.provider)).on("onClick", move |_| pick(picked)).child(mark(known.provider, 16)).text(known.name)
        });
        menu(trigger, std::iter::once(wings_plugin::ui::menu_heading("Add in Settings, Plugins")).chain(items), false).key("choice-add")
    });
    let chips = row().prop("gap", "xs").prop("align", "center").prop("wrap", true).prop("justify", "center").children(chips).maybe(add);
    let note = NOTE.with(|note| note.borrow().clone());
    Some(stack().prop("gap", "s").prop("align", "center").key("agent-choice").child(chips).children(note.map(|note| muted(note).prop("size", "small"))))
}

#[cfg(test)]
mod tests;
