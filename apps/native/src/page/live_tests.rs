//! The guard for every page: no node that moves on its own draws its page again for a step of it. A spinner, a working
//! dot, a pulsing line, a line that counts its seconds, and a pulsing line that counts, each moves in the window's layer
//! for its kind (`ui::live`), drawn as the workspace draws them: a view of its own for each kind over the page, kept as
//! last drawn and put on screen. One that moved in the page drew the whole page again at each step, which in a long
//! chat kept a core busy while an agent worked.

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use gpui::{Entity, Global, StyleRefinement, TestApp, TestAppWindow, Window, div, prelude::*};
use serde_json::{Value, json};

use super::{
    plugin::{PluginHost, tests::Root},
    runtime::fake,
    view::PageView,
};
use crate::ui::{
    SPIN_STEP,
    live::{self, Kind},
    place_view, slots,
};

/// The plugin a page runs in and the folder of its storage, kept for as long as the app runs.
struct Hosted {
    _host: Arc<PluginHost>,
    _root: Root,
}

impl Global for Hosted {}

/// The tab's page, kept as last drawn and put on screen, with the window's layers for what moves in pages over it, each
/// a view of its own, counting the window's draws.
struct Tab {
    page: Entity<PageView>,
    layers: [Entity<live::Layer>; 5],
    drawn: usize,
}

impl Render for Tab {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.drawn += 1;
        let id = window.window_handle().window_id();
        slots::start_draw(id);
        place_view(self.page.entity_id(), id);
        div()
            .relative()
            .size_full()
            .child(self.page.clone().cached(StyleRefinement::default().size_full()))
            .children(self.layers.clone())
    }
}

/// Every node kind that moves on its own, the layer it moves in, and the node.
fn moving() -> Vec<(&'static str, Kind, Value)> {
    let line = |props: Value| json!({ "id": 3, "type": "Text", "props": props, "children": [{ "id": 4, "type": "#text", "text": "Working" }] });
    let since = 1_763_470_000_000u64;
    vec![
        ("a spinner", Kind::ViewSpinners, json!({ "id": 3, "type": "Spinner", "props": { "label": "Running" } })),
        ("a large spinner", Kind::ViewSpinners, json!({ "id": 3, "type": "Spinner", "props": { "size": "large" } })),
        (
            "a loading tab",
            Kind::ViewSpinners,
            json!({ "id": 3, "type": "TabStrip", "props": { "label": "Tabs" }, "children": [
                { "id": 5, "type": "Tab", "props": { "id": "t1", "title": "Sign in", "active": true, "loading": true } }] }),
        ),
        ("a gauge waiting for its number", Kind::Progress, json!({ "id": 3, "type": "Gauge", "props": { "label": "Week", "loading": true } })),
        ("a working dot", Kind::ViewSpinners, json!({ "id": 3, "type": "Dot", "props": { "state": "working" } })),
        ("a pulsing line", Kind::Pulses, line(json!({ "tone": "muted", "shimmer": true }))),
        ("a pulsing line that counts", Kind::Pulses, line(json!({ "tone": "muted", "shimmer": true, "since": since }))),
        // Claude chat's working line, which keeps its count after the ellipsis when cut short.
        ("a pulsing line cut short that counts", Kind::Pulses, line(json!({ "tone": "muted", "shimmer": true, "truncate": true, "since": since }))),
        // A background task's "Running · 12s": it drew its page each second.
        ("a line that counts", Kind::Counts, line(json!({ "tone": "muted", "since": since }))),
    ]
}

/// A fill page, as Claude chat's, of `node` and a line to know it is drawn, in a tab, in front, where a line pulses.
fn open_tab(node: Value) -> (TestApp, TestAppWindow<Tab>) {
    open_tab_in(TestApp::new(), node)
}

