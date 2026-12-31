//! Messages to other agents: Claude's `send_to_agent` and `chat__open_chat` calls are lines of an actions card that name
//! who got the message and keep saying how that agent is doing; a strip over the message box lists the agents Claude
//! waits on; and an agent's reply, which Wings types into this chat with a first line naming the sender, is a card of its
//! own.
//!
//! How an agent is doing comes from Wings: `host::on_agents` for chats, `host::on_panes` for terminals. A chat that
//! follows none of them tells the app nothing it shows changed (`ui::unchanged`), so another chat's every step doesn't build
//! this page. The time of a working agent is a text with `since`, its mark a `Spinner`: the app draws both in its layers.

use std::{cell::RefCell, collections::HashSet};

use serde_json::Value;
use wings_plugin::{
    format::truncate,
    ui::{Node, button, card, icon, icons, muted, row, spinner, stack, text},
};

use crate::{
    chat::{self, Chat},
    session::{Detail, Row, Tool},
    view::{act_line, lead, open_mark},
};

pub use crate::peer_call::Call;

/// Lucide's `send`, `bot` and `message-square-plus`, before a card's verb.
const SEND_ICON: [&str; 2] = ["M14.536 21.686a.5.5 0 0 0 .937-.024l6.5-19a.496.496 0 0 0-.635-.635l-19 6.5a.5.5 0 0 0-.024.937l7.93 3.18a2 2 0 0 1 1.112 1.11z", "m21.854 2.147-10.94 10.939"];
const BOT: [&str; 6] = ["M12 8V4H8", "M6 8h12a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2z", "M2 14h2", "M20 14h2", "M15 13v2", "M9 13v2"];
const NEW_CHAT: [&str; 3] = ["M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z", "M12 7v6", "M9 10h6"];

/// The most of a message a card quotes.
const QUOTED: usize = 280;

/// How another agent is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Working,
    Needs,
    Done,
    Idle,
}

/// An agent Wings lists: a chat's, or a terminal's.
#[derive(Clone, Debug, PartialEq)]
pub struct Peer {
    /// `tab-4` or a pane's id: what `send_to_agent` takes.
    pub id: String,
    pub name: String,
    pub project: String,
    pub terminal: bool,
    /// The name of its provider mark (`claude`, `opencode` ...), or empty.
    pub mark: String,
    pub state: State,
    pub since: Option<u64>,
    /// The Claude Code session it runs, which keeps naming it after Wings restarts and gives its tab another id.
    pub session: Option<String>,
}

thread_local! {
    static PEERS: RefCell<Vec<Peer>> = const { RefCell::new(Vec::new()) };
}

fn state_of(said: &str) -> State {
    match said {
        "working" => State::Working,
        "blocked" => State::Needs,
        "done" => State::Done,
        _ => State::Idle,
    }
}

/// Listens for the agents of other tabs and of terminals.
pub fn start() {
    wings_plugin::host::on_agents(|list| {
        let tabs = list.iter().filter_map(|agent| {
            Some(Peer {
                id: agent["tab"].as_str()?.to_owned(),
                name: agent["name"].as_str().unwrap_or_default().to_owned(),
                project: agent["project"].as_str().unwrap_or_default().to_owned(),
                terminal: false,
                mark: agent["mark"].as_str().unwrap_or_default().to_owned(),
                state: state_of(agent["state"].as_str().unwrap_or_default()),
                since: agent["since"].as_u64(),
                session: agent["sessionId"].as_str().map(str::to_owned),
            })
        });
        heard(tabs.collect(), false);
    });
    wings_plugin::host::on_panes(|list| {
        let panes = list.iter().filter_map(|pane| {
            let session = &pane["session"];
            session.is_object().then(|| Peer {
                id: pane["paneId"].as_str().unwrap_or_default().to_owned(),
                name: session["name"].as_str().or_else(|| pane["command"].as_str()).unwrap_or_default().to_owned(),
                project: pane["project"].as_str().unwrap_or_default().to_owned(),
                terminal: true,
                mark: session["kind"].as_str().unwrap_or_default().to_owned(),
                state: state_of(session["state"].as_str().unwrap_or_default()),
                since: session["since"].as_u64(),
                session: session["id"].as_str().map(str::to_owned),
            })
        });
        heard(panes.collect(), true);
    });
}

