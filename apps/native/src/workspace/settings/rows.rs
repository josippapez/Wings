//! What a section's rows are made of: selects, switches, the global shortcut and the helpers they share.

use std::rc::Rc;

use gpui::{AnyElement, Div, Pixels, Role, SharedString, div, prelude::*, px};

use crate::{
    terminal_view::TerminalLook,
    theme::{self, rgba},
    ui::{self, behaviors, motion},
    workspace::{HAIRLINE, NotifyWorkspace, Workspace},
};

use super::{Choice, Choose};

/// The box a keyboard shortcut sits in: the global shortcut's button and, as wide as it so the two line up, the quick
/// terminal's.
pub(super) fn key_cap() -> Div {
    div()
        .h(px(32.0))
        .min_w(px(96.0))
        .flex()
        .items_center()
        .justify_center()
        .px(px(12.0))
        .rounded(px(6.0))
        .border_1()
        .bg(rgba(0xffffff0a))
        .text_size(px(13.0))
}

/// `10,000`, as the desktop writes line counts.
pub(super) fn thousands(n: usize) -> String {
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

impl Workspace {
    /// A select: its trigger, and its menu while open. A choice closes the menu.
    pub(in crate::workspace) fn select(
        &self,
        id: &'static str,
        label: &'static str,
        choices: Vec<Choice>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.select_of_width(id, label, choices, px(176.0), cx)
    }

    pub(super) fn select_of_width(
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
    pub(super) fn look_choices<T: Copy + PartialEq + 'static>(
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

    pub(in crate::workspace) fn switch_row(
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
    pub(super) fn global_hotkey_row(&self, cx: &mut Context<Self>) -> AnyElement {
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
        let key = key_cap()
            .id("global-hotkey-key")
            .role(Role::Button)
            .aria_label("Global shortcut. Press to change it")
            .border_color(rgba(if recording {
                theme::hairline_strong()
            } else {
                HAIRLINE
            }))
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
    pub(in crate::workspace) fn record_global_hotkey(&mut self, cx: &mut Context<Self>) {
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
    pub(super) fn select_row(
        &self,
        id: &'static str,
        label: &'static str,
        hint: impl Into<SharedString>,
        choices: Vec<Choice>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        ui::setting_row(label, hint, None, self.select(id, label, choices, cx))
    }
}
