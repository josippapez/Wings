//! Headless window tests for Settings' sections, Open in editor, the quick terminal and the new tab choices.

use super::{
    sound::{SoundId, SoundSettings},
    tests::{open_config, open_with, press},
    *,
};
use crate::{
    installed::{
        WINGS_VERSION,
        fixture::{Approval, Data},
    },
    terminal_view::{InactiveCursor, look},
};
use gpui::TestAppWindow;
use wings_editors::EditorView;

fn editor(id: &str, name: &str) -> EditorView {
    EditorView {
        id: id.into(),
        name: name.into(),
    }
}

#[test]
fn the_new_settings_are_saved_and_come_back() {
    let dir = std::env::temp_dir().join(format!("wings-native-settings-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("workspace.json");
    {
        let (_app, mut window) = open_with(Some(file.clone()));
        window.update(|w, _, cx| {
            w.set_look(
                |look| {
                    look.line_height = 1.5;
                    look.min_contrast = 4.5;
                    look.inactive_cursor = InactiveCursor::Hidden;
                    look.cursor_blink = false;
                    look.option_as_meta = crate::terminal_view::OptionAsMeta::Both;
                    look.scrollback = 50_000;
                    look.copy_on_select = true;
                    look.clipboard_write = false;
                    look.images = false;
                },
                cx,
            );
            w.set_prefs(
                |prefs| {
                    prefs.quick_terminal = false;
                    prefs.editor = Some("zed".into());
                    prefs.new_tab = "project".into();
                    prefs.project_opens = "project".into();
                    prefs.agents_run_commands = true;
                    prefs.agents_message = true;
                    prefs.agent_terminals_open = agent_terminals::Opens::Float;
                    prefs.notify_sound = SoundSettings {
                        enabled: false,
                        sound: SoundId::Ping,
                        watching: false,
                    };
                    prefs.sleep = super::sleep::SleepSettings {
                        enabled: false,
                        minutes: 30,
                    };
                    prefs.diff_wrap = true;
                    prefs.diff_tree = true;
                    prefs.diff_split = true;
                    prefs.diff_dock_files = false;
                    prefs.terminal_server = Some(false);
                },
                cx,
            );
            w.set_appearance(crate::theme::Theme::Nord, false, cx);
        });
    }
    let (_app, window) = open_with(Some(file));
    window.read(|w, cx| {
        let look = look(cx);
        assert_eq!(
            (
                look.line_height,
                look.min_contrast,
                look.inactive_cursor,
                look.scrollback
            ),
            (1.5, 4.5, InactiveCursor::Hidden, 50_000)
        );
        assert!(look.copy_on_select && !look.clipboard_write && !look.cursor_blink && !look.images);
        assert_eq!(
            look.option_as_meta,
            crate::terminal_view::OptionAsMeta::Both
        );
        assert_eq!(
            w.prefs,
            settings::Prefs {
                quick_terminal: false,
                editor: Some("zed".into()),
                new_tab: "project".into(),
                project_opens: "project".into(),
                agents_run_commands: true,
                agents_message: true,
                agent_terminals_open: agent_terminals::Opens::Float,
                notify_sound: SoundSettings {
                    enabled: false,
                    sound: SoundId::Ping,
                    watching: false,
                },
                sleep: super::sleep::SleepSettings {
                    enabled: false,
                    minutes: 30,
                },
                seen_plugins: Vec::new(),
                diff_wrap: true,
                diff_tree: true,
                diff_split: true,
                diff_dock_files: false,
                global_hotkey: Default::default(),
                terminal_server: Some(false),
                app_data_asked: false,
                official_plugins_asked: false,
                theme: crate::theme::Theme::Nord,
                transparent: false,
                follow_system: false,
                last_dark: crate::theme::Theme::Nord,
                update_channel: crate::updater::Channel::Stable,
                preview_views: false,
                chat_tabs_rail: false,
                dock_pins: None,
            }
        );
        // What was drawn in is what was saved, not only what the prefs say.
        assert_eq!((crate::theme::current(), crate::theme::transparent()), (crate::theme::Theme::Nord, false));
    });
    crate::theme::set(Default::default(), false);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Settings is the desktop dialog's size: 820 x 600, and 1100 x 760 on Plugins, each within 32px of the window's edges.
/// Changing between the two sizes takes the desktop's 200ms. A plugin's own settings page takes the large size too, for a preview beside its choices.
#[test]
fn settings_is_the_desktops_size_for_each_section() {
    use super::plugin_tests::{click_spot, install_tuner};
    use crate::page::runtime::fake::idle;
    let data = Data::temp();
    install_tuner(&data, &idle("main"));
    let (app, mut window) = super::tests::open_sized(
        Some(gpui::size(gpui::px(1280.0), gpui::px(900.0))),
        |config| config.plugins = Some(data.paths()),
    );
    let drawn = |window: &mut TestAppWindow<Workspace>| {
        window.draw();
        let bounds = crate::ui::spot_at("settings-dialog").expect("Settings is drawn");
        // The spot fills the panel inside its 1px border.
        (
            bounds.size.width.as_f32() + 2.0,
            bounds.size.height.as_f32() + 2.0,
        )
    };
    let wait = |window: &mut TestAppWindow<Workspace>, time| {
        app.advance_clock(time);
        app.run_until_parked();
        window.draw();
    };
    press(&mut window, ",");
    assert_eq!(drawn(&mut window), (820.0, 600.0));

    click_spot(&mut window, "settings-nav:Plugins");
    wait(&mut window, settings::RESIZE / 2);
    let (width, height) = drawn(&mut window);
    assert!(
        820.0 < width && width < 1100.0 && 600.0 < height && height < 760.0,
        "on its way: {width} x {height}"
    );
    wait(&mut window, settings::RESIZE);
    assert_eq!(drawn(&mut window), (1100.0, 760.0));

    click_spot(&mut window, "settings-nav:Plugin tuner");
    wait(&mut window, settings::RESIZE * 2);
    assert_eq!(drawn(&mut window), (1100.0, 760.0));
    click_spot(&mut window, "settings-nav:General");
    wait(&mut window, settings::RESIZE * 2);
    assert_eq!(drawn(&mut window), (820.0, 600.0));

    // In a smaller window, 32px clear of each edge.
    window.simulate_resize(gpui::size(gpui::px(1000.0), gpui::px(640.0)));
    // The test window takes the new size without telling the window, which reads it again here.
    window.update(|_, window, cx| window.bounds_changed(cx));
    click_spot(&mut window, "settings-nav:Plugins");
    wait(&mut window, settings::RESIZE * 2);
    assert_eq!(drawn(&mut window), (936.0, 576.0));
    click_spot(&mut window, "settings-nav:General");
    wait(&mut window, settings::RESIZE * 2);
    assert_eq!(drawn(&mut window), (820.0, 576.0));
}

#[test]
fn the_chat_and_terminals_views_switch_is_in_settings_experimental_not_general() {
    use super::plugin_tests::click_spot;
    let (app, mut window) = super::tests::open_sized(Some(gpui::size(gpui::px(1280.0), gpui::px(900.0))), |_| {});
    press(&mut window, ",");
    window.draw();
    assert!(crate::ui::spot_at("switch-knob:preview-views").is_none(), "General still has the views switch");
    click_spot(&mut window, "settings-nav:Experimental");
    app.advance_clock(settings::RESIZE * 2);
    app.run_until_parked();
    assert!(!window.read(|w, _| w.prefs.preview_views));
    click_spot(&mut window, "switch-knob:preview-views");
    assert!(window.read(|w, _| w.prefs.preview_views), "the switch in Experimental didn't turn the views on");
}

#[test]
fn the_plugins_section_lists_the_plugins_and_writes_plugins_json_only_for_a_change() {
    let data = Data::temp();
    data.install("demo", WINGS_VERSION, true, true, Approval::Current, "s1");
    data.install("idle", WINGS_VERSION, false, false, Approval::Current, "s2");
    data.install("new", WINGS_VERSION, false, true, Approval::Never, "s3");
    let before = std::fs::read(data.paths().state).unwrap();
    let (_app, mut window) = open_config(|config| config.plugins = Some(data.paths()));
    press(&mut window, ",");
    let rows = |window: &TestAppWindow<Workspace>| {
        window.read(|w, _| {
            w.plugin_views()
                .iter()
                .map(|view| (view.manifest.name.clone(), w.plugin_status(view)))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        rows(&window),
        [
            ("Plugin demo".into(), "On · Runs here".into()),
            ("Plugin idle".into(), "Off".into()),
            ("Plugin new".into(), "Waiting for approval".into()),
        ]
    );
    assert!(
        window.read(|w, _| matches!(w.settings.as_ref().unwrap().section, settings::Section::General)),
        "Settings opens on its first section"
    );
    assert_eq!(
        window.read(|w, _| w.plugin_views().iter().map(|view| w.plugin_note(view)).collect::<Vec<_>>()),
        ["Runs here", "", ""],
        "a row says on or off once, in its switch"
    );
    window.update(|w, _, cx| {
        w.settings.as_mut().unwrap().section = settings::Section::Plugins;
        cx.notify();
    });
    window.draw();
    // Looking writes nothing.
    assert_eq!(std::fs::read(data.paths().state).unwrap(), before);
    // Turning one on writes it, as the desktop's switch does; built for JavaScript it is on but doesn't run here.
    window.update(|w, window, cx| {
        let idle = w
            .plugin_views()
            .into_iter()
            .find(|v| v.manifest.id == "idle")
            .unwrap();
        w.toggle_plugin(idle, true, window, cx);
    });
    assert_eq!(rows(&window)[1].1, "On · Built for JavaScript");
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(data.paths().state).unwrap()).unwrap();
    assert_eq!(saved["idle"]["enabled"], true);
}

#[test]
fn open_in_editor_uses_the_chosen_editor_and_the_palette_offers_it_only_with_one() {
    let (_app, mut window) = open_config(|config| {
        config.editors = Some(vec![editor("vscode", "VS Code"), editor("zed", "Zed")]);
    });
    let titles = |w: &Workspace| {
        w.palette_commands()
            .into_iter()
            .map(|(title, ..)| title)
            .collect::<Vec<_>>()
    };
    window.update(|w, _, cx| {
        assert_eq!(w.default_editor().unwrap().id, "vscode");
        assert!(titles(w).contains(&"Open Project in Editor"));
        w.set_prefs(|prefs| prefs.editor = Some("zed".into()), cx);
        assert_eq!(w.default_editor().unwrap().id, "zed");
        // A choice that's no longer installed falls back to the first one.
        w.set_prefs(|prefs| prefs.editor = Some("gone".into()), cx);
        assert_eq!(w.default_editor().unwrap().id, "vscode");
    });
    let (_app, window) = open_config(|_| {});
    window.read(|w, _| {
        assert!(w.default_editor().is_none());
        assert!(!titles(w).contains(&"Open Project in Editor"));
    });
}

#[test]
fn ctrl_backquote_shows_and_hides_the_quick_terminal_with_its_shell_still_running() {
    use quick::Place;
    let (_app, mut window) = open();
    let place =
        |window: &TestAppWindow<Workspace>| window.read(|w, _| w.loose.first().map(|q| q.place));
    let shell = |window: &TestAppWindow<Workspace>| {
        window.read(|w, cx| {
            w.loose
                .first()
                .unwrap()
                .view()
                .read(cx)
                .process_id()
                .unwrap()
        })
    };
    window.draw();
    window.simulate_keystroke("ctrl-`");
    assert_eq!(place(&window), Some(Place::Floating));
    let pid = shell(&window);
    let focused = |window: &mut TestAppWindow<Workspace>| {
        window.update(|w, window, cx| {
            w.loose
                .first()
                .unwrap()
                .view()
                .focus_handle(cx)
                .is_focused(window)
        })
    };
    assert!(focused(&mut window));

    window.draw();
    window.simulate_keystroke("ctrl-`");
    assert_eq!(place(&window), Some(Place::Hidden));
    assert!(!focused(&mut window));
    window.draw();
    window.simulate_keystroke("ctrl-`");
    assert_eq!(place(&window), Some(Place::Floating));
    assert_eq!(shell(&window), pid, "hiding keeps the same shell");

    // Filling the window, it goes away with the next tab, as another tab would.
    window.update(|w, window, cx| w.place_quick(0, Place::Full, false, window, cx));
    press(&mut window, "t");
    assert_eq!(place(&window), Some(Place::Hidden));

    // Turned off, the key does nothing here.
    window.update(|w, _, cx| w.set_prefs(|prefs| prefs.quick_terminal = false, cx));
    window.draw();
    window.simulate_keystroke("ctrl-`");
    assert_eq!(place(&window), Some(Place::Hidden));

    window.update(|w, window, cx| w.close_quick(0, window, cx));
    assert_eq!(place(&window), None);
}

#[test]
fn the_new_tab_button_and_a_project_with_no_tabs_open_what_settings_say() {
    let dir = std::env::temp_dir().join(format!("wings-native-new-tab-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let other = dir.join("other");
    std::fs::create_dir_all(&other).unwrap();
    let (_app, mut window) = open_config(|config| config.project_info = Some(dir.join("data")));
    window.update(|w, window, cx| {
        w.new_tab_button(window, cx);
        assert!(matches!(w.shown.active, Active::Terminal(_)));
        w.set_prefs(|prefs| prefs.new_tab = "project".into(), cx);
        w.new_tab_button(window, cx);
        assert_eq!(w.shown.active, Active::Project);

        w.set_prefs(|prefs| prefs.project_opens = "project".into(), cx);
        w.switch_project(other.clone(), window, cx);
        assert_eq!(w.shown.active, Active::Project);
        assert!(w.shown.terminals.is_empty());

        // A plugin page that is gone opens a terminal.
        let third = dir.join("third");
        std::fs::create_dir_all(&third).unwrap();
        w.set_prefs(|prefs| prefs.project_opens = "gone:chat".into(), cx);
        w.switch_project(third, window, cx);
        assert!(matches!(w.shown.active, Active::Terminal(_)));
    });
    std::fs::remove_dir_all(dir).unwrap();
}

fn open() -> (gpui::TestApp, TestAppWindow<Workspace>) {
    open_config(|_| {})
}

/// Settings, Agents has the desktop's "Session names and summaries": the model is read from the desktop's `ai/` folder,
/// the Ollama model picker shows only for Ollama with models pulled, and a new choice is saved there.
#[test]
fn settings_agents_chooses_the_model_for_names_and_summaries() {
    use super::plugin_tests::click_spot;
    use wings_agents::ai::{Engine, Status};
    let dir = std::env::temp_dir().join(format!("wings-native-ai-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Off, so reading it starts no model and asks no Ollama.
    std::fs::write(dir.join("ai.json"), r#"{"engine":"off"}"#).unwrap();
    let ai_dir = dir.clone();
    let (app, mut window) = super::tests::open_sized(
        Some(gpui::size(gpui::px(1280.0), gpui::px(900.0))),
        move |config| config.ai = Some(ai_dir),
    );
    window.update(|w, window, cx| {
        w.open_settings(window, cx);
        w.set_settings_section(settings::Section::Agents, cx);
    });
    app.run_until_parked();
    window.draw();
    assert!(crate::ui::spot_at("select:ai-engine").is_some());
    assert!(
        crate::ui::spot_at("select:ai-model").is_none(),
        "no model to pick when off"
    );

    window.update(|w, _, cx| {
        w.show_ai_status(
            Status {
                engine: Engine::Ollama,
                ollama_model: Some("qwen3:4b".into()),
                available: true,
                reason: None,
                models: vec!["llama3.2:latest".into(), "qwen3:4b".into()],
            },
            cx,
        )
    });
    window.draw();
    assert!(
        crate::ui::spot_at("select:ai-model").is_some(),
        "Ollama lists its models"
    );

    click_spot(&mut window, "select:ai-engine");
    click_spot(&mut window, "select-item:ai-engine-2");
    app.run_until_parked();
    assert_eq!(window.read(|w, _| w.ai_view_engine()), Some(Engine::Off));
    let saved = std::fs::read_to_string(dir.join("ai.json")).unwrap();
    assert!(saved.contains(r#""engine":"off""#), "{saved}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// A select in Settings is chosen from with the keys: Up from nothing goes to the last choice, Enter picks it, and
/// Escape closes the menu before the dialog.
#[test]
fn a_settings_select_is_chosen_with_the_keys() {
    use super::plugin_tests::click_spot;
    use wings_agents::ai::Engine;
    let dir = std::env::temp_dir().join(format!("wings-native-ai-keys-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ai.json"), r#"{"engine":"apple"}"#).unwrap();
    let ai_dir = dir.clone();
    let (app, mut window) = super::tests::open_sized(
        Some(gpui::size(gpui::px(1280.0), gpui::px(900.0))),
        move |config| config.ai = Some(ai_dir),
    );
    window.update(|w, window, cx| {
        w.open_settings(window, cx);
        w.set_settings_section(settings::Section::Agents, cx);
    });
    app.run_until_parked();
    window.draw();
    click_spot(&mut window, "select:ai-engine");
    window.simulate_keystroke("escape");
    assert!(window.read(|w, _| w.settings.is_some()), "Escape closes the menu first, not the dialog");
    click_spot(&mut window, "select:ai-engine");
    window.simulate_keystroke("up");
    window.simulate_keystroke("enter");
    app.run_until_parked();
    assert_eq!(window.read(|w, _| w.ai_view_engine()), Some(Engine::Off));
    std::fs::remove_dir_all(dir).unwrap();
}

/// A click on the button that opened a dropdown while it is open closes it, and a second opens it again: a press on the
/// trigger is outside the menu, whose press-outside closes it, but the trigger's click doesn't then open it anew.
#[test]
fn a_click_on_a_dropdowns_trigger_while_it_is_open_closes_it() {
    use super::plugin_tests::click_spot;
    let dir = std::env::temp_dir().join(format!("wings-native-toggle-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ai.json"), r#"{"engine":"apple"}"#).unwrap();
    let ai_dir = dir.clone();
    let (app, mut window) = super::tests::open_sized(
        Some(gpui::size(gpui::px(1280.0), gpui::px(900.0))),
        move |config| config.ai = Some(ai_dir),
    );
    // Whether `item` is drawn, once a menu going out has gone.
    let shows = |app: &gpui::TestApp, window: &mut gpui::TestAppWindow<super::Workspace>, item: &str| {
        app.advance_clock(crate::ui::motion::POPUP_IN * 2);
        app.run_until_parked();
        crate::ui::forget_spots();
        window.draw();
        crate::ui::spot_at(item).is_some()
    };
    // A select in Settings.
    window.update(|w, window, cx| {
        w.open_settings(window, cx);
        w.set_settings_section(settings::Section::Agents, cx);
    });
    app.run_until_parked();
    for _ in 0..2 {
        click_spot(&mut window, "select:ai-engine");
        assert!(shows(&app, &mut window, "select-item:ai-engine-0"), "select opened");
        click_spot(&mut window, "select:ai-engine");
        assert!(!shows(&app, &mut window, "select-item:ai-engine-0"), "select closed by its own trigger");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Settings, Appearance: the sidebar and title bar lie on a solid ground of the theme's, and on the window's glass when
/// "Transparent sidebar and title bar" is on. The window draws again with the change, without a restart.
#[test]
fn turning_transparency_on_paints_the_sidebar_and_title_bar_on_the_glass() {
    use crate::{theme, ui::PAINTED_GLASS};
    let painted = || PAINTED_GLASS.get().map(|color| color.a).expect("the glass was painted");
    let (_app, mut window) = open_with(None);
    window.draw();
    assert_eq!(painted(), 1.0, "solid by default, so the sidebar matches the theme exactly");
    window.update(|w, _, cx| w.set_appearance(theme::Theme::Nord, true, cx));
    window.draw();
    assert!(painted() < 1.0, "the vibrancy shows through");
    window.update(|w, _, cx| w.set_appearance(theme::Theme::Nord, false, cx));
    window.draw();
    assert_eq!(painted(), 1.0, "nothing of the window shows through");
    assert_eq!(PAINTED_GLASS.get(), Some(gpui::Hsla::from(gpui::rgba(theme::Theme::Nord.colors().solid << 8 | 0xff))));
    theme::set(Default::default(), false);
}
