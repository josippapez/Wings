//! Bookmarks on messages: a button in the row under your message and under Claude's reply, and a Bookmarks section in the
//! session panel (`view::side_sections`) whose rows scroll the conversation to the message (as a click on the prompt rail
//! does) and remove the bookmark.
//!
//! They are kept in the plugin's storage under `bookmarks/<session id>`, so they come back when you resume the session.
//! A bookmark keeps the id of the conversation's entry its message is (`Session::entry_id`) and the start of the message.
//! One stored before messages had ids keeps its place among the items instead, and takes the id of the message found there
//! the first time it is placed, which is saved. When the id names no message (a subagent's rows have none), or the item no
//! longer starts so (after a rewind, or a compacted session read back), the first message that does is the bookmark's. One
//! that finds none stays stored and hidden, since the session may still be loading.

use serde_json::{Value, json};
use wings_plugin::{
    host::storage,
    ui::{Entry, Node, button, entry, icon, icons, muted, row, stack, text},
};

use crate::{
    chat::{self, Chat},
    session::Item,
};

/// How many characters of a message identify it, and show in the panel.
const START: usize = 80;

const BOOKMARK: [&str; 1] = ["m19 21-7-4-7 4V5a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2v16z"];

#[derive(Clone, Debug, PartialEq)]
struct Mark {
    /// The conversation's entry its message is, once known.
    id: Option<String>,
    /// The item it was last seen at.
    at: usize,
    /// The start of its message.
    text: String,
    /// Whether the conversation has that message now.
    found: bool,
}

#[derive(Default)]
pub struct Bookmarks {
    /// The session the marks were read for.
    session: Option<String>,
    marks: Vec<Mark>,
    /// How many items the conversation had when the marks were last placed, and none until they have been.
    placed: Option<usize>,
}

/// What a message starts with, for the messages you can bookmark: yours and Claude's replies.
fn start_of(item: &Item) -> Option<String> {
    let (Item::User(said) | Item::UserImages(said, _) | Item::Text(said)) = item else {
        return None;
    };
    let start: String = said.trim().chars().take(START).collect();
    (!start.is_empty()).then_some(start)
}

/// Whether `item` is the message that starts with `text`, without making its start to compare.
fn starts(item: &Item, text: &str) -> bool {
    let (Item::User(said) | Item::UserImages(said, _) | Item::Text(said)) = item else {
        return false;
    };
    said.trim().chars().take(START).eq(text.chars())
}

impl Bookmarks {
    /// Whether nothing is bookmarked.
    pub fn is_empty(&self) -> bool {
        self.listed().is_empty()
    }

    pub fn has(&self, at: usize) -> bool {
        self.marks.iter().any(|mark| mark.found && mark.at == at)
    }

    /// The bookmarks the conversation has, oldest first.
    fn listed(&self) -> Vec<&Mark> {
        let mut marks: Vec<&Mark> = self.marks.iter().filter(|mark| mark.found).collect();
        marks.sort_by_key(|mark| mark.at);
        marks
    }

    fn read(stored: &Value) -> Vec<Mark> {
        let marks = stored.as_array().into_iter().flatten();
        marks
            .filter_map(|mark| {
                let id = mark["id"].as_str().map(str::to_owned);
                // One stored by its place alone, before messages had ids.
                let at = mark["at"].as_u64().map(|at| at as usize);
                if id.is_none() && at.is_none() {
                    return None;
                }
                Some(Mark { id, at: at.unwrap_or(0), text: mark["text"].as_str()?.to_owned(), found: false })
            })
            .collect()
    }

    fn json(&self) -> Value {
        let mark = |mark: &Mark| match &mark.id {
            Some(id) => json!({ "id": id, "text": mark.text }),
            None => json!({ "at": mark.at, "text": mark.text }),
        };
        Value::Array(self.marks.iter().map(mark).collect())
    }

