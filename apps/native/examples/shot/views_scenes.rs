//! The Chat and Terminals views: the switch in the title bar, Chat's project bar in its row (or a page's own head there),
//! and Chat's empty state.
use super::*;

/// `-- <out-dir> views-<scene>[-light]`: `chat-sections` (Chat with Schedules and others counted under every project, one pointed at, then hidden), `rows` (the project rows' badge values, hovering a row, a hidden row and its "Show N hidden", in Terminals and Chat, see `rows`), `dock` (the plugin line with the card of a plugin for the project; in Light, a dev server's), `dock-drawer` (its Plugins list open), `hidden-alert` (the sidebar hidden, two plugins need you), `terminals`, `chat`, `chat-hidden-sidebar`, `chat-empty`, `chat-rail` (the project tabs rail on: the blank Chat view with two running terminals, one of them pressed and shown alone, and a chat) or `settings` (Settings, General, with the Feature previews card), at 1000 and 640 points.
pub(super) fn views(cx: &mut VisualTestAppContext, base: &Config, out: &Path, scene: &str) {
    let scene = scene.trim_end_matches("-light");
    if scene == "rows" {
        return rows(cx, base, out);
    }
    if scene == "chat-sections" {
        return chat_sections(cx, base, out);
    }
    if scene.starts_with("dock") || scene == "hidden-alert" {
        return dock(cx, base, out, scene);
    }
    if scene.starts_with("chat-crumbs") {
        return crumbs(cx, base, out, scene);
    }
    if scene == "chat-rail" {
        return chat_rail(cx, base, out);
    }
    // Chat over a chat-like page, whose slim header is its head: one top row, with Open in <editor> at its end.
    let headed = matches!(scene, "chat" | "chat-hidden-sidebar");
    let data = Data::temp();
    if headed {
        data.install("demo", WINGS_VERSION, true, true, Approval::Current, "shot");
        board_plugins(&data);
    }
    for width in [1000.0, 640.0] {
        let mut config = base.clone();
        if headed {
            config.plugins = Some(data.paths());
            config.editors = Some(vec![
                wings_editors::EditorView { id: "code".into(), name: "VS Code".into() },
                wings_editors::EditorView { id: "zed".into(), name: "Zed".into() },
            ]);
        }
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
                name if headed => {
                    w.shot_view(true, Some(("claude-chat", "chat")), name.ends_with("hidden-sidebar"), window, cx);
                    // The chat of the sidebar's first row, which that row marks as the one open.
                    w.open_plugin_view("claude-chat", "chat", Some(serde_json::json!({ "resume": "s1" })), window, cx);
                }
                name => w.shot_view(name.starts_with("chat"), Some(("demo", "fixture")), name.ends_with("hidden-sidebar"), window, cx),
            })
            .unwrap();
        if scene == "settings" {
            cx.simulate_keystrokes(window, "cmd-,");
        }
        settle(cx, window, Duration::from_millis(800));
        let light = if std::env::var("SHOT_THEME").is_ok_and(|name| name == "light") { "-light" } else { "" };
        save(cx, window, &out.join(format!("views-{scene}{light}-{width}.png")));
        // The head's Open in with its editors' menu open: the chevron, or the one icon in a narrow head.
        if scene == "chat" {
            let opener = if wings_native::ui::spot_at("open-in-menu").is_some() { "open-in-menu" } else { "open-in-editor" };
            click(cx, window, spot(opener));
            settle(cx, window, Duration::from_millis(400));
            save(cx, window, &out.join(format!("views-{scene}-editors{light}-{width}.png")));
        }
        // The footer's theme button with its menu open, in Terminals (`theme`) and in Chat (`chat-theme`).
        if scene.ends_with("theme") {
            click(cx, window, spot("theme-switch"));
            settle(cx, window, Duration::from_millis(400));
            save(cx, window, &out.join(format!("views-{scene}-menu{light}-{width}.png")));
        }
        if scene == "settings" {
            click(cx, window, spot("settings-nav:Experimental"));
            settle(cx, window, Duration::from_millis(600));
            save(cx, window, &out.join(format!("views-{scene}-experimental{light}-{width}.png")));
        }
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}

