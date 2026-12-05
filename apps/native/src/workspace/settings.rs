//! The Settings dialog, laid out like the desktop's: sections on the left, and each setting a row
//! with what it does and its control. It lists only the settings the native app honours.

use crate::workspace::NotifyWorkspace;
use std::{cell::{Cell, RefCell}, rc::Rc, time::Duration};

use gpui::{
    App, WindowAppearance, AnyElement, Context, Div, Entity, FocusHandle, FontWeight, KeyDownEvent, MouseButton, Pixels,
    Role, SharedString, StyleRefinement, Subscription, Window, div, prelude::*, px, rgb, };
use crate::theme::rgba;

use crate::{
    icons::{Icon, icon, plugin_glyph},
    installed::WINGS_VERSION,
    page::PageView,
    terminal_view::{
        CONTRASTS, CURSOR_STYLES, DEFAULT_FONT_FAMILY, INACTIVE_CURSORS, LINE_HEIGHTS,
        OPTION_AS_META, SCROLLBACKS, TerminalLook, look,
    },
    text_field::{FieldEvent, TextField},
    theme,
    ui::{self, behaviors::{self, EscapeExt, FocusRecovery, TrapTabExt}, ButtonSize, motion},
};

use super::{
    HAIRLINE, Workspace,
    agent_terminals::Opens,
    shortcut_label,
    sound::{self, SoundId, SoundSettings},
};

/// Colours offered for a custom terminal background: dark grounds that suit the themes, and one light one.
const TERMINAL_SWATCHES: [(u32, &str); 6] = [
    (0x000000, "Black"),
    (0x17151b, "Plum"),
    (0x1e1e2e, "Indigo"),
    (0x0d1b2a, "Navy"),
    (0x14211a, "Forest"),
    (0xfdf6e3, "Paper"),
];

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
    Tools,
    Notifications,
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

/// The desktop dialog's sizes: `w-[min(820px,calc(100%-4rem))] h-[min(600px,…)]`, and 1100 x 760 for Plugins, whose
/// page is a list that opens a plugin's own page, with an info column beside it when there is room. A plugin's own
/// settings page keeps the smaller one, as there. Below `COMPACT_BELOW` window points wide the section list shrinks to
/// its icons, so a plugin's name and description keep their room.
const SIZE: (f32, f32) = (820.0, 600.0);
const LARGE_SIZE: (f32, f32) = (1100.0, 760.0);
const COMPACT_BELOW: f32 = 800.0;
const NAV_WIDTH: f32 = 208.0;
const NAV_COMPACT_WIDTH: f32 = 56.0;
/// The desktop's `transition-[width,height] duration-200 ease-out` between the two.
pub(super) const RESIZE: Duration = Duration::from_millis(200);
const EASE_OUT: (f32, f32, f32, f32) = (0.0, 0.0, 0.2, 1.0);

impl Section {
    const ALL: [Section; 11] = [
        Section::General,
        Section::Appearance,
        Section::Text,
        Section::Cursor,
        Section::History,
        Section::Keyboard,
        Section::Editor,
        Section::Agents,
        Section::Tools,
        Section::Notifications,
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
            Section::Tools => "Tools",
            Section::Notifications => "Notifications",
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
            Section::Tools => Icon::Wrench,
            Section::Notifications => Icon::Bell,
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
    pub(super) sleep: super::sleep::SleepSettings,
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
    /// "Updates": the releases a check offers.
    pub(super) update_channel: crate::updater::Channel,
    /// Feature preview: the Chat and Terminals views (`views`).
    pub(super) preview_views: bool,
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
            update_channel: Default::default(),
            preview_views: false,
        }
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

/// Where an agent's connection to Wings stands, as its card in Agents names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConnState {
    Checking,
    NotChecked,
    NotInstalled,
    Connected,
    /// Claude Code with its tools but not its status line and hooks, or the other way round.
    Partly,
    NotConnected,
}

