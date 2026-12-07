//! A conversation as the chat will draw any provider's session: folded from `wings.session.v1` frames alone, with no word
//! of Claude Code's. Test-only for now: the parity tests (`session/parity_tests.rs`) hold it against `Session` until the
//! view's surfaces move onto it, one at a time.

use wings_plugin::session_provider::{self as wire, DeltaField, ItemBody, ItemStatus, NoticeLevel, SessionState, TurnStatus};

/// One row of the conversation, in the order the frames made them.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    /// An item, as its last `item.updated` and the deltas since made it.
    Item(wire::Item),
    /// A `notice`, which has no id.
    Notice { level: NoticeLevel, text: String },
    /// Where a turn ended, and how.
    TurnEnded { status: TurnStatus, error: Option<String>, duration_ms: u64 },
}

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
}

impl Conversation {
    /// Takes in one frame. A replayed one (its `seq` already seen) changes nothing.
    pub fn frame(&mut self, frame: &wire::Frame) {
        if frame.seq <= self.seq {
            return;
        }
        self.seq = frame.seq;
        self.session = frame.session.clone();
        match &frame.event {
            wire::Event::SessionStarted { model, mode, .. } => (self.model, self.mode) = (Some(model.clone()), Some(mode.clone())),
            wire::Event::SessionTitle { title, chosen } => {
                if *chosen || !self.titled {
                    self.title = Some(title.clone());
                }
                self.titled |= chosen;
            }
            wire::Event::SessionStatus { state, .. } => {
                self.state = Some(*state);
                if *state == SessionState::Idle {
                    self.turn_open = false;
                }
            }
            wire::Event::TurnStarted => self.turn_open = true,
            wire::Event::ItemUpdated(item) => match self.at(&item.id) {
                Some(at) => self.entries[at] = Entry::Item(item.clone()),
                None => self.entries.push(Entry::Item(item.clone())),
            },
            wire::Event::ItemDelta { id, field, offset, chunk } => self.delta(id, *field, *offset as usize, chunk),
            wire::Event::RequestOpened(request) => {
                self.requests.retain(|open| open.id != request.id);
                self.requests.push(request.clone());
            }
            wire::Event::RequestClosed { id, .. } => self.requests.retain(|open| open.id != *id),
            wire::Event::Tasks(tasks) => self.tasks = tasks.clone(),
            wire::Event::Usage(usage) => self.merge(usage),
            wire::Event::Notice { level, text, .. } => self.entries.push(Entry::Notice { level: *level, text: text.clone() }),
            wire::Event::Suggestion { text } => self.suggestion = text.clone(),
            wire::Event::TurnDone { status, error, duration_ms, usage } => {
                self.turn_open = false;
                if let Some(usage) = usage {
                    self.merge(usage);
                }
                // An error the reply just before it already says is shown once, as the error.
                let said = |entry: &Entry| matches!(entry, Entry::Item(wire::Item { body: ItemBody::AssistantMessage { text, .. }, .. }) if Some(text.trim()) == error.as_deref().map(str::trim));
                if *status == TurnStatus::Failed && self.entries.last().is_some_and(said) {
                    self.entries.pop();
                }
                self.entries.push(Entry::TurnEnded { status: *status, error: error.clone(), duration_ms: *duration_ms });
            }
        }
    }

    /// A turn runs: one is open, or the provider says it works or waits on someone.
    pub fn working(&self) -> bool {
        self.turn_open || matches!(self.state, Some(SessionState::Working | SessionState::WaitingApproval | SessionState::WaitingInput | SessionState::Retrying))
    }

    fn at(&self, id: &str) -> Option<usize> {
        self.entries.iter().position(|entry| matches!(entry, Entry::Item(item) if item.id == id))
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
                self.entries.push(Entry::Item(wire::Item { id: id.to_owned(), status: ItemStatus::Running, parent: None, at: 0, body }));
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
        }
    }

    fn merge(&mut self, usage: &wire::Usage) {
        let wire::Usage { context, tokens, cost, limits } = usage;
        self.usage.context = context.or(self.usage.context);
        self.usage.tokens = tokens.or(self.usage.tokens);
        self.usage.cost = cost.or(self.usage.cost);
        for limit in limits {
            self.usage.limits.retain(|kept| kept.label != limit.label);
            self.usage.limits.push(limit.clone());
        }
    }
}