/// Keeps the chats' or the terminals' agents, and tells the app nothing changed when this chat follows none that did.
fn heard(list: Vec<Peer>, terminals: bool) {
    let followed = chat::with(|c| followed(c));
    let same = PEERS.with(|peers| {
        let mut peers = peers.borrow_mut();
        let of = |peers: &[Peer]| peers.iter().filter(|peer| followed.contains(&peer.id)).cloned().collect::<Vec<_>>();
        let before = of(&peers);
        peers.retain(|peer| peer.terminal != terminals);
        peers.extend(list);
        of(&peers) == before
    });
    if same {
        wings_plugin::ui::unchanged();
    }
}

/// The agents this chat's calls name or opened.
fn followed(c: &Chat) -> Vec<String> {
    calls(c).filter_map(|(_, tool, call)| target_of(tool, call)).collect()
}

/// The peer calls of the conversation, with the place of each.
fn calls(c: &Chat) -> impl Iterator<Item = (usize, &Tool, &Call)> {
    c.session.rows_in(..).filter_map(|(at, row)| match row {
        Row::Call(tool) => match &tool.detail {
            Detail::Peer(call) => Some((at, tool, call)),
            _ => None,
        },
        _ => None,
    })
}

/// Where a call's message went: its `pane_id`, or the tab an `open_chat` opened ("Its tabId is tab-4").
fn target_of(tool: &Tool, call: &Call) -> Option<String> {
    if !call.opens {
        return (!call.target.is_empty()).then(|| call.target.clone());
    }
    let (output, false) = tool.output.as_ref()? else { return None };
    let tab = output.split_once("tabId is ")?.1.split(|ch: char| !(ch.is_alphanumeric() || ch == '-')).next()?;
    (!tab.is_empty()).then(|| tab.to_owned())
}

fn peer(id: &str) -> Option<Peer> {
    PEERS.with(|peers| peers.borrow().iter().find(|peer| peer.id == id).cloned())
}

/// A chat tab as Claude's last `list_sessions` before a message listed it: Wings numbers tabs again as it restarts, so
/// its session, and not the tab's id, says which chat the message went to.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub session: String,
    name: String,
    project: String,
    /// Its project's folder, which is the project's id in Wings, and the folder the session ran in.
    pub project_path: String,
    folder: String,
}

/// The chat tab `id` named in the last `list_sessions` result before the row at `at`.
fn listed(c: &Chat, at: usize, id: &str) -> Option<Listed> {
    c.session.rows_in(..at).rev().find_map(|(_, row)| match row {
        Row::Call(tool) => listed_as(&list_of(tool)?, id),
        _ => None,
    })
}

/// What a `list_sessions` call gave back. None for any other call.
fn list_of(tool: &Tool) -> Option<Value> {
    let (output, false) = tool.output.as_ref().filter(|_| tool.name.ends_with("list_sessions"))? else { return None };
    serde_json::from_str(output.trim()).ok()
}

/// The chat tab `id` in what a `list_sessions` gave back.
fn listed_as(list: &Value, id: &str) -> Option<Listed> {
    let tab = list["tabs"].as_array()?.iter().find(|tab| tab["tabId"] == id)?;
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    Some(Listed {
        session: tab["agent"]["sessionId"].as_str()?.to_owned(),
        name: text(&tab["agent"]["name"]),
        project: text(&tab["project"]),
        project_path: text(&tab["projectPath"]),
        folder: tab["cwd"].as_str().or(tab["projectPath"].as_str()).unwrap_or_default().to_owned(),
    })
}

/// Who a message from the row at `at` to `id` went to now: the agent running the session `list_sessions` named for `id`,
/// whatever its tab is now, else, when `bare`, the agent with that id.
fn who_at(c: &Chat, at: usize, id: &str, bare: bool) -> (Option<Peer>, Option<Listed>) {
    match listed(c, at, id) {
        Some(listed) => (running(&listed.session), Some(listed)),
        None => (peer(id).filter(|_| bare), None),
    }
}

/// The agent that runs `session` now.
fn running(session: &str) -> Option<Peer> {
    PEERS.with(|peers| peers.borrow().iter().find(|peer| peer.session.as_deref() == Some(session)).cloned())
}

