//! A refusal Claude Code can try again on another model: its `request_user_dialog` control request of the kind
//! `refusal_fallback_prompt`. Claude Code sends it only to a host that lists the kind in `supportedDialogKinds` on
//! `initialize` (`Session::opening`); without it a refusal ends as the plain error. The card offers Retry on the fallback
//! model, Edit prompt (your message goes back to the message box) and Cancel, and answers once, from the click.
//!
//! The payload (Claude Code 2.1.334): `originalModel`, `fallbackModel`, `apiRefusalCategory`, `guidanceText`,
//! `servedNotice { text, learnMoreUrl }` and `retractedMessageUuids`. The answer is `{ behavior: "completed", result }`
//! with the result `retry_fallback` or `edit_prompt`, or `{ behavior: "cancelled" }`.

use serde_json::{Value, json};
use wings_plugin::format::truncate;

use crate::session::{Item, Session, model_name};

/// The kind of dialog this page can show, as `initialize` lists it.
pub const KIND: &str = "refusal_fallback_prompt";

/// How much of Claude Code's texts the card keeps.
const KEPT: usize = 1_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    /// The request id Claude Code knows it by, which the answer carries.
    pub request: String,
    pub original: String,
    pub fallback: String,
    pub category: Option<String>,
    pub guidance: String,
    pub notice: Option<String>,
}

/// How you answer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Choice {
    Retry,
    Edit,
    Cancel,
}

impl Refusal {
    /// Reads the `control_request` line. None for another kind of dialog, and for one with no request id.
    pub fn parse(line: &Value) -> Option<Refusal> {
        let body = &line["request"];
        if body["subtype"] != "request_user_dialog" || body["dialog_kind"] != KIND {
            return None;
        }
        let payload = &body["payload"];
        let text = |key: &str| payload[key].as_str().map(str::trim).filter(|said| !said.is_empty()).map(|said| truncate(said, KEPT));
        Some(Refusal {
            request: line["request_id"].as_str()?.to_owned(),
            original: payload["originalModel"].as_str().unwrap_or_default().to_owned(),
            fallback: payload["fallbackModel"].as_str().unwrap_or_default().to_owned(),
            category: payload["apiRefusalCategory"].as_str().filter(|said| !said.is_empty()).map(str::to_owned),
            guidance: text("guidanceText").unwrap_or_default(),
            notice: payload["servedNotice"]["text"].as_str().map(str::trim).filter(|said| !said.is_empty()).map(|said| truncate(said, KEPT)),
        })
    }

    /// "Opus 5.5 declined this request."
    pub fn title(&self) -> String {
        match self.original.as_str() {
            "" => "The model declined this request".to_owned(),
            model => format!("{} declined this request", model_name(model)),
        }
    }

    /// The model the retry runs on, as its button says.
    pub fn fallback_name(&self) -> String {
        match self.fallback.as_str() {
            "" => "another model".to_owned(),
            model => model_name(model),
        }
    }
}

fn answer_line(request: &str, choice: Choice) -> String {
    let response = match choice {
        Choice::Retry => json!({ "behavior": "completed", "result": "retry_fallback" }),
        Choice::Edit => json!({ "behavior": "completed", "result": "edit_prompt" }),
        Choice::Cancel => json!({ "behavior": "cancelled" }),
    };
    format!("{}\n", json!({ "type": "control_response", "response": { "subtype": "success", "request_id": request, "response": response } }))
}

impl Session {
    /// The line that answers the refusal `request` with `choice`, which takes the card away and leaves a note of it in the
    /// conversation. Edit takes the conversation back to before your last message and gives its text to the message box.
    /// None when there is no such question waiting.
    pub fn answer_refusal(&mut self, request: &str, choice: Choice) -> Option<String> {
        let at = self.ops.refusals.iter().position(|asked| asked.request == request)?;
        let asked = self.ops.refusals.remove(at);
        let said = match choice {
            Choice::Retry => format!("You chose to retry on {}.", asked.fallback_name()),
            Choice::Edit => "You chose to edit your message.".to_owned(),
            Choice::Cancel => "You cancelled.".to_owned(),
        };
        self.items.push(Item::Note(asked.title(), said));
        if choice == Choice::Edit {
            if let Some(prompt) = self.prompts.last().cloned() {
                if let Some(Item::User(said) | Item::UserImages(said, _)) = self.items.get(prompt.at) {
                    self.restored = Some(said.clone());
                }
                self.cut(prompt.at);
            }
        }
        Some(answer_line(request, choice))
    }