impl ConnState {
    fn label(self) -> &'static str {
        match self {
            ConnState::Checking => "Checking…",
            ConnState::NotChecked => "Not checked",
            ConnState::NotInstalled => "Not installed",
            ConnState::Connected => "Connected",
            ConnState::Partly => "Partly connected",
            ConnState::NotConnected => "Not connected",
        }
    }

    fn installed(self) -> bool {
        matches!(
            self,
            ConnState::Connected | ConnState::Partly | ConnState::NotConnected
        )
    }
}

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
    pub(super) fn plugin_settings_page(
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

    /// The open select's keys. True when it took the key.
    fn select_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(dialog) = self.settings.as_mut().filter(|dialog| dialog.menu.is_some()) else {
            return false;
        };
        let labels: Vec<Option<String>> =
            dialog.open_choices.borrow().iter().map(|(label, _)| Some(label.clone())).collect();
        match dialog.keys.press(event, &labels) {
            ui::behaviors::MenuKey::Ignored => return false,
            ui::behaviors::MenuKey::Moved => {}
            ui::behaviors::MenuKey::Pick(at) => {
                let choose = dialog.open_choices.borrow().get(at).map(|(_, choose)| choose.clone());
                dialog.menu = None;
                if let Some(choose) = choose {
                    choose(self, cx);
                }
            }
        }
        cx.notify_workspace();
        true
    }

    /// A select: its trigger, and its menu while open. A choice closes the menu.
    pub(super) fn select(
        &self,
        id: &'static str,
        label: &'static str,
        choices: Vec<Choice>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.select_of_width(id, label, choices, px(176.0), cx)
    }

    fn select_of_width(
        &self,
        id: &'static str,
        label: &'static str,
        choices: Vec<Choice>,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.settings.as_ref().is_some_and(|d| d.menu == Some(id));
        let value = choices
            .iter()
            .find(|(_, selected, _)| *selected)
            .map_or_else(SharedString::default, |(label, ..)| label.clone());
        let highlight = self.settings.as_ref().and_then(|d| d.keys.highlight);
        let choices: Vec<_> = choices.into_iter().map(|(label, selected, choose)| (label, selected, Rc::new(choose))).collect();
        if let Some(dialog) = self.settings.as_ref().filter(|_| open) {
            *dialog.open_choices.borrow_mut() =
                choices.iter().map(|(label, _, choose)| (label.to_string(), choose.clone())).collect();
        }
        let items: Vec<AnyElement> = choices
            .into_iter()
            .enumerate()
            .map(|(index, (label, selected, choose))| {
                ui::menu_highlight(
                    ui::select_item(SharedString::from(format!("{id}-{index}")), label, selected),
                    highlight == Some(index),
                )
                    .children(ui::spot(|| format!("select-item:{id}-{index}")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(dialog) = &mut this.settings {
                            dialog.menu = None;
                        }
                        choose(this, cx);
                        cx.notify_workspace();
                    }))
                    .into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .child(
                behaviors::note_press(ui::select_trigger(id, label, value), id, open)
                    .w(width)
                    .children(ui::spot(|| format!("select:{id}")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let was_open = behaviors::was_open(id, open, cx);
                        if let Some(dialog) = &mut this.settings {
                            dialog.menu = (!was_open).then_some(id);
                            dialog.keys = Default::default();
                        }
                        cx.notify_workspace();
                    })),
            )
            .children(self.popover_phase(id, open, cx).map(|phase| {
                motion::with_phase(phase, || {
                    ui::popover(ui::select_menu(items).on_mouse_down_out(cx.listener(
                        |this, _, _, cx| {
                            if let Some(dialog) = &mut this.settings {
                                dialog.menu = None;
                            }
                            cx.notify_workspace();
                        },
                    )))
                })
            }))
            .into_any_element()
    }

    /// The choices of a terminal look setting: each value with its label, and the field it sets.
    fn look_choices<T: Copy + PartialEq + 'static>(
        values: impl IntoIterator<Item = (T, String)>,
        current: T,
        set: fn(&mut TerminalLook, T),
    ) -> Vec<Choice> {
        values
            .into_iter()
            .map(|(value, label)| {
                let choose: Choose =
                    Box::new(move |this, cx| this.set_look(|look| set(look, value), cx));
                (label.into(), value == current, choose)
            })
            .collect()
    }

    pub(super) fn switch_row(
        &self,
        id: &'static str,
        label: &'static str,
        hint: &'static str,
        on: bool,
        toggle: impl Fn(&mut Workspace, bool, &mut Context<Workspace>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        ui::setting_row(
            label,
            hint,
            None,
            ui::switch(id, on).on_click(cx.listener(move |this, _, _, cx| toggle(this, !on, cx))),
        )
    }

    /// "Bring Wings forward from any app": the shortcut, which a click lets you press anew, and its switch.
    fn global_hotkey_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let hotkey = self.prefs.global_hotkey.clone();
        let recording = self
            .settings
            .as_ref()
            .is_some_and(|d| d.recording.is_some());
        let text = if recording {
            "Press a shortcut…".to_owned()
        } else {
            crate::hotkey::label(&hotkey.accelerator, cfg!(target_os = "macos"))
        };
        let enabled = hotkey.enabled;
        let key = div()
            .id("global-hotkey-key")
            .role(Role::Button)
            .aria_label("Global shortcut. Press to change it")
            .h(px(32.0))
            .min_w(px(96.0))
            .flex()
            .items_center()
            .justify_center()
            .px(px(12.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(rgba(if recording {
                theme::hairline_strong()
            } else {
                HAIRLINE
            }))
            .bg(rgba(0xffffff0a))
            .text_size(px(13.0))
            .when(!enabled, |key| key.opacity(0.5))
            .when(enabled, |key| {
                key.cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.record_global_hotkey(cx)))
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        if let Some(dialog) = &mut this.settings
                            && dialog.recording.take().is_some()
                        {
                            cx.notify_workspace();
                        }
                    }))
            })
            .child(text);
        ui::setting_row(
            "Bring Wings forward from any app",
            "Shows Wings and goes to the agent that needs you, or stays where you were if none does.",
            self.hotkey.error.clone(),
            div().flex().items_center().gap(px(12.0)).child(key).child(
                ui::switch("global-hotkey", enabled).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let mut hotkey = this.prefs.global_hotkey.clone();
                        hotkey.enabled = !enabled;
                        this.set_global_hotkey(hotkey, cx);
                    },
                )),
            ),
        )
    }

    /// Waits for a key press to become the shortcut, as the desktop's `HotkeyRecorder`: Escape cancels, Backspace puts
    /// the default back, and a key without Ctrl, Alt or Cmd is ignored. It sees the press before the app's own key
    /// bindings, so a chord Wings uses itself can be recorded instead of running.
    pub(super) fn record_global_hotkey(&mut self, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let listening = cx.intercept_keystrokes(move |event, _, cx| {
            let keystroke = event.keystroke.clone();
            if this
                .update(cx, |this, cx| this.recorded_key(&keystroke, cx))
                .unwrap_or(false)
            {
                cx.stop_propagation();
            }
        });
        if let Some(dialog) = &mut self.settings {
            dialog.recording = Some(listening);
        }
        cx.notify_workspace();
    }

    /// One key press while recording. Returns whether it was taken, which every key press is until recording ends.
    fn recorded_key(&mut self, keystroke: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        if !self
            .settings
            .as_ref()
            .is_some_and(|d| d.recording.is_some())
        {
            return false;
        }
        let plain = !keystroke.modifiers.modified();
        let accelerator = match keystroke.key.as_str() {
            "escape" => None,
            "backspace" if plain => Some(crate::saved::DEFAULT_HOTKEY.to_owned()),
            _ => match crate::hotkey::accelerator_from(keystroke) {
                Some(accelerator) => Some(accelerator),
                None => return true,
            },
        };
        if let Some(dialog) = &mut self.settings {
            dialog.recording = None;
        }
        if let Some(accelerator) = accelerator {
            let mut hotkey = self.prefs.global_hotkey.clone();
            hotkey.accelerator = accelerator;
            self.set_global_hotkey(hotkey, cx);
        }
        cx.notify_workspace();
        true
    }

    /// A setting whose control is a select, which is named after the setting.
    fn select_row(
        &self,
        id: &'static str,
        label: &'static str,
        hint: impl Into<SharedString>,
        choices: Vec<Choice>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        ui::setting_row(label, hint, None, self.select(id, label, choices, cx))
    }

    fn section_cards(&self, section: &Section, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        match section {
            Section::General => self.general_cards(cx),
            Section::Appearance => self.appearance_cards(cx),
            Section::Text => self.text_cards(cx),
            Section::Cursor => self.cursor_cards(cx),
            Section::History => self.history_cards(cx),
            Section::Keyboard => self.keyboard_cards(cx),
            Section::Editor => self.editor_cards(cx),
            Section::Agents => self.agents_cards(cx),
            Section::Tools => self.tools_cards(cx),
            Section::Notifications => self.notification_cards(cx),
            Section::Plugins | Section::Plugin(_) => Vec::new(),
        }
    }

    /// What the + button opens, a project's first tab, and whether terminals outlive Wings.
    fn general_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        let mut tabs: Vec<(String, String)> = vec![
            ("terminal".into(), "Terminal".into()),
            ("ask".into(), "Choose each time".into()),
            ("project".into(), "Project page".into()),
        ];
        for installed in &self.plugins {
            for page in installed.pages.iter().filter(|page| page.new_tab) {
                tabs.push((format!("{}:{}", installed.id, page.id), page.title.clone()));
            }
        }
        let chosen = if tabs.iter().any(|(key, _)| *key == self.prefs.new_tab) {
            self.prefs.new_tab.clone()
        } else {
            "terminal".into()
        };
        let new_tab = tabs
            .clone()
            .into_iter()
            .map(|(key, label)| {
                let selected = key == chosen;
                let choose: Choose = Box::new(move |this, cx| {
                    let key = key.clone();
                    this.set_prefs(|prefs| prefs.new_tab = key, cx)
                });
                (label.into(), selected, choose)
            })
            .collect();
        let firsts: Vec<(String, String)> = tabs.iter().filter(|(key, _)| key != "ask").cloned().collect();
        let first = if firsts.iter().any(|(key, _)| *key == self.prefs.project_opens) {
            self.prefs.project_opens.clone()
        } else {
            "terminal".into()
        };
        let opens = firsts
            .into_iter()
            .map(|(key, label)| {
                let selected = key == first;
                let choose: Choose = Box::new(move |this, cx| {
                    let key = key.clone();
                    this.set_prefs(|prefs| prefs.project_opens = key, cx)
                });
                (label.into(), selected, choose)
            })
            .collect();
        let mut cards = vec![vec![
            self.select_row(
                "new-tab-page",
                "New tab button opens",
                format!(
                    "What the + button does: open a terminal or the Project page, choose each time from the \
                     menu, or open a plugin page. Plugin pages that can open as a new tab show here and in the \
                     menu next to the button. {} always opens a terminal.",
                    shortcut_label("T", false)
                ),
                new_tab,
                cx,
            ),
            self.select_row(
                "new-project-opens",
                "Projects open with",
                "The first tab of a project that has no tabs open, like one you just added.",
                opens,
                cx,
            ),
            self.select_row(
                "update-channel",
                "Updates",
                "Stable offers each release once it's out. Preview also offers the newest preview, a release that \
                 comes out earlier to try what's next, and may still change.",
                [(crate::updater::Channel::Stable, "Stable"), (crate::updater::Channel::Preview, "Preview")]
                    .into_iter()
                    .map(|(channel, label)| {
                        let choose: Choose =
                            Box::new(move |this, cx| this.set_prefs(|prefs| prefs.update_channel = channel, cx));
                        (label.into(), channel == self.prefs.update_channel, choose)
                    })
                    .collect(),
                cx,
            ),
        ]];
        if cfg!(unix) {
            let mut card = vec![self.switch_row(
                "terminal-server",
                "Keep terminals running when Wings quits",
                "New terminals run in a background process, so what runs in them keeps going when Wings \
                 quits or updates, and is there when Wings opens again. Changing this applies to new \
                 terminals. Turned off, new terminals end when Wings quits; ones already running in the \
                 background keep running until you close them.",
                self.terminal_server_on(),
                |this, on, cx| this.set_terminal_server(on, cx),
                cx,
            )];
            card.extend(self.disk_access_row(cx));
            #[cfg(unix)]
            card.extend(self.server_rows(cx));
            cards.push(card);
        }
        cards.push(vec![
            div()
                .px(px(16.0))
                .pt(px(12.0))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::muted_foreground()))
                .child("Feature previews")
                .into_any_element(),
            ui::setting_row(
                "Chat and Terminals views",
                "A switch in the title bar between a full-height chat view and today's tabs.",
                None,
                ui::switch("preview-views", self.prefs.preview_views).on_click(cx.listener({
                    let on = self.prefs.preview_views;
                    move |this, _, window, cx| this.set_preview_views(!on, window, cx)
                })),
            ),
        ]);
        cards
    }

    /// The colour theme and the glass behind the sidebar and title bar.
    fn appearance_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        let themes = theme::Theme::ALL
            .map(|theme| {
                let choose: Choose = Box::new(move |this, cx| this.set_appearance(theme, this.prefs.transparent, cx));
                (theme.label().into(), theme == self.prefs.theme, choose)
            })
            .into();
        let custom = look(cx).background;
        let follow: Choose = Box::new(|this, cx| this.set_terminal_background(None, cx));
        // It starts from the colour the terminals have now, so choosing it changes nothing until you pick another.
        let own: Choose = Box::new(|this, cx| this.set_terminal_background(Some(theme::surface()), cx));
        let mut card = vec![
            self.select_row(
                "theme",
                "Theme",
                "The colours of the window, its pages and plugin pages that don't bring their own. Terminals take \
                 its background; their text colours stay their own.",
                themes,
                cx,
            ),
            self.switch_row(
                "follow-system",
                "Follow the system",
                "Shows the Light theme while macOS is in light mode, and the theme chosen above while it is in dark \
                 mode (Wings if that is Light).",
                self.prefs.follow_system,
                |this, on, cx| this.set_follow_system(on, cx),
                cx,
            ),
            self.switch_row(
                "transparent",
                "Transparent sidebar and title bar",
                "Lets what is behind the window show through them, blurred. Turned off, they have a solid \
                 background from the theme.",
                self.prefs.transparent,
                |this, on, cx| this.set_appearance(this.prefs.theme, on, cx),
                cx,
            ),
            self.select_row(
                "terminal-background",
                "Terminal background",
                "Follows the theme, or a colour of your own. Programs that set their own background keep it.",
                vec![
                    ("Follow the theme".into(), custom.is_none(), follow),
                    ("Custom colour".into(), custom.is_some(), own),
                ],
                cx,
            ),
        ];
        if let Some(color) = custom {
            let dialog = self.settings.as_ref().expect("the dialog is open");
            let swatches = div().flex().items_center().gap(px(6.0)).children(TERMINAL_SWATCHES.map(|(swatch, name)| {
                div()
                    .id(name)
                    .role(Role::Button)
                    .aria_label(format!("Terminal background {name}, {}", crate::terminal_view::hex(swatch)))
                    .size(px(20.0))
                    .rounded_full()
                    .cursor_pointer()
                    .bg(rgb(swatch))
                    .border_1()
                    .border_color(rgba(if swatch == color { theme::foreground() << 8 | 0xcc } else { theme::line_strong() }))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_terminal_background(Some(swatch), cx)))
            }));
            card.push(ui::setting_row(
                "Background colour",
                "Pick a swatch, or type #rrggbb and press Enter. Text turns dark on a light background.",
                dialog.background_error.clone(),
                div().flex().items_center().gap(px(12.0)).child(swatches).child(ui::input(dialog.background.clone())),
            ));
        }
        let mut cards = vec![card];
        // The sections plugins add under each project, each shown or hidden everywhere at once. A project's menu turns one
        // off for that project alone.
        let sections: Vec<AnyElement> = self
            .plugins
            .iter()
            .flat_map(|installed| {
                let plugin = &installed.plugin.manifest;
                plugin.contributes.project_sections.iter().map(move |section| {
                    (super::project_sections::section_key(&plugin.id, &section.id), section.title.clone(), plugin.name.clone())
                })
            })
            .enumerate()
            .map(|(at, (key, title, plugin))| {
                let on = !self.side.section_hidden(&key);
                ui::setting_row(
                    &title,
                    &format!("From {plugin}. Off hides it under every project."),
                    None,
                    ui::switch(gpui::ElementId::NamedInteger("sidebar-section".into(), at as u64), on)
                        .aria_label(format!("Show {title} in the sidebar"))
                        .children(ui::spot(move || format!("sidebar-section-{at}")))
                        .on_click(cx.listener(move |this, _, _, cx| this.set_section_hidden(&key, on, cx))),
                )
            })
            .collect();
        if !sections.is_empty() {
            cards.push(sections);
        }
        cards
    }

    /// Paints in `theme` from now on, with the sidebar and title bar see-through or solid, and saves it. Every window
    /// draws again once, cached pieces included (`refresh_windows`); nothing draws again per frame for it.
    pub fn set_appearance(&mut self, theme: theme::Theme, transparent: bool, cx: &mut Context<Self>) {
        self.set_prefs(|prefs| (prefs.theme, prefs.transparent) = (theme, transparent), cx);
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

    /// The terminals' font, line height and contrast.
    fn text_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        let current = look(cx);
        let family = self
            .settings
            .as_ref()
            .map(|d| (d.family.clone(), d.family_error.clone()));
        let (field, error) = family.expect("the dialog is open");
        let sidebar = super::sidebar::text_size(cx);
        vec![vec![
            ui::setting_row(
                "Font family",
                "Tried before the default monospace fonts. Leave empty for the default. Enter applies it.",
                error,
                ui::input(field),
            ),
            self.select_row(
                "sidebar-text",
                "Sidebar text",
                "The size of the project names and the other text in the sidebar.",
                super::sidebar::TEXT_SIZES
                    .map(|(size, label)| {
                        let choose: Choose = Box::new(move |this, cx| this.set_sidebar_text(size, cx));
                        (label.into(), size == sidebar, choose)
                    })
                    .into(),
                cx,
            ),
            ui::setting_row(
                "Sidebar style",
                "Projects lists your projects, with the agents under them. Sessions lists every agent in one list.",
                None,
                self.sidebar_style_control(cx),
            ),
            self.select_row(
                "line-height",
                "Line height",
                "Spacing between lines, as a multiple of the font size.",
                Self::look_choices(
                    LINE_HEIGHTS.map(|value| (value, format!("{value:.1}"))),
                    current.line_height,
                    |look, value| look.line_height = value,
                ),
                cx,
            ),
            self.select_row(
                "min-contrast",
                "Minimum contrast",
                "Lightens or darkens text that is hard to read on its background.",
                Self::look_choices(
                    CONTRASTS.map(|(value, label)| (value, label.to_owned())),
                    current.min_contrast,
                    |look, value| look.min_contrast = value,
                ),
                cx,
            ),
        ]]
    }

    /// The cursor's style, whether it blinks, and how it looks in the panes you aren't typing in.
    fn cursor_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        let current = look(cx);
        vec![vec![
            self.select_row(
                "cursor-style",
                "Cursor style",
                "The cursor programs get until they set their own.",
                Self::look_choices(
                    CURSOR_STYLES.map(|(shape, _, label)| (shape, label.to_owned())),
                    current.cursor,
                    |look, shape| look.cursor = shape,
                ),
                cx,
            ),
            self.switch_row(
                "cursor-blink",
                "Blink",
                "The cursor turns off and on in the pane you're typing in.",
                current.cursor_blink,
                |this, on, cx| this.set_look(|look| look.cursor_blink = on, cx),
                cx,
            ),
            self.select_row(
                "cursor-inactive",
                "When the pane isn't focused",
                "How the cursor looks in the panes you aren't typing in.",
                Self::look_choices(
                    INACTIVE_CURSORS.map(|(style, _, label)| (style, label.to_owned())),
                    current.inactive_cursor,
                    |look, style| look.inactive_cursor = style,
                ),
                cx,
            ),
        ]]
    }

    /// History and selection: the scrollback, copy on select, images, and programs writing the clipboard.
    fn history_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        let current = look(cx);
        vec![
            vec![
                self.select_row(
                    "scrollback",
                    "Scrollback",
                    "Lines kept per pane. A smaller number drops older history.",
                    Self::look_choices(
                        SCROLLBACKS.map(|lines| (lines, format!("{} lines", thousands(lines)))),
                        current.scrollback,
                        |look, lines| look.scrollback = lines,
                    ),
                    cx,
                ),
                self.switch_row(
                    "copy-on-select",
                    "Copy on select",
                    "Copies the selection to the clipboard when you let go of the mouse.",
                    current.copy_on_select,
                    |this, on, cx| this.set_look(|look| look.copy_on_select = on, cx),
                    cx,
                ),
            ],
            vec![
                self.switch_row(
                    "terminal-images",
                    "Show images in the terminal",
                    "Draws images that programs print, such as SIXEL, iTerm2 and Kitty images. Each pane keeps \
                     up to 24 MB of them.",
                    current.images,
                    |this, on, cx| this.set_look(|look| look.images = on, cx),
                    cx,
                ),
                self.switch_row(
                    "clipboard-write",
                    "Let programs copy to the clipboard",
                    "Lets a program in a pane, such as tmux or a remote shell, put text on your clipboard (OSC \
                     52). Programs can never read it.",
                    current.clipboard_write,
                    |this, on, cx| this.set_look(|look| look.clipboard_write = on, cx),
                    cx,
                ),
            ],
        ]
    }

    /// Option as Meta, Shift-Return, and the global and quick terminal shortcuts.
    fn keyboard_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        let current = look(cx);
        vec![vec![
            self.select_row(
                "option-as-meta",
                "Use Option as Meta",
                "The other Option key still types characters like ~ and @.",
                Self::look_choices(
                    OPTION_AS_META.map(|(choice, _, label)| (choice, label.to_owned())),
                    current.option_as_meta,
                    |look, choice| look.option_as_meta = choice,
                ),
                cx,
            ),
            self.switch_row(
                "shift-return-meta",
                "Shift-Return sends Meta Return",
                "Adds a new line in Claude Code instead of sending the prompt.",
                current.shift_return_meta,
                |this, on, cx| this.set_shift_return_meta(on, cx),
                cx,
            ),
            self.global_hotkey_row(cx),
            ui::setting_row(
                "Quick terminal",
                "Shows a terminal in your home folder over whatever you're looking at, and hides it again. Its \
                 shell keeps running while hidden.",
                None,
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .h(px(32.0))
                            // As wide as the shortcut above it, so the two line up.
                            .min_w(px(96.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .px(px(12.0))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(rgba(HAIRLINE))
                            .bg(rgba(0xffffff0a))
                            .text_size(px(13.0))
                            .when(!self.prefs.quick_terminal, |key| key.opacity(0.5))
                            .child(super::quick::SHORTCUT),
                    )
                    .child(
                        ui::switch("quick-terminal-key", self.prefs.quick_terminal).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.set_prefs(
                                    |prefs| prefs.quick_terminal = !prefs.quick_terminal,
                                    cx,
                                )
                            }),
                        ),
                    ),
            ),
        ]]
    }

    /// The editor a project's Open in menu starts with.
    fn editor_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        let current = self.default_editor().cloned();
        let control = current.as_ref().map(|current| {
            let choices = self
                .editors
                .iter()
                .map(|editor| {
                    let id = editor.id.clone();
                    let choose: Choose = Box::new(move |this, cx| {
                        let id = id.clone();
                        this.set_prefs(|prefs| prefs.editor = Some(id), cx)
                    });
                    (editor.name.clone().into(), editor.id == current.id, choose)
                })
                .collect();
            self.select("default-editor", "Open projects in", choices, cx)
        });
        vec![vec![ui::setting_row(
            "Open projects in",
            if current.is_some() {
                "The first item of a project's Open in menu. The others are one click further."
            } else {
                "No editor found. Install VS Code, Cursor or Zed, or an editor app in /Applications."
            },
            None,
            div().children(control),
        )]]
    }

    /// The desktop's Notifications section: whether a sound plays, which one, and whether it also plays for the pane
    /// on screen.
    fn notification_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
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

    /// Claude Code's connection, as the desktop's Agents chip shows it: whether its sessions get Wings' tools, and its
    /// status line and hooks go through Wings, with Connect, Reconnect and Disconnect for every account at once, then
    /// each account's own state.
    fn agents_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        use super::claude::Change;
        let link = &self.claude;
        let default = link
            .accounts
            .as_ref()
            .and_then(|accounts| accounts.first())
            .map(|account| account.status.clone());
        let state = match &default {
            None if link.busy => ConnState::Checking,
            None => ConnState::NotChecked,
            Some(s) if !s.claude => ConnState::NotInstalled,
            Some(s) if s.connected && s.statusline => ConnState::Connected,
            Some(s) if s.connected || s.statusline => ConnState::Partly,
            Some(_) => ConnState::NotConnected,
        };
        let summary = match state {
            ConnState::NotInstalled => "Install Claude Code to give it plugin tools.",
            ConnState::NotChecked => "Check whether it is installed and connected, so its sessions can get Wings' and plugin tools.",
            ConnState::Connected => {
                "Its sessions get Wings' and plugin tools, and plugins get its usage numbers. Your own status line \
                 still shows."
            }
            _ => {
                "Connect it so its sessions get Wings' and plugin tools and plugins get its usage numbers. Your own \
                 status line keeps showing, and Disconnect puts your settings back as they were."
            }
        };
        let busy = link.busy;
        let buttons = Self::connection_buttons(
            "claude",
            "Claude Code",
            state,
            busy,
            |this, connect, cx| {
                let change = if connect {
                    Change::Connect(None)
                } else {
                    Change::Disconnect
                };
                this.change_claude(change, cx)
            },
            cx,
        );
        // Not read yet: Check reads it, which then offers Connect.
        let buttons = buttons.when(state == ConnState::NotChecked, |row| {
            row.child(
                ui::button("claude-check", "Check Claude Code", ui::Variant::Secondary, busy, "Check")
                    .children(ui::spot(|| "claude-check".into()))
                    .when(!busy, |b| b.on_click(cx.listener(|this, _, _, cx| this.load_claude_status(cx)))),
            )
        });
        // Its buttons' row stays, empty, while it isn't installed.
        let mut main = vec![Self::connection_card(
            "Claude Code",
            state,
            format!("{summary} Connect and Disconnect apply to every account a project uses."),
            link.error.clone(),
            Some(buttons),
        )];
        if let Some(status) = default.as_ref().filter(|s| s.connected) {
            let on = status.always_load;
            main.push(ui::setting_row(
                "Load Wings tools at session start",
                "Claude sees every plugin tool from the first message, instead of only when something tells it to look. \
                 Takes more of its context. New sessions only.",
                None,
                ui::switch("claude-always-load", on).when(!busy, |s| {
                    s.on_click(cx.listener(move |this, _, _, cx| this.change_claude(Change::Connect(Some(!on)), cx)))
                }),
            ));
            // Each project's own choice, which its menu in the sidebar also opens.
            for (at, project) in self.projects.iter().filter(|entry| !entry.child).enumerate() {
                let chosen = self.spaces.always_load(&project.path.to_string_lossy());
                let said = match chosen.as_ref().map(Vec::len) {
                    None => "Tools at session start: the default.".to_owned(),
                    Some(1) => "Tools at session start: 1 chosen for this project.".to_owned(),
                    Some(count) => format!("Tools at session start: {count} chosen for this project."),
                };
                let path = project.path.clone();
                main.push(ui::setting_row(
                    &project.name,
                    &said,
                    None,
                    ui::button(
                        gpui::ElementId::NamedInteger("tools-at-start-project".into(), at as u64),
                        format!("Choose tools for {}", project.name),
                        ui::Variant::Secondary,
                        false,
                        "Choose…",
                    )
                    .children(ui::spot(move || format!("tools-at-start-project-{at}")))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_tools_at_start(path.clone(), window, cx))),
                ));
            }
        }
        let accounts: Vec<AnyElement> = link
            .accounts
            .iter()
            .flatten()
            .map(|account| {
                let s = &account.status;
                let state = match (s.connected, s.statusline) {
                    (true, true) => "Connected",
                    (true, false) => "Tools only: no status line or hooks",
                    (false, true) => "Status line and hooks only: no tools",
                    (false, false) => "Not connected",
                };
                let (name, folder) = match &account.name {
                    None => ("Default account".to_owned(), "~/.claude".to_owned()),
                    Some(name) => (name.clone(), format!("~/.claude-{name}")),
                };
                ui::setting_row(
                    name,
                    folder,
                    None,
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(theme::muted_foreground()))
                        .child(state),
                )
            })
            .collect();
        let enter = vec![
            self.switch_row(
                "agents-run-commands",
                "Let Claude run commands in new tabs",
                "When Claude opens a tab for a command, like a dev server, Wings presses Enter for it. Claude Code still \
                 asks you before it opens the tab, unless you allowed the tool it uses to open a tab without asking. Off: the command waits \
                 for you to press Enter.",
                self.prefs.agents_run_commands,
                |this, on, cx| this.set_prefs(|prefs| prefs.agents_run_commands = on, cx),
                cx,
            ),
            self.switch_row(
                "agents-message",
                "Let agents message each other",
                "When an agent, or a plugin like the PR tracker, sends a message to another agent, Wings presses Enter \
                 for it, so that agent starts on it. Off: the message waits in its prompt for you to press Enter.",
                self.prefs.agents_message,
                |this, on, cx| this.set_prefs(|prefs| prefs.agents_message = on, cx),
                cx,
            ),
            ui::setting_row(
                "Agent terminals open",
                "Where the first terminal an agent opens for a command goes: in a split below the agent, in a split \
                 to its right, or floating over it. Its next ones follow, and the buttons on the split switch that \
                 agent afterwards.",
                None,
                self.select_of_width(
                    "agent-terminals-open",
                    "Agent terminals open",
                    Opens::CHOICES
                        .into_iter()
                        .map(|(opens, label)| {
                            let choose: Choose = Box::new(move |this, cx| {
                                this.set_prefs(|prefs| prefs.agent_terminals_open = opens, cx)
                            });
                            (label.into(), opens == self.prefs.agent_terminals_open, choose)
                        })
                        .collect(),
                    px(224.0),
                    cx,
                ),
            ),
        ];
        // The CLIs first, as the desktop's Agents section starts with them.
        let mut cards = vec![self.harnesses_card(cx)];
        // Where the desktop puts it: after the CLIs, before the connection.
        cards.extend(self.summaries_card(cx));
        cards.extend(self.semantic_card(cx));
        cards.push(self.sleep_card(cx));
        cards.push(main);
        if !accounts.is_empty() {
            cards.push(accounts);
        }
        cards.push(vec![self.opencode_card(cx)]);
        cards.push(enter);
        cards
    }

    /// OpenCode's connection, as the desktop's OpenCode chip: whether its global config has Wings' MCP server.
    fn opencode_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let link = &self.opencode;
        let state = match &link.status {
            None if link.busy => ConnState::Checking,
            None => ConnState::NotChecked,
            Some(s) if !s.opencode => ConnState::NotInstalled,
            Some(s) if s.connected => ConnState::Connected,
            Some(_) => ConnState::NotConnected,
        };
        let summary = match state {
            ConnState::NotInstalled => "Install OpenCode to give it plugin tools.",
            ConnState::Connected => "Its sessions get Wings' and plugin tools.",
            _ => {
                "Connect it so its sessions get Wings' and plugin tools. Wings adds itself to OpenCode's global \
                 config and keeps the rest of it as it was."
            }
        };
        let buttons = state.installed().then(|| {
            Self::connection_buttons(
                "opencode",
                "OpenCode",
                state,
                link.busy,
                |this, connect, cx| this.change_opencode(connect, cx),
                cx,
            )
        });
        Self::connection_card("OpenCode", state, summary, link.error.clone(), buttons)
    }

    /// An agent's connection card: "<name> · <state>" and what it means, then its buttons. They go under the text, so a
    /// narrow window doesn't squeeze it into a column of single words.
    fn connection_card(
        name: &str,
        state: ConnState,
        summary: impl Into<SharedString>,
        error: Option<String>,
        buttons: Option<Div>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .child(ui::setting_row(
                format!("{name} · {}", state.label()),
                summary,
                error.map(SharedString::from),
                div(),
            ))
            .children(buttons.map(|buttons| {
                div()
                    .flex()
                    .justify_end()
                    .px(px(16.0))
                    .pb(px(12.0))
                    .child(buttons)
            }))
            .into_any_element()
    }

    /// An installed agent's Connect, or Reconnect once it is connected, after Disconnect while it is connected at all.
    /// `change` connects it on `true` and disconnects it on `false`.
    fn connection_buttons(
        id: &str,
        name: &str,
        state: ConnState,
        busy: bool,
        change: fn(&mut Workspace, bool, &mut Context<Workspace>),
        cx: &mut Context<Self>,
    ) -> Div {
        let mut buttons = div().flex().items_center().gap(px(8.0));
        if matches!(state, ConnState::Connected | ConnState::Partly) {
            buttons = buttons.child(
                ui::button(
                    format!("{id}-disconnect"),
                    format!("Disconnect {name}"),
                    ui::Variant::Ghost,
                    busy,
                    "Disconnect",
                )
                .when(!busy, |b| {
                    b.on_click(cx.listener(move |this, _, _, cx| change(this, false, cx)))
                }),
            );
        }
        if state.installed() {
            let (label, variant) = if state == ConnState::Connected {
                ("Reconnect", ui::Variant::Outline)
            } else {
                ("Connect", ui::Variant::Secondary)
            };
            buttons = buttons.child(
                ui::button(
                    format!("{id}-connect"),
                    format!("{label} {name}"),
                    variant,
                    busy,
                    label,
                )
                .when(!busy, |b| {
                    b.on_click(cx.listener(move |this, _, _, cx| change(this, true, cx)))
                }),
            );
        }
        buttons
    }

    pub(super) fn settings_dialog(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.settings.as_ref()?;
        let section = &dialog.section;
        let updates = self.tools.updates();
        // The section list is only its icons in a narrow window.
        let compact = window.viewport_size().width.as_f32() < COMPACT_BELOW;
        let nav = Section::ALL.map(|item| {
            nav_item(
                SharedString::from(format!("settings-{}", item.label())),
                item.label(),
                icon(item.icon(), 16.0, if *section == item { theme::info() } else { theme::muted_foreground() }),
                *section == item,
                compact,
            )
            // Tools says how many programs have an update.
            .when(item == Section::Tools && updates > 0 && !compact, |row| {
                row.child(
                    ui::badge(ui::Variant::Secondary, Some(theme::working()), true, updates.to_string())
                        .ml_auto(),
                )
            })
            .on_click(
                cx.listener(move |this, _, _, cx| this.set_settings_section(item.clone(), cx)),
            )
        });
        // Plugins that are on and have a settings page, by name. Each shows its page here, in the dialog.
        let mut plugin_settings: Vec<_> = self
            .plugins
            .iter()
            .filter(|installed| installed.settings.is_some())
            .map(|installed| {
                (
                    installed.id.clone(),
                    installed.name.clone(),
                    installed.plugin.icon_svg.clone(),
                    installed.settings_pages.clone(),
                )
            })
            .collect();
        plugin_settings.sort_by(|a, b| a.1.cmp(&b.1));
        let mut plugin_nav: Vec<AnyElement> = Vec::new();
        for (id, name, own, pages) in plugin_settings {
            // The plugin's own icon, as the plugin manager and its tabs show it, else the puzzle piece.
            let glyph = |named: &str, selected: bool| {
                plugin_glyph(named, own.as_deref(), 16.0, if selected { theme::info() } else { theme::muted_foreground() })
            };
            if pages.is_empty() {
                let id = id.clone();
                plugin_nav.push(
                    nav_item(
                        SharedString::from(format!("plugin-settings-{id}")),
                        name,
                        glyph("", section.plugin() == Some(id.as_str())),
                        section.plugin() == Some(id.as_str()),
                        compact,
                    )
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.open_plugin_settings(&id, window, cx)),
                    )
                    .into_any_element(),
                );
                continue;
            }
            // A plugin with several pages: its name over a row for each, like the groups of Settings itself.
            let shown = match section {
                Section::Plugin(settings) if settings.plugin == id => {
                    settings.sub.clone().or_else(|| pages.first().map(|page| page.id.clone()))
                }
                _ => None,
            };
            // The plugin's own row, which opens its first page, with its pages nested under it.
            if !compact {
                let first = id.clone();
                plugin_nav.push(
                    nav_item(
                        SharedString::from(format!("plugin-settings-{id}")),
                        name.clone(),
                        glyph("", false),
                        false,
                        false,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_plugin_settings(&first, window, cx)
                    }))
                    .into_any_element(),
                );
            }
            for page in pages {
                let (plugin, sub) = (id.clone(), page.id.clone());
                let row = nav_item(
                        SharedString::from(format!("plugin-settings-{id}-{sub}")),
                        if compact { format!("{name}: {}", page.title) } else { page.title.clone() },
                        glyph(&page.icon, shown.as_deref() == Some(page.id.as_str())),
                        shown.as_deref() == Some(page.id.as_str()),
                        compact,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_plugin_settings_page(&plugin, &sub, window, cx)
                    }));
                plugin_nav.push(if compact {
                    row.into_any_element()
                } else {
                    div().flex_none().pl(px(16.0)).child(row).into_any_element()
                });
            }
        }
        let (width, height) = dialog.size(section.is_large(), window, cx);
        let nav_width = if compact { NAV_COMPACT_WIDTH } else { NAV_WIDTH };
        let content = div()
            .id("settings-content")
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .map(|content| match section {
                // The desktop's `TabsContent className="min-h-0 flex-1"`: the page fills the area and pads and
                // scrolls itself. Kept as last drawn until the page changes, as a plugin tab is.
                Section::Plugin(settings) => content
                    .min_h_0()
                    .role(Role::Group)
                    .aria_label(settings.title.clone())
                    // The heading of every section, with the plugin's name: the page under it is padded to match.
                    .child(
                        div()
                            .flex_none()
                            .px(px(24.0))
                            .pt(px(24.0))
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(settings.heading.clone()),
                    )
                    .child(
                        settings
                            .page
                            .clone()
                            .cached(StyleRefinement::default().size_full()),
                    ),
                _ => content
                    .gap(px(12.0))
                    .p(px(24.0))
                    .overflow_y_scroll()
                    // Plugins has its own header, with its actions, which starts below the close button.
                    .when(*section == Section::Plugins, |content| content.pt(px(40.0)))
                    .when(*section != Section::Plugins, |content| {
                        content.child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(section.label()),
                        )
                    })
                    .map(|content| {
                        if *section == Section::Plugins {
                            content.child(self.plugins_section(width - nav_width - 48.0, cx))
                        } else {
                            content
                                .children(self.section_cards(section, cx).into_iter().map(ui::card))
                        }
                    }),
            });
        // The desktop's `nav w-52 gap-3 p-3 pt-4 bg-black/15`: the title, the sections, then the version at the foot.
        let sidebar = div()
            .w(px(nav_width))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(if compact { 8.0 } else { 12.0 }))
            .pt(px(16.0))
            .bg(rgba(0x00000026))
            .border_r_1()
            .border_color(rgba(HAIRLINE))
            .when(!compact, |sidebar| {
                sidebar.child(
                    div()
                        .px(px(8.0))
                        .child(
                            div()
                                .text_size(px(16.0))
                                .line_height(px(16.0))
                                .font_weight(FontWeight::MEDIUM)
                                .child("Settings"),
                        )
                        .child(
                            div()
                                .mt(px(4.0))
                                .text_size(px(12.0))
                                .text_color(rgb(theme::muted_foreground()))
                                .child("Changes apply right away."),
                        ),
                )
            })
            // Scrolls when the sections and a plugin's pages are more than the dialog is tall.
            .child(div().id("settings-nav-list").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(2.0)).children(nav).when(
                !plugin_nav.is_empty(),
                |list| {
                    list.when(!compact, |list| {
                        list.child(
                            div()
                                .px(px(8.0))
                                .pt(px(12.0))
                                .pb(px(4.0))
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme::muted_foreground()))
                                .child("Plugin settings"),
                        )
                    })
                    .children(plugin_nav)
                },
            ))
            .when(!compact, |sidebar| {
                sidebar.child(
                    div()
                        .mt_auto()
                        .px(px(8.0))
                        .text_size(px(12.0))
                        .text_color(rgb(theme::muted_foreground()))
                        .child(format!("Wings {WINGS_VERSION}")),
                )
            });
        let (backdrop, panel) = ui::dialog("settings", "Settings", &dialog.focus, width, height);
        Some(
            backdrop
                // `calc(100%-4rem)`: 32px clear of each edge.
                .p(px(32.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_settings(window, cx)),
                )
                .child(ui::dialog_panel(
                    panel
                        .max_w_full()
                        .max_h_full()
                        .trap_tab(&dialog.focus)
                        // An open select takes the arrow keys, letters and Enter, before a field in the dialog.
                        .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                            if this.select_key(event, cx) {
                                cx.stop_propagation();
                            }
                        }))
                        .on_escape(cx.listener(|this, _: &KeyDownEvent, window, cx| {
                            // The first Escape closes an open select or Plugins' menu, the next the dialog.
                            if this.manage.menu.take().is_some() {
                            } else {
                                match this.settings.as_mut().filter(|dialog| dialog.menu.is_some()) {
                                    Some(dialog) => dialog.menu = None,
                                    None => this.close_settings(window, cx),
                                }
                            }
                            cx.notify_workspace();
                        }))
                        .children(ui::spot(|| "settings-dialog".into()))
                        .child(sidebar)
                        .child(motion::arrive("settings-body", dialog.arrival(cx), content))
                        .child(
                            // Its own ground, so a card scrolled under it doesn't show its border through the X.
                            div().absolute().top(px(8.0)).right(px(8.0)).rounded(px(8.0)).bg(rgb(theme::palette().dialog)).child(
                                ui::icon_button(
                                    "close-settings",
                                    Icon::X,
                                    "Close settings",
                                    ButtonSize::Sm,
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| this.close_settings(window, cx),
                                )),
                            ),
                        ),
                ))
                .into_any_element(),
        )
    }

    /// The desktop sidebar's last row: Settings, with its shortcut, as its `SidebarNavRow`, muted until pointed at.
    /// While past sessions are indexed, its background fills as far as it is, a count shows beside the shortcut, and its
    /// tooltip says.
    pub(super) fn settings_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = super::sidebar::Look::Plain;
        let row = match self.indexing_fill() {
            Some((fill, tooltip)) => {
                let glyph = crate::icons::icon(Icon::Settings, 16.0, theme::muted_foreground());
                super::sidebar::nav_row_tipped("open-settings", glyph, "Settings", look, tooltip).child(fill)
            }
            None => super::sidebar::nav_row("open-settings", Icon::Settings, "Settings", look),
        };
        row.relative()
            .children(ui::spot(|| "open-settings".into()))
            .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx)))
            .children(self.indexing_count(cx))
            .child(super::sidebar::row_hint(
                shortcut_label(",", false),
                super::sidebar::Scale::of(cx),
            ))
            .into_any_element()
    }
}

