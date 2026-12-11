//! "New project" and "Edit project": the dialog that makes a Projects home or changes its name and repos. A home spans
//! several repos, which stay ordinary projects in the sidebar; making one also opens its coordinator chat.

use std::path::PathBuf;

use gpui::{
    AnyElement, AppContext, Context, Entity, FocusHandle, Focusable, FontWeight, KeyDownEvent, MouseButton, Role, Subscription,
    Window, div, prelude::*, px, rgb, rgba,
};

use crate::{
    icons::{Icon, icon},
    text_field::{FieldEvent, TextField},
    theme,
    ui::{
        self, Variant,
        behaviors::{EscapeExt, FocusRecovery, TrapTabExt},
        motion,
    },
};

use super::{NotifyWorkspace, Workspace};

pub(super) struct NewProjectDialog {
    /// The home being changed. None makes a new one.
    editing: Option<PathBuf>,
    focus: FocusHandle,
    recovery: FocusRecovery,
    name: Entity<TextField>,
    goal: Entity<TextField>,
    instructions: Entity<TextField>,
    /// The repos ticked, by folder, in the order they were ticked.
    picked: Vec<PathBuf>,
    error: Option<String>,
    _fields: [Subscription; 3],
}

impl NewProjectDialog {
    /// What the buttons need: a name and a repo.
    fn ready(&self, cx: &gpui::App) -> bool {
        !self.name.read(cx).text.trim().is_empty() && !self.picked.is_empty()
    }
}

