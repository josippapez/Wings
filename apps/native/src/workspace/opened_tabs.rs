//! The tabs a tab's agent opened for itself. A plugin whose manifest declares `tabs` in `contributes.ui`, like a chat, can have
//! the views other plugins open for its agent (`openView`'s `for`, which Browser's tools use) as ordinary tabs of their own,
//! right after its tab, with it as their opener. Its page hears which they are (`tabs`) and draws one where it leaves an
//! `OpenedTab` node: the tab's own page, in a layer of the window as a page's terminals are, so what happens in it never
//! draws the opener's page again.

use crate::workspace::NotifyWorkspace;
use gpui::{AnyElement, Context, Window, prelude::*};
use gpui::{SharedString, StyleRefinement};

use crate::{page::plugin::OpenView, ui};

use super::{Active, Workspace, agent_terminals::page_of_caller, views::View};

impl Workspace {
    /// Whether the plugin `plugin` takes tabs: it declares `tabs` in `contributes.ui`.
    pub(super) fn takes_tabs(&self, plugin: &str) -> bool {
        self.plugins
            .iter()
            .any(|installed| installed.id == plugin && installed.plugin.manifest.contributes.ui.iter().any(|ui| ui == "tabs"))
    }

    /// The tabs of the project on screen that the tab `tab` opened, in the strip's order.
    pub(super) fn opened_tabs_of(&self, tab: usize) -> Vec<usize> {
        self.shown.plugin_tabs.iter().filter(|opened| opened.opener == Some(tab)).map(|opened| opened.id).collect()
    }

    /// Tells the page of each plugin tab that takes tabs which tabs it opened, with their plugin, view, title and icon
    /// (`tabs`). A page hears the list again only when it changed.
    pub(super) fn sync_page_tabs(&self, cx: &mut Context<Self>) {
        for tab in &self.shown.plugin_tabs {
            if !self.takes_tabs(&tab.plugin) {
                continue;
            }
            let opened = self.opened_tabs_of(tab.id);
            let list: Vec<serde_json::Value> = opened
                .iter()
                .filter_map(|id| self.shown.plugin_tabs.iter().find(|tab| tab.id == *id))
                .map(|tab| {
                    let icon = self
                        .plugins
                        .iter()
                        .find(|installed| installed.id == tab.plugin)
                        .and_then(|installed| installed.plugin.manifest.contributes.views.iter().find(|view| view.id == tab.view))
                        .map_or("", |view| view.icon.as_str());
                    serde_json::json!({ "tab": tab.id.to_string(), "plugin": tab.plugin, "view": tab.view, "title": tab.label(), "icon": icon })
                })
                .collect();
            let json = serde_json::Value::Array(list).to_string();
            tab.page.update(cx, |page, cx| page.set_tabs(opened, json, cx));
        }
    }

    /// Whether the tab `tab` is drawn in its opener's page now: its opener is in front and draws an `OpenedTab` for it. Such a
    /// tab is on screen though it isn't the front tab, and is never also drawn as one.
    pub(super) fn tab_docked(&self, tab: &super::plugins::PluginTab, cx: &gpui::App) -> bool {
        let Some(opener) = tab.opener else { return false };
        self.shown.active == Active::Plugin(opener)
            && !(self.welcome || self.loose_page().is_some())
            && self
                .shown
                .plugin_tabs
                .iter()
                .find(|t| t.id == opener)
                .is_some_and(|opener| opener.page.read(cx).docked_tabs().contains(&tab.id))
    }

    /// Whether the plugin tab `tab` is on screen: the front tab, or drawn in its opener's page.
    pub(super) fn plugin_tab_visible(&self, tab: &super::plugins::PluginTab, cx: &gpui::App) -> bool {
        self.shown.active == Active::Plugin(tab.id) || self.tab_docked(tab, cx)
    }

