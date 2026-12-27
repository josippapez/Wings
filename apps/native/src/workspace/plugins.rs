//! Pages of the desktop's plugins as tabs. Each one open runs a frame of its plugin until the tab closes. A plugin that
//! is on but has no native build is listed in the sidebar, as needing an update for the native app, or, when it is written
//! in JavaScript, which no longer runs, as needing an update.

use crate::workspace::NotifyWorkspace;
use gpui::{
    AnyElement, Context, Entity, FocusHandle, FontWeight, Role, SharedString, Window, div,
    prelude::*, px, rgb, rgba,
};

use crate::{
    icons::{Icon, icon},
    page::PageView,
    saved::SavedPluginTab,
    theme,
};

use super::{Active, HAIRLINE, Workspace};

/// A page of a plugin open as a tab. Its frame stops when the tab is dropped.
pub(super) struct PluginTab {
    pub(super) id: usize,
    pub(super) plugin: String,
    pub(super) view: String,
    pub(super) title: SharedString,
    /// What `wings.openView` opened it with, which the page reads with `viewArgs`.
    pub(super) args: Option<serde_json::Value>,
    pub(super) state: crate::page::plugin::FrameState,
    pub(super) page: Entity<PageView>,
    pub(super) focus: FocusHandle,
    /// The tab whose page opened this one beside itself (`openView` with `after: "self"`), which the Chat view's
    /// breadcrumbs lead back to. Kept while the app runs: tab ids aren't saved, so a restart forgets it.
    pub(super) opener: Option<usize>,
    /// A tab opened for another that was moved into a tab of its own (`showTab`, `placeTab`): its opener's page points at it
    /// instead of drawing it, and it isn't drawn there again until it is put back (`placeTab` "beside"). Not saved, as `opener`.
    pub(super) own: bool,
    /// How many times a plain `openView` asked for this tab while the Chat view had its opener in front (`open_view_beside_chat`):
    /// the opener's page hears it with the tab (`asked`) and brings the tab to the front of its pane when it grows.
    pub(super) asked: u32,
    /// How many times its page asked to be put away (`placeTab` "away"), which its opener hears and closes its pane on.
    pub(super) away: u32,
    /// The project its page moved it from (`moveTab`), where it goes back when the one it is in now is removed.
    pub(super) moved_from: Option<std::path::PathBuf>,
}

impl PluginTab {
    /// What its tab shows: what its page named it, or its view's title.
    pub(super) fn label(&self) -> SharedString {
        self.state.title().map_or_else(|| self.title.clone(), SharedString::from)
    }

    /// The tab as the file keeps it.
    pub(super) fn saved(&self) -> SavedPluginTab {
        SavedPluginTab {
            plugin: self.plugin.clone(),
            view: self.view.clone(),
            args: self.args.clone(),
            state: Some(self.state.value()).filter(|value| !value.is_null()),
            key: Some(self.state.key()),
            agent: self.state.agent().map(|agent| crate::saved::SavedTabAgent {
                name: agent.name,
                mark: agent.mark,
                session_id: agent.session_id,
                opener: agent.opener,
            }),
            moved_from: self.moved_from.clone(),
        }
    }
}

impl Workspace {
    pub(super) fn has_tasks_board(&self) -> bool {
        self.plugins.iter().any(|plugin| {
            plugin.id == "tasks" && plugin.pages.iter().any(|page| page.id == "board")
        })
    }

    fn is_tasks_board(plugin: &str, view: &str) -> bool {
        plugin == "tasks" && view == "board"
    }
    /// Shows the plugin's page in this project, opening it unless it is open already. A page that sets `multiple` opens
    /// another tab each time, unless one has the same `args`. A tab that is open with other `args` takes the new ones and
    /// starts over, as the desktop's `openViewTab` does. False when no running plugin has that page.
    pub fn open_plugin_view(
        &mut self,
        plugin: &str,
        view: &str,
        args: Option<serde_json::Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let multiple = self
            .plugins
            .iter()
            .filter(|installed| installed.id == plugin)
            .flat_map(|installed| &installed.pages)
            .find(|page| page.id == view)
            .map(|page| page.multiple);
        let Some(multiple) = multiple else {
            return false;
        };
        let same_view = |tab: &&PluginTab| tab.plugin == plugin && tab.view == view;
        let with_these_args = if multiple && args.is_some() {
            self.shown.plugin_tabs
                .iter()
                .find(|tab| same_view(tab) && tab.args == args)
                .map(|tab| tab.id)
        } else {
            None
        };
        let open = if multiple {
            None
        } else {
            self.shown.plugin_tabs.iter().find(same_view)
        };
        let id = match (with_these_args, open) {
            (Some(id), _) => Some(id),
            (None, Some(tab)) if args.is_none() || tab.args == args => Some(tab.id),
            (None, Some(tab)) => {
                let id = tab.id;
                let state = self.plugin_env.tab_state(None).in_project(self.config.project.clone());
                self.plugin_page(plugin, view, args.as_ref(), state.clone(), cx)
                    .and_then(|(page, _)| {
                        let tab = self.shown.plugin_tabs.iter_mut().find(|tab| tab.id == id)?;
                        tab.page = page;
                        tab.args = args;
                        tab.state = state;
                        Some(id)
                    })
            }
            (None, None) => self.new_plugin_tab(plugin, view, args, cx),
        };
        let Some(id) = id else {
            return false;
        };
        if Self::is_tasks_board(plugin, view) {
            self.shown.issues_open = true;
        }
        self.show(Active::Plugin(id), window, cx);
        true
    }

