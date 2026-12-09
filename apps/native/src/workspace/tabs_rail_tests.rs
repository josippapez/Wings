//! The Chat view's rail of the project's tabs: where it is drawn, what a press on each kind of tab does, what the view shows
//! once a terminal it showed alone closes, and that it never draws the chat's page.

use gpui::{MouseButton, TestApp, TestAppWindow};

use super::{
    Active, NotifyWorkspace, Workspace,
    project_tab_list_tests::{chat_page_renders, in_chat_view, open_chat},
    tests::open_config,
    views::View,
    views_tests::{preview_on, redraw, set_view, spot},
};
use crate::{
    agents::{Agent, AgentKind, AgentState, PaneInfo, Scan},
    installed::fixture::Data,
};

/// A window in the Chat view with nothing open, two terminals running `pnpm dev` and `pnpm test`, and the rail `on`.
fn blank(on: bool) -> (TestApp, TestAppWindow<Workspace>, Vec<usize>) {
    let (app, mut window) = open_config(|_| {});
    preview_on(&mut window);
    let tabs = window.update(|w, window, cx| {
        w.add_terminal(cx);
        w.shown.issues_open = false;
        w.set_prefs(|prefs| prefs.chat_tabs_rail = on, cx);
        w.set_view(View::Chat, None, window, cx);
        w.shown.terminals.iter().map(|tab| tab.id).collect::<Vec<_>>()
    });
    window.draw();
    (app, window, tabs)
}

fn press(window: &mut TestAppWindow<Workspace>, tab: usize) {
    redraw(window);
    let at = spot(&format!("rail-tab:{tab}")).unwrap_or_else(|| panic!("the rail has no button for tab {tab}")).center();
    window.simulate_click(at, MouseButton::Left);
    window.draw();
}

fn shown(window: &TestAppWindow<Workspace>) -> (View, Active) {
    window.read(|w, _| (w.view(), w.shown.active))
}

#[test]
fn with_the_setting_on_the_blank_chat_view_draws_the_rail_with_the_terminals_and_off_it_does_not() {
    let (_app, mut window, terminals) = blank(true);
    assert!(window.read(|w, _| w.chat_blank()));
    redraw(&mut window);
    assert!(spot("tabs-rail").is_some(), "no rail");
    assert!(terminals.iter().all(|tab| spot(&format!("rail-tab:{tab}")).is_some()), "a terminal has no button");
    assert!(spot("rail-new").is_some());

    window.update(|w, _, cx| w.set_prefs(|prefs| prefs.chat_tabs_rail = false, cx));
    redraw(&mut window);
    assert!(spot("tabs-rail").is_none(), "the rail is drawn with the setting off");

    // The Terminals view has none either, with it on.
    window.update(|w, _, cx| w.set_prefs(|prefs| prefs.chat_tabs_rail = true, cx));
    set_view(&mut window, View::Terminals);
    redraw(&mut window);
    assert!(spot("tabs-rail").is_none(), "the rail is drawn in the Terminals view");
}

#[test]
fn a_main_column_too_narrow_for_the_chat_beside_it_leaves_the_rail_out() {
    let (_app, window, _) = blank(true);
    window.read(|w, _| assert_eq!((w.tabs_rail_width(563.0), w.tabs_rail_width(564.0)), (0.0, 56.0)));
}

#[test]
fn a_press_on_a_terminal_with_no_chat_in_front_shows_it_alone_in_the_chat_view_under_the_bar() {
    let (_app, mut window, terminals) = blank(true);
    let second = terminals[1];
    press(&mut window, second);
    assert_eq!(shown(&window), (View::Chat, Active::Terminal(second)));
    let pane = window.read(|w, _| {
        assert!(!w.chat_blank(), "the view still says it has nothing to show");
        assert_eq!(w.chat_terminal(), Some(second));
        w.shown.terminals.iter().find(|tab| tab.id == second).unwrap().focused
    });
    assert_eq!(window.read(|w, _| w.shown_terminal_panes()), [pane], "the terminal is on screen, alone");
    redraw(&mut window);
    assert!(spot("chat-terminal-close").is_some() && spot("chat-terminal-head").is_none(), "Close is in the bar, and there is no pane head");
    assert!(spot("tabs-rail").is_some(), "the rail goes on being drawn");
    // Another terminal pressed takes its place, and the view never leaves Chat.
    press(&mut window, terminals[0]);
    assert_eq!(shown(&window), (View::Chat, Active::Terminal(terminals[0])));
}

#[test]
fn closing_a_terminal_shown_alone_leaves_the_blank_state_or_the_page_the_view_showed_before() {
    let (_app, mut window, terminals) = blank(true);
    press(&mut window, terminals[1]);
    redraw(&mut window);
    window.simulate_click(spot("chat-terminal-close").expect("the head's close button").center(), MouseButton::Left);
    window.draw();
    window.read(|w, _| {
        assert_eq!((w.view(), w.chat_blank(), w.chat_terminal()), (View::Chat, true, None));
        assert_eq!(w.shown.terminals.len(), 1, "Close ends the terminal");
    });

    // With a page in front before it, that is what comes back.
    let data = Data::temp();
    let (_app, mut window, terminal, chat, _) = open_chat(&data, None, false);
    in_chat_view(&mut window, chat);
    window.update(|w, _, cx| w.set_prefs(|prefs| prefs.chat_tabs_rail = true, cx));
    press(&mut window, terminal);
    assert_eq!(shown(&window), (View::Chat, Active::Terminal(terminal)), "a chat that draws no terminals leaves it to the view");
    redraw(&mut window);
    window.simulate_click(spot("chat-terminal-close").expect("the head's close button").center(), MouseButton::Left);
    window.draw();
    assert_eq!(shown(&window), (View::Chat, Active::Plugin(chat)));
}