/// `open_tab` in `app`.
fn open_tab_in(mut app: TestApp, node: Value) -> (TestApp, TestAppWindow<Tab>) {
    app.background_executor().allow_parking();
    let root = Root::new();
    let host = Arc::new(PluginHost::new(root.config("fixture")));
    app.update(|cx| cx.set_global(Hosted { _host: host.clone(), _root: root }));
    let source = fake::page("page", move |_| {
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Page", "props": { "flush": true }, "children": [
            { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                node.clone(),
                { "id": 8, "type": "Text", "children": [{ "id": 9, "type": "#text", "text": "Step 99 passes" }] }
            ] }] }] })
    });
    let mut window = app.open_window(move |_, cx| Tab {
        page: cx.new(|cx| PageView::in_plugin(&host, &source, cx).in_card()),
        layers: [Kind::ViewSpinners, Kind::Pulses, Kind::Counts, Kind::Hovers, Kind::Progress].map(|kind| cx.new(|_| live::Layer::new(kind))),
        drawn: 0,
    });
    window.update(|_, window, _| window.activate_window());
    let deadline = Instant::now() + Duration::from_secs(10);
    while !window.read(|tab, cx| tab.page.read(cx).text().contains("Step 99")) {
        assert!(Instant::now() < deadline, "the page never drew its tree");
        app.run_until_parked();
        window.draw();
        thread::sleep(Duration::from_millis(5));
    }
    // Let its content come in (`motion::RISE`), so what is measured is in its place and nothing is moving.
    app.advance_clock(crate::ui::motion::RISE * 2);
    app.run_until_parked();
    window.update(|_, window, cx| {
        window.simulate_next_frame(cx);
    });
    app.run_until_parked();
    window.draw();
    (app, window)
}

#[test]
fn no_node_that_moves_draws_its_page_for_a_step() {
    for (what, kind, node) in moving() {
        let (app, mut window) = open_tab(node);
        let in_layer = window.update(|_, window, _| slots::shown(window.window_handle().window_id(), kind.layer()).len());
        assert_eq!(in_layer, 1, "{what} moves in the {} layer", kind.layer());
        let drawn = |window: &TestAppWindow<Tab>| window.read(|tab, cx| (tab.page.read(cx).renders(), tab.drawn));
        let (pages, frames) = drawn(&window);
        // A second of the spinners' steps, then two of a count's.
        for _ in 0..30 {
            app.advance_clock(SPIN_STEP);
            app.run_until_parked();
        }
        for _ in 0..2 {
            app.advance_clock(Duration::from_secs(1));
            app.run_until_parked();
        }
        let (pages, frames) = (drawn(&window).0 - pages, drawn(&window).1 - frames);
        eprintln!("[measure] {what}, 3 s: the page rendered {pages} times, the window drew {frames}");
        assert_eq!(pages, 0, "{what} drew its page {pages} times");
        assert!(frames >= 2, "{what} never moved: the window drew {frames} times");
    }
}

/// A count that grows a digit ("9s" to "10s") is wider than the slot the page measured with the shorter text: the page
/// draws again once then, so the words keep their room, and not at the steps between. Before, the layer wrapped the
/// longer words inside the old slot and clipped them.
#[test]
fn a_count_that_grows_wider_draws_its_page_once_for_it() {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    // In a row, as a status line is, so the words size their box and the slot is as wide as they were.
    let node = json!({ "id": 5, "type": "Row", "children": [{ "id": 3, "type": "Text", "props": { "tone": "muted", "since": now - 9_700 },
        "children": [{ "id": 4, "type": "#text", "text": "Thinking" }] }] });
    let (app, mut window) = open_tab(node);
    let pages = |window: &TestAppWindow<Tab>| window.read(|tab, cx| tab.page.read(cx).renders());
    let before = pages(&window);
    // Still "9s": the width holds, the page stays.
    app.advance_clock(Duration::from_secs(1));
    app.run_until_parked();
    assert_eq!(pages(&window) - before, 0, "the page drew while the count held its width");
    // Set up in under 300 ms, so it said "9s"; now it says "10s".
    thread::sleep(Duration::from_millis(400));
    for _ in 0..3 {
        app.advance_clock(Duration::from_secs(1));
        app.run_until_parked();
        window.draw();
    }
    assert_eq!(pages(&window) - before, 1, "the page draws once for the wider count");
}

/// A running tool call's time at the end of its card's header ("9s" to "10s"), with nothing else in the window moving
/// (the spinner beside it turns outside GPUI's drawing in the app): the page draws again for the wider count by itself,
/// in the frames that follow the layer's step, and the slot takes the room. The layer asked for it while it was being
/// drawn, which GPUI keeps for the window's next draw but doesn't draw for, so the "s" stayed cut off at the card's edge
/// until something else drew the window.
#[test]
fn a_count_that_grows_wider_draws_its_page_without_another_frame() {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    let text = |id: u64, props: Value, words: &str| json!({ "id": id, "type": "Text", "props": props, "children": [{ "id": id + 100, "type": "#text", "text": words }] });
    let node = json!({ "id": 5, "type": "Row", "props": { "gap": "s", "align": "center" }, "children": [
        text(6, json!({ "weight": "medium" }), "Command"),
        text(7, json!({ "mono": true, "truncate": true }), "sed -i s|  // The row"),
        { "id": 8, "type": "Stack", "props": { "grow": true } },
        text(3, json!({ "tone": "muted", "size": "small", "since": now - 9_700 }), "")] });
    let (app, window) = open_tab(node);
    let pages = |window: &TestAppWindow<Tab>| window.read(|tab, cx| tab.page.read(cx).renders());
    let before = pages(&window);
    // Set up in under 300 ms, so it said "9s"; after this it says "10s". No `window.draw()`: only what GPUI draws by itself.
    thread::sleep(Duration::from_millis(400));
    // Two seconds: the layer's step in them is the window's last draw before the next second.
    for _ in 0..2 {
        app.advance_clock(Duration::from_secs(1));
        app.run_until_parked();
    }
    assert_eq!(pages(&window) - before, 1, "the page draws once for the wider count, without another frame of the window");
}

