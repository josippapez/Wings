//! Settings, Notifications.

use gpui::{AnyElement, Context, div, prelude::*, px};

use crate::{
    ui,
    workspace::{Workspace, sound::{self, SoundId}},
};

use super::Choose;

impl Workspace {
    /// The desktop's Notifications section: whether a sound plays, which one, and whether it also plays for the pane
    /// on screen.
    pub(super) fn notification_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        let current = self.prefs.notify_sound;
        let choices = SoundId::ALL
            .into_iter()
            .map(|id| {
                let choose: Choose = Box::new(move |this, cx| {
                    this.set_prefs(|prefs| prefs.notify_sound.sound = id, cx)
                });
                (id.label().into(), id == current.sound, choose)
            })
            .collect();
        let preview = ui::button(
            "notify-sound-preview",
            "Preview the sound",
            ui::Variant::Outline,
            false,
            "Preview",
        )
        .px(px(10.0))
        .on_click(move |_, _, _| sound::play(current.sound));
        let watching = ui::switch("notify-sound-watching", current.watching).map(|switch| {
            if current.enabled {
                switch.on_click(cx.listener(move |this, _, _, cx| {
                    this.set_prefs(|prefs| prefs.notify_sound.watching = !current.watching, cx)
                }))
            } else {
                switch
                    .opacity(0.5)
                    .cursor_default()
                    .a11y_synthetic_children(|builder| {
                        builder.parent_node().set_disabled();
                    })
            }
        });
        vec![vec![
            self.switch_row(
                "notify-sound",
                "Play a sound",
                "When an agent needs you or finishes, or a plugin notifies. Several at once play one sound.",
                current.enabled,
                |this, on, cx| this.set_prefs(|prefs| prefs.notify_sound.enabled = on, cx),
                cx,
            ),
            ui::setting_row(
                "Sound",
                "",
                None,
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(preview)
                    // The names are short, and a full-width select would leave the label no room at 640px.
                    .child(self.select_of_width("notify-sound-pick", "Sound", choices, px(112.0), cx)),
            ),
            ui::setting_row(
                "Also for the pane on screen",
                "Play it when the agent you're looking at needs you or finishes.",
                None,
                watching,
            ),
        ]]
    }
}
