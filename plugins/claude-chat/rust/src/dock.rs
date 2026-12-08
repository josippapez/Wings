//! The project's terminals docked in the chat. In the Chat view, a terminal tab picked from the title's menu or the tabs rail
//! is lent to this page (`host::show_project_tab` answers `{"docked":true}`), and Wings lists it after Claude's own
//! terminals with `lent` (`host::on_terminals`). It shows in the pane beside the chat, where Claude's browser does
//! (`Pane::Terminal`), the pane's head holding a tab for each thing the dock has; or full screen in the conversation's place,
//! under a breadcrumb back to the chat, which is where it opens when the page has no room beside the chat. Giving it back
//! (`host::undock_project_tab`) leaves it running in its own tab.

use serde_json::Value;
use wings_plugin::{
    host, task,
    ui::{Node, button, icon, icon_button, icons, row, text},
};

use crate::{
    chat::{self, Chat},
    pane::{self, Pane},
};

/// Lucide's `expand`, on Full screen.
const EXPAND: [&str; 8] = ["m15 15 6 6", "m15 9 6-6", "M21 16v5h-5", "M21 8V3h-5", "M3 16v5h5", "m3 21 6-6", "M3 8V3h5", "M9 9 3 3"];
/// Lucide's `panel-right-open`, on the button that puts a full-screen terminal back beside the chat.
const BESIDE: [&str; 3] = ["M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z", "M15 3v18", "m10 15-3-3 3-3"];

/// A terminal tab of the project lent to this chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lent {
    /// Its tab's id, which `host::undock_project_tab` takes.
    pub tab: u32,
    /// The pane a `Terminal` node draws.
    pub pane: String,
    pub title: String,
    pub running: bool,
}

impl Lent {
    pub fn of(listed: &Value) -> Option<Lent> {
        if listed["lent"] != true {
            return None;
        }
        let tab = match &listed["tab"] {
            Value::String(tab) => tab.parse().ok()?,
            Value::Number(tab) => u32::try_from(tab.as_u64()?).ok()?,
            _ => return None,
        };
        Some(Lent { tab, pane: listed["paneId"].as_str()?.to_owned(), title: listed["title"].as_str().unwrap_or_default().to_owned(), running: listed["running"] == true })
    }

    fn name(&self) -> &str {
        if self.title.is_empty() { "Terminal" } else { self.title.as_str() }
    }
}

/// Wings listed the terminals lent to this chat. One just lent comes to the front; one that went takes its place with it.
pub fn heard(c: &mut Chat, lent: Vec<Lent>) {
    let fresh = lent.iter().rev().find(|terminal| !c.lent.iter().any(|was| was.tab == terminal.tab)).map(|terminal| terminal.tab);
    c.lent = lent;
    if let Some(tab) = fresh {
        show(c, tab);
    }
    let kept = |c: &Chat, tab: u32| c.lent.iter().any(|lent| lent.tab == tab);
    if c.full.is_some_and(|tab| !kept(c, tab)) {
        c.full = None;
    }
    if let Some(Pane::Terminal(tab)) = c.pane
        && !kept(c, tab)
    {
        c.pane = None;
    }
}

/// A pick of the project's tab `tab` from the title's menu or the rail: Wings brings it to the front, or in the Chat view
/// lends a terminal to this chat, which then shows it.
pub fn pick(tab: &str) {
    let asked = host::show_project_tab(tab);
    let id = tab.parse::<u32>().ok();
    task::spawn(async move {
        if let (Ok(reply), Some(id)) = (asked.await, id)
            && reply["docked"] == true
        {
            chat::with(|c| show(c, id));
        }
    });
}

/// The lent terminal `tab` comes to the front: in the dock, or full screen where the page has no room for the dock or one
/// already is.
pub(crate) fn show(c: &mut Chat, tab: u32) {
    if c.full.is_some() || c.pane_narrow == Some(true) {
        c.full = Some(tab);
        if c.pane == Some(Pane::Terminal(tab)) {
            c.pane = None;
        }
    } else {
        c.pane = Some(Pane::Terminal(tab));
        c.dock_front = Some(tab);
    }
    c.live_came = false;
    c.usage_open = false;
}

/// Whether `pane` is one of the dock's: a lent terminal or Claude's browser.
pub fn is_dock(pane: Pane) -> bool {
    matches!(pane, Pane::Terminal(_) | Pane::Tab(_))
}

