//! The pull request's pieces outside the place card (`place.rs` draws its row and menu from `pull.rs`): the message box's
//! Create PR button and the dialog Merge asks in.

use wings_plugin::ui::{self, Node, dialog as panel, muted, notice, spinner, text};

use crate::{
    chat::Chat,
    pull::{self, Load, Merge, Method},
};

const WIDTH: u32 = 480;

/// Lucide's `git-pull-request-arrow`, in a 24-point box.
pub(crate) const PR_ICON: [&str; 4] = ["M6 3a3 3 0 1 0 0 6a3 3 0 1 0 0-6z", "M6 9v12", "M18 15a3 3 0 1 0 0 6a3 3 0 1 0 0-6z", "M13 6h3a2 2 0 0 1 2 2v7"];

/// The message box's Create PR, beside the branch button, while the branch has none and isn't the default one.
pub fn create_button(c: &Chat) -> Option<Node> {
    if !pull::can_create(c) {
        return None;
    }
    let glyph = ui::icon(24, 2.0, &PR_ICON).prop("size", 14);
    let button = ui::button("", "ghost", false, pull::create).prop("disabled", c.input.is_none()).prop("label", "Create pull request").prop("title", "Ask Claude to push the branch and open a pull request for it");
    Some(if c.narrow == Some(true) { button.prop("size", "icon-sm").prop("round", true).child(glyph) } else { button.prop("size", "sm").child(glyph).child(text("Create PR")) }.key("create-pr"))
}

/// The merge dialog, while it asks, runs or failed.
pub fn dialog(_c: &Chat) -> Option<Node> {
    pull::with(|p| {
        let Load::Found(pr) = &p.load else { return None };
        if p.merge == Merge::Idle {
            return None;
        }
        let busy = p.merge == Merge::Running;
        let choice = |label: &str, variant: &str, how: Method| ui::button(label, variant, false, move || pull::merge(how)).prop("disabled", busy);
        let cancel = ui::button("Cancel", "ghost", false, pull::cancel_merge).prop("disabled", busy);
        let actions = ui::actions(
            Some(cancel),
            busy.then(spinner).into_iter().chain([
                choice("Rebase", "outline", Method::Rebase),
                choice("Merge commit", "outline", Method::Merge),
                choice("Squash", "default", Method::Squash),
            ]),
        );
        let error = match &p.merge {
            Merge::Failed(why) => Some(notice("danger", why.as_str())),
            _ => None,
        };
        Some(
            panel("Merge pull request", WIDTH, pull::cancel_merge)
                .child(text(format!("{} {}", pr.reference, pr.title)).prop("weight", "medium"))
                .child(muted(format!("{} · {}", pr.review, pull::checks_text(pr.checks))).prop("size", "small"))
                .child(notice("warn", "This merges the pull request on GitHub for everyone on the project. It can't be undone from here."))
                .maybe(error)
                .child(actions),
        )
    })
}
