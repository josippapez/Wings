//! Settings, History and selection, Keyboard and Editor.

use gpui::{AnyElement, Context, div, prelude::*, px};

use crate::{
    terminal_view::{OPTION_AS_META, SCROLLBACKS, look},
    theme::rgba,
    ui,
    workspace::{HAIRLINE, Workspace},
};

use super::{Choose, rows::{key_cap, thousands}};

impl Workspace {
    /// History and selection: the scrollback, copy on select, images, and programs writing the clipboard.
    pub(super) fn history_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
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
    pub(super) fn keyboard_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        let current = look(cx);
        // Windows' Alt is always Meta (`TerminalView::key_down`), and it has no Option key.
        let option = (!cfg!(windows)).then(|| {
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
            )
        });
        let rows = vec![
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
                        key_cap()
                            .border_color(rgba(HAIRLINE))
                            .when(!self.prefs.quick_terminal, |key| key.opacity(0.5))
                            .child(crate::workspace::quick::SHORTCUT),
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
        ];
        vec![option.into_iter().chain(rows).collect()]
    }

    /// The editor a project's Open in menu starts with.
    pub(super) fn editor_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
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
            } else if cfg!(target_os = "macos") {
                "No editor found. Install VS Code, Cursor or Zed, or an editor app in /Applications."
            } else {
                "No editor found. Install VS Code, Cursor or Zed."
            },
            None,
            div().children(control),
        )]]
    }
}
