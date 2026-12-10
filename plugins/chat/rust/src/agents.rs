//! The agent a chat runs: which ones a new chat can start with, the one it starts with, and the picker that changes it until
//! the first message. The message box's picker and the empty screen's choice are the same choice (`pick`), and the header's
//! +, the menus and the shortcut start a chat with `chat::new_chat`.
//!
//! The agents are the ones Wings ships a plugin for (`KNOWN`). One whose plugin runs is listed by Wings (`link::installed`);
//! one that doesn't, because it isn't installed or is off, shows as "Get <agent>", which opens Settings, Plugins at it.
//! Claude Code's sign-in is read from its account (`Chat::accounts`) and Antigravity's can't be: `agy` has no status command,
//! so it counts as signed in until a session of it fails for want of it (`note_failed`).

use std::cell::RefCell;

use serde_json::{Value, json};
use wings_plugin::{
    host,
    ui::{Node, icon, icons, muted, row, stack, text},
};

use crate::{
    chat::{self, Chat, State},
    link,
    session::Model,
    signin,
};

/// An agent a chat can run.
pub struct Known {
    /// `<plugin>/<id>`, as `callProvider` and a chat's `provider` arg name it.
    pub provider: &'static str,
    /// The plugin to install or turn on for it.
    pub plugin: &'static str,
    pub name: &'static str,
}

/// The agents Wings ships a plugin for, Claude Code first. OpenCode isn't here: there is no plugin for it to install yet.
pub const KNOWN: [Known; 2] = [
    Known { provider: link::PROVIDER, plugin: "claude-code", name: "Claude Code" },
    Known { provider: link::ANTIGRAVITY, plugin: "antigravity", name: "Antigravity" },
];

/// How long the browser sign-in of Antigravity may take, the most Wings lets a program wait.
const WAIT_MS: u32 = 300_000;

/// What a session of an agent says when nobody is signed in to it (`plugins/antigravity`'s `said`).
const NOT_SIGNED_IN: &str = "isn't signed in";

thread_local! {
    /// The providers a session failed to start for want of a sign-in, until a sign-in works.
    static SIGNED_OUT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// A sign-in of Antigravity that runs.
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
}

/// Signs in to `provider`, then starts the chat again with it. Claude Code's goes through the chat's own sign-in, which opens
/// the browser; Antigravity's runs `agy acp --login`, which signs in with Google and ends.
pub fn sign_in(provider: &str) {
    if provider == link::PROVIDER {
        return signin::start();
    }
    if SIGNING_IN.with(|busy| busy.replace(true)) {
        return;
    }
    let provider = provider.to_owned();
    wings_plugin::task::spawn(async move {
        let result = host::exec_timeout("agy", &["acp", "--login"], WAIT_MS).await;
        SIGNING_IN.with(|busy| busy.replace(false));
        match result {
            Ok(out) if out["code"] == 0 => {
                SIGNED_OUT.with(|out| out.borrow_mut().retain(|signed_out| *signed_out != provider));
                if chat::with(|c| fresh(c)) {
                    switch(&provider);
                }
            }
            Ok(out) => say(last_line(&out).unwrap_or_else(|| "Antigravity didn't finish signing in".into())),
            Err(error) => say(error),
        }
    });
}

fn say(note: String) {
    NOTE.with(|said| *said.borrow_mut() = Some(note));
}

