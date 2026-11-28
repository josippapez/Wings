//! "Open in <editor>" for the project on screen: the desktop's editor detection and launch (`wings-editors`), its
//! choice in Settings, Editor, and the project bar's button with the other editors one click further.

use crate::workspace::NotifyWorkspace;
use gpui::{AnyElement, Context, SharedString, div, prelude::*, px, rgb, rgba};
use wings_editors::EditorView;

use crate::{
    icons::{Icon, icon},
    theme,
    ui::{self, Variant, motion},
};

use super::Workspace;

/// How the project bar draws "Open in <editor>": with its words, as an icon, or as the one icon that also stands for the
/// menu of the other editors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EditorForm {
    Full,
    Icon,
    Merged,
}

impl Workspace {
    /// Looks the installed editors up once, off the UI thread, as the desktop does for the app's lifetime.
    pub(super) fn find_editors(&mut self, cx: &mut Context<Self>) {
        if let Some(listed) = self.config.editors.clone() {
            self.editors = listed;
            return;
        }
        let found = cx
            .background_executor()
            .spawn(async { wings_editors::list() });
        cx.spawn(async move |this, cx| {
            let found = found.await;
            this.update(cx, |this, cx| {
                this.editors = found;
                cx.notify_workspace();
            })
            .ok();
        })
        .detach();
    }

    /// The editor chosen in Settings, else the first one found.
    pub(super) fn default_editor(&self) -> Option<&EditorView> {
        self.editors
            .iter()
            .find(|editor| Some(&editor.id) == self.prefs.editor.as_ref())
            .or(self.editors.first())
    }

    /// Opens the project on screen in the editor with this id, and says why when it can't.
    pub(super) fn open_in_editor(&mut self, id: &str, cx: &mut Context<Self>) {
        self.editor_menu = false;
        let Some(editor) = self.editors.iter().find(|editor| editor.id == id).cloned() else {
            return;
        };
        let folder = self.config.project.clone();
        let opened = cx.background_executor().spawn(async move {
            wings_editors::open(&editor.id, &folder).map_err(|e| (editor.name, e))
        });
        cx.spawn(async move |this, cx| {
            if let Err((name, error)) = opened.await {
                this.update(cx, |this, cx| {
                    this.show_notice(format!("Couldn't open {name}"), error, cx)
                })
                .ok();
            }
        })
        .detach();
        cx.notify_workspace();
    }

    /// Opens `file` at `line` in the editor chosen in Settings, else the first one found, and says why when it can't.
    pub(super) fn open_file_in_editor(&mut self, file: std::path::PathBuf, line: Option<u32>, cx: &mut Context<Self>) {
        let Some(editor) = self.default_editor().cloned() else {
            self.show_notice("No editor to open it in".into(), "Wings finds VS Code, Cursor, Zed and other editors once they're installed.".into(), cx);
            return;
        };
        let opened = cx.background_executor().spawn(async move {
            wings_editors::open_file(&editor.id, &file, line).map_err(|e| (editor.name, e))
        });
        cx.spawn(async move |this, cx| {
            if let Err((name, error)) = opened.await {
                this.update(cx, |this, cx| this.show_notice(format!("Couldn't open {name}"), error, cx)).ok();
            }
        })
        .detach();
    }

    /// The project bar's "Open in <editor>", and with more editors a menu of the others. Nothing without one.
    pub(super) fn editor_button(&self, form: EditorForm, cx: &mut Context<Self>) -> Option<AnyElement> {
        let main = self.default_editor()?.clone();
        let items: Vec<AnyElement> = self
            .editors
            .iter()
            .map(|editor| {
                let id = editor.id.clone();
                ui::select_item(
                    SharedString::from(format!("open-in-{}", editor.id)),
                    editor.name.clone(),
                    editor.id == main.id,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.open_in_editor(&id, cx)))
                .into_any_element()
            })
            .collect();
        let more = self.editors.len() > 1;
        let menu_open = more && self.editor_menu;
        let id = main.id.clone();
        // One control in a bar with room for no more: with several editors it opens their menu, else the one editor.
        let merged = form == EditorForm::Merged;
        let full = form == EditorForm::Full;
        Some(
            div()
                .flex()
                .flex_col()
                .items_end()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .children(ui::spot(|| "open-in-control".into()))
                        // The redesign's outlined `.btn`: with its words, the button and its chevron share one line.
                        .when(full, |row| {
                            row.h(px(26.0))
                                .rounded(px(6.0))
                                .border_1()
                                .border_color(rgba(theme::line_strong()))
                        })
                        .child(match form {
                            EditorForm::Full => ui::button(
                                "open-in-editor",
                                format!("Open in {}", main.name),
                                Variant::Ghost,
                                false,
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .text_size(px(12.5))
                                    .text_color(rgb(theme::secondary_foreground()))
                                    .child(icon(Icon::Code, 14.0, theme::muted_foreground()))
                                    .child(format!("Open in {}", main.name)),
                            )
                            .h(px(24.0))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.open_in_editor(&id, cx)),
                            ),
                            // Its name as the tooltip, as a button of only an icon has.
                            EditorForm::Icon | EditorForm::Merged => ui::icon_button(
                                "open-in-editor",
                                Icon::Code,
                                format!("Open in {}", main.name),
                                ui::ButtonSize::Sm,
                            )
                            .map(|button| ui::behaviors::note_press(button, "open-in-editor", menu_open))
                            .children(ui::spot(|| "open-in-editor".into()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if merged && more {
                                    this.editor_menu = !ui::behaviors::was_open("open-in-editor", menu_open, cx);
                                    cx.notify_workspace();
                                } else {
                                    this.open_in_editor(&id, cx)
                                }
                            })),
                        })
                        .when(more && !merged, |row| {
                            row.child(
                                ui::icon_button(
                                    "open-in-menu",
                                    Icon::ChevronDown,
                                    "Open in…",
                                    if full { ui::ButtonSize::Xs } else { ui::ButtonSize::Sm },
                                )
                                .map(|button| ui::behaviors::note_press(button, "open-in-menu", menu_open))
                                .children(ui::spot(|| "open-in-menu".into()))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.editor_menu = !ui::behaviors::was_open("open-in-menu", menu_open, cx);
                                        cx.notify_workspace();
                                    },
                                )),
                            )
                        }),
                )
                .children(
                    self.popover_phase("editor-menu", more && self.editor_menu, cx)
                        .map(|phase| {
                            motion::with_phase(phase, || {
                                ui::popover(ui::select_menu(items).mt(px(32.0)).on_mouse_down_out(
                                    cx.listener(|this, _, _, cx| {
                                        this.editor_menu = false;
                                        cx.notify_workspace();
                                    }),
                                ))
                            })
                        }),
                )
                .into_any_element(),
        )
    }
}
