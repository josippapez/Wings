//! The window's keys: its actions, the mouse's back and forward buttons and Escape, bound on the window's root, and the
//! plugin page's claim on keys before them.

use gpui::{
    Context, Div, Entity, MouseButton, MouseDownEvent, MouseUpEvent, NavigationDirection, Window, prelude::*,
};

use crate::ui::behaviors::EscapeExt;
use crate::{
    actions::{
        ActivateTab, CheckForUpdates, ClosePane, CloseTab, CloseWindow, DecreaseFontSize, FocusDown,
        FocusLeft, FocusRight, FocusUp, GoBack, GoForward, IncreaseFontSize, Minimize, MoveTabLeft,
        MoveTabRight, NewTab, NextTab, OpenHistory, OpenProjectInEditor, OpenSettings, PreviousTab,
        ResetFontSize, ShowNotifications, SidebarProjects, SidebarSessions, SplitDown, SplitRight,
        ToggleFullScreen, TogglePalette, ToggleQuickTerminal, TogglePerformanceReadout, ToggleSidebar,
        NewChat, ThemeDark, ThemeLight, ThemeSystem, ToggleView, Zoom, ZoomPane,
    },
    layout::{Dir, Toward},
    page::PageView,
    terminal_view::{DEFAULT_FONT_SIZE, font_size},
};

use super::{Active, NotifyWorkspace, Workspace, settings::ThemeMode, sidebar};

