//! The project bar's plugin buttons, the pins that keep them in the bar and the menu for the rest.

use super::{
    LabelTip, button_with_title, count_badge, count_of, sidebar_glyph, title_text, titled, tone_dot,
};
use crate::workspace::{NotifyWorkspace, Workspace};
use crate::{
    icons::{Icon, plugin_glyph},
    installed::Installed,
    theme,
    ui::{self, ButtonSize, motion},
};
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, HoverListenerMode, IntoElement, MouseButton, MouseDownEvent, Role,
    SharedString, Window, div, prelude::*, px, rgb,
};

/// The desktop's `INLINE_BUTTONS`: plugin buttons that show before the rest move into a menu. Pinned ones always show,
/// and take these places first.
const INLINE_BUTTONS: usize = 3;

impl Workspace {
    /// Shows a page of a plugin: its sidebar in the panel on the right, or its view as a tab, as a status strip's click
    /// does on the desktop (`openStatusTarget`).
    pub(in crate::workspace) fn open_plugin_page(
        &mut self,
        plugin: &str,
        page: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_sidebar = self
            .plugins
            .iter()
            .filter(|installed| installed.id == plugin)
            .any(|installed| installed.sidebars.iter().any(|sidebar| sidebar.id == page));
        if is_sidebar {
            self.show_sidebar(plugin, page, cx);
        } else {
            self.open_plugin_view(plugin, page, None, window, cx);
        }
    }

