//! Settings opening and its sections coming in.

use std::time::Duration;

use gpui::{TestApp, TestAppWindow};

use super::{Prefs, Section, load_look, write_look};
use crate::{
    saved,
    terminal_view::{CursorShape, InactiveCursor, OptionAsMeta, TerminalLook, look},
    theme,
    ui::motion,
    updater::Channel,
    workspace::{
        Workspace,
        agent_terminals::Opens,
        sleep::SleepSettings,
        sound::{SoundId, SoundSettings},
        tests::{open_config, open_with},
    },
};

/// Lets `ms` pass, with the frame that comes after it.
fn pass(app: &TestApp, window: &mut TestAppWindow<Workspace>, ms: u64) {
    app.advance_clock(Duration::from_millis(ms));
    app.run_until_parked();
    window.update(|_, window, cx| {
        window.simulate_next_frame(cx);
    });
    app.run_until_parked();
    window.draw();
}

fn open_on_general() -> (TestApp, TestAppWindow<Workspace>) {
    let (app, mut window) = open_config(|_| {});
    pass(&app, &mut window, 500);
    window.update(|w, window, cx| w.open_settings(window, cx));
    window.draw();
    pass(&app, &mut window, 500);
    (app, window)
}

fn body() -> Option<(f32, f32)> {
    motion::noted("arrive:settings-body")
}

/// Settings opens on its section as it is: it is the dialog that comes in, and the body doesn't rise.
#[test]
fn settings_opened_fresh_shows_its_body_as_it_is() {
    let (app, mut window) = open_config(|_| {});
    pass(&app, &mut window, 500);
    motion::forget_noted();
    window.update(|w, window, cx| w.open_settings(window, cx));
    window.draw();
    assert_eq!(body(), Some((1.0, 0.0)));
    pass(&app, &mut window, 40);
    assert_eq!(body(), Some((1.0, 0.0)));
}

/// Switching to another section rises the new one in, once; the dialog drawing again without a switch does nothing.
#[test]
fn a_section_switch_rises_the_new_section_in() {
    let (app, mut window) = open_on_general();
    motion::forget_noted();
    window.update(|w, _, cx| w.set_settings_section(Section::Appearance, cx));
    window.draw();
    let (opacity, offset) = body().expect("the body is drawn");
    assert!(opacity < 0.05 && offset > 7.0, "it starts clear and below its place: {opacity} {offset}");
    pass(&app, &mut window, 60);
    let (opacity, offset) = body().unwrap();
    assert!(opacity > 0.2 && opacity < 0.98 && offset > 0.0 && offset < 7.0, "partway: {opacity} {offset}");
    for _ in 0..8 {
        pass(&app, &mut window, 40);
    }
    assert_eq!(body(), Some((1.0, 0.0)), "in its place");
    // The same section drawn again isn't a switch.
    window.update(|w, _, cx| w.set_settings_section(Section::Appearance, cx));
    window.draw();
    assert_eq!(body(), Some((1.0, 0.0)));
}

/// Under Reduce motion the new section only fades.
#[test]
fn under_reduce_motion_a_section_only_fades_in() {
    let (mut app, mut window) = open_on_general();
    app.update(|cx| cx.set_reduce_motion(true));
    motion::forget_noted();
    window.update(|w, _, cx| w.set_settings_section(Section::Text, cx));
    window.draw();
    pass(&app, &mut window, 60);
    let (opacity, offset) = body().unwrap();
    assert!(opacity > 0.2 && opacity < 0.98 && offset == 0.0, "{opacity} {offset}");
}

/// Each listed field of `$a` differs from `$b`'s, so a field that was never saved can't pass for one that was.
macro_rules! all_differ {
    ($a:expr, $b:expr; $($field:ident),* $(,)?) => {
        $(assert_ne!($a.$field, $b.$field, concat!(stringify!($field), " is its default: the test proves nothing for it"));)*
    };
}