    /// Finds each mark's message: the entry it is, or where it was, or else the first message that starts as it did. A
    /// mark found with no id yet takes its message's: true then, as what is stored changed.
    fn place(&mut self, items: &[Item], id_of: impl Fn(usize) -> Option<String>, row_of: impl Fn(&str) -> Option<usize>) -> bool {
        let mut named = false;
        for mark in &mut self.marks {
            let has = |at: usize| items.get(at).is_some_and(|item| starts(item, &mark.text));
            let by_id = mark.id.as_deref().and_then(&row_of).filter(|at| has(*at));
            let found = by_id.or_else(|| has(mark.at).then_some(mark.at)).or_else(|| items.iter().position(|item| starts(item, &mark.text)));
            match found {
                Some(at) => (mark.at, mark.found) = (at, true),
                None => mark.found = false,
            }
            if let (Some(at), None) = (found, &mark.id) {
                mark.id = id_of(at);
                named |= mark.id.is_some();
            }
        }
        self.placed = Some(items.len());
        named
    }

    /// Adds the bookmark on the message at `at`, or takes it off. False for an item that can't be bookmarked.
    fn toggle(&mut self, items: &[Item], at: usize, id: Option<String>) -> bool {
        if let Some(mark) = self.marks.iter().position(|mark| mark.found && mark.at == at) {
            self.marks.remove(mark);
            return true;
        }
        let Some(text) = items.get(at).and_then(start_of) else {
            return false;
        };
        self.marks.push(Mark { id, at, text, found: true });
        true
    }
}

fn key_of(session: &str) -> String {
    let id: String = session.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(100).collect();
    format!("bookmarks/{id}")
}

/// Reads this session's bookmarks when the chat has come to know its session, and places them as the conversation grows.
/// Called as the page builds, and cheap while nothing changed: two comparisons.
pub fn refresh(c: &mut Chat) {
    let (session, marks) = (&c.session, &mut c.bookmarks);
    if marks.session != session.id {
        marks.session = session.id.clone();
        marks.placed = None;
        marks.marks = session.id.as_deref().and_then(|id| storage::get(&key_of(id)).ok()).map(|stored| Bookmarks::read(&stored)).unwrap_or_default();
    }
    if !marks.marks.is_empty() && marks.placed != Some(session.items.len()) && marks.place(&session.items, |at| session.entry_id(at).map(str::to_owned), |id| session.row_of(id)) {
        save(c);
    }
}

fn save(c: &Chat) {
    if let Some(id) = &c.session.id {
        drop(storage::set(&key_of(id), &c.bookmarks.json()));
    }
}

fn toggle(at: usize) {
    chat::with(|c| {
        let id = c.session.entry_id(at).map(str::to_owned);
        if c.bookmarks.toggle(&c.session.items, at, id) {
            save(c);
        }
    });
}

/// The button that bookmarks the message at `at`, lit while it is. None for a chat with no session yet, which has nowhere to
/// keep it, and for a message with no words.
pub fn toggle_button(at: usize, c: &Chat) -> Option<Node> {
    let kept = c.bookmarks.has(at);
    if !kept && (c.session.id.is_none() || c.session.items.get(at).and_then(start_of).is_none()) {
        return None;
    }
    let label = if kept { "Remove the bookmark" } else { "Bookmark this message" };
    let button = button("", if kept { "secondary" } else { "ghost" }, false, move || toggle(at));
    Some(button.prop("size", "icon-sm").prop("label", label).prop("title", label).child(icon(24, 2.0, &BOOKMARK).prop("size", 14)).key(format!("bookmark-{at}")))
}


/// `other` (the buttons beside a message already) with the bookmark button after them.
pub fn with_button(at: usize, c: &Chat, other: Option<Node>) -> Option<Node> {
    match (other, toggle_button(at, c)) {
        (None, None) => None,
        (other, mark) => Some(row().prop("gap", "xs").prop("align", "center").maybe(other).maybe(mark)),
    }
}

