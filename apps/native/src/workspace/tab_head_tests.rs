//! The Chat view's head for every page but a chat: the dot, the shown tab's title as a pill and the project's name, with the
//! menu of the project's tabs, in the project bar for a page with no head of its own, and no breadcrumbs.

use gpui::{MouseButton, TestApp, TestAppWindow, px, size};
use serde_json::json;

use super::{
    Active, NotifyWorkspace, Workspace,
    project_tab_list_tests::{in_chat_view, open_chat},
    tests::{open_config, open_sized},
    views::View,
    views_tests::{head_page, preview_on, redraw, spot},
};
use crate::{
    agents::{Agent, AgentKind, AgentState},
    installed::fixture::Data,
};

/// A window in the Chat view with nothing open and two terminals.
fn blank() -> (TestApp, TestAppWindow<Workspace>, Vec<usize>) {
    let (app, mut window) = open_config(|_| {});
    preview_on(&mut window);
    let tabs = window.update(|w, window, cx| {
        w.add_terminal(cx);
        w.shown.issues_open = false;
        w.set_view(View::Chat, None, window, cx);
        w.shown.terminals.iter().map(|tab| tab.id).collect::<Vec<_>>()
    });
    window.draw();
    (app, window, tabs)
}

fn click(window: &mut TestAppWindow<Workspace>, name: &str) {
    redraw(window);
    let at = spot(name).unwrap_or_else(|| panic!("no {name}")).center();
    window.simulate_click(at, MouseButton::Left);
    window.draw();
    redraw(window);
}

fn title_of(window: &TestAppWindow<Workspace>, tab: Active) -> String {
    window.read(|w, _| {
        let (kind, id) = match tab {
            Active::Terminal(id) => ("terminal", id),
            _ => ("", 0),
        };
        w.project_tab_list().iter().find(|t| t.kind == kind && t.tab == id.to_string()).map(|t| t.title.clone()).unwrap_or_default()
    })
}

#[test]
fn the_blank_chat_view_has_the_pill_and_the_projects_name_and_its_menu_lists_the_terminals() {
    let (_app, mut window, terminals) = blank();
    redraw(&mut window);
    assert!(window.read(|w, _| w.chat_blank()));
    assert_eq!(window.read(|w, _| w.head_face().0.to_string()), "Nothing open");
    let (pill, name, bar) = (spot("tab-head-pill").expect("the pill"), spot("project-name").expect("the project's name"), spot("project-bar").unwrap());
    assert!(pill.right() <= name.left(), "the name is before the pill: {pill:?} {name:?}");
    assert!(pill.top() >= bar.top() && pill.bottom() <= bar.bottom());
    assert!(spot("crumb-trail").is_none() && spot("crumb-current").is_none(), "crumbs are drawn");

    click(&mut window, "tab-head-pill");
    assert!(window.read(|w, _| w.tabs_menu.is_some()), "the pill opens no menu");
    for tab in &terminals {
        let title = title_of(&window, Active::Terminal(*tab));
        assert!(spot(&format!("tabs-menu-row:{title}")).is_some(), "no row for {title}");
        assert!(spot(&format!("tabs-menu-close:{title}")).is_some(), "no X on {title}");
    }
    assert!(spot("tabs-menu-row:New terminal").is_some() && spot("tabs-menu-row:Search everything ⌘K").is_some());
}

#[test]
fn a_terminal_shown_alone_has_its_title_and_close_in_the_bar_and_no_pane_head() {
    let (_app, mut window, terminals) = blank();
    let shown = terminals[1];
    window.update(|w, window, cx| {
        w.remember_tab();
        w.show_now(Active::Terminal(shown), window, cx);
    });
    window.draw();
    redraw(&mut window);
    assert_eq!(window.read(|w, _| w.chat_terminal()), Some(shown));
    assert_eq!(window.read(|w, _| w.head_face().0.to_string()), title_of(&window, Active::Terminal(shown)));
    let (close, bar) = (spot("chat-terminal-close").expect("Close in the bar"), spot("project-bar").unwrap());
    assert!(close.top() >= bar.top() && close.bottom() <= bar.bottom(), "{close:?} outside {bar:?}");
    assert!(spot("chat-terminal-head").is_none(), "the pane head is drawn");

    click(&mut window, "chat-terminal-close");
    assert_eq!(window.read(|w, _| w.shown.terminals.len()), 1, "Close ends the terminal");
}

