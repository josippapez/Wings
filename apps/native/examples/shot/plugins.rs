//! Installing plugins, dropping one, a plugin's modal and its terminals.
use super::*;

pub(super) fn plugins_install(cx: &mut VisualTestAppContext, base: &Config, out: &Path) {
    let data = Data::temp();
    data.install("demo", WINGS_VERSION, true, true, Approval::Current, "shot");
    data.install_script(
        "tracker",
        serde_json::json!({ "name": "Pull requests", "version": "1.2.0", "description": "Shows each pane's pull request and its checks.",
            "permissions": { "exec": ["gh pr view", "gh pr checks"], "notify": true, "fetch": ["https://api.github.com/"] },
            "contributes": { "ui": ["badges"], "mcpTools": [{ "name": "pr_status" }],
                "projectSections": [{ "id": "prs", "title": "Pull requests" }] } }),
        &fake::idle("main"),
        &[],
        "tracker-scope",
    );
    data.install_script(
        "notes",
        serde_json::json!({ "name": "Notes", "version": "0.3.0", "description": "Keeps notes beside each project.",
            "permissions": { "panes": [], "sendToAgents": true, "fetch": ["https://notes.example.com/", "http://127.0.0.1:4096/"],
                "secrets": { "notes-token": "https://notes.example.com/" } },
            "contributes": { "sidebars": [{ "id": "notes", "title": "Notes", "page": "dist/notes.html" }] } }),
        &fake::idle("main"),
        &[("notes", &fake::idle("notes"))],
        "notes-scope",
    );
    // Built for JavaScript: a main and a page that are scripts, which Wings no longer runs.
    let old = data.install_script(
        "old-board",
        serde_json::json!({ "name": "Old board", "version": "0.4.0", "description": "A board written in JavaScript.",
            "contributes": { "sidebars": [{ "id": "side", "title": "Board", "page": "dist/side.html" }] } }),
        &fake::idle("main"),
        &[("side", &fake::idle("side"))],
        "old-board-scope",
    );
    for stem in ["main", "side"] {
        let _ = std::fs::remove_file(old.join(format!("dist/native/{stem}.wasm")));
        std::fs::write(old.join(format!("dist/native/{stem}.js")), "wings.render('{}');").unwrap();
    }
    // The tracker came from GitHub, and Notes was never approved.
    let state = data.paths().state;
    let mut entries: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    entries["tracker"]["source"] = serde_json::json!({ "kind": "github", "repo": "owner/tracker" });
    entries["notes"]["approved"] = serde_json::Value::Null;
    entries["notes"]["enabled"] = serde_json::json!(false);
    std::fs::write(&state, entries.to_string()).unwrap();
    let mut config = base.clone();
    config.plugins = Some(data.paths());
    for width in [1000.0, 640.0] {
        let config = config.clone();
        let handle = cx
            .open_offscreen_window(size(px(width), px(640.0)), move |window, cx| {
                cx.new(|cx| Workspace::new(config, window, cx))
            })
            .expect("open an offscreen window");
        let window: AnyWindowHandle = handle.into();
        let name = |state: &str| out.join(format!("{state}-{width}.png"));
        settle(cx, window, Duration::from_secs(1));
        let show = |cx: &mut VisualTestAppContext, selected: &'static str| {
            handle
                .update(cx, |w, window, cx| {
                    w.close_dialogs(cx);
                    w.show_plugins(selected, &[("tracker", "1.3.0")], window, cx)
                })
                .unwrap();
            settle(cx, window, Duration::from_millis(300));
        };
        let list = |cx: &mut VisualTestAppContext, tab: &'static str, query: &'static str, menu: Option<&'static str>| {
            let entry = |id: &str, name: &str, description: &str| wings_plugins::store::Available {
                id: id.into(),
                name: name.into(),
                description: description.into(),
                version: "1.0.0".into(),
                link: format!("https://github.com/example/{id}"),
            };
            let available = vec![
                entry("issues", "Issues", "A board of the project's issues, with the agent's work on each."),
                entry("changes", "Changes", "What changed in the repo, file by file, with line counts."),
                entry("disk", "Disk usage", "What takes space on a disk or in a folder."),
            ];
            handle
                .update(cx, |w, window, cx| {
                    w.close_dialogs(cx);
                    w.show_plugins_list(tab, query, menu, available, &[("tracker", "1.3.0")], window, cx)
                })
                .unwrap();
            wait(cx, window, Duration::from_millis(400));
        };
        list(cx, "installed", "", None);
        save(cx, window, &name("plugins-list"));
        let needs = |cx: &mut VisualTestAppContext| {
            handle.update(cx, |w, _, cx| w.show_plugin_needs_wings("tracker", "1.3.0", "9.0.0", cx)).unwrap();
            wait(cx, window, Duration::from_millis(400));
        };
        needs(cx);
        save(cx, window, &name("plugins-needs-wings"));
        show(cx, "tracker");
        needs(cx);
        save(cx, window, &name("plugins-needs-wings-page"));
        list(cx, "installed", "board", None);
        save(cx, window, &name("plugins-search"));
        list(cx, "installed", "", Some("tracker"));
        save(cx, window, &name("plugins-row-menu"));
        list(cx, "installed", "", Some("add"));
        save(cx, window, &name("plugins-add-menu"));
        list(cx, "browse", "", None);
        save(cx, window, &name("plugins-browse"));
        handle
            .update(cx, |w, window, cx| {
                w.close_dialogs(cx);
                w.show_plugins_list("browse", "", None, Vec::new(), &[], window, cx);
                w.show_catalogue_error(Some("GitHub's rate limit was hit. Try again in a few minutes."), cx);
            })
            .unwrap();
        wait(cx, window, Duration::from_millis(400));
        save(cx, window, &name("plugins-browse-failed"));
        handle
            .update(cx, |w, _, cx| w.show_catalogue_error(None, cx))
            .unwrap();
        list(cx, "updates", "", None);
        save(cx, window, &name("plugins-updates-tab"));
        show(cx, "tracker");
        save(cx, window, &name("plugins-update"));
        handle
            .update(cx, |w, _, cx| w.show_plugin_check(true, cx))
            .unwrap();
        wait(cx, window, Duration::from_millis(300));
        save(cx, window, &name("plugins-checking"));
        handle
            .update(cx, |w, _, cx| w.show_plugin_check(false, cx))
            .unwrap();
        show(cx, "notes");
        save(cx, window, &name("plugins-waiting"));
        handle
            .update(cx, |w, window, cx| {
                w.show_plugin_review("notes", window, cx)
            })
            .unwrap();
        settle(cx, window, Duration::from_millis(300));
        save(cx, window, &name("plugins-review"));
        handle
            .update(cx, |w, _, cx| {
                w.close_dialogs(cx);
                w.show_setup_approval(
                    "acme-web",
                    "Claude in acme-web",
                    Some("pnpm install"),
                    "pnpm install && pnpm run build:types",
                    cx,
                )
            })
            .unwrap();
        wait(cx, window, Duration::from_millis(1300));
        save(cx, window, &name("setup-approval"));
        show(cx, "old-board");
        save(cx, window, &name("plugins-javascript"));
        handle.update(cx, |w, _, cx| w.close_dialogs(cx)).unwrap();
        wait(cx, window, Duration::from_millis(300));
        save(cx, window, &name("plugins-javascript-sidebar"));
        show(cx, "demo");
        let left = (width - 820.0f32.min(width * 0.92)) / 2.0;
        click(cx, window, point(px(left + 70.0), px(150.0 + 34.0 * 6.0)));
        wait(cx, window, Duration::from_millis(300));
        save(cx, window, &name("settings-agents"));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
        wait(cx, window, Duration::from_millis(300));
    }
}