fn chat_rail(cx: &mut VisualTestAppContext, base: &Config, out: &Path) {
    let data = Data::temp();
    data.install("demo", WINGS_VERSION, true, true, Approval::Current, "shot");
    board_plugins(&data);
    for width in [1000.0, 640.0] {
        let mut config = base.clone();
        config.plugins = Some(data.paths());
        let handle = cx
            .open_offscreen_window(size(px(width), px(640.0)), move |window, cx| cx.new(|cx| Workspace::new(config, window, cx)))
            .expect("open an offscreen window");
        let window: AnyWindowHandle = handle.into();
        settle(cx, window, Duration::from_millis(1500));
        let name = |stage: &str| out.join(format!("views-chat-rail-{stage}-{width}.png"));
        handle
            .update(cx, |w, window, cx| {
                w.shot_chat_rail(cx);
                w.shot_chat_blank(window, cx);
            })
            .unwrap();
        settle(cx, window, Duration::from_millis(800));
        handle.update(cx, |w, _, cx| w.shot_chat_rail_running(cx)).unwrap();
        wait_fake(cx, window, Duration::from_millis(50));
        save(cx, window, &name("blank"));
        // The head's pill with its menu of the project's tabs open.
        click(cx, window, spot("tab-head-pill"));
        settle(cx, window, Duration::from_millis(400));
        save(cx, window, &name("menu"));
        click(cx, window, spot("tab-head-pill"));
        wait_fake(cx, window, Duration::from_millis(300));
        handle.update(cx, |w, window, cx| w.shot_press_rail_terminal(1, window, cx)).unwrap();
        settle(cx, window, Duration::from_millis(800));
        save(cx, window, &name("terminal"));
        handle
            .update(cx, |w, window, cx| {
                w.shot_view(true, Some(("claude-chat", "chat")), false, window, cx);
                w.open_plugin_view("claude-chat", "chat", Some(serde_json::json!({ "resume": "s1" })), window, cx);
            })
            .unwrap();
        settle(cx, window, Duration::from_millis(800));
        save(cx, window, &name("chat"));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}

/// The plugins the Chat view's board shows: the chat plugin with four chats under the project (a Claude one that waits
/// for you and is open, an OpenCode one at work, two with their age), and Issues and Pull requests with their counts and
/// a mark in the footer's plugin line.
fn board_plugins(data: &Data) {
    let rows = |count: usize, args: bool| -> serde_json::Value {
        (0..count).map(|n| serde_json::json!({ "id": format!("r{n}"), "label": format!("Row {n}"), "open": { "view": "board", "args": if args { serde_json::json!({ "n": n }) } else { serde_json::Value::Null } } })).collect()
    };
    let chats = serde_json::json!([
        { "id": "s1", "label": "Round the discount in cents", "mark": "claude", "status": "waiting", "open": { "view": "chat", "args": { "resume": "s1" } } },
        { "id": "s2", "label": "Sort the export columns", "mark": "opencode", "status": "working", "open": { "view": "chat", "args": { "resume": "s2" } } },
        { "id": "s3", "label": "Release notes for 0.2.179", "mark": "claude", "badge": { "text": "2h" }, "open": { "view": "chat", "args": { "resume": "s3" } } },
        { "id": "s4", "label": "Explain the page cache", "mark": "opencode", "badge": { "text": "1d" }, "open": { "view": "chat", "args": { "resume": "s4" } } },
    ]);
    let main = |sections: Vec<(&'static str, serde_json::Value)>, status: serde_json::Value| {
        fake::script("main", move || {
            let (sections, status) = (sections.clone(), status.clone());
            move |cx: &mut Cx<'_>, hear: Hear<'_>| {
                let Hear::Deliver("projects", _, text) = hear else { return };
                let projects: serde_json::Value = serde_json::from_str(text).unwrap();
                if !status.is_null() {
                    cx.call("setDockStatus", serde_json::json!({ "projectId": null, "status": status }));
                }
                for project in projects.as_array().into_iter().flatten() {
                    for (section, rows) in &sections {
                        cx.call("setProjectSection", serde_json::json!({ "projectId": project["id"], "sectionId": section, "rows": rows }));
                    }
                }
            }
        })
    };
    data.install_script(
        "claude-chat",
        serde_json::json!({ "contributes": {
            "views": [{ "id": "chat", "title": "Claude chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }],
            "projectSections": [{ "id": "chats", "title": "Chats", "new": { "view": "chat", "label": "New chat" } }],
        } }),
        &main(vec![("chats", chats)], serde_json::Value::Null),
        &[("chat", &head_chat_page())],
        "shot",
    );
    let go = serde_json::json!([{ "id": "open", "label": "Open", "primary": true }]);
    for (id, name, icon, count, status) in [
        ("issues", "Issues", "kanban", 25, serde_json::json!({ "value": "2 in review", "tone": "warning", "detail": "2 in review", "actions": go })),
        ("pulls", "Pull requests", "git-branch", 2, serde_json::json!({ "value": "Checks pass", "tone": "success", "detail": "Checks pass", "actions": go })),
    ] {
        data.install_script(
            id,
            serde_json::json!({ "name": name, "contributes": {
                "views": [{ "id": "board", "title": name, "page": "dist/board.html", "opens": ["tab"], "icon": icon }],
                "projectSections": [{ "id": id, "title": name, "all": "board" }],
            } }),
            &main(vec![(id, rows(count, false))], status),
            &[("board", &fake::idle("page"))],
            "shot",
        );
    }
}

/// `-- <out-dir> views-chat-crumbs[-light]` (a chat, then an artifact tab opened beside it and shown, with the head's pill and project name), `views-chat-crumbs-head`
/// (a subagent chat with a head, opened beside the chat), `views-chat-crumbs-deep` (five tabs deep),
/// each also with `-hidden-sidebar`: the Chat view's head for a page opened from a chat, at 1000 and 640 points.
fn crumbs(cx: &mut VisualTestAppContext, base: &Config, out: &Path, scene: &str) {
    let scene = scene.trim_end_matches("-light");
    let hidden = scene.ends_with("-hidden-sidebar");
    let kind = scene.trim_end_matches("-hidden-sidebar");
    let data = Data::temp();
    data.install("demo", WINGS_VERSION, true, true, Approval::Current, "shot");
    let view = |id: &str, title: &str| serde_json::json!({ "id": id, "title": title, "page": format!("dist/{id}.html"), "opens": ["tab"], "multiple": true });
    let artifact = fake::page("page", |_| {
        let text = |id: u64, words: &str| serde_json::json!({ "id": id, "type": "Text", "children": [{ "id": id + 1000, "type": "#text", "text": words }] });
        serde_json::json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Page", "children": [
            { "id": 30, "type": "Slot", "props": { "name": "body" }, "children": [text(20, "Release plan"), text(21, "Ship the Chat view's breadcrumbs behind the preview.")] }] }] })
    });
    data.install_script(
        "chatty",
        serde_json::json!({ "contributes": { "views": [view("chat", "Claude chat"), view("sub", "Subagent"), view("artifact", "Artifact")] } }),
        &fake::idle("main"),
        &[("chat", &head_chat_page()), ("sub", &head_chat_page()), ("artifact", &artifact)],
        "shot",
    );
    let chain: Vec<(&str, &str, &str)> = match kind {
        "chat-crumbs-head" => vec![("chatty", "chat", "Make the top row one row"), ("chatty", "sub", "Explore: where the head draws")],
        "chat-crumbs-deep" => vec![
            ("chatty", "chat", "Make the top row one row"),
            ("chatty", "sub", "Plan the breadcrumbs"),
            ("chatty", "sub", "Explore: where tabs open"),
            ("chatty", "sub", "Review the draw counts"),
            ("chatty", "artifact", "Release plan, with a long title that gets cut"),
        ],
        _ => vec![("chatty", "chat", "Make the top row one row"), ("chatty", "artifact", "Release plan")],
    };
    for width in [1000.0, 640.0] {
        let mut config = base.clone();
        config.plugins = Some(data.paths());
        config.editors = Some(vec![wings_editors::EditorView { id: "code".into(), name: "VS Code".into() }]);
        let handle = cx
            .open_offscreen_window(size(px(width), px(640.0)), move |window, cx| cx.new(|cx| Workspace::new(config, window, cx)))
            .expect("open an offscreen window");
        let window: AnyWindowHandle = handle.into();
        settle(cx, window, Duration::from_millis(1500));
        let chain = chain.clone();
        handle.update(cx, |w, window, cx| w.shot_crumbs(&chain, hidden, window, cx)).unwrap();
        settle(cx, window, Duration::from_millis(800));
        let light = if std::env::var("SHOT_THEME").is_ok_and(|name| name == "light") { "-light" } else { "" };
        save(cx, window, &out.join(format!("views-{scene}{light}-{width}.png")));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}

