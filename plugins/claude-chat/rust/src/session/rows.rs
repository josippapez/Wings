//! Which entry of the conversation each row of the session is (`Session::rows`). Every row the session adds has one, made
//! as the row is: what a line's frames make is paired with the rows that line's parts add, part by part, and a row only the
//! session makes (a notice it reads from Claude Code's own lines, a background task's end, an error of the chat's) is told
//! to the conversation as a frame of its own, in its place. The view draws messages and replies from the entry.

use super::*;
#[cfg(any(feature = "chat", test))]
use crate::conversation::Entry;
#[cfg(any(feature = "chat", test))]
use wings_plugin::session_provider::{self as wire, ItemBody, ItemStatus, NoticeLevel, TurnStatus};

/// What kind of row a row is, on both sides: a row is only ever paired with an entry of its kind.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Slot {
    User,
    Reply,
    Pictures,
    Thought,
    Report,
    Tool,
    Shell,
    Error,
    Notice,
    Note,
    Divider,
    Job,
    Allowed,
    Stopped,
    Worked,
}

impl Slot {
    fn of(item: &Item) -> Option<Self> {
        Some(match item {
            Item::User(_) | Item::UserImages(..) => Self::User,
            Item::Text(_) => Self::Reply,
            Item::Images(_) => Self::Pictures,
            Item::Thought(..) => Self::Thought,
            Item::Report(_) => Self::Report,
            Item::Tool(_) => Self::Tool,
            Item::Shell(_) => Self::Shell,
            Item::Error(_) => Self::Error,
            Item::Notice(_) => Self::Notice,
            Item::Note(..) => Self::Note,
            Item::Divider(_) => Self::Divider,
            Item::Finished(_) => Self::Job,
            Item::Allowed(..) => Self::Allowed,
            Item::Stopped => Self::Stopped,
            Item::Worked(..) => Self::Worked,
            // A card, drawn from the conversation's open request.
            Item::Ask(_) => return None,
        })
    }

    #[cfg(any(feature = "chat", test))]
    fn of_entry(entry: &Entry) -> Option<Self> {
        Some(match entry {
            Entry::Item(item) => match &item.body {
                ItemBody::UserMessage { from: None, .. } => Self::User,
                ItemBody::UserMessage { .. } | ItemBody::Note { .. } => Self::Note,
                ItemBody::AssistantMessage { text, .. } if text.is_empty() && !item.pictures.is_empty() => Self::Pictures,
                ItemBody::AssistantMessage { .. } => Self::Reply,
                ItemBody::Reasoning { .. } => Self::Thought,
                ItemBody::Subagent { .. } => Self::Report,
                ItemBody::Tool { by_person: false, .. } => Self::Tool,
                ItemBody::Tool { .. } => Self::Shell,
                ItemBody::Divider { .. } | ItemBody::Compaction { .. } => Self::Divider,
                ItemBody::Job { .. } => Self::Job,
                ItemBody::Allowed { .. } => Self::Allowed,
                ItemBody::FileChange { .. } | ItemBody::Plan { .. } => return None,
            },
            Entry::Notice { level: NoticeLevel::Error, .. } | Entry::TurnEnded { status: TurnStatus::Failed, .. } => Self::Error,
            Entry::Notice { .. } => Self::Notice,
            Entry::TurnEnded { status: TurnStatus::Interrupted, .. } => Self::Stopped,
            Entry::TurnEnded { .. } => Self::Worked,
        })
    }

    /// Rows only a line's frames make: the session never tells one of these of its own.
    fn framed(self) -> bool {
        matches!(self, Self::User | Self::Reply | Self::Pictures | Self::Thought | Self::Report | Self::Tool | Self::Stopped | Self::Worked)
    }
}