/// A line of the end of what a sign-in printed.
fn last_line(out: &Value) -> Option<String> {
    ["stderr", "stdout"].iter().find_map(|key| out[key].as_str()?.lines().rev().find(|line| !line.trim().is_empty()).map(|line| line.trim().to_owned()))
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

/// The drawing of each known agent's plugin icon (`plugins/<plugin>/icon.svg`: the Claude spark of `apps/native/assets/icons/claude.svg`,
/// filled, in a 248 point view box, and Antigravity's, below). The paths are the ones in those files, so the picker shows what Settings, Plugins shows, installed
/// or not: the chat cannot read another plugin's file, and a plugin that isn't installed has no icon to ask for.
const SPARK: [&str; 1] = ["M52.4285 162.873L98.7844 136.879L99.5485 134.602L98.7844 133.334H96.4921L88.7237 132.862L62.2346 132.153L39.3113 131.207L17.0249 130.026L11.4214 128.844L6.2 121.873L6.7094 118.447L11.4214 115.257L18.171 115.847L33.0711 116.911L55.485 118.447L71.6586 119.392L95.728 121.873H99.5485L100.058 120.337L98.7844 119.392L97.7656 118.447L74.5877 102.732L49.4995 86.1905L36.3823 76.62L29.3779 71.7757L25.8121 67.2858L24.2839 57.3608L30.6515 50.2716L39.3113 50.8623L41.4763 51.4531L50.2636 58.1879L68.9842 72.7209L93.4357 90.6804L97.0015 93.6343L98.4374 92.6652L98.6571 91.9801L97.0015 89.2625L83.757 65.2772L69.621 40.8192L63.2534 30.6579L61.5978 24.632C60.9565 22.1032 60.579 20.0111 60.579 17.4246L67.8381 7.49965L71.9133 6.19995L81.7193 7.49965L85.7946 11.0443L91.9074 24.9865L101.714 46.8451L116.996 76.62L121.453 85.4816L123.873 93.6343L124.764 96.1155H126.292V94.6976L127.566 77.9197L129.858 57.3608L132.15 30.8942L132.915 23.4505L136.608 14.4708L143.994 9.62643L149.725 12.344L154.437 19.0788L153.8 23.4505L150.998 41.6463L145.522 70.1215L141.957 89.2625H143.994L146.414 86.7813L156.093 74.0206L172.266 53.698L179.398 45.6635L187.803 36.802L193.152 32.5484H203.34L210.726 43.6549L207.415 55.1159L196.972 68.3492L188.312 79.5739L175.896 96.2095L168.191 109.585L168.882 110.689L170.738 110.53L198.755 104.504L213.91 101.787L231.994 98.7149L240.144 102.496L241.036 106.395L237.852 114.311L218.495 119.037L195.826 123.645L162.07 131.592L161.696 131.893L162.137 132.547L177.36 133.925L183.855 134.279H199.774L229.447 136.524L237.215 141.605L241.8 147.867L241.036 152.711L229.065 158.737L213.019 154.956L175.45 145.977L162.587 142.787H160.805V143.85L171.502 154.366L191.242 172.089L215.82 195.011L217.094 200.682L213.91 205.172L210.599 204.699L188.949 188.394L180.544 181.069L161.696 165.118H160.422V166.772L164.752 173.152L187.803 207.771L188.949 218.405L187.294 221.832L181.308 223.959L174.813 222.777L161.187 203.754L147.305 182.486L136.098 163.345L134.745 164.2L128.075 235.42L125.019 239.082L117.887 241.8L111.902 237.31L108.718 229.984L111.902 215.452L115.722 196.547L118.779 181.541L121.58 162.873L123.291 156.636L123.14 156.219L121.773 156.449L107.699 175.752L86.304 204.699L69.3663 222.777L65.291 224.431L58.2867 220.768L58.9235 214.27L62.8713 208.48L86.304 178.705L100.44 160.155L109.551 149.507L109.462 147.967L108.959 147.924L46.6977 188.512L35.6182 189.93L30.7788 185.44L31.4156 178.115L33.7079 175.752L52.4285 162.873Z"];
/// Antigravity's mark: the outline of its favicon, https://antigravity.google/favicon.svg (the path filled #3186FF there, moved to the
/// corner of a 91.58 point square). Drawn in the text colour: a plugin page's drawing has no colours or blurs of its own.
const ANTIGRAVITY: [&str; 1] = ["M79.917 81.667C84.583 85.167 91.583 82.833 85.167 76.417C65.917 57.75 70 6.417 46.083 6.417C22.167 6.417 26.25 57.75 7 76.417C0 83.417 7.583 85.167 12.25 81.667C30.333 69.417 29.167 47.833 46.083 47.833C63 47.833 61.833 69.417 79.917 81.667Z"];

/// The icon paths of the plugin that runs `provider` (`<plugin>/<id>`), when it is one Wings ships.
fn own_paths(provider: &str) -> Option<(&'static [&'static str], f64, bool)> {
    match provider.split('/').next()? {
        "claude-code" => Some((&SPARK, 248.0, true)),
        "antigravity" => Some((&ANTIGRAVITY, 91.58, true)),
        _ => None,
    }
}

