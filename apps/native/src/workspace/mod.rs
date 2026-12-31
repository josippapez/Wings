//! The window: terminal tabs whose panes split like the desktop app's, pages of the desktop's plugins as tabs, and the
//! Issues tab, with the desktop app's shortcuts.

mod agent_list;
mod agent_terminals;
#[cfg(all(test, feature = "test-support"))]
mod agent_terminals_tests;
mod claude;
pub use claude::AccountStatus;
mod context_menu;
#[cfg(all(test, feature = "test-support"))]
mod desktop_parity_tests;
#[cfg(all(test, feature = "test-support"))]
mod terminal_background_tests;
mod diff;
mod disk_access;
mod first_launch_plugins;
mod dock;
#[cfg(all(test, feature = "test-support"))]
mod dock_tests;
mod drag_slot;
mod chat_head;
mod close_chat;
pub mod computers;
#[cfg(all(test, feature = "test-support"))]
mod close_keys_tests;
#[cfg(all(test, feature = "test-support"))]
mod chat_plugin_tests;
mod editor;
mod file_view;
pub(crate) mod exits;
mod toasts;
#[cfg(all(test, feature = "test-support"))]
mod finder_tests;
mod floating;
mod global_hotkey;
mod harnesses;
mod tools;
mod history;
#[cfg(all(test, feature = "test-support"))]
mod hotkey_tests;
mod inbox;
mod keys;
mod links;
mod main_column;
#[cfg(all(test, feature = "test-support"))]
mod manage_tests;
mod nav;
mod opened_tabs;
mod web_page;
mod tab_head;
#[cfg(all(test, feature = "test-support"))]
mod tab_head_tests;
mod tabs_rail;
#[cfg(all(test, feature = "test-support"))]
mod tabs_rail_tests;
#[cfg(all(test, feature = "test-support"))]
mod opened_tabs_tests;
mod project_tab_list;
#[cfg(all(test, feature = "test-support"))]
mod project_tab_list_tests;
#[cfg(all(test, feature = "test-support"))]
mod narrow_tests;
#[cfg(all(test, feature = "test-support"))]
mod nav_tests;
#[cfg(all(test, feature = "test-support"))]
mod panes_look_tests;
#[cfg(unix)]
mod older_servers;
mod opencode;
mod palette;
mod pane_card;
mod panes;
mod parts;
mod persist;
mod plugin_env;
mod plugin_manage;
mod plugin_detail_ui;
mod plugin_manage_ui;
mod plugin_modal;
mod plugin_tab_place;
#[cfg(all(test, feature = "test-support"))]
mod plugin_tests;
#[cfg(all(test, feature = "test-support"))]
mod web_tests;
#[cfg(all(test, feature = "test-support"))]
mod performance_tests;
#[cfg(all(test, feature = "test-support"))]
mod page_keys_tests;
mod plugin_ui;
mod plugin_updates;
mod plugin_windows;
mod plugins;
mod project;
mod project_page;
mod project_sections;
mod project_tabs;
mod quick;
mod rank;
mod right_edge;
mod right_stack;
mod semantic;
mod settings;
mod setup_approval;
mod sidebar;
mod sleep;
mod sound;
mod status;
mod summaries;
mod pane_motion;
mod tab_drag;
mod tab_motion;
pub(crate) mod tabs;
#[cfg(all(test, feature = "test-support"))]
mod tests;
mod title_bar;
mod updater;
mod usage;
mod views;
#[cfg(all(test, feature = "test-support"))]
mod views_tests;
#[cfg(all(test, feature = "test-support"))]
mod projects_view_tests;
#[cfg(all(test, feature = "test-support"))]
mod chat_agents_tests;
mod welcome;
mod new_project;
mod projects_view;
mod tools_at_start;
mod worktree_setup;

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use gpui::{
    AnyElement, Bounds, Context, Entity, FocusHandle, Focusable, Pixels, ScrollHandle, SharedString,
    StyleRefinement, Subscription, Task, Window, deferred, div, prelude::*, px, rgb, rgba,
};

use crate::ui::behaviors::{Reveal, RevealExt};
use crate::{
    agents::{Agent, PaneInfo},
    host::Config,
    installed::{self, Installed},
    layout::{Dir, Layout},
    page::{PageView, plugin::Env},
    plugin_view::{IssuesEvent, IssuesView},
    projects::{ProjectEntry, Projects},
    saved,
    terminal_view::{MAX_FONT_SIZE, MIN_FONT_SIZE, TerminalFont, TerminalView},
    text_field::TextField,
    theme,
};

/// Around panes that don't have focus.
use crate::ui::{self, HAIRLINE};

struct Pane {
    /// A shell that couldn't start keeps its pane, showing why, until it's closed.
    view: Result<Entity<TerminalView>, SharedString>,
    focus: FocusHandle,
    /// Names the output saved for this pane on quit.
    history: String,
    /// A name you gave the pane, shown instead of its program's title, as in the desktop app.
    name: Option<SharedString>,
    /// The Claude Code account its shell runs under when a plugin chose one apart from the project's.
    claude_account: Option<wings_spaces::claude_accounts::AccountPick>,
    /// The agent session it ran, saved so a restore that can't attach to its program resumes it (`sync_sessions`).
    session: Option<saved::SavedSession>,
    /// Its agent was seen this launch, so the agent leaving ends the session. A restored session waits for its agent.
    agent_seen: bool,
    /// When Wings typed the line that brings its session back, until its agent shows.
    resuming: Option<std::time::Instant>,
    /// Wings ended its idle agent to free memory: `session` resumes when the pane is shown (`sleep.rs`).
    asleep: bool,
    /// The Claude Code session of the agent that opened it with `open_pane`, which the Agents list nests its agent under.
    opener: Option<String>,
    /// Its folder is on a drive that isn't mounted yet: it starts once the drive is there (`panes::start_mounted`).
    mount: Option<panes::MountWait>,
    /// The name field while you edit it, in place of the title.
    renaming: Option<(Entity<TextField>, Subscription)>,
    /// Closes the pane when its shell exits.
    _exit: Option<Subscription>,
}