    /// The plugins' bar buttons, as the desktop's `pagesOf`: each plugin's sidebars, then its pages with a button that
    /// open as a tab or a window (the places a native page can open from here).
    fn bar_buttons(&self) -> Vec<BarButton<'_>> {
        self
            .plugins
            .iter()
            .flat_map(|installed| {
                let contributes = &installed.plugin.manifest.contributes;
                let sidebars = installed
                    .sidebars
                    .iter()
                    .filter(|sidebar| {
                        !contributes
                            .sidebars
                            .iter()
                            .any(|declared| declared.id == sidebar.id && !declared.button)
                    })
                    .map(move |sidebar| BarButton {
                    installed,
                    id: sidebar.id.clone(),
                    title: sidebar.title.clone(),
                    kind: Kind::Sidebar(sidebar),
                });
                let views = installed
                    .plugin
                    .manifest
                    .contributes
                    .views
                    .iter()
                    .filter(|view| view.button)
                    .filter(|view| installed.pages.iter().any(|page| page.id == view.id))
                    .filter_map(move |view| {
                        let kind = match view.opens.first()?.as_str() {
                            "tab" => Kind::Tab,
                            "window" => Kind::Window,
                            _ => return None,
                        };
                        Some(BarButton {
                            installed,
                            id: view.id.clone(),
                            title: view.title.clone(),
                            kind,
                        })
                    });
                sidebars.chain(views)
            })
            .collect()
    }

    /// The plugin buttons the bar wants, for the room they take: the letters in each one's title, in the order the bar
    /// draws them (every pinned one, then the free places), and whether its menu shows even with all of them in the bar
    /// (there are more buttons, or one is pinned and the menu is where it's let go).
    pub(in crate::workspace) fn bar_fit(&self) -> (Vec<usize>, bool) {
        let all = self.bar_buttons();
        let keys: Vec<String> = all.iter().map(BarButton::key).collect();
        let (inline, overflow) = split_buttons(&keys, &self.plugin_ui.pinned, usize::MAX);
        let pinned_any = inline.iter().any(|at| self.plugin_ui.pinned.contains(&keys[*at]));
        let letters = inline.iter().map(|at| all[*at].title.chars().count()).collect();
        (letters, !overflow.is_empty() || pinned_any || self.default_editor().is_some())
    }

    /// The plugins' sidebar buttons, at the project bar's right end: each opens its page in the panel on the right. A
    /// label the plugin set (`setSidebarLabel`) follows the icon behind a tone dot, as the desktop's `ProjectBar` draws
    /// it, and its rows show when you point at the button. A sidebar with a popover page shows that instead, under the
    /// button, while you point at it (the desktop's `WithPopover`).
    /// The project bar's plugin buttons, as the desktop's: the pinned ones in the order they were pinned, then others up
    /// to `INLINE_BUTTONS`, and a menu of the rest that also chooses which stay in the bar. A narrow bar shows `inline`
    /// of them at most.
    pub(in crate::workspace) fn sidebar_buttons(&self, inline: usize, labels: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let all = self.bar_buttons();
        let keys: Vec<String> = all.iter().map(BarButton::key).collect();
        let (inline, overflow) = split_buttons(&keys, &self.plugin_ui.pinned, inline);
        let pinned_any = inline
            .iter()
            .any(|at| self.plugin_ui.pinned.contains(&keys[*at]));
        let mut buttons: Vec<AnyElement> = inline
            .iter()
            .map(|at| self.bar_button(&all[*at], labels, cx))
            .collect();
        if !overflow.is_empty() || pinned_any || self.default_editor().is_some() {
            let overflow: Vec<&BarButton> = overflow.iter().map(|at| &all[*at]).collect();
            let keys: Vec<_> = all
                .iter()
                .map(|button| (button.key(), button.title.clone()))
                .collect();
            buttons.push(self.buttons_menu(&overflow, keys, cx));
        }
        buttons
    }

    fn bar_button(&self, button: &BarButton, labels: bool, cx: &mut Context<Self>) -> AnyElement {
        let installed = button.installed;
        let (plugin, id) = (installed.id.clone(), button.id.clone());
        let opens = match button.kind {
            Kind::Sidebar(sidebar) => return self.sidebar_button(installed, sidebar, labels, cx),
            Kind::Tab => Kind::Tab,
            Kind::Window => Kind::Window,
        };
        let shown = matches!(opens, Kind::Tab)
            && matches!(self.shown.active, crate::workspace::Active::Plugin(tab)
                if self.shown.plugin_tabs.iter().any(|t| t.id == tab && t.plugin == plugin && t.view == id));
        ui::untipped_ghost_button(
            SharedString::from(format!("plugin-view-{plugin}-{id}")),
            button.title.clone(),
            ButtonSize::Sm,
            Some(shown),
            if labels {
                titled(button.glyph(14.0), &button.title)
            } else {
                button.glyph(16.0)
            },
        )
        .when(labels, |button| button_with_title(button, shown))
        .children(ui::spot(|| format!("bar-button:{plugin}:{id}")))
        .tooltip(ui::tooltip(button.title.clone(), None))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_bar_view(&plugin, &id, &opens, window, cx)
        }))
        .into_any_element()
    }

    /// Opens a page from its bar button, in the first place its manifest lists.
    fn open_bar_view(
        &mut self,
        plugin: &str,
        id: &str,
        opens: &Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.plugin_ui.buttons_menu = false;
        match opens {
            Kind::Window => {
                if let Err(error) = self.open_plugin_window(plugin, id, None, None, cx) {
                    eprintln!("Couldn't open {plugin}'s {id}: {error}");
                }
            }
            _ => {
                self.open_plugin_view(plugin, id, None, window, cx);
            }
        }
        cx.notify_workspace();
    }

    /// The "…" after the plugin buttons: the ones that didn't fit, then "Keep in bar" with a check by each pinned one.
    fn buttons_menu(
        &self,
        overflow: &[&BarButton],
        all: Vec<(String, String)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Open in <editor> first, then the plugin buttons that didn't fit, then which of them stay in the bar: each group
        // under a line.
        let editors = self.editor_rows(cx);
        let rows: Vec<AnyElement> = overflow
            .iter()
            .map(|button| {
                let (plugin, page) = (button.installed.id.clone(), button.id.clone());
                // A live label, like a running timer, after the title as in the bar.
                let label = self
                    .plugin_ui
                    .labels
                    .get(&(plugin.clone(), page.clone()))
                    .map(|label| {
                        div()
                            .ml(px(12.0))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .max_w(px(200.0))
                            .text_size(px(12.0))
                            .text_color(rgb(theme::muted_foreground()))
                            .child(ui::dot(tone_dot(label.tone)))
                            .child(div().min_w_0().truncate().child(label.text.clone()))
                    });
                let opens = match button.kind {
                    Kind::Sidebar(_) => None,
                    Kind::Tab => Some(Kind::Tab),
                    Kind::Window => Some(Kind::Window),
                };
                ui::select_item_with(
                    SharedString::from(format!("plugin-more-{plugin}-{page}")),
                    button.glyph(16.0),
                    button.title.clone(),
                )
                .children(label)
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| match &opens {
                    None => {
                        this.plugin_ui.buttons_menu = false;
                        this.toggle_sidebar(&plugin, &page, event.modifiers().secondary(cx), cx);
                    }
                    Some(opens) => this.open_bar_view(&plugin, &page, opens, window, cx),
                }))
                .into_any_element()
            })
            .collect();
        let mut items: Vec<AnyElement> = Vec::new();
        for group in [editors, rows] {
            if !group.is_empty() {
                if !items.is_empty() {
                    items.push(ui::menu_separator());
                }
                items.extend(group);
            }
        }
        if !all.is_empty() {
            if !items.is_empty() {
                items.push(ui::menu_separator());
            }
            items.push(
                div()
                    .px(px(8.0))
                    .py(px(6.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme::muted_foreground()))
                    .child("Keep in bar")
                    .into_any_element(),
            );
        }
        // The pinned ones first, in the bar's order, each with arrows that move it along the bar (up is left).
        let pinned: Vec<&String> = self.plugin_ui.pinned.iter().filter(|key| all.iter().any(|(at, _)| at == *key)).collect();
        let mut all = all;
        all.sort_by_key(|(key, _)| pinned.iter().position(|kept| *kept == key).unwrap_or(usize::MAX));
        let last = pinned.len().saturating_sub(1);
        items.extend(all.into_iter().map(|(key, title)| {
            let place = pinned.iter().position(|kept| **kept == key);
            let checked = place.is_some();
            let arrow = |glyph: Icon, label: &str, by: isize, shown: bool| {
                let key = key.clone();
                div().size(px(28.0)).flex_none().when(shown, |room| {
                    room.child(
                        ui::icon_button(SharedString::from(format!("keep-{label}-{key}")), glyph, format!("{label} {title}"), ButtonSize::Sm)
                            .children(ui::spot({
                                let key = key.clone();
                                move || format!("keep-move:{by}:{key}")
                            }))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.move_pin(&key, by, cx);
                            })),
                    )
                })
            };
            let arrows = place.map(|at| {
                div()
                    .flex_none()
                    .flex()
                    .child(arrow(Icon::ArrowUp, "Move up", -1, at > 0))
                    .child(arrow(Icon::ArrowDown, "Move down", 1, at < last))
            });
            // The arrows sit between the title and the check, so the checks line up.
            let content = div()
                .w_full()
                .flex()
                .items_center()
                .child(div().flex_1().min_w_0().truncate().child(title.clone()))
                .children(arrows)
                .into_any_element();
            ui::select_row(SharedString::from(format!("keep-{key}")).into(), title.clone().into(), content, checked)
                .role(Role::MenuItemCheckBox)
                .aria_toggled(if checked {
                    gpui::Toggled::True
                } else {
                    gpui::Toggled::False
                })
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_pin(&key, cx)))
                .into_any_element()
        }));
        let label = if overflow.is_empty() {
            "More".to_string()
        } else {
            format!("{} more from plugins", overflow.len())
        };
        let open = self.plugin_ui.buttons_menu;
        div()
            .flex()
            .flex_col()
            .items_end()
            .child(
                ui::behaviors::note_press(
                    ui::icon_button("plugin-buttons", Icon::Ellipsis, label, ButtonSize::Sm)
                        .children(ui::spot(|| "plugin-buttons".into())),
                    "plugin-buttons",
                    open,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.plugin_ui.buttons_menu = !ui::behaviors::was_open("plugin-buttons", open, cx);
                    cx.notify_workspace();
                })),
            )
            .children(
                self.popover_phase("plugin-buttons-menu", open, cx)
                    .map(|phase| {
                        motion::with_phase(phase, || {
                            ui::popover(ui::select_menu(items).w(px(224.0)).on_mouse_down_out(
                                cx.listener(|this, _, _, cx| {
                                    this.plugin_ui.buttons_menu = false;
                                    cx.notify_workspace();
                                }),
                            ))
                        })
                    }),
            )
            .into_any_element()
    }

    /// Keeps a plugin button in the bar, or lets it go back to its place among the others.
    pub(in crate::workspace) fn toggle_pin(&mut self, key: &str, cx: &mut Context<Self>) {
        let pinned = &mut self.plugin_ui.pinned;
        match pinned.iter().position(|kept| kept == key) {
            Some(at) => {
                pinned.remove(at);
            }
            None => pinned.push(key.to_owned()),
        }
        self.save(cx);
        cx.notify_workspace();
    }

    /// The first three plugin buttons pinned and the bar's menu open, for screenshots of "Keep in bar".
    #[cfg(feature = "test-support")]
    pub fn sample_pinned_menu(&mut self, cx: &mut Context<Self>) {
        self.plugin_ui.pinned = self.bar_buttons().iter().take(3).map(BarButton::key).collect();
        self.plugin_ui.buttons_menu = true;
        cx.notify_workspace();
    }

    /// Moves a pinned button `by` places along the bar, among the pinned ones still installed.
    pub(in crate::workspace) fn move_pin(&mut self, key: &str, by: isize, cx: &mut Context<Self>) {
        let keys: Vec<String> = self.bar_buttons().iter().map(BarButton::key).collect();
        let pinned = &mut self.plugin_ui.pinned;
        let shown: Vec<usize> = (0..pinned.len()).filter(|at| keys.contains(&pinned[*at])).collect();
        let Some(here) = shown.iter().position(|at| pinned[*at] == key) else {
            return;
        };
        let Some(&there) = here.checked_add_signed(by).and_then(|to| shown.get(to)) else {
            return;
        };
        pinned.swap(shown[here], there);
        self.save(cx);
        cx.notify_workspace();
    }

    fn sidebar_button(
        &self,
        installed: &Installed,
        sidebar: &crate::installed::Sidebar,
        labels: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        {
            {
                let (plugin, page) = (installed.id.clone(), sidebar.id.clone());
                let key = (plugin.clone(), page.clone());
                let open = self.right.contains(&key);
                let mark = sidebar_glyph(installed, &page, if labels { 14.0 } else { 16.0 });
                let label = self.plugin_ui.labels.get(&key);
                let name = match label {
                    Some(label) => format!("{}, {}", sidebar.title, label.text),
                    None => sidebar.title.clone(),
                };
                let has_popover = installed
                    .plugin
                    .manifest
                    .contributes
                    .sidebars
                    .iter()
                    .any(|declared| declared.id == page && declared.popover.is_some())
                    && !self.plugin_ui.popover.missing.contains(&key);
                let content = div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(mark)
                    .when(labels, |content| content.child(title_text(&sidebar.title)))
                    .when_some(label, |content, label| match count_of(&label.text) {
                        // A count is a pill, as the redesign draws a plugin's.
                        Some(count) => content.child(count_badge(count)),
                        None => content.child(ui::dot(tone_dot(label.tone))).child(
                            div()
                                .max_w(px(200.0))
                                .truncate()
                                .text_size(px(12.0))
                                .child(label.text.clone()),
                        ),
                    });
                let button = ui::untipped_ghost_button(
                    SharedString::from(format!("plugin-sidebar-{plugin}-{page}")),
                    name.clone(),
                    ButtonSize::Sm,
                    Some(open),
                    content,
                )
                .when(label.is_some(), |button| button.w_auto().px(px(8.0)))
                .when(labels, |button| button_with_title(button, open))
                .children(ui::spot(|| format!("bar-button:{plugin}:{page}")));
                // The popover shows more than a tooltip would. Typing in it doesn't take the pointer off its button.
                let button = if has_popover {
                    let key = key.clone();
                    button
                        .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
                        .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                            this.hover_popover(key.clone(), false, *hovered, window, cx)
                        }))
                } else if let Some(label) = label.filter(|label| !label.rows.is_empty()) {
                    let tip = LabelTip {
                        title: sidebar.title.clone(),
                        rows: label.rows.clone(),
                    };
                    button.tooltip(move |_, cx| cx.new(|_| tip.clone()).into())
                } else {
                    button.tooltip(ui::tooltip(name, None))
                };
                let menu_key = key.clone();
                let button = button.on_click(cx.listener(
                    move |this, event: &ClickEvent, _, cx| {
                        let split = event.modifiers().secondary(cx);
                        this.toggle_sidebar(&plugin, &page, split, cx)
                    },
                ));
                let card = has_popover.then(|| self.popover_card(&key, cx)).flatten();
                div()
                    .relative()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            this.open_sidebar_menu(menu_key.clone(), event, cx)
                        }),
                    )
                    .flex_none()
                    .child(button)
                    .children(card)
                    .into_any_element()
            }
        }
    }
}