/// A subagent's "Opus 5.5 · 58 tool calls · 35m 40s" beside its "3 blocked", in a side panel too narrow for both on one
/// line: the page wraps the words, and so does the layer that counts them. It drew them on one line, over the badge.
#[test]
fn a_count_that_wraps_in_its_page_wraps_in_its_layer() {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    let node = |width: u32| json!({ "id": 5, "type": "Stack", "props": { "width": width }, "children": [{ "id": 3, "type": "Text", "props": { "tone": "muted", "since": now - 2_140_300 },
        "children": [{ "id": 4, "type": "#text", "text": "Opus 5.5 · 58 tool calls" }] }] });
    for (width, lines) in [(120, 2..=4), (400, 1..=1)] {
        let (_app, mut window) = open_tab(node(width));
        window.draw();
        let laid = crate::ui::laid_lines();
        assert!(lines.contains(&laid.len()), "{width} points wide: {laid:?}");
        assert!(laid.concat().contains("58 tool") && laid.concat().contains("35m"), "all of it shows: {laid:?}");
    }
}

/// A helper's running time beside its name is a text with no words and a `since`: it counts the time alone, with no dot in
/// front. It drew nothing, as an empty text takes no line.
#[test]
fn a_count_with_no_words_is_the_time_alone() {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    let node = json!({ "id": 5, "type": "Row", "children": [{ "id": 3, "type": "Text", "props": { "tone": "muted", "since": now - 2_140_300 },
        "children": [{ "id": 4, "type": "#text", "text": "" }] }] });
    let (_app, mut window) = open_tab(node);
    window.draw();
    let laid = crate::ui::laid_lines().concat();
    assert!(laid.contains("35m") && !laid.contains('·'), "the time alone: {laid:?}");
}

/// Claude chat's "Running <a long command> · 2s" cut short beside its Run in background button: the command gives way and
/// the count shows whole. Cut as one line, the ellipsis took the count.
#[test]
fn a_count_cut_short_keeps_its_time() {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    let words = "Running sh scripts/build.sh cargo test --manifest-path apps/native/Cargo.toml --features test-support";
    let node = json!({ "id": 5, "type": "Stack", "props": { "width": 360 }, "children": [
        { "id": 6, "type": "Row", "props": { "gap": "s", "align": "center" }, "children": [
            { "id": 3, "type": "Text", "props": { "tone": "muted", "truncate": true, "since": now - 2_140_300 },
                "children": [{ "id": 4, "type": "#text", "text": words }] },
            { "id": 7, "type": "Button", "props": { "onClick": "7:onClick" }, "children": [{ "id": 8, "type": "#text", "text": "Run in background" }] }] }] });
    let (_app, mut window) = open_tab(node);
    window.draw();
    let laid = crate::ui::laid_lines().concat();
    assert!(laid.contains("35m"), "the count shows: {laid:?}");
}