/// A page that starts with a slim `Bar` as the chat's header does: a status dot and a long title, then icon buttons. Under it a few lines and a message box.
fn head_chat_page() -> String {
    let text = |id: u64, words: &str| serde_json::json!({ "id": id, "type": "Text", "children": [{ "id": id + 1000, "type": "#text", "text": words }] });
    let button = |id: u64, label: &str, glyph: &str| serde_json::json!({ "id": id, "type": "Button", "props": { "variant": "ghost", "size": "icon-sm", "label": label },
        "children": [{ "id": id + 1000, "type": "Icon", "props": { "name": glyph, "size": 16 } }] });
    fake::page("page", move |_| {
        let title = serde_json::json!({ "id": 3, "type": "Row", "props": { "gap": "m", "align": "center", "grow": true }, "children": [
            { "id": 4, "type": "Dot", "props": { "state": "idle" } },
            { "id": 5, "type": "Text", "props": { "weight": "strong", "truncate": true }, "children": [{ "id": 1005, "type": "#text", "text": "Make the Chat view's top row one row, with the page's own header level with the sidebar's nav row" }] }] });
        let actions = serde_json::json!({ "id": 6, "type": "Row", "props": { "gap": "xs", "align": "center" }, "children": [
            button(7, "Mode", "chevron-down"), button(8, "Search", "check"), button(9, "Past sessions", "copy"), button(10, "New chat", "claude"), button(11, "More", "trash")] });
        let head = serde_json::json!({ "id": 2, "type": "Bar", "props": { "variant": "slim", "edge": "bottom" }, "children": [
            { "id": 12, "type": "Row", "props": { "gap": "m", "align": "center" }, "children": [title, actions] }] });
        let body = vec![head, text(20, "You: put the page's header in the title row."), text(21, "Claude: done, the header is the window's top row."),
            serde_json::json!({ "id": 22, "type": "Stack", "props": { "grow": true }, "children": [] }),
            serde_json::json!({ "id": 23, "type": "TextInput", "props": { "label": "Message", "value": "" } })];
        serde_json::json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Page", "props": { "flush": true }, "children": [
            { "id": 30, "type": "Slot", "props": { "name": "body" }, "children": body }] }] })
    })
}

