//! Headless window tests: tabs, splits, focus, zoom, renaming, saving and switching projects.

use super::*;
use crate::{
    installed::{
        WINGS_VERSION,
        fixture::{Approval::Current, Data},
    },
    layout::SEAM,
    terminal_view::font_size,
};
use gpui::{
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, TestApp, TestAppWindow, point, px,
    size,
};

fn open() -> (TestApp, TestAppWindow<Workspace>) {
    open_with(None)
}

pub(super) fn open_with(state: Option<std::path::PathBuf>) -> (TestApp, TestAppWindow<Workspace>) {
    open_config(|config| config.state = state)
}

/// Never the user's saved tabs or project list unless a test points at its own files.
pub(super) fn open_config(change: impl FnOnce(&mut Config)) -> (TestApp, TestAppWindow<Workspace>) {
    open_sized(None, change)
}

/// `open_config` in a window of that size, or a screen-sized one.
pub(super) fn open_sized(
    window_size: Option<gpui::Size<gpui::Pixels>>,
    change: impl FnOnce(&mut Config),
) -> (TestApp, TestAppWindow<Workspace>) {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    app.update(crate::actions::bind);
    let dir = std::env::temp_dir();
    let args = ["--project".into(), dir.clone().into_os_string()];
    let mut config = Config::parse(args, &dir).unwrap().unwrap();
    config.state = None;
    config.projects = None;
    config.agents = None;
    config.plugins = None;
    config.project_info = None;
    config.sessions = None;
    config.ai = None;
    config.semantic = None;
    config.editors = Some(Vec::new());
    change(&mut config);
    let build =
        move |window: &mut Window, cx: &mut Context<Workspace>| Workspace::new(config, window, cx);
    let window = match window_size {
        None => app.open_window(build),
        Some(size) => app.open_window_with_options(
            gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                    point(px(0.0), px(0.0)),
                    size,
                ))),
                ..Default::default()
            },
            build,
        ),
    };
    (app, window)
}