/// Whether the tab `tool` names is still the one its message went to: a call read back as the page opened may be from
/// before Wings last started, and the chat that has that tab now, in any project, never got it.
fn current(c: &Chat, tool: &Tool) -> bool {
    !c.session.read_calls.contains(&tool.id)
}

/// What Open shows: the agent where it runs now, by its tab's id, else its chat opened again on its session.
#[derive(Clone, Debug, PartialEq)]
pub enum Opens {
    Tab(String),
    Again(Listed),
}

fn opens(id: &str, who: Option<&Peer>, listed: Option<&Listed>) -> Opens {
    match (who, listed) {
        (Some(who), _) => Opens::Tab(who.id.clone()),
        (None, Some(listed)) => Opens::Again(listed.clone()),
        (None, None) => Opens::Tab(id.to_owned()),
    }
}

/// What the Open of a message from the row at `at` to `id` shows.
#[cfg(test)]
pub fn opens_at(c: &Chat, at: usize, id: &str) -> Opens {
    let (who, listed) = who_at(c, at, id, true);
    opens(id, who.as_ref(), listed.as_ref())
}

fn open_to(id: &str, who: Option<&Peer>, listed: Option<&Listed>) -> Node {
    let to = opens(id, who, listed);
    let key = match &to {
        Opens::Tab(id) => format!("peer-open-{id}"),
        Opens::Again(listed) => format!("peer-open-{}", listed.session),
    };
    let open = button("Open", "ghost", false, move || match &to {
        Opens::Tab(id) => crate::terminals::focus(id),
        Opens::Again(listed) => reopen(listed.clone()),
    });
    open.prop("size", "sm").prop("label", "Open").prop("title", "Show that agent").key(key)
}

/// Opens the chat of a session no tab runs now, in its project, going on with it, and shows it once it says what it does.
fn reopen(listed: Listed) {
    let args = serde_json::json!({ "cwd": listed.folder, "resume": listed.session, "fork": false });
    wings_plugin::task::spawn(async move {
        let Ok(opened) = wings_plugin::host::open_plugin_tab_in("chat", "chat", &listed.project_path, &args).await else { return };
        let Some(tab) = opened["tabId"].as_str().map(str::to_owned) else { return };
        // Wings lets a tab be shown once its page says it runs an agent.
        for _ in 0..50 {
            if peer(&tab).is_some() {
                return crate::terminals::focus(&tab);
            }
            wings_plugin::host::sleep(100).await;
        }
    });
}

/// Sets the agents, as a test hears them.
#[cfg(test)]
pub fn hear(list: Vec<Peer>) {
    PEERS.with(|peers| *peers.borrow_mut() = list);
}

/// A message from another agent as Wings types it into this chat ("(Message from the agent in Wings tab tab-4, sent through
/// Wings.)" and the message): who sent it, and what it said.
pub fn reply_of(said: &str) -> Option<(&str, &str)> {
    let rest = said.strip_prefix("(Message from the agent in Wings ")?;
    let (head, body) = rest.split_once(", sent through Wings.)")?;
    let id = head.strip_prefix("pane ").or_else(|| head.strip_prefix("tab "))?;
    Some((id.trim(), body.trim_start_matches('\n').trim_end()))
}

/// A message a plugin sent this chat ("(Message from the Schedules plugin, sent through Wings.)" and the message), like a
/// wake-up call: the plugin's name, and what it said.
pub fn plugin_message(said: &str) -> Option<(&str, &str)> {
    let (name, body) = said.strip_prefix("(Message from the ")?.split_once(" plugin, sent through Wings.)")?;
    (!name.contains(['\n', '(', ')'])).then(|| (name, body.trim()))
}

/// The card for a message a plugin sent this chat.
pub fn plugin_card(at: usize, name: &str, body: &str, c: &Chat) -> Node {
    let head = row().prop("gap", "s").prop("align", "center").child(muted("Message from").prop("size", "small")).child(name_chip(name, None));
    card().prop("variant", "raised").child(stack().prop("gap", "s").child(head).child(crate::view::message_text(at, body, c)))
}

/// Whether the agent `id` has answered since the row at `at`.
fn replied_after(c: &Chat, at: usize, id: &str) -> bool {
    c.session.rows_in(at + 1..).any(|(_, row)| matches!(row, Row::Message { said, .. } if reply_of(said).is_some_and(|(from, _)| from == id)))
}

