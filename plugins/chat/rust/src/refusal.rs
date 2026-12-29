//! A refusal Claude Code can try again on another model: its `request_user_dialog` control request of the kind
//! `refusal_fallback_prompt`. Claude Code sends it only to a host that lists the kind in `supportedDialogKinds` on
//! `initialize` (`Session::opening`); without it a refusal ends as the plain error. The card offers Retry on the fallback
//! model, Edit prompt (your message goes back to the message box) and Cancel, and answers once, from the click.
//!
//! After `edit_prompt` Claude Code (2.1.358) ends the turn and keeps the refused message, so the next one is refused with
//! it. The chat asks it to rewind to before the message (`take_back`), which it does only once the turn is over. That is
//! some 30 ms after it printed the turn's result, and until then it answers `turn_running`, so the chat asks again.
//!
//! The payload (Claude Code 2.1.334): `originalModel`, `fallbackModel`, `apiRefusalCategory`, `guidanceText`,
//! `servedNotice { text, learnMoreUrl }` and `retractedMessageUuids`. The answer is `{ behavior: "completed", result }`
//! with the result `retry_fallback` or `edit_prompt`, or `{ behavior: "cancelled" }`.

use serde_json::json;

use crate::session::{Command, Item, Session};

pub use claude_code_parse::refusal::{KIND, Refusal};

/// How long to wait before asking again (ms), and how often to ask in all.
pub const TAKE_BACK_WAIT: u32 = 100;
const TAKE_BACK_MOST: u32 = 20;

/// How you answer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Choice {
    Retry,
    Edit,
    Cancel,
}

fn answer_line(request: &str, choice: Choice) -> String {
    let response = match choice {
        Choice::Retry => json!({ "behavior": "completed", "result": "retry_fallback" }),
        Choice::Edit => json!({ "behavior": "completed", "result": "edit_prompt" }),
        Choice::Cancel => json!({ "behavior": "cancelled" }),
    };
    crate::session::answer(request, response)
}

impl Session {
    /// The line that answers the refusal `request` with `choice`, which takes the card away and leaves a note of it in the
    /// conversation. Edit has the conversation go back to before your last message once the turn is over (`take_back`),
    /// which gives its text to the message box. None when there is no such question waiting.
    pub fn answer_refusal(&mut self, request: &str, choice: Choice) -> Option<String> {
        let at = self.ops.refusals.iter().position(|asked| asked.request == request)?;
        let asked = self.ops.refusals.remove(at);
        let said = match choice {
            Choice::Retry => format!("You chose to retry on {}.", asked.fallback_name()),
            Choice::Edit => "You chose to edit your message.".to_owned(),
            Choice::Cancel => "You cancelled.".to_owned(),
        };
        self.say(Item::Note(asked.title(), said));
        if choice == Choice::Edit {
            let last = self.items.iter().enumerate().rev().find_map(|(at, item)| match item {
                Item::User(said) | Item::UserImages(said, _) => Some((at, said.clone())),
                _ => None,
            });
            match (last, self.prompts.last()) {
                (Some((at, _)), Some(prompt)) if prompt.at == at => self.refused = Some(prompt.uuid.clone()),
                // One read back from the transcript that Claude read mid-turn has no uuid here: a rewind would go back to
                // the message before it, so its text is only given back.
                (Some((_, said)), _) => self.restored = Some(said),
                (None, _) => {}
            }
        }
        Some(answer_line(request, choice))
    }

    /// The request that takes the message you chose to edit out of Claude Code's conversation, once its turn is over. Its
    /// answer cuts the message here and gives its text to the message box, as a rewind's does. None when a message came
    /// after it.
    pub fn take_back(&mut self) -> Option<Command> {
        let uuid = self.refused.take()?;
        let asked = self.taking_back.take().filter(|(known, _)| *known == uuid).map_or(0, |(_, asked)| asked);
        self.prompts.last().filter(|prompt| prompt.uuid == uuid)?;
        self.taking_back = Some((uuid.clone(), asked + 1));
        Some(Command::RewindConversation { seen: uuid.clone(), uuid })
    }

    /// Claude Code answered `take_back` that the turn still runs: the message waits to be asked for again. False when the
    /// rewind was not `take_back`'s, or was asked `TAKE_BACK_MOST` times, so its failure is told.
    pub(crate) fn take_back_later(&mut self) -> bool {
        let Some((uuid, _)) = self.taking_back.as_ref().filter(|(_, asked)| *asked < TAKE_BACK_MOST && self.rewind.is_none()) else {
            return false;
        };
        self.refused = Some(uuid.clone());
        self.take_back_again = true;
        true
    }