#[test]
fn switching_projects_keeps_each_projects_tabs_and_shells() {
    use Active::{Issues, Terminal};
    let dir = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("wings-native-switch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (alpha, beta) = (dir.join("alpha"), dir.join("beta"));
    std::fs::create_dir_all(&alpha).unwrap();
    std::fs::create_dir_all(&beta).unwrap();
    let list = dir.join("spaces.json");
    let spaces = serde_json::json!([
        { "id": "a", "name": "alpha", "path": alpha },
        { "id": "b", "name": "beta", "path": beta, "pinned": true },
    ]);
    std::fs::write(&list, serde_json::to_vec(&spaces).unwrap()).unwrap();
    let (_app, mut window) = open_config(|config| {
        config.project = alpha.clone();
        config.projects = Some(list.clone());
    });
    let names = window.read(|w, _| {
        w.projects
            .iter()
            .map(|p| p.name.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(names, ["beta", "alpha"]);
    press(&mut window, "d");
    let shell = window.read(|w, cx| w.terminal(0).unwrap().read(cx).process_id().unwrap());

    // The pinned project is the first row: below the 40px title bar, the nav's four 28px rows 1px apart and its 8px of
    // padding and the 32px Projects heading, rows of 44px, 1px apart.
    let nav = 4.0 * 28.0 + 3.0;
    let row = |index: f32| point(px(60.0), px(40.0 + nav + 8.0 + 32.0 + 22.0 + index * 45.0));
    window.draw();
    window.simulate_click(row(0.0), MouseButton::Left);
    assert_eq!(window.read(|w, _| w.project().to_path_buf()), beta);
    assert_eq!(state(&window), (vec![Terminal(1), Issues], Terminal(1)));
    assert!(
        running(shell),
        "alpha's shells keep running while beta is shown"
    );

    window.draw();
    window.simulate_click(row(1.0), MouseButton::Left);
    assert_eq!(window.read(|w, _| w.project().to_path_buf()), alpha);
    assert_eq!(state(&window), (vec![Terminal(0), Issues], Terminal(0)));
    assert_eq!(panes(&window), (vec![0, 1], 1));

    press(&mut window, "b");
    assert!(!window.read(|w, _| w.sidebar));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Lets the items a drag moved aside finish gliding to their places.
pub(super) fn rest(app: &TestApp, window: &mut TestAppWindow<Workspace>) {
    app.advance_clock(std::time::Duration::from_millis(300));
    app.run_until_parked();
    window.update(|_, window, cx| {
        window.simulate_next_frame(cx);
    });
    app.run_until_parked();
    window.draw();
}

pub(super) fn press(window: &mut TestAppWindow<Workspace>, key: &str) {
    window.draw();
    let prefix = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl-shift"
    };
    window.simulate_keystroke(&format!("{prefix}-{key}"));
}

#[test]
fn window_bounds_save_only_on_quit_and_survive_routine_workspace_saves() {
    let dir = std::env::temp_dir().join(format!("wings-native-window-state-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("workspace.json");
    std::fs::write(
        &state,
        br#"{"version":1,"window_bounds":{"state":"windowed","display":"kept-display","x":12.0,"y":24.0,"width":800.0,"height":600.0},"projects":{}}"#,
    )
    .unwrap();

    let (mut app, mut window) = open_config(|config| {
        config.project = dir.clone();
        config.state = Some(state.clone());
    });
    window.update(|workspace, _, cx| workspace.save(cx));
    let bounds = |path: &std::path::Path| {
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(path).unwrap()).unwrap()
            ["window_bounds"]
            .clone()
    };
    assert_eq!(
        bounds(&state),
        serde_json::json!({"state":"windowed","display":"kept-display","x":12.0,"y":24.0,"width":800.0,"height":600.0})
    );

    window.simulate_resize(size(px(777.0), px(555.0)));
    assert_eq!(
        bounds(&state),
        serde_json::json!({"state":"windowed","display":"kept-display","x":12.0,"y":24.0,"width":800.0,"height":600.0})
    );

    app.update(|cx| cx.shutdown());
    assert!(matches!(
        &bounds(&state),
        serde_json::Value::Object(object)
            if object["state"] == "windowed"
                && object["width"] == 777.0
                && object["height"] == 555.0
    ));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Cmd-Shift on macOS, Ctrl-Shift-Alt elsewhere: the desktop's "extra" chord.
fn press_extra(window: &mut TestAppWindow<Workspace>, key: &str) {
    press(
        window,
        &if cfg!(target_os = "macos") {
            format!("shift-{key}")
        } else {
            format!("alt-{key}")
        },
    );
}

fn panes(window: &TestAppWindow<Workspace>) -> (Vec<usize>, usize) {
    window.read(|workspace, _| workspace.panes(0).unwrap())
}

fn running(pid: u32) -> bool {
    std::process::Command::new("ps")
        .args(["-p", &pid.to_string()])
        .output()
        .unwrap()
        .status
        .success()
}

#[test]
fn a_terminals_output_draws_neither_the_main_column_nor_the_other_terminal_again() {
    let (_app, mut window) = open();
    press(&mut window, "d");
    window.draw();
    let (busy, other) = window.read(|w, _| (w.terminal(0).unwrap(), w.terminal(1).unwrap()));
    let drawn = |window: &TestAppWindow<Workspace>| {
        window.read(|w, cx| {
            let main = w.parts.as_ref().expect("the pieces").main.read(cx).drawn;
            (main, busy.read(cx).drawn(), other.read(cx).drawn())
        })
    };
    let before = drawn(&window);
    window.update(|_, _, cx| busy.update(cx, |_, cx| cx.notify()));
    window.draw();
    let (main, busy_drawn, other_drawn) = drawn(&window);
    assert_eq!(busy_drawn, before.1 + 1, "the busy terminal");
    assert_eq!(main, before.0, "the main column kept its drawing");
    assert_eq!(other_drawn, before.2, "the other terminal kept its drawing");
}

#[test]
fn splits_move_focus_by_position_and_closing_a_pane_ends_its_shell() {
    let (app, mut window) = open();
    assert_eq!(panes(&window), (vec![0], 0));
    press(&mut window, "d");
    assert_eq!(panes(&window), (vec![0, 1], 1));
    press_extra(&mut window, "d");
    assert_eq!(panes(&window), (vec![0, 1, 2], 2));
    // 0 on the left; 1 above 2 on the right.
    press(&mut window, "alt-left");
    assert_eq!(panes(&window).1, 0);
    press(&mut window, "alt-right");
    assert_eq!(panes(&window).1, 1);
    press(&mut window, "alt-down");
    assert_eq!(panes(&window).1, 2);

    let shell = window.read(|workspace, cx| {
        let terminal = workspace.terminal(2).unwrap();
        terminal.read(cx).process_id().unwrap()
    });
    assert!(running(shell));
    press(&mut window, "w");
    assert_eq!(panes(&window), (vec![0, 1], 1));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while running(shell) {
        assert!(
            std::time::Instant::now() < deadline,
            "the closed pane's shell is still running"
        );
        app.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    press(&mut window, "w");
    press(&mut window, "w");
    assert_eq!(state(&window), (vec![Active::Issues], Active::Issues));
}

#[test]
fn a_pane_whose_shell_exits_closes_and_the_pane_before_it_takes_focus() {
    let (app, mut window) = open();
    press(&mut window, "d");
    assert_eq!(panes(&window), (vec![0, 1], 1));
    wait_for_prompt(&app, &window, 1);
    window.update(|w, _, cx| {
        w.terminal(1)
            .unwrap()
            .update(cx, |view, cx| view.write_input("exit\r", cx))
    });
    let deadline = std::time::Instant::now() + THREAD_BOUND;
    while panes(&window).0 != [0] {
        assert!(
            std::time::Instant::now() < deadline,
            "the exited pane is still there"
        );
        // The redraw that carries the exit waits on the clock.
        app.advance_clock(std::time::Duration::from_millis(20));
        app.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(panes(&window), (vec![0], 0));
    window.update(|w, window, cx| {
        assert!(w.terminal(0).unwrap().focus_handle(cx).is_focused(window));
    });
}

#[test]
fn typing_and_selecting_still_work_in_a_pane_that_was_not_redrawn() {
    let (app, mut window) = open();
    press(&mut window, "d");
    // Several quiet frames, so the panes are reused from the cache.
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
    window.simulate_input("echo cached-''ok");
    window.simulate_keystroke("enter");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let output = |window: &TestAppWindow<Workspace>| {
        window.read(|workspace, cx| workspace.terminal(1).unwrap().read(cx).recent_output())
    };
    while !String::from_utf8_lossy(&output(&window)).contains("cached-ok") {
        assert!(
            std::time::Instant::now() < deadline,
            "typing never reached pane 1"
        );
        app.run_until_parked();
        app.advance_clock(std::time::Duration::from_millis(50));
        window.draw();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
    // Clicking in pane 0 focuses it, through the cached pane's own mouse handler.
    let area = window.read(|workspace, _| workspace.area.unwrap());
    let in_pane_0 = point(area.left() + px(60.0), area.top() + px(120.0));
    window.simulate_mouse_down(in_pane_0, MouseButton::Left);
    window.simulate_mouse_up(in_pane_0, MouseButton::Left);
    window.draw();
    assert_eq!(panes(&window).1, 0);
}

#[test]
fn a_terminal_of_a_project_with_an_account_starts_with_that_accounts_config_folder() {
    let dir = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("wings-native-account-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let alpha = dir.join("alpha");
    std::fs::create_dir_all(&alpha).unwrap();
    let list = dir.join("spaces.json");
    let spaces = serde_json::json!([
        { "id": alpha, "name": "alpha", "path": alpha, "claudeAccount": "work" },
    ]);
    std::fs::write(&list, serde_json::to_vec(&spaces).unwrap()).unwrap();
    let (app, mut window) = open_config(|config| {
        config.project = alpha.clone();
        config.projects = Some(list.clone());
    });
    window.draw();
    window.simulate_input("echo account-''dir:$CLAUDE_CONFIG_DIR");
    window.simulate_keystroke("enter");
    let expected = format!(
        "account-dir:{}",
        wings_spaces::claude_accounts::dir(Some("work")).display()
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let output =
            window.read(|workspace, cx| workspace.terminal(0).unwrap().read(cx).recent_output());
        if String::from_utf8_lossy(&output).contains(&expected) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the shell never printed {expected}"
        );
        app.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn back_and_forward_return_to_the_tabs_shown_before() {
    use Active::Terminal;
    let (_app, mut window) = open();
    press(&mut window, "t");
    press(&mut window, "1");
    let go = |window: &mut TestAppWindow<Workspace>, key: &str| {
        window.draw();
        window.simulate_keystroke(&if cfg!(target_os = "macos") {
            format!("cmd-alt-{key}")
        } else {
            format!("ctrl-shift-alt-{key}")
        });
        window.read(|w, _| w.active())
    };
    assert_eq!(go(&mut window, "["), Terminal(1));
    assert_eq!(go(&mut window, "["), Terminal(0));
    assert_eq!(go(&mut window, "["), Terminal(0), "nothing further back");
    assert_eq!(go(&mut window, "]"), Terminal(1));
    // A closed tab is skipped.
    press(&mut window, "t");
    press(&mut window, "1");
    window.draw();
    window.update(|w, window, cx| w.close_tab_of(Terminal(2), window, cx));
    assert_eq!(go(&mut window, "["), Terminal(1));
}

#[test]
fn moving_a_tab_swaps_it_with_its_neighbour_and_issues_stays_last() {
    use Active::{Issues, Terminal};
    let (_app, mut window) = open();
    press(&mut window, "t");
    press(&mut window, "t");
    let dispatch = |window: &mut TestAppWindow<Workspace>, action: Box<dyn gpui::Action>| {
        window.draw();
        window.update(|_, window, cx| window.dispatch_action(action, cx));
    };
    dispatch(&mut window, Box::new(crate::actions::MoveTabLeft));
    assert_eq!(
        state(&window).0,
        vec![Terminal(0), Terminal(2), Terminal(1), Issues]
    );
    dispatch(&mut window, Box::new(crate::actions::MoveTabLeft));
    dispatch(&mut window, Box::new(crate::actions::MoveTabLeft));
    assert_eq!(
        state(&window),
        (
            vec![Terminal(2), Terminal(0), Terminal(1), Issues],
            Terminal(2)
        )
    );
    press(&mut window, "3");
    dispatch(&mut window, Box::new(crate::actions::MoveTabRight));
    assert_eq!(
        state(&window).0,
        vec![Terminal(2), Terminal(0), Terminal(1), Issues]
    );
}

#[test]
fn double_clicking_a_title_renames_the_pane_and_the_tab() {
    let (_app, mut window) = open();
    window.draw();
    let area = window.read(|workspace, _| workspace.area.unwrap());
    let title = point(area.left() + px(40.0), area.top() + px(15.0));
    let rename = |window: &mut TestAppWindow<Workspace>, typed: &str, key: &str| {
        window.simulate_event(MouseDownEvent {
            position: title,
            button: MouseButton::Left,
            modifiers: Modifiers::default(),
            click_count: 2,
            first_mouse: false,
        });
        window.simulate_mouse_up(title, MouseButton::Left);
        window.draw();
        window.simulate_input(typed);
        window.simulate_keystroke(key);
        window.draw();
    };
    let label = |window: &TestAppWindow<Workspace>| {
        window.read(|workspace, cx| workspace.label(0, cx).to_string())
    };
    rename(&mut window, "server", "enter");
    assert_eq!(label(&window), "server");
    rename(&mut window, "ignored", "escape");
    assert_eq!(label(&window), "server");
    window.update(|workspace, window, cx| {
        workspace.start_rename(0, window, cx);
    });
    window.draw();
    window.simulate_keystroke("backspace");
    window.simulate_keystroke("enter");
    assert_eq!(label(&window), "Terminal");
}

fn zoomed(window: &TestAppWindow<Workspace>) -> Option<usize> {
    window.read(|workspace, _| workspace.shown.terminals[0].zoomed)
}

fn zoom(window: &mut TestAppWindow<Workspace>) {
    window.draw();
    window.update(|_, window, cx| window.dispatch_action(Box::new(crate::actions::ZoomPane), cx));
}

#[test]
fn a_zoomed_pane_fills_the_tab_until_a_split_or_another_pane_takes_focus() {
    let (_app, mut window) = open();
    press(&mut window, "d");
    zoom(&mut window);
    assert_eq!(zoomed(&window), Some(1));
    // Nothing beside it on screen, so focus stays.
    press(&mut window, "alt-left");
    assert_eq!((panes(&window).1, zoomed(&window)), (1, Some(1)));
    zoom(&mut window);
    assert_eq!(zoomed(&window), None);

    zoom(&mut window);
    press(&mut window, "alt-left");
    assert_eq!(panes(&window).1, 1);
    window.update(|workspace, window, cx| workspace.focus_pane(0, window, cx));
    assert_eq!((panes(&window).1, zoomed(&window)), (0, None));

    zoom(&mut window);
    assert_eq!(zoomed(&window), Some(0));
    press(&mut window, "d");
    assert_eq!(
        (panes(&window), zoomed(&window)),
        ((vec![0, 2, 1], 2), None)
    );
}

#[test]
fn dragging_a_divider_resizes_the_split_within_its_limits() {
    let (_app, mut window) = open();
    press(&mut window, "d");
    window.draw();
    let area = window.read(|workspace, _| workspace.area.unwrap());
    let y = area.top() + area.size.height / 2.0;
    let x = |fraction: f32| area.left() + area.size.width * fraction;
    let ratio = |window: &TestAppWindow<Workspace>| {
        window.read(|workspace, _| match &workspace.shown.terminals[0].layout {
            Layout::Split { ratio, .. } => *ratio,
            Layout::Pane(_) => panic!("a split"),
        })
    };
    let drag = |window: &mut TestAppWindow<Workspace>, to: f32| {
        let on_divider = point(x(ratio(window)) + px(SEAM / 2.0), y);
        window.simulate_mouse_down(on_divider, MouseButton::Left);
        window.simulate_event(MouseMoveEvent {
            position: point(x(to), y),
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        });
        window.simulate_mouse_up(point(x(to), y), MouseButton::Left);
        window.draw();
    };
    drag(&mut window, 0.3);
    assert!((ratio(&window) - 0.3).abs() < 0.01, "{}", ratio(&window));
    drag(&mut window, 0.02);
    assert_eq!(ratio(&window), 0.15);
}

fn wait_for_cwd(app: &TestApp, window: &TestAppWindow<Workspace>, pane: usize) {
    let tmp = std::path::Path::new("/tmp").canonicalize().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let cwd = window.read(|workspace, cx| workspace.terminal(pane)?.read(cx).cwd());
        if cwd.and_then(|cwd| cwd.canonicalize().ok()).as_ref() == Some(&tmp) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "pane {pane} never reached /tmp"
        );
        app.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn wait_for_output(app: &TestApp, window: &TestAppWindow<Workspace>, pane: usize) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let output =
            window.read(|workspace, cx| workspace.terminal(pane).unwrap().read(cx).recent_output());
        if String::from_utf8_lossy(&output).contains("history-marker") {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "pane {pane} never showed the marker"
        );
        app.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn tabs_splits_and_focus_come_back_after_a_relaunch() {
    use Active::{Issues, Terminal};
    let dir = std::env::temp_dir().join(format!("wings-native-restore-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("workspace.json");
    {
        let (app, mut window) = open_with(Some(file.clone()));
        press(&mut window, "d");
        press(&mut window, "alt-left");
        press(&mut window, "t");
        press(&mut window, "1");
        assert_eq!(panes(&window), (vec![0, 1], 0));
        window.draw();
        window.simulate_input("cd /tmp; echo history-''marker");
        window.simulate_keystroke("enter");
        wait_for_cwd(&app, &window, 0);
        wait_for_output(&app, &window, 0);
        // Any change saves, and it reads each shell's folder as it does.
        press(&mut window, "1");
        // What quitting does after that.
        window.read(|workspace, cx| workspace.save_histories(cx));
    }
    let (app, window) = open_with(Some(file.clone()));
    wait_for_cwd(&app, &window, 0);
    // Replayed before the new shell prints anything.
    wait_for_output(&app, &window, 0);
    assert_eq!(
        state(&window),
        (vec![Terminal(0), Terminal(1), Issues], Terminal(0))
    );
    assert_eq!(panes(&window), (vec![0, 1], 0));
    window.read(|workspace, _| {
        assert!(matches!(
            workspace.shown.terminals[0].layout,
            Layout::Split { dir: Dir::Row, .. }
        ));
        assert_eq!(workspace.panes(1), Some((vec![2], 2)));
    });
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn font_size_steps_within_the_desktop_range_and_comes_back_after_a_relaunch() {
    let dir = std::env::temp_dir().join(format!("wings-native-font-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("workspace.json");
    let size = |window: &TestAppWindow<Workspace>| window.read(|_, cx| font_size(cx));
    // With Option: the terminals' font, not the window's zoom.
    {
        let (_app, mut window) = open_with(Some(file.clone()));
        assert_eq!(size(&window), 13.0);
        press(&mut window, "alt-=");
        assert_eq!(size(&window), 14.0);
        assert_eq!(crate::ui::zoom::level(), 1.0, "the window keeps its zoom");
        for _ in 0..10 {
            press(&mut window, "alt--");
        }
        assert_eq!(size(&window), 9.0);
        press(&mut window, "alt-0");
        assert_eq!(size(&window), 13.0);
        for _ in 0..20 {
            press(&mut window, "alt-=");
        }
        assert_eq!(size(&window), 24.0);
        press(&mut window, "alt-0");
        press(&mut window, "alt-=");
        press(&mut window, "alt-=");
        assert_eq!(crate::ui::zoom::level(), 1.0);
    }
    let (_app, window) = open_with(Some(file));
    assert_eq!(size(&window), 15.0);
    std::fs::remove_dir_all(dir).unwrap();
}

/// The browser's keys zoom the whole window through its levels and leave the terminals' font as it is; the zoom is said
/// for a moment, and comes back after a relaunch.
#[test]
fn the_zoom_keys_zoom_the_whole_window_say_it_and_it_comes_back_after_a_relaunch() {
    use crate::ui::zoom::level;
    let dir = std::env::temp_dir().join(format!("wings-native-zoom-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("workspace.json");
    let toast = |window: &TestAppWindow<Workspace>| window.read(|w, _| w.exits.toasts.zoom_shown());
    {
        let (app, mut window) = open_with(Some(file.clone()));
        let font = window.read(|_, cx| font_size(cx));
        assert_eq!(level(), 1.0);
        press(&mut window, "=");
        assert_eq!(level(), 1.1);
        assert_eq!(toast(&window), Some(110));
        press(&mut window, "+");
        assert_eq!(level(), 1.25);
        press(&mut window, "-");
        press(&mut window, "-");
        press(&mut window, "-");
        assert_eq!(level(), 0.9);
        assert_eq!(toast(&window), Some(90), "one toast, its number changing");
        press(&mut window, "0");
        assert_eq!(level(), 1.0);
        for _ in 0..12 {
            press(&mut window, "=");
        }
        assert_eq!(level(), 2.0, "never above 200%");
        assert_eq!(window.read(|_, cx| font_size(cx)), font, "the terminals' font is their own");
        app.advance_clock(std::time::Duration::from_secs(2));
        app.run_until_parked();
        assert_eq!(toast(&window), None, "the toast goes away");
        press(&mut window, "-");
        press(&mut window, "-");
        assert_eq!(level(), 1.5);
    }
    crate::ui::zoom::start_at(1.0);
    let (_app, _window) = open_with(Some(file.clone()));
    assert_eq!(level(), 1.5, "the zoom it was left at");
    assert_eq!(crate::saved::load_settings(&file).zoom, Some(1.5));
    std::fs::remove_dir_all(dir).unwrap();
}

pub(super) fn state(window: &TestAppWindow<Workspace>) -> (Vec<Active>, Active) {
    window.read(|workspace, _| (workspace.tabs(), workspace.active()))
}

#[test]
fn tab_shortcuts_open_cycle_jump_and_close_like_the_desktop() {
    use Active::{Issues, Terminal};
    let (_app, mut window) = open();
    assert_eq!(state(&window), (vec![Terminal(0), Issues], Terminal(0)));
    press(&mut window, "t");
    assert_eq!(
        state(&window),
        (vec![Terminal(0), Terminal(1), Issues], Terminal(1))
    );
    press(&mut window, "]");
    assert_eq!(state(&window).1, Issues);
    press(&mut window, "]");
    assert_eq!(state(&window).1, Terminal(0));
    press(&mut window, "[");
    assert_eq!(state(&window).1, Issues);
    press(&mut window, "2");
    assert_eq!(state(&window).1, Terminal(1));
    press(&mut window, "9");
    assert_eq!(state(&window).1, Terminal(1));
    window.read(|workspace, cx| assert_eq!(workspace.label(1, cx), "Terminal"));

    press(&mut window, "w");
    assert_eq!(state(&window), (vec![Terminal(0), Issues], Terminal(0)));
    press(&mut window, "w");
    assert_eq!(state(&window), (vec![Issues], Issues));
    // Issues closes too, and a terminal takes over the empty strip.
    press(&mut window, "w");
    assert_eq!(state(&window), (vec![Terminal(2)], Terminal(2)));
    press(&mut window, "t");
    assert_eq!(
        state(&window),
        (vec![Terminal(2), Terminal(3)], Terminal(3))
    );
}

#[test]
fn a_closed_issues_tab_stays_closed_after_a_relaunch_and_opening_issues_brings_it_back() {
    use Active::{Issues, Terminal};
    let dir = std::env::temp_dir().join(format!("wings-native-issues-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("workspace.json");
    {
        let (_app, mut window) = open_with(Some(file.clone()));
        window.update(|w, window, cx| w.show(Issues, window, cx));
        press(&mut window, "w");
        assert_eq!(state(&window), (vec![Terminal(0)], Terminal(0)));
    }
    let (_app, mut window) = open_with(Some(file));
    assert!(!state(&window).0.contains(&Issues));
    press(&mut window, "k");
    window.simulate_input("Issues");
    window.simulate_keystroke("enter");
    assert_eq!(state(&window).0.last(), Some(&Issues));
    std::fs::remove_dir_all(dir).unwrap();
}

fn assert_active_tab_is_visible(window: &mut TestAppWindow<Workspace>) {
    window.draw();
    window.read(|workspace, _| {
        let index = workspace
            .tabs()
            .iter()
            .position(|tab| *tab == workspace.active())
            .unwrap();
        let tab = workspace.tab_scroll.bounds_for_item(index).unwrap();
        let strip = workspace.tab_scroll.bounds();
        let offset = workspace.tab_scroll.offset();
        assert!(tab.left() + offset.x >= strip.left());
        assert!(tab.right() + offset.x <= strip.right());
    });
}

#[test]
fn overflowing_tabs_keep_the_selected_tab_in_the_visible_strip() {
    for width in [640.0, 1000.0] {
        let (_app, mut window) = open_sized(Some(size(px(width), px(640.0))), |_| {});
        for _ in 0..8 {
            press(&mut window, "t");
        }
        assert_active_tab_is_visible(&mut window);

        press(&mut window, "]");
        assert_active_tab_is_visible(&mut window);

        if width > 640.0 {
            window.simulate_resize(size(px(640.0), px(640.0)));
            assert_active_tab_is_visible(&mut window);
        }

        press(&mut window, "]");
        assert_active_tab_is_visible(&mut window);

        press(&mut window, "[");
        assert_active_tab_is_visible(&mut window);
    }
}

#[test]
fn an_unrelated_redraw_does_not_reset_the_tab_strip_scroll_position() {
    let (_app, mut window) = open_sized(Some(size(px(640.0), px(640.0))), |_| {});
    for _ in 0..8 {
        press(&mut window, "t");
    }
    assert_active_tab_is_visible(&mut window);

    window.update(|workspace, _, cx| {
        workspace.tab_scroll.set_offset(point(px(0.0), px(0.0)));
        cx.notify();
    });
    window.draw();

    window.read(|workspace, _| assert_eq!(workspace.tab_scroll.offset().x, px(0.0)));
}

/// Presses at `from` and moves the pointer to `to` in `steps`, drawing after each, as a hand does: how long each of
/// those frames took to draw.
pub(super) fn drag_to(
    window: &mut TestAppWindow<Workspace>,
    from: gpui::Point<gpui::Pixels>,
    to: gpui::Point<gpui::Pixels>,
    steps: usize,
) -> Vec<std::time::Duration> {
    window.simulate_mouse_down(from, MouseButton::Left);
    window.draw();
    moves(window, from, to, steps)
}

/// The pointer moved from `from` to `to` with the button down, in `steps`, drawing after each.
pub(super) fn moves(
    window: &mut TestAppWindow<Workspace>,
    from: gpui::Point<gpui::Pixels>,
    to: gpui::Point<gpui::Pixels>,
    steps: usize,
) -> Vec<std::time::Duration> {
    (1..=steps)
        .map(|step| {
            let t = step as f32 / steps as f32;
            window.simulate_event(MouseMoveEvent {
                position: point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t),
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::default(),
            });
            let start = std::time::Instant::now();
            window.draw();
            start.elapsed()
        })
        .collect()
}

pub(super) fn release(window: &mut TestAppWindow<Workspace>, at: gpui::Point<gpui::Pixels>) {
    window.simulate_mouse_up(at, MouseButton::Left);
    window.draw();
}

/// The middle of `tab` where it was last drawn.
/// A point 20 in from the tab's left edge: tabs are as wide as their names, so their centres don't line up as they swap.
fn tab_at(tab: Active) -> gpui::Point<gpui::Pixels> {
    let bounds = crate::ui::spot_at(&format!("tab:{tab:?}")).unwrap_or_else(|| panic!("{tab:?} wasn't drawn"));
    gpui::point(bounds.origin.x + px(20.0), bounds.center().y)
}

/// Lets the tabs just opened finish coming into the strip, so they are where a drag finds them.
fn tabs_in(app: &TestApp, window: &mut TestAppWindow<Workspace>) {
    app.advance_clock(std::time::Duration::from_millis(500));
    app.run_until_parked();
    window.update(|_, window, cx| {
        window.simulate_next_frame(cx);
    });
    app.run_until_parked();
    window.draw();
}

/// The desktop's `dragTab`: a tab follows the pointer, the others of its kind make room as it passes their middles, and
/// the order is written once, when it is let go, without selecting the tab. Each frame of the drag draws the title bar
/// alone. A terminal goes no further than the last terminal, as Move Tab Right: Issues stays last.
#[test]
fn dragging_a_tab_past_others_moves_it_there_and_saves_the_order_once_it_is_let_go() {
    use Active::{Issues, Terminal};
    let dir = std::env::temp_dir().join(format!("wings-native-tab-drag-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("workspace.json");
    // The tab split in two, which is how it is known after a relaunch.
    let split_at = |window: &TestAppWindow<Workspace>| {
        window.read(|w, _| {
            w.shown.terminals
                .iter()
                .position(|tab| tab.layout.panes().len() == 2)
        })
    };
    {
        let (app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |config| {
            config.state = Some(file.clone())
        });
        press(&mut window, "d");
        press(&mut window, "t");
        press(&mut window, "t");
        window.draw();
        tabs_in(&app, &mut window);
        assert_eq!(split_at(&window), Some(0));
        let before = std::fs::read(&file).unwrap();
        let drawn = |window: &TestAppWindow<Workspace>| {
            window.read(|w, cx| {
                let parts = w.parts.as_ref().expect("the pieces");
                (
                    parts.main.read(cx).drawn,
                    parts.title_bar.read(cx).drawn,
                    parts.sidebar.read(cx).drawn,
                )
            })
        };
        let (first, second, third, issues) = (
            tab_at(Terminal(0)),
            tab_at(Terminal(1)),
            tab_at(Terminal(2)),
            tab_at(Issues),
        );
        // Where a tab sits right after `tab`: the tabs are as wide as their names, the split one wider.
        let after = |tab: Active| {
            let bounds = crate::ui::spot_at(&format!("tab:{tab:?}")).unwrap();
            let gap = third.x - second.x - crate::ui::spot_at("tab:Terminal(1)").unwrap().size.width;
            point(bounds.origin.x + bounds.size.width + gap + px(20.0), bounds.center().y)
        };
        // Pressing draws the window again, as any click does.
        window.simulate_mouse_down(first, MouseButton::Left);
        window.draw();
        let (main, title_bar, sidebar) = drawn(&window);

        // Past the second's middle, not yet the third's: it takes the second's place and the second makes room.
        let mid = point(second.x + px(4.0), first.y);
        let frames = moves(&mut window, first, mid, 12);
        assert!(
            (tab_at(Terminal(0)).x - mid.x).abs() < px(0.5),
            "it follows the pointer: {:?} vs {mid:?}",
            tab_at(Terminal(0))
        );
        rest(&app, &mut window);
        assert_eq!(
            tab_at(Terminal(1)),
            first,
            "the second moved into its place"
        );
        assert_eq!(tab_at(Terminal(2)), third);
        assert_eq!(
            std::fs::read(&file).unwrap(),
            before,
            "nothing is written while it moves"
        );
        let (main_after, title_bar_after, sidebar_after) = drawn(&window);
        assert_eq!(
            (main_after, sidebar_after),
            (main, sidebar),
            "the panes and sidebar kept their drawing"
        );
        assert!(
            title_bar_after >= title_bar + 12,
            "the title bar drew each move: {title_bar} to {title_bar_after}"
        );
        let total: std::time::Duration = frames.iter().sum();
        eprintln!(
            "[measure] tab drag: {} frames, {:.2} ms a frame on average, {:.2} ms at most",
            frames.len(),
            total.as_secs_f64() * 1000.0 / frames.len() as f64,
            frames.iter().max().unwrap().as_secs_f64() * 1000.0,
        );

        // On over Issues, which isn't a terminal and stays where it is. Let go there: last of the terminals, written once.
        let far = point(issues.x + px(20.0), first.y);
        moves(&mut window, mid, far, 6);
        rest(&app, &mut window);
        assert_eq!(tab_at(Terminal(2)), after(Terminal(1)));
        assert_eq!(tab_at(Issues), issues);
        assert_eq!(
            state(&window).0,
            vec![Terminal(0), Terminal(1), Terminal(2), Issues],
            "the strip itself waits for the release"
        );
        release(&mut window, far);
        assert_eq!(
            state(&window),
            (
                vec![Terminal(1), Terminal(2), Terminal(0), Issues],
                Terminal(2)
            ),
            "the release selects nothing"
        );
        rest(&app, &mut window);
        assert_eq!(tab_at(Terminal(0)), after(Terminal(2)), "it sits in its new place");
        assert_ne!(std::fs::read(&file).unwrap(), before);
    }
    // The order comes back after a relaunch.
    let (_app, window) = open_with(Some(file));
    assert_eq!(split_at(&window), Some(2));
    std::fs::remove_dir_all(dir).unwrap();
}

/// `trackDrag`'s threshold: a press that moves less than 5px is still a click and selects the tab; one that moves
/// further is a drag, which selects nothing, and Escape puts a dragged tab back with nothing written.
#[test]
fn a_press_that_hardly_moves_still_selects_a_tab_and_escape_puts_a_dragged_one_back() {
    use Active::{Issues, Terminal};
    let dir = std::env::temp_dir().join(format!("wings-native-tab-click-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("workspace.json");
    let (app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |config| {
        config.state = Some(file.clone())
    });
    press(&mut window, "t");
    press(&mut window, "t");
    window.draw();
    tabs_in(&app, &mut window);
    let (first, second, third) = (
        tab_at(Terminal(0)),
        tab_at(Terminal(1)),
        tab_at(Terminal(2)),
    );
    let strip = vec![Terminal(0), Terminal(1), Terminal(2), Issues];

    let nudged = point(first.x + px(4.0), first.y);
    drag_to(&mut window, first, nudged, 2);
    release(&mut window, nudged);
    assert_eq!(state(&window).1, Terminal(0), "a click selects");

    let moved = point(second.x + px(6.0), second.y);
    drag_to(&mut window, second, moved, 3);
    release(&mut window, moved);
    assert_eq!(
        state(&window),
        (strip.clone(), Terminal(0)),
        "a drag selects nothing"
    );
    let before = std::fs::read(&file).unwrap();

    // The first dragged past the third, then Escape: back where it was, and the release after it is no click either.
    let far = point(third.x + px(4.0), first.y);
    drag_to(&mut window, first, far, 10);
    rest(&app, &mut window);
    assert_eq!(tab_at(Terminal(1)), first, "the second made room");
    window.simulate_keystroke("escape");
    window.draw();
    rest(&app, &mut window);
    assert_eq!(tab_at(Terminal(0)), first);
    assert_eq!(tab_at(Terminal(1)), second);
    release(&mut window, far);
    assert_eq!(state(&window), (strip, Terminal(0)));
    assert_eq!(std::fs::read(&file).unwrap(), before, "nothing was written");
    std::fs::remove_dir_all(dir).unwrap();
}

/// In a strip too narrow for its tabs, scrolled to the shown one at its end, a tab dragged onto its neighbour's place on
/// screen takes it, and the strip stays scrolled where it was.
#[test]
fn a_tab_dragged_in_a_scrolled_strip_moves_among_the_tabs_on_screen() {
    use Active::Terminal;
    let (app, mut window) = open_sized(Some(size(px(640.0), px(640.0))), |_| {});
    for _ in 0..8 {
        press(&mut window, "t");
    }
    assert_active_tab_is_visible(&mut window);
    let (offset, strip) = window.read(|w, _| (w.tab_scroll.offset().x, w.tab_scroll.bounds()));
    assert!(offset < px(0.0), "the strip is scrolled: {offset:?}");
    let (last, neighbour) = (tab_at(Terminal(8)), tab_at(Terminal(7)));
    assert!(
        strip.contains(&last) && strip.contains(&neighbour),
        "both are on screen"
    );

    let to = point(neighbour.x - px(4.0), last.y);
    drag_to(&mut window, last, to, 10);
    assert!(
        (tab_at(Terminal(8)).x - to.x).abs() < px(0.5),
        "it follows the pointer"
    );
    rest(&app, &mut window);
    assert_eq!(tab_at(Terminal(7)).x, last.x, "its neighbour made room");
    release(&mut window, to);
    assert_eq!(
        state(&window).0[6..9],
        [Terminal(6), Terminal(8), Terminal(7)]
    );
    assert_eq!(
        window.read(|w, _| w.tab_scroll.offset().x),
        offset,
        "the strip didn't scroll"
    );
    assert_active_tab_is_visible(&mut window);
}

#[test]
fn a_claude_in_a_pane_shows_its_name_and_state_on_the_pane_tab_and_project() {
    use crate::agents::AgentState;
    let dir = std::env::temp_dir().join(format!("wings-native-agents-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let claude_dir = dir.join("claude");
    std::fs::create_dir_all(claude_dir.join("sessions")).unwrap();
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    let fake = dir.join("bin/claude");
    std::os::unix::fs::symlink("/bin/sleep", &fake).unwrap();
    let (app, mut window) = open_config(|config| config.agents = Some(claude_dir.clone()));
    window.draw();
    // A shell at its prompt is named after its folder.
    wait_for(
        &app,
        &window,
        |w| w.pane_info.get(&0).is_some_and(|info| info.cwd.is_some()),
        "the shell was never detected",
    );
    window.read(|w, cx| {
        let cwd = w.pane_info[&0].cwd.clone().unwrap();
        assert_eq!(w.pane_title(0, cx), std::path::Path::new(&cwd).file_name().unwrap().to_str().unwrap());
    });

    wait_for_prompt(&app, &window, 0);
    type_until(
        &app,
        &mut window,
        &format!("exec '{}' 300", fake.display()),
        |w| w.agents.contains_key(&0),
        "the agent was never detected",
    );
    let pid = window.read(|w, _| w.agents[&0].pid);
    std::fs::write(
        claude_dir.join(format!("sessions/{pid}.json")),
        r#"{"status":"waiting","name":"fix the tabs"}"#,
    )
    .unwrap();
    wait_for(
        &app,
        &window,
        |w| w.agents[&0].state == AgentState::Blocked,
        "the session's state never showed",
    );
    window.read(|w, cx| {
        assert_eq!(w.pane_title(0, cx), "fix the tabs");
        assert_eq!(w.tab_state(0), Some(AgentState::Blocked));
        assert_eq!(w.project_agents(&w.config.project), [AgentState::Blocked]);
    });
    window.draw();
    let _ = std::process::Command::new("kill")
        .arg(pid.to_string())
        .status();
    std::fs::remove_dir_all(dir).unwrap();
}

/// How long a test waits for work that runs on a thread or in a process of its own (a plugin page's thread, a shell, the
/// agent scan). The suite runs every test at once, beside whatever else the machine builds, so such work can go a long
/// while unscheduled; 10 s failed `wait_for_page` and the transcript test's waits now and then, and both passed alone.
/// It is a ceiling: a wait ends the moment its work is done, and work that never comes still fails after this.
pub(super) const THREAD_BOUND: std::time::Duration = std::time::Duration::from_secs(60);

/// Runs the app until `done`, while real processes and the detection clock move on.
pub(super) fn wait_for(
    app: &TestApp,
    window: &TestAppWindow<Workspace>,
    done: impl Fn(&Workspace) -> bool,
    what: &str,
) {
    let deadline = std::time::Instant::now() + THREAD_BOUND;
    while !window.read(|workspace, _| done(workspace)) {
        assert!(
            std::time::Instant::now() < deadline,
            "{what}; pane 0 shows {:?}, its process {:?}",
            window.read(|w, cx| w.terminal(0).map(|t| String::from_utf8_lossy(&t.read(cx).recent_output()).into_owned())),
            window.read(|w, _| w.pane_info.get(&0).map(|info| info.command.clone())),
        );
        app.run_until_parked();
        app.advance_clock(crate::agents::EVERY);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Types `line` and Enter into the focused pane until `done`. A shell under load redraws its line over what is typed
/// meanwhile (starship, zle highlighting), and a line it cut or never finished is not run: the test showed `exec … 3`
/// with no Enter for the whole wait. So every few seconds with no result the line is cleared (Ctrl-U) and typed again;
/// a line that did run replaced the shell, and its program ignores the second one.
pub(super) fn type_until(
    app: &TestApp,
    window: &mut TestAppWindow<Workspace>,
    line: &str,
    done: impl Fn(&Workspace) -> bool,
    what: &str,
) {
    let retry = std::time::Duration::from_secs(8);
    let mut typed = None::<std::time::Instant>;
    let deadline = std::time::Instant::now() + THREAD_BOUND;
    while !window.read(|workspace, _| done(workspace)) {
        assert!(std::time::Instant::now() < deadline, "{what}");
        if typed.is_none_or(|at| at.elapsed() >= retry) {
            window.simulate_keystroke("ctrl-u");
            window.simulate_input(line);
            window.simulate_keystroke("enter");
            typed = Some(std::time::Instant::now());
        }
        app.run_until_parked();
        app.advance_clock(crate::agents::EVERY);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Waits until the shell in pane `pane` has drawn its prompt and gone quiet, so what a test types next reaches the line
/// editor whole. The scan that lists the pane's shell (`pane_info`) is up before the shell reads its input, and a shell
/// with a slow prompt (starship, under a loaded machine) redraws over text typed meanwhile: a command typed then came out
/// cut and mixed with the redraw, and was never run.
pub(super) fn wait_for_prompt(app: &TestApp, window: &TestAppWindow<Workspace>, pane: usize) {
    let output = || window.read(|w, cx| w.terminal(pane).unwrap().read(cx).recent_output());
    let quiet = std::time::Duration::from_secs(1);
    let deadline = std::time::Instant::now() + THREAD_BOUND;
    let (mut seen, mut since) = (output(), std::time::Instant::now());
    loop {
        app.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let now = output();
        if now != seen {
            (seen, since) = (now, std::time::Instant::now());
        } else if !seen.is_empty() && since.elapsed() >= quiet {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "the shell never drew its prompt");
    }
}

#[test]
fn the_issues_tab_without_the_plugin_offers_to_open_settings_on_plugins() {
    let (_app, mut window) = open();
    window.update(|w, window, cx| w.show(Active::Issues, window, cx));
    window.draw();
    assert!(window.read(|w, _| w.settings.is_none()));
    let button = crate::ui::spot_at("issues-open-plugins").expect("the panel's button is drawn");
    window.simulate_click(button.center(), gpui::MouseButton::Left);
    assert!(window.read(|w, _| w.settings.as_ref().unwrap().section == settings::Section::Plugins));
}

#[test]
fn settings_open_with_the_shortcut_and_change_every_terminal() {
    use crate::terminal_view::{DEFAULT_FONT_FAMILY, look};
    let (_app, mut window) = open();
    press(&mut window, ",");
    assert!(window.read(|w, _| w.settings.is_some()));

    window.update(|w, _, cx| w.set_shift_return_meta(false, cx));
    assert!(!window.read(|_, cx| look(cx).shift_return_meta));
    window.update(|w, _, cx| {
        w.set_look(
            |look| look.cursor = crate::terminal_view::CursorShape::Beam,
            cx,
        )
    });
    assert_eq!(
        window.read(|_, cx| look(cx).cursor),
        crate::terminal_view::CursorShape::Beam
    );

    let type_family = |window: &mut TestAppWindow<Workspace>, family: &str| {
        window.update(|w, _, cx| {
            let field = w.settings.as_ref().unwrap().family.clone();
            field.update(cx, |field, _| field.text = family.into());
            w.apply_family(cx);
        });
    };
    type_family(&mut window, "No Such Family 4f2a");
    window.read(|w, cx| {
        assert_eq!(look(cx).family, DEFAULT_FONT_FAMILY);
        assert!(w.settings.as_ref().unwrap().family_error.is_some());
    });
    // Headless windows have no fonts installed, so clearing the field stands in for a good name.
    type_family(&mut window, "");
    window.read(|w, cx| {
        assert_eq!(look(cx).family, DEFAULT_FONT_FAMILY);
        assert!(w.settings.as_ref().unwrap().family_error.is_none());
    });

    window.draw();
    window.simulate_keystroke("escape");
    assert!(window.read(|w, _| w.settings.is_none()));
}

/// Opens the fixture page as its entry in the + menu does.
fn open_fixture_page(window: &mut TestAppWindow<Workspace>) {
    window.update(|w, window, cx| {
        assert!(w.open_plugin_view("demo", "fixture", None, window, cx));
    });
}
/// Where the fixture page's button is in that window: 248px of sidebar and the card's 8px gutter and border, then below
/// the 40px title bar, the 36px project bar and the card's border, the page's 44px toolbar and 14px of padding.
const PAGE_BUTTON: (f32, f32) = (248.0 + 9.0 + 22.0, 40.0 + 36.0 + 1.0 + 44.0 + 14.0 + 16.0);

/// A workspace whose desktop data folder holds the fixture plugin, turned on and approved, as the plugin `demo`.
fn open_with_plugin(
    data: &Data,
    state: Option<std::path::PathBuf>,
) -> (TestApp, TestAppWindow<Workspace>) {
    let (app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |config| {
        config.plugins = Some(data.paths());
        config.state = state;
    });
    window.draw();
    (app, window)
}

fn install_demo(data: &Data, enabled: bool) {
    data.install("demo", WINGS_VERSION, true, enabled, Current, "demo-scope");
}

fn page_text(window: &TestAppWindow<Workspace>) -> String {
    window.read(|w, cx| {
        w.shown.plugin_tabs
            .first()
            .map(|tab| tab.page.read(cx).text())
            .unwrap_or_default()
    })
}

/// The page runs on its own thread, so this waits in real time for it to show `text`.
fn wait_for_page(app: &TestApp, window: &mut TestAppWindow<Workspace>, text: &str) {
    let deadline = std::time::Instant::now() + THREAD_BOUND;
    while !page_text(window).contains(text) {
        assert!(
            std::time::Instant::now() < deadline,
            "the page shows {:?}, not {text:?}",
            page_text(window)
        );
        app.run_until_parked();
        window.draw();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn frames(window: &TestAppWindow<Workspace>) -> usize {
    window.read(|w, _| w.plugins[0].host.frames())
}

#[test]
fn a_plugin_page_opens_as_a_tab_works_with_its_main_and_stops_when_its_tab_closes() {
    use Active::{Issues, Plugin, Terminal};
    let data = Data::temp();
    install_demo(&data, true);
    let (app, mut window) = open_with_plugin(&data, None);
    // The plugin's main runs, and of its three views the two with a native page can open as a tab.
    assert_eq!(
        window.read(|w, _| w.plugins.iter().map(|p| p.pages.len()).collect::<Vec<_>>()),
        [2]
    );
    assert_eq!(frames(&window), 1);
    assert_eq!(state(&window), (vec![Terminal(0), Issues], Terminal(0)));

    open_fixture_page(&mut window);
    assert_eq!(
        state(&window),
        (vec![Terminal(0), Plugin(1), Issues], Plugin(1))
    );
    assert_eq!(
        window.read(|w, _| w.shown.plugin_tabs[0].title.to_string()),
        "Fixture"
    );
    wait_for_page(&app, &mut window, "Count: 0");
    assert_eq!(frames(&window), 2);

    // Its button asks main, which saves the count in the desktop's storage under the desktop's scope.
    window.simulate_click(
        point(px(PAGE_BUTTON.0), px(PAGE_BUTTON.1)),
        MouseButton::Left,
    );
    wait_for_page(&app, &mut window, "Count: 1");
    assert_eq!(
        data.saved("demo", "demo-scope", "count"),
        Some(serde_json::json!(1))
    );

    // The same page again shows its tab, and the tab strip cycles through it.
    window.draw();
    open_fixture_page(&mut window);
    assert_eq!(window.read(|w, _| w.shown.plugin_tabs.len()), 1);
    press(&mut window, "]");
    assert_eq!(state(&window).1, Issues);
    press(&mut window, "[");
    assert_eq!(state(&window).1, Plugin(1));

    // Closing the tab drops the page and its frame, and the terminal next to it is shown. Main goes on.
    press(&mut window, "w");
    assert_eq!(state(&window), (vec![Terminal(0), Issues], Terminal(0)));
    window.draw();
    app.run_until_parked();
    assert_eq!(frames(&window), 1);
}

#[test]
fn plugin_pages_come_back_after_a_relaunch_unless_their_plugin_is_off() {
    use Active::{Issues, Plugin, Terminal};
    let dir = std::env::temp_dir().join(format!("wings-native-plugin-tabs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("workspace.json");
    let data = Data::temp();
    install_demo(&data, true);
    {
        let (_app, mut window) = open_with_plugin(&data, Some(file.clone()));
        open_fixture_page(&mut window);
        press(&mut window, "t");
        press(&mut window, "3");
        assert_eq!(
            state(&window),
            (vec![Terminal(0), Terminal(2), Plugin(1), Issues], Plugin(1))
        );
    }
    {
        let (app, mut window) = open_with_plugin(&data, Some(file.clone()));
        assert_eq!(
            state(&window),
            (vec![Terminal(0), Terminal(1), Plugin(2), Issues], Plugin(2))
        );
        wait_for_page(&app, &mut window, "Count: 0");
    }
    // Turned off in the desktop's manager, the page has no tab, and what was shown falls back to Issues.
    install_demo(&data, false);
    let (_app, window) = open_with_plugin(&data, Some(file));
    assert_eq!(
        state(&window),
        (vec![Terminal(0), Terminal(1), Issues], Issues)
    );
    assert!(window.read(|w, _| w.plugins.is_empty()));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn switching_projects_keeps_each_projects_plugin_pages_open() {
    use Active::{Issues, Plugin, Terminal};
    let dir = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("wings-native-plugin-switch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (alpha, beta) = (dir.join("alpha"), dir.join("beta"));
    std::fs::create_dir_all(&alpha).unwrap();
    std::fs::create_dir_all(&beta).unwrap();
    let data = Data::temp();
    install_demo(&data, true);
    let (_app, mut window) = open_config(|config| {
        config.project = alpha.clone();
        config.plugins = Some(data.paths());
    });
    window.update(|w, window, cx| assert!(w.open_plugin_view("demo", "fixture", None, window, cx)));
    assert_eq!(state(&window).1, Plugin(1));

    window.update(|w, window, cx| w.switch_project(beta.clone(), window, cx));
    assert_eq!(state(&window), (vec![Terminal(2), Issues], Terminal(2)));
    // The page of the project that isn't shown keeps running.
    assert_eq!(frames(&window), 2);

    window.update(|w, window, cx| w.switch_project(alpha.clone(), window, cx));
    assert_eq!(
        state(&window),
        (vec![Terminal(0), Plugin(1), Issues], Plugin(1))
    );
    window.update(|w, window, cx| assert!(!w.open_plugin_view("demo", "later", None, window, cx)));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn right_clicking_a_pane_title_opens_its_menu_and_escape_closes_it() {
    let (_app, mut window) = open();
    window.draw();
    let area = window.read(|workspace, _| workspace.area.unwrap());
    window.simulate_event(MouseDownEvent {
        position: point(area.left() + px(40.0), area.top() + px(15.0)),
        button: MouseButton::Right,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    });
    window.draw();
    assert_eq!(
        window.read(|w, _| w.menu.as_ref().map(|menu| menu.target.clone())),
        Some(context_menu::MenuTarget::Pane(0))
    );
    window.simulate_keystroke("escape");
    assert!(window.read(|w, _| w.menu.is_none()));
}

#[test]
fn a_context_menu_s_items_are_picked_with_the_keys() {
    let (_app, mut window) = open();
    window.draw();
    let area = window.read(|workspace, _| workspace.area.unwrap());
    window.simulate_event(MouseDownEvent {
        position: point(area.left() + px(40.0), area.top() + px(15.0)),
        button: MouseButton::Right,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    });
    window.draw();
    // Down goes to Rename; Enter picks it, which closes the menu and opens the pane's name field.
    window.simulate_keystroke("down");
    window.simulate_keystroke("enter");
    assert!(window.read(|w, _| w.menu.is_none()));
    assert!(window.read(|w, _| w.panes.get(&0).is_some_and(|pane| pane.renaming.is_some())));
}

#[test]
fn moving_a_pane_to_another_tab_puts_it_beside_that_tabs_focused_pane() {
    use Active::{Issues, Terminal};
    let (_app, mut window) = open();
    press(&mut window, "d");
    press(&mut window, "t");
    // Pane 1 leaves the first tab for the second, where it sits beside pane 2 and is shown.
    window.update(|w, window, cx| w.move_pane_to(1, Some(1), window, cx));
    assert_eq!(
        state(&window),
        (vec![Terminal(0), Terminal(1), Issues], Terminal(1))
    );
    window.read(|w, _| {
        assert_eq!(w.shown.terminals[0].layout.panes(), [0]);
        assert_eq!(
            (w.shown.terminals[1].layout.panes(), w.shown.terminals[1].focused),
            (vec![2, 1], 1)
        );
    });
    // The last pane of a tab takes the tab with it.
    window.update(|w, window, cx| w.move_pane_to(0, None, window, cx));
    assert_eq!(
        state(&window),
        (vec![Terminal(1), Terminal(2), Issues], Terminal(2))
    );
}

#[test]
fn an_agent_that_comes_to_need_you_or_finishes_goes_to_the_inbox_read_if_you_are_looking_at_it() {
    use crate::agents::{AgentKind, AgentState};
    let (_app, mut window) = open();
    press(&mut window, "d");
    let agent = |pane: usize, state: AgentState| crate::agents::Agent {
        pane_id: pane.to_string(),
        space_id: String::new(),
        pid: 1,
        kind: AgentKind::Claude,
        session_id: None,
        name: None,
        state,
        waiting_for: None,
        args: Vec::new(),
        launcher: None,
        started_at: 0,
        state_since: None,
        direct: true,
        summary: None,
        weak_name: false,
        claude_dir: None,
    };
    window.update(|w, _, _| {
        w.window_active = true;
        let before = HashMap::from([
            (0, agent(0, AgentState::Working)),
            (1, agent(1, AgentState::Working)),
        ]);
        w.agents = HashMap::from([
            (0, agent(0, AgentState::Blocked)),
            (1, agent(1, AgentState::Done)),
        ]);
        w.inbox_agents(&before);
        // Nothing changed this time.
        let before = w.agents.clone();
        w.inbox_agents(&before);
    });
    window.read(|w, _| {
        let events: Vec<_> = w
            .inbox
            .events
            .iter()
            .map(|e| (e.title.to_string(), e.detail.clone(), e.pane, e.read))
            .collect();
        // Newest first; pane 1, which has focus, counts as seen.
        assert_eq!(
            events,
            [
                ("Claude finished".to_string(), String::new(), Some(1), true),
                (
                    "Claude needs you".to_string(),
                    "waiting for input".to_string(),
                    Some(0),
                    false
                ),
            ]
        );
    });
}

#[test]
fn an_agents_row_shows_the_named_account_its_claude_runs_under_and_nothing_for_the_default() {
    use crate::agents::{AgentKind, AgentState, Scan};
    let (_app, mut window) = open();
    let agent = |pane: usize, account: &str| crate::agents::Agent {
        pane_id: pane.to_string(),
        space_id: String::new(),
        pid: 1,
        kind: AgentKind::Claude,
        session_id: None,
        name: None,
        state: AgentState::Working,
        waiting_for: None,
        args: Vec::new(),
        launcher: None,
        started_at: 0,
        state_since: None,
        direct: true,
        summary: None,
        weak_name: false,
        claude_dir: Some(account.into()),
    };
    window.update(|w, _, cx| {
        w.config.agents = Some("/u/.claude".into());
        let agents = vec![agent(0, "/u/.claude"), agent(1, "/u/.claude-work")];
        w.apply(
            Scan {
                agents,
                panes: HashMap::new(),
            },
            cx,
        );
        assert_eq!(
            w.agent_accounts,
            HashMap::from([(1, SharedString::from("work"))])
        );
    });
}

/// An agent's row is one line: what it just did is in its tooltip and label, not a line of its own.
#[test]
fn an_agents_row_is_one_line_and_leaves_its_summary_to_its_tooltip() {
    use crate::agents::{AgentKind, AgentState, Scan};
    let (_app, mut window) = open();
    let agent = |pane: usize, summary: Option<&str>| crate::agents::Agent {
        pane_id: pane.to_string(),
        space_id: String::new(),
        pid: 1,
        kind: AgentKind::Claude,
        session_id: None,
        name: None,
        state: AgentState::Done,
        waiting_for: None,
        args: Vec::new(),
        launcher: None,
        started_at: 0,
        state_since: None,
        direct: true,
        summary: summary.map(String::from),
        weak_name: false,
        claude_dir: None,
    };
    window.update(|w, _, cx| {
        let agents = vec![agent(0, Some("Fixed the login redirect")), agent(1, None)];
        w.apply(
            Scan {
                agents,
                panes: HashMap::new(),
            },
            cx,
        );
    });
    window.draw();
    assert!(crate::ui::spot_at("agent-row:0").is_some() && crate::ui::spot_at("agent-row:1").is_some());
    assert!(crate::ui::spot_at("agent-summary:0").is_none(), "the summary is in the row's tooltip, not a line of its own");
}

/// An agent run in one of the sidebar's one-off terminals shows in the Agents list too: the terminal is probed like a
/// pane, and its agent gets a row of its own.
#[cfg(unix)]
#[test]
fn an_agent_in_a_one_off_terminal_shows_in_the_agents_list() {
    use crate::agents::{AgentKind, AgentState, Scan};
    let (_app, mut window) = open();
    window.update(|w, window, cx| w.open_loose(super::quick::Place::Full, window, cx));
    let (probes, focused) = window.update(|w, _, cx| {
        w.window_active = true;
        w.probes(cx)
    });
    let probe = probes.iter().find(|probe| probe.pane_id == "loose-0").expect("the one-off terminal is probed");
    assert_eq!(probe.space_id, crate::terminal_server::LOOSE);
    assert!(probe.shell_pid.is_some());
    assert_eq!(focused.as_deref(), Some("loose-0"), "the one on screen is the one you're looking at");
    window.update(|w, _, cx| {
        let agent = crate::agents::Agent {
            pane_id: "loose-0".into(),
            space_id: crate::terminal_server::LOOSE.into(),
            pid: 1,
            kind: AgentKind::Claude,
            session_id: None,
            name: None,
            state: AgentState::Working,
            waiting_for: None,
            args: Vec::new(),
            launcher: None,
            started_at: 0,
            state_since: None,
            direct: true,
            summary: Some("Reading the logs".into()),
            weak_name: false,
            claude_dir: None,
        };
        w.apply(Scan { agents: vec![agent], panes: HashMap::new() }, cx);
        assert!(w.agents.is_empty(), "no pane of a project runs it");
        assert_eq!(w.loose_agents.keys().copied().collect::<Vec<_>>(), [0]);
    });
    window.draw();
    assert!(crate::ui::spot_at(&format!("agent-row:{}", usize::MAX)).is_some(), "its row is in the Agents list");
}

#[test]
fn a_new_notification_plays_the_chosen_sound_as_settings_say_and_once_per_burst() {
    use super::sound::{PLAYED, SoundId};
    use crate::agents::{AgentKind, AgentState};
    let played = || PLAYED.with(|played| std::mem::take(&mut *played.borrow_mut()));
    let (_app, mut window) = open();
    press(&mut window, "d");
    let agent = |pane: usize, state: AgentState| crate::agents::Agent {
        pane_id: pane.to_string(),
        space_id: String::new(),
        pid: 1,
        kind: AgentKind::Claude,
        session_id: None,
        name: None,
        state,
        waiting_for: None,
        args: Vec::new(),
        launcher: None,
        started_at: 0,
        state_since: None,
        direct: true,
        summary: None,
        weak_name: false,
        claude_dir: None,
    };
    // Pane 1 has focus; pane 0 isn't the one you're looking at.
    let change = |w: &mut Workspace, pane: usize, from: AgentState, to: AgentState| {
        let before = HashMap::from([(pane, agent(pane, from))]);
        w.agents = HashMap::from([(pane, agent(pane, to))]);
        w.inbox_agents(&before);
    };
    window.update(|w, _, _| {
        w.window_active = true;
        played();
        w.prefs.notify_sound.sound = SoundId::Drop;

        w.prefs.notify_sound.enabled = false;
        change(w, 0, AgentState::Working, AgentState::Blocked);
        assert_eq!(played(), [], "sound off");

        w.prefs.notify_sound.enabled = true;
        w.prefs.notify_sound.watching = false;
        change(w, 1, AgentState::Working, AgentState::Done);
        assert_eq!(played(), [], "the pane on screen, with that turned off");

        change(w, 0, AgentState::Blocked, AgentState::Done);
        assert_eq!(played(), [SoundId::Drop]);

        // Within a second of the last one, a plugin's notification shares that sound.
        w.inbox_plugin(crate::page::plugin::Notification {
            plugin: "ci".into(),
            name: "Build bot".into(),
            title: "Build passed".into(),
            body: String::new(),
            project: None,
            buttons: Vec::new(),
            tab: None,
        });
        assert_eq!(played(), []);
        assert_eq!(w.inbox.events.len(), 4);
    });
}

/// The agent you're looking at ends its turn idle, not done, and that sounds too, as `watching` says.
#[test]
fn the_turn_of_the_agent_you_are_looking_at_ending_plays_the_sound() {
    use super::sound::{PLAYED, SoundId};
    use crate::agents::{AgentKind, AgentState};
    let played = || PLAYED.with(|played| std::mem::take(&mut *played.borrow_mut()));
    let (_app, mut window) = open();
    let agent = |state: AgentState| crate::agents::Agent {
        pane_id: "0".into(),
        space_id: String::new(),
        pid: 1,
        kind: AgentKind::Claude,
        session_id: None,
        name: None,
        state,
        waiting_for: None,
        args: Vec::new(),
        launcher: None,
        started_at: 0,
        state_since: None,
        direct: true,
        summary: None,
        weak_name: false,
        claude_dir: None,
    };
    let change = |w: &mut Workspace, from: AgentState, to: AgentState| {
        let before = HashMap::from([(0, agent(from))]);
        w.agents = HashMap::from([(0, agent(to))]);
        w.inbox_agents(&before);
    };
    window.update(|w, _, _| {
        w.window_active = true;
        w.prefs.notify_sound.sound = SoundId::Drop;
        played();
        w.prefs.notify_sound.watching = false;
        change(w, AgentState::Working, AgentState::Idle);
        assert_eq!(played(), [], "the agent on screen, with that turned off");
        w.prefs.notify_sound.watching = true;
        change(w, AgentState::Idle, AgentState::Working);
        assert_eq!(played(), [], "a turn that starts");
        change(w, AgentState::Working, AgentState::Idle);
        assert_eq!(played(), [SoundId::Drop]);
        assert!(w.inbox.events.is_empty(), "you saw it end: nothing to read");
    });
}

/// An agent whose background commands end, each starting a turn of its own, finishes again and again: it sounds once
/// until you open the list (or look at it), and keeps one row.
#[test]
fn an_agent_that_finishes_again_before_you_look_sounds_once() {
    use super::sound::{PLAYED, SoundId};
    use crate::agents::{AgentKind, AgentState};
    let played = || PLAYED.with(|played| std::mem::take(&mut *played.borrow_mut()));
    let (_app, mut window) = open();
    // Pane 1 has focus; pane 0 isn't the one you're looking at.
    press(&mut window, "d");
    let agent = |state: AgentState| crate::agents::Agent {
        pane_id: "0".into(),
        space_id: String::new(),
        pid: 1,
        kind: AgentKind::Claude,
        session_id: None,
        name: None,
        state,
        waiting_for: None,
        args: Vec::new(),
        launcher: None,
        started_at: 0,
        state_since: None,
        direct: true,
        summary: None,
        weak_name: false,
        claude_dir: None,
    };
    let turn = |w: &mut Workspace| {
        for (from, to) in [(AgentState::Done, AgentState::Working), (AgentState::Working, AgentState::Done)] {
            let before = HashMap::from([(0, agent(from))]);
            w.agents = HashMap::from([(0, agent(to))]);
            w.inbox_agents(&before);
        }
    };
    window.update(|w, _, _| {
        w.window_active = true;
        w.prefs.notify_sound.sound = SoundId::Drop;
        played();
        turn(w);
        assert_eq!(played(), [SoundId::Drop]);
    });
    // Past the second in which notifications share one sound.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    window.update(|w, _, cx| {
        turn(w);
        turn(w);
        assert_eq!(played(), [], "it finished again before you looked");
        assert_eq!(w.inbox.events.len(), 1);
        w.open_inbox(cx);
        turn(w);
        assert_eq!(played(), [SoundId::Drop], "after you opened the list");
    });
}

/// Clear is not final: Undo brings the notifications back under the ones that came since, and closing the list drops them.
#[test]
fn clearing_the_inbox_can_be_undone_until_the_list_closes() {
    let (_app, mut window) = open_sized(None, |_| {});
    window.update(|w, _, cx| {
        w.sample_inbox(cx);
        let titles = |w: &Workspace| w.inbox.events.iter().map(|e| e.title.to_string()).collect::<Vec<_>>();
        let before = titles(w);
        assert!(before.len() >= 3);
        w.open_inbox(cx);
        w.clear_inbox(cx);
        assert!(w.inbox.events.is_empty());
        w.undo_clear_inbox(cx);
        assert_eq!(titles(w), before);
        w.clear_inbox(cx);
        w.close_inbox(cx);
        w.undo_clear_inbox(cx);
        assert!(w.inbox.events.is_empty(), "closing the list makes Clear final");
    });
}

/// Fourteen tabs don't fit in 1000 points: they scroll, and the + button after them stays in the window.
#[test]
fn five_tabs_fit_a_1000_point_window_without_scrolling() {
    let (_app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |_| {});
    for _ in 0..3 {
        press(&mut window, "t");
    }
    window.draw();
    window.read(|workspace, _| {
        assert_eq!(workspace.tabs().len(), 5);
        assert_eq!(workspace.tab_scroll.max_offset().x, px(0.0), "the first tab was cut off at the strip's start");
    });
}

/// Tabs run on past the strip's ends: a shade says so at the end with more, and not at the other.
#[test]
fn a_cut_tab_strip_is_shaded_where_tabs_run_on() {
    let (_app, mut window) = open_sized(Some(size(px(640.0), px(640.0))), |_| {});
    for _ in 0..8 {
        press(&mut window, "t");
    }
    window.draw();
    let scrolled_to = |window: &mut TestAppWindow<Workspace>, end: bool| {
        crate::ui::forget_spots();
        window.update(|w, _, cx| {
            let to = if end { -w.tab_scroll.max_offset().x } else { px(0.0) };
            w.tab_scroll.set_offset(point(to, px(0.0)));
            cx.notify_workspace();
        });
        window.draw();
    };
    scrolled_to(&mut window, false);
    assert!(crate::ui::spot_at("tabs-fade-end").is_some(), "more tabs after the last one shown");
    assert!(crate::ui::spot_at("tabs-fade-start").is_none(), "nothing before the first");
    scrolled_to(&mut window, true);
    assert!(crate::ui::spot_at("tabs-fade-start").is_some());
    assert!(crate::ui::spot_at("tabs-fade-end").is_none());
}

/// The split map after a title takes its own room: the tab grows past 100 points by it, so the title isn't cut to a letter.
#[test]
fn a_split_tab_keeps_room_for_its_title() {
    let (_app, mut window) = open_sized(Some(size(px(640.0), px(640.0))), |_| {});
    for _ in 0..5 {
        press(&mut window, "t");
    }
    press(&mut window, "d");
    window.draw();
    let width = window.read(|w, _| {
        let tab = w.tab_scroll.bounds_for_item(w.tabs().iter().position(|tab| *tab == w.active()).unwrap()).unwrap();
        tab.size.width
    });
    assert!(width >= px(122.0), "the tab was {width:?} wide");
}

#[test]
fn a_mouse_wheel_scrolls_overflowing_tabs_sideways() {
    let (app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |_| {});
    for _ in 0..8 {
        press(&mut window, "t");
    }
    window.draw();
    let (strip, before) = window.read(|workspace, _| (workspace.tab_scroll.bounds(), workspace.tab_scroll.offset().x));
    assert!(before < px(0.0), "the last tab is shown, so the strip starts scrolled");
    // A wheel turns in lines, up and down only, unlike a trackpad's sideways pixels.
    window.simulate_event(gpui::ScrollEvent {
        position: strip.center(),
        delta: gpui::ScrollDelta::Lines(point(0.0, 3.0)),
        modifiers: gpui::Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
        source: Default::default(),
    });
    app.run_until_parked();
    window.draw();
    let after = window.read(|workspace, _| workspace.tab_scroll.offset().x);
    assert!(after > before, "the wheel moved the strip back toward its first tab: {before:?} to {after:?}");
}

#[test]
fn overflowing_tabs_scroll_inside_the_window() {
    let (_app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |_| {});
    for _ in 0..14 {
        press(&mut window, "t");
    }
    window.draw();
    window.read(|workspace, _| {
        // The + button and its menu's chevron take 44 points after the strip.
        assert!(workspace.tab_scroll.bounds().right() <= px(1000.0 - 44.0));
    });
}

/// The plugin buttons pinned on the desktop stay pinned in a replacement that moved in before pins were read, and a pin
/// made here is saved in the native app's own file.
#[test]
fn the_desktops_pinned_plugin_buttons_carry_over_and_new_pins_are_saved() {
    let dir = std::env::temp_dir().join(format!("wings-native-pins-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("workspace.json"),
        r#"{"version":1,"pinnedButtons":["cyclops:tracker","tasks:board"]}"#,
    )
    .unwrap();
    let state = dir.join("native-workspace.json");
    let (_app, mut window) = open_with(Some(state.clone()));
    window.read(|w, _| assert_eq!(w.plugin_ui.pinned, ["cyclops:tracker", "tasks:board"]));
    window.update(|w, _, cx| w.toggle_pin("cyclops:tracker", cx));
    window.update(|w, _, cx| w.toggle_pin("disk:map", cx));
    let saved = crate::saved::load_settings(&state);
    assert_eq!(
        saved.pinned_buttons,
        Some(vec!["tasks:board".to_string(), "disk:map".to_string()])
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// The desktop showed the projects in its saved `spaceOrder`, not the list file's order. The replacement takes that
/// order once, and after that keeps its own.
#[test]
fn the_projects_take_the_desktops_order_once() {
    let dir = std::env::temp_dir().join(format!("wings-native-order-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (alpha, beta, gamma) = (dir.join("alpha"), dir.join("beta"), dir.join("gamma"));
    for folder in [&alpha, &beta, &gamma] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let id = |path: &std::path::Path| path.to_string_lossy().into_owned();
    let list = dir.join("spaces.json");
    let spaces = serde_json::json!([
        { "id": id(&alpha), "name": "alpha", "path": alpha },
        { "id": id(&beta), "name": "beta", "path": beta },
        { "id": id(&gamma), "name": "gamma", "path": gamma },
    ]);
    std::fs::write(&list, serde_json::to_vec(&spaces).unwrap()).unwrap();
    std::fs::write(
        dir.join("workspace.json"),
        serde_json::to_vec(
            &serde_json::json!({ "version": 1, "spaceOrder": [id(&gamma), id(&alpha), id(&beta)] }),
        )
        .unwrap(),
    )
    .unwrap();
    let state = dir.join("native-workspace.json");
    let names = |window: &TestAppWindow<Workspace>| {
        window.read(|w, _| {
            w.projects
                .iter()
                .map(|p| p.name.clone())
                .collect::<Vec<_>>()
        })
    };
    {
        let (_app, mut window) = open_config(|config| {
            config.project = alpha.clone();
            config.projects = Some(list.clone());
            config.state = Some(state.clone());
        });
        assert_eq!(names(&window), ["gamma", "alpha", "beta"]);
        // Moved here afterwards: the desktop's order doesn't come back over it.
        window.update(|w, _, cx| {
            w.spaces.move_project(&id(&beta), &id(&gamma));
            w.projects_changed(cx);
            w.save(cx);
        });
    }
    let (_app, window) = open_config(|config| {
        config.project = alpha.clone();
        config.projects = Some(list.clone());
        config.state = Some(state.clone());
    });
    assert_eq!(names(&window), ["beta", "gamma", "alpha"]);
    std::fs::remove_dir_all(dir).unwrap();
}

/// An idle Claude Code agent with a session, started straight from its pane's shell.
fn sleepy_agent(pane: usize) -> crate::agents::Agent {
    crate::agents::Agent {
        pane_id: pane.to_string(),
        space_id: String::new(),
        // No such process, so nothing it started still runs.
        pid: u32::MAX,
        kind: crate::agents::AgentKind::Claude,
        session_id: Some("0aa900ec-ed63-4df5-97c1-eecebeb8ef8d".into()),
        name: None,
        state: crate::agents::AgentState::Idle,
        waiting_for: None,
        args: Vec::new(),
        launcher: None,
        started_at: 0,
        state_since: None,
        direct: true,
        summary: None,
        weak_name: false,
        claude_dir: None,
    }
}

fn written(window: &TestAppWindow<Workspace>, pane: usize) -> Vec<String> {
    window.read(|w, cx| w.terminal(pane).unwrap().read(cx).written().to_vec())
}

/// As on the desktop, an idle agent out of sight is ended with `/exit` once "Sleep after" has passed, stays in the
/// Agents list as sleeping, and resumes its session when its tab is shown again, through the wrapper it started with.
#[test]
fn an_idle_agent_out_of_sight_sleeps_after_the_set_time_and_wakes_when_shown() {
    use crate::agents::Scan;
    let (app, mut window) = open();
    let first = window.read(|w, _| w.shown.terminals[0].id);
    // A second tab on screen, so the first tab's agent is out of sight.
    press(&mut window, "t");
    window.update(|w, _, cx| {
        w.prefs.sleep.minutes = 5;
        w.apply(
            Scan {
                agents: vec![crate::agents::Agent {
                    launcher: Some("claude-rtk".into()),
                    ..sleepy_agent(0)
                }],
                panes: HashMap::new(),
            },
            cx,
        );
    });
    app.advance_clock(std::time::Duration::from_secs(5 * 60 - 1));
    app.run_until_parked();
    assert!(
        !written(&window, 0).contains(&"/exit".to_owned()),
        "not before its time"
    );
    app.advance_clock(std::time::Duration::from_secs(1));
    app.run_until_parked();
    app.advance_clock(std::time::Duration::from_millis(200));
    app.run_until_parked();
    assert_eq!(written(&window, 0), ["/exit", "\r"]);

    // The agent leaves: its session stays, and its row says it sleeps.
    window.update(|w, _, cx| {
        w.apply(
            Scan {
                agents: Vec::new(),
                panes: HashMap::new(),
            },
            cx,
        );
        let now = cx.background_executor().now();
        let rows = w.pending_agents(now);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].phase, super::agent_list::Phase::Sleeping);
    });

    window.update(|w, window, cx| w.show(Active::Terminal(first), window, cx));
    let typed = written(&window, 0);
    assert_eq!(typed.len(), 3, "{typed:?}");
    assert!(
        typed[2].starts_with("claude-rtk --resume 0aa900ec-ed63-4df5-97c1-eecebeb8ef8d"),
        "{typed:?}"
    );
    window.read(|w, _| {
        let pane = &w.panes[&0];
        assert!(!pane.asleep && pane.resuming.is_some());
    });
}

/// An agent you can see is left awake, and so is every agent with the setting off.
#[test]
fn an_agent_on_screen_or_with_sleep_off_stays_awake() {
    use crate::agents::Scan;
    let (app, mut window) = open();
    window.update(|w, _, cx| {
        w.apply(
            Scan {
                agents: vec![sleepy_agent(0)],
                panes: HashMap::new(),
            },
            cx,
        );
    });
    app.advance_clock(std::time::Duration::from_secs(60 * 60));
    app.run_until_parked();
    assert_eq!(written(&window, 0), Vec::<String>::new(), "on screen");

    press(&mut window, "t");
    window.update(|w, _, cx| w.set_prefs(|prefs| prefs.sleep.enabled = false, cx));
    app.advance_clock(std::time::Duration::from_secs(60 * 60));
    app.run_until_parked();
    assert_eq!(written(&window, 0), Vec::<String>::new(), "turned off");
}

/// As on the desktop, a terminal tab whose pane runs a program instead of sitting at its prompt has a green dot after
/// its title, saying what runs; a tab whose busy pane is an agent's shows the agent's state instead.
#[test]
fn a_tab_running_a_program_shows_a_green_dot() {
    use crate::agents::{PaneInfo, Scan};
    let (_app, mut window) = open();
    press(&mut window, "t");
    let info = |command: &str| PaneInfo {
        command: command.into(),
        cwd: None,
        busy: true,
    };
    let (first, second) = window.read(|w, _| (w.shown.terminals[0].id, w.shown.terminals[1].id));
    window.update(|w, _, cx| {
        w.apply(
            Scan {
                agents: vec![sleepy_agent(1)],
                panes: HashMap::from([("0".into(), info("node")), ("1".into(), info("claude"))]),
            },
            cx,
        );
        assert_eq!(w.tab_running(first), ["node"]);
        assert_eq!(w.tab_running(second), Vec::<String>::new());
    });
    window.draw();
    assert!(crate::ui::spot_at(&format!("running:{:?}", Active::Terminal(first))).is_some());
    assert!(crate::ui::spot_at(&format!("running:{:?}", Active::Terminal(second))).is_none());
}

/// Plugins send a pane's badge again on every poll: one that changes nothing leaves the window's pieces as they were.
/// Each one drew the sidebar, title bar and main column again, a few times a second with a few plugins on.
#[test]
fn a_badge_sent_again_unchanged_draws_nothing_again() {
    use crate::page::plugin::ui::Badge;
    let (_app, mut window) = open();
    window.draw();
    let pane = window.read(|w, _| *w.panes.keys().next().expect("a pane")).to_string();
    let badge = Badge {
        label: "PR #1".into(),
        tone: Default::default(),
        loading: false,
        icon: None,
        counts: Vec::new(),
        title: None,
        subtitle: None,
        rows: Vec::new(),
        actions: Vec::new(),
    };
    let send = |window: &mut TestAppWindow<Workspace>| {
        let event = super::plugin_env::UiEvent::Badge { plugin: "pr".into(), pane: pane.clone(), badge: Some(badge.clone()) };
        window.update(|w, window, cx| w.apply_plugin_event(event, window, cx));
        window.draw();
    };
    let drawn = |window: &TestAppWindow<Workspace>| {
        window.read(|w, cx| {
            let parts = w.parts.as_ref().expect("the pieces");
            (parts.main.read(cx).drawn, parts.title_bar.read(cx).drawn, parts.sidebar.read(cx).drawn)
        })
    };
    send(&mut window);
    let first = drawn(&window);
    send(&mut window);
    send(&mut window);
    assert_eq!(drawn(&window), first, "the same badge again drew the pieces again");
}

/// The performance readout: off, nothing is counted or drawn; on, its update each second draws the card alone and the
/// window's frames are counted.
mod readout {
    use super::*;
    use crate::ui::readout;
    use std::time::Duration;

    fn pieces(window: &TestAppWindow<Workspace>) -> (usize, usize, usize, usize) {
        window.read(|w, cx| {
            let parts = w.parts.as_ref().expect("the pieces");
            (
                parts.main.read(cx).drawn,
                parts.title_bar.read(cx).drawn,
                parts.sidebar.read(cx).drawn,
                parts.readout.read(cx).drawn,
            )
        })
    }

    fn toggle(window: &mut TestAppWindow<Workspace>) {
        window.update(|w, _, cx| w.toggle_readout(cx));
        window.draw();
    }

    #[test]
    fn off_nothing_is_counted_sampled_or_drawn() {
        let (app, mut window) = open();
        window.draw();
        let before = pieces(&window);
        for _ in 0..3 {
            window.draw();
            app.advance_clock(Duration::from_secs(1));
        }
        assert_eq!(readout::counted(), (0, 0));
        assert_eq!(pieces(&window), before, "the readout drew while off");
        assert!(window.read(|w, cx| !w.parts.as_ref().unwrap().readout.read(cx).is_on()));
    }

    #[test]
    fn its_update_each_second_draws_only_its_own_view() {
        let (app, mut window) = open();
        window.draw();
        toggle(&mut window);
        window.draw();
        let before = pieces(&window);
        for _ in 0..4 {
            window.draw();
        }
        // The frames since it was turned on make the first update differ from the empty card.
        app.advance_clock(Duration::from_millis(1100));
        window.draw();
        let after = pieces(&window);
        assert_eq!(after.3, before.3 + 1, "the card draws once for the update");
        assert_eq!((after.0, after.1, after.2), (before.0, before.1, before.2), "a piece of the window drew");
        let shown = window.read(|w, cx| w.parts.as_ref().unwrap().readout.read(cx).shown().clone());
        assert!(shown.frames > 0, "{shown:?}");
        // An update with the same numbers draws nothing.
        let mut last = pieces(&window).3;
        for _ in 0..3 {
            app.advance_clock(Duration::from_secs(1));
            window.draw();
            let now = pieces(&window);
            assert!(now.3 <= last + 1, "more than one draw of the card in a second");
            assert_eq!((now.0, now.1, now.2), (before.0, before.1, before.2));
            last = now.3;
        }
    }

    #[test]
    fn the_frame_counter_counts_the_windows_draws() {
        let (_app, mut window) = open();
        window.draw();
        toggle(&mut window);
        let (start, _) = readout::counted();
        for _ in 0..5 {
            window.draw();
        }
        assert_eq!(readout::counted().0, start + 5);
    }

    #[test]
    fn turning_it_off_stops_the_counts() {
        let (app, mut window) = open();
        window.draw();
        toggle(&mut window);
        window.draw();
        toggle(&mut window);
        for _ in 0..3 {
            window.draw();
            app.advance_clock(Duration::from_secs(1));
        }
        assert_eq!(readout::counted(), (0, 0));
    }
}

/// "Updates" set to Preview is saved, and a Wings opened again checks the preview channel.
#[test]
fn the_update_channel_is_saved_and_read_back() {
    let dir = std::env::temp_dir().join(format!("wings-native-channel-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("native-workspace.json");
    {
        let (_app, mut window) = open_with(Some(state.clone()));
        window.read(|w, _| assert_eq!(w.prefs.update_channel, crate::updater::Channel::Stable));
        window.update(|w, _, cx| w.set_prefs(|prefs| prefs.update_channel = crate::updater::Channel::Preview, cx));
    }
    assert_eq!(crate::saved::load_settings(&state).update_channel.as_deref(), Some("preview"));
    let (_app, window) = open_with(Some(state.clone()));
    window.read(|w, _| assert_eq!(w.prefs.update_channel, crate::updater::Channel::Preview));
    std::fs::remove_dir_all(dir).unwrap();
}

/// "Follow the system" is saved and read back, and while on, the window's colours are Light when macOS is light (the test
/// platform always is) and the chosen theme again once it is off.
#[test]
fn follow_the_system_is_saved_read_back_and_picks_the_theme() {
    let dir = std::env::temp_dir().join(format!("wings-native-follow-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("native-workspace.json");
    {
        let (_app, mut window) = open_with(Some(state.clone()));
        window.read(|w, _| assert!(!w.prefs.follow_system));
        window.update(|w, _, cx| w.set_appearance(crate::theme::Theme::Nord, false, cx));
        assert_eq!(crate::theme::current(), crate::theme::Theme::Nord);
        window.update(|w, _, cx| w.set_follow_system(true, cx));
        assert_eq!(crate::theme::current(), crate::theme::Theme::Light, "macOS is light: Light, whatever was chosen");
        window.update(|w, _, cx| w.set_follow_system(false, cx));
        assert_eq!(crate::theme::current(), crate::theme::Theme::Nord);
        window.update(|w, _, cx| w.set_follow_system(true, cx));
    }
    let saved = crate::saved::load_settings(&state);
    assert_eq!((saved.follow_system, saved.theme.as_deref()), (Some(true), Some("nord")));
    let (_app, window) = open_with(Some(state.clone()));
    window.read(|w, _| assert!(w.prefs.follow_system));
    assert_eq!(crate::theme::current(), crate::theme::Theme::Light, "a Wings opened again follows it too");
    crate::theme::set(Default::default(), false);
    std::fs::remove_dir_all(dir).unwrap();
}
