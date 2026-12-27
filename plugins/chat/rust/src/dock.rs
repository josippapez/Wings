//! The project's terminals docked in the chat. Every terminal is a tab of the project. In the Chat view, one picked from the
//! title's menu, or Wings' tabs rail, is lent to this page (`host::show_project_tab` answers `{"docked":true}`), and one Claude
//! opens with Wings' `open_pane` is lent to it from the start (`agent`); Wings lists them with `lent`
//! (`host::on_terminals`). Each shows in the pane beside the chat, where Claude's browser does (`Pane::Terminal`), the
//! pane's head holding a tab for each thing the dock has; or full screen in the conversation's place, under a breadcrumb
//! back to the chat, which is where one you picked opens when the page has no room beside the chat. Its close button ends
//! it (`host::close_project_tab`). Claude's browser tab, any other tab opened for the chat (an issue from the sidebar) and the
//! code review (`findings_view.rs`) show in the same pane, with the same head, tabs, full screen and close.

use serde_json::Value;
use wings_plugin::{
    host, task,
    ui::{Node, button, icon, icon_button, icon_named, icons, row, tab_view, text},
};

use crate::{
    chat::{self, Chat},
    pane::{self, Pane},
};

/// Lucide's `file`, on a tab whose view names no icon.
const PAGE: [&str; 2] = ["M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7z", "M14 2v4a2 2 0 0 0 2 2h4"];

/// Lucide's `expand`, on Full screen.
const EXPAND: [&str; 8] = ["m15 15 6 6", "m15 9 6-6", "M21 16v5h-5", "M21 8V3h-5", "M3 16v5h5", "m3 21 6-6", "M3 8V3h5", "M9 9 3 3"];
/// Lucide's `panel-right-open`, on the button that puts a full-screen terminal back beside the chat.
const BESIDE: [&str; 3] = ["M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z", "M15 3v18", "m10 15-3-3 3-3"];

/// A terminal tab of the project lent to this chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lent {
    /// Its tab's id, which `host::close_project_tab` takes.
    pub tab: u32,
    /// The pane a `Terminal` node draws.
    pub pane: String,
    pub title: String,
    pub running: bool,
    /// Whether Claude opened it, for this chat.
    pub agent: bool,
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
        Some(Lent { tab, pane: listed["paneId"].as_str()?.to_owned(), title: listed["title"].as_str().unwrap_or_default().to_owned(), running: listed["running"] == true, agent: listed["agent"] == true })
    }

    fn name(&self) -> &str {
        if self.title.is_empty() { "Terminal" } else { self.title.as_str() }
    }
}

/// Wings listed the terminals lent to this chat. One you just lent comes to the front; one Claude just opened comes to the
/// front only beside the chat, where the page has room for it and you aren't looking at another pane, and otherwise waits
/// behind the header's Terminals button. One that went takes its place with it.
pub fn heard(c: &mut Chat, lent: Vec<Lent>) {
    let fresh = lent.iter().rev().find(|terminal| !c.lent.iter().any(|was| was.tab == terminal.tab)).map(|terminal| (terminal.tab, terminal.agent));
    c.lent = lent;
    match fresh {
        Some((tab, false)) => show(c, tab),
        Some((tab, true)) if c.pane_narrow == Some(false) && c.full.is_none() && c.pane.is_none_or(|pane| is_dock(pane)) => {
            c.pane = Some(Pane::Terminal(tab));
            c.dock_front = Some(tab);
        }
        _ => {}
    }
    let kept = |c: &Chat, tab: u32| c.lent.iter().any(|lent| lent.tab == tab);
    if let Some(Pane::Terminal(tab)) = c.full
        && !kept(c, tab)
    {
        c.full = None;
    }
    if let Some(Pane::Terminal(tab)) = c.pane
        && !kept(c, tab)
    {
        c.pane = None;
    }
}

/// A pick of the project's tab `tab` from the title's menu: Wings brings it to the front, or in the Chat view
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
    show_item(c, Pane::Terminal(tab));
}

/// `show` for any dock item.
pub(crate) fn show_item(c: &mut Chat, item: Pane) {
    if c.full.is_some() || c.pane_narrow == Some(true) {
        c.full = Some(item);
        if c.pane == Some(item) {
            c.pane = None;
        }
    } else {
        c.pane = Some(item);
        if let Pane::Terminal(tab) = item {
            c.dock_front = Some(tab);
        }
    }
    c.usage_open = false;
}

/// Whether `pane` is one of the dock's: a lent terminal, a tab opened for the chat, or the code review.
pub fn is_dock(pane: Pane) -> bool {
    matches!(pane, Pane::Terminal(_) | Pane::Tab(_) | Pane::Review)
}