/// A name with the agent's provider mark before it (a bot for a helper), when it has one.
fn name_chip(name: &str, mark: Option<Node>) -> Node {
    row().prop("gap", "xs").prop("align", "center").maybe(mark).child(text(name).prop("weight", "strong").prop("truncate", true).prop("title", name))
}

fn open_button(id: String, label: &str) -> Node {
    let to = id.clone();
    button(label, "ghost", false, move || crate::terminals::focus(&to)).prop("size", "sm").prop("label", label).prop("title", "Show that agent").key(format!("peer-open-{id}"))
}

/// How the agent is doing, at the end of a line: its mark, a word or two, and (while it works or waits) the time it has been.
fn doing(p: Option<&Peer>) -> Vec<Node> {
    let (mark, said) = match p.map(|p| p.state) {
        Some(State::Working) => (spinner(), "Working"),
        Some(State::Needs) => (Node::new("Dot").prop("tone", "info"), "Needs you"),
        Some(State::Done) => (icon(24, 2.0, &icons::CHECK).prop("size", 13).prop("tone", "success"), "Done"),
        _ => (icon(24, 2.0, &icons::CHECK).prop("size", 13).prop("tone", "success"), "Delivered"),
    };
    let since = p.filter(|p| matches!(p.state, State::Working | State::Needs)).and_then(|p| p.since);
    vec![mark, small_muted(said), since.map_or_else(stack, |since| small_muted("").prop("since", since))]
}

fn small_muted(said: impl Into<String>) -> Node {
    muted(said).prop("size", "small")
}

/// A message as a line under the head: in quotes, cut to the line, whole in its hover.
fn quoted(message: &str) -> Option<Node> {
    let said = message.split_whitespace().collect::<Vec<_>>().join(" ");
    (!said.is_empty()).then(|| small_muted(format!("“{}”", truncate(&said, QUOTED))).prop("truncate", true).prop("title", truncate(&said, QUOTED * 4)))
}

/// Open at the end of a line: the agent where it runs now, else its chat opened again on its session.
fn open_mark_to(id: &str, who: Option<&Peer>, listed: Option<&Listed>) -> Node {
    let to = opens(id, who, listed);
    let key = match &to {
        Opens::Tab(id) => format!("peer-open-{id}"),
        Opens::Again(listed) => format!("peer-open-{}", listed.session),
    };
    open_mark("Open", "Show that agent", key, move || match &to {
        Opens::Tab(id) => crate::terminals::focus(id),
        Opens::Again(listed) => reopen(listed.clone()),
    })
}

/// What a call's result says: whether it was sent, and whether it went into the agent's prompt or waits in its message box.
enum Sent {
    Running,
    Failed(String),
    Delivered,
    InMessageBox,
}

fn sent_of(tool: &Tool) -> Sent {
    match &tool.output {
        None => Sent::Running,
        Some((error, true)) => Sent::Failed(error.trim().lines().next().unwrap_or_default().to_owned()),
        Some((output, false)) => match serde_json::from_str::<Value>(output.trim()) {
            Ok(reply) if reply["submitted"] == false => Sent::InMessageBox,
            _ => Sent::Delivered,
        },
    }
}

