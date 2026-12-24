//! Plugins in the window: what they are told of the panes, the badges and strips they draw on them, the sidebars they show
//! on the right, what they ask the system for, and the transcripts they read, all with real plugin mains in real frames.

use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use gpui::{MouseButton, TestApp, TestAppWindow, point, px, size};
use serde_json::{Value, json};
use wings_plugins::transcript::Line;

use super::{
    Active, Workspace,
    plugin_env::System,
    tests::{open_sized, press, wait_for, wait_for_prompt},
};
use crate::{
    host::Config,
    installed::fixture::Data,
    page::runtime::{
        Store,
        fake::{self, Cx, Guest, Hear, Pending, idle},
    },
};

/// What the system was asked to do, instead of doing it.
#[derive(Default)]
pub(super) struct FakeSystem {
    opened: Mutex<Vec<String>>,
    /// The files opened in their default app (false) or shown in the file manager (true).
    pub(super) local: Mutex<Vec<(std::path::PathBuf, bool)>>,
    notified: Mutex<Vec<(String, String)>>,
    /// The pane or tab each notification said a click on it goes to.
    pub(super) targets: Mutex<Vec<Option<String>>>,
    /// The system can't show notifications.
    no_notifications: bool,
    /// The named Claude Code accounts made ready for a terminal, never in the user's home.
    prepared: Mutex<Vec<String>>,
    /// The named accounts Wings was connected into, never in the user's home.
    connected: Mutex<Vec<String>>,
}

impl System for FakeSystem {
    fn open_local_file(&self, file: &std::path::Path, reveal: bool) -> Result<(), String> {
        self.local.lock().unwrap().push((file.to_owned(), reveal));
        Ok(())
    }

    fn open_url(&self, url: &str) -> Result<(), String> {
        self.opened.lock().unwrap().push(url.to_owned());
        Ok(())
    }

    fn notify(&self, title: &str, body: &str, pane: Option<String>) -> Result<(), String> {
        if self.no_notifications {
            return Err("no notification centre".into());
        }
        self.targets.lock().unwrap().push(pane);
        self.notified
            .lock()
            .unwrap()
            .push((title.to_owned(), body.to_owned()));
        Ok(())
    }

    fn prepare_claude_account(&self, name: &str) -> Result<(), String> {
        self.prepared.lock().unwrap().push(name.to_owned());
        Ok(())
    }

    fn share_claude_setup(&self, _name: &str, _on: bool) -> Result<(), String> {
        Ok(())
    }

    fn connect_claude_account(&self, name: &str) {
        self.connected.lock().unwrap().push(name.to_owned());
    }

    fn claude_auth(&self, _name: Option<&str>) -> wings_spaces::claude_accounts::AuthStatus {
        Default::default()
    }
}

/// A 1000 x 640 window of the plugins in `data`, with `system` standing in for the system before anything is drawn.
pub(super) fn open_plugins(
    data: &Data,
    system: &Arc<FakeSystem>,
    change: impl FnOnce(&mut Config),
) -> (TestApp, TestAppWindow<Workspace>) {
    let (app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |config| {
        config.plugins = Some(data.paths());
        change(config);
    });
    let system: Arc<dyn System> = system.clone();
    window.read(|w, _| w.plugin_env.use_system(system));
    window.draw();
    (app, window)
}

/// Runs the window until `done`, redrawing so the plugins hear of what changed.
pub(super) fn until(
    app: &TestApp,
    window: &mut TestAppWindow<Workspace>,
    what: &str,
    done: impl Fn(&Workspace) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !window.read(|w, _| done(w)) {
        assert!(Instant::now() < deadline, "{what}");
        app.run_until_parked();
        window.draw();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What the host told a frame, as JSON.
pub(super) fn said(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

/// Tells the host an action, reply or refresh the frame was told of (`token`) is over, with `error` if it failed.
pub(super) fn settled(cx: &mut Cx<'_>, token: u32, error: Option<String>) {
    cx.call("actionDone", json!({ "token": token, "error": error }));
}

/// The focus a frame is told of in `text`, when it differs from the last it heard of.
fn focus_change(known: &mut Option<bool>, text: &str) -> Option<bool> {
    let focused = said(text)["focused"] == true;
    (known.replace(focused) != Some(focused)).then_some(focused)
}

/// A main that badges each pane with two buttons and a status strip, and saves the click it hears. Its button `bad` fails.
fn badger() -> String {
    fake::script("main", || {
        |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Deliver("panes", _, text) => {
                for pane in said(text).as_array().unwrap() {
                    cx.call("setBadge", json!({ "paneId": pane["paneId"], "badge": {
                        "label": "hello", "tone": "success", "title": "Hi",
                        "actions": [{ "id": "go", "label": "Go", "primary": true }, { "id": "bad", "label": "Bad" }] } }));
                    cx.call("setPaneStatus", json!({ "paneId": pane["paneId"], "status": {
                        "items": [{ "label": "cpu", "value": "12%", "percent": 12, "tone": "warning" }],
                        "rows": [{ "label": "Load", "value": "low" }] } }));
                }
            }
            Hear::Deliver("action", token, text) => {
                let click = said(text);
                cx.save(
                    "clicked",
                    &json!({ "paneId": click["paneId"], "actionId": click["actionId"] }),
                );
                settled(
                    cx,
                    token,
                    (click["actionId"] == "bad").then(|| "It broke".to_owned()),
                );
            }
            _ => {}
        }
    })
}

fn install_badger(data: &Data) {
    data.install_script(
        "badger",
        json!({ "contributes": { "ui": ["badges", "status"] } }),
        &badger(),
        &[],
        "badger-scope",
    );
}

/// A page that saves whether it is focused under `key`.
fn saves_focus(key: &'static str) -> String {
    fake::script("page", move || {
        let mut known = None;
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Deliver("focus", _, text) = hear
                && let Some(focused) = focus_change(&mut known, text)
            {
                cx.save(key, &json!(focused));
            }
        }
    })
}

/// A main that saves whether it is focused, and opens the graph when it hears an action, counting how often it did.
fn graph_main() -> String {
    fake::script("main", || {
        let (mut known, mut opened, mut wait) = (None, 0, Pending::default());
        move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Deliver("focus", _, text) => {
                if let Some(focused) = focus_change(&mut known, text) {
                    cx.save("main", &json!(focused));
                }
            }
            Hear::Deliver("action", token, _) => wait.call(
                cx,
                "openView",
                json!({ "id": "graph", "newTab": false }),
                token,
            ),
            Hear::Deliver(kind, id, text) => {
                if let Some((token, answer)) = wait.answered(kind, id, text) {
                    if answer.is_ok() {
                        opened += 1;
                        cx.save("opened", &json!(opened));
                    }
                    settled(cx, token, answer.err());
                }
            }
            _ => {}
        }
    })
}

/// A page that says it runs an agent as soon as it starts, and saves what Wings answered under `agent`: null once it was
/// let.
fn agent_page() -> String {
    fake::script("page", || {
        let (mut wait, mut said) = (Pending::default(), false);
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if !std::mem::replace(&mut said, true) {
                let agent = json!({ "state": "working", "name": "Fix the checkout", "summary": "Running pnpm test" });
                wait.call(cx, "setAgent", json!({ "agent": agent }), ());
            }
            if let Hear::Deliver(kind, id, text) = hear
                && let Some(((), answer)) = wait.answered(kind, id, text)
            {
                cx.save("agent", &json!(answer.err()));
            }
        }
    })
}

/// A main that opens its `chat` view as a new tab when it hears an action, and saves what Wings answered under `opened`.
fn opens_a_tab_main() -> String {
    fake::script("main", || {
        let mut wait = Pending::default();
        move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Deliver("action", _, _) => wait.call(cx, "openView", json!({ "id": "chat", "newTab": true }), ()),
            Hear::Deliver(kind, id, text) => {
                if let Some(((), answer)) = wait.answered(kind, id, text) {
                    cx.save("opened", &answer.unwrap_or_else(|error| json!({ "error": error })));
                }
            }
            _ => {}
        }
    })
}

/// A plugin that opens a tab hears its id, the one `list_sessions` lists and `send_to_agent` takes, so an agent that had
/// Claude chat open a chat can message it without looking for it.
#[test]
fn opening_a_tab_answers_its_id() {
    let data = Data::temp();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"] }]);
    data.install_script("chatty", json!({ "contributes": { "views": views } }), &opens_a_tab_main(),
        &[("chat", &fake::idle("page"))], "chatty-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let host = window.read(|w, _| w.plugins[0].host.clone());
    host.send_action("0", "open", |_| {});
    until(&app, &mut window, "the main heard no answer", |_| data.saved("chatty", "chatty-scope", "opened").is_some());
    let tab = window.read(|w, _| format!("tab-{}", w.shown.plugin_tabs[0].id));
    assert_eq!(data.saved("chatty", "chatty-scope", "opened"), Some(json!({ "tabId": tab })));
}

#[test]
fn a_tab_whose_page_runs_an_agent_shows_with_the_agents_in_the_sidebar() {
    let data = Data::temp();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"] }]);
    data.install_script("chatty", json!({ "contributes": { "ui": ["agents"], "views": views } }), &fake::idle("main"),
        &[("chat", &agent_page())], "chatty-scope");
    data.install_script("quiet", json!({ "contributes": { "views": views } }), &fake::idle("main"),
        &[("chat", &agent_page())], "quiet-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.update(|w, window, cx| {
        assert!(w.open_plugin_view("chatty", "chat", None, window, cx));
        assert!(w.open_plugin_view("quiet", "chat", None, window, cx));
    });
    until(&app, &mut window, "chatty's page wasn't let say what its agent does", |_| {
        data.saved("chatty", "chatty-scope", "agent") == Some(json!(null))
    });
    until(&app, &mut window, "a page without \"agents\" in contributes.ui was let", |_| {
        data.saved("quiet", "quiet-scope", "agent").is_some_and(|error| error != json!(null))
    });
    let agents = window.read(|w, _| w.tab_agents());
    assert_eq!(agents.len(), 1);
    assert_eq!((agents[0].2.state.as_str(), agents[0].2.name.as_str()), ("working", "Fix the checkout"));
    assert!(window.update(|w, _, cx| w.agent_list(cx).is_some()), "the Agents list shows");
    // Plugins that see panes hear it as `onAgents` lists it, under the id `send_to_agent` takes.
    let entries = window.read(|w, _| w.agent_entries());
    assert_eq!((entries.len(), entries[0].tab.starts_with("tab-"), entries[0].name.as_str(), entries[0].state.as_str(), entries[0].mark.as_str()), (1, true, "Fix the checkout", "working", "claude"));
    // Its row goes with its tab.
    window.update(|w, window, cx| {
        let tab = w.shown.plugin_tabs.iter().position(|tab| tab.plugin == "chatty").unwrap();
        w.close_plugin_tab(tab, window, cx);
    });
    assert!(window.read(|w, _| w.tab_agents().is_empty()));
}

#[test]
fn a_tab_saves_the_agent_its_page_shows() {
    let data = Data::temp();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"] }]);
    data.install_script("chatty", json!({ "contributes": { "ui": ["agents"], "views": views }, "permissions": { "panes": ["claude --resume"] } }),
        &fake::idle("main"), &[("chat", &agent_page())], "chatty-saved");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.update(|w, window, cx| assert!(w.open_plugin_view("chatty", "chat", None, window, cx)));
    until(&app, &mut window, "the page never said what its agent does", |w| {
        w.shown.plugin_tabs.iter().any(|tab| tab.state.agent().is_some())
    });
    let (saved, shown) = window.read(|w, _| (w.shown.plugin_tabs[0].saved().agent, w.shown.plugin_tabs[0].state.agent().unwrap()));
    let want = crate::saved::SavedTabAgent { name: shown.name, mark: shown.mark, session_id: shown.session_id, opener: shown.opener };
    assert_eq!(saved, Some(want), "the Agents list shows it from this after a restart, before the page opens");
}

#[test]
fn a_saved_chats_row_opens_its_project_and_then_its_tab() {
    let data = Data::temp();
    let (project, other) = (data.root.join("project"), data.root.join("other"));
    let spaces: Vec<_> = [&project, &other]
        .iter()
        .map(|folder| {
            fs::create_dir_all(folder).unwrap();
            json!({ "id": folder, "name": folder.file_name().unwrap().to_string_lossy(), "path": folder })
        })
        .collect();
    fs::write(data.root.join("spaces.json"), serde_json::to_vec(&spaces).unwrap()).unwrap();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"] }]);
    data.install_script("chatty", json!({ "contributes": { "ui": ["agents"], "views": views }, "permissions": { "panes": ["claude --resume"] } }),
        &fake::idle("main"), &[("chat", &agent_page())], "chatty-row");
    let agent = crate::saved::SavedTabAgent { name: "Fix the login".into(), mark: None, session_id: None, opener: None };
    let chat = crate::saved::SavedPluginTab { plugin: "chatty".into(), view: "chat".into(), args: None, state: None, key: Some("0123456789abcdef".into()), agent: Some(agent), moved_from: None };
    let saved = crate::saved::SavedProject { plugin_tabs: vec![chat], ..Default::default() };
    crate::saved::save(&data.root.join("workspace.json"), &other.to_string_lossy(), saved, crate::saved::Settings::default()).unwrap();
    let (shown, data_root) = (project.clone(), data.root.clone());
    let (app, mut window) = open_plugins(&data, &Arc::default(), move |config| {
        config.project = shown;
        config.projects = Some(data_root.join("spaces.json"));
        config.state = Some(data_root.join("workspace.json"));
    });
    assert_eq!(window.read(|w, _| w.saved_tab_agents().len()), 1);
    window.update(|w, window, cx| w.open_saved_tab(other.clone(), "0123456789abcdef", window, cx));
    window.read(|w, _| {
        assert_eq!(w.project(), other);
        let tab = w.shown.plugin_tabs.iter().find(|tab| tab.state.key() == "0123456789abcdef").expect("the chat's page opened");
        assert_eq!(w.shown.active, crate::workspace::Active::Plugin(tab.id));
        assert!(w.saved_tab_agents().is_empty());
    });
    // The page runs and lists its agent itself.
    until(&app, &mut window, "the opened page never showed its agent", |w| !w.tab_agents().is_empty());
}

/// A chat that moved into a project not shown since launch goes back to the project it came from when that one is
/// removed, and the project's other pages close with it.
#[test]
fn a_moved_chat_not_opened_since_launch_goes_back_when_its_project_is_removed() {
    let data = Data::temp();
    let (project, other) = (data.root.join("project"), data.root.join("other"));
    let spaces: Vec<_> = [&project, &other]
        .iter()
        .map(|folder| {
            fs::create_dir_all(folder).unwrap();
            json!({ "id": folder, "name": folder.file_name().unwrap().to_string_lossy(), "path": folder })
        })
        .collect();
    fs::write(data.root.join("spaces.json"), serde_json::to_vec(&spaces).unwrap()).unwrap();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }]);
    data.install_script("chatty", json!({ "contributes": { "ui": ["agents"], "views": views }, "permissions": { "panes": ["claude --resume"] } }),
        &fake::idle("main"), &[("chat", &agent_page())], "chatty-row");
    let agent = crate::saved::SavedTabAgent { name: "Fix the login".into(), mark: None, session_id: None, opener: None };
    let tab = |key: &str, moved_from: Option<std::path::PathBuf>| crate::saved::SavedPluginTab {
        plugin: "chatty".into(), view: "chat".into(), args: None, state: None, key: Some(key.into()), agent: Some(agent.clone()), moved_from,
    };
    let saved = crate::saved::SavedProject { plugin_tabs: vec![tab("0123456789abcdef", Some(project.clone())), tab("fedcba9876543210", None)], ..Default::default() };
    crate::saved::save(&data.root.join("workspace.json"), &other.to_string_lossy(), saved, crate::saved::Settings::default()).unwrap();
    let (shown, data_root) = (project.clone(), data.root.clone());
    let (_app, mut window) = open_plugins(&data, &Arc::default(), move |config| {
        config.project = shown;
        config.projects = Some(data_root.join("spaces.json"));
        config.state = Some(data_root.join("workspace.json"));
    });
    assert!(window.read(|w, _| w.shown.plugin_tabs.is_empty() && w.parked.contains_key(other.as_path())));
    window.update(|w, window, cx| w.remove_project(other.clone(), window, cx));
    window.read(|w, _| {
        assert_eq!(w.project(), project);
        let keys: Vec<String> = w.shown.plugin_tabs.iter().map(|tab| tab.state.key()).collect();
        assert_eq!(keys, ["0123456789abcdef"]);
        assert_eq!(w.shown.plugin_tabs[0].state.project(), Some(project.clone()));
    });
}

/// How many times the main column, the title bar and the sidebar drew.
fn drawn(window: &TestAppWindow<Workspace>) -> (usize, usize, usize) {
    window.read(|w, cx| {
        let parts = w.parts.as_ref().expect("the pieces");
        (parts.main.read(cx).drawn, parts.title_bar.read(cx).drawn, parts.sidebar.read(cx).drawn)
    })
}

#[test]
fn a_tabs_agent_or_title_changing_draws_the_sidebar_and_tab_strip_and_not_the_main_column() {
    let data = Data::temp();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"] }]);
    data.install_script("chatty", json!({ "contributes": { "ui": ["agents"], "views": views }, "permissions": { "panes": ["claude --resume"] } }),
        &fake::idle("main"), &[("chat", &agent_page())], "chatty-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.update(|w, window, cx| assert!(w.open_plugin_view("chatty", "chat", None, window, cx)));
    until(&app, &mut window, "the page never said what its agent does", |w| {
        w.shown.plugin_tabs.iter().any(|tab| tab.state.agent().is_some())
    });
    app.run_until_parked();
    window.draw();
    let agent = |summary: &str| crate::page::plugin::TabAgent {
        state: "working".into(),
        name: "Fix the checkout".into(),
        summary: Some(summary.into()),
        asking: false,
        session_id: None,
        account: None,
        mark: None,
        opener: None,
    };
    let state = window.read(|w, _| w.shown.plugin_tabs[0].state.clone());
    let before = drawn(&window);
    state.set_agent(Some(agent("Reading the tests"))).unwrap();
    // Plugins that see panes hear it with no draw of the window's root, which the app makes only when it is notified: a
    // chat's card names this tab's agent, and its Open focuses it.
    let told = window.update(|w, _, cx| {
        w.tab_agent_changed(cx);
        w.plugins.iter().find(|installed| installed.id == "chatty").unwrap().host.agents_told()
    });
    let tab = window.read(|w, _| format!("tab-{}", w.shown.plugin_tabs[0].id));
    assert_eq!(told, [(tab, Some("Reading the tests".to_owned()))]);
    app.run_until_parked();
    window.draw();
    let after = drawn(&window);
    println!("[measure] agent change: main {} title bar {} sidebar {}", after.0 - before.0, after.1 - before.1, after.2 - before.2);
    assert_eq!(after.0, before.0, "an agent report drew the main column again");
    assert!(after.1 > before.1 && after.2 > before.2, "the tab strip and the Agents list didn't draw");
    state.set_title(Some("Renamed".into())).unwrap();
    app.run_until_parked();
    window.draw();
    let titled = drawn(&window);
    assert_eq!(titled.0, after.0, "a new title drew the main column again");
    assert!(titled.1 > after.1, "the tab strip didn't draw");
    assert_eq!(window.read(|w, _| w.shown.plugin_tabs[0].label().to_string()), "Renamed");
}

#[test]
fn a_project_section_changing_draws_the_sidebar_and_not_the_main_column() {
    use crate::page::plugin::SectionRow;
    let (_app, mut window) = open_sized(None, |_| {});
    window.draw();
    let project = window.read(|w, _| w.config.project.to_string_lossy().into_owned());
    let send = |window: &mut TestAppWindow<Workspace>, label: &str| {
        let rows = vec![SectionRow {
            id: "1".into(),
            label: label.into(),
            detail: None,
            badge: None,
            icon: None,
            mark: None,
            status: None,
            parent: None,
            view: "board".into(),
            args: None,
            select: None,
        }];
        let event = super::plugin_env::UiEvent::ProjectSection {
            plugin: "sectioner".into(),
            project: project.clone(),
            section: "issues".into(),
            rows: Some(rows),
        };
        window.update(|w, window, cx| w.apply_plugin_event(event, window, cx));
        window.draw();
    };
    send(&mut window, "One");
    let before = drawn(&window);
    send(&mut window, "Two");
    let after = drawn(&window);
    println!("[measure] section change: main {} title bar {} sidebar {}", after.0 - before.0, after.1 - before.1, after.2 - before.2);
    assert_eq!(after.0, before.0, "a section change drew the main column again");
    assert_eq!(after.1, before.1, "a section change drew the title bar again");
    assert!(after.2 > before.2, "the sidebar didn't draw");
}

/// A page that closes its own tab as it starts, in the second tab of it to start only.
fn closing_page() -> String {
    let started = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    fake::script("page", move || {
        let second = started.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 1;
        let mut asked = false;
        move |cx: &mut Cx<'_>, _: Hear<'_>| {
            if second && !std::mem::replace(&mut asked, true) {
                cx.call("closeTab", json!({}));
            }
        }
    })
}

#[test]
fn a_tabs_page_closes_its_own_tab_and_no_other() {
    let data = Data::temp();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }]);
    data.install_script("chatty", json!({ "contributes": { "views": views } }), &fake::idle("main"), &[("chat", &closing_page())], "chatty-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.update(|w, window, cx| {
        assert!(w.open_plugin_view("chatty", "chat", Some(json!({ "n": 1 })), window, cx));
        assert!(w.open_plugin_view("chatty", "chat", Some(json!({ "n": 2 })), window, cx));
    });
    until(&app, &mut window, "the page didn't close its tab", |w| w.shown.plugin_tabs.len() == 1);
    // The other tab of the same view stays.
    for _ in 0..20 {
        app.run_until_parked();
    }
    assert_eq!(window.read(|w, _| w.shown.plugin_tabs.len()), 1);
}

/// A page that names its own tab as it starts, over two lines, in the second tab of it to start only.
fn naming_page() -> String {
    let started = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    fake::script("page", move || {
        let second = started.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 1;
        let mut asked = false;
        move |cx: &mut Cx<'_>, _: Hear<'_>| {
            if second && !std::mem::replace(&mut asked, true) {
                cx.call("setTabTitle", json!({ "title": "Fix the\ncheckout" }));
            }
        }
    })
}

#[test]
fn a_tabs_page_names_its_own_tab_and_no_other() {
    let data = Data::temp();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }]);
    data.install_script("chatty", json!({ "contributes": { "views": views } }), &fake::idle("main"), &[("chat", &naming_page())], "chatty-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.update(|w, window, cx| {
        assert!(w.open_plugin_view("chatty", "chat", Some(json!({ "n": 1 })), window, cx));
        assert!(w.open_plugin_view("chatty", "chat", Some(json!({ "n": 2 })), window, cx));
    });
    // On one line, in place of the view's title.
    until(&app, &mut window, "the page didn't name its tab", |w| {
        w.shown.plugin_tabs.iter().any(|tab| tab.label().to_string() == "Fix the checkout")
    });
    for _ in 0..20 {
        app.run_until_parked();
    }
    let labels: Vec<String> = window.read(|w, _| w.shown.plugin_tabs.iter().map(|tab| tab.label().to_string()).collect());
    assert_eq!(labels.iter().filter(|label| *label == "Chat").count(), 1, "the other tab keeps its view's title: {labels:?}");
}

/// A sidebar page that names its header over two lines as it starts.
fn header_naming_page() -> String {
    fake::script("page", || {
        let mut asked = false;
        move |cx: &mut Cx<'_>, _: Hear<'_>| {
            if !std::mem::replace(&mut asked, true) {
                cx.call("setTabTitle", json!({ "title": "Quiz\nmod" }));
            }
        }
    })
}

#[test]
fn a_sidebars_page_names_its_own_header() {
    let data = Data::temp();
    data.install_script(
        "sider",
        json!({ "contributes": { "sidebars": [{ "id": "side", "title": "Side", "page": "dist/side.html" }, { "id": "other", "title": "Other", "page": "dist/other.html" }] } }),
        &fake::idle("main"),
        &[("side", &header_naming_page()), ("other", &side_page())],
        "sider-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.update(|w, _, cx| {
        w.show_sidebar("sider", "other", cx);
        w.show_sidebar("sider", "side", cx);
    });
    let title = |window: &TestAppWindow<Workspace>, id: &str| window.read(|w, cx| w.sidebar_pages[&("sider".to_owned(), id.to_owned())].read(cx).header_title());
    let deadline = Instant::now() + Duration::from_secs(10);
    while title(&window, "side").is_none() {
        assert!(Instant::now() < deadline, "the page didn't name its header");
        app.run_until_parked();
        window.draw();
        std::thread::sleep(Duration::from_millis(10));
    }
    // On one line, and no other sidebar's page is renamed.
    assert_eq!(title(&window, "side").as_deref(), Some("Quiz mod"));
    assert_eq!(title(&window, "other"), None);
}

/// A main that opens its view `approve` as a modal on the action `open`, and closes it on `close`.
fn modal_main() -> String {
    fake::script("main", || {
        let mut wait = Pending::default();
        move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Deliver("action", token, text) => {
                let (method, params) = match said(text)["actionId"].as_str() {
                    Some("open") => ("openView", json!({ "id": "approve", "as": "modal", "newTab": false })),
                    _ => ("closeView", json!({ "id": "approve" })),
                };
                wait.call(cx, method, params, token);
            }
            Hear::Deliver(kind, id, text) => {
                if let Some((token, answer)) = wait.answered(kind, id, text) {
                    settled(cx, token, answer.err());
                }
            }
            _ => {}
        }
    })
}

#[test]
fn a_view_that_opens_as_a_modal_shows_its_page_over_the_window_until_the_plugin_closes_it() {
    let data = Data::temp();
    data.install_script("asker", json!({ "contributes": {
        "views": [{ "id":"approve", "title":"Allow this?", "page":"dist/approve.html", "opens":["modal"], "width":560, "height":420 }]
    } }), &modal_main(), &[("approve", &saves_focus("approve"))], "asker-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let host = window.read(|w, _| w.plugins[0].host.clone());
    host.send_action("0", "open", |_| {});
    // It used to fail with "Native views don't open as modal yet", and an agent waited for an answer nobody was asked.
    until(&app, &mut window, "the modal did not open", |w| {
        w.plugin_ui.modal.is_some() && w.plugins[0].host.frames() == 2
    });
    host.send_action("0", "close", |_| {});
    until(&app, &mut window, "the modal did not close", |w| w.plugin_ui.modal.is_none());
    // Its page goes once the dialog has faded out.
    app.advance_clock(crate::ui::motion::POPUP_IN);
    until(&app, &mut window, "the modal's page kept running", |w| w.plugins[0].host.frames() == 1);
}

#[test]
fn graph_default_open_view_uses_an_owned_native_window_with_local_focus_and_cleanup() {
    let data = Data::temp();
    data.install_script("graph-window", json!({ "contributes": {
        "views": [{ "id":"graph", "title":"Commit graph", "page":"dist/graph.html", "opens":["window","modal"], "width":1100, "height":760 }],
        "sidebars": [{"id":"changes","title":"Changes","page":"dist/sidebar.html"}]
    } }), &graph_main(),
        &[("graph", &saves_focus("graph")), ("sidebar", &saves_focus("sidebar"))], "graph-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.update(|w, window, cx| {
        window.activate_window();
        w.show_sidebar("graph-window", "changes", cx);
    });
    until(&app, &mut window, "sidebar not focused", |_| {
        data.saved("graph-window", "graph-scope", "sidebar") == Some(json!(true))
    });
    let host = window.read(|w, _| w.plugins[0].host.clone());
    host.send_action("0", "graph", |_| {});
    until(&app, &mut window, "graph did not open", |w| {
        !w.plugin_ui.windows.is_empty()
    });
    let handle = window.read(|w, _| *w.plugin_ui.windows.values().next().unwrap());
    window.update(|_, _, cx| {
        handle
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
    });
    until(&app, &mut window, "graph page not focused", |_| {
        data.saved("graph-window", "graph-scope", "graph") == Some(json!(true))
    });
    until(
        &app,
        &mut window,
        "hidden primary sidebar still focused",
        |_| data.saved("graph-window", "graph-scope", "sidebar") == Some(json!(false)),
    );
    // Going from one Wings window to another can tell main "unfocused" and then "focused", and main hears them on its own
    // thread.
    until(&app, &mut window, "main lost focus to Wings' own window", |_| {
        data.saved("graph-window", "graph-scope", "main") == Some(json!(true))
    });
    assert_eq!(app.windows().len(), 2);
    host.send_action("0", "graph", |_| {});
    until(
        &app,
        &mut window,
        "second graph request did not complete",
        |_| data.saved("graph-window", "graph-scope", "opened") == Some(json!(2)),
    );
    assert_eq!(app.windows().len(), 2);
    window.update(|_, _, cx| {
        handle
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
    });
    until(&app, &mut window, "graph frame survived its window", |w| {
        w.plugins[0].host.frames() == 2 && w.plugin_ui.windows.is_empty()
    });
    window.update(|_, window, _| window.activate_window());
    until(
        &app,
        &mut window,
        "primary sidebar didn't regain focus",
        |_| data.saved("graph-window", "graph-scope", "sidebar") == Some(json!(true)),
    );
}

