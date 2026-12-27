//! Projects homes: a space with a folder of its own that works in several repos. Left out of the sidebar's list and the
//! plugins' repo lists, but a place where tabs open.

use std::{path::PathBuf, sync::Arc, time::Duration};

use gpui::{TestApp, TestAppWindow};
use serde_json::{Value, json};

use super::{
    Workspace,
    views::View,
    plugin_tests::{open_plugins, said, until},
};
use crate::{
    installed::fixture::Data,
    page::{
        plugin::OpenView,
        runtime::{
            Reply,
            fake::{self, Cx, Hear},
        },
    },
    projects::{Projects, test_dir},
};

/// Two repos and a home that works in them and in a third that was removed: the folders and the list file.
fn shop() -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let dir = test_dir("homes");
    let (web, api, home) = (dir.join("shop-web"), dir.join("shop-api"), dir.join("shop"));
    for folder in [&web, &api, &home] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let list = dir.join("spaces.json");
    let space = |name: &str, path: &PathBuf| json!({ "id": path, "name": name, "path": path });
    let mut shop = space("Shop", &home);
    shop["home"] = json!({ "repos": [web, "/work/shop-gone", api] });
    std::fs::write(&list, json!([space("shop-web", &web), space("shop-api", &api), shop]).to_string()).unwrap();
    (list, web, api, home)
}

#[test]
fn the_sidebar_list_leaves_homes_out_while_homes_list_their_repos_and_exec_may_run_in_them() {
    let (list, web, _, home) = shop();
    let projects = Projects::open(Some(list), web);
    let names = |entries: Vec<crate::projects::ProjectEntry>| entries.into_iter().map(|entry| entry.name).collect::<Vec<_>>();
    assert_eq!(names(projects.entries()), ["shop-web", "shop-api"]);
    let homes = projects.homes();
    assert_eq!(homes.len(), 1);
    assert_eq!((homes[0].name.as_str(), &homes[0].path), ("Shop", &home));
    assert_eq!(names(homes[0].repos.clone()), ["shop-web", "shop-api"]);
    assert!(projects.paths().contains(&home));
}

#[test]
fn a_new_home_gets_a_folder_of_its_own_and_a_claude_md_only_with_instructions() {
    let (list, web, ..) = shop();
    let root = test_dir("home-root");
    let projects = Projects::open(Some(list), web.clone()).with_home_root(root.clone());
    let repos = vec![web.to_string_lossy().into_owned()];
    let plain = projects.add_home("Shop: web & api", repos.clone(), "  ").unwrap();
    let told = projects.add_home("Shop: web & api", repos, "Keep the API stable.").unwrap();
    assert_eq!(PathBuf::from(&plain), root.join("Shop-web-api"));
    assert_eq!(PathBuf::from(&told), root.join("Shop-web-api-2"));
    assert!(!root.join("Shop-web-api/CLAUDE.md").exists());
    assert_eq!(std::fs::read_to_string(root.join("Shop-web-api-2/CLAUDE.md")).unwrap(), "Keep the API stable.\n");
    assert_eq!(projects.homes().len(), 3);
    projects.remove_home(&plain).unwrap();
    assert_eq!(projects.homes().len(), 2);
    assert!(root.join("Shop-web-api").is_dir());
}

/// A main that keeps the project list it was last told.
fn hears_projects() -> String {
    fake::script("main", || {
        |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Deliver("projects", _, text) = hear {
                cx.save("projects", &said(text));
            }
        }
    })
}

/// The chat, with a page that opens as a tab, and another plugin with one, in a window whose list holds the shop. New
/// homes are made in the folder it returns.
fn window_with_shop() -> (Data, TestApp, TestAppWindow<Workspace>, [PathBuf; 3], PathBuf) {
    window_with_shop_page(&fake::idle("page"))
}

/// `window_with_shop`, with the chat's page the script `page`.
fn window_with_shop_page(page: &str) -> (Data, TestApp, TestAppWindow<Workspace>, [PathBuf; 3], PathBuf) {
    let (list, web, api, home) = shop();
    let root = test_dir("home-made");
    let data = Data::temp();
    let chat_views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }]);
    let chat = json!({ "permissions": { "sessionChat": true }, "contributes": { "views": chat_views } });
    data.install_script("chat", chat, &hears_projects(), &[("chat", page)], "chat-scope");
    data.make_builtin("chat");
    let views = json!([{ "id": "board", "title": "Board", "page": "dist/board.html", "opens": ["tab"], "multiple": true }]);
    let board = fake::page("page", |_| json!({ "id": 0, "type": "#root", "props": {}, "children": [] }));
    data.install_script("other", json!({ "contributes": { "views": views } }), &hears_projects(), &[("board", &board)], "other-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |config| {
        config.project = web.clone();
        config.projects = Some(list);
        config.home_root = Some(root.clone());
    });
    until(&app, &mut window, "the chat plugin never came up", |w| w.has_chat());
    (data, app, window, [web, api, home], root)
}

