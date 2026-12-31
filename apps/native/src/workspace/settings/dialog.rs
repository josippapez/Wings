//! The dialog's frame: the section list, the body and its motion, and the sidebar's Settings row.

use gpui::{
    AnyElement, FontWeight, KeyDownEvent, MouseButton, Pixels, Role, SharedString, StyleRefinement, Window, div,
    prelude::*, px, rgb,
};

use crate::{
    icons::{Icon, icon, plugin_glyph},
    installed::WINGS_VERSION,
    theme::{self, rgba},
    ui::{self, ButtonSize, behaviors::{EscapeExt, TrapTabExt}, motion},
    workspace::{HAIRLINE, NotifyWorkspace, Workspace, shortcut_label},
};

use super::{RESIZE, Section, SettingsDialog};

/// The desktop dialog's sizes: `w-[min(820px,calc(100%-4rem))] h-[min(600px,…)]`, and 1100 x 760 for Plugins, whose
/// page is a list that opens a plugin's own page, with an info column beside it when there is room. A plugin's own
/// settings page keeps the smaller one, as there. Below `COMPACT_BELOW` window points wide the section list shrinks to
/// its icons, so a plugin's name and description keep their room.
const SIZE: (f32, f32) = (820.0, 600.0);
const LARGE_SIZE: (f32, f32) = (1100.0, 760.0);
const COMPACT_BELOW: f32 = 800.0;
const NAV_WIDTH: f32 = 208.0;
const NAV_COMPACT_WIDTH: f32 = 56.0;
const EASE_OUT: (f32, f32, f32, f32) = (0.0, 0.0, 0.2, 1.0);

impl Workspace {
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
            Section::Environments => self.environments_cards(cx),
            Section::Tools => self.tools_cards(cx),
            Section::Notifications => self.notification_cards(cx),
            Section::Experimental => self.experimental_cards(cx),
            Section::Plugins | Section::Plugin(_) => Vec::new(),
        }
    }

    pub(in crate::workspace) fn settings_dialog(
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
    pub(in crate::workspace) fn settings_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = crate::workspace::sidebar::Look::Plain;
        let row = match self.indexing_fill() {
            Some((fill, tooltip)) => {
                let glyph = crate::icons::icon(Icon::Settings, 16.0, theme::muted_foreground());
                crate::workspace::sidebar::nav_row_tipped("open-settings", glyph, "Settings", look, tooltip).child(fill)
            }
            None => crate::workspace::sidebar::nav_row("open-settings", Icon::Settings, "Settings", look),
        };
        row.relative()
            .children(ui::spot(|| "open-settings".into()))
            .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx)))
            .children(self.indexing_count(cx))
            .child(crate::workspace::sidebar::row_hint(
                shortcut_label(",", false),
                crate::workspace::sidebar::Scale::of(cx),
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