/// The dialog that chooses which Wings tools a project's Claude sessions load at start, with two made-up plugins' tools
/// under Wings' own.
pub(super) fn tools_at_start(cx: &mut VisualTestAppContext, base: &Config, out: &Path) {
    let data = Data::temp();
    // Issues' list and create load at start by default, as the real plugin marks them.
    let tools = |names: &[(&str, &str)]| -> serde_json::Value {
        names
            .iter()
            .map(|(name, about)| serde_json::json!({ "name": name, "description": about, "alwaysLoad": matches!(*name, "list" | "create") }))
            .collect()
    };
    data.install_script(
        "tasks",
        serde_json::json!({ "name": "Issues", "version": "1.0.0", "description": "Issues.",
            "contributes": { "mcpTools": tools(&[
                ("list", "Lists the issues the user tracks for this project. Call it before you start work."),
                ("create", "Creates an issue in this project and returns its key. Never for a question."),
                ("update", "Changes an issue: its status, title or description."),
            ]) } }),
        &fake::idle("main"),
        &[],
        "tasks-scope",
    );
    data.install_script(
        "browser",
        serde_json::json!({ "name": "Browser", "version": "1.0.0", "description": "A browser.",
            "contributes": { "mcpTools": tools(&[
                ("open", "Opens a web page in the Wings Browser, which is a real browser with the user's own sign-ins, and shows it to them."),
                ("snapshot", "Reads the page as a compact outline of text, headings, tables, links, buttons and fields."),
                ("click", "Clicks an element, scrolled into view first."),
            ]) } }),
        &fake::idle("main"),
        &[],
        "browser-scope",
    );
    let mut config = base.clone();
    config.plugins = Some(data.paths());
    for (width, height, tag) in [(1000.0, 640.0, ""), (640.0, 640.0, ""), (1000.0, 1500.0, "-tall")] {
        let config = config.clone();
        let project = config.project.clone();
        let handle = cx
            .open_offscreen_window(size(px(width), px(height)), move |window, cx| {
                cx.new(|cx| Workspace::new(config, window, cx))
            })
            .expect("open tools at session start fixture");
        let window: AnyWindowHandle = handle.into();
        settle(cx, window, Duration::from_secs(1));
        handle
            .update(cx, |w, window, cx| {
                w.show_tools_at_start(project, window, cx)
            })
            .unwrap();
        wait(cx, window, Duration::from_millis(600));
        save(cx, window, &out.join(format!("tools-at-start-{width}{tag}.png")));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}

pub(super) fn setup_existing_worktree(cx: &mut VisualTestAppContext, base: &Config, out: &Path) {
    for width in [1000.0, 640.0] {
        let config = base.clone();
        let handle = cx
            .open_offscreen_window(size(px(width), px(640.0)), move |window, cx| {
                cx.new(|cx| Workspace::new(config, window, cx))
            })
            .expect("open worktree setup fixture");
        let window: AnyWindowHandle = handle.into();
        settle(cx, window, Duration::from_secs(1));
        handle
            .update(cx, |w, _, cx| {
                w.show_existing_worktree_setup_approval(
                    "acme-web",
                    "/work/acme-web-worktrees/fix-login",
                    &[".claude/rules/project.md", ".mcp.json", ".env"],
                    Some("pnpm install"),
                    cx,
                )
            })
            .unwrap();
        wait(cx, window, Duration::from_millis(1300));
        wait_fake(cx, window, Duration::from_secs(1));
        save(cx, window, &out.join(format!("setup-existing-worktree-{width}.png")));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}

/// A `.wings-plugin` file dragged over the window, the review it opens once dropped, and an installed plugin's page with
/// its README. Temp folders only.
/// The sidebar's Agents with a made-up chat tab's agent working beside the terminals.
pub(super) fn plugins_agent(cx: &mut VisualTestAppContext, base: &Config, out: &Path) {
    use serde_json::json;
    let data = Data::temp();
    let main = fake::script("main", || {
        let mut opened = false;
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Deliver("panes", _, _) = hear
                && !std::mem::replace(&mut opened, true)
            {
                cx.call("openView", json!({ "id": "chat", "as": "tab", "newTab": true }));
            }
        }
    });
    let page = fake::script("page", || {
        let mut said = false;
        move |cx: &mut Cx<'_>, _: Hear<'_>| {
            if !std::mem::replace(&mut said, true) {
                cx.call("setAgent", json!({ "agent": { "state": "working", "name": "Fix the rounding in checkout", "summary": "Running pnpm test discount" } }));
            }
        }
    });
    data.install_script(
        "chat",
        json!({ "name": "Chat", "contributes": { "ui": ["agents"], "views": [{ "id": "chat", "title": "Claude",
            "page": "dist/chat.html", "opens": ["tab"], "newTab": true, "button": false }] } }),
        &main,
        &[("chat", &page)],
        "chat-scope",
    );
    let mut config = base.clone();
    config.plugins = Some(data.paths());
    for width in [1000.0, 640.0] {
        let config = config.clone();
        let handle = cx
            .open_offscreen_window(size(px(width), px(640.0)), move |window, cx| {
                cx.new(|cx| Workspace::new(config, window, cx))
            })
            .expect("open an offscreen window");
        let window: AnyWindowHandle = handle.into();
        wait(cx, window, Duration::from_secs(3));
        save(cx, window, &out.join(format!("plugins-agent-{width}.png")));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}

/// The sidebar's Agents as chats report them: grouped under their projects, one line each, and the chats a chat
/// opened under its row, one of them in another project.
pub(super) fn agents_tree(cx: &mut VisualTestAppContext, base: &Config, out: &Path) {
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = std::env::temp_dir().join("wings-native-shot-agents-tree");
    let _ = std::fs::remove_dir_all(&dir);
    for folder in ["acme-web", "acme-api"] {
        std::fs::create_dir_all(dir.join(folder).join(".git")).expect("make a fake project");
        std::fs::write(dir.join(folder).join(".git/HEAD"), "ref: refs/heads/main\n").expect("write a fake branch");
    }
    let spaces = format!(
        r#"[{{"id":"w","name":"acme-web","path":"{}"}},{{"id":"a","name":"acme-api","path":"{}"}}]"#,
        dir.join("acme-web").display(),
        dir.join("acme-api").display()
    );
    std::fs::write(dir.join("spaces.json"), spaces).expect("write the fake list");
    // Each chat tab's project and agent, in the order the tabs open.
    let chats: Vec<(&str, serde_json::Value)> = vec![
        ("acme-web", json!({ "state": "working", "name": "Refactor the API client", "summary": "Running the client tests", "sessionId": "s1" })),
        ("acme-web", json!({ "state": "blocked", "name": "Fix the login redirect", "summary": "Asks to use Bash", "sessionId": "s2" })),
        ("acme-web", json!({ "state": "done", "name": "Write the release notes", "summary": "Drafted", "sessionId": "s3" })),
        ("acme-api", json!({ "state": "idle", "name": "Review the retry work", "sessionId": "s4", "opener": "s1", "mark": "antigravity" })),
        ("acme-api", json!({ "state": "idle", "name": "Update the schema docs", "sessionId": "s5" })),
        ("acme-web", json!({ "state": "working", "name": "Port the tests to the new runner and check that nothing is left behind", "sessionId": "s6", "opener": "s1" })),
    ];
    let order: Vec<String> = chats.iter().map(|(project, _)| dir.join(project).to_string_lossy().into_owned()).collect();
    let main = fake::script("main", move || {
        let mut opened = false;
        let order = order.clone();
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Deliver("panes", _, _) = hear
                && !std::mem::replace(&mut opened, true)
            {
                for (n, project) in order.iter().enumerate() {
                    cx.call("openView", json!({ "id": "chat", "as": "tab", "newTab": true, "projectId": project, "args": { "n": n } }));
                }
            }
        }
    });
    let next = std::sync::Arc::new(AtomicUsize::new(0));
    let restart = next.clone();
    let reports: Vec<serde_json::Value> = chats.into_iter().map(|(_, agent)| agent).collect();
    let page = fake::script("page", move || {
        let mine = reports.get(next.fetch_add(1, Ordering::SeqCst)).cloned();
        let mut said = false;
        move |cx: &mut Cx<'_>, _: Hear<'_>| {
            if let Some(agent) = &mine
                && !std::mem::replace(&mut said, true)
            {
                cx.call("setAgent", json!({ "agent": agent }));
            }
        }
    });
    let data = Data::temp();
    data.install_script(
        "chat",
        json!({ "name": "Chat", "contributes": { "ui": ["agents"], "views": [{ "id": "chat", "title": "Claude",
            "page": "dist/chat.html", "opens": ["tab"], "newTab": true, "multiple": true, "button": false }] } }),
        &main,
        &[("chat", &page)],
        "chat-scope",
    );
    let mut config = base.clone();
    config.plugins = Some(data.paths());
    config.projects = Some(dir.join("spaces.json"));
    config.project = dir.join("acme-web");
    for width in [1000.0, 640.0] {
        // Each window's pages are handed the chats from the first again.
        restart.store(0, Ordering::SeqCst);
        let config = config.clone();
        let handle = cx
            .open_offscreen_window(size(px(width), px(820.0)), move |window, cx| {
                cx.new(|cx| Workspace::new(config, window, cx))
            })
            .expect("open an offscreen window");
        let window: AnyWindowHandle = handle.into();
        wait(cx, window, Duration::from_secs(3));
        save(cx, window, &out.join(format!("agents-tree-{width}.png")));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}

/// A chat made a worktree and works in it from the main folder: with the chat on screen and working, the worktree's row
/// shows the working dot and is lit; a second worktree, made by nobody, keeps its branch icon.
pub(super) fn worktree_maker(cx: &mut VisualTestAppContext, base: &Config, out: &Path) {
    use serde_json::json;
    let dir = std::env::temp_dir().join("wings-native-shot-worktree-maker");
    let _ = std::fs::remove_dir_all(&dir);
    for (folder, branch) in [("shop", "main"), ("shop-worktrees/fix-cart", "bugfix/cart"), ("shop-worktrees/old-banner", "feature/banner")] {
        std::fs::create_dir_all(dir.join(folder).join(".git")).expect("make a fake project");
        std::fs::write(dir.join(folder).join(".git/HEAD"), format!("ref: refs/heads/{branch}\n")).expect("write a fake branch");
    }
    let spaces = json!([
        { "id": "s", "name": "shop", "path": dir.join("shop") },
        { "id": "f", "name": "shop-fix-cart", "path": dir.join("shop-worktrees/fix-cart"), "parent": "s", "agentSession": "s1" },
        { "id": "o", "name": "shop-old-banner", "path": dir.join("shop-worktrees/old-banner"), "parent": "s" },
    ]);
    std::fs::write(dir.join("spaces.json"), spaces.to_string()).expect("write the fake list");
    let project = dir.join("shop").to_string_lossy().into_owned();
    let main = fake::script("main", move || {
        let mut opened = false;
        let project = project.clone();
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Deliver("panes", _, _) = hear
                && !std::mem::replace(&mut opened, true)
            {
                cx.call("openView", json!({ "id": "chat", "as": "tab", "newTab": true, "projectId": project }));
            }
        }
    });
    let page = fake::script("page", || {
        let mut said = false;
        move |cx: &mut Cx<'_>, _: Hear<'_>| {
            if !std::mem::replace(&mut said, true) {
                cx.call("setAgent", json!({ "agent": { "state": "working", "name": "Fix the cart total", "summary": "Running the cart tests", "sessionId": "s1" } }));
            }
        }
    });
    let data = Data::temp();
    data.install_script(
        "chat",
        json!({ "name": "Chat", "contributes": { "ui": ["agents"], "views": [{ "id": "chat", "title": "Claude",
            "page": "dist/chat.html", "opens": ["tab"], "newTab": true, "multiple": true, "button": false }] } }),
        &main,
        &[("chat", &page)],
        "chat-scope",
    );
    let mut config = base.clone();
    config.plugins = Some(data.paths());
    config.projects = Some(dir.join("spaces.json"));
    config.project = dir.join("shop");
    for width in [1000.0, 640.0] {
        let config = config.clone();
        let handle = cx
            .open_offscreen_window(size(px(width), px(820.0)), move |window, cx| {
                cx.new(|cx| Workspace::new(config, window, cx))
            })
            .expect("open an offscreen window");
        let window: AnyWindowHandle = handle.into();
        wait(cx, window, Duration::from_secs(3));
        // Show the chat, as the user does by clicking its row under Agents.
        let row = wings_native::ui::spot_names().into_iter().find(|name| name.starts_with("tab-agent-row:")).expect("the chat's row");
        click(cx, window, spot(&row));
        wait(cx, window, Duration::from_secs(1));
        save(cx, window, &out.join(format!("worktree-maker-{width}.png")));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}

/// A made-up chat in a tab, laid out as Claude chat's: its message on the left, and on the right the terminal its agent
/// opened with Wings' `open_pane`, which Wings draws live there. An issue tracker that is on makes the key in the message a
/// link.
pub(super) fn plugins_terminals(cx: &mut VisualTestAppContext, base: &Config, out: &Path) {
    use serde_json::json;
    let data = Data::temp();
    let main = fake::script("main", || {
        let mut opened = false;
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Deliver("panes", _, _) = hear
                && !std::mem::replace(&mut opened, true)
            {
                cx.call("openView", json!({ "id": "chat", "as": "tab", "newTab": true }));
            }
        }
    });
    let page = fake::script("page", || {
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            let panes: Vec<String> = match hear {
                Hear::Start => Vec::new(),
                Hear::Deliver("terminals", _, text) => serde_json::from_str::<serde_json::Value>(text)
                    .unwrap()
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|terminal| terminal["paneId"].as_str().unwrap().to_owned())
                    .collect(),
                _ => return,
            };
            let terminals: Vec<serde_json::Value> = panes
                .iter()
                .enumerate()
                .map(|(at, pane)| json!({ "id": 100 + at, "type": "Terminal", "props": { "pane": pane, "height": 240 } }))
                .collect();
            let said = "The build for ABC-12 runs in the terminal beside the chat. I'll tell you when it finishes.";
            cx.render(&json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
                { "id": 1, "type": "Page", "props": { "flush": true }, "children": [
                    { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                        { "id": 3, "type": "Split", "props": { "side": "end", "defaultSize": 260, "collapseBelow": 1100, "pinned": !panes.is_empty() }, "children": [
                            { "id": 4, "type": "Slot", "props": { "name": "start" }, "children": [
                                { "id": 5, "type": "Scroll", "props": {}, "children": [
                                    { "id": 6, "type": "Stack", "props": { "gap": "l", "maxWidth": 760, "links": true }, "children": [
                                        { "id": 7, "type": "Text", "props": { "grow": true }, "children": [{ "id": 8, "type": "#text", "text": said }] }
                                    ] }
                                ] }
                            ] },
                            { "id": 9, "type": "Slot", "props": { "name": "end" }, "children": terminals }
                        ] }
                    ] }
                ] }
            ] }));
        }
    });
    data.install_script(
        "chat",
        json!({ "name": "Chat", "contributes": { "ui": ["agents", "terminals"], "views": [{ "id": "chat", "title": "Claude",
            "page": "dist/chat.html", "opens": ["tab"], "newTab": true, "button": false }] } }),
        &main,
        &[("chat", &page)],
        "chat-scope",
    );
    data.install_script(
        "tracker",
        json!({ "name": "Tracker", "contributes": {
            "views": [{ "id": "issue", "title": "Issue", "page": "dist/issue.html", "opens": ["tab"], "button": false }],
            "links": [{ "id": "issue", "title": "Issue", "pattern": "[A-Z]{1,3}-[0-9]{1,9}", "view": "issue", "arg": "key" }] } }),
        &fake::idle("main"),
        &[("issue", &fake::idle("page"))],
        "tracker-scope",
    );
    let mut config = base.clone();
    config.plugins = Some(data.paths());
    for width in [1280.0, 640.0] {
        let config = config.clone();
        let handle = cx
            .open_offscreen_window(size(px(width), px(640.0)), move |window, cx| {
                cx.new(|cx| Workspace::new(config, window, cx))
            })
            .expect("open an offscreen window");
        let window: AnyWindowHandle = handle.into();
        wait(cx, window, Duration::from_secs(2));
        handle
            .update(cx, |workspace, window, cx| {
                let tab = workspace.plugin_tab_ids()[0];
                workspace.sample_page_terminal(tab, "for step in fetch compile link; do echo $step; done", window, cx);
            })
            .expect("the chat's agent opens a terminal");
        settle(cx, window, Duration::from_secs(2));
        save(cx, window, &out.join(format!("plugins-terminals-{width}.png")));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}