#[test]
fn only_the_chat_is_told_of_homes_and_it_gets_their_repos() {
    let (data, app, mut window, [web, api, home], _) = window_with_shop();
    let told = |plugin: &str| data.saved(plugin, &format!("{plugin}-scope"), "projects");
    until(&app, &mut window, "the plugins never heard of the projects", |_| told("chat").is_some() && told("other").is_some());
    let ids = |list: Value| list.as_array().unwrap().iter().map(|project| project["id"].clone()).collect::<Vec<_>>();
    assert_eq!(ids(told("other").unwrap()), [json!(web), json!(api)]);
    let chat = told("chat").unwrap();
    assert_eq!(ids(chat.clone()), [json!(web), json!(api), json!(home)]);
    assert_eq!(chat[2]["home"], json!({ "repos": [web, api] }));
    assert!(chat[0].get("home").is_none());
}

#[test]
fn a_plugin_opens_a_tab_in_a_home() {
    let (_data, app, mut window, [.., home], _) = window_with_shop();
    let plan = OpenView {
        plugin: "other".into(),
        id: "board".into(),
        place: "tab".into(),
        args: None,
        size: None,
        new_tab: true,
        project: Some(home.clone()),
        after: None,
        tab_project: None,
        for_caller: None,
        by_other: true,
    };
    let (reply, answer) = Reply::channel();
    window.update(|w, window, cx| w.open_view_for_plugin(plan, reply, window, cx));
    app.run_until_parked();
    answer.wait(Duration::from_secs(5)).expect("an answer").expect("opened");
    assert!(window.read(|w, _| w.parked[&home].tabs.plugin_tabs.iter().any(|tab| tab.plugin == "other")));
}

/// The chat's tabs in the project `at` and the args each was opened with.
fn chat_tabs(window: &mut TestAppWindow<Workspace>, at: &PathBuf) -> Vec<Option<Value>> {
    window.read(|w, _| {
        let tabs = if w.config.project == *at { &w.shown.plugin_tabs } else { &w.parked[at].tabs.plugin_tabs };
        tabs.iter().filter(|tab| tab.plugin == "chat").map(|tab| tab.args.clone()).collect()
    })
}

fn switch(window: &mut TestAppWindow<Workspace>, to: &PathBuf) {
    window.update(|w, window, cx| w.switch_project(to.clone(), window, cx));
}

fn choose(window: &mut TestAppWindow<Workspace>, view: View) {
    window.update(|w, window, cx| w.set_view(view, None, window, cx));
}

fn view_of(window: &mut TestAppWindow<Workspace>) -> (View, PathBuf) {
    window.read(|w, _| (w.view(), w.config.project.clone()))
}

#[test]
fn the_view_follows_the_kind_of_project_on_screen() {
    let (_data, _app, mut window, [web, api, home], _) = window_with_shop();
    choose(&mut window, View::Chat);
    switch(&mut window, &home);
    assert_eq!(view_of(&mut window), (View::Projects, home.clone()), "a home is shown in Projects");
    switch(&mut window, &api);
    assert_eq!(view_of(&mut window), (View::Chat, api.clone()), "a repo goes back to the view of repos it was in");
    choose(&mut window, View::Terminals);
    switch(&mut window, &home);
    switch(&mut window, &web);
    assert_eq!(view_of(&mut window), (View::Terminals, web));
}

#[test]
fn choosing_a_view_of_the_other_kind_goes_to_the_last_project_of_that_kind() {
    let (_data, _app, mut window, [web, api, home], _) = window_with_shop();
    switch(&mut window, &api);
    choose(&mut window, View::Projects);
    assert_eq!(view_of(&mut window), (View::Projects, home.clone()), "Projects shows the home");
    choose(&mut window, View::Chat);
    assert_eq!(view_of(&mut window), (View::Chat, api.clone()), "Chat goes to the last repo, not the first");
    choose(&mut window, View::Projects);
    choose(&mut window, View::Terminals);
    assert_eq!(view_of(&mut window), (View::Terminals, api));
    let _ = web;
}

