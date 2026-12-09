//! What /code-review reports (`findings.rs`). In the conversation it is a small card: the count, the level, how many are open,
//! and the buttons that show the list beside the chat and ask Claude to fix the open ones. The list is the dock's Code review
//! item (`Pane::Review`): the open findings by file, each a row that opens to how it fails, and the settled ones under them.

use serde_json::Value;
use wings_plugin::{
    format::plural,
    host,
    task,
    ui::{self, Node, badge, button, card, muted, row, section_label, slot, stack, text},
};

use crate::{
    chat::{self, Chat},
    edits::relative,
    file_links::Reference,
    findings::{Finding, Findings, fix_prompt},
    pane::{self, Pane},
    session::{Detail, Row, Tool},
};

/// The review the dock holds: its call and what it found, none once the conversation no longer has it there.
pub fn reviewed(c: &Chat) -> Option<(&Tool, &Findings)> {
    let (id, at) = c.findings_call.as_ref()?;
    match c.session.row_at(*at)? {
        Row::Call(tool @ Tool { detail: Detail::Findings(found), .. }) if tool.id == *id && !found.items.is_empty() => Some((tool, found)),
        _ => None,
    }
}

/// Claude Code's `line` may be a review arriving, which opens beside the chat where there is room and nothing of yours is in
/// front, as a terminal Claude opens does (`dock::heard`); before the page measured it waits for that (`pane::set_narrow`), and
/// in a page with no room for it, for the card's button. Only live lines come here.
pub fn arrive(c: &mut Chat, line: &Value) {
    if line["type"] != "assistant" {
        return;
    }
    let Some(call) = line["message"]["content"].as_array().into_iter().flatten().find(|block| block["type"] == "tool_use" && block["name"] == crate::findings::TOOL) else { return };
    let Some(id) = call["id"].as_str() else { return };
    if Findings::parse(&call["input"]).items.is_empty() {
        return;
    }
    let Some(at) = c.session.rows_in(..).rev().find_map(|(at, row)| matches!(row, Row::Call(tool) if tool.id == id).then_some(at)) else { return };
    let this = (id.to_owned(), at);
    if c.pane_narrow == Some(false) && c.full.is_none() && c.pane.is_none_or(|pane| crate::dock::is_dock(pane) || (pane == Pane::Live && c.live_came)) {
        c.findings_call = Some(this);
        c.pane = Some(Pane::Review);
        c.live_came = false;
    } else if c.pane_narrow.is_none() {
        c.findings_wait = Some(this);
    }
}

/// The card's Show beside the chat: the list comes to the front of the dock, full screen in a page with no room beside the chat.
fn show(call: &str, at: usize) {
    let call = call.to_owned();
    chat::with(move |c| {
        c.findings_call = Some((call, at));
        crate::dock::show_item(c, Pane::Review);
    });
}

/// "1 important · 5 nits · 3 fixed · 3 open".
fn counts(found: &Findings) -> String {
    use crate::findings::Severity::{Important, Nit, PreExisting};
    let of = |severity| found.items.iter().filter(|finding| finding.severity == Some(severity)).count();
    let fixed = found.items.iter().filter(|finding| finding.outcome.as_deref() == Some("fixed")).count();
    let open = found.open().len();
    let parts = [(of(Important), "important".to_owned()), (of(PreExisting), "pre-existing".to_owned()), (of(Nit), if of(Nit) == 1 { "nit" } else { "nits" }.to_owned()), (fixed, "fixed".to_owned()), (open, "open".to_owned())];
    parts.into_iter().filter(|(n, _)| *n > 0).map(|(n, what)| format!("{n} {what}")).collect::<Vec<_>>().join(" · ")
}

/// Apply fix(es): asks Claude to fix every open finding.
fn apply_button(found: &Findings, key: &str) -> Option<Node> {
    let open = found.open();
    if open.is_empty() {
        return None;
    }
    let ask = fix_prompt(&open);
    let label = if open.len() == 1 { "Apply fix".to_owned() } else { format!("Apply fixes ({})", open.len()) };
    Some(button(label, "default", false, move || chat::send_text(&ask)).prop("size", "sm").key(key))
}

