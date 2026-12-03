//! "Tools at session start": which of Wings' MCP tools Claude Code loads when a session of a project starts. The others
//! wait behind its tool search. Opened from a project's menu, saved on the project (`Space::always_load`).

use std::{collections::HashSet, path::PathBuf};

use gpui::{
    AnyElement, Context, FocusHandle, FontWeight, KeyDownEvent, MouseButton, Window, div, prelude::*, px, rgb,
};
use serde_json::Value;
use wings_connect::server::loads_at_start;

use crate::{
    theme,
    ui::{self, Variant, behaviors::{EscapeExt, FocusRecovery, TrapTabExt}, motion},
};

use super::{NotifyWorkspace, Workspace, claude::builtin_tools};

pub(super) struct ToolsAtStartDialog {
    project: PathBuf,
    name: String,
    focus: FocusHandle,
    recovery: FocusRecovery,
    groups: Vec<Group>,
    /// What each tool is without a choice, to tell a choice that changes nothing.
    defaults: HashSet<String>,
}

struct Group {
    name: String,
    tools: Vec<Row>,
}

struct Row {
    name: String,
    about: String,
    on: bool,
}

/// The first sentence of a tool's description.
fn first_sentence(description: &str) -> String {
    let text = description.trim();
    let end = text.match_indices(". ").next().map_or(text.len(), |(at, _)| at + 1);
    text[..end].to_owned()
}

/// The tools a project can choose among, by who offers them, Wings' own first: those Claude Code is told of, with what
/// each is without a choice.
fn groups(own: Vec<Value>, plugins: Vec<(String, Vec<Value>)>, chosen: Option<&[String]>) -> Vec<Group> {
    let group = |name: String, tools: Vec<Value>| Group {
        name,
        tools: tools
            .iter()
            .filter(|tool| tool["cliOnly"] != true)
            .filter_map(|tool| {
                let name = tool["name"].as_str()?.to_owned();
                let on = chosen.map_or_else(|| loads_at_start(tool), |chosen| chosen.contains(&name));
                Some(Row { name, about: first_sentence(tool["description"].as_str().unwrap_or_default()), on })
            })
            .collect(),
    };
    std::iter::once(group("Wings".into(), own))
        .chain(plugins.into_iter().map(|(name, tools)| group(name, tools)))
        .filter(|group| !group.tools.is_empty())
        .collect()
}

impl Workspace {
    pub(super) fn open_tools_at_start(&mut self, project: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = self
            .projects
            .iter()
            .find(|entry| entry.path == project)
            .map_or_else(|| project.to_string_lossy().into_owned(), |p| p.name.clone());
        let own = builtin_tools(self.project_info.is_some());
        let plugins = self.plugin_env.running.mcp_tool_groups();
        let chosen = self.spaces.always_load(&project.to_string_lossy());
        let defaults = groups(own.clone(), plugins.clone(), None)
            .iter()
            .flat_map(|group| group.tools.iter().filter(|row| row.on).map(|row| row.name.clone()))
            .collect();
        let focus = cx.focus_handle();
        let mut recovery = FocusRecovery::default();
        recovery.open(&focus, window, cx);
        window.focus(&focus, cx);
        self.tools_at_start = Some(ToolsAtStartDialog {
            project,
            name,
            focus,
            recovery,
            groups: groups(own, plugins, chosen.as_deref()),
            defaults,
        });
        cx.notify_workspace();
    }

    #[cfg(feature = "test-support")]
    pub fn show_tools_at_start(&mut self, project: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_tools_at_start(project, window, cx);
    }

    fn toggle_tool_at_start(&mut self, tool: &str, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.tools_at_start else { return };
        if let Some(row) = dialog.groups.iter_mut().flat_map(|g| g.tools.iter_mut()).find(|row| row.name == tool) {
            row.on = !row.on;
        }
        cx.notify_workspace();
    }