#[test]
fn the_toggle_from_a_home_goes_to_the_last_repo_in_its_view() {
    let (_data, _app, mut window, [_, api, home], _) = window_with_shop();
    switch(&mut window, &api);
    choose(&mut window, View::Chat);
    choose(&mut window, View::Projects);
    window.update(|w, window, cx| w.toggle_view(window, cx));
    assert_eq!(view_of(&mut window), (View::Chat, api.clone()));
    window.update(|w, window, cx| w.toggle_view(window, cx));
    assert_eq!(view_of(&mut window), (View::Terminals, api), "and between the repos it still swaps Chat and Terminals");
    assert!(window.read(|w, _| w.homes.iter().any(|h| h.path == home)));
}

#[test]
fn a_home_on_screen_opens_its_coordinator_chat_once() {
    let (_data, _app, mut window, [web, _, home], _) = window_with_shop();
    switch(&mut window, &home);
    let want = json!({ "cwd": home, "home": home, "provider": "claude-code/claude" });
    assert_eq!(chat_tabs(&mut window, &home), [Some(want.clone())]);
    switch(&mut window, &web);
    switch(&mut window, &home);
    choose(&mut window, View::Chat);
    choose(&mut window, View::Projects);
    assert_eq!(chat_tabs(&mut window, &home), [Some(want)], "coming back reuses the tab");
}

#[test]
fn projects_is_kept_and_comes_back() {
    let (list, web, _, home) = shop();
    let dir = list.parent().unwrap().to_owned();
    let state = dir.join("state.json");
    let open = |project: &PathBuf| {
        let (list, state, project) = (list.clone(), state.clone(), project.clone());
        super::tests::open_config(move |config| {
            config.projects = Some(list);
            config.state = Some(state);
            config.project = project;
        })
    };
    let (_app, mut window) = open(&home);
    assert_eq!(view_of(&mut window), (View::Projects, home.clone()));
    switch(&mut window, &web);
    window.update(|w, _, cx| w.save(cx));
    let (_app, mut window) = open(&web);
    window.read(|w, _| assert_eq!((w.view(), w.last_home.clone(), w.last_repo.clone()), (View::Terminals, Some(home.clone()), Some(web.clone()))));
    choose(&mut window, View::Projects);
    window.update(|w, _, cx| w.save(cx));
    let (_app, mut window) = open(&home);
    assert_eq!(view_of(&mut window), (View::Projects, home));
    let saved = crate::saved::read_all(&state).expect("saved settings").0;
    assert_eq!(saved.view.as_deref(), Some("projects"));
}

#[test]
fn projects_with_no_home_shows_what_to_start_with() {
    let (_data, _app, mut window, [web, _, home], _) = window_with_shop();
    window.update(|w, _, cx| {
        w.spaces.remove_home(&home.to_string_lossy()).unwrap();
        w.projects_changed(cx);
    });
    choose(&mut window, View::Projects);
    window.draw();
    window.read(|w, _| assert!(w.view() == View::Projects && w.chat_blank() && w.config.project == web));
    assert!(crate::ui::spot_at("projects-blank-new").is_some(), "the blank state's New project button is drawn");
    choose(&mut window, View::Chat);
    assert_eq!(view_of(&mut window).0, View::Chat);
}

/// An empty list of projects has nothing below to shade.
#[test]
fn an_empty_project_list_is_not_shaded() {
    let (_data, _app, mut window, [_, _, home], _) = window_with_shop();
    window.update(|w, _, cx| {
        w.spaces.remove_home(&home.to_string_lossy()).unwrap();
        w.projects_changed(cx);
    });
    choose(&mut window, View::Projects);
    window.draw();
    crate::ui::forget_spots();
    window.update(|_, _, cx| super::NotifyWorkspace::notify_workspace(cx));
    window.draw();
    window.read(|w, _| assert!(w.homes.is_empty()));
    assert!(crate::ui::spot_at("sidebar-fade-bottom").is_none(), "an empty list shows rows running on");
    assert!(crate::ui::spot_at("sidebar-fade-top").is_none());
}

#[test]
fn the_repo_list_is_headed_repos_and_the_home_list_projects() {
    let (_data, _app, mut window, [_, _, home], _) = window_with_shop();
    choose(&mut window, View::Chat);
    window.draw();
    let headers = || crate::ui::spot_names().into_iter().filter(|name| name.starts_with("list-header:")).collect::<Vec<_>>();
    assert_eq!(headers(), ["list-header:Repos"]);
    switch(&mut window, &home);
    window.draw();
    // The spots drawn before stay noted, so Projects is the new one.
    assert!(headers().contains(&"list-header:Projects".to_owned()));
}