/// The line, for an actions card, of a `send_to_agent` or `open_chat` call at `at`.
pub fn line_of(tool: &Tool, call: &Call, at: usize, c: &Chat) -> Node {
    if call.helper {
        return helper_line(tool, call, c);
    }
    let target = target_of(tool, call);
    let current = current(c, tool);
    let (who, listed) = target.as_deref().map_or((None, None), |id| who_at(c, at, id, current));
    let name = who.as_ref().map(|p| p.name.clone()).filter(|name| !name.is_empty()).or_else(|| listed.as_ref().map(|listed| listed.name.clone()).filter(|name| !name.is_empty())).or_else(|| (!call.opens).then(|| call.target.clone())).unwrap_or_else(|| if call.project.is_empty() { "a new chat".to_owned() } else { call.project.clone() });
    let place = who.as_ref().map(|p| if p.terminal { format!("{} · terminal", p.project) } else { p.project.clone() }).or_else(|| listed.as_ref().map(|listed| listed.project.clone())).unwrap_or_else(|| call.project.clone());
    let sent = sent_of(tool);
    // A chat that has no name of its own is called by its project: said once.
    let place = (!place.is_empty() && place != name).then_some(place);
    let key = format!("peer-{}", tool.id);
    if let Sent::Failed(why) = &sent {
        let line = row()
            .prop("gap", "s")
            .prop("align", "center")
            .child(lead(text("✗").prop("tone", "danger")))
            .child(text(if call.opens { "Couldn't start a chat" } else { "Not sent to" }).prop("tone", "danger"))
            .child(name_chip(&name, mark_of(who.as_ref())))
            .child(stack().prop("grow", true).child(small_muted(why.as_str()).prop("truncate", true).prop("title", why.as_str())));
        return act_line(line, quoted(&call.message)).key(key);
    }
    let shape: &[&str] = if call.opens { &NEW_CHAT } else { &SEND_ICON };
    let replied = target.as_deref().is_some_and(|id| replied_after(c, at, id));
    let state = match &sent {
        Sent::Running => vec![spinner(), small_muted("Sending")],
        Sent::InMessageBox => vec![Node::new("Dot").prop("tone", "info"), small_muted("In its message box").prop("title", "It waits in that chat's message box: you send it from there")],
        Sent::Delivered if replied => vec![icon(24, 2.0, &icons::CHECK).prop("size", 13).prop("tone", "success"), small_muted("Replied")],
        _ => doing(who.as_ref()),
    };
    // An old message's tab may hold another chat now: with no session naming the chat it went to, there is none to show.
    let open = match (&target, &sent) {
        (Some(id), Sent::Delivered | Sent::InMessageBox) if current || listed.is_some() => Some(open_mark_to(id, who.as_ref(), listed.as_ref())),
        _ => None,
    };
    let head = row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(verb_icon(shape))
        .child(muted(if call.opens { "Started a chat" } else { "Messaged" }))
        .child(name_chip(&name, mark_of(who.as_ref())))
        .child(stack().prop("grow", true).maybe(place.map(|place| small_muted(place).prop("truncate", true))))
        .child(row().prop("gap", "s").prop("align", "center").children(state))
        .maybe(open);
    act_line(head, quoted(&call.message)).key(key)
}

/// The card for a message another agent sent this chat.
pub fn reply_card(at: usize, from: &str, body: &str, c: &Chat) -> Node {
    let (who, listed) = who_at(c, at, from, true);
    let name = who.as_ref().map(|p| p.name.clone()).filter(|name| !name.is_empty()).or_else(|| listed.as_ref().map(|listed| listed.name.clone())).unwrap_or_else(|| from.to_owned());
    // What Claude asked that agent last before the answer: its message, so the card says what the answer is to.
    let asked = c.session.rows_in(..at).rev().find_map(|(_, row)| match row {
        Row::Call(tool) => match &tool.detail {
            Detail::Peer(call) if target_of(tool, call).as_deref() == Some(from) && !call.message.is_empty() => Some(call.message.clone()),
            _ => None,
        },
        _ => None,
    });
    let head = row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(muted("Reply from").prop("size", "small"))
        .child(name_chip(&name, mark_of(who.as_ref())))
        .child(stack().prop("grow", true))
        .child(open_to(from, who.as_ref(), listed.as_ref()));
    let to = asked.map(|said| muted(format!("To “{}”", truncate(&said, 120))).prop("size", "small").prop("truncate", true));
    card().prop("variant", "raised").child(stack().prop("gap", "s").child(head).maybe(to).child(crate::view::message_text(at, body, c)))
}