/// A plugin's view that opens as a modal, over the window: a made-up "Allow this?" page, as Schedules asks before an agent
/// adds a schedule.
pub(super) fn plugins_modal(cx: &mut VisualTestAppContext, base: &Config, out: &Path) {
    use serde_json::json;
    let data = Data::temp();
    let main = fake::script("main", || {
        let mut asked = false;
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Deliver("panes", _, _) = hear
                && !std::mem::replace(&mut asked, true)
            {
                cx.call("openView", json!({ "id": "approve", "as": "modal", "newTab": false }));
            }
        }
    });
    let page = fake::page("page", |_| {
        let text = |id: u64, text: &str, props: serde_json::Value| {
            json!({ "id": id, "type": "Text", "props": props, "children": [{ "id": id + 1, "type": "#text", "text": text }] })
        };
        let button = |id: u64, label: &str, variant: &str| {
            json!({ "id": id, "type": "Button", "props": { "variant": variant }, "children": [{ "id": id + 1, "type": "#text", "text": label }] })
        };
        json!({ "id": 0, "type": "#root", "props": {}, "children": [
            { "id": 1, "type": "Stack", "props": { "gap": "m" }, "children": [
                text(2, "An agent asks to add a schedule", json!({ "weight": "strong" })),
                text(4, "Claude in shop · Once, 16 Dec 2026 at 12:00", json!({ "tone": "muted" })),
                { "id": 6, "type": "Card", "props": {}, "children": [
                    text(7, "Check the Ministry's answers to the consultation comments on the price list rules.", json!({})) ] },
                { "id": 9, "type": "Row", "props": { "gap": "s", "justify": "end" }, "children": [
                    button(10, "Deny", "outline"), button(12, "Allow", "default") ] } ] } ] })
    });
    data.install_script(
        "asker",
        json!({ "name": "Schedules", "contributes": { "views": [{ "id": "approve", "title": "Allow this?",
            "page": "dist/approve.html", "opens": ["modal"], "width": 560, "height": 420, "button": false }] } }),
        &main,
        &[("approve", &page)],
        "asker-scope",
    );
    let mut config = base.clone();
    config.plugins = Some(data.paths());
    for width in [1000.0, 640.0] {
        let config = config.clone();
        let handle = cx
            .open_offscreen_window(size(px(width), px(640.0)), move |window, cx| {
                cx.new(|cx| Workspace::new(config, window, cx))
            })
            .expect("open an offscreen window");
        let window: AnyWindowHandle = handle.into();
        settle(cx, window, Duration::from_secs(4));
        save(cx, window, &out.join(format!("plugins-modal-{width}.png")));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}