    /// The tabs of the plugin tab on screen, each at the place its page leaves for it (`page::TABS`). They are put on screen
    /// in this draw, so their web views show at their places.
    pub(super) fn opened_tabs_layer(&self, window: &Window, cx: &mut Context<Self>) -> Vec<(SharedString, AnyElement)> {
        let Active::Plugin(opener) = self.shown.active else {
            return Vec::new();
        };
        let id = window.window_handle().window_id();
        let mut layer = Vec::new();
        for tab in self.shown.plugin_tabs.iter().filter(|tab| tab.opener == Some(opener)) {
            // Kept in step with the opener's page, which may draw its `OpenedTab` or stop between two draws.
            let docked = self.tab_docked(tab, cx);
            tab.page.read(cx).set_visible(docked);
            if docked {
                tab.page.read(cx).set_placed("pane");
                ui::place_view(tab.page.entity_id(), id);
                layer.push((
                    crate::page::tab_slot(tab.id),
                    tab.page.clone().cached(StyleRefinement::default().size_full()).into_any_element(),
                ));
            }
        }
        layer
    }

    /// `openView` with `for` from the plugin that answers a tool call of the agent `caller`, which is one of Wings' tab ids
    /// (`tab-12`): the view opens as a tab right after the caller's tab, in the caller's project, with it as its opener. In
    /// the Terminals view, with the caller's project on screen, it is shown, as a tab that opens for you is; in the Chat view
    /// it stays out of sight, for the caller's page to draw. Refused when the caller isn't a tab, or its plugin doesn't take
    /// tabs, so the plugin that asked can open the view as it always did.
    pub(super) fn open_view_for_caller(
        &mut self,
        plan: OpenView,
        caller: &str,
        reply: crate::page::runtime::Reply,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(owner) = page_of_caller(caller) else {
            return reply.err(format!("{caller} is not a tab that takes tabs"));
        };
        let Some((project, opener)) = self.all_plugin_tabs().find(|(_, tab)| tab.id == owner).map(|(project, tab)| (project.to_path_buf(), tab.plugin.clone())) else {
            return reply.err(format!("No tab {caller}. It was closed."));
        };
        if !self.takes_tabs(&opener) {
            return reply.err(format!("{caller} doesn't take tabs"));
        }
        let shown = self.config.project.clone();
        let show = self.view() == View::Terminals && project == shown && !self.welcome;
        let open = |this: &mut Self, cx: &mut Context<Self>| {
            let id = this.new_plugin_tab(&plan.plugin, &plan.id, plan.args.clone(), cx)?;
            let after = this.shown.plugin_tabs.iter().position(|tab| tab.id == owner)?;
            if let Some(tab) = this.shown.plugin_tabs.iter_mut().find(|tab| tab.id == id) {
                tab.opener = Some(owner);
            }
            this.move_tab_to(Active::Plugin(id), after + 1, cx);
            Some(id)
        };
        let opened = if project == shown && !self.welcome {
            open(self, cx)
        } else {
            let opened = self.in_project(project, window, cx, |this, _, cx| open(this, cx));
            self.show_project_again(shown, window, cx);
            opened
        };
        let Some(id) = opened else {
            return reply.err("The view has no native tab page".into());
        };
        if show {
            self.show(Active::Plugin(id), window, cx);
        }
        self.sync_page_tabs(cx);
        self.sync_plugin_visibility(cx);
        self.sync_plugins(cx);
        cx.notify_workspace();
        reply.ok(serde_json::json!({ "tabId": super::agent_terminals::page_caller(id) }).to_string());
    }

    /// `showTab` from the page `frame` of `plugin`: the tab `tab` comes to the front, once it is a tab that page's tab opened. Showing
    /// it makes it the active tab, so it is no longer drawn in its opener's page (one page is never drawn in two places).
    pub(super) fn show_opened_tab(
        &mut self,
        plugin: &str,
        frame: u64,
        tab: u64,
        reply: crate::page::runtime::Reply,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(opener) = self.shown.plugin_tabs.iter().find(|tab| tab.plugin == plugin && tab.state.frame() == Some(frame)).map(|tab| tab.id) else {
            return reply.err("This page isn't a tab on screen".into());
        };
        let Some(id) = self.shown.plugin_tabs.iter().find(|shown| shown.id as u64 == tab && shown.opener == Some(opener)).map(|shown| shown.id) else {
            return reply.err(format!("Tab {tab} isn't one this page opened"));
        };
        self.show(Active::Plugin(id), window, cx);
        reply.ok("null".into());
    }
}