#[test]
fn a_page_opened_from_a_chat_has_the_bar_and_no_trail_and_the_menu_lists_the_chat() {
    let data = Data::temp();
    let (_app, mut window, _, chat, board) = open_chat(&data, None, true);
    in_chat_view(&mut window, chat);
    window.update(|w, window, cx| {
        w.shown.plugin_tabs.iter_mut().find(|tab| tab.id == board).unwrap().opener = Some(chat);
        w.show(Active::Plugin(board), window, cx);
    });
    window.draw();
    redraw(&mut window);
    assert!(spot("tab-head-pill").is_some(), "no pill");
    assert!(spot(&format!("crumb:{chat}")).is_none() && spot("crumb-current").is_none(), "a crumb trail is drawn");

    click(&mut window, "tab-head-pill");
    let chat_title = window.read(|w, _| w.project_tab_list().iter().find(|t| t.tab == chat.to_string() && t.kind == "chat").unwrap().title.clone());
    window.update(|_, _, _| {});
    let row = spot(&format!("tabs-menu-row:{chat_title}")).expect("a row for the chat");
    window.simulate_click(row.center(), MouseButton::Left);
    window.draw();
    assert_eq!(window.read(|w, _| w.shown.active), Active::Plugin(chat), "the pick didn't show the chat");
    assert!(window.read(|w, _| w.tabs_menu.is_none()), "the menu stays open after a pick");
}

#[test]
fn the_x_of_another_tab_closes_it_and_leaves_the_menu_open() {
    let (_app, mut window, terminals) = blank();
    click(&mut window, "tab-head-pill");
    let title = title_of(&window, Active::Terminal(terminals[1]));
    // Both terminals are named alike: the spot of the first row with that name closes the first one.
    let before = window.read(|w, _| w.shown.terminals.len());
    window.simulate_click(spot(&format!("tabs-menu-close:{title}")).expect("an X").center(), MouseButton::Left);
    window.draw();
    assert_eq!(window.read(|w, _| w.shown.terminals.len()), before - 1, "the X closed nothing");
    assert!(window.read(|w, _| w.tabs_menu.is_some()), "the menu closed");
}

#[test]
fn a_working_agents_dot_in_the_head_draws_no_piece_for_a_step() {
    let (app, mut window, terminals) = blank();
    let shown = terminals[0];
    let pane = window.read(|w, _| w.shown.terminals.iter().find(|tab| tab.id == shown).unwrap().focused);
    window.update(|w, window, cx| {
        w.agents.insert(
            pane,
            Agent {
                pane_id: pane.to_string(),
                space_id: w.config.project.to_string_lossy().into_owned(),
                pid: 1,
                kind: AgentKind::Claude,
                session_id: None,
                name: Some("shop-app".into()),
                state: AgentState::Working,
                waiting_for: None,
                args: Vec::new(),
                launcher: None,
                started_at: 0,
                state_since: None,
                direct: true,
                summary: None,
                weak_name: false,
                claude_dir: None,
            },
        );
        w.remember_tab();
        w.show_now(Active::Terminal(shown), window, cx);
        cx.notify_workspace();
    });
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
    redraw(&mut window);
    assert!(spot("tab-head-pill").is_some());
    let pieces = |window: &TestAppWindow<Workspace>| window.read(|w, cx| {
        let parts = w.parts.as_ref().unwrap();
        (parts.main.read(cx).drawn, parts.title_bar.read(cx).drawn)
    });
    let before = pieces(&window);
    for _ in 0..30 {
        app.advance_clock(std::time::Duration::from_millis(100));
        app.run_until_parked();
        window.draw();
    }
    assert_eq!(pieces(&window), before, "a step of the head's working dot drew a piece");
}

