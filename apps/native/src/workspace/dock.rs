//! The plugin line: above the sidebar's footer, "Plugins" at the left and the
//! pinned plugins' icons at the right, each with a dot in its status's tone and, while you point at or focus it, a card
//! of what the plugin said (`setDockStatus`). "Plugins" opens a list of every plugin that has a status, to pin and unpin
//! them. With the sidebar hidden, the title bar says how many plugins need you.
//!
//! Everything here draws in the sidebar piece (and the title bar's count): a status that arrives, the pointer on an icon
//! and the list opening notify those and nothing else, and a status that is the one already held notifies nothing.

use std::{collections::HashMap, time::Duration};

use gpui::{
    AnyElement, Context, FocusHandle, FontWeight, HoverListenerMode, MouseButton, Role, ScrollHandle, SharedString, Subscription,
    Task, Transformation, Window, div, point, prelude::*, px, radians, rgb,
};

use crate::{
    agents::AgentState,
    icons::{Icon, icon, plugin_glyph},
    installed::Installed,
    page::plugin::ui::{DockStatus, Tone},
    theme::{self, rgba},
    ui::{
        self,
        behaviors::{Align, Side, popup_on_parent},
    },
};

use super::{Active, Workspace, parts::Piece};

/// How long a card stays after the pointer leaves the icon and the card, so it can cross the gap between them.
const CLOSE_DELAY: Duration = Duration::from_millis(150);
/// How many plugins the line shows until the user has pinned or unpinned one.
const DEFAULT_PINS: usize = 4;
const LINE_HEIGHT: f32 = 36.0;
const CHIP: f32 = 30.0;
/// The most the Plugins list takes before it scrolls.
const LIST_MAX: f32 = 300.0;

/// What each plugin said, by plugin and then project (none for every project), and the line's own state.
#[derive(Default)]
pub(super) struct Dock {
    /// The Plugins list's scroll, which says whether it runs on past either end.
    list_scroll: ScrollHandle,
    statuses: HashMap<String, PluginStatus>,
    /// The Plugins list is open.
    pub(super) open: bool,
    /// The plugin whose card the pointer brought up, and whether the pointer is on its icon and on its card.
    hovered: Option<String>,
    over: [bool; 2],
    /// The plugin whose icon has the keyboard.
    focused: Option<String>,
    focus: HashMap<String, (FocusHandle, [Subscription; 2])>,
    close: Option<Task<()>>,
    /// The card's button that waits for the plugin, as plugin and action, and the error the last one ended with.
    pending: Option<(String, String)>,
    pub(super) error: Option<(String, String)>,
}

#[derive(Default)]
struct PluginStatus {
    global: Option<DockStatus>,
    projects: HashMap<String, DockStatus>,
}

impl Dock {
    /// Keeps `status` as the plugin's for `project` (none: for every project), or takes it away. False when that is what
    /// was held already.
    pub(super) fn set(&mut self, plugin: &str, project: Option<&str>, status: Option<DockStatus>) -> bool {
        let held = self.statuses.entry(plugin.to_owned()).or_default();
        match project {
            None => std::mem::replace(&mut held.global, status.clone()) != status,
            Some(project) => match status {
                Some(status) => held.projects.insert(project.to_owned(), status.clone()).as_ref() != Some(&status),
                None => held.projects.remove(project).is_some(),
            },
        }
    }

    pub(super) fn get(&self, plugin: &str, project: Option<&str>) -> Option<&DockStatus> {
        let held = self.statuses.get(plugin)?;
        match project {
            Some(project) => held.projects.get(project),
            None => held.global.as_ref(),
        }
    }

    /// Drops what a plugin that stopped said and showed.
    pub(super) fn forget(&mut self, plugin: &str) {
        self.statuses.remove(plugin);
        self.focus.remove(plugin);
        for held in [&mut self.hovered, &mut self.focused] {
            if held.as_deref() == Some(plugin) {
                *held = None;
            }
        }
        if self.pending.as_ref().is_some_and(|(owner, _)| owner == plugin) {
            self.pending = None;
        }
        if self.error.as_ref().is_some_and(|(owner, _)| owner == plugin) {
            self.error = None;
        }
    }