impl Workspace {
    /// Binds the window's actions on its root, in the order they are tried.
    pub(super) fn bind_actions(&self, root: Div, cx: &mut Context<Self>) -> Div {
        root
            .on_action(
                cx.listener(|this, _: &OpenSettings, window, cx| this.open_settings(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &CheckForUpdates, window, cx| {
                    this.check_updates(true, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &NewTab, window, cx| this.new_terminal(window, cx)))
            .on_action(
                cx.listener(|this, _: &CloseTab, window, cx| this.close_active_tab_by_key(window, cx)),
            )
            .on_action(cx.listener(|this, _: &MoveTabLeft, _, cx| this.move_active_tab(false, cx)))
            .on_action(cx.listener(|this, _: &MoveTabRight, _, cx| this.move_active_tab(true, cx)))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.cycle(true, window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousTab, window, cx| this.cycle(false, window, cx)),
            )
            .on_action(
                cx.listener(|this, ActivateTab(index): &ActivateTab, window, cx| {
                    if let Some(tab) = this.view_tabs(this.view()).get(*index) {
                        this.show(*tab, window, cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &SplitRight, window, cx| this.split(Dir::Row, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SplitDown, window, cx| this.split(Dir::Column, window, cx)),
            )
            .on_action(cx.listener(|this, _: &ZoomPane, window, cx| {
                if let Some(pane) = this.focused_pane() {
                    this.toggle_zoom(pane, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ClosePane, window, cx| {
                // The terminal on screen in place of the tab, or a floating one being typed in, closes before the tab
                // does, as the desktop's `closeFocused`.
                if let Some(key) = this.loose_page().or_else(|| this.focused_loose(window, cx)) {
                    this.close_quick(key, window, cx);
                } else if let Some(pane) = this
                    .focused_pane()
                    .or_else(|| this.focused_page_terminal(window, cx))
                {
                    this.close_pane(pane, window, cx);
                } else {
                    // A page tab (a plugin's, the project page, Issues) is a tab of one pane.
                    this.close_active_tab_by_key(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FocusLeft, window, cx| {
                this.focus_toward(Toward::Left, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusRight, window, cx| {
                this.focus_toward(Toward::Right, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusUp, window, cx| {
                this.focus_toward(Toward::Up, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusDown, window, cx| {
                this.focus_toward(Toward::Down, window, cx)
            }))
            .on_action(cx.listener(|this, _: &IncreaseFontSize, window, cx| {
                if !this.page_scales_text("bigger", window, cx) {
                    this.set_font_size(font_size(cx) + 1.0, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &DecreaseFontSize, window, cx| {
                if !this.page_scales_text("smaller", window, cx) {
                    this.set_font_size(font_size(cx) - 1.0, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ResetFontSize, window, cx| {
                if !this.page_scales_text("reset", window, cx) {
                    this.set_font_size(DEFAULT_FONT_SIZE, cx)
                }
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if this.page_on_tab(window).is_some_and(|page| page.read(cx).press_shortcut(&event.keystroke)) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .on_action(|_: &CloseWindow, _, cx| cx.quit())
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .on_action(|_: &ToggleFullScreen, window, _| window.toggle_fullscreen())
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_docked(cx)))
            .on_action(cx.listener(|this, _: &ToggleView, window, cx| this.toggle_view(window, cx)))
            .on_action(cx.listener(|this, _: &NewChat, window, cx| {
                if this.view() == super::views::View::Chat {
                    this.new_chat(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SidebarProjects, _, cx| this.set_sidebar_style(sidebar::SidebarStyle::Projects, cx)))
            .on_action(cx.listener(|this, _: &ThemeLight, _, cx| this.set_theme_mode(ThemeMode::Light, cx)))
            .on_action(cx.listener(|this, _: &ThemeDark, _, cx| this.set_theme_mode(ThemeMode::Dark, cx)))
            .on_action(cx.listener(|this, _: &ThemeSystem, _, cx| this.set_theme_mode(ThemeMode::System, cx)))
            .on_action(cx.listener(|this, _: &SidebarSessions, _, cx| this.set_sidebar_style(sidebar::SidebarStyle::Sessions, cx)))
            .on_action(
                cx.listener(|this, _: &TogglePalette, window, cx| this.toggle_palette(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenHistory, window, cx| this.open_history(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleQuickTerminal, window, cx| {
                if this.prefs.quick_terminal {
                    this.toggle_quick(window, cx);
                } else {
                    // Turned off, the key goes on to the terminal, as in the desktop app.
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &OpenProjectInEditor, _, cx| {
                if let Some(editor) = this.default_editor().map(|editor| editor.id.clone()) {
                    this.open_in_editor(&editor, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ShowNotifications, _, cx| this.open_inbox(cx)))
            .on_action(cx.listener(|this, _: &TogglePerformanceReadout, _, cx| this.toggle_readout(cx)))
            .on_action(cx.listener(|this, _: &GoBack, window, cx| this.navigate(true, window, cx)))
            .on_action(
                cx.listener(|this, _: &GoForward, window, cx| this.navigate(false, window, cx)),
            )
            // The mouse's back and forward buttons, before a terminal can take them, as in the desktop app.
            .capture_any_mouse_down(|event: &MouseDownEvent, _, cx| {
                if matches!(event.button, MouseButton::Navigate(_)) {
                    cx.stop_propagation();
                }
            })
            .capture_any_mouse_up(cx.listener(|this, event: &MouseUpEvent, window, cx| {
                if let MouseButton::Navigate(direction) = event.button {
                    cx.stop_propagation();
                    this.navigate(direction == NavigationDirection::Back, window, cx);
                }
            }))
            // Escape closes a menu or the Inbox before the terminal under it gets the key.
            .when(
                self.menu.is_some() || self.inbox.open.is_some() || self.new_tab_menu,
                |root| {
                    let workspace = cx.entity();
                    root.capture_escape(move |_, _, cx| {
                        workspace.update(cx, |this, cx| {
                            this.close_menu(cx);
                            this.close_inbox(cx);
                            this.new_tab_menu = false;
                            cx.notify_workspace();
                        });
                        true
                    })
                    .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                        if this.menu_key(event, window, cx) {
                            cx.stop_propagation();
                        }
                    }))
                },
            )
    }

    /// The page of the plugin tab whose tab itself has the keyboard, as it does once the tab opens. The page isn't on
    /// the keyboard's way then, so its shortcuts and font keys come here; with the keyboard in the page it takes them.
    fn page_on_tab(&self, window: &Window) -> Option<Entity<PageView>> {
        let Active::Plugin(id) = self.shown.active else {
            return None;
        };
        let tab = self.shown.plugin_tabs.iter().find(|tab| tab.id == id)?;
        tab.focus.is_focused(window).then(|| tab.page.clone())
    }

    /// Gives the key to the page of the plugin tab in front when it takes that key for itself (`Page::claims`) and has the
    /// keyboard, in its fields or on its tab: before Wings' own actions, so a Browser's Cmd-T opens a browser tab and not
    /// a terminal. Says whether the page took it.
    pub(super) fn page_claims(&self, keystroke: &gpui::Keystroke, window: &Window, cx: &gpui::App) -> bool {
        // A key from the page's own web page is the page's to take even when Wings' focus was left elsewhere, as on a
        // browser tab since closed.
        let from_page = crate::web::take_key_from();
        let Active::Plugin(id) = self.shown.active else {
            return false;
        };
        // A page docked beside the chat in front is on screen with its own keys: a web view in it takes the keyboard from
        // GPUI's focus, which then still reads as the chat's, so a key it handed Wings is the docked page's before the
        // chat's.
        let docked = self.shown.plugin_tabs.iter().filter(|tab| tab.id != id && self.tab_docked(tab, cx));
        let front = self.shown.plugin_tabs.iter().filter(|tab| tab.id == id);
        docked.chain(front).any(|tab| {
            let page = tab.page.read(cx);
            // A key from the page's own web page is the page's to take even when Wings' focus was left elsewhere, as on a
            // browser tab since closed.
            (page.has_keyboard(window, cx) || from_page == Some(tab.page.entity_id())) && page.claim_shortcut(keystroke)
        })
    }

    fn page_scales_text(&self, step: &str, window: &Window, cx: &gpui::App) -> bool {
        self.page_on_tab(window).is_some_and(|page| page.read(cx).scale_text(step))
    }
}
