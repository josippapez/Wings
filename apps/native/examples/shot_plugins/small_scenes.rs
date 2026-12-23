//! The small scenes: Changes' pages, tooltips, a prompt rail, the UI gallery and a stopped page.
use super::*;

/// Actual built pages in a fixture host. This does not exercise workspace openView/window routing.
pub(super) fn changes(out: PathBuf) {
    let dev = out.join("fixture-changes");
    let _ = std::fs::remove_dir_all(&dev);
    let root = dev.join("acme-web");
    std::fs::create_dir_all(root.join("src/cart")).unwrap();
    let root = root.canonicalize().unwrap();
    let git = |days_ago: u64, args: &[&str]| {
        let date = format!("{} +0000", now_ms() / 1000 - days_ago * 86_400);
        let done = std::process::Command::new("git")
            .args(["-c", "user.email=ana@example.com", "-c", "user.name=Ana Kovač", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(&root)
            .envs([("GIT_AUTHOR_DATE", &date), ("GIT_COMMITTER_DATE", &date)])
            .output()
            .unwrap();
        assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
    };
    let commit = |days_ago: u64, file: &str, text: &str, subject: &str| {
        std::fs::write(root.join(file), text).unwrap();
        git(days_ago, &["add", file]);
        git(days_ago, &["commit", "-qm", subject]);
    };
    git(0, &["init", "-q", "-b", "main"]);
    commit(30, "README.md", "acme-web\n", "Start the web shop");
    commit(12, "src/cart/total.ts", "export const total = 0;\n", "Add the cart total");
    git(0, &["tag", "v1.0"]);
    git(0, &["checkout", "-q", "-b", "feature/coupons"]);
    commit(3, "src/cart/coupon.ts", "export const coupon = null;\n", "Add coupon validation");
    // Branch names as long as a ticket's, local and remote, on one commit: the graph's pills hold them, and a pill wider
    // than the row used to run past the sidebar's edge.
    git(0, &["branch", "feature/196116-be-prescription-tracker-list-add-the-patient-filter"]);
    git(0, &["update-ref", "refs/remotes/origin/feature/195903-be-prescription-detail-open-the-record-from-the-list", "HEAD"]);
    git(0, &["checkout", "-q", "main"]);
    commit(2, "src/cart/total.ts", "export const total = 1;\n", "Count the first item");
    git(1, &["merge", "-q", "--no-ff", "-m", "Merge feature/coupons", "feature/coupons"]);
    // What isn't committed: a changed file, a deleted one, a new one and a binary.
    std::fs::write(root.join("src/cart/total.ts"), "export const total = 2;\nexport const tax = 0.25;\n").unwrap();
    std::fs::remove_file(root.join("README.md")).unwrap();
    std::fs::write(root.join("src/cart/shipping.ts"), "export const shipping = 5;\n").unwrap();
    std::fs::write(root.join("logo.png"), [0u8, 159, 146, 150, 0, 1, 2]).unwrap();

    let manifest = serde_json::from_str(include_str!("../../../../plugins/changes/wings-plugin.json")).unwrap();
    let storage = out.join("fixture-storage-changes");
    let _ = std::fs::remove_dir_all(&storage);
    let host = PluginHost::with_access(
        PluginConfig { id: "changes".into(), root: storage, scope: "shot".into() },
        Access {
            plugin: wings_plugins::manifest::Plugin { manifest, dir: root.clone(), icon_svg: None },
            builtin: false,
            env: std::sync::Arc::new(FixtureEnv(root.clone())),
        },
    );
    host.publish_panes(vec![PaneEntry {
        pane_id: "1".into(),
        cwd: root.to_string_lossy().into(),
        command: "zsh".into(),
        project: "acme-web".into(),
        project_id: root.to_string_lossy().into(),
        session: None,
        focused: true,
    }]);
    let module = |frame: &str| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../plugins/changes/dist/native/{frame}.wasm"));
        format!("{}{}", wings_native::page::runtime::wasm::MARKER, path.canonicalize().expect("sh build-rust.sh changes, in plugins/").display())
    };
    host.start_main(&module("main"), |event| {
        if let wings_native::page::runtime::Event::Error { message, .. } = event {
            panic!("{message}");
        }
    })
    .unwrap();
    let mut cx = app();
    for (frame, width, height) in [("sidebar", 1000.0, 760.0), ("sidebar", 640.0, 760.0), ("sidebar", 470.0, 760.0), ("sidebar", 360.0, 760.0), ("sidebar", 250.0, 760.0), ("graph", 1100.0, 420.0)] {
        let source = module(frame);
        let handle = cx
            .open_offscreen_window(size(px(width), px(height)), |_, cx| cx.new(|cx| PageView::in_plugin(&host, &source, cx)))
            .unwrap();
        let window = handle.into();
        handle.read_with(&cx, |view, _| view.set_visible(true)).unwrap();
        let shown = |cx: &mut VisualTestAppContext, expected: &str, name: &str| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !handle.read_with(cx, |view, _| view.text().contains(expected)).unwrap() {
                assert!(Instant::now() < deadline, "page did not show {expected:?}: {}", handle.read_with(cx, |view, _| view.text()).unwrap());
                wait(cx, window, Duration::from_millis(20));
            }
            wait(cx, window, Duration::from_millis(300));
            save(cx, window, out.join(format!("changes-{name}-{width}.png")));
        };
        if frame == "graph" {
            shown(&mut cx, "5 commits on every branch", "graph");
        } else {
            shown(&mut cx, "shipping.ts", "files");
            assert!(handle.read_with(&cx, |view, _| view.press_chip("History")).unwrap());
            shown(&mut cx, "Add coupon validation", "history");
            assert!(handle.read_with(&cx, |view, _| view.press_chip("Graph")).unwrap());
            // The graph's rows aren't text, so this waits for its git log to be read.
            wait(&mut cx, window, Duration::from_millis(700));
            shown(&mut cx, "acme-web", "sidebar-graph");
            // The pick is kept per repo, and the next width starts on Files again.
            assert!(handle.read_with(&cx, |view, _| view.press_chip("Files")).unwrap());
            wait(&mut cx, window, Duration::from_millis(300));
        }
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
    // A branch of thousands of files against main, as a big feature branch is: the Branch list stops at its cap and
    // ends in "Showing N of M files" with View all.
    git(0, &["add", "-A"]);
    git(0, &["commit", "-qm", "Save the shop's changes"]);
    git(0, &["checkout", "-q", "-b", "feature/196116-be-prescription-tracker-list-add-the-patient-referral-and-prescription-columns"]);
    for (area, folders) in [("BoundedContext", 5), ("DHP", 3), ("Framework", 2)] {
        for folder in 0..folders {
            let dir = root.join(format!("src/{area}/Module{folder}/Application/Handlers"));
            std::fs::create_dir_all(&dir).unwrap();
            for file in 0..(if area == "BoundedContext" { 300 } else { 200 }) {
                std::fs::write(dir.join(format!("Prescription{file:04}Handler.cs")), format!("class Handler{file} {{}}\n")).unwrap();
            }
        }
    }
    git(0, &["add", "-A"]);
    git(0, &["commit", "-qm", "Add the prescription handlers"]);
    for (width, height) in [(1000.0, 760.0), (640.0, 760.0), (250.0, 760.0)] {
        let source = module("sidebar");
        let handle = cx
            .open_offscreen_window(size(px(width), px(height)), |_, cx| cx.new(|cx| PageView::in_plugin(&host, &source, cx)))
            .unwrap();
        let window = handle.into();
        handle.read_with(&cx, |view, _| view.set_visible(true)).unwrap();
        wait(&mut cx, window, Duration::from_millis(500));
        assert!(handle.read_with(&cx, |view, _| view.press_chip("Branch")).unwrap());
        let deadline = Instant::now() + Duration::from_secs(10);
        while !handle.read_with(&cx, |view, _| view.text().contains("Showing")).unwrap() {
            assert!(Instant::now() < deadline, "page did not show the cap: {}", handle.read_with(&cx, |view, _| view.text()).unwrap());
            wait(&mut cx, window, Duration::from_millis(20));
        }
        wait(&mut cx, window, Duration::from_millis(300));
        save(&mut cx, window, out.join(format!("changes-big-branch-{width}-{height}.png")));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
    // A project whose folder isn't in a git repo.
    let plain = dev.join("notes");
    std::fs::create_dir_all(&plain).unwrap();
    let plain = plain.canonicalize().unwrap().to_string_lossy().into_owned();
    host.publish_panes(vec![PaneEntry {
        pane_id: "2".into(),
        cwd: plain.clone(),
        command: "zsh".into(),
        project: "notes".into(),
        project_id: plain,
        session: None,
        focused: true,
    }]);
    for width in [1000.0, 640.0] {
        let source = module("sidebar");
        let handle = cx.open_offscreen_window(size(px(width), px(400.0)), |_, cx| cx.new(|cx| PageView::in_plugin(&host, &source, cx))).unwrap();
        let window = handle.into();
        handle.read_with(&cx, |view, _| view.set_visible(true)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !handle.read_with(&cx, |view, _| view.text().contains("No git repo here.")).unwrap() {
            assert!(Instant::now() < deadline, "page did not say there's no repo: {}", handle.read_with(&cx, |view, _| view.text()).unwrap());
            wait(&mut cx, window, Duration::from_millis(20));
        }
        wait(&mut cx, window, Duration::from_millis(300));
        save(&mut cx, window, out.join(format!("changes-no-repo-{width}.png")));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}

/// A page with a titled Button and a titled Text, each pointed at until its tooltip shows.
pub(super) fn tooltips(out: PathBuf) {
    let words = |id: u64, text: &str| json!([{ "id": id, "type": "#text", "text": text }]);
    let source = fake::page("page", move |_| {
        json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Page", "children": [
            { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                { "id": 3, "type": "Button", "props": { "variant": "outline", "title": "Opens a terminal as this account running claude auth login" }, "children": words(4, "Sign in") },
                { "id": 5, "type": "Text", "props": { "tone": "muted", "title": "/Users/ada/.claude-work" }, "children": words(6, "ada@example.com") }] }] }] })
    });
    let host = PluginHost::new(PluginConfig { id: "tooltips".into(), root: out.join("fixture-storage-tooltips"), scope: "shot".into() });
    let mut cx = app();
    for width in [1000.0, 640.0] {
        let handle = cx.open_offscreen_window(size(px(width), px(240.0)), |_, cx| cx.new(|cx| PageView::in_plugin(&host, &source, cx))).unwrap();
        let window = handle.into();
        wait(&mut cx, window, Duration::from_millis(800));
        for (name, at) in [("button", point(px(40.0), px(44.0))), ("text", point(px(40.0), px(80.0)))] {
            cx.simulate_mouse_move(window, at, None, Modifiers::default());
            wait(&mut cx, window, Duration::from_millis(100));
            cx.advance_clock(Duration::from_millis(600));
            wait(&mut cx, window, Duration::from_millis(100));
            save(&mut cx, window, out.join(format!("tooltip-{name}-{width}.png")));
            cx.simulate_mouse_move(window, point(px(width - 5.0), px(230.0)), None, Modifiers::default());
            wait(&mut cx, window, Duration::from_millis(100));
        }
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}

