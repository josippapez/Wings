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
            let shown = c.session.items.len();
            c.open_steps.retain(|first| *first < shown);
        }
        line
    });
}