/// The working line cut short, set in the app's own fonts: its " · 2s" comes right after the ellipsis, a space apart as in
/// a line that isn't cut. The words' box took all the room the count left it, and GPUI cut them a letter short of it and
/// by their letters' widths one at a time, wider than the line it sets: the dot stood up to 20 points after the ellipsis.
#[test]
fn a_count_cut_short_follows_its_ellipsis() {
    let mut app = TestApp::with_text_system(Arc::new(gpui_apple::AppleTextSystem::new()));
    app.update(|cx| crate::fonts::load(cx));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    let words = "Running sh scripts/build.sh cargo test --manifest-path apps/native/Cargo.toml --features test-support";
    let node = json!({ "id": 5, "type": "Stack", "props": { "width": 480 }, "children": [
        { "id": 6, "type": "Row", "props": { "gap": "s", "align": "center" }, "children": [
            { "id": 3, "type": "Text", "props": { "tone": "muted", "shimmer": true, "truncate": true, "since": now - 2_000 },
                "children": [{ "id": 4, "type": "#text", "text": words }] },
            { "id": 7, "type": "Button", "props": { "onClick": "7:onClick" }, "children": [{ "id": 8, "type": "#text", "text": "Run in background" }] }] }] });
    let (_app, mut window) = open_tab_in(app, node);
    window.draw();
    let laid = crate::ui::laid_layouts();
    // Where a letter of the lines the layer drew starts, or ends.
    let at = |letter: char, after: bool| {
        laid.iter().find_map(|line| {
            let text = line.wrapped_text();
            let index = text.find(letter)? + if after { letter.len_utf8() } else { 0 };
            line.position_for_index(index).map(|point| f32::from(point.x))
        })
    };
    let said: Vec<String> = laid.iter().map(|line| line.wrapped_text()).collect();
    let (ellipsis, dot) = (at('…', true).expect("the words are cut short"), at('·', false).expect("the count shows"));
    let space = window.update(|_, window, _| {
        let style = window.text_style();
        f32::from(window.text_system().shape_line(" ".into(), style.font_size.to_pixels(window.rem_size()), &[style.to_run(1)], None).width)
    });
    assert!(dot - ellipsis <= space + 1.0, "the dot is {} points after the ellipsis, a space is {space}: {said:?}", dot - ellipsis);
}

/// A chat's reply shows when it was done while it is pointed at, in the layer for that: coming onto one, crossing to the next
/// and leaving them draw the layer and never the page, which took 60 ms at 400 replies.
#[test]
fn words_that_show_on_hover_never_draw_their_page() {
    let reply = |id: u64| json!({ "id": id, "type": "Stack", "props": { "hoverGroup": true, "width": 300 }, "children": [
        { "id": id + 1, "type": "Text", "children": [{ "id": id + 2, "type": "#text", "text": "The tests pass." }] },
        { "id": id + 3, "type": "Text", "props": { "tone": "muted", "showOnHover": true }, "children": [{ "id": id + 4, "type": "#text", "text": "19:42" }] }] });
    let (app, mut window) = open_tab(json!({ "id": 5, "type": "Stack", "children": [reply(10), reply(20)] }));
    let mut move_to = |x: f32, y: f32| {
        window.simulate_mouse_move(gpui::point(gpui::px(x), gpui::px(y)));
        app.run_until_parked();
        window.draw();
        let on = window.read(|tab, cx| tab.page.read(cx).pointed_at());
        (on, window.read(|tab, cx| tab.page.read(cx).renders()), window.read(|tab, _| tab.drawn))
    };
    let (none, pages, frames) = move_to(500.0, 400.0);
    let at = [move_to(20.0, 8.0), move_to(40.0, 8.0), move_to(20.0, 60.0), move_to(500.0, 400.0)];
    assert_eq!((none, at.map(|(on, ..)| on)), (None, [Some(10), Some(10), Some(20), None]));
    assert_eq!(at[3].1 - pages, 0, "the page drew");
    assert!(at[3].2 > frames, "the layer drew");
}

/// A hover card's trigger with a card, in the body of the page.
fn hover_card_node() -> Value {
    json!({ "id": 5, "type": "HoverCard", "props": { "width": 240 }, "children": [
        { "id": 3, "type": "Text", "children": [{ "id": 4, "type": "#text", "text": "ABC-12 Fix the build" }] },
        { "id": 6, "type": "Slot", "props": { "name": "card" }, "children": [
            { "id": 7, "type": "Text", "children": [{ "id": 10, "type": "#text", "text": "Card body" }] }] }] })
}

