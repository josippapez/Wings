//! Closing a chat tab with its key (Cmd-W, Cmd-Shift-W or the Close Tab command) while its agent works asks first: the tab
//! closes its Claude session, which stops what it is doing. An idle chat closes at once, and so does a tab's own X.

use gpui::{AnyElement, Context, FocusHandle, FontWeight, KeyDownEvent, MouseButton, Window, div, prelude::*, px, rgb};

use super::{Active, NotifyWorkspace, Workspace, views::CHAT};
use crate::{
    theme,
    ui::{
        self, Variant,
        behaviors::{EscapeExt, FocusRecovery, TrapTabExt},
        motion,
    },
};

#[derive(Default)]
pub(super) struct CloseChat {
    /// The chat tab whose close waits for you, and the dialog's focus.
    pub(super) asking: Option<(usize, FocusHandle)>,
    recovery: FocusRecovery,
}

impl Workspace {
    /// Whether the plugin tab `id` is a chat whose agent works or waits for you.
    fn chat_at_work(&self, id: usize) -> bool {
        self.shown.plugin_tabs.iter().find(|tab| tab.id == id).is_some_and(|tab| {
            (tab.plugin.as_str(), tab.view.as_str()) == CHAT
                && tab.state.agent().is_some_and(|agent| matches!(agent.state.as_str(), "working" | "blocked"))
        })
    }

    /// The close key on the tab in front: a chat at work asks first, any other tab closes.
    pub(super) fn close_active_tab_by_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Active::Plugin(id) = self.shown.active
            && !self.chat_blank()
            && self.chat_at_work(id)
        {
            let focus = cx.focus_handle();
            self.close_chat.recovery.open(&focus, window, cx);
            self.close_chat.asking = Some((id, focus));
            return cx.notify_workspace();
        }
        self.close_active_tab(window, cx);
    }

    pub(super) fn cancel_close_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(asking) = self.close_chat.asking.take() {
            self.close_chat.recovery.restore_within(&asking.1, window, cx);
            self.leave("close-chat", asking, motion::POPUP_IN, cx);
        }
        cx.notify_workspace();
    }

    pub(super) fn confirm_close_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, _)) = self.close_chat.asking.clone() else { return };
        self.cancel_close_chat(window, cx);
        self.close_tab_of(Active::Plugin(id), window, cx);
    }

    /// "Close this chat?", over the window.
    pub(super) fn close_chat_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, focus) = self.close_chat.asking.as_ref()?;
        let name = self.shown.plugin_tabs.iter().find(|tab| tab.id == *id).map(|tab| tab.label().to_string())?;
        let (backdrop, panel) = ui::dialog("close-chat", "Close chat", focus, 400.0, 176.0);
        Some(
            backdrop
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.cancel_close_chat(window, cx)))
                .child(ui::dialog_panel(
                    panel
                        .trap_tab(focus)
                        .on_escape(cx.listener(|this, _: &KeyDownEvent, window, cx| this.cancel_close_chat(window, cx)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(8.0))
                                .p(px(20.0))
                                .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).truncate().child(format!("Close {name}?")))
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(px(13.0))
                                        .text_color(rgb(theme::muted_foreground()))
                                        .child("Its agent is still working. Closing the chat stops it."),
                                )
                                .child(
                                    ui::dialog_footer()
                                        .child(
                                            ui::button("cancel-close-chat", "Cancel", Variant::Secondary, false, "Cancel")
                                                .on_click(cx.listener(|this, _, window, cx| this.cancel_close_chat(window, cx))),
                                        )
                                        .child(
                                            ui::button("confirm-close-chat", "Close", Variant::Destructive, false, "Close")
                                                .on_click(cx.listener(|this, _, window, cx| this.confirm_close_chat(window, cx))),
                                        ),
                                ),
                        ),
                ))
                .into_any_element(),
        )
    }
}
