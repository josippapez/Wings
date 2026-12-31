//! The Settings dialog, laid out like the desktop's: sections on the left, and each setting a row
//! with what it does and its control. It lists only the settings the native app honours.
//!
//! This file holds what Settings keeps (`Prefs`, loaded and saved here) and opening, closing and changing it. The dialog's
//! frame is `dialog`, the rows a section is made of `rows`, and each section's cards its own file.

mod agents;
mod appearance;
mod dialog;
mod environments;
mod experimental;
mod general;
mod notifications;
mod rows;
mod terminal;
mod terminal_look;
#[cfg(all(test, feature = "test-support"))]
mod tests;

pub(super) use terminal_look::{load_look, write_look};

use crate::workspace::NotifyWorkspace;
use std::{cell::{Cell, RefCell}, rc::Rc, time::Duration};

use gpui::{
    App, Context, Entity, FocusHandle, Role, SharedString, Subscription, Window, WindowAppearance, prelude::*, px,
};

use crate::{
    icons::Icon,
    page::PageView,
    saved,
    terminal_view::{DEFAULT_FONT_FAMILY, TerminalLook, look},
    text_field::{FieldEvent, TextField},
    theme,
    ui::{self, behaviors::FocusRecovery, motion},
};

use super::{
    Workspace,
    agent_terminals::Opens,
    sleep::SleepSettings,
    sound::SoundSettings,
};

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Section {
    General,
    Appearance,
    Text,
    Cursor,
    History,
    Keyboard,
    Editor,
    Agents,
    /// Your other computers, which Claude can run commands on.
    Environments,
    Tools,
    Notifications,
    /// Feature previews, each off until turned on.
    Experimental,
    Plugins,
    /// A plugin's own settings page, the desktop's `plugin:<id>` section.
    Plugin(PluginSettings),
}

/// A plugin's settings page shown in Settings. Its frame runs while the section shows: choosing another section or
/// closing Settings drops it, which stops the frame, as closing a plugin's tab does.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PluginSettings {
    pub(super) plugin: String,
    /// The id of the plugin's settings page shown, when the plugin splits its settings in pages.
    pub(super) sub: Option<String>,
    /// The name Settings heads the page with: the plugin's, then the page's after a slash.
    heading: SharedString,
    /// "<name> settings", the page's name for assistive tech, as the desktop's frame has it for its `title`.
    title: SharedString,
    pub(super) page: Entity<PageView>,
}


/// The desktop's `transition-[width,height] duration-200 ease-out` between the dialog's two sizes.
pub(super) const RESIZE: Duration = Duration::from_millis(200);

impl Section {
    const ALL: [Section; 13] = [
        Section::General,
        Section::Appearance,
        Section::Text,
        Section::Cursor,
        Section::History,
        Section::Keyboard,
        Section::Editor,
        Section::Agents,
        Section::Environments,
        Section::Tools,
        Section::Notifications,
        Section::Experimental,
        Section::Plugins,
    ];

    fn label(&self) -> &'static str {
        match self {
            Section::General => "General",
            Section::Appearance => "Appearance",
            Section::Text => "Text",
            Section::Cursor => "Cursor",
            Section::History => "History and selection",
            Section::Keyboard => "Keyboard",
            Section::Editor => "Editor",
            Section::Agents => "Agents",
            Section::Environments => "Environments",
            Section::Tools => "Tools",
            Section::Notifications => "Notifications",
            Section::Experimental => "Experimental",
            Section::Plugins => "Plugins",
            Section::Plugin(_) => "Plugin settings",
        }
    }

    fn icon(&self) -> Icon {
        match self {
            Section::General => Icon::SlidersHorizontal,
            Section::Appearance => Icon::Palette,
            Section::Text => Icon::Type,
            Section::Cursor => Icon::TextCursor,
            Section::History => Icon::ScrollText,
            Section::Keyboard => Icon::Keyboard,
            Section::Editor => Icon::Code,
            Section::Agents => Icon::Bot,
            Section::Environments => Icon::Monitor,
            Section::Tools => Icon::Wrench,
            Section::Notifications => Icon::Bell,
            Section::Experimental => Icon::FlaskConical,
            Section::Plugins | Section::Plugin(_) => Icon::Puzzle,
        }
    }

    /// The plugin whose settings page this is.
    /// Whether the dialog takes its large size here: the plugin manager and a plugin's own settings page, which has room for
    /// a preview beside its choices or cards side by side.
    pub(super) fn is_large(&self) -> bool {
        matches!(self, Section::Plugins | Section::Plugin(_))
    }

    pub(super) fn plugin(&self) -> Option<&str> {
        match self {
            Section::Plugin(settings) => Some(&settings.plugin),
            _ => None,
        }
    }
}