/// The card for the call `tool` at row `at`, which holds `found`.
pub fn card_of(tool: &Tool, at: usize, found: &Findings, c: &Chat) -> Node {
    if found.items.is_empty() {
        return row().prop("gap", "s").prop("align", "baseline").child(text("✓").prop("tone", "success")).child(muted("Code review: No findings").prop("size", "small")).key(format!("findings-{}", tool.id));
    }
    let head = row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(text("Code review").prop("size", "small").prop("weight", "medium"))
        .child(muted(plural(found.items.len(), "finding")).prop("size", "small").prop("grow", true))
        .maybe(found.level.as_deref().map(|level| badge(level.to_owned(), None)));
    let showing = pane::open(c) == Some(Pane::Review) && c.findings_call.as_ref().is_some_and(|(id, _)| *id == tool.id);
    let call = tool.id.clone();
    let beside = if showing {
        button("Showing", "secondary", false, || {}).prop("disabled", true).prop("size", "sm").prop("label", "Showing").prop("title", "The review is beside the chat")
    } else {
        button("Show beside the chat", "outline", false, move || show(&call, at)).prop("size", "sm").prop("label", "Show beside the chat").prop("title", "Show every finding beside the chat")
    };
    let actions = row().prop("gap", "s").prop("align", "center").prop("wrap", true).child(beside).maybe(apply_button(found, &format!("findings-apply-{}", tool.id)));
    let inside = stack().prop("gap", "s").child(crate::view::inset(head)).child(crate::view::inset(muted(counts(found)).prop("size", "small"))).child(crate::view::inset(actions));
    card().child(inside).key(format!("findings-{}", tool.id))
}

/// The dock item's title, subtitle and list. Apply fixes is at the top of the list: the head holds the tabs or the title and
/// the pane's buttons, which leave it no room at the pane's usual width.
pub fn pane_body(c: &Chat) -> (String, String, Vec<Node>, Option<Node>) {
    let Some((tool, found)) = reviewed(c) else { return ("Code review".to_owned(), String::new(), Vec::new(), None) };
    let subtitle = match found.open().len() {
        0 => plural(found.items.len(), "finding"),
        open => format!("{} · {open} open", plural(found.items.len(), "finding")),
    };
    ("Code review".to_owned(), subtitle, vec![top(found), list(tool, found, c)], None)
}

/// The counts, and Apply fixes at their end.
fn top(found: &Findings) -> Node {
    stack().prop("gap", "s").key("review-top").child(muted(counts(found)).prop("size", "small")).maybe(apply_button(found, "review-apply").map(|apply| row().child(apply)))
}

/// The review in the conversation's place, in the pane's card.
pub fn full_body(c: &Chat) -> Node {
    let Some((tool, found)) = reviewed(c) else { return stack() };
    card().prop("variant", "raised").prop("scroll", true).key("review-full").child(stack().prop("gap", "m").child(top(found)).child(list(tool, found, c)))
}

/// The open findings by file, then the settled ones under "Settled".
fn list(tool: &Tool, found: &Findings, c: &Chat) -> Node {
    let section = |settled: bool| {
        let files = found.by_file().into_iter().filter_map(|(file, list)| {
            let rows: Vec<Node> = list.into_iter().filter(|(_, finding)| finding.settled() == settled).map(|(at, finding)| finding_row(&tool.id, at, finding, c)).collect();
            if rows.is_empty() {
                return None;
            }
            let shown = relative(&c.cwd, file).to_owned();
            let name = text(shown).prop("mono", true).prop("size", "small").prop("weight", "medium").prop("truncate", true).prop("title", file);
            Some(stack().prop("gap", "xs").key(format!("{}file-{file}", if settled { "settled-" } else { "" })).child(crate::view::inset(name)).children(rows))
        });
        files.collect::<Vec<_>>()
    };
    let (open, settled) = (section(false), section(true));
    let settled = (!settled.is_empty()).then(|| stack().prop("gap", "m").key("review-settled").child(section_label("Settled")).children(settled));
    stack().prop("gap", "m").key("review-list").children(open).maybe(settled)
}

