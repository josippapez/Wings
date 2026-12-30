//! Which entry of the conversation each row of the session is (`Session::rows`). Every row the session adds has one, made
//! as the row is: what a line's frames make is paired with the rows that line's parts add, part by part, and a row only the
//! session makes (a notice it reads from Claude Code's own lines, a background task's end, an error of the chat's) is told
//! to the conversation as a frame of its own, in its place. The view draws messages and replies from the entry.

use super::*;
use super::frames::RowFrames;
#[cfg(any(feature = "chat", test))]
use std::collections::BTreeMap;
#[cfg(any(feature = "chat", test))]
use crate::conversation::Entry;
#[cfg(any(feature = "chat", test))]
use std::borrow::Cow;
#[cfg(any(feature = "chat", test))]
use wings_plugin::session_provider::{self as wire, ItemBody, ItemStatus, NoticeLevel, TurnStatus};

/// A row of the conversation as the view draws it: made from the conversation's entry alone (`Session::row_at`), or, to
/// tell which entry a row of the session's is (`Session::pair`), from the session's item (`Row::of_item`). The two agree
/// for every row (`check_rows`).
#[cfg(any(feature = "chat", test))]
#[derive(Debug, PartialEq)]
pub enum Row<'a> {
    /// A message of yours, and the pictures sent with it.
    Message { said: &'a str, pictures: &'a [String] },
    /// What Claude wrote, as Markdown.
    Reply(&'a str),
    /// Pictures in Claude's own content, with no words.
    Pictures(&'a [String]),
    /// What Claude thought, and how long it took (ms, 0 when unknown).
    Thought(&'a str, u64),
    /// A subagent's report to this chat: the subagent's id, its name, the report, and the note it was flagged with.
    Report { from: &'a str, name: &'a str, text: &'a str, note: Option<&'a str> },
    /// A tool call of Claude's.
    Call(&'a Tool),
    /// A command you ran from the message box with `!`.
    Shell(&'a Tool),
    Error(&'a str),
    Notice(&'a str),
    /// What was added in your name, or sent from elsewhere: what or who it is, and what it said.
    Note(&'a str, &'a str),
    /// A line across the conversation.
    Divider(Cow<'a, str>),
    /// A background agent, command or monitor ended.
    Job(Finished),
    /// An action auto mode blocked that you allowed: what it was, and its specifics.
    Allowed(&'a str, &'a str),
    /// You stopped the turn.
    Stopped,
    /// A turn ended as it should, after this many milliseconds, and what it spent.
    Worked(u64, Spend),
}

#[cfg(any(feature = "chat", test))]
impl<'a> Row<'a> {
    /// The row the session's `item` is drawn as. None for a card, which the conversation has as an open request.
    pub fn of_item(item: &'a Item) -> Option<Self> {
        Some(match item {
            Item::User(said) => Self::Message { said, pictures: &[] },
            Item::UserImages(said, pictures) => Self::Message { said, pictures },
            Item::Text(said) => Self::Reply(said),
            Item::Images(pictures) => Self::Pictures(pictures),
            Item::Thought(said, ms) => Self::Thought(said, *ms),
            Item::Report(report) => Self::Report { from: &report.from, name: &report.name, text: &report.text, note: report.note.as_deref() },
            Item::Tool(tool) => Self::Call(tool),
            Item::Shell(tool) => Self::Shell(tool),
            Item::Error(said) => Self::Error(said),
            Item::Notice(said) => Self::Notice(said),
            Item::Note(title, said) => Self::Note(title, said),
            Item::Divider(said) => Self::Divider(Cow::Borrowed(said)),
            Item::Finished(job) => Self::Job(job.clone()),
            Item::Allowed(what, said) => Self::Allowed(what, said),
            Item::Stopped => Self::Stopped,
            Item::Worked(ms, spend) => Self::Worked(*ms, spend.clone()),
            Item::Ask(_) => return None,
        })
    }

    /// Rows only a line's frames make: the session never tells one of these of its own.
    fn framed(&self) -> bool {
        matches!(self, Self::Message { .. } | Self::Reply(_) | Self::Pictures(_) | Self::Thought(..) | Self::Report { .. } | Self::Call(_) | Self::Stopped | Self::Worked(..))
    }
}

/// The row a call's entry is drawn as, made from the conversation's item alone: its line, what its input holds beyond the
/// line (`Detail`), its input whole, what it printed and the pictures it gave back. A command of yours (`by_person`) is a
/// shell row, with nothing to its input beyond its line.
#[cfg(any(feature = "chat", test))]
pub(crate) fn tool_of(item: &wire::Item) -> Option<Tool> {
    let ItemBody::Tool { name, title, input, output, by_person, .. } = &item.body else {
        return None;
    };
    let (detail, input) = match by_person {
        true => (Detail::Plain, Input::default()),
        false => (detail(name, input), input_of(name, input)),
    };
    Some(Tool { id: item.id.clone(), name: name.clone(), summary: title.clone(), output: output.clone().map(|said| (said, item.status == ItemStatus::Failed)), detail, input, images: item.pictures.clone() })
}

/// The line where a background task ended, as the conversation's job item says it.
#[cfg(any(feature = "chat", test))]
pub(super) fn job_of(item: &wire::Item) -> Option<Finished> {
    let ItemBody::Job { job, title, outcome, duration_ms, report, call, task } = &item.body else {
        return None;
    };
    let kind = match job.as_str() {
        "agent" => "Agent",
        "command" => "Command",
        "monitor" => "Monitor",
        _ => "Task",
    };
    Some(Finished {
        task: task.clone().unwrap_or_default(),
        call: call.clone().unwrap_or_default(),
        kind,
        description: title.clone(),
        status: outcome.clone(),
        took: *duration_ms,
        report: report.clone().unwrap_or_default(),
    })
}

/// The item of `items` the conversation's `entry` is: `row_of_entry`'s other way, which `neutral.rs` follows a provider's
/// frames with. A new kind of entry or item is edited in both. None for an entry no row is (a file change, a plan).
#[cfg(any(feature = "chat", test))]
pub(super) fn item_of(entry: &Entry) -> Option<Item> {
    let item = match entry {
        Entry::Item(item) => item,
        Entry::Notice { level: NoticeLevel::Error, text, .. } => return Some(Item::Error(text.clone())),
        Entry::Notice { text, .. } => return Some(Item::Notice(text.clone())),
        Entry::TurnEnded { status: TurnStatus::Failed, error, .. } => return Some(Item::Error(error.clone().unwrap_or_default())),
        Entry::TurnEnded { status: TurnStatus::Interrupted, .. } => return Some(Item::Stopped),
        Entry::TurnEnded { duration_ms, spend, .. } => {
            let spend = spend.map_or_else(Spend::default, |spent| Spend { input: spent.input, output: spent.output, cache_read: spent.cache_read, cache_write: spent.cache_write, cost: spent.cost });
            return Some(Item::Worked(*duration_ms, spend));
        }
    };
    Some(match &item.body {
        ItemBody::UserMessage { text, from: None, .. } if item.pictures.is_empty() => Item::User(text.clone()),
        ItemBody::UserMessage { text, from: None, .. } => Item::UserImages(text.clone(), item.pictures.clone()),
        ItemBody::UserMessage { text, from: Some(from), .. } => Item::Note(from.clone(), text.clone()),
        ItemBody::Note { title, text } => Item::Note(title.clone(), text.clone()),
        ItemBody::AssistantMessage { text, .. } if text.is_empty() && !item.pictures.is_empty() => Item::Images(item.pictures.clone()),
        ItemBody::AssistantMessage { text, .. } => Item::Text(text.clone()),
        ItemBody::Reasoning { text, duration_ms, .. } => Item::Thought(text.clone().unwrap_or_default(), duration_ms.unwrap_or(0)),
        ItemBody::Subagent { name, session, summary, note } => {
            Item::Report(Report { from: session.clone(), name: name.clone(), text: summary.clone().unwrap_or_default(), note: note.clone(), call: item.id.clone() })
        }
        ItemBody::Tool { by_person: false, .. } => Item::Tool(tool_of(item)?),
        ItemBody::Tool { .. } => Item::Shell(tool_of(item)?),
        ItemBody::Divider { text } => Item::Divider(text.clone()),
        ItemBody::Compaction { trigger, tokens_before, tokens_after, .. } => Item::Divider(notices::compacted(trigger.as_deref(), *tokens_before, *tokens_after)),
        ItemBody::Job { .. } => Item::Finished(job_of(item)?),
        ItemBody::Allowed { what, detail } => Item::Allowed(what.clone(), detail.clone()),
        ItemBody::FileChange { .. } | ItemBody::Plan { .. } => return None,
    })
}

/// The rows the view walks (`Session::walk`): those that are an entry of the conversation, by their places in `items`, and
/// where `items` ends.
#[cfg(any(feature = "chat", test))]
pub struct Walk<'a> {
    rows: &'a BTreeMap<usize, String>,
    pub end: usize,
}

#[cfg(any(feature = "chat", test))]
impl Walk<'_> {
    /// The rows from `start` to before `end`.
    pub fn within(&self, start: usize, end: usize) -> impl DoubleEndedIterator<Item = usize> + '_ {
        self.rows.range(start..end.max(start)).map(|(at, _)| *at)
    }

    /// How many rows there are.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// The row before `at`.
    pub fn before(&self, at: usize) -> Option<usize> {
        self.within(0, at).next_back()
    }

    /// The row after `at`, or the end.
    pub fn after(&self, at: usize) -> usize {
        self.within(at + 1, self.end).next().unwrap_or(self.end)
    }

    /// The first row at `at` or after it, or the end.
    pub fn from(&self, at: usize) -> usize {
        self.within(at, self.end).next().unwrap_or(self.end)
    }

    /// Where the last `n` rows before `end` start: 0 when there are fewer.
    pub fn back(&self, end: usize, n: usize) -> usize {
        match n {
            0 => end,
            _ => self.within(0, end).nth_back(n - 1).unwrap_or(0),
        }
    }
}

/// How many rows a session has while `check_rows` still checks every row on each line, and not only the line's own.
#[cfg(test)]
const SHORT_SESSION: usize = 200;

#[cfg(test)]
thread_local! {
    /// How many times a row was made from its entry, for a test that a screen doesn't read a long session over and over.
    pub static ROWS_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Session {
    /// The row at `at` of `items` as the view draws it, from its entry in the conversation. None for a row with none (a
    /// card).
    #[cfg(any(feature = "chat", test))]
    pub fn row_at(&self, at: usize) -> Option<Row<'_>> {
        self.row_of_entry(self.conversation.entry(self.drawn.id_at(at)?)?)
    }

    /// The rows in `range` of `items` that are entries, by their places, as the view draws them: what the screens read of
    /// the conversation.
    #[cfg(any(feature = "chat", test))]
    pub fn rows_in(&self, range: impl std::ops::RangeBounds<usize>) -> impl DoubleEndedIterator<Item = (usize, Row<'_>)> {
        self.drawn.rows().range(range).filter_map(|(at, id)| Some((*at, self.row_of_entry(self.conversation.entry(id)?)?)))
    }

    /// The conversation's `entry` as the view draws it. None for an entry no row is (a file change, a plan), and for a call
    /// not made into its row yet.
    #[cfg(any(feature = "chat", test))]
    pub(crate) fn row_of_entry<'a>(&'a self, entry: &'a Entry) -> Option<Row<'a>> {
        #[cfg(test)]
        ROWS_READ.with(|read| read.set(read.get() + 1));
        let item = match entry {
            Entry::Item(item) => item,
            Entry::Notice { level: NoticeLevel::Error, text, .. } => return Some(Row::Error(text)),
            Entry::Notice { text, .. } => return Some(Row::Notice(text)),
            Entry::TurnEnded { status: TurnStatus::Failed, error, .. } => return Some(Row::Error(error.as_deref().unwrap_or_default())),
            Entry::TurnEnded { status: TurnStatus::Interrupted, .. } => return Some(Row::Stopped),
            Entry::TurnEnded { duration_ms, spend, .. } => {
                let spend = spend.as_ref().map_or_else(Spend::default, |spent| Spend { input: spent.input, output: spent.output, cache_read: spent.cache_read, cache_write: spent.cache_write, cost: spent.cost });
                return Some(Row::Worked(*duration_ms, spend));
            }
        };
        Some(match &item.body {
            ItemBody::UserMessage { text, from: None, .. } => Row::Message { said: text, pictures: &item.pictures },
            ItemBody::UserMessage { text, from: Some(from), .. } => Row::Note(from, text),
            ItemBody::Note { title, text } => Row::Note(title, text),
            ItemBody::AssistantMessage { text, .. } if text.is_empty() && !item.pictures.is_empty() => Row::Pictures(&item.pictures),
            ItemBody::AssistantMessage { text, .. } => Row::Reply(text),
            ItemBody::Reasoning { text, duration_ms, .. } => Row::Thought(text.as_deref().unwrap_or_default(), duration_ms.unwrap_or(0)),
            ItemBody::Subagent { name, session, summary, note } => Row::Report { from: session, name, text: summary.as_deref().unwrap_or_default(), note: note.as_deref() },
            ItemBody::Tool { by_person: false, .. } => Row::Call(self.drawn.calls.get(&item.id)?),
            ItemBody::Tool { .. } => Row::Shell(self.drawn.calls.get(&item.id)?),
            ItemBody::Divider { text } => Row::Divider(Cow::Borrowed(text)),
            ItemBody::Compaction { trigger, tokens_before, tokens_after, .. } => Row::Divider(Cow::Owned(notices::compacted(trigger.as_deref(), *tokens_before, *tokens_after))),
            ItemBody::Job { .. } => Row::Job(job_of(item)?),
            ItemBody::Allowed { what, detail } => Row::Allowed(what, detail),
            ItemBody::FileChange { .. } | ItemBody::Plan { .. } => return None,
        })
    }

    /// The conversation's item the row at `at` of `items` is, when it is one.
    #[cfg(test)]
    pub fn entry_item_at(&self, at: usize) -> Option<&wire::Item> {
        self.conversation.item(self.drawn.id_at(at)?)
    }

    /// How long the turn you stopped at `at` had run, when Claude Code timed it.
    #[cfg(any(feature = "chat", test))]
    pub fn stopped_after(&self, at: usize) -> Option<u64> {
        match self.conversation.entry(self.drawn.id_at(at)?)? {
            Entry::TurnEnded { status: TurnStatus::Interrupted, duration_ms, .. } => Some(*duration_ms).filter(|ms| *ms >= 1000),
            _ => None,
        }
    }

    /// The id of the conversation's entry the row at `at` is, when it has one.
    #[cfg(any(feature = "chat", test))]
    pub fn entry_id(&self, at: usize) -> Option<&str> {
        self.drawn.id_at(at)
    }

    /// The place in `items` of the first row that is the conversation's entry `id`, when the session has one.
    #[cfg(any(feature = "chat", test))]
    pub fn place_of_entry(&self, id: &str) -> Option<usize> {
        self.drawn.place_of(id)
    }

    /// Adds `item`, a row of the session's own (an error or a note of the chat's): told to the conversation after the rows
    /// before it, or with the rest of the line being heard.
    pub fn say(&mut self, item: Item) {
        self.items.push(item);
        #[cfg(any(feature = "chat", test))]
        if !self.hearing {
            self.conversation.take_made();
            self.pair(self.items.len() - 1);
        }
    }

    /// Puts `item` at `at`, among the rows already there, right after the row before it in the conversation too.
    pub fn insert_row(&mut self, at: usize, item: Item) {
        self.insert_item(at, item);
        #[cfg(any(feature = "chat", test))]
        {
            let place = self.place_after(self.row_before(at));
            self.tell_row(at, place);
        }
    }

    /// Tells the conversation the row at `at` of `items`, at `place`, and keeps the entry it makes as the row's. None for a
    /// row no frame says. Every row the session adds of its own goes in through this.
    #[cfg(any(feature = "chat", test))]
    fn tell_row(&mut self, at: usize, place: Place) -> Option<String> {
        let (id, frames) = self.frames.row(&self.items[at], None, place, self.now)?;
        Some(self.told_row(at, id, frames))
    }

    /// Takes in the `frames` that made the entry `id`, which is the row at `at`.
    #[cfg(any(feature = "chat", test))]
    fn told_row(&mut self, at: usize, id: String, frames: Vec<wire::Frame>) -> String {
        self.tell(frames);
        self.conversation.take_made();
        self.drawn.set_row(at, id.clone());
        id
    }

    /// The row at `at` is `item` now, in the conversation too.
    pub fn replace_row(&mut self, at: usize, item: Item) {
        self.items[at] = item;
        self.said_again(at);
    }

    /// The row at `at` changed: its entry says what it says now.
    pub(crate) fn said_again(&mut self, at: usize) {
        #[cfg(any(feature = "chat", test))]
        if let Some(id) = self.drawn.id_at(at).map(str::to_owned) {
            if let Some((_, mut frames)) = self.frames.row(&self.items[at], Some(id.clone()), Place::End, self.now) {
                // A call told again keeps the input the conversation has of it: the session's row holds only what it shows.
                if let Some(ItemBody::Tool { input: kept, .. }) = self.conversation.item(&id).map(|item| &item.body) {
                    for frame in &mut frames {
                        if let wire::Event::ItemUpdated(wire::Item { body: ItemBody::Tool { input, .. }, .. }) = &mut frame.event {
                            input.clone_from(kept);
                        }
                    }
                }
                self.tell(frames);
                self.conversation.take_made();
            }
        }
        #[cfg(not(any(feature = "chat", test)))]
        let _ = at;
    }

    /// Adds `item`, a row of the session's own that the conversation has as `body`, like a compaction with its counts.
    #[cfg(any(feature = "chat", test))]
    pub(crate) fn push_as(&mut self, item: Item, body: wire::ItemBody) {
        let at = self.items.len();
        self.items.push(item);
        let place = self.place_after(self.row_before(at));
        let (id, frames) = self.frames.row_as(body, place, self.now);
        self.told_row(at, id, frames);
    }

    /// The entry of the nearest row before `at` that has one: none when no row does, the very start.
    #[cfg(any(feature = "chat", test))]
    pub(super) fn row_before(&self, at: usize) -> Option<String> {
        self.drawn.rows().range(..at).next_back().map(|(_, id)| id.clone())
    }

    /// Where a new entry goes to come right after the entry `id` (the very start for none): the end when that entry is the
    /// last one already.
    #[cfg(any(feature = "chat", test))]
    fn place_after(&self, id: Option<String>) -> Place {
        match (self.conversation.entries.last().map(Entry::id), id) {
            (None, _) => Place::End,
            (Some(last), Some(id)) if last == id => Place::End,
            (Some(_), Some(id)) => Place::After(id),
            (Some(_), None) => Place::Start,
        }
    }

    /// The conversation is cut back to the entry `after`, or to nothing.
    #[cfg(any(feature = "chat", test))]
    pub(super) fn said_cut(&mut self, after: Option<String>) {
        let frames = self.frames.cut(after);
        self.tell(frames);
    }

    /// Takes `frames` into the conversation.
    #[cfg(any(feature = "chat", test))]
    pub(super) fn tell(&mut self, frames: Vec<wire::Frame>) {
        for frame in frames {
            #[cfg(test)]
            self.told.push(frame.clone());
            let id = match &frame.event {
                wire::Event::ItemUpdated(item) => Some(item.id.clone()),
                wire::Event::ItemDelta { id, .. } => Some(id.clone()),
                _ => None,
            };
            let cut = matches!(frame.event, wire::Event::ItemsCut { .. });
            let listed = matches!(frame.event, wire::Event::Tasks(_));
            self.conversation.frame(frame);
            if listed {
                self.checklist.heard(self.conversation.entries.last().map(crate::conversation::Entry::id));
            }
            // The calls cut with their entries go with them; the rest stay drawn.
            if cut {
                let (conversation, drawn) = (&self.conversation, &mut self.drawn);
                drawn.calls.retain(|id, _| conversation.item(id).is_some());
                drawn.helpers.retain(|id| drawn.calls.contains_key(id));
                drawn.open_calls.retain(|id| drawn.calls.contains_key(id));
                drawn.ended.retain(|_, ended| conversation.item(ended).is_some());
            }
            // A call's row as the view draws it, made again from its entry each time the entry changes.
            if let Some(item) = id.and_then(|id| self.conversation.item(&id)) {
                let yours = matches!(item.body, ItemBody::Tool { by_person: true, .. });
                let (call, done) = (tool_of(item), job_of(item).filter(|done| !done.call.is_empty()).map(|done| (done.call, item.id.clone())));
                if let Some(call) = call {
                    self.keep_call(call, yours);
                }
                if let Some((call, id)) = done {
                    self.drawn.ended.insert(call, id);
                }
            }
        }
    }

    /// Keeps `call` as the row its entry is drawn as, and in the lists of subagent and open calls it belongs to. `yours`: a
    /// command you ran from the message box.
    #[cfg(any(feature = "chat", test))]
    fn keep_call(&mut self, call: Tool, yours: bool) {
        let (id, helper, open) = (call.id.clone(), is_subagent_tool(&call.name), call.output.is_none() && !yours);
        let told = self.drawn.calls.insert(id.clone(), call).is_some();
        if !told && helper {
            self.drawn.helpers.push(id.clone());
        }
        match (open, self.drawn.open_calls.iter().rposition(|of| *of == id)) {
            (true, None) => self.drawn.open_calls.push(id),
            (false, Some(at)) => {
                self.drawn.open_calls.remove(at);
            }
            _ => {}
        }
    }

    /// The call `id` as the view draws it, when the conversation has it.
    #[cfg(any(feature = "chat", test))]
    pub fn call_by_id(&self, id: &str) -> Option<&Tool> {
        self.drawn.calls.get(id)
    }

    /// The session's subagent calls, as the view draws them, oldest first.
    #[cfg(any(feature = "chat", test))]
    pub fn helper_calls(&self) -> impl DoubleEndedIterator<Item = &Tool> {
        self.drawn.helpers.iter().filter_map(|id| self.drawn.calls.get(id))
    }

    /// The newest call that still runs (`runs`), when there is one.
    #[cfg(any(feature = "chat", test))]
    pub fn last_running_call(&self) -> Option<&Tool> {
        self.drawn.open_calls.iter().rev().filter_map(|id| self.drawn.calls.get(id)).find(|tool| self.runs(tool))
    }

    /// The rows the view walks: one for each of the conversation's entries that is a row. A row is told to the conversation
    /// in its place (`pair`, `insert_row`), so the entries' order is the rows' (`check_rows` holds them to it), and the walk
    /// goes by the rows' places. A card waiting on you has no entry: the view draws it at the end of its turn.
    #[cfg(any(feature = "chat", test))]
    pub fn walk(&self) -> Walk<'_> {
        Walk { rows: self.drawn.rows(), end: self.items.len() }
    }

    /// Pairs each row from `from` on that has no entry yet with the first entry among those just made that is drawn as the
    /// same row, or else, for a row the session makes of its own, tells the conversation of it, right after the row before
    /// it. A row of a kind only frames make that none is drawn as (a line read apart) keeps none, and isn't drawn.
    #[cfg(any(feature = "chat", test))]
    pub(super) fn pair(&mut self, from: usize) {
        let mut made: Vec<Option<String>> = self.conversation.take_made().into_iter().map(Some).collect();
        let from = self.low.map_or(from, |low| low.min(from));
        let mut after: Option<String> = None;
        for at in from..self.items.len() {
            if let Some(id) = self.drawn.id_at(at) {
                after = Some(id.to_owned());
                continue;
            }
            let Some(row) = Row::of_item(&self.items[at]) else { continue };
            let found = made.iter().position(|id| id.as_deref().and_then(|id| self.conversation.entry(id)).and_then(|entry| self.row_of_entry(entry)).is_some_and(|made| made == row));
            let framed = row.framed();
            if let Some(id) = found.and_then(|found| made[found].take()) {
                self.drawn.set_row(at, id.clone());
                after = Some(id);
                continue;
            }
            if framed {
                continue;
            }
            let place = self.place_after(after.clone().or_else(|| self.row_before(at)));
            if let Some(id) = self.tell_row(at, place) {
                after = Some(id);
            }
        }
    }

    /// Every row from `from` on (the line's) has its entry in the conversation, saying the same, and so does every row before
    /// it that has one while the session is short: else the conversation would hold something else than the session. A row
    /// a test put in by hand has none.
    #[cfg(test)]
    pub(crate) fn check_rows(&self, line: &Value, from: usize) {
        let from = self.low.unwrap_or(from).min(from).min(self.items.len());
        let checked = if self.items.len() < SHORT_SESSION { 0 } else { from };
        for at in checked..self.items.len() {
            let item = &self.items[at];
            let Some(row) = Row::of_item(item) else { continue };
            if at < from && self.drawn.id_at(at).is_none() {
                continue;
            }
            let entry = self.drawn.id_at(at).and_then(|id| self.conversation.entry(id));
            assert_eq!(self.row_at(at).as_ref(), Some(&row), "row {at} in the session and {entry:?} in the conversation differ after {line}: rows {:?}, entries {:?}", self.drawn.rows(), self.conversation.entries.iter().map(Entry::id).collect::<Vec<_>>());
        }
        // The view walks the rows that are entries, by their places: the entries' own order, with one row for each entry
        // (a call told twice, one id, is the same entry at each of its rows). Checked while the session is short, as the
        // rows are.
        if checked > 0 {
            return;
        }
        let at: HashMap<&str, usize> = self.conversation.entries.iter().enumerate().map(|(n, entry)| (entry.id(), n)).collect();
        let mut seen = HashSet::new();
        let order: Vec<Option<usize>> = self.drawn.rows().values().filter(|id| seen.insert(id.as_str())).map(|id| at.get(id.as_str()).copied()).collect();
        assert!(order.iter().all(Option::is_some) && order.windows(2).all(|pair| pair[0] < pair[1]), "the rows aren't in the entries' order after {line}: rows {:?}, entries {:?}", self.drawn.rows(), self.conversation.entries.iter().map(Entry::id).collect::<Vec<_>>());
    }

    /// The rows are `items`, put in by hand, each with its entry.
    #[cfg(test)]
    pub(crate) fn set_rows(&mut self, items: Vec<Item>) {
        self.said_cut(None);
        self.drawn.truncate_at(0);
        self.items = items;
        self.rows_by_hand();
    }

    /// Adds `item` as a row a test puts in by hand, with its entry.
    #[cfg(test)]
    pub(crate) fn push_row(&mut self, item: Item) {
        self.items.push(item);
        self.rows_by_hand();
    }

    /// Gives each row a test put in by hand its entry, as the stream would have: what the view walks.
    #[cfg(test)]
    pub(crate) fn rows_by_hand(&mut self) {
        for at in 0..self.items.len() {
            if self.drawn.id_at(at).is_some() {
                continue;
            }
            let ended = match &self.items[at] {
                Item::Stopped => Some((TurnStatus::Interrupted, 0, None)),
                Item::Worked(ms, spend) => Some((TurnStatus::Completed, *ms, Some(wire::TurnSpend { input: spend.input, output: spend.output, cache_read: spend.cache_read, cache_write: spend.cache_write, cost: spend.cost }))),
                _ => None,
            };
            if let Some((status, duration_ms, spend)) = ended {
                let frames = self.frames.made(vec![wire::Event::TurnDone { status, error: None, duration_ms, usage: None, spend }]);
                self.tell(frames);
                if let Some(id) = self.conversation.take_made().pop() {
                    self.drawn.set_row(at, id);
                }
                continue;
            }
            let place = self.place_after(self.row_before(at));
            self.tell_row(at, place);
            // A call put in by hand is drawn as it was put in: its entry has no input to make what it shows of.
            if let Item::Tool(tool) | Item::Shell(tool) = &self.items[at] {
                let yours = matches!(self.items[at], Item::Shell(_));
                self.keep_call(tool.clone(), yours);
            }
        }
    }

    /// As if the frames of the line being heard made `item` too, which no row of the session is: a line the two read apart.
    #[cfg(test)]
    pub(crate) fn frames_made_more(&mut self, item: wire::Item) {
        let frames = self.frames.made(vec![wire::Event::ItemUpdated(item)]);
        self.tell(frames);
    }
}
