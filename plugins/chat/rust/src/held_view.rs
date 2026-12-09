//! The card for a message another session sent that Claude Code holds back (`held.rs`): who sent it, what it says, why it
//! is held, and Deny, Deliver and Always deliver. It sits at the foot of the conversation while it waits.

use wings_plugin::ui::{Node, button, confirm, muted, row, text};

use crate::{
    chat,
    held::{Decision, Held},
};

/// A card for each held message, oldest first.
pub fn cards(c: &chat::Chat) -> Vec<Node> {
    c.session.ops.held.iter().map(card).collect()
}

/// Why Claude Code holds it, in a line.
fn why(held: &Held) -> &'static str {
    match held.cause.as_deref() {
        Some("explicit-setting" | "managed-setting" | "repo-setting") => "Your settings hold messages from other sessions, so only Deny works here.",
        Some("invalid-setting") => "A setting for messages from other sessions is not valid, so they are held and only Deny works here.",
        Some("mode-mismatch") => "Its session runs in another permission mode than this chat.",
        Some("no-mode-asserted") => "Its session didn't say which permission mode it runs in.",
        Some("bypass-default") => "This chat runs commands without asking, so messages from other sessions are held.",
        _ => "Claude Code holds it until you answer.",
    }
}

fn card(held: &Held) -> Node {
    let mut body = vec![muted("Another session sent this to Claude. Claude hasn't read it.").prop("size", "small")];
    if let Some(name) = &held.name {
        // Apart from Wings' own words: a sender could write one of its sentences into its name.
        body.push(row().prop("gap", "s").prop("align", "baseline").child(muted("Name it gives itself").prop("size", "small")).child(text(name.as_str()).prop("mono", true).prop("size", "small").prop("grow", true)));
    }
    body.push(text(held.text.as_str()).prop("mono", true).prop("size", "small"));
    if held.partial {
        body.push(muted("This is part of what it says: some of it is cut or can't be shown here.").prop("size", "small"));
    }
    body.push(muted(why(held)).prop("size", "small"));
    let (deny, deliver, always) = (held.id.clone(), held.id.clone(), held.id.clone());
    let busy = held.answering;
    let always_button = held.always.as_ref().map(|scope| {
        let who = if scope == "anyone" { "anyone" } else { "your own sessions" };
        let risk = if held.class == "bypass" { " This chat runs commands without asking, so what they send acts without your approval." } else { "" };
        button("Always deliver", "outline", false, move || decide(&always, Decision::Always)).prop("disabled", busy).prop("title", format!("Deliver this and every message from {who} in this chat from now on.{risk}"))
    });
    let actions = row()
        .prop("grow", true)
        .prop("gap", "s")
        .prop("justify", "end")
        .child(button("Deny", "outline", false, move || decide(&deny, Decision::Deny)).prop("disabled", busy))
        .maybe(always_button)
        .maybe(held.can_deliver.then(|| button("Deliver", "default", false, move || decide(&deliver, Decision::Deliver)).prop("disabled", busy)));
    confirm(format!("Message from {}", held.from), body, [actions]).key(format!("held-{}", held.id))
}

/// Answers with `decision`: one write, from the click.
fn decide(hold: &str, decision: Decision) {
    let hold = hold.to_owned();
    chat::write(move |c, _| c.session.decide_held(&hold, decision));
}
