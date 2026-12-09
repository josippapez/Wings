//! Claude Code's session as `wings.session.v1` frames (`claude_code_parse::frames`), and the frames of the rows the chat
//! makes of its own (`RowFrames::row`).

use serde_json::Value;
use wings_plugin::session_provider::{self as wire, ItemBody, ItemStatus, NoticeLevel, ToolAction};

use super::Item;

pub use claude_code_parse::frames::{Frames, Place, action, ask_title, user_body};

pub(crate) trait RowFrames {
    fn row(&mut self, item: &Item, id: Option<String>, place: Place, now: u64) -> Option<(String, Vec<wire::Frame>)>;
}

impl RowFrames for Frames {
    /// A row the session made of its own, as `item` (`id` when it has one already, as a row it changed), placed at `place`,
    /// with its id. Nothing for a row no frame says (a card, a turn's
    /// end, which `turn.done` says).
    fn row(&mut self, item: &Item, id: Option<String>, place: Place, now: u64) -> Option<(String, Vec<wire::Frame>)> {
        let done = |failed: bool| if failed { ItemStatus::Failed } else { ItemStatus::Done };
        // A call, and a command of yours, is the item its own id names.
        let id = id.or_else(|| if let Item::Tool(tool) | Item::Shell(tool) = item { Some(tool.id.clone()) } else { None });
        let (status, body, pictures) = match item {
            Item::Error(text) | Item::Notice(text) => {
                let level = if matches!(item, Item::Error(_)) { NoticeLevel::Error } else { NoticeLevel::Info };
                let id = id.unwrap_or_else(|| format!("notice-{}", self.next_seq()));
                let frames = self.frames(vec![wire::Event::Notice { level, text: text.clone(), retry_at: None, id: Some(id.clone()), after: place.wire() }]);
                return Some((id, frames));
            }
            Item::User(text) => (ItemStatus::Done, user_body(text), Vec::new()),
            Item::UserImages(text, pictures) => (ItemStatus::Done, user_body(text), pictures.clone()),
            Item::Text(text) => (ItemStatus::Done, ItemBody::AssistantMessage { text: text.clone(), phase: None }, Vec::new()),
            Item::Images(pictures) => (ItemStatus::Done, ItemBody::AssistantMessage { text: String::new(), phase: None }, pictures.clone()),
            Item::Thought(text, ms) => (ItemStatus::Done, ItemBody::Reasoning { text: Some(text.clone()), summary: None, tokens: None, duration_ms: (*ms > 0).then_some(*ms) }, Vec::new()),
            Item::Report(report) => (
                ItemStatus::Done,
                ItemBody::Subagent { name: report.name.clone(), session: report.from.clone(), summary: Some(report.text.clone()), note: report.note.clone() },
                Vec::new(),
            ),
            Item::Tool(tool) | Item::Shell(tool) => (
                tool.output.as_ref().map_or(ItemStatus::Running, |(_, failed)| done(*failed)),
                ItemBody::Tool {
                    name: tool.name.clone(),
                    action: if matches!(item, Item::Shell(_)) { ToolAction::Run } else { action(&tool.name) },
                    title: tool.summary.clone(),
                    // The session's row keeps the input only as what it shows (`Tool::input`), not as the JSON Claude sent, so
                    // the conversation's input is what the line that made the call said (`said`): a row told again leaves it.
                    input: Value::Null,
                    output: tool.output.as_ref().map(|(output, _)| output.clone()),
                    exit_code: None,
                    summary: None,
                    by_person: matches!(item, Item::Shell(_)),
                },
                tool.images.clone(),
            ),
            Item::Note(title, text) => (ItemStatus::Done, ItemBody::Note { title: title.clone(), text: text.clone() }, Vec::new()),
            Item::Divider(text) => (ItemStatus::Done, ItemBody::Divider { text: text.clone() }, Vec::new()),
            Item::Finished(job) => (
                done(job.failed()),
                ItemBody::Job {
                    job: job.kind.to_lowercase(),
                    title: job.description.clone(),
                    outcome: job.status.clone(),
                    duration_ms: job.took,
                    report: Some(job.report.clone()).filter(|report| !report.is_empty()),
                    call: Some(job.call.clone()).filter(|call| !call.is_empty()),
                    task: Some(job.task.clone()).filter(|task| !task.is_empty()),
                },
                Vec::new(),
            ),
            Item::Allowed(what, detail) => (ItemStatus::Done, ItemBody::Allowed { what: what.clone(), detail: detail.clone() }, Vec::new()),
            Item::Ask(_) | Item::Stopped | Item::Worked(..) => return None,
        };
        Some(self.placed(id, status, now, body, pictures, place))
    }
}
