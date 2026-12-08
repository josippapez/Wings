//! The rail of the project's tabs down the chat's left edge (`prefs::tabs_rail`, off by default): a button for each tab,
//! with its agent's status or a dot while its terminal runs something, and a + for a new chat or terminal at its foot.
//! A press brings that tab to the front (`host::show_project_tab`), and a terminal beside the chat (`dock::pick`).

use crate::chat::{self, Chat};
use crate::project_tabs::{Kind, ProjectTab};
use wings_plugin::ui::{Node, icon, icons, row, slot, stack};
use wings_plugin::{host, task};

/// How wide the rail is: a status mark, an icon button and as much room after it, so the button sits in the middle.
pub(crate) const WIDTH: u32 = 2 * MARK + 28;
/// The room either side of a tab's button, the status dot's on the left: the app's 10-point dot, 4 points in from the edge.
const MARK: u32 = 14;
/// Narrower than this the rail is left out, so the chat keeps its least column (480) with its gutters beside the rail.
pub(crate) const BELOW: u32 = WIDTH + 480 + 2 * 14;

/// Lucide's `message-square-text`, for a chat.
const CHAT: [&str; 4] = ["M22 17a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 21.286V5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2z", "M7 11h10", "M7 15h6", "M7 7h8"];
/// Lucide's `app-window`, for a page whose view names no icon the rail knows.
const PAGE: [&str; 4] = ["M4 4h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2z", "M10 4v4", "M2 8h20", "M6 4v4"];
const GLOBE: [&str; 3] = ["M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0", "M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20", "M2 12h20"];
const GIT_COMPARE: [&str; 6] = ["M2 6a3 3 0 1 0 6 0a3 3 0 1 0-6 0", "M12 6h5a2 2 0 0 1 2 2v7", "m15 9-3-3 3-3", "M16 18a3 3 0 1 0 6 0a3 3 0 1 0-6 0", "M12 18H7a2 2 0 0 1-2-2V9", "m9 15 3 3-3 3"];
const GIT_GRAPH: [&str; 6] = ["M2 6a3 3 0 1 0 6 0a3 3 0 1 0-6 0", "M5 9v6", "M2 18a3 3 0 1 0 6 0a3 3 0 1 0-6 0", "M12 3v18", "M16 6a3 3 0 1 0 6 0a3 3 0 1 0-6 0", "M16 15.7A9 9 0 0 0 19 9"];
const TODO: [&str; 5] = ["M13 5h8", "M13 12h8", "M13 19h8", "m3 17 2 2 4-4", "M4 4h4a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1z"];
const SCROLL: [&str; 4] = ["M15 12h-5", "M15 8h-5", "M19 17V5a2 2 0 0 0-2-2H4", "M8 21h12a2 2 0 0 0 2-2v-1a1 1 0 0 0-1-1H11a1 1 0 0 0-1 1v1a2 2 0 1 1-4 0V5a2 2 0 1 0-4 0v2a1 1 0 0 0 1 1h3"];
const GAUGE: [&str; 2] = ["m12 14 4-4", "M3.34 19a10 10 0 1 1 17.32 0"];

/// The picture of a tab: a chat's, a terminal's (a panel's for one docked beside this chat), else its view's icon where the
/// rail knows it, else a window.
pub(crate) fn glyph(tab: &ProjectTab) -> &'static [&'static str] {
    match tab.kind {
        Kind::Chat => &CHAT,
        Kind::Terminal if tab.docked => &icons::PANEL_RIGHT,
        Kind::Terminal => &icons::SQUARE_TERMINAL,
        Kind::Page => match tab.icon.as_deref() {
            Some("message") => &CHAT,
            Some("terminal") => &icons::SQUARE_TERMINAL,
            Some("globe") => &GLOBE,
            Some("git-compare") => &GIT_COMPARE,
            Some("git-graph") => &GIT_GRAPH,
            Some("todo") => &TODO,
            Some("scroll") => &SCROLL,
            Some("gauge") => &GAUGE,
            _ => &PAGE,
        },
    }
}