/// `-- <out-dir> views-rows[-light]`: the sidebar's project rows with the preview on. Terminals view with its terminal
/// rows (a shell, an agent that needs you, a working one) above the plugin rows, whose badge values are in a danger, a
/// warning, a success, an info and a neutral tone; then a row pointed at with its hide button, a project with a hidden
/// row and its "Show 4 hidden" row, and the Chat view.
fn rows(cx: &mut VisualTestAppContext, base: &Config, out: &Path) {
    let data = rows_data();
    let light = std::env::var("SHOT_THEME").is_ok_and(|name| name == "light");
    let light = if light { "-light" } else { "" };
    rows_windows(cx, base, out, &data, light);
}

/// `-- <out-dir> views-chat-sections[-light]`: Chat, where every project counts its sections (Schedules among them);
/// a line pointed at has the hide button where its count was, and hiding it leaves "Show 1 hidden".
fn chat_sections(cx: &mut VisualTestAppContext, base: &Config, out: &Path) {
    let data = rows_data();
    let light = if std::env::var("SHOT_THEME").is_ok_and(|name| name == "light") { "-light" } else { "" };
    for width in [1000.0, 640.0] {
        let mut config = base.clone();
        config.plugins = Some(data.paths());
        let handle = cx
            .open_offscreen_window(size(px(width), px(640.0)), move |window, cx| cx.new(|cx| Workspace::new(config, window, cx)))
            .expect("open an offscreen window");
        let window: AnyWindowHandle = handle.into();
        settle(cx, window, Duration::from_millis(1500));
        let name = |stage: &str| out.join(format!("views-chat-sections-{stage}{light}-{width}.png"));
        handle.update(cx, |w, window, cx| w.shot_view(true, Some(("demo", "fixture")), false, window, cx)).unwrap();
        settle(cx, window, Duration::from_millis(800));
        save(cx, window, &name("chat"));
        mouse_move(cx, window, spot("section-toggle:lists:sched"), false);
        wait(cx, window, Duration::from_millis(200));
        save(cx, window, &name("hover"));
        let hide = wings_native::ui::spot_names().into_iter().find(|name| name.starts_with("section-hide-line:") && name.ends_with(":lists:sched")).expect("the hide button");
        click(cx, window, spot(&hide));
        wait_fake(cx, window, Duration::from_millis(100));
        save(cx, window, &name("after-click"));
        mouse_move(cx, window, point(px(width - 20.0), px(620.0)), false);
        wait_fake(cx, window, Duration::from_millis(100));
        save(cx, window, &name("hidden"));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}

fn rows_data() -> Data {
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
    data
}

fn rows_windows(cx: &mut VisualTestAppContext, base: &Config, out: &Path, data: &Data, light: &str) {
    for width in [1000.0, 640.0] {
        let mut config = base.clone();
        config.plugins = Some(data.paths());
        // Tall enough for the project's terminals, its four sections and "Show 4 hidden" above the Agents list and the
        // plugin line: the rows below the fold can't be pointed at or clicked.
        let handle = cx
            .open_offscreen_window(size(px(width), px(900.0)), move |window, cx| cx.new(|cx| Workspace::new(config, window, cx)))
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

/// `-- <out-dir> views-dock[-light]`, `views-dock-working[-light]`, `views-dock-drawer` and `views-hidden-alert`: the plugin line above the sidebar's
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
    let mut plugins = [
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
    // `dock-working`: the pull requests plugin has checks running (a row counting from when they began), and the dev server
    // plugin is starting one: their icons turn and their cards keep time.
    if scene == "dock-working" {
        let began = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_millis() as i64);
        let working = |label: &str, value: &str, ago: i64| serde_json::json!({ "label": label, "value": value, "tone": "info", "working": true, "since": began - ago });
        plugins[0].4 = serde_json::json!({ "value": ":5173", "tone": "success", "working": true, "detail": "vite is starting",
            "rows": [working("vite :5173", "Starting", 7_000)], "actions": go("Stop") });
        plugins[3].4 = serde_json::json!({ "value": "#409 running", "tone": "info", "working": true, "detail": "#409 has checks running",
            "rows": [row("#412 Tap on links", "2 failing", "danger"), working("#409 GPUI 0.3.15", "Running", 134_000), row("#405 Share 0.3.0", "In review", "")],
            "actions": go("Re-run failed") });
    }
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
                // The card's spinners and counts are drawn by the window's layers, which step on the clock.
                wait(cx, window, Duration::from_millis(300));
            }
        }
        save(cx, window, &out.join(format!("views-{scene}{theme}-{width}.png")));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}