impl Workspace {
    /// Opens the dialog to make a project, or to change the home `edit`.
    pub(super) fn open_new_project(&mut self, edit: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if self.welcome || self.new_project.is_some() {
            return;
        }
        let home = edit.as_ref().and_then(|path| self.homes.iter().find(|home| home.path == *path)).cloned();
        let field = |role, label: &'static str, placeholder: &'static str, rows: Option<usize>, text: String, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut field = TextField::new(role, label, placeholder, px(120.0), cx);
                field.fill = true;
                field.rows = rows;
                field.text = text;
                field
            })
        };
        let name = field(Role::TextInput, "Name", "Shop", None, home.as_ref().map(|home| home.name.clone()).unwrap_or_default(), cx);
        let goal = field(
            Role::MultilineTextInput,
            "What do you want to work on?",
            "Add a saved cart that works in the web app and the API",
            Some(2),
            String::new(),
            cx,
        );
        let instructions = field(Role::MultilineTextInput, "Instructions", "Keep the API backwards compatible.", Some(2), String::new(), cx);
        let events = |field: &Entity<TextField>, window: &mut Window, cx: &mut Context<Self>| {
            cx.subscribe_in(field, window, |this, _, event, window, cx| match event {
                FieldEvent::Cancel => this.close_new_project(window, cx),
                FieldEvent::Changed | FieldEvent::Submit { .. } => cx.notify_workspace(),
            })
        };
        let subscriptions = [events(&name, window, cx), events(&goal, window, cx), events(&instructions, window, cx)];
        let mut recovery = FocusRecovery::default();
        recovery.open(&name.focus_handle(cx), window, cx);
        self.new_project = Some(NewProjectDialog {
            editing: home.as_ref().map(|home| home.path.clone()),
            focus: cx.focus_handle(),
            recovery,
            name,
            goal,
            instructions,
            picked: home.map(|home| home.repos.into_iter().map(|repo| repo.path).collect()).unwrap_or_default(),
            error: None,
            _fields: subscriptions,
        });
        cx.notify_workspace();
    }

    pub(super) fn toggle_new_project_repo(&mut self, repo: &PathBuf, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.new_project else { return };
        match dialog.picked.iter().position(|picked| picked == repo) {
            Some(at) => {
                dialog.picked.remove(at);
            }
            None => dialog.picked.push(repo.clone()),
        }
        dialog.error = None;
        cx.notify_workspace();
    }

    /// Makes the project and opens its chat, or saves the changes to the one being edited. A refusal shows in the dialog.
    pub(super) fn save_new_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &self.new_project else { return };
        if !dialog.ready(cx) {
            return;
        }
        let name = dialog.name.read(cx).text.trim().to_owned();
        let repos: Vec<String> = dialog.picked.iter().map(|repo| repo.to_string_lossy().into_owned()).collect();
        let failed = |this: &mut Self, error: String, cx: &mut Context<Self>| {
            if let Some(dialog) = &mut this.new_project {
                dialog.error = Some(error);
            }
            cx.notify_workspace();
        };
        if let Some(home) = dialog.editing.clone() {
            let id = home.to_string_lossy().into_owned();
            match self.spaces.rename_home(&id, &name).and_then(|()| self.spaces.set_home_repos(&id, repos)) {
                Ok(()) => {
                    self.projects_changed(cx);
                    self.close_new_project(window, cx);
                }
                Err(error) => failed(self, error, cx),
            }
            return;
        }
        if !self.has_chat() {
            return failed(self, "Turn on the Chat plugin to use projects".into(), cx);
        }
        let goal = dialog.goal.read(cx).text.trim().to_owned();
        let instructions = dialog.instructions.read(cx).text.clone();
        match self.spaces.add_home(&name, repos, &instructions) {
            Ok(id) => {
                self.projects_changed(cx);
                self.close_new_project(window, cx);
                let home = PathBuf::from(id);
                // The goal is the coordinator's first message, which showing the home opens (`open_coordinator`).
                self.first_goal = Some(home.clone()).zip(Some(goal).filter(|goal| !goal.is_empty()));
                self.switch_project(home, window, cx);
                self.first_goal = None;
            }
            Err(error) => failed(self, error, cx),
        }
    }

    /// For the tests and the screenshots: the fields of the open dialog set as if typed.
    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn fill_new_project(&mut self, name: &str, goal: &str, instructions: &str, cx: &mut Context<Self>) {
        let Some(dialog) = &self.new_project else { return };
        for (field, text) in [(&dialog.name, name), (&dialog.goal, goal), (&dialog.instructions, instructions)] {
            field.update(cx, |field, _| field.set_text(text.to_owned()));
        }
        cx.notify_workspace();
    }

    /// The dialog open as the screenshots show it: with text in its fields and the repos named ticked, or editing `edit`.
    #[cfg(feature = "test-support")]
    pub fn shot_new_project(&mut self, edit: Option<PathBuf>, ticked: &[&str], window: &mut Window, cx: &mut Context<Self>) {
        self.open_new_project(edit.clone(), window, cx);
        if edit.is_none() {
            self.fill_new_project(
                "Shop",
                "Add a saved cart that works in the web app and the API",
                "Keep the API backwards compatible.",
                cx,
            );
        }
        let repos: Vec<PathBuf> = self.projects.iter().filter(|repo| ticked.contains(&repo.name.as_str())).map(|repo| repo.path.clone()).collect();
        for repo in repos {
            if self.new_project.as_ref().is_some_and(|dialog| !dialog.picked.contains(&repo)) {
                self.toggle_new_project_repo(&repo, cx);
            }
        }
    }

    /// The error the open dialog shows.
    #[cfg(test)]
    pub(super) fn new_project_error(&self) -> Option<&str> {
        self.new_project.as_ref()?.error.as_deref()
    }

    fn close_new_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut restored = false;
        if let Some(mut dialog) = self.new_project.take() {
            restored = dialog.recovery.restore_within(&dialog.focus, window, cx);
            self.leave("new-project", dialog, motion::POPUP_IN, cx);
        }
        if !restored && let Some(pane) = self.focused_pane() {
            self.focus_pane(pane, window, cx);
        }
        cx.notify_workspace();
    }

    pub(super) fn new_project_dialog(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.new_project.as_ref()?;
        let editing = dialog.editing.is_some();
        let title = if editing { "Edit project" } else { "New project" };
        // The window less the dialog's margins, its heading and its buttons.
        let max_fields = (window.viewport_size().height.as_f32() - 215.0).max(160.0);
        let muted = |text: &'static str| div().text_size(px(12.0)).text_color(rgb(theme::muted_foreground())).child(text);
        let label = |text: &'static str| div().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).child(text);
        let block = |label: gpui::Div, field: AnyElement, hint: Option<gpui::Div>| {
            div().flex().flex_col().gap(px(5.0)).child(label).child(field).children(hint)
        };
        let repos: Vec<AnyElement> = self
            .projects
            .iter()
            .filter(|repo| !repo.child)
            .map(|repo| {
                let on = dialog.picked.contains(&repo.path);
                let path = repo.path.clone();
                ui::chip(
                    format!("new-project-repo-{}", repo.name),
                    repo.name.clone(),
                    on,
                    false,
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .when(on, |chip| chip.child(icon(Icon::Check, 12.0, theme::foreground())))
                        .child(repo.name.clone()),
                )
                .children(ui::spot({
                    let name = repo.name.clone();
                    move || format!("new-project-repo:{name}")
                }))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_new_project_repo(&path, cx)))
                .into_any_element()
            })
            .collect();
        let repo_list = if repos.is_empty() {
            muted("No repos yet. Add one to the sidebar first.").into_any_element()
        } else {
            div().flex().flex_wrap().gap(px(6.0)).children(repos).into_any_element()
        };
        let ready = dialog.ready(cx);
        let (backdrop, panel) = ui::dialog("new-project", title, &dialog.focus, 520.0, None);
        Some(
            backdrop
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close_new_project(window, cx)))
                .child(ui::dialog_panel(
                    panel
                        .trap_tab(&dialog.focus)
                        .on_escape(cx.listener(|this, _: &KeyDownEvent, window, cx| this.close_new_project(window, cx)))
                        .child(
                            ui::dialog_body()
                                .child(div().text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).child(title))
                                .child(
                                    div()
                                        .id("new-project-fields")
                                        // In a window too short for the form, the fields scroll and the buttons stay.
                                        .max_h(px(max_fields))
                                        .overflow_y_scroll()
                                        .flex()
                                        .flex_col()
                                        .gap(px(12.0))
                                        .child(block(label("Name"), dialog.name.clone().into_any_element(), None))
                                        .when(!editing, |fields| {
                                            fields.child(block(
                                                label("What do you want to work on? (optional)"),
                                                dialog.goal.clone().into_any_element(),
                                                None,
                                            ))
                                        })
                                        .child(block(
                                            label("Repos"),
                                            repo_list,
                                            Some(muted(
                                                "The repos in your sidebar. The project's chat reads all of them, and each thread works in one.",
                                            )),
                                        ))
                                        .when(!editing, |fields| {
                                            fields.child(block(
                                                label("Instructions (optional)"),
                                                dialog.instructions.clone().into_any_element(),
                                                Some(muted("Every thread and the project's chat read these.")),
                                            ))
                                        }),
                                )
                                .when_some(dialog.error.clone(), |form, error| {
                                    form.child(
                                        div()
                                            .px(px(12.0))
                                            .py(px(8.0))
                                            .rounded(px(8.0))
                                            .bg(rgba(theme::danger() << 8 | 0x1a))
                                            .text_size(px(12.0))
                                            .text_color(rgb(theme::danger()))
                                            .child(error),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(16.0))
                                        .child(div().flex_1().min_w_0().child(muted(
                                            "Wings keeps the project in ~/Wings Projects, with its instructions, memory and files.",
                                        )))
                                        .child(
                                            ui::dialog_footer()
                                                .flex_none()
                                                .child(
                                                    ui::button("new-project-cancel", "Cancel", Variant::Ghost, false, "Cancel")
                                                        .on_click(cx.listener(|this, _, window, cx| this.close_new_project(window, cx))),
                                                )
                                                .child({
                                                    let text = if editing { "Save" } else { "Create project" };
                                                    ui::button("new-project-save", text, Variant::Default, !ready, text).when(ready, |button| {
                                                        button.on_click(cx.listener(|this, _, window, cx| this.save_new_project(window, cx)))
                                                    })
                                                }),
                                        ),
                                ),
                        ),
                ))
                .into_any_element(),
        )
    }
}
