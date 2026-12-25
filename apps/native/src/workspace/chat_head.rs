//! The Chat view's one top row. A page whose first node is a header (`PageView::has_head`) has it at the window's top,
//! level with the sidebar's nav row, with no project bar over it and nothing of Wings' at its end ("Open in <editor>" is
//! a row of the chat's "…" menu): the title bar then covers the nav cluster alone, which floats over the head while the
//! sidebar is hidden. Pages with no head keep the project bar in the title row.

use gpui::{App, Context, Window};

use crate::page::HeadPlace;

use super::{Active, NotifyWorkspace, Workspace};

impl Workspace {
    /// The Chat view shows a page with a head, which takes the window's top row.
    pub(super) fn chat_head(&self, cx: &App) -> bool {
        if !self.view().paged() || self.welcome || self.chat_blank() {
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
            left: (self.head_base(window) - self.tabs_rail_width(self.main_width(window.viewport_size().width))).max(0.0)
                + self.head_start_reserve(window),
            right: self.head_end(window),
        });
        for tab in &self.shown.plugin_tabs {
            let place = place.filter(|_| self.shown.active == Active::Plugin(tab.id));
            tab.page.update(cx, |page, cx| page.set_head_place(place, cx));
        }
    }

    /// What lies over the end of a page's head: Windows' caption buttons, unless the right panel is under them.
    pub(super) fn head_end(&self, window: &Window) -> f32 {
        if self.right.is_empty() { crate::ui::caption::width(window) } else { 0.0 }
    }

    /// A page gained or lost its head: the window lays out again when it is the one shown.
    pub(super) fn head_changed(&mut self, page: &gpui::Entity<crate::page::PageView>, cx: &mut Context<Self>) {
        let shown = self.shown.plugin_tabs.iter().any(|tab| tab.page == *page && self.shown.active == Active::Plugin(tab.id));
        if shown {
            cx.notify_workspace();
        }
    }
}
