//! A session whose provider sends `wings.session.v1` frames itself, as any provider but the Claude Code the chat reads
//! line by line does: each frame goes into the conversation, and the rows the view walks follow its entries, one row an
//! entry, in the entries' order. Cards are the requests it opens, the checklist and usage are the conversation's own.

use super::*;
use crate::conversation::Entry;
use wings_plugin::session_provider::{self as wire, ItemBody, NoticeLevel, TurnStatus};

impl Session {
    /// Takes in one frame of the session's provider.
    pub fn frame(&mut self, frame: wire::Frame) {
        let event = frame.event.clone();
        self.conversation.take_made();
        self.tell(vec![frame]);
        let made = self.conversation.take_made();
        match event {
            wire::Event::SessionStarted { model, mode, .. } => {
                self.id = Some(self.conversation.session.clone());
                (self.model, self.mode) = (Some(model), Some(mode));
            }
            wire::Event::SessionTitle { .. } => (self.title, self.titled) = (self.conversation.title.clone(), self.conversation.titled),
            wire::Event::ItemsCut { .. } => self.follow_cut(),
            wire::Event::ItemDelta { id, .. } => self.follow_entry(&id),
            wire::Event::RequestOpened(request) => self.asked(&request),
            wire::Event::RequestClosed { id, outcome, option } => {
                let allowed = self.conversation.closed.iter().rev().find(|closed| closed.request.id == id).and_then(|closed| closed.request.options.iter().find(|known| option.as_deref() == Some(known.id.as_str()))).is_some_and(|known| {
                    matches!(known.effect, wire::Effect::AllowOnce | wire::Effect::AllowSession | wire::Effect::AllowAlways)
                });
                if let Some(ask) = self.pending(&id) {
                    ask.answer = Some(outcome == wire::Outcome::Answered && allowed);
                }
            }
            wire::Event::Usage(_) | wire::Event::TurnDone { .. } => {
                self.context = self.conversation.usage.context.map(|context| (context.used, context.window));
                self.cost = self.conversation.usage.cost.unwrap_or(self.cost);
            }
            wire::Event::Suggestion { text } => self.suggestion = text,
            _ => {}
        }
        for id in made {
            self.follow_entry(&id);
        }
        self.working = self.conversation.working();
        if !self.working {
            self.stopping = false;
        }
    }

    /// The row of the conversation's entry `id` says what the entry says now; an entry with no row yet gets one, right after
    /// the row of the entry before it.
    fn follow_entry(&mut self, id: &str) {
        let Some(entry) = self.conversation.entry(id) else { return };
        let Some(item) = item_of(entry) else { return };
        if let Some(at) = self.row_of(id) {
            self.items[at] = item;
            return;
        }
        let place = self.conversation.entries.iter().position(|entry| entry.id() == id).unwrap_or(0);
        let before = self.conversation.entries[..place].iter().rev().find_map(|entry| self.row_of(entry.id()));
        let at = before.map_or(0, |at| at + 1);
        if at >= self.items.len() {
            self.rows.insert(self.items.len(), id.to_owned());
            self.items.push(item);
        } else {
            self.insert_item(at, item);
            self.rows.insert(at, id.to_owned());
        }
    }

    /// The conversation was cut back: the rows of the entries that went go with them, and every row after the first of them.
    fn follow_cut(&mut self) {
        let gone = self.rows.iter().find(|(_, id)| self.conversation.entry(id).is_none()).map(|(at, _)| *at);
        if let Some(at) = gone {
            self.items.truncate(at);
            self.rows.retain(|of, _| *of < at);
            self.done.retain(|of, _| *of < at);
            self.prompts.retain(|prompt| prompt.at < at);
        }
    }

    /// A request opened: its card waits at the end of its turn, with the call it is about.
    fn asked(&mut self, request: &wire::Request) {
        let call = request.item.as_deref().and_then(|id| self.conversation.item(id));
        let (tool, input) = match call.map(|item| &item.body) {
            Some(ItemBody::Tool { name, input, .. }) => (name.clone(), input.clone()),
            _ => (String::new(), Value::Null),
        };
        self.items.push(Item::Ask(Ask {
            request: request.id.clone(),
            tool,
            summary: request.title.clone(),
            detail: request.detail.clone().unwrap_or_default(),
            cut_short: false,
            reason: request.reason.clone(),
            caution: request.caution,
            suggestions: Vec::new(),
            input,
            preview: Default::default(),
            asked: request.at.unwrap_or(self.now),
            answer: None,
            helper: None,
        }));
    }
}

/// The row the conversation's `entry` is drawn as. None for an entry no row is (a file change, a plan).
fn item_of(entry: &Entry) -> Option<Item> {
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
        ItemBody::Tool { by_person: false, .. } => Item::Tool(rows::tool_of(item)?),
        ItemBody::Tool { .. } => Item::Shell(rows::tool_of(item)?),
        ItemBody::Divider { text } => Item::Divider(text.clone()),
        ItemBody::Compaction { trigger, tokens_before, tokens_after, .. } => Item::Divider(notices::compacted(trigger.as_deref(), *tokens_before, *tokens_after)),
        ItemBody::Job { .. } => Item::Finished(rows::job_of(item)?),
        ItemBody::Allowed { what, detail } => Item::Allowed(what.clone(), detail.clone()),
        ItemBody::FileChange { .. } | ItemBody::Plan { .. } => return None,
    })
}