impl SettingsDialog {
    /// When the body's section began to come in, while it does: the one that is shown now differs from the one the
    /// body last drew. None for the first draw, and once it has settled.
    fn arrival(&self, cx: &gpui::App) -> Option<std::time::Instant> {
        let key = match &self.section {
            Section::Plugin(settings) => format!("plugin:{}:{:?}", settings.plugin, settings.sub),
            other => other.label().to_owned(),
        };
        let now = cx.background_executor().now();
        let mut shown = self.shown.borrow_mut();
        match shown.as_deref() {
            Some(drawn) if drawn == key => {}
            Some(_) => {
                self.arrived.set(Some(now));
                *shown = Some(key);
            }
            None => *shown = Some(key),
        }
        self.arrived.get().filter(|at| now.saturating_duration_since(*at) < motion::RISE)
    }

    /// Its width and height now: its section's size, at most the window's less 32px on each side, as the desktop's
    /// `min(…, calc(100%-4rem))`. For `RESIZE` after the section changes between the two sizes it is on its way, as
    /// the desktop's transition interpolates those `min`s.
    fn size(&self, large: bool, window: &Window, cx: &gpui::App) -> (f32, f32) {
        let now = cx.background_executor().now();
        let to = if large { 1.0 } else { 0.0 };
        let transition = match self.large.get() {
            Some(transition) if transition.target() == to => transition,
            Some(transition) => transition.retarget(to, RESIZE, EASE_OUT, now),
            None => motion::Transition::at(to, now),
        };
        self.large.set(Some(transition));
        let mut share = transition.value(now);
        if (share - to).abs() < 1e-4 {
            share = to;
        } else {
            window.request_animation_frame();
        }
        let room = window.viewport_size();
        let side = |small: f32, big: f32, room: Pixels| {
            let (small, big) = (
                small.min(room.as_f32() - 64.0),
                big.min(room.as_f32() - 64.0),
            );
            small + (big - small) * share
        };
        (
            side(SIZE.0, LARGE_SIZE.0, room.width),
            side(SIZE.1, LARGE_SIZE.1, room.height),
        )
    }
}

