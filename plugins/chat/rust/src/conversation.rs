//! A conversation as the chat will draw any provider's session: folded from `wings.session.v1` frames alone, with no word
//! of Claude Code's. The chat keeps one beside its `Session` (`Session::conversation`). The view draws the messages and
//! replies from it, and the plan, the open requests and the closed ones read it too, while `Session::items` still decides
//! the order of the rows; the parity tests (`session/parity_tests.rs`) hold the two together.

use std::collections::{HashMap, VecDeque};

use crate::session::{OUTPUT_KEPT, Place, cut};
use wings_plugin::session_provider::{self as wire, DeltaField, ItemBody, ItemStatus, NoticeLevel, SessionState, TurnStatus};

/// One row of the conversation, in the order the frames made them, each with an id of its own.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    /// An item, as its last `item.updated` and the deltas since made it.
    Item(wire::Item),
    /// A `notice`: under its own id, or else one named after its frame.
    Notice { id: String, level: NoticeLevel, text: String },
    /// Where a turn ended, and how, named after its frame.
    TurnEnded { id: String, status: TurnStatus, error: Option<String>, duration_ms: u64, spend: Option<wire::TurnSpend> },
}

impl Entry {
    pub fn id(&self) -> &str {
        match self {
            Entry::Item(item) => &item.id,
            Entry::Notice { id, .. } | Entry::TurnEnded { id, .. } => id,
        }
    }
}

/// How many closed requests a conversation keeps.
const CLOSED_KEPT: usize = 200;

#[derive(Debug, Default)]
pub struct Conversation {
    pub session: String,
    pub model: Option<String>,
    pub mode: Option<String>,
    pub title: Option<String>,
    /// The title is one the person gave, which the agent's doesn't replace.
    pub titled: bool,
    pub entries: Vec<Entry>,
    /// The requests still open, in the order they opened.
    pub requests: Vec<wire::Request>,
    /// The requests that closed, oldest first, as they were asked, with how. Only `neutral.rs` reads them, to tell an allow from
    /// a deny by the option picked; the plan pills and the plan page (`plan_doc.rs`) read the open requests and the call's output.
    pub closed: VecDeque<wire::ClosedRequest>,
    pub tasks: Vec<wire::Task>,
    /// Each field as last said; limits by their label.
    pub usage: wire::Usage,
    /// The provider's last `session.status`.
    pub state: Option<SessionState>,
    /// Between `turn.started` and `turn.done`.
    pub turn_open: bool,
    pub suggestion: Option<String>,
    /// The last `seq` taken in; a frame at or below it is a replay.
    seq: u64,
    /// Where each entry is in `entries`, by id: a long session read back looked each one up along all the rows before it.
    at: HashMap<String, usize>,
    /// The ids of the entries made since `take_made`, in the order they were made: the session pairs its rows with them.
    made: Vec<String>,
}

impl Conversation {
    /// Takes in one frame. A replayed one (its `seq` already seen) changes nothing.
    pub fn frame(&mut self, frame: wire::Frame) {
        if frame.seq <= self.seq {
            return;
        }
        self.seq = frame.seq;
        self.session = frame.session;
        match frame.event {
            wire::Event::SessionStarted { model, mode, .. } => (self.model, self.mode) = (Some(model), Some(mode)),
            wire::Event::SessionTitle { title, chosen } => {
                if chosen || !self.titled {
                    self.title = Some(title);
                }
                self.titled |= chosen;
            }
            wire::Event::SessionStatus { state, .. } => {
                self.state = Some(state);
                if state == SessionState::Idle {
                    self.turn_open = false;
                }
            }
            wire::Event::TurnStarted => self.turn_open = true,
            wire::Event::ItemUpdated(item) => match self.at(&item.id) {
                Some(at) => {
                    // An item said whole after its text streamed in is made now, for the row it is.
                    self.made.push(item.id.clone());
                    self.entries[at] = Entry::Item(kept(item));
                }
                None => {
                    let place = Place::of_wire(item.after.as_deref());
                    self.place(Entry::Item(kept(item)), place);
                }
            },
            wire::Event::ItemDelta { id, field, offset, chunk } => self.delta(&id, field, offset as usize, &chunk),
            wire::Event::RequestOpened(request) => {
                self.requests.retain(|open| open.id != request.id);
                self.requests.push(request);
            }
            wire::Event::RequestClosed { id, outcome, option } => {
                if let Some(at) = self.requests.iter().position(|open| open.id == id) {
                    let request = self.requests.remove(at);
                    self.closed.push_back(wire::ClosedRequest { request, outcome, option });
                    // debt: the newest CLOSED_KEPT only, as a long session answers hundreds; older ones are the transcript's.
                    if self.closed.len() > CLOSED_KEPT {
                        self.closed.pop_front();
                    }
                }
            }
            wire::Event::Tasks(tasks) => self.tasks = tasks,
            wire::Event::Usage(usage) => self.merge(&usage),
            wire::Event::Notice { level, text, id, after, .. } => {
                let id = id.unwrap_or_else(|| format!("notice-{}", self.seq));
                match self.at(&id) {
                    Some(at) => self.entries[at] = Entry::Notice { id, level, text },
                    None => self.place(Entry::Notice { id, level, text }, Place::of_wire(after.as_deref())),
                }
            }
            wire::Event::ItemsCut { after } => {
                let keep = after.and_then(|after| self.at(&after)).map_or(0, |at| at + 1);
                self.entries.truncate(keep);
                self.index();
            }
            wire::Event::Suggestion { text } => self.suggestion = text,
            wire::Event::TurnDone { status, error, duration_ms, usage, spend } => {
                self.turn_open = false;
                if let Some(usage) = usage {
                    self.merge(&usage);
                }
                // An error the reply just before it already says is shown once, as the error.
                let said = |entry: &Entry| matches!(entry, Entry::Item(wire::Item { body: ItemBody::AssistantMessage { text, .. }, .. }) if Some(text.trim()) == error.as_deref().map(str::trim));
                if status == TurnStatus::Failed && self.entries.last().is_some_and(said) {
                    if let Some(Entry::Item(item)) = self.entries.pop() {
                        self.at.remove(&item.id);
                        self.made.retain(|made| *made != item.id);
                    }
                }
                let id = format!("turn-{}", self.seq);
                self.place(Entry::TurnEnded { id, status, error, duration_ms, spend }, Place::End);
            }
        }
    }

