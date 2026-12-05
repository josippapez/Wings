//! The Chat and Terminals views: the preview flag, what each view shows and remembers, and how a switch draws.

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

/// The preview turned on, as Settings, General does.
fn preview_on(window: &mut TestAppWindow<Workspace>) {
    window.update(|w, window, cx| w.set_preview_views(true, window, cx));
    window.draw();
}

fn set_view(window: &mut TestAppWindow<Workspace>, view: View) {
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
fn redraw(window: &mut TestAppWindow<Workspace>) {
    crate::ui::forget_spots();
    window.update(|_, _, cx| cx.notify_workspace());
    window.draw();
}

fn spot(name: &str) -> Option<gpui::Bounds<gpui::Pixels>> {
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
fn with_the_preview_off_there_is_no_switch_and_a_saved_chat_view_is_not_taken() {
    let dir = scratch("views-off");
    let file = dir.join("workspace.json");
    {
        let (_app, mut window) = open_with(Some(file.clone()));
        preview_on(&mut window);
        set_view(&mut window, View::Chat);
        assert_eq!(view(&window), View::Chat);
    }
    // The file says Chat, and the preview is turned off in it.
    let (mut settings, projects) = saved::read_all(&file).unwrap();
    assert_eq!(settings.view.as_deref(), Some("chat"));
    settings.preview_views = None;
    saved::write_all(&file, settings, projects).unwrap();

    crate::ui::forget_spots();
    let (_app, mut window) = open_with(Some(file));
    window.draw();
    assert_eq!(view(&window), View::Terminals);
    assert!(spot("view-switch:Chat").is_none() && spot("view-switch:Terminals").is_none(), "the switch is drawn");
    assert!(spot("tab-strip").is_some(), "the tab strip is gone");
    // The key does nothing either.
    window.update(|w, window, cx| w.toggle_view(window, cx));
    assert_eq!(view(&window), View::Terminals);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn chat_draws_the_project_bar_in_the_title_bar_in_place_of_the_tab_strip_and_the_page_fills_the_height() {
    let (_app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |_| {});
    preview_on(&mut window);
    redraw(&mut window);
    // Terminals, as before: the strip in the title bar, the project bar under it.
    assert!(spot("view-switch:Chat").is_some() && spot("view-switch:Terminals").is_some());
    assert!(spot("tab-strip").is_some());
    assert!(spot("project-bar").unwrap().top() >= px(TITLE_BAR_HEIGHT));

    set_view(&mut window, View::Chat);
    redraw(&mut window);
    assert!(spot("tab-strip").is_none(), "the tab strip is drawn in Chat");
    let bar = spot("project-bar").expect("the project bar");
    assert_eq!((bar.top(), bar.bottom()), (px(0.0), px(TITLE_BAR_HEIGHT)), "the project bar isn't the title bar's row");
    assert_eq!(spot("page-card").unwrap().top(), px(TITLE_BAR_HEIGHT), "the page doesn't start under the title bar");
    // The switch stays at the sidebar's right edge, left of the project bar.
    let switch = spot("view-switch:Terminals").unwrap();
    assert!(switch.right() <= bar.left() + px(12.0), "the switch overlaps the project bar");

    set_view(&mut window, View::Terminals);
    redraw(&mut window);
    assert!(spot("tab-strip").is_some());
    assert!(spot("page-card").unwrap().top() >= px(2.0 * TITLE_BAR_HEIGHT));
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
    preview_on(&mut window);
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
    preview_on(&mut window);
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
        preview_on(&mut window);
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
        preview_on(&mut window);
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
    let data = Data::temp();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }]);
    data.install_script(
        "claude-chat",
        json!({ "contributes": { "views": views } }),
        &fake::idle("main"),
        &[("chat", &fake::idle("page"))],
        "chat-scope",
    );
    data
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
    preview_on(&mut window);
    blank(&mut window);
    assert!(window.read(|w, _| w.chat_blank()));
    redraw(&mut window);
    let button = spot("chat-blank-open").expect("the empty state's button");
    window.simulate_click(button.center(), MouseButton::Left);
    window.draw();
    let (view, active) = (view(&window), active(&window));
    assert_eq!(view, View::Chat, "a chat opened in Terminals");
    assert!(matches!(active, Plugin(_)), "{active:?}");
    assert!(window.read(|w, _| w.shown.plugin_tabs.iter().any(|tab| tab.plugin == "claude-chat" && tab.view == "chat")));
    assert!(!window.read(|w, _| w.chat_blank()));
}

#[test]
fn in_chat_the_first_nav_row_is_new_chat_and_opens_a_chat_tab() {
    let data = chat_plugin();
    let (_app, mut window) = open_with_demo(&data, None);
    preview_on(&mut window);
    redraw(&mut window);
    assert!(spot("nav-new-chat").is_none(), "Terminals shows the Terminal row");
    set_view(&mut window, View::Chat);
    redraw(&mut window);
    let row = spot("nav-new-chat").expect("Chat's first nav row");
    window.simulate_click(row.center(), MouseButton::Left);
    window.draw();
    assert_eq!(view(&window), View::Chat, "a chat opened in Terminals");
    assert!(window.read(|w, _| w.shown.plugin_tabs.iter().any(|tab| tab.plugin == "claude-chat" && tab.view == "chat")));
    assert!(matches!(active(&window), Plugin(_)));
}

#[test]
fn the_empty_state_opens_the_project_page_without_the_chat_plugin() {
    let (_app, mut window) = open_config(|config| {
        config.project_info = Some(std::env::temp_dir().join(format!("wings-native-views-info-{}", std::process::id())));
    });
    window.draw();
    preview_on(&mut window);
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
    preview_on(&mut window);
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
    preview_on(&mut window);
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
    preview_on(&mut window);
    window.update(|w, window, cx| w.show(Issues, window, cx));
    set_view(&mut window, View::Chat);
    assert_eq!(window.read(|w, _| w.shown.terminals_tab), Some(Issues));
    window.update(|w, _, cx| w.show_welcome(cx));
    assert_eq!(window.read(|w, _| w.saved_tabs()), (None, None));
}