/// A finding as one line: its severity, title, line and Fix; it opens to how it fails, where it is and its details.
fn finding_row(call: &str, at: usize, finding: &Finding, c: &Chat) -> Node {
    let id = format!("finding-{call}-{at}");
    let row_id = format!("finding-row-{call}-{at}");
    let settled = finding.settled();
    let title = text(finding.title.as_str()).prop("size", "small").prop("weight", "medium").prop("truncate", true).prop("title", finding.title.as_str()).prop("grow", true);
    let line = row()
        .prop("gap", "s")
        .prop("align", "center")
        .maybe(finding.severity.map(|severity| badge(severity.label(), Some(severity.tone()))))
        .child(if settled { title.prop("tone", "muted") } else { title })
        .maybe(finding.line.map(|line| muted(format!(":{line}")).prop("mono", true).prop("size", "small")))
        .maybe(finding.outcome_label().map(|outcome| badge(outcome, None)));
    let reference = reference(&c.cwd, finding);
    let place = Node::new("Text")
        .prop("mono", true)
        .prop("size", "small")
        .prop("tone", "muted")
        .prop("title", "Open in your editor")
        .on("onClick", move |_| open_file(&reference))
        .text(relative(&c.cwd, &finding.place()).to_owned());
    let mut body = stack().prop("gap", "xs").maybe(finding.verdict.as_deref().map(|verdict| row().child(badge(verdict.to_lowercase(), None)))).child(place);
    if !finding.scenario.is_empty() {
        body = body.child(muted(finding.scenario.as_str()).prop("size", "small"));
    }
    if finding.summary != finding.title {
        let opened = c.open_outputs.contains(&id);
        body = body.child(ui::disclosure("Details", text(finding.summary.as_str()).prop("size", "small")).prop("open", opened).on("onOpenChange", move |_| chat::toggle_output(&id)));
    }
    let opened = c.open_outputs.contains(&row_id);
    let fold = Node::new("Disclosure").prop("open", opened).prop("grow", true).on("onOpenChange", move |_| chat::toggle_output(&row_id)).child(slot("summary", line)).child(slot("body", body));
    let fix = (!settled).then(|| {
        let ask = fix_prompt(&[finding]);
        button("Fix", "outline", false, move || chat::send_text(&ask)).prop("size", "sm").prop("title", "Ask Claude to fix this one")
    });
    row().prop("gap", "s").prop("align", "start").key(format!("{call}-{at}")).child(fold).maybe(fix)
}

/// The file the finding names, by its full path.
fn reference(cwd: &str, finding: &Finding) -> Reference {
    let path = if finding.file.starts_with('/') { finding.file.clone() } else { format!("{}/{}", cwd.trim_end_matches('/'), finding.file) };
    Reference { path, line: finding.line }
}

