//! The Chat and Terminals views: what each view shows and remembers, and how a switch draws.

use gpui::{MouseButton, TestApp, TestAppWindow, px, size};
use serde_json::json;

use super::{
    Active::{self, Issues, Plugin, Terminal},
    NotifyWorkspace, Workspace,
    tests::{open_config, open_sized, open_with, state},
    title_bar::TITLE_BAR_HEIGHT,
    views::View,
};
use crate::{
    installed::{
        WINGS_VERSION,
        fixture::{Approval::Current, Data},
    },
    page::runtime::fake,
    saved,
};

pub(super) fn set_view(window: &mut TestAppWindow<Workspace>, view: View) {
    window.update(|w, window, cx| w.set_view(view, None, window, cx));
    window.draw();
}

fn view(window: &TestAppWindow<Workspace>) -> View {
    window.read(|w, _| w.view())
}

fn active(window: &TestAppWindow<Workspace>) -> Active {
    window.read(|w, _| w.active())
}

/// The demo plugin, whose "fixture" page opens as a tab.
fn demo() -> Data {
    let data = Data::temp();
    data.install("demo", WINGS_VERSION, true, true, Current, "demo-scope");
    data
}

fn open_fixture_page(window: &mut TestAppWindow<Workspace>) {
    window.update(|w, window, cx| assert!(w.open_plugin_view("demo", "fixture", None, window, cx)));
    window.draw();
}

fn open_with_demo(data: &Data, file: Option<std::path::PathBuf>) -> (TestApp, TestAppWindow<Workspace>) {
    let (app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |config| {
        config.plugins = Some(data.paths());
        config.state = file;
    });
    window.draw();
    (app, window)
}

/// Draws every piece again and forgets where things were, so a spot read after it is from this drawing: a piece the
/// window kept as it was draws no spots.
pub(super) fn redraw(window: &mut TestAppWindow<Workspace>) {
    crate::ui::forget_spots();
    window.update(|_, _, cx| cx.notify_workspace());
    window.draw();
}

pub(super) fn spot(name: &str) -> Option<gpui::Bounds<gpui::Pixels>> {
    crate::ui::spot_at(name)
}

fn drawn(window: &TestAppWindow<Workspace>) -> (usize, usize, usize) {
    window.read(|w, cx| {
        let parts = w.parts.as_ref().expect("the pieces");
        (parts.main.read(cx).drawn, parts.title_bar.read(cx).drawn, parts.sidebar.read(cx).drawn)
    })
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().canonicalize().unwrap().join(format!("wings-native-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_fresh_window_has_the_view_switch_and_a_saved_chat_view_comes_back() {
    let dir = scratch("views-default");
    let file = dir.join("workspace.json");
    {
        let (_app, mut window) = open_with(Some(file.clone()));
        window.draw();
        assert_eq!(view(&window), View::Terminals, "a new window starts in Terminals");
        assert!(spot("view-switch:Chat").is_some() && spot("view-switch:Terminals").is_some(), "the switch isn't drawn");
        super::plugin_tests::click_spot(&mut window, "view-switch:Chat");
        assert_eq!(view(&window), View::Chat);
    }
    // A settings file that still has the old preview key loads, and the saved view is taken.
    let text = std::fs::read_to_string(&file).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    json.as_object_mut().unwrap().insert("preview_views".into(), serde_json::json!(false));
    std::fs::write(&file, json.to_string()).unwrap();

    crate::ui::forget_spots();
    let (_app, mut window) = open_with(Some(file));
    window.draw();
    assert_eq!(view(&window), View::Chat);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A page of one `flush` `Page`: with `headed`, a slim `Bar` first (a button "First" and a title), then the body, which
/// counts the clicks on "First" and has a button on the shortcut cmd-shift-p that gives the page its head or takes it
/// away.
pub(super) fn head_page(headed: bool) -> String {
    let (mut clicked, mut headed) = (0, headed);
    crate::page::runtime::fake::page("page", move |event| {
        match event {
            Some(("4:onClick", _)) => clicked += 1,
            Some(("9:onClick", _)) => headed = !headed,
            _ => {}
        }
        let mut body = Vec::new();
        if headed {
            body.push(json!({ "id": 2, "type": "Bar", "props": { "variant": "slim", "edge": "bottom" }, "children": [
                { "id": 3, "type": "Row", "props": { "gap": "m", "align": "center" }, "children": [
                    { "id": 4, "type": "Button", "props": { "onClick": "4:onClick", "label": "First" },
                        "children": [{ "id": 5, "type": "#text", "text": "First" }] },
                    { "id": 6, "type": "Text", "children": [{ "id": 7, "type": "#text", "text": "Title" }] }] }] }));
        }
        body.push(json!({ "id": 8, "type": "Text", "children": [{ "id": 11, "type": "#text", "text": format!("Clicked {clicked}") }] }));
        body.push(json!({ "id": 9, "type": "Button", "props": { "onClick": "9:onClick", "shortcut": "cmd-shift-p", "label": "Head" },
            "children": [{ "id": 12, "type": "#text", "text": "Head" }] }));
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Page", "props": { "flush": true }, "children": [
            { "id": 10, "type": "Slot", "props": { "name": "body" }, "children": body }] }] })
    })
}

fn page_shows(window: &TestAppWindow<Workspace>, text: &str) -> bool {
    window.read(|w, cx| w.shown.plugin_tabs.first().is_some_and(|tab| tab.page.read(cx).text().contains(text)))
}