/// Every setting Prefs keeps, none at its default. Spelled out, so a field added to `Prefs` stops this compiling.
fn every_pref() -> Prefs {
    Prefs {
        quick_terminal: false,
        editor: Some("zed".into()),
        new_tab: "project".into(),
        project_opens: "project".into(),
        agents_run_commands: true,
        agents_message: true,
        agent_terminals_open: Opens::Float,
        notify_sound: SoundSettings { enabled: false, sound: SoundId::Ping, watching: false },
        sleep: SleepSettings { enabled: false, minutes: 30 },
        seen_plugins: vec!["tasks".into(), "pr-tracker".into()],
        diff_wrap: true,
        diff_tree: true,
        diff_split: true,
        diff_dock_files: false,
        global_hotkey: saved::GlobalHotkey { enabled: false, accelerator: "Alt+Space".into() },
        terminal_server: Some(false),
        app_data_asked: true,
        official_plugins_asked: true,
        theme: theme::Theme::Nord,
        transparent: true,
        follow_system: true,
        last_dark: theme::Theme::Midnight,
        update_channel: Channel::Preview,
        preview_views: true,
        chat_tabs_rail: true,
        dock_pins: Some(vec!["pr-tracker".into(), "usage".into()]),
    }
}

/// Every part of how terminals look and type, none at its default.
fn every_look(family: &str) -> TerminalLook {
    TerminalLook {
        family: family.to_owned().into(),
        shift_return_meta: false,
        option_as_meta: OptionAsMeta::Both,
        cursor: CursorShape::Beam,
        cursor_blink: false,
        inactive_cursor: InactiveCursor::Hidden,
        line_height: 1.5,
        min_contrast: 4.5,
        scrollback: 50_000,
        copy_on_select: true,
        clipboard_write: false,
        images: false,
        background: Some(0x1e1e2e),
    }
}

/// Every saved setting comes back as it was saved: Prefs through the workspace's own save and a Wings opened again, and the
/// look both so and, with a font family that is installed, through `write_look` and `load_look`.
#[test]
fn every_pref_and_look_is_saved_and_read_back() {
    let (prefs, defaults) = (every_pref(), Prefs::default());
    all_differ!(
        prefs, defaults;
        quick_terminal, editor, new_tab, project_opens, agents_run_commands, agents_message, agent_terminals_open,
        notify_sound, sleep, seen_plugins, diff_wrap, diff_tree, diff_split, diff_dock_files, global_hotkey,
        terminal_server, app_data_asked, official_plugins_asked, theme, transparent, follow_system, last_dark, update_channel,
        preview_views, chat_tabs_rail, dock_pins,
    );
    let (every, base) = (every_look("Menlo"), TerminalLook::default());
    all_differ!(
        every, base;
        family, shift_return_meta, option_as_meta, cursor, cursor_blink, inactive_cursor, line_height, min_contrast,
        scrollback, copy_on_select, clipboard_write, images, background,
    );

    // The look alone, with every family installed, and with none.
    let mut file = saved::Settings::default();
    write_look(&every, &mut file);
    assert_eq!(load_look(&file, |_| true), every);
    assert_eq!(load_look(&file, |_| false), TerminalLook { family: base.family.clone(), ..every.clone() });

    // Both through the workspace's save and a Wings opened again. The test's fonts don't include Menlo, so its family is
    // the default here.
    let dir = std::env::temp_dir().join(format!("wings-native-every-setting-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("native-workspace.json");
    let saved_look = every_look(&base.family);
    {
        let (_app, mut window) = open_with(Some(state.clone()));
        window.update(|w, _, cx| {
            w.set_look(|look| *look = saved_look.clone(), cx);
            w.set_prefs(|p| *p = prefs.clone(), cx);
        });
    }
    let (_app, window) = open_with(Some(state));
    window.read(|w, cx| {
        assert_eq!(w.prefs, prefs);
        assert_eq!(look(cx), saved_look);
    });
    theme::set(Default::default(), false);
    std::fs::remove_dir_all(dir).unwrap();
}
