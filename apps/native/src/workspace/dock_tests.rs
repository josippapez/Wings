//! The plugin line: which status shows, the icons and their cards, the Plugins list, the pins, the count in the title bar
//! with the sidebar hidden, and what each of them draws.

use std::sync::Arc;

use gpui::{MouseButton, TestApp, TestAppWindow};
use serde_json::{Value, json};

use super::{
    Active, NotifyWorkspace, Workspace,
    plugin_tests::{open_plugins, said, settled, terminals_beside_float, text_page, until},
};
use crate::{
    installed::fixture::Data,
    page::{
        plugin::{Env, ui::clean_dock_status},
        runtime::fake::{self, Cx, Hear},
    },
    saved,
};

/// A plugin with a page that opens as a tab, and a main that saves the click on a card's button it hears.
fn install(data: &Data, id: &str, icon: &str) {
    data.install_script(
        id,
        json!({ "contributes": { "views": [{ "id": "board", "title": "Board", "page": "dist/board.html", "opens": ["tab"], "icon": icon }] } }),
        &fake::script("main", || {
            |cx: &mut Cx<'_>, hear: Hear<'_>| {
                if let Hear::Deliver("action", token, text) = hear {
                    let click = said(text);
                    cx.save("clicked", &click);
                    settled(cx, token, (click["actionId"] == "bad").then(|| "It broke".to_owned()));
                }
            }
        }),
        &[("board", &text_page("Board"))],
        &format!("{id}-scope"),
    );
}

/// Five plugins, in the order they run: `issues` and `pulls` say something for the project and `disk`, `sched` and
/// `usage` for all of them in the tests.
const IDS: [&str; 5] = ["disk", "issues", "pulls", "sched", "usage"];

fn world(change: impl FnOnce(&mut crate::host::Config)) -> (Data, TestApp, TestAppWindow<Workspace>) {
    let data = Data::temp();
    for (id, icon) in IDS.into_iter().zip(["server", "kanban", "list", "clock", "gauge"]) {
        install(&data, id, icon);
    }
    let (app, mut window) = open_plugins(&data, &Arc::default(), change);
    until(&app, &mut window, "the plugins never started", |w| w.plugins.len() == IDS.len());
    window.draw();
    (data, app, window)
}

fn project(window: &TestAppWindow<Workspace>) -> String {
    window.read(|w, _| w.project_key())
}

/// What a plugin says, through the call's own `Env` side, cleaned as the call cleans it.
fn say(window: &mut TestAppWindow<Workspace>, plugin: &str, project: Option<&str>, status: Value) {
    let status = clean_dock_status(&status);
    window.read(|w, _| w.plugin_env.set_dock_status(plugin, project, status));
}

fn settle(app: &TestApp, window: &mut TestAppWindow<Workspace>) {
    app.run_until_parked();
    window.draw();
}

/// Waits until the window holds `plugin`'s status for `project` (none for every project).
fn until_held(app: &TestApp, window: &mut TestAppWindow<Workspace>, plugin: &str, project: Option<&str>, held: bool) {
    until(app, window, "the status never arrived", |w| w.plugin_ui.dock.get(plugin, project).is_some() == held);
}

fn status(value: &str, tone: &str) -> Value {
    json!({ "value": value, "tone": tone, "detail": format!("{value} detail") })
}

/// Pulls and Issues said something for the project, and Usage, Schedules and Disk for every project.
fn fill(app: &TestApp, window: &mut TestAppWindow<Workspace>) {
    let here = project(window);
    say(window, "pulls", Some(&here), status("#412 failing", "danger"));
    say(window, "issues", Some(&here), status("9 blocked", "warning"));
    say(window, "usage", None, status("62%", "info"));
    say(window, "sched", None, status("Next 9:00", ""));
    say(window, "disk", None, status("8 GB free", "success"));
    until_held(app, window, "disk", None, true);
    until_held(app, window, "issues", Some(&here), true);
    settle(app, window);
}

fn spot(name: &str) -> Option<gpui::Bounds<gpui::Pixels>> {
    crate::ui::spot_at(name)
}

fn redraw(window: &mut TestAppWindow<Workspace>) {
    crate::ui::forget_spots();
    window.update(|_, _, cx| cx.notify_workspace());
    window.draw();
}

fn click(window: &mut TestAppWindow<Workspace>, name: &str) {
    let at = spot(name).unwrap_or_else(|| panic!("{name} isn't on screen")).center();
    window.simulate_click(at, MouseButton::Left);
    window.draw();
}