/// Runs the window until the page, which runs on its own thread, shows `text`.
fn until_shows(app: &TestApp, window: &mut TestAppWindow<Workspace>, text: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !page_shows(window, text) {
        assert!(std::time::Instant::now() < deadline, "the page never showed {text:?}");
        app.run_until_parked();
        window.draw();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// The Chat view with that page open and drawn, and one editor found.
fn open_head(headed: bool) -> (Data, TestApp, TestAppWindow<Workspace>) {
    let data = Data::temp();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"] }]);
    let sidebars = json!([{ "id": "side", "title": "Side", "page": "dist/side.html" }]);
    let contributes = json!({ "contributes": { "views": views, "sidebars": sidebars } });
    let pages = [("chat", head_page(headed)), ("side", head_page(false))];
    let pages: Vec<(&str, &str)> = pages.iter().map(|(name, page)| (*name, page.as_str())).collect();
    data.install_script("chatty", contributes, &crate::page::runtime::fake::idle("main"), &pages, "chatty-scope");
    let (app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |config| {
        config.plugins = Some(data.paths());
        config.editors = Some(vec![wings_editors::EditorView { id: "code".into(), name: "VS Code".into() }]);
    });
    window.draw();
    window.update(|w, window, cx| assert!(w.open_plugin_view("chatty", "chat", None, window, cx)));
    set_view(&mut window, View::Chat);
    until_shows(&app, &mut window, "Clicked 0");
    // The tab has the keyboard, as it does once it opens.
    window.update(|w, window, cx| w.shown.plugin_tabs[0].focus.focus(window, cx));
    // The page has risen into place.
    app.advance_clock(std::time::Duration::from_secs(2));
    redraw(&mut window);
    (data, app, window)
}

/// The page's button on cmd-shift-p, which gives it its head or takes it away.
fn press_head_button(window: &TestAppWindow<Workspace>) {
    let key = gpui::Keystroke::parse("cmd-shift-p").unwrap();
    assert!(window.read(|w, cx| w.shown.plugin_tabs[0].page.read(cx).press_shortcut(&key)));
}

fn head_presses(window: &TestAppWindow<Workspace>) -> usize {
    window.read(|w, cx| w.shown.plugin_tabs[0].page.read(cx).head_presses())
}

fn page_renders(window: &TestAppWindow<Workspace>) -> usize {
    window.read(|w, cx| w.shown.plugin_tabs[0].page.read(cx).renders())
}

/// A second editor is found, so the chat's "…" menu and the project bar's offer both.
fn add_zed(window: &mut TestAppWindow<Workspace>) {
    window.update(|w, _, cx| {
        w.editors.push(wings_editors::EditorView { id: "zed".into(), name: "Zed".into() });
        cx.notify_workspace();
    });
    redraw(window);
    redraw(window);
}

#[test]
fn the_chat_head_has_no_open_in_button_and_keeps_its_end_for_the_page() {
    let (_data, _app, mut window) = open_head(true);
    add_zed(&mut window);
    for width in [1000.0, 640.0] {
        window.simulate_resize(size(px(width), px(640.0)));
        window.update(|_, window, cx| window.bounds_changed(cx));
        redraw(&mut window);
        redraw(&mut window);
        assert!(spot("page-head").is_some(), "the head at {width}");
        for name in ["open-in-control", "open-in-editor", "open-in-menu"] {
            assert!(spot(name).is_none(), "{name} is over the chat's head at {width}");
        }
        let reserved = window.read(|w, cx| w.shown.plugin_tabs[0].page.read(cx).head_place().map(|place| place.right));
        assert_eq!(reserved, Some(0.0), "the head keeps room at its end for a button at {width}");
    }
}

#[test]
fn the_terminals_project_bar_has_no_open_in_button_and_its_more_menu_offers_every_editor() {
    let (_data, _app, mut window) = open_head(true);
    add_zed(&mut window);
    set_view(&mut window, View::Terminals);
    for width in [1000.0, 640.0] {
        window.simulate_resize(size(px(width), px(640.0)));
        window.update(|_, window, cx| window.bounds_changed(cx));
        redraw(&mut window);
        redraw(&mut window);
        assert!(spot("project-bar").is_some(), "the project bar at {width}");
        for name in ["open-in-control", "open-in-editor", "open-in-menu"] {
            assert!(spot(name).is_none(), "{name} is in the project bar at {width}");
        }
        let more = spot("plugin-buttons").expect("the bar's … button");
        let bar = spot("project-bar").unwrap();
        assert!(more.right() <= bar.right(), "{more:?} is outside {bar:?}");
        window.simulate_click(more.center(), MouseButton::Left);
        redraw(&mut window);
        redraw(&mut window);
        assert!(spot("open-in-code").is_some(), "no Open in VS Code row at {width}");
        assert!(spot("open-in-zed").is_some(), "no Open in Zed row at {width}");
        window.simulate_click(more.center(), MouseButton::Left);
        redraw(&mut window);
    }
}

#[test]
fn the_right_panel_rises_beside_the_head_with_its_first_header_level_with_it() {
    let (_data, app, mut window) = open_head(true);
    window.update(|w, _, cx| assert!(w.open_sidebar_from_plugin("chatty", "side", cx)));
    app.advance_clock(std::time::Duration::from_secs(2));
    redraw(&mut window);
    let header = spot("right-header").expect("the right panel's header");
    assert!(header.top() == px(0.0) && header.bottom() <= px(TITLE_BAR_HEIGHT), "the right panel's header {header:?} isn't level with the head");
    // Over a page without a head it stays under the title row, level with the project bar.
    window.update(|w, window, cx| w.show_blank(window, cx));
    redraw(&mut window);
    assert_eq!(spot("right-header").expect("the right panel's header").top(), px(TITLE_BAR_HEIGHT));
}

#[test]
fn chat_with_a_page_head_has_one_top_row_with_the_head_at_the_windows_top_and_nothing_of_wings_at_its_end() {
    let (_data, app, mut window) = open_head(true);
    // The Terminals view, as before: the strip in the title bar, the project bar under it.
    set_view(&mut window, View::Terminals);
    redraw(&mut window);
    assert!(spot("view-switch:Chat").is_some() && spot("view-switch:Terminals").is_some());
    assert!(spot("tab-strip").is_some());
    assert!(spot("project-bar").unwrap().top() >= px(TITLE_BAR_HEIGHT));
    assert!(spot("page-head").is_none(), "the head is lifted in Terminals");
    // Where the sidebar's first row is in Chat with a page that has no head.
    set_view(&mut window, View::Chat);
    window.update(|w, window, cx| w.show_blank(window, cx));
    redraw(&mut window);
    let first_row = spot("sidebar-filter").expect("the sidebar's first row").top();
    assert!(first_row >= px(TITLE_BAR_HEIGHT));
    window.update(|w, window, cx| w.show(Plugin(w.shown.plugin_tabs[0].id), window, cx));
    until_shows(&app, &mut window, "Clicked 0");
    app.advance_clock(std::time::Duration::from_secs(2));
    redraw(&mut window);

    assert!(spot("tab-strip").is_none(), "the tab strip is drawn in Chat");
    assert!(spot("project-bar").is_none(), "Chat draws the project bar over a page with a head");
    let side = window.read(|w, _| w.side.width);
    let card = spot("page-card").expect("the page card");
    assert_eq!(card.top(), px(0.0), "the page doesn't start at the window's top");
    assert!(card.left() >= px(side), "the page runs under the sidebar");
    let head = spot("page-head").expect("the head");
    assert_eq!((head.top(), head.size.height), (px(0.0), px(TITLE_BAR_HEIGHT)), "the head isn't the nav row's height");
    assert_eq!(head.left(), card.left());
    // The nav row keeps to the sidebar's column, and the sidebar's rows stay where they were.
    let switch = spot("view-switch:Terminals").unwrap();
    assert!(switch.right() <= card.left() + px(12.0), "the switch overlaps the head");
    assert_eq!(spot("sidebar-filter").unwrap().top(), first_row, "the sidebar's rows moved");
    // Nothing of Wings' is at the head's end: Open in <editor> is a row of the chat's "…" menu.
    assert!(spot("open-in-control").is_none(), "Open in <editor> is over the chat's head");
    let content = spot("page-head-content").expect("the head's content");
    assert!(content.left() >= head.left());

    set_view(&mut window, View::Terminals);
    redraw(&mut window);
    assert!(spot("tab-strip").is_some());
    assert!(spot("project-bar").is_some());
    assert!(spot("page-card").unwrap().top() >= px(2.0 * TITLE_BAR_HEIGHT));
}

#[test]
fn with_the_sidebar_hidden_the_head_keeps_clear_of_the_floating_nav_cluster() {
    let (_data, app, mut window) = open_head(true);
    window.update(|w, _, cx| w.toggle_docked(cx));
    app.advance_clock(std::time::Duration::from_secs(2));
    redraw(&mut window);
    redraw(&mut window);
    assert!(!window.read(|w, _| w.docked()));
    let head = spot("page-head").expect("the head");
    assert_eq!((head.left(), head.top(), head.size.height), (px(0.0), px(0.0), px(TITLE_BAR_HEIGHT)));
    // The nav cluster ends with the switch (and 4 points of padding): the head's content starts after it.
    let switch = spot("view-switch:Terminals").expect("the switch");
    let content = spot("page-head-content").expect("the head's content");
    assert!(content.left() >= switch.right() + px(4.0), "the head's content {content:?} starts under the nav cluster ({switch:?})");
    assert!(spot("project-bar").is_none());
    // The sidebar docked again: Wings' head starts at its edge with the plain inset, and the page's own content after it.
    window.update(|w, _, cx| w.toggle_docked(cx));
    app.advance_clock(std::time::Duration::from_secs(2));
    redraw(&mut window);
    redraw(&mut window);
    let wings = spot("tab-head").expect("Wings' head");
    assert_eq!(wings.left(), spot("page-head").unwrap().left() + px(14.0));
    let content = spot("page-head-content").unwrap();
    assert!(content.left() >= wings.right(), "the head's content {content:?} starts after Wings' head ({wings:?})");
}

#[test]
fn chat_over_a_page_without_a_head_keeps_the_project_bar_in_the_title_row() {
    let (_data, _app, window) = open_head(false);
    assert!(!window.read(|w, cx| w.shown.plugin_tabs[0].page.read(cx).has_head()));
    let bar = spot("project-bar").expect("the project bar");
    assert_eq!((bar.top(), bar.bottom()), (px(0.0), px(TITLE_BAR_HEIGHT)));
    assert_eq!(spot("page-card").unwrap().top(), px(TITLE_BAR_HEIGHT));
    assert!(spot("page-head").is_none());
    assert!(spot("plugin-buttons").is_some_and(|button| button.bottom() <= px(TITLE_BAR_HEIGHT)), "the bar's … menu is in the title row");
    assert!(spot("open-in-control").is_none());
}

#[test]
fn a_page_that_gains_or_loses_its_head_while_shown_takes_or_gives_back_the_top_row() {
    let (_data, app, mut window) = open_head(false);
    assert!(spot("project-bar").is_some());
    press_head_button(&window);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !window.read(|w, cx| w.shown.plugin_tabs[0].page.read(cx).has_head()) {
        assert!(std::time::Instant::now() < deadline, "the page never gained its head");
        app.run_until_parked();
        window.draw();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    redraw(&mut window);
    redraw(&mut window);
    assert!(spot("project-bar").is_none(), "the project bar stayed over a page with a head");
    assert_eq!(spot("page-card").unwrap().top(), px(0.0));
    assert_eq!(spot("page-head").unwrap().top(), px(0.0));
    press_head_button(&window);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while window.read(|w, cx| w.shown.plugin_tabs[0].page.read(cx).has_head()) {
        assert!(std::time::Instant::now() < deadline, "the page never lost its head");
        app.run_until_parked();
        window.draw();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    redraw(&mut window);
    assert!(spot("project-bar").is_some(), "the project bar didn't come back");
    assert_eq!(spot("page-card").unwrap().top(), px(TITLE_BAR_HEIGHT));
}

#[test]
fn a_press_on_the_heads_empty_space_moves_the_window_and_a_press_on_its_button_is_a_click() {
    let (_data, app, mut window) = open_head(true);
    let head = spot("page-head").unwrap();
    let content = spot("page-head-content").unwrap();
    // The test platform doesn't record `start_window_move`, so the page counts the presses its head took.
    assert_eq!(head_presses(&window), 0);
    let empty = gpui::point(content.right() - px(40.0), head.center().y);
    window.simulate_mouse_down(empty, MouseButton::Left);
    window.simulate_mouse_up(empty, MouseButton::Left);
    assert_eq!(head_presses(&window), 1, "the empty space doesn't move the window");
    let button = gpui::point(content.left() + px(20.0), head.center().y);
    window.simulate_click(button, MouseButton::Left);
    until_shows(&app, &mut window, "Clicked 1");
    assert_eq!(head_presses(&window), 1, "a press on the button also moved the window");
}

/// How many times the page draws for a switch from Terminals to Chat.
fn draws_for_the_switch(headed: bool) -> usize {
    let (_data, _app, mut window) = open_head(headed);
    set_view(&mut window, View::Terminals);
    redraw(&mut window);
    let before = page_renders(&window);
    set_view(&mut window, View::Chat);
    redraw(&mut window);
    page_renders(&window) - before
}

#[test]
fn telling_a_page_its_head_place_costs_one_draw_at_most_and_an_unchanged_place_none() {
    // The switch draws a page twice already, with a head or not; its place is one more at most.
    let (with, without) = (draws_for_the_switch(true), draws_for_the_switch(false));
    assert!(with <= without + 1, "the page drew {with} times for the switch, {without} with no head");

    let (_data, _app, mut window) = open_head(true);
    let before = page_renders(&window);
    window.update(|w, window, cx| w.sync_chat_head(window, cx));
    window.update(|w, _, cx| w.shown.plugin_tabs[0].page.update(cx, |page, cx| page.set_head_place(page.head_place(), cx)));
    window.draw();
    assert_eq!(page_renders(&window), before, "the page drew again though its place was the same");
    // A new place draws it.
    window.update(|w, _, cx| w.shown.plugin_tabs[0].page.update(cx, |page, cx| page.set_head_place(None, cx)));
    window.draw();
    assert!(page_renders(&window) > before, "the page didn't draw for a new place");
}

#[test]
fn each_view_remembers_its_last_tab_in_each_project_across_a_project_switch() {
    let dir = scratch("views-switch");
    let (alpha, beta) = (dir.join("alpha"), dir.join("beta"));
    std::fs::create_dir_all(&alpha).unwrap();
    std::fs::create_dir_all(&beta).unwrap();
    let data = demo();
    let (_app, mut window) = open_config(|config| {
        config.project = alpha.clone();
        config.plugins = Some(data.paths());
    });
    window.draw();
    open_fixture_page(&mut window);
    assert_eq!(state(&window), (vec![Terminal(0), Plugin(1), Issues], Plugin(1)));
    window.update(|w, window, cx| w.show(Terminal(0), window, cx));

    // Chat has shown nothing yet: its first page.
    set_view(&mut window, View::Chat);
    assert_eq!(active(&window), Plugin(1));
    window.update(|w, window, cx| w.show(Issues, window, cx));
    set_view(&mut window, View::Terminals);
    assert_eq!(active(&window), Terminal(0), "Terminals forgot its tab");
    set_view(&mut window, View::Chat);
    assert_eq!(active(&window), Issues, "Chat forgot its tab");

    // Another project in Chat: its own, then back to this one's.
    window.update(|w, window, cx| w.switch_project(beta.clone(), window, cx));
    assert_eq!(view(&window), View::Chat);
    assert!(window.read(|w, _| w.view_tabs(View::Chat).contains(&w.active())));
    window.update(|w, window, cx| w.switch_project(alpha.clone(), window, cx));
    assert_eq!(active(&window), Issues, "the project's Chat tab was lost with the switch");
    set_view(&mut window, View::Terminals);
    assert_eq!(active(&window), Terminal(0), "the project's Terminals tab was lost with the switch");

    // Left in Terminals on a terminal, the other project still shows Chat's page when Chat comes on screen.
    window.update(|w, window, cx| w.switch_project(beta.clone(), window, cx));
    window.update(|w, window, cx| w.new_terminal(window, cx));
    let beta_terminal = active(&window);
    assert!(matches!(beta_terminal, Terminal(_)));
    window.update(|w, window, cx| w.switch_project(alpha.clone(), window, cx));
    assert_eq!(active(&window), Terminal(0));
    set_view(&mut window, View::Chat);
    window.update(|w, window, cx| w.switch_project(beta.clone(), window, cx));
    assert_eq!((view(&window), active(&window)), (View::Chat, Issues));
    set_view(&mut window, View::Terminals);
    assert_eq!(active(&window), beta_terminal);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn showing_a_terminal_from_chat_switches_to_terminals() {
    let (_app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |_| {});
    set_view(&mut window, View::Chat);
    assert_eq!(view(&window), View::Chat);
    assert!(!window.read(|w, _| w.view_tabs(View::Chat).iter().any(|tab| matches!(tab, Terminal(_)))));

    // A terminal row, a resumed session and Back all show a terminal.
    window.update(|w, window, cx| w.show(Terminal(0), window, cx));
    assert_eq!((view(&window), active(&window)), (View::Terminals, Terminal(0)));

    set_view(&mut window, View::Chat);
    window.update(|w, window, cx| w.new_terminal(window, cx));
    assert_eq!(view(&window), View::Terminals);
    assert!(matches!(active(&window), Terminal(1)));
    // The terminals are on screen again, and hidden in Chat.
    assert!(!window.read(|w, _| w.shown_terminal_panes().is_empty()));
    set_view(&mut window, View::Chat);
    assert!(window.read(|w, _| w.shown_terminal_panes().is_empty()), "a terminal is painted behind Chat");
}

#[test]
fn the_view_and_each_views_tab_come_back_after_a_restart() {
    let dir = scratch("views-restart");
    let file = dir.join("workspace.json");
    let data = demo();
    {
        let (_app, mut window) = open_with_demo(&data, Some(file.clone()));
        open_fixture_page(&mut window);
        window.update(|w, window, cx| w.show(Terminal(0), window, cx));
        set_view(&mut window, View::Chat);
        assert_eq!(active(&window), Plugin(1));
        window.update(|w, window, cx| w.show(Issues, window, cx));
        window.read(|w, cx| w.save(cx));
    }
    let (_app, window) = open_with_demo(&data, Some(file.clone()));
    assert_eq!((view(&window), active(&window)), (View::Chat, Issues));
    assert_eq!(window.read(|w, _| w.shown.terminals_tab), Some(Terminal(0)));
    assert_eq!(window.read(|w, _| w.shown.chat_tab), Some(Issues));
    let mut window = window;
    set_view(&mut window, View::Terminals);
    assert_eq!(active(&window), Terminal(0));
    set_view(&mut window, View::Chat);
    assert_eq!(active(&window), Issues);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_chat_page_left_in_chat_comes_back_in_its_view_after_a_restart() {
    let dir = scratch("views-restart-page");
    let file = dir.join("workspace.json");
    let data = demo();
    {
        let (_app, mut window) = open_with_demo(&data, Some(file.clone()));
        open_fixture_page(&mut window);
        window.update(|w, window, cx| w.show(Terminal(0), window, cx));
        set_view(&mut window, View::Chat);
        assert_eq!(active(&window), Plugin(1));
        window.read(|w, cx| w.save(cx));
    }
    let (_app, mut window) = open_with_demo(&data, Some(file));
    assert_eq!((view(&window), state(&window).1), (View::Chat, Plugin(1)));
    // Terminals comes back to the terminal it last had.
    set_view(&mut window, View::Terminals);
    assert_eq!(active(&window), Terminal(0));
    std::fs::remove_dir_all(dir).unwrap();
}

fn chat_plugin() -> Data {
    chat_plugin_with(&fake::idle("page"))
}

/// The chat plugin with `page` as its chat view.
fn chat_plugin_with(page: &str) -> Data {
    let data = Data::temp();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }]);
    data.install_script(
        "chat",
        json!({ "permissions": { "sessionChat": true }, "contributes": { "views": views } }),
        &fake::idle("main"),
        &[("chat", page)],
        "chat-scope",
    );
    data
}

/// A word double-clicked in a chat tab while its message box has the keyboard copies with Cmd-C: the tab took the keyboard
/// from the selection on the second press, so the key never reached the page and only right-click Copy worked.
#[test]
fn cmd_c_in_a_chat_tab_copies_the_words_selected_in_it() {
    let data = chat_plugin_with(&fake::page("page", |_| {
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Text", "children": [{ "id": 2, "type": "#text", "text": "4217 items" }] },
            { "id": 3, "type": "Textarea", "props": { "label": "Message", "autoFocus": true, "onChange": "3:change" } }] })
    }));
    let (app, mut window) = open_with_demo(&data, None);
    set_view(&mut window, View::Chat);
    window.update(|w, window, cx| assert!(w.new_chat(window, cx)));
    until_shows(&app, &mut window, "4217");
    let page = window.read(|w, _| w.shown.plugin_tabs[0].page.clone());
    let message = window.read(|_, cx| page.read(cx).input_focus("Message", cx).expect("the message box"));
    assert!(window.update(|_, window, _| message.is_focused(window)), "the message box has no keyboard");
    let line = window.read(|_, cx| page.read(cx).line_bounds("4217")).expect("the line");
    let at = gpui::point(line.left() + px(4.0), line.center().y);
    window.simulate_click(at, MouseButton::Left);
    window.simulate_event(gpui::MouseDownEvent { button: MouseButton::Left, position: at, modifiers: Default::default(), click_count: 2, first_mouse: false });
    window.simulate_mouse_up(at, MouseButton::Left);
    window.simulate_keystrokes("cmd-c");
    let copied = app.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("4217"));
}