/// A row of the section list.
fn nav_item(
    id: SharedString,
    label: impl Into<SharedString>,
    glyph: impl IntoElement,
    selected: bool,
    compact: bool,
) -> gpui::Stateful<gpui::Div> {
    let label = label.into();
    div()
        .id(id)
        .role(Role::Tab)
        .aria_label(label.clone())
        .aria_selected(selected)
        .h(px(32.0))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(8.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(rgba(0))
        .cursor_pointer()
        .text_size(px(13.0))
        .font_weight(FontWeight::MEDIUM)
        // Muted with a faint fill when pointed at; the chosen page is a raised row.
        .when(selected, |item| {
            ui::material::raised(item).text_color(rgb(theme::foreground()))
        })
        .when(!selected, |item| {
            item.text_color(rgb(theme::muted_foreground()))
                .hover(|style| crate::ui::material::hovered(style).text_color(rgb(theme::foreground())))
        })
        .child(glyph)
        .children(ui::spot(|| format!("settings-nav:{label}")))
        .relative()
        // Only the icon in a narrow window, named by a tooltip.
        .when(compact, |item| {
            item.justify_center().px(px(0.0)).tooltip(ui::tooltip(label.clone(), None))
        })
        .when(!compact, |item| {
            item.child(div().min_w_0().truncate().child(label))
        })
}

/// `10,000`, as the desktop writes line counts.
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[cfg(all(test, feature = "test-support"))]
mod motion_tests {
    use std::time::Duration;

    use gpui::{TestApp, TestAppWindow};

    use super::*;
    use crate::workspace::tests::open_config;

    /// Lets `ms` pass, with the frame that comes after it.
    fn pass(app: &TestApp, window: &mut TestAppWindow<Workspace>, ms: u64) {
        app.advance_clock(Duration::from_millis(ms));
        app.run_until_parked();
        window.update(|_, window, cx| {
            window.simulate_next_frame(cx);
        });
        app.run_until_parked();
        window.draw();
    }

    fn open_on_general() -> (TestApp, TestAppWindow<Workspace>) {
        let (app, mut window) = open_config(|_| {});
        pass(&app, &mut window, 500);
        window.update(|w, window, cx| w.open_settings(window, cx));
        window.draw();
        pass(&app, &mut window, 500);
        (app, window)
    }

    fn body() -> Option<(f32, f32)> {
        motion::noted("arrive:settings-body")
    }

    /// Settings opens on its section as it is: it is the dialog that comes in, and the body doesn't rise.
    #[test]
    fn settings_opened_fresh_shows_its_body_as_it_is() {
        let (app, mut window) = open_config(|_| {});
        pass(&app, &mut window, 500);
        motion::forget_noted();
        window.update(|w, window, cx| w.open_settings(window, cx));
        window.draw();
        assert_eq!(body(), Some((1.0, 0.0)));
        pass(&app, &mut window, 40);
        assert_eq!(body(), Some((1.0, 0.0)));
    }

    /// Switching to another section rises the new one in, once; the dialog drawing again without a switch does nothing.
    #[test]
    fn a_section_switch_rises_the_new_section_in() {
        let (app, mut window) = open_on_general();
        motion::forget_noted();
        window.update(|w, _, cx| w.set_settings_section(Section::Appearance, cx));
        window.draw();
        let (opacity, offset) = body().expect("the body is drawn");
        assert!(opacity < 0.05 && offset > 7.0, "it starts clear and below its place: {opacity} {offset}");
        pass(&app, &mut window, 60);
        let (opacity, offset) = body().unwrap();
        assert!(opacity > 0.2 && opacity < 0.98 && offset > 0.0 && offset < 7.0, "partway: {opacity} {offset}");
        for _ in 0..8 {
            pass(&app, &mut window, 40);
        }
        assert_eq!(body(), Some((1.0, 0.0)), "in its place");
        // The same section drawn again isn't a switch.
        window.update(|w, _, cx| w.set_settings_section(Section::Appearance, cx));
        window.draw();
        assert_eq!(body(), Some((1.0, 0.0)));
    }

    /// Under Reduce motion the new section only fades.
    #[test]
    fn under_reduce_motion_a_section_only_fades_in() {
        let (mut app, mut window) = open_on_general();
        app.update(|cx| cx.set_reduce_motion(true));
        motion::forget_noted();
        window.update(|w, _, cx| w.set_settings_section(Section::Text, cx));
        window.draw();
        pass(&app, &mut window, 60);
        let (opacity, offset) = body().unwrap();
        assert!(opacity > 0.2 && opacity < 0.98 && offset == 0.0, "{opacity} {offset}");
    }
}