/// The cue fills over the card's wait in the layer for progress bars, so the steps of the fill draw neither the page nor
/// the piece (the tab), only the layer's own view and the window; then the card opens, drawing the page once for it.
#[test]
fn the_cue_of_a_hover_card_fills_without_drawing_its_page() {
    let (app, mut window) = open_tab(hover_card_node());
    let shown = |window: &mut TestAppWindow<Tab>, kind: Kind| {
        window.update(|_, window, _| slots::shown(window.window_handle().window_id(), kind.layer()).len())
    };
    // The pointer starts at the window's corner, on the trigger: move off it first.
    window.simulate_mouse_move(gpui::point(gpui::px(400.0), gpui::px(280.0)));
    app.run_until_parked();
    window.draw();
    app.advance_clock(Duration::from_secs(2));
    app.run_until_parked();
    window.draw();
    assert_eq!(shown(&mut window, Kind::Progress), 0, "no cue before the pointer is on the trigger");
    window.simulate_mouse_move(gpui::point(gpui::px(12.0), gpui::px(12.0)));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !window.read(|tab, cx| tab.page.read(cx).hover_card_waiting(5)) {
        assert!(Instant::now() < deadline, "the pointer on the trigger never started the wait");
        app.run_until_parked();
        window.draw();
        thread::sleep(Duration::from_millis(5));
    }
    app.run_until_parked();
    window.draw();
    assert_eq!(shown(&mut window, Kind::Progress), 1, "the cue has a slot in the progress layer");
    let counts = |window: &TestAppWindow<Tab>| window.read(|tab, cx| (tab.page.read(cx).renders(), tab.drawn));
    let (pages, frames) = counts(&window);
    // 15 steps of the spinners' pace, 0.5 s: the bar fills and the card is not open yet.
    for _ in 0..15 {
        app.advance_clock(SPIN_STEP);
        app.run_until_parked();
    }
    let (pages, frames) = (counts(&window).0 - pages, counts(&window).1 - frames);
    eprintln!("[measure] hover cue, 0.5 s: the page rendered {pages} times, the window drew {frames}");
    assert_eq!(pages, 0, "the cue drew its page {pages} times while it filled");
    assert!(frames >= 5, "the cue never moved: the window drew {frames} times");
    assert!(!window.read(|tab, cx| tab.page.read(cx).hover_card_shown(5)), "the card opened before its delay");
    // Past the delay the card opens: a state change, the page draws for it.
    app.advance_clock(Duration::from_millis(300));
    app.run_until_parked();
    window.draw();
    assert!(window.read(|tab, cx| tab.page.read(cx).hover_card_shown(5)), "the card never opened");
    assert!(!window.read(|tab, cx| tab.page.read(cx).hover_card_waiting(5)), "the cue stayed after the card opened");
    assert_eq!(shown(&mut window, Kind::Progress), 0, "the cue's slot stayed after the card opened");
}

/// The cue sits clear of the pointer's arrow, below its hot spot, and is not clipped, though the trigger is one short row
/// inside a scroll that stops at 30 points: the scroll clips what is drawn in it, so the cue escapes it.
#[test]
fn the_cue_sits_below_the_pointer_and_outside_a_scrolls_clip() {
    let node = json!({ "id": 11, "type": "Scroll", "props": { "maxHeight": 30 }, "children": [hover_card_node()] });
    let (app, mut window) = open_tab(node);
    window.simulate_mouse_move(gpui::point(gpui::px(400.0), gpui::px(280.0)));
    app.run_until_parked();
    window.draw();
    app.advance_clock(Duration::from_secs(2));
    app.run_until_parked();
    window.draw();
    let pointer = gpui::point(gpui::px(60.0), gpui::px(12.0));
    window.simulate_mouse_move(pointer);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !window.read(|tab, cx| tab.page.read(cx).hover_card_waiting(5)) {
        assert!(Instant::now() < deadline, "the pointer on the trigger never started the wait");
        app.run_until_parked();
        window.draw();
        thread::sleep(Duration::from_millis(5));
    }
    app.run_until_parked();
    window.draw();
    let slots = window.update(|_, window, _| slots::shown(window.window_handle().window_id(), Kind::Progress.layer()));
    assert_eq!(slots.len(), 1, "the cue has a slot");
    let slot = &slots[0].1;
    let below = slot.bounds.origin.y - pointer.y;
    assert!(below >= gpui::px(26.0), "the cue is {below:?} below the pointer, behind its arrow");
    // The scroll's own clip would cut the cue off; the progress layer draws it under the window's.
    assert_ne!(slot.mask.bounds.intersect(&slot.bounds), slot.bounds, "the scroll does not clip the slot: {:?}", slot.mask.bounds);
    let name = slots[0].0.clone();
    let mask = live::masked(&name).expect("the layer laid the cue out");
    assert_eq!(mask.intersect(&slot.bounds), slot.bounds, "the layer clips the cue: {mask:?}");
}

