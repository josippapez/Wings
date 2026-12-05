//! The Chat and Terminals views: the switch in the title bar, Chat's project bar in its row, and Chat's empty state.
use super::*;

/// `-- <out-dir> views-<scene>[-light]`: `rows` (the project rows' badge values, hovering a row, a hidden row and its "Show N hidden", in Terminals and Chat, see `rows`), `terminals`, `chat`, `chat-hidden-sidebar`, `chat-empty` or `settings` (Settings, General, with the Feature previews card), at 1000 and 640 points.
pub(super) fn views(cx: &mut VisualTestAppContext, base: &Config, out: &Path, scene: &str) {
    let scene = scene.trim_end_matches("-light");
    if scene == "rows" {
        return rows(cx, base, out);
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