/// What the app keeps besides how terminals look, read at launch and saved with the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Prefs {
    /// Ctrl-` shows and hides the quick terminal.
    pub(super) quick_terminal: bool,
    /// The editor chosen in Settings, else the first one found.
    pub(super) editor: Option<String>,
    /// What the + button opens: `terminal`, `project` or a plugin page as `plugin:view`.
    pub(super) new_tab: String,
    /// What a project that opens with no tabs shows first: `terminal`, `project` or a plugin page as `plugin:view`.
    pub(super) project_opens: String,
    /// "Let Claude run commands in new tabs": `open_pane` presses Enter after the command it types.
    pub(super) agents_run_commands: bool,
    /// "Let agents message each other": a message for an agent is submitted with Enter.
    pub(super) agents_message: bool,
    /// "Agent terminals open": where the first terminal an agent opens goes.
    pub(super) agent_terminals_open: Opens,
    /// The sound for new notifications.
    pub(super) notify_sound: SoundSettings,
    /// "Put idle agents to sleep" and "Sleep after".
    pub(super) sleep: SleepSettings,
    /// Official plugins already announced as new.
    pub(super) seen_plugins: Vec<String>,
    /// The diff viewer wraps long lines.
    pub(super) diff_wrap: bool,
    /// The diff viewer lists files as a folder tree.
    pub(super) diff_tree: bool,
    /// The stacked diff sets the old lines and the new ones side by side.
    pub(super) diff_split: bool,
    /// The docked diff shows its file list.
    pub(super) diff_dock_files: bool,
    /// The shortcut that brings Wings forward from any app.
    pub(super) global_hotkey: crate::saved::GlobalHotkey,
    /// "Keep terminals running when Wings quits", as saved: `None` until changed, which is on. What this app does now
    /// is `Servers::is_on`.
    pub(super) terminal_server: Option<bool>,
    /// Wings asked once to turn on other apps' data for its terminals (`disk_access`).
    pub(super) app_data_asked: bool,
    /// Wings asked once whether to install the official plugins (`first_launch_plugins`).
    pub(super) official_plugins_asked: bool,
    /// Settings, Appearance: the colour theme, and whether the sidebar and title bar are on the window's glass.
    pub(super) theme: theme::Theme,
    pub(super) transparent: bool,
    /// "Follow the system": macOS in light mode shows Light, in dark mode `theme`.
    pub(super) follow_system: bool,
    /// The dark theme last chosen, which the quick theme switcher's Dark returns to after Light.
    pub(super) last_dark: theme::Theme,
    /// "Updates": the releases a check offers.
    pub(super) update_channel: crate::updater::Channel,
    /// The Chat view's rail of the project's tabs at its left edge (`tabs_rail`).
    pub(super) chat_tabs_rail: bool,
    /// The plugins pinned in the sidebar's plugin line, in order; `None` until one is pinned or unpinned.
    pub(super) dock_pins: Option<Vec<String>>,
}

/// What the sidebar's theme button and the palette choose between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    Dark,
    System,
}

impl ThemeMode {
    pub const ALL: [ThemeMode; 3] = [ThemeMode::Light, ThemeMode::Dark, ThemeMode::System];

    pub fn label(self) -> &'static str {
        match self {
            ThemeMode::Light => "Light",
            ThemeMode::Dark => "Dark",
            ThemeMode::System => "Follow the system",
        }
    }
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            quick_terminal: true,
            editor: None,
            new_tab: "terminal".into(),
            project_opens: "terminal".into(),
            agents_run_commands: false,
            agents_message: false,
            agent_terminals_open: Default::default(),
            notify_sound: SoundSettings::default(),
            sleep: Default::default(),
            seen_plugins: Vec::new(),
            diff_wrap: false,
            diff_tree: false,
            diff_split: false,
            diff_dock_files: true,
            global_hotkey: Default::default(),
            terminal_server: None,
            app_data_asked: false,
            official_plugins_asked: false,
            theme: theme::Theme::Wings,
            transparent: false,
            follow_system: false,
            last_dark: theme::Theme::Wings,
            update_channel: Default::default(),
            chat_tabs_rail: false,
            dock_pins: None,
        }
    }
}

