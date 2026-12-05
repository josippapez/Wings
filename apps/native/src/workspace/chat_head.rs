//! The Chat view's one top row. A page whose first node is a header (`PageView::has_head`) has it at the window's top,
//! level with the sidebar's nav row, with Wings' "Open in <editor>" at its end and no project bar over it: the title
//! bar then covers the nav cluster alone, which floats over the head while the sidebar is hidden. Pages with no head
//! keep the project bar in the title row.

use gpui::{AnyElement, App, Context, Window, div, prelude::*, px};

use crate::page::HeadPlace;

use super::{Active, NotifyWorkspace, Workspace, editor::EditorForm, title_bar::TITLE_BAR_HEIGHT, views::View};

/// What the page keeps for the "Open in" icon at its end: the icon's 28 points and a gap of 2.
const OPEN_IN_ROOM: f32 = 30.0;
/// How far the icon is from the head's end, as a slim bar's last button is.
const OPEN_IN_INSET: f32 = 4.0;

impl Workspace {
    /// The Chat view shows a page with a head, which takes the window's top row.
    pub(super) fn chat_head(&self, cx: &App) -> bool {
        if self.view() != View::Chat || self.welcome || self.chat_blank() {
            return false;
        }
        match self.shown.active {
            Active::Plugin(id) => self.shown.plugin_tabs.iter().any(|tab| tab.id == id && tab.page.read(cx).has_head()),
            _ => false,
        }
    }

    /// Tells each plugin page where its head is: in the title row while it is the one shown in Chat, else nowhere.
    pub(super) fn sync_chat_head(&mut self, window: &Window, cx: &mut Context<Self>) {
        let place = self.chat_head(cx).then(|| HeadPlace {
            left: if self.docked() { 0.0 } else { self.nav_width(window) },
            right: if self.default_editor().is_some() { OPEN_IN_ROOM } else { 0.0 },
        });
        for tab in &self.shown.plugin_tabs {
            let place = place.filter(|_| self.shown.active == Active::Plugin(tab.id));
            tab.page.update(cx, |page, cx| page.set_head_place(place, cx));
        }
    }

    /// Wings' "Open in <editor>" over the end of the head, in the title row's height. Nothing without an editor.
    pub(super) fn head_open_in(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let button = self.editor_button(EditorForm::Merged, cx)?;
        Some(
            div()
                .absolute()
                .top_0()
                .right(px(OPEN_IN_INSET))
                .h(px(TITLE_BAR_HEIGHT))
                .flex()
                .items_center()
                .child(button)
                .into_any_element(),
        )
    }

    /// A page gained or lost its head: the window lays out again when it is the one shown.
    pub(super) fn head_changed(&mut self, page: &gpui::Entity<crate::page::PageView>, cx: &mut Context<Self>) {
        let shown = self.shown.plugin_tabs.iter().any(|tab| tab.page == *page && self.shown.active == Active::Plugin(tab.id));
        if shown {
            cx.notify_workspace();
        }
    }
}