    /// Takes the question away when Claude Code no longer needs the answer: the turn was stopped, or another client answered.
    pub fn withdraw_refusal(&mut self, request: &str) {
        self.ops.refusals.retain(|asked| asked.request != request);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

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
        let heard = session.hear(&dialog());
        let [asked] = session.ops.refusals.as_slice() else { panic!("one card") };
        assert_eq!((asked.title().as_str(), asked.fallback_name().as_str(), asked.guidance.as_str()), ("Opus 5.5 declined this request", "Sonnet 5.5", "Rephrase it, or try the fallback model."));
        assert_eq!(heard.alerts.len(), 1);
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

    /// The end of the turn after `edit_prompt`, as Claude Code 2.1.358 prints it.
    fn turn_over(session: &mut Session) -> crate::session::Heard {
        session.hear(&json!({ "type": "result", "subtype": "success", "is_error": false, "stop_reason": "refusal", "result": "" }))
    }

    #[test]
    fn edit_prompt_takes_the_refused_message_out_of_claude_codes_conversation_and_back_to_the_message_box() {
        let mut session = Session::default();
        session.send("Release it", &[], 1, 1);
        session.queue("Explain the exploit", Vec::new(), 1, 2);
        let uuid = session.queued[0].uuid.clone();
        // Read mid-turn, then refused, tried once more and refused again, which is when it asks.
        session.hear(&json!({ "type": "user", "isReplay": true, "uuid": uuid, "message": { "role": "user", "content": "Explain the exploit" } }));
        session.hear(&json!({ "type": "system", "subtype": "informational", "content": "Opus 5.6's safeguards stopped the response above · continuing once with that noted" }));
        session.hear(&json!({ "type": "user", "uuid": "n1", "isSynthetic": true, "refusal_retry": true, "message": { "role": "user", "content": [{ "type": "text", "text": "Your response above was stopped by a safety classifier" }] } }));
        session.hear(&dialog());
        let line = sent(&session.answer_refusal("d1", Choice::Edit).unwrap());
        assert_eq!(line["response"]["response"], json!({ "behavior": "completed", "result": "edit_prompt" }));

        assert!(turn_over(&mut session).ended);
        assert_eq!(session.take_back(), Some(Command::RewindConversation { uuid: uuid.clone(), seen: uuid.clone() }));
        assert_eq!(session.take_back(), None, "asked once");
        let heard = session.hear(&json!({ "type": "control_response", "response": { "subtype": "success", "request_id": crate::session::REWIND_CONVERSATION,
            "response": { "rewound": true, "targetMessageUuid": uuid, "prefillText": "Explain the exploit" } } }));
        assert_eq!(heard.restored.as_deref(), Some("Explain the exploit"));
        assert_eq!(session.items, [Item::User("Release it".into())]);
    }

    #[test]
    fn a_take_back_that_stays_refused_is_told_in_the_end() {
        let mut session = Session::default();
        session.send("Explain the exploit", &[], 1, 1);
        session.hear(&dialog());
        session.answer_refusal("d1", Choice::Edit).unwrap();
        // As Claude Code 2.1.358 ends the turn too: its diagnostic is no error of yours.
        session.hear(&json!({ "type": "result", "subtype": "error_during_execution", "is_error": true, "errors": ["[ede_diagnostic] result_type=user last_content_type=n/a stop_reason=refusal"] }));
        assert!(!session.items.iter().any(|item| matches!(item, Item::Error(_))), "{:?}", session.items);
        let busy = json!({ "type": "control_response", "response": { "subtype": "success", "request_id": crate::session::REWIND_CONVERSATION,
            "response": { "rewound": false, "error": "turn running", "reason": "turn_running" } } });
        let mut asked = 0;
        while session.take_back().is_some() {
            asked += 1;
            assert_eq!(session.hear(&busy).take_back_again, asked < TAKE_BACK_MOST);
        }
        assert_eq!(asked, TAKE_BACK_MOST);
        assert_eq!(session.items.last(), Some(&Item::Error("Couldn't restore the conversation: turn running".into())));
    }

    #[test]
    fn edit_prompt_leaves_the_conversation_when_a_later_message_is_in_it() {
        let mut session = Session::default();
        session.send("Explain the exploit", &[], 1, 1);
        session.hear(&dialog());
        session.answer_refusal("d1", Choice::Edit).unwrap();
        session.send("Something else", &[], 1, 2);
        assert_eq!(session.take_back(), None);
    }

    #[test]
    fn edit_prompt_only_gives_back_the_text_of_a_message_it_has_no_uuid_of() {
        let mut session = Session::default();
        session.send("Release it", &[], 1, 1);
        session.items.push(Item::User("Explain the exploit".into()));
        session.hear(&dialog());
        session.answer_refusal("d1", Choice::Edit).unwrap();
        assert_eq!(session.restored.as_deref(), Some("Explain the exploit"));
        assert_eq!(session.take_back(), None);
    }
}