/// Chat with every page closed.
fn blank(window: &mut TestAppWindow<Workspace>) {
    window.update(|w, window, cx| {
        w.shown.issues_open = false;
        w.set_view(View::Chat, None, window, cx);
    });
    window.draw();
}

#[test]
fn the_empty_state_opens_a_chat_when_the_chat_plugin_is_there() {
    let data = chat_plugin();
    let (_app, mut window) = open_with_demo(&data, None);
    blank(&mut window);
    assert!(window.read(|w, _| w.chat_blank()));
    redraw(&mut window);
    let button = spot("chat-blank-open").expect("the empty state's button");
    window.simulate_click(button.center(), MouseButton::Left);
    window.draw();
    let (view, active) = (view(&window), active(&window));
    assert_eq!(view, View::Chat, "a chat opened in Terminals");
    assert!(matches!(active, Plugin(_)), "{active:?}");
    assert!(window.read(|w, _| w.shown.plugin_tabs.iter().any(|tab| tab.plugin == "chat" && tab.view == "chat")));
    assert!(!window.read(|w, _| w.chat_blank()));
}

#[test]
fn closing_the_palette_over_nothing_open_leaves_nothing_open() {
    for board in [false, true] {
        let data = demo();
        if board {
            let views = json!([{ "id": "board", "title": "Issues", "page": "dist/board.html", "opens": ["tab"] }]);
            data.install_script("tasks", json!({ "contributes": { "views": views } }), &fake::idle("main"), &[("board", &super::plugin_tests::text_page("Board"))], "tasks-scope");
        }
        let (app, mut window) = open_with_demo(&data, None);
        super::plugin_tests::until(&app, &mut window, "the board never came", |w| w.has_tasks_board() == board);
        blank(&mut window);
        // A new window opens the board: you close it to have nothing open.
        if board {
            window.update(|w, window, cx| w.close_plugin_tab(0, window, cx));
            window.draw();
        }
        assert!(window.read(|w, _| w.chat_blank()));
        window.update(|w, window, cx| w.toggle_palette(window, cx));
        window.draw();
        window.update(|w, window, cx| w.close_palette(window, cx));
        window.draw();
        window.read(|w, _| {
            assert!(w.chat_blank(), "closing the palette showed {:?}, with the board: {board}", w.shown.active);
            assert!(!w.shown.issues_open && w.shown.plugin_tabs.iter().all(|tab| tab.plugin != "tasks"), "Issues opened, with the board: {board}");
        });
    }
}