/// What a plugin button in the project bar opens.
enum Kind<'a> {
    Sidebar(&'a crate::installed::Sidebar),
    Tab,
    Window,
}

/// One of the project bar's plugin buttons: a sidebar, or a page that opens as a tab or a window.
struct BarButton<'a> {
    installed: &'a Installed,
    id: String,
    title: String,
    kind: Kind<'a>,
}

impl BarButton<'_> {
    /// As the desktop's button keys, which pins are saved by.
    fn key(&self) -> String {
        format!("{}:{}", self.installed.id, self.id)
    }

    fn glyph(&self, size: f32) -> AnyElement {
        match self.kind {
            Kind::Sidebar(_) => sidebar_glyph(self.installed, &self.id, size),
            _ => {
                let named = self
                    .installed
                    .plugin
                    .manifest
                    .contributes
                    .views
                    .iter()
                    .find(|view| view.id == self.id)
                    .map_or("", |view| view.icon.as_str());
                plugin_glyph(
                    named,
                    self.installed.plugin.icon_svg.as_deref(),
                    size,
                    theme::muted_foreground(),
                )
            }
        }
    }
}

/// Which plugin buttons show in the bar and which go in its menu, by index into `keys`, as the desktop's `ProjectBar`:
/// the pinned ones in the order they were pinned, then the others in order up to `INLINE_BUTTONS`.
///
/// A narrow bar shows no more than `limit`: the pinned ones that don't fit go in the menu too, after those that were there.
fn split_buttons(keys: &[String], pinned: &[String], limit: usize) -> (Vec<usize>, Vec<usize>) {
    let mut inline: Vec<usize> = pinned
        .iter()
        .filter_map(|key| keys.iter().position(|k| k == key))
        .collect();
    let rest: Vec<usize> = (0..keys.len())
        .filter(|at| !pinned.contains(&keys[*at]))
        .collect();
    let free = INLINE_BUTTONS.saturating_sub(inline.len()).min(rest.len());
    inline.extend(&rest[..free]);
    let mut menu = inline.split_off(limit.min(inline.len()));
    menu.extend(&rest[free..]);
    (inline, menu)
}

