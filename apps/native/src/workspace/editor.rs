//! "Open in <editor>" for the project on screen: the desktop's editor detection and launch (`wings-editors`), its
//! choice in Settings, Editor, and the rows of the project bar's "…" menu, the chosen editor first.

use crate::workspace::NotifyWorkspace;
use gpui::{AnyElement, Context, SharedString, prelude::*};
use wings_editors::EditorView;

use crate::{
    icons::{Icon, icon},
    theme, ui,
};

use super::Workspace;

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
        let folder = self.config.project.clone();
        self.open_folder_in_editor(folder, Some(id), cx);
    }

    /// Opens `folder` in the editor with this id, else the one chosen in Settings, and says why when it can't.
    pub(super) fn open_folder_in_editor(&mut self, folder: std::path::PathBuf, id: Option<&str>, cx: &mut Context<Self>) {
        let editor = match id {
            Some(id) => self.editors.iter().find(|editor| editor.id == id).cloned(),
            None => self.default_editor().cloned(),
        };
        let Some(editor) = editor else {
            return;
        };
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

    /// Opens `file` at `line` in the editor with this id, else the one chosen in Settings, else the first one found, and
    /// says why when it can't.
    pub(super) fn open_file_in_editor(&mut self, file: std::path::PathBuf, line: Option<u32>, id: Option<&str>, cx: &mut Context<Self>) {
        let editor = match id {
            Some(id) => self.editors.iter().find(|editor| editor.id == id),
            None => self.default_editor(),
        };
        let Some(editor) = editor.cloned() else {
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

    /// The "Open in <editor>" rows of the project bar's "…" menu: the editor chosen in Settings first, then the others. None
    /// without an editor.
    pub(super) fn editor_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(main) = self.default_editor() else {
            return Vec::new();
        };
        let main = main.id.clone();
        let first = self.editors.iter().filter(|editor| editor.id == main);
        let others = self.editors.iter().filter(|editor| editor.id != main);
        first
            .chain(others)
            .map(|editor| {
                let id = editor.id.clone();
                let spot = format!("open-in-{id}");
                ui::select_item_with(
                    SharedString::from(format!("open-in-{}", editor.id)),
                    icon(Icon::Code, 16.0, theme::muted_foreground()),
                    format!("Open in {}", editor.name),
                )
                .children(ui::spot(move || spot.clone()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.plugin_ui.buttons_menu = false;
                    this.open_in_editor(&id, cx)
                }))
                .into_any_element()
            })
            .collect()
    }
}