/// What the tab's hover says: its title, what its agent is doing and what its terminal runs.
fn said(tab: &ProjectTab) -> String {
    let mut said = if tab.title.is_empty() { "Untitled tab".to_owned() } else { tab.title.clone() };
    if tab.blocked() {
        said.push_str(" · needs you");
    } else if tab.working() {
        said.push_str(" · working");
    }
    if !tab.running.is_empty() {
        said.push_str(&format!(" · running {}", tab.running.join(", ")));
    }
    if tab.current {
        said.push_str(" · this chat");
    }
    if tab.docked {
        said.push_str(" · beside this chat");
    }
    said
}

/// A tab's dot: its agent's status dot while it works or waits on you, else a quiet dot while its terminal runs something.
pub(crate) fn dot(tab: &ProjectTab) -> Option<Node> {
    if tab.working() || tab.blocked() {
        Some(Node::new("Dot").prop("state", tab.state.as_deref().unwrap_or("idle")))
    } else if !tab.running.is_empty() {
        Some(Node::new("Dot").prop("tone", "info"))
    } else {
        None
    }
}

/// The mark before a tab's button: its `dot` (a working one turns in the window's layer), else room for one so the
/// buttons line up.
fn mark(tab: &ProjectTab) -> Node {
    let dot = dot(tab);
    stack().prop("width", MARK).children(dot.map(|dot| row().prop("gap", "none").prop("align", "center").child(stack().prop("width", 4)).child(dot)))
}

fn item(tab: &ProjectTab) -> Node {
    let said = said(tab);
    let id = tab.tab.clone();
    let button = Node::new("Button")
        .prop("variant", if tab.current { "secondary" } else { "ghost" })
        .prop("size", "icon-sm")
        .prop("label", said.as_str())
        .prop("title", said.as_str())
        .prop("pressed", tab.current)
        .on("onClick", move |_| crate::dock::pick(&id))
        .child(icon(24, 2.0, glyph(tab)).prop("size", 16));
    row().prop("gap", "none").prop("align", "center").prop("justify", "center").child(mark(tab)).child(button).child(stack().prop("width", MARK)).key(format!("tab-{}", tab.tab))
}

/// A new terminal at the chat's folder.
pub(crate) fn new_terminal() {
    let cwd = chat::with(|c| c.cwd.clone());
    task::spawn(async move {
        let _ = host::open_pane(&cwd).await;
    });
}

/// The + at the rail's foot: a menu of a new chat and a new terminal.
fn new_menu() -> Node {
    let trigger = Node::new("Button").prop("variant", "ghost").prop("size", "icon-sm").prop("label", "New chat or terminal").prop("title", "New chat or terminal").child(icon(24, 2.0, &icons::PLUS).prop("size", 16));
    let item = |label: &str, paths: &'static [&'static str], on_click: fn()| Node::new("Button").key(label).text(label).on("onClick", move |_| on_click()).child(icon(24, 2.0, paths).prop("size", 16));
    let menu = Node::new("Menu").child(trigger).child(item("New chat", &CHAT, chat::new_chat)).child(item("New terminal", &icons::SQUARE_TERMINAL, new_terminal));
    row().prop("justify", "center").child(menu).key("tabs-new")
}

/// The rail: the tabs at the top, the + at the foot.
fn rail(c: &Chat) -> Node {
    let tabs = stack().prop("gap", "xs").prop("grow", true).prop("pt", 6).children(c.project_tabs.iter().map(item));
    stack().prop("fill", true).prop("gap", "none").child(tabs).child(stack().prop("pt", 6).child(new_menu())).key("tabs-rail")
}

/// `main` with the rail beside it on the left while the setting is on, and `main` itself while it is off. The rail goes in
/// a narrow tab, where the chat's column would be squeezed.
pub(crate) fn beside(c: &Chat, main: Node) -> Node {
    if !c.tabs_rail {
        return main;
    }
    Node::new("Split")
        .prop("defaultSize", WIDTH)
        .prop("collapseBelow", BELOW)
        .child(slot("start", rail(c)))
        .child(slot("end", main))
        .key("tabs-rail-split")
}

#[cfg(test)]
mod tests;