/// What the dock holds, in its tabs' order: the lent terminals, then Claude's browser tabs that aren't in a tab of their own.
pub fn items(c: &Chat) -> Vec<Pane> {
    let terminals = c.lent.iter().map(|lent| Pane::Terminal(lent.tab));
    terminals.chain(crate::browsing::tabs(c).filter(|tab| !tab.own).map(|tab| Pane::Tab(tab.id))).collect()
}

/// The terminal shown full screen: the one you asked for, or the dock's terminal in a page with no room beside the chat.
pub fn full_screen(c: &Chat) -> Option<&Lent> {
    let tab = c.full.or_else(|| match pane::open(c) {
        Some(Pane::Terminal(tab)) if pane::replaces_chat(c) => Some(tab),
        _ => None,
    })?;
    c.lent.iter().find(|lent| lent.tab == tab)
}

/// Full screen: the terminal takes the conversation's place.
fn go_full(tab: u32) {
    chat::with(|c| {
        c.full = Some(tab);
        if c.pane == Some(Pane::Terminal(tab)) {
            c.pane = None;
        }
    });
}

/// Back to the chat from full screen: the terminal goes back in the dock, where the page has room for it.
fn back(tab: u32) {
    chat::with(|c| {
        c.full = None;
        if c.pane_narrow == Some(true) {
            if c.pane == Some(Pane::Terminal(tab)) {
                c.pane = None;
            }
        } else {
            c.pane = Some(Pane::Terminal(tab));
            c.dock_front = Some(tab);
        }
    });
}

/// Gives the terminal back to its tab, where it goes on running; the dock shows what else it holds.
fn give_back(tab: u32) {
    drop(host::undock_project_tab(&tab.to_string()));
    chat::with(|c| {
        if c.full == Some(tab) {
            c.full = None;
        }
        if c.pane == Some(Pane::Terminal(tab)) {
            c.pane = items(c).into_iter().find(|item| *item != Pane::Terminal(tab));
        }
    });
}

/// The header's dock button: shows the dock on the terminal it last showed, or hides it.
fn toggle() {
    chat::with(|c| {
        if pane::open(c).is_some_and(is_dock) {
            c.pane = None;
            return;
        }
        let tab = c.dock_front.filter(|tab| c.lent.iter().any(|lent| lent.tab == *tab)).or_else(|| c.lent.last().map(|lent| lent.tab));
        if let Some(tab) = tab {
            show(c, tab);
        }
    });
}

/// The header's button for the dock while it holds a lent terminal: lit while the dock shows, with a dot while one runs.
pub fn header_button(c: &Chat, tight: bool) -> Option<Node> {
    if c.lent.is_empty() {
        return None;
    }
    let mut face = vec![icon(24, 2.0, &icons::SQUARE_TERMINAL).prop("size", 14)];
    if !tight {
        face.push(text("Terminals").prop("size", "small").prop("weight", "medium"));
    }
    if c.lent.len() > 1 {
        face.push(text(c.lent.len().to_string()).prop("size", "small").prop("tone", "muted"));
    }
    if c.lent.iter().any(|lent| lent.running) {
        face.push(Node::new("Dot").prop("tone", "info"));
    }
    let lit = pane::open(c).is_some_and(is_dock);
    let title = if lit { "Hide the dock beside the chat" } else { "Show your terminals beside the chat" };
    Some(
        button("", if lit { "secondary" } else { "ghost" }, false, toggle)
            .prop("size", "sm")
            .prop("label", "Terminals")
            .prop("title", title)
            .child(row().prop("gap", "s").prop("align", "center").children(face))
            .key("pane-dock"),
    )
}

/// A lent terminal in the pane: its title, and the terminal in all the room under the head.
pub fn body(c: &Chat, tab: u32) -> (String, String, Vec<Node>, Option<Node>) {
    let Some(lent) = c.lent.iter().find(|lent| lent.tab == tab) else {
        return ("Terminal".to_owned(), String::new(), Vec::new(), None);
    };
    let said = if lent.running { "Running · your terminal" } else { "Your terminal" };
    (lent.name().to_owned(), said.to_owned(), vec![terminal(lent)], None)
}

/// The terminal itself, filling what it is in: in the pane, or full screen in the conversation's place. Wings draws a lent
/// one bare, so the head over it has its buttons.
pub fn terminal(lent: &Lent) -> Node {
    Node::new("Terminal").prop("pane", lent.pane.as_str()).prop("fill", true).key(format!("lent-{}", lent.tab))
}