impl Prefs {
    /// What was saved, with the defaults for what wasn't.
    pub(super) fn load(settings: &saved::Settings) -> Prefs {
        let prefs = Prefs::default();
        Prefs {
            quick_terminal: settings.quick_terminal.unwrap_or(prefs.quick_terminal),
            editor: settings.editor.clone(),
            new_tab: settings.new_tab.clone().unwrap_or(prefs.new_tab),
            project_opens: settings.new_project_opens.clone().unwrap_or(prefs.project_opens),
            // Off unless turned on, as the desktop's `saved.agentsRunCommands === true`.
            agents_run_commands: settings.agents_run_commands == Some(true),
            agents_message: settings.agents_message == Some(true),
            agent_terminals_open: Opens::parse(settings.agent_terminals_open.as_deref()),
            notify_sound: SoundSettings::from_saved(settings.notify_sound.as_ref()),
            sleep: SleepSettings::from_saved(settings.sleep.as_ref()),
            seen_plugins: settings.seen_plugins.clone(),
            diff_wrap: settings.diff_wrap == Some(true),
            diff_tree: settings.diff_tree == Some(true),
            diff_split: settings.diff_split == Some(true),
            diff_dock_files: settings.diff_dock_files != Some(false),
            global_hotkey: settings.global_hotkey.clone().unwrap_or_default(),
            terminal_server: settings.terminal_server,
            app_data_asked: settings.app_data_asked == Some(true),
            official_plugins_asked: settings.official_plugins_asked == Some(true),
            theme: theme::Theme::from_key(settings.theme.as_deref()),
            transparent: settings.transparent == Some(true),
            follow_system: settings.follow_system == Some(true),
            last_dark: {
                let chosen = theme::Theme::from_key(settings.theme.as_deref());
                let last = theme::Theme::from_key(settings.last_dark_theme.as_deref());
                match (settings.last_dark_theme.is_some(), chosen.is_light()) {
                    (true, _) => last,
                    (false, false) => chosen,
                    (false, true) => theme::Theme::Wings,
                }
            },
            chat_tabs_rail: settings.chat_tabs_rail == Some(true),
            dock_pins: settings.dock_pins.clone(),
            update_channel: if settings.update_channel.as_deref() == Some("preview") {
                crate::updater::Channel::Preview
            } else {
                crate::updater::Channel::Stable
            },
        }
    }

    /// Puts these into the file's settings, each as `load` reads it back.
    pub(super) fn write(&self, settings: &mut saved::Settings) {
        settings.chat_tabs_rail = self.chat_tabs_rail.then_some(true);
        settings.dock_pins = self.dock_pins.clone();
        settings.quick_terminal = Some(self.quick_terminal);
        settings.editor = self.editor.clone();
        settings.new_tab = Some(self.new_tab.clone());
        settings.new_project_opens = Some(self.project_opens.clone());
        settings.agents_run_commands = Some(self.agents_run_commands);
        settings.agents_message = Some(self.agents_message);
        settings.agent_terminals_open = Some(self.agent_terminals_open.name().into());
        settings.notify_sound = Some(self.notify_sound.to_saved());
        settings.sleep = Some(self.sleep.to_saved());
        settings.seen_plugins = self.seen_plugins.clone();
        settings.diff_wrap = Some(self.diff_wrap);
        settings.diff_tree = Some(self.diff_tree);
        settings.diff_split = Some(self.diff_split);
        settings.diff_dock_files = Some(self.diff_dock_files);
        settings.global_hotkey = Some(self.global_hotkey.clone());
        settings.terminal_server = self.terminal_server;
        settings.app_data_asked = self.app_data_asked.then_some(true);
        settings.official_plugins_asked = self.official_plugins_asked.then_some(true);
        settings.theme = Some(self.theme.key().into());
        settings.transparent = Some(self.transparent);
        settings.follow_system = self.follow_system.then_some(true);
        settings.last_dark_theme = Some(self.last_dark.key().into());
        settings.update_channel =
            (self.update_channel == crate::updater::Channel::Preview).then(|| "preview".into());
    }
}