/// While the card waits, the cue's bar follows the pointer along what the card is for, at the layer's steps, and the
/// page never draws for it. It stayed where the pointer first came onto the trigger.
#[test]
fn the_cue_follows_the_pointer_without_drawing_its_page() {
    let (app, mut window) = open_tab(hover_card_node());
    window.simulate_mouse_move(gpui::point(gpui::px(400.0), gpui::px(280.0)));
    app.run_until_parked();
    window.draw();
    app.advance_clock(Duration::from_secs(2));
    app.run_until_parked();
    window.draw();
    window.simulate_mouse_move(gpui::point(gpui::px(12.0), gpui::px(12.0)));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !window.read(|tab, cx| tab.page.read(cx).hover_card_waiting(5)) {
        assert!(Instant::now() < deadline, "the pointer on the trigger never started the wait");
        app.run_until_parked();
        window.draw();
        thread::sleep(Duration::from_millis(5));
    }
    app.run_until_parked();
    window.draw();
    let bar = || live::placed("hover-cue-5").expect("the cue was laid out");
    assert_eq!(bar().center().x, gpui::px(12.0), "the cue starts under the pointer");
    let pages = window.read(|tab, cx| tab.page.read(cx).renders());
    // Along the trigger's line of text, still on it.
    window.simulate_mouse_move(gpui::point(gpui::px(70.0), gpui::px(14.0)));
    for _ in 0..3 {
        app.advance_clock(SPIN_STEP);
        app.run_until_parked();
    }
    assert!(window.read(|tab, cx| tab.page.read(cx).hover_card_waiting(5)), "the move left the trigger");
    assert_eq!(bar().center().x, gpui::px(70.0), "the cue stayed where the pointer came on");
    assert_eq!(bar().origin.y, gpui::px(14.0 + 28.0), "the cue is under the pointer");
    assert_eq!(window.read(|tab, cx| tab.page.read(cx).renders()) - pages, 0, "the page drew for the cue's move");
}

/// A gauge its page has scrolled out of sight stays inside the scroll: its bar and number, drawn in the progress layer
/// with the hover cue, escaped the scroll as the cue does and drew over the window's top row.
#[test]
fn a_gauge_scrolled_out_of_sight_is_clipped_by_its_scroll() {
    let text = |id: u64, words: &str| json!({ "id": id, "type": "Text", "children": [{ "id": id + 100, "type": "#text", "text": words }] });
    let gauge = json!({ "id": 9, "type": "Gauge", "props": { "label": "Disk", "percent": 91 } });
    let node = json!({ "id": 11, "type": "Scroll", "props": { "maxHeight": 30 },
        "children": [text(1, "One"), text(2, "Two"), text(3, "Three"), text(4, "Four"), gauge] });
    let (app, mut window) = open_tab(node);
    app.run_until_parked();
    window.draw();
    let slots = window.update(|_, window, _| slots::shown(window.window_handle().window_id(), Kind::Progress.layer()));
    let (name, slot) = slots.iter().find(|(name, _)| name.starts_with("gauge-bar")).expect("the gauge's bar has a slot");
    let mask = live::masked(name).expect("the layer laid the bar out");
    assert!(
        mask.intersect(&slot.bounds).size.height < slot.bounds.size.height,
        "the bar at {:?} draws outside its scroll, clipped by {mask:?}",
        slot.bounds
    );
}

/// A chat page that leaves a place for tab 7, and that tab's page in the window's layer for opened tabs at the place, as the
/// workspace draws them, with the layers for what moves over both.
struct Docked {
    chat: Entity<PageView>,
    tab: Entity<PageView>,
    layers: [Entity<live::Layer>; 5],
}

impl Render for Docked {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let id = window.window_handle().window_id();
        slots::start_draw(id);
        place_view(self.chat.entity_id(), id);
        place_view(self.tab.entity_id(), id);
        div()
            .relative()
            .size_full()
            .child(self.chat.clone().cached(StyleRefinement::default().size_full()))
            .child(crate::ui::slot_layer(
                super::TABS,
                vec![(super::tab_slot(7), self.tab.clone().cached(StyleRefinement::default().size_full()).into_any_element())],
            ))
            .children(self.layers.clone())
    }
}

