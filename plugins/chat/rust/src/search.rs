//! Search in a chat: a bar under the header (the header's button, or Cmd-Shift-F) with a field, "3 of 12", and previous and
//! next buttons (Enter and Shift-Enter in the field, Cmd-G and Cmd-Shift-G anywhere in the tab). Escape closes it. Cmd-F is
//! Wings' own for terminals, which a page's shortcut can't take (`Shortcut::parse` in the app refuses it).
//!
//! It looks through the text of your messages and Claude's, what Claude thought, errors and notes, and each tool call's name,
//! one-line summary and input (a command, the lines an edit changes, the start of a file written). What a tool printed is
//! left out: it is long, and Verbose (`view_mode.rs`) is for reading it. A hit is one row the conversation walks (one of its entries), so "12" counts those.
//!
//! Cost: the conversation is read when the query changes and then only for items that arrive after, never once for each
//! frame (`refresh`), and nothing is read while the bar is closed. A jump brings the hit into what the page shows
//! (`view::show_item`), opens the run of tool calls it is in, and scrolls to it as a click on the prompt rail does. The app
//! marks the words in what the conversation shows (`find` on its stack).

use wings_plugin::ui::{Node, badge, button, icon, icon_button, icons, muted, row, stack, text_input};

use crate::{
    chat::{self, Chat},
    session::{Detail, Row},
};


#[derive(Default)]
pub struct Search {
    pub open: bool,
    /// What the field holds.
    pub query: String,
    /// The query as it is looked for: trimmed and lower case. Empty finds nothing.
    needle: String,
    /// The items that match, oldest first.
    hits: Vec<usize>,
    /// How many of the rows the conversation walks `hits` has looked through.
    scanned: usize,
    /// The hit in use, as its place in `hits`.
    at: usize,
}

impl Search {
    /// The item of the hit in use, while the bar is open.
    pub fn current(&self) -> Option<usize> {
        self.open.then(|| self.hits.get(self.at).copied()).flatten()
    }

    fn rescan(&mut self) {
        self.hits.clear();
        self.scanned = 0;
    }

    /// "3 of 12", "No matches", or nothing while the field is empty.
    fn count(&self) -> Option<String> {
        match (self.needle.is_empty(), self.hits.len()) {
            (true, _) => None,
            (false, 0) => Some("No matches".to_owned()),
            (false, n) => Some(format!("{} of {n}", self.at + 1)),
        }
    }
}

/// Whether `hay` holds `needle` (lower case, not empty) in any case.
fn contains(hay: &str, needle: &str) -> bool {
    if needle.is_ascii() {
        let needle = needle.as_bytes();
        hay.as_bytes().windows(needle.len()).any(|window| window.eq_ignore_ascii_case(needle))
    } else {
        hay.to_lowercase().contains(needle)
    }
}

/// Whether any of what a row says, or what a tool call was asked, holds `needle`.
fn matches(row: &Row, needle: &str) -> bool {
    let has = |said: &str| contains(said, needle);
    match row {
        Row::Message { said, .. } | Row::Reply(said) | Row::Error(said) | Row::Notice(said) | Row::Thought(said, _) => has(said),
        Row::Divider(said) => has(said),
        Row::Note(title, body) => has(title) || has(body),
        Row::Job(done) => has(&done.description) || has(&done.report),
        Row::Call(tool) | Row::Shell(tool) => {
            has(&tool.name)
                || has(&tool.summary)
                || match &tool.detail {
                    Detail::Command(command) => has(command),
                    Detail::Diff(diff) => diff.lines.iter().any(|(_, line)| has(line)),
                    Detail::Write { head, .. } => head.iter().any(|line| has(line)),
                    Detail::Findings(found) => found.items.iter().any(|found| has(&found.file) || has(&found.summary) || has(&found.scenario)),
                    Detail::Shared(shared) => has(&shared.caption) || shared.files.iter().any(|file| has(file)),
                    Detail::Browsed(url) => has(url),
                    Detail::Peer(call) => has(&call.message),
                    Detail::Tracker(call) => has(&call.key) || has(&call.title) || has(&call.text),
                    Detail::Plain | Detail::Read(_) | Detail::Search => false,
                }
        }
        _ => false,
    }
}

