//! What an MCP server asks you in the middle of a turn (Claude Code's `elicitation` control request): a message with a form
//! to fill, or a link to open. Claude Code waits for the answer, so the chat shows a card for it and answers once, from
//! your click: Submit (or Open and continue for a link), Decline or Cancel.
//!
//! The form is the server's `requested_schema`: an object of string, number, integer, boolean and choice fields. A field of
//! another shape makes it a card that can only be declined or cancelled.

use serde_json::{Value, json};
use wings_plugin::{format::truncate, session_provider::Effect};

use crate::session::{Item, Session};

pub use claude_code_parse::elicitation::{Action, Elicitation};

/// What the conversation keeps of the exchange once it is answered: the title and the lines.
fn note(asked: &Elicitation, action: Action, content: Option<&Value>) -> Item {
    let said = match (action, content) {
        (Action::Accept, Some(Value::Object(content))) if !content.is_empty() => {
            let lines: Vec<String> = content.iter().map(|(key, value)| format!("{key}: {}", value.as_str().map_or_else(|| value.to_string(), str::to_owned))).collect();
            format!("You answered:\n{}", lines.join("\n"))
        }
        (Action::Accept, _) => "You accepted.".to_owned(),
        (Action::Decline, _) => "You declined.".to_owned(),
        (Action::Cancel, _) => "You cancelled.".to_owned(),
    };
    Item::Note(format!("{} asked: {}", asked.server, truncate(asked.message.lines().next().unwrap_or_default(), 60)), said)
}

/// The line that answers the request `request`.
fn answer_line(request: &str, action: Action, content: Option<Value>) -> String {
    let mut response = json!({ "action": action.word() });
    if let Some(content) = content {
        response["content"] = content;
    }
    crate::session::answer(request, response)
}

impl Session {
    /// The line that answers what the server asks with `action`, which takes the card away and leaves a note of it in the
    /// conversation. For Submit the form's fields go with it; None while they aren't ready, which the card says, and when
    /// there is no such question waiting.
    pub fn answer_elicitation(&mut self, request: &str, action: Action) -> Option<String> {
        let at = self.ops.elicitations.iter().position(|asked| asked.request == request)?;
        let content = self.ops.elicitations[at].answer_content(action).ok()?;
        let asked = self.ops.elicitations.remove(at);
        self.say(note(&asked, action, content.as_ref()));
        let effect = match action {
            Action::Accept => Effect::AllowOnce,
            Action::Decline => Effect::Deny,
            Action::Cancel => Effect::Other,
        };
        self.answered(request, Some(effect), None);
        Some(answer_line(request, action, content))
    }

    /// Takes the question away when Claude Code no longer needs the answer: the turn was stopped, or the server gave up.
    pub fn withdraw_elicitation(&mut self, request: &str) {
        self.ops.elicitations.retain(|asked| asked.request != request);
    }