#[cfg(test)]
mod pin_tests {
    use super::split_buttons;

    fn keys(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn three_buttons_show_and_the_rest_go_in_the_menu() {
        let all = keys(&["a:1", "b:1", "c:1", "d:1", "e:1"]);
        assert_eq!(split_buttons(&all, &[], usize::MAX), (vec![0, 1, 2], vec![3, 4]));
    }

    #[test]
    fn pinned_buttons_show_first_in_the_order_they_were_pinned_and_take_the_places() {
        let all = keys(&["a:1", "b:1", "c:1", "d:1", "e:1"]);
        assert_eq!(
            split_buttons(&all, &keys(&["e:1", "c:1"]), usize::MAX),
            (vec![4, 2, 0], vec![1, 3])
        );
        // More pinned than places: all of them show, and nothing else.
        let pins = keys(&["e:1", "d:1", "c:1", "b:1"]);
        assert_eq!(split_buttons(&all, &pins, usize::MAX), (vec![4, 3, 2, 1], vec![0]));
        // A pin of a plugin that's gone counts for nothing.
        assert_eq!(
            split_buttons(&all, &keys(&["gone:1"]), usize::MAX),
            (vec![0, 1, 2], vec![3, 4])
        );
    }
}

#[cfg(test)]
mod bar_tests {
    use std::sync::Arc;