#[test]
fn in_chat_the_first_nav_row_is_new_chat_and_opens_a_chat_tab() {
    let data = chat_plugin();
    let (_app, mut window) = open_with_demo(&data, None);
    redraw(&mut window);
    assert!(spot("nav-new-chat").is_none(), "Terminals shows the Terminal row");
    set_view(&mut window, View::Chat);
    redraw(&mut window);
    let row = spot("nav-new-chat").expect("Chat's first nav row");
    window.simulate_click(row.center(), MouseButton::Left);
    window.draw();
    assert_eq!(view(&window), View::Chat, "a chat opened in Terminals");
    assert!(window.read(|w, _| w.shown.plugin_tabs.iter().any(|tab| tab.plugin == "chat" && tab.view == "chat")));
    assert!(matches!(active(&window), Plugin(_)));
}

#[test]
fn in_chat_new_chat_comes_before_search_and_command_n_opens_a_chat_tab() {
    let data = chat_plugin();
    let (_app, mut window) = open_with_demo(&data, None);
    set_view(&mut window, View::Chat);
    redraw(&mut window);
    let (new_chat, search) = (spot("nav-new-chat").expect("New chat"), spot("nav-search").expect("Search"));
    assert!(new_chat.bottom() <= search.top(), "{new_chat:?} {search:?}");
    window.simulate_keystrokes("cmd-n");
    window.draw();
    assert!(window.read(|w, _| w.shown.plugin_tabs.iter().any(|tab| tab.plugin == "chat" && tab.view == "chat")), "cmd-n opened no chat");
    // In Terminals the key does nothing.
    let tabs = window.read(|w, _| w.shown.plugin_tabs.len());
    set_view(&mut window, View::Terminals);
    window.simulate_keystrokes("cmd-n");
    window.draw();
    assert_eq!(window.read(|w, _| w.shown.plugin_tabs.len()), tabs);
}

