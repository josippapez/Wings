//! "Plan" and "Artifacts · N" above the message box, as Claude's mobile app has them. Plan lists the plans Claude proposed
//! (`plan_doc.rs` keeps them), Artifacts the claude.ai artifacts the chat made or linked to (`artifact.rs` collects them as
//! the session's entries come in). Each is hidden while there is none.

use wings_plugin::ui::{self, Node, button, icon, icons, menu, row, text};

use crate::{
    artifact::{self, Found},
    chat::{self, Chat},
    plan_doc,
};

const SIGN_IN_ROW: &str = "Sign in to claude.ai";

/// The row of pills, Plan first, or None while there is nothing for either.
pub fn row_of(c: &Chat) -> Option<Node> {
    let pills: Vec<Node> = [plans(c), artifacts(c)].into_iter().flatten().collect();
    (!pills.is_empty()).then(|| row().prop("gap", "s").prop("wrap", true).prop("align", "center").children(pills).key("pills"))
}

/// What a pill says: its name, with how many when there are several.
fn label(name: &str, plural: &str, count: usize, always: bool) -> String {
    if count == 1 && !always { name.to_owned() } else { format!("{plural} · {count}") }
}

fn face(said: &str) -> Node {
    button("", "ghost", false, || {}).prop("size", "xs").child(text(said).prop("size", "small"))
}

fn plans(c: &Chat) -> Option<Node> {
    let shown = c.session.plans.shown(&c.session.items);
    let said = label("Plan", "Plans", shown.len(), false);
    match shown.as_slice() {
        [] => None,
        [(_, plan)] => {
            let id = plan.id.clone();
            Some(ui::pill([face(&said).prop("title", "Open the plan as a document").on("onClick", move |_| crate::plan_doc_view::open(&id)).key("plan")]).key("plan-pill"))
        }
        many => {
            let rows = many.iter().map(|(number, plan)| {
                let id = plan.id.clone();
                Node::new("Button").key(plan.id.as_str()).on("onClick", move |_| crate::plan_doc_view::open(&id)).text(format!("{number}. {}", plan_doc::title(plan)))
            });
            Some(ui::pill([menu(face(&said).child(icon(24, 2.0, &icons::CHEVRON_DOWN).prop("size", 12)).prop("title", "Open a plan as a document"), rows, false)]).key("plan-pill"))
        }
    }
}

fn artifacts(c: &Chat) -> Option<Node> {
    let found: Vec<&Found> = c.session.artifacts.newest_first().collect();
    if found.is_empty() {
        return None;
    }
    let said = label("Artifact", "Artifacts", found.len(), true);
    // Worked out as the menu is drawn, and not counted on: the page sends no tree to move an age.
    let now = wings_plugin::host::now() as u64;
    let rows = found.iter().map(|found| {
        let url = found.url.clone();
        let row = Node::new("Button").key(found.url.as_str()).prop("title", found.url.as_str());
        let row = match artifact::info(found, now) {
            Some(info) => row.prop("description", info),
            None => row,
        };
        row.on("onClick", move |_| chat::open_artifact(&url))
            .child(icon(24, 2.0, kind_icon(found.kind.as_deref())))
            .text(artifact::label(found))
    });
    let sign_in = Node::new("Button").key("sign-in").prop("title", "Sign in to claude.ai as this chat's account, so its artifacts open signed in").on("onClick", |_| chat::sign_in_to_claude_ai()).text(SIGN_IN_ROW);
    let rows = rows.chain([sign_in]);
    Some(ui::pill([menu(face(&said).child(icon(24, 2.0, &icons::CHEVRON_DOWN).prop("size", 12)).prop("title", "Open an artifact in a tab beside this chat"), rows, false)]).key("artifacts-pill"))
}

