//! Where a plugin's tab goes when its page asks: `openView`'s `after: "self"` puts a new tab right after the tab of the
//! page that opened it, as a chat's subagent opens beside the chat, `showPage` brings a named page's tab to the front, and
//! `moveTab` moves a page's tab into the project that holds a folder.

use std::path::{Path, PathBuf};

use crate::workspace::NotifyWorkspace;
use gpui::{Context, Window};

use crate::page::plugin::FrameState;

use super::{Active, Workspace};

impl Workspace {
    /// Moves a tab `plugin` just opened, the last of the plugin tabs and not one of `before`, to right after the tab whose
    /// page runs in `frame`. A tab that was open already stays where it is.
    pub(super) fn place_after(&mut self, plugin: &str, frame: u64, before: &[usize], cx: &mut Context<Self>) {
        let new = self.shown.plugin_tabs.last().filter(|tab| !before.contains(&tab.id)).map(|tab| tab.id);
        let opener = self.shown.plugin_tabs.iter().position(|tab| tab.plugin == plugin && tab.state.frame() == Some(frame));
        if let (Some(new), Some(opener)) = (new, opener) {
            // The new tab remembers who opened it, for the Chat view's breadcrumbs.
            let opener_id = self.shown.plugin_tabs[opener].id;
            if let Some(tab) = self.shown.plugin_tabs.iter_mut().find(|tab| tab.id == new) {
                tab.opener = Some(opener_id);
            }
            self.move_tab_to(Active::Plugin(new), opener + 1, cx);
        }
    }

    /// Shows the tab of the page `frame` of `plugin`, in its project, as a click on it in the sidebar does. A tab that closed
    /// since leaves the window as it is.
    pub(super) fn show_page_frame(&mut self, plugin: &str, frame: u64, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.all_plugin_tabs().find(|(_, tab)| tab.plugin == plugin && tab.state.frame() == Some(frame)).map(|(path, tab)| (path.to_path_buf(), tab.id));
        let Some((project, id)) = found else { return };
        self.switch_project(project.clone(), window, cx);
        self.reveal_project(&project);
        self.leave_loose(cx);
        self.show(Active::Plugin(id), window, cx);
        cx.notify_workspace();
    }

    /// Shows the tab that holds `state`, in its project, as a click on it would.
    pub(super) fn show_tab_of(&mut self, state: &FrameState, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.all_plugin_tabs().find(|(_, tab)| tab.state.same(state)).map(|(path, tab)| (path.to_path_buf(), tab.id));
        let Some((project, id)) = found else { return };
        if project != self.config.project {
            self.switch_project(project, window, cx);
        }
        self.show(Active::Plugin(id), window, cx);
        cx.notify_workspace();
    }

    /// Moves the tab that holds `state`, with the tabs it opened, into the innermost project that holds `folder`, as a chat
    /// whose agent went into a worktree belongs with that worktree's tabs. A tab on screen takes the window with it. The
    /// project it is in then; a folder no project holds leaves it where it is.
    pub(super) fn move_tab_of(&mut self, state: &FrameState, folder: &Path, window: &mut Window, cx: &mut Context<Self>) -> Result<PathBuf, String> {
        let (from, id) = self
            .all_plugin_tabs()
            .find(|(_, tab)| tab.state.same(state))
            .map(|(path, tab)| (path.to_path_buf(), tab.id))
            .ok_or("The tab has closed")?;
        let to = self.holder(folder).ok_or_else(|| format!("No project holds {}", folder.display()))?;
        if to == from {
            return Ok(to);
        }
        let on_screen = !self.welcome && from == self.config.project && self.shown.active == Active::Plugin(id);
        let mut tabs = self.in_project(from.clone(), window, cx, |w, window, cx| {
            let mut taken = Vec::new();
            for opened in std::iter::once(id).chain(w.opened_tabs_of(id)) {
                let Some(index) = w.shown.plugin_tabs.iter().position(|tab| tab.id == opened) else { continue };
                // The terminals it was lent stay in the project they belong to, as tabs of their own.
                w.release_page_terminals(opened);
                taken.push(w.shown.plugin_tabs.remove(index));
                w.after_closing(Active::Plugin(opened), w.shown.terminals.len() + index, window, cx);
            }
            w.sync_page_tabs(cx);
            w.save(cx);
            taken
        });
        for tab in &mut tabs {
            tab.state.set_project(to.clone());
            // Back where it came from, it was moved from nowhere.
            tab.moved_from = (tab.moved_from.as_ref() != Some(&to)).then(|| from.clone());
            // Where it works now, which the plugins that follow the tab on screen follow (`page_tab_folder`).
            if tab.id == id
                && let Some(args) = tab.args.as_mut().and_then(serde_json::Value::as_object_mut)
                && args.contains_key("cwd")
            {
                args.insert("cwd".into(), folder.to_string_lossy().into());
            }
        }
        self.in_project(to.clone(), window, cx, move |w, _, cx| {
            w.shown.plugin_tabs.extend(tabs);
            w.sync_page_tabs(cx);
            w.save(cx);
        });
        if on_screen {
            self.switch_project(to.clone(), window, cx);
            self.reveal_project(&to);
            self.leave_loose(cx);
            self.show(Active::Plugin(id), window, cx);
        }
        cx.notify_workspace();
        Ok(to)
    }