    /// The page's frame, started with `args`, and the page's title.
    fn plugin_page(
        &self,
        plugin: &str,
        view: &str,
        args: Option<&serde_json::Value>,
        state: crate::page::plugin::FrameState,
        cx: &mut Context<Self>,
    ) -> Option<(Entity<PageView>, String)> {
        let installed = self
            .plugins
            .iter()
            .find(|installed| installed.id == plugin)?;
        let page = installed.pages.iter().find(|page| page.id == view)?;
        let (host, source, title) = (
            installed.host.clone(),
            page.source.clone(),
            page.title.clone(),
        );
        let page = cx.new(|cx| PageView::in_plugin_with_state(&host, &source, args, state, cx).in_card());
        // The window's top row follows a page that gains or loses its header (`chat_head`).
        cx.subscribe(&page, |this, page, _: &crate::page::HeadChanged, cx| this.head_changed(&page, cx)).detach();
        Some((page, title))
    }

    /// The tab's id: it starts the page's frame, so nothing but the tab and its place in the strip is left to do.
    pub(super) fn new_plugin_tab(
        &mut self,
        plugin: &str,
        view: &str,
        args: Option<serde_json::Value>,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let project = self.config.project.clone();
        self.new_plugin_tab_with_state(plugin, view, args, None, None, &project, cx)
    }

    fn new_plugin_tab_with_state(
        &mut self,
        plugin: &str,
        view: &str,
        args: Option<serde_json::Value>,
        initial: Option<serde_json::Value>,
        key: Option<String>,
        project: &std::path::Path,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let state = self.plugin_env.tab_state(initial).with_key(key).in_project(project.to_owned());
        let (page, title) = self.plugin_page(plugin, view, args.as_ref(), state.clone(), cx)?;
        let focus = cx.focus_handle().tab_stop(true);
        page.update(cx, |page, _| page.set_host_focus(focus.clone()));
        let id = self.next_tab;
        self.next_tab += 1;
        self.shown.plugin_tabs.push(PluginTab {
            id,
            plugin: plugin.into(),
            view: view.into(),
            title: title.into(),
            args,
            state,
            page,
            focus,
            opener: None,
            own: false,
            asked: 0,
            away: 0,
            moved_from: None,
        });
        Some(id)
    }

    /// Closes the plugin's page `view` wherever it shows: its tabs in this project, its place in the panel on the right,
    /// its window and its dialog. A view a plugin has no page for is left alone.
    pub(super) fn close_plugin_view(
        &mut self,
        plugin: &str,
        view: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        while let Some(index) = self
            .shown
            .plugin_tabs
            .iter()
            .position(|tab| tab.plugin == plugin && tab.view == view)
        {
            self.close_plugin_tab(index, window, cx);
        }
        let key = (plugin.to_owned(), view.to_owned());
        self.right.remove(&key);
        self.sidebar_pages.remove(&key);
        if let Some(handle) = self.plugin_ui.windows.remove(&key) {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        self.close_plugin_modal(Some(&key), window, cx);
        self.sync_plugin_visibility(cx);
        cx.notify_workspace();
    }

    /// Opens the pages a project had open, except those whose plugin is off, gone or no longer has the page, as the
    /// desktop drops the view tabs of a plugin that is turned off. Each saved page's new tab, if it got one.
    pub(super) fn restore_plugin_tabs(
        &mut self,
        saved: &[SavedPluginTab],
        project: &std::path::Path,
        cx: &mut Context<Self>,
    ) -> Vec<Option<usize>> {
        saved
            .iter()
            .map(|tab| {
                let id = self.new_plugin_tab_with_state(
                    &tab.plugin,
                    &tab.view,
                    tab.args.clone(),
                    tab.state.clone(),
                    tab.key.clone(),
                    project,
                    cx,
                )?;
                if let Some(made) = self.shown.plugin_tabs.iter_mut().find(|made| made.id == id) {
                    made.moved_from = tab.moved_from.clone();
                }
                Some(id)
            })
            .collect()
    }

    /// Closes the tab whose page asked (`closeTab`), in whichever project it is: one in a project behind the shown one
    /// asked too, and stayed open.
    pub(super) fn close_tab_of_page(&mut self, state: &crate::page::plugin::FrameState, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.all_plugin_tabs().find(|(_, tab)| tab.state.same(state)).map(|(project, _)| project.to_path_buf()) else {
            return;
        };
        let close = |w: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if let Some(index) = w.shown.plugin_tabs.iter().position(|tab| tab.state.same(state)) {
                w.close_plugin_tab(index, window, cx);
            }
        };
        if project == self.config.project { close(self, window, cx) } else { self.in_project(project, window, cx, close) }
    }