    /// Takes the question away when Claude Code no longer needs the answer: the turn was stopped, or another client answered.
    pub fn withdraw_refusal(&mut self, request: &str) {
        self.ops.refusals.retain(|asked| asked.request != request);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The request as Claude Code 2.1.334's `refusal_fallback_prompt` dialog defines it.
    fn dialog() -> Value {
        json!({ "type": "control_request", "request_id": "d1", "request": { "subtype": "request_user_dialog", "dialog_kind": "refusal_fallback_prompt",
            "payload": { "originalModel": "claude-opus-5-5", "fallbackModel": "claude-sonnet-5-5", "apiRefusalCategory": "cyber",
                "guidanceText": "Rephrase it, or try the fallback model.", "servedNotice": { "text": "Served by a safer model." }, "retractedMessageUuids": ["m1"] } } })
    }

    fn sent(line: &str) -> Value {
        serde_json::from_str(line.trim()).unwrap()
    }

    #[test]
    fn the_chat_declares_the_dialog_so_claude_code_asks_instead_of_failing() {
        let opening: Vec<Value> = Session::opening(None, None, None, false).lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(opening[0]["request"]["supportedDialogKinds"], json!(["refusal_fallback_prompt", "fable_overage_consent_prompt", "auto_mode_server_fallback"]));
    }

    #[test]
    fn a_refusal_dialog_waits_as_a_card_and_alerts_once() {
        let mut session = Session::default();
        session.hear(&dialog());
        let [asked] = session.ops.refusals.as_slice() else { panic!("one card") };
        assert_eq!((asked.title().as_str(), asked.fallback_name().as_str(), asked.guidance.as_str()), ("Opus 5.5 declined this request", "Sonnet 5.5", "Rephrase it, or try the fallback model."));
        assert_eq!(session.alerts.len(), 1);
        session.hear(&json!({ "type": "control_cancel_request", "request_id": "d1" }));
        assert!(session.ops.refusals.is_empty());
    }

    #[test]
    fn retry_and_cancel_answer_in_the_shape_claude_code_reads() {
        let mut session = Session::default();
        session.hear(&dialog());
        let line = sent(&session.answer_refusal("d1", Choice::Retry).expect("an answer"));
        assert_eq!((&line["response"]["request_id"], &line["response"]["response"]), (&json!("d1"), &json!({ "behavior": "completed", "result": "retry_fallback" })));
        assert!(matches!(session.items.last(), Some(Item::Note(_, said)) if said.contains("Sonnet 5.5")));
        assert_eq!(session.answer_refusal("d1", Choice::Retry), None, "answered once");
        session.hear(&dialog());
        let line = sent(&session.answer_refusal("d1", Choice::Cancel).unwrap());
        assert_eq!(line["response"]["response"], json!({ "behavior": "cancelled" }));
    }

    #[test]
    fn edit_prompt_puts_your_refused_message_back_in_the_message_box() {
        let mut session = Session::default();
        session.send("Explain the exploit", &[], 1, 1);
        session.hear(&dialog());
        let line = sent(&session.answer_refusal("d1", Choice::Edit).unwrap());
        assert_eq!(line["response"]["response"], json!({ "behavior": "completed", "result": "edit_prompt" }));
        assert_eq!(session.restored.as_deref(), Some("Explain the exploit"));
        assert!(session.items.iter().all(|item| !matches!(item, Item::User(_))), "{:?}", session.items);
    }
}