#[test]
fn in_chat_a_section_that_is_not_the_chats_is_a_line_with_its_count_that_opens_its_page() {
    let rows = Rows::new();
    let (_app, mut window) = rows.open();
    set_view(&mut window, View::Chat);
    redraw(&mut window);
    assert!(spot("section-toggle:badged:pulls").is_some());
    assert!(spot("section-row:pulls-one").is_none(), "its rows are listed");
    super::plugin_tests::click_spot(&mut window, "section-toggle:badged:pulls");
    window.draw();
    assert!(window.read(|w, _| w.shown.plugin_tabs.iter().any(|tab| tab.plugin == "badged" && tab.view == "board")), "its page didn't open");
    // In Terminals the same line folds and unfolds its rows.
    set_view(&mut window, View::Terminals);
    redraw(&mut window);
    assert!(spot("section-row:pulls-one").is_some(), "the first row is listed in Terminals");
}

/// What Chat lists under `folder`: the keys of its sections.
fn chat_sections(window: &TestAppWindow<Workspace>, folder: &std::path::Path) -> Vec<String> {
    window.read(|w, _| {
        let order: Vec<usize> = (0..w.projects.len()).collect();
        w.sidebar_slots(&order)
            .iter()
            .find_map(|slot| match slot {
                super::project_sections::ListItem::Sections(at, groups) if *at == folder => Some(groups.iter().map(|group| group.key().to_owned()).collect()),
                _ => None,
            })
            .unwrap_or_default()
    })
}

#[test]
fn in_chat_the_sections_of_every_project_are_listed_and_each_can_be_hidden_and_shown_again_for_good() {
    let rows = Rows::new();
    let key = "badged:pulls";
    {
        let (app, mut window) = rows.open();
        set_view(&mut window, View::Chat);
        redraw(&mut window);
        // The project that is not open has its sections too, not only the open one.
        assert!(chat_sections(&window, &rows.one).contains(&key.to_owned()));
        assert!(chat_sections(&window, &rows.two).contains(&key.to_owned()), "a project that is not open lists no section");
        // Pointed at, a line has a button that hides it under that project alone.
        let hide = format!("section-hide-line:{}:{key}", rows.two.display());
        assert!(spot(&hide).is_some(), "the line has no hide button");
        super::plugin_tests::click_spot(&mut window, &hide);
        window.draw();
        super::plugin_tests::until(&app, &mut window, "the section never went", |w| w.own_hidden_sections(&rows.two) == [key]);
        redraw(&mut window);
        assert!(!chat_sections(&window, &rows.two).contains(&key.to_owned()));
        assert!(chat_sections(&window, &rows.one).contains(&key.to_owned()), "the other project lost it");
        assert!(spot("sections-restore").is_some(), "no \"Show hidden\" in Chat");
    }
    // It stays off after a restart, and "Show hidden" brings it back.
    let (_app, mut window) = rows.open();
    set_view(&mut window, View::Chat);
    redraw(&mut window);
    assert!(!chat_sections(&window, &rows.two).contains(&key.to_owned()), "the choice was not kept");
    super::plugin_tests::click_spot(&mut window, "sections-restore");
    redraw(&mut window);
    assert!(window.read(|w, _| w.own_hidden_sections(&rows.two).is_empty()));
}

/// A chat plugin that lists one chat under every project, as the real one reads every project's chats.
fn chatter() -> String {
    use crate::page::runtime::fake::{self, Cx, Hear};
    fake::script("main", || {
        |cx: &mut Cx<'_>, hear: Hear<'_>| {
            let Hear::Deliver("projects", _, text) = hear else { return };
            let projects: serde_json::Value = serde_json::from_str(text).unwrap();
            for project in projects.as_array().unwrap() {
                let name = project["name"].as_str().unwrap();
                let rows = json!([{ "id": format!("chat-{name}"), "label": "A chat", "open": { "view": "chat" } }]);
                cx.call("setProjectSection", json!({ "projectId": project["id"], "sectionId": "chats", "rows": rows }));
            }
        }
    })
}

#[test]
fn in_chat_a_project_that_is_not_open_lists_its_chats_too() {
    let rows = Rows::new();
    rows.data.install_script(
        "chat",
        json!({ "permissions": { "sessionChat": true }, "contributes": {
            "views": [{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }],
            "projectSections": [{ "id": "chats", "title": "Chats" }],
        } }),
        &chatter(),
        &[("chat", &fake::idle("page"))],
        "chatter-scope",
    );
    let (app, mut window) = rows.open();
    let (one, two) = (rows.one.clone(), rows.two.clone());
    super::plugin_tests::until(&app, &mut window, "the chats never came", move |w| {
        w.sections.rows(&one, "chat:chats").is_some() && w.sections.rows(&two, "chat:chats").is_some()
    });
    set_view(&mut window, View::Chat);
    redraw(&mut window);
    let key = "chat:chats".to_owned();
    assert!(chat_sections(&window, &rows.one).contains(&key));
    assert!(chat_sections(&window, &rows.two).contains(&key), "the project that is not open lists no chats");
    assert!(spot("section-row:chat-two").is_some(), "its chat isn't drawn");
}