/// The plugins store of one pass: a pass drops the same package, so each starts from a store that hasn't installed it, as
/// the first does. Installed already, the drop replaces it and forgets its web data, which asks WebKit for its stores and
/// crashes in a harness that never started WebKit's run loop (it does in the app).
fn drop_fixture() -> (Data, std::path::PathBuf) {
    use std::io::Write;
    let data = Data::temp();
    data.install_script(
        "tracker",
        serde_json::json!({ "name": "Pull requests", "version": "1.2.0", "description": "Shows each pane's pull request and its checks.",
            "permissions": { "exec": ["gh pr view", "gh pr checks"], "notify": true },
            "contributes": { "ui": ["badges"] } }),
        &fake::idle("main"),
        &[],
        "tracker-scope",
    );
    std::fs::write(
        data.paths().dir.join("tracker/README.md"),
        "# Pull requests\n\nShows the pull request of each pane's branch on its badge, with its checks. Needs the \
         [GitHub CLI](https://cli.github.com) signed in.\n\n## Setup\n\n1. Install `gh`.\n2. Run `gh auth login`.\n\n\
         > Checks refresh every minute while a pane is open.\n\n```sh\ngh pr view --json number,state\n```\n",
    )
    .unwrap();
    let package = data.path().join("notes.wings-plugin");
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, body) in [
        ("wings-plugin.json", serde_json::json!({ "id": "notes", "name": "Notes", "version": "0.3.0", "api": 1, "main": "dist/main.js",
            "description": "Keeps notes beside each project.", "permissions": { "panes": [], "sendToAgents": true } }).to_string()),
        ("dist/main.js", String::new()),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(body.as_bytes()).unwrap();
    }
    std::fs::write(&package, zip.finish().unwrap().into_inner()).unwrap();
    (data, package)
}

