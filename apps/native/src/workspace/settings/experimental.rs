//! Settings, Experimental: the feature previews, each off until turned on.

use gpui::{AnyElement, Context, prelude::*};

use crate::{ui, workspace::Workspace};

impl Workspace {
    pub(super) fn experimental_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        vec![vec![
            ui::setting_row(
                "Chat and Terminals views",
                "A switch in the title bar between a full-height chat view and today's tabs.",
                None,
                ui::switch("preview-views", self.prefs.preview_views).on_click(cx.listener({
                    let on = self.prefs.preview_views;
                    move |this, _, window, cx| this.set_preview_views(!on, window, cx)
                })),
            )
            .into_any_element(),
        ]]
    }
}