/// A project's Chats + starts a chat in a tab of its own in that project, beside the chats already open, which may be
/// working: it never takes over one.
#[test]
fn a_projects_chats_plus_opens_a_new_chat_tab_in_that_project() {
    let rows = Rows::new();
    rows.data.install_script(
        "chat",
        json!({ "permissions": { "sessionChat": true }, "contributes": {
            "views": [{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }],
            "projectSections": [{ "id": "chats", "title": "Chats", "new": { "view": "chat", "label": "New chat" } }],
        } }),
        &chatter(),
        &[("chat", &fake::idle("page"))],
        "chatter-scope",
    );
    let (app, mut window) = rows.open();
    let (one, two) = (rows.one.clone(), rows.two.clone());
    super::plugin_tests::until(&app, &mut window, "the chats never came", move |w| {
        w.sections.rows(&one, "chat:chats").is_some() && w.sections.rows(&two, "chat:chats").is_some()
    });
    set_view(&mut window, View::Chat);
    let chats = |window: &TestAppWindow<Workspace>| {
        window.read(|w, _| w.shown.plugin_tabs.iter().filter(|tab| tab.plugin == "chat" && tab.view == "chat").count())
    };
    let shown = window.read(|w, _| w.config.project.clone());
    let other = if shown == rows.one { rows.two.clone() } else { rows.one.clone() };
    for opened in [1, 2] {
        redraw(&mut window);
        super::plugin_tests::click_spot(&mut window, &format!("section-new:{}:chat:chats", shown.display()));
        window.draw();
        assert_eq!(chats(&window), opened, "the + didn't open a chat of its own");
        assert!(matches!(active(&window), Active::Plugin(_)));
    }
    redraw(&mut window);
    super::plugin_tests::click_spot(&mut window, &format!("section-new:{}:chat:chats", other.display()));
    window.draw();
    assert_eq!(window.read(|w, _| w.config.project.clone()), other, "the chat didn't open in its project");
    assert_eq!(chats(&window), 1);
}

#[test]
fn the_empty_state_opens_the_project_page_without_the_chat_plugin() {
    let (_app, mut window) = open_config(|config| {
        config.project_info = Some(std::env::temp_dir().join(format!("wings-native-views-info-{}", std::process::id())));
    });
    window.draw();
    blank(&mut window);
    assert!(window.read(|w, _| w.chat_blank() && !w.has_chat()));
    redraw(&mut window);
    let button = spot("chat-blank-open").expect("the empty state's button");
    window.simulate_click(button.center(), MouseButton::Left);
    window.draw();
    assert_eq!((view(&window), active(&window)), (View::Chat, Active::Project));
}

#[test]
fn a_view_switch_draws_the_title_bar_the_main_column_and_the_sidebar_once_each() {
    let (_app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |_| {});
    redraw(&mut window);
    for to in [View::Chat, View::Terminals, View::Chat] {
        let before = drawn(&window);
        window.update(|w, window, cx| w.set_view(to, None, window, cx));
        window.draw();
        let after = drawn(&window);
        assert_eq!(view(&window), to);
        assert_eq!(
            (after.0 - before.0, after.1 - before.1, after.2 - before.2),
            (1, 1, 1),
            "main, title bar and sidebar draws for the switch to {to:?}"
        );
    }
}

#[test]
fn the_switch_in_the_title_bar_changes_the_view() {
    let (_app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |_| {});
    redraw(&mut window);
    // It sits clear of the sidebar's edge, as the rows' ends do, and its two segments are not squeezed.
    let (chat, terminals) = (spot("view-switch:Chat").unwrap(), spot("view-switch:Terminals").unwrap());
    let edge = window.read(|w, _| w.side.width);
    assert!(f32::from(terminals.right()) + 10.0 <= edge, "the switch ends at {:?}, the sidebar at {edge}", terminals.right());
    assert!(f32::from(chat.size.width) >= 20.0);
    for (name, to) in [("Chat", View::Chat), ("Terminals", View::Terminals)] {
        let at = spot(&format!("view-switch:{name}")).expect("the switch");
        window.simulate_click(at.center(), MouseButton::Left);
        window.draw();
        assert_eq!(view(&window), to);
    }
    // The key does the same.
    let key = if cfg!(target_os = "macos") { "cmd-shift-b" } else { "ctrl-shift-alt-b" };
    window.simulate_keystroke(key);
    assert_eq!(view(&window), View::Chat);
    window.simulate_keystroke(key);
    assert_eq!(view(&window), View::Terminals);
}

/// The welcome closes every tab, so what each view last showed in the project goes with them: the next project's file
/// must not get a place the removed project had.
#[test]
fn the_welcome_forgets_what_each_view_last_showed() {
    let data = demo();
    let (_app, mut window) = open_with_demo(&data, None);
    window.update(|w, window, cx| w.show(Issues, window, cx));
    set_view(&mut window, View::Chat);
    assert_eq!(window.read(|w, _| w.shown.terminals_tab), Some(Issues));
    window.update(|w, _, cx| w.show_welcome(cx));
    assert_eq!(window.read(|w, _| w.saved_tabs()), (None, None));
}

// The project rows: badge text, hiding a row for one project, and the terminals the Terminals view lists.

/// A plugin that lists one badged row in each of three sections under every project, named after the project so each
/// project's rows have spots of their own, and skips what a project has off, as a real one does.
fn badged() -> String {
    use crate::page::runtime::fake::{self, Cx, Hear};
    fake::script("main", || {
        |cx: &mut Cx<'_>, hear: Hear<'_>| {
            let Hear::Deliver("projects", _, text) = hear else { return };
            let projects: serde_json::Value = serde_json::from_str(text).unwrap();
            for project in projects.as_array().unwrap() {
                let name = project["name"].as_str().unwrap();
                for (section, badge, tone) in [("pulls", "#412 failing", "danger"), ("issues", "9 blocked", "warning"), ("dev", ":5173", "success")] {
                    let off = project["hiddenSections"].as_array().is_some_and(|off| off.contains(&json!(format!("badged:{section}"))));
                    if off {
                        continue;
                    }
                    let rows = json!([{ "id": format!("{section}-{name}"), "label": "Row", "badge": { "text": badge, "tone": tone }, "open": { "view": "board" } }]);
                    cx.call("setProjectSection", json!({ "projectId": project["id"], "sectionId": section, "rows": rows }));
                }
            }
        }
    })
}

/// Two projects, `one` the shown one, and a plugin that lists badged rows under both, in a window whose state is saved.
struct Rows {
    data: Data,
    one: std::path::PathBuf,
    two: std::path::PathBuf,
}

impl Rows {
    fn new() -> Self {
        let data = Data::temp();
        let (one, two) = (data.root.join("one"), data.root.join("two"));
        let spaces: Vec<_> = [&one, &two]
            .iter()
            .map(|folder| {
                std::fs::create_dir_all(folder).unwrap();
                json!({ "id": folder, "name": folder.file_name().unwrap().to_string_lossy(), "path": folder })
            })
            .collect();
        std::fs::write(data.root.join("spaces.json"), serde_json::to_vec(&spaces).unwrap()).unwrap();
        data.install_script(
            "badged",
            json!({ "contributes": {
                "views": [{ "id": "board", "title": "Board", "page": "dist/board.html", "opens": ["tab"] }],
                "projectSections": [
                    { "id": "pulls", "title": "Pull requests", "all": "board" },
                    { "id": "issues", "title": "Issues", "all": "board" },
                    { "id": "dev", "title": "Dev server", "all": "board" },
                ],
            } }),
            &badged(),
            &[("board", &fake::page("page", |_| json!({ "id": 0, "type": "#root", "props": {}, "children": [] })))],
            "badged-scope",
        );
        Self { data, one, two }
    }

    /// The window.
    fn open(&self) -> (TestApp, TestAppWindow<Workspace>) {
        let (one, root) = (self.one.clone(), self.data.root.clone());
        let (app, mut window) = super::plugin_tests::open_plugins(&self.data, &Default::default(), move |config| {
            config.project = one;
            config.projects = Some(root.join("spaces.json"));
            config.state = Some(root.join("workspace.json"));
        });
        window.draw();
        let (one, two) = (self.one.clone(), self.two.clone());
        super::plugin_tests::until(&app, &mut window, "the rows never drew", move |w| {
            let has = |folder: &std::path::Path| w.sections.rows(folder, "badged:issues").is_some();
            has(&one) && has(&two)
        });
        redraw(&mut window);
        (app, window)
    }
}

