//! The Chat view's one top row. A page whose first node is a header (`PageView::has_head`) has it at the window's top,
//! level with the sidebar's nav row, with Wings' "Open in <editor>" at its end and no project bar over it: the title
//! bar then covers the nav cluster alone, which floats over the head while the sidebar is hidden. Pages with no head
//! keep the project bar in the title row.

use gpui::{AnyElement, App, Context, Window, div, prelude::*, px};

use crate::page::HeadPlace;

use super::{
    Active, NotifyWorkspace, Workspace, editor::EditorForm, project::editor_width, title_bar::TITLE_BAR_HEIGHT, views::View,
};

/// The gap the page keeps between its head's content and "Open in".
const OPEN_IN_GAP: f32 = 4.0;
/// How far "Open in" is from the head's end, as a slim bar's last button is.
const OPEN_IN_INSET: f32 = 4.0;
/// Below this width of the main column (less what floats over its start), "Open in" is one icon that opens the editors' menu, so the chat's title keeps
/// its room.
const FULL_OPEN_IN_FROM: f32 = 560.0;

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
            // The rail, where there is one, is under the nav cluster, not the head.
            left: ((if self.docked() { 0.0 } else { self.nav_width(window) }) - self.tabs_rail_width(self.main_width(window.viewport_size().width))).max(0.0)
                + self.head_crumbs_reserve(window),
            right: self.head_open_in_reserve(window),
        });
        for tab in &self.shown.plugin_tabs {
            let place = place.filter(|_| self.shown.active == Active::Plugin(tab.id));
            tab.page.update(cx, |page, cx| page.set_head_place(place, cx));
        }
    }

    /// "Open in <editor>" with its words and the other editors' chevron where the main column has room, else the one
    /// icon that opens their menu.
    fn head_editor_form(&self, window: &Window) -> EditorForm {
        // With the sidebar hidden the nav cluster (and a "2 need you" beside it) floats over the head's start.
        let covered = if self.docked() { 0.0 } else { self.nav_width(window) };
        if self.main_width(window.viewport_size().width) - covered >= FULL_OPEN_IN_FROM { EditorForm::Full } else { EditorForm::Merged }
    }

    /// How wide "Open in <editor>" is at the head's end. Nothing without an editor.
    fn head_open_in_width(&self, window: &Window) -> Option<f32> {
        let editor = self.default_editor()?;
        Some(editor_width(self.head_editor_form(window), editor.name.chars().count(), self.editors.len() > 1))
    }

    /// What the head's end keeps for Open in, with the gap before it.
    pub(super) fn head_open_in_reserve(&self, window: &Window) -> f32 {
        self.head_open_in_width(window).map_or(0.0, |width| width + OPEN_IN_GAP)
    }

    /// Wings' "Open in <editor>" over the end of the head, in the title row's height. Nothing without an editor.
    pub(super) fn head_open_in(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let button = self.editor_button(self.head_editor_form(window), cx)?;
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