    use serde_json::json;

    use crate::workspace::plugin_tests::open_plugins;
    use super::Kind;
    use crate::{installed::fixture::Data, page::runtime::fake::idle};

    /// As the desktop's bar: a plugin's pages that open as a tab or a window get a button beside its sidebars, unless
    /// the manifest says `button: false`, and a tab page's button opens it as a tab.
    #[test]
    fn a_plugins_tab_pages_get_bar_buttons_beside_its_sidebars() {
        let data = Data::temp();
        data.install_script(
            "disk",
            json!({ "contributes": {
                "sidebars": [{ "id": "side", "title": "Side", "page": "dist/side.html" }],
                "views": [
                    { "id": "map", "title": "Disk usage", "page": "dist/map.html", "opens": ["tab"] },
                    { "id": "one", "title": "One item", "page": "dist/one.html", "opens": ["tab"], "button": false },
                ],
            } }),
            &idle("main"),
            &[("side", &idle("page")), ("map", &idle("page")), ("one", &idle("page"))],
            "disk-scope",
        );
        let (_app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
        window.update(|w, window, cx| {
            assert_eq!(
                w.sidebar_buttons(usize::MAX, false, cx).len(),
                2,
                "the sidebar and Disk usage, not One item"
            );
            w.open_bar_view("disk", "map", &Kind::Tab, window, cx);
            assert!(
                w.shown.plugin_tabs
                    .iter()
                    .any(|tab| tab.plugin == "disk" && tab.view == "map")
            );
        });
    }

    /// A sidebar the manifest says `button: false` for gets no bar button, and isn't offered in "Keep in bar", but
    /// the plugin still opens it.
    #[test]
    fn a_sidebar_without_a_button_stays_out_of_the_bar_but_still_opens() {
        let data = Data::temp();
        data.install_script(
            "chat",
            json!({ "contributes": {
                "sidebars": [
                    { "id": "side", "title": "Side", "page": "dist/side.html" },
                    { "id": "helper", "title": "Helper", "page": "dist/helper.html", "button": false },
                ],
            } }),
            &idle("main"),
            &[("side", &idle("page")), ("helper", &idle("page"))],
            "chat-scope",
        );
        let (_app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
        window.update(|w, _, cx| {
            assert_eq!(w.sidebar_buttons(usize::MAX, false, cx).len(), 1, "Side only, not Helper");
            assert!(w.open_sidebar_from_plugin("chat", "helper", cx));
        });
    }

    /// The arrows by a pinned button in "Keep in bar" move it along the bar, and keep it pinned.
    #[test]
    fn the_keep_in_bar_arrows_reorder_the_pinned_buttons() {
        let data = Data::temp();
        for name in ["a", "b", "c"] {
            let views = json!([{ "id": "v", "title": name.to_uppercase(), "page": "dist/v.html", "opens": ["tab"] }]);
            data.install_script(name, json!({ "contributes": { "views": views } }), &idle("main"),
                &[("v", &idle("page"))], &format!("{name}-scope"));
        }
        let (_app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
        window.update(|w, _, cx| {
            for key in ["a:v", "b:v", "c:v"] {
                w.toggle_pin(key, cx);
            }
            w.plugin_ui.buttons_menu = true;
        });
        window.draw();
        assert!(crate::ui::spot_at("keep-move:-1:a:v").is_none(), "the first can't move up");
        let down = crate::ui::spot_at("keep-move:1:a:v").expect("A's down arrow").center();
        window.simulate_click(down, gpui::MouseButton::Left);
        window.draw();
        window.read(|w, _| assert_eq!(w.plugin_ui.pinned, ["b:v", "a:v", "c:v"]));
        let up = crate::ui::spot_at("keep-move:-1:c:v").expect("C's up arrow").center();
        window.simulate_click(up, gpui::MouseButton::Left);
        window.read(|w, _| assert_eq!(w.plugin_ui.pinned, ["b:v", "c:v", "a:v"]));
    }
}