    /// You typed or picked `value` in the field `key` of the question `request`.
    pub fn edit_elicitation(&mut self, request: &str, key: &str, value: String) {
        if let Some(asked) = self.ops.elicitations.iter_mut().find(|asked| asked.request == request) {
            asked.values.insert(key.to_owned(), value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use claude_code_parse::elicitation::Kind;

    /// What claude 2.1.327 printed for a form (read from its output), and for a link.
    fn form() -> Value {
        json!({ "type": "control_request", "request_id": "31ad4bf7", "request": { "subtype": "elicitation", "mcp_server_name": "elicit", "message": "Pick a flavour and count", "mode": "form",
            "requested_schema": { "type": "object", "properties": {
                "flavour": { "type": "string", "title": "Flavour", "enum": ["vanilla", "mint"] },
                "count": { "type": "number", "title": "Count" },
                "note": { "type": "string", "title": "Note", "description": "Anything else" },
                "hot": { "type": "boolean", "title": "Hot" } }, "required": ["flavour"] },
            "property_order": ["flavour", "count", "note", "hot"] } })
    }

    fn link() -> Value {
        json!({ "type": "control_request", "request_id": "7e11", "request": { "subtype": "elicitation", "mcp_server_name": "elicit", "message": "Sign in to continue", "mode": "url", "url": "https://example.com/login", "elicitation_id": "abc" } })
    }

    fn session_with(line: Value) -> Session {
        let mut session = Session::default();
        session.hear(&line);
        session
    }

    fn sent(line: &str) -> Value {
        serde_json::from_str(line.trim()).unwrap()
    }

    #[test]
    fn submit_sends_the_fields_filled_as_the_server_asked_for_them() {
        let mut session = session_with(form());
        for (key, value) in [("flavour", "mint"), ("count", "3"), ("hot", "true"), ("note", " hi ")] {
            session.edit_elicitation("31ad4bf7", key, value.into());
        }
        let line = sent(&session.answer_elicitation("31ad4bf7", Action::Accept).expect("an answer"));
        // The shape claude 2.1.327 handed its MCP server unchanged.
        assert_eq!(
            line,
            json!({ "type": "control_response", "response": { "subtype": "success", "request_id": "31ad4bf7",
                "response": { "action": "accept", "content": { "flavour": "mint", "count": 3, "hot": true, "note": "hi" } } } })
        );
        assert!(session.ops.elicitations.is_empty());
        let Some(Item::Note(title, said)) = session.items.last() else { panic!("a note") };
        assert_eq!(title, "elicit asked: Pick a flavour and count");
        assert!(said.starts_with("You answered:") && said.contains("flavour: mint") && said.contains("count: 3"));
    }

    #[test]
    fn submit_waits_for_a_required_field_and_for_numbers_that_are_numbers() {
        let mut session = session_with(form());
        assert_eq!(session.answer_elicitation("31ad4bf7", Action::Accept), None);
        assert_eq!(session.ops.elicitations[0].content(), Err("Flavour is required.".to_owned()));
        session.edit_elicitation("31ad4bf7", "flavour", "mint".into());
        session.edit_elicitation("31ad4bf7", "count", "three".into());
        assert_eq!(session.ops.elicitations[0].content(), Err("Count must be a number.".to_owned()));
        session.edit_elicitation("31ad4bf7", "count", "2.5".into());
        assert_eq!(session.ops.elicitations[0].content().unwrap()["count"], json!(2.5));
        session.edit_elicitation("31ad4bf7", "flavour", "chocolate".into());
        assert_eq!(session.ops.elicitations[0].content(), Err("Pick one of the choices for Flavour.".to_owned()));
        // Nothing was sent, so the card is still there.
        assert_eq!(session.ops.elicitations.len(), 1);
    }

    #[test]
    fn declining_and_cancelling_send_no_content_and_need_no_fields() {
        for (action, word) in [(Action::Decline, "decline"), (Action::Cancel, "cancel")] {
            let mut session = session_with(form());
            let line = sent(&session.answer_elicitation("31ad4bf7", action).expect("an answer"));
            assert_eq!(line["response"], json!({ "subtype": "success", "request_id": "31ad4bf7", "response": { "action": word } }));
            assert!(session.ops.elicitations.is_empty());
            // One answer a question: a second click on a card that is gone sends nothing.
            assert_eq!(session.answer_elicitation("31ad4bf7", action), None);
        }
    }

    #[test]
    fn a_link_is_accepted_without_content_and_only_when_it_is_https() {
        let mut session = session_with(link());
        assert_eq!(session.ops.elicitations[0].url(), Some("https://example.com/login"));
        let line = sent(&session.answer_elicitation("7e11", Action::Accept).expect("an answer"));
        assert_eq!(line["response"]["response"], json!({ "action": "accept" }));
        let mut plain = link();
        plain["request"]["url"] = json!("http://example.com/login");
        let mut session = session_with(plain);
        assert_eq!(session.ops.elicitations[0].url(), None);
        assert_eq!(session.answer_elicitation("7e11", Action::Accept), None);
        assert!(session.answer_elicitation("7e11", Action::Decline).is_some());
    }

    #[test]
    fn a_form_with_a_field_this_page_cant_show_can_still_be_declined() {
        let mut odd = form();
        odd["request"]["requested_schema"]["properties"]["tags"] = json!({ "type": "array", "title": "Tags", "items": { "type": "string" } });
        odd["request"].as_object_mut().unwrap().remove("property_order");
        let mut session = session_with(odd);
        assert!(matches!(&session.ops.elicitations[0].kind, Kind::Other(why) if why.contains("Tags")));
        assert_eq!(session.answer_elicitation("31ad4bf7", Action::Accept), None);
        assert!(session.answer_elicitation("31ad4bf7", Action::Decline).is_some());
    }

    #[test]
    fn the_server_withdrawing_or_a_stopped_turn_takes_the_card_away() {
        let mut session = session_with(form());
        session.hear(&json!({ "type": "control_cancel_request", "request_id": "31ad4bf7" }));
        assert!(session.ops.elicitations.is_empty());
    }

    #[test]
    fn a_question_tells_you_once_and_isnt_a_message_of_yours() {
        let mut session = Session::default();
        let heard = session.hear(&form());
        assert_eq!(heard.alerts.len(), 1);
        assert_eq!(heard.alerts[0].0, "elicit asks you");
        assert!(session.items.is_empty());
    }
}