struct TerminalTab {
    id: usize,
    layout: Layout,
    focused: usize,
    /// A pane filling the tab while the others keep running out of sight, as in the desktop app.
    zoomed: Option<usize>,
    focus: FocusHandle,
}

impl TerminalTab {
    /// Takes `pane` out of the tab, and the pane before it takes focus: false when it was the last, and the tab closes.
    fn take_out(&mut self, pane: usize) -> bool {
        if self.zoomed == Some(pane) {
            self.zoomed = None;
        }
        let order = self.layout.panes();
        let at = order.iter().position(|id| *id == pane).unwrap_or(0);
        match std::mem::replace(&mut self.layout, Layout::Pane(pane)).remove(pane) {
            Some(layout) => {
                if self.focused == pane {
                    self.focused = if at == 0 { order[1] } else { order[at - 1] };
                }
                self.layout = layout;
                true
            }
            None => false,
        }
    }
}

/// What a project that isn't shown keeps: its tabs, with their shells and plugin pages still running.
struct Parked {
    tabs: project_tabs::ProjectTabs,
    /// The right sidebar's pages, when the project kept any, for when it comes back.
    right: Option<right_stack::Stack>,
    /// Restored at launch without being shown (`restore_hidden`): what it restores when it's first shown.
    waiting: Option<persist::Waiting>,
}