#[test]
fn a_project_is_made_with_its_chat_opened_once_with_the_goal() {
    let (_data, _app, mut window, [web, api, _], root) = window_with_shop();
    window.update(|w, window, cx| {
        w.open_new_project(None, window, cx);
        w.fill_new_project("Docs", "Write the guide", "Keep it short.", cx);
        w.save_new_project(window, cx);
        assert!(w.new_project.is_some() && w.homes.len() == 1, "nothing is made until a repo is ticked");
        w.toggle_new_project_repo(&web, cx);
        w.toggle_new_project_repo(&api, cx);
        w.save_new_project(window, cx);
    });
    let (view, made) = view_of(&mut window);
    assert_eq!(view, View::Projects);
    assert_eq!(made, root.join("Docs"));
    assert_eq!(std::fs::read_to_string(made.join("CLAUDE.md")).unwrap(), "Keep it short.\n");
    window.read(|w, _| assert!(w.new_project.is_none() && w.homes.iter().any(|home| home.path == made)));
    let want = json!({ "cwd": made, "home": made, "provider": "claude-code/claude", "prompt": "Write the guide" });
    assert_eq!(chat_tabs(&mut window, &made), [Some(want.clone())], "one coordinator tab, with the goal as its prompt");
    switch(&mut window, &web);
    switch(&mut window, &made);
    assert_eq!(chat_tabs(&mut window, &made), [Some(want)], "showing it again opens nothing more");
}

#[test]
fn a_project_without_the_chat_plugin_says_so_in_the_dialog() {
    let (list, web, _, _) = shop();
    let root = test_dir("home-no-chat");
    let (_app, mut window) = super::tests::open_config(|config| {
        config.projects = Some(list);
        config.project = web.clone();
        config.home_root = Some(root.clone());
    });
    window.update(|w, window, cx| {
        w.open_new_project(None, window, cx);
        w.fill_new_project("Docs", "", "", cx);
        w.toggle_new_project_repo(&web, cx);
        w.save_new_project(window, cx);
        assert_eq!(w.new_project_error(), Some("Turn on the Chat plugin to use projects"));
        assert_eq!(w.homes.len(), 1);
    });
    assert!(!root.join("Docs").exists());
}

#[test]
fn editing_a_project_changes_its_name_and_repos_and_tells_the_plugins() {
    let (_data, app, mut window, [web, api, home], _) = window_with_shop();
    let list = || window.read(|w, _| w.homes.iter().map(|h| (h.name.clone(), h.repos.len())).collect::<Vec<_>>());
    assert_eq!(list(), [("Shop".to_owned(), 2)], "the third repo it names was removed from Wings");
    window.update(|w, window, cx| {
        w.open_new_project(Some(home.clone()), window, cx);
        w.fill_new_project("Shop 2", "", "", cx);
        w.toggle_new_project_repo(&api, cx);
        w.save_new_project(window, cx);
    });
    window.read(|w, _| {
        assert!(w.new_project.is_none());
        let names: Vec<_> = w.homes[0].repos.iter().map(|repo| repo.name.as_str()).collect();
        assert_eq!((w.homes[0].name.as_str(), names), ("Shop 2", vec!["shop-web"]));
        assert_eq!(w.project_name(&home), Some("Shop 2"));
    });
    let _ = (app, web);
}

#[test]
fn removing_a_project_asks_first_and_keeps_its_folder() {
    let (_data, _app, mut window, [web, _, home], _) = window_with_shop();
    switch(&mut window, &home);
    window.update(|w, window, cx| w.request_remove(home.clone(), window, cx));
    window.read(|w, _| assert!(w.side.removing.is_some() && w.homes.len() == 1, "it asks before it goes"));
    window.update(|w, window, cx| w.remove_home(home.clone(), window, cx));
    window.read(|w, _| {
        assert!(w.homes.is_empty() && w.side.removing.is_none());
        assert_eq!((w.view(), &w.config.project), (View::Projects, &web), "no home left: the blank Projects view over the last repo");
    });
    assert!(home.is_dir(), "the folder stays");
    assert!(web.is_dir());
}