/// A main that opens a diff when it hears of a pane, fills it on an action and when asked to refresh, and saves that and
/// the close it hears of.
fn differ(patch: &'static str) -> String {
    enum Next {
        Opened,
        Refreshed(u32),
        Filled(u32),
    }
    fake::script("main", move || {
        let (mut wait, mut diff, mut started) = (Pending::default(), Value::Null, false);
        move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Deliver("diffRefresh", token, text) => wait.call(
                cx,
                "updateDiff",
                json!({ "id": said(text)["diffId"], "patch": patch }),
                Next::Refreshed(token),
            ),
            Hear::Deliver("diffClosed", _, text) => cx.save("closed", &said(text)["diffId"]),
            Hear::Deliver("action", token, _) => wait.call(
                cx,
                "updateDiff",
                json!({ "id": diff, "patch": patch }),
                Next::Filled(token),
            ),
            Hear::Deliver("panes", _, text) => {
                if !started && !said(text).as_array().unwrap().is_empty() {
                    started = true;
                    let opening =
                        json!({ "title": "Changes", "subtitle": "Working tree", "refresh": true });
                    wait.call(cx, "openDiff", opening, Next::Opened);
                }
            }
            Hear::Deliver(kind, id, text) => {
                let Some((next, answer)) = wait.answered(kind, id, text) else {
                    return;
                };
                match next {
                    Next::Opened => diff = answer.unwrap()["id"].clone(),
                    Next::Refreshed(token) | Next::Filled(token) => {
                        if answer.is_ok() {
                            let key = if matches!(next, Next::Refreshed(_)) {
                                "refreshed"
                            } else {
                                "filled"
                            };
                            cx.save(key, &json!(true));
                        }
                        settled(cx, token, answer.err());
                    }
                }
            }
            _ => {}
        }
    })
}

#[test]
fn central_diff_loads_selects_files_refreshes_and_closes_through_the_plugin_api() {
    let data = Data::temp();
    let patch = "diff --git a/one b/one\n--- a/one\n+++ b/one\n@@ -1 +1 @@\n-old\n+new\ndiff --git a/two b/two\nnew file mode 100644\n";
    data.install_script(
        "differ",
        json!({ "contributes": { "ui": ["diff"] } }),
        &differ(patch),
        &[],
        "diff-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    until(&app, &mut window, "loading diff never opened", |w| {
        w.plugin_ui.diff.is_some()
    });
    // It opens docked beside the terminal; the clicks below are where it is when it fills the window.
    window.update(|w, window, cx| w.expand_diff(true, window, cx));
    assert!(window.read(|w, cx| {
        w.plugin_ui
            .diff
            .as_ref()
            .unwrap()
            .0
            .read(cx)
            .view
            .update
            .patch
            .is_none()
    }));
    let host = window.read(|w, _| w.plugins[0].host.clone());
    host.send_action("0", "fill", |_| {});
    until(&app, &mut window, "diff never filled", |_| {
        data.saved("differ", "diff-scope", "filled") == Some(json!(true))
    });
    app.run_until_parked();
    window.draw();
    // The folder tree, which is kept for the next diff. Both files are at the top, so their rows stay put.
    window.simulate_click(point(px(263.0), px(95.0)), MouseButton::Left);
    assert!(window.read(|w, _| w.prefs.diff_tree));
    window.draw();
    window.simulate_click(point(px(80.0), px(162.0)), MouseButton::Left);
    assert_eq!(
        window.read(|w, cx| w
            .plugin_ui
            .diff
            .as_ref()
            .unwrap()
            .0
            .read(cx)
            .selected_file()),
        1
    );
    // Refresh, by its shortcut: the button's place depends on the toggles' label widths, which the test text system
    // doesn't measure like the real one.
    window.simulate_keystroke("cmd-r");
    until(&app, &mut window, "refresh did not reach main", |_| {
        data.saved("differ", "diff-scope", "refreshed") == Some(json!(true))
    });
    window.simulate_keystroke("escape");
    until(&app, &mut window, "diff stayed open", |w| {
        w.plugin_ui.diff.is_none()
    });
    until(&app, &mut window, "close event did not reach main", |_| {
        data.saved("differ", "diff-scope", "closed").is_some()
    });
    // The next diff opens with the kept choices.
    window.update(|w, window, cx| {
        w.prefs.diff_wrap = true;
        let view = crate::diff::View {
            id: "differ:again".into(),
            plugin_id: "differ".into(),
            sidebar: None,
            title: "Again".into(),
            subtitle: String::new(),
            cwd: String::new(),
            refresh: false,
            update: Default::default(),
        };
        w.open_diff_view(view, window, cx);
    });
    assert!(window.read(|w, cx| {
        let viewer = w.plugin_ui.diff.as_ref().unwrap().0.read(cx);
        viewer.tree && viewer.wrap
    }));
}

/// A main that opens a diff of `patch` with a review comment when it hears of a pane, and answers a reply typed under it by
/// adding it, or by failing when the reply is `fail`.
fn replier(patch: &'static str) -> String {
    enum Next {
        Opened,
        Replied(u32),
    }
    fn comment(
        id: u32,
        reply_to: Value,
        author: &str,
        body: Value,
        at: &str,
        can_reply: bool,
    ) -> Value {
        json!({ "id": id, "replyTo": reply_to, "path": "one", "line": 1, "side": "additions", "author": author,
            "body": body, "createdAt": at, "url": "", "canReply": can_reply })
    }
    fake::script("main", move || {
        let mut comments = vec![comment(
            1,
            Value::Null,
            "maria",
            json!("Why new?"),
            "2026-11-01T10:00:00Z",
            true,
        )];
        let (mut wait, mut started) = (Pending::default(), false);
        move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Deliver("reply", token, text) => {
                let reply = said(text);
                if reply["body"] == "fail" {
                    return settled(cx, token, Some("GitHub refused it".into()));
                }
                cx.save(
                    "reply",
                    &json!({ "replyTo": reply["replyTo"], "body": reply["body"] }),
                );
                comments.push(comment(
                    2,
                    reply["replyTo"].clone(),
                    "you",
                    reply["body"].clone(),
                    "2026-11-01T11:00:00Z",
                    false,
                ));
                let update = json!({ "id": reply["diffId"], "comments": comments });
                wait.call(cx, "updateDiff", update, Next::Replied(token));
            }
            Hear::Deliver("panes", _, text) => {
                if !started && !said(text).as_array().unwrap().is_empty() {
                    started = true;
                    let opening = json!({ "title": "PR", "patch": patch, "comments": comments });
                    wait.call(cx, "openDiff", opening, Next::Opened);
                }
            }
            Hear::Deliver(kind, id, text) => {
                if let Some((Next::Replied(token), answer)) = wait.answered(kind, id, text) {
                    settled(cx, token, answer.err());
                }
            }
            _ => {}
        }
    })
}

/// The desktop's review threads: a plugin's diff with comments opens with them, and a reply typed under one reaches the
/// plugin's `onReply`, whose error shows under the box with the text kept, and whose `updateDiff` adds the reply.
#[test]
fn a_reply_typed_under_a_review_comment_reaches_the_plugin() {
    let data = Data::temp();
    let patch = "diff --git a/one b/one\n--- a/one\n+++ b/one\n@@ -1 +1 @@\n-old\n+new\n";
    data.install_script(
        "differ",
        json!({ "contributes": { "ui": ["diff"] } }),
        &replier(patch),
        &[],
        "diff-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    until(
        &app,
        &mut window,
        "the diff with comments never opened",
        |w| w.plugin_ui.diff.is_some(),
    );
    window.update(|w, window, cx| w.expand_diff(true, window, cx));
    window.draw();
    let viewer = window.read(|w, _| w.plugin_ui.diff.as_ref().unwrap().0.clone());
    let reply = crate::ui::spot_at("diff-reply-1").expect("the thread's Reply button was drawn");
    window.simulate_click(reply.center(), MouseButton::Left);
    window.draw();
    window.simulate_input("fail");
    window.simulate_keystroke("cmd-enter");
    until(&app, &mut window, "the plugin's error never showed", |_| {
        app.read(|cx| viewer.read(cx).reply_error(1)).as_deref() == Some("GitHub refused it")
    });
    window.simulate_keystroke("cmd-a");
    window.simulate_input("Thanks, fixed.");
    window.simulate_keystroke("cmd-enter");
    until(
        &app,
        &mut window,
        "the reply never reached the plugin",
        |_| {
            data.saved("differ", "diff-scope", "reply")
                == Some(json!({ "replyTo": 1, "body": "Thanks, fixed." }))
        },
    );
    until(&app, &mut window, "the posted reply never showed", |_| {
        app.read(|cx| {
            let viewer = viewer.read(cx);
            !viewer.reply_open(1)
                && viewer
                    .view
                    .update
                    .comments
                    .as_ref()
                    .is_some_and(|c| c.len() == 2)
        })
    });
}

/// A plugin that may open diffs and does nothing of its own, so a test opens one from the tab it wants.
fn install_differ(data: &Data) {
    data.install_script(
        "differ",
        json!({ "contributes": { "ui": ["diff"] } }),
        &idle("main"),
        &[],
        "differ-scope",
    );
}

/// Opens a diff of two files from the tab on screen, as the plugin's `openDiff` does.
fn open_diff(window: &mut TestAppWindow<Workspace>) {
    let patch = "diff --git a/one b/one\n--- a/one\n+++ b/one\n@@ -1 +1 @@\n-old\n+new\ndiff --git a/two b/two\n--- a/two\n+++ b/two\n@@ -1 +1 @@\n-a\n+b\n";
    window.update(|w, window, cx| {
        let view = crate::diff::View {
            id: "differ:1".into(),
            plugin_id: "differ".into(),
            sidebar: None,
            title: "Changes".into(),
            subtitle: String::new(),
            cwd: String::new(),
            refresh: false,
            update: crate::diff::clean_update(&json!({ "patch": patch })).unwrap(),
        };
        w.open_diff_view(view, window, cx);
    });
    window.draw();
}

/// Where the diff was last drawn, inside its card's border when docked.
fn diff_at() -> gpui::Bounds<gpui::Pixels> {
    crate::ui::spot_at("diff").expect("the diff was drawn")
}

/// The right edge of the terminal of `pane`, as last drawn.
fn terminal_right(window: &TestAppWindow<Workspace>, pane: usize) -> f32 {
    window.read(|w, cx| {
        let drawn = w.terminal(pane).unwrap().read(cx).drawn_at().unwrap();
        drawn.right().as_f32()
    })
}