/// A divider being dragged: which split, and where that split sits.
struct Drag {
    tab: usize,
    path: Vec<bool>,
    dir: Dir,
    bounds: Bounds<Pixels>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Active {
    Terminal(usize),
    /// A page of an installed plugin, by tab id.
    Plugin(usize),
    /// The project page of the shown project.
    Project,
    Issues,
}

pub struct Workspace {
    /// The shown project's tabs, the front one and the tab each view last showed in it.
    shown: project_tabs::ProjectTabs,
    /// The desktop's plugins that have a native build, each with its main running.
    plugins: Vec<Installed>,
    /// Where the chat is among them.
    chat: views::Chat,
    /// What the plugins ask of the window, and what it tells them.
    plugin_env: Arc<plugin_env::AppEnv>,
    /// The panes, badges, status strips and notices of plugins, as the window shows them.
    plugin_ui: plugin_env::PluginUi,
    /// What plugins list under the projects in the sidebar.
    sections: project_sections::Sections,
    /// Where the project pages are kept, if the desktop's data folder is known.
    project_info: Option<project_page::InfoStore>,
    project_page_focus: FocusHandle,
    /// The chat whose close waits for you to confirm (`close_chat`).
    close_chat: close_chat::CloseChat,
    /// The badge whose card is open.
    badge_card: Option<plugin_ui::BadgeCard>,
    /// The running plugins that may read Claude's transcripts, for sending them each entry.
    transcript_plugins: Vec<wings_plugins::manifest::Plugin>,
    /// The plugin sidebars shown in the panel on the right, stacked top to bottom.
    right: right_stack::Stack,
    /// The sidebar pages started so far, which keep running while the panel is closed or shows another.
    sidebar_pages: HashMap<(String, String), Entity<PageView>>,
    panes: HashMap<usize, Pane>,
    /// The next id for a terminal tab or a plugin tab: the two never share one.
    next_tab: usize,
    next_pane: usize,
    issues: Entity<IssuesView>,
    /// The cached pieces of the window, from just after the workspace is made (see `parts`).
    parts: Option<parts::Parts>,
    /// The window opening as Wings launches, over everything (`ui::launch`).
    launch: Entity<ui::launch::Launch>,
    issues_focus: FocusHandle,
    new_focus: FocusHandle,
    /// Keeps the selected tab in the part of the strip that is not covered by controls.
    tab_scroll: ScrollHandle,
    /// The highlight sliding between tabs and the main column's fade (`tab_motion`).
    tab_motion: tab_motion::TabMotion,
    /// The panes coming in after a split, a close or a zoom (`pane_motion`).
    pane_motion: pane_motion::PaneMotion,
    /// A tab being dragged along the strip (`tab_drag`).
    tab_drags: tab_drag::TabDrags,
    /// The inputs that change the tab strip's available width.
    tab_layout: Option<(Pixels, bool, Option<f32>, bool, usize)>,
    /// The Chat or Terminals view the window is in (`views`).
    view: views::View,
    /// The view of the repos Chat or Terminals the window was last in, which a home gives way to.
    repo_view: views::View,
    /// The last home and the last repo that were on screen, which Projects and Chat or Terminals come back to.
    last_home: Option<PathBuf>,
    last_repo: Option<PathBuf>,
    /// The goal of the project being made, which its coordinator chat starts with (`new_project`).
    first_goal: Option<(PathBuf, String)>,
    new_project: Option<new_project::NewProjectDialog>,
    config: Config,
    window_bounds: Option<saved::SavedWindowBounds>,
    /// Where the active tab's panes go, measured every frame.
    area: Option<Bounds<Pixels>>,
    drag: Option<Drag>,
    /// The native app's own projects, which plugins change.
    spaces: Arc<Projects>,
    /// The projects as the sidebar shows them, from `spaces`.
    projects: Vec<ProjectEntry>,
    /// The Projects homes, from `spaces`. Never in `projects`: the sidebar and the plugins' repo lists know repos only.
    homes: Vec<crate::projects::HomeEntry>,
    /// Other projects' tabs, with their shells still running, while another project is shown.
    parked: HashMap<PathBuf, Parked>,
    sidebar: bool,
    /// The window is too narrow for the docked sidebar, the panes' 320 and the right panel's 250: for the layout the
    /// sidebar steps aside, as when collapsed, and its peek still shows it. Never saved: `sidebar` is the user's choice.
    aside: bool,
    /// The sidebar's width, order, git counts and peek.
    side: sidebar::State,
    /// Layers and popovers that closed, drawn on their way out.
    exits: exits::Exits,
    /// What each pane's agent is doing, from the last detection, by pane.
    agents: HashMap<usize, Agent>,
    /// The same for the sidebar's one-off terminals, by their key.
    loose_agents: HashMap<usize, Agent>,
    /// The account each pane's Claude runs under, by name, when it isn't the default one.
    agent_accounts: HashMap<usize, SharedString>,
    /// What each pane runs now, from the last detection.
    pane_info: HashMap<usize, PaneInfo>,
    /// The terminals agents opened with `open_pane`, and which float over their agent.
    agent_terminals: agent_terminals::AgentTerminals,
    window_active: bool,
    settings: Option<settings::SettingsDialog>,
    updates: updater::Updates,
    /// What the app keeps besides how terminals look: the quick terminal key, the editor, what new tabs open.
    prefs: settings::Prefs,
    /// The editors found on this computer, looked up once.
    editors: Vec<wings_editors::EditorView>,
    /// The menu beside the new tab button is open.
    new_tab_menu: bool,
    /// Back and forward between the places shown.
    nav: nav::Nav,
    /// The sidebar's terminals, which belong to no project, in the order they were opened.
    loose: Vec<quick::QuickTerminal>,
    /// The one Ctrl-` shows and hides, the desktop's `loose.last`.
    loose_last: Option<usize>,
    next_loose: usize,
    /// The last project was removed: the window shows what to do first, with no tabs.
    welcome: bool,
    /// The command palette and the history sheet, one at a time, and the past sessions both search.
    palette: Option<palette::Palette>,
    /// The menu of the project's tabs the Chat view's head opens, and where its pill is.
    tabs_menu: Option<tab_head::TabsMenu>,
    tabs_pill: tab_head::PillBounds,
    sheet: Option<history::Sheet>,
    sessions: history::Sessions,
    /// Makes session names and agent summaries, when the app has the desktop's `ai/` folder.
    ai: Option<Arc<wings_agents::ai::Ai>>,
    ai_view: summaries::View,
    /// Semantic search of the past sessions: its indexer, and its progress the sidebar shows.
    search: semantic::Search,
    /// What agents and plugins said, for the sidebar's Inbox.
    inbox: inbox::Inbox,
    /// Claude Code's connection, as Settings, Agents shows it.
    claude: claude::Connection,
    hotkey: global_hotkey::HotkeyState,
    opencode: opencode::Link,
    /// The agent CLIs Settings, Agents lists.
    harnesses: harnesses::Checks,
    /// The command-line tools Settings, Tools lists.
    tools: tools::Tools,
    /// The right-click menu that is open.
    menu: Option<context_menu::Menu>,
    /// What the Plugins section is doing: installs, reviews waiting, updates found.
    manage: plugin_manage::Manage,
    /// The plugin review and the setup approval, which show one at a time over everything.
    review_focus: FocusHandle,
    /// What had the keyboard before the review or the approval took it.
    review_recovery: crate::ui::behaviors::FocusRecovery,
    /// Setup commands agents asked to set, waiting for you.
    setup_asks: setup_approval::SetupAsks,
    worktree_setup: Option<worktree_setup::WorktreeSetupDialog>,
    tools_at_start: Option<tools_at_start::ToolsAtStartDialog>,
    /// A check for drives mounting runs while a pane waits for one.
    watching_mounts: bool,
    /// Whether the terminals can read other apps' data, and the dialog that asks for it.
    disk_access: disk_access::DiskAccess,
    /// Your other computers, and the question when one asks to use this one.
    computers: computers::Computers,
    first_launch: first_launch_plugins::FirstLaunch,
    /// Settings' list of terminal servers, its Stop dialog, and the panes moving off an older server.
    #[cfg(unix)]
    older: older_servers::OlderServers,
    _detection: Option<Task<()>>,
    /// Keeps the `settings.json` of the default Claude account and of the accounts that share its setup the same as they
    /// change (`claude_accounts::SettingsWatcher`), on a thread of its own.
    _settings_sync: Option<wings_spaces::claude_accounts::SettingsWatcher>,
    /// How long each idle agent out of sight has been so, and the timer for the next one due (`sleep.rs`).
    sleep: sleep::Sleep,
    _plugin_events: Task<()>,
    _activation: Subscription,
    _visibility: Subscription,
    _focus_lost: Subscription,
    _quit: Subscription,
    /// Hands the keys a plugin page takes for itself to it before Wings' own actions (`page_claims`).
    _page_claims: Subscription,
}

fn shortcut_label(key: &str, extra: bool) -> String {
    shortcut_label_on(key, extra, cfg!(target_os = "macos"))
}

fn shortcut_label_on(key: &str, extra: bool, mac: bool) -> String {
    if mac {
        format!("{}⌘{key}", if extra { "⇧" } else { "" })
    } else if key == "," {
        // Settings is plain Ctrl (`actions.rs`).
        "Ctrl+,".into()
    } else {
        format!("Ctrl+Shift{}+{key}", if extra { "+Alt" } else { "" })
    }
}

#[cfg(test)]
mod label_tests {
    #[test]
    fn a_label_names_the_platforms_keys() {
        let label = super::shortcut_label_on;
        assert_eq!(label("B", true, true), "⇧⌘B");
        assert_eq!(label("B", true, false), "Ctrl+Shift+Alt+B");
        assert_eq!(label(",", false, false), "Ctrl+,");
        assert_eq!(label(",", false, true), "⌘,");
    }
}

impl Workspace {
    pub fn new(config: Config, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let window_handle = window.window_handle();
        // Registered before any terminal's, so it runs first and reads each shell's folder while it's alive.
        let quit = cx.on_app_quit(move |this, cx| {
            // A chat's Claude Code in the terminal server runs on for the next app, as the server's panes do.
            for installed in &this.plugins {
                installed.host.app_quits();
            }
            if let Ok(saved) = window_handle.update(cx, |_, window, app| {
                crate::window_state::save(window.window_bounds(), window.display(app).as_deref())
            }) {
                this.window_bounds = Some(saved);
            }
            this.save(cx);
            this.save_histories(cx);
            // Nothing saves the sidebar's terminals, so their shells end rather than run on in the terminal server.
            for quick in &this.loose {
                quick.view().read(cx).end();
            }
            async {}
        });
        let this = cx.weak_entity();
        let page_claims = cx.intercept_keystrokes(move |event, window, cx| {
            let keystroke = event.keystroke.clone();
            if this.update(cx, |this, cx| this.page_claims(&keystroke, window, cx)).unwrap_or(false) {
                cx.stop_propagation();
            }
        });
        // Closing the window quits, as Cmd+Q does, with the window still open: closed first, it would drop its
        // terminals, which ends their programs, before the quit that leaves the terminal server's panes running.
        window.on_window_should_close(cx, |_, cx| {
            cx.quit();
            false
        });
        let issues = cx.new(IssuesView::new);
        cx.subscribe_in(&issues, window, |this, _, event: &IssuesEvent, window, cx| match event {
            IssuesEvent::OpenPlugins => {
                this.open_settings(window, cx);
                if let Some(dialog) = &mut this.settings {
                    dialog.section = settings::Section::Plugins;
                }
                cx.notify_workspace();
            }
        })
        .detach();
        let (plugin_events, requested) = async_channel::unbounded();
        let spaces = Arc::new(
            Projects::open(config.projects.clone(), config.project.clone()).with_home_root(config.home_root.clone()),
        );
        let ai = config
            .ai
            .clone()
            .map(|dir| Arc::new(wings_agents::ai::Ai::new(dir)));
        let sessions = history::Sessions::new(config.sessions.clone(), ai.clone());
        let plugin_env = Arc::new(plugin_env::AppEnv::new(
            plugin_events,
            config.agents.clone().unwrap_or_default(),
            spaces.clone(),
            config.plugins.as_ref().map(installed::load_store),
            config.socket.clone(),
            config.state.clone(),
            sessions.clone(),
        ));
        #[cfg(unix)]
        plugin_env.use_servers(config.terminal_server.clone());
        if let Some(ai) = &ai {
            summaries::start(ai.clone(), sessions.clone());
        }
        let mut this = Self {
            shown: project_tabs::ProjectTabs {
                terminals: Vec::new(),
                plugin_tabs: Vec::new(),
                project_page: None,
                issues_open: true,
                active: Active::Issues,
                chat_tab: None,
                terminals_tab: None,
                lent: Default::default(),
            },
            plugins: Vec::new(),
            plugin_env,
            plugin_ui: Default::default(),
            sections: Default::default(),
            project_info: config
                .project_info
                .as_deref()
                .map(project_page::InfoStore::open),
            project_page_focus: cx.focus_handle().tab_stop(true),
            close_chat: Default::default(),
            badge_card: None,
            transcript_plugins: Vec::new(),
            chat: Default::default(),
            right: right_stack::Stack::default(),
            sidebar_pages: HashMap::new(),
            panes: HashMap::new(),
            next_tab: 0,
            next_pane: 0,
            issues,
            parts: None,
            launch: cx.new(ui::launch::Launch::new),
            issues_focus: cx.focus_handle().tab_stop(true),
            new_focus: cx.focus_handle().tab_stop(true),
            tab_scroll: ScrollHandle::new(),
            tab_motion: Default::default(),
            pane_motion: Default::default(),
            tab_drags: Default::default(),
            tab_layout: None,
            aside: false,
            view: Default::default(),
            repo_view: Default::default(),
            last_home: None,
            last_repo: None,
            first_goal: None,
            new_project: None,
            config,
            window_bounds: None,
            area: None,
            drag: None,
            projects: spaces.entries(),
            homes: spaces.homes(),
            spaces,
            parked: HashMap::new(),
            sidebar: true,
            side: Default::default(),
            exits: Default::default(),
            agents: HashMap::new(),
            loose_agents: HashMap::new(),
            agent_accounts: HashMap::new(),
            pane_info: HashMap::new(),
            agent_terminals: Default::default(),
            window_active: window.is_window_active(),
            settings: None,
            updates: updater::Updates::new(cx),
            prefs: settings::Prefs::default(),
            editors: Vec::new(),
            new_tab_menu: false,
            nav: Default::default(),
            loose: Vec::new(),
            loose_last: None,
            next_loose: 0,
            welcome: false,
            palette: None,
            tabs_menu: None,
            tabs_pill: Default::default(),
            sheet: None,
            sessions,
            ai,
            ai_view: Default::default(),
            search: Default::default(),
            inbox: Default::default(),
            menu: None,
            claude: Default::default(),
            hotkey: Default::default(),
            opencode: Default::default(),
            harnesses: Default::default(),
            tools: Default::default(),
            manage: Default::default(),
            review_focus: cx.focus_handle(),
            review_recovery: Default::default(),
            setup_asks: Default::default(),
            worktree_setup: None,
            tools_at_start: None,
            watching_mounts: false,
            disk_access: Default::default(),
            computers: Default::default(),
            first_launch: Default::default(),
            #[cfg(unix)]
            older: Default::default(),
            _detection: None,
            _settings_sync: None,
            sleep: Default::default(),
            _plugin_events: cx.spawn_in(window, async move |this, cx| {
                while let Ok(event) = requested.recv().await {
                    if this
                        .update_in(cx, |this, window, cx| {
                            this.apply_plugin_event(event, window, cx)
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }),
            _visibility: cx.observe_window_visibility(window, |this, visibility, _, cx| {
                let terminals = this
                    .panes
                    .values()
                    .filter_map(|pane| pane.view.as_ref().ok().cloned())
                    .chain(this.loose.iter().map(|quick| quick.view().clone()))
                    .collect::<Vec<_>>();
                for terminal in terminals {
                    terminal.update(cx, |view, cx| {
                        view.set_window_visible(visibility.is_visible(), cx)
                    });
                }
            }),
            // With nothing focused, a key reaches none of the window's shortcuts: focus left on what is no longer drawn,
            // like a terminal in the Chat view, or cleared by a click, goes back to what is on screen.
            _focus_lost: cx.on_focus_lost(window, |this, window, cx| this.focus_shown(window, cx)),
            _activation: cx.observe_window_activation(window, |this, window, cx| {
                this.window_active = window.is_window_active();
                // Reduce motion turned on or off in System Settings takes effect when you come back.
                crate::ui::motion::follow_reduce_motion(cx);
                for installed in &this.plugins {
                    installed.host.publish_focus(this.window_active);
                }
                // Back from System Settings, where you may have just given the terminals Full Disk Access.
                if this.window_active && this.disk_access.granting {
                    this.check_disk_access(cx);
                }
                if this.window_active && this.manage.check_due {
                    this.manage.check_due = false;
                    this.check_plugin_updates(false, cx);
                }
            }),
            _quit: quit,
            _page_claims: page_claims,
        };
        let env: Arc<dyn Env> = this.plugin_env.clone();
        this.plugins = match (&this.config.plugins, &this.plugin_env.store) {
            (Some(paths), Some(store)) => {
                let retired = store.lock().unwrap().remove_retired();
                for result in retired {
                    match result {
                        Ok((id, Some(old))) => this.forget_plugin_data(&id, &old),
                        Ok(_) => {}
                        Err(error) => eprintln!("Couldn't remove a retired plugin: {error}"),
                    }
                }
                if let Err(error) = store.lock().unwrap().adopt_moved_in() {
                    eprintln!("Couldn't point a plugin at its new place in the Wings repo: {error}");
                }
                let renamed = store.lock().unwrap().adopt_renamed();
                this.adopt_renamed_plugins(renamed);
                let found = installed::discover_in(&store.lock().unwrap());
                installed::start(found, paths, &env)
            }
            _ => Vec::new(),
        };
        this.find_chat();
        this.plugin_env.set_plugins(&this.plugins);
        // Nothing has drawn yet, so nothing draws again: a second draw as the window opened took the keyboard from the
        // restored tab's pane to the last pane drawn.
        this.set_page_links(cx);
        // Claude Code reaches this app through the socket, as it reaches the desktop's.
        if let Some(socket) = this.config.socket.clone() {
            let info = this.project_info.as_ref().map(|info| info.store.clone());
            let sessions = this.sessions.clone();
            if let Err(error) = claude::start(&socket, this.plugin_env.clone(), sessions, info) {
                eprintln!("Couldn't listen on {}: {error}", socket.display());
            }
            claude::connect_on_start(
                socket.clone(),
                this.config.state.clone(),
                this.spaces.spaces(),
            );
            opencode::connect_on_start(socket, this.config.state.clone());
            this.start_usage(wings_connect::usage::Usage::claude(), cx);
        }
        this.start_semantic(cx);
        this.transcript_plugins = this
            .plugins
            .iter()
            .filter(|installed| !installed.plugin.manifest.permissions.transcript.is_empty())
            .map(|installed| installed.plugin.clone())
            .collect();
        this._detection = this
            .config
            .agents
            .clone()
            .map(|dir| Self::detect(dir, !this.transcript_plugins.is_empty(), cx));
        this._settings_sync = this.config.agents.clone().map(|dir| {
            wings_spaces::claude_accounts::SettingsWatcher::start(dir, |error| {
                eprintln!("[claude] {error}")
            })
        });
        let settings = this
            .config
            .state
            .as_deref()
            .map(saved::load_settings)
            .unwrap_or_default();
        this.window_bounds = settings.window_bounds.clone();
        if let Some(size) = settings.font_size {
            cx.set_global(TerminalFont(size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)));
        }
        if let Some(zoom) = settings.zoom {
            ui::zoom::set(zoom, cx);
        }
        // A step of the window's zoom, from any window, is saved and said for a moment.
        cx.observe_global::<ui::zoom::Zoom>(|this, cx| {
            this.save(cx);
            this.show_zoom(cx);
        })
        .detach();
        this.sidebar = settings.sidebar_open.unwrap_or(true);
        this.start_sidebar(&settings, window, cx);
        this.plugin_ui.right_size = right_edge::Size::load(&settings);
        this.plugin_ui.diff_dock = diff::Dock::load(&settings);
        // The desktop showed the projects in its own saved order, not the list's. Once, the list takes that order.
        if settings.desktop_order.is_none()
            && let Some(state) = this.config.state.as_deref()
            && let Some(desktop) =
                crate::data_dir::desktop::read(&state.with_file_name("workspace.json"))
            && !desktop.space_order.is_empty()
        {
            this.spaces.sort_by_order(&desktop.space_order);
            this.projects_changed(cx);
        }
        // A replacement that moved in before pins were read takes them from the desktop's file beside its own.
        this.plugin_ui.pinned = settings
            .pinned_buttons
            .clone()
            .or_else(|| {
                let state = this.config.state.as_deref()?;
                crate::data_dir::desktop::read(&state.with_file_name("workspace.json"))?
                    .pinned_buttons
            })
            .unwrap_or_default();
        cx.set_global(settings::load_look(&settings, |family| {
            cx.text_system().all_font_names().iter().any(|name| name == family)
        }));
        this.tools.read = settings.tools_read.clone();
        this.prefs = settings::Prefs::load(&settings);
        this.view = views::View::from_key(settings.view.as_deref());
        this.repo_view = if this.view == views::View::Projects { views::View::Chat } else { this.view };
        this.last_home = settings.last_home.clone().map(PathBuf::from);
        this.last_repo = settings.last_repo.clone().map(PathBuf::from);
        // The view that goes with the project it opens on. With no home, Projects stays, showing its blank state.
        if this.homes.iter().any(|home| home.path == this.config.project) {
            this.follow_kind();
        } else if this.view == views::View::Projects && !this.homes.is_empty() {
            this.view = this.repo_view;
        }
        this.paint_theme(true, cx);
        // macOS changing between light and dark, with "Follow the system" on.
        cx.observe_window_appearance(window, |this, _, cx| {
            if this.prefs.follow_system && this.paint_theme(false, cx) {
                this.theme_changed(cx);
            }
        })
        .detach();
        this.find_editors(cx);
        this.start_global_hotkey(window, cx);
        this.listen_for_notification_clicks(window, cx);
        this.enter_project(window, cx);
        #[cfg(unix)]
        this.restore_hidden(cx);
        this.check_disk_access(cx);
        this.start_update_checks(window, cx);
        this.start_plugin_update_checks(window, cx);
        this.start_tool_checks(window, cx);
        this.offer_official_plugins(cx);
        // The cached pieces need the workspace's entity, which exists once this returns (see `parts`).
        let workspace = cx.weak_entity();
        cx.defer(move |cx| {
            if let Some(workspace) = workspace.upgrade() {
                let parts = parts::Parts::new(&workspace, cx);
                workspace.update(cx, |this, _| this.parts = Some(parts));
            }
        });
        this
    }

    /// Every terminal picks the new size up on its next frame and refits its shell.
    fn set_font_size(&mut self, size: f32, cx: &mut Context<Self>) {
        cx.set_global(TerminalFont(size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)));
        self.save(cx);
        cx.refresh_windows();
    }
}

/// The layer of the window that draws the terminals floating over the tab, and its one slot.
const QUICK: &str = "quick";

impl Workspace {
    /// Turns the performance readout (`ui::readout`) on or off. The workspace draws again only for this, to put the card
    /// in the window or take it out; its once-a-second update draws the card alone.
    pub(super) fn toggle_readout(&mut self, cx: &mut Context<Self>) {
        if let Some(parts) = &self.parts {
            parts.readout.update(cx, |readout, cx| readout.set_on(!readout.is_on(), cx));
            cx.notify_workspace();
        }
    }