    /// The plugin whose card shows.
    pub(super) fn card(&self) -> Option<&str> {
        self.hovered.as_deref().or(self.focused.as_deref())
    }
}

/// A plugin's status for the project on screen.
pub(super) struct Shown<'a> {
    pub(super) installed: &'a Installed,
    pub(super) status: &'a DockStatus,
    /// It is the status for the project on screen, not the plugin's for every project.
    pub(super) scoped: bool,
}

/// The status of a plugin that never sent one: listed and pinnable, with nothing beside its name and no card.
static NO_STATUS: DockStatus = DockStatus { value: None, tone: None, detail: None, working: false, rows: Vec::new(), actions: Vec::new() };

/// Where a click on the plugin's icon or row goes.
enum Main {
    View(String),
    Sidebar(String),
}

fn tone_color(tone: Tone) -> Option<u32> {
    let palette = theme::palette();
    match tone {
        Tone::Info => Some(palette.info),
        Tone::Success => Some(palette.done),
        Tone::Warning => Some(palette.working),
        Tone::Danger => Some(palette.danger),
        _ => None,
    }
}

/// How long ago `since` (epoch ms) was, as a card counts it: "12s", "3m 4s", "1h 5m".
pub(super) fn since_text(since: i64, now: i64) -> String {
    let seconds = (now - since).max(0) / 1000;
    match seconds {
        ..60 => format!("{seconds}s"),
        ..3600 => format!("{}m {}s", seconds / 60, seconds % 60),
        _ => format!("{}h {}m", seconds / 3600, seconds / 60 % 60),
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_millis() as i64)
}

/// "1 needs you", "2 need you".
pub(super) fn alert_text(count: usize) -> String {
    if count == 1 { "1 needs you".to_owned() } else { format!("{count} need you") }
}

/// Below this window width the title bar's alert is its dot and count: with the words, the row left a page's head no
/// room for its title at 640 points.
const ALERT_SHORT_BELOW: f32 = 800.0;

/// What the title bar's alert reads in a window `width` points wide.
pub(super) fn alert_shown(count: usize, width: f32) -> String {
    if width < ALERT_SHORT_BELOW { count.to_string() } else { alert_text(count) }
}

/// Whether a tone needs the person: it is coloured in the card and the list, and counts in the title bar.
fn alerts(tone: Option<Tone>) -> bool {
    matches!(tone, Some(Tone::Warning | Tone::Danger))
}

impl Workspace {
    fn dock_on(&self) -> bool {
        !self.welcome
    }

