//! The cards for the dialogs of `dialogs.rs`: a model that runs on usage credits, and auto mode's billed classifier. Like the
//! refusal's card they sit at the foot of the conversation and answer once, from a click.

use wings_plugin::{
    host,
    ui::{Node, button, confirm, muted, row, text},
};

use crate::{
    chat::{self, Chat},
    dialogs::{AutoFallback, Choice, Consent},
};

/// A card for each dialog waiting, oldest first of each kind.
pub fn cards(c: &Chat) -> Vec<Node> {
    let ops = &c.session.ops;
    ops.consents.iter().map(consent).chain(ops.fallbacks.iter().map(fallback)).collect()
}

fn consent(asked: &Consent) -> Node {
    let mut body = vec![text(asked.body())];
    if let Some(hint) = asked.hint() {
        body.push(muted(hint).prop("size", "small"));
    }
    let id = |request: &str| request.to_owned();
    let mut actions = row().prop("grow", true).prop("gap", "s").prop("justify", "end");
    let not_now = id(&asked.request);
    actions = actions.child(button("Not now", "ghost", false, move || answer(&not_now, Choice::Cancel)));
    let switch = id(&asked.request);
    actions = actions.child(button("Switch to the default model", "outline", false, move || answer(&switch, Choice::SwitchDefault)));
    if let Some((label, enabled)) = asked.ask_admin() {
        let admin = id(&asked.request);
        actions = actions.child(button(label, "outline", false, move || answer(&admin, Choice::RequestAdmin)).disabled(!enabled));
    }
    if let Some(label) = asked.go_on() {
        let go = id(&asked.request);
        actions = actions.child(button(label, "default", false, move || answer(&go, Choice::Consent)));
    }
    confirm(asked.title(), body, [actions]).key(format!("dialog-{}", asked.request))
}

fn fallback(asked: &AutoFallback) -> Node {
    let mut body: Vec<Node> = asked.paragraphs.iter().map(|said| text(said.as_str())).collect();
    let mut actions = row().prop("grow", true).prop("gap", "s").prop("justify", "end");
    if let Some(url) = &asked.help_url {
        let url = url.clone();
        actions = actions.child(button("Learn more", "ghost", false, move || host::open_url(&url)));
    }
    let (stop, go) = (asked.request.clone(), asked.request.clone());
    actions = actions
        .child(button("Interrupt", "outline", false, move || answer(&stop, Choice::Interrupt)))
        .child(button("Continue", "default", false, move || answer(&go, Choice::Continue)));
    if body.is_empty() {
        body.push(muted("Auto mode switched to its built-in safety check."));
    }
    confirm(asked.title.as_str(), body, [actions]).key(format!("dialog-{}", asked.request))
}

/// Answers with `choice`: one write, from the click.
fn answer(request: &str, choice: Choice) {
    let request = request.to_owned();
    chat::write(move |c, _| c.session.answer_dialog(&request, choice));
}
