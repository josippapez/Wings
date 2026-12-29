//! The chat's Browser: one page with your tabs and Claude's, which a link or Claude opened for this chat, Wings lists
//! (`host::on_tabs`) and the chat draws in its side pane (`Pane::Tab`, an `OpenedTab` node). Its own Close puts it away with its
//! tabs (`away` in that list), and the top row's button brings it back. Every other tab opened for the chat (an issue opened from the sidebar) is in
//! the same list and the same pane. Its top-row button, its card in the Live stack and the card after the
//! calls that loaded a page (Show, or Showing while it is docked) are here.
//!
//! Wings tells the chat which tabs there are only when that list changes (`heard`), never on a printed line. A tab moved into
//! a tab of its own (its address row's Own tab, or Go to tab here) stays there, `own` in that list, and the chat points at it
//! (`pointer`) until it is brought back: Wings never moves it or switches tabs by itself.

use serde_json::Value;
use wings_plugin::{
    host, task,
    ui::{Node, button, card, icon, icons, muted, row, spinner, stack, text},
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

/// A tab opened for this chat: by Claude, or from the sidebar while the chat is in front.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Opened {
    pub id: u32,
    pub plugin: String,
    pub title: String,
    /// What its view is called ("Issue") and its icon's name.
    pub kind: String,
    pub icon: String,
    /// Moved into a tab of its own, which the chat points at instead of drawing.
    pub own: bool,
    /// How many times a plain `openView` asked for it: one that grows brings it to the front of the dock.
    pub asked: u32,
    /// How many times its page asked to be put away (the Browser's Close): one that grows leaves the pane.
    pub away: u32,
}

/// A tab of another project whose agent this chat's agent opened: a thread's chat, which the Threads pane draws.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Linked {
    pub id: u32,
    /// Its Claude Code session, which the thread's registry entry names too.
    pub session: String,
}

impl Opened {
    fn of(listed: &Value) -> Option<Self> {
        // Neither is this chat's to dock: a linked tab lives in another project, and a chat (a new one, a fork, a subagent's page) is a
        // tab of its own that only opened right after this one.
        if listed["linked"] == true || listed["plugin"] == "chat" {
            return None;
        }
        let text = |key: &str| listed[key].as_str().unwrap_or_default().to_owned();
        let count = |key: &str| listed[key].as_u64().and_then(|count| u32::try_from(count).ok()).unwrap_or(0);
        Some(Opened {
            id: listed["tab"].as_str()?.parse().ok()?,
            plugin: listed["plugin"].as_str()?.to_owned(),
            title: text("title"),
            kind: text("viewTitle"),
            icon: text("icon"),
            own: listed["own"] == true,
            asked: count("asked"),
            away: count("away"),
        })
    }

    /// Whether it is Browser's.
    pub fn is_browser(&self) -> bool {
        self.plugin == "browser"
    }
}

/// Wings's list of the tabs this chat opened changed. A tab that went takes its pane with it, and one brought back from a tab of its own
/// (Bring it back here, or its Back beside the chat) opens in the pane.
pub fn heard(listed: &[Value]) {
    #[cfg(test)]
    HEARD.with(|heard| heard.set(heard.get() + 1));
    chat::with(|c| {
        let was_own: Vec<u32> = c.opened.iter().filter(|tab| tab.own).map(|tab| tab.id).collect();
        let was_asked: Vec<(u32, u32)> = c.opened.iter().map(|tab| (tab.id, tab.asked)).collect();
        let was_away: Vec<(u32, u32)> = c.opened.iter().map(|tab| (tab.id, tab.away)).collect();
        c.opened = listed.iter().filter_map(Opened::of).collect();
        c.linked = listed
            .iter()
            .filter(|tab| tab["linked"] == true)
            .filter_map(|tab| Some(Linked { id: tab["tab"].as_str()?.parse().ok()?, session: tab["session"].as_str()?.to_owned() }))
            .collect();
        // Known already: a page that reads the list for the first time has put nothing away.
        let put_away: Vec<u32> = c.opened.iter().filter(|tab| was_away.iter().any(|(id, away)| *id == tab.id && tab.away > *away)).map(|tab| tab.id).collect();
        for id in put_away {
            crate::dock::put_away(c, Pane::Tab(id));
        }
        // One a plain `openView` asked for again (an issue clicked in the sidebar) comes to the front of the dock.
        let asked = c.opened.iter().rev().find(|tab| !tab.own && tab.asked > was_asked.iter().find(|(id, _)| *id == tab.id).map_or(0, |(_, asked)| *asked)).map(|tab| tab.id);
        if let Some(id) = asked {
            crate::dock::show_item(c, Pane::Tab(id));
        }
        if let Some(back) = c.opened.iter().find(|tab| !tab.own && was_own.contains(&tab.id)) {
            c.pane = Some(Pane::Tab(back.id));
        }
        if let Some(Pane::Tab(id)) = c.pane
            && !c.opened.iter().any(|tab| tab.id == id)
        {
            c.pane = None;
        }
    });
}

/// The Browser tabs of this chat, in the order Wings lists them.
pub fn tabs(c: &Chat) -> impl Iterator<Item = &Opened> {
    c.opened.iter().filter(|tab| tab.is_browser())
}