/// The desktop's `diffDocked`: the diff opens beside the tab on screen, which gives it its room, and shows only while
/// that tab does, kept while another is shown. Expand fills the window and Dock beside the tab goes back. Closing the
/// tab closes the diff.
#[test]
fn a_diff_docks_beside_the_tab_it_opened_from_and_shows_only_on_that_tab() {
    let data = Data::temp();
    install_differ(&data);
    let (_app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let full = terminal_right(&window, 0);
    let first = window.read(|w, _| w.active());
    open_diff(&mut window);
    // In the 1000 window the tab keeps its 320 beside the 272 sidebar, and the dock has what's left, under its 620.
    let width = 1000.0 - 272.0 - 320.0;
    let docked = (1000.0 - width + 1.0, 1000.0);
    let at = diff_at();
    assert_eq!((at.left().as_f32(), at.right().as_f32()), docked);
    assert_eq!(
        full - terminal_right(&window, 0),
        width,
        "the tab gives the dock its room"
    );
    // The keys stay with the terminal: the dock is no dialog.
    assert!(window.update(|w, window, cx| {
        gpui::Focusable::focus_handle(&w.terminal(0).unwrap(), cx).is_focused(window)
    }));

    // On another tab it's out of sight but kept, and it's back with its tab.
    press(&mut window, "t");
    window.draw();
    let second = window.read(|w, _| w.shown.terminals[1].layout.panes()[0]);
    assert_eq!(terminal_right(&window, second), full);
    assert!(window.read(|w, _| w.plugin_ui.diff.is_some()));
    window.update(|w, window, cx| w.show(first, window, cx));
    window.draw();
    assert_eq!(full - terminal_right(&window, 0), width);

    // Expand fills the window, and Dock beside the tab goes back.
    let expand = crate::ui::spot_at("diff-expand").unwrap().center();
    window.simulate_click(expand, MouseButton::Left);
    window.draw();
    assert_eq!(
        diff_at(),
        gpui::Bounds::new(point(px(0.0), px(0.0)), size(px(1000.0), px(640.0)))
    );
    let dock = crate::ui::spot_at("diff-dock").unwrap().center();
    window.simulate_click(dock, MouseButton::Left);
    window.draw();
    let at = diff_at();
    assert_eq!((at.left().as_f32(), at.right().as_f32()), docked);

    // The dock is too narrow for the code beside its file list, so it starts without it; the toggle opens it by hand,
    // and shuts it, which stays shut for the next diff.
    assert_eq!(crate::ui::spot_at("diff-code").unwrap().left(), at.left());
    let toggle = crate::ui::spot_at("diff-files-toggle").unwrap().center();
    window.simulate_click(toggle, MouseButton::Left);
    window.draw();
    assert_eq!(crate::ui::spot_at("diff-code").unwrap().left(), at.left() + px(224.0));
    let toggle = crate::ui::spot_at("diff-files-toggle").unwrap().center();
    window.simulate_click(toggle, MouseButton::Left);
    window.draw();
    assert!(!window.read(|w, _| w.prefs.diff_dock_files));
    assert_eq!(crate::ui::spot_at("diff-code").unwrap().left(), at.left());

    // Closing the tab it docks beside closes it.
    window.update(|w, window, cx| w.close_tab_of(first, window, cx));
    window.draw();
    assert!(window.read(|w, _| w.plugin_ui.diff.is_none()));
}

/// A window with no room for the dock beside the tab's 320 shows the diff filling it, with no button to dock, rather than
/// squeezing the terminal to a sliver; given room, the diff docks again.
#[test]
fn a_window_too_narrow_for_the_dock_shows_the_diff_filling_it() {
    let data = Data::temp();
    install_differ(&data);
    let (_app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.simulate_resize(size(px(800.0), px(640.0)));
    window.draw();
    open_diff(&mut window);
    window.draw();
    // 800 less the 272 sidebar leaves the tab's 320 and only 232 for the dock, under its 360.
    assert_eq!(
        diff_at(),
        gpui::Bounds::new(point(px(0.0), px(0.0)), size(px(800.0), px(640.0)))
    );
    window.read(|w, cx| {
        let viewer = w.plugin_ui.diff.as_ref().unwrap().0.read(cx);
        assert!(
            !viewer.docked && !viewer.can_dock,
            "no Expand or Dock button"
        );
    });

    // With the sidebar hidden there is room again, and it docks.
    window.update(|w, _, cx| w.toggle_docked(cx));
    window.draw();
    window.draw();
    window.read(|w, cx| {
        assert_eq!(w.diff_shown(), Some(super::diff::Shown::Docked));
        assert!(w.plugin_ui.diff.as_ref().unwrap().0.read(cx).docked);
    });
}

/// Opens the sidebar `side` of the `sider` plugin and lets it finish sliding in.
fn open_side(app: &gpui::TestApp, window: &mut TestAppWindow<Workspace>) {
    window.update(|w, _, cx| w.show_sidebar("sider", "side", cx));
    settle_slide(app, window);
}

fn settle_slide(app: &gpui::TestApp, window: &mut TestAppWindow<Workspace>) {
    window.draw();
    app.advance_clock(crate::ui::motion::SLIDE * 2);
    app.run_until_parked();
    window.draw();
}

/// The shell's grid once it holds still: the shell refits to its pane off the test's clock (on opening, then again
/// when a sidebar narrows the pane), so a busy machine needs real time before the size is the one the pane gives.
fn settled_grid(app: &gpui::TestApp, window: &mut TestAppWindow<Workspace>) -> (usize, usize) {
    let grid = |window: &TestAppWindow<Workspace>| window.read(|w, cx| w.terminal(0).unwrap().read(cx).grid());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let (mut last, mut same) = (grid(window), 0);
    while same < 8 && std::time::Instant::now() < deadline {
        settle_slide(app, window);
        std::thread::sleep(std::time::Duration::from_millis(25));
        let now = grid(window);
        same = if now == last { same + 1 } else { 0 };
        last = now;
    }
    last
}

/// Opens a diff the way the plugin's `openDiff` does when its sidebar asked for it, `from` being the sidebar it names.
fn open_diff_from(window: &mut TestAppWindow<Workspace>, from: &str) {
    let patch = "diff --git a/one b/one\n--- a/one\n+++ b/one\n@@ -1 +1 @@\n-old\n+new\ndiff --git a/two b/two\n--- a/two\n+++ b/two\n@@ -1 +1 @@\n-a\n+b\n";
    window.update(|w, window, cx| {
        let view = crate::diff::View {
            id: "sider:1".into(),
            plugin_id: "sider".into(),
            sidebar: Some(from.into()),
            title: "Changes".into(),
            subtitle: String::new(),
            cwd: String::new(),
            refresh: false,
            update: crate::diff::clean_update(&json!({ "patch": patch })).unwrap(),
        };
        w.open_diff_view(view, window, cx);
    });
}

/// A diff a sidebar opens shows in the sidebar's place, as wide as the dock's width and floating over the panes: they
/// keep their size and their shell isn't resized when it opens or when Back closes it. Back returns the sidebar's page,
/// the same one that kept running underneath, at its own width.
#[test]
fn a_diff_from_a_sidebar_shows_in_its_place_over_the_panes_and_back_returns_the_sidebar() {
    let data = Data::temp();
    install_sider(&data);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.draw();
    open_side(&app, &mut window);
    let key = ("sider".to_owned(), "side".to_owned());
    let page = window.read(|w, _| w.sidebar_pages[&key].entity_id());
    let (right, cells) = (terminal_right(&window, 0), settled_grid(&app, &mut window));

    open_diff_from(&mut window, "side");
    settle_slide(&app, &mut window);
    window.read(|w, cx| {
        assert_eq!(w.diff_shown(), Some(super::diff::Shown::Sidebar));
        let viewer = w.plugin_ui.diff.as_ref().unwrap().0.read(cx);
        assert!(viewer.docked && viewer.back && !viewer.can_dock);
    });
    // The dock's 620, less the line on its left; flat to the window's edge.
    let at = diff_at();
    assert_eq!(at.right().as_f32() - at.left().as_f32(), 620.0 - 1.0);
    assert_eq!(at.right().as_f32(), 1000.0);
    assert_eq!(terminal_right(&window, 0), right, "the panes keep their size");
    assert_eq!(settled_grid(&app, &mut window), cells);

    let back = crate::ui::spot_at("diff-back").unwrap().center();
    window.simulate_click(back, MouseButton::Left);
    settle_slide(&app, &mut window);
    window.read(|w, _| {
        assert!(w.plugin_ui.diff.is_none() && w.diff_shown().is_none());
        assert_eq!(w.right.only(), Some(&key));
        assert_eq!(w.sidebar_pages[&key].entity_id(), page);
        assert_eq!(w.right_width(px(1000.0)), super::right_edge::INITIAL_WIDTH);
    });
    assert_eq!(terminal_right(&window, 0), right);
    assert_eq!(settled_grid(&app, &mut window), cells);
}

#[test]
fn escape_in_a_sidebar_diff_goes_back_to_the_sidebar() {
    let data = Data::temp();
    install_sider(&data);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.draw();
    open_side(&app, &mut window);
    open_diff_from(&mut window, "side");
    window.draw();
    window.simulate_keystroke("escape");
    until(&app, &mut window, "diff stayed open", |w| {
        w.plugin_ui.diff.is_none()
    });
    assert!(window.read(|w, _| !w.right.is_empty()));
}

/// A window with no room for the widened sidebar beside a sliver of the panes shows the diff filling it.
#[test]
fn a_narrow_window_shows_a_sidebar_diff_filling_it() {
    let data = Data::temp();
    install_sider(&data);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.simulate_resize(size(px(600.0), px(640.0)));
    window.draw();
    open_side(&app, &mut window);
    open_diff_from(&mut window, "side");
    settle_slide(&app, &mut window);
    // 600 less the 272 sidebar and the 64 sliver is under the dock's 360.
    let at = diff_at();
    assert_eq!((at.left().as_f32(), at.right().as_f32()), (1.0, 600.0));
}

/// A diff goes with the sidebar it replaced: with that sidebar closed it is gone, and one that names a sidebar that
/// isn't open docks beside the tab as any other.
#[test]
fn a_sidebar_diff_closes_with_its_sidebar_and_one_from_a_closed_sidebar_docks() {
    let data = Data::temp();
    install_sider(&data);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.draw();
    open_diff_from(&mut window, "side");
    window.draw();
    assert_eq!(
        window.read(|w, _| w.diff_shown()),
        Some(super::diff::Shown::Docked)
    );
    open_side(&app, &mut window);
    open_diff_from(&mut window, "side");
    window.draw();
    assert_eq!(
        window.read(|w, _| w.diff_shown()),
        Some(super::diff::Shown::Sidebar)
    );
    window.update(|w, _, cx| {
        w.right.clear();
        cx.notify();
    });
    window.draw();
    assert!(window.read(|w, _| w.plugin_ui.diff.is_none()));
}

/// The dock's left edge drags within the desktop's `SIDES.diff`, leaving the tab its 320, and the width is written once
/// the pointer is released and comes back on the next launch, as the sidebars' do.
#[test]
fn dragging_the_docked_diffs_edge_resizes_it_within_its_limits_and_saves_when_it_is_released() {
    use super::diff::{INITIAL_WIDTH, MAX_WIDTH, MIN_WIDTH};
    let data = Data::temp();
    install_differ(&data);
    let dir = crate::projects::test_dir("diff-resize");
    let file = dir.join("workspace.json");
    // Wide enough for the widest dock beside the sidebar and the tab's 320.
    let wide = 2400.0;
    let open = || {
        let (app, mut window) = open_sized(Some(size(px(wide), px(640.0))), |config| {
            config.plugins = Some(data.paths());
            config.state = Some(file.clone());
        });
        window.draw();
        open_diff(&mut window);
        (app, window)
    };
    let width = |window: &TestAppWindow<Workspace>| window.read(|w, _| w.plugin_ui.diff_dock.width);
    let saved = || crate::saved::load_settings(&file).diff_width;
    // From the gap left of the dock drawn `drawn` wide, to `to`.
    let drag = |window: &mut TestAppWindow<Workspace>, drawn: f32, to: f32| {
        window.simulate_mouse_down(point(px(wide - drawn - 4.0), px(300.0)), MouseButton::Left);
        window.draw();
        window.simulate_event(gpui::MouseMoveEvent {
            position: point(px(to), px(300.0)),
            pressed_button: Some(MouseButton::Left),
            modifiers: gpui::Modifiers::default(),
        });
    };
    let release = |window: &mut TestAppWindow<Workspace>, at: f32| {
        window.simulate_mouse_up(point(px(at), px(300.0)), MouseButton::Left);
        window.draw();
    };

    let (_app, mut window) = open();
    assert_eq!(width(&window), INITIAL_WIDTH);
    let before = saved();
    // It follows the pointer by how far it moved, and nothing is written until the pointer is released.
    let from = wide - INITIAL_WIDTH - 4.0;
    drag(&mut window, INITIAL_WIDTH, from - 100.0);
    assert_eq!((width(&window), saved()), (INITIAL_WIDTH + 100.0, before));
    release(&mut window, from - 100.0);
    assert_eq!(saved(), Some(INITIAL_WIDTH + 100.0));
    let at = diff_at();
    assert_eq!(at.left().as_f32(), wide - INITIAL_WIDTH - 100.0 + 1.0);

    drag(&mut window, INITIAL_WIDTH + 100.0, 0.0);
    release(&mut window, 0.0);
    assert_eq!((width(&window), saved()), (MAX_WIDTH, Some(MAX_WIDTH)));
    drag(&mut window, MAX_WIDTH, wide);
    release(&mut window, wide);
    assert_eq!((width(&window), saved()), (MIN_WIDTH, Some(MIN_WIDTH)));

    // The next launch starts at the saved width, and a width outside the limits starts over.
    drop((window, _app));
    {
        let (_app, window) = open();
        assert_eq!(width(&window), MIN_WIDTH);
    }
    std::fs::write(&file, r#"{"version":1,"diff_width":20.0,"projects":{}}"#).unwrap();
    let (_app, window) = open();
    assert_eq!(width(&window), INITIAL_WIDTH);
    drop((window, _app));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Dragging the dock's edge changes the size of the pane area on every frame of the drag, but the shell is given its
/// new size once, when the panes hold still, as with the sidebars' edges.
#[test]
fn dragging_the_docked_diffs_edge_resizes_the_terminal_once_when_it_settles() {
    let data = Data::temp();
    install_differ(&data);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let grid = |window: &TestAppWindow<Workspace>| {
        window.read(|w, cx| w.terminal(0).unwrap().read(cx).grid())
    };
    // Real time for the shell's thread to take each size, fake time for the app's timers.
    let settle = |window: &mut TestAppWindow<Workspace>| {
        for _ in 0..15 {
            app.advance_clock(Duration::from_millis(100));
            app.run_until_parked();
            window.draw();
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    open_diff(&mut window);
    settle(&mut window);
    let (before, start) = (grid(&window), terminal_right(&window, 0));
    // The dock has the 408 the 1000 window leaves it beside the 272 sidebar, so it can only get narrower: the pointer
    // goes right, from the gap left of the dock.
    let mut x = 1000.0 - 408.0 - 4.0;
    window.simulate_mouse_down(point(px(x), px(300.0)), MouseButton::Left);
    let (mut grids, mut frames, mut drawn, mut slowest) =
        (vec![before], 0, Duration::ZERO, Duration::ZERO);
    // 20 frames of 16ms, the pointer 2 points further right each: the dock stops at its 360.
    for _ in 0..20 {
        x += 2.0;
        window.simulate_event(gpui::MouseMoveEvent {
            position: point(px(x), px(300.0)),
            pressed_button: Some(MouseButton::Left),
            modifiers: gpui::Modifiers::default(),
        });
        app.advance_clock(Duration::from_millis(16));
        app.run_until_parked();
        let begun = Instant::now();
        window.draw();
        let took = begun.elapsed();
        frames += 1;
        drawn += took;
        slowest = slowest.max(took);
        grids.push(grid(&window));
    }
    window.simulate_mouse_up(point(px(x), px(300.0)), MouseButton::Left);
    settle(&mut window);
    grids.push(grid(&window));
    grids.dedup();
    let gained = terminal_right(&window, 0) - start;
    eprintln!(
        "[measure] docked diff drag: {frames} frames, {:.2} ms a frame on average, {:.2} ms at most, the panes gained {gained} points, grids {grids:?}",
        drawn.as_secs_f64() * 1000.0 / frames as f64,
        slowest.as_secs_f64() * 1000.0,
    );
    assert_eq!(gained, 40.0, "the panes follow the pointer");
    assert_eq!(
        grids.len(),
        2,
        "one resize of the shell, not one a frame: {grids:?}"
    );
}

/// A frame that saves what it knew of its focus when it started and every change of it since, under `key`.
fn tracks_focus(name: &'static str, key: &'static str) -> String {
    fake::script(name, move || {
        let (mut initial, mut known, mut states) = (false, None, Vec::new());
        move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Start => initial = cx.link().focused(),
            Hear::Deliver("focus", _, text) => {
                if let Some(focused) = focus_change(&mut known, text) {
                    states.push(focused);
                    cx.save(
                        key,
                        &json!({ "initial": initial, "focused": focused, "states": states }),
                    );
                }
            }
            _ => {}
        }
    })
}

#[test]
fn plugin_frame_focus_follows_tabs_sidebars_projects_and_window_activation() {
    let data = Data::temp();
    let alpha = data.root.join("focus-alpha");
    let beta = data.root.join("focus-beta");
    fs::create_dir_all(&alpha).unwrap();
    fs::create_dir_all(&beta).unwrap();
    let projects = data.root.join("focus-projects.json");
    fs::write(
        &projects,
        json!([
            { "id": alpha, "name": "Alpha", "path": alpha },
            { "id": beta, "name": "Beta", "path": beta }
        ])
        .to_string(),
    )
    .unwrap();
    let (one, two, side, other, main) = (
        tracks_focus("page", "one"),
        tracks_focus("page", "two"),
        tracks_focus("page", "side"),
        tracks_focus("page", "other"),
        tracks_focus("main", "main"),
    );
    data.install_script("visibility", json!({ "contributes": {
        "views": [
            { "id": "one", "title": "One", "page": "dist/one.html", "opens": ["tab"], "newTab": true },
            { "id": "two", "title": "Two", "page": "dist/two.html", "opens": ["tab"], "newTab": true }
        ],
        "sidebars": [
            { "id": "side", "title": "Side", "page": "dist/side.html" },
            { "id": "other", "title": "Other", "page": "dist/other.html" }
        ]
    } }), &main, &[("one", &one), ("two", &two), ("side", &side), ("other", &other)], "visibility-scope");
    let (mut app, mut window) = open_plugins(&data, &Arc::default(), |config| {
        config.project = alpha.clone();
        config.projects = Some(projects);
    });
    window.update(|_, window, _| window.activate_window());
    let focused =
        |app: &TestApp, window: &mut TestAppWindow<Workspace>, key: &str, expected: bool| {
            until(
                app,
                window,
                &format!("{key} never became focused={expected}"),
                |_| {
                    data.saved("visibility", "visibility-scope", key)
                        .is_some_and(|value| value["focused"] == expected)
                },
            );
        };
    focused(&app, &mut window, "main", true);
    window.update(|w, window, cx| {
        assert!(w.open_plugin_view("visibility", "one", None, window, cx));
    });
    focused(&app, &mut window, "one", true);
    assert_eq!(
        data.saved("visibility", "visibility-scope", "one").unwrap()["initial"],
        false
    );
    window.update(|w, window, cx| {
        assert!(w.open_plugin_view("visibility", "two", None, window, cx));
    });
    focused(&app, &mut window, "one", false);
    focused(&app, &mut window, "two", true);
    window.update(|w, _, cx| w.show_sidebar("visibility", "side", cx));
    focused(&app, &mut window, "side", true);
    window.update(|w, _, cx| w.show_sidebar("visibility", "other", cx));
    focused(&app, &mut window, "side", false);
    focused(&app, &mut window, "other", true);
    window.update(|w, window, cx| w.switch_project(beta.clone(), window, cx));
    focused(&app, &mut window, "two", false);
    focused(&app, &mut window, "other", true);
    window.update(|w, window, cx| w.switch_project(alpha, window, cx));
    focused(&app, &mut window, "two", true);
    struct Elsewhere;
    impl gpui::Render for Elsewhere {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }
    let mut elsewhere = app.open_window(|_, _| Elsewhere);
    elsewhere.update(|_, window, _| window.activate_window());
    for key in ["main", "two", "other"] {
        focused(&app, &mut window, key, false);
    }
    window.update(|_, window, _| window.activate_window());
    for key in ["main", "two", "other"] {
        focused(&app, &mut window, key, true);
    }
    for key in ["one", "side"] {
        focused(&app, &mut window, key, false);
    }
    window.update(|w, _, cx| {
        w.right.clear();
        w.sync_plugin_visibility(cx);
    });
    focused(&app, &mut window, "other", false);
    assert_eq!(window.read(|w, _| w.plugins[0].host.frames()), 5);
    window.update(|w, window, cx| w.close_plugin_tab(1, window, cx));
    until(&app, &mut window, "closed page retained its frame", |w| {
        w.plugins[0].host.frames() == 4
    });
    focused(&app, &mut window, "one", true);
}

/// A page that shows `text`, in the tree Cyclops' pages draw.
pub(super) fn text_page(text: &str) -> String {
    let text = text.to_owned();
    fake::page("page", move |_| {
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Text", "children": [{ "id": 2, "type": "#text", "text": text }] }] })
    })
}

/// Cyclops' title bar button: its running timer as a label by the button, and its popover page while you point at it.
#[test]
fn a_sidebar_shows_its_label_and_its_popover_page_while_you_point_at_its_button() {
    let data = Data::temp();
    let (sidebar, popover) = (text_page("In the sidebar"), text_page("In the popover"));
    data.install_script(
        "timer",
        json!({ "contributes": { "sidebars": [{ "id": "tracker", "title": "Cyclops", "page": "dist/sidebar.html",
            "popover": { "page": "dist/popover.html", "width": 360, "height": 240 } }] } }),
        &fake::script("main", || {
            |cx: &mut Cx<'_>, hear: Hear<'_>| {
                if let Hear::Start = hear {
                    cx.call("setSidebarLabel", json!({ "sidebarId": "tracker", "label": "1:05:00", "tone": "warning" }));
                }
            }
        }),
        &[("sidebar", &sidebar), ("popover", &popover)],
        "timer-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let key = ("timer".to_owned(), "tracker".to_owned());
    until(&app, &mut window, "the label never came", |w| {
        w.plugin_ui.labels.contains_key(&key)
    });
    window.read(|w, _| {
        let label = &w.plugin_ui.labels[&key];
        assert_eq!(label.text, "1:05:00");
        assert_eq!(
            super::plugin_ui::tone_dot(label.tone),
            crate::theme::working()
        );
    });
    // Pointing at the button shows the popover after its delay, with the popover's own page.
    window.update(|w, window, cx| w.hover_popover(key.clone(), false, true, window, cx));
    app.advance_clock(Duration::from_millis(250));
    window.read(|w, _| assert_eq!(w.plugin_ui.popover.open, None, "not at once"));
    app.advance_clock(Duration::from_millis(60));
    window.read(|w, _| assert_eq!(w.plugin_ui.popover.open.as_ref(), Some(&key)));
    let shown = window.read(|w, _| w.plugin_ui.popover.pages[&key].0.clone());
    let deadline = Instant::now() + Duration::from_secs(10);
    while !window.read(|_, cx| shown.read(cx).text().contains("In the popover")) {
        assert!(Instant::now() < deadline, "the popover page never drew");
        app.run_until_parked();
        window.draw();
        std::thread::sleep(Duration::from_millis(10));
    }
    // Moving from the button onto the popover keeps it; leaving both closes it, and its page stays loaded, hidden.
    window.update(|w, window, cx| {
        w.hover_popover(key.clone(), false, false, window, cx);
        w.hover_popover(key.clone(), true, true, window, cx);
    });
    app.advance_clock(Duration::from_millis(300));
    window.read(|w, _| assert_eq!(w.plugin_ui.popover.open.as_ref(), Some(&key)));
    window.update(|w, window, cx| w.hover_popover(key.clone(), true, false, window, cx));
    app.advance_clock(Duration::from_millis(210));
    window.read(|w, _| assert_eq!(w.plugin_ui.popover.open, None));
    window.read(|w, _| assert!(w.plugin_ui.popover.pages.contains_key(&key)));
    // Not over its own open sidebar.
    window.update(|w, _, cx| w.show_sidebar("timer", "tracker", cx));
    window.update(|w, window, cx| w.hover_popover(key.clone(), false, true, window, cx));
    app.advance_clock(Duration::from_millis(400));
    window.read(|w, _| assert_eq!(w.plugin_ui.popover.open, None));
    // Two minutes out of view, its page is dropped, and the next show loads it again.
    app.advance_clock(Duration::from_secs(121));
    window.read(|w, _| assert!(!w.plugin_ui.popover.pages.contains_key(&key)));
}

/// Draws, then loops until it is stopped.
fn stops() -> String {
    struct Stops;
    impl Guest for Stops {
        fn start(&mut self, cx: &mut Cx<'_>) {
            cx.render(&json!({ "id": 0, "type": "#root", "children": [
                { "id": 1, "type": "Text", "children": [{ "id": 2, "type": "#text", "text": "Up" }] }] }));
            cx.later(300);
        }
        fn timer(&mut self, cx: &mut Cx<'_>, _id: u32) {
            cx.stop("the page ran for too long and was stopped");
        }
    }
    fake::source("page", || Box::new(Stops))
}

/// A sidebar's page is kept for as long as the app runs, so one that stopped stayed stopped, its buttons dead, as
/// Cyclops' did. It starts again in the panel by itself.
#[test]
fn a_sidebar_page_that_stopped_starts_again_in_the_panel_by_itself() {
    let data = Data::temp();
    let sidebar = stops();
    data.install_script(
        "timer",
        json!({ "contributes": { "sidebars": [{ "id": "tracker", "title": "Cyclops", "page": "dist/sidebar.html" }] } }),
        &idle("main"),
        &[("sidebar", &sidebar)],
        "timer-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let key = ("timer".to_owned(), "tracker".to_owned());
    window.update(|w, _, cx| w.show_sidebar("timer", "tracker", cx));
    let first = window.read(|w, _| w.sidebar_pages[&key].clone());
    let wait = |window: &mut TestAppWindow<Workspace>, what: &str, done: &dyn Fn(&crate::page::PageView) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !window.read(|w, cx| done(w.sidebar_pages[&key].read(cx))) {
            assert!(Instant::now() < deadline, "{what}");
            app.run_until_parked();
            window.draw();
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    wait(&mut window, "the page never drew", &|page| page.text().contains("Up"));
    wait(&mut window, "the page was never stopped", &|page| page.stopped());
    app.advance_clock(Duration::from_secs(2));
    // The same page in the same place, drawn again and running.
    wait(&mut window, "the page never started again", &|page| page.text().contains("Up") && !page.stopped());
    assert_eq!(first.entity_id(), window.read(|w, _| w.sidebar_pages[&key].entity_id()));
    window.read(|w, _| assert_eq!(w.right.only(), Some(&key)));
}

/// One of the tasks Cyclops' task field offers, as a chip.
fn chip(task: &str) -> Value {
    let id = task.len();
    json!({ "id": id, "type": "Button", "props": { "chip": true, "pressed": false, "onClick": format!("{id}:onClick") },
        "children": [{ "id": 100 + id, "type": "#text", "text": task }] })
}

/// Cyclops' popover: a project select over a task field, whose chips set the task, and what it holds.
fn popover_page() -> String {
    let mut text = String::new();
    fake::page("page", move |event| {
        if let Some((handler, payload)) = event {
            text = match handler {
                "3:onChange" => payload["value"].as_str().unwrap_or_default().to_owned(),
                _ => "Checkout redesign".into(),
            };
        }
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 9, "type": "Text", "children": [{ "id": 10, "type": "#text", "text": "No timer running" }] },
            { "id": 4, "type": "Select", "props": { "label": "Project", "value": "a",
                "options": [{ "value": "a", "label": "Alpha" }, { "value": "b", "label": "Beta" }] } },
            { "id": 1, "type": "Stack", "props": { "gap": "s" }, "children": [
                { "id": 3, "type": "TextInput", "props": { "label": "Task", "value": text, "onChange": "3:onChange" } },
                { "id": 5, "type": "Row", "props": { "gap": "s", "wrap": true },
                    "children": [chip("Code review"), chip("Checkout redesign")] }] },
            { "id": 7, "type": "Text", "children": [{ "id": 8, "type": "#text", "text": format!("Task={text}.") }] }] })
    })
}

/// Typing in Cyclops' popover, or picking from a list or menu in it, keeps it open: gpui reads a key press as the
/// pointer leaving, and a field or menu in use holds it even once the pointer goes, as does a press on a list drawn past
/// the card. It goes when the keyboard leaves it with the pointer away, or on a press elsewhere.
#[test]
fn a_popover_stays_open_while_you_type_in_it_or_use_its_menu() {
    let data = Data::temp();
    let page = popover_page();
    data.install_script(
        "timer",
        json!({ "contributes": { "sidebars": [{ "id": "tracker", "title": "Cyclops", "page": "dist/sidebar.html",
            "popover": { "page": "dist/popover.html", "width": 360, "height": 160 } }] } }),
        &idle("main"),
        &[("sidebar", &page), ("popover", &page)],
        "timer-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    // gpui tells focus listeners only about an active window's focus.
    window.update(|_, window, _| window.activate_window());
    let key = ("timer".to_owned(), "tracker".to_owned());
    let open = |window: &mut TestAppWindow<Workspace>| {
        window.read(|w, _| w.plugin_ui.popover.open.is_some())
    };
    let point_at_button = |app: &TestApp, window: &mut TestAppWindow<Workspace>| {
        window.update(|w, window, cx| w.hover_popover(key.clone(), false, true, window, cx));
        app.advance_clock(Duration::from_millis(310));
        assert!(open(window), "pointing at the button never showed it");
    };
    point_at_button(&app, &mut window);
    let popover = window.read(|w, _| w.popover_page("timer", "tracker").unwrap());
    let deadline = Instant::now() + Duration::from_secs(10);
    let field = loop {
        app.run_until_parked();
        window.draw();
        if let Some(focus) = window.read(|_, cx| popover.read(cx).first_input_focus(cx)) {
            break focus;
        }
        assert!(
            Instant::now() < deadline,
            "the popover never drew its field"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    // The pointer moves from the button onto the card, and you type in its field.
    let card = crate::ui::spot_at("plugin-popover").expect("the card was drawn");
    window.update(|w, window, cx| w.hover_popover(key.clone(), false, false, window, cx));
    window.simulate_mouse_move(card.center());
    window.draw();
    window.update(|_, window, cx| field.focus(window, cx));
    window.draw();
    window.simulate_input("re");
    let shows = |app: &TestApp, window: &mut TestAppWindow<Workspace>, text: &str| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !window.read(|_, cx| popover.read(cx).text().contains(text)) {
            assert!(Instant::now() < deadline, "the page never showed {text}");
            app.run_until_parked();
            window.draw();
            std::thread::sleep(Duration::from_millis(10));
        }
        window.draw();
    };
    shows(&app, &mut window, "Task=re.");
    app.advance_clock(Duration::from_millis(300));
    assert!(open(&mut window), "typing in it closed it");
    // The keyboard leaves it with the pointer still on it, which typing didn't move: it stays.
    window.update(|_, window, cx| window.blur(cx));
    window.draw();
    app.advance_clock(Duration::from_millis(300));
    assert!(open(&mut window), "it closed under the pointer");
    window.update(|_, window, cx| field.focus(window, cx));
    window.draw();
    // The pointer leaves while the field has the keyboard: it stays.
    let away = point(card.left() - px(40.0), card.bottom() + px(40.0));
    window.simulate_mouse_move(away);
    window.draw();
    app.advance_clock(Duration::from_millis(300));
    assert!(open(&mut window), "leaving it while typing closed it");
    // A press on the field's list, drawn past the card, picks from it and keeps it.
    let row = crate::ui::spot_at("combobox-option:Checkout redesign").expect("the list was drawn");
    assert!(!card.contains(&row.center()), "the list ends in the card");
    window.simulate_click(row.center(), MouseButton::Left);
    shows(&app, &mut window, "Task=Checkout redesign.");
    assert!(open(&mut window), "a press on its list closed it");
    window.simulate_mouse_move(away);
    window.draw();
    // The keyboard leaves it with the pointer away: it goes.
    window.update(|_, window, cx| window.blur(cx));
    window.draw();
    app.advance_clock(Duration::from_millis(210));
    assert!(!open(&mut window), "it stayed once the keyboard left");

    // A menu of its page is open, which may reach past the card: the pointer leaving keeps it.
    point_at_button(&app, &mut window);
    window
        .update(|_, _, cx| popover.update(cx, |page, cx| assert!(page.open_select("Project", cx))));
    window.draw();
    window.update(|w, window, cx| w.hover_popover(key.clone(), false, false, window, cx));
    app.advance_clock(Duration::from_millis(300));
    assert!(open(&mut window), "leaving it with its menu open closed it");
    // A press on the card keeps it; one elsewhere closes it.
    window.simulate_click(
        point(card.right() - px(20.0), card.top() + px(8.0)),
        MouseButton::Left,
    );
    window.draw();
    assert!(open(&mut window), "a press on the card closed it");
    window.simulate_click(away, MouseButton::Left);
    window.draw();
    assert!(!open(&mut window), "a press elsewhere left it open");
}

/// What wings-plugin-ui/native's `Combobox` renders: the field, and the tasks that match it as chips.
fn combobox_page() -> String {
    let mut text = String::new();
    fake::page("page", move |event| {
        match event {
            Some(("3:onChange", payload)) => {
                text = payload["value"].as_str().unwrap_or_default().to_owned()
            }
            Some((handler, _)) => {
                text = if handler.starts_with("11:") {
                    "Code review"
                } else {
                    "Checkout redesign"
                }
                .to_owned()
            }
            None => {}
        }
        let tasks = ["Code review", "Checkout redesign"]
            .into_iter()
            .filter(|task| task.to_lowercase().contains(&text.to_lowercase()));
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Stack", "props": { "gap": "s" }, "children": [
                { "id": 3, "type": "TextInput", "props": { "label": "Task", "value": text, "onChange": "3:onChange" } },
                { "id": 4, "type": "Row", "props": { "gap": "s", "wrap": true }, "children": tasks.map(chip).collect::<Vec<_>>() }] },
            { "id": 7, "type": "Text", "children": [{ "id": 8, "type": "#text", "text": format!("Task={text}.") }] }] })
    })
}

/// Cyclops' task field, which lists recent tasks over the page as you type. In the popover under the title bar button,
/// itself a card drawn over the window, the list is drawn over the card and a click on it picks a task. On the right,
/// where a page is drawn again only when it changes, Escape takes the list away and Down and Enter pick.
#[test]
fn a_combobox_lists_its_options_over_the_popover_and_the_sidebar_page() {
    let data = Data::temp();
    let page = combobox_page();
    data.install_script(
        "timer",
        json!({ "contributes": { "sidebars": [{ "id": "tracker", "title": "Cyclops", "page": "dist/sidebar.html",
            "popover": { "page": "dist/popover.html", "width": 360, "height": 300 } }] } }),
        &idle("main"),
        &[("sidebar", &page), ("popover", &page)],
        "timer-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let shows = |app: &TestApp,
                 window: &mut TestAppWindow<Workspace>,
                 page: &gpui::Entity<crate::page::PageView>,
                 text: &str| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !window.read(|_, cx| page.read(cx).text().contains(text)) {
            assert!(Instant::now() < deadline, "the page never showed {text}");
            app.run_until_parked();
            window.draw();
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let type_in = |app: &TestApp,
                   window: &mut TestAppWindow<Workspace>,
                   page: &gpui::Entity<crate::page::PageView>| {
        let focus = window
            .read(|_, cx| page.read(cx).first_input_focus(cx))
            .expect("a field");
        window.update(|_, window, cx| focus.focus(window, cx));
        window.draw();
        window.simulate_input("re");
        shows(app, window, page, "Task=re.");
        window.draw();
    };

    window.update(|w, _, cx| w.shot_popover("timer", "tracker", cx));
    until(&app, &mut window, "the popover never opened", |w| {
        w.popover_page("timer", "tracker").is_some()
    });
    let popover = window.read(|w, _| w.popover_page("timer", "tracker").unwrap());
    shows(&app, &mut window, &popover, "Task=.");
    type_in(&app, &mut window, &popover);
    let row = crate::ui::spot_at("combobox-option:Checkout redesign").expect("the list was drawn");
    window.simulate_click(row.center(), MouseButton::Left);
    shows(&app, &mut window, &popover, "Task=Checkout redesign.");
    window.read(|w, _| assert!(w.plugin_ui.popover.open.is_some()));

    window.update(|w, _, cx| w.shot_sidebar("timer", "tracker", cx));
    until(&app, &mut window, "the sidebar never opened", |w| {
        w.sidebar_page("timer", "tracker").is_some()
    });
    let sidebar = window.read(|w, _| w.sidebar_page("timer", "tracker").unwrap());
    shows(&app, &mut window, &sidebar, "Task=.");
    type_in(&app, &mut window, &sidebar);
    let row = crate::ui::spot_at("combobox-option:Code review").expect("the list was drawn");
    window.simulate_keystroke("escape");
    window.draw();
    // The list is gone: a press where its first task was picks nothing.
    window.simulate_click(row.center(), MouseButton::Left);
    std::thread::sleep(Duration::from_millis(100));
    app.run_until_parked();
    window.draw();
    window.read(|_, cx| assert!(sidebar.read(cx).text().contains("Task=re.")));
    // Typing brings it back, and the keyboard picks.
    window.simulate_input("v");
    shows(&app, &mut window, &sidebar, "Task=rev.");
    window.simulate_keystroke("down");
    window.simulate_keystroke("enter");
    shows(&app, &mut window, &sidebar, "Task=Code review.");
}

/// Cyclops' popover shares the window with the panes behind it: Tab goes round its fields and never out to them.
#[test]
fn tab_goes_round_a_popovers_fields_and_stays_in_it() {
    let data = Data::temp();
    let page = fake::page("page", |_| {
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 3, "type": "TextInput", "props": { "label": "Start", "type": "time", "value": "" } },
            { "id": 4, "type": "TextInput", "props": { "label": "End", "type": "time", "value": "" } }] })
    });
    data.install_script(
        "timer",
        json!({ "contributes": { "sidebars": [{ "id": "tracker", "title": "Cyclops", "page": "dist/sidebar.html",
            "popover": { "page": "dist/popover.html", "width": 360, "height": 300 } }] } }),
        &idle("main"),
        &[("sidebar", &page), ("popover", &page)],
        "timer-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.update(|w, _, cx| w.shot_popover("timer", "tracker", cx));
    until(&app, &mut window, "the popover never opened", |w| {
        w.popover_page("timer", "tracker").is_some()
    });
    let popover = window.read(|w, _| w.popover_page("timer", "tracker").unwrap());
    let deadline = Instant::now() + Duration::from_secs(10);
    let first = loop {
        app.run_until_parked();
        window.draw();
        if let Some(focus) = window.read(|_, cx| popover.read(cx).first_input_focus(cx)) {
            break focus;
        }
        assert!(
            Instant::now() < deadline,
            "the popover never drew its fields"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    window.update(|_, window, cx| first.focus(window, cx));
    window.draw();
    let page = popover.entity_id().to_string();
    for key in ["tab", "tab", "tab", "shift-tab", "shift-tab", "shift-tab"] {
        window.simulate_keystroke(key);
        window.draw();
        window.update(|_, window, _| {
            let inside = window
                .context_stack()
                .iter()
                .any(|context| context.get("plugin-page").is_some_and(|id| **id == page));
            assert!(inside, "{key} took focus out of the popover");
        });
    }
}

/// A main that, on an action, picks an account for `project`, turns another's shared setup off and opens a pane in a third,
/// and saves that it did or what refused it.
fn picker(project: PathBuf) -> String {
    #[derive(Clone, Copy)]
    enum Step {
        Pick,
        Share,
        Open,
    }
    fake::script("main", move || {
        let (project, mut wait) = (project.clone(), Pending::default());
        move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Deliver("action", token, _) => wait.call(
                cx,
                "setClaudeAccount",
                json!({ "projectId": project, "name": "wings-picked" }),
                (Step::Pick, token),
            ),
            Hear::Deliver(kind, id, text) => {
                let Some(((step, token), answer)) = wait.answered(kind, id, text) else {
                    return;
                };
                match (answer, step) {
                    (Err(error), _) => {
                        cx.save("failed", &json!(error));
                        settled(cx, token, None);
                    }
                    (Ok(_), Step::Pick) => wait.call(
                        cx,
                        "shareClaudeSetup",
                        json!({ "name": "wings-shared", "on": false }),
                        (Step::Share, token),
                    ),
                    (Ok(_), Step::Share) => wait.call(
                        cx,
                        "openPane",
                        json!({ "command": null, "args": [], "cwd": null, "placement": "tab", "claudeAccount": "wings-started" }),
                        (Step::Open, token),
                    ),
                    (Ok(_), Step::Open) => {
                        cx.save("done", &json!(true));
                        settled(cx, token, None);
                    }
                }
            }
            _ => {}
        }
    })
}

/// As on the desktop, Wings goes into a named account's Claude Code when a plugin picks the account for a project, opens
/// a pane in it, or turns its shared setup on or off. Whether Wings may (you didn't disconnect it) is the system's.
#[test]
fn picking_a_claude_account_connects_wings_into_it() {
    let data = Data::temp();
    let project = data.root.join("project");
    fs::create_dir_all(&project).unwrap();
    data.install_script(
        "picker",
        json!({ "permissions": { "panes": [], "claudeAccounts": true } }),
        &picker(project.clone()),
        &[],
        "picker-scope",
    );
    let system = Arc::new(FakeSystem::default());
    let (app, mut window) = open_plugins(&data, &system, |config| config.project = project.clone());
    let host = window.read(|w, _| w.plugins[0].host.clone());
    host.send_action("0", "pick", |_| {});
    until(&app, &mut window, "the plugin never finished", |_| {
        data.saved("picker", "picker-scope", "done").is_some()
            || data.saved("picker", "picker-scope", "failed").is_some()
    });
    assert_eq!(data.saved("picker", "picker-scope", "failed"), None);
    assert_eq!(
        *system.connected.lock().unwrap(),
        ["wings-picked", "wings-shared", "wings-started"]
    );
    // Each after its folder and shared setup, which the fake made instead of your home folder.
    assert_eq!(
        *system.prepared.lock().unwrap(),
        ["wings-picked", "wings-started"]
    );
}

/// A main that, on an action, opens a pane in the Claude account `wings-native-test` and saves the pane or what refused it.
/// On an action, which the test sends once the fake system is in place: never the real one, which makes the folder.
fn starter() -> String {
    fake::script("main", || {
        let mut wait = Pending::default();
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            match hear {
            Hear::Deliver("action", token, _) => wait.call(
                cx,
                "openPane",
                json!({ "command": null, "args": [], "cwd": null, "placement": "tab", "claudeAccount": "wings-native-test" }),
                token,
            ),
            Hear::Deliver(kind, id, text) => {
                if let Some((token, answer)) = wait.answered(kind, id, text) {
                    match answer {
                        Ok(pane) => cx.save("opened", &pane),
                        Err(error) => cx.save("failed", &json!(error)),
                    }
                    settled(cx, token, None);
                }
            }
            _ => {}
        }
        }
    })
}