/// A `PromptRail`: closed at the first, a middle and the last of 214 prompts and with 12, then its list open, searched
/// and with nothing found. At 1000 points it sits beside a column, at 640 in a slim split; the open list in the light
/// theme too.
pub(super) fn prompt_rail(out: PathBuf) {
    use wings_native::theme::{self, Theme};
    const TITLES: [&str; 7] = [
        "Fix the build, it fails on CI",
        "Why is the checkout total wrong with a coupon?",
        "Add a test for that",
        "Rename the cart module",
        "Now the settings page, and make the empty state on it less plain than it is",
        "Can you check the last commit?",
        "Run the tests again",
    ];
    const REPLIES: [&str; 4] = [
        "I read the cart module first. The total is computed twice, once when a coupon applies and once on submit, and the two disagree by the tax, so I moved it to one place.",
        "Done. The tests pass, and I added one that fails on the old code.",
        "The page now shows what to do first, with one button.",
        "It comes from the resize step, which ran before the layout settled.",
    ];
    let host = PluginHost::new(PluginConfig { id: "prompt-rail".into(), root: out.join("fixture-storage-prompt-rail"), scope: "shot".into() });
    let height = 560.0;
    let mut cx = app();
    let shots: [(&str, usize, usize, f32, Theme, Option<&str>, bool); 11] = [
        ("first", 214, 0, 1000.0, Theme::Wings, None, false),
        ("middle", 214, 127, 1000.0, Theme::Wings, None, false),
        ("last", 214, 213, 1000.0, Theme::Wings, None, false),
        ("few", 12, 5, 1000.0, Theme::Wings, None, false),
        ("open", 214, 127, 1000.0, Theme::Wings, None, true),
        ("search", 214, 127, 1000.0, Theme::Wings, Some("coupon"), true),
        ("none", 214, 127, 1000.0, Theme::Wings, Some("nothing like it"), true),
        ("middle", 214, 127, 640.0, Theme::Wings, None, false),
        ("open", 214, 213, 640.0, Theme::Wings, None, true),
        ("search", 214, 127, 640.0, Theme::Wings, Some("tax"), true),
        ("light-open", 214, 127, 1000.0, Theme::Light, None, true),
    ];
    for (name, count, current, width, palette, search, open) in shots {
        theme::set(palette, false);
        let source = fake::page("page", move |_| {
            let marks: Vec<_> = (0..count)
                .map(|n| json!({
                    "title": TITLES[n % TITLES.len()],
                    "preview": REPLIES[n % REPLIES.len()],
                    "day": if n * 3 < count { "16 Dec" } else if n * 3 < count * 2 { "Yesterday" } else { "Today" },
                    "time": format!("{:02}:{:02}", 9 + n % 9, n * 7 % 60),
                }))
                .collect();
            let rail = |beside: Option<u32>| json!({ "id": 3, "type": "PromptRail", "props": { "marks": marks, "current": current, "beside": beside, "onSelect": "3:onSelect" } });
            let words = |id: u64| json!({ "id": id, "type": "Text", "children": [{ "id": id + 1, "type": "#text", "text": "The conversation sits here, to the right of the rail, and runs under the list while it is open." }] });
            let body = if width >= 1000.0 {
                json!({ "id": 1, "type": "Stack", "props": { "fill": true, "gap": "none" }, "children": [rail(Some(700)),
                    { "id": 5, "type": "Stack", "props": { "maxWidth": 700 }, "children": [words(10), words(12), words(14)] }] })
            } else {
                json!({ "id": 1, "type": "Split", "props": { "defaultSize": 64 }, "children": [
                    { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [rail(None)] },
                    { "id": 4, "type": "Slot", "props": { "name": "end" }, "children": [words(10), words(12), words(14)] }] })
            };
            json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [body] })
        });
        let handle = cx.open_offscreen_window(size(px(width), px(height)), |_, cx| cx.new(|cx| PageView::in_plugin(&host, &source, cx))).unwrap();
        handle.update(&mut cx, |view, _, cx| view.draw_layers_for_shots(cx)).unwrap();
        let window = handle.into();
        wait(&mut cx, window, Duration::from_millis(800));
        // The rail's left: hung off the column's, or the window's in the split.
        let left = if width >= 1000.0 { (width - 700.0) / 2.0 - 92.0 } else { 0.0 };
        if open {
            cx.simulate_mouse_move(window, point(px(left + 12.0), px(height / 2.0)), None, Modifiers::default());
            wait(&mut cx, window, Duration::from_millis(400));
        }
        if let Some(typed) = search {
            cx.simulate_click(window, point(px(left + 100.0), px(28.0)), Modifiers::default());
            wait(&mut cx, window, Duration::from_millis(100));
            cx.simulate_input(window, typed);
            wait(&mut cx, window, Duration::from_millis(200));
        }
        save(&mut cx, window, out.join(format!("prompt-rail-{name}-{width}.png")));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}