    /// Each running plugin's status for the project on screen: its own for the project if it sent one, else the one for
    /// every project. In the order the plugins run.
    pub(super) fn dock_shown(&self) -> Vec<Shown<'_>> {
        let project = self.project_key();
        let dock = &self.plugin_ui.dock;
        self.plugins
            .iter()
            .filter_map(|installed| {
                match dock.get(&installed.id, Some(&project)) {
                    Some(status) => Some(Shown { installed, status, scoped: true }),
                    None => dock.get(&installed.id, None).map(|status| Shown { installed, status, scoped: false }),
                }
            })
            .collect()
    }

    /// What the Plugins list and the pins hold: the plugins with a status, then every other running plugin with a page to
    /// open, so a plugin that never sends a status (Sprint board) can still be pinned.
    pub(super) fn dock_listed(&self) -> Vec<Shown<'_>> {
        let mut listed = self.dock_shown();
        let quiet: Vec<&Installed> = self.plugins.iter().filter(|installed| Self::dock_main(installed).is_some() && !listed.iter().any(|shown| shown.installed.id == installed.id)).collect();
        listed.extend(quiet.into_iter().map(|installed| Shown { installed, status: &NO_STATUS, scoped: false }));
        listed
    }

    /// The plugins that need you now, as name and what is wrong, for the title bar while the sidebar is hidden.
    pub(super) fn dock_alerts(&self) -> Vec<(String, String)> {
        if !self.dock_on() {
            return Vec::new();
        }
        self.dock_shown()
            .into_iter()
            .filter(|shown| alerts(shown.status.tone))
            .map(|shown| {
                let detail = shown.status.detail.clone().or_else(|| shown.status.value.clone()).unwrap_or_default();
                (shown.installed.name.clone(), detail)
            })
            .collect()
    }

    /// The pinned plugin ids as the user last left them, or the ones that show until then: the first four with a
    /// status, the ones for this project first.
    fn dock_pin_ids(&self, shown: &[Shown<'_>]) -> Vec<String> {
        match &self.prefs.dock_pins {
            Some(pins) => pins.clone(),
            None => shown
                .iter()
                .filter(|shown| shown.scoped)
                .chain(shown.iter().filter(|shown| !shown.scoped))
                .take(DEFAULT_PINS)
                .map(|shown| shown.installed.id.clone())
                .collect(),
        }
    }

    /// Pins the plugin, or unpins it. The whole list is saved from then on.
    pub(super) fn toggle_dock_pin(&mut self, plugin: &str, cx: &mut Context<Self>) {
        let mut pins = self.dock_pin_ids(&self.dock_shown());
        match pins.iter().position(|pin| pin == plugin) {
            Some(at) => {
                pins.remove(at);
            }
            None => pins.push(plugin.to_owned()),
        }
        self.prefs.dock_pins = Some(pins);
        self.save(cx);
        self.notify_pieces(&[Piece::Sidebar], cx);
    }

    /// The page a click on the plugin's icon opens: its first view that opens as a tab, else its first sidebar.
    fn dock_main(installed: &Installed) -> Option<(Main, String)> {
        let contributes = &installed.plugin.manifest.contributes;
        let view = contributes
            .views
            .iter()
            .find(|view| view.opens.iter().any(|place| place == "tab") && installed.pages.iter().any(|page| page.id == view.id));
        if let Some(view) = view {
            return Some((Main::View(view.id.clone()), view.icon.clone()));
        }
        let sidebar = installed.sidebars.first()?;
        let named = contributes.sidebars.iter().find(|declared| declared.id == sidebar.id).map_or("", |declared| declared.icon.as_str());
        Some((Main::Sidebar(sidebar.id.clone()), named.to_owned()))
    }

    fn dock_glyph(installed: &Installed, size: f32, color: u32) -> AnyElement {
        let named = Self::dock_main(installed).map(|(_, icon)| icon).unwrap_or_default();
        plugin_glyph(&named, installed.plugin.icon_svg.as_deref(), size, color)
    }

    /// A click on a plugin's icon or row: shows its main page. False when it has none, and only the card shows.
    pub(super) fn dock_open(&mut self, plugin: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((main, _)) = self.plugins.iter().find(|installed| installed.id == plugin).and_then(Self::dock_main) else {
            return false;
        };
        let dock = &mut self.plugin_ui.dock;
        dock.hovered = None;
        dock.focused = None;
        dock.close = None;
        window.blur(cx);
        match main {
            Main::View(view) => {
                self.open_plugin_view(plugin, &view, None, window, cx);
            }
            Main::Sidebar(sidebar) => self.show_sidebar(plugin, &sidebar, cx),
        }
        self.notify_pieces(&[Piece::Sidebar], cx);
        true
    }

    /// The plugin's page is the tab on screen, or one of its sidebars is open on the right.
    fn dock_page_shown(&self, plugin: &str) -> bool {
        let tab = match self.shown.active {
            Active::Plugin(id) => self.shown.plugin_tabs.iter().any(|tab| tab.id == id && tab.plugin == plugin),
            _ => false,
        };
        tab || self.right.keys().iter().any(|(owner, _)| owner == plugin)
    }

    /// The Plugins button: the list opens or closes.
    pub(super) fn toggle_dock_list(&mut self, cx: &mut Context<Self>) {
        self.plugin_ui.dock.open = !self.plugin_ui.dock.open;
        // The list rises in as it opens and fades as it closes, as the sidebar's other disclosures do.
        self.flip_disclosure("plugins", self.plugin_ui.dock.open, cx);
        self.notify_pieces(&[Piece::Sidebar], cx);
    }

    /// The pointer came onto (`over`) or left the icon of `plugin`, or its card (`card`). The card shows at once and goes
    /// `CLOSE_DELAY` after the pointer has left both.
    pub(super) fn dock_hover(&mut self, plugin: String, card: bool, over: bool, cx: &mut Context<Self>) {
        let dock = &mut self.plugin_ui.dock;
        let before = dock.card().map(str::to_owned);
        if over && dock.hovered.as_deref() != Some(&plugin) {
            dock.hovered = Some(plugin.clone());
            dock.over = [false; 2];
            dock.error = dock.error.take().filter(|(owner, _)| *owner == plugin);
        }
        if dock.hovered.as_deref() == Some(&plugin) {
            dock.over[card as usize] = over;
            if dock.over.contains(&true) {
                dock.close = None;
            } else {
                dock.close = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(CLOSE_DELAY).await;
                    let _ = this.update(cx, |this, cx| {
                        let dock = &mut this.plugin_ui.dock;
                        if !dock.over.contains(&true) && dock.hovered.take().is_some() {
                            this.notify_pieces(&[Piece::Sidebar], cx);
                        }
                    });
                }));
            }
        }
        if self.plugin_ui.dock.card().map(str::to_owned) != before {
            self.notify_pieces(&[Piece::Sidebar], cx);
        }
    }

    /// The keyboard came to or left the icon of `plugin`.
    fn dock_focused(&mut self, plugin: &str, on: bool, cx: &mut Context<Self>) {
        let dock = &mut self.plugin_ui.dock;
        let before = dock.card().map(str::to_owned);
        if on {
            dock.focused = Some(plugin.to_owned());
        } else if dock.focused.as_deref() == Some(plugin) {
            dock.focused = None;
        }
        if self.plugin_ui.dock.card().map(str::to_owned) != before {
            self.notify_pieces(&[Piece::Sidebar], cx);
        }
    }

    /// Makes the icon of `plugin` something the keyboard can reach, once it has a status.
    pub(super) fn dock_track_focus(&mut self, plugin: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.plugin_ui.dock.focus.contains_key(plugin) {
            return;
        }
        let handle = cx.focus_handle().tab_stop(true);
        let (on, off) = (plugin.to_owned(), plugin.to_owned());
        let subscriptions = [
            cx.on_focus_in(&handle, window, move |this, _, cx| this.dock_focused(&on, true, cx)),
            cx.on_focus_out(&handle, window, move |this, _, _, cx| this.dock_focused(&off, false, cx)),
        ];
        self.plugin_ui.dock.focus.insert(plugin.to_owned(), (handle, subscriptions));
    }

    /// A click on a button of the plugin's card: its main hears `{ source: "dock", projectId, actionId }`, and the card
    /// shows the button busy until it has answered, or the error it ended with.
    pub(super) fn run_dock_action(&mut self, plugin: String, action: String, cx: &mut Context<Self>) {
        let Some(host) = self.plugins.iter().find(|installed| installed.id == plugin).map(|installed| installed.host.clone()) else {
            return;
        };
        let project = self.dock_shown().iter().find(|shown| shown.installed.id == plugin).and_then(|shown| shown.scoped.then(|| self.project_key()));
        let dock = &mut self.plugin_ui.dock;
        dock.pending = Some((plugin.clone(), action.clone()));
        dock.error = None;
        self.notify_pieces(&[Piece::Sidebar], cx);
        let (answer, answered) = async_channel::bounded(1);
        host.send_dock_action(project.as_deref(), &action, move |result| {
            let _ = answer.try_send(result);
        });
        cx.spawn(async move |this, cx| {
            let Ok(result) = answered.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let dock = &mut this.plugin_ui.dock;
                if dock.pending.as_ref().is_some_and(|(owner, id)| *owner == plugin && *id == action) {
                    dock.pending = None;
                    dock.error = result.err().map(|error| (plugin, error));
                }
                this.notify_pieces(&[Piece::Sidebar], cx);
            });
        })
        .detach();
    }

    /// The plugin line, above the sidebar's footer. None on the welcome page.
    pub(super) fn dock_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.dock_on() {
            return None;
        }
        let shown = self.dock_shown();
        let pins = self.dock_pin_ids(&shown);
        let listed = self.dock_listed();
        let width = (self.side.width - 16.0).max(0.0);
        let chips: Vec<AnyElement> = pins
            .iter()
            .filter_map(|pin| listed.iter().find(|shown| shown.installed.id == *pin))
            .map(|shown| self.dock_chip(shown, cx))
            .collect();
        let card = self.plugin_ui.dock.card().and_then(|plugin| shown.iter().find(|shown| shown.installed.id == plugin)).map(|shown| self.dock_card(shown, width, cx));
        let open = self.plugin_ui.dock.open;
        let now = cx.background_executor().now();
        let list = self.disclosure_body("plugins", open, 0.0, false, now, || vec![self.dock_list(&listed, &pins, cx)]);
        let toggle = div()
            .id("dock-toggle")
            .role(Role::Button)
            .aria_label("Plugins")
            .aria_expanded(open)
            .h(px(30.0))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .rounded(px(8.0))
            .cursor_pointer()
            // In the Chat view it reads as the nav rows do.
            .text_size(px(if self.view().paged() { 13.0 } else { 12.0 }))
            .when(self.view().paged(), |toggle| toggle.font_weight(gpui::FontWeight::MEDIUM))
            .text_color(rgb(theme::muted_foreground()))
            .hover(|style| ui::material::hovered(style).text_color(rgb(theme::foreground())))
            .focus_visible(|style| style.border_1().border_color(rgb(theme::foreground())))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| this.toggle_dock_list(cx)))
            .children(ui::spot(|| "dock-toggle".to_owned()))
            // Pointing up while the list is closed, as the list opens upward; down once it is open.
            .child(icon(Icon::ChevronDown, 12.0, theme::muted_foreground()).with_transformation(Transformation::rotate(radians(if open { 0.0 } else { std::f32::consts::PI }))))
            .child("Plugins");
        let row = div()
            .relative()
            .h(px(LINE_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .child(toggle)
            .child(div().flex_1())
            .children(chips)
            .children(card);
        Some(
            div()
                .id("dock-line")
                .flex_none()
                .mx(px(8.0))
                .mt(px(8.0))
                .pt(px(4.0))
                .border_t_1()
                .border_color(rgba(ui::HAIRLINE))
                .children(list)
                .child(row)
                .into_any_element(),
        )
    }

    fn dock_chip(&self, shown: &Shown<'_>, cx: &mut Context<Self>) -> AnyElement {
        let id = shown.installed.id.clone();
        let (click, hover) = (id.clone(), id.clone());
        let label = format!("{}: {}", shown.installed.name, shown.status.detail.clone().or_else(|| shown.status.value.clone()).unwrap_or_default());
        let dot = shown.status.tone.and_then(tone_color);
        let working = shown.status.working;
        let focus = self.plugin_ui.dock.focus.get(&id).map(|(handle, _)| handle.clone());
        let open = self.dock_page_shown(&id);
        let lit = open || self.plugin_ui.dock.card() == Some(id.as_str());
        // A plugin with no status has no card; its sidebar's popover page (Cyclops' timers) shows in its place, as it
        // does under the title bar button.
        let popover = std::ptr::eq(shown.status, &NO_STATUS).then(|| self.dock_popover_key(shown.installed)).flatten();
        let popover_card = popover.as_ref().and_then(|key| self.popover_card(key, cx));
        div()
            .id(SharedString::from(format!("dock-chip-{id}")))
            .role(Role::Button)
            .aria_label(label)
            .relative()
            .size(px(CHIP))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.0))
            .cursor_pointer()
            .text_color(rgb(if lit { theme::foreground() } else { theme::muted_foreground() }))
            .when(lit, ui::material::row_selected)
            .hover(|style| ui::material::hovered(style).text_color(rgb(theme::foreground())))
            .focus_visible(|style| style.border_1().border_color(rgb(theme::foreground())))
            .when_some(focus, |chip, focus| chip.track_focus(&focus))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_hover(cx.listener(move |this, over: &bool, window, cx| {
                this.dock_hover(hover.clone(), false, *over, cx);
                if let Some(key) = popover.clone() {
                    this.hover_popover(key, false, *over, window, cx);
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.dock_open(&click, window, cx);
            }))
            .children(popover_card)
            .children(ui::spot({
                let id = id.clone();
                move || format!("dock-chip:{id}")
            }))
            .children(open.then(|| ui::spot({
                let id = id.clone();
                move || format!("dock-chip-lit:{id}")
            })).flatten())
            .child(Self::dock_glyph(shown.installed, 16.0, if lit { theme::foreground() } else { theme::muted_foreground() }))
            // Something runs: the agents' spinner, turning in the window's layer (`moving-parts`), in place of the dot. Both sit
            // in the chip's corner, round one centre, clear of the glyph.
            .children(if working {
                Some(div().absolute().top_0().right_0().size(px(8.0)).child(ui::spinner_slot(format!("dock-chip-{id}"))))
            } else {
                dot.map(|color| div().absolute().top(px(1.0)).right(px(1.0)).child(ui::dot(color)))
            })
            .into_any_element()
    }

    /// The sidebar of the plugin whose popover page its chip shows while you point at it, if it declares one that has a
    /// native build.
    fn dock_popover_key(&self, installed: &Installed) -> Option<(String, String)> {
        let declared = installed.plugin.manifest.contributes.sidebars.iter().find(|declared| declared.popover.is_some())?;
        let key = (installed.id.clone(), declared.id.clone());
        (!self.plugin_ui.popover.missing.contains(&key)).then_some(key)
    }

    /// What the plugin said, over the line.
    fn dock_card(&self, shown: &Shown<'_>, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let (id, status) = (shown.installed.id.clone(), shown.status);
        let dock = &self.plugin_ui.dock;
        let busy = dock.pending.is_some();
        let where_ = if shown.scoped {
            self.projects.iter().find(|project| project.path == self.config.project).map_or_else(
                || self.config.project.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
                |project| project.name.clone(),
            )
        } else {
            "All projects".to_owned()
        };
        let detail_color = match status.tone {
            Some(tone @ (Tone::Warning | Tone::Danger)) => tone_color(tone).unwrap_or(theme::muted_foreground()),
            _ => theme::muted_foreground(),
        };
        let hover = id.clone();
        let buttons: Vec<AnyElement> = status
            .actions
            .iter()
            .map(|action| {
                let (owner, action_id) = (id.clone(), action.id.clone());
                let waiting = dock.pending.as_ref().is_some_and(|(plugin, pending)| *plugin == id && *pending == action.id);
                let label = SharedString::from(action.label.clone());
                let button = div()
                    .id(SharedString::from(format!("dock-action-{id}-{}", action.id)))
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .h(px(26.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(10.0))
                    .rounded(px(7.0))
                    .text_size(px(12.5))
                    .border_1()
                    .whitespace_nowrap()
                    .when(action.primary, |button| button.bg(rgb(theme::foreground())).text_color(rgb(theme::on_foreground())).border_color(rgba(0)))
                    .when(!action.primary, |button| {
                        button.border_color(rgba(ui::HAIRLINE)).text_color(rgb(theme::foreground())).hover(|style| ui::material::hovered(style))
                    })
                    .when(busy, |button| button.opacity(0.5))
                    .when(!busy, |button| {
                        button.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.run_dock_action(owner.clone(), action_id.clone(), cx)))
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(ui::spot({
                        let (id, action) = (id.clone(), action.id.clone());
                        move || format!("dock-action:{id}:{action}")
                    }))
                    .when(waiting, |button| button.child("… "))
                    .child(label);
                button.into_any_element()
            })
            .collect();
        let error = dock.error.as_ref().filter(|(plugin, _)| *plugin == id).map(|(_, error)| error.clone());
        let card = div()
            .id(SharedString::from(format!("dock-card-{id}")))
            .role(Role::Dialog)
            .aria_label(shown.installed.name.clone())
            .w(px(width))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .pt(px(12.0))
            .px(px(12.0))
            .pb(px(10.0))
            .rounded(px(12.0))
            .bg(rgb(theme::dialog()))
            .border_1()
            .border_color(rgba(ui::HAIRLINE))
            .shadow(vec![gpui::BoxShadow {
                color: gpui::hsla(0.0, 0.0, 0.0, 0.4),
                offset: point(px(0.0), px(8.0)),
                blur_radius: px(24.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            .text_size(px(12.5))
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_hover(cx.listener(move |this, over: &bool, _, cx| this.dock_hover(hover.clone(), true, *over, cx)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(ui::spot({
                let id = id.clone();
                move || format!("dock-card:{id}")
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .child(Self::dock_glyph(shown.installed, 14.0, theme::foreground()))
                    .child(div().min_w_0().flex_1().truncate().child(shown.installed.name.clone()))
                    .children(status.working.then(|| ui::popup_status_dot_slot(AgentState::Working, format!("dock-card-{id}"))))
                    .child(div().flex_none().max_w(px(width * 0.5)).truncate().font_weight(FontWeight::NORMAL).text_size(px(12.0)).text_color(rgb(theme::muted_foreground())).child(where_)),
            )
            .children(status.detail.clone().map(|detail| div().mb(px(2.0)).text_color(rgb(detail_color)).child(detail)))
            .children(status.rows.iter().enumerate().map(|(at, row)| {
                let tone = row.tone.and_then(tone_color).unwrap_or(theme::muted_foreground());
                let since = row.since.map(|since| {
                    let said = move || -> SharedString { since_text(since, now_ms()).into() };
                    div()
                        .relative()
                        .flex_none()
                        .min_w(px(40.0))
                        .text_right()
                        .text_color(rgb(theme::muted_foreground()))
                        .child(div().text_color(gpui::transparent_black()).child(said()))
                        .child(ui::popup_count_slot(format!("dock-since-{id}-{at}"), said))
                });
                div()
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .border_t_1()
                    .border_color(rgba(ui::HAIRLINE))
                    .children(row.working.then(|| ui::popup_status_dot_slot(AgentState::Working, format!("dock-row-working-{id}-{at}"))))
                    .child(div().min_w_0().flex_1().truncate().text_color(rgb(theme::muted_foreground())).child(row.label.clone()))
                    .child(div().min_w_0().max_w(px(width * 0.5)).truncate().text_color(rgb(tone)).child(row.value.clone()))
                    .children(since)
            }))
            .children((!buttons.is_empty()).then(|| div().flex().gap(px(6.0)).pt(px(6.0)).children(buttons)))
            .children(error.map(|error| div().text_size(px(12.0)).text_color(rgb(theme::blocked())).child(error)));
        popup_on_parent(ui::cover(card)).side(Side::Top).align(Align::Start).side_offset(6.0).priority(1).layer()
    }

    /// The Plugins list: the plugins that have a status, those for every project and those for this one, to pin.
    fn dock_list(&self, shown: &[Shown<'_>], pins: &[String], cx: &mut Context<Self>) -> AnyElement {
        let mut group = |title: &'static str, scoped: bool| {
            let rows: Vec<AnyElement> = shown.iter().filter(|shown| shown.scoped == scoped).map(|shown| self.dock_list_row(shown, pins, cx)).collect();
            (!rows.is_empty()).then(|| {
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(26.0))
                            .flex()
                            .items_center()
                            .px(px(10.0))
                            .mt(px(8.0))
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::muted_foreground()))
                            .child(title),
                    )
                    .children(rows)
            })
        };
        let groups = [group("All projects", false), group("This project", true)];
        let empty = groups.iter().all(Option::is_none);
        let list = div()
            .id("dock-list")
            .role(Role::List)
            .max_h(px(LIST_MAX))
            .flex()
            .flex_col()
            .pb(px(6.0))
            .overflow_y_scroll()
            .track_scroll(&self.plugin_ui.dock.list_scroll)
            .children(groups.into_iter().flatten())
            .when(empty, |list| {
                list.child(div().px(px(10.0)).py(px(8.0)).text_size(px(12.0)).text_color(rgb(theme::muted_foreground())).child("No plugin has anything to show yet."))
            });
        ui::scroll_fade(list, &self.plugin_ui.dock.list_scroll, theme::glass(), "dock-list").into_any_element()
    }

    fn dock_list_row(&self, shown: &Shown<'_>, pins: &[String], cx: &mut Context<Self>) -> AnyElement {
        let id = shown.installed.id.clone();
        let (open, pin) = (id.clone(), id.clone());
        let name = shown.installed.name.clone();
        let pinned = pins.contains(&id);
        let shown_now = self.dock_page_shown(&id);
        let tone = shown.status.tone;
        let value = shown.status.value.clone().unwrap_or_default();
        let needs = alerts(tone);
        let working = shown.status.working;
        let dot = tone.filter(|_| !needs).and_then(tone_color);
        let value_color = if needs { tone.and_then(tone_color).unwrap_or(theme::muted_foreground()) } else { theme::muted_foreground() };
        let group = SharedString::from(format!("dock-row-{id}"));
        let label = if pinned { format!("Unpin {name}") } else { format!("Pin {name}") };
        div()
            .id(SharedString::from(format!("dock-row-{id}")))
            .group(group.clone())
            .h(px(30.0))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.0))
            .pl(px(10.0))
            .pr(px(4.0))
            .rounded(px(8.0))
            .text_size(px(13.0))
            .text_color(rgb(if shown_now { theme::foreground() } else { theme::muted_foreground() }))
            .when(shown_now, ui::material::row_selected)
            .hover(|style| ui::material::hovered(style).text_color(rgb(theme::foreground())))
            .child(
                div()
                    .id(SharedString::from(format!("dock-open-{id}")))
                    .role(Role::Button)
                    .aria_label(format!("{name}: {value}"))
                    .min_w_0()
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.dock_open(&open, window, cx);
                    }))
                    .children(ui::spot({
                        let id = id.clone();
                        move || format!("dock-row:{id}")
                    }))
                    .child(Self::dock_glyph(shown.installed, 16.0, theme::muted_foreground()))
                    .child(div().min_w_0().flex_1().truncate().child(name))
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .max_w(px(110.0))
                            .text_size(px(12.0))
                            .text_color(rgb(value_color))
                            .children(if working {
                                Some(ui::status_dot_slot(AgentState::Working, format!("dock-list-{id}")))
                            } else {
                                dot.map(|color| ui::dot(color).into_any_element())
                            })
                            .child(div().truncate().child(value)),
                    ),
            )
            .child(
                div()
                    .id(SharedString::from(format!("dock-pin-{id}")))
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .aria_toggled(if pinned { gpui::Toggled::True } else { gpui::Toggled::False })
                    .size(px(24.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .opacity(if pinned { 1.0 } else { 0.4 })
                    .group_hover(group, |style| style.opacity(1.0))
                    .hover(|style| ui::material::hovered(style))
                    .focus_visible(|style| style.opacity(1.0).border_1().border_color(rgb(theme::foreground())))
                    .tooltip(ui::tooltip(label, None))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_dock_pin(&pin, cx)))
                    .children(ui::spot({
                        let id = id.clone();
                        move || format!("dock-pin:{id}")
                    }))
                    .child(icon(Icon::Pin, 14.0, if pinned { theme::foreground() } else { theme::muted_foreground() })),
            )
            .into_any_element()
    }

    /// "2 need you", by the view switch while the sidebar is hidden. None when nothing needs you.
    pub(super) fn dock_alert(&self, window: &Window) -> Option<AnyElement> {
        if !self.dock_on() || self.docked() {
            return None;
        }
        let alerts = self.dock_alerts();
        if alerts.is_empty() {
            return None;
        }
        let title: SharedString = alerts.iter().map(|(name, detail)| format!("{name}: {detail}")).collect::<Vec<_>>().join("\n").into();
        let text = alert_shown(alerts.len(), window.viewport_size().width.as_f32());
        Some(
            div()
                .id("dock-alert")
                .role(Role::Status)
                .aria_label(alert_text(alerts.len()))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.0))
                .ml(px(4.0))
                .text_size(px(12.0))
                .text_color(rgb(theme::blocked()))
                .whitespace_nowrap()
                .tooltip(ui::tooltip(title, None))
                .children(ui::spot(|| "dock-alert".to_owned()))
                .child(ui::dot(theme::blocked()))
                .child(text)
                .into_any_element(),
        )
    }

    /// How much room `dock_alert` takes in the title bar, for the project bar that starts after it.
    pub(super) fn dock_alert_width(&self, window: &Window) -> f32 {
        if !self.dock_on() || self.docked() {
            return 0.0;
        }
        let count = self.dock_alerts().len();
        if count == 0 { 0.0 } else { 4.0 + 12.0 + 6.5 * alert_shown(count, window.viewport_size().width.as_f32()).len() as f32 }
    }
}
