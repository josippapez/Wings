//! The Chat and Terminals views: the switch in the title bar, Chat's project bar in its row, and Chat's empty state.
use super::*;

/// `-- <out-dir> views-<scene>[-light]`: `rows` (the project rows' badge values, hovering a row, a hidden row and its "Show N hidden", in Terminals and Chat, see `rows`), `dock` (the plugin line with the card of a plugin for the project; in Light, a dev server's), `dock-drawer` (its Plugins list open), `hidden-alert` (the sidebar hidden, two plugins need you), `terminals`, `chat`, `chat-hidden-sidebar`, `chat-empty` or `settings` (Settings, General, with the Feature previews card), at 1000 and 640 points.
pub(super) fn views(cx: &mut VisualTestAppContext, base: &Config, out: &Path, scene: &str) {
    let scene = scene.trim_end_matches("-light");
    if scene == "rows" {
        return rows(cx, base, out);
    }
    if scene.starts_with("dock") || scene == "hidden-alert" {
        return dock(cx, base, out, scene);
    }
    for width in [1000.0, 640.0] {
        let config = base.clone();
        let height = if scene == "settings" { 1000.0 } else { 640.0 };
        let handle = cx
            .open_offscreen_window(size(px(width), px(height)), move |window, cx| {
                cx.new(|cx| Workspace::new(config, window, cx))
            })
            .expect("open an offscreen window");
        let window: AnyWindowHandle = handle.into();
        settle(cx, window, Duration::from_millis(1500));
        let name = scene.to_owned();
        handle
            .update(cx, |w, window, cx| match name.as_str() {
                "chat-empty" => w.shot_chat_blank(window, cx),
                "settings" => w.shot_view(false, None, false, window, cx),
                name => w.shot_view(name.starts_with("chat"), Some(("demo", "fixture")), name.ends_with("hidden-sidebar"), window, cx),
            })
            .unwrap();
        if scene == "settings" {
            cx.simulate_keystrokes(window, "cmd-,");
        }
        settle(cx, window, Duration::from_millis(800));
        let light = if std::env::var("SHOT_THEME").is_ok_and(|name| name == "light") { "-light" } else { "" };
        save(cx, window, &out.join(format!("views-{scene}{light}-{width}.png")));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}

/// `-- <out-dir> views-rows[-light]`: the sidebar's project rows with the preview on. Terminals view with its terminal
/// rows (a shell, an agent that needs you, a working one) above the plugin rows, whose badge values are in a danger, a
/// warning, a success, an info and a neutral tone; then a row pointed at with its hide button, a project with a hidden
/// row and its "Show 4 hidden" row, and the Chat view.
fn rows(cx: &mut VisualTestAppContext, base: &Config, out: &Path) {
    let main = fake::script("main", || {
        |cx: &mut Cx<'_>, hear: Hear<'_>| {
            let Hear::Deliver("projects", _, text) = hear else { return };
            let projects: serde_json::Value = serde_json::from_str(text).unwrap();
            let lists: [(&str, &str, &str, &str); 6] = [
                ("pulls", "Tap on links", "#412 failing", "danger"),
                ("issues", "Blank first artifact tab", "9 blocked", "warning"),
                ("dev", "vite", ":5173", "success"),
                ("reviews", "Needs your review of the sidebar rows and the long label", "2 open", "info"),
                ("sched", "Nightly cleanup", "None", "neutral"),
                ("usage", "5-hour limit", "62%", "neutral"),
            ];
            for (at, project) in projects.as_array().into_iter().flatten().enumerate() {
                for (section, label, badge, tone) in lists.iter().take(if at == 0 { 6 } else { 1 }) {
                    let rows = [serde_json::json!({ "id": format!("{section}0"), "label": label, "badge": { "text": badge, "tone": tone }, "open": { "view": "board" } })];
                    cx.call("setProjectSection", serde_json::json!({ "projectId": project["id"], "sectionId": section, "rows": rows }));
                }
            }
        }
    });
    let data = Data::temp();
    data.install("demo", WINGS_VERSION, true, true, Approval::Current, "shot");
    data.install_script(
        "lists",
        serde_json::json!({ "contributes": {
            "views": [{ "id": "board", "title": "Board", "page": "dist/board.html", "opens": ["tab"] }],
            "projectSections": [
                { "id": "pulls", "title": "Pull requests", "all": "board" },
                { "id": "issues", "title": "Issues", "all": "board" },
                { "id": "dev", "title": "Dev server", "all": "board" },
                { "id": "reviews", "title": "Reviews", "all": "board" },
                { "id": "sched", "title": "Schedules", "all": "board" },
                { "id": "usage", "title": "Usage", "all": "board" },
            ],
        } }),
        &main,
        &[("board", &fake::idle("page"))],
        "shot",
    );
    let light = if std::env::var("SHOT_THEME").is_ok_and(|name| name == "light") { "-light" } else { "" };
    for width in [1000.0, 640.0] {
        let mut config = base.clone();
        config.plugins = Some(data.paths());
        let handle = cx
            .open_offscreen_window(size(px(width), px(640.0)), move |window, cx| cx.new(|cx| Workspace::new(config, window, cx)))
            .expect("open an offscreen window");
        let window: AnyWindowHandle = handle.into();
        settle(cx, window, Duration::from_millis(1500));
        let name = |stage: &str| out.join(format!("views-rows-{stage}{light}-{width}.png"));
        handle
            .update(cx, |w, window, cx| {
                w.shot_view(false, Some(("demo", "fixture")), false, window, cx);
                w.shot_terminal_rows(window, cx);
            })
            .unwrap();
        settle(cx, window, Duration::from_millis(800));
        handle.update(cx, |w, _, cx| w.shot_terminal_agents(cx)).unwrap();
        wait_fake(cx, window, Duration::from_millis(50));
        save(cx, window, &name("terminals"));
        // A row pointed at: its hide button takes the place of its value.
        mouse_move(cx, window, spot("section-badge:issues0"), false);
        wait(cx, window, Duration::from_millis(200));
        save(cx, window, &name("hover"));
        // Hiding it and three more leaves "Show 4 hidden" at the foot of the project's rows.
        for hide in ["issues0", "dev0", "reviews0", "sched0"] {
            click(cx, window, spot(&format!("section-hide:{hide}")));
            wait_fake(cx, window, Duration::from_millis(100));
        }
        mouse_move(cx, window, point(px(width - 20.0), px(620.0)), false);
        wait_fake(cx, window, Duration::from_millis(100));
        save(cx, window, &name("hidden"));
        click(cx, window, spot("sections-restore"));
        wait_fake(cx, window, Duration::from_millis(100));
        handle.update(cx, |w, window, cx| w.shot_view(true, Some(("demo", "fixture")), false, window, cx)).unwrap();
        settle(cx, window, Duration::from_millis(600));
        save(cx, window, &name("chat"));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}

/// A plugin whose main says `status` as its status in the plugin line: for every project when `global`, else for each
/// project it is told of.
fn dock_main(global: bool, status: serde_json::Value) -> String {
    fake::script("main", move || {
        let status = status.clone();
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            let Hear::Deliver("projects", _, text) = hear else { return };
            let projects: serde_json::Value = serde_json::from_str(text).unwrap();
            if global {
                cx.call("setDockStatus", serde_json::json!({ "projectId": null, "status": status }));
            }
            for project in projects.as_array().into_iter().flatten().filter(|_| !global) {
                cx.call("setDockStatus", serde_json::json!({ "projectId": project["id"], "status": status }));
            }
        }
    })
}

/// `-- <out-dir> views-dock[-light]`, `views-dock-drawer` and `views-hidden-alert`: the plugin line above the sidebar's
/// footer in the Chat view, with six plugins that have a status. `dock`: the card of the pull requests plugin (a dev
/// server's in Light) shown while the pointer is on its icon. `dock-drawer`: the Plugins list open, with the plugins
/// for every project and for the project, four of them pinned. `hidden-alert`: the sidebar hidden and "2 need you" by
/// the view switch, with its tooltip.
fn dock(cx: &mut VisualTestAppContext, base: &Config, out: &Path, scene: &str) {
    let light = std::env::var("SHOT_THEME").is_ok_and(|name| name == "light");
    let two = scene == "hidden-alert";
    let row = |label: &str, value: &str, tone: &str| serde_json::json!({ "label": label, "value": value, "tone": tone });
    let go = |second: &str| serde_json::json!([{ "id": "open", "label": "Open", "primary": true }, { "id": "second", "label": second }]);
    let data = Data::temp();
    data.install("demo", WINGS_VERSION, true, true, Approval::Current, "shot");
    let plugins = [
        ("dev", "Dev servers", "server", false, serde_json::json!({ "value": ":5173", "tone": "success", "detail": "vite on :5173",
            "rows": [row("vite :5173", "Running", "success")], "actions": go("Stop") })),
        ("disk", "Disk", "activity", true, serde_json::json!({ "value": "8 GB free", "tone": if two { "" } else { "warning" }, "detail": "8 GB free" })),
        ("issues", "Issues", "kanban", false, serde_json::json!({ "value": "9 blocked", "tone": "warning", "detail": "27 in progress, 9 blocked",
            "rows": [row("Blank first artifact tab", "Blocked", "warning"), row("Project page widgets", "In progress", ""), row("Tap on links", "Done", "success")],
            "actions": go("New issue") })),
        ("pulls", "Pull requests", "git-branch", false, serde_json::json!({ "value": "#412 failing", "tone": "danger", "detail": "#412 has 2 failing checks",
            "rows": [row("#412 Tap on links", "2 failing", "danger"), row("#409 GPUI 0.3.15", "Passing", "success"), row("#405 Share 0.3.0", "In review", "")],
            "actions": go("Re-run failed") })),
        ("sched", "Schedules", "clock", true, serde_json::json!({ "value": "Next 9:00", "detail": "Next run at 9:00" })),
        ("usage", "Usage", "gauge", true, serde_json::json!({ "value": if two { "62%" } else { "91%" }, "tone": if two { "info" } else { "danger" },
            "detail": if two { "62% of the 5-hour limit" } else { "91% of the 5-hour limit" },
            "rows": [row("5-hour limit", if two { "62%" } else { "91%" }, if two { "" } else { "danger" }), row("This week", "48%", ""), row("Resets at", "17:40", "")],
            "actions": serde_json::json!([{ "id": "open", "label": "Open", "primary": true }]) })),
    ];
    for (id, name, icon, global, status) in plugins {
        data.install_script(
            id,
            serde_json::json!({ "name": name, "contributes": { "views": [{ "id": "board", "title": name, "page": "dist/board.html", "opens": ["tab"], "icon": icon }] } }),
            &dock_main(global, status),
            &[("board", &fake::idle("page"))],
            "shot",
        );
    }
    let theme = if light { "-light" } else { "" };
    for width in [1000.0, 640.0] {
        let mut config = base.clone();
        config.plugins = Some(data.paths());
        let handle = cx
            .open_offscreen_window(size(px(width), px(640.0)), move |window, cx| cx.new(|cx| Workspace::new(config, window, cx)))
            .expect("open an offscreen window");
        let window: AnyWindowHandle = handle.into();
        settle(cx, window, Duration::from_millis(1500));
        handle.update(cx, |w, window, cx| w.shot_view(true, Some(("demo", "fixture")), two, window, cx)).unwrap();
        settle(cx, window, Duration::from_millis(1200));
        match scene {
            "dock-drawer" => {
                click(cx, window, spot("dock-toggle"));
                mouse_move(cx, window, point(px(width - 20.0), px(300.0)), false);
                wait_fake(cx, window, Duration::from_millis(300));
            }
            "hidden-alert" => {
                mouse_move(cx, window, spot("dock-alert"), false);
                wait(cx, window, Duration::from_millis(900));
            }
            _ => {
                mouse_move(cx, window, spot(if light { "dock-chip:dev" } else { "dock-chip:pulls" }), false);
                wait_fake(cx, window, Duration::from_millis(300));
            }
        }
        save(cx, window, &out.join(format!("views-{scene}{theme}-{width}.png")));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}