/// What the dock holds, in its tabs' order: the lent terminals, then the tabs opened for the chat that aren't in a tab of their
/// own, then the code review.
pub fn items(c: &Chat) -> Vec<Pane> {
    let terminals = c.lent.iter().map(|lent| Pane::Terminal(lent.tab));
    let review = pane::has(c, Pane::Review).then_some(Pane::Review);
    terminals.chain(c.opened.iter().filter(|tab| !tab.own).map(|tab| Pane::Tab(tab.id))).chain(review).collect()
}

/// What the dock shows full screen: the one you asked for, or the dock's item in a page with no room beside the chat.
pub fn full_screen(c: &Chat) -> Option<Pane> {
    let item = c.full.or_else(|| pane::open(c).filter(|pane| is_dock(*pane) && pane::replaces_chat(c)))?;
    items(c).contains(&item).then_some(item)
}

/// A dock item in the conversation's place, filling it.
pub fn full_body(c: &Chat, item: Pane) -> Option<Node> {
    match item {
        Pane::Terminal(tab) => c.lent.iter().find(|lent| lent.tab == tab).map(terminal),
        Pane::Tab(id) => Some(tab_view(&id.to_string()).prop("fill", true)),
        Pane::Review => Some(crate::findings_view::full_body(c)),
        _ => None,
    }
}

/// Full screen: the item takes the conversation's place.
fn go_full(item: Pane) {
    chat::with(|c| {
        c.full = Some(item);
        if c.pane == Some(item) {
            c.pane = None;
        }
    });
}

/// Back to the chat from full screen: the item goes back in the dock, where the page has room for it.
fn back(item: Pane) {
    chat::with(|c| {
        c.full = None;
        if c.pane_narrow == Some(true) {
            if c.pane == Some(item) {
                c.pane = None;
            }
        } else {
            c.pane = Some(item);
            if let Pane::Terminal(tab) = item {
                c.dock_front = Some(tab);
            }
        }
    });
}

/// The tab of a dock item, which `host::close_project_tab` takes: a terminal's, or Claude's browser tab.
fn tab_of(item: Pane) -> Option<u32> {
    match item {
        Pane::Terminal(tab) | Pane::Tab(tab) => Some(tab),
        _ => None,
    }
}

/// Takes the item out of the pane, and leaves it open: the Browser's own Close. The dock shows what else it holds.
pub(crate) fn put_away(c: &mut Chat, item: Pane) {
    if c.full == Some(item) {
        c.full = None;
    }
    if c.pane == Some(item) {
        c.pane = items(c).into_iter().find(|other| *other != item);
    }
}

/// Whether `item` is the Browser, whose page has the buttons that expand it and put it away.
pub(crate) fn is_browser(c: &Chat, item: Pane) -> bool {
    matches!(item, Pane::Tab(id) if c.opened.iter().any(|tab| tab.id == id && tab.is_browser() && !tab.own))
}

/// Closes the item's tab for good, a terminal with what runs in it; the dock shows what else it holds.
fn close(item: Pane) {
    if let Some(tab) = tab_of(item) {
        drop(host::close_project_tab(&tab.to_string()));
    }
    chat::with(|c| {
        if item == Pane::Review {
            c.findings_call = None;
        }
        put_away(c, item);
    });
}

/// A dock item's one close button: it closes the item for good.
pub(crate) fn close_button(item: Pane, key: &str) -> Node {
    let tip = match item {
        Pane::Tab(_) => "Close the tab",
        Pane::Review => "Close the code review",
        _ => "Close the terminal: ends what runs in it",
    };
    icon_button("Close", &icons::CLOSE, move || close(item)).tooltip(tip).key(key)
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
    let title = if lit { "Hide the dock beside the chat" } else { "Show the terminals beside the chat" };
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
    let agent = crate::link::agent_name(c.provider.as_deref());
    let said = match (lent.running, lent.agent) {
        (true, true) => format!("Running · {agent}'s terminal"),
        (false, true) => format!("{agent}'s terminal"),
        (true, false) => "Running · your terminal".to_owned(),
        (false, false) => "Your terminal".to_owned(),
    };
    (lent.name().to_owned(), said, vec![terminal(lent)], None)
}

/// The terminal itself, filling what it is in: in the pane, or full screen in the conversation's place. Wings draws a lent
/// one bare, so the head over it has its buttons.
pub fn terminal(lent: &Lent) -> Node {
    Node::new("Terminal").prop("pane", lent.pane.as_str()).prop("fill", true).key(format!("lent-{}", lent.tab))
}

