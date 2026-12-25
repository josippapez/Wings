//! The chat's title in its header opens a menu of the project's tabs (`project_tabs`), with a field to search them: the
//! chats, terminals and pages under their headings, each with its icon and the rail's dot, this chat checked and every
//! other with an X that closes it. Then a new chat, a new terminal, and "Search everything", which takes what was typed
//! to Wings' palette. A dot beside the title says another tab of the project runs something or works, and a warning one
//! that one waits on you.

use crate::chat::{self, Chat};
use crate::project_tabs::{Kind, ProjectTab};
use crate::tab_face::{dot, glyph, new_terminal};
use wings_plugin::host;
use wings_plugin::ui::{Node, icon, icons, menu_heading, menu_pick, menu_separator, search_menu_views, text};

/// What the title's dot says of the project's other tabs: one waits on you, which wins, or one runs or works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Busy {
    Blocked,
    Running,
}

pub(crate) fn busy(tabs: &[ProjectTab]) -> Option<Busy> {
    let others = || tabs.iter().filter(|tab| !tab.current);
    if others().any(ProjectTab::blocked) {
        Some(Busy::Blocked)
    } else if others().any(|tab| tab.working() || !tab.running.is_empty()) {
        Some(Busy::Running)
    } else {
        None
    }
}

/// The dot beside the title, still (it changes only when the list does): the plain one for a tab at work, a warning one
/// for a tab that waits on you.
fn busy_dot(busy: Busy) -> Node {
    let dot = Node::new("Dot").key("title-busy");
    match busy {
        Busy::Blocked => dot.prop("tone", "warn"),
        Busy::Running => dot,
    }
}

/// A tab's row: its icon, its title and its dot, this chat's checked. A pick brings it to the front, a terminal beside the
/// chat; any other tab's X closes it.
fn row(tab: &ProjectTab) -> Node {
    let id = tab.tab.clone();
    let title = if tab.title.is_empty() { "Untitled tab" } else { tab.title.as_str() };
    let item = menu_pick(title, false, move |_| crate::dock::pick(&id))
        .key(format!("title-tab-{}", tab.tab))
        .prop("pressed", tab.current)
        .child(icon(24, 2.0, glyph(tab)).prop("size", 16))
        .maybe(dot(tab));
    if tab.current {
        return item;
    }
    let id = tab.tab.clone();
    item.on("onClose", move |_| drop(host::close_project_tab(&id)))
}

/// The view of the menu `New…` opens, and the one that shows while something is typed (`ui::search_menu_views`).
const NEW: &str = "new";
const FOUND: &str = "search";

/// The agents a new chat can start with: each one Wings lists as installed, none while it hasn't listed them, when one new
/// chat starts with the agent last used.
fn agents() -> Vec<&'static crate::agents::Known> {
    crate::agents::KNOWN.iter().filter(|known| crate::link::installed(known.provider)).collect()
}

fn plus() -> Node {
    icon(24, 2.0, &icons::PLUS).prop("size", 16)
}

/// What a new tab can be, as rows under the group each has: a chat for each agent and a terminal beside the chat. `label`
/// writes an agent's row from its name and `terminal` is the terminal's, and the rows carry `view`'s name and `key`'s prefix.
/// A project's chat offers one more project chat in place of the agents: a project chat runs Claude Code.
fn actions(view: &str, key: &str, label: impl Fn(&str) -> String, terminal: &str, project: bool) -> Vec<(&'static str, Node)> {
    let mark = |provider: &str| crate::agents::mark(provider, 16);
    let mut rows = Vec::new();
    let installed = if project { Vec::new() } else { agents() };
    if project {
        rows.push(("Chat", menu_pick("New project chat", false, |_| chat::new_chat()).key(format!("{key}-chat")).prop("view", view).child(plus())));
    } else if installed.is_empty() {
        rows.push(("Chat", menu_pick("New chat", false, |_| chat::new_chat()).key(format!("{key}-chat")).prop("view", view).child(plus())));
    }
    for known in installed {
        let provider = known.provider;
        rows.push((
            "Chat",
            menu_pick(label(known.name), false, move |_| chat::new_chat_with(Some(provider))).key(format!("{key}-chat-{provider}")).prop("view", view).child(mark(provider)),
        ));
    }
    rows.push(("Beside the chat", menu_pick(terminal, false, |_| new_terminal()).key(format!("{key}-terminal")).prop("view", view).child(icon(24, 2.0, &icons::SQUARE_TERMINAL).prop("size", 16))));
    rows
}

