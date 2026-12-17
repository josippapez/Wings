//! Calls that create an issue, move one or note on one in Wings Issues, drawn as lines of an actions card (`issue_call.rs`
//! reads them). Reading one or listing them stays a quiet row (`issue_call::quiet_words`). The earlier status and an issue's
//! title come from what the chat saw before: an earlier `get`, `list`, `update` or `create` of that issue.

use wings_plugin::{
    format::truncate,
    host, task,
    ui::{Node, badge, icon, icons, muted, row, stack, text},
};

use crate::{
    chat::Chat,
    issue_call::{Done, Verb, call_of, issue_line, result_of},
    session::{Row, Tool},
    view::{act_line, lead, open_mark},
};

/// Lucide's `list-checks` and `square-plus`, in 24-point boxes.
const LIST_CHECKS: [&str; 5] = ["m3 17 2 2 4-4", "m3 7 2 2 4-4", "M13 6h8", "M13 12h8", "M13 18h8"];
const SQUARE_PLUS: [&str; 3] = ["M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z", "M8 12h8", "M12 8v8"];

/// The most of a note a line quotes.
const QUOTED: usize = 240;

/// Whether the call is drawn as an action's line: a write that has its answer.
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
    open_mark("Open", "Open it in Issues", format!("issue-open-{id}"), move || {
        // Wings opens an issue's key in its Issues tab, as a click on one in a message does.
        let opening = host::open_link(&key);
        task::spawn(async move {
            let _ = opening.await;
        });
    })
}

/// The head of an issue's line: the mark, what happened, the issue's key and title, the facts that matter, and Open.
fn head(mark: Node, said: &str, key: &str, title: &str, facts: Vec<Node>, open: Node) -> Node {
    row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(lead(mark))
        .child(muted(said))
        .maybe((!key.is_empty()).then(|| text(key).prop("mono", true).prop("size", "small").prop("tone", "muted")))
        .child(stack().prop("grow", true).child(text(title).prop("weight", "medium").prop("truncate", true).prop("title", title)))
        .children(facts)
        .child(open)
}

fn small_muted(said: impl Into<String>) -> Node {
    muted(said).prop("size", "small")
}

/// The line, for an actions card, of an issue call at `at` that `is_card`.
pub fn line_of(tool: &Tool, at: usize, c: &Chat) -> Node {
    let Some(call) = call_of(tool) else { return stack() };
    let Some(result) = result_of(tool, &call) else { return stack() };
    let id = tool.id.as_str();
    let (key, line) = match result {
        Err(why) => {
            let said = match call.verb {
                Verb::Create => "Couldn't create an issue",
                Verb::Log => "Couldn't add a note to",
                _ => "Couldn't update",
            };
            let line = row()
                .prop("gap", "s")
                .prop("align", "center")
                .child(lead(text("✗").prop("tone", "danger")))
                .child(text(said).prop("tone", "danger"))
                .maybe((!call.key.is_empty()).then(|| text(call.key.as_str()).prop("mono", true).prop("size", "small")))
                .child(stack().prop("grow", true).child(small_muted(why.as_str()).prop("truncate", true).prop("title", why.as_str())));
            return act_line(line, None);
        }
        // The title says what it is: its status and parent are what you check, not its type or the start of its description.
        Ok(Done::Created { key }) => {
            let facts = [
                (!call.status.is_empty()).then(|| status_chip(&call.status)),
                (!call.parent.is_empty()).then(|| small_muted(format!("under {}", call.parent.to_uppercase()))),
            ];
            let line = head(icon(24, 2.0, &SQUARE_PLUS), "Created", &key, &call.title, facts.into_iter().flatten().collect(), open_button(&key, id));
            (key, act_line(line, None))
        }
        Ok(Done::Moved { key, title, status }) => {
            let moved = !call.status.is_empty();
            let facts = if moved {
                let before = known(c, at, &key).status.filter(|before| *before != status);
                before.map(|before| small_muted(format!("{} →", status_label(&before)))).into_iter().chain([status_chip(&status)]).collect()
            } else if call.set.is_empty() {
                Vec::new()
            } else {
                vec![small_muted(format!("Changed {}", call.set.join(", ")))]
            };
            let line = head(icon(24, 2.0, &LIST_CHECKS), if moved { "Moved" } else { "Updated" }, &key, &title, facts, open_button(&key, id));
            (key, act_line(line, None))
        }
        Ok(Done::Same { key }) => {
            let title = known(c, at, &key).title.unwrap_or_default();
            (key.clone(), act_line(head(icon(24, 2.0, &LIST_CHECKS), "Updated", &key, &title, vec![small_muted("Already up to date")], open_button(&key, id)), None))
        }
        Ok(Done::Noted { key }) => {
            let title = known(c, at, &key).title.unwrap_or_default();
            let said = call.text.split_whitespace().collect::<Vec<_>>().join(" ");
            let note = (!said.is_empty()).then(|| small_muted(truncate(&said, QUOTED)).prop("truncate", true).prop("title", truncate(&said, QUOTED * 4)));
            (key.clone(), act_line(head(icon(24, 2.0, &icons::PENCIL), "Noted on", &key, &title, Vec::new(), open_button(&key, id)), note))
        }
    };
    line.key(format!("issue-{key}-{id}"))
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