/// The Claude accounts plugin's "Start Claude as": the pane's shell runs under the account picked, not the project's.
#[test]
fn a_pane_opened_with_a_claude_account_runs_its_shell_under_that_account() {
    let data = Data::temp();
    let project = data.root.join("project");
    fs::create_dir_all(&project).unwrap();
    data.install_script(
        "starter",
        json!({ "permissions": { "panes": [], "claudeAccounts": true } }),
        &starter(),
        &[],
        "starter-scope",
    );
    let system = Arc::new(FakeSystem::default());
    let state = data.root.join("workspace.json");
    let (app, mut window) = open_plugins(&data, &system, |config| {
        config.project = project.clone();
        config.state = Some(state.clone());
    });
    let host = window.read(|w, _| w.plugins[0].host.clone());
    host.send_action("0", "start", |_| {});
    until(&app, &mut window, "the pane never opened", |_| {
        data.saved("starter", "starter-scope", "opened").is_some()
            || data.saved("starter", "starter-scope", "failed").is_some()
    });
    assert_eq!(data.saved("starter", "starter-scope", "failed"), None);
    // Made ready by the fake system, so nothing was made in your home folder.
    assert_eq!(*system.prepared.lock().unwrap(), ["wings-native-test"]);
    let pane: usize = data.saved("starter", "starter-scope", "opened").unwrap()["paneId"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    wait_for_prompt(&app, &window, pane);
    let terminal = window.read(|w, _| w.terminal(pane).unwrap());
    window.update(|_, _, cx| {
        terminal.update(cx, |view, cx| {
            view.write_input("echo account-''dir:$CLAUDE_CONFIG_DIR\r", cx)
        })
    });
    let expected = format!(
        "account-dir:{}",
        wings_spaces::claude_accounts::dir(Some("wings-native-test")).display()
    );
    let deadline = Instant::now() + super::tests::THREAD_BOUND;
    loop {
        let output = window.read(|_, cx| terminal.read(cx).recent_output());
        if String::from_utf8_lossy(&output).contains(&expected) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the shell never printed {expected}"
        );
        app.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
    drop((app, window));

    // Relaunched, the pane comes back under that account, and so does its shell, not under the project's.
    let (app, mut window) = open_plugins(&data, &system, |config| {
        config.project = project.clone();
        config.state = Some(state.clone());
    });
    let restored = window.read(|w, _| {
        let account = |pane: &super::Pane| pane.claude_account.clone();
        w.panes.values().filter_map(account).collect::<Vec<_>>()
    });
    assert_eq!(
        restored,
        [wings_spaces::claude_accounts::AccountPick {
            name: Some("wings-native-test".into())
        }]
    );
    let pane = window.read(|w, _| {
        *w.panes
            .iter()
            .find(|(_, pane)| pane.claude_account.is_some())
            .unwrap()
            .0
    });
    let terminal = window.read(|w, _| w.terminal(pane).unwrap());
    window.update(|_, _, cx| {
        terminal.update(cx, |view, cx| {
            view.write_input("echo account-''dir:$CLAUDE_CONFIG_DIR\r", cx)
        })
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while !String::from_utf8_lossy(&window.read(|_, cx| terminal.read(cx).recent_output()))
        .contains(&expected)
    {
        assert!(
            Instant::now() < deadline,
            "the restored shell never printed {expected}"
        );
        app.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Plugins the desktop installed from a release built before native pages existed (Changes 0.7.0 and Cyclops 0.8.3 from
/// GitHub): on and approved, with no `dist/native`. The sidebar lists them as needing an update instead of hiding them.
#[test]
fn a_plugin_on_without_a_native_build_is_listed_in_the_sidebar_as_needing_an_update() {
    let data = Data::temp();
    data.install_script(
        "desktop-only",
        json!({ "contributes": { "sidebars": [{ "id": "s", "title": "S", "page": "dist/s.html" }] } }),
        &idle("main"),
        &[("s", &idle("page"))],
        "desktop-only-scope",
    );
    fs::remove_dir_all(data.paths().dir.join("desktop-only/dist/native")).unwrap();
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    app.run_until_parked();
    window.update(|w, _, cx| {
        assert!(w.plugins.is_empty(), "nothing to run here");
        let waiting: Vec<_> = w
            .plugins_without_native_build()
            .into_iter()
            .map(|(id, ..)| id)
            .collect();
        assert_eq!(waiting, ["desktop-only"]);
        assert!(
            w.plugin_list(cx).is_some(),
            "the Plugins section shows for it"
        );
    });
    window.draw();
}

/// A plugin built for JavaScript, with only `dist/native/main.js`, starts no frame: Settings → Plugins labels it and the
/// sidebar says it needs an update.
#[test]
fn a_plugin_with_only_a_javascript_build_starts_nothing_and_says_it_needs_an_update() {
    let data = Data::temp();
    let dir = data.install_script(
        "js-only",
        json!({ "contributes": { "sidebars": [{ "id": "s", "title": "S", "page": "dist/s.html" }] } }),
        &idle("main"),
        &[("s", &idle("page"))],
        "js-only-scope",
    );
    for stem in ["main", "s"] {
        fs::remove_file(dir.join(format!("dist/native/{stem}.wasm"))).unwrap();
        fs::write(dir.join(format!("dist/native/{stem}.js")), "wings.render('{}');").unwrap();
    }
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    app.run_until_parked();
    window.update(|w, _, cx| {
        assert!(w.plugins.is_empty(), "no frame starts");
        assert_eq!(
            w.plugins_without_native_build(),
            [("js-only".to_owned(), "Plugin js-only".to_owned(), true)]
        );
        let view = w.plugin_views().remove(0);
        assert_eq!(w.plugin_status(&view), "On · Built for JavaScript");
        assert!(w.plugin_list(cx).is_some());
    });
    window.draw();
}

/// Saves `error` as the reason a main failed.
fn failed(cx: &Cx<'_>, error: String) {
    cx.save("failed", &json!(error));
}

/// A main that saves the projects it hears of, and opens a pane in `cwd` on the right when it hears of a pane, badges it
/// and saves it, or what refused it.
fn opener(cwd: PathBuf) -> String {
    #[derive(Clone)]
    enum Step {
        Open,
        Badge(Value),
    }
    fake::script("main", move || {
        let (cwd, mut opened, mut wait) = (cwd.clone(), false, Pending::default());
        move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Deliver("projects", _, text) => cx.save("projects", &said(text)),
            Hear::Deliver("panes", _, text) => {
                if !said(text).as_array().unwrap().is_empty() && !opened {
                    opened = true;
                    let plan =
                        json!({ "command": null, "args": [], "cwd": cwd, "placement": "right" });
                    wait.call(cx, "openPane", plan, Step::Open);
                }
            }
            Hear::Deliver(kind, id, text) => match wait.answered(kind, id, text) {
                Some((Step::Open, Ok(pane))) => {
                    let badge = json!({ "paneId": pane["paneId"], "badge": { "label": "Opened" } });
                    wait.call(cx, "setBadge", badge, Step::Badge(pane));
                }
                Some((Step::Badge(pane), Ok(_))) => cx.save("opened", &json!({ "pane": pane })),
                Some((_, Err(error))) => failed(cx, error),
                None => {}
            },
            _ => {}
        }
    })
}

#[test]
fn a_plugin_opens_a_real_pane_and_hears_the_workspace_projects() {
    let data = Data::temp();
    let project = data.root.join("project");
    fs::create_dir_all(project.join("sub")).unwrap();
    let cwd = project.join("sub").canonicalize().unwrap();
    data.install_script(
        "opener",
        json!({ "permissions": { "panes": [] }, "contributes": { "ui": ["badges"] } }),
        &opener(cwd.clone()),
        &[],
        "opener-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |config| {
        config.project = project.clone()
    });
    until(&app, &mut window, "the pane never opened", |_| {
        data.saved("opener", "opener-scope", "opened").is_some()
            || data.saved("opener", "opener-scope", "failed").is_some()
    });
    assert_eq!(data.saved("opener", "opener-scope", "failed"), None);
    let result = data.saved("opener", "opener-scope", "opened").unwrap();
    let pane: usize = result["pane"]["paneId"].as_str().unwrap().parse().unwrap();
    // setBadge resolves before the window has applied the badge.
    until(&app, &mut window, "the badge never showed", |w| {
        w.plugin_ui
            .badges
            .get(&pane)
            .is_some_and(|badges| badges.contains_key("opener"))
    });
    window.read(|w, cx| {
        assert_eq!(w.panes.len(), 2);
        assert_eq!(w.shown.terminals[0].focused, pane);
        assert_eq!(w.plugin_ui.badges[&pane]["opener"].label, "Opened");
        assert_eq!(w.terminal(pane).unwrap().read(cx).cwd(), Some(cwd));
    });
    assert_eq!(
        data.saved("opener", "opener-scope", "projects").unwrap()[0]["path"],
        json!(project)
    );
}

/// A main that makes a worktree when it hears of a pane, opens a pane in it and saves both, or what refused it.
fn maker() -> String {
    #[derive(Clone)]
    enum Step {
        Make,
        Open(Value),
    }
    fake::script("main", || {
        let (mut started, mut wait) = (false, Pending::default());
        move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Deliver("panes", _, text) => {
                if !said(text).as_array().unwrap().is_empty() && !started {
                    started = true;
                    wait.call(
                        cx,
                        "createWorktree",
                        json!({ "branch": "wings/one" }),
                        Step::Make,
                    );
                }
            }
            Hear::Deliver(kind, id, text) => match wait.answered(kind, id, text) {
                Some((Step::Make, Ok(made))) => {
                    let plan = json!({ "command": null, "args": [], "cwd": made["path"], "placement": "tab" });
                    wait.call(cx, "openPane", plan, Step::Open(made));
                }
                Some((Step::Open(made), Ok(pane))) => {
                    cx.save("made", &json!({ "made": made, "pane": pane }))
                }
                Some((_, Err(error))) => failed(cx, error),
                None => {}
            },
            _ => {}
        }
    })
}

#[test]
fn a_worktree_a_plugin_makes_is_listed_under_its_project_and_is_a_project_the_next_pane_can_open_in()
 {
    let data = Data::temp();
    let dir = crate::projects::test_dir("window-worktree");
    let repo = crate::projects::test_repo(&dir);
    let list = dir.join("spaces.json");
    let spaces = json!([{ "id": repo, "name": "app", "path": repo, "worktreeSetup": "true" }]);
    fs::write(&list, spaces.to_string()).unwrap();
    data.install_script(
        "maker",
        json!({ "permissions": { "panes": [], "worktrees": true } }),
        &maker(),
        &[],
        "maker-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |config| {
        config.project = repo.clone();
        config.projects = Some(list.clone());
    });
    until(&app, &mut window, "the worktree was never made", |_| {
        data.saved("maker", "maker-scope", "made").is_some()
            || data.saved("maker", "maker-scope", "failed").is_some()
    });
    assert_eq!(data.saved("maker", "maker-scope", "failed"), None);
    let made = data.saved("maker", "maker-scope", "made").unwrap();
    let tree = dir.join("app-worktrees/wings-one");
    assert_eq!(made["made"], json!({ "projectId": tree, "path": tree }));
    window.read(|w, _| {
        let rows: Vec<_> = w
            .projects
            .iter()
            .map(|p| (p.name.as_str(), p.child))
            .collect();
        assert_eq!(rows, [("app", false), ("wings-one", true)]);
        // The pane opened in the worktree, which is now the project on screen, and took its setup line.
        assert_eq!(w.project(), tree);
        assert_eq!(w.spaces.take_setup(&tree), None);
    });
    // Saved in the native list; the plugin's pane is the one the worktree's project shows.
    let saved: Vec<serde_json::Value> = serde_json::from_slice(&fs::read(&list).unwrap()).unwrap();
    assert_eq!(saved[1]["parent"], json!(repo));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_plugins_badge_and_status_show_on_the_pane_and_a_click_on_a_button_reaches_the_plugin() {
    let data = Data::temp();
    install_badger(&data);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    until(
        &app,
        &mut window,
        "the badge and the strip never showed",
        |w| w.plugin_ui.badges.contains_key(&0) && w.plugin_ui.statuses.contains_key(&0),
    );
    window.read(|w, _| {
        let badge = &w.plugin_ui.badges[&0]["badger"];
        assert_eq!(
            (badge.label.as_str(), badge.title.as_deref()),
            ("hello", Some("Hi"))
        );
        let status = &w.plugin_ui.statuses[&0]["badger"];
        assert_eq!(status.items[0].value, "12%");
        assert!(w.badge_card.is_none());
    });

    // The pill is the last thing before the pane's four 28px buttons, on the right of a 30px header 76px down.
    window.draw();

    window.simulate_click(point(px(854.0), px(91.0)), MouseButton::Left);
    window.draw();
    assert_eq!(
        window.read(|w, _| w.badge_card.as_ref().map(|c| (c.pane, c.plugin.clone()))),
        Some((0, "badger".into()))
    );
    // The card's first button is the primary one: a click asks the plugin's main, which saves what it heard.
    window.simulate_click(point(px(572.0), px(172.0)), MouseButton::Left);
    until(
        &app,
        &mut window,
        "the plugin never heard the click",
        |_| data.saved("badger", "badger-scope", "clicked").is_some(),
    );
    assert_eq!(
        data.saved("badger", "badger-scope", "clicked"),
        Some(json!({ "paneId": "0", "actionId": "go" }))
    );
    until(&app, &mut window, "the button stayed busy", |w| {
        w.badge_card
            .as_ref()
            .is_some_and(|card| card.pending.is_none())
    });
    assert!(window.read(|w, _| w.badge_card.as_ref().unwrap().error.is_none()));

    // A click on the pill again closes the card; one outside it does too.
    window.simulate_click(point(px(854.0), px(91.0)), MouseButton::Left);
    assert!(window.read(|w, _| w.badge_card.is_none()));
    window.simulate_click(point(px(854.0), px(91.0)), MouseButton::Left);
    assert!(window.read(|w, _| w.badge_card.is_some()));
    window.simulate_click(point(px(500.0), px(400.0)), MouseButton::Left);
    assert!(window.read(|w, _| w.badge_card.is_none()));
}

#[test]
fn a_button_whose_listener_throws_shows_its_message_in_the_card() {
    let data = Data::temp();
    install_badger(&data);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    until(&app, &mut window, "the badge never showed", |w| {
        w.plugin_ui.badges.contains_key(&0)
    });
    window.update(|w, _, cx| {
        w.toggle_badge_card(0, "badger".into(), cx);
        w.run_badge_action(0, "badger".into(), "bad".into(), cx);
    });
    until(&app, &mut window, "the error never showed", |w| {
        w.badge_card
            .as_ref()
            .is_some_and(|card| card.error.is_some())
    });
    window.read(|w, _| {
        let card = w.badge_card.as_ref().unwrap();
        assert_eq!(card.error.as_deref(), Some("It broke"));
        assert_eq!(card.pending, None);
    });
    // The next click clears it while it waits.
    window.update(|w, _, cx| w.run_badge_action(0, "badger".into(), "go".into(), cx));
    until(&app, &mut window, "the second click never settled", |w| {
        w.badge_card
            .as_ref()
            .is_some_and(|card| card.pending.is_none() && card.error.is_none())
    });
    window.draw();
}

#[test]
fn a_closed_panes_badge_strip_and_card_go_with_it() {
    let data = Data::temp();
    install_badger(&data);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    press(&mut window, "d");
    until(&app, &mut window, "both panes never got a badge", |w| {
        w.plugin_ui.badges.len() == 2 && w.plugin_ui.statuses.len() == 2
    });
    window.update(|w, _, cx| w.toggle_badge_card(1, "badger".into(), cx));
    press(&mut window, "w");
    window.draw();
    window.read(|w, _| {
        assert_eq!(w.plugin_ui.badges.keys().copied().collect::<Vec<_>>(), [0]);
        assert_eq!(
            w.plugin_ui.statuses.keys().copied().collect::<Vec<_>>(),
            [0]
        );
        assert!(w.badge_card.is_none());
    });
}

/// A main that saves every list of panes it is told of.
fn watcher() -> String {
    fake::script("main", || {
        let mut heard = Vec::new();
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Deliver("panes", _, text) = hear {
                heard.push(said(text));
                cx.save("panes", &json!(heard));
            }
        }
    })
}

/// A main that saves every project on screen it is told of.
fn project_watcher() -> String {
    fake::script("main", || {
        let mut heard = Vec::new();
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Deliver("project", _, text) = hear {
                heard.push(said(text));
                cx.save("project", &json!(heard));
            }
        }
    })
}

/// A Claude chat tab isn't a pane, so with it on screen no pane is focused: the project plugins hear carries the tab's
/// folder, and drops it once a terminal is on screen again. The Changes sidebar showed wings while the chat on screen
/// worked in another repo.
#[test]
fn plugins_hear_the_folder_of_a_page_tab_on_screen() {
    let data = Data::temp();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }]);
    data.install_script("watcher", json!({ "contributes": { "views": views } }), &project_watcher(), &[("chat", &fake::idle("chat"))], "watcher-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let last = || data.saved("watcher", "watcher-scope", "project").and_then(|heard| heard.as_array()?.last().cloned());
    until(&app, &mut window, "the plugin was never told the project", |_| last().is_some());
    assert!(last().unwrap()["folder"].is_null(), "a terminal on screen: no folder of its own");
    let folder = data.root.join("elsewhere").to_string_lossy().into_owned();
    window.update(|w, window, cx| assert!(w.open_plugin_view("watcher", "chat", Some(json!({ "cwd": folder })), window, cx)));
    until(&app, &mut window, "the chat tab's folder never reached the plugin", |_| last().is_some_and(|project| project["folder"] == json!(folder)));
    let project = window.read(|w, _| w.config.project.clone());
    assert_eq!(last().unwrap()["path"], json!(project), "still the project on screen");
    window.update(|w, window, cx| {
        let terminal = w.shown.terminals[0].id;
        w.show(Active::Terminal(terminal), window, cx);
    });
    until(&app, &mut window, "the folder stayed after a terminal came back", |_| last().is_some_and(|project| project["folder"].is_null()));
}

#[test]
fn plugins_are_told_the_panes_as_the_desktop_lists_them_when_they_change() {
    let data = Data::temp();
    data.install_script("watcher", json!({}), &watcher(), &[], "watcher-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let saved = || {
        data.saved("watcher", "watcher-scope", "panes")
            .unwrap_or(json!([]))
    };
    until(
        &app,
        &mut window,
        "the plugin was never told of the pane",
        |_| !saved().as_array().unwrap().is_empty(),
    );
    let project = window.read(|w, _| w.config.project.clone());
    let name = project.file_name().unwrap().to_string_lossy().into_owned();
    let first = saved();
    assert_eq!(
        first[0],
        json!([{ "paneId": "0", "cwd": project, "command": "", "project": name, "projectId": project, "session": null, "focused": true }])
    );

    // A split is a new pane, and the focus moved to it. Nothing else changed, so there is one list per change.
    press(&mut window, "d");
    until(&app, &mut window, "the split was never heard", |_| {
        saved().as_array().unwrap().len() >= 2
    });
    let second = &saved()[1];
    assert_eq!(second.as_array().unwrap().len(), 2);
    assert_eq!(
        (second[0]["paneId"].clone(), second[0]["focused"].clone()),
        (json!("0"), json!(false))
    );
    assert_eq!(
        (second[1]["paneId"].clone(), second[1]["focused"].clone()),
        (json!("1"), json!(true))
    );
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
    assert_eq!(
        saved().as_array().unwrap().len(),
        2,
        "a redraw told the plugin again"
    );
}

// Notifications, URLs.

/// A main that badges each pane with the buttons `buttons` and, on one, makes the call that button `id` stands for.
fn buttoned(buttons: Value, calls: Vec<(&'static str, &'static str, Value)>) -> String {
    fake::script("main", move || {
        let (buttons, calls, mut wait) = (buttons.clone(), calls.clone(), Pending::default());
        move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Deliver("panes", _, text) => {
                for pane in said(text).as_array().unwrap() {
                    let badge = json!({ "paneId": pane["paneId"], "badge": { "label": "x", "actions": buttons } });
                    cx.call("setBadge", badge);
                }
            }
            Hear::Deliver("action", token, text) => {
                let click = said(text);
                match calls.iter().find(|(id, _, _)| click["actionId"] == *id) {
                    Some((_, method, params)) => wait.call(cx, method, params.clone(), token),
                    None => settled(cx, token, None),
                }
            }
            Hear::Deliver(kind, id, text) => {
                if let Some((token, answer)) = wait.answered(kind, id, text) {
                    settled(cx, token, answer.err());
                }
            }
            _ => {}
        }
    })
}

/// A main with a button to notify, one to open a link it may open and one to open a link it may not.
fn reactor() -> String {
    buttoned(
        json!([{ "id": "notify", "label": "Notify" }, { "id": "open", "label": "Open" }, { "id": "refused", "label": "Refused" }]),
        vec![
            (
                "notify",
                "notify",
                json!({ "title": " Done ", "body": "all green" }),
            ),
            (
                "open",
                "openUrl",
                json!({ "url": "http://localhost:5173/" }),
            ),
            (
                "refused",
                "openUrl",
                json!({ "url": "https://evil.example/" }),
            ),
        ],
    )
}

fn install_reactor(data: &Data) {
    data.install_script(
        "reactor",
        json!({ "contributes": { "ui": ["badges"] }, "permissions": { "notify": true, "openUrl": ["http://localhost:"] } }),
        &reactor(),
        &[],
        "reactor-scope",
    );
}

fn click_action(
    app: &TestApp,
    window: &mut TestAppWindow<Workspace>,
    action: &str,
) -> Option<String> {
    until(app, window, "the badge never showed", |w| {
        w.plugin_ui.badges.contains_key(&0)
    });
    window.update(|w, _, cx| {
        if w.badge_card.is_none() {
            w.toggle_badge_card(0, "reactor".into(), cx);
        }
        w.run_badge_action(0, "reactor".into(), action.into(), cx);
    });
    until(app, window, "the click never settled", |w| {
        w.badge_card.as_ref().is_some_and(|c| c.pending.is_none())
    });
    window.read(|w, _| {
        w.badge_card
            .as_ref()
            .unwrap()
            .error
            .as_ref()
            .map(|e| e.to_string())
    })
}

#[test]
fn a_notification_goes_to_the_system_with_the_plugins_name_and_a_url_opens_in_the_browser() {
    let data = Data::temp();
    install_reactor(&data);
    let system = Arc::new(FakeSystem::default());
    let (app, mut window) = open_plugins(&data, &system, |_| {});
    assert_eq!(click_action(&app, &mut window, "notify"), None);
    assert_eq!(
        *system.notified.lock().unwrap(),
        [("Plugin reactor: Done".to_owned(), "all green".to_owned())]
    );
    assert!(window.read(|w, _| w.plugin_ui.notices.is_empty()));

    assert_eq!(click_action(&app, &mut window, "open"), None);
    assert_eq!(*system.opened.lock().unwrap(), ["http://localhost:5173/"]);
    // What the manifest doesn't name never reaches the system.
    assert_eq!(
        click_action(&app, &mut window, "refused").as_deref(),
        Some("reactor may not open https://evil.example/")
    );
    assert_eq!(system.opened.lock().unwrap().len(), 1);
}

/// A main with a button to notify, with a link it may open and one it may not.
fn notifier() -> String {
    buttoned(
        json!([{ "id": "notify", "label": "Notify" }]),
        vec![(
            "notify",
            "notify",
            json!({ "title": "Build passed", "body": "main is green",
            "actions": [{ "label": "Open run", "url": "https://ci.example/run/1" }, { "label": "Elsewhere", "url": "https://evil.example/" }] }),
        )],
    )
}

fn install_notifier(data: &Data) {
    data.install_script(
        "reactor",
        json!({ "contributes": { "ui": ["badges"] }, "permissions": { "notify": true, "openUrl": ["https://ci.example/"] } }),
        &notifier(),
        &[],
        "reactor-scope",
    );
}

#[test]
fn a_plugins_notification_waits_unread_in_the_inbox_and_its_button_opens_a_link_the_plugin_may_open()
 {
    let data = Data::temp();
    install_notifier(&data);
    let system = Arc::new(FakeSystem::default());
    let (app, mut window) = open_plugins(&data, &system, |_| {});
    assert_eq!(click_action(&app, &mut window, "notify"), None);
    until(&app, &mut window, "the inbox never heard of it", |w| {
        !w.inbox.events.is_empty()
    });
    window.read(|w, _| {
        let event = &w.inbox.events[0];
        assert_eq!(
            (event.title.as_ref(), event.detail.as_str(), event.read),
            ("Build passed", "main is green", false)
        );
        assert_eq!(w.inbox.unread(), 1);
    });
    // Opening the list reads everything, and keeps what was new marked while it stays open.
    window.update(|w, _, cx| w.open_inbox(cx));
    window.read(|w, _| {
        assert_eq!(w.inbox.unread(), 0);
        assert_eq!(w.inbox.open.as_ref().map(|fresh| fresh.len()), Some(1));
    });
    let notification = window.read(|w, _| w.inbox.events[0].plugin.clone().unwrap());
    for button in &notification.buttons {
        window.update(|w, window, cx| w.inbox_button(&notification, button, window, cx));
    }
    // The second link isn't one the manifest names, so it never reaches the browser.
    assert_eq!(*system.opened.lock().unwrap(), ["https://ci.example/run/1"]);
    window.read(|w, _| {
        assert!(w.inbox.open.is_none(), "a button closes the list");
        assert_eq!(
            w.plugin_ui.notices.last().map(|n| n.body.to_string()),
            Some("reactor may not open https://evil.example/".into())
        );
    });
}

#[test]
fn what_a_page_copies_reaches_the_clipboard() {
    let data = Data::temp();
    let system = Arc::new(FakeSystem::default());
    let (app, mut window) = open_plugins(&data, &system, |_| {});
    // The host has checked the page may (`page::plugin::calls`): this is the window's part.
    let env = window.read(|w, _| w.plugin_env.clone());
    assert_eq!(
        crate::page::plugin::Env::copy_text(&*env, "fix/login".into()),
        Ok(())
    );
    until(&app, &mut window, "nothing was copied", |_| {
        app.read_from_clipboard().is_some()
    });
    assert_eq!(
        app.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("fix/login")
    );
}

#[test]
fn a_notification_the_system_cannot_show_is_shown_in_the_window_and_goes_away() {
    let data = Data::temp();
    install_reactor(&data);
    let system = Arc::new(FakeSystem {
        no_notifications: true,
        ..Default::default()
    });
    let (app, mut window) = open_plugins(&data, &system, |_| {});
    assert_eq!(click_action(&app, &mut window, "notify"), None);
    until(&app, &mut window, "the notice never showed", |w| {
        !w.plugin_ui.notices.is_empty()
    });
    window.read(|w, _| {
        assert_eq!(w.plugin_ui.notices.len(), 1);
        assert_eq!(
            w.plugin_ui.notices[0].title.as_ref(),
            "Plugin reactor: Done"
        );
        assert_eq!(w.plugin_ui.notices[0].body.as_ref(), "all green");
    });
    // Clicking it puts it away, at the bottom right of the window.
    window.draw();
    window.simulate_click(point(px(850.0), px(620.0)), MouseButton::Left);
    assert!(window.read(|w, _| w.plugin_ui.notices.is_empty()));
}

// Sidebars.

/// A page that shows "Side page".
fn side_page() -> String {
    fake::page(
        "page",
        |_| json!({ "id": 0, "type": "#root", "props": {}, "children": [{ "id": 1, "type": "#text", "text": "Side page" }] }),
    )
}

/// A main that shows a strip on each pane, which opens the sidebar `side`.
fn side_main() -> String {
    fake::script("main", || {
        |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Deliver("panes", _, text) = hear {
                for pane in said(text).as_array().unwrap() {
                    let status =
                        json!({ "items": [{ "label": "ctx", "value": "10%" }], "open": "side" });
                    cx.call(
                        "setPaneStatus",
                        json!({ "paneId": pane["paneId"], "status": status }),
                    );
                }
            }
        }
    })
}

fn install_sider(data: &Data) {
    data.install_script(
        "sider",
        json!({ "contributes": { "ui": ["status"], "sidebars": [{ "id": "side", "title": "Side", "page": "dist/side.html" }] } }),
        &side_main(),
        &[("side", &side_page())],
        "sider-scope",
    );
}

#[test]
fn a_plugins_sidebar_opens_in_the_right_hand_panel_from_its_project_bar_button_and_keeps_running() {
    let data = Data::temp();
    install_sider(&data);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    assert_eq!(window.read(|w, _| w.plugins[0].sidebars.len()), 1);
    assert!(window.read(|w, _| w.right.is_empty() && w.sidebar_pages.is_empty()));

    let right_edge = |window: &TestAppWindow<Workspace>| {
        window.read(|w, cx| {
            w.terminal(0)
                .unwrap()
                .read(cx)
                .drawn_at()
                .unwrap()
                .right()
                .as_f32()
        })
    };
    window.draw();
    let before = right_edge(&window);
    // The button is the last thing in the project bar under the 40px title bar, 8px from the right edge.
    window.simulate_click(point(px(978.0), px(58.0)), MouseButton::Left);
    assert_eq!(
        window.read(|w, _| w.right.only().cloned()),
        Some(("sider".into(), "side".into()))
    );
    let text = |window: &TestAppWindow<Workspace>| {
        window.read(|w, cx| {
            w.sidebar_pages[&("sider".to_owned(), "side".to_owned())]
                .read(cx)
                .text()
        })
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while !text(&window).contains("Side page") {
        assert!(
            Instant::now() < deadline,
            "the sidebar shows {:?}",
            text(&window)
        );
        app.run_until_parked();
        window.draw();
        std::thread::sleep(Duration::from_millis(10));
    }

    // It slides open over the desktop's 320ms, as the desktop's right panel does: halfway, the panes have given up
    // part of its width, and all of it at the end.
    app.advance_clock(crate::ui::motion::SLIDE / 2);
    app.run_until_parked();
    window.draw();
    let halfway = right_edge(&window);
    app.advance_clock(crate::ui::motion::SLIDE);
    app.run_until_parked();
    window.draw();
    let open = right_edge(&window);
    // At half time, along the slide's curve: the share of its width the panel has taken.
    let share = (before - halfway) / (before - open);
    let expected = crate::ui::motion::cubic_bezier(crate::ui::motion::EASE_SLIDE)(0.5);
    assert!(
        halfway > open && (share - expected).abs() < 0.02,
        "partway at half time: {open} < {halfway} < {before}, {share} vs {expected}"
    );

    // Closed, the panel goes and the page's frame stays. Opened again, it is the same page. The open panel narrows
    // the project bar, so the button sits its width further left.
    window.simulate_click(
        point(px(978.0 - super::right_edge::INITIAL_WIDTH), px(58.0)),
        MouseButton::Left,
    );
    assert!(window.read(|w, _| w.right.is_empty()));
    assert_eq!(window.read(|w, _| w.plugins[0].host.frames()), 2);
    window.update(|w, _, cx| w.show_sidebar("sider", "side", cx));
    assert!(window.read(|w, _| !w.right.is_empty() && w.sidebar_pages.len() == 1));
}

/// Claude chat's Pop out: a sidebar's page tells the page of a tab to open a tab after its own, then closes its sidebar.
#[test]
fn a_sidebar_that_hands_over_to_a_tab_and_closes_itself_leaves_the_tab_in_front_and_no_panel() {
    let data = Data::temp();
    let chat = fake::script("page", || {
        let (mut wait, mut started) = (Pending::default(), false);
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if !std::mem::replace(&mut started, true) {
                wait.call(cx, "namePage", json!({ "name": "chat" }), ());
            }
            match hear {
                Hear::Deliver("pageMessage", ..) => {
                    cx.call("openView", json!({ "id": "popped", "as": "tab", "args": null, "newTab": false, "after": "self" }));
                }
                Hear::Deliver(kind, id, text) if wait.answered(kind, id, text).is_some() => cx.save("named", &json!(true)),
                _ => {}
            }
        }
    });
    let side = fake::script("page", || {
        let mut done = false;
        move |cx: &mut Cx<'_>, _: Hear<'_>| {
            if !std::mem::replace(&mut done, true) {
                cx.call("tellPage", json!({ "name": "chat", "message": { "kind": "pop" }, "write": false }));
                cx.call("closeView", json!({ "id": "side" }));
            }
        }
    });
    let views = json!([
        { "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"] },
        { "id": "popped", "title": "Popped", "page": "dist/popped.html", "opens": ["tab"] },
    ]);
    let sidebars = json!([{ "id": "side", "title": "Side", "page": "dist/side.html" }]);
    data.install_script("chatty", json!({ "contributes": { "views": views, "sidebars": sidebars } }), &opens_a_tab_main(),
        &[("chat", &chat), ("popped", &fake::idle("page")), ("side", &side)], "chatty-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let host = window.read(|w, _| w.plugins[0].host.clone());
    host.send_action("0", "open", |_| {});
    until(&app, &mut window, "the chat's page did not take its name", |_| data.saved("chatty", "chatty-scope", "named").is_some());
    // Only the sidebar's page has the tab opened, so the tab says the sidebar ran.
    window.update(|w, _, cx| w.show_sidebar("chatty", "side", cx));
    until(&app, &mut window, "the tab did not open in front with the panel gone", |w| {
        let popped = w.shown.plugin_tabs.iter().find(|tab| tab.view == "popped");
        w.right.is_empty() && w.sidebar_pages.is_empty() && popped.is_some_and(|tab| w.shown.active == Active::Plugin(tab.id))
    });
}