/// The panel's section: each bookmarked message's start, which scrolls to it, and a button that removes it.
pub fn section(c: &Chat) -> Option<Node> {
    let marks = c.bookmarks.listed();
    if marks.is_empty() {
        return None;
    }
    let rows = marks.iter().map(|mark| row_of(mark, &c.session.items));
    Some(crate::view::fold_list(c, "bookmarks", format!("Bookmarks · {}", marks.len()), rows))
}

fn row_of(mark: &Mark, items: &[Item]) -> Node {
    let at = mark.at;
    let who = if matches!(items.get(at), Some(Item::Text(_))) { "Claude" } else { "You" };
    // Markdown's backticks are left out: the line is plain text and they would show as they are.
    let line = text(mark.text.lines().next().unwrap_or_default().replace('`', "")).prop("size", "small").prop("clamp", true).prop("title", mark.text.as_str());
    let jump = entry(Entry { lead: None, title: line, detail: Some(muted(who).prop("size", "small")), trailing: None }).on("onClick", move |_| crate::rail::go(at));
    let remove = button("", "ghost", false, move || toggle(at)).prop("size", "icon-sm").prop("label", "Remove the bookmark").prop("title", "Remove this bookmark").child(icon(24, 2.0, &icons::CLOSE).prop("size", 14));
    stack().prop("gap", "none").key(format!("bookmark-{at}")).child(row().prop("gap", "xs").prop("align", "center").child(stack().prop("grow", true).child(jump)).child(remove))
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Bookmarks {
        /// As in a session whose rows have no entries.
        fn toggle_at(&mut self, items: &[Item], at: usize) -> bool {
            self.toggle(items, at, None)
        }

        fn place_at(&mut self, items: &[Item]) {
            self.place(items, |_| None, |_| None);
        }
    }

    fn talk() -> Vec<Item> {
        vec![Item::User("Fix the build".into()), Item::Text("Looking at it.\nMore.".into()), Item::Stopped, Item::User("Now the tests".into()), Item::Text("Done".into())]
    }

    #[test]
    fn only_a_message_with_words_can_be_bookmarked_and_the_same_click_takes_it_off() {
        let items = talk();
        let mut marks = Bookmarks::default();
        assert!(!marks.toggle_at(&items, 2), "a stop is no message");
        assert!(marks.toggle_at(&items, 1));
        assert!(marks.has(1) && !marks.has(0));
        assert_eq!(marks.listed().iter().map(|mark| mark.text.as_str()).collect::<Vec<_>>(), ["Looking at it.\nMore."]);
        assert!(marks.toggle_at(&items, 1));
        assert!(marks.listed().is_empty());
        assert!(!marks.toggle_at(&[Item::UserImages("  ".into(), vec!["a".into()])], 0), "words only");
    }

    #[test]
    fn a_bookmark_comes_back_from_storage_where_its_message_is_even_after_the_items_moved() {
        let mut marks = Bookmarks::default();
        assert!(marks.toggle_at(&talk(), 3));
        assert!(marks.toggle_at(&talk(), 4));
        // What was stored reads back as it was, not yet found in any conversation.
        let mut back = Bookmarks { marks: Bookmarks::read(&marks.json()), ..Default::default() };
        assert_eq!(back.marks.len(), 2);
        assert!(back.listed().is_empty());
        // The session comes back as it was.
        back.place_at(&talk());
        assert_eq!(back.listed().iter().map(|mark| mark.at).collect::<Vec<_>>(), [3, 4]);
        // Two items went (a rewind, a compaction): the messages are found by their words, at their new places.
        let moved: Vec<Item> = talk().into_iter().skip(2).collect();
        back.place_at(&moved);
        assert_eq!(back.listed().iter().map(|mark| mark.at).collect::<Vec<_>>(), [1, 2]);
        // A message that is gone stays stored, hidden, and shows again when it is back.
        back.place_at(&talk()[..3]);
        assert!(back.listed().is_empty());
        assert_eq!(back.marks.len(), 2);
        back.place_at(&talk());
        assert_eq!(back.listed().len(), 2);
        // Stored junk is skipped.
        assert!(Bookmarks::read(&json!([{ "at": "x" }, 4, { "at": 1, "text": "ok" }])).iter().all(|mark| mark.text == "ok"));
        assert!(Bookmarks::read(&json!("nope")).is_empty());
    }

    #[test]
    fn a_session_is_kept_under_its_own_key_made_of_what_storage_allows() {
        assert_eq!(key_of("0c3e-9f"), "bookmarks/0c3e-9f");
        assert_eq!(key_of("../a b/c"), "bookmarks/abc");
        assert!(key_of(&"a".repeat(500)).len() <= 128);
    }

    #[test]
    fn the_panel_lists_bookmarks_oldest_first_and_the_buttons_show_which_are_lit() {
        chat::with(|c| {
            c.session.id = Some("s1".into());
            c.session.items = talk();
        });
        assert!(chat::with(|c| section(c).is_none()));
        toggle(4);
        toggle(0);
        let (rows, lit, unlit) = chat::with(|c| (c.bookmarks.listed().iter().map(|mark| mark.at).collect::<Vec<_>>(), toggle_button(4, c).is_some(), toggle_button(2, c).is_none()));
        assert_eq!(rows, [0, 4]);
        assert!(lit && unlit);
        assert!(chat::with(|c| section(c).is_some()));
        // No session, nowhere to keep one: no button.
        chat::with(|c| c.session.id = None);
        assert!(chat::with(|c| toggle_button(1, c).is_none() && with_button(1, c, None).is_none()));
    }

    /// A bookmark stored by its place, before messages had ids, takes its message's id when it is first placed, which is then
    /// what is stored; from then on it is that message, wherever the rows before it moved.
    #[test]
    fn a_bookmark_stored_by_its_place_is_saved_by_its_message_id_and_follows_it() {
        let said = |uuid: &str, text: &str| json!({ "type": "user", "uuid": uuid, "message": { "role": "user", "content": text } });
        let mut session = crate::session::Session::default();
        for line in [said("u1", "Fix the build"), said("u2", "Fix the build"), said("u3", "Now the tests")] {
            session.take_in(&line);
        }
        let place = |marks: &mut Bookmarks, session: &crate::session::Session| marks.place(&session.items, |at| session.entry_id(at).map(str::to_owned), |id| session.row_of(id));
        // The second of two messages that start the same, which only its place told apart.
        let mut marks = Bookmarks { marks: Bookmarks::read(&json!([{ "at": 1, "text": "Fix the build" }])), ..Default::default() };
        assert!(place(&mut marks, &session), "named: to be saved");
        assert!(marks.has(1) && !marks.has(0));
        let stored = marks.json();
        assert_eq!(stored, json!([{ "id": "u2", "text": "Fix the build" }]));
        assert!(!place(&mut marks, &session), "nothing new to save");
        // Read again after a message was put in before them all: the same message, not the first that starts so.
        session.insert_item(0, Item::User("Fix the build".into()));
        let mut back = Bookmarks { marks: Bookmarks::read(&stored), ..Default::default() };
        assert!(!place(&mut back, &session));
        assert!(back.has(2) && !back.has(0) && !back.has(1));
        // A stored id no message has falls back to the words, as a subagent's rows have no ids.
        let mut lost = Bookmarks { marks: Bookmarks::read(&json!([{ "id": "gone", "text": "Now the tests" }])), ..Default::default() };
        lost.place_at(&session.items);
        assert!(lost.has(3));
    }

    #[test]
    fn a_bookmarks_line_shows_no_markdown_backticks() {
        let mark = Mark { id: None, at: 1, text: "Now in `src/discount.ts` and `checkout.ts`".into(), found: true };
        let shown = wings_plugin::ui::tree_json(row_of(&mark, &talk())).to_string();
        assert!(shown.contains("\"text\":\"Now in src/discount.ts and checkout.ts\""), "{shown}");
    }
}