pub(super) struct SettingsDialog {
    pub(super) section: Section,
    pub(super) focus: FocusHandle,
    recovery: FocusRecovery,
    pub(super) family: Entity<TextField>,
    pub(super) family_error: Option<SharedString>,
    _family_events: Subscription,
    /// The custom terminal background as `#rrggbb`, and why a typed one was refused.
    pub(super) background: Entity<TextField>,
    pub(super) background_error: Option<SharedString>,
    _background_events: Subscription,
    /// The select whose menu is open.
    menu: Option<&'static str>,
    /// The open menu's item the keys are on.
    keys: ui::behaviors::MenuKeys,
    /// The open menu's choices as it last drew them, for the keys: the text and what choosing does.
    open_choices: RefCell<Vec<(String, Rc<Choose>)>>,
    /// The Plugins section's GitHub link field.
    pub(super) link: Entity<TextField>,
    _link_events: Subscription,
    /// The Plugins section's search field.
    pub(super) search: Entity<TextField>,
    _search_events: Subscription,
    /// Takes the next key press as the global shortcut, while its button waits for one.
    pub(super) recording: Option<Subscription>,
    /// How far the dialog is from its size to its larger size, 0 to 1, on its way when the section changed between
    /// them. Unset until it is first drawn, which draws it at its section's size from the start.
    large: Cell<Option<motion::Transition>>,
    /// The section the body last drew, and when it began to come in: a switch to another rises the new one in, and the
    /// first draw shows its section as it is.
    shown: RefCell<Option<String>>,
    arrived: Cell<Option<std::time::Instant>>,
}

/// What choosing a select's item does.
pub(super) type Choose = Box<dyn Fn(&mut Workspace, &mut Context<Workspace>)>;
/// A select's choice: its label, whether it is the current one, and what choosing it does.
pub(super) type Choice = (SharedString, bool, Choose);