    /// Puts the tabs a page moved into a project being removed (`moveTab`) back in the project each came from, while that
    /// one is listed: a chat that followed its agent into a worktree's project stays open when that project goes, as it did
    /// before tabs moved. `tabs` are the removed project's open tabs and `saved` the pages it keeps unopened until it is
    /// first shown after launch. The others close with the project.
    pub(super) fn send_moved_tabs_back(
        &mut self,
        tabs: Vec<super::plugins::PluginTab>,
        saved: Vec<crate::saved::SavedPluginTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let listed = |w: &Self, path: &Path| w.projects.iter().any(|project| project.path == path) || w.homes.iter().any(|home| home.path == path);
        let mut back: std::collections::BTreeMap<PathBuf, (Vec<_>, Vec<_>)> = Default::default();
        for mut tab in tabs {
            if let Some(from) = tab.moved_from.take().filter(|from| listed(self, from)) {
                tab.state.set_project(from.clone());
                back.entry(from).or_default().0.push(tab);
            }
        }
        for mut tab in saved {
            if let Some(from) = tab.moved_from.take().filter(|from| listed(self, from)) {
                back.entry(from).or_default().1.push(tab);
            }
        }
        for (from, (tabs, saved)) in back {
            let project = from.clone();
            self.in_project(from, window, cx, move |w, _, cx| {
                w.shown.plugin_tabs.extend(tabs);
                w.restore_plugin_tabs(&saved, &project, cx);
                w.sync_page_tabs(cx);
                w.save(cx);
            });
        }
    }
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use std::sync::Arc;

    use serde_json::{Value, json};

    use super::super::{
        Active, Workspace,
        plugin_tests::{open_plugins, until},
    };
    use crate::{
        installed::fixture::Data,
        page::runtime::fake::{self, Cx, Hear},
    };

    /// Pages of a chat view, by what their tab was opened with: the first names itself and opens a tab of the view right after
    /// its own, and that third tab brings the first one's to the front by its name.
    fn pages() -> String {
        fake::script("page", || {
            |cx: &mut Cx<'_>, hear: Hear<'_>| {
                if !matches!(hear, Hear::Start) {
                    return;
                }
                let args: Value = cx.link().view_args().and_then(|args| serde_json::from_str(&args).ok()).unwrap_or_default();
                if args["n"] == 1 {
                    cx.call("namePage", json!({ "name": "first" }));
                    cx.call("openView", json!({ "id": "chat", "as": "tab", "args": { "n": 3 }, "newTab": false, "after": "self" }));
                }
                if args["n"] == 3 {
                    cx.call("showPage", json!({ "name": "first" }));
                }
            }
        })
    }