    /// A turn runs: one is open, or the provider says it works or waits on someone.
    pub fn working(&self) -> bool {
        self.turn_open || matches!(self.state, Some(SessionState::Working | SessionState::WaitingApproval | SessionState::WaitingInput | SessionState::Retrying))
    }

    /// The item `id`, as it stands.
    pub fn item(&self, id: &str) -> Option<&wire::Item> {
        match self.entries.get(self.at(id)?)? {
            Entry::Item(item) => Some(item),
            _ => None,
        }
    }

    /// Where the entry `id` is among `entries`.
    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.at(id)
    }

    /// The entry `id`, as it stands.
    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.entries.get(self.at(id)?)
    }

    /// The ids of the entries made since this was last asked, in the order they were made.
    pub fn take_made(&mut self) -> Vec<String> {
        std::mem::take(&mut self.made)
    }

    fn at(&self, id: &str) -> Option<usize> {
        self.at.get(id).copied()
    }

    /// Adds a new entry at `place`: after an entry that isn't there goes to the end.
    fn place(&mut self, entry: Entry, place: Place) {
        let id = entry.id().to_owned();
        self.made.push(id.clone());
        let at = match place {
            Place::Start => Some(0),
            Place::After(after) => self.at(&after).map(|at| at + 1),
            Place::End => None,
        };
        match at.filter(|at| *at < self.entries.len()) {
            Some(at) => {
                self.entries.insert(at, entry);
                self.index();
            }
            None => {
                self.at.insert(id, self.entries.len());
                self.entries.push(entry);
            }
        }
    }

    /// Where each entry is, again, after entries moved.
    fn index(&mut self) {
        self.at = self.entries.iter().enumerate().map(|(at, entry)| (entry.id().to_owned(), at)).collect();
    }

    /// More of an item's text at `offset` (UTF-8 bytes): what was there from the offset on is replaced, so a delta sent
    /// again lands where it did. Text for an item not heard of yet starts it, as running.
    fn delta(&mut self, id: &str, field: DeltaField, offset: usize, chunk: &str) {
        let at = match self.at(id) {
            Some(at) => at,
            None => {
                let body = match field {
                    DeltaField::Text => ItemBody::AssistantMessage { text: String::new(), phase: None },
                    DeltaField::Thinking => ItemBody::Reasoning { text: Some(String::new()), summary: None, tokens: None, duration_ms: None },
                    // Output goes to a call, which comes whole first.
                    DeltaField::Output => return,
                };
                self.place(Entry::Item(wire::Item { id: id.to_owned(), status: ItemStatus::Running, parent: None, at: 0, body, pictures: Vec::new(), after: None }), Place::End);
                self.entries.len() - 1
            }
        };
        let Entry::Item(item) = &mut self.entries[at] else { return };
        let text = match (&mut item.body, field) {
            (ItemBody::AssistantMessage { text, .. }, DeltaField::Text) => text,
            (ItemBody::Reasoning { text, .. }, DeltaField::Thinking) => text.get_or_insert_default(),
            (ItemBody::Tool { output, .. }, DeltaField::Output) => output.get_or_insert_default(),
            _ => return,
        };
        if offset <= text.len() && text.is_char_boundary(offset) {
            text.truncate(offset);
            text.push_str(chunk);
            if field == DeltaField::Output && text.len() > OUTPUT_KEPT {
                *text = cut(text, OUTPUT_KEPT);
            }
        }
    }

    fn merge(&mut self, usage: &wire::Usage) {
        let wire::Usage { context, tokens, cost, limits, cache_until } = usage;
        self.usage.context = context.or(self.usage.context);
        self.usage.tokens = tokens.or(self.usage.tokens);
        self.usage.cost = cost.or(self.usage.cost);
        self.usage.cache_until = cache_until.or(self.usage.cache_until);
        for limit in limits {
            self.usage.limits.retain(|kept| kept.label != limit.label);
            self.usage.limits.push(limit.clone());
        }
    }
}