#[test]
fn a_page_with_a_head_of_its_own_has_one_bar_the_dot_pill_and_name_then_the_pages_own_head() {
    let data = Data::temp();
    let views = json!([{ "id": "first", "title": "Planner", "page": "dist/first.html", "opens": ["tab"], "multiple": true }]);
    let page = head_page(true);
    data.install_script("chatty", json!({ "contributes": { "views": views } }), &crate::page::runtime::fake::idle("main"), &[("first", page.as_str())], "chatty-scope");
    let (app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |config| config.plugins = Some(data.paths()));
    window.draw();
    preview_on(&mut window);
    window.update(|w, window, cx| assert!(w.open_plugin_view("chatty", "first", None, window, cx)));
    set_view_chat(&mut window);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !window.read(|w, cx| w.shown.plugin_tabs[0].page.read(cx).has_head()) {
        assert!(std::time::Instant::now() < deadline, "the page never had its head");
        app.run_until_parked();
        window.draw();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.advance_clock(std::time::Duration::from_secs(2));
    redraw(&mut window);
    redraw(&mut window);
    let (head, mine, content) = (spot("page-head").expect("the page's head"), spot("tab-head").expect("Wings' head"), spot("page-head-content").unwrap());
    assert!(spot("project-bar").is_none(), "a second bar is drawn");
    assert!(mine.left() >= head.left() && mine.top() >= head.top() && mine.bottom() <= head.bottom());
    assert!(mine.right() + px(4.0) <= content.left(), "Wings' head {mine:?} runs into the page's own {content:?}");
}

fn set_view_chat(window: &mut TestAppWindow<Workspace>) {
    super::views_tests::set_view(window, View::Chat);
}

/// In a 640 point window the blank view's head has room to spare, so it isn't cut short: it is as wide as at 1000.
#[test]
fn a_narrow_window_with_room_to_spare_draws_the_head_whole() {
    let (_app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |_| {});
    preview_on(&mut window);
    window.update(|w, window, cx| {
        let project = w.config.project.clone();
        w.projects.iter_mut().find(|p| p.path == project).expect("the project is listed").name = "acme-web".into();
        w.shown.issues_open = false;
        w.set_view(View::Chat, None, window, cx);
    });
    redraw(&mut window);
    let wide = spot("tab-head").expect("the head").size.width;
    window.simulate_resize(size(px(640.0), px(640.0)));
    window.update(|_, window, cx| window.bounds_changed(cx));
    redraw(&mut window);
    redraw(&mut window);
    let (head, bar) = (spot("tab-head").expect("the head"), spot("project-bar").unwrap());
    assert!(head.right() < bar.right() - px(100.0), "the bar had no room to spare: {head:?} in {bar:?}");
    assert_eq!(head.size.width, wide, "the head is cut short at 640 points");
}

#[test]
fn a_terminal_with_a_very_long_title_does_not_stretch_the_tabs_menu() {
    let (_app, mut window, terminals) = blank();
    let long = "pnpm exec nx affected -t lint,typecheck,test,build --base=origin/main --head=HEAD --outputStyle=static 2>&1 | tee /private/tmp/affected.log ".repeat(3);
    window.update(|w, _, _| {
        w.panes.get_mut(&w.shown.terminals.iter().find(|tab| tab.id == terminals[0]).unwrap().focused).unwrap().name = Some(long.clone().into());
    });
    click(&mut window, "tab-head-pill");
    let row = spot(&format!("tabs-menu-row:{long}")).expect("the long row");
    let close = spot(&format!("tabs-menu-close:{long}")).expect("its X");
    assert!(row.size.width <= px(384.0), "the row is {:?} wide", row.size.width);
    assert!(close.right() <= row.right(), "the X is past the row: {close:?} {row:?}");
}
