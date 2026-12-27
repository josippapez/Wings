//! The tabs a tab's agent opened for itself. A plugin whose manifest declares `tabs` in `contributes.ui`, like a chat, can have
//! the views other plugins open for its agent (`openView`'s `for`, which Browser's tools use) as ordinary tabs of their own,
//! right after its tab, with it as their opener. Its page hears which they are (`tabs`) and draws one where it leaves an
//! `OpenedTab` node: the tab's own page, in a layer of the window as a page's terminals are, so what happens in it never
//! draws the opener's page again.

use std::path::Path;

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

    /// The tabs linked to `tab` in any project, shown or parked, with their project: those whose agent was opened by the agent of
    /// `tab` (its `opener` is `tab`'s session) and that no tab was opened for. A thread's chat lives in its repo's project, and
    /// the coordinator in the home's, so tab ids (one counter for the whole window, never reused) are what tie them. Only tabs
    /// of `tab`'s own plugin: a page names its agent's session and opener itself, so another plugin could claim either.
    pub(super) fn linked_tabs_of(&self, tab: &super::plugins::PluginTab) -> Vec<(&Path, &super::plugins::PluginTab)> {
        let Some(session) = tab.state.agent().and_then(|agent| agent.session_id) else { return Vec::new() };
        let mut linked: Vec<_> = self
            .all_plugin_tabs()
            .filter(|(_, other)| other.id != tab.id && other.opener.is_none() && other.plugin == tab.plugin)
            .filter(|(_, other)| other.state.agent().and_then(|agent| agent.opener).is_some_and(|opener| opener == session))
            .collect();
        linked.sort_by_key(|(_, other)| other.id);
        linked
    }

    /// Tells the page of each plugin tab that takes tabs which tabs it opened, with their plugin, view, the view's title, title, icon and whether
    /// each was moved into a tab of its own (`own`), which the page then points at instead of drawing (`tabs`). Tabs of other projects
    /// whose agent its agent opened (`linked_tabs_of`) come after them, with `linked`, their `session` and `project`. A page hears the list
    /// again only when it changed.
    pub(super) fn sync_page_tabs(&self, cx: &mut Context<Self>) {
        for tab in &self.shown.plugin_tabs {
            if !self.takes_tabs(&tab.plugin) {
                continue;
            }
            let mut opened = self.opened_tabs_of(tab.id);
            let mut entries: Vec<(&super::plugins::PluginTab, Option<(&Path, String)>)> =
                opened.iter().filter_map(|id| self.shown.plugin_tabs.iter().find(|tab| tab.id == *id)).map(|tab| (tab, None)).collect();
            let linked = self.linked_tabs_of(tab);
            let linked_ids: Vec<usize> = linked.iter().map(|(_, other)| other.id).collect();
            for (project, other) in linked {
                let session = other.state.agent().and_then(|agent| agent.session_id).unwrap_or_default();
                entries.push((other, Some((project, session))));
                opened.push(other.id);
            }
            let list: Vec<serde_json::Value> = entries
                .into_iter()
                .map(|(tab, linked)| {
                    let icon = self
                        .plugins
                        .iter()
                        .find(|installed| installed.id == tab.plugin)
                        .and_then(|installed| installed.plugin.manifest.contributes.views.iter().find(|view| view.id == tab.view))
                        .map_or("", |view| view.icon.as_str());
                    let mut entry = serde_json::json!({ "tab": tab.id.to_string(), "plugin": tab.plugin, "view": tab.view, "title": tab.label(), "icon": icon, "own": tab.own, "asked": tab.asked, "away": tab.away, "viewTitle": tab.title });
                    if let Some((project, session)) = linked {
                        entry["linked"] = true.into();
                        entry["session"] = session.into();
                        entry["project"] = project.to_string_lossy().into_owned().into();
                    }
                    entry
                })
                .collect();
            let json = serde_json::Value::Array(list).to_string();
            tab.page.update(cx, |page, cx| {
                page.set_linked_tabs(linked_ids);
                page.set_tabs(opened, json, cx)
            });
        }
    }

    /// Whether the tab `tab` is drawn in its opener's page now: its opener is in front and draws an `OpenedTab` for it, and it
    /// wasn't moved into a tab of its own. Such a tab is on screen though it isn't the front tab, and is never also drawn as one.
    pub(super) fn tab_docked(&self, tab: &super::plugins::PluginTab, cx: &gpui::App) -> bool {
        if tab.own || self.welcome || self.loose_page().is_some() {
            return false;
        }
        let Active::Plugin(front) = self.shown.active else { return false };
        // A linked tab, of any project, is drawn by the front tab it is linked to; one opened for a tab, by that tab.
        let draws = |page: &crate::page::PageView| page.docked_tabs().contains(&tab.id);
        match tab.opener {
            Some(opener) => opener == front && self.shown.plugin_tabs.iter().find(|t| t.id == opener).is_some_and(|opener| draws(opener.page.read(cx))),
            None => {
                tab.id != front
                    && self.shown.plugin_tabs.iter().find(|t| t.id == front).is_some_and(|front| {
                        let page = front.page.read(cx);
                        page.linked_tabs().contains(&tab.id) && draws(page)
                    })
            }
        }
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
                tab.page.read(cx).set_placed("pane", None);
                ui::place_view(tab.page.entity_id(), id);
                layer.push((
                    crate::page::tab_slot(tab.id),
                    tab.page.clone().cached(StyleRefinement::default().size_full()).into_any_element(),
                ));
            }
        }
        // The tabs linked to this one, which run in other projects as often as not.
        let linked = self.shown.plugin_tabs.iter().find(|tab| tab.id == opener).map(|tab| tab.page.read(cx).linked_tabs()).unwrap_or_default();
        for tab in self.all_plugin_tabs().map(|(_, tab)| tab).filter(|tab| linked.contains(&tab.id)) {
            let docked = self.tab_docked(tab, cx);
            tab.page.read(cx).set_visible(docked);
            if docked {
                tab.page.read(cx).set_placed("pane", None);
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

    /// The chat tab a plain `openView` as a tab opens beside instead of as a tab of its own: in the Chat view, the front tab, when its
    /// plugin takes tabs and isn't the plugin that opens the view (a chat opening its own pages keeps them as tabs of their
    /// own). Not `after`, `for` or `projectId`, which
    /// ask for a place of their own.
    pub(super) fn chat_to_open_beside(&self, plan: &OpenView) -> Option<usize> {
        if plan.place != "tab" || plan.after.is_some() || plan.for_caller.is_some() || plan.project.is_some() {
            return None;
        }
        self.chat_for_docking(&plan.plugin)
    }

    /// The front tab in the Chat view, when its plugin takes tabs and isn't `plugin`: what `plugin` opens docks beside it.
    pub(super) fn chat_for_docking(&self, plugin: &str) -> Option<usize> {
        if !self.view().paged() || self.welcome || self.loose_page().is_some() {
            return None;
        }
        let Active::Plugin(front) = self.shown.active else { return None };
        let chat = self.shown.plugin_tabs.iter().find(|tab| tab.id == front)?;
        (chat.plugin != plugin && self.takes_tabs(&chat.plugin)).then_some(front)
    }

    /// A plain `openView` as a tab, in the Chat view with `chat` in front: the view opens as a tab opened for that chat, as `for`
    /// does, and the chat stays in front. One already open for it with the same view and args isn't opened again. Either way the chat
    /// hears it was asked for (`asked`) and shows it in its pane.
    pub(super) fn open_view_beside_chat(&mut self, plan: OpenView, chat: usize, reply: crate::page::runtime::Reply, cx: &mut Context<Self>) {
        let same = |tab: &&super::plugins::PluginTab| tab.opener == Some(chat) && tab.plugin == plan.plugin && tab.view == plan.id && tab.args == plan.args;
        let id = match self.shown.plugin_tabs.iter().find(same).map(|tab| tab.id) {
            Some(id) => Some(id),
            None => self.new_plugin_tab(&plan.plugin, &plan.id, plan.args.clone(), cx),
        };
        let Some(id) = id else {
            return reply.err("The view has no native tab page".into());
        };
        self.dock_beside_chat(id, chat, cx);
        reply.ok(serde_json::json!({ "tabId": super::agent_terminals::page_caller(id) }).to_string());
    }

    /// The tab `id` is `chat`'s to show, right after it when it wasn't already, and the chat hears it was asked for (`asked`).
    pub(super) fn dock_beside_chat(&mut self, id: usize, chat: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.shown.plugin_tabs.iter_mut().find(|tab| tab.id == id) else { return };
        tab.asked += 1;
        if tab.opener.replace(chat).is_none()
            && let Some(after) = self.shown.plugin_tabs.iter().position(|tab| tab.id == chat)
        {
            self.move_tab_to(Active::Plugin(id), after + 1, cx);
        }
        self.sync_page_tabs(cx);
        self.sync_plugin_visibility(cx);
        self.sync_plugins(cx);
        cx.notify_workspace();
    }

    /// The tab `tab` was opened for, as the page told it is a tab of its own hears it (`placed`'s `opener`): its title and what
    /// its agent does, for the way back to it. None once that tab closed.
    fn opener_of(&self, tab: &super::plugins::PluginTab) -> Option<serde_json::Value> {
        let opener = self.shown.plugin_tabs.iter().find(|shown| Some(shown.id) == tab.opener)?;
        Some(serde_json::json!({ "title": opener.label(), "state": opener.state.agent().map(|agent| agent.state) }))
    }

    /// Tells the front tab, when it was opened for another, that it is a page of its own (`placed` "page"), with what its
    /// opener is called and does now. Sent again only when that changed.
    pub(super) fn tell_placed(&self, cx: &gpui::App) {
        let Active::Plugin(front) = self.shown.active else { return };
        if let Some(tab) = self.shown.plugin_tabs.iter().find(|tab| tab.id == front && tab.opener.is_some()) {
            tab.page.read(cx).set_placed("page", self.opener_of(tab));
        }
    }

    /// `placeTab` from the page `frame` of `plugin`: `tab`, one that page's tab opened, or the page's own tab when none (which has
    /// to have been opened for another), goes `to` a tab of its own and comes to the front ("own"), or back into its opener's
    /// page, which comes to the front ("beside"), or only its opener comes to the front ("opener"), or is put away by its opener,
    /// which hears it (`away`) and stops drawing it ("away"). Each comes only from a click.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn place_opened_tab(
        &mut self,
        plugin: &str,
        frame: u64,
        tab: Option<u64>,
        to: &str,
        reply: crate::page::runtime::Reply,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(caller) = self.shown.plugin_tabs.iter().find(|tab| tab.plugin == plugin && tab.state.frame() == Some(frame)).map(|tab| tab.id) else {
            return reply.err("This page isn't a tab on screen".into());
        };
        let moved = match tab {
            Some(tab) => self.shown.plugin_tabs.iter().find(|shown| shown.id as u64 == tab && shown.opener == Some(caller)),
            None => self.shown.plugin_tabs.iter().find(|shown| shown.id == caller && shown.opener.is_some()),
        };
        let Some((moved, opener)) = moved.map(|tab| (tab.id, tab.opener)) else {
            return reply.err(match tab {
                Some(tab) => format!("Tab {tab} isn't one this page opened"),
                None => "This page wasn't opened for another tab".into(),
            });
        };
        let opener = opener.filter(|opener| self.shown.plugin_tabs.iter().any(|tab| tab.id == *opener));
        let show = match (to, opener) {
            ("own", _) => moved,
            (_, Some(opener)) => opener,
            (_, None) => return reply.err("The tab it was opened for is closed".into()),
        };
        if let Some(tab) = self.shown.plugin_tabs.iter_mut().find(|tab| tab.id == moved) {
            match to {
                "opener" => {}
                "away" => tab.away += 1,
                _ => tab.own = to == "own",
            }
        }
        if self.shown.active != Active::Plugin(show) {
            self.show(Active::Plugin(show), window, cx);
        }
        self.sync_page_tabs(cx);
        self.sync_plugin_visibility(cx);
        cx.notify_workspace();
        reply.ok("null".into());
    }

    /// `showTab` from the page `frame` of `plugin`: the tab `tab` comes to the front, once it is a tab that page's tab opened. Showing
    /// it makes it the active tab of its own, so it is no longer drawn in its opener's page (one page is never drawn in two places),
    /// and its opener points at it until it is put back (`placeTab` "beside").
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
        if let Some(tab) = self.shown.plugin_tabs.iter_mut().find(|tab| tab.id == id) {
            tab.own = true;
        }
        self.show(Active::Plugin(id), window, cx);
        self.sync_page_tabs(cx);
        reply.ok("null".into());
    }
}
