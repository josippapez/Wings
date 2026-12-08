//! The card for what /code-review reports (`findings.rs`): its findings grouped by file, each with its severity, title, where
//! it is, how it fails and a button that asks Claude to fix it, and one that asks for all the open ones.

use wings_plugin::{
    format::plural,
    host,
    task,
    ui::{self, Node, badge, button, card, muted, row, stack, text},
};

use crate::{
    chat::{self, Chat},
    edits::relative,
    file_links::Reference,
    findings::{Finding, Findings, fix_prompt},
    session::Tool,
};

/// The card for the call `tool`, which holds `found`.
pub fn card_of(tool: &Tool, found: &Findings, c: &Chat) -> Node {
    if found.items.is_empty() {
        return row().prop("gap", "s").prop("align", "baseline").child(text("✓").prop("tone", "success")).child(muted("Code review: No findings").prop("size", "small")).key(format!("findings-{}", tool.id));
    }
    let open = found.open();
    let head = row()
        .prop("gap", "s")
        .prop("align", "center")
        .prop("wrap", true)
        .child(text("Code review").prop("size", "small").prop("weight", "medium"))
        .child(muted(plural(found.items.len(), "finding")).prop("size", "small").prop("grow", true))
        .maybe(found.level.as_deref().map(|level| badge(level.to_owned(), None)))
        .maybe((!open.is_empty()).then(|| {
            let ask = fix_prompt(&open);
            let label = if open.len() == 1 { "Apply fix".to_owned() } else { format!("Apply fixes ({})", open.len()) };
            button(label, "default", false, move || chat::send_text(&ask)).prop("size", "sm")
        }));
    let files = found.by_file().into_iter().map(|(file, list)| {
        let shown = relative(&c.cwd, file).to_owned();
        let name = text(shown.clone()).prop("mono", true).prop("size", "small").prop("weight", "medium").prop("truncate", true).prop("title", file);
        let rows = list.into_iter().map(|(at, finding)| finding_node(&tool.id, at, finding, c));
        stack().prop("gap", "xs").key(format!("file-{file}")).child(crate::view::inset(name)).children(rows)
    });
    card().child(stack().prop("gap", "m").child(crate::view::inset(head)).children(files)).key(format!("findings-{}", tool.id))
}

fn finding_node(call: &str, at: usize, finding: &Finding, c: &Chat) -> Node {
    let id = format!("finding-{call}-{at}");
    let expandable = finding.summary != finding.title;
    let opened = c.open_outputs.contains(&id);
    let head = row()
        .prop("gap", "s")
        .prop("align", "baseline")
        .maybe(finding.severity.map(|severity| badge(severity.label(), Some(severity.tone()))))
        .child(text(finding.title.as_str()).prop("size", "small").prop("weight", "medium").prop("grow", true))
        .maybe(finding.verdict.as_deref().map(|verdict| badge(verdict.to_lowercase(), None)))
        .maybe(finding.outcome_label().map(|outcome| badge(outcome, None)))
        .maybe((!finding.settled()).then(|| {
            let ask = fix_prompt(&[finding]);
            button("Fix this one", "outline", false, move || chat::send_text(&ask)).prop("size", "sm")
        }));
    let reference = reference(&c.cwd, finding);
    let place = Node::new("Text")
        .prop("mono", true)
        .prop("size", "small")
        .prop("tone", "muted")
        .prop("title", "Open in your editor")
        .on("onClick", move |_| open_file(&reference))
        .text(relative(&c.cwd, &finding.place()).to_owned());
    let mut body = stack().prop("gap", "xs").child(crate::view::inset(head)).child(crate::view::inset(place));
    if !finding.scenario.is_empty() {
        body = body.child(crate::view::inset(muted(finding.scenario.as_str()).prop("size", "small")));
    }
    if expandable {
        let fold = ui::disclosure("Details", text(finding.summary.as_str()).prop("size", "small")).prop("open", opened).on("onOpenChange", move |_| chat::toggle_output(&id));
        body = body.child(crate::view::inset(row().child(fold)));
    }
    body.key(format!("{call}-{at}"))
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
    use serde_json::json;

    use crate::{chat, session::Session};

    fn shown(input: serde_json::Value) -> String {
        chat::with(|c| {
            let mut session = Session::default();
            session.hear(&json!({ "type": "assistant", "message": { "role": "assistant", "content": [{ "type": "tool_use", "id": "f1", "name": "ReportFindings", "input": input }] } }));
            c.session = session;
            let row = c.session.row_at(0).unwrap();
            assert!(matches!(row, crate::session::Row::Call(_)) && !crate::view::folds(&row), "not a call of its own");
            wings_plugin::ui::tree_json(crate::view::item_node(0, row, c, true).unwrap()).to_string()
        })
    }

    #[test]
    fn a_report_shows_as_a_card_with_a_fix_for_each_open_finding_and_one_for_all() {
        let card = shown(json!({ "findings": [
            { "file": "a.py", "line": 5, "summary": "Off by one. It divides by len - 1.", "short_summary": "Off by one", "failure_scenario": "avg([2, 4]) is 6", "severity": "important" },
            { "file": "a.py", "line": 8, "summary": "Wrong index", "failure_scenario": "x", "outcome": "fixed" },
        ] }));
        assert!(card.contains("Off by one") && card.contains("Apply fix") && card.contains("Fix this one"), "{card}");
        // The fixed one has no button of its own: one "Fix this one" in all.
        assert_eq!(card.matches("Fix this one").count(), 1, "{card}");
        assert!(card.contains("Details"), "{card}");
    }

    #[test]
    fn a_report_of_nothing_is_one_line() {
        let card = shown(json!({ "findings": [] }));
        assert!(card.contains("No findings") && !card.contains("Apply fix"), "{card}");
    }
}