/// The dock's tabs, one for each thing it holds, the one in front lit: only while it holds more than one and shows one.
pub fn tabs(c: &Chat) -> Option<Node> {
    let front = pane::open(c).filter(|pane| is_dock(*pane))?;
    let items = items(c);
    if items.len() < 2 {
        return None;
    }
    let tabs = items.into_iter().filter_map(|item| {
        let (glyph, name, dot, key): (&[&str], String, Option<Node>, String) = match item {
            Pane::Terminal(tab) => {
                let lent = c.lent.iter().find(|lent| lent.tab == tab)?;
                (&icons::SQUARE_TERMINAL, lent.name().to_owned(), lent.running.then(|| Node::new("Dot").prop("tone", "info")), format!("dock-tab-terminal-{tab}"))
            }
            Pane::Tab(id) => {
                let opened = c.opened.iter().find(|tab| tab.id == id)?;
                let name = if opened.title.is_empty() { "Browser".to_owned() } else { opened.title.clone() };
                (&crate::browsing::GLOBE, name, None, format!("dock-tab-browser-{id}"))
            }
            _ => return None,
        };
        let lit = item == front;
        let face = row().prop("gap", "s").prop("align", "center").child(icon(24, 2.0, glyph).prop("size", 14)).child(text(name.as_str()).prop("size", "small").prop("weight", "medium").prop("truncate", true)).maybe(dot);
        Some(button("", if lit { "secondary" } else { "ghost" }, false, move || pane::show(item)).prop("size", "sm").prop("label", name.as_str()).prop("title", name.as_str()).prop("pressed", lit).child(face).key(key))
    });
    Some(row().prop("gap", "xs").prop("align", "center").prop("grow", true).prop("scroll", true).children(tabs).key("dock-tabs"))
}

/// The pane's head buttons for a lent terminal in front: Full screen, and giving it back to its tab.
pub fn head_buttons(c: &Chat, pane: Pane) -> Vec<Node> {
    let Pane::Terminal(tab) = pane else {
        return Vec::new();
    };
    if !c.lent.iter().any(|lent| lent.tab == tab) {
        return Vec::new();
    }
    vec![
        icon_button("Full screen", &EXPAND, move || go_full(tab)).tooltip("Full screen, in the conversation's place").key("dock-full"),
        icon_button("Give back", &icons::EXTERNAL_LINK, move || give_back(tab)).tooltip("Give it back: it goes on running in its own tab").key("dock-give-back"),
    ]
}

/// The header while a terminal is full screen: a breadcrumb of the chat's title, which goes back to the chat, and the
/// terminal's; then putting it back beside the chat, where the page has room, and giving it back.
pub fn header(c: &Chat, lent: &Lent, chat_name: &str, menu: Node) -> Node {
    let tab = lent.tab;
    let crumb = button("", "outline", false, move || back(tab))
        .prop("size", "sm")
        .prop("label", format!("Back to {chat_name}"))
        .prop("title", "Back to the chat")
        .child(row().prop("gap", "s").prop("align", "center").child(icon(24, 2.0, &icons::CHEVRON_LEFT).prop("size", 14)).child(text(chat_name).prop("weight", "strong").prop("truncate", true)))
        .key("crumb-chat");
    let here = row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(icon(24, 2.0, &icons::SQUARE_TERMINAL).prop("size", 14))
        .child(text(lent.name()).prop("weight", "strong").prop("truncate", true).prop("title", lent.name()))
        .maybe(lent.running.then(|| Node::new("Dot").prop("tone", "info")))
        .key("crumb-terminal");
    let title = row()
        .prop("gap", "s")
        .prop("align", "center")
        .prop("grow", true)
        .child(Node::new("Dot").prop("state", c.agent.as_ref().map_or("idle", |agent| agent.0.as_str())))
        .child(crumb)
        .child(icon(24, 2.0, &icons::CHEVRON_RIGHT).prop("size", 14).prop("tone", "muted"))
        .child(here);
    let beside = (c.pane_narrow != Some(true)).then(|| {
        button("", "ghost", false, move || back(tab))
            .prop("size", "sm")
            .prop("label", "Beside the chat")
            .prop("title", "Put it back beside the chat")
            .child(row().prop("gap", "s").prop("align", "center").child(icon(24, 2.0, &BESIDE).prop("size", 14)).child(text("Beside the chat").prop("size", "small").prop("weight", "medium")))
            .key("crumb-beside")
    });
    let actions = row()
        .prop("gap", "xs")
        .prop("align", "center")
        .maybe(beside)
        .child(icon_button("Give back", &icons::EXTERNAL_LINK, move || give_back(tab)).tooltip("Give it back: it goes on running in its own tab").key("crumb-give-back"))
        .child(menu);
    Node::new("Bar").prop("variant", "slim").child(row().prop("gap", "m").prop("align", "center").child(title).child(actions))
}

#[cfg(test)]
mod tests;