/// The row a call's entry is drawn as, made from the conversation's item alone: its line, what its input holds beyond the
/// line (`Detail`), its input whole, what it printed and the pictures it gave back. The view's model of a call, which
/// `check_rows` holds to the session's own row of it.
#[cfg(any(feature = "chat", test))]
pub(crate) fn tool_of(item: &wire::Item) -> Option<Tool> {
    let ItemBody::Tool { name, title, input, output, by_person: false, .. } = &item.body else {
        return None;
    };
    Some(Tool {
        id: item.id.clone(),
        name: name.clone(),
        summary: title.clone(),
        output: output.clone().map(|said| (said, item.status == ItemStatus::Failed)),
        detail: detail(name, input),
        input: input_of(name, input),
        images: item.pictures.clone(),
    })
}

/// Whether the conversation's `entry` says what the session's `item` says.
#[cfg(any(feature = "chat", test))]
fn same(item: &Item, entry: &Entry) -> bool {
    let row = match entry {
        Entry::Item(row) => row,
        Entry::Notice { level, text, .. } => {
            return match item {
                Item::Error(said) => *level == NoticeLevel::Error && said == text,
                Item::Notice(said) => *level != NoticeLevel::Error && said == text,
                _ => false,
            };
        }
        Entry::TurnEnded { status, error, duration_ms, .. } => {
            return match (item, status) {
                (Item::Error(said), TurnStatus::Failed) => Some(said) == error.as_ref(),
                (Item::Stopped, TurnStatus::Interrupted) => true,
                (Item::Worked(ms, _), TurnStatus::Completed) => ms == duration_ms,
                _ => false,
            };
        }
    };
    let output = |tool: &Tool, output: &Option<String>| tool.output.as_ref().map(|(said, _)| said) == output.as_ref() && tool.images == row.pictures;
    match (item, &row.body) {
        (Item::User(said), ItemBody::UserMessage { text, from: None, .. }) => said == text && row.pictures.is_empty(),
        (Item::UserImages(said, pictures), ItemBody::UserMessage { text, from: None, .. }) => said == text && *pictures == row.pictures,
        (Item::Text(said), ItemBody::AssistantMessage { text, .. }) => said == text,
        (Item::Images(pictures), ItemBody::AssistantMessage { text, .. }) => text.is_empty() && *pictures == row.pictures,
        (Item::Thought(said, ms), ItemBody::Reasoning { text, duration_ms, .. }) => Some(said) == text.as_ref() && *ms == duration_ms.unwrap_or(0),
        (Item::Report(report), ItemBody::Subagent { name, session, summary, note }) => {
            report.from == *session && report.name == *name && Some(&report.text) == summary.as_ref() && report.note == *note
        }
        // A call's line can say when a task runs in place of its input (`scheduled.rs`): a call is told by its id.
        (Item::Tool(tool), ItemBody::Tool { by_person: false, output: out, .. }) => tool.id == row.id && output(tool, out),
        (Item::Shell(tool), ItemBody::Tool { by_person: true, title, output: out, .. }) => tool.summary == *title && output(tool, out),
        (Item::Note(from, said), ItemBody::UserMessage { text, from: Some(who), .. }) => from == who && said == text,
        (Item::Note(title, said), ItemBody::Note { title: named, text }) => title == named && said == text,
        (Item::Divider(said), ItemBody::Divider { text }) => said == text,
        (Item::Divider(said), ItemBody::Compaction { trigger, tokens_before, tokens_after, .. }) => *said == notices::compacted(trigger.as_deref(), *tokens_before, *tokens_after),
        (Item::Finished(job), ItemBody::Job { title, outcome, duration_ms, report, call, .. }) => {
            job.description == *title && job.status == *outcome && job.took == *duration_ms && job.report == report.clone().unwrap_or_default() && job.call == call.clone().unwrap_or_default()
        }
        (Item::Allowed(what, said), ItemBody::Allowed { what: allowed, detail }) => what == allowed && said == detail,
        _ => false,
    }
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

impl Session {
    /// The conversation's item the row at `at` of `items` is drawn from, when it is one.
    #[cfg(any(feature = "chat", test))]
    pub fn row(&self, at: usize) -> Option<&wire::Item> {
        self.conversation.item(self.rows.get(&at)?)
    }

    /// The id of the conversation's entry the row at `at` is, when it has one.
    pub fn entry_id(&self, at: usize) -> Option<&str> {
        self.rows.get(&at).map(String::as_str)
    }

    /// The row that is the conversation's entry `id`, when the session has one.
    pub fn row_of(&self, id: &str) -> Option<usize> {
        self.rows.iter().find(|(_, of)| *of == id).map(|(at, _)| *at)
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
            let after = self.place_after(self.row_before(at));
            if let Some((id, frames)) = self.frames.row(&self.items[at], None, after, self.now) {
                self.tell(frames);
                self.conversation.take_made();
                self.rows.insert(at, id);
            }
        }
    }

    /// The row at `at` is `item` now, in the conversation too.
    pub fn replace_row(&mut self, at: usize, item: Item) {
        self.items[at] = item;
        self.said_again(at);
    }

    /// The row at `at` changed: its entry says what it says now.
    pub(crate) fn said_again(&mut self, at: usize) {
        #[cfg(any(feature = "chat", test))]
        if let Some(id) = self.rows.get(&at).cloned() {
            if let Some((_, mut frames)) = self.frames.row(&self.items[at], Some(id.clone()), None, self.now) {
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
        let after = self.place_after(self.row_before(at));
        let (id, frames) = self.frames.row_as(body, after, self.now);
        self.tell(frames);
        self.conversation.take_made();
        self.rows.insert(at, id);
    }

    /// The entry of the nearest row before `at` that has one, or "" (the very start) when none does.
    pub(super) fn row_before(&self, at: usize) -> String {
        (0..at).rev().find_map(|at| self.rows.get(&at).cloned()).unwrap_or_default()
    }

    /// Where a new entry goes to come right after the entry `id` ("" for the very start): nowhere to say when that is the end.
    #[cfg(any(feature = "chat", test))]
    fn place_after(&self, id: String) -> Option<String> {
        let last = self.conversation.entries.last().map(Entry::id);
        (last.unwrap_or_default() != id).then_some(id)
    }

    /// The conversation is cut back to the entry `after`, or to nothing.
    pub(super) fn said_cut(&mut self, after: Option<String>) {
        #[cfg(any(feature = "chat", test))]
        {
            let frames = self.frames.cut(after);
            self.tell(frames);
        }
        #[cfg(not(any(feature = "chat", test)))]
        let _ = after;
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
                wire::Event::ItemsCut { .. } => {
                    self.calls.clear();
                    None
                }
                _ => None,
            };
            self.conversation.frame(frame);
            // A call's row as the view draws it, made again from its entry each time the entry changes.
            if let Some(call) = id.and_then(|id| self.conversation.item(&id)).and_then(tool_of) {
                self.calls.insert(call.id.clone(), call);
            }
        }
    }

    /// The rows the view walks: one for each of the conversation's entries that is a row. A row is told to the conversation
    /// in its place (`pair`, `insert_row`), so the entries' order is the rows' (`check_rows` holds them to it), and the walk
    /// goes by the rows' places. A card waiting on you has no entry: the view draws it at the end of its turn.
    #[cfg(any(feature = "chat", test))]
    pub fn walk(&self) -> Walk<'_> {
        Walk { rows: &self.rows, end: self.items.len() }
    }

    /// The call at `at` as the view draws it: made from its entry in the conversation, or the session's `tool` for a row
    /// with none (a subagent's, one a test put in).
    #[cfg(any(feature = "chat", test))]
    pub fn call<'a>(&'a self, at: usize, tool: &'a Tool) -> &'a Tool {
        self.rows.get(&at).and_then(|id| self.calls.get(id)).unwrap_or(tool)
    }

    /// Pairs each row from `from` on that has no entry yet with the first entry of its kind that says the same among those
    /// just made, or else, for a row the session makes of its own, tells the conversation of it, right after the row
    /// before it. A row of a kind only frames make that none says (a line read apart) keeps none, and draws from the session.
    #[cfg(any(feature = "chat", test))]
    pub(super) fn pair(&mut self, from: usize) {
        let mut made: Vec<Option<String>> = self.conversation.take_made().into_iter().map(Some).collect();
        let from = self.low.map_or(from, |low| low.min(from));
        let mut after: Option<String> = None;
        for at in from..self.items.len() {
            if let Some(id) = self.rows.get(&at) {
                after = Some(id.clone());
                continue;
            }
            let Some(slot) = Slot::of(&self.items[at]) else { continue };
            let item = &self.items[at];
            let found = made.iter_mut().find(|id| id.as_deref().and_then(|id| self.conversation.entry(id)).is_some_and(|entry| Slot::of_entry(entry) == Some(slot) && same(item, entry)));
            if let Some(id) = found.and_then(Option::take) {
                self.rows.insert(at, id.clone());
                after = Some(id);
                continue;
            }
            if slot.framed() {
                continue;
            }
            let place = self.place_after(after.clone().unwrap_or_else(|| self.row_before(at)));
            if let Some((id, frames)) = self.frames.row(&self.items[at], None, place, self.now) {
                self.tell(frames);
                self.conversation.take_made();
                self.rows.insert(at, id.clone());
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
        let checked = if self.items.len() < 200 { 0 } else { from };
        for at in checked..self.items.len() {
            let item = &self.items[at];
            if Slot::of(item).is_none() || (at < from && !self.rows.contains_key(&at)) {
                continue;
            }
            let entry = self.rows.get(&at).and_then(|id| self.conversation.entry(id));
            if let (Item::Tool(tool), Some(Entry::Item(row))) = (item, entry) {
                assert_eq!(tool_of(row).as_ref(), Some(tool), "row {at}'s call as the conversation has it after {line}");
            }
            assert!(entry.is_some_and(|entry| same(item, entry)), "row {at} is {item:?} in the session and {entry:?} in the conversation after {line}: rows {:?}, entries {:?}", self.rows, self.conversation.entries.iter().map(Entry::id).collect::<Vec<_>>());
        }
        // The view walks the rows that are entries, by their places: the entries' own order, with one row for each entry
        // (a call told twice, one id, is the same entry at each of its rows). Checked while the session is short, as the
        // rows are.
        if checked > 0 {
            return;
        }
        let at: HashMap<&str, usize> = self.conversation.entries.iter().enumerate().map(|(n, entry)| (entry.id(), n)).collect();
        let mut seen = HashSet::new();
        let order: Vec<Option<usize>> = self.rows.values().filter(|id| seen.insert(id.as_str())).map(|id| at.get(id.as_str()).copied()).collect();
        assert!(order.iter().all(Option::is_some) && order.windows(2).all(|pair| pair[0] < pair[1]), "the rows aren't in the entries' order after {line}: rows {:?}, entries {:?}", self.rows, self.conversation.entries.iter().map(Entry::id).collect::<Vec<_>>());
    }

    /// The rows are `items`, put in by hand, each with its entry.
    #[cfg(test)]
    pub(crate) fn set_rows(&mut self, items: Vec<Item>) {
        self.said_cut(None);
        self.rows.clear();
        self.items = items;
        self.rows_by_hand();
    }

    /// Gives each row a test put in by hand its entry, as the stream would have: what the view walks.
    #[cfg(test)]
    pub(crate) fn rows_by_hand(&mut self) {
        for at in 0..self.items.len() {
            if self.rows.contains_key(&at) {
                continue;
            }
            let ended = match &self.items[at] {
                Item::Stopped => Some((TurnStatus::Interrupted, 0)),
                Item::Worked(ms, _) => Some((TurnStatus::Completed, *ms)),
                _ => None,
            };
            if let Some((status, duration_ms)) = ended {
                let frames = self.frames.made(vec![wire::Event::TurnDone { status, error: None, duration_ms, usage: None, spend: None }]);
                self.tell(frames);
                if let Some(id) = self.conversation.take_made().pop() {
                    self.rows.insert(at, id);
                }
                continue;
            }
            let place = self.place_after(self.row_before(at));
            // A call's entry is under the call's id, as the stream's are.
            let id = match &self.items[at] {
                Item::Tool(tool) => Some(tool.id.clone()),
                _ => None,
            };
            if let Some((id, frames)) = self.frames.row(&self.items[at], id, place, self.now) {
                self.tell(frames);
                self.conversation.take_made();
                self.rows.insert(at, id);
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