impl Workspace {
    pub(super) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dialog) = &self.settings {
            dialog.focus.focus(window, cx);
            return;
        }
        // Its row says whether the terminals can read other apps' data now, which may have changed in System Settings.
        self.check_disk_access(cx);
        // Its rows list the terminal servers running now.
        #[cfg(unix)]
        self.refresh_servers(cx);
        let family = cx.new(|cx| {
            let mut field = TextField::new(
                Role::TextInput,
                "Font family",
                "JetBrains Mono",
                px(176.0),
                cx,
            );
            let current = look(cx).family;
            if current != DEFAULT_FONT_FAMILY {
                field.text = current.to_string();
            }
            field
        });
        let events = cx.subscribe_in(&family, window, |this, _, event, window, cx| match event {
            FieldEvent::Submit { .. } => this.apply_family(cx),
            FieldEvent::Cancel => this.close_settings(window, cx),
            FieldEvent::Changed => {}
        });
        let background = cx.new(|cx| {
            let mut field = TextField::new(Role::TextInput, "Terminal background colour", "#17151b", px(96.0), cx);
            if let Some(color) = look(cx).background {
                field.text = crate::terminal_view::hex(color);
            }
            field
        });
        let background_events =
            cx.subscribe_in(&background, window, |this, _, event, window, cx| match event {
                FieldEvent::Submit { .. } => this.apply_background_text(cx),
                FieldEvent::Cancel => this.close_settings(window, cx),
                FieldEvent::Changed => {}
            });
        let link = cx.new(|cx| {
            let mut field = TextField::new(
                Role::TextInput,
                "GitHub repo link",
                "github.com/owner/plugin",
                px(176.0),
                cx,
            );
            field.fill = true;
            field
        });
        let link_events =
            cx.subscribe_in(&link, window, |this, _, event, window, cx| match event {
                FieldEvent::Submit { .. } => this.install_from_link(window, cx),
                FieldEvent::Cancel => this.close_settings(window, cx),
                FieldEvent::Changed => cx.notify_workspace(),
            });
        let search = cx.new(|cx| {
            let mut field = TextField::new(Role::SearchInput, "Search plugins", "Search plugins", px(176.0), cx);
            field.fill = true;
            field.bare = true;
            field
        });
        let search_events =
            cx.subscribe_in(&search, window, |this, field, event, window, cx| match event {
                FieldEvent::Cancel => {
                    // Escape clears a search first, and closes Settings when there is none.
                    if field.read(cx).text.is_empty() {
                        this.close_settings(window, cx)
                    } else {
                        field.update(cx, |field, _| field.text.clear());
                        cx.notify_workspace();
                    }
                }
                _ => cx.notify_workspace(),
            });
        let focus = cx.focus_handle();
        let mut recovery = FocusRecovery::default();
        recovery.open(&focus, window, cx);
        self.settings = Some(SettingsDialog {
            section: Section::General,
            focus,
            recovery,
            family,
            family_error: None,
            _family_events: events,
            background,
            background_error: None,
            _background_events: background_events,
            menu: None,
            keys: Default::default(),
            open_choices: Default::default(),
            link,
            _link_events: link_events,
            search,
            _search_events: search_events,
            recording: None,
            large: Cell::new(None),
            shown: RefCell::new(None),
            arrived: Cell::new(None),
        });
        cx.notify_workspace();
    }

    /// Shows `section` in Settings, which is open.
    pub(super) fn set_settings_section(&mut self, section: Section, cx: &mut Context<Self>) {
        let agents = section == Section::Agents;
        let environments = section == Section::Environments;
        if !environments {
            self.leave_environments(cx);
        }
        // Nothing has been checked yet when Settings opens before the launch check ran.
        let tools = section == Section::Tools && self.tools.is_unchecked() && self.config.socket.is_some();
        self.manage.menu = None;
        if let Some(dialog) = &mut self.settings {
            dialog.section = section;
            dialog.menu = None;
            dialog.recording = None;
        }
        // Claude Code's state is read each time the section opens, as the desktop's does.
        if agents {
            self.load_claude_status(cx);
            self.load_opencode_status(cx);
            self.load_harnesses(cx);
            self.load_ai_status(cx);
        }
        if environments {
            self.load_computers(cx);
        }
        if tools {
            self.check_tools(cx);
        }
        cx.notify_workspace();
    }

    /// Opens Settings if it isn't, and shows the built-in section called `label`, for screenshots.
    #[cfg(feature = "test-support")]
    pub fn sample_settings_section(&mut self, label: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(window, cx);
        if let Some(section) = Section::ALL.into_iter().find(|section| section.label() == label) {
            self.set_settings_section(section, cx);
        }
    }

    /// The plugin whose settings page Settings shows.
    pub(super) fn settings_plugin(&self) -> Option<&str> {
        self.settings.as_ref()?.section.plugin()
    }

    /// The id of the plugin settings page Settings shows, when the plugin has several.
    pub(super) fn settings_sub(&self) -> Option<&str> {
        match &self.settings.as_ref()?.section {
            Section::Plugin(settings) => settings.sub.as_deref(),
            _ => None,
        }
    }

    /// Opens Settings on the plugin's settings page, as its row under Plugin settings and `wings.openSettings` do on the
    /// desktop. A plugin that doesn't run here or has no native settings page opens Plugins, as the desktop shows Plugins
    /// for a plugin that has none.
    pub(super) fn open_plugin_settings(
        &mut self,
        plugin: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings(window, cx);
        if self.settings_plugin() == Some(plugin) {
            return;
        }
        let section = self
            .plugin_settings_page(plugin, cx)
            .unwrap_or(Section::Plugins);
        self.set_settings_section(section, cx);
    }

    /// Like `open_plugin_settings`, on the plugin's settings page `sub` (`contributes.settings.pages`).
    pub(super) fn open_plugin_settings_page(
        &mut self,
        plugin: &str,
        sub: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings(window, cx);
        if self.settings.as_ref().is_some_and(|dialog| {
            matches!(&dialog.section, Section::Plugin(s) if s.plugin == plugin && s.sub.as_deref() == Some(sub))
        }) {
            return;
        }
        let section = self
            .plugin_settings_page_at(plugin, Some(sub), cx)
            .unwrap_or(Section::Plugins);
        self.set_settings_section(section, cx);
    }

    /// The plugin's settings page as a section, its frame started: its first page when it has several.
    fn plugin_settings_page(
        &self,
        plugin: &str,
        cx: &mut Context<Self>,
    ) -> Option<Section> {
        self.plugin_settings_page_at(plugin, None, cx)
    }

    /// The plugin's settings page `sub` as a section, its frame started with `{ page: sub }`. A `sub` the plugin
    /// doesn't list is its first page, and a plugin with one page has no `sub`.
    pub(super) fn plugin_settings_page_at(
        &self,
        plugin: &str,
        sub: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Option<Section> {
        let installed = self
            .plugins
            .iter()
            .find(|installed| installed.id == plugin)?;
        let settings = installed.settings.as_ref()?;
        let (source, title) = (settings.source.clone(), settings.title.clone());
        let host = installed.host.clone();
        let entry = installed
            .settings_pages
            .iter()
            .find(|entry| Some(entry.id.as_str()) == sub)
            .or_else(|| installed.settings_pages.first());
        let heading: SharedString = match entry {
            Some(entry) => format!("{} / {}", installed.name, entry.title).into(),
            None => installed.name.to_string().into(),
        };
        let sub = entry.map(|entry| entry.id.clone());
        let args = sub.as_ref().map(|id| serde_json::json!({ "page": id }));
        // On the dialog's own ground, as the desktop's frame is transparent there.
        let page = cx.new(|cx| {
            PageView::in_plugin_popover_with_args(&host, &source, args.as_ref(), cx).in_dialog()
        });
        page.read(cx).set_visible(true);
        Some(Section::Plugin(PluginSettings {
            plugin: plugin.to_owned(),
            sub,
            heading,
            title: title.into(),
            page,
        }))
    }

    /// Keeps what was typed in the font field, then gives the keys back to the terminal.
    pub(super) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_family(cx);
        self.leave_environments(cx);
        let mut restored = false;
        if let Some(mut settings) = self.settings.take() {
            settings.recording = None;
            restored = settings.recovery.restore_within(&settings.focus, window, cx);
            self.leave("settings", settings, crate::ui::motion::POPUP_IN, cx);
        }
        if !restored && let Some(pane) = self.focused_pane() {
            self.focus_pane(pane, window, cx);
        }
        cx.notify_workspace();
    }

    /// An installed family, or empty for the default. Anything else stays in the field with a note.
    pub(super) fn apply_family(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.settings else {
            return;
        };
        let typed = dialog.family.read(cx).text.trim().to_string();
        let installed = typed.is_empty() || cx.text_system().all_font_names().contains(&typed);
        dialog.family_error = (!installed).then(|| format!("{typed} isn't installed.").into());
        let family: SharedString = if typed.is_empty() {
            DEFAULT_FONT_FAMILY.into()
        } else {
            typed.into()
        };
        if installed && look(cx).family != family {
            self.set_look(|look| look.family = family, cx);
        }
        cx.notify_workspace();
    }

    /// The typed `#rrggbb` becomes the terminals' background; anything else stays in the field with a note.
    pub(super) fn apply_background_text(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.settings else {
            return;
        };
        let typed = dialog.background.read(cx).text.clone();
        match crate::terminal_view::parse_hex(&typed) {
            Some(color) => {
                dialog.background_error = None;
                self.set_terminal_background(Some(color), cx);
            }
            None => dialog.background_error = Some("Use a colour like #1e1e2e.".into()),
        }
        cx.notify_workspace();
    }

    /// Follows the theme (`None`) or paints every terminal's background in `color`; open terminals change at once.
    pub fn set_terminal_background(&mut self, color: Option<u32>, cx: &mut Context<Self>) {
        if let Some(dialog) = &mut self.settings {
            dialog.background_error = None;
            let text = color.map(crate::terminal_view::hex).unwrap_or_default();
            dialog.background.update(cx, |field, _| field.set_text(text));
        }
        self.set_look(|look| look.background = color, cx);
    }

    /// Changes how every terminal looks or types, saves it, and redraws them.
    pub(super) fn set_look(
        &mut self,
        change: impl FnOnce(&mut TerminalLook),
        cx: &mut Context<Self>,
    ) {
        let mut current = look(cx);
        change(&mut current);
        cx.set_global(current);
        self.save(cx);
        cx.refresh_windows();
    }

    /// Every part of the sidebar picks the new size up on its next draw.
    pub(super) fn set_sidebar_text(&mut self, size: f32, cx: &mut Context<Self>) {
        cx.set_global(super::sidebar::SidebarText(size));
        self.save(cx);
        cx.refresh_windows();
    }

    pub(super) fn set_shift_return_meta(&mut self, on: bool, cx: &mut Context<Self>) {
        self.set_look(|look| look.shift_return_meta = on, cx);
    }

    /// Whether new terminals run in the terminal server: what this app does now, else what was saved, on unless turned
    /// off.
    pub(super) fn terminal_server_on(&self) -> bool {
        #[cfg(unix)]
        if let Some(servers) = &self.config.terminal_server {
            return servers.0.is_on();
        }
        self.prefs.terminal_server.unwrap_or(true)
    }

    /// Saves the choice and applies it to the terminals opened from now on. Turned on with no server running, one starts
    /// in the background, and new terminals run in the app until it answers.
    pub(super) fn set_terminal_server(&mut self, on: bool, cx: &mut Context<Self>) {
        #[cfg(unix)]
        if let Some(servers) = self.config.terminal_server.clone() {
            servers.0.set_on(on);
            if on {
                cx.background_executor()
                    .spawn(async move { servers.0.start_if_none() })
                    .detach();
            }
        }
        self.set_prefs(|prefs| prefs.terminal_server = Some(on), cx);
    }

    pub(super) fn set_prefs(&mut self, change: impl FnOnce(&mut Prefs), cx: &mut Context<Self>) {
        change(&mut self.prefs);
        self.save(cx);
        // "Put idle agents to sleep" may have changed.
        self.plan_sleep(cx);
        cx.notify_workspace();
    }

    /// Paints in `theme` from now on, with the sidebar and title bar see-through or solid, and saves it. Every window
    /// draws again once, cached pieces included (`refresh_windows`); nothing draws again per frame for it.
    pub fn set_appearance(&mut self, theme: theme::Theme, transparent: bool, cx: &mut Context<Self>) {
        self.set_prefs(
            |prefs| {
                (prefs.theme, prefs.transparent) = (theme, transparent);
                if !theme.is_light() {
                    prefs.last_dark = theme;
                }
            },
            cx,
        );
        self.paint_theme(true, cx);
        self.theme_changed(cx);
    }

    /// The quick switcher's choice now: following the system, else Light or a dark theme.
    pub fn theme_mode(&self) -> ThemeMode {
        match (self.prefs.follow_system, self.prefs.theme.is_light()) {
            (true, _) => ThemeMode::System,
            (false, true) => ThemeMode::Light,
            (false, false) => ThemeMode::Dark,
        }
    }

    /// Light, Dark (the dark theme last chosen) or "Follow the system", saved. Light keeps that dark theme.
    pub fn set_theme_mode(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        self.set_prefs(
            |prefs| match mode {
                ThemeMode::Light => (prefs.follow_system, prefs.theme) = (false, theme::Theme::Light),
                ThemeMode::Dark => (prefs.follow_system, prefs.theme) = (false, prefs.last_dark),
                ThemeMode::System => {
                    prefs.follow_system = true;
                    if prefs.theme.is_light() {
                        prefs.theme = prefs.last_dark;
                    }
                }
            },
            cx,
        );
        self.paint_theme(true, cx);
        self.theme_changed(cx);
    }

    /// "Follow the system" on or off, saved.
    pub fn set_follow_system(&mut self, on: bool, cx: &mut Context<Self>) {
        self.set_prefs(|prefs| prefs.follow_system = on, cx);
        self.paint_theme(true, cx);
        self.theme_changed(cx);
    }

    /// The theme in use: the chosen one, or with "Follow the system" Light while macOS is light and the chosen dark theme
    /// while it is dark.
    fn effective_theme(&self, cx: &App) -> theme::Theme {
        let system_light = !matches!(cx.window_appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
        theme::Theme::resolve(self.prefs.theme, self.prefs.follow_system, system_light)
    }

    /// Makes `theme::current` the effective theme, and with `chrome` the native window's chrome (title bar, the sidebar's
    /// vibrancy, menus) light or dark to match it, or the system's own while following it. Returns whether the colours
    /// changed, so only then do windows draw again.
    pub(super) fn paint_theme(&mut self, chrome: bool, cx: &mut App) -> bool {
        if chrome {
            let own = (!self.prefs.follow_system).then(|| {
                if self.prefs.theme.is_light() { WindowAppearance::Light } else { WindowAppearance::Dark }
            });
            cx.set_window_appearance(own);
        }
        let (before, transparent) = (theme::current(), theme::transparent());
        let theme = self.effective_theme(cx);
        theme::set(theme, self.prefs.transparent);
        (theme, self.prefs.transparent) != (before, transparent)
    }

    /// Terminals read the theme's background through their look, so they hear of it the way they hear of a setting.
    pub(super) fn theme_changed(&mut self, cx: &mut Context<Self>) {
        cx.set_global(look(cx));
        cx.refresh_windows();
    }
}
