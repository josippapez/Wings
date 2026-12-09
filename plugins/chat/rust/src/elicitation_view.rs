//! The card for what an MCP server asks you (`elicitation.rs`): its message, then the form to fill or the link to open,
//! with Submit (or Open and continue), Decline and Cancel. It sits at the foot of the conversation while Claude waits.

use wings_plugin::{
    host,
    ui::{Node, button, checkbox, confirm, muted, notice, row, select, stack, text, text_input},
};

use wings_plugin::session_provider::{Effect, FieldInput, Question, Request, RequestKind};

use crate::{
    chat::{self, Chat},
    elicitation::{Action, Elicitation},
};

/// A card for each form the conversation has open, oldest first.
pub fn cards(c: &Chat) -> Vec<Node> {
    c.session
        .conversation
        .requests
        .iter()
        .filter(|request| request.kind == RequestKind::Form)
        .filter_map(|request| Some(card(request, c.session.ops.elicitations.iter().find(|asked| asked.request == request.id)?)))
        .collect()
}

/// The form's card from its request: the message, then its fields, its link or why it can't be shown, and its options by
/// what they do. What you typed and whether it can be sent are the chat's own (`asked`).
fn card(request: &Request, asked: &Elicitation) -> Node {
    let mut body = vec![text(request.detail.as_deref().unwrap_or_default())];
    if let Some(url) = &request.url {
        body.push(text(url.as_str()).prop("mono", true).prop("size", "small").prop("truncate", true).prop("title", url.as_str()));
        body.push(muted("It opens in your browser. Check the address first.").prop("size", "small"));
    } else if let Some(why) = request.reason.as_deref().filter(|_| request.caution) {
        body.push(notice("warn", why));
    } else {
        body.extend(request.questions.iter().map(|question| field_node(asked, question)));
        // What stops Submit, so a disabled button isn't a mystery. A missing required field is not said before you have
        // done anything: its label already says it is required, and the button's tooltip says which.
        if let Err(why) = asked.content() {
            if !why.ends_with(" is required.") {
                body.push(muted(why).prop("size", "small"));
            }
        }
    }
    // Cancel, the quieter Decline, then the one that goes ahead, at the right as a dialog's are.
    let buttons = request.options.iter().map(|option| {
        let id = request.id.clone();
        match option.effect {
            Effect::AllowOnce if request.url.is_some() => button(option.label.as_str(), "default", false, move || open_and_continue(&id)),
            Effect::AllowOnce => {
                let ready = asked.content();
                let held = ready.as_ref().err().cloned().unwrap_or_default();
                button(option.label.as_str(), "default", false, move || answer(&id, Action::Accept)).prop("disabled", ready.is_err()).prop("title", held)
            }
            Effect::Deny => button(option.label.as_str(), "outline", false, move || answer(&id, Action::Decline)),
            _ => button(option.label.as_str(), "ghost", false, move || answer(&id, Action::Cancel)),
        }
    });
    let actions = row().prop("grow", true).prop("gap", "s").prop("justify", "end").children(buttons);
    confirm(request.title.as_str(), body, [actions]).key(format!("elicitation-{}", request.id))
}

/// One field of the form: its control, and what the server says about it.
fn field_node(asked: &Elicitation, question: &Question) -> Node {
    let (request, key) = (asked.request.clone(), question.id.clone());
    let label = if question.required { format!("{} (required)", question.text) } else { question.text.clone() };
    let value = asked.value(&question.id);
    let control = match question.input {
        _ if !question.options.is_empty() => {
            let first = if question.required { "Choose" } else { "None" };
            let options: Vec<(String, String)> =
                std::iter::once((String::new(), first.to_owned())).chain(question.options.iter().map(|option| (option.value.clone().unwrap_or_else(|| option.label.clone()), option.label.clone()))).collect();
            select(&label, &options, value, move |picked| edit(&request, &key, picked.to_owned()))
        }
        Some(FieldInput::Boolean) => checkbox(label.as_str(), value == "true", move |on| edit(&request, &key, on.to_string())),
        Some(FieldInput::Number | FieldInput::Integer) => {
            let whole = question.input == Some(FieldInput::Integer);
            text_input(&label, value, move |said| edit(&request, &key, said)).prop("placeholder", if whole { "A whole number" } else { "A number" })
        }
        _ => text_input(&label, value, move |said| edit(&request, &key, said)),
    };
    // A checkbox names itself; a box or a menu gets its name over it.
    let name = (question.input != Some(FieldInput::Boolean) || !question.options.is_empty()).then(|| text(label.as_str()).prop("size", "small").prop("weight", "medium"));
    let said = question.description.as_deref().filter(|said| !said.is_empty()).map(|said| muted(said).prop("size", "small"));
    stack().prop("gap", "xs").key(question.id.as_str()).maybe(name).child(control).maybe(said)
}

fn edit(request: &str, key: &str, value: String) {
    chat::with(|c| c.session.edit_elicitation(request, key, value));
}

/// Answers with `action`: one write, from the click.
fn answer(request: &str, action: Action) {
    let request = request.to_owned();
    chat::write(move |c, _| c.session.answer_elicitation(&request, action));
}

/// Opens the server's link and tells it you did, from the one click.
fn open_and_continue(request: &str) {
    let url = chat::with(|c| c.session.ops.elicitations.iter().find(|asked| asked.request == request).and_then(|asked| asked.url().map(str::to_owned)));
    if let Some(url) = url {
        host::open_url(&url);
        answer(request, Action::Accept);
    }
}