/// A dock item's icon, name and dot: a terminal's, with a dot while it runs, Claude's browser tab's, another opened tab's or the
/// code review's.
fn face_of(c: &Chat, item: Pane) -> Option<(Node, String, Option<Node>)> {
    let glyph = |paths: &[&str]| icon(24, 2.0, paths).prop("size", 14);
    match item {
        Pane::Terminal(tab) => {
            let lent = c.lent.iter().find(|lent| lent.tab == tab)?;
            Some((glyph(&icons::SQUARE_TERMINAL), lent.name().to_owned(), lent.running.then(|| Node::new("Dot").prop("tone", "info"))))
        }
        Pane::Tab(id) => {
            let opened = c.opened.iter().find(|tab| tab.id == id)?;
            if opened.is_browser() {
                let name = if opened.title.is_empty() { "Browser".to_owned() } else { opened.title.clone() };
                return Some((glyph(&crate::browsing::GLOBE), name, None));
            }
            let name = if opened.title.is_empty() { opened.kind.clone() } else { opened.title.clone() };
            let mark = if opened.icon.is_empty() { glyph(&PAGE) } else { icon_named(&opened.icon, 14) };
            Some((mark, name, None))
        }
        Pane::Review => Some((glyph(&crate::pane::DIFF), "Code review".to_owned(), None)),
        _ => None,
    }
}

/// The dock's tabs, one for each thing it holds, the one in front lit: only while it holds more than one and shows one.
pub fn tabs(c: &Chat) -> Option<Node> {
    let front = pane::open(c).filter(|pane| is_dock(*pane))?;
    let items = items(c);
    if items.len() < 2 {
        return None;
    }
    let tabs = items.into_iter().filter_map(|item| {
        let (glyph, name, dot) = face_of(c, item)?;
        let key = match item {
            Pane::Tab(id) if c.opened.iter().any(|tab| tab.id == id && tab.is_browser()) => format!("dock-tab-browser-{id}"),
            Pane::Tab(id) => format!("dock-tab-opened-{id}"),
            Pane::Review => "dock-tab-review".to_owned(),
            _ => format!("dock-tab-terminal-{}", tab_of(item)?),
        };
        let lit = item == front;
        let face = row().prop("gap", "s").prop("align", "center").child(glyph).child(text(name.as_str()).prop("size", "small").prop("weight", "medium").prop("truncate", true)).maybe(dot);
        Some(button("", if lit { "secondary" } else { "ghost" }, false, move || pane::show(item)).prop("size", "sm").prop("label", name.as_str()).prop("title", name.as_str()).prop("pressed", lit).child(face).key(key))
    });
    Some(row().prop("gap", "xs").prop("align", "center").prop("grow", true).prop("scroll", true).children(tabs).key("dock-tabs"))
}

/// The pane's head buttons for a dock item in front: Full screen. Its close button is the pane's own (`pane::panel`). The Browser
/// has neither: they are on its own strip of tabs.
pub fn head_buttons(c: &Chat, pane: Pane) -> Vec<Node> {
    if !items(c).contains(&pane) || is_browser(c, pane) {
        return Vec::new();
    }
    vec![icon_button("Full screen", &EXPAND, move || go_full(pane)).tooltip("Full screen, in the conversation's place").key("dock-full")]
}

/// The header while a dock item is full screen: a breadcrumb of the chat's title, which goes back to the chat, and the
/// item's; then putting it back beside the chat, where the page has room, and closing it.
pub fn header(c: &Chat, item: Pane, chat_name: &str, menu: Node) -> Node {
    let (glyph, name, dot) = face_of(c, item).unwrap_or_else(|| (icon(24, 2.0, &icons::SQUARE_TERMINAL).prop("size", 14), "Terminal".to_owned(), None));
    let crumb = button("", "outline", false, move || back(item))
        .prop("size", "sm")
        .prop("label", format!("Back to {chat_name}"))
        .prop("title", "Back to the chat")
        .child(row().prop("gap", "s").prop("align", "center").child(icon(24, 2.0, &icons::CHEVRON_LEFT).prop("size", 14)).child(text(chat_name).prop("weight", "strong").prop("truncate", true)))
        .key("crumb-chat");
    let here = row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(glyph)
        .child(text(name.as_str()).prop("weight", "strong").prop("truncate", true).prop("title", name.as_str()))
        .maybe(dot)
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
        button("", "ghost", false, move || back(item))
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
        // The Browser has a Close of its own on its strip of tabs.
        .maybe((!is_browser(c, item)).then(|| close_button(item, "crumb-close")))
        .child(menu);
    Node::new("Bar").prop("variant", "slim").child(row().prop("gap", "m").prop("align", "center").child(title).child(actions))
}

#[cfg(test)]
mod tests;
