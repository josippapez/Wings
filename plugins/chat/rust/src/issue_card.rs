//! Calls that create an issue, move one or note on one in Wings Issues, drawn as cards (`issue_call.rs` reads them). Reading
//! one or listing them stays a quiet row (`issue_call::quiet_words`). The earlier status and an issue's title come from what
//! the chat saw before: an earlier `get`, `list`, `update` or `create` of that issue.

use wings_plugin::{
    format::truncate,
    host, task,
    ui::{Node, badge, button, card, icon, icons, muted, row, stack, text},
};

use crate::{
    chat::Chat,
    issue_call::{Done, Verb, call_of, issue_line, result_of},
    session::{Row, Tool},
    view::lead,
};

/// Lucide's `list-checks` and `square-plus`, in 24-point boxes.
const LIST_CHECKS: [&str; 5] = ["m3 17 2 2 4-4", "m3 7 2 2 4-4", "M13 6h8", "M13 12h8", "M13 18h8"];
const SQUARE_PLUS: [&str; 3] = ["M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z", "M8 12h8", "M12 8v8"];

/// The most of a note or a description a card quotes.
const QUOTED: usize = 240;

/// Whether the call is drawn as a card of its own: a write that has its answer.
pub fn is_card(tool: &Tool) -> bool {
    call_of(tool).is_some_and(|call| matches!(call.verb, Verb::Create | Verb::Update | Verb::Log) && result_of(tool, &call).is_some())
}

/// What the chat knew of an issue before the row at `at`.
#[derive(Default)]
struct Known {
    title: Option<String>,
    status: Option<String>,
}

fn known(c: &Chat, at: usize, key: &str) -> Known {
    for (_, row) in c.session.rows_in(..at).rev() {
        let Row::Call(tool) = row else { continue };
        let Some(call) = call_of(tool) else { continue };
        let Some((output, false)) = tool.output.as_ref().map(|(output, failed)| (output.as_str(), *failed)) else { continue };
        let found = match call.verb {
            Verb::Get | Verb::List => output.lines().filter_map(issue_line).find(|(found, ..)| found == key).map(|(_, status, title)| Known { title: Some(title), status: Some(status) }),
            Verb::Update => match result_of(tool, &call) {
                Some(Ok(Done::Moved { key: found, title, status })) if found == key => Some(Known { title: Some(title), status: Some(status) }),
                _ => None,
            },
            Verb::Create => match result_of(tool, &call) {
                Some(Ok(Done::Created { key: found })) if found == key => Some(Known { title: Some(call.title.clone()), status: Some(call.status.clone()).filter(|status| !status.is_empty()) }),
                _ => None,
            },
            Verb::Log => None,
        };
        if let Some(found) = found {
            return found;
        }
    }
    Known::default()
}

/// A status as a chip: its label, in its tone.
fn status_chip(status: &str) -> Node {
    let tone = match status {
        "in_progress" => Some("info"),
        "in_review" => Some("warn"),
        "done" => Some("success"),
        _ => None,
    };
    badge(status_label(status), tone)
}

fn open_button(key: &str, id: &str) -> Node {
    let key = key.to_owned();
    button("Open", "ghost", false, {
        let key = key.clone();
        move || {
            // Wings opens an issue's key in its Issues tab, as a click on one in a message does.
            let opening = host::open_link(&key);
            task::spawn(async move {
                let _ = opening.await;
            });
        }
    })
    .prop("size", "sm")
    .prop("title", "Open it in Issues")
    .key(format!("issue-open-{id}"))
}

/// The first line of the head: the mark, what happened, the issue's key and title, and Open.
fn head(mark: Node, said: &str, key: &str, title: &str, open: Option<Node>) -> Node {
    row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(lead(mark))
        .child(muted(said))
        .maybe((!key.is_empty()).then(|| text(key).prop("mono", true).prop("size", "small").prop("tone", "muted")))
        .child(stack().prop("grow", true).child(text(title).prop("weight", "medium").prop("truncate", true).prop("title", title)))
        .maybe(open)
}

fn first_line(said: &str) -> String {
    said.lines().map(|line| line.trim().trim_start_matches('#').trim()).find(|line| !line.is_empty()).map(|line| truncate(line, QUOTED)).unwrap_or_default()
}