    /// What counts the window's draws while the readout is on or a measurement runs, and the readout's card, kept as last
    /// drawn, while it is on; nothing otherwise.
    fn readout_layer(&self, cx: &gpui::App) -> Vec<gpui::AnyElement> {
        let Some(parts) = self.parts.as_ref().filter(|parts| parts.readout.read(cx).counting()) else {
            return Vec::new();
        };
        let mut layer = vec![ui::readout::frame_counter().into_any_element()];
        if parts.readout.read(cx).is_on() {
            layer.push(parts.readout.clone().cached(ui::readout::placement()).into_any_element());
        }
        layer
    }

    /// The `performance` tool's three steps on the window's thread (`claude::measure_performance`): count, start the
    /// window once the counter is in, and read the counts and put the readout as it was. Each draws the workspace once, to
    /// put the frame counter in or take it out, outside the measured window.
    pub(super) fn measure_begin(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let parts = self.parts.as_ref().ok_or("The window isn't ready yet")?;
        parts.readout.update(cx, |readout, _| readout.begin_measure())?;
        cx.notify_workspace();
        Ok(())
    }

    pub(super) fn measure_restart(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let parts = self.parts.as_ref().ok_or("The window isn't ready yet")?;
        parts.readout.update(cx, |readout, _| readout.restart_measure())
    }