/// "Search everything", which takes what was typed to Wings' palette.
fn search_everything(view: &str, key: &str, windows: bool) -> Node {
    menu_pick(if windows { "Search everything Ctrl+Shift+K" } else { "Search everything ⌘K" }, true, |query| drop(host::open_palette(Some(query).filter(|query| !query.trim().is_empty()))))
        .key(key)
        .prop("view", view)
        .child(icon(24, 2.0, &icons::SEARCH).prop("size", 16))
}

/// The menu's rows. The first view: every open tab under "Open here", in the order of Chats, Terminals and Pages, then under
/// a line "New…", which opens the second view. The second: a chat for each agent under "Chat", then a terminal under "Beside
/// the chat", and "Search everything". While something is typed in the first, the new tabs that match show under "New", and
/// "Search everything" last, so a tab opens without going into the second.
fn items(tabs: &[ProjectTab], project: bool, windows: bool) -> Vec<Node> {
    let mut items = Vec::new();
    let open: Vec<Node> = [Kind::Chat, Kind::Terminal, Kind::Page].into_iter().flat_map(|kind| tabs.iter().filter(move |tab| tab.kind == kind)).map(row).collect();
    if !open.is_empty() {
        items.push(menu_heading(format!("Open here · {}", open.len())).key("title-heading-open"));
        items.extend(open);
        items.push(menu_separator().key("title-separator"));
    }
    items.push(menu_pick("New…", false, |_| {}).key("title-new").prop("opens", NEW).child(plus()));
    items.push(menu_heading("New").key("title-heading-found").prop("view", FOUND));
    items.extend(actions(FOUND, "title-found", |name| format!("New {name} chat"), "New terminal", project).into_iter().map(|(_, node)| node));
    items.push(search_everything(FOUND, "title-found-search-everything", windows));
    let mut group = "";
    for (heading, node) in actions(NEW, "title-new", str::to_owned, "Terminal", project) {
        if heading != group {
            group = heading;
            items.push(menu_heading(heading).key(format!("title-new-heading-{heading}")).prop("view", NEW));
        }
        items.push(node);
    }
    items.push(menu_separator().key("title-new-separator").prop("view", NEW));
    items.push(search_everything(NEW, "title-new-search-everything", windows));
    items
}

/// The title: its name and a chevron, with the dot of the project's other tabs, as the button of the menu of tabs, drawn as a
/// chip so it reads as one. It takes the room the header leaves it and cuts its name short in less.
pub(crate) fn title(c: &Chat, name: &str, hover: &str) -> Node {
    let busy = busy(&c.project_tabs);
    let said = match busy {
        Some(Busy::Blocked) => format!("{hover}\nAnother tab needs you"),
        Some(Busy::Running) => format!("{hover}\nAnother tab is running"),
        None => hover.to_owned(),
    };
    let trigger = Node::new("Button")
        .prop("variant", "outline")
        .prop("size", "sm")
        .prop("label", name)
        .prop("title", said.as_str())
        .child(text(name).prop("weight", "strong").prop("truncate", true))
        .maybe(busy.map(busy_dot))
        .child(icon(24, 2.0, &icons::CHEVRON_DOWN).prop("size", 12).prop("tone", "muted"));
    search_menu_views(trigger, items(&c.project_tabs, c.home.is_some(), wings_plugin::paths::is_windows(&c.cwd)), false, "Search tabs, or type to open one", &[(NEW, "New…")]).prop("shrink", true).prop("trigger", "chip").key("title-menu")
}

#[cfg(test)]
mod tests;