pub(super) fn plugins_drop(cx: &mut VisualTestAppContext, base: &Config, out: &Path) {
    for width in [1000.0, 640.0] {
        let (data, package) = drop_fixture();
        let mut config = base.clone();
        config.plugins = Some(data.paths());
        let handle = cx
            .open_offscreen_window(size(px(width), px(640.0)), move |window, cx| {
                cx.new(|cx| Workspace::new(config, window, cx))
            })
            .expect("open an offscreen window");
        let window: AnyWindowHandle = handle.into();
        let name = |state: &str| out.join(format!("{state}-{width}.png"));
        settle(cx, window, Duration::from_secs(1));
        let position = point(px(width / 2.0), px(320.0));
        cx.simulate_event(
            window,
            gpui::FileDropEvent::Entered {
                position,
                paths: gpui::ExternalPaths([package.clone()].into_iter().collect()),
            },
        );
        cx.simulate_event(window, gpui::FileDropEvent::Pending { position });
        save(cx, window, &name("plugins-drop-over"));
        cx.simulate_event(window, gpui::FileDropEvent::Submit { position });
        cx.simulate_event(window, gpui::FileDropEvent::Ended);
        wait(cx, window, Duration::from_millis(2000));
        save(cx, window, &name("plugins-drop-review"));
        handle
            .update(cx, |w, window, cx| {
                w.close_dialogs(cx);
                w.show_plugins("tracker", &[], window, cx)
            })
            .unwrap();
        wait(cx, window, Duration::from_millis(300));
        // Down to the README, under what the plugin can access.
        cx.simulate_event(
            window,
            gpui::ScrollEvent {
                position: point(px(width / 2.0), px(400.0)),
                delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-400.0))),
                ..Default::default()
            },
        );
        wait(cx, window, Duration::from_millis(300));
        save(cx, window, &name("plugins-readme"));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
        wait(cx, window, Duration::from_millis(300));
    }
}