    pub(super) fn measure_end(&mut self, cx: &mut Context<Self>) -> Result<ui::readout::Measured, String> {
        let parts = self.parts.as_ref().ok_or("The window isn't ready yet")?;
        let measured = parts.readout.update(cx, |readout, _| readout.end_measure());
        cx.notify_workspace();
        measured
    }
}

/// `cx.notify_workspace()` for the workspace, which redraws all its pieces. It tells the performance measurement where it was
/// called from (`causes` of `wings performance`), and `src/workspace` is checked for a plain `cx.notify_workspace()` on the
/// workspace (`ui/live/tests.rs`).
pub(crate) trait NotifyWorkspace {
    fn notify_workspace(&mut self);
}

impl NotifyWorkspace for Context<'_, Workspace> {
    #[track_caller]
    fn notify_workspace(&mut self) {
        ui::readout::notified(std::panic::Location::caller());
        self.notify();
    }
}

impl Workspace {
    /// The state the draw reads, brought up to date before anything is drawn.
    fn sync_before_draw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_plugins(cx);
        self.sync_chat_head(window, cx);
        self.exits.popovers.render();
        // Whatever showed another project or tab, it arrives here as the place on screen, as the desktop's history.
        let place = self.place();
        self.nav.visit(place);
        self.close_diff_without_tab();
        self.sync_aside(window.viewport_size().width);
        self.sync_diff_room(window.viewport_size().width, cx);
        self.sync_diff_width(window.viewport_size().width, cx);
    }