    /// Saves the switches as the project's choice, or no choice when they are what the tools are without one, so a later
    /// change to the default reaches the project. Running sessions are told to list their tools again.
    fn save_tools_at_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &self.tools_at_start else { return };
        let on: Vec<String> =
            dialog.groups.iter().flat_map(|g| g.tools.iter().filter(|row| row.on).map(|row| row.name.clone())).collect();
        let choice = (on.iter().cloned().collect::<HashSet<_>>() != dialog.defaults).then_some(on);
        let project = dialog.project.to_string_lossy().into_owned();
        self.set_tools_at_start(&project, choice, window, cx);
    }

    fn reset_tools_at_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &self.tools_at_start else { return };
        let project = dialog.project.to_string_lossy().into_owned();
        self.set_tools_at_start(&project, None, window, cx);
    }

    fn set_tools_at_start(&mut self, project: &str, choice: Option<Vec<String>>, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.spaces.always_load(project);
        // `Err` means the project isn't in the list, which a dialog opened from its menu can't see.
        let _ = self.spaces.set_always_load(project, choice.clone());
        if before != choice {
            self.plugin_env.clients.notify_changed();
        }
        self.close_tools_at_start(window, cx);
    }

    fn close_tools_at_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut restored = false;
        if let Some(mut dialog) = self.tools_at_start.take() {
            restored = dialog.recovery.restore_within(&dialog.focus, window, cx);
            self.leave("tools-at-start", dialog, motion::POPUP_IN, cx);
        }
        if !restored && let Some(pane) = self.focused_pane() {
            self.focus_pane(pane, window, cx);
        }
        cx.notify_workspace();
    }

    /// Whether the default account's Wings server is set to load all its tools at start (Settings, Agents).
    fn loads_every_tool(&self) -> bool {
        self.claude.accounts.as_ref().and_then(|accounts| accounts.first()).is_some_and(|account| account.status.always_load)
    }

    pub(super) fn tools_at_start_dialog(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.tools_at_start.as_ref()?;
        // The window less the dialog's margins, its heading, its note and its buttons.
        let max_list = (window.viewport_size().height.as_f32() - 300.0).max(120.0);
        let muted = |text: String| div().text_size(px(12.0)).text_color(rgb(theme::muted_foreground())).child(text);
        let list = dialog.groups.iter().fold(
            div().id("tools-at-start-list").max_h(px(max_list)).overflow_y_scroll().flex().flex_col().gap(px(16.0)),
            |list, group| {
                let rows = group.tools.iter().fold(div().flex().flex_col(), |rows, row| {
                    let name = row.name.clone();
                    rows.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(16.0))
                            .py(px(6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(div().truncate().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).child(row.name.clone()))
                                    .child(div().truncate().child(muted(row.about.clone()))),
                            )
                            .child(ui::switch(format!("tools-at-start-{}", row.name), row.on).on_click(cx.listener(
                                move |this, _, _, cx| this.toggle_tool_at_start(&name, cx),
                            ))),
                    )
                });
                list.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(div().text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(theme::muted_foreground())).child(group.name.clone()))
                        .child(rows),
                )
            },
        );
        let (backdrop, panel) = ui::dialog("tools-at-start", "Tools at session start", &dialog.focus, 560.0, None);
        Some(
            backdrop
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close_tools_at_start(window, cx)))
                .child(ui::dialog_panel(
                    panel
                        .trap_tab(&dialog.focus)
                        .on_escape(cx.listener(|this, _: &KeyDownEvent, window, cx| this.close_tools_at_start(window, cx)))
                        .child(
                            ui::dialog_body()
                                .child(ui::dialog_header(
                                    "Tools at session start",
                                    muted(format!(
                                        "The Wings tools Claude Code loads when a session of {} starts. The others load when Claude \
                                         searches for them. This applies to new sessions.{}",
                                        dialog.name,
                                        // The server-wide switch loads every tool, which no choice here can undo.
                                        if self.loads_every_tool() {
                                            " Load Wings tools at session start is on in Settings, Agents, so every tool loads for now."
                                        } else {
                                            ""
                                        }
                                    )),
                                ))
                                .child(list)
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .child(
                                            ui::button("tools-at-start-reset", "Reset to defaults", Variant::Ghost, false, "Reset to defaults")
                                                // The ghost button's own padding would push its text in from the list's edge.
                                                .ml(px(-12.0))
                                                .on_click(cx.listener(|this, _, window, cx| this.reset_tools_at_start(window, cx))),
                                        )
                                        .child(
                                            ui::dialog_footer()
                                                .child(
                                                    ui::button("tools-at-start-cancel", "Cancel", Variant::Ghost, false, "Cancel")
                                                        .on_click(cx.listener(|this, _, window, cx| this.close_tools_at_start(window, cx))),
                                                )
                                                .child(
                                                    ui::button("tools-at-start-save", "Save", Variant::Default, false, "Save")
                                                        .on_click(cx.listener(|this, _, window, cx| this.save_tools_at_start(window, cx))),
                                                ),
                                        ),
                                ),
                        ),
                ))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::tests::open_config;

    fn project(name: &str, choice: Option<&[&str]>) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("wings-native-tools-start-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let alpha = dir.join("alpha");
        std::fs::create_dir_all(&alpha).unwrap();
        let list = dir.join("spaces.json");
        let spaces = json!([{ "id": alpha, "name": "alpha", "path": alpha, "alwaysLoad": choice }]);
        std::fs::write(&list, serde_json::to_vec(&spaces).unwrap()).unwrap();
        (alpha, list)
    }

    fn stored(list: &std::path::Path) -> serde_json::Value {
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(list).unwrap()).unwrap()[0]["alwaysLoad"].clone()
    }

    /// The switches start at the defaults; changing one and saving keeps a choice, putting it back keeps none, and Reset
    /// clears a choice.
    #[test]
    fn the_dialog_saves_the_choice_and_clears_it_when_it_is_the_defaults() {
        let (alpha, list) = project("save", None);
        let (_app, mut window) = open_config(|config| {
            config.project = alpha.clone();
            config.projects = Some(list.clone());
        });
        let on = |window: &mut gpui::TestAppWindow<crate::workspace::Workspace>| -> Vec<String> {
            window.read(|w, _| {
                let dialog = w.tools_at_start.as_ref().unwrap();
                dialog.groups.iter().flat_map(|g| g.tools.iter().filter(|r| r.on).map(|r| r.name.clone())).collect()
            })
        };
        window.update(|w, window, cx| w.open_tools_at_start(alpha.clone(), window, cx));
        window.draw();
        assert_eq!(on(&mut window), ["open_pane"], "the default marks");
        window.update(|w, window, cx| {
            w.toggle_tool_at_start("read_pane", cx);
            w.save_tools_at_start(window, cx);
            assert!(w.tools_at_start.is_none(), "Save closes it");
        });
        assert_eq!(stored(&list), json!(["read_pane", "open_pane"]));
        // Reopened, it shows the choice; switching the change back is no choice at all.
        window.update(|w, window, cx| w.open_tools_at_start(alpha.clone(), window, cx));
        assert_eq!(on(&mut window), ["read_pane", "open_pane"]);
        window.update(|w, window, cx| {
            w.toggle_tool_at_start("read_pane", cx);
            w.save_tools_at_start(window, cx);
        });
        assert_eq!(stored(&list), json!(null));
        window.update(|w, window, cx| {
            w.open_tools_at_start(alpha.clone(), window, cx);
            w.toggle_tool_at_start("open_pane", cx);
            w.save_tools_at_start(window, cx);
        });
        assert_eq!(stored(&list), json!([]), "no tool at the start is a choice too");
        window.update(|w, window, cx| {
            w.open_tools_at_start(alpha.clone(), window, cx);
            w.reset_tools_at_start(window, cx);
        });
        assert_eq!(stored(&list), json!(null));
        let _ = std::fs::remove_dir_all(list.parent().unwrap());
    }

    /// Settings, Agents lists each project with a Choose button that opens its dialog, so the choice isn't only in the
    /// project's menu.
    #[test]
    fn settings_agents_opens_a_projects_tools_at_start() {
        use crate::workspace::{claude::AccountStatus, plugin_tests::click_spot, settings::Section};
        let (alpha, list) = project("settings", Some(&["read_pane"]));
        let (app, mut window) = super::super::tests::open_sized(Some(gpui::size(gpui::px(1280.0), gpui::px(900.0))), {
            let (alpha, list) = (alpha.clone(), list.clone());
            move |config| {
                config.project = alpha;
                config.projects = Some(list);
            }
        });
        let status = wings_connect::register::Status { claude: true, connected: true, statusline: true, always_load: false };
        window.update(|w, window, cx| {
            w.show_claude_accounts(vec![AccountStatus { name: None, status }], cx);
            w.open_settings(window, cx);
            w.set_settings_section(Section::Agents, cx);
        });
        app.run_until_parked();
        window.draw();
        // The project rows sit below the dialog's fold.
        window.simulate_event(gpui::ScrollEvent {
            position: gpui::point(gpui::px(900.0), gpui::px(450.0)),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.0), gpui::px(-3000.0))),
            modifiers: gpui::Modifiers::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        window.draw();
        click_spot(&mut window, "tools-at-start-project-0");
        window.read(|w, _| {
            let dialog = w.tools_at_start.as_ref().expect("the dialog opened");
            assert_eq!(dialog.project, alpha);
            assert!(w.settings.is_some(), "Settings stays open under it");
        });
        let _ = std::fs::remove_dir_all(list.parent().unwrap());
    }

    #[test]
    fn a_description_is_cut_to_its_first_sentence() {
        assert_eq!(super::first_sentence("Open a terminal. Then more."), "Open a terminal.");
        assert_eq!(super::first_sentence("  One sentence only "), "One sentence only");
    }
}
