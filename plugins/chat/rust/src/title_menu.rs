//! The chat's title in its header opens a menu of the project's tabs (`project_tabs`), with a field to search them: the
//! chats, terminals and pages under their headings, each with its icon and the rail's dot, this chat checked and every
//! other with an X that closes it. Then a new chat, a new terminal, and "Search everything", which takes what was typed
//! to Wings' palette. A dot beside the title says another tab of the project runs something or works, and a warning one
//! that one waits on you.

use crate::chat::{self, Chat};
use crate::project_tabs::{Kind, ProjectTab};
use crate::tab_face::{dot, glyph, new_terminal};
use wings_plugin::host;
use wings_plugin::ui::{Node, icon, icons, menu_heading, menu_pick, menu_separator, search_menu, text};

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

/// The menu's rows: the tabs under Chats, Terminals and Pages (a heading only over a group that has some), then under a
/// line a new chat and a new terminal, and "Search everything" last, which shows whatever is typed.
fn items(tabs: &[ProjectTab]) -> Vec<Node> {
    let mut items = Vec::new();
    for (kind, heading) in [(Kind::Chat, "Chats"), (Kind::Terminal, "Terminals · open beside the chat"), (Kind::Page, "Pages")] {
        let group: Vec<Node> = tabs.iter().filter(|tab| tab.kind == kind).map(row).collect();
        if !group.is_empty() {
            items.push(menu_heading(heading).key(format!("title-heading-{heading}")));
            items.extend(group);
        }
    }
    if !items.is_empty() {
        items.push(menu_separator().key("title-separator"));
    }
    items.push(menu_pick("New chat", false, |_| chat::new_chat()).key("title-new-chat").child(icon(24, 2.0, &icons::PLUS).prop("size", 16)));
    // With another agent installed, a chat with each, for one chat: the New chat above starts with the agent last used.
    let running: Vec<_> = crate::agents::KNOWN.iter().filter(|known| crate::link::installed(known.provider)).collect();
    if running.len() > 1 {
        for known in running {
            let provider = known.provider;
            items.push(menu_pick(format!("New {} chat", known.name), false, move |_| chat::new_chat_with(Some(provider))).key(format!("title-new-chat-{provider}")).child(crate::agents::mark(provider, 16)));
        }
    }
    items.push(menu_pick("New terminal", false, |_| new_terminal()).key("title-new-terminal").child(icon(24, 2.0, &icons::SQUARE_TERMINAL).prop("size", 16)));
    items.push(
        menu_pick("Search everything ⌘K", true, |query| drop(host::open_palette(Some(query).filter(|query| !query.trim().is_empty()))))
            .key("title-search-everything")
            .child(icon(24, 2.0, &icons::SEARCH).prop("size", 16)),
    );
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
    search_menu(trigger, items(&c.project_tabs), false, "Search tabs").prop("shrink", true).prop("trigger", "chip").key("title-menu")
}

#[cfg(test)]
mod tests;