/// The agents Claude waits on: calls that went in, whose agent works or needs you and hasn't answered. One pass from the
/// newest row back: the strip draws with the page, and read again for each call, a chat of 9,400 rows and 164 messages to
/// helpers took all of a core and fell minutes behind its session. A message to a helper is no wait of this strip's.
fn waiting(c: &Chat) -> Vec<(Peer, String)> {
    let busy = |p: &Peer| matches!(p.state, State::Working | State::Needs);
    if !PEERS.with(|peers| peers.borrow().iter().any(busy)) {
        return Vec::new();
    }
    let mut answered: HashSet<&str> = HashSet::new();
    // The calls whose tab no `list_sessions` read so far names, and who the others went to, by the call's place.
    let mut unnamed: Vec<(usize, String, bool)> = Vec::new();
    let mut found: Vec<(usize, Option<Peer>)> = Vec::new();
    for (at, row) in c.session.rows_in(..).rev() {
        match row {
            Row::Message { said, .. } => answered.extend(reply_of(said).map(|(from, _)| from)),
            Row::Call(tool) => match &tool.detail {
                Detail::Peer(call) if !call.helper && matches!(sent_of(tool), Sent::Delivered) => {
                    let to = target_of(tool, call).filter(|id| !answered.contains(id.as_str()));
                    unnamed.extend(to.map(|id| (at, id, current(c, tool))));
                }
                _ if !unnamed.is_empty() => {
                    if let Some(list) = list_of(tool) {
                        unnamed.retain(|(at, id, _)| match listed_as(&list, id) {
                            Some(listed) => {
                                found.push((*at, running(&listed.session)));
                                false
                            }
                            None => true,
                        });
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
    found.extend(unnamed.into_iter().map(|(at, id, bare)| (at, peer(&id).filter(|_| bare))));
    found.sort_by_key(|(at, _)| *at);
    let mut seen: Vec<(Peer, String)> = Vec::new();
    for p in found.into_iter().filter_map(|(_, p)| p).filter(busy) {
        if !seen.iter().any(|(seen, _)| seen.id == p.id) {
            let id = p.id.clone();
            seen.push((p, id));
        }
    }
    seen
}

/// The strip over the message box while agents Claude messaged work on an answer.
pub fn strip(c: &Chat) -> Option<Node> {
    let list = waiting(c);
    if list.is_empty() {
        return None;
    }
    let lead_mark = if list.iter().any(|(p, _)| p.state == State::Working) { spinner() } else { Node::new("Dot").prop("tone", "info") };
    let said = match list.len() {
        1 => "Waiting for a reply".to_owned(),
        n => format!("Waiting for {n} replies"),
    };
    let head = row().prop("gap", "m").prop("align", "center").child(lead(lead_mark)).child(text(said).prop("weight", "strong").prop("size", "small")).child(muted("Claude goes on when they answer").prop("size", "small").prop("truncate", true));
    let mut inside = stack().prop("gap", "s").child(head);
    for (p, id) in list {
        let state = if p.state == State::Needs { "Needs you" } else { "Working" };
        let mark = if p.state == State::Working { spinner() } else { Node::new("Dot").prop("tone", "info") };
        let line = row()
            .prop("gap", "s")
            .prop("align", "center")
            .child(lead(mark))
            .child(text(p.name.as_str()).prop("weight", "strong").prop("size", "small").prop("truncate", true))
            .child(muted(p.project.as_str()).prop("size", "small").prop("truncate", true).prop("grow", true))
            .child(muted(state).prop("size", "small"))
            .maybe(p.since.map(|since| muted("").prop("since", since).prop("size", "small")))
            .child(open_button(id.clone(), "Open"));
        inside = inside.child(line.key(format!("waiting-{id}")));
    }
    Some(card().prop("variant", "plain").key("waiting").child(inside))
}

/// The helper a `SendMessage`'s `to` names: by its agent id, else by its description.
fn helper_of<'a>(call: &Call, c: &'a Chat) -> Option<&'a Tool> {
    let by_id = c.session.agents.call_of(&call.target).and_then(|id| c.session.call_by_id(id));
    by_id.or_else(|| c.session.helper_calls().find(|helper| !helper.summary.is_empty() && helper.summary.eq_ignore_ascii_case(&call.target)))
}

/// How a `SendMessage` ended, from its result: Claude Code answers `{"success":…,"message":…}`, and a refusal mostly with
/// `success: false`, not as an error.
#[derive(Debug, PartialEq)]
enum Told {
    Failed(String),
    /// A finished agent was started again with the message.
    Picked,
    /// Waits for the agent's next tool round.
    Queued,
    Delivered,
}

fn told(output: &str, is_error: bool) -> Told {
    let first = |text: &str| text.trim().lines().next().unwrap_or_default().to_owned();
    let reply: Option<Value> = serde_json::from_str(output.trim()).ok();
    let message = reply.as_ref().and_then(|reply| reply["message"].as_str()).unwrap_or(output);
    if is_error || reply.as_ref().is_some_and(|reply| reply["success"] == false) {
        return Told::Failed(first(message));
    }
    if message.contains("Resuming agent") || message.contains("resumed from transcript") { Told::Picked } else if message.contains("queued for delivery") { Told::Queued } else { Told::Delivered }
}

/// The line, for an actions card, of a `SendMessage`: the helper it went to, whether it was picked up, and the message.
fn helper_line(tool: &Tool, call: &Call, c: &Chat) -> Node {
    let helper = helper_of(call, c);
    let name = helper.map(|helper| helper.summary.clone()).filter(|name| !name.is_empty()).unwrap_or_else(|| call.target.clone());
    let outcome = tool.output.as_ref().map(|(output, failed)| told(output, *failed));
    let key = format!("peer-{}", tool.id);
    let mark = if helper.is_some() { Some(icon(24, 2.0, &BOT).prop("size", 13).prop("tone", "muted")) } else { None };
    if let Some(Told::Failed(why)) = &outcome {
        let line = row()
            .prop("gap", "s")
            .prop("align", "center")
            .child(lead(text("✗").prop("tone", "danger")))
            .child(text("Not sent to").prop("tone", "danger"))
            .child(name_chip(&name, mark))
            .child(stack().prop("grow", true).child(small_muted(why.as_str()).prop("truncate", true).prop("title", why.as_str())));
        return act_line(line, quoted(&call.message)).key(key);
    }
    let kind = if helper.is_some() { "helper" } else { "another session" };
    let open = helper.filter(|helper| crate::subagent_relay::can_open(c, &helper.id)).map(|helper| {
        let id = helper.id.clone();
        open_mark("Open", "Its conversation, in the sidebar", format!("helper-open-{id}"), move || crate::tasks_view::open_subagent(&id))
    });
    let running = helper.is_some_and(|helper| crate::view::subagent_runs(helper, c));
    let done = |words: &str| vec![icon(24, 2.0, &icons::CHECK).prop("size", 13).prop("tone", "success"), small_muted(words.to_owned())];
    let state = match outcome {
        None => vec![spinner(), small_muted("Sending")],
        Some(Told::Picked) if running => vec![spinner(), small_muted("Working again")],
        Some(_) if helper.is_some() && !running => done("Done"),
        Some(Told::Picked) => done("Picked it up"),
        Some(Told::Queued) => done("Delivered").into_iter().chain([small_muted("· read at its next step")]).collect(),
        Some(_) => done("Delivered"),
    };
    let head = row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(verb_icon(&SEND_ICON))
        .child(muted("Messaged"))
        .child(name_chip(&name, mark))
        // Only a long name gives way: these broke mid-word beside one, or ran past the card.
        .child(small_muted(kind).prop("shrink", "last"))
        .child(stack().prop("grow", true))
        .children(state.into_iter().map(|part| part.prop("shrink", "last")))
        .maybe(open);
    act_line(head, quoted(&call.message)).key(key)
}

/// The mark Wings draws for a provider: the five it ships, by the name onAgents and onPanes give.
fn mark_of(who: Option<&Peer>) -> Option<Node> {
    let mark = who?.mark.as_str();
    ["claude", "antigravity", "opencode", "cursor", "grok"].contains(&mark).then(|| wings_plugin::ui::icon_named(mark, 13))
}

/// The verb's icon at the head of a card.
fn verb_icon(shape: &[&str]) -> Node {
    lead(icon(24, 2.0, shape).prop("size", 13).prop("tone", "muted"))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::session::Session;

    /// A `send_to_agent` to `to` that went in, as Claude Code writes it and its transcript keeps it.
    fn sent(id: &str, to: &str, said: &str) -> Vec<Value> {
        vec![
            json!({ "type": "assistant", "message": { "role": "assistant", "content": [{ "type": "tool_use", "id": id, "name": crate::peer_call::SEND, "input": { "pane_id": to, "message": said } }] } }),
            json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "content": r#"{"sent":true,"submitted":true}"#, "is_error": false }] } }),
        ]
    }

    fn working(tab: &str, name: &str, session: &str) -> Peer {
        Peer { id: tab.into(), name: name.into(), project: "Other project".into(), terminal: false, mark: "claude".into(), state: State::Working, since: Some(1_000), session: Some(session.into()) }
    }

    fn shown() -> Option<String> {
        chat::with(|c| strip(c).map(|node| wings_plugin::ui::tree_json(node).to_string()))
    }

    /// Wings numbers its tabs from zero each time it starts. A message this chat sent to tab-46 days ago, read back from
    /// its transcript as the page opens, went to no chat that has tab-46 now: the strip listed that one, from another
    /// project, as working on the reply. A message sent since the page opened went to the chat on its tab.
    #[test]
    fn a_message_from_before_the_page_opened_waits_on_no_chat_that_has_its_tab_now() {
        let earlier = sent("p1", "tab-46", "Check the import");
        chat::with(|c| {
            c.session = Session::default();
            c.session.read_back(&earlier);
            earlier.iter().for_each(|entry| c.session.take_in(entry));
        });
        hear(vec![working("tab-46", "Fix the login page", "s-other"), working("tab-4", "Rerun the tests", "s-new")]);
        assert_eq!(shown(), None, "the chat on tab-46 now never got that message");
        chat::with(|c| {
            for line in sent("p2", "tab-4", "Rerun the tests please") {
                c.session.hear(&line);
            }
        });
        let strip = shown().expect("a message sent since waits on the chat it went to");
        assert!(strip.contains("Rerun the tests") && !strip.contains("Fix the login page"), "{strip}");
        chat::with(|c| c.session = Session::default());
        hear(Vec::new());
    }

    /// The strip read the conversation again for each message to an agent or a helper, on every draw: a chat with 164 of them
    /// in 9,400 rows kept a core busy and fell minutes behind, so other agents' messages no longer reached it.
    #[test]
    fn the_strip_reads_each_row_of_a_long_chat_once() {
        let helped = |n: usize| {
            let input = json!({ "to": "a94c7ef", "message": "Also check the tab case." });
            vec![
                json!({ "type": "assistant", "message": { "role": "assistant", "content": [{ "type": "tool_use", "id": format!("h{n}"), "name": crate::peer_call::HELPER, "input": input }] } }),
                json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": format!("h{n}"), "content": "Message queued", "is_error": false }] } }),
            ]
        };
        chat::with(|c| {
            c.session = Session::default();
            for n in 0..40 {
                helped(n).iter().chain(&sent(&format!("p{n}"), &format!("tab-{n}"), "Rerun the tests")).for_each(|line| drop(c.session.hear(line)));
            }
        });
        hear(vec![working("tab-4", "Rerun the tests", "s-new"), working("tab-30", "Fix the login page", "s-other")]);
        let rows = chat::with(|c| c.session.rows_in(..).count());
        crate::session::ROWS_READ.with(|read| read.set(0));
        let strip = shown().expect("two agents work on an answer");
        let read = crate::session::ROWS_READ.with(std::cell::Cell::get);
        assert!(read <= rows, "{read} rows read of a chat of {rows}");
        let (first, second) = (strip.find("Rerun the tests"), strip.find("Fix the login page"));
        assert!(strip.contains("Waiting for 2 replies") && first < second, "in the order they were messaged: {strip}");
        chat::with(|c| c.session = Session::default());
        hear(Vec::new());
    }

    /// The card of that message had an Open that showed the chat on tab-46 now, which never got it. Nothing names the chat
    /// it went to, so the card has no Open; the one sent since does.
    #[test]
    fn the_card_of_a_message_from_before_the_page_opened_opens_no_chat_that_has_its_tab_now() {
        let earlier = sent("p1", "tab-46", "Check the import");
        chat::with(|c| {
            c.session = Session::default();
            c.session.read_back(&earlier);
            earlier.iter().for_each(|entry| c.session.take_in(entry));
            for line in sent("p2", "tab-4", "Rerun the tests please") {
                c.session.hear(&line);
            }
        });
        hear(vec![working("tab-46", "Fix the login page", "s-other"), working("tab-4", "Rerun the tests", "s-new")]);
        let cards: Vec<String> = chat::with(|c| calls(c).map(|(at, tool, call)| wings_plugin::ui::tree_json(line_of(tool, call, at, c)).to_string()).collect());
        assert_eq!(cards.len(), 2);
        assert!(!cards[0].contains("Show that agent") && !cards[0].contains("Fix the login page"), "{}", cards[0]);
        assert!(cards[1].contains("Show that agent"), "{}", cards[1]);
        chat::with(|c| c.session = Session::default());
        hear(Vec::new());
    }
}