#[test]
fn a_click_on_a_status_strip_that_names_a_sidebar_opens_it() {
    let data = Data::temp();
    install_sider(&data);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    until(&app, &mut window, "the strip never showed", |w| {
        w.plugin_ui.statuses.contains_key(&0)
    });
    assert_eq!(
        window.read(|w, _| w.plugin_ui.statuses[&0]["sider"].open.clone()),
        Some("side".into())
    );
    // The strip is the card's last 22px: the card ends 8px above the window's bottom, and the project bar is 36px.
    window.draw();
    window.simulate_click(point(px(290.0), px(620.0)), MouseButton::Left);
    assert_eq!(
        window.read(|w, _| w.right.only().cloned()),
        Some(("sider".into(), "side".into()))
    );
    // The close button shuts the panel.
    window.draw();
    window.simulate_click(
        point(px(1000.0 - 8.0 - 12.0 - 8.0), px(40.0 + 16.0)),
        MouseButton::Left,
    );
    assert!(window.read(|w, _| w.right.is_empty()));
}

// Splits in the right sidebar.

/// The `sider` plugin with three sidebars, `side`, `other` and `third`, all showing "Side page".
fn install_sider_three(data: &Data) {
    let page = side_page();
    data.install_script(
        "sider",
        json!({ "contributes": { "sidebars": [
            { "id": "side", "title": "Side", "page": "dist/side.html" },
            { "id": "other", "title": "Other", "page": "dist/other.html" },
            { "id": "third", "title": "Third", "page": "dist/third.html" }
        ] } }),
        &idle("main"),
        &[("side", &page), ("other", &page), ("third", &page)],
        "sider-scope",
    );
}

fn right_pages(window: &TestAppWindow<Workspace>) -> Vec<String> {
    window.read(|w, _| w.right.keys().iter().map(|key| key.1.clone()).collect())
}

fn right_sizes(window: &TestAppWindow<Workspace>) -> Vec<f32> {
    window.read(|w, _| w.right.sizes().to_vec())
}

/// A plain click on a title bar button shows its sidebar alone, or closes the panel when it is the only one showing; a
/// click with the shortcut key down adds it below the open ones, and one already open gets no second copy.
#[test]
fn a_plain_click_shows_one_sidebar_alone_and_a_shortcut_click_adds_a_split_below() {
    let data = Data::temp();
    install_sider_three(&data);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.draw();

    // The last button is `third`, 8px from the right edge.
    window.simulate_click(point(px(978.0), px(58.0)), MouseButton::Left);
    assert_eq!(right_pages(&window), ["third"]);
    settle_slide(&app, &mut window);
    // The open panel narrows the project bar by its width, so the buttons move left with it. `other` is the one before
    // `third`: a plain click shows it alone, in `third`'s place.
    window.update(|w, _, cx| w.toggle_sidebar("sider", "other", false, cx));
    assert_eq!(right_pages(&window), ["other"]);
    window.update(|w, _, cx| w.toggle_sidebar("sider", "other", false, cx));
    assert!(window.read(|w, _| w.right.is_empty()));

    window.update(|w, _, cx| w.toggle_sidebar("sider", "side", false, cx));
    window.update(|w, _, cx| w.toggle_sidebar("sider", "other", true, cx));
    assert_eq!(right_pages(&window), ["side", "other"]);
    assert_eq!(right_sizes(&window), [0.5, 0.5]);
    window.update(|w, _, cx| w.toggle_sidebar("sider", "other", true, cx));
    assert_eq!(right_pages(&window), ["side", "other"], "no second copy");
    // Every page opened is started and stays so: `third` from the start, and both splits.
    assert_eq!(window.read(|w, _| w.sidebar_pages.len()), 3);
    // A plain click on one of two shows it alone, and the other page keeps running.
    window.update(|w, _, cx| w.toggle_sidebar("sider", "side", false, cx));
    assert_eq!(right_pages(&window), ["side"]);
    assert_eq!(window.read(|w, _| w.sidebar_pages.len()), 3);
}

/// The click itself, with the shortcut key held, on the button of a sidebar.
#[test]
fn a_shortcut_click_on_a_title_bar_button_opens_a_split() {
    let data = Data::temp();
    install_sider_three(&data);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.draw();
    window.update(|w, _, cx| w.show_sidebar("sider", "side", cx));
    settle_slide(&app, &mut window);
    let held = gpui::Modifiers {
        platform: true,
        control: true,
        ..Default::default()
    };
    // `third` is the last button, in the project bar the open panel narrowed.
    let at = point(px(978.0 - super::right_edge::INITIAL_WIDTH), px(58.0));
    window.simulate_event(gpui::MouseDownEvent {
        position: at,
        button: MouseButton::Left,
        modifiers: held,
        click_count: 1,
        first_mouse: false,
    });
    window.simulate_event(gpui::MouseUpEvent {
        position: at,
        button: MouseButton::Left,
        modifiers: held,
        click_count: 1,
    });
    assert_eq!(right_pages(&window), ["side", "third"]);
}