#[test]
fn on_a_narrow_sidebar_the_view_switch_moves_right_but_never_sits_across_the_divider() {
    let (_data, _app, mut window, ..) = window_with_shop();
    choose(&mut window, View::Chat);
    let switch_at = |window: &mut TestAppWindow<Workspace>, width: f32| {
        // Forgotten first: the update may draw the window already.
        crate::ui::forget_spots();
        window.update(|w, _, cx| {
            w.side.width = width;
            super::NotifyWorkspace::notify_workspace(cx);
        });
        window.draw();
        let (first, last) = (crate::ui::spot_at("view-switch:Chat"), crate::ui::spot_at("view-switch:Projects"));
        (first.expect("the switch").left(), last.expect("the switch").right())
    };
    // With the toggle in the footer, the old 248 fits with the usual inset, 236 nearer the divider, and 200 not at all.
    let (_, end) = switch_at(&mut window, 248.0);
    assert!(end <= gpui::px(248.0 - 12.0), "at 248 the switch ends at {end:?}, past its inset");
    let (_, end) = switch_at(&mut window, 236.0);
    assert!(end <= gpui::px(236.0 - 4.0), "at 236 the switch ends at {end:?}, past the sidebar");
    let (start, end) = switch_at(&mut window, 200.0);
    assert!(start >= gpui::px(200.0), "at 200 the switch runs from {start:?} to {end:?}, across the divider");
}

#[test]
fn the_sidebar_toggle_is_in_the_footer_while_docked_and_beside_the_traffic_lights_while_hidden() {
    let (_data, app, mut window, ..) = window_with_shop();
    let toggle = |window: &mut TestAppWindow<Workspace>| {
        crate::ui::forget_spots();
        window.update(|_, _, cx| super::NotifyWorkspace::notify_workspace(cx));
        window.draw();
        crate::ui::spot_at("toggle-sidebar").expect("the toggle")
    };
    let docked = toggle(&mut window);
    assert!(docked.top() > gpui::px(super::title_bar::TITLE_BAR_HEIGHT), "docked, the toggle {docked:?} is in the title row");
    window.update(|w, _, cx| w.toggle_docked(cx));
    app.advance_clock(Duration::from_secs(2));
    let hidden = toggle(&mut window);
    assert!(hidden.bottom() <= gpui::px(super::title_bar::TITLE_BAR_HEIGHT), "hidden, the toggle {hidden:?} isn't in the title row");
}

/// A chat page that keeps the `select` it was handed.
fn keeps_selection() -> String {
    fake::script("page", || {
        |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Deliver("sectionSelect", _, text) = hear {
                cx.save("select", &said(text));
            }
        }
    })
}

/// The Threads row of the home `home` as the chat's main sends it: the coordinator's tab, and the thread to select.
fn thread_row(home: &PathBuf, thread: &str) -> crate::page::plugin::SectionRow {
    crate::page::plugin::SectionRow {
        id: thread.into(),
        label: "Add a cart badge".into(),
        detail: None,
        badge: None,
        icon: None,
        mark: None,
        status: None,
        parent: None,
        view: "chat".into(),
        args: Some(json!({ "cwd": home, "home": home, "provider": "claude-code/claude" })),
        select: Some(json!({ "thread": thread })),
    }
}

#[test]
fn a_thread_row_shows_the_coordinators_tab_and_hands_its_page_the_thread_without_leaving_projects() {
    let (data, app, mut window, [web, _, home], _) = window_with_shop_page(&keeps_selection());
    switch(&mut window, &home);
    let want = json!({ "cwd": home, "home": home, "provider": "claude-code/claude" });
    assert_eq!(chat_tabs(&mut window, &home), [Some(want.clone())]);
    // From another project, as a click in the sidebar can be.
    switch(&mut window, &web);
    let row = thread_row(&home, "t1");
    window.update(|w, window, cx| w.open_section_row(home.clone(), "chat", &row, false, window, cx));
    assert_eq!(view_of(&mut window), (View::Projects, home.clone()), "the row keeps the Projects view and doesn't jump to a repo");
    assert_eq!(chat_tabs(&mut window, &home), [Some(want)], "the existing coordinator tab is reused");
    until(&app, &mut window, "the page never heard the selection", |_| data.saved("chat", "chat-scope", "select") == Some(json!({ "thread": "t1" })));
    // Another thread: the same tab hears the new one.
    let row = thread_row(&home, "t2");
    window.update(|w, window, cx| w.open_section_row(home.clone(), "chat", &row, false, window, cx));
    until(&app, &mut window, "the page never heard the second selection", |_| data.saved("chat", "chat-scope", "select") == Some(json!({ "thread": "t2" })));
    assert_eq!(chat_tabs(&mut window, &home).len(), 1);
}