/// The card for an issue call at `at` that `is_card`.
pub fn card_of(tool: &Tool, at: usize, c: &Chat) -> Node {
    let Some(call) = call_of(tool) else { return stack() };
    let Some(result) = result_of(tool, &call) else { return stack() };
    let id = tool.id.as_str();
    let (mark, body) = match result {
        Err(why) => {
            let said = match call.verb {
                Verb::Create => "Couldn't create an issue",
                Verb::Log => "Couldn't add a note to",
                _ => "Couldn't update",
            };
            let line = row()
                .prop("gap", "s")
                .prop("align", "baseline")
                .child(lead(text("✗").prop("tone", "danger")))
                .child(text(said).prop("tone", "danger"))
                .maybe((!call.key.is_empty()).then(|| text(call.key.as_str()).prop("mono", true).prop("size", "small")))
                .child(stack().prop("grow", true).child(muted(format!("· {why}")).prop("size", "small").prop("truncate", true).prop("title", why.as_str())));
            return card().prop("variant", "raised").key(format!("issue-{id}")).child(line);
        }
        Ok(Done::Created { key }) => {
            let mut facts = row().prop("gap", "s").prop("align", "center").prop("wrap", true);
            if !call.kind.is_empty() {
                facts = facts.child(badge(call.kind.as_str(), None));
            }
            if !call.status.is_empty() {
                facts = facts.child(status_chip(&call.status));
            }
            if !call.parent.is_empty() {
                facts = facts.child(muted(format!("under {}", call.parent.to_uppercase())).prop("size", "small"));
            }
            let quote = (!call.description.is_empty()).then(|| text(first_line(&call.description)).prop("size", "small"));
            let shown = quote.is_some() || !call.kind.is_empty() || !call.status.is_empty() || !call.parent.is_empty();
            (head(icon(24, 2.0, &SQUARE_PLUS), "Created", &key, &call.title, Some(open_button(&key, id))), shown.then(|| stack().prop("gap", "xs").maybe(quote).child(facts)))
        }
        Ok(Done::Moved { key, title, status }) => {
            let before = known(c, at, &key).status.filter(|before| *before != status);
            let moved = !call.status.is_empty();
            let line = if moved {
                let mut line = row().prop("gap", "s").prop("align", "center");
                if let Some(before) = before {
                    line = line.child(muted(status_label(&before)).prop("size", "small").prop("strike", true)).child(muted("→").prop("size", "small"));
                }
                Some(line.child(status_chip(&status)))
            } else if call.set.is_empty() {
                None
            } else {
                Some(row().child(muted(format!("Changed {}", call.set.join(", "))).prop("size", "small")))
            };
            (head(icon(24, 2.0, &LIST_CHECKS), if moved { "Moved" } else { "Updated" }, &key, &title, Some(open_button(&key, id))), line)
        }
        Ok(Done::Same { key }) => {
            let title = known(c, at, &key).title.unwrap_or_default();
            (head(icon(24, 2.0, &LIST_CHECKS), "Updated", &key, &title, Some(open_button(&key, id))), Some(row().child(muted("Already up to date").prop("size", "small"))))
        }
        Ok(Done::Noted { key }) => {
            let title = known(c, at, &key).title.unwrap_or_default();
            let note = (!call.text.is_empty()).then(|| text(truncate(call.text.trim(), QUOTED)).prop("size", "small").prop("clamp", true));
            (head(icon(24, 2.0, &icons::PENCIL), "Noted on", &key, &title, Some(open_button(&key, id))), note.map(|note| stack().child(note)))
        }
    };
    card().prop("variant", "raised").key(format!("issue-{id}")).child(stack().prop("gap", "s").child(mark).maybe(body.map(|body| row().child(lead(stack())).child(stack().prop("grow", true).child(body)))))
}

fn status_label(status: &str) -> String {
    match status {
        "todo" => "To do".to_owned(),
        "in_progress" => "In progress".to_owned(),
        "in_review" => "In review".to_owned(),
        "done" => "Done".to_owned(),
        "canceled" => "Canceled".to_owned(),
        other => other.to_owned(),
    }
}