/// `openView(id, { as: "sidebar" })`: an open sidebar stays where it is, else it joins the splits when there are two or
/// more, and is shown alone otherwise.
#[test]
fn opening_a_sidebar_from_a_plugin_joins_the_splits_only_when_the_user_has_them() {
    let data = Data::temp();
    install_sider_three(&data);
    let (_app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let open = |window: &mut TestAppWindow<Workspace>, id: &str| {
        window.update(|w, _, cx| assert!(w.open_sidebar_from_plugin("sider", id, cx)));
    };
    open(&mut window, "side");
    assert_eq!(right_pages(&window), ["side"]);
    open(&mut window, "other");
    assert_eq!(right_pages(&window), ["other"], "no splits yet: shown alone");
    window.update(|w, _, cx| w.toggle_sidebar("sider", "side", true, cx));
    assert_eq!(right_pages(&window), ["other", "side"]);
    open(&mut window, "other");
    assert_eq!(right_pages(&window), ["other", "side"], "an open one stays");
    open(&mut window, "third");
    assert_eq!(right_pages(&window), ["other", "side", "third"]);
    window.update(|w, _, cx| assert!(!w.open_sidebar_from_plugin("sider", "missing", cx)));
}

/// Closing a split closes that page only, from its header's button or its menu, and the rest share its height. A lone
/// page has no slim header and its close button shuts the panel as ever.
#[test]
fn closing_one_split_leaves_the_others() {
    let data = Data::temp();
    install_sider_three(&data);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.update(|w, _, cx| {
        w.show_sidebar("sider", "side", cx);
        w.split_sidebar("sider", "other", cx);
        w.split_sidebar("sider", "third", cx);
    });
    settle_slide(&app, &mut window);
    assert_eq!(right_pages(&window), ["side", "other", "third"]);
    window.update(|w, _, cx| w.close_split(&("sider".into(), "other".into()), cx));
    assert_eq!(right_pages(&window), ["side", "third"]);
    assert!((right_sizes(&window).iter().sum::<f32>() - 1.0).abs() < 1e-5);
    assert_eq!(window.read(|w, _| w.sidebar_pages.len()), 3, "its page keeps running");
    window.update(|w, _, cx| w.close_split(&("sider".into(), "side".into()), cx));
    assert_eq!(right_pages(&window), ["third"]);
    assert_eq!(right_sizes(&window), [1.0]);
}

/// Dragging the divider between two splits moves it and changes only the sidebar: the panes' terminal keeps its size.
/// The sizes are written when the pointer is released.
#[test]
fn dragging_a_divider_between_splits_resizes_them_and_saves_when_it_is_released() {
    let data = Data::temp();
    install_sider_three(&data);
    let dir = crate::projects::test_dir("right-splits");
    let file = dir.join("workspace.json");
    let (app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |config| {
        config.plugins = Some(data.paths());
        config.state = Some(file.clone());
    });
    window.update(|w, _, cx| {
        w.show_sidebar("sider", "side", cx);
        w.split_sidebar("sider", "other", cx);
    });
    settle_slide(&app, &mut window);
    let grid = settled_grid(&app, &mut window);
    let right = terminal_right(&window, 0);
    let divider = crate::ui::spot_at("right-divider-0").expect("the divider is drawn");
    let (x, y) = (divider.center().x, divider.center().y);
    window.simulate_mouse_down(point(x, y), MouseButton::Left);
    window.draw();
    window.simulate_event(gpui::MouseMoveEvent {
        position: point(x, y + px(80.0)),
        pressed_button: Some(MouseButton::Left),
        modifiers: gpui::Modifiers::default(),
    });
    window.draw();
    let sizes = right_sizes(&window);
    assert!(sizes[0] > 0.5 && sizes[0] < 0.9, "{sizes:?}");
    assert!((sizes.iter().sum::<f32>() - 1.0).abs() < 1e-5);
    let key = window.read(|w, _| w.project_key());
    let kept = || crate::saved::load(&file, &key).and_then(|project| project.right);
    assert_eq!(
        kept().map(|right| right.iter().map(|split| split.page.clone()).collect::<Vec<_>>()),
        Some(vec!["side".into(), "other".into()]),
        "opening them saved the pages"
    );
    let before = kept().unwrap()[0].size;
    assert_eq!(before, Some(0.5), "nothing is saved while the pointer is down");
    window.simulate_mouse_up(point(x, y + px(80.0)), MouseButton::Left);
    window.draw();
    assert_eq!(kept().unwrap()[0].size, Some(sizes[0]));
    assert_eq!(terminal_right(&window, 0), right, "the panes keep their size");
    assert_eq!(settled_grid(&app, &mut window), grid);
    // Dragged all the way up it stops at the least height.
    let divider = crate::ui::spot_at("right-divider-0").unwrap();
    let (x, y) = (divider.center().x, divider.center().y);
    window.simulate_mouse_down(point(x, y), MouseButton::Left);
    window.draw();
    window.simulate_event(gpui::MouseMoveEvent {
        position: point(x, px(0.0)),
        pressed_button: Some(MouseButton::Left),
        modifiers: gpui::Modifiers::default(),
    });
    window.simulate_mouse_up(point(x, px(0.0)), MouseButton::Left);
    window.draw();
    assert!(right_sizes(&window)[0] > 0.05);
    drop((window, app));
    std::fs::remove_dir_all(dir).unwrap();
}

/// What the project kept comes back on the next launch, in its order and sizes, and the older single page, in each form
/// it could have been written, is one split.
#[test]
fn the_splits_come_back_after_a_relaunch_and_an_older_single_page_loads_as_one() {
    let data = Data::temp();
    install_sider_three(&data);
    let dir = crate::projects::test_dir("right-restore");
    let file = dir.join("workspace.json");
    let open = || {
        let (app, mut window) = open_plugins(&data, &Arc::default(), |config| {
            config.state = Some(file.clone());
        });
        window.draw();
        (app, window)
    };
    let (key, kept) = {
        let (app, mut window) = open();
        window.update(|w, _, cx| {
            w.show_sidebar("sider", "third", cx);
            w.split_sidebar("sider", "side", cx);
            w.right.set_boundary(0, 0.3, 0.1);
            w.save(cx);
        });
        let key = window.read(|w, _| w.project_key());
        let kept = right_sizes(&window);
        drop((window, app));
        (key, kept)
    };
    {
        let (_app, window) = open();
        assert_eq!(right_pages(&window), ["third", "side"]);
        let sizes = right_sizes(&window);
        assert!(sizes.iter().zip(&kept).all(|(a, b)| (a - b).abs() < 1e-4), "{sizes:?} {kept:?}");
        assert_eq!(window.read(|w, _| w.sidebar_pages.len()), 2, "both pages run");
    }
    for old in [
        json!(["sider", "other"]),
        json!({ "plugin": "sider", "page": "other" }),
        json!([{ "plugin": "sider", "page": "other" }]),
    ] {
        let state = json!({ "version": 1, "projects": { (key.clone()): { "tabs": [], "active": null, "right": old } } });
        std::fs::write(&file, state.to_string()).unwrap();
        let (_app, window) = open();
        assert_eq!(right_pages(&window), ["other"], "{old}");
        assert_eq!(right_sizes(&window), [1.0]);
    }
    // A sidebar no plugin has any more is left out.
    let state = json!({ "version": 1, "projects": { key: { "tabs": [], "active": null, "right": [
        { "plugin": "gone", "page": "x", "size": 0.5 }, { "plugin": "sider", "page": "side", "size": 0.5 }
    ] } } });
    std::fs::write(&file, state.to_string()).unwrap();
    let (_app, window) = open();
    assert_eq!(right_pages(&window), ["side"]);
    assert_eq!(right_sizes(&window), [1.0]);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A diff a sidebar opens covers the right sidebar's whole area, whatever splits are open, and Back puts the same
/// splits back.
#[test]
fn a_diff_from_one_split_covers_the_right_sidebar_and_back_returns_the_splits() {
    let data = Data::temp();
    install_sider_three(&data);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.update(|w, _, cx| {
        w.show_sidebar("sider", "side", cx);
        w.split_sidebar("sider", "other", cx);
    });
    settle_slide(&app, &mut window);
    let key = ("sider".to_owned(), "other".to_owned());
    let page = window.read(|w, _| w.sidebar_pages[&key].entity_id());
    let sizes = right_sizes(&window);
    open_diff_from(&mut window, "other");
    settle_slide(&app, &mut window);
    assert_eq!(
        window.read(|w, _| w.diff_shown()),
        Some(super::diff::Shown::Sidebar)
    );
    let back = crate::ui::spot_at("diff-back").unwrap().center();
    window.simulate_click(back, MouseButton::Left);
    settle_slide(&app, &mut window);
    assert!(window.read(|w, _| w.plugin_ui.diff.is_none()));
    assert_eq!(right_pages(&window), ["side", "other"]);
    assert_eq!(right_sizes(&window), sizes);
    assert_eq!(window.read(|w, _| w.sidebar_pages[&key].entity_id()), page);
    // Closing the split it came from takes the diff with it.
    open_diff_from(&mut window, "other");
    settle_slide(&app, &mut window);
    window.update(|w, _, cx| w.close_split(&("sider".into(), "other".into()), cx));
    window.draw();
    assert!(window.read(|w, _| w.plugin_ui.diff.is_none()));
    assert_eq!(right_pages(&window), ["side"]);
}

/// A plugin turned off takes its splits with it, and the others stay.
#[test]
fn a_plugin_turned_off_removes_its_splits() {
    let data = Data::temp();
    install_sider_three(&data);
    data.install_script(
        "lone",
        json!({ "contributes": { "sidebars": [{ "id": "only", "title": "Only", "page": "dist/only.html" }] } }),
        &idle("main"),
        &[("only", &side_page())],
        "lone-scope",
    );
    let (_app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.update(|w, _, cx| {
        w.show_sidebar("sider", "side", cx);
        w.split_sidebar("lone", "only", cx);
        w.split_sidebar("sider", "other", cx);
    });
    assert_eq!(right_pages(&window), ["side", "only", "other"]);
    window.update(|w, window, cx| {
        w.set_plugin_enabled("sider", false, None, window, cx).unwrap();
    });
    assert_eq!(right_pages(&window), ["only"]);
    assert_eq!(window.read(|w, _| w.sidebar_pages.len()), 1);
}

/// The right-hand panel's edge drags within the desktop's `SIDES.right`, leaving the panes their 320, and the width is
/// written once the pointer is released and comes back on the next launch, as the project sidebar's does.
#[test]
fn dragging_the_right_sidebars_edge_resizes_it_within_its_limits_and_saves_when_it_is_released() {
    use super::right_edge::{INITIAL_WIDTH, MAX_WIDTH, MIN_WIDTH};
    let data = Data::temp();
    install_sider(&data);
    let dir = crate::projects::test_dir("right-resize");
    let file = dir.join("workspace.json");
    let open = |wide: f32| {
        let (app, mut window) = open_sized(Some(size(px(wide), px(640.0))), |config| {
            config.plugins = Some(data.paths());
            config.state = Some(file.clone());
        });
        window.update(|w, _, cx| w.show_sidebar("sider", "side", cx));
        window.draw();
        app.advance_clock(crate::ui::motion::SLIDE * 2);
        app.run_until_parked();
        window.draw();
        (app, window)
    };
    let width =
        |window: &TestAppWindow<Workspace>| window.read(|w, _| w.plugin_ui.right_size.width);
    let saved = || crate::saved::load_settings(&file).right_width;
    let right_edge = |window: &TestAppWindow<Workspace>| {
        window.read(|w, cx| {
            let drawn = w.terminal(0).unwrap().read(cx).drawn_at().unwrap();
            drawn.right().as_f32()
        })
    };
    // From the edge of the panel drawn `drawn` wide in a window `wide` across, to `to`.
    let drag = |window: &mut TestAppWindow<Workspace>, wide: f32, drawn: f32, to: f32| {
        window.simulate_mouse_down(point(px(wide - drawn + 4.0), px(300.0)), MouseButton::Left);
        window.draw();
        window.simulate_event(gpui::MouseMoveEvent {
            position: point(px(to), px(300.0)),
            pressed_button: Some(MouseButton::Left),
            modifiers: gpui::Modifiers::default(),
        });
    };
    let release = |window: &mut TestAppWindow<Workspace>, at: f32| {
        window.simulate_mouse_up(point(px(at), px(300.0)), MouseButton::Left);
        window.draw();
    };

    let (_app, mut window) = open(1600.0);
    assert_eq!(width(&window), INITIAL_WIDTH);
    let before = saved();
    // It follows the pointer by how far it moved, and nothing is written until the pointer is released.
    let from = 1600.0 - INITIAL_WIDTH + 4.0;
    drag(&mut window, 1600.0, INITIAL_WIDTH, from - 100.0);
    assert_eq!((width(&window), saved()), (INITIAL_WIDTH + 100.0, before));
    release(&mut window, from - 100.0);
    assert_eq!(saved(), Some(INITIAL_WIDTH + 100.0));

    drag(&mut window, 1600.0, INITIAL_WIDTH + 100.0, 0.0);
    release(&mut window, 0.0);
    assert_eq!((width(&window), saved()), (MAX_WIDTH, Some(MAX_WIDTH)));
    drag(&mut window, 1600.0, MAX_WIDTH, 1600.0);
    release(&mut window, 1600.0);
    assert_eq!((width(&window), saved()), (MIN_WIDTH, Some(MIN_WIDTH)));

    // In a 1000 window, the widest it draws is what leaves the panes 320 beside the 272 sidebar, and a drag starts from
    // there.
    drag(&mut window, 1600.0, MIN_WIDTH, 0.0);
    release(&mut window, 0.0);
    let gap = 1600.0 - MAX_WIDTH - right_edge(&window);
    // The test window takes the new size without telling the window, which reads it again here.
    window.simulate_resize(size(px(1000.0), px(640.0)));
    window.update(|_, window, cx| window.bounds_changed(cx));
    window.draw();
    let room = 1000.0 - 272.0 - 320.0;
    assert_eq!(right_edge(&window), 1000.0 - room - gap);
    drag(&mut window, 1000.0, room, 1000.0 - room + 4.0 + 10.0);
    release(&mut window, 1000.0 - room + 4.0 + 10.0);
    assert_eq!((width(&window), saved()), (room - 10.0, Some(room - 10.0)));

    // The next launch starts at the saved width, and a width outside the limits starts over.
    drop((window, _app));
    {
        let (_app, window) = open(1600.0);
        assert_eq!(width(&window), room - 10.0);
    }
    std::fs::write(&file, r#"{"version":1,"right_width":9999.0,"projects":{}}"#).unwrap();
    let (_app, window) = open(1600.0);
    assert_eq!(width(&window), INITIAL_WIDTH);
    drop((window, _app));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Dragging the right-hand panel's edge changes the size of the pane area on every frame of the drag, but the shell is
/// given its new size once, when the panes hold still, as with the project sidebar's edge.
#[test]
fn dragging_the_right_sidebars_edge_resizes_the_terminal_once_when_it_settles() {
    let data = Data::temp();
    install_sider(&data);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.update(|w, _, cx| w.show_sidebar("sider", "side", cx));
    let grid = |window: &TestAppWindow<Workspace>| {
        window.read(|w, cx| w.terminal(0).unwrap().read(cx).grid())
    };
    let right_edge = |window: &TestAppWindow<Workspace>| {
        window.read(|w, cx| {
            let drawn = w.terminal(0).unwrap().read(cx).drawn_at().unwrap();
            drawn.right().as_f32()
        })
    };
    // Real time for the shell's thread to take each size, fake time for the app's timers.
    let settle = |window: &mut TestAppWindow<Workspace>| {
        for _ in 0..15 {
            app.advance_clock(Duration::from_millis(100));
            app.run_until_parked();
            window.draw();
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    window.draw();
    settle(&mut window);
    let (before, start) = (grid(&window), right_edge(&window));
    // The panel starts 360 wide in the 1000 window; its edge is the first points of it.
    let mut x = 1000.0 - 360.0 + 4.0;
    window.simulate_mouse_down(point(px(x), px(300.0)), MouseButton::Left);
    let (mut grids, mut frames, mut drawn, mut slowest) =
        (vec![before], 0, Duration::ZERO, Duration::ZERO);
    // 20 frames of 16ms, the pointer 2 points further left each: the 408 the sidebar leaves the panes holds 360 + 40.
    for _ in 0..20 {
        x -= 2.0;
        window.simulate_event(gpui::MouseMoveEvent {
            position: point(px(x), px(300.0)),
            pressed_button: Some(MouseButton::Left),
            modifiers: gpui::Modifiers::default(),
        });
        app.advance_clock(Duration::from_millis(16));
        app.run_until_parked();
        let begun = Instant::now();
        window.draw();
        let took = begun.elapsed();
        frames += 1;
        drawn += took;
        slowest = slowest.max(took);
        grids.push(grid(&window));
    }
    window.simulate_mouse_up(point(px(x), px(300.0)), MouseButton::Left);
    settle(&mut window);
    grids.push(grid(&window));
    grids.dedup();
    let moved = start - right_edge(&window);
    eprintln!(
        "[measure] right sidebar drag: {frames} frames, {:.2} ms a frame on average, {:.2} ms at most, the panes gave up {moved} points, grids {grids:?}",
        drawn.as_secs_f64() * 1000.0 / frames as f64,
        slowest.as_secs_f64() * 1000.0,
    );
    assert_eq!(moved, 40.0, "the panes follow the pointer");
    assert_eq!(
        grids.len(),
        2,
        "one resize of the shell, not one a frame: {grids:?}"
    );
}

// Plugin icons, drawn as the desktop's `PluginGlyph`.

/// Where the plugin icon `name` was last drawn: one its manifest names, or `own` for the plugin's own SVG.
fn glyph_at(name: &str) -> Option<gpui::Bounds<gpui::Pixels>> {
    crate::ui::spot_at(&format!("plugin-glyph:{name}"))
}

/// Cyclops names `clock` for its sidebar, which its button and the panel's title showed on the desktop.
#[test]
fn a_sidebar_shows_the_icon_its_manifest_names_on_its_button_and_over_its_panel() {
    let data = Data::temp();
    data.install_script(
        "timer",
        json!({ "contributes": { "sidebars": [{ "id": "side", "title": "Side", "page": "dist/side.html", "icon": "clock" }] } }),
        &idle("main"),
        &[("side", &side_page())],
        "timer-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.draw();
    // The button is the last thing in the project bar under the 40px title bar.
    let button = glyph_at("clock").expect("the button shows the sidebar's icon");
    assert!(
        button.center().x > px(900.0)
            && button.center().y > px(40.0)
            && button.center().y < px(80.0),
        "{button:?}"
    );
    window.simulate_click(point(px(978.0), px(58.0)), MouseButton::Left);
    app.advance_clock(crate::ui::motion::SLIDE * 2);
    app.run_until_parked();
    window.draw();
    // Then before the sidebar's title over the 360 panel, after its 1 point line and 12 of padding, in the middle of
    // its 40 point header (as tall as the project bar beside it) less the line under it.
    let title = glyph_at("clock").unwrap();
    assert_eq!(
        (title.left(), title.center().y),
        (px(1000.0 - 360.0 + 13.0), px(40.0 + 39.0 / 2.0))
    );
}

/// Claude accounts ships its own `icon.svg`, which its row in Settings, Plugins showed on the desktop.
#[test]
fn settings_shows_a_plugins_own_icon_on_its_row() {
    let data = Data::temp();
    data.install_script(
        "drawn",
        json!({ "icon": "icon.svg" }),
        &idle("main"),
        &[],
        "drawn-scope",
    );
    let (_app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.draw();
    assert!(glyph_at("own").is_none());
    window.update(|w, window, cx| {
        w.open_settings(window, cx);
        w.settings.as_mut().unwrap().section = super::settings::Section::Plugins;
        cx.notify();
    });
    window.draw();
    // Half the row's 36 tile.
    let tile = glyph_at("own").expect("the row shows the plugin's icon");
    assert_eq!(tile.size, size(px(18.0), px(18.0)));
}

/// A settings page that counts its loads in the plugin's storage, and keeps whether it is focused there.
fn settings_page() -> String {
    fake::script("page", || {
        let mut known = None;
        move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Start => {
                let loads = said(&cx.link().storage(Store::Get("loads".into())).unwrap());
                cx.save("loads", &json!(loads.as_u64().unwrap_or(0) + 1));
                cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": [{ "id": 1, "type": "#text", "text": "Tuner options" }] }));
            }
            Hear::Deliver("focus", _, text) => {
                if let Some(focused) = focus_change(&mut known, text) {
                    cx.save("focused", &json!(focused));
                }
            }
            _ => {}
        }
    })
}

/// "Plugin tuner", with `main` and a settings page.
pub(super) fn install_tuner(data: &Data, main: &str) {
    data.install_script(
        "tuner",
        json!({ "contributes": { "settings": { "page": "dist/settings.html" } } }),
        main,
        &[("settings", &settings_page())],
        "tuner-scope",
    );
}

/// A settings page that saves the `page` it was started with (or `none`), as a plugin that splits its settings reads it.
fn paged_settings_page() -> String {
    fake::script("page", || {
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Start = hear {
                let args: Value = cx.link().view_args().and_then(|args| serde_json::from_str(&args).ok()).unwrap_or_default();
                cx.save("shown", &args.get("page").cloned().unwrap_or_else(|| json!("none")));
                cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": [{ "id": 1, "type": "#text", "text": "Page" }] }));
            }
        }
    })
}

/// Clicks the middle of the element last drawn as `name` (`ui::spot`).
/// Clicks a plugin's row in Settings' nav, after scrolling the nav to its end: the plugins' rows come last, under the
/// foot of a 640 point tall dialog.
fn click_plugin_nav(window: &mut TestAppWindow<Workspace>, label: &str) {
    window.draw();
    let list = crate::ui::spot_at("settings-nav:General").expect("Settings' nav").center();
    window.simulate_scroll(list, gpui::point(gpui::px(0.0), gpui::px(-2000.0)));
    click_spot(window, &format!("settings-nav:{label}"));
}

pub(super) fn click_spot(window: &mut TestAppWindow<Workspace>, name: &str) {
    window.draw();
    let at = crate::ui::spot_at(name)
        .unwrap_or_else(|| panic!("{name} wasn't drawn"))
        .center();
    window.simulate_click(at, MouseButton::Left);
}

/// A plugin that splits its settings page lists each page in Settings as its own entry, and starts the one chosen with
/// `{ page: id }`. A plugin with one page keeps its single row and starts with no args.
#[test]
fn a_plugin_with_settings_pages_lists_each_in_settings_and_starts_the_chosen_one() {
    let data = Data::temp();
    data.install_script(
        "tuner",
        json!({ "contributes": { "settings": { "page": "dist/settings.html", "pages": [
            { "id": "chats", "title": "Chats" },
            { "id": "limits", "title": "Usage limits", "icon": "gauge" },
        ] } } }),
        &idle("main"),
        &[("settings", &paged_settings_page())],
        "tuner-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.update(|_, window, _| window.activate_window());
    press(&mut window, ",");
    window.draw();
    // The plugin's row has its pages nested under it, and opens the first.
    assert!(crate::ui::spot_at("settings-nav:Plugin tuner").is_some() && crate::ui::spot_at("settings-nav:Usage limits").is_some());
    click_plugin_nav(&mut window, "Plugin tuner");
    until(&app, &mut window, "the first page never started", |_| {
        data.saved("tuner", "tuner-scope", "shown") == Some(json!("chats"))
    });
    assert_eq!(window.read(|w, _| w.settings_sub().map(str::to_owned)).as_deref(), Some("chats"));
    // The test window is short, so the second row sits below the list's fold: choose it as its row does.
    window.update(|w, window, cx| w.open_plugin_settings_page("tuner", "limits", window, cx));
    until(&app, &mut window, "the second page never started", |_| {
        data.saved("tuner", "tuner-scope", "shown") == Some(json!("limits"))
    });
    assert_eq!(window.read(|w, _| w.settings_plugin().map(str::to_owned)).as_deref(), Some("tuner"));
    // A restart keeps the page shown, and opening the plugin's settings with no page shows its first.
    window.update(|w, window, cx| w.restart_plugin("tuner", window, cx));
    assert_eq!(window.read(|w, _| w.settings_sub().map(str::to_owned)).as_deref(), Some("limits"));
    window.update(|w, _, cx| w.set_settings_section(super::settings::Section::Text, cx));
    window.update(|w, window, cx| w.open_plugin_settings("tuner", window, cx));
    assert_eq!(window.read(|w, _| w.settings_sub().map(str::to_owned)).as_deref(), Some("chats"));
}

/// A plugin with one settings page is started with no args, as before pages existed.
#[test]
fn a_plugin_with_one_settings_page_is_started_with_no_args() {
    let data = Data::temp();
    data.install_script(
        "tuner",
        json!({ "contributes": { "settings": { "page": "dist/settings.html" } } }),
        &idle("main"),
        &[("settings", &paged_settings_page())],
        "tuner-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.update(|w, window, cx| w.open_plugin_settings("tuner", window, cx));
    until(&app, &mut window, "the page never started", |_| {
        data.saved("tuner", "tuner-scope", "shown") == Some(json!("none"))
    });
    assert_eq!(window.read(|w, _| w.settings_sub().map(str::to_owned)), None);
}

/// As on the desktop, a plugin's row under Plugin settings shows its page in Settings rather than in a window of its
/// own, and the page's frame runs only while that section shows.
#[test]
fn a_plugins_settings_page_shows_in_settings_and_stops_when_left() {
    let data = Data::temp();
    install_tuner(&data, &idle("main"));
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.update(|_, window, _| window.activate_window());
    let frames = |w: &Workspace| w.plugins[0].host.frames();
    let loads = || data.saved("tuner", "tuner-scope", "loads");
    assert_eq!(window.read(|w, _| frames(w)), 1, "only its main runs");
    press(&mut window, ",");
    click_plugin_nav(&mut window, "Plugin tuner");
    until(&app, &mut window, "the page never showed, focused", |_| {
        data.saved("tuner", "tuner-scope", "focused") == Some(json!(true))
    });
    assert_eq!(app.windows().len(), 1, "no window of its own");
    assert!(window.read(|w, _| w.plugin_ui.windows.is_empty()));
    assert_eq!(
        window
            .read(|w, _| w.settings_plugin().map(str::to_owned))
            .as_deref(),
        Some("tuner")
    );
    assert_eq!(window.read(|w, _| frames(w)), 2);
    assert_eq!(loads(), Some(json!(1)));
    // Its row again keeps the page it shows.
    let page = |w: &Workspace| match &w.settings.as_ref().unwrap().section {
        super::settings::Section::Plugin(settings) => Some(settings.page.entity_id()),
        _ => None,
    };
    let shown = window.read(|w, _| page(w));
    click_plugin_nav(&mut window, "Plugin tuner");
    assert_eq!(window.read(|w, _| page(w)), shown);

    click_spot(&mut window, "settings-nav:Text");
    until(
        &app,
        &mut window,
        "the page's frame outlived its section",
        |w| frames(w) == 1,
    );
    // Shown again it loads again, and closing Settings stops it once Settings has gone out.
    click_plugin_nav(&mut window, "Plugin tuner");
    until(&app, &mut window, "the page didn't load again", |_| {
        loads() == Some(json!(2))
    });
    window.simulate_keystroke("escape");
    assert!(window.read(|w, _| w.settings.is_none()));
    app.advance_clock(crate::ui::motion::POPUP_IN * 2);
    until(
        &app,
        &mut window,
        "the page's frame outlived Settings",
        |w| frames(w) == 1,
    );
    assert_eq!(app.windows().len(), 1);
}

/// `wings.openSettings` opens Settings on the plugin's own section, as the desktop's does, rather than a window.
#[test]
fn open_settings_from_a_plugin_shows_its_section_in_settings() {
    let data = Data::temp();
    let main = fake::script("main", || {
        let mut wait = Pending::default();
        move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Deliver("action", token, _) => wait.call(cx, "openSettings", json!({}), token),
            Hear::Deliver(kind, id, text) => {
                if let Some((token, answer)) = wait.answered(kind, id, text) {
                    settled(cx, token, answer.err());
                }
            }
            _ => {}
        }
    });
    install_tuner(&data, &main);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.update(|_, window, _| window.activate_window());
    let host = window.read(|w, _| w.plugins[0].host.clone());
    host.send_action("0", "settings", |_| {});
    until(&app, &mut window, "Settings never opened", |w| {
        w.settings.is_some()
    });
    assert_eq!(
        window
            .read(|w, _| w.settings_plugin().map(str::to_owned))
            .as_deref(),
        Some("tuner")
    );
    until(&app, &mut window, "the page never showed, focused", |_| {
        data.saved("tuner", "tuner-scope", "focused") == Some(json!(true))
    });
    assert_eq!(app.windows().len(), 1, "no window of its own");
}

/// Restarted while its page shows, as an update does, the plugin's settings page loads again from the new run, as the
/// desktop's remounts; stopped, Settings shows Plugins instead.
#[test]
fn a_shown_settings_page_loads_again_when_its_plugin_restarts() {
    let data = Data::temp();
    install_tuner(&data, &idle("main"));
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.update(|w, window, cx| w.open_plugin_settings("tuner", window, cx));
    until(&app, &mut window, "the page never loaded", |_| {
        data.saved("tuner", "tuner-scope", "loads") == Some(json!(1))
    });
    window.update(|w, window, cx| w.restart_plugin("tuner", window, cx));
    until(&app, &mut window, "the page didn't load again", |_| {
        data.saved("tuner", "tuner-scope", "loads") == Some(json!(2))
    });
    assert_eq!(
        window
            .read(|w, _| w.settings_plugin().map(str::to_owned))
            .as_deref(),
        Some("tuner")
    );
    assert_eq!(window.read(|w, _| w.plugins[0].host.frames()), 2);
    // Turned off, Settings shows Plugins instead.
    window.update(|w, window, cx| {
        w.set_plugin_enabled("tuner", false, None, window, cx)
            .unwrap();
    });
    assert!(
        window
            .read(|w, _| w.settings.as_ref().unwrap().section == super::settings::Section::Plugins)
    );
}

/// As in the desktop, a plugin's pages open from the + menu and the project's sections, not from a list in the sidebar.
#[test]
fn the_sidebar_lists_no_plugin_pages() {
    let data = Data::temp();
    data.install_script(
        "reviews",
        json!({ "icon": "icon.svg", "contributes": { "views": [
            { "id": "pr", "title": "Pull request", "page": "dist/pr.html", "opens": ["tab"], "newTab": true, "icon": "git-compare" },
            { "id": "list", "title": "List", "page": "dist/list.html", "opens": ["tab"], "newTab": true },
        ] } }),
        &idle("main"),
        &[("pr", &side_page()), ("list", &side_page())],
        "reviews-scope",
    );
    let (_app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.update(|w, _, cx| {
        assert_eq!(w.plugins.len(), 1, "the plugin runs");
        assert!(w.plugin_list(cx).is_none());
    });
    window.draw();
    // Their icons show only on their buttons in the project bar, right of the 272 sidebar.
    for glyph in ["git-compare", "own"] {
        assert!(
            glyph_at(glyph).is_none_or(|at| at.left() >= px(272.0)),
            "{glyph} in the sidebar"
        );
    }
}

// Transcripts.

/// A main that saves the session of the first pane, and each transcript entry it hears of under `heard-<n>`.
fn reader() -> String {
    fake::script("main", || {
        |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Deliver("panes", _, text) => cx.save("session", &said(text)[0]["session"]),
            Hear::Deliver("transcript", _, text) => {
                let event = said(text);
                cx.save(&format!("heard-{}", event["entry"]["n"]), &event);
            }
            _ => {}
        }
    })
}

/// A main that saves the transcript entry it hears of.
fn deaf() -> String {
    fake::script("main", || {
        |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Deliver("transcript", _, text) = hear {
                cx.save("deaf", &said(text));
            }
        }
    })
}

const SESSION: &str = "3c21b0c5-8113-4f55-9493-fa156c3fa369";

#[test]
fn claude_writing_a_transcript_in_a_pane_reaches_only_the_plugins_that_may_read_its_type() {
    let data = Data::temp();
    data.install_script(
        "reader",
        json!({ "permissions": { "transcript": ["assistant"] } }),
        &reader(),
        &[],
        "reader-scope",
    );
    data.install_script("deaf", json!({}), &deaf(), &[], "deaf-scope");
    let dir = std::env::temp_dir().join(format!("wings-native-transcripts-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let claude = dir.join("claude");
    fs::create_dir_all(claude.join("sessions")).unwrap();
    fs::create_dir_all(claude.join("projects/-x")).unwrap();
    fs::create_dir_all(dir.join("bin")).unwrap();
    let fake = dir.join("bin/claude");
    std::os::unix::fs::symlink("/bin/sleep", &fake).unwrap();
    let transcript = claude.join(format!("projects/-x/{SESSION}.jsonl"));
    fs::write(&transcript, "{\"type\":\"assistant\",\"n\":0}\n").unwrap();

    let (app, mut window) = open_plugins(&data, &Arc::default(), |config| {
        config.agents = Some(claude.clone())
    });
    wait_for(
        &app,
        &window,
        |w| w.pane_info.contains_key(&0),
        "the shell was never detected",
    );
    wait_for_prompt(&app, &window, 0);
    super::tests::type_until(
        &app,
        &mut window,
        &format!("exec '{}' 300", fake.display()),
        |w| w.agents.contains_key(&0),
        "the agent was never detected",
    );
    let pid = window.read(|w, _| w.agents[&0].pid);
    fs::write(
        claude.join(format!("sessions/{pid}.json")),
        format!(r#"{{"sessionId":"{SESSION}","status":"idle","name":"fix it"}}"#),
    )
    .unwrap();
    wait_for(
        &app,
        &window,
        |w| w.agents[&0].session_id.is_some(),
        "the session was never read",
    );
    window.draw();

    // The plugin sees the session in the pane, as `WingsPane` has it.
    let saved = |plugin: &str, key: &str| data.saved(plugin, &format!("{plugin}-scope"), key);
    let deadline = Instant::now() + super::tests::THREAD_BOUND;
    while saved("reader", "session").is_none_or(|s| s.is_null()) {
        assert!(
            Instant::now() < deadline,
            "the plugin never saw the session"
        );
        app.run_until_parked();
        window.draw();
        std::thread::sleep(Duration::from_millis(10));
    }
    let session = saved("reader", "session").unwrap();
    assert_eq!(session["sessionId"], SESSION);
    assert_eq!(
        (session["kind"].clone(), session["name"].clone()),
        (json!("claude"), json!("fix it"))
    );
    assert!(session["startedAt"].as_u64().unwrap() > 0, "{session}");

    // Lines Claude appends: the first poll binds the session at the transcript's end, so append until one is heard.
    let append = |n: u32, kind: &str| {
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(&transcript)
            .unwrap();
        writeln!(file, "{}", json!({ "type": kind, "n": n })).unwrap();
    };
    let mut n = 1;
    while saved("reader", &format!("heard-{n}")).is_none() {
        assert!(Instant::now() < deadline, "no transcript entry was heard");
        append(n, "user");
        n += 1;
        append(n, "assistant");
        for _ in 0..4 {
            app.run_until_parked();
            app.advance_clock(crate::agents::EVERY);
            window.draw();
            std::thread::sleep(Duration::from_millis(10));
        }
        if saved("reader", &format!("heard-{n}")).is_some() {
            break;
        }
        n += 1;
    }
    let heard = saved("reader", &format!("heard-{n}")).unwrap();
    assert_eq!(
        (heard["sessionId"].clone(), heard["paneId"].clone()),
        (json!(SESSION), json!("0"))
    );
    assert_eq!(heard["entry"], json!({ "type": "assistant", "n": n }));
    // A user entry isn't one the reader may read, and the plugin that may read nothing heard nothing.
    assert!(saved("reader", &format!("heard-{}", n - 1)).is_none());
    assert!(saved("deaf", "deaf").is_none());
    let _ = std::process::Command::new("kill").arg(pid.to_string()).status();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn transcript_entries_are_handed_only_to_plugins_whose_manifest_names_the_type() {
    let data = Data::temp();
    data.install_script(
        "reader",
        json!({ "permissions": { "transcript": ["assistant"] } }),
        &reader(),
        &[],
        "reader-scope",
    );
    data.install_script("deaf", json!({}), &deaf(), &[], "deaf-scope");
    let (app, window) = open_plugins(&data, &Arc::default(), |_| {});
    let line = |entry: Value| Line {
        pane_id: "0".into(),
        session_id: SESSION.into(),
        bytes: entry.to_string().into_bytes(),
    };
    window.read(|w, _| {
        w.publish_transcripts(vec![
            line(json!({ "type": "user", "n": 1 })),
            line(json!({ "type": "assistant", "n": 2 })),
            Line {
                pane_id: "0".into(),
                session_id: SESSION.into(),
                bytes: b"not json".to_vec(),
            },
        ])
    });
    let heard = |key: &str| data.saved("reader", "reader-scope", key);
    let deadline = Instant::now() + Duration::from_secs(10);
    while heard("heard-2").is_none() {
        assert!(Instant::now() < deadline, "the entry never arrived");
        app.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        heard("heard-2"),
        Some(
            json!({ "sessionId": SESSION, "paneId": "0", "entry": { "type": "assistant", "n": 2 } })
        )
    );
    assert!(heard("heard-1").is_none());
    assert!(data.saved("deaf", "deaf-scope", "deaf").is_none());
}

// A debug build's dev root, with the repo's own plugins.

fn repo_plugins() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../plugins")
        .canonicalize()
        .unwrap()
}

/// Whether `python3` can listen, for the test that starts a server in a pane.
fn has_python() -> bool {
    std::process::Command::new("python3")
        .arg("-c")
        .arg("import socket")
        .status()
        .is_ok_and(|s| s.success())
}

#[test]
fn dev_servers_from_the_dev_root_badges_a_pane_that_listens_and_its_button_opens_the_browser() {
    if !has_python() {
        return;
    }
    let data = Data::temp();
    let system = Arc::new(FakeSystem::default());
    let (app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |config| {
        config.plugins = Some(crate::host::PluginPaths {
            dev: Some(repo_plugins()),
            ..data.paths()
        });
    });
    let fake: Arc<dyn System> = system.clone();
    window.read(|w, _| w.plugin_env.use_system(fake));
    window.draw();
    // The repo's plugins run with no `plugins.json` entry: always on, approved, and with a scope of their own.
    let ids = window.read(|w, _| w.plugins.iter().map(|p| p.id.clone()).collect::<Vec<_>>());
    assert!(
        ids.contains(&"dev-servers".to_owned()) && ids.contains(&"hud".to_owned()),
        "{ids:?}"
    );
    assert!(
        !data.paths().state.exists(),
        "the dev root wrote plugins.json"
    );

    // A program in the pane starts listening on a port.
    wait_for(
        &app,
        &window,
        |w| w.panes[&0].view.as_ref().is_ok_and(|_| true),
        "no pane",
    );
    wait_for_prompt(&app, &window, 0);
    window.simulate_input(
        "python3 -c \"import socket,time;s=socket.socket();s.bind(('127.0.0.1',0));s.listen(1);print('LISTENING',s.getsockname()[1],flush=True);time.sleep(120)\"",
    );
    window.simulate_keystroke("enter");
    let output = |window: &TestAppWindow<Workspace>| {
        String::from_utf8_lossy(
            &window.read(|w, cx| w.terminal(0).unwrap().read(cx).recent_output()),
        )
        .into_owned()
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    let port = loop {
        let text = output(&window);
        // The program's output follows an escape sequence on its line; the typed command has no space after the word.
        if let Some(port) = text.split("LISTENING ").skip(1).find_map(|after| {
            let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
            digits.parse::<u16>().ok()
        }) {
            break port;
        }
        assert!(
            Instant::now() < deadline,
            "the server never started: {text:?}"
        );
        app.run_until_parked();
        app.advance_clock(Duration::from_millis(50));
        window.draw();
        std::thread::sleep(Duration::from_millis(20));
    };

    // A new pane is a change the plugin looks at, and the port is found in the first pane's process tree.
    press(&mut window, "d");
    let label = format!("localhost:{port}");
    until(&app, &mut window, "the pane never got its badge", |w| {
        w.plugin_ui
            .badges
            .get(&0)
            .and_then(|b| b.get("dev-servers"))
            .is_some_and(|badge| badge.label == label)
    });
    assert!(window.read(|w, _| !w.plugin_ui.badges.contains_key(&1)));
    window.update(|w, _, cx| {
        w.toggle_badge_card(0, "dev-servers".into(), cx);
        w.run_badge_action(0, "dev-servers".into(), format!("browser:{port}"), cx);
    });
    until(&app, &mut window, "the browser never opened", |_| {
        !system.opened.lock().unwrap().is_empty()
    });
    assert_eq!(
        *system.opened.lock().unwrap(),
        [format!("http://localhost:{port}/")]
    );
    // Stop the server, so the shell isn't left holding it.
    window.update(|w, window, cx| w.focus_pane(0, window, cx));
    window.simulate_keystroke("ctrl-c");
}

/// A page that saves the args it was opened with under `key`.
fn reads_args(key: &'static str) -> String {
    fake::script("page", move || {
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Start = hear {
                let seen = cx
                    .link()
                    .view_args()
                    .map_or(Value::Null, |args| said(&args));
                cx.save(key, &json!({ "seen": seen }));
            }
        }
    })
}

#[test]
fn a_tab_opened_with_args_reads_them_and_takes_new_ones_by_starting_over() {
    let data = Data::temp();
    let (one, many) = (reads_args("one"), reads_args("many"));
    data.install_script(
        "argsy",
        json!({ "contributes": { "views": [
            { "id": "one", "title": "One", "page": "dist/one.html", "opens": ["tab"], "newTab": true },
            { "id": "many", "title": "Many", "page": "dist/many.html", "opens": ["tab"], "newTab": true, "multiple": true }
        ] } }),
        &idle("main"),
        &[("one", &one), ("many", &many)],
        "args-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let seen =
        |app: &TestApp, window: &mut TestAppWindow<Workspace>, key: &str, expected: Value| {
            until(app, window, &format!("{key} never read {expected}"), |_| {
                data.saved("argsy", "args-scope", key)
                    .is_some_and(|value| value["seen"] == expected)
            });
        };
    let tabs = |window: &mut TestAppWindow<Workspace>, view: &str| {
        window.read(|w, _| w.shown.plugin_tabs.iter().filter(|tab| tab.view == view).count())
    };
    let frame = |window: &mut TestAppWindow<Workspace>| {
        window.read(|w, _| {
            w.shown.plugin_tabs
                .iter()
                .find(|tab| tab.view == "one")
                .map(|tab| tab.page.entity_id())
        })
    };
    let open = |window: &mut TestAppWindow<Workspace>, view: &str, args: Option<Value>| {
        window.update(|w, window, cx| {
            assert!(w.open_plugin_view("argsy", view, args, window, cx));
        });
    };

    open(&mut window, "one", None);
    seen(&app, &mut window, "one", Value::Null);
    let first = frame(&mut window);

    // A tab that is open with no args takes the first ones by starting over, and the same ones again change nothing.
    open(&mut window, "one", Some(json!({ "n": 1 })));
    seen(&app, &mut window, "one", json!({ "n": 1 }));
    let second = frame(&mut window);
    assert_ne!(first, second);
    open(&mut window, "one", Some(json!({ "n": 1 })));
    open(&mut window, "one", None);
    assert_eq!(frame(&mut window), second);
    open(&mut window, "one", Some(json!({ "n": 2 })));
    seen(&app, &mut window, "one", json!({ "n": 2 }));
    assert_ne!(frame(&mut window), second);
    assert_eq!(tabs(&mut window, "one"), 1);

    // A `multiple` page opens a tab for each args, and shows the one that has them already.
    for (args, count) in [(1, 1), (2, 2), (1, 2)] {
        open(&mut window, "many", Some(json!({ "n": args })));
        assert_eq!(tabs(&mut window, "many"), count, "args {args}");
    }
}

/// A page that saves the state it finds for its tab, sets `{ n: 1 }` if it found none, and saves that it did.
fn keeps_tab_state() -> String {
    #[derive(Clone)]
    enum Step {
        Read,
        Set,
    }
    fake::script("page", || {
        let mut wait = Pending::default();
        move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Start => wait.call(cx, "tabState", json!({}), Step::Read),
            Hear::Deliver(kind, id, text) => match wait.answered(kind, id, text) {
                Some((Step::Read, Ok(state))) => {
                    cx.save("seen", &state);
                    if state.is_null() {
                        wait.call(cx, "setTabState", json!({ "state": { "n": 1 } }), Step::Set);
                    } else {
                        cx.save("set", &json!(true));
                    }
                }
                Some((Step::Set, Ok(_))) => cx.save("set", &json!(true)),
                _ => {}
            },
            _ => {}
        }
    })
}

#[test]
fn a_plugin_tabs_saved_state_comes_back_after_a_relaunch() {
    let dir = std::env::temp_dir().join(format!("wings-native-tab-state-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let file = dir.join("workspace.json");
    let data = Data::temp();
    data.install_script(
        "keeper",
        json!({ "contributes": { "views": [{ "id": "page", "title": "Keeper", "page": "dist/page.html", "opens": ["tab"], "newTab": true }] } }),
        &idle("main"),
        &[("page", &keeps_tab_state())],
        "keeper-scope",
    );
    {
        let (app, mut window) = open_plugins(&data, &Arc::default(), |config| {
            config.state = Some(file.clone())
        });
        window.update(|w, window, cx| {
            assert!(w.open_plugin_view("keeper", "page", None, window, cx))
        });
        until(&app, &mut window, "the page never saved its state", |_| {
            data.saved("keeper", "keeper-scope", "set") == Some(json!(true))
        });
        app.run_until_parked();
    }
    let (app, mut window) = open_plugins(&data, &Arc::default(), |config| {
        config.state = Some(file.clone())
    });
    until(
        &app,
        &mut window,
        "the relaunched tab never read its saved state",
        |_| data.saved("keeper", "keeper-scope", "seen") == Some(json!({ "n": 1 })),
    );
    fs::remove_dir_all(dir).unwrap();
}

/// A main that, once it hears of two panes, focuses the first and saves its id.
fn focuser() -> String {
    fake::script("main", || {
        let (mut done, mut wait) = (false, Pending::default());
        move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Deliver("panes", _, text) => {
                let panes = said(text);
                if panes.as_array().unwrap().len() >= 2 && !done {
                    done = true;
                    wait.call(
                        cx,
                        "focusPane",
                        json!({ "paneId": panes[0]["paneId"] }),
                        panes[0]["paneId"].clone(),
                    );
                }
            }
            Hear::Deliver(kind, id, text) => {
                if let Some((pane, Ok(_))) = wait.answered(kind, id, text) {
                    cx.save("focused", &pane);
                }
            }
            _ => {}
        }
    })
}

#[test]
fn a_plugin_focusing_a_pane_shows_the_tab_it_is_in() {
    use super::Active::Terminal;
    let data = Data::temp();
    data.install_script(
        "focuser",
        json!({ "permissions": { "panes": [] } }),
        &focuser(),
        &[],
        "focuser-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    // A new tab is shown, and the plugin hears of its pane.
    press(&mut window, "t");
    until(
        &app,
        &mut window,
        "the plugin never focused the first pane",
        |_| data.saved("focuser", "focuser-scope", "focused").is_some(),
    );
    app.run_until_parked();
    assert_eq!(window.read(|w, _| w.active()), Terminal(0));
}

/// One request on the app's socket, as the `wings` command sends it, answered while the window runs.
fn ask_socket(
    app: &TestApp,
    window: &mut TestAppWindow<Workspace>,
    socket: &std::path::Path,
    request: Value,
) -> Value {
    use std::io::{BufRead, BufReader, Write};
    let answer = Arc::new(Mutex::new(None));
    let (found, socket) = (answer.clone(), socket.to_owned());
    std::thread::spawn(move || {
        let stream = std::os::unix::net::UnixStream::connect(socket).unwrap();
        writeln!(&stream, "{request}").unwrap();
        // The app also writes empty lines and events on the connection; the reply has the request's id.
        for line in BufReader::new(&stream).lines() {
            let message: Value = serde_json::from_str(&line.unwrap()).unwrap_or(Value::Null);
            if message.get("id") == Some(&json!(1)) {
                *found.lock().unwrap() = Some(message);
                return;
            }
        }
    });
    until(app, window, "the app never answered on the socket", |_| {
        answer.lock().unwrap().is_some()
    });
    answer.lock().unwrap().take().unwrap()
}

/// A main with the hook `SessionStart`, which greets the session's source and project, and the tool `hi`.
fn hooker() -> String {
    fake::script("main", || {
        |cx: &mut Cx<'_>, hear: Hear<'_>| {
            let Hear::Deliver("tool", token, text) = hear else {
                return;
            };
            let call = said(text);
            let text = if call["hook"] == true {
                let project = call["project"]["name"].as_str().unwrap_or("no project");
                json!({ "context": format!("hello {} in {project}", call["arguments"]["source"].as_str().unwrap_or("undefined")) }).to_string()
            } else {
                format!(
                    "hi {}",
                    call["arguments"]["name"].as_str().unwrap_or("undefined")
                )
            };
            cx.call(
                "toolDone",
                json!({ "token": token, "text": text, "isError": false }),
            );
        }
    })
}

#[test]
fn claude_code_reaches_the_app_through_its_socket_and_a_hook_reaches_the_plugin() {
    let data = Data::temp();
    data.install_script(
        "hooker",
        json!({ "contributes": { "hooks": ["SessionStart"], "mcpTools": [{ "name": "hi", "description": "Says hi", "inputSchema": { "type": "object" } }], "mcpInstructions": "Hooker (hooker__*): says hi." } }),
        &hooker(),
        &[],
        "hooker-scope",
    );
    // What a crash left behind: a socket file nothing listens on, which the app replaces.
    let socket = data.root.join("app-data/mcp.sock");
    fs::create_dir_all(socket.parent().unwrap()).unwrap();
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    let (app, mut window) = open_plugins(&data, &Arc::default(), |config| {
        config.socket = Some(socket.clone())
    });

    let list = ask_socket(&app, &mut window, &socket, json!({ "id": 1, "op": "list" }));
    let names: Vec<&str> = list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    for name in [
        "search_history",
        "list_sessions",
        "read_pane",
        "open_pane",
        "hooker__hi",
    ] {
        assert!(names.contains(&name), "{name} in {names:?}");
    }
    assert_eq!(
        list["instructions"],
        json!([crate::workspace::claude::AGENT_MESSAGES, "Hooker (hooker__*): says hi."])
    );

    // The main may still be starting; Claude Code's next call finds it.
    let started = Instant::now();
    let call = loop {
        let call = ask_socket(
            &app,
            &mut window,
            &socket,
            json!({ "id": 1, "op": "call", "name": "hooker__hi", "arguments": { "name": "Claude" } }),
        );
        let text = call["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if !text.contains("still starting") || started.elapsed() > Duration::from_secs(10) {
            break call;
        }
    };
    assert_eq!(
        call["result"],
        json!({ "content": [{ "type": "text", "text": "hi Claude" }], "isError": false })
    );

    let hook = ask_socket(
        &app,
        &mut window,
        &socket,
        json!({ "id": 1, "op": "hook", "input": { "hook_event_name": "SessionStart", "source": "startup" } }),
    );
    assert_eq!(
        hook["result"],
        json!({ "context": "hello startup in no project" })
    );

    let sessions = ask_socket(
        &app,
        &mut window,
        &socket,
        json!({ "id": 1, "op": "call", "name": "list_sessions", "arguments": {} }),
    );
    assert_eq!(sessions["result"]["isError"], false, "{sessions}");

    let status = json!({ "session_id": "3c21b0c5-8113-4f55-9493-fa156c3fa369", "rate_limits": { "five_hour": { "used_percentage": 40 } } });
    ask_socket(
        &app,
        &mut window,
        &socket,
        json!({ "id": 1, "op": "statusline", "status": status, "account": "work" }),
    );
    let view = window.read(|w, _| crate::page::plugin::Env::statusline(&*w.plugin_env));
    assert_eq!(view["rateLimits"][0]["fiveHour"]["usedPercentage"], 40.0);
    assert_eq!(view["rateLimits"][0]["account"], "work");
}

/// A chat page as far as other Claude Code sessions see it: it says its agent works, in session `s-1` under the default
/// account, keeps each message another agent sends it under `message`, and answers that it sent it when it may.
fn messaged_page() -> String {
    messaged_page_of(json!({ "state": "working", "name": "Fix the checkout", "sessionId": "s-1", "account": { "name": null } }))
}

/// `messaged_page`, whose agent is what `agent` says.
fn messaged_page_of(agent: Value) -> String {
    fake::script("page", move || {
        let agent = agent.clone();
        let mut started = false;
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if !std::mem::replace(&mut started, true) {
                cx.call("setAgent", json!({ "agent": agent }));
            }
            if let Hear::Deliver("agentMessage", token, text) = hear {
                let message = said(text);
                cx.save("message", &message);
                let done = json!({ "submitted": message["submit"] }).to_string();
                cx.call("toolDone", json!({ "token": token, "text": done, "isError": false }));
            }
        }
    })
}

/// Claude Code in another session finds the agent of a chat tab with `list_sessions`, messages it with `send_to_agent`,
/// and waits for its turn with `wings wait` (`pane_busy`), as it does an agent in a pane.
#[test]
fn another_session_lists_a_chat_tabs_agent_and_messages_it() {
    let data = Data::temp();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"] }]);
    data.install_script("chatty", json!({ "contributes": { "ui": ["agents"], "views": views } }), &fake::idle("main"),
        &[("chat", &messaged_page())], "chatty-scope");
    let socket = data.root.join("app-data/mcp.sock");
    fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let (app, mut window) = open_plugins(&data, &Arc::default(), |config| config.socket = Some(socket.clone()));
    window.update(|w, window, cx| assert!(w.open_plugin_view("chatty", "chat", None, window, cx)));
    until(&app, &mut window, "the chat never said what its agent does", |w| !w.tab_agents().is_empty());
    let tab = window.read(|w, _| format!("tab-{}", w.shown.plugin_tabs[0].id));
    let call = |window: &mut TestAppWindow<Workspace>, name: &str, arguments: Value| -> Value {
        let answer = ask_socket(&app, window, &socket, json!({ "id": 1, "op": "call", "name": name, "arguments": arguments }));
        assert_eq!(answer["result"]["isError"], false, "{answer}");
        serde_json::from_str(answer["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    };

    let listed = call(&mut window, "list_sessions", json!({}));
    let found = &listed["tabs"][0];
    assert_eq!((found["tabId"].as_str(), found["plugin"].as_str()), (Some(tab.as_str()), Some("chatty")));
    assert_eq!(found["agent"], json!({ "state": "working", "waitingFor": null, "summary": null, "sessionId": "s-1", "name": "Fix the checkout", "account": "default" }));

    // "Let agents message each other" is off: the message waits in the chat's box.
    let sent = call(&mut window, "send_to_agent", json!({ "pane_id": tab, "message": "Review my change." }));
    assert_eq!((sent["sent"].as_bool(), sent["submitted"].as_bool()), (Some(true), Some(false)), "{sent}");
    let heard = data.saved("chatty", "chatty-scope", "message").unwrap();
    assert_eq!(heard, json!({ "text": "(Message from another agent, sent through Wings.)\nReview my change.", "submit": false }));
    // On: the chat sends it, and the caller gets a command that waits for the chat's turn.
    window.update(|w, _, cx| w.set_prefs(|prefs| prefs.agents_message = true, cx));
    let sent = call(&mut window, "send_to_agent", json!({ "pane_id": tab, "message": "Go." }));
    assert_eq!(sent["submitted"], true, "{sent}");
    assert!(sent["waitCommand"].as_str().unwrap().ends_with(&format!("wait {tab}")), "{sent}");
    assert_eq!(data.saved("chatty", "chatty-scope", "message").unwrap()["submit"], true);
    let busy = ask_socket(&app, &mut window, &socket, json!({ "id": 1, "op": "pane_busy", "pane": tab }));
    assert_eq!(busy["result"], json!({ "busy": true, "agent": true, "tab": true, "sessionId": "s-1" }));

    // A plugin's message by the session's id finds the tab it is open in, and one that isn't open starts nothing.
    let mut to_session = |session: &str| {
        let (reply, answer) = crate::page::runtime::Reply::channel();
        window.update(|w, _, cx| w.send_to_session(session, "Wake up.", reply, cx));
        answer.wait(Duration::from_secs(10)).expect("the message was never answered")
    };
    assert_eq!(serde_json::from_str::<Value>(&to_session("s-1").unwrap()).unwrap(), json!({ "submitted": true }));
    assert_eq!(data.saved("chatty", "chatty-scope", "message").unwrap(), json!({ "text": "Wake up.", "submit": true }));
    assert_eq!(to_session("s-gone").unwrap_err(), "That session isn't open in Wings");
}

/// An agent whose turn ended with a question to the user needs them as one on a permission prompt does, but no message
/// answers anything there: Wings refused both. A page that doesn't say which it is keeps the refusal.
#[test]
fn an_agent_that_ended_its_turn_with_a_question_takes_a_message_and_one_with_a_prompt_open_takes_none() {
    let send = |asking: Option<bool>| {
        let data = Data::temp();
        let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"] }]);
        let mut agent = json!({ "state": "blocked", "name": "Fix the checkout", "summary": "Make the change?", "sessionId": "s-1" });
        if let Some(asking) = asking {
            agent["asking"] = json!(asking);
        }
        data.install_script("chatty", json!({ "contributes": { "ui": ["agents"], "views": views } }), &fake::idle("main"),
            &[("chat", &messaged_page_of(agent))], "chatty-scope");
        let socket = data.root.join("app-data/mcp.sock");
        fs::create_dir_all(socket.parent().unwrap()).unwrap();
        let (app, mut window) = open_plugins(&data, &Arc::default(), |config| config.socket = Some(socket.clone()));
        window.update(|w, window, cx| {
            assert!(w.open_plugin_view("chatty", "chat", None, window, cx));
            w.set_prefs(|prefs| prefs.agents_message = true, cx);
        });
        until(&app, &mut window, "the chat never said what its agent does", |w| !w.tab_agents().is_empty());
        let tab = window.read(|w, _| format!("tab-{}", w.shown.plugin_tabs[0].id));
        let mut call = |name: &str, arguments: Value| ask_socket(&app, &mut window, &socket, json!({ "id": 1, "op": "call", "name": name, "arguments": arguments }));
        let listed = call("list_sessions", json!({}));
        let listed: Value = serde_json::from_str(listed["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let sent = call("send_to_agent", json!({ "pane_id": tab, "message": "Which date?" }));
        let said = sent["result"]["content"][0]["text"].as_str().unwrap().to_owned();
        (listed["tabs"][0]["agent"].clone(), sent["result"]["isError"].as_bool().unwrap(), said, data.saved("chatty", "chatty-scope", "message").is_some())
    };
    let (agent, refused, said, heard) = send(Some(false));
    assert!(!refused && heard, "{said}");
    assert_eq!((agent["state"].as_str(), agent["waitingFor"].is_null()), (Some("blocked"), true), "{agent}");
    for asking in [Some(true), None] {
        let (agent, refused, said, heard) = send(asking);
        assert!(refused && !heard && said.contains("waiting for an answer (Make the change?)"), "{asking:?}: {said}");
        assert_eq!(agent["waitingFor"], "Make the change?", "{asking:?}");
    }
}

/// A page with a button in its bottom right corner that counts its presses. `props` is what `mount` puts on the root.
fn corner_page(props: Value) -> String {
    let mut pressed = 0;
    fake::page("page", move |event| {
        pressed += usize::from(event.is_some());
        json!({ "id": 0, "type": "#root", "props": props, "children": [
            { "id": 1, "type": "Stack", "props": { "grow": true }, "children": [{ "id": 2, "type": "#text", "text": format!("Pressed {pressed}.") }] },
            { "id": 3, "type": "Row", "props": { "justify": "end" }, "children": [
                { "id": 4, "type": "Button", "props": { "onClick": "4:click" }, "children": [{ "id": 5, "type": "#text", "text": "Corner" }] }] }] })
    })
}

#[test]
fn a_fill_tab_page_reaches_its_cards_edges_and_one_that_does_not_fill_keeps_its_padding() {
    let data = Data::temp();
    data.install_script(
        "framed",
        json!({ "contributes": { "views": [
            { "id": "filled", "title": "Filled", "page": "dist/filled.html", "opens": ["tab"], "newTab": true },
            { "id": "padded", "title": "Padded", "page": "dist/padded.html", "opens": ["tab"], "newTab": true }
        ] } }),
        &idle("main"),
        &[
            ("filled", &corner_page(json!({ "fill": true }))),
            ("padded", &corner_page(json!({}))),
        ],
        "framed-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let shows = |app: &TestApp, window: &mut TestAppWindow<Workspace>, view: &str, text: &str| {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            app.run_until_parked();
            window.draw();
            let page = window.read(|w, cx| {
                w.shown.plugin_tabs
                    .iter()
                    .find(|tab| tab.view == view)
                    .map(|tab| tab.page.read(cx).text())
                    .unwrap_or_default()
            });
            if page.contains(text) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{view} shows {page:?}, not {text:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let viewport = window.update(|_, window, _| window.viewport_size());
    // `inset` points in from the bottom right corner of the tab's card, which sits 8pt in from the window's right and
    // bottom edges (the desktop's `p-2 pt-0`) inside a 1pt border.
    let click = |app: &TestApp, window: &mut TestAppWindow<Workspace>, inset: f32| {
        let at = point(
            viewport.width - px(9.0 + inset),
            viewport.height - px(9.0 + inset),
        );
        window.simulate_click(at, MouseButton::Left);
        std::thread::sleep(Duration::from_millis(100));
        app.run_until_parked();
        window.draw();
    };

    // A fill page's button is right in the card's corner.
    window
        .update(|w, window, cx| assert!(w.open_plugin_view("framed", "filled", None, window, cx)));
    shows(&app, &mut window, "filled", "Pressed 0.");
    click(&app, &mut window, 2.0);
    shows(&app, &mut window, "filled", "Pressed 1.");

    // Any other page sits inside plugin-ui.css's 14px of `.w-shell` padding: the corner is empty, and the button is
    // just inside the padding.
    window
        .update(|w, window, cx| assert!(w.open_plugin_view("framed", "padded", None, window, cx)));
    shows(&app, &mut window, "padded", "Pressed 0.");
    click(&app, &mut window, 2.0);
    shows(&app, &mut window, "padded", "Pressed 0.");
    click(&app, &mut window, 16.0);
    shows(&app, &mut window, "padded", "Pressed 1.");
}

/// A main that lists a section under each project that doesn't say it has the section off, as a plugin that skips what
/// the user turned off, and saves the projects it heard.
fn sectioner() -> String {
    fake::script("main", || {
        |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Deliver("projects", _, text) = hear {
                cx.save("projects", &said(text));
                for project in said(text).as_array().unwrap() {
                    if project["hiddenSections"]
                        .as_array()
                        .is_some_and(|off| off.contains(&json!("sectioner:issues")))
                    {
                        continue;
                    }
                    let rows = json!([
                        { "id": "r1", "label": "First", "open": { "view": "board" } },
                        { "id": "r2", "label": "Second", "open": { "view": "board" } },
                    ]);
                    cx.call(
                        "setProjectSection",
                        json!({ "projectId": project["id"], "sectionId": "issues", "rows": rows }),
                    );
                }
            }
        }
    })
}

#[test]
fn a_section_turned_off_in_the_projects_menu_hides_for_that_project_stays_off_after_a_restart_and_the_plugin_hears_it() {
    use std::path::Path;

    use super::{
        context_menu::MenuTarget,
        project_sections::{ListItem, section_key},
    };
    let data = Data::temp();
    let (project, other) = (data.root.join("project"), data.root.join("other"));
    let spaces: Vec<_> = [&project, &other]
        .iter()
        .map(|folder| {
            fs::create_dir_all(folder).unwrap();
            json!({ "id": folder, "name": folder.file_name().unwrap().to_string_lossy(), "path": folder })
        })
        .collect();
    fs::write(data.root.join("spaces.json"), serde_json::to_vec(&spaces).unwrap()).unwrap();
    data.install_script(
        "sectioner",
        json!({ "contributes": {
            "views": [{ "id": "board", "title": "Board", "page": "dist/board.html", "opens": ["tab"] }],
            "projectSections": [{ "id": "issues", "title": "Issues", "all": "board" }],
        } }),
        &sectioner(),
        &[("board", &fake::page("page", |_| json!({ "id": 0, "type": "#root", "props": {}, "children": [] })))],
        "sectioner-scope",
    );
    let key = section_key("sectioner", "issues");
    let launch = |data: &Data| {
        let (project, data_root) = (project.clone(), data.root.clone());
        open_plugins(data, &Arc::default(), move |config| {
            config.project = project;
            config.projects = Some(data_root.join("spaces.json"));
            config.state = Some(data_root.join("workspace.json"));
        })
    };
    let shows = |w: &Workspace, folder: &Path| {
        let order: Vec<usize> = (0..w.projects.len()).collect();
        w.sidebar_slots(&order).iter().any(
            |slot| matches!(slot, ListItem::Sections(at, groups) if *at == folder && !groups.is_empty()),
        )
    };
    let (app, mut window) = launch(&data);
    until(&app, &mut window, "the sections never listed", |w| shows(w, &project) && shows(w, &other));

    // The menu lists the section checked; unchecking hides it under this project only.
    window.update(|w, _, cx| w.open_menu(MenuTarget::Project(project.clone()), point(px(100.0), px(100.0)), cx));
    window.read(|w, _| assert_eq!(w.section_choices(&project), [(key.clone(), "Issues".to_owned(), true)]));
    click_spot(&mut window, "menu:Issues");
    window.read(|w, _| {
        assert!(!shows(w, &project) && shows(w, &other));
        assert_eq!(w.section_choices(&project), [(key.clone(), "Issues".to_owned(), false)]);
        assert_eq!(w.section_choices(&other), [(key.clone(), "Issues".to_owned(), true)]);
    });
    // The plugin is told which project has it off, the other not.
    until(&app, &mut window, "the plugin never heard", |_| {
        let heard = data.saved("sectioner", "sectioner-scope", "projects").unwrap();
        let off = |folder: &Path| heard.as_array().unwrap().iter().find(|p| p["path"] == json!(folder)).unwrap()["hiddenSections"].clone();
        off(&project) == json!([key]) && off(&other) == Value::Null
    });

    // It stays off after a restart.
    drop((window, app));
    let (app, mut window) = launch(&data);
    until(&app, &mut window, "the other never listed", |w| shows(w, &other));
    window.read(|w, _| assert!(!shows(w, &project) && !w.section_choices(&project)[0].2));

    // Checking it again lists it, as the plugin fills it again.
    window.update(|w, _, cx| w.open_menu(MenuTarget::Project(project.clone()), point(px(100.0), px(100.0)), cx));
    click_spot(&mut window, "menu:Issues");
    until(&app, &mut window, "the section never came back", |w| shows(w, &project));
    window.read(|w, _| assert!(w.section_choices(&project)[0].2));
}

#[test]
fn a_section_hidden_from_its_plugins_page_hides_under_every_project_stays_hidden_after_a_restart_and_the_plugin_hears_it() {
    use std::path::Path;

    use super::{
        project_sections::{ListItem, section_key},
    };
    let data = Data::temp();
    let (project, other) = (data.root.join("project"), data.root.join("other"));
    let spaces: Vec<_> = [&project, &other]
        .iter()
        .map(|folder| {
            fs::create_dir_all(folder).unwrap();
            json!({ "id": folder, "name": folder.file_name().unwrap().to_string_lossy(), "path": folder })
        })
        .collect();
    fs::write(data.root.join("spaces.json"), serde_json::to_vec(&spaces).unwrap()).unwrap();
    data.install_script(
        "sectioner",
        json!({ "contributes": {
            "views": [{ "id": "board", "title": "Board", "page": "dist/board.html", "opens": ["tab"] }],
            "projectSections": [{ "id": "issues", "title": "Issues", "all": "board" }],
        } }),
        &sectioner(),
        &[("board", &fake::page("page", |_| json!({ "id": 0, "type": "#root", "props": {}, "children": [] })))],
        "sectioner-scope",
    );
    let key = section_key("sectioner", "issues");
    let launch = |data: &Data| {
        let (project, data_root) = (project.clone(), data.root.clone());
        open_plugins(data, &Arc::default(), move |config| {
            config.project = project;
            config.projects = Some(data_root.join("spaces.json"));
            config.state = Some(data_root.join("workspace.json"));
        })
    };
    let shows = |w: &Workspace, folder: &Path| {
        let order: Vec<usize> = (0..w.projects.len()).collect();
        w.sidebar_slots(&order).iter().any(
            |slot| matches!(slot, ListItem::Sections(at, groups) if *at == folder && !groups.is_empty()),
        )
    };
    let (app, mut window) = launch(&data);
    until(&app, &mut window, "the sections never listed", |w| shows(w, &project) && shows(w, &other));

    // Hidden from the plugin's page, it goes under both projects and leaves the projects' menus.
    window.update(|w, _, cx| w.set_section_hidden(&key, true, cx));
    window.read(|w, _| {
        assert!(!shows(w, &project) && !shows(w, &other));
        assert!(w.section_choices(&project).is_empty() && w.section_choices(&other).is_empty());
    });
    until(&app, &mut window, "the plugin never heard", |_| {
        let heard = data.saved("sectioner", "sectioner-scope", "projects").unwrap();
        let off = |folder: &Path| heard.as_array().unwrap().iter().find(|p| p["path"] == json!(folder)).unwrap()["hiddenSections"].clone();
        off(&project) == json!([key]) && off(&other) == json!([key])
    });

    // It stays hidden after a restart.
    drop((window, app));
    let (app, mut window) = launch(&data);
    window.read(|w, _| assert!(w.side.section_hidden(&key)));
    window.read(|w, _| assert!(!shows(w, &project) && !shows(w, &other)));

    // Shown again, the plugin fills it under both.
    window.update(|w, _, cx| w.set_section_hidden(&key, false, cx));
    until(&app, &mut window, "the section never came back", |w| shows(w, &project) && shows(w, &other));
    window.read(|w, _| assert_eq!(w.section_choices(&project), [(key.clone(), "Issues".to_owned(), true)]));
}

/// Settings, Appearance lists each plugin's sidebar section with a switch that hides it under every project.
#[test]
fn settings_appearance_hides_a_plugins_sidebar_section_everywhere() {
    let data = Data::temp();
    data.install_script(
        "sectioner",
        json!({ "contributes": {
            "views": [{ "id": "board", "title": "Board", "page": "dist/board.html", "opens": ["tab"] }],
            "projectSections": [{ "id": "issues", "title": "Issues", "all": "board" }],
        } }),
        &sectioner(),
        &[("board", &fake::page("page", |_| json!({ "id": 0, "type": "#root", "props": {}, "children": [] })))],
        "sectioner-scope",
    );
    let key = super::project_sections::section_key("sectioner", "issues");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    until(&app, &mut window, "the plugin never loaded", |w| !w.plugins.is_empty());
    window.update(|w, window, cx| {
        w.open_settings(window, cx);
        w.set_settings_section(super::settings::Section::Appearance, cx);
    });
    app.run_until_parked();
    window.draw();
    click_spot(&mut window, "sidebar-section-0");
    window.read(|w, _| assert!(w.side.section_hidden(&key)));
    window.draw();
    click_spot(&mut window, "sidebar-section-0");
    window.read(|w, _| assert!(!w.side.section_hidden(&key)));
}

/// A plugin's section rows in the sidebar are drawn outside the sidebar's own files, and follow its text size.
#[test]
fn a_plugin_sections_row_follows_the_sidebar_text_size() {
    let data = Data::temp();
    data.install_script(
        "sectioner",
        json!({ "contributes": {
            "views": [{ "id": "board", "title": "Board", "page": "dist/board.html", "opens": ["tab"] }],
            "projectSections": [{ "id": "issues", "title": "Issues", "all": "board" }],
        } }),
        &sectioner(),
        &[("board", &fake::page("page", |_| json!({ "id": 0, "type": "#root", "props": {}, "children": [] })))],
        "sectioner-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    until(&app, &mut window, "the section row never drew", |_| {
        crate::ui::spot_at("section-row:r1").is_some()
    });
    let height_after = |window: &mut TestAppWindow<Workspace>, size: f32| {
        window.update(|w, _, cx| w.set_sidebar_text(size, cx));
        window.draw();
        let height: f32 = crate::ui::spot_at("section-row:r1").expect("the row wasn't drawn").size.height.into();
        height
    };
    let (small, default, large) = (height_after(&mut window, 11.0), height_after(&mut window, 12.0), height_after(&mut window, 13.0));
    assert!(small < default && default < large, "{small} {default} {large}");
}

/// The current project's sections sit in its raised card, under its rows.
#[test]
fn the_current_projects_sections_sit_in_its_card() {
    let data = Data::temp();
    data.install_script(
        "sectioner",
        json!({ "contributes": {
            "views": [{ "id": "board", "title": "Board", "page": "dist/board.html", "opens": ["tab"] }],
            "projectSections": [{ "id": "issues", "title": "Issues", "all": "board" }],
        } }),
        &sectioner(),
        &[("board", &fake::page("page", |_| json!({ "id": 0, "type": "#root", "props": {}, "children": [] })))],
        "sectioner-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    until(&app, &mut window, "the section row never drew", |_| crate::ui::spot_at("section-row:r1").is_some());
    let card = crate::ui::spot_at("current-project-card").expect("the project has no card");
    let row = crate::ui::spot_at("section-row:r1").unwrap();
    assert!(card.contains(&row.center()), "the section row {row:?} is outside the card {card:?}");
}

/// A section shows its first row and a count until its name is clicked, so a project's lists don't push the next
/// project off the sidebar.
#[test]
fn a_section_shows_its_first_row_until_it_is_opened() {
    let data = Data::temp();
    data.install_script(
        "sectioner",
        json!({ "contributes": {
            "views": [{ "id": "board", "title": "Board", "page": "dist/board.html", "opens": ["tab"] }],
            "projectSections": [{ "id": "issues", "title": "Issues", "all": "board" }],
        } }),
        &sectioner(),
        &[("board", &fake::page("page", |_| json!({ "id": 0, "type": "#root", "props": {}, "children": [] })))],
        "sectioner-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    until(&app, &mut window, "the section row never drew", |_| crate::ui::spot_at("section-row:r1").is_some());
    assert!(crate::ui::spot_at("section-row:r2").is_none(), "a folded section shows only its first row");
    click_spot(&mut window, "section-toggle:sectioner:issues");
    window.draw();
    assert!(crate::ui::spot_at("section-row:r2").is_some(), "the opened section shows the rest");
}

/// A page that saves the terminals Wings tells it of, under `terminals`.
fn terminals_page() -> String {
    fake::script("page", || {
        |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Deliver("terminals", _, text) = hear {
                cx.save("terminals", &said(text));
            }
        }
    })
}

/// Claude in a chat tab calls Wings' `open_pane`: the terminal is a tab of its own, named after its command and lent to the
/// chat, whose page hears it as Claude's; you stay where you were. It goes on in its tab once the chat closes. An agent's
/// tab whose plugin doesn't show its terminals gets a tab that isn't lent.
#[test]
fn a_chat_tabs_agent_opens_its_terminals_as_tabs_lent_to_the_chat() {
    let data = Data::temp();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }]);
    data.install_script("chatty", json!({ "contributes": { "ui": ["agents", "terminals"], "views": views } }), &fake::idle("main"),
        &[("chat", &terminals_page())], "chatty-scope");
    data.install_script("quiet", json!({ "contributes": { "ui": ["agents"], "views": views } }), &fake::idle("main"),
        &[("chat", &terminals_page())], "quiet-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let (chatty, quiet) = window.update(|w, window, cx| {
        assert!(w.open_plugin_view("chatty", "chat", None, window, cx));
        assert!(w.open_plugin_view("quiet", "chat", None, window, cx));
        let tab = |w: &Workspace, plugin: &str| w.shown.plugin_tabs.iter().find(|tab| tab.plugin == plugin).unwrap().id;
        let (chatty, quiet) = (tab(w, "chatty"), tab(w, "quiet"));
        w.show(Active::Plugin(chatty), window, cx);
        (chatty, quiet)
    });
    let open_from = |window: &mut TestAppWindow<Workspace>, tab: usize| {
        window.update(|w, window, cx| {
            let plan = wings_connect::panes::OpenPlan {
                space_id: w.config.project.to_string_lossy().into_owned(),
                cwd: None,
                input: Some("make all".into()),
                run: false,
                next_to: Some(format!("tab-{tab}")),
            };
            w.claude_open_pane(plan, window, cx).unwrap().pane_id.parse::<usize>().unwrap()
        })
    };
    let tab_of = |w: &Workspace, pane: usize| w.shown.terminals.iter().find(|tab| tab.layout.panes().contains(&pane)).map(|tab| tab.id);
    let before = window.read(|w, _| (w.view(), w.shown.active));
    let terminal = open_from(&mut window, chatty);
    let tab = window.read(|w, cx| {
        let tab = tab_of(w, terminal).expect("a tab of its own");
        assert_eq!(w.lent_panes_of(chatty), [(tab, terminal)], "lent to the chat");
        assert_eq!((w.view(), w.shown.active), before, "the window stays where it was");
        assert_eq!(w.pane_title(terminal, cx), "make all", "the tab is named after its command");
        assert!(w.pane_projects().iter().any(|(pane, _)| *pane == terminal), "listed, so read_pane and wait reach it");
        tab
    });
    until(&app, &mut window, "the chat's page wasn't told of its terminal", |_| {
        data.saved("chatty", "chatty-scope", "terminals")
            .is_some_and(|list| list[0]["paneId"] == terminal.to_string() && list[0]["title"] == "make all" && list[0]["agent"] == true && list[0]["lent"] == true && list[0]["tab"] == tab.to_string())
    });
    let other = open_from(&mut window, quiet);
    window.read(|w, _| assert!(w.lent_panes_of(quiet).is_empty() && tab_of(w, other).is_some()));
    assert_eq!(data.saved("quiet", "quiet-scope", "terminals"), None, "a page that doesn't show terminals hears of none");
    // The chat closes: its terminal runs on, in its tab, lent no more.
    window.update(|w, window, cx| {
        let index = w.shown.plugin_tabs.iter().position(|tab| tab.id == chatty).unwrap();
        w.close_plugin_tab(index, window, cx);
    });
    window.read(|w, _| assert!(w.panes.contains_key(&terminal) && tab_of(w, terminal) == Some(tab) && w.shown.lent.is_empty()));
}

/// A chat page that shows each terminal Wings tells it of, as Claude chat's does.
fn terminals_shown_page() -> String {
    fake::script("page", || {
        |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Deliver("terminals", _, text) = hear {
                let nodes: Vec<Value> = said(text)
                    .as_array()
                    .unwrap()
                    .iter()
                    .enumerate()
                    .map(|(at, pane)| json!({ "id": at + 1, "type": "Terminal", "props": { "pane": pane["paneId"], "height": 200 }, "children": [] }))
                    .collect();
                cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": nodes }));
            }
        }
    })
}

/// What the user looks at and types into: the project, the tab and the element with the keys.
fn looking_at(window: &mut TestAppWindow<Workspace>) -> (PathBuf, Active, Option<gpui::FocusHandle>) {
    window.update(|w, window, cx| (w.config.project.clone(), w.shown.active, window.focused(cx)))
}

/// Claude in a chat tab calls `open_pane`, and the user stays where they are: in another tab, in another project, or in
/// that chat. The terminal opens beside the chat, or in a tab not shown with `new_tab`, and nothing takes the keys.
#[test]
fn a_chat_tabs_agent_opens_a_terminal_without_taking_you_from_what_you_look_at() {
    let data = Data::temp();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }]);
    data.install_script("chatty", json!({ "contributes": { "ui": ["agents", "terminals"], "views": views } }), &fake::idle("main"),
        &[("chat", &terminals_shown_page())], "chatty-scope");
    let (home, other_project, never) = (data.root.join("home"), data.root.join("elsewhere"), data.root.join("never-entered"));
    let spaces: Vec<_> = [&home, &other_project, &never]
        .iter()
        .map(|folder| {
            fs::create_dir_all(folder).unwrap();
            json!({ "id": folder, "name": folder.file_name().unwrap().to_string_lossy(), "path": folder })
        })
        .collect();
    fs::write(data.root.join("spaces.json"), serde_json::to_vec(&spaces).unwrap()).unwrap();
    let (app, mut window) = {
        let (home, root) = (home.clone(), data.root.clone());
        open_plugins(&data, &Arc::default(), move |config| {
            config.project = home;
            config.projects = Some(root.join("spaces.json"));
        })
    };
    let chat = window.update(|w, window, cx| {
        assert!(w.open_plugin_view("chatty", "chat", None, window, cx));
        w.shown.plugin_tabs.iter().find(|tab| tab.plugin == "chatty").unwrap().id
    });
    let open_from = |app: &TestApp, window: &mut TestAppWindow<Workspace>, new_tab: bool| {
        window.update(|w, window, cx| {
            let plan = wings_connect::panes::OpenPlan {
                space_id: home.to_string_lossy().into_owned(),
                cwd: None,
                input: Some("make all".into()),
                run: false,
                next_to: (!new_tab).then(|| format!("tab-{chat}")),
            };
            w.claude_open_pane(plan, window, cx).unwrap();
        });
        for _ in 0..5 {
            app.run_until_parked();
            window.draw();
        }
    };
    let panes = |window: &mut TestAppWindow<Workspace>| window.read(|w, _| w.panes.len());

    // You in a terminal tab, the chat behind it.
    super::tests::press(&mut window, "t");
    let before = looking_at(&mut window);
    assert!(matches!(before.1, Active::Terminal(_)));
    for new_tab in [false, true] {
        let count = panes(&mut window);
        open_from(&app, &mut window, new_tab);
        assert_eq!(panes(&mut window), count + 1);
        assert_eq!(looking_at(&mut window), before, "new_tab {new_tab}, you in another tab");
    }

    // You in the chat itself.
    window.update(|w, window, cx| w.show(Active::Plugin(chat), window, cx));
    let before = looking_at(&mut window);
    for new_tab in [false, true] {
        open_from(&app, &mut window, new_tab);
        assert_eq!(looking_at(&mut window), before, "new_tab {new_tab}, you in the chat");
    }

    // You in another project, the chat out of sight.
    window.update(|w, window, cx| w.switch_project(other_project.clone(), window, cx));
    let before = looking_at(&mut window);
    for new_tab in [false, true] {
        open_from(&app, &mut window, new_tab);
        assert_eq!(looking_at(&mut window), before, "new_tab {new_tab}, you in another project");
    }

    // The chat's agent opens a terminal in a project nobody entered yet, by its folder.
    window.update(|w, window, cx| {
        let plan = wings_connect::panes::OpenPlan {
            space_id: never.to_string_lossy().into_owned(),
            cwd: None,
            input: None,
            run: false,
            next_to: None,
        };
        w.claude_open_pane(plan, window, cx).unwrap();
    });
    assert_eq!(looking_at(&mut window), before, "a project not entered yet");
}

/// A chat page that shows each terminal Wings tells it of, and a dialog or sheet (`kind`) of its own over them once its
/// button is pressed, which counts how often it was asked to close.
fn terminals_under(kind: &'static str) -> String {
    fake::script("page", move || {
        let (mut panes, mut open, mut closed) = (Vec::new(), false, 0);
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            match hear {
                Hear::Deliver("terminals", _, text) => panes = said(text).as_array().unwrap().clone(),
                Hear::Event("90:click", _) => open = true,
                Hear::Event("91:close", _) => {
                    closed += 1;
                    cx.save("closed", &json!(closed));
                }
                _ => return,
            }
            let mut nodes: Vec<Value> = panes
                .iter()
                .enumerate()
                .map(|(at, pane)| json!({ "id": at + 1, "type": "Terminal", "props": { "pane": pane["paneId"], "height": 300 }, "children": [] }))
                .collect();
            nodes.push(json!({ "id": 90, "type": "Button", "props": { "onClick": "90:click" }, "children": [{ "id": 92, "type": "#text", "text": "Usage" }] }));
            if open {
                nodes.push(json!({ "id": 91, "type": kind, "props": { "title": "Usage", "width": 200, "onClose": "91:close" }, "children": [] }));
            }
            cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": nodes }));
        }
    })
}

/// A terminal beside the chat disappeared while the page had a dialog of its own open (Usage), so what lies behind the page
/// showed in its place. It stays, under the dialog, which takes the clicks over it, and its output draws no page.
#[test]
fn a_pages_terminal_stays_under_the_pages_own_dialog_which_takes_the_clicks_over_it() {
    for kind in ["Dialog", "Sheet"] {
        let data = Data::temp();
        let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"] }]);
        data.install_script("chatty", json!({ "contributes": { "ui": ["agents", "terminals"], "views": views } }), &fake::idle("main"),
            &[("chat", &terminals_under(kind))], "chatty-scope");
        let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
        let chat = window.update(|w, window, cx| {
            assert!(w.open_plugin_view("chatty", "chat", None, window, cx));
            w.shown.plugin_tabs.iter().find(|tab| tab.plugin == "chatty").unwrap().id
        });
        window.update(|w, window, cx| w.sample_page_terminal(chat, "make all", window, cx));
        let id = window.update(|_, window, _| window.window_handle().window_id());
        let places = || crate::ui::slots::shown(id, crate::page::TERMINALS).into_iter().map(|(_, slot)| slot.bounds).collect::<Vec<_>>();
        until(&app, &mut window, "the terminal never showed", |_| places().len() == 1);
        let page = window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.id == chat).unwrap().page.clone());
        assert!(window.update(|_, _, cx| page.read(cx).press("Usage", 0)));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !window.read(|_, cx| page.read(cx).covers_terminals()) {
            assert!(std::time::Instant::now() < deadline, "{kind} never opened");
            std::thread::sleep(Duration::from_millis(5));
            app.run_until_parked();
            window.draw();
        }
        for _ in 0..5 {
            app.run_until_parked();
            window.draw();
        }
        assert_eq!(places().len(), 1, "{kind}: the terminal is drawn under it");

        // Its output draws the terminal and not the page.
        let renders = window.read(|_, cx| page.read(cx).renders());
        let pane = window.read(|w, _| w.page_panes_of(chat)[0]);
        for _ in 0..3 {
            window.update(|w, _, cx| w.terminal(pane).unwrap().update(cx, |_, cx| cx.notify()));
            window.draw();
        }
        assert_eq!(window.read(|_, cx| page.read(cx).renders()) - renders, 0, "{kind}");

        // A click on the terminal is one on the backdrop over it.
        let place = places()[0];
        let on_terminal = point(place.left() + px(30.0), place.top() + px(100.0));
        let keys = looking_at(&mut window).2;
        window.simulate_click(on_terminal, MouseButton::Left);
        until(&app, &mut window, "the backdrop never took the click", |_| data.saved("chatty", "chatty-scope", "closed") == Some(json!(1)));
        assert_eq!(looking_at(&mut window).2, keys, "{kind}: the terminal took no keys");

        // What Wings draws over the page is over the dialog too: a click with Settings open is Settings'.
        window.update(|w, window, cx| w.open_settings(window, cx));
        for _ in 0..5 {
            app.run_until_parked();
            window.draw();
        }
        window.simulate_click(on_terminal, MouseButton::Left);
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(5));
            app.run_until_parked();
            window.draw();
        }
        assert_eq!(data.saved("chatty", "chatty-scope", "closed"), Some(json!(1)), "{kind}: under Settings");
    }
}

/// A chat page that shows each terminal Wings tells it of, and a dialog over them once its button is pressed with a zooming
/// picture in it, as Claude chat's picture viewer is.
fn terminals_under_picture_viewer() -> String {
    fake::script("page", move || {
        let (mut panes, mut open) = (Vec::new(), false);
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            match hear {
                Hear::Deliver("terminals", _, text) => panes = said(text).as_array().unwrap().clone(),
                Hear::Event("90:click", _) => open = true,
                _ => return,
            }
            let mut nodes: Vec<Value> = panes
                .iter()
                .enumerate()
                .map(|(at, pane)| json!({ "id": at + 1, "type": "Terminal", "props": { "pane": pane["paneId"], "height": 300 }, "children": [] }))
                .collect();
            nodes.push(json!({ "id": 90, "type": "Button", "props": { "onClick": "90:click" }, "children": [{ "id": 92, "type": "#text", "text": "Open" }] }));
            if open {
                nodes.push(json!({ "id": 91, "type": "Dialog", "props": { "title": "Picture", "fill": true, "onClose": "91:close" }, "children": [
                    { "id": 93, "type": "Image", "props": { "src": "viewer-pic", "label": "Picture", "zoom": true } }] }));
            }
            cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": nodes }));
        }
    })
}

/// The picture a page's viewer shows is drawn over the dialog it is in, also when the page has terminals, which makes the
/// page draw its dialog after the window's layers: the zoomed picture draws in a layer, and that went under the dialog's own
/// surface, leaving the viewer's picture an empty box.
#[test]
fn a_zooming_picture_in_a_pages_dialog_draws_over_it_when_the_page_has_terminals() {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(2000, 1520, image::Rgba([90, 120, 200, 255])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    crate::page::images::register_bytes("chatty", "viewer-pic", png).unwrap();
    let data = Data::temp();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"] }]);
    data.install_script("chatty", json!({ "contributes": { "ui": ["agents", "terminals"], "views": views } }), &fake::idle("main"),
        &[("chat", &terminals_under_picture_viewer())], "chatty-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let chat = window.update(|w, window, cx| {
        assert!(w.open_plugin_view("chatty", "chat", None, window, cx));
        w.shown.plugin_tabs.iter().find(|tab| tab.plugin == "chatty").unwrap().id
    });
    window.update(|w, window, cx| w.sample_page_terminal(chat, "make all", window, cx));
    let id = window.update(|_, window, _| window.window_handle().window_id());
    until(&app, &mut window, "the terminal never showed", |_| !crate::ui::slots::shown(id, crate::page::TERMINALS).is_empty());
    let page = window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.id == chat).unwrap().page.clone());
    assert!(window.update(|_, _, cx| page.read(cx).press("Open", 0)));
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while !window.read(|_, cx| page.read(cx).zoom_of(93).is_some_and(|(_, stage, ready)| ready && stage.size.height > px(100.0))) {
        assert!(std::time::Instant::now() < deadline, "the picture never came in");
        std::thread::sleep(Duration::from_millis(5));
        app.run_until_parked();
        window.draw();
    }
    assert!(window.read(|_, cx| page.read(cx).covers_terminals()), "the page's dialog isn't over its terminal");
    // The dialog's fade in is over.
    app.advance_clock(crate::ui::motion::RISE * 2);
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
    // The painted quads come in the order they were drawn. The dialog is drawn after the page's terminal, so what draws over
    // the dialog's picture (a transparent marker of 6 points at its corner) is drawn after the terminal too.
    let (quads, scale) = window.update(|_, window, _| (window.painted_quads(), window.scale_factor()));
    let marker = quads.iter().rposition(|quad| (quad.bounds.size.width.0 - 6.0 * scale).abs() < 0.5).expect("the picture was never painted");
    let terminal = quads.iter().rposition(|quad| (quad.bounds.size.height.0 - 300.0 * scale).abs() < 0.5).expect("the terminal was never painted");
    assert!(marker > terminal, "the picture's layer is drawn under the dialog it is in ({marker} before the terminal's {terminal})");
}

/// A chat page that shows each terminal Wings tells it of in the start of a floating split, and a card in its end once its
/// button is pressed, which counts how often it was asked to close.
pub(super) fn terminals_beside_float() -> String {
    fake::script("page", move || {
        let (mut panes, mut open, mut closed) = (Vec::new(), false, 0);
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            match hear {
                Hear::Deliver("terminals", _, text) => panes = said(text).as_array().unwrap().clone(),
                Hear::Event("90:click", _) => open = true,
                Hear::Event("91:close", _) => {
                    closed += 1;
                    cx.save("closed", &json!(closed));
                }
                _ => return,
            }
            let mut start: Vec<Value> = panes
                .iter()
                .enumerate()
                .map(|(at, pane)| json!({ "id": at + 1, "type": "Terminal", "props": { "pane": pane["paneId"], "fill": true }, "children": [] }))
                .collect();
            start.push(json!({ "id": 90, "type": "Button", "props": { "onClick": "90:click" }, "children": [{ "id": 92, "type": "#text", "text": "Usage" }] }));
            let end = if open { json!([{ "id": 93, "type": "#text", "text": "Usage card" }]) } else { json!([]) };
            let props = json!({ "defaultSize": 200, "side": "end", "float": true, "onClose": "91:close" });
            cx.render(&json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 50, "type": "Split", "props": props, "children": [
                { "id": 51, "type": "Slot", "props": { "name": "start" }, "children": start },
                { "id": 52, "type": "Slot", "props": { "name": "end" }, "children": end }] }] }));
        }
    })
}