/// A thread's tab is in its repo, so its Agents row showed that tab and the window left Projects for the repo views. In
/// Projects it opens as the home's Threads row does.
#[test]
fn a_threads_agents_row_clicked_in_projects_opens_it_in_the_coordinator_and_stays_in_projects() {
    let (data, app, mut window, [web, _, home], _) = window_with_shop_page(&keeps_selection());
    let thread = window.update(|w, _, cx| {
        let id = w.new_plugin_tab("chat", "chat", Some(json!({ "thread": "t1", "home": home, "cwd": web })), cx).unwrap();
        let agent = crate::page::plugin::TabAgent { state: "working".into(), name: "Add a cart badge".into(), summary: None, asking: false, session_id: Some("s-thread".into()), account: None, mark: None, opener: None };
        w.shown.plugin_tabs.last().unwrap().state.set_agent(Some(agent)).unwrap();
        id
    });
    switch(&mut window, &home);
    window.update(|w, _, cx| {
        w.sections.set(&home, "chat:threads", Some(vec![thread_row(&home, "t1")]));
        w.tab_agent_changed(cx);
    });
    app.run_until_parked();
    window.draw();
    let row = crate::ui::spot_at(&format!("tab-agent-row:{thread}")).unwrap_or_else(|| panic!("the thread's Agents row isn't drawn: {:?}", crate::ui::spot_names()));
    window.simulate_click(row.center(), gpui::MouseButton::Left);
    assert_eq!(view_of(&mut window), (View::Projects, home.clone()), "the row keeps the Projects view and doesn't jump to the thread's repo");
    let coordinator = json!({ "cwd": home, "home": home, "provider": "claude-code/claude" });
    window.read(|w, _| {
        let front = w.shown.plugin_tabs.iter().find(|tab| super::Active::Plugin(tab.id) == w.shown.active);
        assert_eq!(front.and_then(|tab| tab.args.clone()), Some(coordinator), "the coordinator's tab is in front");
    });
    until(&app, &mut window, "the coordinator never heard the thread picked", |_| data.saved("chat", "chat-scope", "select") == Some(json!({ "thread": "t1" })));
}

#[test]
fn new_project_chat_opens_another_chat_of_the_home_that_its_rows_show_again() {
    let (_data, _app, mut window, [web, _, home], _) = window_with_shop();
    switch(&mut window, &home);
    let first = json!({ "cwd": home, "home": home, "provider": "claude-code/claude" });
    assert_eq!(chat_tabs(&mut window, &home), [Some(first.clone())]);
    // From a repo, as the home's menu in the sidebar can be.
    switch(&mut window, &web);
    let item = window.read(|w, _| w.home_items(&home).into_iter().flatten().position(|item| item.1 == "New project chat"));
    assert_eq!(item, Some(0), "the menu's first item");
    window.update(|w, window, cx| assert!(w.open_project_chat(home.clone(), window, cx)));
    assert_eq!(view_of(&mut window), (View::Projects, home.clone()));
    let tabs = chat_tabs(&mut window, &home);
    assert_eq!(tabs.len(), 2);
    let second = tabs[1].clone().unwrap();
    let id = second["chat"].as_str().expect("an id of its own").to_owned();
    assert_eq!(second, json!({ "cwd": home, "home": home, "provider": "claude-code/claude", "chat": id }));
    // A row of the second project chat shows its tab, and the first's row the first's.
    let mut row = thread_row(&home, "t1");
    row.args = Some(second.clone());
    window.update(|w, window, cx| w.open_section_row(home.clone(), "chat", &row, false, window, cx));
    let shown = |window: &mut TestAppWindow<Workspace>| window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| super::Active::Plugin(tab.id) == w.shown.active).and_then(|tab| tab.args.clone()));
    assert_eq!(shown(&mut window), Some(second));
    row.args = Some(first.clone());
    window.update(|w, window, cx| w.open_section_row(home.clone(), "chat", &row, false, window, cx));
    assert_eq!(shown(&mut window), Some(first));
    assert_eq!(chat_tabs(&mut window, &home).len(), 2, "no tab opened twice");
    // A repo isn't a home: nothing opens.
    window.update(|w, window, cx| assert!(!w.open_project_chat(web.clone(), window, cx)));
}