/// Reads the items that came since the last read, while the bar is open with something in the field. Called as the page builds.
pub fn refresh(c: &mut Chat) {
    if !c.search.open || c.search.needle.is_empty() {
        return;
    }
    // The rows the conversation walks, one for each of its entries.
    let walk = c.session.walk();
    let (session, search) = (&c.session, &mut c.search);
    // A rewind took rows away: what was found among them goes with them.
    if walk.len() < search.scanned {
        search.rescan();
    }
    if walk.len() > search.scanned {
        let needle = &search.needle;
        search.hits.extend(walk.within(0, walk.end).skip(search.scanned).filter(|at| session.row_at(*at).is_some_and(|row| matches(&row, needle))));
        search.scanned = walk.len();
    }
    search.at = search.at.min(search.hits.len().saturating_sub(1));
}

/// The field changed: it looks for the new words from the start and goes to the newest hit, where a reader of a chat is.
fn set_query(query: String) {
    chat::with(|c| {
        c.search.needle = query.trim().to_lowercase();
        c.search.query = query;
        c.search.rescan();
        refresh(c);
        c.search.at = c.search.hits.len().saturating_sub(1);
        reveal(c);
    });
}

/// Goes to the hit in use: its run of tool calls opens, and the conversation scrolls to it.
fn reveal(c: &mut Chat) {
    let Some(item) = c.search.current() else {
        return;
    };
    // A hit in a finished turn's shut work opens the work.
    if let Some(work) = crate::view::work_of(c, &c.session.walk(), item).filter(|work| !crate::view::work_open(c, work)) {
        let key = crate::view::work_key(c, &work);
        if !c.open_steps.remove(&key) {
            c.open_steps.insert(key);
        }
    }
    if crate::view::joins(c, item) {
        let walk = c.session.walk();
        let mut first = item;
        while let Some(before) = walk.before(first).filter(|before| crate::view::joins(c, *before)) {
            first = before;
        }
        // A click on a run flips what its mode shows, so a shut run is opened by flipping it.
        if !crate::view::run_open(c, first, crate::view::run_thinks(c, &walk, first)) && !c.open_steps.remove(&c.step_key(first)) {
            c.open_steps.insert(c.step_key(first));
        }
    }
    crate::rail::go_in(c, item);
}

fn step(forward: bool) {
    chat::with(|c| {
        let n = c.search.hits.len();
        if n == 0 {
            return;
        }
        c.search.at = if forward { (c.search.at + 1) % n } else { (c.search.at + n - 1) % n };
        reveal(c);
    });
}

fn open_bar() {
    chat::with(|c| {
        c.search.open = true;
        // What came while it was closed was not read.
        c.search.rescan();
    });
}

fn close() {
    chat::with(|c| {
        c.search.open = false;
        c.search.rescan();
    });
}

/// The header's button, which opens the bar and shuts it again.
pub fn header_button(c: &Chat) -> Node {
    let (label, on) = if c.search.open { ("Close search", close as fn()) } else { ("Search", open_bar as fn()) };
    icon_button(label, &icons::SEARCH, on).shortcut("cmd-shift-f")
}

/// The same, as a row of the "…" menu, where a narrow header keeps it.
pub fn menu_item(c: &Chat) -> Node {
    let (label, on) = if c.search.open { ("Close search", close as fn()) } else { ("Search", open_bar as fn()) };
    crate::view::menu_item(label, on).shortcut("cmd-shift-f")
}

/// The bar under the header while search is open.
pub fn bar(c: &Chat) -> Option<Node> {
    let search = &c.search;
    if !search.open {
        return None;
    }
    let field = text_input("Search the conversation", &search.query, set_query)
        .prop("placeholder", "Search messages and tool calls")
        .prop("autoFocus", true)
        .on("onKeyDown", |event| match event["key"].as_str() {
            Some("Enter") => step(event["shiftKey"] != true),
            Some("Escape") => close(),
            _ => {}
        });
    let none = search.hits.is_empty();
    let nav = |label: &str, paths: &[&str], forward: bool, keys: &str| {
        button("", "ghost", false, move || step(forward)).prop("disabled", none).prop("size", "icon-sm").prop("label", label).prop("title", label).shortcut(keys).child(icon(24, 2.0, paths).prop("size", 16))
    };
    let line = row()
        .prop("gap", "m")
        .prop("align", "center")
        .child(stack().prop("grow", true).child(field))
        .maybe(search.count().map(|said| muted(said).prop("size", "small")))
        .child(nav("Previous match", &icons::CHEVRON_UP, false, "cmd-shift-g"))
        .child(nav("Next match", &icons::CHEVRON_DOWN, true, "cmd-g"))
        .child(icon_button("Close search", &icons::CLOSE, close));
    Some(Node::new("Bar").prop("variant", "slim").child(line).key("search"))
}