#[test]
fn a_terminal_alone_is_not_one_of_the_views_tabs_so_the_view_comes_back_to_its_page() {
    let data = Data::temp();
    let (_app, mut window, terminal, chat, _) = open_chat(&data, None, false);
    in_chat_view(&mut window, chat);
    window.update(|w, _, cx| w.set_prefs(|prefs| prefs.chat_tabs_rail = true, cx));
    press(&mut window, terminal);
    let (chat_slot, saved) = window.read(|w, _| (w.shown.chat_tab, w.saved_tabs().0));
    assert_eq!(chat_slot, Some(Active::Plugin(chat)));
    assert_eq!(saved, window.read(|w, _| w.tab_ref(Some(Active::Plugin(chat)))), "the saved Chat tab is the page, not the terminal");
    set_view(&mut window, View::Terminals);
    set_view(&mut window, View::Chat);
    assert_eq!(shown(&window), (View::Chat, Active::Plugin(chat)));
}

#[test]
fn a_press_on_a_terminal_with_a_chat_in_front_lends_it_to_the_chat_and_a_press_on_a_page_shows_it() {
    let data = Data::temp();
    let (_app, mut window, terminal, chat, board) = open_chat(&data, None, true);
    in_chat_view(&mut window, chat);
    window.update(|w, _, cx| w.set_prefs(|prefs| prefs.chat_tabs_rail = true, cx));
    press(&mut window, terminal);
    assert_eq!(shown(&window), (View::Chat, Active::Plugin(chat)), "the chat stays in front");
    assert_eq!(window.read(|w, _| w.shown.lent.get(&terminal).copied()), Some(chat));
    assert!(window.read(|w, _| w.chat_terminal().is_none()));
    // Pressed again, it is lent again (the chat brings it to the front when it hears the list change).
    press(&mut window, terminal);
    assert_eq!(window.read(|w, _| w.shown.lent.get(&terminal).copied()), Some(chat));

    press(&mut window, board);
    assert_eq!(shown(&window), (View::Chat, Active::Plugin(board)));
    // With the board in front, which draws no terminals, a terminal is shown alone.
    press(&mut window, terminal);
    assert_eq!(shown(&window), (View::Chat, Active::Terminal(terminal)));
}

/// How many times the chat's page draws while a terminal starts and stops running a program, with the rail `on` or off.
fn page_draws_for_scans(on: bool) -> usize {
    let data = Data::temp();
    let (app, mut window, _, chat, _) = open_chat(&data, None, true);
    in_chat_view(&mut window, chat);
    window.update(|w, _, cx| w.set_prefs(|prefs| prefs.chat_tabs_rail = on, cx));
    let pane = window.read(|w, _| w.shown.terminals[0].focused);
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
    let before = chat_page_renders(&window, chat);
    for busy in [true, false, true] {
        let scan = Scan { agents: Vec::new(), panes: [(pane.to_string(), PaneInfo { command: "node".into(), cwd: None, busy })].into() };
        window.update(|w, _, cx| w.apply(scan, cx));
        app.run_until_parked();
        window.draw();
    }
    chat_page_renders(&window, chat) - before
}

/// A scan's flip draws the page once whatever draws the window (see `only_a_change_is_sent_and_the_page_never_draws_for_it`),
/// so what the rail adds to it is what counts.
#[test]
fn the_rail_follows_the_tabs_states_and_adds_no_draw_of_the_chat_page() {
    assert_eq!(page_draws_for_scans(true), page_draws_for_scans(false));
}

/// A working agent's dot in the rail turns in the window's layer: a step of it draws no piece and not the chat's page.
#[test]
fn a_working_agents_dot_in_the_rail_draws_no_piece_for_a_step() {
    let data = Data::temp();
    let (app, mut window, terminal, chat, _) = open_chat(&data, None, true);
    in_chat_view(&mut window, chat);
    window.update(|w, _, cx| w.set_prefs(|prefs| prefs.chat_tabs_rail = true, cx));
    let pane = window.read(|w, _| w.shown.terminals[0].focused);
    window.update(|w, _, cx| {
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
        cx.notify_workspace();
    });
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
    redraw(&mut window);
    assert!(spot(&format!("rail-tab:{terminal}")).is_some());
    let main = |window: &TestAppWindow<Workspace>| window.read(|w, cx| w.parts.as_ref().unwrap().main.read(cx).drawn);
    let (drawn, before) = (main(&window), chat_page_renders(&window, chat));
    for _ in 0..30 {
        app.advance_clock(std::time::Duration::from_millis(100));
        app.run_until_parked();
        window.draw();
    }
    assert_eq!(main(&window), drawn, "a step of the working dot drew the main column");
    assert_eq!(chat_page_renders(&window, chat), before, "a step of the working dot drew the chat's page");
}

#[test]
fn the_new_menu_opens_a_new_terminal_in_the_chat_view_and_never_the_terminals_view() {
    let (_app, mut window, terminals) = blank(true);
    redraw(&mut window);
    window.simulate_click(spot("rail-new").unwrap().center(), MouseButton::Left);
    window.draw();
    assert!(window.read(|w, _| w.menu.is_some()), "the + opens no menu");
    window.update(|w, window, cx| {
        let items = w.rail_new_items();
        let Some(run) = items[0].iter().find(|item| item.1.as_ref() == "New terminal").and_then(|item| item.3.as_ref()) else { panic!("no New terminal") };
        run(w, window, cx);
    });
    window.draw();
    let (view, active) = shown(&window);
    assert_eq!(view, View::Chat);
    assert!(matches!(active, Active::Terminal(id) if !terminals.contains(&id)), "{active:?}");
}