/// `d` drawn `k` times as big with its origin moved to `(dx, dy)`: absolute coordinates are scaled and moved, relative ones
/// only scaled, an arc's flags and turn left alone.
fn scaled(d: &str, k: f64, dx: f64, dy: f64) -> String {
    let mut out = String::new();
    let (mut command, mut at) = (' ', 0usize);
    let mut chars = d.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_ascii_alphabetic() {
            command = c;
            at = 0;
            out.push(c);
            chars.next();
        } else if c.is_ascii_digit() || matches!(c, '-' | '+' | '.') {
            let mut number = String::new();
            let mut dotted = false;
            while let Some(&c) = chars.peek() {
                let sign = matches!(c, '-' | '+') && number.is_empty();
                let dot = c == '.' && !dotted;
                if !(c.is_ascii_digit() || sign || dot) {
                    break;
                }
                dotted |= c == '.';
                number.push(c);
                chars.next();
            }
            let n: f64 = number.parse().unwrap_or(0.0);
            let absolute = command.is_ascii_uppercase();
            let arity = match command.to_ascii_uppercase() {
                'H' | 'V' => 1,
                'M' | 'L' | 'T' => 2,
                'S' | 'Q' => 4,
                'C' => 6,
                'A' => 7,
                _ => 1,
            };
            let place = at % arity;
            at += 1;
            let value = match (command.to_ascii_uppercase(), place) {
                ('A', 2..=4) => n,
                ('A', 0 | 1) => n * k,
                ('H', _) => if absolute { n * k + dx } else { n * k },
                ('V', _) => if absolute { n * k + dy } else { n * k },
                (_, place) if absolute => n * k + if place % 2 == 0 { dx } else { dy },
                _ => n * k,
            };
            out.push_str(&format!("{} ", round3(value)));
        } else {
            chars.next();
        }
    }
    out.trim_end().to_owned()
}

fn round3(n: f64) -> f64 {
    (n * 1000.0).round() / 1000.0
}

/// The agent's own icon as shapes in a view box of `box_size` points, its 24 point drawing `size` points wide in the middle.
/// For a drawing that has room for something else round it (the header's rings).
pub fn own_shapes(provider: &str, box_size: f64, size: f64, stroke: Option<f64>) -> Option<Vec<Value>> {
    let (paths, view, filled) = own_paths(provider)?;
    let k = size / view;
    let at = (box_size - size) / 2.0;
    Some(
        paths
            .iter()
            .map(|d| {
                let mut props = json!({ "d": scaled(d, k, at, at) });
                if filled {
                    props["fill"] = "currentColor".into();
                    props["stroke"] = "none".into();
                } else if let Some(stroke) = stroke {
                    props["strokeWidth"] = stroke.into();
                }
                json!(["path", props])
            })
            .collect(),
    )
}

/// A mark in a square of `size` points: the agent's plugin icon, else a dot.
pub fn mark(provider: &str, size: u32) -> Node {
    let shapes = own_shapes(provider, 24.0, 24.0, None).unwrap_or_else(|| vec![json!(["circle", { "cx": 12, "cy": 12, "r": 4.5, "fill": "currentColor", "stroke": "none" }])]);
    Node::new("Svg").prop("viewBox", "0 0 24 24").prop("size", size).prop("fill", "none").prop("stroke", "currentColor").prop("strokeWidth", 2).prop("strokeLinecap", "round").prop("strokeLinejoin", "round").prop("shapes", shapes)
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
    if !fresh(c) || !link::installed(current(c)) {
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
        let label = if standing == Standing::Missing { format!("Get {}", known.name) } else { known.name.to_owned() };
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

/// The empty screen's choice under its title: a chip per agent, the one the chat runs lit. The same choice as the picker's.
pub fn choice(c: &Chat) -> Option<Node> {
    if !fresh(c) || !link::installed(current(c)) {
        return None;
    }
    let chips = KNOWN.iter().map(|known| {
        let standing = standing(c, known.provider);
        let picked = known.provider;
        let label = match standing {
            Standing::Missing => format!("Get {}", known.name),
            Standing::SignedOut => format!("{} · Sign in", known.name),
            Standing::Ready => known.name.to_owned(),
        };
        Node::new("Button")
            .key(format!("choice:{}", known.provider))
            .prop("chip", true)
            .prop("pressed", known.provider == current(c))
            .on("onClick", move |_| pick(picked))
            .child(mark(known.provider, 14))
            .child(text(label))
    });
    let chips = row().prop("gap", "xs").prop("align", "center").prop("wrap", true).prop("justify", "center").children(chips);
    let note = NOTE.with(|note| note.borrow().clone());
    Some(stack().prop("gap", "s").prop("align", "center").key("agent-choice").child(chips).children(note.map(|note| muted(note).prop("size", "small"))))
}

#[cfg(test)]
mod tests;