/// `conversation` with the words looked for marked in it, while the bar is open. Needs Wings 0.2.140; an older one marks none.
pub fn marked(c: &Chat, conversation: Node) -> Node {
    match c.search.open && !c.search.needle.is_empty() {
        true => conversation.prop("find", c.search.needle.as_str()),
        false => conversation,
    }
}

/// A call of a run as the page builds it, its words marked as the hit in use when it is that: a run can hold several.
pub fn mark_call(c: &Chat, id: &str, node: Node) -> Node {
    match c.search.current().and_then(|item| c.session.row_at(item)) {
        Some(Row::Call(tool)) if tool.id == id => stack().prop("gap", "none").prop("findCurrent", true).child(node).key(format!("hit-{id}")),
        _ => node,
    }
}

/// The block of items `start..end` as the page builds it, with "3 of 12" over it when the hit in use is in it, whose words
/// are marked as the hit in use (`mark_call` for one in a run of calls).
pub fn mark(c: &Chat, start: usize, end: usize, node: Node) -> Node {
    // Every block asks, so the count is only made for the one that has the hit.
    match c.search.current().filter(|item| (start..end).contains(item)).and_then(|_| c.search.count()) {
        Some(said) => stack().prop("gap", "xs").prop("findCurrent", !crate::view::joins(c, start)).child(row().child(badge(said, Some("info")))).child(node).key(format!("hit-{}", c.row_key(start))),
        None => node,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{Diff, Item, Tool};

    fn tool(name: &str, summary: &str, detail: Detail) -> Item {
        Item::Tool(Tool { id: format!("{name}-{summary}"), name: name.into(), summary: summary.into(), output: Some(("printed NEEDLE".into(), false)), detail, input: Default::default(), images: Vec::new() })
    }

    fn talk() -> Vec<Item> {
        vec![
            Item::User("Fix the Build".into()),
            Item::Thought("the build script is odd".into(), 0),
            tool("Bash", "make", Detail::Command("make build --release".into())),
            tool("Edit", "src/lib.rs", Detail::Diff(Diff { added: 1, removed: 0, lines: vec![(true, "let Needle = 1;".into())], ..Default::default() })),
            Item::Text("Done, the build passes.".into()),
            Item::Stopped,
        ]
    }

    fn found(query: &str, items: &[Item]) -> Vec<usize> {
        let needle = query.trim().to_lowercase();
        items.iter().enumerate().filter(|(_, item)| Row::of_item(item).is_some_and(|row| matches(&row, &needle))).map(|(at, _)| at).collect()
    }

    #[test]
    fn it_finds_text_thoughts_and_a_tool_calls_name_and_input_whatever_the_case_and_not_what_it_printed() {
        let items = talk();
        assert_eq!(found("BUILD", &items), [0, 1, 2, 4]);
        assert_eq!(found("release", &items), [2], "a command's whole input");
        assert_eq!(found("needle", &items), [3], "a changed line, and not the output of a call");
        assert_eq!(found("edit", &items), [3], "a tool's name");
        assert_eq!(found("zzz", &items), Vec::<usize>::new());
        // Words that are not ASCII are matched in any case too.
        assert!(matches(&Row::Reply("Grüße aus Zürich"), "zürich"));
    }

    #[test]
    fn the_conversation_is_read_when_the_query_changes_and_after_that_only_for_what_arrives() {
        chat::with(|c| c.session.set_rows(talk()));
        open_bar();
        set_query("build".into());
        assert_eq!(chat::with(|c| (c.search.hits.clone(), c.search.at, c.search.scanned)), (vec![0, 1, 2, 4], 3, 6));
        // An item that arrives is read alone, and the hit in use stays.
        chat::with(|c| {
            c.search.at = 1;
            c.session.push_row(Item::Text("Build again".into()));
            refresh(c);
        });
        assert_eq!(chat::with(|c| (c.search.hits.clone(), c.search.at, c.search.scanned)), (vec![0, 1, 2, 4, 6], 1, 7));
        // With nothing new nothing is read again: a hit planted in `hits` stays where it is.
        chat::with(|c| {
            c.search.hits.push(99);
            refresh(c);
            assert_eq!(c.search.hits.last(), Some(&99));
            c.search.hits.pop();
        });
        // A rewind that takes items away is read again from the start.
        chat::with(|c| {
            c.session.cut(3);
            refresh(c);
        });
        assert_eq!(chat::with(|c| c.search.hits.clone()), [0, 1, 2]);
        // The field's words are trimmed.
        set_query("  Make ".into());
        assert_eq!(chat::with(|c| c.search.hits.clone()), [2]);
    }

    #[test]
    fn next_and_previous_go_round_and_show_where_you_are() {
        chat::with(|c| c.session.set_rows(talk()));
        open_bar();
        set_query("build".into());
        assert_eq!(chat::with(|c| c.search.count()).as_deref(), Some("4 of 4"));
        step(true);
        assert_eq!(chat::with(|c| (c.search.at, c.search.current())), (0, Some(0)));
        step(false);
        assert_eq!(chat::with(|c| c.search.current()), Some(4));
        set_query("zzz".into());
        assert_eq!(chat::with(|c| c.search.count()).as_deref(), Some("No matches"));
        step(true);
        assert_eq!(chat::with(|c| c.search.current()), None);
        set_query(String::new());
        assert_eq!(chat::with(|c| c.search.count()), None);
        close();
        assert!(chat::with(|c| c.search.hits.is_empty() && !c.search.open));
    }

    #[test]
    fn a_hit_inside_a_run_of_tool_calls_opens_that_run_and_is_marked() {
        chat::with(|c| c.session.set_rows(talk()));
        open_bar();
        set_query("release".into());
        // The run is the shut thought and the two calls, items 1 to 3, which start at 1.
        assert!(chat::with(|c| c.open_steps.contains(&c.step_key(1))));
        let marked = chat::with(|c| mark(c, 1, 4, stack()).count());
        let plain = chat::with(|c| mark(c, 0, 1, stack()).count());
        assert!(marked > plain, "the block with the hit has the badge over it");
        // Going to it again leaves it open rather than shutting it.
        step(true);
        assert!(chat::with(|c| c.open_steps.contains(&c.step_key(1))));
        close();
        assert_eq!(chat::with(|c| mark(c, 1, 4, stack()).count()), plain, "closed, nothing is marked");
    }

    #[cfg(feature = "chat")]
    #[test]
    fn the_words_looked_for_are_marked_in_the_conversation_and_the_hit_in_use_apart_while_the_bar_is_open() {
        chat::with(|c| c.session.set_rows(talk()));
        let page = || wings_plugin::ui::tree_json(chat::with(|c| crate::view::chat_page(c))).to_string();
        open_bar();
        assert!(!page().contains("\"find"), "nothing is looked for yet");
        set_query("  BUILD ".into());
        let marked = || {
            let shown = page();
            (shown.matches("\"find\":\"build\"").count(), shown.matches("\"findCurrent\":true").count())
        };
        assert_eq!(marked(), (1, 1), "the newest hit, a message");
        // The call before it: only its own row in the run.
        step(false);
        assert_eq!((marked(), chat::with(|c| c.search.current())), ((1, 1), Some(2)));
        close();
        assert!(!page().contains("\"find"), "closed, nothing is marked");
    }

    #[cfg(feature = "chat")]
    #[test]
    fn with_no_matches_the_step_buttons_are_off_and_show_no_spinner() {
        chat::with(|c| c.session.set_rows(talk()));
        open_bar();
        set_query("zzz".into());
        let shown = chat::with(|c| wings_plugin::ui::tree_json(bar(c).expect("the bar"))).to_string();
        assert!(shown.contains("\"disabled\":true") && !shown.contains("Spinner"), "{shown}");
    }
}