#[test]
fn the_chats_edit_project_call_opens_the_dialog_for_a_home_wings_lists_and_for_no_other() {
    use super::plugin_env::UiEvent;
    let (_data, _app, mut window, [web, _, home], _) = window_with_shop();
    window.update(|w, window, cx| w.apply_plugin_event(UiEvent::EditProject(web.to_string_lossy().into_owned()), window, cx));
    window.read(|w, _| assert!(w.new_project.is_none(), "a repo isn't a home to edit"));
    window.update(|w, window, cx| w.apply_plugin_event(UiEvent::EditProject(home.to_string_lossy().into_owned()), window, cx));
    window.read(|w, _| assert!(w.new_project.is_some(), "the Edit project dialog is open"));
}

/// A coordinator in the home and a thread's chat in the repo `web`, which is parked while the home is on screen, as the chat's
/// `start_thread` makes them: the thread's agent says the coordinator's session opened it. The coordinator's page draws an
/// `OpenedTab` for every tab it hears of. Returns the window with the home on screen and the coordinator's and thread's tab ids.
fn window_with_thread() -> (Data, TestApp, TestAppWindow<Workspace>, PathBuf, usize, usize) {
    use super::opened_tabs_tests::install;
    let (list, web, _, home) = shop();
    let data = Data::temp();
    install(&data);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |config| {
        config.project = web.clone();
        config.projects = Some(list);
    });
    let agent = |session: &str, opener: Option<&str>| crate::page::plugin::TabAgent {
        state: "idle".into(),
        name: "Claude".into(),
        summary: None,
        asking: false,
        session_id: Some(session.into()),
        account: None,
        mark: None,
        opener: opener.map(Into::into),
    };
    let thread = window.update(|w, _, cx| {
        let id = w.new_plugin_tab("chatty", "chat", Some(json!({ "thread": 1 })), cx).unwrap();
        w.shown.plugin_tabs.last().unwrap().state.set_agent(Some(agent("s-thread", Some("s-coord")))).unwrap();
        id
    });
    switch(&mut window, &home);
    let coordinator = window.update(|w, window, cx| {
        assert!(w.open_plugin_view("chatty", "chat", Some(json!({ "home": home })), window, cx));
        let id = w.shown.plugin_tabs.last().unwrap().id;
        w.shown.plugin_tabs.last().unwrap().state.set_agent(Some(agent("s-coord", None))).unwrap();
        w.show(super::Active::Plugin(id), window, cx);
        id
    });
    (data, app, window, web, coordinator, thread)
}

/// What the page of tab `id`, in whichever project, is told: whether it is on screen and how often it has rendered.
fn page_of(window: &TestAppWindow<Workspace>, id: usize) -> (Option<bool>, usize) {
    window.read(|w, cx| {
        let page = w.all_plugin_tabs().find(|(_, tab)| tab.id == id).unwrap().1.page.read(cx);
        (page.visible(), page.renders())
    })
}

fn settle(app: &TestApp, window: &mut TestAppWindow<Workspace>) {
    for _ in 0..6 {
        app.run_until_parked();
        window.draw();
    }
}