fn open_file(reference: &Reference) {
    let opening = host::open_file(&reference.path, reference.line);
    let path = reference.path.clone();
    task::spawn(async move {
        if let Err(why) = opening.await {
            crate::edits_view::say(format!("Couldn't open {path}: {why}"));
        }
    });
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::session::Session;

    fn input() -> Value {
        json!({ "level": "high", "findings": [
            { "file": "a.py", "line": 5, "summary": "Off by one. It divides by len - 1.", "short_summary": "Off by one", "failure_scenario": "avg([2, 4]) is 6", "severity": "important" },
            { "file": "a.py", "line": 8, "summary": "Wrong index", "failure_scenario": "x", "severity": "nit", "outcome": "fixed" },
            { "file": "b.py", "line": 2, "summary": "Stale name", "failure_scenario": "y", "severity": "nit" },
        ] })
    }

    fn line(input: &Value) -> Value {
        json!({ "type": "assistant", "message": { "role": "assistant", "content": [{ "type": "tool_use", "id": "f1", "name": "ReportFindings", "input": input }] } })
    }

    /// The chat has heard the review `input`, which it shows beside itself as it can.
    fn heard(input: &Value, narrow: Option<bool>) {
        chat::with(|c| {
            c.session = Session::default();
            (c.pane, c.full, c.findings_call, c.findings_wait, c.live_came) = (None, None, None, None, false);
            c.pane_narrow = narrow;
            let line = line(input);
            c.session.hear(&line);
            arrive(c, &line);
        });
    }

    fn drawn(node: Node) -> String {
        wings_plugin::ui::tree_json(node).to_string()
    }

    fn at(page: &str, what: &str) -> usize {
        page.find(what).unwrap_or_else(|| panic!("no {what:?} in {page}"))
    }

    fn card() -> String {
        chat::with(|c| {
            let row = c.session.row_at(0).unwrap();
            assert!(matches!(row, Row::Call(_)) && !crate::view::folds(&row), "not a call of its own");
            drawn(crate::view::item_node(0, row, c, true).unwrap())
        })
    }

    #[test]
    fn a_report_is_a_small_card_with_its_counts_and_two_buttons() {
        heard(&input(), Some(true));
        let card = card();
        assert!(card.contains("Code review") && card.contains("3 findings") && card.contains("high"), "{card}");
        assert!(card.contains("1 important · 2 nits · 1 fixed · 2 open"), "{card}");
        assert!(card.contains("Show beside the chat") && card.contains("Apply fixes (2)"), "{card}");
        // The list is in the pane now, not in the conversation.
        assert!(!card.contains("Off by one") && !card.contains("Fix this one") && !card.contains("a.py"), "{card}");
    }

    #[test]
    fn a_report_of_nothing_is_one_line() {
        heard(&json!({ "findings": [] }), Some(false));
        let card = card();
        assert!(card.contains("No findings") && !card.contains("Apply fix"), "{card}");
        assert_eq!(chat::with(|c| c.pane), None, "nothing to show beside the chat");
    }

    #[test]
    fn the_pane_lists_the_open_findings_by_file_and_the_settled_ones_under_them() {
        heard(&input(), Some(false));
        let (title, subtitle, body, apply) = chat::with(|c| pane_body(c));
        assert_eq!((title.as_str(), subtitle.as_str()), ("Code review", "3 findings · 2 open"));
        assert!(apply.is_none(), "it is at the top of the list, as the head has no room");
        let list = body.into_iter().map(drawn).collect::<String>();
        assert!(at(&list, "Apply fixes (2)") < at(&list, "Off by one") && list.contains("1 important · 2 nits · 1 fixed · 2 open"), "{list}");
        let (first, second, settled, fixed) = (at(&list, "Off by one"), at(&list, "Stale name"), at(&list, "Settled"), at(&list, "Wrong index"));
        assert!(first < second && second < settled && settled < fixed, "open first, then Settled: {list}");
        assert!(at(&list, "\"a.py\"") < first && at(&list, "b.py") < second, "each under its file: {list}");
        assert_eq!(list.matches("\"Fix\"").count(), 2, "a Fix button for each open one, none for the settled: {list}");
        assert!(list.contains("avg([2, 4]) is 6") && list.contains("Details") && list.contains(":5") && list.contains("Open in your editor"), "everything the card showed: {list}");
    }

    #[test]
    fn a_review_arriving_with_room_opens_beside_the_chat_and_a_narrow_page_keeps_the_conversation() {
        heard(&input(), Some(false));
        assert_eq!(chat::with(|c| (c.pane, c.full)), (Some(Pane::Review), None));
        heard(&input(), Some(true));
        assert_eq!(chat::with(|c| (c.pane, c.full)), (None, None), "a narrow page waits for the card's button");
        chat::with(|c| c.pane = Some(Pane::Session));
        chat::with(|c| arrive(c, &line(&input())));
        assert_eq!(chat::with(|c| c.pane), Some(Pane::Session), "a pane you opened stays");
        // Before the page measured it waits for the room, as a terminal does.
        heard(&input(), None);
        assert_eq!(chat::with(|c| c.pane), None);
        crate::pane::set_narrow(false);
        assert_eq!(chat::with(|c| c.pane), Some(Pane::Review));
        heard(&input(), None);
        crate::pane::set_narrow(true);
        assert_eq!(chat::with(|c| (c.pane, c.full)), (None, None));
    }

    #[test]
    fn show_beside_the_chat_opens_the_list_and_full_screen_where_there_is_no_room() {
        heard(&input(), Some(true));
        let press = |label: &str| {
            let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![crate::view::chat_page(c)]));
            let button = |n: &Value| n["type"] == "Button" && n["props"]["label"] == label;
            fn find<'a>(node: &'a Value, matches: &dyn Fn(&Value) -> bool) -> Option<&'a Value> {
                if matches(node) { Some(node) } else { node["children"].as_array()?.iter().find_map(|child| find(child, matches)) }
            }
            let handler = find(&tree[0], &button).unwrap_or_else(|| panic!("no {label:?}"))["props"]["onClick"].as_str().unwrap().to_owned();
            assert!(handlers.call(&handler, &json!({})));
        };
        press("Show beside the chat");
        assert_eq!(chat::with(|c| (c.pane, c.full)), (None, Some(Pane::Review)), "full screen in a page with no room");
        chat::with(|c| {
            c.full = None;
            c.pane_narrow = Some(false);
        });
        press("Show beside the chat");
        assert_eq!(chat::with(|c| c.pane), Some(Pane::Review));
        let (tree, _) = chat::with(|c| wings_plugin::ui::export(vec![crate::view::chat_page(c)]));
        let page = tree[0].to_string();
        assert!(page.contains("Showing") && page.contains("Settled") && page.contains("Off by one"), "the pane draws the list: {page}");
    }
}