/// The card a page floats over its own terminals (the usage popover) hid under them, as the window draws them in a layer
/// over the page. It draws over them, takes the clicks over its own place, and a press on the terminal elsewhere closes it.
#[test]
fn a_pages_floating_card_draws_over_its_terminals() {
    let data = Data::temp();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"] }]);
    data.install_script("chatty", json!({ "contributes": { "ui": ["agents", "terminals"], "views": views } }), &fake::idle("main"),
        &[("chat", &terminals_beside_float())], "chatty-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let chat = window.update(|w, window, cx| {
        assert!(w.open_plugin_view("chatty", "chat", None, window, cx));
        w.shown.plugin_tabs.iter().find(|tab| tab.plugin == "chatty").unwrap().id
    });
    window.update(|w, window, cx| w.sample_page_terminal(chat, "make all", window, cx));
    let id = window.update(|_, window, _| window.window_handle().window_id());
    let places = || crate::ui::slots::shown(id, crate::page::TERMINALS).into_iter().map(|(_, slot)| slot.bounds).collect::<Vec<_>>();
    until(&app, &mut window, "the terminal never showed", |_| places().len() == 1);
    let page = window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.id == chat).unwrap().page.clone());
    assert!(window.update(|_, _, cx| page.read(cx).press("Usage", 0)));
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(5));
        app.run_until_parked();
        window.draw();
    }
    assert!(window.read(|_, cx| page.read(cx).covers_terminals()), "the card never opened");
    let place = places()[0];
    // The terminal's left, where the card (200 wide, on the right) isn't: a press outside the card closes it.
    let outside = point(place.left() + px(30.0), place.top() + px(100.0));
    // Under the card: the card takes it, which closes nothing.
    let inside = point(place.right() - px(60.0), place.top() + px(24.0));
    let pane = window.read(|w, _| w.page_panes_of(chat)[0]);
    window.simulate_click(inside, MouseButton::Left);
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(5));
        app.run_until_parked();
        window.draw();
    }
    assert_eq!(data.saved("chatty", "chatty-scope", "closed"), None, "a click on the card closed it");
    let on_terminal = window.update(|w, window, cx| gpui::Focusable::focus_handle(w.terminal(pane).unwrap().read(cx), cx).contains_focused(window, cx));
    assert!(!on_terminal, "a click on the card reached the terminal under it");
    window.simulate_click(outside, MouseButton::Left);
    until(&app, &mut window, "the press outside never closed it", |_| data.saved("chatty", "chatty-scope", "closed") == Some(json!(1)));
}