/// What happens in an opened tab drawn in its opener's page (a spinner turning, a change of its own, which a key typed or a
/// load that ends is) draws that tab and never the page it is drawn in.
#[test]
fn a_step_in_a_docked_tab_draws_the_page_it_is_docked_in_0_times() {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let root = Root::new();
    let host = Arc::new(PluginHost::new(root.config("fixture")));
    app.update(|cx| cx.set_global(Hosted { _host: host.clone(), _root: root }));
    let text = |text: &'static str| json!({ "id": 8, "type": "Text", "children": [{ "id": 9, "type": "#text", "text": text }] });
    let chat = fake::page("chat", move |_| {
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            text("Chat 99"), { "id": 1, "type": "OpenedTab", "props": { "tab": "7", "fill": true } }] })
    });
    let tab = fake::page("tab", move |_| {
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 3, "type": "Spinner", "props": { "label": "Loading" } }, text("Docked 99")] })
    });
    let mut window = app.open_window(move |_, cx| Docked {
        chat: cx.new(|cx| PageView::in_plugin(&host, &chat, cx).in_card()),
        tab: cx.new(|cx| PageView::in_plugin(&host, &tab, cx).in_card()),
        layers: [Kind::ViewSpinners, Kind::Pulses, Kind::Counts, Kind::Hovers, Kind::Progress].map(|kind| cx.new(|_| live::Layer::new(kind))),
    });
    window.update(|docked, window, cx| {
        window.activate_window();
        docked.chat.update(cx, |chat, cx| chat.set_tabs(vec![7], r#"[{"tab":"7"}]"#.into(), cx));
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while !window.read(|docked, cx| docked.chat.read(cx).text().contains("Chat 99") && docked.tab.read(cx).text().contains("Docked 99")) {
        assert!(Instant::now() < deadline, "the pages never drew their trees");
        app.run_until_parked();
        window.draw();
        thread::sleep(Duration::from_millis(5));
    }
    app.advance_clock(crate::ui::motion::RISE * 2);
    app.run_until_parked();
    window.update(|_, window, cx| window.simulate_next_frame(cx));
    app.run_until_parked();
    window.draw();
    let id = window.update(|_, window, _| window.window_handle().window_id());
    assert_eq!(slots::shown(id, super::TABS).len(), 1, "the chat leaves a place for the tab");
    assert_eq!(slots::shown(id, Kind::ViewSpinners.layer()).len(), 1, "the docked tab's spinner moves in the layer for spinners");
    let renders = |window: &TestAppWindow<Docked>| window.read(|docked, cx| (docked.chat.read(cx).renders(), docked.tab.read(cx).renders()));
    let (chat, tab) = renders(&window);
    for _ in 0..30 {
        app.advance_clock(SPIN_STEP);
        app.run_until_parked();
    }
    // The tab's own changes draw it, not the chat.
    for _ in 0..3 {
        window.update(|docked, _, cx| docked.tab.update(cx, |_, cx| cx.notify()));
        app.run_until_parked();
        window.draw();
    }
    let (chat_after, tab_after) = renders(&window);
    eprintln!("[measure] a docked tab, 1 s of its spinner and 3 changes of its own: the chat rendered {} times, the tab {}", chat_after - chat, tab_after - tab);
    assert_eq!(chat_after - chat, 0, "a step in the docked tab drew the page it is docked in");
    assert!(tab_after - tab >= 1, "its own changes drew the tab");
}

/// A page's floating pane (the chat's usage popover) is over what the page shows under it, and the window's layers draw
/// over the whole page: a pulsing line under the pane drew over its card, which showed the pane's text through it. While
/// the pane is open, what moves in the page moves in place, under it, as it does under a dialog.
#[test]
fn a_pulsing_line_under_a_floating_pane_does_not_draw_over_it() {
    let line = json!({ "id": 3, "type": "Text", "props": { "tone": "muted", "shimmer": true }, "children": [{ "id": 4, "type": "#text", "text": "Writing the test" }] });
    let float = |end: Vec<Value>| {
        json!({ "id": 10, "type": "Split", "props": { "defaultSize": 240, "side": "end", "float": true }, "children": [
            { "id": 11, "type": "Slot", "props": { "name": "start" }, "children": [line.clone()] },
            { "id": 12, "type": "Slot", "props": { "name": "end" }, "children": end }] })
    };
    let card = json!({ "id": 13, "type": "Card", "props": { "variant": "raised" }, "children": [
        { "id": 14, "type": "Text", "children": [{ "id": 15, "type": "#text", "text": "Account" }] }] });
    for (end, pulses) in [(Vec::new(), 1), (vec![card], 0)] {
        let open = !end.is_empty();
        let (_app, mut window) = open_tab(float(end));
        let in_layer = window.update(|_, window, _| slots::shown(window.window_handle().window_id(), Kind::Pulses.layer()).len());
        assert_eq!(in_layer, pulses, "pane open: {open}");
    }
}

/// A zooming picture zooms, moves and starts over in the window's layer it is drawn in: the wheel, a pinch, the keys and
/// a drag draw that layer and never the page, which drew a whole chat at each step of a wheel. Another picture, which the
/// page sends after → went to it, starts fitted.
#[test]
fn a_zooming_picture_zooms_and_moves_without_drawing_its_page() {
    use gpui::{MouseButton, MouseMoveEvent, PinchEvent, point, px};
    use super::tree;
    let png = |width: u32, height: u32| {
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(width, height, image::Rgba([90, 120, 200, 255]))
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    };
    super::images::register_bytes("fixture", "zoom-a", png(1200, 2400)).unwrap();
    super::images::register_bytes("fixture", "zoom-b", png(600, 400)).unwrap();
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let root = Root::new();
    let host = Arc::new(PluginHost::new(root.config("fixture")));
    app.update(|cx| cx.set_global(Hosted { _host: host.clone(), _root: root }));
    let source = fake::page("page", move |heard| {
        let src = if heard.is_some_and(|(_, payload)| payload["key"] == "ArrowRight") { "zoom-b" } else { "zoom-a" };
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Page", "props": { "flush": true }, "children": [
            { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                { "id": 3, "type": "Image", "props": { "src": src, "label": "Picture", "zoom": true, "onKeyDown": "3:onKeyDown" } }
            ] }] }] })
    });
    let mut window = app.open_window(move |_, cx| Tab {
        page: cx.new(|cx| PageView::in_plugin(&host, &source, cx).in_card()),
        layers: [Kind::ViewSpinners, Kind::Pulses, Kind::Counts, Kind::Hovers, Kind::Progress].map(|kind| cx.new(|_| live::Layer::new(kind))),
        drawn: 0,
    });
    window.update(|_, window, _| window.activate_window());
    let zoom = |window: &TestAppWindow<Tab>| window.read(|tab, cx| tab.page.read(cx).zoom_of(3));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !zoom(&window).is_some_and(|(_, stage, ready)| ready && stage.size.height > px(100.0)) {
        assert!(Instant::now() < deadline, "the picture never came in");
        app.run_until_parked();
        window.draw();
        thread::sleep(Duration::from_millis(5));
    }
    app.advance_clock(crate::ui::motion::RISE * 2);
    app.run_until_parked();
    window.draw();
    let (fitted, stage, _) = zoom(&window).unwrap();
    assert!(fitted.fitted(), "it starts fitted");
    let middle = stage.center();
    let drawn = |window: &TestAppWindow<Tab>| window.read(|tab, cx| (tab.page.read(cx).renders(), tab.drawn));
    // The pointer comes in first: what it is on draws as it arrives, whatever is there.
    window.simulate_mouse_move(middle);
    app.run_until_parked();
    window.draw();
    let (pages, frames) = drawn(&window);
    // The wheel, a pinch and a drag.
    for _ in 0..5 {
        window.simulate_scroll(middle, point(px(0.0), px(60.0)));
    }
    window.simulate_event(PinchEvent { position: middle, delta: 0.2, ..Default::default() });
    let before_drag = zoom(&window).unwrap().0;
    window.simulate_mouse_down(middle, MouseButton::Left);
    window.simulate_event(MouseMoveEvent { position: point(middle.x, middle.y + px(120.0)), modifiers: Default::default(), pressed_button: Some(MouseButton::Left) });
    window.simulate_mouse_up(point(middle.x, middle.y + px(120.0)), MouseButton::Left);
    app.run_until_parked();
    window.draw();
    let (zoomed, _, _) = zoom(&window).unwrap();
    let (pages, frames) = (drawn(&window).0 - pages, drawn(&window).1 - frames);
    eprintln!("[measure] 5 wheel steps, a pinch and a drag: the page rendered {pages} times, the window drew {frames}");
    assert!(zoomed.scale.is_some_and(|scale| scale > 1.0), "it zoomed: {zoomed:?}");
    assert!(zoomed.pan.1 > before_drag.pan.1 + 100.0, "the drag moved it down: {zoomed:?} from {before_drag:?}");
    assert_eq!(pages, 0, "a zoom drew its page {pages} times");
    assert!(frames >= 1, "the layer never drew the zoom");
    // The keys, once the window takes keys (GPUI draws every view again as input turns from the pointer to the keys).
    window.simulate_keystrokes("x");
    app.run_until_parked();
    window.draw();
    let (pages, scale) = (drawn(&window).0, zoomed.scale);
    window.simulate_keystrokes("= = - =");
    app.run_until_parked();
    window.draw();
    let pages = drawn(&window).0 - pages;
    eprintln!("[measure] 4 zoom keys: the page rendered {pages} times");
    assert_eq!(zoom(&window).unwrap().0.scale, scale.map(|scale| scale * tree::ZOOM_STEP * tree::ZOOM_STEP), "+ + − + zoomed in twice");
    assert_eq!(pages, 0, "a zoom key drew its page {pages} times");
    // → goes to the page, which sends the next picture: it starts fitted.
    window.simulate_keystrokes("right");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !window.read(|tab, cx| tab.page.read(cx).zoom_of(3)).is_some_and(|(zoom, _, ready)| ready && zoom.fitted()) {
        assert!(Instant::now() < deadline, "the next picture never started fitted");
        app.run_until_parked();
        window.draw();
        thread::sleep(Duration::from_millis(5));
    }
}