    #[test]
    fn a_tab_a_page_opens_after_itself_goes_right_after_its_tab_and_a_named_pages_tab_comes_to_the_front() {
        let data = Data::temp();
        let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }]);
        data.install_script("chatty", json!({ "contributes": { "views": views } }), &fake::idle("main"), &[("chat", &pages())], "chatty-scope");
        let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
        window.update(|w, window, cx| {
            assert!(w.open_plugin_view("chatty", "chat", Some(json!({ "n": 1 })), window, cx));
            assert!(w.open_plugin_view("chatty", "chat", Some(json!({ "n": 2 })), window, cx));
        });
        until(&app, &mut window, "the first tab's page didn't open a tab", |w| w.shown.plugin_tabs.len() == 3);
        let order = |w: &Workspace| -> Vec<Value> { w.shown.plugin_tabs.iter().map(|tab| tab.args.as_ref().map_or(Value::Null, |args| args["n"].clone())).collect() };
        // Next to the tab that asked, not at the end of the strip.
        assert_eq!(window.read(|w, _| order(w)), [json!(1), json!(3), json!(2)]);
        // The opened tab remembers its opener, which the breadcrumbs lead back to; the others have none.
        let openers = window.read(|w, _| w.shown.plugin_tabs.iter().map(|tab| tab.opener.map(|id| w.shown.plugin_tabs.iter().position(|t| t.id == id))).collect::<Vec<_>>());
        assert_eq!(openers, [None, Some(Some(0)), None]);
        until(&app, &mut window, "the third tab's page didn't bring the first tab to the front", |w| w.shown.active == Active::Plugin(w.shown.plugin_tabs[0].id));
    }

    /// A chat page that hands its session to a terminal as it starts, in its second tab only.
    fn handing_over() -> String {
        fake::script("page", || {
            |cx: &mut Cx<'_>, hear: Hear<'_>| {
                let args: Value = cx.link().view_args().and_then(|args| serde_json::from_str(&args).ok()).unwrap_or_default();
                if matches!(hear, Hear::Start) && args["n"] == 2 {
                    cx.call("openPane", json!({ "command": null, "args": [], "cwd": null, "placement": "replace" }));
                }
            }
        })
    }

    #[test]
    fn a_terminal_a_page_opens_in_place_of_its_tab_closes_that_tab_and_no_other() {
        let data = Data::temp();
        let project = data.root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }]);
        data.install_script("chatty", json!({ "permissions": { "panes": [] }, "contributes": { "views": views } }), &fake::idle("main"), &[("chat", &handing_over())], "chatty-scope");
        let (app, mut window) = open_plugins(&data, &Arc::default(), |config| config.project = project.clone());
        let terminals = window.read(|w, _| w.shown.terminals.len());
        window.update(|w, window, cx| {
            assert!(w.open_plugin_view("chatty", "chat", Some(json!({ "n": 1 })), window, cx));
            assert!(w.open_plugin_view("chatty", "chat", Some(json!({ "n": 2 })), window, cx));
        });
        until(&app, &mut window, "the page's tab didn't give way to a terminal", |w| w.shown.plugin_tabs.len() == 1);
        window.read(|w, _| {
            assert_eq!(w.shown.plugin_tabs[0].args, Some(json!({ "n": 1 })));
            assert_eq!(w.shown.terminals.len(), terminals + 1);
            assert_eq!(w.shown.active, Active::Terminal(w.shown.terminals.last().unwrap().id));
        });
    }

    /// A page that notifies from its tab as it starts, in its first tab only.
    fn notifying() -> String {
        fake::script("page", || {
            |cx: &mut Cx<'_>, hear: Hear<'_>| {
                let args: Value = cx.link().view_args().and_then(|args| serde_json::from_str(&args).ok()).unwrap_or_default();
                if matches!(hear, Hear::Start) && args["n"] == 1 {
                    cx.call("notify", json!({ "title": "Blocked", "body": "git push", "tab": true }));
                }
            }
        })
    }

    /// A click on a notification a chat raised did nothing: it named no pane or tab to go to, so the window stayed where it was.
    #[test]
    fn a_click_on_the_notification_of_a_pages_tab_shows_that_tab() {
        let data = Data::temp();
        let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }]);
        data.install_script("chatty", json!({ "permissions": { "notify": true }, "contributes": { "views": views } }), &fake::idle("main"), &[("chat", &notifying())], "chatty-scope");
        let system = Arc::new(super::super::plugin_tests::FakeSystem::default());
        let (app, mut window) = open_plugins(&data, &system, |_| {});
        window.update(|w, window, cx| {
            assert!(w.open_plugin_view("chatty", "chat", Some(json!({ "n": 1 })), window, cx));
            assert!(w.open_plugin_view("chatty", "chat", Some(json!({ "n": 2 })), window, cx));
        });
        until(&app, &mut window, "the page never notified", |_| !system.targets.lock().unwrap().is_empty());
        let target = system.targets.lock().unwrap()[0].clone().expect("the notification names its tab");
        let (first, second) = window.read(|w, _| (w.shown.plugin_tabs[0].id, w.shown.plugin_tabs[1].id));
        assert_eq!(window.read(|w, _| w.shown.active), Active::Plugin(second));
        window.update(|w, window, cx| {
            let notification = gpui::SystemNotification { tag: "blocked".into(), title: "Chatty: Blocked".into(), body: "git push".into(), actions: Vec::new() };
            w.apply_plugin_event(super::super::plugin_env::UiEvent::SystemNotification { notification, pane: Some(target) }, window, cx);
            w.notification_clicked("blocked", window, cx);
        });
        assert_eq!(window.read(|w, _| w.shown.active), Active::Plugin(first));
    }

    /// Two projects, the first on screen, with a plugin whose main asks `call` of Wings once it hears of the second: the
    /// folder, the first and the second.
    fn two_projects(data: &Data, call: &'static str, page: &str, params: fn(&std::path::Path) -> Value) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf, (gpui::TestApp, gpui::TestAppWindow<Workspace>)) {
        let dir = crate::projects::test_dir("tab-project");
        let (shown, other) = (dir.join("shown"), dir.join("other"));
        std::fs::create_dir_all(&shown).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let (shown, other) = (shown.canonicalize().unwrap(), other.canonicalize().unwrap());
        let list = dir.join("spaces.json");
        std::fs::write(&list, json!([{ "id": shown, "name": "shown", "path": shown }, { "id": other, "name": "other", "path": other }]).to_string()).unwrap();
        let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }]);
        let main = fake::script("main", {
            let other = other.clone();
            move || {
                let (other, mut asked) = (other.clone(), false);
                move |cx: &mut Cx<'_>, hear: Hear<'_>| {
                    // The list the plugin hears first may not have the project yet.
                    let known = matches!(&hear, Hear::Deliver("projects", _, text) if text.contains(other.to_str().unwrap()));
                    if known && !asked {
                        asked = true;
                        cx.call(call, params(&other));
                    }
                }
            }
        });
        let sidebars = json!([{ "id": "side", "title": "Side", "page": "dist/side.html" }]);
        data.install_script("chatty", json!({ "permissions": { "panes": [] }, "contributes": { "views": views, "sidebars": sidebars } }), &main, &[("chat", page), ("side", &fake::idle("page"))], "chatty-scope");
        let opened = open_plugins(data, &Arc::default(), |config| {
            config.project = shown.clone();
            config.projects = Some(list.clone());
        });
        (dir, shown, other, opened)
    }

    #[test]
    fn a_tab_a_plugin_opens_for_a_project_joins_that_project_and_leaves_the_one_on_screen_alone() {
        let data = Data::temp();
        let (dir, shown, other, (app, mut window)) = two_projects(&data, "openView", &fake::idle("page"), |other| {
            json!({ "id": "chat", "as": "tab", "args": { "n": 1 }, "newTab": true, "projectId": other })
        });
        let (active, terminals) = window.read(|w, _| (w.shown.active, w.shown.terminals.len()));
        until(&app, &mut window, "the tab never opened", |w| w.parked.get(other.as_path()).is_some_and(|parked| parked.tabs.plugin_tabs.len() == 1));
        window.read(|w, _| {
            assert_eq!(w.project(), shown);
            assert_eq!((w.shown.active, w.shown.terminals.len(), w.shown.plugin_tabs.len()), (active, terminals, 0));
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A page that moves its tab into the project that holds the folder `to` its tab was opened with, and keeps the answer.
    fn moving_to_its_folder() -> String {
        fake::script("page", || {
            let mut wait = fake::Pending::default();
            move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
                Hear::Start => {
                    let args: Value = cx.link().view_args().and_then(|args| serde_json::from_str(&args).ok()).unwrap_or_default();
                    wait.call(cx, "moveTab", json!({ "folder": args["to"] }), ());
                }
                Hear::Deliver(kind, id, text) => {
                    if let Some(((), answer)) = wait.answered(kind, id, text) {
                        cx.save("moved", &answer.unwrap_or_else(|error| json!({ "error": error })));
                    }
                }
                _ => {}
            }
        })
    }

    /// A chat whose agent went into a worktree moves its tab into the worktree's project, and the window that showed it goes
    /// along: the tab stayed in the project it started in, so its title's menu listed that project's tabs, not the worktree's.
    #[test]
    fn a_tab_moved_to_a_folder_joins_the_project_that_holds_it_and_the_window_follows_it() {
        let data = Data::temp();
        let (dir, shown, other, (app, mut window)) = two_projects(&data, "openView", &moving_to_its_folder(), |other| {
            let shown = other.parent().unwrap().join("shown");
            json!({ "id": "chat", "as": "tab", "args": { "cwd": shown, "to": other.join("src") }, "newTab": true })
        });
        until(&app, &mut window, "the page's tab never moved", |_| data.saved("chatty", "chatty-scope", "moved").is_some());
        assert_eq!(data.saved("chatty", "chatty-scope", "moved"), Some(json!(other)));
        window.read(|w, _| {
            assert_eq!(w.project(), other, "the window went with the tab it showed");
            let tab = w.shown.plugin_tabs.iter().find(|tab| tab.plugin == "chatty").expect("the tab, in the worktree's project");
            assert_eq!(w.shown.active, Active::Plugin(tab.id));
            assert_eq!(tab.state.project(), Some(other.clone()));
            assert_eq!(tab.args.as_ref().unwrap()["cwd"], json!(other.join("src")));
            assert!(w.parked.get(shown.as_path()).is_some_and(|parked| parked.tabs.plugin_tabs.is_empty()), "none left behind");
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Removing the project a chat moved into, a worktree's, closed the chat with that project's tabs: it goes back to the
    /// project it came from instead, as it stayed there before tabs moved.
    #[test]
    fn a_moved_tab_goes_back_to_its_project_when_the_one_it_moved_into_is_removed() {
        let data = Data::temp();
        let (dir, shown, other, (app, mut window)) = two_projects(&data, "openView", &moving_to_its_folder(), |other| {
            let shown = other.parent().unwrap().join("shown");
            json!({ "id": "chat", "as": "tab", "args": { "cwd": shown, "to": other.join("src") }, "newTab": true })
        });
        until(&app, &mut window, "the page's tab never moved", |_| data.saved("chatty", "chatty-scope", "moved").is_some());
        let id = window.read(|w, _| {
            let tab = w.shown.plugin_tabs.iter().find(|tab| tab.plugin == "chatty").expect("the tab, in the worktree's project");
            assert_eq!(tab.saved().moved_from, Some(shown.clone()), "kept through a restart");
            tab.id
        });
        window.update(|w, window, cx| w.remove_project(other.clone(), window, cx));
        window.read(|w, _| {
            assert_eq!(w.project(), shown);
            let tab = w.shown.plugin_tabs.iter().find(|tab| tab.id == id).expect("the same tab, open in the project it came from");
            assert_eq!((tab.state.project(), tab.moved_from.clone()), (Some(shown.clone()), None));
            assert!(!w.parked.contains_key(other.as_path()));
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A page that asks `project` as it starts and keeps the folder of the answer.
    fn asking_its_project() -> String {
        fake::script("page", || {
            let mut wait = fake::Pending::default();
            move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
                Hear::Start => wait.call(cx, "project", json!({}), ()),
                Hear::Deliver(kind, id, text) => {
                    if let Some(((), Ok(project))) = wait.answered(kind, id, text) {
                        cx.save("project", &project["path"]);
                    }
                }
                _ => {}
            }
        })
    }

    #[test]
    fn a_tab_of_a_project_not_on_screen_is_told_its_own_project_by_project() {
        let data = Data::temp();
        let (dir, shown, other, (app, mut window)) = two_projects(&data, "openView", &asking_its_project(), |other| {
            json!({ "id": "chat", "as": "tab", "args": { "n": 1 }, "newTab": true, "projectId": other })
        });
        until(&app, &mut window, "the tab's page never asked", |_| data.saved("chatty", "chatty-scope", "project").is_some());
        assert_eq!(window.read(|w, _| w.project().to_path_buf()), shown);
        assert_eq!(data.saved("chatty", "chatty-scope", "project"), Some(json!(other)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A page that opens the plugin's sidebar as it starts, as a chat opens a mod's pane.
    fn opening_its_sidebar() -> String {
        fake::script("page", || {
            let mut wait = fake::Pending::default();
            move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
                Hear::Start => wait.call(cx, "openView", json!({ "id": "side", "as": "sidebar" }), ()),
                Hear::Deliver(kind, id, text) => {
                    if let Some(((), answer)) = wait.answered(kind, id, text) {
                        cx.save("opened", &json!(answer.is_ok()));
                    }
                }
                _ => {}
            }
        })
    }

    /// A chat in a project not on screen opened a mod's pane in the sidebar of the project that was: a tab's page opens its
    /// own project's sidebar, which shows when you go there, and the sidebar on screen stays as it was.
    #[test]
    fn a_sidebar_a_tab_in_another_project_opens_goes_to_that_projects_sidebar() {
        let data = Data::temp();
        let (dir, shown, other, (app, mut window)) = two_projects(&data, "openView", &opening_its_sidebar(), |other| {
            json!({ "id": "chat", "as": "tab", "args": { "n": 1 }, "newTab": true, "projectId": other })
        });
        until(&app, &mut window, "the tab's page never opened its sidebar", |_| data.saved("chatty", "chatty-scope", "opened").is_some());
        assert_eq!(data.saved("chatty", "chatty-scope", "opened"), Some(json!(true)));
        let key = ("chatty".to_owned(), "side".to_owned());
        window.read(|w, _| {
            assert_eq!(w.project(), shown);
            assert!(!w.right.contains(&key), "the project on screen got it");
            assert!(w.parked.get(other.as_path()).and_then(|parked| parked.right.as_ref()).is_some_and(|right| right.contains(&key)));
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_terminal_a_plugin_opens_in_the_background_joins_its_project_and_leaves_the_one_on_screen_alone() {
        let data = Data::temp();
        let (dir, shown, other, (app, mut window)) = two_projects(&data, "openPane", &fake::idle("page"), |other| {
            json!({ "command": null, "args": [], "cwd": other, "placement": "tab", "background": true })
        });
        let (active, terminals) = window.read(|w, _| (w.shown.active, w.shown.terminals.len()));
        until(&app, &mut window, "the terminal never opened", |w| w.parked.get(other.as_path()).is_some_and(|parked| !parked.tabs.terminals.is_empty()));
        window.read(|w, _| {
            assert_eq!(w.project(), shown);
            assert_eq!((w.shown.active, w.shown.terminals.len()), (active, terminals));
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Turning a plugin off while its page is the front tab of a project that isn't on screen: coming back shows that
    /// project's first terminal.
    #[test]
    fn turning_a_plugin_off_gives_a_hidden_project_whose_front_tab_it_was_its_first_terminal() {
        let data = Data::temp();
        let (dir, shown, other, (app, mut window)) = two_projects(&data, "openView", &fake::idle("page"), |other| {
            json!({ "id": "chat", "as": "tab", "args": { "n": 1 }, "newTab": true, "projectId": other })
        });
        until(&app, &mut window, "the tab never opened", |w| w.parked.get(other.as_path()).is_some_and(|parked| parked.tabs.plugin_tabs.len() == 1));
        // Enter the project, make the page its front tab, and leave it with a terminal behind.
        window.update(|w, window, cx| w.switch_project(other.clone(), window, cx));
        let first = window.update(|w, window, cx| {
            if w.shown.terminals.is_empty() {
                w.new_terminal(window, cx);
            }
            let page = w.shown.plugin_tabs[0].id;
            w.show(Active::Plugin(page), window, cx);
            w.shown.terminals[0].id
        });
        window.update(|w, window, cx| w.switch_project(shown.clone(), window, cx));
        window.read(|w, _| assert!(w.parked.get(other.as_path()).is_some_and(|parked| matches!(parked.tabs.active, Active::Plugin(_)))));
        window.update(|w, window, cx| w.set_plugin_enabled("chatty", false, None, window, cx).unwrap());
        window.read(|w, _| assert!(w.parked.get(other.as_path()).is_some_and(|parked| parked.tabs.plugin_tabs.is_empty())));
        window.update(|w, window, cx| w.switch_project(other.clone(), window, cx));
        window.read(|w, _| assert_eq!(w.shown.active, Active::Terminal(first)));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