#[test]
fn a_tab_linked_to_the_coordinator_from_a_parked_project_is_listed_drawn_in_its_pane_and_left_open_when_the_pane_goes() {
    let (data, app, mut window, web, coordinator, thread) = window_with_thread();
    let listed = || data.saved("chatty", "chatty-scope", "tabs").map(|heard| heard["list"].clone());
    until(&app, &mut window, "the coordinator never heard of the linked tab", |_| listed().is_some_and(|list| list.as_array().is_some_and(|list| !list.is_empty())));
    let entry = listed().unwrap()[0].clone();
    assert_eq!((entry["tab"].clone(), entry["linked"].clone(), entry["session"].clone()), (json!(thread.to_string()), json!(true), json!("s-thread")));
    assert_eq!(entry["project"], json!(web));
    window.read(|w, _| assert!(w.parked.contains_key(&web) && w.parked[&web].tabs.plugin_tabs.iter().any(|tab| tab.id == thread)));
    settle(&app, &mut window);
    assert_eq!(page_of(&window, thread).0, Some(true), "the coordinator draws its OpenedTab, so the thread's page is on screen");
    let id = window.update(|_, window, _| window.window_handle().window_id());
    assert_eq!(crate::ui::slots::shown(id, crate::page::TABS).len(), 1, "and the coordinator leaves its place in the layer");
    window.update(|w, _, cx| w.sync_plugin_visibility(cx));
    assert_eq!(page_of(&window, thread).0, Some(true), "a parked project's tabs aren't all hidden again until the next draw");
    // Going to another tab: the coordinator no longer draws it.
    window.update(|w, window, cx| {
        let other = w.new_plugin_tab("quiet", "chat", None, cx).unwrap();
        w.show(super::Active::Plugin(other), window, cx);
    });
    settle(&app, &mut window);
    assert_eq!(page_of(&window, thread).0, Some(false), "a thread whose coordinator isn't in front is out of sight");
    window.read(|w, _| assert!(w.parked[&web].tabs.plugin_tabs.iter().any(|tab| tab.id == thread), "but still open in its project"));
    // The coordinator back in front draws it again, and the pane stopping drawing it (its tree has no OpenedTab) lets go.
    window.update(|w, window, cx| w.show(super::Active::Plugin(coordinator), window, cx));
    settle(&app, &mut window);
    assert_eq!(page_of(&window, thread).0, Some(true));
    window.update(|w, _, cx| {
        let page = w.shown.plugin_tabs.iter().find(|tab| tab.id == coordinator).unwrap().page.clone();
        page.update(cx, |page, cx| page.set_tabs(Vec::new(), "[]".into(), cx));
    });
    settle(&app, &mut window);
    assert_eq!(page_of(&window, thread).0, Some(false), "a pane that doesn't draw it leaves it invisible");
    window.read(|w, _| assert!(w.parked[&web].tabs.plugin_tabs.iter().any(|tab| tab.id == thread)));
}

/// Any plugin allowed to show an agent can name any session as its opener, so only a tab of the coordinator's own plugin is
/// linked to it: another plugin's tab never reaches the chat's pane, nor the chat's threads another plugin's page.
#[test]
fn a_tab_of_another_plugin_naming_the_coordinator_as_its_opener_is_not_linked() {
    let (data, app, mut window, _, _, thread) = window_with_thread();
    let stranger = window.update(|w, _, cx| {
        let id = w.new_plugin_tab("quiet", "chat", None, cx).unwrap();
        let tab = w.all_plugin_tabs().find(|(_, tab)| tab.id == id).unwrap().1;
        let agent = crate::page::plugin::TabAgent { state: "idle".into(), name: "Claude".into(), summary: None, asking: false, session_id: Some("s-stranger".into()), account: None, mark: None, opener: Some("s-coord".into()) };
        tab.state.set_agent(Some(agent)).unwrap();
        id
    });
    window.update(|w, _, cx| w.sync_page_tabs(cx));
    let listed = || data.saved("chatty", "chatty-scope", "tabs").map(|heard| heard["list"].clone());
    until(&app, &mut window, "the coordinator never heard of its thread", |_| listed().is_some_and(|list| list.as_array().is_some_and(|list| !list.is_empty())));
    settle(&app, &mut window);
    let tabs: Vec<String> = listed().unwrap().as_array().unwrap().iter().filter_map(|entry| entry["tab"].as_str().map(str::to_owned)).collect();
    assert_eq!(tabs, [thread.to_string()], "only the chat's own thread is linked, not tab {stranger} of another plugin");
}

#[test]
fn a_linked_threads_steps_never_draw_the_coordinators_page() {
    let (data, app, mut window, _, coordinator, thread) = window_with_thread();
    until(&app, &mut window, "the coordinator never heard of the linked tab", |_| data.saved("chatty", "chatty-scope", "tabs").is_some_and(|heard| heard["list"].as_array().is_some_and(|list| !list.is_empty())));
    settle(&app, &mut window);
    assert_eq!(page_of(&window, thread).0, Some(true));
    let (before_coordinator, before_thread) = (page_of(&window, coordinator).1, page_of(&window, thread).1);
    for _ in 0..3 {
        window.update(|w, _, cx| {
            let page = w.all_plugin_tabs().find(|(_, tab)| tab.id == thread).unwrap().1.page.clone();
            page.update(cx, |_, cx| cx.notify());
        });
        app.run_until_parked();
        window.draw();
    }
    let (coordinator_drew, thread_drew) = (page_of(&window, coordinator).1 - before_coordinator, page_of(&window, thread).1 - before_thread);
    eprintln!("[measure] 3 changes of a linked thread: the coordinator's page rendered {coordinator_drew} times, the thread's {thread_drew}");
    assert_eq!(coordinator_drew, 0, "a change in the thread drew the coordinator's page");
    assert!(thread_drew >= 1, "its own changes drew the thread");
}