    /// What the tabs learn from the window before the pieces are drawn: which pane has focus, and the strip's room.
    fn sync_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A click in a terminal focuses it directly, so the tab learns which pane has focus here.
        if let Active::Terminal(id) = self.shown.active
            && let Some(index) = self.shown.terminals.iter().position(|tab| tab.id == id)
        {
            let clicked = self.shown.terminals[index]
                .layout
                .panes()
                .into_iter()
                .find(|pane| {
                    self.panes.get(pane).is_some_and(|p| match &p.view {
                        Ok(view) => view.focus_handle(cx).contains_focused(window, cx),
                        Err(_) => p.focus.is_focused(window),
                    })
                });
            if let Some(pane) = clicked {
                self.shown.terminals[index].focused = pane;
            }
        }
        let tab_layout = (
            window.viewport_size().width,
            self.docked(),
            self.docked().then_some(self.side.width),
            !self.right.is_empty(),
            self.plugins
                .iter()
                .map(|plugin| plugin.sidebars.len())
                .sum(),
        );
        if self.tab_layout != Some(tab_layout) {
            if self.view() == views::View::Terminals
                && let Some(index) = self.tabs().iter().position(|tab| *tab == self.shown.active)
            {
                self.tab_scroll.reveal(index, Reveal::Nearest);
            }
            self.tab_layout = Some(tab_layout);
        }
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ui::readout::render("workspace");
        self.sync_before_draw(window, cx);
        if self.diff_shown() == Some(diff::Shown::Full)
            && let Some(viewer) = self.docked_view()
        {
            // No spinner layers in this draw: the spinners turning over the window's drawing go too. A draw of the
            // window still, for the overlays' places (`ui::cover`).
            ui::start_draw(window.window_handle().window_id());
            return div()
                .size_full()
                .child(viewer.clone())
                .children(ui::caption::buttons(window))
                .child(ui::spinner_sync(window))
                .child(crate::web::sync(window))
                .into_any_element();
        }
        // Before anything in this draw puts a page on screen (`ui::place_view`): the main column's tab page and the right
        // panel's pages turn their spinners in the window's layer for them only when placed in this draw.
        ui::start_draw(window.window_handle().window_id());
        self.sync_tabs(window, cx);
        // Each kept as last drawn until it, or the workspace, changes: a terminal's output redraws the main column, and a
        // spinner step only the layer that turns the spinners, not the whole window. Drawn in place until the pieces
        // exist, right after the first draw.
        // A Chat page with a head has the window's top row: the main column runs up under the title row and the title bar
        // is only the nav cluster, over it (`chat_head`).
        let headed = self.chat_head(cx);
        let (title_bar, main) = match &self.parts {
            Some(parts) => (
                parts
                    .title_bar
                    .clone()
                    .cached(if headed {
                        StyleRefinement::default().absolute().top_0().left_0().h(px(title_bar::TITLE_BAR_HEIGHT))
                    } else {
                        StyleRefinement::default().w_full().h(px(title_bar::TITLE_BAR_HEIGHT)).flex_none()
                    })
                    .into_any_element(),
                parts
                    .main
                    .clone()
                    .cached(if headed {
                        StyleRefinement::default().flex_1().min_w_0().mt(px(-title_bar::TITLE_BAR_HEIGHT))
                    } else {
                        StyleRefinement::default().flex_1().min_w_0().h_full()
                    })
                    .into_any_element(),
            ),
            None => (
                self.title_bar_part(window, cx),
                div()
                    .flex_1()
                    .min_w_0()
                    .when(headed, |main| main.mt(px(-title_bar::TITLE_BAR_HEIGHT)))
                    .when(!headed, |main| main.h_full())
                    .child(self.main_part(window, cx))
                    .into_any_element(),
            ),
        };
        // The title bar leaves its place in the column to a spacer, and is drawn over the main column after it.
        let (title_bar, floating_title) = if headed {
            let spacer = div().w_full().h(px(title_bar::TITLE_BAR_HEIGHT)).flex_none();
            // Above the right panel, which on Windows stays under the title row, the row still moves the window.
            let spacer = spacer.when(ui::caption::shown(), |row| row.window_control_area(gpui::WindowControlArea::Drag));
            (spacer.into_any_element(), Some(title_bar))
        } else {
            (title_bar, None)
        };
        let sidebar = self.sidebar_panel(cx);
        if sidebar.is_none() {
            ui::forget_piece(window.window_handle().window_id(), "sidebar");
        }
        let right = self.right_panel(window.viewport_size().width, window.window_handle().window_id(), cx);
        // Up beside the head too, its first header level with it, as it is with the project bar in Terminals.
        let right = right.map(|panel| {
            // Not on Windows, whose caption buttons would lie over its header.
            if headed && !ui::caption::shown() {
                div().flex_none().flex().mt(px(-title_bar::TITLE_BAR_HEIGHT)).child(panel).into_any_element()
            } else {
                panel
            }
        });
        let notices = self.notices_layer(window, cx);
        let (under, over) = self.layers(window, cx);
        // The dialog or sheet of a page with terminals draws after their layer (`PageView::over_terminals`): what the window
        // draws over the page then draws after that, in the same order.
        let lifts = match self.shown.active {
            Active::Plugin(id) => self.shown.plugin_tabs.iter().any(|tab| tab.id == id && tab.page.read(cx).covers_terminals()),
            _ => false,
        };
        let lift = move |element: AnyElement| if lifts { deferred(element).into_any_element() } else { element };
        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .relative()
            .text_color(rgb(theme::foreground()))
            .font_family(crate::fonts::SANS)
            .text_size(px(13.0));
        self.bind_actions(root, cx)
            // The glass everything lies on, with a hole where a tab's backdrop shows in the layer under the window.
            .child(ui::window_glass(rgba(theme::glass())))
            .child(title_bar)
            // The sidebar's edge, a hairline the window's height; it moves with the edge while the sidebar slides.
            .children(self.sidebar_edge_line())
            // The current project's card while it slides, under the sidebar, which leaves the raised look to it.
            .children(self.parts.as_ref().map(|parts| parts.card.clone()))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .relative()
                    .children(sidebar)
                    // Under the main column: the backdrop a tab's page asks for, in the place its card leaves for it.
                    .children(self.parts.as_ref().map(|parts| parts.backdrop.clone()))
                    .child(main)
                    // Beside the main column; what follows is laid over the main column alone, so draws over neither.
                    .children(right)
                    // What moves in the pages of the tab and the right panel (spinners, working dots, pulsing and
                    // counting lines), as if in them: over both, under what the window draws over the main column.
                    .children(self.parts.iter().flat_map(|parts| parts.view_layers.clone()))
                    // A dialog a page with terminals draws after their layer is over the zoomed picture in it too, so that
                    // draws after it. Only that: the others hold the times in the sidebar, which drew over its popups.
                    .children(self.parts.as_ref().map(|parts| lift(parts.hovers.clone().into_any_element())))
                    // The text of the field being typed in, in the main column or the right panel, as if in its place.
                    .children(self.parts.as_ref().map(|parts| parts.fields.clone()))
                    // Over the main column, as if in it: what draws over the terminals in it follows.
                    .child(ui::slot_layer(pane_card::TERMINALS, self.tab_terminals(cx)))
                    // The terminals an agent opened floating over its pane, over its terminal.
                    // Each of these over the window's spinners, where those turning over its drawing give way
                    // (`ui::cover`), as do the layers over the window below.
                    .child(ui::slot_layer(
                        agent_terminals::FLOATS,
                        self.float_layer(cx)
                            .into_iter()
                            .map(|(name, float)| (name, ui::cover(float).into_any_element()))
                            .collect(),
                    ))
                    .child(lift(ui::slot_layer(
                        QUICK,
                        self.quick_layer(cx)
                            .map(|quick| {
                                let area = div().relative().size_full().child(ui::cover(quick));
                                (QUICK.into(), area.into_any_element())
                            })
                            .into_iter()
                            .collect(),
                    ).into_any_element()))
                    // The tabs a chat opened for its agent, where its page draws them: before its terminals, which may lie over them.
                    .child(ui::slot_layer(crate::page::TABS, self.opened_tabs_layer(window, cx)))
                    // The terminals a chat's agent opened, where its session sidebar shows them: after the sidebar, so
                    // they draw over its card and find the places it left in this draw.
                    .child(ui::slot_layer(
                        crate::page::TERMINALS,
                        self.page_terminals_layer(cx),
                    ))
                    .children(self.sidebar_diff(window.viewport_size().width, cx).map(|diff| lift(ui::cover(diff).into_any_element())))
                    .children(self.sidebar_peek(cx).into_iter().map(|peek| lift(ui::cover(peek).into_any_element()))),
            )
            .children(floating_title)
            // The sidebar's spinners, which turn here so the sidebar keeps its last drawing (see `parts`).
            .children(self.parts.as_ref().map(|parts| parts.spinners.clone()))
            .children(self.readout_layer(cx).into_iter().map(lift))
            .children(under.into_iter().map(|layer| lift(ui::cover(layer).into_any_element())))
            .children(notices.map(lift))
            .children(over.into_iter().map(|layer| lift(ui::cover(layer).into_any_element())))
            .child(lift(self.plugin_drop_layer(cx)))
            // What moves in the sidebar's popups, over them: every other layer is drawn before a popup.
            .children(self.parts.as_ref().map(|parts| deferred(parts.popups.clone()).with_priority(2)))
            .child(deferred(crate::ui::tooltip_exit()).with_priority(10))
            .child(deferred(self.launch.clone()).with_priority(20))
            .children(ui::caption::buttons(window))
            // Last: hands the spinners this draw shows to what turns them over the window's drawing, once every
            // overlay above has its place.
            .child(ui::spinner_sync(window))
            // The web pages the pages show, over the window's drawing where their places are and nothing covers them.
            .child(crate::web::sync(window))
            .into_any_element()
    }
}