/// A row's badge text is muted but for the warning and the danger tones, which take the theme's colours.
#[test]
fn a_rows_badge_text_is_coloured_only_for_warning_and_danger() {
    use super::{plugin_ui::palette, project_sections::badge_color};
    use crate::{page::plugin::ui::Tone, theme};
    assert_eq!(badge_color(Tone::Warning), palette(Tone::Warning).text);
    assert_eq!(badge_color(Tone::Danger), palette(Tone::Danger).text);
    for tone in [Tone::Neutral, Tone::Info, Tone::Success, Tone::Merged] {
        assert_eq!(badge_color(tone), theme::muted_foreground(), "{tone:?}");
    }
    assert_ne!(badge_color(Tone::Warning), theme::muted_foreground());
    assert_ne!(badge_color(Tone::Danger), badge_color(Tone::Warning));
}

#[test]
fn a_row_draws_its_badge_text_and_a_hide_button() {
    let rows = Rows::new();
    let (_app, window) = rows.open();
    for name in ["pulls-one", "issues-one", "dev-one"] {
        assert!(spot(&format!("section-badge:{name}")).is_some(), "{name} has no badge text");
        assert!(spot(&format!("section-hide:{name}")).is_some(), "{name} has no hide button");
    }
    // The text sits at the row's end, after the label, and the button over it.
    let (badge, row) = (spot("section-badge:pulls-one").unwrap(), spot("section-row:pulls-one").unwrap());
    assert!(badge.right() <= row.right() && badge.left() > row.center().x, "{badge:?} in {row:?}");
    let hide = spot("section-hide:pulls-one").unwrap();
    assert!(hide.right() <= row.right() && hide.intersects(&badge), "{hide:?} over {badge:?}");
    drop(window);
}

#[test]
fn hiding_a_row_hides_it_in_that_project_only_and_it_stays_hidden_after_a_restart() {
    let rows = Rows::new();
    let hidden = |window: &TestAppWindow<Workspace>, folder: &std::path::Path| {
        window.read(|w, _| w.own_hidden_sections(folder))
    };
    {
        let (app, mut window) = rows.open();
        assert!(spot("sections-restore").is_none(), "nothing is hidden yet");
        super::plugin_tests::click_spot(&mut window, "section-hide:pulls-one");
        super::plugin_tests::until(&app, &mut window, "the row never went", |w| w.sections.rows(&rows.one, "badged:pulls").is_none());
        redraw(&mut window);
        assert!(spot("section-row:pulls-one").is_none(), "the hidden row is drawn");
        assert!(spot("section-row:pulls-two").is_some(), "the other project lost its row");
        assert!(spot("section-row:issues-one").is_some(), "another row of the project went too");
        assert_eq!(hidden(&window, &rows.one), ["badged:pulls"]);
        assert!(hidden(&window, &rows.two).is_empty());
    }
    // The file keeps it for that project alone.
    let (app, mut window) = rows.open();
    assert_eq!(hidden(&window, &rows.one), ["badged:pulls"]);
    assert!(hidden(&window, &rows.two).is_empty());
    assert!(spot("section-row:pulls-one").is_none() && spot("section-row:pulls-two").is_some());
    assert!(spot("sections-restore").is_some(), "the hidden row has no \"Show hidden\"");

    // "Show N hidden" counts and brings them all back.
    super::plugin_tests::click_spot(&mut window, "section-hide:dev-one");
    super::plugin_tests::until(&app, &mut window, "the second row never went", |w| w.sections.rows(&rows.one, "badged:dev").is_none());
    redraw(&mut window);
    assert_eq!(hidden(&window, &rows.one), ["badged:pulls", "badged:dev"]);
    assert_eq!(window.read(|w, _| w.own_hidden_sections(&rows.one).len()), 2);
    super::plugin_tests::click_spot(&mut window, "sections-restore");
    super::plugin_tests::until(&app, &mut window, "the rows never came back", |w| {
        w.sections.rows(&rows.one, "badged:pulls").is_some() && w.sections.rows(&rows.one, "badged:dev").is_some()
    });
    redraw(&mut window);
    assert!(hidden(&window, &rows.one).is_empty());
    assert!(spot("sections-restore").is_none());
    assert!(spot("section-row:pulls-one").is_some() && spot("section-row:dev-one").is_some());
}

#[test]
fn the_restore_row_says_how_many_are_hidden() {
    let rows = Rows::new();
    let (app, mut window) = rows.open();
    let one = rows.one.clone();
    window.update(|w, _, cx| {
        w.set_section_off(&one, "badged:pulls", true, cx);
        w.set_section_off(&one, "badged:issues", true, cx);
    });
    super::plugin_tests::until(&app, &mut window, "the rows never went", |w| w.sections.rows(&rows.one, "badged:issues").is_none());
    redraw(&mut window);
    let text = window.read(|w, _| w.own_hidden_sections(&rows.one).len());
    assert_eq!(text, 2);
    assert!(spot("sections-restore").is_some());
}

/// A second terminal in each project, so each lists more than one.
fn two_projects_with_terminals(rows: &Rows) -> (TestApp, TestAppWindow<Workspace>) {
    let (app, mut window) = rows.open();
    let two = rows.two.clone();
    window.update(|w, window, cx| w.new_terminal(window, cx));
    window.update(|w, window, cx| w.switch_project(two, window, cx));
    window.draw();
    window.update(|w, window, cx| w.new_terminal(window, cx));
    redraw(&mut window);
    (app, window)
}

#[test]
fn the_terminals_view_lists_the_terminal_tabs_of_the_shown_and_the_parked_project_and_a_click_shows_one() {
    let rows = Rows::new();
    let (_app, mut window) = two_projects_with_terminals(&rows);
    assert_eq!(view(&window), View::Terminals);
    let (shown, parked): (Vec<usize>, Vec<usize>) = window.read(|w, _| {
        let of = |folder: &std::path::Path| w.all_terminal_tabs().filter(|(path, _)| *path == folder).map(|(_, tab)| tab.id).collect::<Vec<_>>();
        (of(&rows.two), of(&rows.one))
    });
    assert!(shown.len() >= 1 && parked.len() >= 2, "{shown:?} {parked:?}");
    assert_eq!(window.read(|w, _| w.config.project.clone()), rows.two);
    for id in shown.iter().chain(&parked) {
        assert!(spot(&format!("terminal-row:{id}")).is_some(), "terminal {id} isn't listed");
    }
    // They come before the plugin rows of their project.
    let (terminal, section) = (spot(&format!("terminal-row:{}", parked[0])).unwrap(), spot("section-row:pulls-one").unwrap());
    assert!(terminal.bottom() <= section.top(), "{terminal:?} {section:?}");
    // A click on a parked project's terminal shows that project and the tab.
    super::plugin_tests::click_spot(&mut window, &format!("terminal-row:{}", parked[1]));
    window.draw();
    assert_eq!(window.read(|w, _| w.config.project.clone()), rows.one);
    assert_eq!(active(&window), Terminal(parked[1]));
}

#[test]
fn the_chat_view_lists_no_terminals() {
    let rows = Rows::new();
    let (_app, mut window) = two_projects_with_terminals(&rows);
    assert!(spot("terminal-row:0").is_some());
    set_view(&mut window, View::Chat);
    redraw(&mut window);
    for id in 0..8 {
        assert!(spot(&format!("terminal-row:{id}")).is_none(), "terminal {id} is listed in Chat");
    }
    // The plugin's lists stay as lines with their counts, under the project you are in only.
    assert!(spot("section-toggle:badged:pulls").is_some());
    assert!(spot("section-badge:pulls-one").is_none() && spot("section-badge:pulls-two").is_none(), "Chat lists rows of a section it summarises");
}