fn drawn(window: &TestAppWindow<Workspace>) -> (usize, usize, usize) {
    window.read(|w, cx| {
        let parts = w.parts.as_ref().expect("the pieces");
        (parts.main.read(cx).drawn, parts.title_bar.read(cx).drawn, parts.sidebar.read(cx).drawn)
    })
}

fn shown_ids(window: &TestAppWindow<Workspace>) -> Vec<(String, bool)> {
    window.read(|w, _| w.dock_shown().iter().map(|shown| (shown.installed.id.clone(), shown.scoped)).collect())
}

#[test]
fn the_cleaned_status_is_the_projects_if_it_sent_one_else_the_plugins_for_every_project() {
    let (_data, app, mut window) = world(|_| {});
    let here = project(&window);
    say(&mut window, "usage", None, status("global", "info"));
    until_held(&app, &mut window, "usage", None, true);
    assert_eq!(shown_ids(&window), [("usage".to_owned(), false)]);

    say(&mut window, "usage", Some(&here), status("here", "danger"));
    until_held(&app, &mut window, "usage", Some(&here), true);
    assert_eq!(shown_ids(&window), [("usage".to_owned(), true)]);
    window.read(|w, _| assert_eq!(w.dock_shown()[0].status.value.as_deref(), Some("here")));

    // Taking the project's away shows the one for every project again; a project that isn't on screen changes nothing.
    say(&mut window, "usage", Some("/elsewhere"), status("else", "info"));
    say(&mut window, "usage", Some(&here), json!(null));
    until_held(&app, &mut window, "usage", Some(&here), false);
    window.read(|w, _| assert_eq!(w.dock_shown()[0].status.value.as_deref(), Some("global")));
    assert_eq!(shown_ids(&window), [("usage".to_owned(), false)]);
}

#[test]
fn a_plugin_that_stops_takes_its_statuses_with_it() {
    let (_data, app, mut window) = world(|_| {});
    fill(&app, &mut window);
    assert_eq!(shown_ids(&window).len(), 5);
    window.update(|w, window, cx| w.set_plugin_enabled("usage", false, None, window, cx).unwrap());
    settle(&app, &mut window);
    assert_eq!(shown_ids(&window).iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["disk", "issues", "pulls", "sched"]);
    window.read(|w, _| {
        assert_eq!(w.plugin_ui.dock.get("usage", None), None);
        assert_eq!(w.plugin_ui.dock.get("usage", Some(&w.project_key())), None);
    });
    // One it says after it stopped isn't kept.
    say(&mut window, "usage", None, status("late", "info"));
    settle(&app, &mut window);
    window.read(|w, _| assert_eq!(w.plugin_ui.dock.get("usage", None), None));
}

#[test]
fn until_something_is_pinned_the_line_shows_the_first_four_with_a_status_the_projects_first() {
    let (_data, app, mut window) = world(|_| {});
    fill(&app, &mut window);
    redraw(&mut window);
    // Issues and Pulls are for the project, then Disk and Schedules in the order they run; Usage is the fifth.
    let order: Vec<f32> = ["issues", "pulls", "disk", "sched"].map(|id| spot(&format!("dock-chip:{id}")).unwrap().left().as_f32()).to_vec();
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{order:?}");
    assert_eq!(spot("dock-chip:usage"), None);
    window.read(|w, _| assert_eq!(w.prefs.dock_pins, None));
    // The line sits at the foot of the sidebar, above the footer, with Plugins at its left.
    let toggle = spot("dock-toggle").unwrap();
    assert!(toggle.left().as_f32() < order[0]);
    assert!(toggle.bottom() <= spot("open-settings").unwrap().top());
}