/// A made-up chat in a tab with a Markdown report open beside it in the right panel, as `openLocalFile` opens one
/// (`file-page`), and the note a file past the size cap gets (`file-page-large`). In the theme `SHOT_THEME` names.
pub(super) fn file_page(cx: &mut VisualTestAppContext, base: &Config, out: &Path, scene: &str) {
    use serde_json::json;
    let data = Data::temp();
    let main = fake::script("main", || {
        let mut opened = false;
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Deliver("panes", _, _) = hear
                && !std::mem::replace(&mut opened, true)
            {
                cx.call("openView", json!({ "id": "chat", "as": "tab" }));
            }
        }
    });
    let page = fake::script("page", || {
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if !matches!(hear, Hear::Start) {
                return;
            }
            let text = |id: u32, text: &str| json!({ "id": id, "type": "Text", "props": { "grow": true }, "children": [{ "id": id + 1, "type": "#text", "text": text }] });
            cx.render(&json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
                { "id": 1, "type": "Page", "props": { "flush": true }, "children": [
                    { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                        { "id": 3, "type": "Scroll", "props": {}, "children": [
                            { "id": 4, "type": "Stack", "props": { "gap": "l", "maxWidth": 760 }, "children": [
                                text(10, "Can you check why the checkout total drifts by a cent?"),
                                text(20, "Found it: the discount is rounded before tax. I wrote up what I changed and sent it to you as checkout-report.md."),
                            ] }
                        ] }
                    ] }
                ] }
            ] }));
        }
    });
    data.install_script(
        "chat",
        json!({ "name": "Chat", "contributes": { "ui": ["agents"], "views": [{ "id": "chat", "title": "Claude",
            "page": "dist/chat.html", "opens": ["tab"], "newTab": true, "button": false }] } }),
        &main,
        &[("chat", &page)],
        "chat-scope",
    );
    let mut config = base.clone();
    config.plugins = Some(data.paths());
    let light = if std::env::var("SHOT_THEME").is_ok_and(|name| name == "light") { "-light" } else { "" };
    let report = "# Checkout rounding\n\nThe total drifted by **one cent** on orders with a discount and a tax line.\n\n\
        ## What changed\n\n- Discounts are applied to the *net* price, then tax is added\n- `roundCents` runs once, on the final total\n\
        - The old per-line rounding is gone, so lines no longer add up to a different sum than the total\n\n\
        ## Before and after\n\n| Order | Before | After |\n| --- | --- | --- |\n| A-1042 | 19.99 | 19.98 |\n| A-1043 | 104.50 | 104.50 |\n| A-1044 | 7.35 | 7.34 |\n\n\
        ### The fix\n\n```ts\nexport function total(lines: Line[], tax: number) {\n  const net = lines.reduce((sum, line) => sum + line.net, 0);\n  return roundCents(net * (1 + tax));\n}\n```\n\n\
        > Run the checkout tests to see the new cases.\n\n1. Open the order\n2. Compare the total with the sum of its lines\n";
    for width in [1000.0, 640.0] {
        let config = config.clone();
        let handle = cx
            .open_offscreen_window(size(px(width), px(640.0)), move |window, cx| {
                cx.new(|cx| Workspace::new(config, window, cx))
            })
            .expect("open an offscreen window");
        let window: AnyWindowHandle = handle.into();
        wait(cx, window, Duration::from_secs(2));
        let large = scene == "file-page-large";
        let report = report.to_owned();
        handle
            .update(cx, |workspace, _, cx| {
                workspace.shot_file(std::path::PathBuf::from("/Users/demo/reports/checkout-report.md"), (!large).then_some(report), cx);
            })
            .expect("show the file");
        settle(cx, window, Duration::from_secs(2));
        save(cx, window, &out.join(format!("{scene}{light}-{width}.png")));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}