/// Whether `agent` used the Browser lately: in the newest calls, as the whole conversation is too long to read for a dot.
pub fn used_lately(c: &Chat) -> bool {
    c.session.rows_in(..).rev().take(60).any(|(_, row)| is_browse(&row))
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

/// Go to tab: Wings shows the tab as a tab of its own, full size, and keeps it there; the chat points at it.
pub fn go_to_tab(id: u32) {
    task::spawn(async move {
        if let Err(why) = host::show_tab(&id.to_string()).await {
            drop(host::notify("Couldn't show the Browser in a tab of its own", &why));
        }
    });
}

/// Bring it back here: the tab moved into a tab of its own goes back into the pane, and the chat stays in front. The pane opens
/// on it once Wings says it is back (`heard`).
pub fn bring_back(id: u32) {
    task::spawn(async move {
        if let Err(why) = host::dock_tab(&id.to_string()).await {
            drop(host::notify("Couldn't bring the Browser back", &why));
        }
    });
}

/// Whether the tab `id` was moved into a tab of its own.
pub fn is_own(c: &Chat, id: u32) -> bool {
    c.opened.iter().any(|tab| tab.id == id && tab.own)
}

/// Where the tab is, as the Browser menu lists it.
pub fn place_of(tab: &Opened) -> &'static str {
    if tab.own { "Own tab" } else { "Beside the chat" }
}

/// A Go to tab button, with the external-link mark that says it leaves the chat.
pub fn go_to_tab_button(id: u32, words: &str, variant: &str) -> Node {
    Node::new("Button")
        .prop("variant", variant)
        .prop("size", "sm")
        .prop("label", words)
        .prop("title", "Go to the Browser, in a tab of its own")
        .on("onClick", move |_| go_to_tab(id))
        .text(words)
        .child(icon(24, 2.0, &icons::EXTERNAL_LINK).prop("size", 12))
}

/// What Claude does in its browser now, from its newest Browser call still running: "clicking “Refunded”".
fn doing(c: &Chat) -> Option<String> {
    c.session.rows_in(..).rev().find_map(|(_, row)| match row {
        Row::Call(Tool { name, summary, output: None, .. }) if name.contains("__browser__") => {
            let action = name.rsplit("__").next().unwrap_or_default();
            let named = |verb: &str| if summary.is_empty() { verb.to_owned() } else { format!("{verb} “{summary}”") };
            Some(match action {
                "click" => named("clicking"),
                "fill" | "type" => named("typing in"),
                "press" => named("pressing"),
                "select" => named("choosing"),
                "hover" => named("pointing at"),
                "scroll" => "scrolling".to_owned(),
                "open" | "navigate" => "opening a page".to_owned(),
                _ => "looking at the page".to_owned(),
            })
        }
        _ => None,
    })
}

/// The pane, while its tab is in a tab of its own: where it went, and the way to it and back.
pub fn pointer(c: &Chat, id: u32) -> Node {
    let look = looked(c);
    let title = look.as_ref().map(|look| look.title.clone()).or_else(|| c.opened.iter().find(|tab| tab.id == id).map(|tab| tab.title.clone())).unwrap_or_default();
    let place = [Some(title), look.map(|look| look.url)].into_iter().flatten().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
    let actions = row()
        .prop("gap", "s")
        .prop("justify", "center")
        .child(go_to_tab_button(id, "Go to tab", "default"))
        .child(button("Bring it back here", "outline", false, move || bring_back(id)).prop("size", "sm").prop("label", "Bring it back here").prop("title", "Put the Browser back in this pane"));
    // The app's empty state, in the middle of the pane: what the pane held went elsewhere.
    wings_plugin::ui::empty("The Browser is in a tab of its own", &place).prop("fill", true).child(wings_plugin::ui::slot("children", actions)).key("browser-pointer")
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
/// the pane has it, full screen in a page with no room for the pane), or Go to tab while the tab is in a tab of its own; while Claude works
/// in a tab of its own it says what it does there, with Watch. Any other is the line saying what it looked at. `latest` says the
/// call is the newest of its kind.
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
            let agent = crate::link::agent_name(c.provider.as_deref());
            let working = c.session.working.then(|| doing(c)).flatten().filter(|_| tab.own);
            let (said, under) = match &working {
                Some(doing) => (format!("{agent} is {doing} in its browser"), format!("In its own tab · {url}")),
                None => (format!("Looked at {title} in its browser"), format!("{url} · {agent}'s tab{}", profile_note(c))),
            };
            let words = stack()
                .prop("gap", "none")
                .prop("grow", true)
                .child(text(said).prop("weight", "medium").prop("truncate", true).prop("title", title.as_str()))
                .child(muted(under).prop("size", "small").prop("truncate", true));
            let act = if working.is_some() {
                go_to_tab_button(id, "Watch", "outline")
            } else if tab.own {
                go_to_tab_button(id, "Go to tab", "outline")
            } else if c.pane == Some(Pane::Tab(id)) {
                button("Showing", "secondary", false, || {}).prop("disabled", true).prop("size", "sm").prop("label", "Showing").prop("title", format!("{agent}'s tab is in the pane beside the chat"))
            } else {
                button("Show", "outline", false, move || pane::show(Pane::Tab(id))).prop("size", "sm").prop("label", "Show").prop("title", format!("Show {agent}'s tab beside the chat"))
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
