//! The card for a refusal Claude Code can try again on another model (`refusal.rs`): who declined and what Claude Code
//! says about it, with Cancel, Edit prompt and Retry on the fallback model. It sits at the foot of the conversation.

use wings_plugin::ui::{Node, button, confirm, muted, notice, row, text};

use crate::{
    chat::{self, Chat},
    refusal::{Choice, Refusal},
};

/// A card for each refusal waiting, oldest first.
pub fn cards(c: &Chat) -> Vec<Node> {
    c.session.ops.refusals.iter().map(card).collect()
}

fn card(asked: &Refusal) -> Node {
    let mut body = Vec::new();
    if !asked.guidance.is_empty() {
        body.push(text(asked.guidance.as_str()));
    }
    if let Some(served) = &asked.notice {
        body.push(notice("info", served.as_str()));
    }
    if let Some(category) = &asked.category {
        body.push(muted(format!("Reason: {category}")).prop("size", "small"));
    }
    if body.is_empty() {
        body.push(text("Claude can try again on another model, or you can change your message first."));
    }
    let (cancel, edit, retry) = (asked.request.clone(), asked.request.clone(), asked.request.clone());
    // Cancel, the quieter Edit prompt, then the one that goes ahead, at the right as a dialog's are.
    let actions = row()
        .prop("grow", true)
        .prop("gap", "s")
        .prop("justify", "end")
        .child(button("Cancel", "ghost", false, move || answer(&cancel, Choice::Cancel)))
        .child(button("Edit prompt", "outline", false, move || answer(&edit, Choice::Edit)))
        .child(button(format!("Retry with {}", asked.fallback_name()), "default", false, move || answer(&retry, Choice::Retry)));
    confirm(asked.title(), body, [actions]).key(format!("refusal-{}", asked.request))
}

/// Answers with `choice`: one write, from the click. Edit also fills the message box with your message.
fn answer(request: &str, choice: Choice) {
    let request = request.to_owned();
    chat::write(move |c, _| {
        let line = c.session.answer_refusal(&request, choice);
        if let Some(said) = c.session.restored.take() {
            c.draft = said;
            c.keep_steps();
        }
        line
    });
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use wings_plugin::{host, task};

    use super::*;
    use crate::chat::with;

    #[test]
    fn edit_prompt_asks_claude_code_to_rewind_once_the_turn_is_over_and_fills_the_message_box() {
        let calls = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let kept = calls.clone();
        host::testing::answer(move |method, params| {
            if method == "processWrite" {
                kept.borrow_mut().push(params["text"].as_str().unwrap().to_owned());
            }
            Ok(Value::Null)
        });
        let process = host::spawn("claude", &[], "/work/shop", "", |_| {});
        let run = with(|c| {
            c.session = crate::session::Session::default();
            c.draft.clear();
            c.input = Some(process.input().into());
            c.session.send("Explain the exploit", &[], 1, 1);
            c.run
        });
        chat::hear(run, &json!({ "type": "control_request", "request_id": "d1", "request": { "subtype": "request_user_dialog", "dialog_kind": crate::refusal::KIND, "payload": {} } }));
        answer("d1", Choice::Edit);
        task::block_on(async {});
        let rewinds = || calls.borrow().iter().filter(|text| text.contains("rewind_conversation")).count();
        assert!(calls.borrow().iter().any(|text| text.contains("edit_prompt")));
        assert_eq!(rewinds(), 0, "Claude Code refuses a rewind while the turn runs");

        chat::hear(run, &json!({ "type": "result", "subtype": "success", "is_error": false, "stop_reason": "refusal", "result": "" }));
        task::block_on(async {});
        assert_eq!(rewinds(), 1);
        // As Claude Code 2.1.358 answers one sent within some 30 ms of the result.
        chat::hear(run, &json!({ "type": "control_response", "response": { "subtype": "success", "request_id": crate::session::REWIND_CONVERSATION,
            "response": { "rewound": false, "prefillText": null, "precedingAssistantUuid": null, "error": "turn running", "reason": "turn_running" } } }));
        task::block_on(async {});
        host::testing::fire_timers();
        task::block_on(async {});
        assert_eq!(rewinds(), 2, "asked again");
        assert!(!with(|c| c.session.items.iter().any(|item| matches!(item, crate::session::Item::Error(_)))));
        chat::hear(run, &json!({ "type": "control_response", "response": { "subtype": "success", "request_id": crate::session::REWIND_CONVERSATION,
            "response": { "rewound": true, "targetMessageUuid": with(|c| c.session.prompts[0].uuid.clone()), "prefillText": "Explain the exploit" } } }));
        assert_eq!(with(|c| (c.draft.clone(), c.session.items.len())), ("Explain the exploit".to_owned(), 0));
    }
}