/// Opens a Markdown file of 1 MB, near the size cap, in the right panel and scrolls it with the wheel, printing what the
/// open and the scroll cost: the frame time and how often the page and its rows were drawn.
pub(super) fn file_page_bench(cx: &mut VisualTestAppContext, base: &Config) {
    use gpui::{ScrollDelta, ScrollEvent, ScrollSource};
    let section = "## Section\n\nA paragraph with **bold**, *italic*, `code` and a [link](https://example.com) that goes on for a while so that it wraps in the panel.\n\n- first item\n- second item\n- third item\n\n| a | b | c |\n| - | - | - |\n| 1 | 2 | 3 |\n\n```rust\nfn main() { println!(\"hello\"); }\n```\n\n";
    let markdown = section.repeat(1_000_000 / section.len());
    let config = base.clone();
    let handle = cx
        .open_offscreen_window(size(px(1000.0), px(640.0)), move |window, cx| cx.new(|cx| Workspace::new(config, window, cx)))
        .expect("open an offscreen window");
    let window: AnyWindowHandle = handle.into();
    wait(cx, window, Duration::from_secs(1));
    Workspace::shot_file_draws();
    let bytes = markdown.len();
    let started = Instant::now();
    handle
        .update(cx, |workspace, _, cx| workspace.shot_file(std::path::PathBuf::from("/Users/demo/big.md"), Some(markdown), cx))
        .expect("show the file");
    let mut frames = 0;
    while Workspace::shot_file_draws().1 == 0 && started.elapsed() < Duration::from_secs(20) {
        frame(cx, window);
        frames += 1;
        thread::sleep(Duration::from_millis(2));
    }
    println!("[measure] {bytes} bytes: opened to first rows on screen in {:?} ({frames} frames)", started.elapsed());
    let at = point(px(850.0), px(400.0));
    mouse_move(cx, window, at, false);
    frame(cx, window);
    Workspace::shot_file_draws();
    let steps = 200;
    let mut slowest = Duration::ZERO;
    let started = Instant::now();
    for _ in 0..steps {
        let one = Instant::now();
        cx.simulate_event(
            window,
            ScrollEvent { position: at, delta: ScrollDelta::Pixels(point(px(0.0), px(-60.0))), modifiers: Modifiers::default(), touch_phase: gpui::TouchPhase::Moved, source: ScrollSource::Pointer },
        );
        frame(cx, window);
        slowest = slowest.max(one.elapsed());
    }
    let total = started.elapsed();
    let (page, rows) = Workspace::shot_file_draws();
    println!(
        "[measure] {steps} wheel steps of 60 points: {:?} per step (slowest {slowest:?}); the page was drawn {page} times and {rows} rows ({:.1} a step)",
        total / steps,
        rows as f64 / f64::from(steps),
    );
    let _ = cx.update_window(window, |_, window, _| window.remove_window());
}