/// Pointing at a row only paints: the sidebar is drawn once at most, the main column and the title bar not at all.
#[test]
fn pointing_at_a_row_draws_the_sidebar_once_at_most_and_nothing_else() {
    let rows = Rows::new();
    let (_app, mut window) = rows.open();
    window.draw();
    let row = spot("section-row:issues-one").unwrap();
    let away = spot("section-row:pulls-one").unwrap();
    for at in [row.center(), away.center(), row.center()] {
        let before = drawn(&window);
        window.simulate_mouse_move(at);
        window.draw();
        let after = drawn(&window);
        assert_eq!((after.0 - before.0, after.1 - before.1), (0, 0), "the main column or the title bar drew for a hover");
        assert!(after.2 - before.2 <= 1, "the sidebar drew {} times for a hover", after.2 - before.2);
    }
}

/// Cmd-K in Chat on the page `window` shows, with the window active.
fn palette_opens(window: &mut TestAppWindow<Workspace>) -> bool {
    super::tests::press(window, "k");
    window.draw();
    window.read(|w, _| w.palette.is_some())
}

/// Focus left on a terminal, which Chat doesn't draw, goes back to the page, so the window's shortcuts still work.
#[test]
fn in_chat_the_shortcuts_work_with_focus_left_on_a_terminal_it_doesnt_draw() {
    let (_app, mut window) = open_with_demo(&demo(), None);
    window.update(|_, window, _| window.activate_window());
    open_fixture_page(&mut window);
    set_view(&mut window, View::Chat);
    window.update(|w, window, cx| {
        let pane = w.panes.get(&w.shown.terminals[0].focused).expect("the terminal's pane");
        match &pane.view {
            Ok(view) => gpui::Focusable::focus_handle(view.read(cx), cx).focus(window, cx),
            Err(_) => pane.focus.focus(window, cx),
        }
    });
    window.draw();
    assert!(palette_opens(&mut window), "Cmd-K didn't open the palette");
}

/// A click that takes the keyboard from everything, as a plugin's icon in the dock does, leaves the shortcuts working.
#[test]
fn in_chat_the_shortcuts_work_after_focus_is_cleared() {
    let (_app, mut window) = open_with_demo(&demo(), None);
    window.update(|_, window, _| window.activate_window());
    open_fixture_page(&mut window);
    set_view(&mut window, View::Chat);
    window.update(|_, window, cx| window.blur(cx));
    window.draw();
    assert!(palette_opens(&mut window), "Cmd-K didn't open the palette");
}

/// The Project page's focus is its tab in the strip, which Chat doesn't draw: the page holds it there instead.
#[test]
fn in_chat_the_shortcuts_work_on_the_project_page() {
    let (_app, mut window) = open_config(|config| {
        config.project_info = Some(std::env::temp_dir().join(format!("wings-native-views-keys-{}", std::process::id())));
    });
    window.update(|_, window, _| window.activate_window());
    window.draw();
    blank(&mut window);
    redraw(&mut window);
    let button = spot("chat-blank-open").expect("the empty state's button");
    window.simulate_click(button.center(), MouseButton::Left);
    window.draw();
    assert_eq!((view(&window), active(&window)), (View::Chat, Active::Project));
    assert!(palette_opens(&mut window), "Cmd-K didn't open the palette");
}

/// The theme button beside Settings, in both views: Light keeps the dark theme chosen, Dark goes back to it, "Follow the
/// system" turns following on, the choice and the remembered dark theme are saved, and the palette has the three.
#[test]
fn the_theme_switch_is_in_both_views_and_keeps_the_dark_theme() {
    use crate::theme::Theme;
    let dir = scratch("theme-switch");
    let file = dir.join("workspace.json");
    {
        let (_app, mut window) = open_with(Some(file.clone()));
        for view in [View::Terminals, View::Chat] {
            set_view(&mut window, view);
            redraw(&mut window);
            assert!(spot("theme-switch").is_some(), "no theme button in {view:?}");
        }
        window.update(|w, _, cx| w.set_appearance(Theme::Nord, false, cx));
        redraw(&mut window);
        let pick = |window: &mut TestAppWindow<Workspace>, choice: &str| {
            window.simulate_click(spot("theme-switch").unwrap().center(), MouseButton::Left);
            window.draw();
            window.simulate_click(spot(&format!("theme-mode:{choice}")).unwrap_or_else(|| panic!("no {choice}")).center(), MouseButton::Left);
            window.draw();
        };
        pick(&mut window, "Light");
        window.read(|w, _| assert_eq!((w.prefs.theme, w.prefs.follow_system, w.prefs.last_dark), (Theme::Light, false, Theme::Nord)));
        assert_eq!(crate::theme::current(), Theme::Light);
        pick(&mut window, "Dark");
        window.read(|w, _| assert_eq!((w.prefs.theme, w.prefs.follow_system), (Theme::Nord, false)));
        pick(&mut window, "Follow the system");
        window.read(|w, _| assert_eq!((w.prefs.theme, w.prefs.follow_system), (Theme::Nord, true)));
        let titles = window.read(|w, _| w.palette_commands().into_iter().map(|command| command.0).collect::<Vec<_>>());
        assert!(["Theme: Light", "Theme: Dark", "Theme: Follow the system"].iter().all(|title| titles.contains(title)));
        window.update(|w, _, cx| w.set_theme_mode(crate::workspace::settings::ThemeMode::Light, cx));
    }
    let saved = saved::load_settings(&file);
    assert_eq!((saved.theme.as_deref(), saved.last_dark_theme.as_deref(), saved.follow_system), (Some("light"), Some("nord"), None));
    let (_app, mut window) = open_with(Some(file));
    window.update(|w, _, cx| w.set_theme_mode(crate::workspace::settings::ThemeMode::Dark, cx));
    window.read(|w, _| assert_eq!(w.prefs.theme, Theme::Nord, "the dark theme was forgotten across a relaunch"));
    crate::theme::set(Default::default(), false);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Windows' caption buttons lie over the top right corner, so nothing of the title row may reach under them: the tab
/// strip in Terminals, the project bar in Chat and a page's head.
#[test]
fn on_windows_nothing_in_the_title_row_lies_under_the_caption_buttons() {
    crate::ui::caption::as_windows(true);
    for headed in [false, true] {
        let (_data, app, mut window) = open_head(headed);
        app.advance_clock(std::time::Duration::from_secs(2));
        redraw(&mut window);
        let width = window.update(|_, window, _| window.viewport_size().width);
        let first = spot("caption-minimize").expect("the caption buttons");
        assert_eq!((first.top(), first.size.height), (px(0.0), px(TITLE_BAR_HEIGHT)));
        assert_eq!(spot("caption-close").unwrap().right(), width);
        let end = if headed { "page-head-content" } else { "project-bar" };
        assert!(spot(end).unwrap().right() <= first.left(), "{end} runs under the caption buttons");
        set_view(&mut window, View::Terminals);
        redraw(&mut window);
        assert!(spot("tab-strip").unwrap().right() <= first.left(), "the strip runs under the caption buttons");
        // With no traffic lights the sidebar's toggle starts at the edge's padding.
        window.update(|w, _, cx| w.toggle_docked(cx));
        app.advance_clock(std::time::Duration::from_secs(2));
        redraw(&mut window);
        // 1 point of the button's own border past the padding, where macOS keeps 84 for the traffic lights.
        assert_eq!(spot("toggle-sidebar").unwrap().left(), px(13.0));
    }
    crate::ui::caption::as_windows(false);
}