/// A page that saves the terminals Wings tells it of, under `key`.
fn terminals_page_saving(key: &'static str) -> String {
    fake::script("page", move || {
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Deliver("terminals", _, text) = hear {
                cx.save(key, &said(text));
            }
        }
    })
}

/// The chat's session sidebar shows the terminals of the chat in front: a sidebar of the plugin hears the list of its tab
/// on screen, and an empty one once another tab is in front.
#[test]
fn a_plugins_sidebar_hears_the_terminals_of_its_tab_in_front() {
    let data = Data::temp();
    let contributes = json!({ "ui": ["agents", "terminals"],
        "views": [{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }],
        "sidebars": [{ "id": "side", "title": "Side", "page": "dist/side.html" }] });
    data.install_script("chatty", json!({ "contributes": contributes }), &fake::idle("main"),
        &[("chat", &terminals_page()), ("side", &terminals_page_saving("side-terminals"))], "chatty-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let chat = window.update(|w, window, cx| {
        assert!(w.open_plugin_view("chatty", "chat", None, window, cx));
        assert!(w.open_sidebar_from_plugin("chatty", "side", cx));
        w.shown.plugin_tabs.iter().find(|tab| tab.plugin == "chatty").unwrap().id
    });
    let terminal = window.update(|w, window, cx| {
        let plan = wings_connect::panes::OpenPlan {
            space_id: w.config.project.to_string_lossy().into_owned(),
            cwd: None,
            input: Some("make all".into()),
            run: false,
            next_to: Some(format!("tab-{chat}")),
        };
        w.claude_open_pane(plan, window, cx).unwrap().pane_id
    });
    until(&app, &mut window, "the sidebar wasn't told of the chat's terminal", |_| {
        data.saved("chatty", "chatty-scope", "side-terminals").is_some_and(|list| list[0]["paneId"] == terminal.as_str())
    });
    window.update(|w, window, cx| w.new_terminal(window, cx));
    until(&app, &mut window, "the sidebar still lists the chat's terminal behind another tab", |_| {
        data.saved("chatty", "chatty-scope", "side-terminals") == Some(json!([]))
    });
}

/// A plugin with an issue view and two links: keys that open it, and local addresses it may open in the browser.
fn install_tracker(data: &Data, main: &str) {
    let views = json!([{ "id": "issue", "title": "Issue", "page": "dist/issue.html", "opens": ["tab"], "button": false }]);
    let links = json!([
        { "id": "issue", "title": "Issue", "pattern": "[A-Z]{1,3}-[0-9]{1,9}", "view": "issue", "arg": "key" },
        { "id": "local", "title": "Dev server", "pattern": "http://localhost:[0-9]{2,5}", "url": true },
    ]);
    let manifest = json!({ "permissions": { "openUrl": ["http://localhost:"] }, "contributes": { "views": views, "links": links } });
    data.install_script("tracker", manifest, main, &[("issue", &fake::idle("page"))], "tracker-scope");
}

/// The names of the links Wings finds in `text`, as the pages find them.
fn links_in(window: &TestAppWindow<Workspace>, text: &str) -> Vec<String> {
    window.read(|_, cx| {
        let links = cx.try_global::<crate::page::links::PageLinks>().unwrap();
        let found = wings_plugins::links::find(text, &links.rules);
        found.iter().map(|found| links.rules[found.rule].link.clone()).collect()
    })
}

#[test]
fn links_are_those_of_the_plugins_that_run_and_a_click_opens_what_the_plugin_says() {
    let data = Data::temp();
    install_tracker(&data, &fake::idle("main"));
    let system = Arc::new(FakeSystem::default());
    let (_app, mut window) = open_plugins(&data, &system, |_| {});
    assert_eq!(links_in(&window, "Fixed ABC-12, see http://localhost:5173 or XABC-1"), ["issue", "local"]);
    let target = |link: &str, text: &str| crate::page::links::LinkTarget { plugin: "tracker".into(), link: link.into(), text: text.into() };
    window.update(|w, window, cx| w.open_link(&target("issue", "ABC-12"), window, cx));
    window.read(|w, _| {
        let tab = w.shown.plugin_tabs.iter().find(|tab| tab.plugin == "tracker" && tab.view == "issue").expect("the issue opened");
        assert_eq!(tab.args, Some(json!({ "key": "ABC-12" })));
    });
    window.update(|w, window, cx| {
        w.open_link(&target("local", "http://localhost:5173"), window, cx);
        // One the plugin doesn't declare opens nothing.
        w.open_link(&target("other", "http://localhost:1"), window, cx);
    });
    // The address in its normal form, which is what the plugin's openUrl is checked against.
    assert_eq!(*system.opened.lock().unwrap(), ["http://localhost:5173/"]);
    // Turned off, its words are no links, and a click on one it drew before opens nothing.
    window.update(|w, window, cx| w.set_plugin_enabled("tracker", false, None, window, cx).unwrap());
    assert!(links_in(&window, "Fixed ABC-12").is_empty());
    window.update(|w, window, cx| w.open_link(&target("local", "http://localhost:5173"), window, cx));
    assert_eq!(system.opened.lock().unwrap().len(), 1);
}

/// Before, an address no plugin takes answered Ok and put up "Couldn't open the link", so the chat never opened it in the
/// browser.
#[test]
fn a_page_hears_when_no_plugin_opens_its_link_and_no_notice_goes_up() {
    let data = Data::temp();
    install_tracker(&data, &fake::idle("main"));
    let system = Arc::new(FakeSystem::default());
    let (app, mut window) = open_plugins(&data, &system, |_| {});
    let env = window.read(|w, _| w.plugin_env.clone());
    let mut open = |text: &'static str| {
        let answer = Arc::new(Mutex::new(None));
        let (found, env) = (answer.clone(), env.clone());
        std::thread::spawn(move || *found.lock().unwrap() = Some(crate::page::plugin::Env::open_link(&*env, text)));
        until(&app, &mut window, "the window never answered", |_| answer.lock().unwrap().is_some());
        answer.lock().unwrap().take().unwrap()
    };
    let issue = "https://github.com/o/r/issues/86#issuecomment-1";
    assert_eq!(open(issue), Err(format!("No plugin opens {issue}")));
    assert_eq!(open("ABC-12"), Ok(()));
    window.read(|w, _| {
        assert!(w.plugin_ui.notices.is_empty());
        assert!(w.shown.plugin_tabs.iter().any(|tab| tab.plugin == "tracker" && tab.view == "issue"), "the issue didn't open");
    });
}

/// A plugin narrows a link to the words it knows, like the keys of the issues there are, so "UTF-8" is no link.
#[test]
fn a_plugin_narrows_its_link_to_the_words_it_knows() {
    let data = Data::temp();
    let main = fake::script("main", || {
        let mut said = false;
        move |cx: &mut Cx<'_>, _: Hear<'_>| {
            if !std::mem::replace(&mut said, true) {
                cx.call("setLinkWords", json!({ "id": "issue", "words": ["ABC-12"] }));
                cx.call("setLinkWords", json!({ "id": "undeclared", "words": ["UTF-8"] }));
            }
        }
    });
    install_tracker(&data, &main);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let deadline = Instant::now() + Duration::from_secs(15);
    while links_in(&window, "ABC-12 and UTF-8") != ["issue"] {
        assert!(Instant::now() < deadline, "the link wasn't narrowed: {:?}", links_in(&window, "ABC-12 and UTF-8"));
        app.run_until_parked();
        window.draw();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A page in the right panel turns its spinners in the window's layer, as the tab's page does: a step of them used to
/// draw the whole page again, 30 times a second while Claude chat's session panel showed a running task.
#[test]
fn a_spinner_in_a_right_panel_page_turns_without_drawing_the_page_again() {
    let data = Data::temp();
    let page = fake::page("page", |_| {
        json!({ "id": 0, "type": "#root", "props": {}, "children": [
            { "id": 1, "type": "Spinner", "props": { "label": "Running" } },
            { "id": 2, "type": "#text", "text": "Side page" }
        ] })
    });
    data.install_script(
        "sider",
        json!({ "contributes": { "ui": ["status"], "sidebars": [{ "id": "side", "title": "Side", "page": "dist/side.html" }] } }),
        &side_main(),
        &[("side", &page)],
        "sider-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.update(|_, window, _| window.activate_window());
    window.draw();
    window.simulate_click(point(px(978.0), px(58.0)), MouseButton::Left);
    settle_slide(&app, &mut window);
    let page = window.read(|w, _| w.sidebar_pages[&("sider".to_owned(), "side".to_owned())].clone());
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !window.read(|_, cx| page.read(cx).text().contains("Side page")) {
        assert!(std::time::Instant::now() < deadline, "the page never drew its tree");
        app.run_until_parked();
        window.draw();
        std::thread::sleep(Duration::from_millis(5));
    }
    window.draw();
    window.draw();
    let before = window.read(|_, cx| page.read(cx).renders());
    for _ in 0..30 {
        app.advance_clock(crate::ui::SPIN_STEP);
        app.run_until_parked();
        window.draw();
    }
    let renders = window.read(|_, cx| page.read(cx).renders()) - before;
    assert_eq!(renders, 0, "the page drew itself {renders} times in 30 steps of its spinner");
}

/// The command palette sits in the middle of the window across, whatever the sidebars take, and its full-height
/// panel is in the middle of it down, its top staying put as the list narrows.
#[test]
fn the_command_palette_is_centred_in_the_window() {
    let data = Data::temp();
    install_sider(&data);
    for height in [640.0, 900.0] {
        let (app, mut window) = open_sized(Some(size(px(1000.0), px(height))), |config| {
            config.plugins = Some(data.paths());
        });
        window.update(|_, window, _| window.activate_window());
        window.draw();
        let panel = |window: &mut TestAppWindow<Workspace>| {
            window.draw();
            crate::ui::spot_at("palette").expect("the palette is drawn")
        };
        let check = |window: &mut TestAppWindow<Workspace>, what: &str| {
            press(window, "k");
            let full = panel(window);
            let across = full.center().x.as_f32();
            let down = full.center().y.as_f32();
            assert!((across - 500.0).abs() <= 1.0, "{what}: across {across}");
            assert!((down - height / 2.0).abs() <= 1.0, "{what} at {height}: down {down}, middle {}", height / 2.0);
            window.simulate_input("zzzz");
            let narrowed = panel(window);
            assert!(narrowed.size.height < full.size.height, "{what}: the list did not narrow");
            assert_eq!(narrowed.origin.y, full.origin.y, "{what}: the top moved");
            window.simulate_keystroke("escape");
            window.draw();
        };
        check(&mut window, "no sidebars");
        window.update(|w, _, cx| {
            w.sidebar = true;
            w.side.width = 300.0;
            cx.notify();
        });
        check(&mut window, "left sidebar");
        open_side(&app, &mut window);
        check(&mut window, "both sidebars");
    }
}

/// A 640 window holds the project sidebar, the panes' 320 and the right panel's 250 only by taking the sidebar away: the
/// panes had 142 points while the sidebar stayed docked.
#[test]
fn a_narrow_window_with_the_right_panel_open_keeps_the_main_column_its_320_by_stepping_the_sidebar_aside() {
    let data = Data::temp();
    install_sider(&data);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.simulate_resize(size(px(640.0), px(640.0)));
    // The test window takes the new size without telling the window, which reads it again here.
    window.update(|_, window, cx| window.bounds_changed(cx));
    open_side(&app, &mut window);
    window.draw();
    window.read(|w, _| {
        assert!(w.sidebar, "the user's choice is untouched");
        assert!(!w.docked(), "the sidebar steps aside for the layout");
        assert!(w.main_width(px(640.0)) >= 320.0, "main column {}", w.main_width(px(640.0)));
    });
    // Wide again, it docks again; and with the panel shut it stays docked at 640.
    window.simulate_resize(size(px(1000.0), px(640.0)));
    window.update(|_, window, cx| window.bounds_changed(cx));
    window.draw();
    window.read(|w, _| assert!(w.docked()));
    window.simulate_resize(size(px(640.0), px(640.0)));
    window.update(|w, window, cx| {
        window.bounds_changed(cx);
        w.close_right(cx);
    });
    window.draw();
    window.read(|w, _| assert!(w.docked(), "no panel, no reason to step aside"));
}

#[test]
fn a_project_with_no_tabs_opens_the_plugin_page_settings_say() {
    let data = Data::temp();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "newTab": true }]);
    data.install_script("chatty", json!({ "contributes": { "views": views } }), &fake::idle("main"),
        &[("chat", &fake::idle("page"))], "chatty-scope");
    let (_app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let other = std::env::temp_dir().join(format!("wings-native-project-opens-{}", std::process::id()));
    fs::create_dir_all(&other).unwrap();
    window.update(|w, window, cx| {
        w.set_prefs(|prefs| prefs.project_opens = "chatty:chat".into(), cx);
        w.switch_project(other.clone(), window, cx);
        assert!(w.shown.terminals.is_empty(), "a terminal opened instead");
        let Active::Plugin(id) = w.shown.active else { panic!("{:?} shows", w.shown.active) };
        let tab = w.shown.plugin_tabs.iter().find(|tab| tab.id == id).unwrap();
        assert_eq!((tab.plugin.as_str(), tab.view.as_str()), ("chatty", "chat"));
    });
    fs::remove_dir_all(other).unwrap();
}

/// A file shown from a chat link widens the dock from nothing as a sidebar's diff widens, and showing another file in it
/// leaves it as wide as it is.
#[test]
fn a_file_widens_the_dock_when_it_opens_and_not_when_another_file_replaces_it() {
    let data = Data::temp();
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    window.draw();
    let folder = std::env::temp_dir().join(format!("wings-file-widen-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let (one, two) = (folder.join("one.txt"), folder.join("two.txt"));
    std::fs::write(&one, "one\n").unwrap();
    std::fs::write(&two, "two\n").unwrap();
    let show = |window: &mut TestAppWindow<Workspace>, file: &std::path::Path| {
        window.update(|w, window, cx| w.show_file_view(file.to_path_buf(), None, window, cx));
    };
    let dock_width = || crate::ui::spot_at("file-dock").map_or(0.0, |at| at.size.width.as_f32());
    show(&mut window, &one);
    window.draw();
    let full = window.read(|w, _| w.diff_width(px(1000.0)));
    assert!(crate::ui::spot_at("file-dock").is_some());
    assert!(dock_width() < full, "it starts narrower than its width: {} of {full}", dock_width());
    // A frame at a time: the dock is in a piece that draws again for the frames the widening asks for.
    window.draw();
    app.advance_clock(crate::ui::motion::SLIDE / 2);
    window.update(|_, window, cx| window.simulate_next_frame(cx));
    window.draw();
    assert!(dock_width() > 0.0 && dock_width() < full, "it is part way: {} of {full}", dock_width());
    app.advance_clock(crate::ui::motion::SLIDE * 2);
    window.update(|_, window, cx| window.simulate_next_frame(cx));
    window.draw();
    assert_eq!(dock_width(), full);
    show(&mut window, &two);
    window.draw();
    assert_eq!(dock_width(), full, "switching files doesn't widen it again");
}