#[test]
fn a_pin_saves_the_whole_list_and_it_comes_back_after_a_restart() {
    let dir = std::env::temp_dir().canonicalize().unwrap().join(format!("wings-native-dock-pins-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("workspace.json");
    let data = Data::temp();
    for id in IDS {
        install(&data, id, "list");
    }
    {
        let (app, mut window) = open_plugins(&data, &Arc::default(), |config| config.state = Some(file.clone()));
        until(&app, &mut window, "the plugins never started", |w| w.plugins.len() == IDS.len());
            fill(&app, &mut window);
        // Open the list and pin Usage, which the line doesn't show yet, and unpin Pulls.
        click(&mut window, "dock-toggle");
        redraw(&mut window);
        click(&mut window, "dock-pin:usage");
        redraw(&mut window);
        click(&mut window, "dock-pin:pulls");
        window.read(|w, _| assert_eq!(w.prefs.dock_pins.as_deref(), Some(&["issues", "disk", "sched", "usage"].map(String::from)[..])));
        redraw(&mut window);
        assert!(spot("dock-chip:usage").is_some() && spot("dock-chip:pulls").is_none());
    }
    let (settings, _) = saved::read_all(&file).unwrap();
    assert_eq!(settings.dock_pins.as_deref(), Some(&["issues", "disk", "sched", "usage"].map(String::from)[..]));

    // A Wings opened again keeps them, and a pinned plugin with no status still shows, to open its page.
    let (app, mut window) = open_plugins(&data, &Arc::default(), |config| config.state = Some(file.clone()));
    until(&app, &mut window, "the plugins never started", |w| w.plugins.len() == IDS.len());
    let here = project(&window);
    say(&mut window, "pulls", Some(&here), status("x", "info"));
    say(&mut window, "usage", None, status("62%", "info"));
    until_held(&app, &mut window, "usage", None, true);
    redraw(&mut window);
    assert!(spot("dock-chip:usage").is_some());
    assert!(spot("dock-chip:pulls").is_none(), "pulls is unpinned");
    assert!(spot("dock-chip:issues").is_some(), "issues is pinned, with nothing to say yet");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_list_has_the_plugins_for_every_project_and_the_ones_for_this_one_with_a_pin_each() {
    let (_data, app, mut window) = world(|_| {});
    fill(&app, &mut window);
    assert_eq!(spot("dock-row:usage"), None, "closed");
    crate::ui::motion::forget_noted();
    click(&mut window, "dock-toggle");
    redraw(&mut window);
    assert!(crate::ui::motion::noted("disclosure:plugins").is_some_and(|(opacity, offset)| opacity < 0.1 && offset > 7.0), "it rises in");
    let y = |id: &str| spot(&format!("dock-row:{id}")).unwrap_or_else(|| panic!("{id} isn't listed")).top().as_f32();
    // All projects first, then This project, each in the order the plugins run.
    assert!(y("disk") < y("sched") && y("sched") < y("usage") && y("usage") < y("issues") && y("issues") < y("pulls"));
    assert!(spot("dock-pin:disk").is_some());
    assert!(spot("dock-pin:pulls").is_some());
    // Only a plugin with a status is listed.
    window.update(|w, window, cx| w.set_plugin_enabled("sched", false, None, window, cx).unwrap());
    redraw(&mut window);
    assert_eq!(spot("dock-row:sched"), None);
    // Clicking a row opens the plugin's page.
    click(&mut window, "dock-row:usage");
    window.read(|w, _| {
        let Active::Plugin(tab) = w.shown.active else { panic!("{:?}", w.shown.active) };
        let tab = w.shown.plugin_tabs.iter().find(|candidate| candidate.id == tab).unwrap();
        assert_eq!((tab.plugin.as_str(), tab.view.as_str()), ("usage", "board"));
    });
    // The list rises in as it opens and fades out where it is as it closes, and is gone once that is over.
    crate::ui::motion::forget_noted();
    click(&mut window, "dock-toggle");
    redraw(&mut window);
    assert!(spot("dock-row:usage").is_some(), "on its way out");
    assert!(crate::ui::motion::noted("disclosure:plugins").is_some_and(|(opacity, _)| opacity > 0.9), "it starts as it was");
    app.advance_clock(crate::ui::motion::POPUP_IN * 3);
    app.run_until_parked();
    redraw(&mut window);
    assert_eq!(spot("dock-row:usage"), None, "closed again");
}

#[test]
fn a_click_on_an_icon_opens_the_plugins_page_and_the_card_shows_while_you_point_at_it() {
    let (_data, app, mut window) = world(|_| {});
    fill(&app, &mut window);
    redraw(&mut window);
    assert_eq!(spot("dock-card:pulls"), None);
    let name = window.read(|w, _| w.plugins.iter().find(|installed| installed.id == "pulls").unwrap().name.clone());
    window.update(|w, _, cx| w.dock_hover("pulls".into(), false, true, cx));
    redraw(&mut window);
    let card = spot("dock-card:pulls").expect("the card");
    // Above the line, as wide as it.
    assert!(card.bottom() <= spot("dock-chip:pulls").unwrap().top());
    assert!(card.size.width.as_f32() > 200.0, "{card:?}");
    assert!(name.starts_with("Plugin"));
    // Leaving it closes it after its delay, not at once.
    window.update(|w, _, cx| w.dock_hover("pulls".into(), false, false, cx));
    window.draw();
    assert!(window.read(|w, _| w.plugin_ui.dock.card() == Some("pulls")));
    app.advance_clock(std::time::Duration::from_millis(200));
    settle(&app, &mut window);
    assert!(!window.read(|w, _| w.plugin_ui.dock.card() == Some("pulls")));

    click(&mut window, "dock-chip:pulls");
    window.read(|w, _| {
        let Active::Plugin(tab) = w.shown.active else { panic!("{:?}", w.shown.active) };
        assert_eq!(w.shown.plugin_tabs.iter().find(|candidate| candidate.id == tab).unwrap().plugin, "pulls");
    });
}

#[test]
fn a_click_on_a_cards_button_tells_the_plugin_where_it_came_from_and_shows_what_went_wrong() {
    let (data, app, mut window) = world(|_| {});
    let here = project(&window);
    let actions = json!([{ "id": "go", "label": "Go", "primary": true }, { "id": "bad", "label": "Bad" }]);
    say(&mut window, "pulls", Some(&here), json!({ "value": "1", "detail": "d", "actions": actions }));
    say(&mut window, "usage", None, json!({ "value": "2", "actions": actions }));
    until_held(&app, &mut window, "usage", None, true);
    settle(&app, &mut window);

    window.update(|w, _, cx| w.dock_hover("pulls".into(), false, true, cx));
    redraw(&mut window);
    click(&mut window, "dock-action:pulls:go");
    until(&app, &mut window, "the plugin never heard the click", |_| data.saved("pulls", "pulls-scope", "clicked").is_some());
    assert_eq!(data.saved("pulls", "pulls-scope", "clicked"), Some(json!({ "source": "dock", "projectId": here, "actionId": "go" })));

    // One for every project has no project id; a button that fails shows its error in the card.
    window.update(|w, _, cx| w.dock_hover("usage".into(), false, true, cx));
    redraw(&mut window);
    click(&mut window, "dock-action:usage:bad");
    until(&app, &mut window, "the error never showed", |w| w.plugin_ui.dock.error.is_some());
    assert_eq!(data.saved("usage", "usage-scope", "clicked"), Some(json!({ "source": "dock", "projectId": null, "actionId": "bad" })));
    assert_eq!(window.read(|w, _| w.plugin_ui.dock.error.as_ref().map(|(_, error)| error.clone())).as_deref(), Some("It broke"));
}

#[test]
fn with_the_sidebar_hidden_the_title_bar_counts_the_plugins_that_need_you() {
    let (_data, app, mut window) = world(|_| {});
    fill(&app, &mut window);
    redraw(&mut window);
    assert_eq!(spot("dock-alert"), None, "the sidebar is docked");
    window.update(|w, _, cx| w.toggle_docked(cx));
    app.advance_clock(std::time::Duration::from_secs(2));
    redraw(&mut window);
    assert!(spot("dock-alert").is_some());
    // Pulls is danger and Issues warning; Usage is info, Disk success and Schedules quiet.
    window.read(|w, _| {
        assert_eq!(
            w.dock_alerts(),
            [("Plugin issues".to_owned(), "9 blocked detail".to_owned()), ("Plugin pulls".to_owned(), "#412 failing detail".to_owned())]
        );
    });
    // None that needs you: no count.
    let here = project(&window);
    say(&mut window, "pulls", Some(&here), status("ok", "success"));
    until(&app, &mut window, "pulls never calmed", |w| w.dock_alerts().len() == 1);
    assert_eq!(super::dock::alert_text(1), "1 needs you");
    // On a narrow window the count stands alone, so the page's head keeps room for its title.
    assert_eq!((super::dock::alert_shown(1, 1000.0), super::dock::alert_shown(1, 640.0)), ("1 needs you".to_owned(), "1".to_owned()));
    say(&mut window, "issues", Some(&here), status("ok", ""));
    until(&app, &mut window, "the statuses never calmed", |w| w.dock_alerts().is_empty());
    redraw(&mut window);
    assert_eq!(spot("dock-alert"), None);
}

#[test]
fn the_same_status_again_draws_nothing_and_a_new_one_draws_the_sidebar_alone() {
    let (_data, app, mut window) = world(|_| {});
    fill(&app, &mut window);
    let here = project(&window);
    let same = || status("#412 failing", "danger");
    say(&mut window, "pulls", Some(&here), same());
    settle(&app, &mut window);
    let before = drawn(&window);
    say(&mut window, "pulls", Some(&here), same());
    say(&mut window, "usage", None, status("62%", "info"));
    settle(&app, &mut window);
    assert_eq!(drawn(&window), before, "(main, title bar, sidebar) drew for a status that was already held");

    // A new value of the same tone: the sidebar draws, the other pieces don't.
    say(&mut window, "pulls", Some(&here), status("#413 failing", "danger"));
    until(&app, &mut window, "the status never changed", |w| w.plugin_ui.dock.get("pulls", Some(&w.project_key())).and_then(|s| s.value.as_deref()) == Some("#413 failing"));
    settle(&app, &mut window);
    let after = drawn(&window);
    println!("[measure] (main, title bar, sidebar) renders: held again {before:?}, changed {after:?}");
    assert_eq!((after.0, after.1), (before.0, before.1));
    assert_eq!(after.2, before.2 + 1);

    // A status for a project that isn't on screen shows nothing, so draws nothing.
    say(&mut window, "pulls", Some("/elsewhere"), status("else", "danger"));
    until_held(&app, &mut window, "pulls", Some("/elsewhere"), true);
    settle(&app, &mut window);
    assert_eq!(drawn(&window), after);
}

#[test]
fn a_status_that_changes_the_count_of_plugins_that_need_you_draws_the_title_bar_too() {
    let (_data, app, mut window) = world(|_| {});
    fill(&app, &mut window);
    // The title bar shows the count while the sidebar is hidden.
    window.update(|w, _, cx| w.toggle_docked(cx));
    app.advance_clock(std::time::Duration::from_secs(2));
    settle(&app, &mut window);
    let here = project(&window);
    let before = drawn(&window);
    say(&mut window, "pulls", Some(&here), status("fine", "success"));
    until(&app, &mut window, "the status never changed", |w| w.dock_alerts().len() == 1);
    settle(&app, &mut window);
    let after = drawn(&window);
    assert_eq!(after.0, before.0, "the main column draws nothing for it");
    // The hidden sidebar draws nothing at all.
    assert_eq!((after.1, after.2), (before.1 + 1, before.2));
}

#[test]
fn in_chat_a_plugins_page_opened_from_its_icon_lights_the_icon_and_cmd_w_closes_it() {
    let (_data, app, mut window) = world(|_| {});
    fill(&app, &mut window);
    window.update(|w, window, cx| w.set_view(super::views::View::Chat, None, window, cx));
    redraw(&mut window);
    assert_eq!(spot("dock-chip-lit:pulls"), None);
    click(&mut window, "dock-chip:pulls");
    settle(&app, &mut window);
    redraw(&mut window);
    let shown = window.read(|w, _| w.shown.active);
    let Active::Plugin(tab) = shown else { panic!("{shown:?}") };
    assert!(spot("dock-chip-lit:pulls").is_some(), "the icon of the plugin whose page is shown isn't lit");
    assert_eq!(spot("dock-chip-lit:issues"), None);

    super::tests::press(&mut window, "w");
    settle(&app, &mut window);
    assert!(window.read(|w, _| w.shown.plugin_tabs.iter().all(|candidate| candidate.id != tab)), "cmd-w didn't close the page");
    redraw(&mut window);
    assert_eq!(spot("dock-chip-lit:pulls"), None, "the icon stays lit after its page closed");
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64
}

#[test]
fn a_working_plugin_has_the_working_spinner_in_a_live_slot_and_a_quiet_one_has_none() {
    use crate::ui::live::placed;
    let (_data, app, mut window) = world(|_| {});
    let here = project(&window);
    say(&mut window, "pulls", Some(&here), json!({ "value": "2 running", "tone": "info", "working": true }));
    say(&mut window, "usage", None, status("62%", "info"));
    until_held(&app, &mut window, "pulls", Some(&here), true);
    until_held(&app, &mut window, "usage", None, true);
    settle(&app, &mut window);
    redraw(&mut window);
    assert!(placed("dock-chip-pulls").is_some(), "the working plugin's icon has no spinner");
    assert!(placed("dock-chip-usage").is_none(), "a quiet plugin's icon shows a spinner");
}

#[test]
fn a_card_row_counts_the_time_since_it_started_in_the_layer_and_shows_a_working_dot() {
    use crate::ui::live::placed;
    let (_data, app, mut window) = world(|_| {});
    let here = project(&window);
    let rows = json!([{ "label": "Build", "value": "running", "working": true, "since": now_ms() - 5_000 }, { "label": "Lint", "value": "ok" }]);
    say(&mut window, "pulls", Some(&here), json!({ "value": "1", "detail": "Running now", "working": true, "rows": rows }));
    until_held(&app, &mut window, "pulls", Some(&here), true);
    settle(&app, &mut window);
    window.update(|w, _, cx| w.dock_hover("pulls".into(), false, true, cx));
    redraw(&mut window);
    assert!(placed("dock-card-pulls").is_some(), "the card's header has no spinner");
    assert!(placed("dock-row-working-pulls-0").is_some(), "the working row has no dot");
    assert!(placed("dock-row-working-pulls-1").is_none());
    assert!(placed("dock-since-pulls-0").is_some(), "the row's time isn't in a counting slot");
    assert!(placed("dock-since-pulls-1").is_none());
    // The card is drawn after every other layer, so what moves in it draws in the layer over the popups.
    let in_popups = window.update(|_, window, _| crate::ui::slots::shown(window.window_handle().window_id(), crate::ui::live::Kind::Popups.layer()).len());
    assert_eq!(in_popups, 3, "the header's spinner, the row's dot and its count are in the popups' layer");
    let said = crate::ui::laid_lines().concat();
        assert!(["5s", "6s"].contains(&said.as_str()), "{said:?}");
}

/// A working plugin with its card open: a second's steps and the spinner's steps draw the layers and none of the pieces.
#[test]
fn clock_steps_with_a_working_plugin_and_an_open_card_draw_no_piece_again() {
    let (_data, app, mut window) = world(|_| {});
    let here = project(&window);
    let rows = json!([{ "label": "Build", "value": "running", "working": true, "since": now_ms() - 5_000 }]);
    say(&mut window, "pulls", Some(&here), json!({ "value": "1", "working": true, "rows": rows }));
    until_held(&app, &mut window, "pulls", Some(&here), true);
    settle(&app, &mut window);
    window.update(|w, _, cx| w.dock_hover("pulls".into(), false, true, cx));
    redraw(&mut window);
    let before = drawn(&window);
    for _ in 0..90 {
        app.advance_clock(crate::ui::SPIN_STEP);
        app.run_until_parked();
    }
    assert_eq!(drawn(&window), before, "(main, title bar, sidebar) drew for clock steps");
}

#[test]
fn the_same_working_status_again_draws_nothing_and_starting_to_work_draws_the_sidebar_alone() {
    let (_data, app, mut window) = world(|_| {});
    let here = project(&window);
    let working = json!({ "value": "1", "working": true });
    say(&mut window, "pulls", Some(&here), json!({ "value": "1" }));
    until_held(&app, &mut window, "pulls", Some(&here), true);
    settle(&app, &mut window);
    let before = drawn(&window);
    say(&mut window, "pulls", Some(&here), working.clone());
    settle(&app, &mut window);
    let after = drawn(&window);
    assert_eq!((after.0, after.1), (before.0, before.1), "main or the title bar drew for a plugin starting to work");
    assert!(after.2 > before.2, "the sidebar didn't show it");
    say(&mut window, "pulls", Some(&here), working);
    settle(&app, &mut window);
    assert_eq!(drawn(&window), after, "the same status drew again");
}

#[test]
fn a_cards_time_counts_in_seconds_then_minutes_then_hours() {
    use super::dock::since_text;
    assert_eq!(since_text(0, 12_900), "12s");
    assert_eq!(since_text(0, 184_000), "3m 4s");
    assert_eq!(since_text(0, 3_900_000), "1h 5m");
    assert_eq!(since_text(10_000, 0), "0s");
}

/// A plugin that never sends a status (Cyclops, Sprint board) is still in the Plugins list to open and pin, but isn't on
/// the line until you pin it.
#[test]
fn a_plugin_without_a_status_is_listed_and_can_be_pinned() {
    let (_data, app, mut window) = world(|_| {});
    say(&mut window, "disk", None, status("8 GB free", "success"));
    until_held(&app, &mut window, "disk", None, true);
    settle(&app, &mut window);
    redraw(&mut window);
    assert!(spot("dock-chip:disk").is_some());
    assert_eq!(spot("dock-chip:usage"), None, "not pinned until you pin it");
    click(&mut window, "dock-toggle");
    redraw(&mut window);
    assert!(spot("dock-row:usage").is_some(), "listed without a status");
    click(&mut window, "dock-pin:usage");
    redraw(&mut window);
    assert!(spot("dock-chip:usage").is_some(), "pinned");
}

/// Cyclops sends no status, so its pinned icon has no card; pointing at it shows the popover page its sidebar declares,
/// as the title bar button does.
#[test]
fn a_pinned_plugin_without_a_status_shows_its_popover_page_when_you_point_at_its_icon() {
    let data = Data::temp();
    data.install_script(
        "timer",
        json!({ "contributes": { "sidebars": [{ "id": "tracker", "title": "Cyclops", "page": "dist/sidebar.html", "icon": "clock",
            "popover": { "page": "dist/popover.html", "width": 360, "height": 240 } }] } }),
        &fake::script("main", || |_: &mut Cx<'_>, _: Hear<'_>| {}),
        &[("sidebar", &text_page("In the sidebar")), ("popover", &text_page("In the popover"))],
        "timer-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    until(&app, &mut window, "the plugin never started", |w| w.plugins.len() == 1);
    window.update(|w, _, _| w.prefs.dock_pins = Some(vec!["timer".to_owned()]));
    redraw(&mut window);
    let key = ("timer".to_owned(), "tracker".to_owned());
    let chip = spot("dock-chip:timer").expect("a pinned plugin with no status still has its icon");
    window.simulate_mouse_move(chip.center());
    window.draw();
    app.advance_clock(std::time::Duration::from_millis(310));
    app.run_until_parked();
    window.draw();
    window.read(|w, _| assert_eq!(w.plugin_ui.popover.open.as_ref(), Some(&key), "the popover never showed"));
    // Away from the icon and the card, it goes.
    window.simulate_mouse_move(gpui::point(gpui::px(900.0), gpui::px(10.0)));
    window.draw();
    app.advance_clock(std::time::Duration::from_millis(250));
    app.run_until_parked();
    window.read(|w, _| assert_eq!(w.plugin_ui.popover.open, None));
}

/// The times in the sidebar's Agents list are under a plugin's popover, also while the chat in front has a card open over
/// its terminals, which draws the window's layers later: they drew over the popover then.
#[test]
fn a_plugins_popover_is_over_the_agents_times_while_the_chats_card_is_over_its_terminals() {
    use crate::{
        agents::{Agent, AgentKind, AgentState},
        ui::slots::{Painted, painted},
    };
    let data = Data::temp();
    data.install_script(
        "timer",
        json!({ "contributes": { "sidebars": [{ "id": "tracker", "title": "Cyclops", "page": "dist/sidebar.html", "icon": "clock",
            "popover": { "page": "dist/popover.html", "width": 360, "height": 240 } }] } }),
        &fake::script("main", || |_: &mut Cx<'_>, _: Hear<'_>| {}),
        &[("sidebar", &text_page("In the sidebar")), ("popover", &text_page("In the popover"))],
        "timer-scope",
    );
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"] }]);
    data.install_script("chatty", json!({ "contributes": { "ui": ["agents", "terminals"], "views": views } }), &fake::idle("main"),
        &[("chat", &terminals_beside_float())], "chatty-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    until(&app, &mut window, "the plugins never started", |w| w.plugins.len() == 2);
    let page = window.update(|w, window, cx| {
        assert!(w.open_plugin_view("chatty", "chat", None, window, cx));
        let tab = w.shown.plugin_tabs.iter().find(|tab| tab.plugin == "chatty").unwrap();
        let (id, page) = (tab.id, tab.page.clone());
        w.sample_page_terminal(id, "make all", window, cx);
        page
    });
    let id = window.update(|_, window, _| window.window_handle().window_id());
    until(&app, &mut window, "the terminal never showed", |_| !crate::ui::slots::shown(id, crate::page::TERMINALS).is_empty());
    let started = now_ms() as u64 - 3_600_000;
    window.update(|w, _, _| {
        w.prefs.dock_pins = Some(vec!["timer".to_owned()]);
        w.agents.insert(77, Agent {
            pane_id: "77".into(), space_id: w.project_key(), pid: 1, kind: AgentKind::Claude, session_id: None,
            name: Some("Fix checkout".into()), state: AgentState::Working, waiting_for: None, args: Vec::new(), launcher: None,
            started_at: started, state_since: Some(started), direct: true, summary: None, weak_name: false, claude_dir: None,
        });
    });
    redraw(&mut window);
    window.simulate_mouse_move(spot("dock-chip:timer").expect("the plugin's icon").center());
    window.draw();
    app.advance_clock(std::time::Duration::from_millis(310));
    settle(&app, &mut window);
    let popover = Painted::Cover(gpui::size(gpui::px(360.0), gpui::px(240.0)));
    let age = Painted::Live("agent-age-77".into());
    for card in [false, true] {
        if card {
            assert!(window.update(|_, _, cx| page.read(cx).press("Usage", 0)));
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !window.read(|_, cx| page.read(cx).covers_terminals()) {
                assert!(std::time::Instant::now() < deadline, "the chat's card never opened");
                std::thread::sleep(std::time::Duration::from_millis(5));
                settle(&app, &mut window);
            }
        }
        // Every piece painted anew: one drawn from its cache notes nothing. The update draws the window as it ends.
        window.update(|_, window, _| window.refresh());
        let painted = painted();
        let at = |what: &Painted| painted.iter().position(|painted| painted == what).unwrap_or_else(|| panic!("card {card}: no {what:?} in {painted:?}"));
        assert!(at(&age) < at(&popover), "card {card}: the agent's time is drawn over the popover: {painted:?}");
    }
}

/// Twelve plugins that all say something for every project: more rows than the Plugins list shows at once.
fn crowded() -> (Data, TestApp, TestAppWindow<Workspace>) {
    let data = Data::temp();
    let ids: Vec<String> = (0..12).map(|n| format!("crowd{n:02}")).collect();
    for id in &ids {
        install(&data, id, "server");
    }
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    until(&app, &mut window, "the plugins never started", |w| w.plugins.len() == ids.len());
    for id in &ids {
        say(&mut window, id, None, status("fine", "info"));
    }
    until_held(&app, &mut window, &ids[11], None, true);
    settle(&app, &mut window);
    (data, app, window)
}

fn open_list(app: &TestApp, window: &mut TestAppWindow<Workspace>) {
    click(window, "dock-toggle");
    app.advance_clock(crate::ui::motion::POPUP_IN * 3);
    app.run_until_parked();
    redraw(window);
}

/// What the user sees on opening the list and looking at it: no hover, no scroll, no redraw asked for.
#[test]
fn a_list_just_opened_shows_its_bottom_shade_without_a_scroll_or_a_pointer() {
    let (_data, app, mut window) = crowded();
    click(&mut window, "dock-toggle");
    app.advance_clock(crate::ui::motion::POPUP_IN * 3);
    app.run_until_parked();
    window.draw();
    assert!(spot("dock-row:crowd02").is_some(), "the list is open");
    assert!(spot("dock-list-fade-bottom").is_some(), "rows run on below, and nothing says so");
}

#[test]
fn a_list_that_runs_on_past_its_height_is_shaded_where_rows_run_on() {
    let (_data, app, mut window) = crowded();
    open_list(&app, &mut window);
    assert!(spot("dock-list-fade-bottom").is_some(), "rows run on below the last one shown");
    assert!(spot("dock-list-fade-top").is_none(), "nothing above the first");

    let over = spot("dock-row:crowd02").expect("the list is open").center();
    let mut steps = Vec::new();
    for delta in [-50.0, -50.0, -10_000.0] {
        let before = drawn(&window);
        crate::ui::forget_spots();
        window.simulate_scroll(over, gpui::point(gpui::px(0.0), gpui::px(delta)));
        let after = drawn(&window);
        steps.push([after.0 - before.0, after.1 - before.1, after.2 - before.2]);
        if steps.len() == 1 {
            assert!(spot("dock-list-fade-top").is_some(), "off the top, rows run on above");
            assert!(spot("dock-list-fade-bottom").is_some(), "and below");
        }
    }
    println!("[measure] renders (main, title bar, sidebar) per wheel step: {steps:?}");
    assert_eq!(steps[0], steps[1], "a shade appearing drew more than the wheel step does");
    assert_eq!(steps[1], steps[2], "a shade going drew more than the wheel step does");
    assert!(spot("dock-list-fade-top").is_some(), "scrolled to the end, rows run on above");
    assert!(spot("dock-list-fade-bottom").is_none(), "and none below");
}

#[test]
fn a_short_list_is_not_shaded() {
    let (_data, app, mut window) = world(|_| {});
    fill(&app, &mut window);
    open_list(&app, &mut window);
    assert!(spot("dock-row:usage").is_some());
    assert!(spot("dock-list-fade-bottom").is_none());
    assert!(spot("dock-list-fade-top").is_none());
}