/// The pages of `shot_plugins/ui_gallery.json`, which the Rust SDK's `ui` builders draw, at 1000 and 640 points.
pub(super) fn ui_gallery(out: PathBuf) {
    let gallery: serde_json::Value = serde_json::from_str(include_str!("ui_gallery.json")).expect("the gallery is JSON");
    let host = PluginHost::new(PluginConfig { id: "ui-gallery".into(), root: out.join("fixture-storage-ui-gallery"), scope: "shot".into() });
    let mut cx = app();
    for (name, height) in [("widgets", 1500.0), ("panes", 560.0), ("tabs", 300.0)] {
        let tree = gallery[name].clone();
        let source = fake::page("page", move |_| tree.clone());
        for width in [1000.0, 640.0] {
            let handle = cx.open_offscreen_window(size(px(width), px(height)), |_, cx| cx.new(|cx| PageView::in_plugin(&host, &source, cx))).unwrap();
            let window = handle.into();
            wait(&mut cx, window, Duration::from_millis(800));
            save(&mut cx, window, out.join(format!("ui-gallery-{name}-{width}.png")));
            let _ = cx.update_window(window, |_, window, _| window.remove_window());
        }
    }
}

/// A page that stopped, with its error and Reload, at a tab's widths and a popover's.
pub(super) fn stopped(out: PathBuf) {
    // Shows "Up", then stops a moment later as a page that never gives the turn back is stopped.
    struct Hangs;
    impl Guest for Hangs {
        fn start(&mut self, cx: &mut Cx<'_>) {
            cx.render(&json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Text", "children": [{ "id": 2, "type": "#text", "text": "Up" }] }] }));
            cx.later(100);
        }
        fn timer(&mut self, cx: &mut Cx<'_>, _id: u32) {
            cx.stop("the page ran for too long and was stopped");
        }
    }
    let source = fake::source("page", || Box::new(Hangs));
    let host = PluginHost::new(PluginConfig { id: "stopped".into(), root: out.join("fixture-storage-stopped"), scope: "shot".into() });
    let mut cx = app();
    for width in [1000.0, 640.0, 320.0] {
        let handle = cx.open_offscreen_window(size(px(width), px(240.0)), |_, cx| cx.new(|cx| PageView::in_plugin(&host, &source, cx))).unwrap();
        let window = handle.into();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !handle.read_with(&cx, |view, _| view.stopped()).unwrap() {
            assert!(Instant::now() < deadline, "the page never stopped");
            wait(&mut cx, window, Duration::from_millis(20));
        }
        save(&mut cx, window, out.join(format!("stopped-{width}.png")));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}

/// A page's `Dialog` opening and closing, each caught a few frames in and settled.
pub(super) fn page_dialog(out: PathBuf) {
    let words = |id: u64, text: &str| json!([{ "id": id, "type": "#text", "text": text }]);
    let mut open = false;
    let source = fake::page("page", move |event| {
        match event {
            Some(("3:onClick", _)) => open = true,
            Some(("9:onClick" | "6:onClose", _)) => open = false,
            _ => {}
        }
        let mut body = vec![
            json!({ "id": 3, "type": "Button", "props": { "onClick": "3:onClick" }, "children": words(4, "Open") }),
            json!({ "id": 5, "type": "Text", "children": words(6, "The page under the dialog") }),
        ];
        if open {
            body.push(json!({ "id": 6, "type": "Dialog", "props": { "title": "Clear the list?", "width": 360, "onClose": "6:onClose" },
                "children": [
                    { "id": 7, "type": "Text", "children": words(8, "Inside the dialog") },
                    { "id": 9, "type": "Button", "props": { "onClick": "9:onClick" }, "children": words(10, "Done") }] }));
        }
        json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Page", "children": [
            { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": body }] }] })
    });
    let host = PluginHost::new(PluginConfig { id: "page-dialog".into(), root: out.join("fixture-storage-page-dialog"), scope: "shot".into() });
    let mut cx = app();
    for width in [1000.0, 640.0] {
        let handle = cx.open_offscreen_window(size(px(width), px(480.0)), |_, cx| cx.new(|cx| PageView::in_plugin(&host, &source, cx))).unwrap();
        let window = handle.into();
        handle.read_with(&cx, |view, _| view.set_visible(true)).unwrap();
        let until = |cx: &mut VisualTestAppContext, shown: bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while handle.read_with(cx, |view, _| view.text().contains("Inside the dialog")).unwrap() != shown {
                assert!(Instant::now() < deadline, "the dialog never {}", if shown { "opened" } else { "closed" });
                wait(cx, window, Duration::from_millis(20));
            }
        };
        let name = |state: &str| out.join(format!("page-dialog-{state}-{width}.png"));
        until(&mut cx, false);
        wait(&mut cx, window, Duration::from_millis(300));
        let deadline = Instant::now() + Duration::from_secs(10);
        while !handle.read_with(&cx, |view, _| view.press("Open", 0)).unwrap() {
            assert!(Instant::now() < deadline, "nothing to press");
            wait(&mut cx, window, Duration::from_millis(20));
        }
        until(&mut cx, true);
        save(&mut cx, window, name("open-mid"));
        wait(&mut cx, window, Duration::from_millis(300));
        save(&mut cx, window, name("open-done"));
        assert!(handle.read_with(&cx, |view, _| view.press("Done", 0)).unwrap());
        until(&mut cx, false);
        save(&mut cx, window, name("close-mid"));
        wait(&mut cx, window, Duration::from_millis(300));
        save(&mut cx, window, name("close-done"));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}
