//! The Projects view: the sidebar's list of homes, the page of a home (a chat), the blank state with no home, and the
//! New project and Edit project dialogs.
use super::*;

/// The repos and the homes of the scenes, made up: `(name, folder)`.
const REPOS: [&str; 5] = ["shop-web", "shop-api", "docs-web", "app-ios", "app-android"];
const HOMES: [(&str, &[&str]); 3] = [("Shop", &["shop-web", "shop-api"]), ("Docs site", &["docs-web"]), ("Mobile app", &["app-ios", "app-android", "shop-api"])];

/// `-- <out-dir> projects-view` (a home on screen: its chat page, the Chat view's "Repos" header, a home's menu, and the
/// sidebar at its narrowest), `projects-chats` (a home with two project chats, each with its threads under it),
/// `projects-blank` (no home yet), `new-project` and `edit-project` (the dialog over a home), at 1000 and 640 points.
pub(super) fn projects(cx: &mut VisualTestAppContext, base: &Config, out: &Path, scene: &str) {
    let dir = std::env::temp_dir().join(format!("wings-shot-projects-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let folder = |name: &str| dir.join(name);
    for name in REPOS {
        std::fs::create_dir_all(folder(name).join(".git")).expect("make a fake repo");
        std::fs::write(folder(name).join(".git/HEAD"), "ref: refs/heads/main\n").expect("write a fake branch");
    }
    let home = |name: &str| dir.join("homes").join(name.replace(' ', "-"));
    let mut spaces: Vec<serde_json::Value> =
        REPOS.iter().map(|name| serde_json::json!({ "id": folder(name), "name": name, "path": folder(name) })).collect();
    if scene != "projects-blank" {
        for (name, repos) in HOMES {
            std::fs::create_dir_all(home(name)).expect("make a fake home");
            let repos: Vec<_> = repos.iter().map(|repo| folder(repo)).collect();
            spaces.push(serde_json::json!({ "id": home(name), "name": name, "path": home(name), "home": { "repos": repos } }));
        }
    }
    std::fs::write(dir.join("spaces.json"), serde_json::Value::Array(spaces).to_string()).expect("write the fake list");
    // The chat plugin, which lists a home's threads under it, as it will.
    let threads = if scene == "projects-chats" {
        // As the chat's main lists a home with several project chats (`threads::section_rows`): the newest first, each with its
        // threads under it.
        let second = serde_json::json!({ "view": "chat", "args": { "chat": "c2" } });
        serde_json::json!([
            { "id": "chat-c2", "label": "Order history", "mark": "claude", "open": second },
            { "id": "t5", "label": "Web: last order column", "status": "working", "parent": "chat-c2", "open": second, "select": { "thread": "t5" } },
            { "id": "t4", "label": "API: return last order", "icon": "done", "parent": "chat-c2", "open": second, "select": { "thread": "t4" } },
            { "id": "chat-first", "label": "Saved carts", "mark": "claude", "open": { "view": "chat" } },
            { "id": "t2", "label": "Saved cart in the web app", "status": "waiting", "parent": "chat-first", "open": { "view": "chat" }, "select": { "thread": "t2" } },
            { "id": "t1", "label": "Saved cart in the API", "status": "working", "parent": "chat-first", "open": { "view": "chat" }, "select": { "thread": "t1" } },
        ])
    } else {
        serde_json::json!([
            { "id": "t1", "label": "Saved cart in the API", "status": "working", "open": { "view": "chat" }, "select": { "thread": "t1" } },
            { "id": "t2", "label": "Saved cart in the web app", "status": "waiting", "open": { "view": "chat" }, "select": { "thread": "t2" } },
            { "id": "t3", "label": "Empty state for no orders", "icon": "done", "open": { "view": "chat" }, "select": { "thread": "t3" } },
        ])
    };
    let main = fake::script("main", move || {
        let threads = threads.clone();
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            let Hear::Deliver("projects", _, text) = hear else { return };
            let projects: serde_json::Value = serde_json::from_str(text).unwrap();
            for project in projects.as_array().into_iter().flatten().filter(|project| project["name"] == "Shop") {
                cx.call("setProjectSection", serde_json::json!({ "projectId": project["id"], "sectionId": "threads", "rows": threads }));
            }
        }
    });
    let data = Data::temp();
    data.install_script(
        "chat",
        serde_json::json!({
            "permissions": { "sessionChat": true },
            "contributes": {
                "views": [{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }],
                "projectSections": [{ "id": "threads", "title": "Threads" }],
            },
        }),
        &main,
        &[("chat", &head_chat_page())],
        "shot",
    );
    data.make_builtin("chat");
    for width in [1000.0, 640.0] {
        let mut config = base.clone();
        config.plugins = Some(data.paths());
        config.projects = Some(dir.join("spaces.json"));
        config.project = folder("shop-web");
        config.home_root = None;
        let handle = cx
            .open_offscreen_window(size(px(width), px(640.0)), move |window, cx| cx.new(|cx| Workspace::new(config, window, cx)))
            .expect("open an offscreen window");
        let window: AnyWindowHandle = handle.into();
        settle(cx, window, Duration::from_millis(1500));
        let name = |stage: &str| out.join(format!("{scene}{stage}-{width}.png"));
        handle.update(cx, |w, window, cx| w.shot_projects(false, window, cx)).unwrap();
        settle(cx, window, Duration::from_millis(800));
        match scene {
            "projects-view" => {
                save(cx, window, &name(""));
                // The Chat view's repo list, headed "Repos".
                handle.update(cx, |w, window, cx| w.shot_view(true, None, false, window, cx)).unwrap();
                settle(cx, window, Duration::from_millis(800));
                save(cx, window, &name("-repos"));
                handle.update(cx, |w, window, cx| w.shot_projects(false, window, cx)).unwrap();
                settle(cx, window, Duration::from_millis(800));
                // A home's menu, where its row is.
                let at = spot("home:Docs site");
                handle.update(cx, |w, _, cx| w.shot_home_menu(home("Docs site"), at, cx)).unwrap();
                settle(cx, window, Duration::from_millis(400));
                save(cx, window, &name("-menu"));
                cx.simulate_keystrokes(window, "escape");
                handle.update(cx, |w, window, cx| w.shot_projects(true, window, cx)).unwrap();
                settle(cx, window, Duration::from_millis(600));
                save(cx, window, &name("-narrow"));
            }
            "projects-chats" => {
                save(cx, window, &name(""));
                // The home's menu, which starts another project chat.
                let at = spot("home:Shop");
                handle.update(cx, |w, _, cx| w.shot_home_menu(home("Shop"), at, cx)).unwrap();
                settle(cx, window, Duration::from_millis(400));
                save(cx, window, &name("-menu"));
                cx.simulate_keystrokes(window, "escape");
                handle.update(cx, |w, window, cx| w.shot_projects(true, window, cx)).unwrap();
                settle(cx, window, Duration::from_millis(600));
                save(cx, window, &name("-narrow"));
            }
            "projects-blank" => {
                save(cx, window, &name(""));
                handle.update(cx, |w, window, cx| w.shot_projects(true, window, cx)).unwrap();
                settle(cx, window, Duration::from_millis(600));
                save(cx, window, &name("-narrow"));
            }
            "new-project" | "edit-project" => {
                let edit = (scene == "edit-project").then(|| home("Mobile app"));
                handle
                    .update(cx, |w, window, cx| w.shot_new_project(edit, &["shop-web", "shop-api"], window, cx))
                    .unwrap();
                settle(cx, window, Duration::from_millis(800));
                save(cx, window, &name(""));
            }
            _ => unreachable!("scenes are matched in main"),
        }
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
    let _ = std::fs::remove_dir_all(&dir);
}