    /// Stops the page's frame, and shows the tab next to it, as closing a terminal does.
    pub(super) fn close_plugin_tab(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The terminals its agent opened go on running, as tabs of their own.
        self.release_page_terminals(self.shown.plugin_tabs[index].id);
        let tab = self.shown.plugin_tabs.remove(index);
        if Self::is_tasks_board(&tab.plugin, &tab.view) {
            self.shown.issues_open = false;
        }
        self.after_closing(
            Active::Plugin(tab.id),
            self.shown.terminals.len() + index,
            window,
            cx,
        );
        self.sync_page_tabs(cx);
    }

    /// The plugins that are on and approved but don't run here, which the desktop runs: they have no native build. As
    /// `(id, name, built for JavaScript)`. Kept until `plugins.json` or the running plugins change, since listing the store takes about half a
    /// millisecond for a dozen plugins and the sidebar draws every frame.
    pub(super) fn plugins_without_native_build(&self) -> Vec<(String, String, bool)> {
        let written = self
            .config
            .plugins
            .as_ref()
            .and_then(|paths| paths.state.metadata().ok())
            .and_then(|meta| meta.modified().ok());
        let running: Vec<String> = self
            .plugins
            .iter()
            .map(|installed| installed.id.clone())
            .collect();
        let key = (written, running);
        let mut cached = self.plugin_ui.needs_update.borrow_mut();
        if cached.0.as_ref() != Some(&key) {
            let list = self
                .plugin_views()
                .into_iter()
                .filter(|view| {
                    view.enabled && view.approved && !self.plugin_runs(&view.manifest.id)
                })
                .map(|view| {
                    let javascript = self.built_for_javascript(&view);
                    (view.manifest.id, view.manifest.name, javascript)
                })
                .collect();
            *cached = (Some(key), list);
        }
        cached.1.clone()
    }

    /// The sidebar's Plugins section, which shows only while a plugin waits for a native build. Pages open from the +
    /// menu and the project's sections, as in the desktop.
    pub(super) fn plugin_list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let scale = super::sidebar::Scale::of(cx);
        // On and approved, but with no native build: the desktop runs it, and here it is listed with what it needs,
        // rather than missing, and opens its entry in Settings → Plugins. More than two take one row, so a dozen
        // desktop-only plugins don't push the projects off the sidebar.
        let mut waiting = self.plugins_without_native_build();
        let many = waiting.len() > 2;
        if many {
            let (first, javascript) = (waiting[0].0.clone(), waiting.iter().all(|(.., js)| *js));
            waiting = vec![(first, format!("{} plugins", waiting.len()), javascript)];
        }
        let waiting: Vec<_> = waiting
            .into_iter()
            .enumerate()
            .map(|(index, (id, name, javascript))| {
                let needs = match (javascript, many) {
                    // Settings says what to do; a longer line was cut off at the sidebar's width.
                    (true, false) => "Built for JavaScript",
                    (true, true) => "Need an update",
                    (false, false) => "Needs an update for the native app",
                    (false, true) => "Need an update for the native app",
                };
                div()
                    .id(("plugin-needs-update", index))
                    .role(Role::Button)
                    .aria_label(format!("{name}, {}", needs.to_lowercase()))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .py(px(3.0))
                    .px(px(8.0))
                    .rounded(px(theme::RADIUS))
                    .cursor_pointer()
                    .hover(|style| crate::ui::material::hovered(style))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_settings(window, cx);
                        if let Some(dialog) = &mut this.settings {
                            dialog.section = super::settings::Section::Plugins;
                        }
                        this.manage.selected = Some(id.clone());
                        cx.notify_workspace();
                    }))
                    .child(icon(Icon::Puzzle, 16.0, theme::muted_foreground()))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(scale.px(13.0))
                                    .line_height(scale.px(18.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::muted_foreground()))
                                    .child(name),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(scale.px(11.0))
                                    .line_height(scale.px(15.0))
                                    .text_color(rgb(theme::muted_foreground()))
                                    .child(needs),
                            ),
                    )
            })
            .collect();
        if waiting.is_empty() {
            return None;
        }
        Some(
            div()
                .id("plugins")
                .role(Role::List)
                .aria_label("Plugins")
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(1.0))
                // Drawn like the Agents section under it.
                .mx(px(8.0))
                .pt(px(8.0))
                .pb(px(8.0))
                .border_t_1()
                .border_color(rgba(HAIRLINE))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .px(px(8.0))
                        .pb(px(4.0))
                        .line_height(scale.px(18.0))
                        .text_size(scale.px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::muted_foreground()))
                        .child("Plugins"),
                )
                .children(waiting)
                .into_any_element(),
        )
    }
}