/// Lucide's `palette`, `file-text` and `sparkles`, as `apps/native/assets/icons` has them (a dot as two half arcs).
const PALETTE: [&str; 5] = [
    "M12 22a1 1 0 0 1 0-20 10 9 0 0 1 10 9 5 5 0 0 1-5 5h-2.25a1.75 1.75 0 0 0-1.4 2.8l.3.4a1.75 1.75 0 0 1-1.4 2.8z",
    "M13 6.5a.5.5 0 1 0 1 0a.5.5 0 1 0-1 0",
    "M17 10.5a.5.5 0 1 0 1 0a.5.5 0 1 0-1 0",
    "M6 12.5a.5.5 0 1 0 1 0a.5.5 0 1 0-1 0",
    "M8 7.5a.5.5 0 1 0 1 0a.5.5 0 1 0-1 0",
];
const FILE_TEXT: [&str; 5] = [
    "M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z",
    "M14 2v5a1 1 0 0 0 1 1h5",
    "M10 9H8",
    "M16 13H8",
    "M16 17H8",
];
const SPARKLES: [&str; 4] = [
    "M11.017 2.814a1 1 0 0 1 1.966 0l1.051 5.558a2 2 0 0 0 1.594 1.594l5.558 1.051a1 1 0 0 1 0 1.966l-5.558 1.051a2 2 0 0 0-1.594 1.594l-1.051 5.558a1 1 0 0 1-1.966 0l-1.051-5.558a2 2 0 0 0-1.594-1.594l-5.558-1.051a1 1 0 0 1 0-1.966l5.558-1.051a2 2 0 0 0 1.594-1.594z",
    "M20 2v4",
    "M22 4h-4",
    "M2 20a2 2 0 1 0 4 0a2 2 0 1 0-4 0",
];

/// The icon before an artifact's title: a palette for a design, a page for a page or a document, sparkles for the rest.
fn kind_icon(kind: Option<&str>) -> &'static [&'static str] {
    match kind {
        Some("Design") => &PALETTE,
        Some("Page" | "Document") => &FILE_TEXT,
        _ => &SPARKLES,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shown(c: &Chat) -> String {
        row_of(c).map(|node| ui::tree_json(node).to_string()).unwrap_or_default()
    }

    #[test]
    fn labels_say_how_many() {
        assert_eq!(label("Plan", "Plans", 1, false), "Plan");
        assert_eq!(label("Plan", "Plans", 2, false), "Plans · 2");
        assert_eq!(label("Artifact", "Artifacts", 1, true), "Artifacts · 1");
    }

    #[test]
    fn no_pills_while_there_is_nothing() {
        assert!(chat::with(|c| row_of(c)).is_none());
    }

    #[test]
    fn plan_then_artifacts_with_their_counts() {
        chat::with(|c| {
            c.session.plans.asked("r1", None, &json!({ "plan": "# First\nstep" }));
            let one = shown(c);
            assert!(one.contains("\"Plan\"") && !one.contains("Artifacts") && !one.contains("Plans"), "{one}");
            c.session.plans.asked("r2", None, &json!({ "plan": "# Second\nstep" }));
            c.session.artifacts.said("https://claude.ai/artifact/AAA", 0);
            let both = shown(c);
            assert!(both.contains("Plans · 2"), "{both}");
            assert!(both.find("Plans · 2") < both.find("Artifacts · 1"), "Plan comes first: {both}");
        });
    }

    #[test]
    fn the_artifacts_menu_ends_with_a_sign_in_and_there_is_no_pill_for_it_alone() {
        chat::with(|c| {
            assert!(!shown(c).contains(SIGN_IN_ROW), "a chat with no artifact has no pill");
            c.session.artifacts.said("https://claude.ai/artifact/AAA", 0);
            let one = shown(c);
            assert!(one.contains(SIGN_IN_ROW), "{one}");
            assert!(one.find("AAA") < one.find(SIGN_IN_ROW), "{one}");
        });
    }

    #[test]
    fn an_artifact_row_says_its_kind_under_its_title_with_its_kind_s_icon() {
        chat::with(|c| {
            c.session.artifacts.called("Artifact", "a1", &json!({ "title": "Q3 deck", "file_path": "/tmp/deck.html" }), 0, Some(1_000));
            c.session.artifacts.answered("Artifact", "a1", "Published https://claude.ai/artifact/AAA", 1, Some(1_000));
            let menu = shown(c);
            assert!(menu.contains(r#""description":"Page · "#), "{menu}");
            assert!(menu.contains(FILE_TEXT[0]), "{menu}");
        });
    }
}