/// The request a plan asks to be approved with, as a test opens it.
#[cfg(test)]
pub(crate) fn plan_request(id: &str, plan: &str) -> wire::Request {
    wire::Request {
        id: id.into(),
        kind: wire::RequestKind::Plan,
        item: None,
        title: "Claude's plan".into(),
        detail: Some(plan.into()),
        options: Vec::new(),
        questions: Vec::new(),
        feedback: false,
        reason: None,
        caution: false,
        at: None,
        edit: None,
        url: None,
    }
}

#[cfg(test)]
impl Conversation {
    /// Sets the context `(used, window)` and the limits `(label, percent used, resets at)` as a provider's frames would.
    pub fn set_usage(&mut self, context: Option<(u64, u64)>, limits: &[(&str, u64, Option<u64>)]) {
        self.usage.context = context.map(|(used, window)| wire::ContextUsage { used, window });
        self.usage.limits = limits.iter().map(|&(label, used, resets_at)| wire::Limit { label: label.into(), used: used as f64, resets_at }).collect();
    }
}

/// An item as the chat keeps it: a call's output and a thought cut as `Session` cuts them, so a long one isn't kept whole a
/// second time.
fn kept(mut item: wire::Item) -> wire::Item {
    if let ItemBody::Tool { output: Some(said), .. } | ItemBody::Reasoning { text: Some(said), .. } = &mut item.body {
        if said.len() > OUTPUT_KEPT {
            *said = cut(said, OUTPUT_KEPT);
        }
    }
    item
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wings_plugin::session_provider::ToolAction;

    use super::*;

    fn frame(seq: u64, event: wire::Event) -> wire::Frame {
        wire::Frame { session: "s".into(), seq, turn: None, event }
    }

    fn output(c: &Conversation) -> String {
        match &c.entries[0] {
            Entry::Item(wire::Item { body: ItemBody::Tool { output, .. }, .. }) => output.clone().unwrap_or_default(),
            other => panic!("{other:?}"),
        }
    }

    /// A request that closes leaves the open ones and is kept as it was asked, with how it closed.
    #[test]
    fn a_closed_request_is_kept_as_it_was_asked() {
        let request = |id: &str| plan_request(id, "# Plan");
        let mut c = Conversation::default();
        c.frame(frame(1, wire::Event::RequestOpened(request("r1"))));
        c.frame(frame(2, wire::Event::RequestOpened(request("r2"))));
        c.frame(frame(3, wire::Event::RequestClosed { id: "r1".into(), outcome: wire::Outcome::Answered, option: Some("keep".into()) }));
        // One that was never open closes nothing.
        c.frame(frame(4, wire::Event::RequestClosed { id: "gone".into(), outcome: wire::Outcome::Expired, option: None }));
        assert_eq!(c.requests.iter().map(|open| open.id.as_str()).collect::<Vec<_>>(), ["r2"]);
        assert_eq!(c.closed, [wire::ClosedRequest { request: request("r1"), outcome: wire::Outcome::Answered, option: Some("keep".into()) }]);
    }

    /// A call's output past what `Session` keeps is kept cut, whole or streamed.
    #[test]
    fn a_tool_output_over_the_limit_is_kept_cut() {
        let long = "x".repeat(OUTPUT_KEPT + 500);
        let tool = |output: Option<String>| wire::Item {
            id: "t1".into(),
            status: ItemStatus::Done,
            parent: None,
            at: 0,
            body: ItemBody::Tool { name: "Bash".into(), action: ToolAction::Run, title: "ls".into(), input: json!({}), output, exit_code: None, summary: None, by_person: false },
            pictures: Vec::new(),
            after: None,
        };
        let mut whole = Conversation::default();
        whole.frame(frame(1, wire::Event::ItemUpdated(tool(Some(long.clone())))));
        assert_eq!(output(&whole), cut(&long, OUTPUT_KEPT));
        let mut streamed = Conversation::default();
        streamed.frame(frame(1, wire::Event::ItemUpdated(tool(None))));
        streamed.frame(frame(2, wire::Event::ItemDelta { id: "t1".into(), field: DeltaField::Output, offset: 0, chunk: long.clone() }));
        assert_eq!(output(&streamed), cut(&long, OUTPUT_KEPT));
    }
}
