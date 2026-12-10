//! The sidebar footer's theme button: one icon (a sun while Light shows, a moon while a dark theme does, a monitor while
//! following the system) that opens Light, Dark and "Follow the system", so the theme is a click away from Settings.

use std::{cell::Cell, rc::Rc};

use gpui::{AnyElement, Bounds, Context, FocusHandle, KeyDownEvent, Pixels, Role, Toggled, Window, div, prelude::*};

use crate::{
    icons::{Icon, icon},
    theme,
    ui::{self, ButtonSize, behaviors::{self, DismissReason, MenuKey, MenuKeys}},
    workspace::{NotifyWorkspace, Workspace, settings::ThemeMode},
};

/// The open menu of a footer button, with its focus and keys.
pub(super) struct Menu {
    pub(super) focus: FocusHandle,
    pub(super) keys: MenuKeys,
}

impl Menu {
    pub(super) fn new(focus: FocusHandle) -> Self {
        Self { focus, keys: MenuKeys::default() }
    }
}

/// Where the button is, so a press on it toggles the menu rather than reopens it.
#[derive(Default)]
pub(super) struct Trigger(pub(super) Rc<Cell<Option<Bounds<Pixels>>>>);

impl Workspace {
    fn toggle_theme_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.theme_menu.is_some() {
            self.close_theme_menu(window, cx);
        } else {
            let focus = cx.focus_handle();
            self.side.recovery.open(&focus, window, cx);
            self.side.theme_menu = Some(Menu::new(focus));
            cx.notify_workspace();
        }
    }

    fn close_theme_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.side.theme_menu.take() {
            self.side.recovery.restore(&menu.focus, window, cx);
            cx.notify_workspace();
        }
    }

    fn pick_theme_menu(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mode) = ThemeMode::ALL.get(at) {
            self.set_theme_mode(*mode, cx);
            self.close_theme_menu(window, cx);
        }
    }

    /// The icon button beside Settings, and its menu.
    pub(super) fn theme_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let glyph = match self.theme_mode() {
            ThemeMode::System => Icon::Monitor,
            ThemeMode::Light => Icon::Sun,
            ThemeMode::Dark => Icon::Moon,
        };
        div()
            .relative()
            .flex_none()
            .child(
                ui::icon_button("theme-switch", glyph, "Theme", ButtonSize::Sm)
                    .focusable()
                    .tab_stop(true)
                    .aria_expanded(self.side.theme_menu.is_some())
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space" | "down") {
                            this.toggle_theme_menu(window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_theme_menu(window, cx)))
                    .children(ui::spot(|| "theme-switch".into()))
                    .child({
                        let trigger = self.side.theme_trigger.0.clone();
                        gpui::canvas(move |bounds, _, _| trigger.set(Some(bounds)), |_, _, _, _| {})
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                    }),
            )
            .children(self.theme_menu(cx))
            .into_any_element()
    }

    fn theme_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.side.theme_menu.as_ref()?;
        let trigger = self.side.theme_trigger.0.get()?;
        let now = self.theme_mode();
        let items = ThemeMode::ALL.into_iter().enumerate().map(|(at, mode)| {
            let on = mode == now;
            let check = if on {
                icon(Icon::Check, 16.0, theme::muted_foreground()).into_any_element()
            } else {
                div().size(gpui::px(16.0)).into_any_element()
            };
            let spot = format!("theme-mode:{}", mode.label());
            ui::menu_highlight(
                ui::menu_item_with(("theme-mode", at), check, mode.label(), false, false)
                    .role(Role::MenuItemRadio)
                    .aria_toggled(if on { Toggled::True } else { Toggled::False })
                    .children(ui::spot(move || spot))
                    .on_click(cx.listener(move |this, _, window, cx| this.pick_theme_menu(at, window, cx))),
                menu.keys.highlight == Some(at),
            )
            .into_any_element()
        });
        let labels: Vec<Option<String>> = ThemeMode::ALL.iter().map(|mode| Some(mode.label().to_owned())).collect();
        let content = behaviors::bind_layer(
            ui::menu("theme-menu", "Theme")
                .track_focus(&menu.focus)
                .children(items)
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    let Some(menu) = this.side.theme_menu.as_mut() else { return };
                    match menu.keys.press(event, &labels) {
                        MenuKey::Ignored => return,
                        MenuKey::Moved => cx.notify_workspace(),
                        MenuKey::Pick(at) => this.pick_theme_menu(at, window, cx),
                    }
                    cx.stop_propagation();
                })),
            cx.listener(move |this, reason: &DismissReason, window, cx| {
                if let DismissReason::OutsidePress(at) = reason
                    && trigger.contains(at)
                {
                    return;
                }
                this.close_theme_menu(window, cx);
            }),
        );
        Some(ui::dropup_menu(trigger, false, content))
    }
}
