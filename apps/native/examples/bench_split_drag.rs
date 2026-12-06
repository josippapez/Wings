//! What a step of dragging a docked column's edge (Claude chat's side pane) costs in the whole window: a long chat beside a
//! docked, resizable column in a tab of the workspace, drawn offscreen with real Metal and real text. Prints the median, p90
//! and max ms of a frame (the pointer's move and the window drawn) and how often each view rendered.
//! cargo run --release --manifest-path apps/native/Cargo.toml --example bench_split_drag --features test-support
//! `BENCH_DRAG_STEPS=<n>` frames (120).

use std::time::{Duration, Instant};

use gpui::{AnyWindowHandle, AppContext, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, VisualTestAppContext, point, px, size};
use serde_json::{Value, json};
use wings_native::{
    actions,
    host::Config,
    icons::Assets,
    installed::fixture::{Data, fixture_main},
    page::runtime::fake,
    ui::readout::Readout,
    workspace::Workspace,
};

fn main() {
    let fake = std::env::temp_dir().join("wings-native-bench-split-drag");
    let _ = std::fs::remove_dir_all(&fake);
    let mut spaces = Vec::new();
    for i in 0..16 {
        let folder = fake.join(format!("project-{i}"));
        std::fs::create_dir_all(folder.join(".git")).unwrap();
        std::fs::write(folder.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        spaces.push(json!({ "id": format!("p{i}"), "name": format!("project-{i}"), "path": folder }));
    }
    std::fs::write(fake.join("spaces.json"), serde_json::to_string(&spaces).unwrap()).unwrap();
    let project = fake.join("project-0");
    let mut config = Config::parse(["--project".into(), project.clone().into_os_string()], &project).unwrap().unwrap();
    config.state = None;
    config.ai = None;
    config.semantic = None;
    config.projects = Some(fake.join("spaces.json"));
    std::fs::create_dir_all(fake.join("claude/sessions")).unwrap();
    config.agents = Some(fake.join("claude"));
    let data = Data::temp();
    let chat = chat();
    data.install_script(
        "drag",
        json!({ "contributes": { "views": [{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "newTab": true, "button": false }] } }),
        &fixture_main(),
        &[("chat", &chat)],
        "bench-split-drag",
    );
    config.plugins = Some(data.paths());
    let mut cx = VisualTestAppContext::with_asset_source(gpui_platform::current_platform(false), std::sync::Arc::new(Assets));
    cx.executor().allow_parking();
    cx.update(actions::bind);
    let handle = cx
        .open_offscreen_window(size(px(1400.0), px(900.0)), move |window, cx| cx.new(|cx| Workspace::new(config, window, cx)))
        .unwrap();
    let window: AnyWindowHandle = handle.into();
    settle(&mut cx, window, Duration::from_secs(2));
    handle
        .update(&mut cx, |workspace, window, cx| {
            assert!(workspace.open_plugin_view("drag", "chat", None, window, cx), "the chat opens");
            window.activate_window();
        })
        .unwrap();
    settle(&mut cx, window, Duration::from_secs(2));
    let page = handle.read_with(&cx, |workspace, _| workspace.tab_page()).unwrap().expect("the chat's tab");
    let deadline = Instant::now() + Duration::from_secs(20);
    while !page.read_with(&cx, |view, _| view.text().contains("Side pane")) {
        assert!(Instant::now() < deadline, "the page never drew");
        settle(&mut cx, window, Duration::from_millis(50));
    }
    settle(&mut cx, window, Duration::from_millis(500));
    let column = wings_native::ui::spot_at("page-split-dock-1").expect("the column is drawn");
    let steps: usize = std::env::var("BENCH_DRAG_STEPS").ok().and_then(|n| n.parse().ok()).unwrap_or(120);
    let mut x = column.origin.x.as_f32() - 4.0;
    let y = px(400.0);
    cx.simulate_event(
        window,
        MouseDownEvent { position: point(px(x), y), button: MouseButton::Left, modifiers: Default::default(), click_count: 1, first_mouse: false },
    );
    settle(&mut cx, window, Duration::from_millis(100));
    let mut readout = Readout::new();
    readout.begin_measure().unwrap();
    readout.restart_measure().unwrap();
    let renders = page.read_with(&cx, |view, _| view.renders());
    let mut frames = Vec::new();
    for at in 0..steps {
        // Back and forth over 180 points, 3 a frame.
        x += if (at / 60) % 2 == 0 { -3.0 } else { 3.0 };
        let begun = Instant::now();
        cx.simulate_event(
            window,
            MouseMoveEvent { position: point(px(x), y), pressed_button: Some(MouseButton::Left), modifiers: Default::default() },
        );
        cx.run_until_parked();
        let _ = cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx));
        frames.push(begun.elapsed().as_secs_f64() * 1000.0);
    }
    let measured = readout.end_measure().unwrap();
    let renders = page.read_with(&cx, |view, _| view.renders()) - renders;
    cx.simulate_event(
        window,
        MouseUpEvent { position: point(px(x), y), button: MouseButton::Left, modifiers: Default::default(), click_count: 1 },
    );
    let wide = wings_native::ui::spot_at("page-split-dock-1").expect("the column is drawn").size.width.as_f32();
    frames.sort_by(f64::total_cmp);
    let at = |share: f64| frames[((frames.len() - 1) as f64 * share) as usize];
    let per: Vec<String> = measured.renders.iter().map(|(view, count)| format!("{view} {count}")).collect();
    println!(
        "[measure] docked column drag in a workspace, {steps} frames, the column ended {wide} wide: median {:.2} ms, p90 {:.2} ms, max {:.2} ms; the page rendered {renders} times; renders: {}",
        at(0.5),
        at(0.9),
        at(1.0),
        per.join(", ")
    );
}

fn settle(cx: &mut VisualTestAppContext, window: AnyWindowHandle, duration: Duration) {
    let until = Instant::now() + duration;
    while Instant::now() < until {
        cx.run_until_parked();
        cx.advance_clock(Duration::from_millis(20));
        let _ = cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx));
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn text(id: usize, words: String) -> Value {
    json!({ "id": id, "type": "Text", "children": [{ "id": id + 1, "type": "#text", "text": words }] })
}

/// A long chat beside a docked, resizable column, as Claude chat draws its pane.
fn chat() -> String {
    fake::page("page", move |_| {
        let turns: Vec<Value> = (0..120usize)
            .map(|turn| {
                let id = 1000 + turn * 10;
                json!({ "id": id, "type": "Card", "props": {}, "children": [
                    text(id + 1, format!("Turn {turn}: refactor the API client")),
                    text(id + 3, "The client now retries once on a dropped connection and reads the token from the keychain. ".repeat(4)),
                    { "id": id + 5, "type": "Button", "props": { "onClick": format!("{}:onClick", id + 5) }, "children": [{ "id": id + 6, "type": "#text", "text": "Copy" }] },
                ] })
            })
            .collect();
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split",
            "props": { "defaultSize": 420, "side": "end", "dock": true, "collapseBelow": 900, "minSize": 280,
                "minRest": 480, "resetSize": 420, "onResize": "1:resize", "insetColumn": 700, "insetLeast": 650 }, "children": [
            { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [
                { "id": 3, "type": "Scroll", "props": {}, "children": [{ "id": 4, "type": "Stack", "props": { "gap": "l" }, "children": turns }] }] },
            { "id": 6, "type": "Slot", "props": { "name": "end" }, "children": [text(7, "Side pane".into())] }] }] })
    })
}
