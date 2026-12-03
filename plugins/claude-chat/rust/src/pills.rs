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
    let rows = found.iter().map(|found| {
        let url = found.url.clone();
        Node::new("Button").key(found.url.as_str()).prop("title", found.url.as_str()).on("onClick", move |_| chat::open_artifact(&url)).text(artifact::label(found))
    });
    let sign_in = Node::new("Button").key("sign-in").prop("title", "Sign in to claude.ai as this chat's account, so its artifacts open signed in").on("onClick", |_| chat::sign_in_to_claude_ai()).text(SIGN_IN_ROW);
    let rows = rows.chain([sign_in]);
    Some(ui::pill([menu(face(&said).child(icon(24, 2.0, &icons::CHEVRON_DOWN).prop("size", 12)).prop("title", "Open an artifact in a tab beside this chat"), rows, false)]).key("artifacts-pill"))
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
}
