//! Claude's browser: the Browser tab Claude opened for this chat, which Wings lists (`host::on_tabs`) and the chat draws in
//! its side pane (`Pane::Tab`, an `OpenedTab` node). Its top-row button, its card in the Live stack and the card after the
//! calls that loaded a page (Show, or Showing while it is docked) are here.
//!
//! Wings tells the chat which tabs there are only when that list changes (`heard`), never on a printed line.

use serde_json::Value;
use wings_plugin::{
    host, task,
    ui::{Node, button, card, icon, muted, row, spinner, stack, text},
};

use crate::{
    chat::{self, Chat},
    pane::{self, Pane},
    session::{Detail, Row, Tool},
    view::lead,
};

/// Lucide's `globe`.
pub(crate) const GLOBE: [&str; 3] = [
    "M12 22a10 10 0 1 0 0-20a10 10 0 0 0 0 20",
    "M2 12h20",
    "M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10z",
];

/// A tab Claude had a plugin open for this chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opened {
    pub id: u32,
    pub plugin: String,
    pub title: String,
}

impl Opened {
    fn of(listed: &Value) -> Option<Self> {
        Some(Opened { id: listed["tab"].as_str()?.parse().ok()?, plugin: listed["plugin"].as_str()?.to_owned(), title: listed["title"].as_str().unwrap_or_default().to_owned() })
    }

    /// Whether it is Browser's.
    pub fn is_browser(&self) -> bool {
        self.plugin == "browser"
    }
}

/// Wings's list of the tabs this chat opened changed. A tab that went takes its pane with it, and one that came may bring the Live
/// pane in (`live_stack::arrive`).
pub fn heard(listed: &[Value]) {
    #[cfg(test)]
    HEARD.with(|heard| heard.set(heard.get() + 1));
    chat::with(|c| {
        let before = crate::live_stack::things(c);
        let ran = crate::live_stack::busy(c);
        c.opened = listed.iter().filter_map(Opened::of).collect();
        if let Some(Pane::Tab(id)) = c.pane
            && !c.opened.iter().any(|tab| tab.id == id)
        {
            c.pane = None;
        }
        crate::live_stack::arrive(c, &before, ran);
    });
}

/// The Browser tabs of this chat, in the order Wings lists them.
pub fn tabs(c: &Chat) -> impl Iterator<Item = &Opened> {
    c.opened.iter().filter(|tab| tab.is_browser())
}

/// What Claude's browser last loaded: the page's title and its address.
pub struct Look {
    pub title: String,
    pub url: String,
}

/// What a Browser tool printed for a page ("Browser tab t1 in your group "g" (page 3): https://a.test/cart "Cart""): its address
/// and, when it has one, its title.
fn looked_at(output: &str) -> Option<Look> {
    let (_, said) = output.split_once("): ")?;
    let url = said.split_whitespace().next()?.to_owned();
    let title = said[url.len()..].trim_start().strip_prefix('"').and_then(|rest| rest.split_once('"')).map(|(title, _)| title.to_owned());
    let title = title.filter(|title| !title.is_empty()).unwrap_or_else(|| host_of(&url).to_owned());
    Some(Look { title, url: url.split_once("://").map_or(url.clone(), |(_, rest)| rest.trim_end_matches('/').to_owned()) })
}

fn host_of(url: &str) -> &str {
    url.split_once("://").map_or(url, |(_, rest)| rest).split('/').next().unwrap_or(url)
}

fn is_browse(row: &Row) -> bool {
    matches!(row, Row::Call(Tool { detail: Detail::Browsed(_), .. }))
}

/// What the newest call that loaded a page found.
pub fn looked(c: &Chat) -> Option<Look> {
    c.session.rows_in(..).rev().find_map(|(_, row)| match row {
        Row::Call(Tool { detail: Detail::Browsed(_), output: Some((output, false)), .. }) => looked_at(output),
        _ => None,
    })
}

/// "Open in Browser": Wings shows the tab as a tab of its own, full size.
pub fn open_in_browser(id: u32) {
    task::spawn(async move {
        if let Err(why) = host::show_tab(&id.to_string()).await {
            drop(host::notify("Couldn't open Claude's tab", &why));
        }
    });
}

/// " · Work profile" when the chat runs under a named account, whose own browser profile Claude's tab keeps its sign-ins in (the chip
/// on the pane's address row). Nothing for the default account, which is the one nothing needs telling apart from.
fn profile_note(c: &Chat) -> String {
    let Some(name) = c.accounts.iter().find(|account| account.current).and_then(|account| account.name.as_deref()) else { return String::new() };
    let mut chars = name.chars();
    let label: String = chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default();
    format!(" · {label} profile")
}

/// The card after the call `tool` that loaded a page. The newest one, while its tab is there, is a card with Show (Showing while
/// the pane has it); any other is the line saying what it looked at. `latest` says the call is the newest of its kind.
pub fn block_of(tool: &Tool, latest: bool, c: &Chat) -> Node {
    let key = format!("browsed-{}", tool.id);
    let line = |mark: Node, words: Node| row().prop("gap", "s").prop("align", "baseline").child(lead(mark)).child(words).key(key.clone());
    match &tool.output {
        None => line(spinner(), muted("Opening the page in its browser").prop("size", "small")),
        Some((error, true)) => line(text("✗").prop("tone", "danger"), text(format!("Couldn't load the page: {}", error.trim().lines().next().unwrap_or_default())).prop("size", "small").prop("tone", "danger")),
        Some((output, false)) => {
            let found = looked_at(output);
            let (title, url) = found.map_or_else(|| ("a page".to_owned(), String::new()), |look| (look.title, look.url));
            let tab = tabs(c).last().filter(|_| latest);
            let Some(tab) = tab else {
                let record = row().prop("gap", "s").prop("align", "baseline").child(text(format!("Looked at {title} in its browser")).prop("size", "small").prop("tone", "muted").prop("truncate", true)).child(muted(url).prop("size", "small").prop("truncate", true));
                return line(text("✓").prop("tone", "success"), record.prop("grow", true));
            };
            let id = tab.id;
            let words = stack()
                .prop("gap", "none")
                .prop("grow", true)
                .child(text(format!("Looked at {title} in its browser")).prop("weight", "medium").prop("truncate", true).prop("title", title.as_str()))
                .child(muted(format!("{url} · Claude's tab{}", profile_note(c))).prop("size", "small").prop("truncate", true));
            let act = if c.pane == Some(Pane::Tab(id)) {
                button("Showing", "secondary", false, || {}).prop("disabled", true).prop("size", "sm").prop("label", "Showing").prop("title", "Claude's tab is in the pane beside the chat")
            } else {
                button("Show", "outline", false, move || pane::show(Pane::Tab(id))).prop("size", "sm").prop("label", "Show").prop("title", "Show Claude's tab beside the chat")
            };
            card().prop("variant", "raised").key(key).child(row().prop("gap", "s").prop("align", "center").child(lead(icon(24, 2.0, &GLOBE))).child(words).child(act))
        }
    }
}

/// Whether the call at `at` is the newest that loaded a page.
pub fn is_latest(c: &Chat, at: usize) -> bool {
    !c.session.rows_in(at + 1..).any(|(_, row)| is_browse(&row))
}

#[cfg(test)]
thread_local! {
    static HEARD: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// How many times Wings' list was taken in, for the test that it isn't on every printed line.
#[cfg(test)]
pub(crate) fn heard_count() -> u32 {
    HEARD.with(std::cell::Cell::get)
}
