//! A page in a headless window: its tree is drawn, and a click on a button reaches the page's handler.

use super::{
    plugin::{PluginHost, tests::Root},
    runtime::fake::{self, Cx, Guest},
    tree::{Level, Node, Tree},
    view::{PageView, baseline_drops, level_color, three_lines},
};
use crate::{
    installed::fixture::{fixture_main, fixture_page},
    theme,
};
use gpui::{Global, Keystroke, MouseButton, TestApp, TestAppWindow, point, px};
use serde_json::{Value, json};
use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

/// A text node.
fn text_node(id: usize, text: &str) -> Value {
    json!({ "id": id, "type": "#text", "text": text })
}

/// A `Text` of one string.
fn text(id: usize, text_id: usize, text: String) -> Value {
    json!({ "id": id, "type": "Text", "children": [text_node(text_id, &text)] })
}

/// A page that draws `tree` from the number of events it has heard.
fn counting(tree: impl Fn(u32) -> Value + Clone + Send + Sync + 'static) -> String {
    let mut heard = 0;
    fake::page("page", move |event| {
        heard += u32::from(event.is_some());
        tree(heard)
    })
}

/// The number in a handler such as `102:onClick`.
fn number(handler: &str) -> usize {
    handler.split(':').next().unwrap().parse().unwrap()
}

/// The node `id` of `tree`.
fn node(tree: &mut Value, id: u64) -> &mut Value {
    find(tree, id).unwrap()
}

fn find(tree: &mut Value, id: u64) -> Option<&mut Value> {
    if tree["id"] == id {
        return Some(tree);
    }
    tree.get_mut("children")?
        .as_array_mut()?
        .iter_mut()
        .find_map(|child| find(child, id))
}

/// The pilot page as React drew it (`trees/pilot.json`): "Starting" at first, then "Ready" once it had mounted, and a
/// count that its button adds one to.
fn pilot() -> String {
    struct Pilot {
        ready: bool,
        count: u32,
    }
    impl Pilot {
        fn draw(&self, cx: &mut Cx<'_>) {
            let mut tree: Value = serde_json::from_str(include_str!("trees/pilot.json")).unwrap();
            node(&mut tree, 10)["text"] = format!("Count: {}", self.count).into();
            if self.ready {
                node(&mut tree, 3)["text"] = "Ready".into();
                node(&mut tree, 4)["props"]["tone"] = "success".into();
            }
            cx.render(&tree);
        }
    }
    impl Guest for Pilot {
        fn start(&mut self, cx: &mut Cx<'_>) {
            self.draw(cx);
            cx.later(1);
        }
        fn event(&mut self, cx: &mut Cx<'_>, _handler: &str, _payload: &Value) {
            self.count += 1;
            self.draw(cx);
        }
        fn timer(&mut self, cx: &mut Cx<'_>, _id: u32) {
            self.ready = true;
            self.draw(cx);
        }
    }
    fake::source("page", || {
        Box::new(Pilot {
            ready: false,
            count: 0,
        })
    })
}

/// The components page as React drew it (`trees/components.json`), with what its two buttons have counted and what its
/// select was set to.
fn components() -> String {
    let (mut session, mut refreshed, mut retried) = ("web".to_owned(), 0, 0);
    fake::page("page", move |event| {
        match event {
            Some(("9:onClick", _)) => refreshed += 1,
            Some(("30:onClick", _)) => retried += 1,
            Some(("13:onChange", change)) => {
                session = change["value"].as_str().unwrap_or_default().to_owned()
            }
            _ => {}
        }
        let mut tree: Value = serde_json::from_str(include_str!("trees/components.json")).unwrap();
        node(&mut tree, 10)["text"] =
            format!("Session {session}, refreshed {refreshed}, retried {retried}").into();
        node(&mut tree, 13)["props"]["value"] = session.clone().into();
        tree
    })
}

fn graph() -> String {
    graph_refs(&[])
}

/// `graph`, each of whose commits carries `refs` (`kind:name`).
fn graph_refs(refs: &[&'static str]) -> String {
    let refs = refs.to_vec();
    let (mut selected, mut offset, mut end, mut requests) = (-1_i64, 0_u64, 64_u64, 0);
    fake::page("page", move |event| {
        match event {
            Some(("5:range", range)) => {
                offset = range["start"].as_u64().unwrap();
                end = range["end"].as_u64().unwrap();
                requests += 1;
            }
            Some((_, pick)) => selected = pick["index"].as_i64().unwrap(),
            None => {}
        }
        let rows: Vec<Value> = (offset..end)
            .map(|i| {
                json!({ "hash": i.to_string(), "subject": format!("Commit {i}"), "author": "Ada", "date": "2026-11-06",
                    "refs": refs, "lane": 0, "color": 0, "merge": false, "lines": [0, 0, 2, 0] })
            })
            .collect();
        json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Page", "props": { "flush": true }, "children": [
            { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                text(3, 4, format!("Selected {selected}, requests {requests}")),
                { "id": 5, "type": "Graph", "props": { "total": 10000, "lanes": 1, "selected": selected, "offset": offset,
                    "rows": rows, "onRangeChange": "5:range", "onSelect": "5:select" } }] }] }] })
    })
}

fn search() -> String {
    let mut query = String::new();
    fake::page("page", move |event| {
        if let Some((_, input)) = event {
            query = input["value"].as_str().unwrap_or_default().to_owned();
        }
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Page", "children": [
            { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                { "id": 3, "type": "SearchField", "props": { "label": "Search commits", "placeholder": "Search commits", "onInput": "3:input" } },
                text(4, 5, format!("Query={query}")) ] }] }] })
    })
}

/// A collapsible `Section` the page keeps the state of: `open` is what its last `onOpenChange` said.
fn folding() -> String {
    let (mut open, mut heard) = (true, 0);
    fake::page("page", move |event| {
        if let Some((handler, change)) = event {
            assert_eq!(handler, "5:onOpenChange");
            open = change["open"].as_bool().unwrap();
            heard += 1;
        }
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Page", "children": [
            { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                text(3, 4, format!("Heard {heard}")),
                // As Claude chat does: a closed section sends its title alone. (`text` reads the whole tree, a closed
                // body too, so the rows leaving is what the page sees.)
                { "id": 5, "type": "Section", "props": { "collapsible": true, "open": open, "onOpenChange": "5:onOpenChange" }, "children": if open { json!([
                    { "id": 6, "type": "Slot", "props": { "name": "title" }, "children": [text_node(7, "Subagents · 4 running")] },
                    { "id": 8, "type": "Slot", "props": { "name": "description" }, "children": [text_node(9, "What this session started.")] },
                    text(10, 11, "Explore the cache".to_owned())]) } else { json!([
                    { "id": 6, "type": "Slot", "props": { "name": "title" }, "children": [text_node(7, "Subagents · 4 running")] }]) } }] }] }] })
    })
}

#[test]
fn a_collapsible_section_folds_on_its_heading_tells_the_page_and_keeps_its_count_when_closed() {
    let (app, mut window) = open(folding());
    settle(&app, &mut window, shows("Explore the cache"));
    assert!(window.read(|view, _| view.text().contains("What this session started.")));

    // A click on the heading line asks the page to close it, and the page's answer hides the rows and the description.
    assert!(window.update(|view, _, cx| view.press_disclosure("Subagents", cx)));
    settle(&app, &mut window, shows("Heard 1"));
    settle(&app, &mut window, |view| !view.text().contains("Explore the cache"));
    assert!(window.read(|view, _| view.text().contains("Subagents · 4 running") && !view.text().contains("What this session started.")));

    assert!(window.update(|view, _, cx| view.press_disclosure("Subagents", cx)));
    settle(&app, &mut window, shows("Heard 2"));
    settle(&app, &mut window, shows("Explore the cache"));
}

#[test]
fn search_field_physical_input_reaches_the_query_and_backspace_edits_it() {
    let (app, mut window) = open(search());
    settle(&app, &mut window, shows("Query="));
    window.simulate_click(point(px(70.0), px(27.0)), MouseButton::Left);
    window.simulate_input("coupon");
    settle(&app, &mut window, shows("Query=coupon"));
    key(&mut window, "backspace");
    settle(&app, &mut window, shows("Query=coupo"));
}

fn form() -> String {
    let (mut name, mut note) = ("x".to_owned(), String::new());
    fake::page("page", move |event| {
        if let Some((handler, change)) = event {
            let value = change["value"].as_str().unwrap_or_default().to_owned();
            if handler == "3:change" {
                name = value
            } else {
                note = value
            }
        }
        json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Page", "children": [
            { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                { "id": 3, "type": "TextInput", "props": { "label": "Name", "value": name, "maxLength": 5, "onChange": "3:change" } },
                { "id": 4, "type": "Textarea", "props": { "label": "Note", "rows": 3, "value": note, "onChange": "4:change" } },
                text(5, 6, format!("Name={name} Note={}", json!(note))) ] }] }] })
    })
}

/// A page that renders each value it hears a while later, as a busy page does.
fn slow_form() -> String {
    struct Slow {
        name: String,
        heard: Vec<(u32, String)>,
    }
    impl Slow {
        fn draw(&self, cx: &mut Cx<'_>) {
            cx.render(&json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Page", "children": [
                { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                    { "id": 3, "type": "TextInput", "props": { "label": "Name", "value": self.name, "onChange": "3:change" } },
                    text(5, 6, format!("Name={}.", self.name)) ] }] }] }));
        }
    }
    impl Guest for Slow {
        fn start(&mut self, cx: &mut Cx<'_>) {
            self.draw(cx);
        }
        fn event(&mut self, cx: &mut Cx<'_>, _handler: &str, payload: &Value) {
            let id = cx.later(60);
            self.heard
                .push((id, payload["value"].as_str().unwrap_or_default().to_owned()));
        }
        fn timer(&mut self, cx: &mut Cx<'_>, id: u32) {
            if let Some(at) = self.heard.iter().position(|(heard, _)| *heard == id) {
                self.name = self.heard.remove(at).1;
                self.draw(cx);
            }
        }
    }
    fake::source("page", || {
        Box::new(Slow {
            name: String::new(),
            heard: Vec::new(),
        })
    })
}

#[test]
fn a_page_that_gives_typed_text_back_late_does_not_undo_the_keys_typed_since() {
    let (app, mut window) = open(slow_form());
    settle(&app, &mut window, shows("Name=."));
    window.update(|_, window, cx| window.focus_next(cx));
    window.draw();
    for key in ["a", "b", "c", "d"] {
        window.simulate_input(key);
        // Let the page's late echo of the earlier text arrive while typing goes on.
        thread::sleep(Duration::from_millis(25));
        app.run_until_parked();
        window.draw();
    }
    settle(&app, &mut window, shows("Name=abcd."));
}

/// A page that, like Claude chat for most keys, keeps what it hears without drawing it, and draws what it has a while later.
fn quiet_form() -> String {
    struct Quiet {
        name: String,
        drawing: Option<u32>,
    }
    impl Quiet {
        fn draw(&self, cx: &mut Cx<'_>) {
            cx.render(&json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Page", "children": [
                { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                    { "id": 3, "type": "TextInput", "props": { "label": "Name", "value": self.name, "onChange": "3:change" } },
                    text(5, 6, format!("Name={}.", self.name)) ] }] }] }));
        }
    }
    impl Guest for Quiet {
        fn start(&mut self, cx: &mut Cx<'_>) {
            self.draw(cx);
        }
        fn event(&mut self, cx: &mut Cx<'_>, _handler: &str, payload: &Value) {
            self.name = payload["value"].as_str().unwrap_or_default().to_owned();
            self.drawing.get_or_insert_with(|| cx.later(60));
        }
        fn timer(&mut self, cx: &mut Cx<'_>, id: u32) {
            if self.drawing == Some(id) {
                self.drawing = None;
                self.draw(cx);
            }
        }
    }
    fake::source("page", || Box::new(Quiet { name: String::new(), drawing: None }))
}

#[test]
fn a_page_that_answers_no_key_but_draws_later_with_the_text_it_heard_does_not_undo_the_keys_typed_since() {
    let (app, mut window) = open(quiet_form());
    settle(&app, &mut window, shows("Name=."));
    window.update(|_, window, cx| window.focus_next(cx));
    window.draw();
    for key in ["a", "b", "c", "d", "e", "f"] {
        window.simulate_input(key);
        // The page draws what it has heard 60 ms after the first key it hasn't drawn, so some draws land mid-typing,
        // behind the keys.
        thread::sleep(Duration::from_millis(25));
        app.run_until_parked();
        window.draw();
    }
    settle(&app, &mut window, shows("Name=abcdef."));
    // Later keys still land on the whole text: the field never went back to one the page drew earlier.
    window.simulate_input("g");
    settle(&app, &mut window, shows("Name=abcdefg."));
}

#[test]
fn form_inputs_start_from_the_pages_text_stop_at_their_max_length_and_a_textarea_takes_enter() {
    let (app, mut window) = open(form());
    settle(&app, &mut window, shows("Name=x "));
    window.update(|_, window, cx| window.focus_next(cx));
    window.draw();
    window.simulate_input("abcdefgh");
    settle(&app, &mut window, shows("Name=xabcd "));
    window.update(|_, window, cx| window.focus_next(cx));
    window.draw();
    window.simulate_input("hi");
    key(&mut window, "enter");
    window.simulate_input("yo");
    settle(&app, &mut window, shows(r#"Note="hi\nyo""#));
}

/// Cyclops' manual entry: a start and an end, `type="time"`.
fn times() -> String {
    let (mut start, mut end) = (String::new(), String::new());
    fake::page("page", move |event| {
        if let Some((handler, change)) = event {
            let value = change["value"].as_str().unwrap_or_default().to_owned();
            if handler == "3:change" {
                start = value
            } else {
                end = value
            }
        }
        json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Page", "children": [
            { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                { "id": 3, "type": "TextInput", "props": { "label": "Start", "type": "time", "value": start, "onChange": "3:change" } },
                { "id": 4, "type": "TextInput", "props": { "label": "End", "type": "time", "value": end, "onChange": "4:change" } },
                text(5, 6, format!("Start={start} End={end}.")) ] }] }] })
    })
}

#[test]
fn time_fields_take_digits_and_tab_goes_between_them() {
    let (app, mut window) = open(times());
    settle(&app, &mut window, shows("Start= End=."));
    window.update(|_, window, cx| window.focus_next(cx));
    window.draw();
    window.simulate_input("930");
    // The page hears no time until the minutes are whole.
    settle(&app, &mut window, shows("Start=09:30 End=."));
    key(&mut window, "tab");
    window.draw();
    window.simulate_input("1745");
    settle(&app, &mut window, shows("Start=09:30 End=17:45."));
    // Tab from the last field comes round to the first, and Shift-Tab goes back.
    key(&mut window, "tab");
    window.draw();
    key(&mut window, "backspace");
    settle(&app, &mut window, shows("Start= End=17:45."));
    key(&mut window, "shift-tab");
    window.draw();
    key(&mut window, "backspace");
    settle(&app, &mut window, shows("Start= End=."));
}

#[test]
fn search_field_can_be_reached_with_tab() {
    let (app, mut window) = open(search());
    settle(&app, &mut window, shows("Query="));
    window.update(|_, window, cx| window.focus_next(cx));
    window.draw();
    window.simulate_input("coupon");
    settle(&app, &mut window, shows("Query=coupon"));
}

fn key(window: &mut View, key: &'static str) {
    window.simulate_event(gpui::KeyDownEvent {
        keystroke: Keystroke::parse(key).unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    window.simulate_event(gpui::KeyUpEvent {
        keystroke: Keystroke::parse(key).unwrap(),
    });
}

#[test]
fn graph_virtualizes_ten_thousand_commits_and_keyboard_scrolls_before_opening() {
    let (app, mut window) = open(graph());
    settle(&app, &mut window, |view| {
        view.graph_window()
            .is_some_and(|(_, _, n)| n > 0 && n <= 256)
    });
    window.update(|_, window, cx| window.focus_next(cx));
    window.draw();
    key(&mut window, "end");
    settle(&app, &mut window, |view| {
        view.graph_window()
            .is_some_and(|(total, offset, n)| total == 10000 && offset > 9900 && n <= 256)
    });
    key(&mut window, "enter");
    settle(&app, &mut window, shows("Selected 9999"));
    let before = window.read(|view, _| view.text());
    for _ in 0..8 {
        window.draw();
        app.run_until_parked();
    }
    assert_eq!(
        window.read(|view, _| view.text()),
        before,
        "unchanged range must not request another tree"
    );
    key(&mut window, "home");
    settle(&app, &mut window, |view| {
        view.graph_window()
            .is_some_and(|(_, offset, _)| offset == 0)
    });
    window.simulate_click(point(px(230.0), px(40.0)), MouseButton::Left);
    settle(&app, &mut window, shows("Selected 0"));
}

#[test]
fn a_narrow_graph_drops_the_author_then_the_date() {
    // (window width, author shown, date shown); the graph is 30 points narrower than its window.
    for (width, author, date) in [(640.0, true, true), (480.0, false, true), (300.0, false, false)] {
        let (app, mut window) = open_narrow(graph(), width);
        settle(&app, &mut window, |view| view.graph_window().is_some());
        settle(&app, &mut window, |view| view.graph_columns() == Some((author, date)));
    }
}

/// What the frame the window draws now cuts off, a line each.
fn cut_off(app: &mut TestApp, window: &mut View) -> Vec<String> {
    window.draw();
    let handle = window.handle().into();
    app.update(|cx| gpui::AppContext::update_window(cx, handle, |_, window, cx| crate::ui::cutoff::check(window, cx)).unwrap())
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[test]
fn a_branch_name_longer_than_the_graph_is_cut_short_inside_its_row() {
    let long = "r:origin/feature/195903-be-prescription-detail-open-the-record-from-the-list";
    for width in [470.0, 300.0] {
        let (mut app, mut window) = open_narrow(graph_refs(&[long, "b:feature/196116-be-prescription-tracker-list-add-the-patient-filter", "b:feature/coupons"]), width);
        settle(&app, &mut window, |view| view.graph_window().is_some());
        let cuts = cut_off(&mut app, &mut window);
        assert!(cuts.is_empty(), "at {width}: {cuts:?}");
        // Three long refs don't take the subject's room: it keeps at least 48 points, and ends in an ellipsis.
        let subject = crate::ui::spot_at("graph-5-subject-0").expect("the first row's subject").size.width.as_f32();
        assert!(subject >= 48.0, "at {width}: the subject is {subject} pt wide");
    }
}

#[test]
fn a_badge_wider_than_its_row_is_cut_short_and_keeps_its_name_as_a_tooltip() {
    let name = "feature/196116-be-prescription-tracker-list-add-the-patient-filter";
    let source = fake::page("page", move |_| {
        json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Row", "props": { "wrap": true, "gap": "xs" }, "children": [
            { "id": 2, "type": "Badge", "props": { "variant": "outline", "title": name }, "children": [text_node(3, name)] }] }] })
    });
    let (mut app, mut window) = open_narrow(source, 300.0);
    settle(&app, &mut window, |view| view.text().contains("feature/196116"));
    let cuts = cut_off(&mut app, &mut window);
    assert!(cuts.is_empty(), "{cuts:?}");
}

type View = TestAppWindow<PageView>;

/// Two buttons, one in the top left corner of the page and one in the top right, and the presses each has heard.
/// `props` is what `mount` puts on the root.
fn corners(props: Value) -> String {
    let (mut left, mut right) = (0, 0);
    fake::page("page", move |event| {
        match event {
            Some(("2:click", _)) => left += 1,
            Some(_) => right += 1,
            None => {}
        }
        json!({ "id": 0, "type": "#root", "props": props, "children": [
            { "id": 1, "type": "Row", "props": { "justify": "between" }, "children": [
                { "id": 2, "type": "Button", "props": { "onClick": "2:click" }, "children": [text_node(3, "Left")] },
                { "id": 4, "type": "Button", "props": { "onClick": "4:click" }, "children": [text_node(5, "Right")] }] },
            text(6, 7, format!("Pressed {left} {right}.")) ] })
    })
}

/// Clicks `inset` points in from the top left and the top right corners of the window.
fn click_corners(app: &TestApp, window: &mut View, inset: f32) {
    let width = window.update(|_, window, _| window.viewport_size().width);
    for x in [px(inset), width - px(inset)] {
        window.simulate_click(point(x, px(inset)), MouseButton::Left);
    }
    thread::sleep(Duration::from_millis(100));
    app.run_until_parked();
    window.draw();
}

#[test]
fn a_fill_page_has_no_padding_and_fills_the_frame_edge_to_edge() {
    let (app, mut window) = open(corners(json!({ "fill": true })));
    settle(&app, &mut window, shows("Pressed 0 0."));
    // 2pt in from either top corner is already on a button: nothing pads the page, and it spans the window's width.
    click_corners(&app, &mut window, 2.0);
    settle(&app, &mut window, shows("Pressed 1 1."));
}

#[test]
fn a_page_that_does_not_fill_keeps_the_desktops_14pt_padding() {
    let (app, mut window) = open(corners(json!({})));
    settle(&app, &mut window, shows("Pressed 0 0."));
    // plugin-ui.css's `.w-shell { padding: 14px }`: the corners themselves are padding, and just inside it are the buttons.
    click_corners(&app, &mut window, 2.0);
    assert!(window.read(|view, _| view.text().contains("Pressed 0 0.")));
    click_corners(&app, &mut window, 16.0);
    settle(&app, &mut window, shows("Pressed 1 1."));
}

#[test]
fn a_popover_page_has_the_desktops_popover_shell() {
    // `.w-shell[data-place="popover"] { padding: 12px 14px 14px }`: 13pt down is padding on a sidebar's page and a
    // button on a popover's.
    let at = |popover: bool| {
        let mut app = TestApp::new();
        app.background_executor().allow_parking();
        let host = hosted(&mut app);
        let source = corners(json!({}));
        let mut window = app.open_window(move |_, cx| {
            if popover {
                PageView::in_plugin_popover(&host, &source, cx)
            } else {
                PageView::in_plugin(&host, &source, cx)
            }
        });
        settle(&app, &mut window, shows("Pressed 0 0."));
        window.simulate_click(point(px(16.0), px(13.0)), MouseButton::Left);
        thread::sleep(Duration::from_millis(100));
        app.run_until_parked();
        window.draw();
        window.read(|view, _| view.text())
    };
    assert!(at(false).contains("Pressed 0 0."));
    assert!(at(true).contains("Pressed 1 0."));
}

#[test]
fn a_settings_section_page_has_the_dialogs_gutter() {
    // The dialog's built-in sections pad 24 points; the popover shell's 14 left a plugin's page a button's width off.
    let at = |x: f32| {
        let mut app = TestApp::new();
        app.background_executor().allow_parking();
        let host = hosted(&mut app);
        let source = corners(json!({}));
        let mut window = app.open_window(move |_, cx| PageView::in_plugin_popover(&host, &source, cx).in_dialog());
        settle(&app, &mut window, shows("Pressed 0 0."));
        window.simulate_click(point(px(x), px(13.0)), MouseButton::Left);
        thread::sleep(Duration::from_millis(100));
        app.run_until_parked();
        window.draw();
        window.read(|view, _| view.text())
    };
    assert!(at(16.0).contains("Pressed 0 0."), "inside the 24 point gutter nothing is a button");
    assert!(at(30.0).contains("Pressed 1 0."), "the first button starts at 24");
}

/// Thirty lines, then a field that takes the keyboard: Cyclops' entry edit form, opened below the fold.
fn focus_below() -> String {
    fake::page("page", |_| {
        let mut children: Vec<Value> = (0..30)
            .map(|i| text(10 + i, 100 + i, format!("Line {i}")))
            .collect();
        children.push(json!({ "id": 5, "type": "TextInput", "props": { "label": "Task", "value": "Code review", "autoFocus": true } }));
        json!({ "id": 0, "type": "#root", "children": children })
    })
}

#[test]
fn a_field_that_takes_the_keyboard_below_the_fold_is_scrolled_into_view() {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let host = hosted(&mut app);
    let source = focus_below();
    let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(400.0), px(300.0)));
    let mut window = app.open_window_with_options(
        gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            ..Default::default()
        },
        |_, cx| PageView::in_plugin(&host, &source, cx),
    );
    settle(&app, &mut window, shows("Line 29"));
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
    // Thirty 19pt lines and the field run far past 300pt; the shell scrolls until the field's bottom is 14pt in.
    assert!(window.read(|view, _| view.scrolled()) > 300.0);
}

/// Two buttons at either end of a 720pt column, the desktop's Schedules form, on a page that fills its frame.
fn column() -> String {
    let (mut left, mut right) = (0, 0);
    fake::page("page", move |event| {
        match event {
            Some(("3:click", _)) => left += 1,
            Some(_) => right += 1,
            None => {}
        }
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Stack", "props": { "maxWidth": 720 }, "children": [
            { "id": 2, "type": "Row", "props": { "justify": "between" }, "children": [
                { "id": 3, "type": "Button", "props": { "onClick": "3:click" }, "children": [text_node(4, "Left")] },
                { "id": 5, "type": "Button", "props": { "onClick": "5:click" }, "children": [text_node(6, "Right")] }] },
            text(7, 8, format!("Pressed {left} {right}.")) ] }] })
    })
}

/// A `column` page: a toolbar with a button in its actions, over a body with a button in it, on a page whose column
/// is 720pt wide.
fn column_page() -> String {
    let (mut bar, mut body) = (0, 0);
    fake::page("page", move |event| {
        match event {
            Some(("3:click", _)) => bar += 1,
            Some(_) => body += 1,
            None => {}
        }
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Page", "props": { "column": 720 }, "children": [
            { "id": 2, "type": "Slot", "props": { "name": "toolbar" }, "children": [{ "id": 10, "type": "Toolbar", "children": [
                { "id": 11, "type": "Slot", "props": { "name": "title" }, "children": [text_node(12, "Title")] },
                { "id": 13, "type": "Slot", "props": { "name": "actions" }, "children": [
                    { "id": 3, "type": "Button", "props": { "onClick": "3:click" }, "children": [text_node(4, "Bar")] }] }] }] },
            { "id": 5, "type": "Slot", "props": { "name": "body" }, "children": [
                { "id": 6, "type": "Button", "props": { "onClick": "6:click" }, "children": [text_node(7, "Body")] },
                text(8, 9, format!("Pressed {bar} {body}.")) ] }] }] })
    })
}

#[test]
fn a_page_column_sets_the_body_and_the_toolbar_in_one_centred_width() {
    let (app, mut window) = open(column_page());
    settle(&app, &mut window, shows("Pressed 0 0."));
    let width = window.update(|_, window, _| window.viewport_size().width.as_f32());
    assert!(width > 800.0, "the window is narrower than the column");
    let (left, right) = ((width - 720.0) / 2.0, (width + 720.0) / 2.0);
    // The toolbar's last button ends where the column does, and the body's first starts where the column starts.
    window.simulate_click(point(px(right - 6.0), px(22.0)), MouseButton::Left);
    settle(&app, &mut window, shows("Pressed 1 0."));
    window.simulate_click(point(px(left + 6.0), px(66.0)), MouseButton::Left);
    settle(&app, &mut window, shows("Pressed 1 1."));
}

/// Clicks 6pt from the top at each of `xs`.
fn click_along(app: &TestApp, window: &mut View, xs: [f32; 2]) {
    for x in xs {
        window.simulate_click(point(px(x), px(6.0)), MouseButton::Left);
    }
    thread::sleep(Duration::from_millis(100));
    app.run_until_parked();
    window.draw();
}

#[test]
fn a_stack_with_a_max_width_is_a_centred_column_that_narrow_frames_fill() {
    let (app, mut window) = open(column());
    settle(&app, &mut window, shows("Pressed 0 0."));
    let width = window.update(|_, window, _| window.viewport_size().width.as_f32());
    assert!(width > 800.0, "the window is narrower than the column");
    // The column is 720pt wide in the middle of the window: outside it is nothing, and its ends are the buttons.
    let (left, right) = ((width - 720.0) / 2.0, (width + 720.0) / 2.0);
    click_along(&app, &mut window, [left - 6.0, right + 6.0]);
    assert!(window.read(|view, _| view.text().contains("Pressed 0 0.")));
    click_along(&app, &mut window, [left + 6.0, right - 6.0]);
    settle(&app, &mut window, shows("Pressed 1 1."));

    // In a window narrower than the column, it takes the whole width.
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let host = hosted(&mut app);
    let source = column();
    let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(640.0), px(400.0)));
    let mut window = app.open_window_with_options(
        gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            ..Default::default()
        },
        |_, cx| PageView::in_plugin(&host, &source, cx),
    );
    settle(&app, &mut window, shows("Pressed 0 0."));
    assert_eq!(
        window.update(|_, window, _| window.viewport_size().width),
        px(640.0)
    );
    click_along(&app, &mut window, [4.0, 636.0]);
    settle(&app, &mut window, shows("Pressed 1 1."));
}

/// Four header buttons side by side ran off a narrow page: Claude chat's plan page cut off its main button.
#[test]
fn header_buttons_that_do_not_fit_on_one_line_wrap_onto_more() {
    let source = counting(|pressed| {
        let buttons: Vec<Value> = (0..4)
            .map(|n| json!({ "id": 20 + n, "type": "Button", "props": { "onClick": if n == 3 { "23:click" } else { "" } }, "children": [text_node(30 + n, &"An action with a long name ".repeat(2))] }))
            .collect();
        json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Page", "children": [
            { "id": 2, "type": "Slot", "props": { "name": "toolbar" }, "children": [{ "id": 10, "type": "Toolbar", "children": [
                { "id": 13, "type": "Slot", "props": { "name": "actions" }, "children": buttons }] }] },
            { "id": 5, "type": "Slot", "props": { "name": "body" }, "children": [text(8, 9, format!("Pressed {pressed}."))] }] }] })
    });
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let host = hosted(&mut app);
    let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(640.0), px(400.0)));
    let mut window = app.open_window_with_options(
        gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
        |_, cx| PageView::in_plugin(&host, &source, cx),
    );
    settle(&app, &mut window, shows("Pressed 0."));
    for y in (4..240).step_by(8) {
        window.simulate_click(point(px(40.0), px(y as f32)), MouseButton::Left);
    }
    settle(&app, &mut window, |view| !view.text().contains("Pressed 0."));
}

/// A list row opened to a card of three lines, as Session detail's activity rows open to their detail.
fn opened_row() -> String {
    counting(|opened| {
        let detail: Vec<Value> = (1..=3)
            .map(|i| text(10 + i, 20 + i, format!("Detail line {i}")))
            .collect();
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "List", "children": [{ "id": 2, "type": "ListItem", "children": [
                { "id": 3, "type": "ListButton", "props": { "onClick": "3:click", "aria-expanded": true }, "children": [text(4, 5, "pnpm test".into())] },
                { "id": 6, "type": "Card", "children": detail }] }] },
            text(7, 8, format!("Opened {opened}.")) ] })
    })
}

#[test]
fn a_row_opened_to_a_card_keeps_its_whole_line() {
    let (app, mut window) = open(opened_row());
    settle(&app, &mut window, shows("Opened 0."));
    let width = window.update(|_, window, _| window.viewport_size().width.as_f32());
    // The row's own line reaches the far end: beside it was the card, which took that end and pushed the row down to
    // the card's middle.
    window.simulate_click(point(px(width - 30.0), px(24.0)), MouseButton::Left);
    settle(&app, &mut window, shows("Opened 1."));
}

/// The plugin a page runs in and the folder of its storage, which the app keeps for as long as it runs.
struct Hosted {
    _host: Arc<PluginHost>,
    _root: Root,
}

impl Global for Hosted {}

/// A plugin that runs as long as `app` does, for a page to open in.
fn hosted(app: &mut TestApp) -> Arc<PluginHost> {
    let root = Root::new();
    let host = Arc::new(PluginHost::new(root.config("fixture")));
    app.update(|cx| {
        cx.set_global(Hosted {
            _host: host.clone(),
            _root: root,
        })
    });
    host
}

fn open(source: String) -> (TestApp, View) {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let host = hosted(&mut app);
    let window = app.open_window(move |_, cx| PageView::in_plugin(&host, &source, cx));
    (app, window)
}

/// `settle_at`, then, if the page has just arrived, past its coming in (`motion::RISE`), so what a test measures or presses is in its place.
fn settle(app: &TestApp, window: &mut View, done: impl Fn(&PageView) -> bool) {
    settle_at(app, window, done);
    if !window.read(|view, cx| view.arriving(cx)) {
        return;
    }
    app.advance_clock(crate::ui::motion::RISE * 2);
    app.run_until_parked();
    window.update(|_, window, cx| {
        window.simulate_next_frame(cx);
    });
    app.run_until_parked();
    window.draw();
}

/// The page runs on its own thread, so this waits in real time for the view to have what it needs, with the clock where it
/// was: a page that has just arrived is at the start of its coming in.
fn settle_at(app: &TestApp, window: &mut View, done: impl Fn(&PageView) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.run_until_parked();
        window.draw();
        if window.read(|view, _| done(view)) {
            return;
        }
        let text = window.read(|view, _| view.text());
        assert!(Instant::now() < deadline, "the view shows {text:?}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn shows(text: &'static str) -> impl Fn(&PageView) -> bool {
    move |view| view.text().contains(text)
}

/// Inside the pilot's button: under its 44px toolbar and 14px of body padding, at the body's left edge.
const PILOT_BUTTON: (f32, f32) = (22.0, 74.0);

#[test]
fn the_pilot_page_is_drawn_and_a_click_on_its_button_renders_the_new_count() {
    let (app, mut window) = open(pilot());
    settle(&app, &mut window, shows("Ready"));
    window.read(|view, _| {
        let text = view.text();
        assert!(text.contains("Pilot") && text.contains("Increment") && text.contains("Count: 0"));
    });

    let (x, y) = PILOT_BUTTON;
    let clicked = Instant::now();
    window.simulate_click(point(px(x), px(y)), MouseButton::Left);
    settle(&app, &mut window, shows("Count: 1"));
    eprintln!("click to new tree drawn: {:?}", clicked.elapsed());
    window.simulate_click(point(px(x), px(y)), MouseButton::Left);
    settle(&app, &mut window, shows("Count: 2"));

    // A click beside the button reaches nothing.
    window.simulate_click(point(px(600.0), px(300.0)), MouseButton::Left);
    thread::sleep(Duration::from_millis(100));
    app.run_until_parked();
    assert!(window.read(|view, _| view.text().contains("Count: 2")));
}

#[test]
fn the_keyboard_presses_the_focused_button() {
    let (app, mut window) = open(pilot());
    settle(&app, &mut window, shows("Ready"));
    window.update(|_, window, cx| window.focus_next(cx));
    window.draw();
    window.simulate_event(gpui::KeyDownEvent {
        keystroke: Keystroke::parse("enter").unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    window.simulate_event(gpui::KeyUpEvent {
        keystroke: Keystroke::parse("enter").unwrap(),
    });
    settle(&app, &mut window, shows("Count: 1"));
}

fn throws() -> String {
    struct Throws;
    impl Guest for Throws {
        fn start(&mut self, cx: &mut Cx<'_>) {
            cx.render(&json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
                { "id": 1, "type": "Page", "props": {}, "children": [
                    { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                        { "id": 3, "type": "Button", "props": { "onClick": "3:onClick" }, "children": [text_node(4, "Boom")] },
                        { "id": 5, "type": "Hologram", "props": {}, "children": [text_node(6, "not drawn")] }] }] }] }));
        }
        // A tree the host refuses is an error shown under the page, as a throw was.
        fn event(&mut self, cx: &mut Cx<'_>, _handler: &str, _payload: &Value) {
            cx.render(&json!({ "id": 0, "type": "#root", "children": "nope" }));
        }
    }
    fake::source("page", || Box::new(Throws))
}

fn checkbox() -> String {
    let mut checked = false;
    fake::page("page", move |event| {
        if let Some((_, change)) = event {
            checked = change["checked"].as_bool().unwrap_or_default();
        }
        json!({ "id": 0, "type": "#root", "props": {}, "children": [
            { "id": 1, "type": "Page", "props": {}, "children": [{ "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                { "id": 3, "type": "Checkbox", "props": { "checked": checked, "onChange": "3:onChange" }, "children": [text_node(4, "Delete branch")] }
            ] }] }] })
    })
}

fn switch_checkbox() -> String {
    let mut checked = false;
    fake::page("page", move |event| {
        if let Some((_, change)) = event {
            checked = change["checked"].as_bool().unwrap_or_default();
        }
        json!({ "id": 0, "type": "#root", "props": {}, "children": [
            { "id": 1, "type": "Page", "props": {}, "children": [{ "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                { "id": 3, "type": "Checkbox", "props": { "checked": checked, "switch": true, "label": "Keep local", "onChange": "3:onChange" }, "children": [] }
            ] }] }] })
    })
}

fn disabled_checkbox() -> String {
    fake::page("page", |_| {
        json!({ "id": 0, "type": "#root", "props": {}, "children": [
            { "id": 1, "type": "Page", "props": {}, "children": [{ "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                { "id": 3, "type": "Checkbox", "props": { "checked": false, "disabled": true, "onChange": "3:onChange" }, "children": [text_node(4, "Delete branch")] }
            ] }] }] })
    })
}

/// A card with a `showOnHover` Delete button, and the same button outside any card.
fn card_with_hover_button() -> String {
    fake::page("page", |_| {
        json!({ "id": 0, "type": "#root", "props": {}, "children": [
            { "id": 1, "type": "Page", "props": {}, "children": [{ "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                { "id": 3, "type": "Card", "props": {}, "children": [
                    { "id": 4, "type": "Text", "props": {}, "children": [text_node(5, "Fix the focus ring")] },
                    { "id": 6, "type": "Button", "props": { "showOnHover": true, "onClick": "6:onClick" }, "children": [text_node(7, "Delete")] }
                ] },
                { "id": 8, "type": "Button", "props": { "showOnHover": true, "onClick": "8:onClick" }, "children": [text_node(9, "Loose")] }
            ] }] }] })
    })
}

#[test]
fn a_cards_show_on_hover_button_shows_only_while_the_pointer_is_on_the_card() {
    let (app, mut window) = open(card_with_hover_button());
    settle(&app, &mut window, shows("Loose"));
    let hidden = |window: &mut View| {
        window.draw();
        window.read(|view, _| view.hidden_buttons())
    };
    assert_eq!(hidden(&mut window), [6], "hidden in its card; one outside a card always shows");
    let card = crate::ui::spot_at("page-hover-card-3").expect("the card is drawn");
    window.simulate_mouse_move(card.center());
    app.run_until_parked();
    assert_eq!(hidden(&mut window), Vec::<u64>::new(), "the pointer is on the card");
    window.simulate_mouse_move(point(px(600.0), px(500.0)));
    app.run_until_parked();
    assert_eq!(hidden(&mut window), [6], "the pointer left the card");
}

/// Claude chat's usage readouts: a pill card in a row, holding one ghost button.
fn pill_with_a_button() -> String {
    fake::page("page", |_| {
        json!({ "id": 0, "type": "#root", "props": {}, "children": [
            { "id": 1, "type": "Page", "props": {}, "children": [{ "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                { "id": 6, "type": "Row", "props": {}, "children": [{ "id": 3, "type": "Card", "props": { "variant": "pill" }, "children": [
                    { "id": 4, "type": "Button", "props": { "variant": "ghost", "size": "xs", "onClick": "4:onClick" }, "children": [text_node(5, "5-hour 76%")] }
                ] }] }
            ] }] }] })
    })
}

/// Pointing at the pill lights all of it: its one button fills it, where the pill's padding round the button lit only
/// a smaller box inside.
#[test]
fn a_pill_holding_one_button_is_filled_by_it() {
    let (app, mut window) = open(pill_with_a_button());
    settle(&app, &mut window, shows("5-hour 76%"));
    window.draw();
    let pill = crate::ui::spot_at("page-pill-3").expect("the pill is drawn");
    let button = crate::ui::spot_at("page-pill-button-4").expect("the button is drawn as the pill's");
    // A spot is measured inside its element's edge: the pill's 1 point edge and the button's own.
    assert_eq!(button.size, gpui::size(pill.size.width - px(4.0), pill.size.height - px(4.0)));
}

/// Claude chat's Artifacts pill: a pill card holding one menu, whose first button is what is shown.
fn pill_with_a_menu() -> String {
    fake::page("page", |_| {
        json!({ "id": 0, "type": "#root", "props": {}, "children": [
            { "id": 1, "type": "Page", "props": {}, "children": [{ "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                { "id": 6, "type": "Row", "props": {}, "children": [{ "id": 3, "type": "Card", "props": { "variant": "pill" }, "children": [
                    { "id": 7, "type": "Menu", "props": {}, "children": [
                        { "id": 4, "type": "Button", "props": { "variant": "ghost", "size": "xs" }, "children": [text_node(5, "Artifacts · 7")] },
                        { "id": 8, "type": "Button", "props": { "onClick": "8:onClick" }, "children": [text_node(9, "Q3 deck")] },
                    ] }
                ] }] }
            ] }] }] })
    })
}

/// The same for a pill holding a menu: the menu's button fills the pill, where the pill's padding round it lit only a
/// smaller box inside.
#[test]
fn a_pill_holding_a_menu_is_filled_by_its_button() {
    let (app, mut window) = open(pill_with_a_menu());
    settle(&app, &mut window, shows("Artifacts · 7"));
    window.draw();
    let pill = crate::ui::spot_at("page-pill-3").expect("the pill is drawn");
    let button = crate::ui::spot_at("page-pill-button-7").expect("the menu's button is drawn as the pill's");
    assert_eq!(button.size, gpui::size(pill.size.width - px(4.0), pill.size.height - px(4.0)));
}

#[test]
fn what_the_page_throws_is_shown_under_it_and_what_the_host_does_not_know_is_not_drawn() {
    let (app, mut window) = open(throws());
    settle(&app, &mut window, shows("Boom"));
    assert!(window.read(|view, _| !view.text().contains("not drawn")));
    window.simulate_click(point(px(22.0), px(30.0)), MouseButton::Left);
    settle(&app, &mut window, |view| {
        view.error().is_some_and(|error| error.contains("nope"))
    });
}

#[test]
fn a_switch_without_words_is_keyboard_operable_like_a_checkbox() {
    let (app, mut window) = open(switch_checkbox());
    settle(&app, &mut window, |view| view.checkbox_checked() == Some(false));
    window.update(|_, window, cx| window.focus_next(cx));
    window.draw();
    window.simulate_event(gpui::KeyDownEvent {
        keystroke: Keystroke::parse("space").unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    settle(&app, &mut window, |view| view.checkbox_checked() == Some(true));
}

#[test]
fn a_checkbox_is_keyboard_operable_and_its_disabled_state_is_skipped() {
    let (app, mut window) = open(checkbox());
    settle(&app, &mut window, shows("Delete branch"));
    assert_eq!(window.read(|view, _| view.checkbox_checked()), Some(false));
    window.update(|_, window, cx| window.focus_next(cx));
    window.draw();
    window.simulate_event(gpui::KeyDownEvent {
        keystroke: Keystroke::parse("space").unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    settle(&app, &mut window, |view| {
        view.checkbox_checked() == Some(true)
    });
    window.simulate_event(gpui::KeyDownEvent {
        keystroke: Keystroke::parse("enter").unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    settle(&app, &mut window, |view| {
        view.checkbox_checked() == Some(false)
    });

    let (disabled_app, mut disabled) = open(disabled_checkbox());
    settle(&disabled_app, &mut disabled, shows("Delete branch"));
    disabled.update(|_, window, cx| window.focus_next(cx));
    disabled.draw();
    disabled.simulate_event(gpui::KeyDownEvent {
        keystroke: Keystroke::parse("space").unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    nothing_happens(&disabled_app);
    assert_eq!(
        disabled.read(|view, _| view.checkbox_checked()),
        Some(false)
    );
}

#[test]
fn a_plugin_page_in_a_window_asks_main_and_shows_the_count_main_saved() {
    let root = Root::new();
    let host = Arc::new(PluginHost::new(root.config("fixture")));
    host.start_main(&fixture_main(), |_| {}).unwrap();
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let page_host = host.clone();
    let mut window =
        app.open_window(move |_, cx| PageView::in_plugin(&page_host, &fixture_page(), cx));
    settle(&app, &mut window, shows("Count: 0"));

    // The fixture lays out like the pilot: its button is first in the body.
    let (x, y) = PILOT_BUTTON;
    let clicked = Instant::now();
    window.simulate_click(point(px(x), px(y)), MouseButton::Left);
    settle(&app, &mut window, shows("Count: 1"));
    eprintln!(
        "click, ask to main, saved, pushed back and drawn: {:?}",
        clicked.elapsed()
    );
    assert_eq!(root.saved("fixture", "count"), Some(serde_json::json!(1)));
}

/// Draws, then loops until it is stopped.
fn stops() -> String {
    struct Stops;
    impl Guest for Stops {
        fn start(&mut self, cx: &mut Cx<'_>) {
            cx.render(&json!({ "id": 0, "type": "#root", "children": [text(1, 2, "Up".into())] }));
            cx.later(300);
        }
        fn timer(&mut self, cx: &mut Cx<'_>, _id: u32) {
            cx.stop("the page ran for too long and was stopped");
        }
    }
    fake::source("page", || Box::new(Stops))
}

/// A stopped page stayed stopped wherever it was shown but a sidebar, whose Reload had to be pressed. Any page now
/// starts again by itself, Reload does it at once, and why it stopped is in the log.
#[test]
fn a_plugin_page_that_stopped_starts_again_by_itself_or_at_once_with_reload_and_its_stop_is_logged()
{
    let logs = tempfile::tempdir().unwrap();
    crate::page::log::keep_in(logs.path().join("plugins.log"));
    let root = Root::new();
    let host = Arc::new(PluginHost::new(root.config("fixture")));
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let page_host = host.clone();
    let mut window = app.open_window(move |_, cx| PageView::in_plugin(&page_host, &stops(), cx));
    let up = |view: &PageView| view.text().contains("Up") && !view.stopped();
    settle(&app, &mut window, up);
    settle(&app, &mut window, |view| view.stopped());
    let kept = std::fs::read_to_string(logs.path().join("plugins.log")).unwrap();
    assert!(
        kept.contains(" fixture page.wasm: the page ran for too long and was stopped"),
        "{kept}"
    );

    // Two seconds after it stopped, and not before.
    app.advance_clock(Duration::from_millis(1900));
    app.run_until_parked();
    assert!(window.read(|view, _| view.stopped()));
    app.advance_clock(Duration::from_millis(200));
    settle(&app, &mut window, up);

    settle(&app, &mut window, |view| view.stopped());
    window.update(|view, _, cx| view.reload(cx));
    settle(&app, &mut window, up);

    // Not once its plugin is gone.
    settle(&app, &mut window, |view| view.stopped());
    drop(host);
    app.advance_clock(Duration::from_secs(600));
    app.run_until_parked();
    window.draw();
    assert!(window.read(|view, _| view.stopped()));
}

// The components page, under its 44px toolbar and 14px of padding and 10px apart: the refresh button (as the pilot's,
// 58 to 90), the select (100 to 132) with its menu below it (items 32px tall from 141, so centred at 157, 189 and 221),
// and the disclosure's line (142 to 167), whose body has two 25px rows and then a Retry button (218 to 250).
const REFRESH: (f32, f32) = PILOT_BUTTON;
const SELECT: (f32, f32) = (60.0, 116.0);
const FIRST_OPTION: (f32, f32) = (60.0, 157.0);
const SECOND_OPTION: (f32, f32) = (60.0, 189.0);
const DISABLED_OPTION: (f32, f32) = (60.0, 221.0);
const DISCLOSURE: (f32, f32) = (40.0, 150.0);
const RETRY: (f32, f32) = (40.0, 234.0);

fn click(window: &mut View, (x, y): (f32, f32)) {
    window.simulate_click(point(px(x), px(y)), MouseButton::Left);
}

/// Waits long enough for a click that should do nothing to have done it.
fn nothing_happens(app: &TestApp) {
    thread::sleep(Duration::from_millis(100));
    app.run_until_parked();
}

#[test]
fn a_disclosure_opens_on_a_click_and_stays_as_it_is_through_the_renders_the_page_makes() {
    let (app, mut window) = open(components());
    settle(&app, &mut window, shows("refreshed 0, retried 0"));
    assert_eq!(window.read(|view, _| view.open_disclosures()), 0);

    click(&mut window, DISCLOSURE);
    settle(&app, &mut window, |view| view.open_disclosures() == 1);
    // Its body is drawn now: the button in it reaches the page.
    click(&mut window, RETRY);
    settle(&app, &mut window, shows("retried 1"));

    // The page renders again, with new text in the same tree: the disclosure is still open.
    click(&mut window, REFRESH);
    settle(&app, &mut window, shows("refreshed 1"));
    assert_eq!(window.read(|view, _| view.open_disclosures()), 1);
    click(&mut window, RETRY);
    settle(&app, &mut window, shows("retried 2"));

    click(&mut window, DISCLOSURE);
    settle(&app, &mut window, |view| view.open_disclosures() == 0);
    // And its body is gone: where the button was is nothing now.
    click(&mut window, RETRY);
    nothing_happens(&app);
    assert!(window.read(|view, _| view.text().contains("retried 2")));
}

#[test]
fn picking_in_a_select_tells_the_page_the_value_and_a_disabled_option_cannot_be_picked() {
    let (app, mut window) = open(components());
    settle(&app, &mut window, shows("Session web,"));
    assert!(!window.read(|view, _| view.menu_open()));

    click(&mut window, SELECT);
    settle(&app, &mut window, PageView::menu_open);
    click(&mut window, DISABLED_OPTION);
    nothing_happens(&app);
    assert!(window.read(|view, _| view.menu_open() && view.text().contains("Session web,")));

    click(&mut window, SECOND_OPTION);
    settle(&app, &mut window, shows("Session api,"));
    assert!(!window.read(|view, _| view.menu_open()));

    // The page's `onChange` got `api` as a plain value, and the select shows what the page set it to: picking the
    // first option again goes back.
    click(&mut window, SELECT);
    settle(&app, &mut window, PageView::menu_open);
    click(&mut window, FIRST_OPTION);
    settle(&app, &mut window, shows("Session web,"));
}

#[test]
fn a_select_menu_closes_on_a_press_outside_and_on_its_own_trigger() {
    let (app, mut window) = open(components());
    settle(&app, &mut window, shows("Session web,"));

    click(&mut window, SELECT);
    settle(&app, &mut window, PageView::menu_open);
    click(&mut window, (600.0, 600.0));
    settle(&app, &mut window, |view| !view.menu_open());

    click(&mut window, SELECT);
    settle(&app, &mut window, PageView::menu_open);
    click(&mut window, SELECT);
    settle(&app, &mut window, |view| !view.menu_open());
    // Nothing was picked.
    assert!(window.read(|view, _| view.text().contains("Session web,")));
}

/// A row's `⋯` menu at the end of a line, as Disk usage's: what was picked last, and the menu with two items.
fn row_menu() -> String {
    let mut picked = "nothing".to_owned();
    fake::page("page", move |event| {
        match event {
            Some(("5:onClick", _)) => picked = "reveal".into(),
            Some(("7:onClick", _)) => picked = "trash".into(),
            _ => {}
        }
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Row", "props": { "justify": "between" }, "children": [
                { "id": 2, "type": "Text", "children": [text_node(9, &format!("picked {picked}"))] },
                { "id": 3, "type": "Menu", "props": { "align": "end" }, "children": [
                    { "id": 4, "type": "Button", "props": { "variant": "ghost", "size": "icon-xs", "label": "More" }, "children": [text_node(10, "⋯")] },
                    { "id": 5, "type": "Button", "props": { "onClick": "5:onClick" }, "children": [text_node(11, "Reveal")] },
                    { "id": 7, "type": "Button", "props": { "variant": "destructive", "onClick": "7:onClick" }, "children": [text_node(12, "Trash")] },
                ]},
            ]},
        ]})
    })
}

fn center(bounds: gpui::Bounds<gpui::Pixels>) -> (f32, f32) {
    let at = bounds.center();
    (f32::from(at.x), f32::from(at.y))
}

#[test]
fn a_menu_opens_over_the_page_under_its_button_and_closes_on_a_pick_a_press_outside_and_escape() {
    let (app, mut window) = open(row_menu());
    settle(&app, &mut window, shows("picked nothing"));
    window.draw();
    let trigger = crate::ui::spot_at("page-menu:More").expect("the menu's button is drawn");
    assert!(!window.read(|view, _| view.menu_open()));

    click(&mut window, center(trigger));
    settle(&app, &mut window, PageView::menu_open);
    window.draw();
    // Under the button and lined up with its right edge, not in the row, where its items ran past the window.
    let reveal = crate::ui::spot_at("menu:Reveal").expect("the item is drawn");
    assert!(reveal.top() > trigger.bottom(), "{reveal:?} under {trigger:?}");
    assert!(reveal.right() <= trigger.right() && reveal.right() > trigger.right() - px(12.0), "{reveal:?} at {trigger:?}");
    assert_eq!(crate::ui::spot_at("page-menu:More"), Some(trigger), "the row kept its place");

    click(&mut window, center(reveal));
    settle(&app, &mut window, shows("picked reveal"));
    assert!(!window.read(|view, _| view.menu_open()));

    click(&mut window, center(trigger));
    settle(&app, &mut window, PageView::menu_open);
    click(&mut window, (20.0, 400.0));
    settle(&app, &mut window, |view| !view.menu_open());

    click(&mut window, center(trigger));
    settle(&app, &mut window, PageView::menu_open);
    key(&mut window, "escape");
    settle(&app, &mut window, |view| !view.menu_open());
    assert!(window.read(|view, _| view.text().contains("picked reveal")));
}

/// A menu whose "Reveal" item has an icon in front of its text and whose "Trash" has none.
fn icon_menu() -> String {
    fake::page("page", |_| {
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Row", "props": { "justify": "between" }, "children": [
                { "id": 3, "type": "Menu", "props": { "align": "end" }, "children": [
                    { "id": 4, "type": "Button", "props": { "variant": "ghost", "size": "icon-xs", "label": "More" }, "children": [text_node(10, "⋯")] },
                    { "id": 5, "type": "Button", "props": { "onClick": "5:onClick" }, "children": [
                        { "id": 6, "type": "Svg", "props": { "viewBox": "0 0 24 24", "size": 14, "fill": "none", "stroke": "currentColor",
                            "shapes": [["path", { "d": "M12 5v14M5 12h14" }]] } },
                        text_node(11, "Reveal")] },
                    { "id": 7, "type": "Button", "props": { "onClick": "7:onClick" }, "children": [text_node(12, "Trash")] },
                ]},
            ]},
        ]})
    })
}

#[test]
fn a_menu_item_draws_its_icon_before_its_text_and_items_without_one_keep_its_room() {
    crate::ui::forget_spots();
    let (app, mut window) = open(icon_menu());
    settle(&app, &mut window, |view| view.text().contains("⋯"));
    window.draw();
    let trigger = crate::ui::spot_at("page-menu:More").expect("the menu's button is drawn");
    click(&mut window, center(trigger));
    settle(&app, &mut window, PageView::menu_open);
    window.draw();
    let icon = crate::ui::spot_at("menu-icon:Reveal").expect("the item's icon is drawn");
    let slot = crate::ui::spot_at("menu-slot:Trash").expect("an item with none has its room");
    let (reveal, trash) = (crate::ui::spot_at("menu:Reveal").unwrap(), crate::ui::spot_at("menu:Trash").unwrap());
    assert_eq!((f32::from(icon.size.width), f32::from(icon.size.height)), (16.0, 16.0));
    assert_eq!(icon.left(), slot.left(), "the icons' column");
    assert_eq!(icon.size, slot.size);
    assert!(icon.left() < reveal.right() && icon.top() >= reveal.top() && icon.bottom() <= reveal.bottom(), "{icon:?} in {reveal:?}");
    assert!(trash.top() > reveal.top());
}

/// An item's `description` is a dim second line under its label, inside its row, with its icon beside the label.
#[test]
fn a_menu_item_draws_its_description_under_its_label() {
    crate::ui::forget_spots();
    let page = fake::page("page", |_| {
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 3, "type": "Menu", "props": {}, "children": [
                { "id": 4, "type": "Button", "props": { "label": "More" }, "children": [text_node(10, "⋯")] },
                { "id": 5, "type": "Button", "props": { "onClick": "5:onClick", "description": "Design · 21m" }, "children": [
                    { "id": 6, "type": "Svg", "props": { "viewBox": "0 0 24 24", "size": 14, "shapes": [["path", { "d": "M12 5v14M5 12h14" }]] } },
                    text_node(11, "Q3 deck")] },
                { "id": 7, "type": "Button", "props": { "onClick": "7:onClick" }, "children": [text_node(12, "Sign in")] },
            ]},
        ]})
    });
    let (app, mut window) = open(page);
    settle(&app, &mut window, |view| view.text().contains("⋯"));
    window.draw();
    click(&mut window, center(crate::ui::spot_at("page-menu:More").expect("the menu's button is drawn")));
    settle(&app, &mut window, PageView::menu_open);
    window.draw();
    let row = crate::ui::spot_at("menu:Q3 deck").expect("the item is drawn");
    let description = crate::ui::spot_at("menu-description:Q3 deck").expect("its description is drawn");
    let icon = crate::ui::spot_at("menu-icon:Q3 deck").expect("its icon is drawn");
    assert!(description.top() > icon.bottom() - px(4.0) && description.bottom() <= row.bottom(), "{description:?} under the label in {row:?}");
    assert!(description.left() > icon.right(), "lined up with the label, not the icon: {description:?} {icon:?}");
    let plain = crate::ui::spot_at("menu:Sign in").expect("the other item is drawn");
    assert!(row.size.height > plain.size.height, "two lines are taller than one: {row:?} {plain:?}");
    assert!(crate::ui::spot_at("menu-description:Sign in").is_none());
}

#[test]
fn a_menu_without_icons_has_no_icon_slot() {
    crate::ui::forget_spots();
    let (app, mut window) = open(row_menu());
    settle(&app, &mut window, shows("picked nothing"));
    window.draw();
    let trigger = crate::ui::spot_at("page-menu:More").expect("the menu's button is drawn");
    click(&mut window, center(trigger));
    settle(&app, &mut window, PageView::menu_open);
    window.draw();
    assert!(crate::ui::spot_at("menu-slot:Reveal").is_none() && crate::ui::spot_at("menu-icon:Reveal").is_none());
}

#[test]
fn a_menu_s_items_are_picked_with_the_arrow_keys_and_enter() {
    let (app, mut window) = open(row_menu());
    settle(&app, &mut window, shows("picked nothing"));
    window.draw();
    let trigger = crate::ui::spot_at("page-menu:More").expect("the menu's button is drawn");

    click(&mut window, center(trigger));
    settle(&app, &mut window, PageView::menu_open);
    // Down twice reaches Trash; Enter picks it and closes the menu.
    key(&mut window, "down");
    key(&mut window, "down");
    key(&mut window, "enter");
    settle(&app, &mut window, shows("picked trash"));
    assert!(!window.read(|view, _| view.menu_open()));

    // Down wraps past the end, Home and End jump.
    click(&mut window, center(trigger));
    settle(&app, &mut window, PageView::menu_open);
    key(&mut window, "end");
    key(&mut window, "down");
    key(&mut window, "end");
    key(&mut window, "home");
    key(&mut window, "enter");
    settle(&app, &mut window, shows("picked reveal"));
}

#[test]
fn typing_a_menu_item_s_first_letter_goes_to_it() {
    let (app, mut window) = open(row_menu());
    settle(&app, &mut window, shows("picked nothing"));
    window.draw();
    let trigger = crate::ui::spot_at("page-menu:More").expect("the menu's button is drawn");

    click(&mut window, center(trigger));
    settle(&app, &mut window, PageView::menu_open);
    key(&mut window, "t->t");
    key(&mut window, "enter");
    settle(&app, &mut window, shows("picked trash"));
}

/// `row_menu` at the foot of a 400pt window, under lines that fill it, as a chat's menus by its message box are.
fn foot_menu() -> String {
    fake::page("page", move |_| {
        let lines: Vec<Value> = (0..17).map(|n| text(100 + 2 * n, 101 + 2 * n, format!("Line {n}"))).collect();
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Stack", "props": { "gap": "none" }, "children": lines },
            { "id": 2, "type": "Row", "children": [
                { "id": 3, "type": "Menu", "props": { "align": "end" }, "children": [
                    { "id": 4, "type": "Button", "props": { "variant": "ghost", "size": "icon-xs", "label": "More" }, "children": [text_node(10, "⋯")] },
                    { "id": 5, "type": "Button", "props": { "onClick": "5:onClick" }, "children": [text_node(11, "Reveal")] },
                    { "id": 7, "type": "Button", "props": { "onClick": "7:onClick" }, "children": [text_node(12, "Trash")] },
                ]},
            ]},
        ]})
    })
}

#[test]
fn a_menu_with_no_room_under_its_button_opens_over_it() {
    let (app, mut window) = open_narrow(foot_menu(), 300.0);
    settle(&app, &mut window, shows("Line 16"));
    window.draw();
    let trigger = crate::ui::spot_at("page-menu:More").expect("the menu's button is drawn");
    assert!(trigger.bottom() > px(330.0), "the button is at the window's foot: {trigger:?}");
    click(&mut window, center(trigger));
    settle(&app, &mut window, PageView::menu_open);
    window.draw();
    // It covered the button, pushed up into the window from under it.
    let trash = crate::ui::spot_at("menu:Trash").expect("the item is drawn");
    assert!(trash.bottom() < trigger.top(), "{trash:?} over {trigger:?}");
}

#[test]
fn a_gauge_bar_is_blue_until_its_level_and_then_warn_and_danger() {
    let json = r##"{"id":0,"type":"#root","children":[{"id":1,"type":"Gauge","props":{"label":"x","percent":PERCENT,"levels":[70,90]}}]}"##;
    let color = |percent: &str| {
        let tree = Tree::parse(&json.replace("PERCENT", percent)).unwrap();
        let Node::Gauge(gauge) = &tree.children[0] else {
            panic!("a gauge")
        };
        level_color(gauge.level())
    };
    assert_eq!(color("40"), theme::palette().info);
    assert_eq!(color("85"), theme::palette().working);
    assert_eq!(color("96"), theme::palette().danger);
    assert_eq!(level_color(Level::Normal), theme::palette().info);
}

/// A page in a frame `width` points wide.
fn open_narrow(source: String, width: f32) -> (TestApp, View) {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let host = hosted(&mut app);
    let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(width), px(400.0)));
    let window = app.open_window_with_options(
        gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            ..Default::default()
        },
        move |_, cx| PageView::in_plugin(&host, &source, cx),
    );
    (app, window)
}

/// Clicks at `at`, waits, and says whether the page heard it.
fn pressed_at(app: &TestApp, window: &mut View, at: (f32, f32), heard: &'static str) -> bool {
    click(window, at);
    nothing_happens(app);
    window.draw();
    window.read(|view, _| view.text().contains(heard))
}

/// A pull request's summary chip that shows its checks: an outlined pill with a click.
fn summary_chip() -> String {
    counting(|heard| {
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Badge", "props": { "variant": "outline", "tone": "danger", "onClick": "1:click" }, "children": [text_node(2, "1 failed ›")] },
            text(3, 4, format!("Heard {heard}.")) ] })
    })
}

#[test]
fn a_badge_with_a_click_is_a_button_for_the_keyboard_and_the_pointer() {
    let (app, mut window) = open_narrow(summary_chip(), 300.0);
    settle(&app, &mut window, shows("Heard 0."));
    window.update(|_, window, cx| window.focus_next(cx));
    window.draw();
    key(&mut window, "enter");
    settle(&app, &mut window, shows("Heard 1."));
    // On the pill, under the page's 14pt of padding.
    assert!(pressed_at(&app, &mut window, (30.0, 24.0), "Heard 2."));
}

/// A pull request's tabs, of the "line" variant.
fn line_tabs() -> String {
    let mut picked = "a".to_owned();
    fake::page("page", move |event| {
        if let Some((_, pick)) = event {
            picked = pick["value"].as_str().unwrap_or_default().to_owned();
        }
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Chips", "props": { "label": "Pull request", "line": true, "value": picked,
                "options": [{ "value": "a", "label": "Overview" }, { "value": "b", "label": "Checks" }], "onChange": "1:change" } },
            text(2, 3, format!("Picked {picked}.")) ] })
    })
}

#[test]
fn line_tabs_are_picked_with_the_arrow_keys_and_a_click() {
    let (app, mut window) = open_narrow(line_tabs(), 300.0);
    settle(&app, &mut window, shows("Picked a."));
    window.update(|_, window, cx| window.focus_next(cx));
    window.draw();
    key(&mut window, "right");
    settle(&app, &mut window, shows("Picked b."));
    assert!(pressed_at(&app, &mut window, (30.0, 26.0), "Picked a."));
}

/// A chip whose label is longer than its line, as a Cyclops task suggested under its field.
fn long_chip() -> String {
    counting(|pressed| {
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Row", "props": { "gap": "s", "wrap": true }, "children": [
                { "id": 2, "type": "Button", "props": { "chip": true, "onClick": "2:click" }, "children": [
                    text_node(3, "Report table keeps the Unassigned group last when sorted ascending, on the web and on mobile")] }] },
            text(4, 5, format!("Pressed {pressed}.")) ] })
    })
}

#[test]
fn a_chip_longer_than_its_line_ends_at_the_pages_padding() {
    let (app, mut window) = open_narrow(long_chip(), 300.0);
    settle(&app, &mut window, shows("Pressed 0."));
    // The page's 14pt padding on the right is past the chip's end: the chip used to run on through it and off the frame.
    assert!(!pressed_at(&app, &mut window, (293.0, 28.0), "Pressed 1."));
    assert!(pressed_at(&app, &mut window, (280.0, 28.0), "Pressed 1."));
}

#[test]
fn a_clamped_text_ends_its_third_line_in_an_ellipsis() {
    use gpui::{Styled, TextOverflow, div};
    let mut clamped = three_lines(div());
    let style = clamped.text_style();
    assert_eq!(style.line_clamp, Some(3));
    // Without it the third line of a long message ran on to the box's edge and was cut there, mid-word.
    assert!(
        matches!(style.text_overflow, Some(TextOverflow::Truncate(ref end)) if end.as_ref() == "…")
    );
}

/// A chip that holds a dot and a word, as Issues' parent chip: the word can be pressed.
fn dot_chip() -> String {
    counting(|pressed| {
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Row", "props": { "gap": "s" }, "children": [
                { "id": 2, "type": "Button", "props": { "chip": true }, "children": [
                    { "id": 3, "type": "Dot", "props": { "tone": "info" } },
                    { "id": 4, "type": "Text", "props": { "onClick": "4:click" }, "children": [text_node(5, "Active")] }] }] },
            text(6, 7, format!("Pressed {pressed}.")) ] })
    })
}

#[test]
fn a_dot_in_a_chip_keeps_the_chips_gap_from_the_word_after_it() {
    let (app, mut window) = open_narrow(dot_chip(), 300.0);
    settle(&app, &mut window, shows("Pressed 0."));
    // The chip's content starts 11pt in, at 25: the 6pt dot, then 4pt of gap, and the word at 35. The word used to start
    // right after the dot, at 31, so 33 was on it.
    assert!(!pressed_at(&app, &mut window, (33.0, 28.0), "Pressed 1."));
    assert!(pressed_at(&app, &mut window, (40.0, 28.0), "Pressed 1."));
}

/// A row of Properties as wings-plugin-ui/native draws it: a label, and a value that starts with a dot, like Sprint
/// board's "State ● New". The value's text can be pressed.
fn dot_value() -> String {
    counting(|pressed| {
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Row", "props": { "gap": "m", "align": "baseline" }, "children": [
                { "id": 2, "type": "Text", "props": { "tone": "muted", "size": "small" }, "children": [text_node(3, "State")] },
                { "id": 4, "type": "Text", "props": { "size": "small", "grow": true }, "children": [{ "id": 5, "type": "Row", "props": { "gap": "s" }, "children": [
                    { "id": 6, "type": "Dot", "props": {} },
                    { "id": 7, "type": "Text", "props": { "onClick": "7:click" }, "children": [text_node(8, "New, the state it is in")] }] }] }] },
            text(9, 10, format!("Pressed {pressed}.")) ] })
    })
}

#[test]
fn a_value_that_starts_with_a_dot_sits_level_with_its_label() {
    let (app, mut window) = open_narrow(dot_value(), 400.0);
    settle(&app, &mut window, shows("Pressed 0."));
    // 2pt under the row's top, beside the label, is the value's text: the dot's bottom used to be lined up with the
    // label's, which pushed the value down by half a line.
    assert!(pressed_at(&app, &mut window, (150.0, 16.0), "Pressed 1."));
}

/// A line of a check run's log as PR tracker draws it: its number, small, and its text, which wraps in a narrow frame.
/// The number can be pressed.
fn log_line() -> String {
    counting(|pressed| {
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Row", "props": { "gap": "m", "align": "baseline" }, "children": [
                { "id": 2, "type": "Text", "props": { "mono": true, "size": "tiny", "tone": "muted", "onClick": "2:click" }, "children": [text_node(3, "3")] },
                { "id": 4, "type": "Text", "props": { "mono": true, "size": "small", "grow": true }, "children": [
                    text_node(5, "src/sync/module-1.test.ts (8 tests) 120ms, then the next file and the one after it")] }] },
            text(6, 7, format!("Pressed {pressed}.")) ] })
    })
}

#[test]
fn a_log_lines_number_sits_by_its_first_line_when_the_line_wraps() {
    let (app, mut window) = open_narrow(log_line(), 300.0);
    settle(&app, &mut window, shows("Pressed 0."));
    // The text takes three lines from the top of the row, 14pt down; the number used to sit by the last of them.
    assert!(pressed_at(&app, &mut window, (17.0, 22.0), "Pressed 1."));
}

/// A line of a check run's log that is one word wider than the frame, an Azure log's "=====" rule, with a text under it
/// that can be pressed.
fn log_rule() -> String {
    counting(|pressed| {
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Row", "props": { "gap": "m", "align": "baseline" }, "children": [
                { "id": 2, "type": "Text", "props": { "mono": true, "size": "tiny", "tone": "muted" }, "children": [text_node(3, "3")] },
                { "id": 4, "type": "Text", "props": { "mono": true, "size": "small", "grow": true }, "children": [text_node(5, &"=".repeat(78))] }] },
            { "id": 6, "type": "Text", "props": { "onClick": "6:click" }, "children": [text_node(7, &format!("Pressed {pressed}."))] } ] })
    })
}

#[test]
fn a_log_line_wider_than_the_frame_wraps_inside_it() {
    let (app, mut window) = open_narrow(log_rule(), 300.0);
    settle(&app, &mut window, shows("Pressed 0."));
    // The rule takes three lines inside the frame, so the text under it starts 76pt down. The rule used to be one line
    // as wide as its 78 characters, past the frame's edge, with the text right under it.
    assert!(pressed_at(&app, &mut window, (20.0, 85.0), "Pressed 1."));
}

/// A folded group of a check run's log as PR tracker draws it: its number, which can be pressed, beside a list button
/// that holds its title, which wraps in a narrow frame.
fn log_group() -> String {
    let mut pressed = 0;
    fake::page("page", move |event| {
        if let Some(("2:click", _)) = event {
            pressed += 1;
        }
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Row", "props": { "gap": "m", "align": "baseline" }, "children": [
                { "id": 2, "type": "Text", "props": { "mono": true, "size": "tiny", "tone": "muted", "onClick": "2:click" }, "children": [text_node(3, "  1")] },
                { "id": 4, "type": "ListButton", "props": { "align": "baseline", "aria-expanded": false, "onClick": "4:open" }, "children": [
                    { "id": 5, "type": "Text", "props": { "mono": true, "size": "small", "grow": true, "weight": "strong" }, "children": [
                        text_node(6, "Run pnpm --filter web test -- --reporter=verbose --coverage.enabled=true")] }] }] },
            text(7, 8, format!("Pressed {pressed}.")) ] })
    })
}

#[test]
fn a_log_groups_number_sits_on_one_line_by_its_titles_first() {
    let (app, mut window) = open_narrow(log_group(), 300.0);
    settle(&app, &mut window, shows("Pressed 0."));
    // The number is on the title's first line, 17pt to 35pt down: it used to sit by the button's foot, three lines down.
    assert!(pressed_at(&app, &mut window, (16.0, 26.0), "Pressed 1."));
    // Under it is the title's second line and no number: squeezed by the button, "  1" broke at its padding there.
    assert!(!pressed_at(&app, &mut window, (16.0, 45.0), "Pressed 2."));
}

/// A board of one column with a card in it, as Issues' board in its page with no padding of its own. The card can be
/// pressed.
fn board() -> String {
    counting(|pressed| {
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 8, "type": "Page", "props": { "flush": true }, "children": [{ "id": 9, "type": "Slot", "props": { "name": "body" }, "children": [
                { "id": 1, "type": "Board", "props": { "label": "Issues" }, "children": [
                    { "id": 2, "type": "BoardColumn", "children": [
                        { "id": 3, "type": "Slot", "props": { "name": "title" }, "children": [text_node(4, "To do")] },
                        { "id": 5, "type": "Slot", "props": { "name": "body" }, "children": [
                            { "id": 6, "type": "Button", "props": { "variant": "outline", "onClick": "6:click" }, "children": [
                                text_node(7, &format!("Pressed {pressed}."))] }] }] }] }] }] }] })
    })
}

#[test]
fn a_boards_columns_are_boxes_inside_the_pages_padding() {
    let (app, mut window) = open_narrow(board(), 300.0);
    settle(&app, &mut window, shows("Pressed 0."));
    // The column is 14pt in from the frame, the page's padding the board takes on, and its card 9pt into the column, so
    // the card starts at 23. Both used to start at the frame's edge.
    assert!(!pressed_at(&app, &mut window, (6.0, 54.0), "Pressed 1."));
    assert!(pressed_at(&app, &mut window, (30.0, 54.0), "Pressed 1."));
}

/// A board of one column `2` of 120 varied cards, in a page with no padding of its own.
fn long_board() -> String {
    fake::page("page", |_| {
        let cards: Vec<Value> = (0..120).map(varied_row).collect();
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 8, "type": "Page", "props": { "flush": true }, "children": [{ "id": 9, "type": "Slot", "props": { "name": "body" }, "children": [
                { "id": 1, "type": "Board", "props": { "label": "Issues" }, "children": [
                    { "id": 2, "type": "BoardColumn", "props": { "count": 120 }, "children": [
                        { "id": 3, "type": "Slot", "props": { "name": "title" }, "children": [text_node(4, "To do")] },
                        { "id": 5, "type": "Slot", "props": { "name": "body" }, "children": cards }] }] }] }] }] })
    })
}

/// A board's column of many cards lays out the cards in view, and a wheel turn brings later
/// cards in: every card was laid out before, so a board's frame grew with its cards.
#[test]
fn a_board_column_draws_the_cards_in_view_wherever_it_is_scrolled() {
    let (app, mut window) = open_narrow(long_board(), 500.0);
    settle(&app, &mut window, |view| view.windowed_drawn(2).is_some_and(|(_, of, tops)| of == 120 && tops.len() == 120));
    let (drawn, _, _) = window.read(|view, _| view.windowed_drawn(2)).unwrap();
    assert!(drawn.start == 0 && drawn.len() < 40, "{drawn:?}");
    scroll_by(&mut window, -3_000.0);
    draws(&app, &mut window);
    let (drawn, _, tops) = window.read(|view, _| view.windowed_drawn(2)).unwrap();
    let in_view: Vec<usize> = (0..120).filter(|at| tops[*at] < 400.0 && tops.get(at + 1).is_none_or(|next| *next > 0.0)).collect();
    assert!(in_view.len() > 2 && in_view.iter().all(|at| drawn.contains(at)), "{in_view:?} not all in {drawn:?}");
    assert!(drawn.start > 20 && drawn.len() < 40, "{drawn:?}");
}

/// A lanes board of many lanes draws the lanes in view, and a wheel turn in the lanes brings the later ones in.
#[test]
fn a_board_of_many_lanes_draws_the_lanes_in_view() {
    let source = fake::page("page", |_| {
        let lanes: Vec<Value> = (0..60)
            .map(|lane| {
                json!({ "id": 100 + lane, "type": "BoardRow", "children": [
                    { "id": 200 + lane, "type": "BoardColumn", "props": { "cell": true }, "children": [
                        { "id": 300 + lane, "type": "Slot", "props": { "name": "body" }, "children": [text(400 + lane, 500 + lane, format!("Lane {lane}."))] }] }] })
            })
            .collect();
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 8, "type": "Page", "props": { "flush": true }, "children": [{ "id": 9, "type": "Slot", "props": { "name": "body" }, "children": [
                { "id": 1, "type": "Board", "props": { "label": "Issues", "lanes": true }, "children": [
                    { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": lanes }] }] }] }] })
    });
    let (app, mut window) = open_narrow(source, 500.0);
    settle(&app, &mut window, |view| view.windowed_drawn(1).is_some_and(|(_, of, tops)| of == 60 && tops.len() == 60));
    let (drawn, _, _) = window.read(|view, _| view.windowed_drawn(1)).unwrap();
    assert!(drawn.start == 0 && drawn.len() < 40, "{drawn:?}");
    scroll_by(&mut window, -3_000.0);
    draws(&app, &mut window);
    let (drawn, _, _) = window.read(|view, _| view.windowed_drawn(1)).unwrap();
    assert!(drawn.start > 10 && drawn.len() < 40, "{drawn:?}");
}

/// A stack of two strings and a button, as a `Time` with its prefix ("Updated ", "14 h ago") makes. The button can be
/// pressed.
fn two_strings() -> String {
    counting(|pressed| {
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Stack", "children": [text_node(2, "Updated "), text_node(3, "14 h ago"),
                { "id": 4, "type": "Button", "props": { "onClick": "4:click" }, "children": [text_node(5, &format!("Pressed {pressed}."))] }] }] })
    })
}

#[test]
fn strings_side_by_side_in_a_stack_are_one_line_of_it() {
    let (app, mut window) = open_narrow(two_strings(), 300.0);
    settle(&app, &mut window, shows("Pressed 0."));
    // One line of text and the stack's 8pt gap put the button at 41 to 73. Each string was a line of its own, which put
    // it at 68 to 100.
    assert!(pressed_at(&app, &mut window, (40.0, 50.0), "Pressed 1."));
    assert!(!pressed_at(&app, &mut window, (40.0, 90.0), "Pressed 2."));
}

/// An empty text over a button, as PR tracker's line that says whether a token is saved, before it knows. The button
/// can be pressed.
fn empty_text() -> String {
    counting(|pressed| {
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Stack", "children": [text(2, 3, String::new()),
                { "id": 4, "type": "Button", "props": { "onClick": "4:click" }, "children": [text_node(5, &format!("Pressed {pressed}."))] }] }] })
    })
}

#[test]
fn an_empty_text_takes_no_line() {
    let (app, mut window) = open_narrow(empty_text(), 300.0);
    settle(&app, &mut window, shows("Pressed 0."));
    // Under the stack's 8pt gap the button is at 22 to 54. The empty text took a line, which put it at 41 to 73.
    assert!(pressed_at(&app, &mut window, (40.0, 28.0), "Pressed 1."));
    assert!(!pressed_at(&app, &mut window, (40.0, 64.0), "Pressed 2."));
}

/// A commit in Changes' history: a list button of two lines, its subject over a line that can be pressed.
fn commit() -> String {
    counting(|pressed| {
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "ListButton", "props": { "layout": "column" }, "children": [
                text(2, 3, "Add coupon validation".into()),
                { "id": 4, "type": "Text", "props": { "onClick": "4:click" }, "children": [text_node(5, "aaaaaaa Ada Lovelace")] }] },
            text(6, 7, format!("Pressed {pressed}.")) ] })
    })
}

#[test]
fn a_column_list_buttons_lines_are_close_together() {
    let (app, mut window) = open_narrow(commit(), 300.0);
    settle(&app, &mut window, shows("Pressed 0."));
    // The second line is 2pt under the subject, from 38 to 57; it was 8pt under it, from 44 to 63, further than the
    // next commit was from this one.
    assert!(pressed_at(&app, &mut window, (40.0, 40.0), "Pressed 1."));
    assert!(!pressed_at(&app, &mut window, (40.0, 60.0), "Pressed 2."));
}

/// A prompt in Session detail's activity: a list button lined up on its first lines, the name that can be pressed, the
/// prompt that wraps, and its time.
fn prompt() -> String {
    counting(|pressed| {
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "ListButton", "props": { "align": "baseline", "aria-expanded": false }, "children": [
                { "id": 2, "type": "Text", "props": { "tone": "info", "weight": "strong", "onClick": "2:click" }, "children": [text_node(3, "You")] },
                { "id": 4, "type": "Text", "props": { "grow": true }, "children": [
                    text_node(5, "Rework the checkout page so the coupon field sits under the order summary")] },
                { "id": 6, "type": "Text", "props": { "tone": "muted" }, "children": [text_node(7, "11:46 PM")] }] },
            text(8, 9, format!("Pressed {pressed}.")) ] })
    })
}

#[test]
fn a_list_button_lined_up_on_baselines_keeps_its_name_by_the_first_line() {
    let (app, mut window) = open_narrow(prompt(), 300.0);
    settle(&app, &mut window, shows("Pressed 0."));
    // "You" is on the prompt's first line, 17 to 36 down; it sat halfway down the prompt's three lines, from 36.
    assert!(pressed_at(&app, &mut window, (45.0, 24.0), "Pressed 1."));
}

/// A disclosure whose summary is longer than its line, as Sprint board's "What was detected", with a button under it.
fn long_summary() -> String {
    counting(|pressed| {
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Disclosure", "children": [{ "id": 2, "type": "Slot", "props": { "name": "summary" }, "children": [
                text_node(3, "What was detected in the repos, the remotes and the Azure DevOps organizations this Mac is signed in to (12 calls, 3.4 s)")] }] },
            { "id": 4, "type": "Button", "props": { "onClick": "4:click" }, "children": [text_node(5, "Next")] },
            text(6, 7, format!("Pressed {pressed}.")) ] })
    })
}

#[test]
fn a_disclosure_summary_longer_than_its_line_wraps() {
    let (app, mut window) = open_narrow(long_summary(), 300.0);
    settle(&app, &mut window, shows("Pressed 0."));
    // The summary takes three lines, so the button under it is this far down; on one line it ran off the frame and the
    // button sat 50pt higher.
    assert!(pressed_at(&app, &mut window, (40.0, 110.0), "Pressed 1."));
}

/// A select of sixty options at the top of a 400pt frame, as Cyclops' projects in its form.
fn long_select() -> String {
    let mut picked = "none".to_owned();
    fake::page("page", move |event| {
        if let Some((_, pick)) = event {
            picked = pick["value"].as_str().unwrap_or_default().to_owned();
        }
        let options: Vec<Value> = (0..60)
            .map(|i| json!({ "value": format!("o{i}"), "label": format!("Project {i}") }))
            .collect();
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Select", "props": { "label": "Project", "value": "o0", "onChange": "1:change", "options": options } },
            text(2, 3, format!("Picked {picked}.")) ] })
    })
}

#[test]
fn a_select_menu_longer_than_the_window_scrolls_to_its_last_option() {
    let (app, mut window) = open_narrow(long_select(), 300.0);
    settle(&app, &mut window, shows("Picked none."));
    click(&mut window, (100.0, 30.0));
    settle(&app, &mut window, PageView::menu_open);
    // The menu ends 8pt above the frame's bottom and scrolls, so its last option is pressed there. It ran on past the
    // window, which moved it up to start at the top, and there was option 10.
    window.simulate_scroll(point(px(100.0), px(200.0)), point(px(0.0), px(-10_000.0)));
    window.draw();
    click(&mut window, (100.0, 370.0));
    settle(&app, &mut window, shows("Picked o59."));
}

/// A select that asks for its options again as its menu opens, as the Claude chat's model menu does. Each opening adds one.
fn refreshed_select() -> String {
    let mut opened = 0;
    fake::page("page", move |event| {
        if let Some(("1:onOpen", _)) = event {
            opened += 1;
        }
        let options: Vec<Value> = (0..=opened).map(|i| json!({ "value": format!("m{i}"), "label": format!("Model {i}") })).collect();
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Select", "props": { "label": "Model", "value": "m0", "onChange": "1:change", "onOpen": "1:onOpen", "options": options } },
            text(2, 3, format!("Opened {opened}.")) ] })
    })
}

#[test]
fn a_select_tells_the_page_when_its_menu_opens_not_when_it_closes_and_stays_open_over_new_options() {
    let (app, mut window) = open_narrow(refreshed_select(), 300.0);
    settle(&app, &mut window, shows("Opened 0."));
    click(&mut window, (100.0, 30.0));
    settle(&app, &mut window, shows("Opened 1."));
    assert!(window.read(|view, _| view.menu_open()), "new options leave the menu open");
    click(&mut window, (100.0, 30.0));
    settle(&app, &mut window, |view| !view.menu_open());
    assert!(window.read(|view, _| view.text().contains("Opened 1.")), "closing it isn't an opening");
    click(&mut window, (100.0, 30.0));
    settle(&app, &mut window, shows("Opened 2."));
}

/// A select whose menu has two rows that open their own options, as the Claude chat's model menu has More models and
/// Effort.
fn folded_select() -> String {
    fake::page("page", move |_| {
        let fold = |value: &str, label: &str, levels: [&str; 2]| {
            json!({ "value": value, "label": label, "options": levels.map(|level| json!({ "value": level, "label": level })) })
        };
        let options = [json!({ "value": "m", "label": "Model" }), fold("more:open", "Older", ["Model Old 1", "Model Old 2"]), fold("effort:open", "Effort", ["Level Low", "Level High"])];
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Select", "props": { "label": "Model", "value": "m", "onChange": "1:change", "options": options } },
            text(2, 3, "Ready.".to_owned()) ] })
    })
}

#[test]
fn opening_one_row_of_a_select_menu_leaves_its_other_rows_shut() {
    let (app, mut window) = open(folded_select());
    settle(&app, &mut window, shows("Ready."));
    click(&mut window, (100.0, 30.0));
    settle(&app, &mut window, PageView::menu_open);
    window.draw();
    let effort = crate::ui::spot_at("select-fold:Effort").expect("the Effort row is drawn");
    click(&mut window, center(effort));
    window.draw();
    assert!(crate::ui::spot_at("select-level:Level Low").is_some(), "Effort's levels show");
    assert!(crate::ui::spot_at("select-level:Model Old 1").is_none(), "the other row stayed shut");
}

/// How many milliseconds the task field's page takes to hear a key, which a test of a page that is behind sets.
static TASK_LAG: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A task field with recent tasks to pick from and a Start button under it, as Cyclops' timer form: the tree is what
/// wings-plugin-ui/native's `Combobox` renders, the field and the tasks that match it as chips, or a muted line when
/// none do, and only the field once it holds a task.
fn task_field() -> String {
    const TASKS: [&str; 5] = [
        "Code review",
        "Checkout redesign",
        "Sidebar labels",
        "Password fields",
        "Standup",
    ];
    let (mut typed, mut started) = (String::new(), 0);
    fake::page("page", move |event| {
        match event {
            Some(("3:onChange", change)) => {
                thread::sleep(Duration::from_millis(
                    TASK_LAG.load(std::sync::atomic::Ordering::Relaxed),
                ));
                typed = change["value"].as_str().unwrap_or_default().to_owned()
            }
            Some(("7:onClick", _)) => started += 1,
            Some((handler, _)) => typed = TASKS[(number(handler) - 100) / 2].to_owned(),
            None => {}
        }
        let found: Vec<&str> = TASKS
            .into_iter()
            .filter(|task| task.to_lowercase().contains(&typed.to_lowercase()))
            .take(8)
            .collect();
        let under = if found.len() == 1 && found[0] == typed {
            None
        } else if !found.is_empty() {
            let chips: Vec<Value> = found
                .iter()
                .map(|task| {
                    let i = TASKS.iter().position(|t| t == task).unwrap();
                    json!({ "id": 100 + 2 * i, "type": "Button", "props": { "chip": true, "pressed": false, "onClick": format!("{}:onClick", 100 + 2 * i) },
                        "children": [text_node(101 + 2 * i, task)] })
                })
                .collect();
            Some(
                json!({ "id": 4, "type": "Row", "props": { "gap": "s", "wrap": true }, "children": chips }),
            )
        } else if !typed.is_empty() {
            Some(
                json!({ "id": 5, "type": "Text", "props": { "size": "small", "tone": "muted" }, "children": [text_node(6, "No matching tasks.")] }),
            )
        } else {
            None
        };
        let mut stack = vec![
            json!({ "id": 3, "type": "TextInput", "props": { "label": "Task", "value": typed, "maxLength": 2000, "onChange": "3:onChange" } }),
        ];
        stack.extend(under);
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Stack", "props": { "gap": "s" }, "children": stack },
            { "id": 7, "type": "Button", "props": { "onClick": "7:onClick" }, "children": [text_node(8, "Start")] },
            text(9, 10, format!("Task={typed}, started {started}.")) ] })
    })
}

/// The task field, 14pt in from the page's corner and 32pt tall.
const TASK: (f32, f32) = (100.0, 30.0);
/// Start, 10pt under the field: it stays there whatever the field suggests.
const START: (f32, f32) = (40.0, 72.0);
/// The first suggestion: the list starts 4pt under the field, over Start.
const FIRST_TASK: (f32, f32) = (60.0, 71.0);

#[test]
fn a_combobox_lists_its_options_over_the_page_and_the_keyboard_or_a_click_picks_one() {
    let (app, mut window) = open(task_field());
    settle(&app, &mut window, shows("Task=, started 0."));
    // The five tasks don't take a place in the page: Start is right under the field. They pushed it down, and a press
    // there picked the first of them.
    click(&mut window, START);
    settle(&app, &mut window, shows("Task=, started 1."));

    // Typed into, the field lists what matches; Down, Down and Enter pick the second.
    click(&mut window, TASK);
    window.simulate_input("re");
    settle(&app, &mut window, shows("Task=re,"));
    for name in ["down", "down", "enter"] {
        key(&mut window, name);
    }
    settle(
        &app,
        &mut window,
        shows("Task=Checkout redesign, started 1."),
    );

    // Escape puts the list away, and Start under it can be pressed again.
    key(&mut window, "backspace");
    settle(&app, &mut window, shows("Task=Checkout redesig,"));
    key(&mut window, "escape");
    nothing_happens(&app);
    click(&mut window, START);
    settle(
        &app,
        &mut window,
        shows("Task=Checkout redesig, started 2."),
    );

    // Taking the keyboard again lists the task, and a click picks it without pressing Start under it. The field keeps
    // the keyboard.
    click(&mut window, TASK);
    nothing_happens(&app);
    window.draw();
    click(&mut window, FIRST_TASK);
    settle(
        &app,
        &mut window,
        shows("Task=Checkout redesign, started 2."),
    );
    window.simulate_input("!");
    settle(
        &app,
        &mut window,
        shows("Task=Checkout redesign!, started 2."),
    );

    // Nothing matches now, which the list says over Start. A press outside puts it away and leaves the field the
    // keyboard; a press in the field brings it back.
    click(&mut window, (300.0, 300.0));
    nothing_happens(&app);
    window.draw();
    click(&mut window, TASK);
    nothing_happens(&app);
    window.draw();
    assert!(!pressed_at(&app, &mut window, START, "started 3."));
    click(&mut window, (300.0, 300.0));
    nothing_happens(&app);
    window.draw();
    click(&mut window, START);
    settle(
        &app,
        &mut window,
        shows("Task=Checkout redesign!, started 3."),
    );
}

/// Enter on a list drawn for older text picks nothing: the page was still hearing "re" when Down and Enter came, and the
/// list was the five tasks of the empty field, whose first took the Enter.
#[test]
fn a_combobox_does_not_pick_from_options_the_page_drew_for_older_text() {
    let (app, mut window) = open(task_field());
    settle(&app, &mut window, shows("Task=, started 0."));
    click(&mut window, TASK);
    nothing_happens(&app);
    window.draw();
    TASK_LAG.store(300, std::sync::atomic::Ordering::Relaxed);
    window.simulate_input("re");
    key(&mut window, "down");
    key(&mut window, "enter");
    settle(&app, &mut window, shows("Task=re,"));
    nothing_happens(&app);
    TASK_LAG.store(0, std::sync::atomic::Ordering::Relaxed);
    assert!(window.read(|view, _| view.text()).contains("Task=re,"));
}

/// Cyclops' edit form: the task field takes the keyboard when the form opens, holding a task that more than one recent
/// task matches, and the project select sits right under it. The page asks for the tasks not to open on focus
/// (`openOnFocus: false`, sent on the field by wings-plugin-ui/native's `Combobox`), as the desktop's form does.
fn edit_form() -> String {
    const TASKS: [&str; 2] = ["Standup", "FE Standup"];
    let (mut typed, mut project) = ("Standup".to_owned(), "a".to_owned());
    fake::page("page", move |event| {
        match event {
            Some(("3:onChange", change)) => {
                typed = change["value"].as_str().unwrap_or_default().to_owned()
            }
            Some(("7:onChange", change)) => {
                project = change["value"].as_str().unwrap_or_default().to_owned()
            }
            Some((handler, _)) => typed = TASKS[(number(handler) - 100) / 2].to_owned(),
            None => {}
        }
        let found: Vec<&str> = TASKS
            .into_iter()
            .filter(|task| task.to_lowercase().contains(&typed.to_lowercase()))
            .collect();
        let mut stack = vec![
            json!({ "id": 3, "type": "TextInput", "props": { "label": "Task", "value": typed, "maxLength": 2000,
            "autoFocus": true, "openOnFocus": false, "onChange": "3:onChange" } }),
        ];
        if !(found.len() == 1 && found[0] == typed) && !found.is_empty() {
            let chips: Vec<Value> = found
                .iter()
                .map(|task| {
                    let i = TASKS.iter().position(|t| t == task).unwrap();
                    json!({ "id": 100 + 2 * i, "type": "Button", "props": { "chip": true, "pressed": false, "onClick": format!("{}:onClick", 100 + 2 * i) },
                        "children": [text_node(101 + 2 * i, task)] })
                })
                .collect();
            stack.push(json!({ "id": 4, "type": "Row", "props": { "gap": "s", "wrap": true }, "children": chips }));
        }
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Stack", "props": { "gap": "s" }, "children": stack },
            { "id": 7, "type": "Select", "props": { "label": "Project", "value": project, "onChange": "7:onChange",
                "options": [{ "value": "a", "label": "Healthcare" }, { "value": "b", "label": "57hours" }] } },
            text(9, 10, format!("Task={typed}, project={project}.")) ] })
    })
}

/// The project select, 10pt under the task field.
const PROJECT: (f32, f32) = (100.0, 72.0);
/// Its second option, in the menu under it (from 97pt, 32pt a row).
const SECOND_PROJECT: (f32, f32) = (100.0, 145.0);

#[test]
fn a_combobox_that_does_not_open_on_focus_leaves_the_select_under_it_to_be_picked() {
    let (app, mut window) = open(edit_form());
    settle(&app, &mut window, shows("Task=Standup, project=a."));
    // The field has the keyboard, and its two tasks aren't listed over the select: a press there opens the select. The
    // list was open, and the press picked "FE Standup" as the task, so the project couldn't be changed.
    click(&mut window, PROJECT);
    settle(&app, &mut window, PageView::menu_open);
    click(&mut window, SECOND_PROJECT);
    settle(&app, &mut window, shows("Task=Standup, project=b."));

    // A press in the field lists its tasks, as on the desktop, and a click picks one: the second, a row under the first.
    click(&mut window, TASK);
    nothing_happens(&app);
    window.draw();
    click(&mut window, (FIRST_TASK.0, FIRST_TASK.1 + 32.0));
    settle(&app, &mut window, shows("Task=FE Standup, project=b."));
}

/// Cyclops' project picker as wings-plugin-ui/native's `Combobox` renders one without `freeText`: the field shows the
/// project picked, selects it when it takes the keyboard and hears when it loses it, and every project that matches
/// what's typed is a chip with its client after its name.
fn project_picker() -> String {
    let mut projects: Vec<(String, String, String)> = vec![
        ("p1".into(), "Wings".into(), "Northwind".into()),
        ("p2".into(), "Website".into(), "Acme".into()),
    ];
    projects.extend((0..20).map(|i| {
        (
            format!("q{i}"),
            format!("Project {}", i + 1),
            format!("Client {}", i + 1),
        )
    }));
    let (mut picked, mut query) = ("p1".to_owned(), None::<String>);
    fake::page("page", move |event| {
        match event {
            Some(("3:onChange", change)) => {
                query = Some(change["value"].as_str().unwrap_or_default().to_owned())
            }
            Some(("3:onBlur", _)) => query = None,
            Some((handler, _)) => {
                picked = projects[(number(handler) - 100) / 3].0.clone();
                query = None;
            }
            None => {}
        }
        let pick = projects.iter().find(|p| p.0 == picked).unwrap();
        let asked = query.clone().unwrap_or_default().to_lowercase();
        let under = if projects
            .iter()
            .any(|p| format!("{} {}", p.1, p.2).to_lowercase().contains(&asked))
        {
            let chips: Vec<Value> = projects
                .iter()
                .enumerate()
                .filter(|(_, p)| format!("{} {}", p.1, p.2).to_lowercase().contains(&asked))
                .map(|(i, p)| {
                    json!({ "id": 100 + 3 * i, "type": "Button", "props": { "chip": true, "pressed": false, "onClick": format!("{}:onClick", 100 + 3 * i) },
                        "children": [text_node(101 + 3 * i, &p.1),
                            { "id": 102 + 3 * i, "type": "Text", "props": { "size": "small", "tone": "muted" }, "children": [text_node(1000 + i, &p.2)] }] })
                })
                .collect();
            json!({ "id": 4, "type": "Row", "props": { "gap": "s", "wrap": true }, "children": chips })
        } else {
            json!({ "id": 5, "type": "Text", "props": { "size": "small", "tone": "muted" }, "children": [text_node(6, "No matching projects.")] })
        };
        let shown = query
            .clone()
            .unwrap_or_else(|| format!("{} · {}", pick.1, pick.2));
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Stack", "props": { "gap": "s" }, "children": [
                { "id": 3, "type": "TextInput", "props": { "label": "Project", "value": shown, "maxLength": 2000, "selectOnFocus": true,
                    "onBlur": "3:onBlur", "onChange": "3:onChange" } }, under] },
            text(9, 10, format!("Project={picked}, query={}.", query.as_deref().unwrap_or("null"))) ] })
    })
}

#[test]
fn a_picker_lists_every_project_with_its_client_and_typing_replaces_the_pick_to_search_them() {
    let (app, mut window) = open(project_picker());
    settle(&app, &mut window, shows("Project=p1, query=null."));
    // Taking the keyboard lists the projects over the page, each name with its client beside it, not run into it.
    click(&mut window, TASK);
    nothing_happens(&app);
    window.draw();
    assert!(
        crate::ui::spot_at("combobox-option:Wings").is_some(),
        "Wings is listed on its own"
    );
    // The pick is selected, so typing replaces it and searches, by client too; Enter takes the first match.
    window.simulate_input("client 2");
    settle(&app, &mut window, shows("query=client 2."));
    key(&mut window, "enter");
    settle(&app, &mut window, shows("Project=q1, query=null."));
    // Taking the keyboard again selects the new pick; Down from the first match, then Enter, takes the second.
    window.update(|_, window, cx| window.blur(cx));
    window.draw();
    click(&mut window, TASK);
    nothing_happens(&app);
    window.simulate_input("project 1");
    settle(&app, &mut window, shows("query=project 1."));
    for name in ["down", "enter"] {
        key(&mut window, name);
    }
    settle(&app, &mut window, shows("Project=q9, query=null."));
}

/// A chat's message box, as the app draws it: a Textarea that takes Shift-Tab and the history keys, and what the page
/// heard of its keys.
fn message_box() -> String {
    let mut heard: Vec<String> = Vec::new();
    fake::page("page", move |event| {
        if let Some((handler, key)) = event
            && handler.ends_with("onKeyDown")
        {
            let shift = if key["shiftKey"] == true { "shift-" } else { "" };
            heard.push(format!("{shift}{}", key["key"].as_str().unwrap_or_default()));
        }
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 3, "type": "Textarea", "props": { "label": "Message", "rows": 2, "value": "one", "submitOnEnter": true,
                "takesShiftTab": true, "historyKeys": true, "onKeyDown": "3:onKeyDown" } },
            text(9, 10, format!("heard={}.", heard.join(","))) ] })
    })
}

#[test]
fn a_message_box_sends_escape_shift_tab_and_the_history_keys_to_the_page_as_your_own_keys() {
    let (app, mut window) = open(message_box());
    settle(&app, &mut window, shows("heard=."));
    window.update(|_, window, cx| window.focus_next(cx));
    window.draw();
    assert!(!window.read(|view, _| view.acted()));
    key(&mut window, "escape");
    settle(&app, &mut window, shows("heard=Escape."));
    // Escape lets the page write to a program for a moment, as Enter does, so a chat can stop its turn.
    assert!(window.read(|view, _| view.acted()));
    // The caret is at the end of the one line: Up leaves it to the page, as does Down.
    key(&mut window, "up");
    key(&mut window, "down");
    settle(&app, &mut window, shows("heard=Escape,ArrowUp,ArrowDown."));
    key(&mut window, "shift-tab");
    settle(&app, &mut window, shows("heard=Escape,ArrowUp,ArrowDown,shift-Tab."));
}

/// A message box with `pasteLimit` sends a paste past it to `onPasteRefused` with what the text would have been, and keeps
/// its text, so a chat can say the message would be too big to send.
#[test]
fn a_paste_past_a_message_boxs_limit_reaches_the_page_as_refused() {
    let (mut typed, mut refused) = (String::from("ab"), 0);
    let page = fake::page("page", move |event| {
        match event {
            Some(("3:onChange", change)) => typed = change["value"].as_str().unwrap_or_default().to_owned(),
            Some(("3:onPasteRefused", paste)) => refused = paste["bytes"].as_u64().unwrap_or_default(),
            _ => {}
        }
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 3, "type": "Textarea", "props": { "label": "Message", "rows": 2, "value": typed, "pasteLimit": 6,
                "onChange": "3:onChange", "onPasteRefused": "3:onPasteRefused" } },
            text(9, 10, format!("text={typed}, refused={refused}.")) ] })
    });
    let (app, mut window) = open(page);
    settle(&app, &mut window, shows("text=ab, refused=0."));
    window.update(|_, window, cx| {
        window.focus_next(cx);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("12345".into()));
    });
    window.draw();
    key(&mut window, "cmd-v");
    settle(&app, &mut window, shows("text=ab, refused=7."));
}

/// A chat's message box with its slash commands under it as wings-plugin-ui/native's `Combobox` renders them: a Textarea
/// that sends on Enter, then the commands that match as chips. What it heard: the text, the pick, and the keys.
fn slash_box() -> String {
    slash_box_with(true)
}

/// The same, with the field's `autoHighlight` as `auto`.
fn slash_box_with(auto: bool) -> String {
    let (mut typed, mut picked, mut heard) = (String::new(), String::from("none"), Vec::<String>::new());
    fake::page("page", move |event| {
        match event {
            Some(("3:onChange", change)) => typed = change["value"].as_str().unwrap_or_default().to_owned(),
            Some(("3:onKeyDown", key)) => heard.push(key["key"].as_str().unwrap_or_default().to_owned()),
            Some((handler, _)) => {
                picked = ["help", "compact"][(number(handler) - 100) / 2].to_owned();
                typed = format!("/{picked} ");
            }
            None => {}
        }
        let mut stack = vec![json!({ "id": 3, "type": "Textarea", "props": { "label": "Message", "rows": 2, "value": typed,
            "submitOnEnter": true, "takesShiftTab": true, "autoHighlight": auto, "onChange": "3:onChange", "onKeyDown": "3:onKeyDown" } })];
        if typed == "/" {
            let chips: Vec<Value> = ["help", "compact"]
                .iter()
                .enumerate()
                .map(|(i, name)| {
                    json!({ "id": 100 + 2 * i, "type": "Button", "props": { "chip": true, "pressed": false, "onClick": format!("{}:onClick", 100 + 2 * i) },
                        "children": [text_node(101 + 2 * i, &format!("/{name}"))] })
                })
                .collect();
            stack.push(json!({ "id": 4, "type": "Row", "props": { "gap": "s", "wrap": true }, "children": chips }));
        }
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Stack", "props": { "gap": "s" }, "children": stack },
            text(9, 10, format!("text={typed}, picked={picked}, heard={}.", heard.join(","))) ] })
    })
}

#[test]
fn tab_in_a_message_box_with_a_list_picks_the_first_option_or_the_one_the_arrows_reached_and_types_no_tab() {
    let (app, mut window) = open(slash_box());
    settle(&app, &mut window, shows("text=, picked=none, heard=."));
    window.update(|_, window, cx| window.focus_next(cx));
    window.draw();
    window.simulate_input("/");
    settle(&app, &mut window, shows("text=/, picked=none,"));
    key(&mut window, "tab");
    // The page hears the pick, not a Tab key, and the text has no tab in it.
    settle(&app, &mut window, shows("text=/help , picked=help, heard=."));

    // With the arrows moved to the second, Tab takes that one.
    for _ in "/help ".chars() {
        key(&mut window, "backspace");
    }
    window.simulate_input("/");
    settle(&app, &mut window, shows("text=/, picked=help,"));
    key(&mut window, "down");
    key(&mut window, "tab");
    settle(&app, &mut window, shows("text=/compact , picked=compact, heard=."));
}

#[test]
fn with_auto_highlight_off_enter_in_a_message_box_with_a_list_reaches_the_page_and_tab_still_picks_the_first() {
    let (app, mut window) = open(slash_box_with(false));
    settle(&app, &mut window, shows("text=, picked=none, heard=."));
    window.update(|_, window, cx| window.focus_next(cx));
    window.draw();
    window.simulate_input("/");
    settle(&app, &mut window, shows("text=/, picked=none,"));
    // Nothing is highlighted, so Enter is the page's: it hears the key and nothing is picked.
    key(&mut window, "enter");
    settle(&app, &mut window, shows("text=/, picked=none, heard=Enter."));
    // An arrow highlights a row, and Enter then picks it.
    key(&mut window, "down");
    key(&mut window, "enter");
    settle(&app, &mut window, shows("text=/help , picked=help,"));
    // Tab takes the first option with nothing highlighted.
    for _ in "/help ".chars() {
        key(&mut window, "backspace");
    }
    window.simulate_input("/");
    settle(&app, &mut window, shows("text=/, picked=help,"));
    key(&mut window, "tab");
    settle(&app, &mut window, shows("text=/help , picked=help,"));
}

/// Cyclops' start time, a `type="time"` input holding 08:30, and what the page hears.
fn start_time() -> String {
    let mut start = "08:30".to_owned();
    fake::page("page", move |event| {
        if let Some((_, change)) = event {
            start = change["value"].as_str().unwrap_or_default().to_owned();
        }
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 3, "type": "TextInput", "props": { "label": "Start", "type": "time", "value": start, "onChange": "3:onChange" } },
            text(9, 10, format!("Start={start}.")) ] })
    })
}

#[test]
fn a_time_input_types_over_its_hours_and_minutes_and_steps_them_with_the_arrows() {
    let (app, mut window) = open(start_time());
    settle(&app, &mut window, shows("Start=08:30."));
    // The keyboard comes to the hours: 1 and 0 make them 10, over the 08 that is there, and move on to the minutes.
    window.update(|_, window, cx| window.focus_next(cx));
    window.draw();
    window.simulate_input("1");
    window.simulate_input("0");
    settle(&app, &mut window, shows("Start=10:30."));
    key(&mut window, "up");
    settle(&app, &mut window, shows("Start=10:31."));
    key(&mut window, "left");
    key(&mut window, "down");
    settle(&app, &mut window, shows("Start=09:31."));
    // Emptied, the hours make no time; a 7 is a whole hour, and Tab goes on to the minutes, which 4 and 5 fill.
    key(&mut window, "backspace");
    settle(&app, &mut window, shows("Start=."));
    window.simulate_input("7");
    settle(&app, &mut window, shows("Start=07:31."));
    key(&mut window, "left");
    key(&mut window, "tab");
    window.simulate_input("4");
    window.simulate_input("5");
    settle(&app, &mut window, shows("Start=07:45."));
}

/// Cyclops' entry: its task and its time, and an edit button among the row's actions.
fn entry_actions() -> String {
    counting(|edited| {
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "List", "children": [{ "id": 2, "type": "ListItem", "children": [
                { "id": 3, "type": "Text", "props": { "grow": true }, "children": [text_node(4, "Code review")] },
                text(5, 6, "45m".into()),
                { "id": 7, "type": "Slot", "props": { "name": "actions" }, "children": [
                    { "id": 8, "type": "Button", "props": { "variant": "ghost", "size": "icon-sm", "label": "Edit Code review", "onClick": "8:click" },
                        "children": [text_node(9, "E")] }] }] }] },
            text(10, 11, format!("Edited {edited}.")) ] })
    })
}

#[test]
fn a_list_items_actions_sit_over_its_end_and_take_a_click_or_the_keyboard() {
    let (app, mut window) = open_narrow(entry_actions(), 300.0);
    settle(&app, &mut window, shows("Edited 0."));
    // Over the row's end, 6pt in from it, where the 45m is: the page dropped them.
    assert!(pressed_at(&app, &mut window, (266.0, 32.0), "Edited 1."));
    // Tab reaches the button, and Enter presses it.
    window.update(|_, window, cx| window.focus_next(cx));
    window.draw();
    key(&mut window, "enter");
    settle(&app, &mut window, shows("Edited 2."));
}

/// An issue's title row: a large title that doesn't grow, and its key after it on its baseline.
fn title_row() -> String {
    counting(|heard| {
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Row", "props": { "gap": "l", "align": "baseline" }, "children": [
                { "id": 2, "type": "Text", "props": { "size": "large", "weight": "strong" }, "children": [
                    text_node(3, "Backfill order totals for rows created before the currency column existed")] },
                { "id": 4, "type": "Text", "props": { "size": "small", "mono": true, "onClick": "4:click" }, "children": [text_node(5, "WEB-3")] }] },
            text(6, 7, format!("Heard {heard}.")) ] })
    })
}

#[test]
fn a_title_in_a_baseline_row_wraps_and_keeps_its_key_beside_it() {
    let (app, mut window) = open_narrow(title_row(), 300.0);
    settle(&app, &mut window, shows("Heard 0."));
    // The key is clickable, so a click finds it: on the title's first line, at the frame's right, after the title has
    // wrapped. GPUI took the narrowest the title could be as its whole line, so the key sat past the frame's edge.
    assert!(pressed_at(&app, &mut window, (266.0, 27.0), "Heard 1."));
}

/// Issues' title as the native page draws it: a ghost button that wraps the large title, then the key, which can be
/// pressed here. The page hears the title's click and the F2 sent to it.
fn wrapped_title() -> String {
    let (mut edited, mut keyed, mut f2) = (0, 0, 0);
    fake::page("page", move |event| {
        match event {
            Some(("2:click", _)) => edited += 1,
            Some(("5:click", _)) => keyed += 1,
            Some((_, key)) if key["key"] == "F2" => f2 += 1,
            _ => {}
        }
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Row", "props": { "gap": "m", "align": "baseline" }, "children": [
                { "id": 2, "type": "Button", "props": { "variant": "ghost", "wrap": true, "label": "Edit the title", "onClick": "2:click", "onKeyDown": "2:key" }, "children": [
                    { "id": 3, "type": "Text", "props": { "size": "large", "weight": "strong" }, "children": [
                        text_node(4, "Backfill order totals for rows created before the currency column existed")] }] },
                { "id": 5, "type": "Text", "props": { "size": "small", "mono": true, "onClick": "5:click" }, "children": [text_node(6, "WEB-3")] }] },
            text(7, 8, format!("Edited {edited}, keyed {keyed}, F2 {f2}.")) ] })
    })
}

#[test]
fn a_wrap_button_is_as_tall_as_its_lines_keeps_the_key_beside_it_and_hears_f2() {
    let (app, mut window) = open_narrow(wrapped_title(), 300.0);
    settle(&app, &mut window, shows("Edited 0, keyed 0, F2 0."));
    // The title's third line, 26pt lines under the button's 3pt of border and padding, is the button: it was one 32pt
    // line that ran on past the frame, pushing the key out of it.
    assert!(pressed_at(&app, &mut window, (40.0, 82.0), "Edited 1,"));
    // The key, on the title's first line at the frame's right.
    assert!(pressed_at(&app, &mut window, (268.0, 30.0), "keyed 1,"));
    window.update(|_, window, cx| window.focus_next(cx));
    window.draw();
    key(&mut window, "f2");
    settle(&app, &mut window, shows("F2 1."));
    key(&mut window, "enter");
    settle(&app, &mut window, shows("Edited 2,"));
}

/// Issues' linked issue as the native page draws it: an outlined chip of a dot, the key and a title cut short, with an
/// × beside it.
fn linked_issue() -> String {
    let (mut opened, mut removed) = (0, 0);
    fake::page("page", move |event| {
        match event {
            Some(("8:click", _)) => removed += 1,
            Some(_) => opened += 1,
            None => {}
        }
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Row", "props": { "gap": "s" }, "children": [
                { "id": 2, "type": "Button", "props": { "variant": "outline", "size": "xs", "onClick": "2:click" }, "children": [
                    { "id": 3, "type": "Dot", "props": { "tone": "info" } },
                    { "id": 4, "type": "Text", "props": { "tone": "muted", "size": "tiny", "mono": true }, "children": [text_node(5, "WEB-8")] },
                    { "id": 6, "type": "Text", "props": { "grow": true, "truncate": true }, "children": [
                        text_node(7, "Order history landing page: tabs, design alignment, page and tab events")] }] },
                { "id": 8, "type": "Button", "props": { "variant": "ghost", "size": "icon-xs", "label": "Remove WEB-8", "onClick": "8:click" }, "children": [text_node(9, "×")] }] },
            text(10, 11, format!("Opened {opened}, removed {removed}.")) ] })
    })
}

#[test]
fn a_button_with_a_truncated_text_narrows_to_its_row_and_leaves_room_for_the_rest() {
    let (app, mut window) = open_narrow(linked_issue(), 300.0);
    settle(&app, &mut window, shows("Opened 0, removed 0."));
    // The × is the row's last 24pt, inside the page's 14pt of padding: the chip kept the whole title's width and ran past
    // the frame's edge, taking the × with it.
    assert!(pressed_at(&app, &mut window, (274.0, 26.0), "removed 1."));
    assert!(pressed_at(&app, &mut window, (40.0, 26.0), "Opened 1,"));
}

#[test]
fn a_baseline_row_starts_a_smaller_text_lower_so_their_baselines_meet() {
    let row = |texts: &str| {
        let tree = Tree::parse(&format!(
            r##"{{"id":0,"type":"#root","children":[{{"id":1,"type":"Row","props":{{"align":"baseline"}},"children":[{texts}]}}]}}"##
        ))
        .unwrap();
        let Node::Row(row) = &tree.children[0] else {
            panic!("a row")
        };
        row.clone()
    };
    let title = r##"{"id":2,"type":"Text","props":{"size":"large","weight":"strong"},"children":[{"id":3,"type":"#text","text":"Checkout summary card"}]}"##;
    let key = r##"{"id":4,"type":"Text","props":{"size":"small","mono":true},"children":[{"id":5,"type":"#text","text":"WEB-4"}]}"##;
    let mut app = TestApp::new();
    app.update(|cx| {
        // The key is set in the middle of a line as tall as the title's, so its baseline was higher by the difference
        // of their half ascent-less-descent; it starts that much lower now, and the title where it was.
        let drops = baseline_drops(&row(&format!("{title},{key}")), cx).unwrap();
        assert_eq!(drops[0], 0.0);
        assert!(drops[1] > 1.0, "{drops:?}");
        // Texts of one size stay level, and a row that isn't a baseline row of texts is left as it is.
        assert_eq!(
            baseline_drops(&row(&format!("{key},{key}")), cx),
            Some(vec![0.0, 0.0])
        );
        let mut center = row(&format!("{title},{key}"));
        center.align = crate::page::tree::Align::Center;
        assert_eq!(baseline_drops(&center, cx), None);
        // A title that is a `wrap` button lines up as its text, which is 3pt into it, under its border and padding: the
        // key beside it starts that much lower again.
        let button = format!(
            r##"{{"id":8,"type":"Button","props":{{"wrap":true,"variant":"ghost"}},"children":[{title}]}}"##
        );
        let wrapped = baseline_drops(&row(&format!("{button},{key}")), cx).unwrap();
        assert_eq!(wrapped[0], 0.0);
        assert!((wrapped[1] - drops[1] - 3.0).abs() < 0.01, "{wrapped:?}");
        // A log's folded group: its number beside a list button that holds its title, 3pt into it as well. The row
        // wasn't one of texts, so the number sat 3pt over the title's baseline.
        let group = format!(
            r##"{key},{{"id":9,"type":"ListButton","props":{{"aria-expanded":false}},"children":[{key}]}}"##
        );
        assert_eq!(
            baseline_drops(&row(&group), cx),
            Some(vec![3.0, 0.0])
        );
    });
}

/// Forty buttons in the start pane of a split on a page that fills its frame, Disk usage's list of files.
fn split_list() -> String {
    let mut hit = -1;
    fake::page("page", move |event| {
        if let Some((handler, _)) = event {
            hit = number(handler) as i32 - 10;
        }
        let rows: Vec<Value> = (0..40)
            .map(|i| json!({ "id": 10 + i, "type": "Button", "props": { "onClick": format!("{}:click", 10 + i) }, "children": [text_node(100 + i, &format!("Row {i}"))] }))
            .collect();
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split", "props": { "defaultSize": 200 }, "children": [
            { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [{ "id": 3, "type": "Stack", "props": { "grow": true }, "children": rows }] },
            { "id": 4, "type": "Slot", "props": { "name": "end" }, "children": [text(5, 6, format!("Hit {hit}"))] }] }] })
    })
}

/// As the desktop's split panes do, a pane taller than the frame scrolls: the wheel brings later rows up to click.
#[test]
fn a_split_pane_longer_than_its_frame_scrolls() {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let host = hosted(&mut app);
    let source = split_list();
    let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(500.0), px(300.0)));
    let mut window = app.open_window_with_options(
        gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            ..Default::default()
        },
        |_, cx| PageView::in_plugin(&host, &source, cx),
    );
    settle(&app, &mut window, shows("Hit -1"));
    window.simulate_event(gpui::ScrollEvent {
        position: point(px(60.0), px(150.0)),
        delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-2000.0))),
        modifiers: gpui::Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
        source: Default::default(),
    });
    app.run_until_parked();
    window.draw();
    window.simulate_click(point(px(60.0), px(280.0)), MouseButton::Left);
    thread::sleep(Duration::from_millis(100));
    app.run_until_parked();
    window.draw();
    settle(&app, &mut window, shows("Hit 39"));
}

/// A chat's scroll: 60 rows, the newest last, and once the page has heard from the app, 30 older ones above them.
/// `onReachStart` is there while there is anything older to add.
fn older_rows(heard: u32) -> Value {
    let loaded = heard > 0;
    let mut rows: Vec<Value> = (0..60).map(|i| text(100 + i, 1_000 + i, format!("Row {i}"))).collect();
    if loaded {
        let older = (0..30).map(|i| text(200 + i, 2_000 + i, format!("Older {i}")));
        rows.splice(0..0, older);
    }
    let props = if loaded { json!({ "follow": "end" }) } else { json!({ "follow": "end", "onReachStart": "1:onReachStart" }) };
    json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
        { "id": 1, "type": "Scroll", "props": props, "children": [{ "id": 2, "type": "Stack", "props": {}, "children": rows }] }] })
}

/// Scrolling to the top of a following `Scroll` asks the page for older items, and when they arrive above, the view
/// stays on what it showed: it doesn't jump to the top of the older items.
#[test]
fn a_following_scroll_asks_for_older_items_at_its_top_and_stays_on_what_it_showed() {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let host = hosted(&mut app);
    let source = counting(older_rows);
    let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(500.0), px(300.0)));
    let mut window = app.open_window_with_options(
        gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
        |_, cx| PageView::in_plugin(&host, &source, cx),
    );
    // It starts at its end, as a chat does.
    settle(&app, &mut window, |view| view.follow_scrolled(1).is_some_and(|(top, max)| max > 300.0 && top >= max - 24.0));
    window.simulate_event(gpui::ScrollEvent {
        position: point(px(60.0), px(150.0)),
        delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(100_000.0))),
        modifiers: gpui::Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
        source: Default::default(),
    });
    // The 30 older rows are at least 300 points, so a view left at the top would show them and one kept in place is
    // further down.
    settle(&app, &mut window, |view| view.text().contains("Older 0") && view.follow_scrolled(1).is_some_and(|(top, _)| top >= 300.0));
}

/// A chat's scroll as the conversation draws it: an empty first child, which leaves the gap above the first message.
fn older_rows_below_a_gap(heard: u32) -> Value {
    let mut tree = older_rows(heard);
    let rows = tree["children"][0]["children"][0]["children"].as_array_mut().unwrap();
    rows.insert(0, json!({ "id": 3, "type": "Stack", "props": {}, "children": [] }));
    tree["children"][0]["children"][0]["props"] = json!({ "gap": "s" });
    tree
}

/// The empty first child stays at the top as older items come in below it, so keeping the view on it kept it at the top
/// of the older items: Scrolling up to the top of a long chat showed the oldest loaded item and never asked again.
#[test]
fn an_empty_first_child_does_not_keep_the_view_at_the_top_when_older_items_arrive() {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let host = hosted(&mut app);
    let source = counting(older_rows_below_a_gap);
    let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(500.0), px(300.0)));
    let mut window = app.open_window_with_options(
        gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
        |_, cx| PageView::in_plugin(&host, &source, cx),
    );
    settle(&app, &mut window, |view| view.follow_scrolled(1).is_some_and(|(top, max)| max > 300.0 && top >= max - 24.0));
    window.simulate_event(gpui::ScrollEvent {
        position: point(px(60.0), px(150.0)),
        delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(100_000.0))),
        modifiers: gpui::Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
        source: Default::default(),
    });
    settle(&app, &mut window, |view| view.text().contains("Older 0") && view.follow_scrolled(1).is_some_and(|(top, _)| top >= 300.0));
}

/// A chat too long to send whole: 300 rows, of which the page sends 60, ending at the newest. `onReachStart` moves them 30
/// rows older and `onReachEnd` 30 newer, and each is there while there is more that way.
fn sliding_rows() -> String {
    let mut end = 300;
    fake::page("page", move |event| {
        match event {
            Some(("1:onReachStart", _)) => end -= 30,
            Some(("1:onReachEnd", _)) => end += 30,
            _ => {}
        }
        let rows: Vec<Value> = (end - 60..end).map(|i| text(100 + i, 1_000 + i, format!("Row {i}"))).collect();
        let mut props = json!({ "follow": "end" });
        if end > 60 {
            props["onReachStart"] = json!("1:onReachStart");
        }
        if end < 300 {
            props["onReachEnd"] = json!("1:onReachEnd");
        }
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Scroll", "props": props, "children": [{ "id": 2, "type": "Stack", "props": {}, "children": rows }] }] })
    })
}

/// A following `Scroll` over part of a long list moves along it both ways: at its top the page sends older rows and
/// drops the newest, at its end newer ones and drops the oldest, and each time the view stays on what it showed instead
/// of jumping to the end.
#[test]
fn a_following_scroll_moves_along_a_list_too_long_to_send_whole_and_stays_on_what_it_showed() {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let host = hosted(&mut app);
    let source = sliding_rows();
    let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(500.0), px(300.0)));
    let mut window = app.open_window_with_options(
        gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
        |_, cx| PageView::in_plugin(&host, &source, cx),
    );
    settle(&app, &mut window, |view| view.text().contains("Row 299") && view.follow_scrolled(1).is_some_and(|(top, max)| max > 300.0 && top >= max - 24.0));
    let scroll = |window: &mut View, by: f32| {
        window.simulate_event(gpui::ScrollEvent {
            position: point(px(60.0), px(150.0)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(by))),
            modifiers: gpui::Modifiers::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: Default::default(),
        })
    };
    // Up to the top: rows 210 to 269 come, and the 30 older rows are above the view, which stays where it was.
    scroll(&mut window, 100_000.0);
    settle(&app, &mut window, |view| {
        let text = view.text();
        text.contains("Row 210") && !text.contains("Row 299") && view.follow_scrolled(1).is_some_and(|(top, _)| top >= 300.0)
    });
    // Down to the end: rows 240 to 299 again, and the view stays on the rows it showed rather than follow to the newest.
    scroll(&mut window, -100_000.0);
    settle(&app, &mut window, |view| {
        let text = view.text();
        text.contains("Row 299") && !text.contains("Row 210") && view.follow_scrolled(1).is_some_and(|(top, max)| top < max - 200.0)
    });
    // It stays there, and only scrolling on to the end follows it again.
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
    assert!(window.read(|view, _| view.follow_scrolled(1).is_some_and(|(top, max)| top < max - 200.0)));
    scroll(&mut window, -100_000.0);
    settle(&app, &mut window, |view| view.follow_scrolled(1).is_some_and(|(top, max)| top >= max - 24.0));
}

/// A `Stack` with `fill` holding a following `Scroll` of 60 rows, over a line at the foot of the page, as a chat lays its
/// conversation over its message box.
fn filled_rows(fill: bool) -> String {
    fake::page("page", move |_| {
        let rows: Vec<Value> = (0..60).map(|i| text(100 + i, 1_000 + i, format!("Row {i}"))).collect();
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 3, "type": "Stack", "props": { "fill": fill }, "children": [
                { "id": 1, "type": "Scroll", "props": { "follow": "end" }, "children": [{ "id": 2, "type": "Stack", "props": {}, "children": rows }] }] },
            text(50, 51, "Foot".into())] })
    })
}

/// A `fill` stack is as tall as its page leaves it, so the scroll in it scrolls and what follows stays in view; one
/// without `fill` is as tall as the rows, which push the foot out.
#[test]
fn a_filling_stack_keeps_its_scroll_within_the_page() {
    for fill in [true, false] {
        let mut app = TestApp::new();
        app.background_executor().allow_parking();
        let host = hosted(&mut app);
        let source = filled_rows(fill);
        let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(500.0), px(300.0)));
        let mut window = app.open_window_with_options(
            gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
            |_, cx| PageView::in_plugin(&host, &source, cx),
        );
        settle(&app, &mut window, shows("Foot"));
        for _ in 0..3 {
            app.run_until_parked();
            window.draw();
        }
        let scrolls = window.read(|view, _| view.follow_scrolled(1).is_some_and(|(_, max)| max > 300.0));
        assert_eq!(scrolls, fill, "fill: {fill}");
    }
}

/// A page scrolling on its own (`Scroll` 1) over a list in a `Scroll` of 100 points at most (`Scroll` 10) of `rows` rows,
/// above 40 more rows.
fn list_in_a_page(rows: usize) -> String {
    fake::page("page", move |_| {
        let list: Vec<Value> = (0..rows).map(|i| text(100 + i, 1_000 + i, format!("Item {i}"))).collect();
        let after: Vec<Value> = (0..40).map(|i| text(300 + i, 2_000 + i, format!("After {i}"))).collect();
        let mut column = vec![json!({ "id": 10, "type": "Scroll", "props": { "maxHeight": 100 },
            "children": [{ "id": 11, "type": "Stack", "props": {}, "children": list }] })];
        column.extend(after);
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Scroll", "props": { "track": [0], "onTrack": "1:onTrack" },
              "children": [{ "id": 2, "type": "Stack", "props": {}, "children": column }] }] })
    })
}

/// A `Scroll` with a `maxHeight` is as tall as its rows while they fit and no taller than that past it, where it scrolls
/// inside itself. Over a page that scrolls too, the wheel moves the list while it can and the page when it can't.
#[test]
fn a_scroll_with_a_max_height_is_capped_and_scrolls_inside_itself_before_its_parent() {
    let open = |rows: usize| {
        let mut app = TestApp::new();
        app.background_executor().allow_parking();
        let host = hosted(&mut app);
        let source = list_in_a_page(rows);
        let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(500.0), px(400.0)));
        let window = app.open_window_with_options(
            gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
            |_, cx| PageView::in_plugin(&host, &source, cx),
        );
        (app, window)
    };
    // Three rows are shorter than 100 points: it is their height and has nothing to scroll.
    let (app, mut window) = open(3);
    settle(&app, &mut window, |view| view.text().contains("Item 2") && view.scrolled_view(10).is_some_and(|height| height > 0.0));
    let (height, max) = window.read(|view, _| (view.scrolled_view(10).unwrap(), view.follow_scrolled(10).unwrap().1));
    assert!(height < 99.0 && max == 0.0, "{height} {max}");
    // Sixty rows are capped at 100 points and scroll inside.
    let (app, mut window) = open(60);
    settle(&app, &mut window, |view| view.text().contains("Item 0") && view.scrolled_view(10).is_some_and(|height| height > 0.0));
    let state = |window: &mut View| window.read(|view, _| (view.scrolled_view(10).unwrap(), view.follow_scrolled(10).unwrap(), view.follow_scrolled(1).unwrap()));
    let (height, (_, inner_max), _) = state(&mut window);
    assert!((height - 100.0).abs() < 1.0 && inner_max > 300.0, "{height} {inner_max}");
    // The wheel over the list moves the list and not the page.
    window.simulate_scroll(point(px(60.0), px(40.0)), point(px(0.0), px(-50.0)));
    window.draw();
    let (_, (inner_top, _), (page_top, _)) = state(&mut window);
    assert!(inner_top > 0.0 && page_top == 0.0, "{inner_top} {page_top}");
    // Down to its end it still moves only the list.
    window.simulate_scroll(point(px(60.0), px(40.0)), point(px(0.0), px(-100_000.0)));
    window.draw();
    let (_, (inner_top, inner_max), (page_top, _)) = state(&mut window);
    assert!(inner_top == inner_max && page_top == 0.0, "{inner_top} {inner_max} {page_top}");
    // At its end the next step goes to the page.
    window.simulate_scroll(point(px(60.0), px(40.0)), point(px(0.0), px(-50.0)));
    window.draw();
    let (_, (inner_top, inner_max), (page_top, _)) = state(&mut window);
    assert!(inner_top == inner_max && page_top > 0.0, "{inner_top} {inner_max} {page_top}");
    // Beside the list the wheel moves the page alone.
    window.simulate_scroll(point(px(60.0), px(300.0)), point(px(0.0), px(100_000.0)));
    window.draw();
    let (_, (inner_top, inner_max), (page_top, _)) = state(&mut window);
    assert!(inner_top == inner_max && page_top == 0.0, "{inner_top} {inner_max} {page_top}");
}

/// A scrolling card (the session panel) over rows and, at its foot, a list that scrolls inside itself.
fn panel_with_a_list(rows: usize) -> String {
    fake::page("page", move |_| {
        let above: Vec<Value> = (0..30).map(|i| text(300 + i, 2_000 + i, format!("Mentioned {i}"))).collect();
        let list: Vec<Value> = (0..rows).map(|i| text(100 + i, 1_000 + i, format!("Subagent {i}"))).collect();
        let mut column = above;
        column.push(json!({ "id": 10, "type": "Scroll", "props": { "maxHeight": 100 },
            "children": [{ "id": 11, "type": "Stack", "props": {}, "children": list }] }));
        column.push(text(900, 9_000, "Last row".to_owned()));
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Card", "props": { "scroll": true, "raised": true },
              "children": [{ "id": 2, "type": "Stack", "props": {}, "children": column }] }] })
    })
}

/// The wheel over a list inside a scrolling card never leaves the card short of its end: where the list can't move that
/// way (it has nothing to scroll, or it is at that end) the card takes the step.
#[test]
fn the_wheel_over_a_list_in_a_scrolling_card_reaches_the_cards_end() {
    for rows in [3, 60] {
        let mut app = TestApp::new();
        app.background_executor().allow_parking();
        let host = hosted(&mut app);
        let source = panel_with_a_list(rows);
        let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(500.0), px(400.0)));
        let mut window = app.open_window_with_options(
            gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
            |_, cx| PageView::in_plugin(&host, &source, cx),
        );
        settle(&app, &mut window, |view| view.text().contains("Last row") && view.scrolled_view(10).is_some_and(|height| height > 0.0));
        let card = |window: &mut View| window.read(|view, _| view.follow_scrolled(1).unwrap());
        // The pointer by the top scrolls the card until the list is in view at its foot.
        window.simulate_scroll(point(px(60.0), px(40.0)), point(px(0.0), px(-300.0)));
        window.draw();
        // Then the pointer over the list, in steps as a wheel sends them: a list with nothing to scroll took them before.
        for _ in 0..200 {
            window.simulate_scroll(point(px(60.0), px(380.0)), point(px(0.0), px(-30.0)));
            window.draw();
        }
        let (top, max) = card(&mut window);
        assert!(max > 0.0 && top == max, "rows {rows}: the card is at {top} of {max}");
    }
}

/// A column of 60 rows in a plain `Scroll` that is asked to scroll to row 40 and to track rows 10, 20, 30 and 40, over a
/// line that says what `onTrack` last said.
fn aimed_rows() -> String {
    let mut said = "nothing".to_owned();
    fake::page("page", move |event| {
        if let Some(("2:onTrack", payload)) = event {
            said = payload["at"].to_string();
        }
        let rows: Vec<Value> = (0..60).map(|i| text(100 + i, 1_000 + i, format!("Row {i}"))).collect();
        let props = json!({ "scrollTo": { "index": 40, "token": 1 }, "track": [10, 20, 30, 40], "onTrack": "2:onTrack" });
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            text(50, 51, format!("Tracked {said}.")),
            { "id": 2, "type": "Scroll", "props": props, "children": [{ "id": 3, "type": "Stack", "props": {}, "children": rows }] }] })
    })
}

/// A `Scroll` told to scroll to a child puts it at the top of the view once, and says which tracked child that is.
#[test]
fn a_scroll_goes_to_the_child_it_is_told_to_and_says_which_tracked_child_it_is_at() {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let host = hosted(&mut app);
    let source = aimed_rows();
    let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(500.0), px(300.0)));
    let mut window = app.open_window_with_options(
        gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
        |_, cx| PageView::in_plugin(&host, &source, cx),
    );
    // Row 40 is at the top, so the last tracked row at or above the top is the fourth, and the view is well down the column.
    settle(&app, &mut window, |view| view.text().contains("Tracked 3.") && view.follow_scrolled(2).is_some_and(|(top, max)| top > 300.0 && top <= max));
    // It stays there: the same token is not acted on again.
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
    assert!(window.read(|view, _| view.follow_scrolled(2).is_some_and(|(top, _)| top > 300.0) && view.text().contains("Tracked 3.")));
    // Scrolled back to the top, the view is above every tracked row.
    window.simulate_event(gpui::ScrollEvent {
        position: point(px(60.0), px(150.0)),
        delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(100_000.0))),
        modifiers: gpui::Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
        source: Default::default(),
    });
    settle(&app, &mut window, |view| view.text().contains("Tracked null."));
}

/// The rows of `aimed_rows`, tracking one near the end that a scroll to the end shows below the top of the view.
fn end_rows() -> String {
    let mut said = "nothing".to_owned();
    fake::page("page", move |event| {
        if let Some(("2:onTrack", payload)) = event {
            said = payload["at"].to_string();
        }
        let rows: Vec<Value> = (0..60).map(|i| text(100 + i, 1_000 + i, format!("Row {i}"))).collect();
        let props = json!({ "track": [10, 20, 57], "onTrack": "2:onTrack" });
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            text(50, 51, format!("Tracked {said}.")),
            { "id": 2, "type": "Scroll", "props": props, "children": [{ "id": 3, "type": "Stack", "props": {}, "children": rows }] }] })
    })
}

/// Scrolled to its end, a `Scroll` is at its last tracked child, though that child's top never reaches the view's top.
#[test]
fn at_the_end_of_a_scroll_its_last_tracked_child_in_view_is_the_one_it_is_at() {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let host = hosted(&mut app);
    let source = end_rows();
    let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(500.0), px(300.0)));
    let mut window = app.open_window_with_options(
        gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
        |_, cx| PageView::in_plugin(&host, &source, cx),
    );
    settle(&app, &mut window, |view| view.text().contains("Tracked null."));
    window.simulate_event(gpui::ScrollEvent {
        position: point(px(60.0), px(150.0)),
        delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-100_000.0))),
        modifiers: gpui::Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
        source: Default::default(),
    });
    settle(&app, &mut window, |view| view.text().contains("Tracked 2."));
}

/// 60 rows in a `Scroll` that says, with `onFollow`, whether it is at its end, over a line that shows what it last said.
fn followed_rows() -> String {
    let mut said = "nothing".to_owned();
    fake::page("page", move |event| {
        if let Some(("2:onFollow", payload)) = event {
            said = payload["following"].to_string();
        }
        let rows: Vec<Value> = (0..60).map(|i| text(100 + i, 1_000 + i, format!("Row {i}"))).collect();
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            text(50, 51, format!("Following {said}.")),
            { "id": 2, "type": "Scroll", "props": { "onFollow": "2:onFollow" }, "children": [{ "id": 3, "type": "Stack", "props": {}, "children": rows }] }] })
    })
}

/// A `Scroll` with `onFollow` tells the page when its view leaves the end and when it comes back to it.
#[test]
fn a_scroll_says_when_it_leaves_its_end_and_when_it_is_back() {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let host = hosted(&mut app);
    let source = followed_rows();
    let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(500.0), px(300.0)));
    let mut window = app.open_window_with_options(
        gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
        |_, cx| PageView::in_plugin(&host, &source, cx),
    );
    // At the top of a long column it is away from the end.
    settle(&app, &mut window, |view| view.text().contains("Following false."));
    let scroll = |window: &mut View, y: f32| {
        window.simulate_event(gpui::ScrollEvent {
            position: point(px(60.0), px(150.0)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(y))),
            modifiers: gpui::Modifiers::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: Default::default(),
        });
    };
    scroll(&mut window, -100_000.0);
    settle(&app, &mut window, |view| view.text().contains("Following true."));
    scroll(&mut window, 200.0);
    settle(&app, &mut window, |view| view.text().contains("Following false."));
}

/// A chat's shape: a main pane and a pane on the right that folds away below 600 points, or stays when pinned.
fn side_split(pinned: bool) -> String {
    fake::page("page", move |_| {
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split",
            "props": { "defaultSize": 200, "side": "end", "collapseBelow": 600, "pinned": pinned }, "children": [
            { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [text(3, 4, "Main".into())] },
            { "id": 5, "type": "Slot", "props": { "name": "end" }, "children": [text(6, 7, "Side".into())] }] }] })
    })
}

/// A chat's floating panel: the split with `float`, which tells the page when it is narrower than 600 points and, while
/// the page gives it an `onClose`, hears Escape in the panel.
fn float_split(with_close: bool) -> String {
    let (mut narrow, mut closed) = ("unknown".to_owned(), 0);
    fake::page("page", move |event| {
        match event {
            Some(("5:narrow", payload)) => narrow = payload["narrow"].to_string(),
            Some(("5:close", _)) => closed += 1,
            _ => {}
        }
        let mut props = json!({ "defaultSize": 200, "side": "end", "float": true, "collapseBelow": 600, "onNarrow": "5:narrow" });
        if with_close && closed == 0 {
            props["onClose"] = json!("5:close");
        }
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split",
            "props": props, "children": [
            { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [text(3, 4, format!("Main, narrow {narrow}, closed {closed}."))] },
            { "id": 6, "type": "Slot", "props": { "name": "end" }, "children": [text(7, 8, "Side".into())] }] }] })
    })
}

/// A floating split keeps its pane at any width, takes no width from the main pane, and tells the page which side of
/// `collapseBelow` it is on.
#[test]
fn a_floating_split_reports_its_width_and_keeps_its_pane() {
    for (width, narrow) in [(500.0, "narrow true,"), (900.0, "narrow false,")] {
        let mut app = TestApp::new();
        app.background_executor().allow_parking();
        let host = hosted(&mut app);
        let source = float_split(false);
        let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(width), px(300.0)));
        let mut window = app.open_window_with_options(
            gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
            |_, cx| PageView::in_plugin(&host, &source, cx),
        );
        settle(&app, &mut window, shows(narrow));
        assert!(window.read(|view, _| view.text().contains("Side")));
    }
}

/// A floating split with `insetBelow` sets its main pane in where it is at least that wide, and tells the page; narrower,
/// the pane floats over. With `insetColumn` it sets in only as far as keeps a centred column that wide clear of the pane,
/// and not at all where the column already clears it. The chat's side panel covered the end of its lines in a 1000 point
/// tab, and then moved the whole chat aside in a tab that had room for it centred.
#[test]
fn a_floating_split_sets_its_main_pane_in_only_as_far_as_its_column_needs() {
    let source = |column: Option<f32>| {
        let mut heard = String::new();
        fake::page("page", move |event| {
            if let Some(("5:narrow", payload)) = event {
                heard = payload["inset"].to_string();
            }
            let mut props = json!({ "defaultSize": 200, "side": "end", "float": true, "collapseBelow": 1200, "insetBelow": 600, "onNarrow": "5:narrow" });
            if let Some(column) = column {
                props["insetColumn"] = json!(column);
            }
            json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split", "props": props,
                "children": [
                { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [
                    { "id": 9, "type": "Stack", "props": { "fill": true }, "children": [text(3, 4, format!("Main, inset {heard}."))] }] },
                { "id": 6, "type": "Slot", "props": { "name": "end" }, "children": [text(7, 8, "Side".into())] }] }] })
        })
    };
    // Width, column, whether it is set in, and by how far: the pane's 200 points, or as far as a 300 point column needs
    // (300 + 2 * 200 - 640 = 60, in 8 point steps), or nothing where the column clears the pane (300 + 400 <= 800).
    for (width, column, said, by) in [
        (800.0, None, "Main, inset true.", 200.0),
        (500.0, None, "Main, inset false.", 0.0),
        (640.0, Some(300.0), "Main, inset true.", 64.0),
        (800.0, Some(300.0), "Main, inset true.", 0.0),
    ] {
        let mut app = TestApp::new();
        app.background_executor().allow_parking();
        let host = hosted(&mut app);
        let source = source(column);
        let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(width), px(300.0)));
        let mut window = app.open_window_with_options(
            gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
            |_, cx| PageView::in_plugin(&host, &source, cx),
        );
        settle(&app, &mut window, shows(said));
        assert_eq!(window.read(|view, _| view.split_inset(1)), Some(by), "{width} wide, column {column:?}");
        assert!(window.read(|view, _| view.text().contains("Side")), "the pane stays at {width}");
    }
}

/// A docked column's page with a centred column `column` wide in its start, and `Side` in the column unless `empty`.
fn inset_dock(column: Option<f32>, least: Option<f32>, empty: bool) -> String {
    fake::page("page", move |_| {
        let mut props = json!({ "defaultSize": 200, "side": "end", "dock": true, "collapseBelow": 300, "onResize": "1:resize" });
        if let Some(column) = column {
            props["insetColumn"] = json!(column);
        }
        if let Some(least) = least {
            props["insetLeast"] = json!(least);
        }
        let end = if empty { vec![] } else { vec![text(7, 8, "Side".into())] };
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split", "props": props,
            "children": [
            { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [
                { "id": 9, "type": "Stack", "props": { "maxWidth": 300 }, "children": [text(3, 4, "Column".into())] }] },
            { "id": 6, "type": "Slot", "props": { "name": "end" }, "children": end }] }] })
    })
}

fn open_at(source: &str, width: f32) -> (TestApp, View) {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let host = hosted(&mut app);
    let source = source.to_owned();
    let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(width), px(300.0)));
    let window = app.open_window_with_options(
        gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
        |_, cx| PageView::in_plugin(&host, &source, cx),
    );
    (app, window)
}

/// Where a docked column's start puts its centred column.
fn column_x(source: &str, width: f32) -> f32 {
    let (app, mut window) = open_at(source, width);
    settle(&app, &mut window, shows("Column"));
    for _ in 0..4 {
        app.run_until_parked();
        window.draw();
    }
    f32::from(window.read(|view, _| view.text_bounds("Column")).expect("the column is drawn").origin.x)
}

/// A docked split with `insetColumn` keeps start's centred column where it is without the pane while it fits beside it. Where
/// it doesn't it keeps the column's left edge and narrows it as far as `insetLeast`, and only then moves it left, in 8 point
/// 2 point steps (down). Without `insetLeast` it moves as far as it needs, which is how the chat moved with its pane before. The chat
/// jumped to the left when its pane opened, as start was centred in what the pane left.
#[test]
fn a_docked_split_keeps_its_centred_column_where_it_was_while_it_fits() {
    // The column is 300 wide, the pane 200. (width, least, expected x of the column)
    for (width, least, x) in [
        // Clears the pane: centred in the whole width.
        (1000.0, None, 350.0),
        (700.0, None, 200.0),
        // No `insetLeast`: moves as far as needed (640 - 200 - 300 = 140).
        (640.0, None, 140.0),
        (500.0, None, 0.0),
        // Narrows first: the left edge stays at (640 - 300) / 2 = 170 and 500 -> 100, and where the room is under the
        // least it moves left to keep it (460: 260 - 200 = 60).
        (640.0, Some(200.0), 170.0),
        (500.0, Some(200.0), 100.0),
        (460.0, Some(200.0), 60.0),
    ] {
        let beside = column_x(&inset_dock(Some(300.0), least, false), width);
        assert_eq!(beside, x, "{width} wide, least {least:?}, with the pane");
        if width >= 700.0 {
            assert_eq!(beside, column_x(&inset_dock(Some(300.0), least, true), width), "{width} wide: the same place as without the pane");
            assert_eq!(column_x(&inset_dock(None, None, false), width), (width - 200.0 - 300.0) / 2.0, "{width} wide without insetColumn centres in what the pane leaves");
        }
    }
}

/// The docked split's step draws only this view, and only when the 8 point step changes: a window a few points wider that
/// keeps the step draws the page no more.
#[test]
fn a_docked_splits_column_draws_the_page_only_when_its_step_changes() {
    // The page sits in a cached piece, as in the workspace, which draws it once for a new size whatever it holds: the cost
    // of a resize is read against the same split without `insetColumn`. 640 -> 641 keeps the step of 140 (the room less
    // the column, 140 and 141 to a step of 2), 640 -> 644 changes it to 144.
    let costs = |column: Option<f32>, empty: bool| {
        let mut app = TestApp::new();
        app.background_executor().allow_parking();
        let host = hosted(&mut app);
        let source = inset_dock(column, None, empty);
        let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(640.0), px(300.0)));
        let mut window = app.open_window_with_options(
            gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
            |_, cx| DockTab(gpui::AppContext::new(cx, |cx| PageView::in_plugin(&host, &source, cx))),
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        while !window.read(|tab, cx| tab.0.read(cx).text()).contains("Column") {
            assert!(Instant::now() < deadline, "the page never showed");
            app.run_until_parked();
            window.draw();
            thread::sleep(Duration::from_millis(5));
        }
        for _ in 0..4 {
            app.run_until_parked();
            window.draw();
        }
        let renders = |window: &TestAppWindow<DockTab>| window.read(|tab, cx| tab.0.read(cx).renders());
        let resize = |window: &mut TestAppWindow<DockTab>, width: f32| {
            let before = renders(window);
            window.simulate_resize(gpui::size(px(width), px(300.0)));
            window.update(|_, window, cx| window.bounds_changed(cx));
            for _ in 0..3 {
                app.run_until_parked();
                window.draw();
            }
            renders(window) - before
        };
        let same = resize(&mut window, 641.0);
        let changed = resize(&mut window, 644.0);
        (same, changed, window.read(|tab, cx| tab.0.read(cx).split_inset(1)))
    };
    let (plain_same, plain_changed, _) = costs(None, false);
    let (same, changed, step) = costs(Some(300.0), false);
    // With nothing in the pane its column isn't drawn, so no step is kept and a resize costs what it does without one.
    let (shut_same, shut_changed, shut_step) = costs(Some(300.0), true);
    eprintln!("[measure] page renders for a resize that keeps the step: {same} (without insetColumn {plain_same}), that changes it: {changed} ({plain_changed})");
    assert_eq!(step, Some(144.0), "the step follows the width");
    assert_eq!(same, plain_same, "a width that keeps the step draws the page again");
    assert_eq!(changed, plain_changed + 1, "a new step draws the page once");
    assert_eq!((shut_same, shut_changed, shut_step), (plain_same, plain_changed, None), "a closed pane's steps draw nothing");
}

/// How long a click that swaps a long conversation for another window of it, scrolled to its first message, takes to
/// draw: as a click on a far prompt on Claude chat's rail does. Run with `--ignored --nocapture`.
#[test]
#[ignore]
fn measure_a_jump_to_a_far_window_of_a_long_conversation() {
    let source = counting(|heard| {
        // 600 messages of a few lines, about 1,800 nodes, as the chat's window holds.
        let base = if heard == 0 { 1_000 } else { 100_000 };
        let items: Vec<Value> = (0..600)
            .map(|i| {
                let id = base + 3 * i;
                json!({ "id": id, "type": "Stack", "children": [text(id + 1, id + 2, format!("Message {} of window {heard}. {}", i, "Some words of a reply that wraps over a line or two. ".repeat(4)))] })
            })
            .collect();
        let mut scroll = json!({ "id": 2, "type": "Scroll", "props": { "follow": "end" }, "children": items });
        if heard > 0 {
            scroll["props"]["scrollTo"] = json!({ "index": 0, "token": heard });
        }
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Button", "props": { "onClick": "1:onClick" }, "children": [text_node(9, "Jump")] }, scroll] })
    });
    let (app, mut window) = open(source);
    settle(&app, &mut window, shows("window 0."));
    let clicked = Instant::now();
    window.simulate_click(point(px(30.0), px(16.0)), MouseButton::Left);
    settle(&app, &mut window, shows("window 1."));
    let drawn = clicked.elapsed();
    let frames = Instant::now();
    window.draw();
    window.draw();
    eprintln!("[measure] click to the new window drawn: {drawn:?}; two frames after: {:?}", frames.elapsed());
}

/// An expandable text has More only while it is cut short, as Claude chat's queued messages: "skill" fit its line and still
/// had More after it, because the page guessed from its length.
#[test]
fn only_a_text_cut_short_offers_more() {
    let line = |id: usize, said: &str| json!({ "id": id, "type": "Row", "children": [
        { "id": id + 1, "type": "Text", "props": { "truncate": true, "expandable": true, "grow": true }, "children": [text_node(id + 2, said)] }] });
    let source = fake::page("page", move |_| {
        json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Stack", "children": [
            line(10, "skill"),
            line(20, &"i thought that this is given when you're doing a figma design diff ".repeat(4))] }] })
    });
    let (app, mut window) = open_narrow(source, 500.0);
    settle(&app, &mut window, shows("skill"));
    window.draw();
    window.draw();
    assert_eq!(window.read(|view, _| (view.text_cut(11), view.text_cut(21))), ((Some(false), false), (Some(true), false)));
    // More sits at the long line's right end, under the short one, inside the page's padding: it opens the text, and Less closes it.
    click(&mut window, (440.0, 48.0));
    window.draw();
    assert_eq!(window.read(|view, _| view.text_cut(21)), (Some(true), true));
}

/// A pasted log of 300 lines queued over Claude chat's message box ran down the page: GPUI breaks a line at each newline
/// even in a text that doesn't wrap. Cut short it is one line, and opened it scrolls in a box of its own, so what comes
/// after it stays on the page.
#[test]
fn a_cut_text_of_many_lines_is_one_line_and_opened_scrolls_inside_its_box() {
    let paste = (1..=300).map(|n| format!("pasted line {n}")).collect::<Vec<_>>().join("\n");
    let source = fake::page("page", {
        let mut pressed = "none";
        move |event| {
            if event.is_some() {
                pressed = "after";
            }
            json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Stack", "children": [
                { "id": 10, "type": "Row", "children": [
                    { "id": 11, "type": "Text", "props": { "truncate": true, "expandable": true, "grow": true }, "children": [text_node(12, &paste)] }] },
                { "id": 20, "type": "Button", "props": { "onClick": "20:onClick" }, "children": [text_node(21, &format!("After {pressed}"))] }] }] })
        }
    });
    let (app, mut window) = open_narrow(source, 500.0);
    settle(&app, &mut window, shows("After none"));
    window.draw();
    window.draw();
    // Where a click reaches the button after the text, from the top down.
    let button_at = |app: &TestApp, window: &mut View| {
        (40..390).step_by(6).find(|y| {
            click(window, (60.0, *y as f32));
            nothing_happens(app);
            window.draw();
            window.read(|view, _| view.text().contains("After after"))
        })
    };
    let collapsed = button_at(&app, &mut window).expect("the button after the cut text can be pressed");
    assert!(collapsed < 110, "the button after the cut text is {collapsed} points down");
}

/// Opened, the same paste stays in a box of its own height, so the button after it is still on the page.
#[test]
fn an_opened_text_of_many_lines_leaves_what_follows_it_on_the_page() {
    let paste = (1..=300).map(|n| format!("pasted line {n}")).collect::<Vec<_>>().join("\n");
    let source = fake::page("page", {
        let mut pressed = "none";
        move |event| {
            if event.is_some() {
                pressed = "after";
            }
            json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Stack", "children": [
                { "id": 10, "type": "Row", "children": [
                    { "id": 11, "type": "Text", "props": { "truncate": true, "expandable": true, "grow": true }, "children": [text_node(12, &paste)] }] },
                { "id": 20, "type": "Button", "props": { "onClick": "20:onClick" }, "children": [text_node(21, &format!("After {pressed}"))] }] }] })
        }
    });
    let (app, mut window) = open_narrow(source, 500.0);
    settle(&app, &mut window, shows("After none"));
    window.draw();
    window.draw();
    assert!(window.update(|view, _, cx| view.press_more(cx)));
    window.draw();
    window.draw();
    assert_eq!(window.read(|view, _| view.text_cut(11)), (Some(true), true));
    let reached = (40..390).step_by(6).any(|y| {
        click(&mut window, (60.0, y as f32));
        nothing_happens(&app);
        window.draw();
        window.read(|view, _| view.text().contains("After after"))
    });
    assert!(reached, "the button after the opened text is off the page");
}

/// A floating pane taller than its page scrolls under the pointer, and its last row can then be pressed: the chat's side
/// panel with a mod's long Feedback pane wouldn't scroll at all.
#[test]
fn a_floating_pane_taller_than_its_page_scrolls() {
    let source = fake::page("page", {
        let mut pressed = "none".to_owned();
        move |event| {
            if let Some((handler, _)) = event {
                pressed = handler.trim_end_matches(":onClick").to_owned();
            }
            let rows: Vec<Value> = (0..40)
                .map(|i| json!({ "id": 100 + 2 * i, "type": "Button", "props": { "onClick": format!("{}:onClick", 100 + 2 * i) },
                    "children": [text_node(101 + 2 * i, &format!("Row {i}"))] }))
                .collect();
            json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split",
                "props": { "defaultSize": 240, "side": "end", "float": true }, "children": [
                { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [text(3, 4, format!("Pressed {pressed}."))] },
                { "id": 5, "type": "Slot", "props": { "name": "end" }, "children": [{ "id": 6, "type": "Stack", "children": rows }] }] }] })
        }
    });
    let (app, mut window) = open_narrow(source, 900.0);
    settle(&app, &mut window, shows("Pressed none."));
    window.simulate_scroll(point(px(780.0), px(200.0)), point(px(0.0), px(-10_000.0)));
    window.draw();
    // The last row's button, the 40th, is id 178.
    assert!(pressed_at(&app, &mut window, (780.0, 370.0), "Pressed 178."), "{}", window.read(|view, _| view.text()));
}

/// A floating pane says where it is (`ui::cover`), so a web view the window draws over the page gives way there: the chat's
/// where-it-works card was cut off where the browser beside the chat began.
#[test]
fn a_floating_pane_tells_the_window_where_it_lies_for_the_web_views_under_it() {
    let source = fake::page("page", |_| {
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split",
            "props": { "defaultSize": 240, "side": "end", "float": true }, "children": [
            { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [text(3, 4, "Start.".into())] },
            { "id": 5, "type": "Slot", "props": { "name": "end" }, "children": [{ "id": 6, "type": "Card", "children": [text(7, 8, "Folder".into())] }] }] }] })
    });
    let (app, mut window) = open_narrow(source, 900.0);
    window.update(|view, _, cx| view.draw_layers_for_shots(cx));
    settle(&app, &mut window, shows("Folder"));
    let id = window.update(|_, window, _| window.window_handle().window_id());
    let over = crate::ui::slots::blocking_covers(id);
    assert!(over.iter().any(|at| at.contains(&point(px(780.0), px(30.0)))), "the pane's card is not in the covers: {over:?}");
}

/// A floating pane whose card scrolls (`scroll: true`) keeps the card inside the page, its foot and border drawn, and the
/// card scrolls what it holds: the chat's session panel ran past the page and was cut off at its foot.
#[test]
fn a_card_that_scrolls_in_a_floating_pane_stays_inside_the_page_and_scrolls_inside() {
    let source = fake::page("page", {
        let mut pressed = "none".to_owned();
        move |event| {
            if let Some((handler, _)) = event {
                pressed = handler.trim_end_matches(":onClick").to_owned();
            }
            let rows: Vec<Value> = (0..40)
                .map(|i| json!({ "id": 100 + 2 * i, "type": "Button", "props": { "onClick": format!("{}:onClick", 100 + 2 * i) },
                    "children": [text_node(101 + 2 * i, &format!("Row {i}"))] }))
                .collect();
            json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split",
                "props": { "defaultSize": 240, "side": "end", "float": true }, "children": [
                { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [text(3, 4, format!("Pressed {pressed}."))] },
                { "id": 5, "type": "Slot", "props": { "name": "end" }, "children": [{ "id": 6, "type": "Card", "props": { "scroll": true },
                    "children": [{ "id": 7, "type": "Stack", "children": rows }] }] }] }] })
        }
    });
    let (app, mut window) = open_narrow(source, 900.0);
    settle(&app, &mut window, shows("Pressed none."));
    // The card ends inside the window, its foot and border drawn: it shrank to the room it had.
    window.draw();
    let page = window.update(|_, window, _| window.viewport_size());
    let card = crate::ui::spot_at("page-card-6").expect("the card is drawn");
    assert!(card.bottom() <= page.height, "{card:?} in {page:?}");
    // And it scrolls what it holds, so its last row can be pressed.
    window.simulate_scroll(point(px(780.0), px(200.0)), point(px(0.0), px(-10_000.0)));
    window.draw();
    assert!(pressed_at(&app, &mut window, (780.0, 370.0), "Pressed 178."), "{}", window.read(|view, _| view.text()));
}

/// A docked column whose card scrolls, in a `fill` bar, keeps the card inside the page and scrolls what it holds: the chat's
/// Changes pane sat in a bar that never shrinks, so its card ran past the window's foot and nothing scrolled.
#[test]
fn a_card_that_scrolls_in_a_docked_column_stays_inside_the_page_and_scrolls_inside() {
    let source = fake::page("page", {
        let mut pressed = "none".to_owned();
        move |event| {
            if let Some((handler, _)) = event {
                pressed = handler.trim_end_matches(":onClick").to_owned();
            }
            let rows: Vec<Value> = (0..40)
                .map(|i| json!({ "id": 100 + 2 * i, "type": "Button", "props": { "onClick": format!("{}:onClick", 100 + 2 * i) },
                    "children": [text_node(101 + 2 * i, &format!("Row {i}"))] }))
                .collect();
            json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split",
                "props": { "defaultSize": 240, "side": "end", "dock": true, "hairline": false }, "children": [
                { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [text(3, 4, format!("Pressed {pressed}."))] },
                { "id": 5, "type": "Slot", "props": { "name": "end" }, "children": [{ "id": 8, "type": "Bar", "props": { "edge": "none", "fill": true },
                    "children": [{ "id": 6, "type": "Card", "props": { "variant": "raised", "scroll": true },
                    "children": [{ "id": 7, "type": "Stack", "children": rows }] }] }] }] }] })
        }
    });
    let (app, mut window) = open_narrow(source, 900.0);
    settle(&app, &mut window, shows("Pressed none."));
    window.draw();
    let page = window.update(|_, window, _| window.viewport_size());
    let card = crate::ui::spot_at("page-card-6").expect("the card is drawn");
    assert!(card.bottom() <= page.height, "{card:?} in {page:?}");
    window.simulate_scroll(point(px(780.0), px(200.0)), point(px(0.0), px(-10_000.0)));
    window.draw();
    assert!(pressed_at(&app, &mut window, (780.0, 370.0), "Pressed 178."), "{}", window.read(|view, _| view.text()));
}

/// Pills under a floating pane's card float on their own: the pane's dark backdrop ends with the card, and the pills,
/// each on its own base, sit below it. One backdrop under both showed as a box behind the pills.
#[test]
fn pills_under_a_floating_card_sit_outside_its_backdrop() {
    let source = fake::page("page", |_| {
        let pill = |id: usize, label: &str| json!({ "id": id, "type": "Card", "props": { "variant": "pill" }, "children": [text_node(id + 1, label)] });
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split",
            "props": { "defaultSize": 240, "side": "end", "float": true }, "children": [
            { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [text(3, 4, "Chat".into())] },
            { "id": 5, "type": "Slot", "props": { "name": "end" }, "children": [
                { "id": 6, "type": "Card", "props": { "variant": "raised" }, "children": [text_node(7, "Session")] },
                { "id": 8, "type": "Row", "props": { "wrap": true }, "children": [pill(10, "Context 20%"), pill(12, "Week 86%")] }] }] }] })
    });
    let (app, mut window) = open_narrow(source, 900.0);
    settle(&app, &mut window, shows("Week 86%"));
    window.draw();
    let under = crate::ui::spot_at("page-split-float-under-1").expect("the backdrop is drawn");
    let pill = crate::ui::spot_at("page-pill-10").expect("the pill is drawn");
    assert!(pill.top() >= under.bottom(), "the pill is below the backdrop: {pill:?} {under:?}");
}

/// A stack with `floatTop` sits over the top of a scroll area beside it and takes no room of its own: the scroll starts
/// where it does, so what scrolls runs under it. The chat's usage pills under its panel took a strip of their own in a
/// small window, which nothing scrolled under.
#[test]
fn a_stack_that_floats_at_the_top_sits_over_the_scroll_beside_it() {
    let source = fake::page("page", |_| {
        let pill = |id: usize, label: &str| json!({ "id": id, "type": "Card", "props": { "variant": "pill" }, "children": [text_node(id + 1, label)] });
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Stack", "props": { "fill": true }, "children": [
            { "id": 2, "type": "Scroll", "children": [{ "id": 3, "type": "Stack", "children": [pill(20, "First message")] }] },
            { "id": 4, "type": "Stack", "props": { "floatTop": true }, "children": [pill(10, "Context 20%")] }] }] })
    });
    let (app, mut window) = open_narrow(source, 900.0);
    settle(&app, &mut window, shows("Context 20%"));
    window.draw();
    let floating = crate::ui::spot_at("page-pill-10").expect("the floating pill is drawn");
    let first = crate::ui::spot_at("page-pill-20").expect("the scroll's pill is drawn");
    assert_eq!((floating.top(), floating.left()), (first.top(), first.left()), "over the scroll's first row: {floating:?} {first:?}");
}

/// A floating pane with `onClose` has the keyboard, and Escape in it sends `onClose`.
#[test]
fn escape_in_a_floating_pane_sends_its_on_close() {
    let (app, mut window) = open(float_split(true));
    settle(&app, &mut window, shows("Side"));
    window.draw();
    key(&mut window, "escape");
    settle(&app, &mut window, shows("closed 1."));
}

/// A header with a button that opens and closes a floating pane, over a split whose pane shows while it is open, with how
/// often the pane heard `onClose` and the button a click.
fn float_under_header() -> String {
    let (mut open, mut closed, mut toggled) = (true, 0, 0);
    fake::page("page", move |event| {
        match event {
            Some(("3:onClick", _)) => (open, toggled) = (!open, toggled + 1),
            Some(("5:close", _)) => (open, closed) = (false, closed + 1),
            _ => {}
        }
        let mut props = json!({ "defaultSize": 200, "side": "end", "float": true });
        if open {
            props["onClose"] = json!("5:close");
        }
        let side: Vec<Value> = open.then(|| text(7, 8, "Side".into())).into_iter().collect();
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Stack", "props": { "fill": true }, "children": [
            { "id": 9, "type": "Row", "children": [
                { "id": 3, "type": "Button", "props": { "onClick": "3:onClick" }, "children": [text_node(4, "Toggle")] },
                text(10, 11, "Header words".into())] },
            { "id": 5, "type": "Split", "props": props, "children": [
                { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [text(12, 13, format!("Main, closed {closed}, toggled {toggled}."))] },
                { "id": 6, "type": "Slot", "props": { "name": "end" }, "children": side }] }] }] })
    })
}

/// A press at the header's words, or `before` points left of where they start.
fn press_header(app: &TestApp, window: &mut View, before: f32) {
    let line = window.read(|view, _| view.line_bounds("Header words")).expect("the header is drawn");
    let x = if before > 0.0 { f32::from(line.left()) - before } else { f32::from(line.center().x) };
    click(window, (x, f32::from(line.center().y)));
    app.run_until_parked();
}

/// A press beside a floating pane's split, on the header over it, sends the pane's `onClose`: only a press on the split
/// did, so a card under a chat's header stayed open as its header was clicked.
#[test]
fn a_press_on_the_header_over_a_floating_pane_sends_its_on_close() {
    let (app, mut window) = open(float_under_header());
    settle(&app, &mut window, shows("Side"));
    press_header(&app, &mut window, 0.0);
    settle(&app, &mut window, shows("closed 1, toggled 0."));
    assert!(!window.read(|view, _| view.text().contains("Side")), "the pane closed");
}

/// The header's button that opens the pane closes it with its own click: its press doesn't close it first, which had the
/// click open it again.
#[test]
fn the_button_that_opens_a_floating_pane_closes_it_with_one_click() {
    let (app, mut window) = open(float_under_header());
    settle(&app, &mut window, shows("Side"));
    // Inside the button, which ends a gap before the words.
    press_header(&app, &mut window, 20.0);
    settle(&app, &mut window, shows("closed 0, toggled 1."));
    assert!(!window.read(|view, _| view.text().contains("Side")), "the pane closed");
}

/// A page with a button that opens a dialog, which the page leaves out once it hears `onClose`, and how often it has.
fn dialog_page() -> String {
    let (mut open, mut closed) = (false, 0);
    fake::page("page", move |event| {
        match event {
            Some(("3:onClick", _)) => open = true,
            Some(("6:onClose", _)) => {
                open = false;
                closed += 1;
            }
            _ => {}
        }
        let mut body = vec![
            json!({ "id": 3, "type": "Button", "props": { "onClick": "3:onClick" }, "children": [text_node(4, "Open")] }),
            text(10, 11, format!("Closed {closed}.")),
        ];
        if open {
            body.push(json!({ "id": 6, "type": "Dialog", "props": { "title": "Plugins", "width": 360, "onClose": "6:onClose" },
                "children": [text(7, 8, "Inside the dialog".into())] }));
        }
        json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Page", "children": [
            { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": body }] }] })
    })
}

/// Inside the dialog page's Open button: under the shell's and the body's 14pt of padding each.
const OPEN_BUTTON: (f32, f32) = (40.0, 40.0);

/// A dialog is drawn over the middle of the page, wherever the page put it, and Escape or a press beside it close it.
#[test]
fn a_dialog_is_drawn_over_the_page_and_escape_or_the_backdrop_sends_on_close() {
    let (app, mut window) = open(dialog_page());
    settle(&app, &mut window, shows("Closed 0."));
    click(&mut window, OPEN_BUTTON);
    settle(&app, &mut window, shows("Inside the dialog"));
    window.draw();
    let panel = crate::ui::spot_at("page-dialog").expect("the dialog is drawn");
    let page = window.update(|_, window, _| window.viewport_size());
    // In the middle of the page, as wide as the page asked (measured inside its 1-point border), and not in the body's
    // flow under the button.
    assert!((f32::from(panel.size.width) - 358.0).abs() < 1.0, "{panel:?}");
    assert!((f32::from(panel.center().x) - f32::from(page.width) / 2.0).abs() < 1.0, "{panel:?} in {page:?}");
    assert!((f32::from(panel.center().y) - f32::from(page.height) / 2.0).abs() < 1.0, "{panel:?} in {page:?}");

    key(&mut window, "escape");
    settle(&app, &mut window, shows("Closed 1."));
    assert!(window.read(|view, _| !view.text().contains("Inside the dialog")));

    click(&mut window, OPEN_BUTTON);
    settle(&app, &mut window, shows("Inside the dialog"));
    // The backdrop, beside the panel: the button under it doesn't hear the press.
    click(&mut window, OPEN_BUTTON);
    settle(&app, &mut window, shows("Closed 2."));
}

/// A dialog the page puts last in its body takes no room there: a Browser page got shorter by the body's gap while one
/// showed, and its web page with it.
#[test]
fn a_dialog_moves_nothing_of_the_page_under_it() {
    let mut open_it = false;
    let source = fake::page("page", move |event| {
        match event {
            Some(("3:onClick", _)) => open_it = true,
            Some(("6:onClose", _)) => open_it = false,
            _ => {}
        }
        let mut body = vec![
            json!({ "id": 3, "type": "Button", "props": { "onClick": "3:onClick" }, "children": [text_node(4, "Open")] }),
            json!({ "id": 5, "type": "Stack", "props": { "fill": true }, "children": [] }),
            json!({ "id": 9, "type": "Card", "props": { "scroll": true }, "children": [text(10, 11, "At the foot".into())] }),
        ];
        if open_it {
            body.push(json!({ "id": 6, "type": "Dialog", "props": { "title": "Clear?", "width": 360, "onClose": "6:onClose" },
                "children": [text(7, 8, "Inside the dialog".into())] }));
        }
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Page", "children": [
            { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": body }] }] })
    });
    let (app, mut window) = open(source);
    settle(&app, &mut window, shows("At the foot"));
    window.draw();
    let foot = crate::ui::spot_at("page-card-9").expect("the card is drawn");
    click(&mut window, OPEN_BUTTON);
    settle(&app, &mut window, shows("Inside the dialog"));
    window.draw();
    assert_eq!(crate::ui::spot_at("page-card-9"), Some(foot));
}

/// The page's dialog opacity as last drawn, after `ms` more of the clock and the frame that follows.
fn dialog_after(app: &TestApp, window: &mut View, ms: u64) -> Option<f32> {
    app.advance_clock(Duration::from_millis(ms));
    app.run_until_parked();
    window.update(|_, window, cx| {
        window.simulate_next_frame(cx);
    });
    app.run_until_parked();
    window.draw();
    crate::ui::motion::noted("dialog:page-dialog").map(|(opacity, _)| opacity)
}

/// A page's dialog fades in as Wings' own do, and once the page leaves it out it goes on being drawn, fading, for the
/// same 100ms, then it is let go.
#[test]
fn a_page_dialog_fades_in_and_out_instead_of_jumping() {
    let (app, mut window) = open(dialog_page());
    settle(&app, &mut window, shows("Closed 0."));
    crate::ui::motion::forget_noted();
    click(&mut window, OPEN_BUTTON);
    settle(&app, &mut window, shows("Inside the dialog"));
    assert!(crate::ui::motion::noted("dialog:page-dialog").unwrap().0 < 0.05, "it starts clear");
    let mid = dialog_after(&app, &mut window, 40).expect("it comes in");
    assert!(mid > 0.2 && mid < 0.98, "partway: {mid}");
    assert_eq!(dialog_after(&app, &mut window, 100), Some(1.0), "in its place");

    key(&mut window, "escape");
    settle(&app, &mut window, shows("Closed 1."));
    assert!(window.read(|view, _| !view.text().contains("Inside the dialog")));
    assert!(crate::ui::motion::noted("dialog:page-dialog").unwrap().0 > 0.95, "still drawn as it goes");
    let mid = dialog_after(&app, &mut window, 50).expect("on its way out");
    assert!(mid > 0.0 && mid < 0.5, "fading: {mid}");
    dialog_after(&app, &mut window, 60);
    crate::ui::motion::forget_noted();
    assert_eq!(dialog_after(&app, &mut window, 10), None, "gone once its exit is over");
}

/// Under Reduce motion the dialog still fades.
#[test]
fn a_page_dialog_under_reduce_motion_still_fades() {
    let (mut app, mut window) = open(dialog_page());
    app.update(|cx| cx.set_reduce_motion(true));
    settle(&app, &mut window, shows("Closed 0."));
    click(&mut window, OPEN_BUTTON);
    settle(&app, &mut window, shows("Inside the dialog"));
    let mid = dialog_after(&app, &mut window, 40).unwrap();
    assert!(mid > 0.2 && mid < 0.98, "{mid}");
}

/// A page that counts the clicks on its button: its text changes with each, and it is another page (its root node has
/// another id) from the third click on.
fn swapping_page() -> String {
    let mut heard = 0;
    fake::page("page", move |event| {
        heard += u32::from(event.is_some());
        let page = 1 + 30 * (heard / 3) as usize;
        json!({ "id": 0, "type": "#root", "children": [{ "id": page, "type": "Page", "children": [
            { "id": page + 1, "type": "Slot", "props": { "name": "body" }, "children": [
                json!({ "id": 3, "type": "Button", "props": { "onClick": "3:onClick" }, "children": [text_node(4, "Step")] }),
                text(10, 11, format!("Count {heard}.")) ] }] }] })
    })
}

/// The page's content opacity and rise as last drawn, after `ms` more of the clock and the frame that follows.
fn arrival_after(app: &TestApp, window: &mut View, ms: u64) -> Option<(f32, f32)> {
    app.advance_clock(Duration::from_millis(ms));
    app.run_until_parked();
    window.update(|_, window, cx| {
        window.simulate_next_frame(cx);
    });
    app.run_until_parked();
    window.draw();
    crate::ui::motion::noted("arrive:page")
}

/// A page fades and rises in once, when its first content arrives; a tree of the same page after that, whether its text
/// or its list changed, doesn't start it again, and the page doesn't draw more for it; another page (another root) comes
/// in as the first did.
#[test]
fn a_page_comes_in_with_its_first_content_and_with_another_page_but_not_with_its_own_updates() {
    let (app, mut window) = open(swapping_page());
    crate::ui::motion::forget_noted();
    settle_at(&app, &mut window, shows("Count 0."));
    let (opacity, offset) = crate::ui::motion::noted("arrive:page").expect("the first content comes in");
    assert!(opacity < 0.05 && offset > 7.0, "it starts clear and below its place: {opacity} {offset}");
    let (opacity, offset) = arrival_after(&app, &mut window, 60).unwrap();
    assert!(opacity > 0.2 && opacity < 0.98 && offset > 0.0 && offset < 7.0, "partway: {opacity} {offset}");
    for _ in 0..8 {
        arrival_after(&app, &mut window, 40);
    }
    assert_eq!(arrival_after(&app, &mut window, 40), Some((1.0, 0.0)), "in its place");
    // Once it is in, a frame of the clock costs the one render the harness's own draw makes, not a frame's more.
    for _ in 0..3 {
        let before = window.read(|view, _| view.renders());
        arrival_after(&app, &mut window, 50);
        assert_eq!(window.read(|view, _| view.renders()) - before, 1, "a page that is in asks for no more frames");
    }

    // Two updates of the same page: nothing comes in, and no frames of it follow.
    let mut before = window.read(|view, _| view.renders());
    for count in 1..=2 {
        click(&mut window, OPEN_BUTTON);
        settle_at(&app, &mut window, shows(match count { 1 => "Count 1.", _ => "Count 2." }));
        assert_eq!(crate::ui::motion::noted("arrive:page"), Some((1.0, 0.0)), "update {count} doesn't start it again");
    }
    before = window.read(|view, _| view.renders());
    arrival_after(&app, &mut window, 50);
    assert_eq!(window.read(|view, _| view.renders()) - before, 1, "and no frames after them");

    // The third click shows another page.
    click(&mut window, OPEN_BUTTON);
    settle_at(&app, &mut window, shows("Count 3."));
    let (opacity, offset) = crate::ui::motion::noted("arrive:page").unwrap();
    assert!(opacity < 0.05 && offset > 7.0, "the other page starts clear and below its place: {opacity} {offset}");
    let (opacity, _) = arrival_after(&app, &mut window, 60).unwrap();
    assert!(opacity > 0.2 && opacity < 0.98, "partway: {opacity}");
}

/// Under Reduce motion a page's content only fades in.
#[test]
fn a_page_under_reduce_motion_only_fades_in() {
    let (mut app, mut window) = open(swapping_page());
    app.update(|cx| cx.set_reduce_motion(true));
    settle_at(&app, &mut window, shows("Count 0."));
    let (opacity, offset) = arrival_after(&app, &mut window, 60).unwrap();
    assert!(opacity > 0.2 && opacity < 0.98 && offset == 0.0, "{opacity} {offset}");
}

/// A dialog that holds only a select, as Claude chat's Background in Settings: its menu hangs past the panel's foot.
fn dialog_with_select() -> String {
    let (mut picked, mut closed) = ("a".to_owned(), 0);
    fake::page("page", move |event| {
        match event {
            Some(("7:change", pick)) => picked = pick["value"].as_str().unwrap_or_default().to_owned(),
            Some(("6:onClose", _)) => closed += 1,
            _ => {}
        }
        let options: Vec<Value> =
            ["a", "b", "c", "d"].iter().map(|value| json!({ "value": value, "label": value.to_uppercase() })).collect();
        json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Page", "children": [
            { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                text(3, 4, format!("Picked {picked}, closed {closed}.")),
                { "id": 6, "type": "Dialog", "props": { "title": "Background", "width": 300, "onClose": "6:onClose" },
                    "children": [{ "id": 7, "type": "Select", "props": { "label": "Background", "value": picked,
                        "onChange": "7:change", "options": options } }] }] }] }] })
    })
}

/// An option of a select's menu that hangs past its dialog's panel, over the backdrop, is picked by a press, and the
/// dialog stays: the press reached the backdrop too, which closed the dialog, as Settings closed on Halo.
#[test]
fn an_option_past_the_dialogs_panel_is_picked_and_the_dialog_stays() {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let host = hosted(&mut app);
    let source = dialog_with_select();
    let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(500.0), px(700.0)));
    let mut window = app.open_window_with_options(
        gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            ..Default::default()
        },
        move |_, cx| PageView::in_plugin(&host, &source, cx),
    );
    settle(&app, &mut window, shows("Picked a, closed 0."));
    let select = window.read(|view, _| view.select_box(7)).expect("the select is drawn");
    click(&mut window, center(select));
    settle(&app, &mut window, PageView::menu_open);
    window.draw();
    let panel = crate::ui::spot_at("page-dialog").expect("the dialog is drawn");
    // The third option: under the select's foot, 4pt of room, the menu's 1pt border and 4pt of padding, then 32pt rows.
    let (x, y) = (center(select).0, f32::from(select.bottom()) + 9.0 + 64.0 + 16.0);
    assert!(y > f32::from(panel.bottom()) + 16.0, "the option at {y} is past the panel {panel:?}");
    click(&mut window, (x, y));
    settle(&app, &mut window, shows("Picked c,"));
    assert!(window.read(|view, _| view.text().contains("Picked c, closed 0.")), "the dialog closed");
}

/// A page that opens a dialog by itself, on a timer, with nothing clicked or typed in it.
fn dialog_by_itself() -> String {
    struct Later;
    impl Later {
        fn draw(cx: &mut Cx<'_>, open: bool) {
            let mut body = vec![text(3, 4, "Waiting.".into())];
            if open {
                body.push(json!({ "id": 6, "type": "Dialog", "props": { "title": "Type here", "onClose": "6:onClose" },
                    "children": [{ "id": 7, "type": "TextInput", "props": { "label": "Secret", "autoFocus": true, "onChange": "7:change" } },
                        text(8, 9, "Inside the dialog".into())] }));
            }
            cx.render(&json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Page", "children": [
                { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": body }] }] }));
        }
    }
    impl Guest for Later {
        fn start(&mut self, cx: &mut Cx<'_>) {
            Self::draw(cx, false);
            cx.later(300);
        }
        fn event(&mut self, _: &mut Cx<'_>, _: &str, _: &Value) {}
        fn timer(&mut self, cx: &mut Cx<'_>, _: u32) {
            Self::draw(cx, true);
        }
    }
    fake::source("page", || Box::new(Later))
}

/// A page like Claude chat's: a message box, a picture that opens a full-window viewer of it, and in the viewer a zooming
/// picture whose ← and → the page hears and answers with the next picture.
fn picture_viewer() -> String {
    let png = |width: u32, height: u32| {
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(width, height, image::Rgba([90, 120, 200, 255]))
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    };
    super::images::register_bytes("fixture", "viewer-a", png(800, 600)).unwrap();
    super::images::register_bytes("fixture", "viewer-b", png(600, 800)).unwrap();
    let (mut open, mut keys) = (false, Vec::<String>::new());
    fake::page("page", move |event| {
        match event {
            Some(("3:onClick", _)) => open = true,
            Some(("6:onClose", _)) => open = false,
            Some(("12:onKeyDown", payload)) => keys.push(payload["key"].as_str().unwrap_or_default().to_owned()),
            _ => {}
        }
        let mut body = vec![
            json!({ "id": 3, "type": "Button", "props": { "onClick": "3:onClick" }, "children": [text_node(4, "Open")] }),
            json!({ "id": 5, "type": "TextInput", "props": { "label": "Message", "onChange": "5:change" } }),
        ];
        if open {
            let src = if keys.len() % 2 == 0 { "viewer-a" } else { "viewer-b" };
            body.push(json!({ "id": 6, "type": "Dialog", "props": { "title": "Picture", "fill": true, "onClose": "6:onClose" }, "children": [
                { "id": 12, "type": "Image", "props": { "src": src, "label": "Picture", "zoom": true, "onKeyDown": "12:onKeyDown" } },
                text(13, 14, format!("Heard [{}].", keys.join(", ")))] }));
        }
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Page", "children": [
            { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": body }] }] })
    })
}

/// The viewer opened from a page where you were typing takes the keyboard itself: ← and → reach the page right away, with
/// no click in it first, and again after every picture it steps to. It asked whether its dialog had the keyboard, but
/// the dialog takes it only after the draw it opens in, so the keyboard stayed in the message box.
#[test]
fn a_picture_viewer_takes_the_arrow_keys_as_it_opens_and_after_each_step() {
    let (app, mut window) = open(picture_viewer());
    settle(&app, &mut window, shows("Open"));
    // You were typing in the message box.
    let message = window.update(|view, window, cx| {
        let message = view.input_focus("Message", cx).expect("the message box is drawn");
        window.focus(&message, cx);
        message
    });
    window.draw();
    assert!(window.update(|_, window, _| message.is_focused(window)));
    click(&mut window, OPEN_BUTTON);
    settle(&app, &mut window, shows("Heard []."));
    for _ in 0..3 {
        app.run_until_parked();
        window.draw();
    }
    // No click in the viewer: the picture has the keyboard, and → reaches the page.
    assert!(window.update(|view, window, _| view.zoom_has_keyboard(12, window)), "the picture didn't take the keyboard as it opened");
    key(&mut window, "right");
    settle(&app, &mut window, shows("Heard [ArrowRight]."));
    // The page showed the next picture: it has the keyboard still, and ← and → go on reaching the page.
    for _ in 0..3 {
        app.run_until_parked();
        window.draw();
    }
    key(&mut window, "left");
    settle(&app, &mut window, shows("Heard [ArrowRight, ArrowLeft]."));
    key(&mut window, "right");
    settle(&app, &mut window, shows("Heard [ArrowRight, ArrowLeft, ArrowRight]."));
    // Escape still closes it, and the keyboard goes back to the message box.
    key(&mut window, "escape");
    settle(&app, &mut window, |view| !view.text().contains("Heard ["));
    app.run_until_parked();
    window.draw();
    assert!(window.update(|_, window, _| message.is_focused(window)), "the keyboard didn't go back to the message box");
}

/// 37 pictures' strip as Claude chat's viewer draws it: one line, scrolled sideways to the one shown near its end.
fn picture_strip() -> String {
    fake::page("page", move |_| {
        let thumbs: Vec<Value> = (0..37)
            .map(|at| json!({ "id": 100 + at, "type": "Button", "props": { "onClick": format!("{}:onClick", 100 + at) }, "children": [text_node(200 + at, &format!("Picture {at}"))] }))
            .collect();
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Page", "children": [
            { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                text(3, 4, "Strip".into()),
                { "id": 5, "type": "Row", "props": { "gap": "s", "scroll": true, "wrap": true, "reveal": 33 }, "children": thumbs }] }] }] })
    })
}

/// A `scroll` row is one line, however many it holds, that scrolls sideways to its `reveal`th child: a viewer's strip of
/// 37 pictures wrapped onto four rows that covered the foot of the picture.
#[test]
fn a_scroll_row_is_one_line_scrolled_to_the_child_it_reveals() {
    let (app, mut window) = open(picture_strip());
    settle(&app, &mut window, shows("Strip"));
    for _ in 0..3 {
        app.run_until_parked();
        window.draw();
    }
    let (shown, items, offset) = window.read(|view, _| view.row_scrolled(5)).expect("the row scrolls sideways");
    assert_eq!(items.len(), 37);
    assert!(items.iter().all(|item| item.top() == items[0].top()), "it wrapped: {items:?}");
    assert!(offset < 0.0, "it never scrolled to the 34th: {offset}");
    // The children's bounds are where they lie before the scroll, which moves them by `offset`.
    let (left, right) = (items[33].left() + px(offset), items[33].right() + px(offset));
    assert!(left >= shown.left() - px(0.5) && right <= shown.right() + px(0.5), "the 34th {:?} by {offset} isn't in {shown:?}", items[33]);
}


/// A page can't pull the keyboard away from what you type in elsewhere, like a terminal, by opening a dialog or a field
/// that asks for focus: it would read what you typed for that.
#[test]
fn a_dialog_a_page_opens_by_itself_leaves_the_keyboard_where_you_type() {
    let (app, mut window) = open(dialog_by_itself());
    settle(&app, &mut window, shows("Waiting."));
    let elsewhere = window.update(|_, window, cx| {
        let elsewhere = cx.focus_handle();
        window.focus(&elsewhere, cx);
        elsewhere
    });
    settle(&app, &mut window, shows("Inside the dialog"));
    window.draw();
    app.run_until_parked();
    assert!(window.update(|_, window, _| elsewhere.is_focused(window)), "the dialog took the keyboard");
}

/// A page that puts a new field in place of the one you type in, as a chat's message box is built again: the new one
/// asks for the keyboard after a moment.
fn field_swapped() -> String {
    struct Swap;
    impl Swap {
        fn draw(cx: &mut Cx<'_>, id: u64) {
            cx.render(&json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Page", "children": [
                { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                    { "id": id, "type": "TextInput", "props": { "label": "Message", "autoFocus": true, "onChange": "change" } },
                    text(5, 6, format!("Field {id}.")) ] }] }] }));
        }
    }
    impl Guest for Swap {
        fn start(&mut self, cx: &mut Cx<'_>) {
            Self::draw(cx, 3);
            cx.later(200);
        }
        fn event(&mut self, _: &mut Cx<'_>, _: &str, _: &Value) {}
        fn timer(&mut self, cx: &mut Cx<'_>, _: u32) {
            Self::draw(cx, 13);
        }
    }
    fake::source("page", || Box::new(Swap))
}

/// A field the page puts in place of the one that had the keyboard takes it over: the keyboard was the page's.
#[test]
fn a_field_that_takes_the_place_of_the_focused_one_gets_the_keyboard() {
    let (app, mut window) = open(field_swapped());
    settle(&app, &mut window, shows("Field 3."));
    window.draw();
    settle(&app, &mut window, shows("Field 13."));
    window.draw();
    app.run_until_parked();
    let field = window.read(|view, cx| view.input_focus("Message", cx)).expect("the new field");
    assert!(window.update(|_, window, _| field.is_focused(window)), "the new field didn't get the keyboard");
}

/// The split measures its own width while it is drawn, and a window under `collapseBelow` leaves the right pane out
/// unless the page pins it.
#[test]
fn a_split_measures_its_width_and_folds_its_side_pane_when_narrow() {
    for (width, pinned, narrow) in [(500.0, false, true), (900.0, false, false), (500.0, true, true)] {
        let mut app = TestApp::new();
        app.background_executor().allow_parking();
        let host = hosted(&mut app);
        let source = side_split(pinned);
        let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(width), px(300.0)));
        let mut window = app.open_window_with_options(
            gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| PageView::in_plugin(&host, &source, cx),
        );
        settle(&app, &mut window, |view| view.split_narrow(1) == Some(narrow));
    }
}

/// A `ByWidth` measures itself narrow in a window under its `below` and wide in a wider window, which picks the layout it
/// draws, and once it is measured it draws its page no more than the harness's own frames do.
#[test]
fn a_by_width_draws_its_narrow_layout_under_its_width_and_nothing_more_after() {
    let source = fake::page("page", |_| {
        json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "ByWidth", "props": { "below": 400 }, "children": [
            { "id": 2, "type": "Slot", "props": { "name": "wide" }, "children": [text(3, 4, "Wide layout".into())] },
            { "id": 5, "type": "Slot", "props": { "name": "narrow" }, "children": [text(6, 7, "Narrow layout".into())] }] }] })
    });
    for (width, narrow) in [(300.0, true), (600.0, false)] {
        let mut app = TestApp::new();
        app.background_executor().allow_parking();
        let host = hosted(&mut app);
        let source = source.clone();
        let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(width), px(300.0)));
        let mut window = app.open_window_with_options(
            gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
            |_, cx| PageView::in_plugin(&host, &source, cx),
        );
        settle(&app, &mut window, |view| view.split_narrow(1) == Some(narrow));
        let before = window.read(|view, _| view.renders());
        window.draw();
        app.run_until_parked();
        assert_eq!(window.read(|view, _| view.renders()) - before, 1, "at {width} a measure that doesn't cross draws nothing more");
    }
}

/// A page with a column docked beside it, 200 wide, with `hairline` as given.
fn docked_column(hairline: Option<bool>) -> String {
    let mut props = json!({ "defaultSize": 200, "side": "end", "dock": true });
    if let Some(hairline) = hairline {
        props["hairline"] = json!(hairline);
    }
    fake::page("page", move |_| {
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split", "props": props.clone(), "children": [
            { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [text(3, 4, "Main".into())] },
            { "id": 6, "type": "Slot", "props": { "name": "end" }, "children": [text(7, 8, "Side".into())] }] }] })
    })
}

/// A docked column has a hairline on its inner edge, which takes its first point; with `hairline: false` it has none, for
/// the chat's pane, a card whose own edge stood beside the line as a second border.
#[test]
fn a_docked_column_has_a_hairline_between_unless_the_page_turns_it_off() {
    for (hairline, line) in [(None, 1.0), (Some(false), 0.0)] {
        crate::ui::forget_spots();
        let (app, mut window) = open(docked_column(hairline));
        settle(&app, &mut window, shows("Side"));
        window.draw();
        let column = crate::ui::spot_at("page-split-dock-1").expect("the column is drawn");
        let page = window.update(|_, window, _| window.viewport_size());
        let start = f32::from(page.width) - 200.0;
        assert!((f32::from(column.origin.x) - (start + line)).abs() < 0.5, "hairline {hairline:?}: {column:?} in {page:?}");
    }
}

/// A chat's docked column: the split with `dock` and `onResize`, 420 wide until the page hears another, which it keeps and
/// gives back as `defaultSize`, counting what it heard.
fn resizable_dock() -> String {
    let (mut width, mut heard) = (420, 0);
    fake::page("page", move |event| {
        if let Some(("1:resize", payload)) = event {
            width = payload["size"].as_f64().unwrap_or(0.0) as u64;
            heard += 1;
        }
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split",
            "props": { "defaultSize": width, "side": "end", "dock": true, "collapseBelow": 480 + width, "minSize": 280,
                "minRest": 480, "resetSize": 420, "onResize": "1:resize" }, "children": [
            { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [text(3, 4, format!("Main, heard {heard}, width {width}."))] },
            { "id": 6, "type": "Slot", "props": { "name": "end" }, "children": [text(7, 8, "Side".into())] }] }] })
    })
}

/// The tab's page, kept as last drawn as the workspace keeps it, so the page draws only when it is notified.
struct DockTab(gpui::Entity<PageView>);

impl gpui::Render for DockTab {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
        use gpui::{Styled, div, prelude::*};
        div().size_full().child(self.0.clone().cached(gpui::StyleRefinement::default().size_full()))
    }
}

/// Dragging the docked column's edge sets its width at once within its bounds (at least `minSize`, and `minRest` left to
/// the other pane), without the page hearing anything until the button is up, which tells it once; a double press brings
/// back `resetSize`. A still page isn't drawn again, a step of the drag draws it once. Prints what a drag costs.
#[test]
fn dragging_a_docked_columns_edge_resizes_it_live_and_tells_the_page_once() {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let host = hosted(&mut app);
    let source = resizable_dock();
    let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(1000.0), px(400.0)));
    let mut window = app.open_window_with_options(
        gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
        |_, cx| DockTab(gpui::AppContext::new(cx, |cx| PageView::in_plugin(&host, &source, cx))),
    );
    let page = |window: &TestAppWindow<DockTab>| window.read(|tab, cx| tab.0.clone().read(cx).renders());
    let text = |window: &TestAppWindow<DockTab>| window.read(|tab, cx| tab.0.read(cx).text());
    let until = |app: &TestApp, window: &mut TestAppWindow<DockTab>, wanted: &str| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !text(window).contains(wanted) {
            assert!(Instant::now() < deadline, "the page shows {:?}", text(window));
            app.run_until_parked();
            window.draw();
            thread::sleep(Duration::from_millis(5));
        }
    };
    until(&app, &mut window, "width 420.");
    for _ in 0..3 {
        app.run_until_parked();
        window.draw();
    }
    // Nothing moves, nothing is drawn again.
    let idle = page(&window);
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
    assert_eq!(page(&window) - idle, 0, "a still page draws again");
    // The column's left edge is at 1000 - 420; the grab area is the 8 points before it.
    let mut x = 1000.0 - 420.0 - 4.0;
    window.simulate_mouse_down(point(px(x), px(200.0)), MouseButton::Left);
    let (before, mut drawn, mut slowest, mut frames) = (page(&window), Duration::ZERO, Duration::ZERO, 0);
    let step = |window: &mut TestAppWindow<DockTab>, to: f32, x: &mut f32| {
        *x = to;
        window.simulate_event(gpui::MouseMoveEvent {
            position: point(px(*x), px(200.0)),
            pressed_button: Some(MouseButton::Left),
            modifiers: gpui::Modifiers::default(),
        });
        app.run_until_parked();
        let begun = Instant::now();
        window.draw();
        begun.elapsed()
    };
    let size = |window: &TestAppWindow<DockTab>| window.read(|tab, cx| tab.0.read(cx).split_set(1));
    // 30 frames, the pointer 2 points further left each: 60 wider.
    for _ in 0..30 {
        let took = step(&mut window, x - 2.0, &mut x);
        (drawn, slowest, frames) = (drawn + took, slowest.max(took), frames + 1);
    }
    assert_eq!(size(&window), Some(480.0), "the column follows the pointer");
    let renders = page(&window) - before;
    eprintln!(
        "[measure] docked column drag: {frames} frames, {:.2} ms a frame on average, {:.2} ms at most, the page drawn {renders} times",
        drawn.as_secs_f64() * 1000.0 / frames as f64,
        slowest.as_secs_f64() * 1000.0,
    );
    assert_eq!(renders, frames, "a step of the drag draws the page once");
    assert!(text(&window).contains("heard 0,"), "the page hears nothing while it moves");
    // Past the bounds: 1000 leaves the other pane 480, so 520 at most, and 280 at least.
    step(&mut window, 0.0, &mut x);
    assert_eq!(size(&window), Some(520.0));
    step(&mut window, 990.0, &mut x);
    assert_eq!(size(&window), Some(280.0));
    step(&mut window, 496.0, &mut x);
    window.simulate_mouse_up(point(px(x), px(200.0)), MouseButton::Left);
    until(&app, &mut window, "heard 1, width 500.");
    // Another move after the button is up changes nothing.
    step(&mut window, 100.0, &mut x);
    assert_eq!(size(&window), Some(500.0));
    // A double press on the edge (now at 1000 - 500) brings back 420.
    window.simulate_event(gpui::MouseDownEvent {
        position: point(px(1000.0 - 500.0 - 4.0), px(200.0)),
        button: MouseButton::Left,
        modifiers: gpui::Modifiers::default(),
        click_count: 2,
        first_mouse: false,
    });
    until(&app, &mut window, "heard 2, width 420.");
}

/// A long chat (120 messages with buttons) beside a docked, resizable column, as Claude chat draws its pane.
fn long_chat_with_dock() -> String {
    fake::page("page", move |_| {
        let turns: Vec<Value> = (0..120usize)
            .map(|turn| {
                let id = 1000 + turn * 10;
                json!({ "id": id, "type": "Card", "props": {}, "children": [
                    text(id + 1, id + 2, format!("Turn {turn}: refactor the API client")),
                    text(id + 3, id + 4, "The client now retries once on a dropped connection and reads the token from the keychain. ".repeat(4)),
                    { "id": id + 5, "type": "Button", "props": { "onClick": format!("{}:onClick", id + 5) }, "children": [text_node(id + 6, "Copy")] },
                ] })
            })
            .collect();
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split",
            "props": { "defaultSize": 420, "side": "end", "dock": true, "collapseBelow": 900, "minSize": 280,
                "minRest": 480, "resetSize": 420, "onResize": "1:resize", "insetColumn": 700, "insetLeast": 650 }, "children": [
            { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [
                { "id": 3, "type": "Scroll", "props": {}, "children": [{ "id": 4, "type": "Stack", "props": { "gap": "l" }, "children": turns }] }] },
            { "id": 6, "type": "Slot", "props": { "name": "end" }, "children": [text(7, 8, "Side".into())] }] }] })
    })
}

/// Dragging the docked column's edge beside a conversation that keeps its centred column (`insetColumn`, as Claude chat's
/// does) draws the page once for a step, with the conversation's left padding already for the new width: the padding came
/// from the width the split was measured at in the frame before, so each step drew the page again, a frame behind the column.
#[test]
fn a_step_of_the_docked_columns_drag_draws_a_chat_that_keeps_its_column_once() {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let host = hosted(&mut app);
    let source = long_chat_with_dock();
    let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(1400.0), px(700.0)));
    let mut window = app.open_window_with_options(
        gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
        |_, cx| DockTab(gpui::AppContext::new(cx, |cx| PageView::in_plugin(&host, &source, cx))),
    );
    let page = |window: &TestAppWindow<DockTab>| window.read(|tab, cx| tab.0.clone().read(cx).renders());
    let deadline = Instant::now() + Duration::from_secs(10);
    while !window.read(|tab, cx| tab.0.read(cx).text().contains("Side")) {
        assert!(Instant::now() < deadline, "the page never drew");
        app.run_until_parked();
        window.draw();
        thread::sleep(Duration::from_millis(5));
    }
    for _ in 0..4 {
        app.run_until_parked();
        window.draw();
    }
    let mut x = 1400.0 - 420.0 - 4.0;
    window.simulate_mouse_down(point(px(x), px(300.0)), MouseButton::Left);
    app.run_until_parked();
    window.draw();
    let (mut steps, mut catching_up, mut drawn) = (0, 0, Duration::ZERO);
    let first = page(&window);
    for _ in 0..30 {
        x -= 2.0;
        window.simulate_event(gpui::MouseMoveEvent {
            position: point(px(x), px(300.0)),
            pressed_button: Some(MouseButton::Left),
            modifiers: gpui::Modifiers::default(),
        });
        app.run_until_parked();
        let begun = Instant::now();
        window.draw();
        drawn += begun.elapsed();
        steps += 1;
        // Nothing moved since: a page that draws now is catching up with the step it just drew.
        let before = page(&window);
        app.run_until_parked();
        window.draw();
        catching_up += page(&window) - before;
    }
    eprintln!(
        "[measure] long chat docked drag: {steps} steps, {:.2} ms a step, the page drew {} times, {catching_up} of them after a step",
        drawn.as_secs_f64() * 1000.0 / steps as f64,
        page(&window) - first
    );
    assert_eq!(window.read(|tab, cx| tab.0.read(cx).split_set(1)), Some(480.0), "the column follows the pointer");
    assert_eq!(catching_up, 0, "the page drew again {catching_up} times after a step of the drag");
    assert_eq!(page(&window) - first, steps, "a step of the drag draws the page once");
    window.simulate_mouse_up(point(px(x), px(300.0)), MouseButton::Left);
}

/// A page under a sheet that has a search in its header, until the sheet's `onClose` takes it away.
fn sheet() -> String {
    let (mut closed, mut query) = (0, String::new());
    fake::page("page", move |event| {
        match event {
            Some(("5:close", _)) => closed += 1,
            Some(("7:input", input)) => query = input["value"].as_str().unwrap_or_default().to_owned(),
            _ => {}
        }
        let sheet = json!({ "id": 3, "type": "Sheet", "props": { "onClose": "5:close" }, "children": [
            { "id": 4, "type": "Slot", "props": { "name": "title" }, "children": [text_node(40, "Past sessions")] },
            { "id": 6, "type": "Slot", "props": { "name": "header" }, "children": [
                { "id": 7, "type": "SearchField", "props": { "label": "Search", "placeholder": "Search", "onInput": "7:input" } }] },
            text(8, 9, "Fix the checkout".into())] });
        let body: Vec<Value> = std::iter::once(text(10, 11, format!("Closed {closed}, query {query}.")))
            .chain((closed == 0).then_some(sheet))
            .collect();
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Page", "props": { "flush": true }, "children": [
            { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": body }] }] })
    })
}

/// A sheet draws its title and what it lists, its search has the keyboard as it opens, and Escape there closes it.
#[test]
fn a_sheet_takes_the_keys_to_its_search_and_escape_sends_its_on_close() {
    let (app, mut window) = open(sheet());
    settle(&app, &mut window, shows("Past sessions"));
    assert!(window.read(|view, _| view.text().contains("Fix the checkout")));
    window.draw();
    window.simulate_input("checkout");
    settle(&app, &mut window, shows("query checkout."));
    key(&mut window, "escape");
    settle(&app, &mut window, shows("Closed 1,"));
    assert!(!window.read(|view, _| view.text().contains("Past sessions")));
}

/// A rail of ten prompts in a slim split, over a line that says which one was picked.
fn prompt_rail_page() -> String {
    let mut picked = "none".to_owned();
    fake::page("page", move |event| {
        if let Some(("2:onSelect", payload)) = event {
            picked = payload["index"].to_string();
        }
        let marks: Vec<Value> = (0..10).map(|n| json!({ "title": format!("Prompt {n}"), "preview": format!("Reply {n}") })).collect();
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split", "props": { "defaultSize": 64 }, "children": [
            { "id": 4, "type": "Slot", "props": { "name": "start" }, "children": [
                { "id": 2, "type": "PromptRail", "props": { "marks": marks, "current": 3, "onSelect": "2:onSelect" } }] },
            { "id": 5, "type": "Slot", "props": { "name": "end" }, "children": [text(6, 7, format!("Picked {picked}."))] }] }] })
    })
}

/// The middle of tick `at` of a rail of ten, a few points in from the rail's left.
fn rail_tick(bounds: gpui::Bounds<gpui::Pixels>, at: usize) -> gpui::Point<gpui::Pixels> {
    use super::tree::prompt_rail as rail;
    let pitch = rail::pitch(10, f32::from(bounds.size.height));
    let height = f32::from(bounds.size.height);
    point(bounds.origin.x + px(rail::PAD_X + 4.0), bounds.origin.y + px(rail::centre(at, 10, pitch, height, 0.0)))
}

/// Hovering a tick shows its card, which goes when the pointer leaves, and a click on a tick tells the page which prompt.
#[test]
fn a_prompt_rails_hover_shows_a_card_and_a_click_picks_the_prompt() {
    let (app, mut window) = open(prompt_rail_page());
    settle(&app, &mut window, |view| view.rail_bounds(2).is_some());
    let bounds = window.read(|view, _| view.rail_bounds(2).unwrap());
    // Nothing is hovered before the pointer is on a tick.
    assert_eq!(window.read(|view, _| view.rail_card(2)), None);
    window.simulate_mouse_move(rail_tick(bounds, 6));
    settle(&app, &mut window, |view| view.rail_card(2) == Some((6, "Prompt 6".to_owned())));
    // Another tick moves the card without the page hearing of it.
    window.simulate_mouse_move(rail_tick(bounds, 2));
    settle(&app, &mut window, |view| view.rail_card(2) == Some((2, "Prompt 2".to_owned())));
    assert!(!window.read(|view, _| view.acted()));
    window.simulate_click(rail_tick(bounds, 5), MouseButton::Left);
    settle(&app, &mut window, shows("Picked 5."));
    // Away from the rail, the card goes.
    window.simulate_mouse_move(point(px(400.0), px(200.0)));
    settle(&app, &mut window, |view| view.rail_card(2).is_none());
}

/// A docked pane (200 wide) beside a centred column 300 wide that has a prompt rail at its left.
fn docked_rail_page() -> String {
    fake::page("page", |_| {
        let marks: Vec<Value> = (0..4).map(|n| json!({ "title": format!("Prompt {n}"), "preview": format!("Reply {n}") })).collect();
        let props = json!({ "defaultSize": 200, "side": "end", "dock": true, "collapseBelow": 300, "insetColumn": 300, "insetLeast": 200 });
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split", "props": props, "children": [
            { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [
                { "id": 3, "type": "Stack", "props": { "fill": true }, "children": [
                    { "id": 20, "type": "PromptRail", "props": { "beside": 300, "marks": marks, "current": 1 } },
                    { "id": 9, "type": "Stack", "props": { "maxWidth": 300 }, "children": [text(4, 5, "Column".into())] }] }] },
            { "id": 6, "type": "Slot", "props": { "name": "end" }, "children": [text(7, 8, "Side".into())] }] }] })
    })
}

/// The rail beside a docked pane shows wherever the column's left has room for it, whatever the pane takes at the right: at 800
/// the rail needs 92 points left of the column and has 250, though the page less the pane is not 300 + 184 wide.
#[test]
fn a_prompt_rail_shows_beside_a_docked_pane_where_the_columns_left_has_room() {
    let drawn = |width: f32| {
        let (app, mut window) = open_at(&docked_rail_page(), width);
        settle(&app, &mut window, shows("Column"));
        for _ in 0..6 {
            app.run_until_parked();
            window.draw();
        }
        window.read(|view, _| view.rail_bounds(20))
    };
    let at = drawn(800.0).expect("the rail is drawn at 800 with the pane open");
    // Left of the column (at 250), 92 points from it.
    assert_eq!(f32::from(at.origin.x), 250.0 - 92.0);
    assert!(drawn(400.0).is_none(), "the rail is drawn where the column's left has no room");
}

/// A page of an issue key that shows a card of the issue on hover, over a line elsewhere.
fn hover_card_page() -> String {
    fake::page("page", |_| {
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "HoverCard", "props": { "width": 240 }, "children": [
                text(2, 3, "ABC-12".into()),
                { "id": 4, "type": "Slot", "props": { "name": "card" }, "children": [text(5, 6, "Fix the build".into())] }] },
            text(7, 8, "Elsewhere".into())] })
    })
}

#[test]
fn a_hover_card_shows_while_the_pointer_is_on_what_it_is_for_and_goes_once_it_leaves() {
    let (app, mut window) = open(hover_card_page());
    settle(&app, &mut window, shows("Elsewhere"));
    window.simulate_mouse_move(point(px(400.0), px(280.0)));
    settle(&app, &mut window, |view| !view.hover_card_shown(1));
    window.simulate_mouse_move(point(px(10.0), px(8.0)));
    settle(&app, &mut window, |view| view.hover_card_waiting(1));
    // Not at once: it waits out the delay, then opens.
    assert!(!window.read(|view, _| view.hover_card_shown(1)));
    app.advance_clock(crate::page::view::hover_card_view::OPEN_DELAY);
    settle(&app, &mut window, |view| view.hover_card_shown(1));
    assert!(!window.read(|view, _| view.hover_card_waiting(1)));
    // The page never hears of it.
    assert!(!window.read(|view, _| view.acted()));
    window.simulate_mouse_move(point(px(400.0), px(280.0)));
    settle(&app, &mut window, |view| !view.hover_card_shown(1));
}

/// A line of text with a link in it, as a chat message draws a pull request's address: "See ", the link, " for details."
/// In a page 160 wide (`open_at`) the link wraps. With `card`, the link is a `HoverCard`'s trigger and the card says "Fix
/// the build".
fn line_card_page(card: bool) -> String {
    fake::page("page", move |_| {
        let link = json!({ "id": 4, "type": "Text", "props": { "href": "https://example.com/o/r/pull/1", "onClick": "4:onClick" },
            "children": [text_node(5, "the pull request that fixes it")] });
        let run = match card {
            true => json!({ "id": 3, "type": "HoverCard", "props": { "width": 240 }, "children": [link,
                { "id": 6, "type": "Slot", "props": { "name": "card" }, "children": [text(7, 8, "Fix the build".into())] }] }),
            false => link,
        };
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Text", "children": [text_node(2, "See "), run, text_node(10, " for details.")] },
            text(11, 12, "Elsewhere".into())] })
    })
}

/// A card on a link inside a line was laid out as boxes: the line broke apart around the link, and the card opened under
/// the whole wrapped link. Now the line stays one text and the card opens under the piece of the link the pointer is on.
#[test]
fn a_card_on_a_link_inside_a_line_opens_under_the_piece_of_the_link_the_pointer_is_on() {
    let (app, mut window) = open_at(&line_card_page(true), 160.0);
    settle(&app, &mut window, shows("Elsewhere"));
    window.simulate_mouse_move(point(px(4.0), px(8.0)));
    app.run_until_parked();
    assert!(!window.read(|view, _| view.hover_card_waiting(3)), "\"See\" isn't the link");
    window.simulate_mouse_move(point(px(60.0), px(8.0)));
    settle(&app, &mut window, |view| view.hover_card_waiting(3));
    app.advance_clock(crate::page::view::hover_card_view::OPEN_DELAY);
    settle(&app, &mut window, |view| view.hover_card_shown(3));
    let anchor = window.read(|view, _| view.hover_card_anchor(3));
    assert!(f32::from(anchor.size.height) < 24.0 && f32::from(anchor.origin.y) < 8.0, "the card isn't under the link's first line: {anchor:?}");
    assert!(f32::from(anchor.origin.x) > 10.0, "the piece starts where the link does, after \"See \": {anchor:?}");
    // Along the link the card stays open, and the page never hears of it.
    window.simulate_mouse_move(point(px(100.0), px(8.0)));
    app.run_until_parked();
    assert!(window.read(|view, _| view.hover_card_shown(3) && !view.hover_card_waiting(3) && !view.acted()));
    window.simulate_mouse_move(point(px(400.0), px(280.0)));
    settle(&app, &mut window, |view| !view.hover_card_shown(3));
}

/// Moving the pointer along a link with a card draws the page no more than along the same link without one: only coming
/// onto it (the wait) is new.
#[test]
fn moving_along_a_link_with_a_card_draws_the_page_no_more_than_along_a_plain_link() {
    let along = |card: bool| {
        let (app, mut window) = open_at(&line_card_page(card), 160.0);
        settle(&app, &mut window, shows("Elsewhere"));
        window.simulate_mouse_move(point(px(40.0), px(8.0)));
        app.run_until_parked();
        window.draw();
        let before = window.read(|view, _| view.renders());
        for x in (45..=130).step_by(5) {
            window.simulate_mouse_move(point(px(x as f32), px(8.0)));
            app.run_until_parked();
            window.draw();
        }
        window.read(|view, _| view.renders()) - before
    };
    let (plain, carded) = (along(false), along(true));
    eprintln!("[measure] page renders over 18 moves along a link: {plain} plain, {carded} with a card");
    assert_eq!(carded, plain);
}

#[test]
fn a_hover_card_does_not_open_before_its_delay() {
    let (app, mut window) = open(hover_card_page());
    settle(&app, &mut window, shows("Elsewhere"));
    window.simulate_mouse_move(point(px(10.0), px(8.0)));
    settle(&app, &mut window, |view| view.hover_card_waiting(1));
    app.advance_clock(crate::page::view::hover_card_view::OPEN_DELAY / 2);
    app.run_until_parked();
    window.draw();
    assert!(!window.read(|view, _| view.hover_card_shown(1)), "the card opened half way through the delay");
    assert!(window.read(|view, _| view.hover_card_waiting(1)));
    app.advance_clock(crate::page::view::hover_card_view::OPEN_DELAY / 2);
    settle(&app, &mut window, |view| view.hover_card_shown(1));
}

#[test]
fn leaving_before_the_delay_ends_cancels_the_card() {
    let (app, mut window) = open(hover_card_page());
    settle(&app, &mut window, shows("Elsewhere"));
    window.simulate_mouse_move(point(px(10.0), px(8.0)));
    settle(&app, &mut window, |view| view.hover_card_waiting(1));
    app.advance_clock(crate::page::view::hover_card_view::OPEN_DELAY / 2);
    window.simulate_mouse_move(point(px(400.0), px(280.0)));
    settle(&app, &mut window, |view| !view.hover_card_waiting(1));
    // Well past the end of the first wait: it opens nothing.
    app.advance_clock(crate::page::view::hover_card_view::OPEN_DELAY * 2);
    app.run_until_parked();
    window.draw();
    assert!(!window.read(|view, _| view.hover_card_shown(1)), "a cancelled wait opened the card");
}

#[test]
fn a_press_on_the_trigger_during_the_wait_leaves_no_card_open() {
    let (app, mut window) = open(hover_card_page());
    settle(&app, &mut window, shows("Elsewhere"));
    window.simulate_mouse_move(point(px(400.0), px(280.0)));
    settle(&app, &mut window, |view| !view.hover_card_shown(1));
    window.simulate_mouse_move(point(px(10.0), px(8.0)));
    settle(&app, &mut window, |view| view.hover_card_waiting(1));
    // What the press opens takes the pointer off the trigger with no leave sent: the wait must not outlive it.
    window.simulate_event(gpui::MouseDownEvent {
        button: MouseButton::Left,
        position: point(px(10.0), px(8.0)),
        modifiers: gpui::Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    });
    settle(&app, &mut window, |view| !view.hover_card_waiting(1));
    app.advance_clock(crate::page::view::hover_card_view::OPEN_DELAY * 2);
    app.run_until_parked();
    window.draw();
    assert!(!window.read(|view, _| view.hover_card_shown(1)), "the card opened after a press during its wait");
}

#[test]
fn a_press_on_the_trigger_closes_an_open_card() {
    let (app, mut window) = open(hover_card_page());
    settle(&app, &mut window, shows("Elsewhere"));
    window.simulate_mouse_move(point(px(400.0), px(280.0)));
    settle(&app, &mut window, |view| !view.hover_card_shown(1));
    window.simulate_mouse_move(point(px(10.0), px(8.0)));
    app.advance_clock(crate::page::view::hover_card_view::OPEN_DELAY);
    settle(&app, &mut window, |view| view.hover_card_shown(1));
    window.simulate_event(gpui::MouseDownEvent {
        button: MouseButton::Left,
        position: point(px(10.0), px(8.0)),
        modifiers: gpui::Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    });
    settle(&app, &mut window, |view| !view.hover_card_shown(1));
}

/// A page of one `Code` node.
fn code_page(language: &'static str, code: &'static str) -> String {
    fake::page("page", move |_| {
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Code", "props": { "code": code, "language": language } }] })
    })
}

/// A `Code` node with a language is coloured by the app on a thread of its own, once, and the page draws it again when
/// the colours are ready; one in a language with no grammar is kept as having none.
#[test]
fn a_code_node_is_highlighted_off_the_window_thread_by_its_language() {
    let code = "let answer = 42; // the question\nfn f() {}";
    let (app, mut window) = open(code_page("rust", code));
    settle(&app, &mut window, |_| PageView::first_line_colours("rust", code).is_some());
    let colours = PageView::first_line_colours("rust", code).unwrap();
    assert!(colours.iter().collect::<std::collections::HashSet<_>>().len() > 1, "{colours:?}");

    let plain = "let answer = 42;";
    let (app, mut window) = open(code_page("no-such-language", plain));
    settle(&app, &mut window, |_| PageView::first_line_colours("no-such-language", plain).is_some());
    assert_eq!(PageView::first_line_colours("no-such-language", plain), Some(Vec::new()));
}

/// Dragging over a `Code` block selects its text, across its lines, as it does a paragraph's.
#[test]
fn dragging_over_a_code_block_selects_its_text() {
    let (app, mut window) = open(code_page("no-such-language", "let a = 1;\nlet b = 2;"));
    settle(&app, &mut window, |view| view.text().contains("let b"));
    drag(&mut window, point(px(20.0), px(14.0)), point(px(300.0), px(30.0)));
    let selected = window.read(|view, _| view.selected_text()).unwrap_or_default();
    assert!(selected.ends_with("1;\nlet b = 2;"), "{selected:?}");
}

/// A copy of a code block's lines keeps their indent, which the block draws as a margin so a wrapped line stays under it.
#[test]
fn a_copy_of_code_lines_keeps_their_indent() {
    let (app, mut window) = open(code_page("no-such-language", "fn a() {\n    let x = 1;\n}"));
    settle(&app, &mut window, |view| view.text().contains("let x"));
    drag(&mut window, point(px(20.0), px(14.0)), point(px(300.0), px(30.0)));
    let selected = window.read(|view, _| view.selected_text()).unwrap_or_default();
    assert!(selected.ends_with("\n    let x = 1;"), "{selected:?}");
}

/// An empty line in a code block copies as an empty line: it was drawn, and copied, as a space.
#[test]
fn a_copy_of_code_lines_keeps_an_empty_line_empty() {
    let (app, mut window) = open(code_page("no-such-language", "one\n\ntwo"));
    settle(&app, &mut window, |view| view.text().contains("two"));
    drag(&mut window, point(px(14.0), px(14.0)), point(px(300.0), px(52.0)));
    let selected = window.read(|view, _| view.selected_text()).unwrap_or_default();
    assert!(selected.ends_with("\n\ntwo"), "{selected:?}");
}

/// A long line of a block that scrolls sideways runs on past what shows of it: a drag past the block's edge takes all of
/// the line, not only as far as the pointer is over the part out of sight.
#[test]
fn a_drag_past_the_edge_of_a_block_that_scrolls_sideways_takes_the_whole_line() {
    let line = "curl -fsSL https://example.com/a/long/path/to/a/script/that/does/not/fit/in/the/block.sh | sh -s -- --every --flag --there --is";
    let (app, mut window) = open(fake::page("page", move |_| {
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Stack", "props": { "width": 300 }, "children": [
                { "id": 2, "type": "Code", "props": { "code": line, "scroll": true } }] }] })
    }));
    settle(&app, &mut window, |view| view.text().contains("curl"));
    // Over the part in sight, it takes only as far as the pointer.
    drag(&mut window, point(px(14.0), px(14.0)), point(px(150.0), px(14.0)));
    let selected = window.read(|view, _| view.selected_text()).unwrap_or_default();
    assert!(!selected.is_empty() && selected.len() < 60, "{selected:?}");
    drag(&mut window, point(px(14.0), px(14.0)), point(px(330.0), px(14.0)));
    let selected = window.read(|view, _| view.selected_text()).unwrap_or_default();
    assert!(selected.ends_with("--there --is") && line.ends_with(&selected), "{selected:?}");
    // And back past its start, all before where the drag began.
    drag(&mut window, point(px(150.0), px(14.0)), point(px(0.0), px(14.0)));
    let selected = window.read(|view, _| view.selected_text()).unwrap_or_default();
    assert!(selected.starts_with("curl"), "{selected:?}");
}

/// A long line of a block that scrolls was cut off at the block's edge with no way to the rest of it: the box took its
/// lines to be as wide as itself. A swipe sideways over it moves only the block, up to the line's end, and one up or down
/// only what holds it.
#[test]
fn a_code_block_scrolls_sideways_to_its_lines_end_and_leaves_the_wheel_up_and_down_to_the_page() {
    let line = "curl -fsSL https://example.com/a/long/path/to/a/script/that/does/not/fit/in/the/block.sh | sh -s -- --every --flag --there --is";
    let (app, mut window) = open(fake::page("page", move |_| {
        let rows: Vec<Value> = (0..60).map(|at| json!({ "id": 10 + at, "type": "Text", "children": [text_node(100 + at, &format!("Row {at}"))] })).collect();
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Scroll", "props": {}, "children": [
                { "id": 2, "type": "Stack", "props": { "width": 300 }, "children": [
                    { "id": 3, "type": "Code", "props": { "code": format!("short\n{line}"), "scroll": true } }] },
                { "id": 4, "type": "Stack", "children": rows }] }] })
    }));
    settle(&app, &mut window, |view| view.text().contains("curl") && view.text().contains("Row 59"));
    let text = |window: &View| window.read(|view, _| view.text_bounds("curl")).unwrap();
    let first = text(&window);
    let wheel = |window: &mut View, x: f32, y: f32| {
        window.simulate_scroll(point(px(100.0), px(30.0)), point(px(x), px(y)));
        window.draw();
    };
    wheel(&mut window, -120.0, 0.0);
    assert_eq!(text(&window).origin, point(first.left() - px(120.0), first.top()), "sideways only");
    wheel(&mut window, -100_000.0, 0.0);
    let right = text(&window).right();
    assert!(right > px(200.0) && right < px(320.0), "its end is in sight: {right:?}");
    assert_eq!(text(&window).top(), first.top());
    let left = text(&window).left();
    wheel(&mut window, 0.0, -20.0);
    assert_eq!(text(&window).origin, point(left, first.top() - px(20.0)), "up and down only");
    wheel(&mut window, 0.0, 20.0);
    wheel(&mut window, 100_000.0, 0.0);
    assert_eq!(text(&window).origin, first.origin, "and back");
}

/// A table wider than its place moved sideways as you scrolled up or down over it.
#[test]
fn a_wide_table_leaves_the_wheel_up_and_down_to_the_page() {
    let long = "a cell of words that keeps its column wide, as a sentence does";
    let (app, mut window) = open(fake::page("page", move |_| {
        let row = |id: usize| json!({ "id": id, "type": "Row", "children": (1..=8).map(|at| json!({ "id": id + at * 2, "type": "Text", "children": [text_node(id + at * 2 + 1, &format!("{at} {long}"))] })).collect::<Vec<_>>() });
        let rows: Vec<Value> = (0..60).map(|at| json!({ "id": 500 + at, "type": "Text", "children": [text_node(600 + at, &format!("Row {at}"))] })).collect();
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Scroll", "props": {}, "children": [
                { "id": 3, "type": "Stack", "props": { "width": 300 }, "children": [{ "id": 2, "type": "Table", "props": {}, "children": [row(100), row(200)] }] },
                { "id": 4, "type": "Stack", "children": rows }] }] })
    }));
    settle(&app, &mut window, |view| view.text().contains("8 a cell") && view.text().contains("Row 59"));
    let cell = |window: &View| window.read(|view, _| view.text_bounds("2 a cell")).unwrap().origin;
    let first = cell(&window);
    window.simulate_scroll(point(px(100.0), px(40.0)), point(px(0.0), px(-20.0)));
    window.draw();
    assert_eq!(cell(&window), point(first.x, first.y - px(20.0)));
    window.simulate_scroll(point(px(100.0), px(40.0)), point(px(-50.0), px(0.0)));
    window.draw();
    assert_eq!(cell(&window), point(first.x - px(50.0), first.y - px(20.0)));
}

/// A draft as a chat's reply draws it: a paragraph with bold words and code in it, a list, a block of code under its
/// language, which can't be selected, and words after it.
fn draft_page() -> String {
    let words = |id: usize, pieces: Value| json!({ "id": id, "type": "Text", "props": { "grow": true }, "children": pieces });
    let bold = |id: usize, text: &str| json!({ "id": id, "type": "Text", "props": { "weight": "strong" }, "children": [text_node(id + 1, text)] });
    let mono = |id: usize, text: &str| json!({ "id": id, "type": "Text", "props": { "mono": true }, "children": [text_node(id + 1, text)] });
    let item = |id: usize, mark: &str, said: Value| json!({ "id": id, "type": "Row", "props": { "gap": "s" }, "children": [{ "id": id + 1, "type": "Text", "children": [text_node(id + 2, mark)] }, said] });
    fake::page("page", move |_| {
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Stack", "props": { "gap": "m" }, "children": [
            words(10, json!([text_node(11, "Thanks! "), bold(12, "Don't restart"), text_node(14, " it. Type "), mono(15, "reboot"), text_node(17, ".")])),
            words(20, json!([text_node(21, "Then:")])),
            item(30, "1.", words(33, json!([text_node(34, "Press "), bold(35, "Enable")]))),
            item(40, "2.", words(43, json!([text_node(44, "Paste this:")]))),
            { "id": 50, "type": "Text", "props": { "select": false }, "children": [text_node(51, "sh")] },
            { "id": 52, "type": "Code", "props": { "code": "clear\n  echo 8 > es_ch\n\ngrep . es_*", "language": "sh", "scroll": true } },
            words(60, json!([text_node(61, "You want "), mono(62, "es_ch:8")])) ] }] })
    })
}

/// A selection over a code block and the words around it copied as plain lines, so pasted it was no code any more.
#[test]
fn a_copy_of_code_with_words_around_it_is_markdown_and_one_inside_a_block_is_the_code() {
    let (app, mut window) = open(draft_page());
    settle(&app, &mut window, |view| view.text().contains("You want"));
    let at = |window: &View, words: &str| window.read(|view, _| view.line_bounds(words)).unwrap_or_else(|| panic!("{words} wasn't drawn"));
    let (first, last) = (at(&window, "Thanks"), at(&window, "You want"));
    drag(&mut window, point(first.left(), first.center().y), point(last.right() - px(1.0), last.center().y));
    let selected = window.read(|view, _| view.selected_text()).unwrap_or_default();
    assert_eq!(selected, "Thanks! **Don't restart** it. Type `reboot`.\n\nThen:\n1. Press **Enable**\n2. Paste this:\n```sh\nclear\n  echo 8 > es_ch\n\ngrep . es_*\n```\nYou want `es_ch:8`");
    // Inside the block, the code to run.
    let (first, last) = (at(&window, "clear"), at(&window, "grep"));
    drag(&mut window, point(first.left(), first.center().y), point(last.right() - px(1.0), last.center().y));
    let selected = window.read(|view, _| view.selected_text()).unwrap_or_default();
    assert_eq!(selected, "clear\n  echo 8 > es_ch\n\ngrep . es_*");
    // And words without code stay plain.
    let (first, last) = (at(&window, "Thanks"), at(&window, "Then"));
    drag(&mut window, point(first.left(), first.center().y), point(last.right() - px(1.0), last.center().y));
    let selected = window.read(|view, _| view.selected_text()).unwrap_or_default();
    assert_eq!(selected, "Thanks! Don't restart it. Type reboot.\nThen:");
}

/// A reply as a chat draws it: a heading, quotes one after another with bold names in them, a list in one, a nested list
/// and a table.
fn markdown_page() -> String {
    let words = |id: usize, pieces: Value| json!({ "id": id, "type": "Text", "props": { "grow": true }, "children": pieces });
    let bold = |id: usize, text: &str| json!({ "id": id, "type": "Text", "props": { "weight": "strong" }, "children": [text_node(id + 1, text)] });
    let mono = |id: usize, text: &str| json!({ "id": id, "type": "Text", "props": { "mono": true }, "children": [text_node(id + 1, text)] });
    let item = move |id: usize, depth: usize, mark: &str, said: &str| json!({ "id": id, "type": "Row", "props": { "gap": "s" }, "children": [
        { "id": id + 1, "type": "Stack", "props": { "width": depth * 16 } }, { "id": id + 2, "type": "Text", "children": [text_node(id + 3, mark)] }, words(id + 4, json!([text_node(id + 5, said)]))] });
    let quote = |id: usize, inner: Value| json!({ "id": id, "type": "Stack", "props": { "quote": true }, "children": [{ "id": id + 1, "type": "Stack", "props": { "gap": "xs" }, "children": inner }] });
    let cell = |id: usize, said: &str| json!({ "id": id, "type": "Text", "props": { "grow": true }, "children": [text_node(id + 1, said)] });
    fake::page("page", move |_| {
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Stack", "props": { "gap": "m", "markdown": true }, "children": [
            { "id": 2, "type": "Stack", "children": [{ "id": 3, "type": "Text", "props": { "weight": "strong", "size": "field" }, "children": [text_node(4, "Answers")] }] },
            quote(10, json!([words(12, json!([bold(13, "First"), text_node(15, ": run "), mono(16, "make"), text_node(18, ".")])), item(20, 0, "1.", "Open it"), item(30, 0, "2.", "Close it")])),
            quote(40, json!([words(42, json!([bold(43, "Second"), text_node(45, ": fine.")])), words(46, json!([text_node(47, "Again.")]))])),
            words(50, json!([text_node(51, "Then:")])),
            { "id": 52, "type": "Stack", "props": { "gap": "xs" }, "children": [item(60, 0, "\u{2022}", "One"), item(70, 1, "\u{2022}", "Two"), item(80, 0, "\u{2022}", "Three")] },
            { "id": 90, "type": "Row", "children": [cell(91, "Name"), cell(93, "Size")] },
            { "id": 95, "type": "Row", "children": [cell(96, "Logs"), cell(98, "2 GB")] },
            words(100, json!([text_node(101, "Done.")])) ] }] })
    })
}

/// A copy of a reply lost its bold words, code, quotes and the lines between them, unless it took in a block of code.
#[test]
fn a_copy_of_markdown_is_markdown() {
    let (app, mut window) = open(markdown_page());
    settle(&app, &mut window, |view| view.text().contains("Done."));
    let at = |window: &View, words: &str| window.read(|view, _| view.line_bounds(words)).unwrap_or_else(|| panic!("{words} wasn't drawn"));
    let copied = |window: &mut View, from: &str, to: &str| {
        let (first, last) = (at(window, from), at(window, to));
        drag(window, point(first.left(), first.center().y), point(last.right() - px(1.0), last.center().y));
        window.read(|view, _| view.selected_text()).unwrap_or_default()
    };
    let all = [
        "## Answers", "", "**First**: run `make`.", "1. Open it", "2. Close it", "", "**Second**: fine.", "", "Again.", "", "Then:", "- One", "   - Two", "- Three", "",
        "| Name | Size |", "| --- | --- |", "| Logs | 2 GB |", "", "Done.",
    ];
    assert_eq!(copied(&mut window, "Answers", "Done."), all.join("\n"));
    // One line is Markdown as well, and a bold word alone is the word.
    assert_eq!(copied(&mut window, "First", "First"), "**First**: run `make`.");
    let line = at(&window, "Second");
    drag(&mut window, point(line.left(), line.center().y), point(line.left() + px(20.0), line.center().y));
    let word = window.read(|view, _| view.selected_text()).unwrap_or_default();
    assert!(!word.is_empty() && "Second".starts_with(&word), "{word:?}");
}

/// A stack with `onContextMenu` of two 40 point blocks and a `Code`, over a line that says what the page heard.
fn context_menu_page() -> String {
    let mut heard = "nothing".to_owned();
    fake::page("page", move |event| {
        if let Some(("1:onContextMenu", payload)) = event {
            heard = format!(
                "x={} y={} child={} code={}",
                payload["x"].as_f64().unwrap(),
                payload["y"].as_f64().unwrap(),
                payload["child"],
                payload["code"]["text"].as_str().map_or("none".to_owned(), |text| format!("{}:{}", text.lines().next().unwrap(), payload["code"]["isBlock"])),
            );
        }
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Stack", "props": { "onContextMenu": "1:onContextMenu" }, "children": [
                { "id": 2, "type": "Skeleton", "props": { "height": 40 } },
                { "id": 3, "type": "Skeleton", "props": { "height": 40 } },
                { "id": 4, "type": "Code", "props": { "code": "let a = 1;\nlet b = 2;\nlet c = 3;" } }] },
            text(5, 6, format!("Heard {heard}."))] })
    })
}

/// The right button pressed and let go at `at`.
fn right_click(window: &mut View, at: gpui::Point<gpui::Pixels>) {
    window.simulate_mouse_move(at);
    window.simulate_event(gpui::MouseDownEvent { button: MouseButton::Right, position: at, modifiers: Default::default(), click_count: 1, first_mouse: false });
    window.simulate_event(gpui::MouseUpEvent { button: MouseButton::Right, position: at, modifiers: Default::default(), click_count: 1 });
}

/// A right press in a stack with `onContextMenu` tells the page where it was and which child was under it, and a `Code`
/// under it adds its text.
#[test]
fn a_right_click_in_a_stack_with_on_context_menu_tells_the_page_the_child_and_what_it_hit() {
    let (app, mut window) = open(context_menu_page());
    settle(&app, &mut window, shows("Heard nothing."));
    // A left click is not one.
    window.simulate_click(point(px(10.0), px(60.0)), MouseButton::Left);
    nothing_happens(&app);
    assert!(!window.read(|view, _| view.text().contains("x=")));
    // The second block.
    right_click(&mut window, point(px(10.0), px(60.0)));
    settle(&app, &mut window, shows("Heard x=10 y=60 child=1 code=none."));
    // The code block, the third child: its whole text, as a block.
    right_click(&mut window, point(px(20.0), px(120.0)));
    settle(&app, &mut window, shows("Heard x=20 y=120 child=2 code=let a = 1;:true."));
}

/// A line with a link in it, in a stack with `onContextMenu`, over a line that says what the page heard.
fn link_menu_page() -> String {
    link_menu_page_to("https://example.com/docs")
}

/// `link_menu_page`, its link to `href`.
fn link_menu_page_to(href: &'static str) -> String {
    let mut heard = "nothing".to_owned();
    fake::page("page", move |event| {
        if let Some(("1:onContextMenu", payload)) = event {
            heard = format!("link={} text={}", payload["link"]["href"].as_str().unwrap_or("none"), payload["link"]["text"].as_str().unwrap_or("none"));
        }
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Stack", "props": { "onContextMenu": "1:onContextMenu" }, "children": [
                { "id": 2, "type": "Text", "children": [
                    { "id": 3, "type": "Text", "props": { "href": href, "onClick": "3:onClick" }, "children": [text_node(4, "the docs")] },
                    text_node(5, " and more words after it")] }] },
            text(6, 7, format!("Heard {heard}."))] })
    })
}

/// A right-click on a link in a line tells the page its address and its words; one beside it doesn't.
#[test]
fn a_right_click_on_a_link_tells_the_page_its_address() {
    let (app, mut window) = open(link_menu_page());
    settle(&app, &mut window, shows("Heard nothing."));
    right_click(&mut window, point(px(20.0), px(8.0)));
    settle(&app, &mut window, shows("Heard link=https://example.com/docs text=the docs."));
    right_click(&mut window, point(px(160.0), px(8.0)));
    settle(&app, &mut window, shows("Heard link=none text=none."));
}

/// A right-click on a file a chat's reply names told the page nothing, so its menu couldn't show the file in Finder: a link
/// keeps the absolute path of a local file as its address too.
#[test]
fn a_right_click_on_a_file_link_tells_the_page_its_path() {
    let (app, mut window) = open(link_menu_page_to("/work/shop/src/cart.ts"));
    settle(&app, &mut window, shows("Heard nothing."));
    right_click(&mut window, point(px(20.0), px(8.0)));
    settle(&app, &mut window, shows("Heard link=/work/shop/src/cart.ts text=the docs."));
}

/// A link in a line shows its address as a tooltip once the pointer rests on it, and none beside it.
#[test]
fn a_link_shows_its_address_as_a_tooltip_when_the_pointer_rests_on_it() {
    let (app, mut window) = open(link_menu_page());
    settle(&app, &mut window, shows("Heard nothing."));
    let shown = |app: &TestApp, window: &mut View, at: gpui::Point<gpui::Pixels>| {
        window.simulate_mouse_move(at);
        for _ in 0..3 {
            app.advance_clock(Duration::from_millis(300));
            app.run_until_parked();
            window.draw();
        }
        window.update(|_, window, _| crate::ui::tooltip_shown_in(window.window_handle().window_id()))
    };
    assert!(!shown(&app, &mut window, point(px(160.0), px(8.0))), "a tooltip beside the link");
    assert!(shown(&app, &mut window, point(px(20.0), px(8.0))), "no tooltip on the link");
}

/// A `PopupMenu` over the page with two items and a close handler.
fn popup_menu_page() -> String {
    let mut heard = "nothing".to_owned();
    fake::page("page", move |event| {
        if let Some((handler, _)) = event {
            heard = handler.to_owned();
        }
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            text(1, 2, format!("Heard {heard}.")),
            { "id": 3, "type": "PopupMenu", "props": { "x": 100, "y": 100, "onClose": "3:onClose" }, "children": [
                { "id": 4, "type": "Button", "props": { "onClick": "4:onCopy", "description": "Puts it on the clipboard" }, "children": [text_node(5, "Copy link")] },
                { "id": 6, "type": "Button", "props": { "onClick": "6:onOpen" }, "children": [text_node(7, "Open")] }] }] })
    })
}

/// A `PopupMenu` draws its items, a click on one sends its `onClick`, and Escape sends `onClose`.
#[test]
fn a_popup_menu_draws_its_items_sends_a_click_on_one_and_hears_escape() {
    let (app, mut window) = open(popup_menu_page());
    settle(&app, &mut window, shows("Copy link"));
    assert!(window.read(|view, _| view.text().contains("Open")));
    // Inside the first item, under the menu's corner at (100, 100).
    window.simulate_click(point(px(130.0), px(118.0)), MouseButton::Left);
    settle(&app, &mut window, shows("Heard 4:onCopy."));
    key(&mut window, "escape");
    settle(&app, &mut window, shows("Heard 3:onClose."));
}

/// The arrow keys, a typed letter and Enter pick a `PopupMenu`'s item.
#[test]
fn a_popup_menu_s_items_are_picked_with_the_keys() {
    let (app, mut window) = open(popup_menu_page());
    settle(&app, &mut window, shows("Copy link"));
    key(&mut window, "down");
    key(&mut window, "enter");
    settle(&app, &mut window, shows("Heard 4:onCopy."));
    key(&mut window, "o->o");
    key(&mut window, "enter");
    settle(&app, &mut window, shows("Heard 6:onOpen."));
}

/// A press outside a `PopupMenu` sends `onClose`.
#[test]
fn a_press_outside_a_popup_menu_sends_its_on_close() {
    let (app, mut window) = open(popup_menu_page());
    settle(&app, &mut window, shows("Copy link"));
    window.simulate_click(point(px(600.0), px(400.0)), MouseButton::Left);
    settle(&app, &mut window, shows("Heard 3:onClose."));
}

/// A line of words in a stack with `onContextMenu`, over a line that says what the page heard: which handler, and the
/// selection the right-click carried.
fn selection_page() -> String {
    let mut heard = "nothing".to_owned();
    fake::page("page", move |event| {
        if let Some((handler, payload)) = event {
            heard = format!("{handler} selection={}", payload["selection"]["text"].as_str().unwrap_or("none"));
        }
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Stack", "props": { "onContextMenu": "1:onContextMenu" }, "children": [
                { "id": 2, "type": "Text", "children": [
                    { "id": 3, "type": "Text", "props": { "onClick": "3:onClick" }, "children": [text_node(4, "the docs")] },
                    text_node(5, " and more words after it")] },
                text(6, 7, "alpha beta gamma delta".into())] },
            text(8, 9, format!("Heard {heard}."))] })
    })
}

/// The left button pressed at `from`, dragged to `to` and let go.
fn drag(window: &mut View, from: gpui::Point<gpui::Pixels>, to: gpui::Point<gpui::Pixels>) {
    window.simulate_mouse_move(from);
    window.simulate_event(gpui::MouseDownEvent { button: MouseButton::Left, position: from, modifiers: Default::default(), click_count: 1, first_mouse: false });
    window.simulate_event(gpui::MouseMoveEvent { position: to, pressed_button: Some(MouseButton::Left), modifiers: Default::default() });
    window.simulate_event(gpui::MouseUpEvent { button: MouseButton::Left, position: to, modifiers: Default::default(), click_count: 1 });
}

/// Dragging over a line selects its words, and a right-click in the stack sends them with the press.
#[test]
fn a_right_click_after_dragging_over_words_sends_them_as_the_selection() {
    let (app, mut window) = open(selection_page());
    settle(&app, &mut window, shows("Heard nothing."));
    // The second line, from its left edge to well past its end, takes all of it.
    drag(&mut window, point(px(0.0), px(30.0)), point(px(500.0), px(30.0)));
    assert_eq!(window.read(|view, _| view.selected_text()).as_deref(), Some("alpha beta gamma delta"));
    right_click(&mut window, point(px(500.0), px(30.0)));
    settle(&app, &mut window, shows("Heard 1:onContextMenu selection=alpha beta gamma delta."));
    // A press elsewhere lets go of it.
    window.simulate_click(point(px(300.0), px(200.0)), MouseButton::Left);
    assert_eq!(window.read(|view, _| view.selected_text()), None);
    right_click(&mut window, point(px(500.0), px(30.0)));
    settle(&app, &mut window, shows("Heard 1:onContextMenu selection=none."));
}

/// Dragging from one line into the next selects the end of the first and the start of the second, a line apart.
#[test]
fn dragging_from_one_line_into_the_next_selects_across_them() {
    let (app, mut window) = open(selection_page());
    settle(&app, &mut window, shows("Heard nothing."));
    drag(&mut window, point(px(150.0), px(8.0)), point(px(40.0), px(30.0)));
    let selected = window.read(|view, _| view.selected_text()).unwrap_or_default();
    let (first, second) = selected.split_once('\n').unwrap_or_else(|| panic!("two lines: {selected:?}"));
    assert!(first.ends_with("after it") && !second.is_empty() && "alpha beta gamma delta".starts_with(second), "{selected:?}");
    // Dragged back up past the first line's start, it takes the whole of the first line and nothing of the second.
    drag(&mut window, point(px(40.0), px(30.0)), point(px(0.0), px(0.0)));
    let selected = window.read(|view, _| view.selected_text()).unwrap_or_default();
    assert!(selected.ends_with("the docs and more words after it") || selected.starts_with("the docs"), "{selected:?}");
}

/// A double press selects the word under it.
#[test]
fn a_double_press_selects_a_word() {
    let (app, mut window) = open(selection_page());
    settle(&app, &mut window, shows("Heard nothing."));
    let at = point(px(3.0), px(30.0));
    window.simulate_mouse_move(at);
    window.simulate_event(gpui::MouseDownEvent { button: MouseButton::Left, position: at, modifiers: Default::default(), click_count: 2, first_mouse: false });
    assert_eq!(window.read(|view, _| view.selected_text()).as_deref(), Some("alpha"));
}

/// A press and release on a clickable span without moving is a click, and selects nothing.
#[test]
fn a_plain_click_on_a_clickable_span_still_clicks_and_selects_nothing() {
    let (app, mut window) = open(selection_page());
    settle(&app, &mut window, shows("Heard nothing."));
    window.simulate_mouse_move(point(px(10.0), px(8.0)));
    window.simulate_click(point(px(10.0), px(8.0)), MouseButton::Left);
    settle(&app, &mut window, shows("Heard 3:onClick selection=none."));
    assert_eq!(window.read(|view, _| view.selected_text()), None);
}

/// A row that is a button, its words with a link in them, as a chat's progress notes are: a click on the words is the row's, a
/// click on the link is the link's alone, and a drag over the words selects them.
#[test]
fn a_clickable_rows_link_and_a_drag_over_its_words_do_not_click_the_row() {
    let mut heard = Vec::new();
    let (app, mut window) = open(fake::page("page", move |event| {
        heard.extend(event.map(|(handler, _)| handler.to_owned()));
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "ListButton", "props": { "onClick": "1:row" }, "children": [
                { "id": 2, "type": "Text", "props": { "grow": true }, "children": [
                    { "id": 3, "type": "Text", "props": { "href": "src/cart.ts", "onClick": "3:link" }, "children": [text_node(4, "src/cart.ts")] },
                    text_node(5, " rounds each line first")] }] },
            text(8, 9, format!("Heard {}.", heard.join(" then ")))] })
    }));
    settle(&app, &mut window, shows("Heard ."));
    let (link, words, end) = (point(px(20.0), px(14.0)), point(px(140.0), px(14.0)), point(px(190.0), px(14.0)));
    drag(&mut window, words, end);
    assert!(window.read(|view, _| view.selected_text()).is_some());
    click(&mut window, (f32::from(link.x), f32::from(link.y)));
    settle(&app, &mut window, |view| view.text().contains("link"));
    click(&mut window, (f32::from(words.x), f32::from(words.y)));
    settle(&app, &mut window, |view| view.text().contains("row"));
    let said = window.read(|view, _| view.text());
    assert!(said.contains("Heard 3:link then 1:row."), "{said}");
}

/// A trackpad's tap: the press and the release at `at` come together, with no frame drawn between them.
fn tap(window: &mut View, at: gpui::Point<gpui::Pixels>) {
    tap_with(window, at, Default::default());
}

/// `tap` with `modifiers` held.
fn tap_with(window: &mut View, at: gpui::Point<gpui::Pixels>, modifiers: gpui::Modifiers) {
    window.simulate_mouse_move(at);
    // Deferred, so the page isn't held while the events reach it.
    window.update(|_, window, cx| {
        window.defer(cx, move |window, cx| {
            let down = gpui::MouseDownEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1, first_mouse: false };
            window.dispatch_event(gpui::PlatformInput::MouseDown(down), cx);
            let up = gpui::MouseUpEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1 };
            window.dispatch_event(gpui::PlatformInput::MouseUp(up), cx);
        })
    });
}

/// A tap on a clickable span clicks it, as a press and a later release do: a chat's links did nothing when tapped.
#[test]
fn a_tap_on_a_clickable_span_clicks_it() {
    let (app, mut window) = open(selection_page());
    settle(&app, &mut window, shows("Heard nothing."));
    tap(&mut window, point(px(10.0), px(8.0)));
    settle(&app, &mut window, shows("Heard 3:onClick selection=none."));
}

/// A clickable span in a line and a clickable text on its own, over what the page heard and whether ⌘ was held.
fn command_page() -> String {
    let mut heard = "nothing".to_owned();
    fake::page("page", move |event| {
        if let Some((handler, payload)) = event {
            heard = format!("{handler} meta={}", payload["metaKey"]);
        }
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Text", "children": [
                { "id": 2, "type": "Text", "props": { "onClick": "2:onClick" }, "children": [text_node(3, "src/cart.ts")] },
                text_node(4, " is the file")] },
            { "id": 5, "type": "Text", "props": { "onClick": "5:onClick" }, "children": [text_node(6, "notes.md")] },
            text(7, 8, format!("Heard {heard}."))] })
    })
}

/// A click on a text tells the page whether ⌘ was held, so a file link opens in the editor on a ⌘-click.
#[test]
fn a_click_on_a_text_tells_the_page_whether_command_was_held() {
    let (app, mut window) = open(command_page());
    settle(&app, &mut window, shows("Heard nothing."));
    let command = gpui::Modifiers { platform: true, ..Default::default() };
    let span = window.read(|view, _| view.line_bounds("src/cart.ts")).expect("the line");
    tap_with(&mut window, point(span.left() + px(10.0), span.center().y), command);
    settle(&app, &mut window, shows("Heard 2:onClick meta=true."));
    tap(&mut window, point(span.left() + px(10.0), span.center().y));
    settle(&app, &mut window, shows("Heard 2:onClick meta=false."));
    let alone = window.read(|view, _| view.line_bounds("notes.md")).expect("the text");
    tap_with(&mut window, point(alone.left() + px(10.0), alone.center().y), command);
    settle(&app, &mut window, shows("Heard 5:onClick meta=true."));
}

/// A line with Wings' links in it, an issue key, and a span the page made clickable, over what the page heard.
fn linked_page() -> String {
    let mut heard = "nothing".to_owned();
    fake::page("page", move |event| {
        if let Some((handler, _)) = event {
            heard = handler.to_owned();
        }
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Text", "props": { "links": true }, "children": [
                { "id": 2, "type": "Text", "props": { "onClick": "2:onClick" }, "children": [text_node(3, "the docs")] },
                text_node(4, " and ABC-12 after it")] },
            text(5, 6, format!("Heard {heard}."))] })
    })
}

/// In a line that has Wings' links, a tap on one opens it and a tap on the page's own clickable span clicks that.
#[test]
fn a_tap_on_a_wings_link_or_a_clickable_span_beside_it_clicks_it() {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let opened = Arc::new(std::sync::Mutex::new(Vec::new()));
    let link = wings_plugins::manifest::Link {
        id: "issue".into(),
        title: "Issue".into(),
        pattern: "[A-Z]{1,3}-[0-9]{1,9}".into(),
        view: "issue".into(),
        arg: "key".into(),
        url: false,
    };
    let rules = Arc::new(vec![wings_plugins::links::Rule::new("tasks", &link, None).unwrap()]);
    let heard = opened.clone();
    app.update(|cx| {
        cx.set_global(super::links::PageLinks {
            rules,
            generation: 1,
            open: std::rc::Rc::new(move |target: super::links::LinkTarget, _: &mut gpui::Window, _: &mut gpui::App| {
                heard.lock().unwrap().push(target.text)
            }),
        })
    });
    let host = hosted(&mut app);
    let source = linked_page();
    let mut window = app.open_window(move |_, cx| PageView::in_plugin(&host, &source, cx));
    settle(&app, &mut window, shows("Heard nothing."));
    let line = window.read(|view, _| view.line_bounds("the docs")).expect("the line");
    tap(&mut window, point(line.left() + px(10.0), line.center().y));
    settle(&app, &mut window, shows("Heard 2:onClick."));
    // "the docs and " is 13 characters: the key's third letter.
    let at = window.read(|view, _| view.char_position("the docs", 15)).expect("the key");
    tap(&mut window, point(at.x + px(2.0), line.center().y));
    assert_eq!(*opened.lock().unwrap(), ["ABC-12"]);
}

/// Cmd-C with words selected puts them on the clipboard.
#[test]
fn cmd_c_copies_the_selected_words() {
    let (app, mut window) = open(selection_page());
    settle(&app, &mut window, shows("Heard nothing."));
    drag(&mut window, point(px(0.0), px(30.0)), point(px(500.0), px(30.0)));
    key(&mut window, "cmd-c");
    let copied = app.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("alpha beta gamma delta"));
}

/// Words dragged over in a page while its message box has the keyboard, as in a chat, copy with Cmd-C: the selection takes
/// the keyboard from the box, which would take the key and copy nothing.
#[test]
fn cmd_c_copies_words_selected_while_the_message_box_has_the_keyboard() {
    let (app, mut window) = open(fake::page("page", |_| {
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            text(1, 2, "alpha beta gamma delta".into()),
            { "id": 3, "type": "TextInput", "props": { "label": "Message", "onChange": "3:change" } }] })
    }));
    settle(&app, &mut window, shows("alpha beta"));
    let message = window.update(|view, window, cx| {
        let message = view.input_focus("Message", cx).expect("the message box is drawn");
        window.focus(&message, cx);
        message
    });
    window.draw();
    let line = window.read(|view, _| view.line_bounds("alpha beta gamma delta")).expect("the line");
    drag(&mut window, point(line.left() + px(0.5), line.center().y), point(line.right() - px(1.0), line.center().y));
    key(&mut window, "cmd-c");
    let copied = app.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("alpha beta gamma delta"));
}

/// Ids as the plugin SDK makes them: a hash kept under 2^53, so nearly every one has bits over the 40th.
const SDK_IDS: usize = 0x1f_2e3d_4c5b_0000;

/// A conversation as a chat sends it while Claude works, its ids from `base`: `older` messages, a message of two
/// paragraphs, and the line under the conversation, in a following `Scroll`. Each More moves it on a step: a newer
/// message after the two paragraphs, then other words in the line under them, then the oldest message gone, as the
/// chat's window of messages slides.
fn working_chat(base: usize, older: usize) -> String {
    counting(move |heard| {
        let id = |n: usize| base + n;
        let mut items: Vec<Value> = (usize::from(heard >= 3)..older)
            .map(|i| text(id(1_000 + 2 * i), id(1_001 + 2 * i), format!("Older message {i}.")))
            .collect();
        items.push(json!({ "id": id(20), "type": "Stack", "props": { "gap": "m" }, "children": [
            text(id(21), id(22), "alpha beta gamma delta".into()),
            text(id(23), id(24), "epsilon zeta eta theta".into())] }));
        if heard >= 1 {
            items.push(text(id(30), id(31), "A newer message.".into()));
        }
        items.push(text(id(40), id(41), if heard >= 2 { "Calling a tool" } else { "Working" }.into()));
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": id(2), "type": "Scroll", "props": { "follow": "end" }, "children": [
                { "id": id(3), "type": "Stack", "props": { "enter": "rise", "gap": "l" }, "children": items }] },
            { "id": id(4), "type": "Button", "props": { "onClick": "4:onClick" }, "children": [text_node(id(5), "More")] }] })
    })
}

/// A selection over a message stays, drawn and copied whole, as a working chat sends new trees around it: a newer
/// message, other words under it, the oldest message gone. With the plugin SDK's ids, every new tree dropped it.
#[test]
fn a_selection_stays_as_a_working_chat_sends_new_trees_around_it() {
    let mut lost = Vec::new();
    for (base, older) in [(0, 1), (SDK_IDS, 1), (SDK_IDS, 50)] {
        let (app, mut window) = open_narrow(working_chat(base, older), 500.0);
        settle(&app, &mut window, shows("epsilon"));
        draws(&app, &mut window);
        for step in ["a newer message", "other words under it", "the oldest message gone"] {
            let (first, second) = window.read(|view, _| (view.line_bounds("alpha"), view.line_bounds("epsilon")));
            let (first, second) = (first.expect("the first paragraph"), second.expect("the second paragraph"));
            drag(&mut window, point(first.left() + px(40.0), first.center().y), point(second.left() + px(40.0), second.center().y));
            let selected = window.read(|view, _| view.selected_text()).unwrap_or_default();
            assert!(selected.contains("delta\ne"), "{selected:?}");
            let trees = window.read(|view, _| view.trees_sent());
            assert!(window.read(|view, _| view.press("More", 0)));
            settle(&app, &mut window, move |view| view.trees_sent() > trees);
            draws(&app, &mut window);
            let (kept, drawn) = window.read(|view, _| (view.selected_text(), view.highlighted("alpha").is_some()));
            if kept.as_deref() != Some(selected.as_str()) || !drawn {
                lost.push(format!("{step}, ids from {base:#x}, {older} older: {kept:?}, drawn {drawn}"));
            }
        }
    }
    assert!(lost.is_empty(), "the selection was lost after {lost:#?}");
}

/// A paragraph, a bulleted list, a numbered list, a nested one and a table, as the plugin SDK's `markdown` draws them: a
/// list item is a row of a spacer as wide as its depth, its mark and its words; a table row is a row of its cells.
fn formatted_page() -> String {
    fn item(id: usize, depth: u32, mark: &str, words: &str) -> Value {
        json!({ "id": id, "type": "Row", "props": { "gap": "s", "align": "start" }, "children": [
            { "id": id + 1, "type": "Stack", "props": { "width": depth * 16 } },
            { "id": id + 2, "type": "Text", "props": { "tone": "muted" }, "children": [text_node(id + 3, mark)] },
            { "id": id + 4, "type": "Text", "props": { "grow": true }, "children": [text_node(id + 5, words)] }] })
    }
    fn cells(id: usize, cells: [&str; 2]) -> Value {
        json!({ "id": id, "type": "Row", "props": { "gap": "m", "align": "start" }, "children": [
            { "id": id + 1, "type": "Text", "props": { "grow": true }, "children": [text_node(id + 2, cells[0])] },
            { "id": id + 3, "type": "Text", "props": { "grow": true }, "children": [text_node(id + 4, cells[1])] }] })
    }
    let list = |id: usize, items: Vec<Value>| json!({ "id": id, "type": "Stack", "props": { "gap": "xs" }, "children": items });
    let lead = |id: usize, words: &str| json!({ "id": id, "type": "Text", "props": { "grow": true }, "children": [text_node(id + 1, words)] });
    fake::page("page", move |_| {
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Stack", "props": { "gap": "m" }, "children": [
                lead(10, "Bullets:"),
                list(20, vec![item(30, 0, "\u{2022}", "one"), item(40, 0, "\u{2022}", "two")]),
                lead(50, "Numbers:"),
                list(60, vec![item(70, 0, "1.", "first"), item(80, 0, "2.", "second")]),
                lead(90, "Nested:"),
                list(100, vec![item(110, 0, "\u{2022}", "outer"), item(120, 1, "\u{2022}", "inner")]),
                lead(130, "Table:"),
                list(140, vec![cells(150, ["Name", "Value"]), cells(160, ["alpha", "42"])])] }] })
    })
}

/// Copied, a list keeps each item's mark on the line of its words, and a table row its cells on one line: a mark and
/// its words, drawn side by side, were copied as two lines ("•\none").
#[test]
fn a_copy_keeps_a_list_item_s_mark_and_a_table_row_s_cells_on_one_line() {
    let (app, mut window) = open(formatted_page());
    settle(&app, &mut window, shows("Table:"));
    draws(&app, &mut window);
    let copied = |window: &mut View, from: &str, to: &str| {
        let (start, end) = window.read(|view, _| (view.line_bounds(from), view.line_bounds(to)));
        let (start, end) = (start.unwrap_or_else(|| panic!("{from}")), end.unwrap_or_else(|| panic!("{to}")));
        drag(window, point(start.left() + px(0.5), start.center().y), point(end.right() - px(1.0), end.center().y));
        key(window, "cmd-c");
        app.read(|cx| cx.read_from_clipboard().and_then(|item| item.text())).unwrap_or_default()
    };
    assert_eq!(copied(&mut window, "Bullets:", "two"), "Bullets:\n\u{2022} one\n\u{2022} two");
    assert_eq!(copied(&mut window, "Numbers:", "second"), "Numbers:\n1. first\n2. second");
    assert_eq!(copied(&mut window, "Nested:", "inner"), "Nested:\n\u{2022} outer\n\u{2022} inner");
    assert_eq!(copied(&mut window, "Table:", "42"), "Table:\nName Value\nalpha 42");
}

/// A `Table` of a header and two rows: its cells line up in columns whatever the length of their words, a column of
/// short words is narrower than one of sentences, and the header sits above the rows, which start at the top of a cell
/// that wraps. Rows of unaligned `Row`s, as it was drawn before, put "42" and "7" under the words of their own row.
fn table_page() -> String {
    fn cell(id: usize, words: &str) -> Value {
        json!({ "id": id, "type": "Text", "props": {}, "children": [text_node(id + 1, words)] })
    }
    fn row(id: usize, cells: [&str; 2]) -> Value {
        json!({ "id": id, "type": "Row", "props": {}, "children": [cell(id + 10, cells[0]), cell(id + 20, cells[1])] })
    }
    fake::page("page", move |_| {
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Table", "props": {}, "children": [
                row(100, ["Count", "Trail"]),
                row(200, ["42", "Patient Management then the name of the patient, and the list crumb goes back to the page you left"]),
                row(300, ["7", "Patient Management"])] }] })
    })
}

#[test]
fn a_table_lines_its_cells_up_in_columns_under_a_header() {
    let (app, mut window) = open(table_page());
    settle(&app, &mut window, shows("Patient Management then"));
    draws(&app, &mut window);
    let at = |window: &mut View, words: &str| window.read(|view, _| view.line_bounds(words)).unwrap_or_else(|| panic!("{words}"));
    let (count, trail, long, short, forty_two, seven) =
        (at(&mut window, "Count"), at(&mut window, "Trail"), at(&mut window, "Patient Management then"), at(&mut window, "Patient Management"), at(&mut window, "42"), at(&mut window, "7"));
    assert_eq!(forty_two.left(), seven.left(), "the first column lines up");
    assert_eq!(count.left(), forty_two.left(), "and so does its header");
    assert_eq!(trail.left(), long.left(), "the second column lines up with its header");
    assert!(trail.left() - count.left() < px(120.0), "a column of short words is narrow: {:?}", trail.left() - count.left());
    assert!(count.bottom() < forty_two.top() && forty_two.top() < seven.top(), "the header above the rows");
    assert_eq!(forty_two.top(), long.top(), "cells start at the top of their row");
    assert!(seven.top() >= long.bottom(), "a row that wraps pushes the next one down");
    assert!(short.left() == long.left());
}

/// A table in a narrow place whose cells hold long code names and bold words, as a chat's reply has them: each cell's text
/// stays in its own column instead of running over the next one.
#[test]
fn a_tables_long_words_stay_in_their_column() {
    let page = fake::page("page", move |_| {
        let words = |id: usize, pieces: Vec<Value>| json!({ "id": id, "type": "Text", "props": { "grow": true }, "children": pieces });
        let mono = |id: usize, text: &str| json!({ "id": id, "type": "Text", "props": { "mono": true }, "children": [text_node(id + 1, text)] });
        let bold = |id: usize, text: &str| json!({ "id": id, "type": "Text", "props": { "weight": "strong" }, "children": [text_node(id + 1, text)] });
        let row = |id: usize, cells: Vec<Value>| json!({ "id": id, "type": "Row", "props": {}, "children": cells });
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Stack", "props": { "width": 480 }, "children": [{ "id": 2, "type": "Table", "props": {}, "children": [
                row(100, vec![words(110, vec![text_node(111, "Column")]), words(120, vec![text_node(121, "Type")]), words(130, vec![text_node(131, "Detail and evidence")])]),
                row(200, vec![
                    words(210, vec![mono(211, "shop_regardingcustomer")]),
                    words(220, vec![text_node(221, "Lookup to "), bold(222, "contact"), text_node(224, ", required")]),
                    words(230, vec![mono(231, "[ENT]:446-484"), text_node(233, ". Relationship "), mono(234, "shop_customeractivity_RegardingCustomer_contact")]),
                ]),
                row(300, vec![
                    words(310, vec![mono(311, "shop_customeractivitytype")]),
                    words(320, vec![text_node(321, "Lookup to "), bold(322, "shop_subscriptionactivitytype"), text_node(324, ", required")]),
                    words(330, vec![mono(331, "[CE]/ShopLayerCore/Other/Relationships/shop_subscriptionactivitytype.xml:3-36")]),
                ]),
            ] }] }] })
    });
    let (app, mut window) = open(page);
    settle(&app, &mut window, shows("Detail and evidence"));
    draws(&app, &mut window);
    let at = |window: &mut View, words: &str| window.read(|view, _| view.text_bounds(words)).unwrap_or_else(|| panic!("{words}"));
    for (left, right) in [("shop_regardingcustomer", "Lookup to contact"), ("shop_customeractivitytype", "Lookup to shop_sub"), ("Lookup to contact", "[ENT]"), ("Lookup to shop_sub", "[CE]")] {
        let (left_cell, right_cell) = (at(&mut window, left), at(&mut window, right));
        assert!(left_cell.right() <= right_cell.left(), "{left:?} ends at {:?}, over {right:?}, which starts at {:?}", left_cell.right(), right_cell.left());
    }
}

/// A table of short names and codes is as wide as what it holds, so its second column sits beside the first instead of
/// at the far edge of the page.
#[test]
fn a_table_of_short_cells_keeps_its_columns_together() {
    fn cell(id: usize, words: &str) -> Value {
        json!({ "id": id, "type": "Text", "props": {}, "children": [text_node(id + 1, words)] })
    }
    fn row(id: usize, cells: [&str; 2]) -> Value {
        json!({ "id": id, "type": "Row", "props": {}, "children": [cell(id + 10, cells[0]), cell(id + 20, cells[1])] })
    }
    let page = fake::page("page", move |_| {
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Table", "props": {}, "children": [
                row(100, ["Role", "Code"]),
                row(200, ["Paediatric Patient Access", "PAED_ACS"]),
                row(300, ["NHS Connect Portal User", "NHSCONNUSR"])] }] })
    });
    let (app, mut window) = open(page);
    settle(&app, &mut window, shows("Paediatric Patient Access"));
    draws(&app, &mut window);
    let at = |window: &mut View, words: &str| window.read(|view, _| view.line_bounds(words)).unwrap_or_else(|| panic!("{words}"));
    let (role, code, name) = (at(&mut window, "Role"), at(&mut window, "Code"), at(&mut window, "Paediatric Patient Access"));
    assert!(code.left() > name.right(), "the codes sit right of the names");
    assert!(code.left() - name.right() < px(60.0), "and close to them: {:?}", code.left() - name.right());
    assert!(code.left() > role.left());
}

/// A dialog's `Actions` (Cancel and Save) over a clickable `ListRow`, on a page that fills its frame: what each click
/// reached.
fn kit() -> String {
    let (mut cancelled, mut saved, mut opened) = (0, 0, 0);
    fake::page("page", move |event| {
        match event {
            Some(("3:click", _)) => cancelled += 1,
            Some(("5:click", _)) => saved += 1,
            Some(("10:click", _)) => opened += 1,
            _ => {}
        }
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Actions", "children": [
                { "id": 2, "type": "Slot", "props": { "name": "dismiss" }, "children": [
                    { "id": 3, "type": "Button", "props": { "variant": "outline", "onClick": "3:click" }, "children": [text_node(4, "Cancel")] }] },
                { "id": 5, "type": "Button", "props": { "onClick": "5:click" }, "children": [text_node(6, "Save")] }] },
            { "id": 10, "type": "ListRow", "props": { "onClick": "10:click" }, "children": [
                { "id": 11, "type": "Slot", "props": { "name": "title" }, "children": [text_node(12, "Build")] }] },
            text(20, 21, format!("Cancelled {cancelled}, saved {saved}, opened {opened}.")) ] })
    })
}

#[test]
fn actions_sit_at_the_end_of_the_line_with_the_acting_button_last_and_a_list_row_is_clickable_across_its_width() {
    let (app, mut window) = open(kit());
    settle(&app, &mut window, shows("Cancelled 0, saved 0, opened 0."));
    let width = window.update(|_, window, _| window.viewport_size().width.as_f32());
    // The start of the line is empty, and its end is Save, the button that acts.
    click_along(&app, &mut window, [6.0, width - 6.0]);
    settle(&app, &mut window, shows("Cancelled 0, saved 1, opened 0."));
    // Under the 32pt buttons, the row's far end opens it as its title does.
    window.simulate_click(point(px(width - 6.0), px(40.0)), MouseButton::Left);
    settle(&app, &mut window, shows("Cancelled 0, saved 1, opened 1."));
}

/// A page over the backdrop it asks for, in a tab as the workspace draws one.
mod backdrop {
    use gpui::{Entity, StyleRefinement, Window, div, prelude::*};

    use super::*;
    use crate::ui::{BACKDROP_STEP, BackdropLayer, backdrop_slot, spinner_layer};

    /// A fill page, as Claude chat's, that asks for `backdrop` behind it.
    fn backdrop_page(backdrop: &str) -> String {
        let backdrop = backdrop.to_owned();
        fake::page("page", move |_| {
            json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Page", "props": { "flush": true, "backdrop": backdrop }, "children": [
                { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [text(3, 4, "Step 99 passes".into())] }] }] })
        })
    }

    /// The window's backdrop layer, then the tab's card over it, which leaves the backdrop's slot and holds the page, kept
    /// as last drawn.
    struct Tab {
        page: Entity<PageView>,
        layer: Entity<BackdropLayer>,
    }

    impl Render for Tab {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let slot = self.page.read(cx).backdrop().map(|(kind, palette)| backdrop_slot("tab", kind, palette, 13.0));
            div()
                .relative()
                .size_full()
                .child(spinner_layer(window))
                .child(self.layer.clone())
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .children(slot)
                        .child(self.page.clone().cached(StyleRefinement::default().size_full())),
                )
        }
    }

    /// One test for each backdrop: the layers' wake-ups are remembered by thread, so each runs on a thread of its own.
    macro_rules! each_backdrop_steps_without_drawing_the_page {
        ($($test:ident: $backdrop:literal,)*) => {
            $(#[test]
            fn $test() {
                a_step_of($backdrop);
            })*
        };
    }

    each_backdrop_steps_without_drawing_the_page! {
        the_page_keeps_its_drawing_for_a_step_of_ember: "gradient:ember",
        the_page_keeps_its_drawing_for_a_step_of_ink: "gradient:ink",
        the_page_keeps_its_drawing_for_a_step_of_contour: "gradient:contour",
        the_page_keeps_its_drawing_for_a_step_of_dither: "gradient:dither",
        the_page_keeps_its_drawing_for_a_step_of_sunrise: "gradient:sunrise",
        the_page_keeps_its_drawing_for_a_step_of_low_mist: "gradient:low-mist",
        the_page_keeps_its_drawing_for_a_step_of_marble: "gradient:marble",
        the_page_keeps_its_drawing_for_a_step_of_terraces: "gradient:terraces",
        the_page_keeps_its_drawing_for_a_step_of_ember_pixels: "gradient:ember-pixels",
    }

    fn a_step_of(backdrop: &str) {
        let mut app = TestApp::new();
        app.background_executor().allow_parking();
        let host = hosted(&mut app);
        crate::ui::use_blank_shader();
        let source = backdrop_page(backdrop);
        let mut window = app.open_window(move |_, cx| Tab {
            page: cx.new(|cx| PageView::in_plugin(&host, &source, cx).in_card()),
            layer: cx.new(|_| BackdropLayer::default()),
        });
        window.update(|_, window, _| window.activate_window());
        let deadline = Instant::now() + Duration::from_secs(10);
        while !window.read(|tab, cx| tab.page.read(cx).backdrop().is_some()) {
            assert!(Instant::now() < deadline, "the page never asked for its backdrop");
            app.run_until_parked();
            window.draw();
            thread::sleep(Duration::from_millis(5));
        }
        window.draw();
        let drawn = |window: &TestAppWindow<Tab>| window.read(|tab, cx| (tab.page.read(cx).renders(), tab.layer.read(cx).drawn));
        let (pages, layers) = drawn(&window);
        for _ in 0..15 {
            app.advance_clock(BACKDROP_STEP);
            app.run_until_parked();
        }
        let (pages, layers) = (drawn(&window).0 - pages, drawn(&window).1 - layers);
        eprintln!("[measure] 15 steps of {backdrop}: the page rendered {pages} times, the layer {layers}");
        assert_eq!(pages, 0, "{backdrop}: the page kept its drawing");
        assert!((14..=16).contains(&layers), "{backdrop}: the layer drew {layers} times in 15 steps");
    }
}

/// A chat at work in a tab, as the workspace draws one: what moves in it turns in the window's layer, not the page.
mod spinners {
    use gpui::{Entity, StyleRefinement, Window, div, prelude::*};

    use super::*;
    use crate::ui::{SPIN_STEP, place_view, spinner_layer, view_spinner_layer};

    /// A page with everything a working chat moves: a running step's spinner, a large one, a working agent's dot, a
    /// shimmering "Working" line that counts the seconds since it started, and a plain line that counts them.
    fn working() -> String {
        fake::page("page", |_| {
            json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Page", "props": { "flush": true }, "children": [
                { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                    { "id": 3, "type": "Spinner", "props": { "label": "Running" } },
                    { "id": 4, "type": "Spinner", "props": { "size": "large" } },
                    { "id": 5, "type": "Dot", "props": { "state": "working" } },
                    { "id": 6, "type": "Text", "props": { "tone": "muted", "shimmer": true, "since": 1_763_470_000_000u64 },
                      "children": [text_node(7, "Working")] },
                    // A background task's "Running · 12s", which counts without a shimmer: it drew the page each second.
                    { "id": 10, "type": "Text", "props": { "tone": "muted", "since": 1_763_470_000_000u64 },
                      "children": [text_node(11, "Running")] },
                    text(8, 9, "Step 99 passes".into())
                ] }] }] })
        })
    }

    /// The window: the tab's page, kept as last drawn and put on screen while `shown`, the layer of what moves in it,
    /// and the window's spinner layer, counting the window's draws.
    struct Tab {
        page: Entity<PageView>,
        shown: bool,
        drawn: usize,
    }

    impl Render for Tab {
        fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.drawn += 1;
            let layer = spinner_layer(window);
            if self.shown {
                place_view(self.page.entity_id(), window.window_handle().window_id());
            }
            div()
                .relative()
                .size_full()
                .child(self.page.clone().cached(StyleRefinement::default().size_full()))
                .child(view_spinner_layer(window))
                .child(layer)
        }
    }

    fn open_tab(shown: bool) -> (TestApp, TestAppWindow<Tab>) {
        let mut app = TestApp::new();
        app.background_executor().allow_parking();
        let host = hosted(&mut app);
        let source = working();
        let mut window = app.open_window(move |_, cx| Tab {
            page: cx.new(|cx| PageView::in_plugin(&host, &source, cx).in_card()),
            shown,
            drawn: 0,
        });
        // In front, where a shimmer pulses.
        window.update(|_, window, _| window.activate_window());
        let deadline = Instant::now() + Duration::from_secs(10);
        while !window.read(|tab, cx| tab.page.read(cx).text().contains("Step 99")) {
            assert!(Instant::now() < deadline, "the page never drew its tree");
            app.run_until_parked();
            window.draw();
            thread::sleep(Duration::from_millis(5));
        }
        window.draw();
        (app, window)
    }

    /// The page's renders and the window's draws so far.
    fn drawn(window: &TestAppWindow<Tab>) -> (usize, usize) {
        window.read(|tab, cx| (tab.page.read(cx).renders(), tab.drawn))
    }

    /// The guard for every page: a node that moves on its own (a spinner, a working dot, a shimmer, a `since` that
    /// counts) must move in the window's layer. One that animates in the page draws the whole page again at each step,
    /// which in a long chat kept a core busy while an agent worked.
    #[test]
    fn a_second_of_a_working_chat_draws_the_layer_and_never_the_page() {
        let (app, window) = open_tab(true);
        let (pages, frames) = drawn(&window);
        for _ in 0..30 {
            app.advance_clock(SPIN_STEP);
            app.run_until_parked();
        }
        let (pages, frames) = (drawn(&window).0 - pages, drawn(&window).1 - frames);
        eprintln!("[measure] 30 spinner steps of a working chat: the page rendered {pages} times, the window {frames}");
        assert_eq!(pages, 0, "the page kept its drawing");
        assert!((29..=31).contains(&frames), "the layer turned {frames} times in 30 steps");
    }

    /// A line that counts without a shimmer, like a background task's "Running · 12s", drew the whole page again each
    /// second, which kept an idle chat drawing while a task or subagent ran.
    #[test]
    fn seconds_that_a_line_counts_draw_the_layer_and_never_the_page() {
        let (app, window) = open_tab(true);
        let (pages, frames) = drawn(&window);
        for _ in 0..3 {
            app.advance_clock(Duration::from_secs(1));
            app.run_until_parked();
        }
        let (pages, frames) = (drawn(&window).0 - pages, drawn(&window).1 - frames);
        assert_eq!(pages, 0, "the page drew {pages} times in 3 seconds");
        assert!(frames >= 3, "the layer drew the count {frames} times in 3 seconds");
    }

    /// A page nobody puts on screen with the layer, as one in a window of its own, still turns its spinners and pulses
    /// its shimmer, in place.
    #[test]
    fn a_page_without_the_layer_moves_in_place() {
        let (app, window) = open_tab(false);
        let pages = drawn(&window).0;
        for _ in 0..30 {
            app.advance_clock(SPIN_STEP);
            app.run_until_parked();
        }
        let pages = drawn(&window).0 - pages;
        assert!(pages >= 10, "the page turned its spinners {pages} times in 30 steps");
    }
}

/// What a docked pane holds that moves (a spinner, a counting time) draws in the window's layer, over the page, so it has
/// to follow the pane as it slides in and out: clipped to the column as it is now and faded as the column is, and gone on
/// the frame the pane is. It hung where the pane had been, past its new edge, while the pane closed.
mod slide_slots {
    use gpui::{Entity, StyleRefinement, Window, div, prelude::*};

    use super::*;
    use crate::ui::{live, place_view, spinner_layer, view_spinner_layer};

    /// A pane that holds a running step's spinner and a counting time when it has heard an odd number of events.
    fn pane_page(float: bool) -> String {
        counting(move |heard| {
            let end = if heard % 2 == 1 {
                vec![
                    json!({ "id": 30, "type": "Spinner", "props": { "label": "Running" } }),
                    json!({ "id": 31, "type": "Text", "props": { "tone": "muted", "since": 1_763_470_000_000u64 },
                        "children": [text_node(32, "Running")] }),
                ]
            } else {
                Vec::new()
            };
            json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split",
                "props": { "defaultSize": 240, "side": "end", "dock": !float, "float": float }, "children": [
                { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [text(3, 4, format!("Main {heard}"))] },
                { "id": 6, "type": "Slot", "props": { "name": "end" }, "children": end }] }] })
        })
    }

    struct Tab(Entity<PageView>);

    impl Render for Tab {
        fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let layer = spinner_layer(window);
            place_view(self.0.entity_id(), window.window_handle().window_id());
            div()
                .relative()
                .size_full()
                .child(self.0.clone().cached(StyleRefinement::default().size_full()))
                .child(view_spinner_layer(window))
                .child(layer)
        }
    }

    fn open_tab(float: bool) -> (TestApp, TestAppWindow<Tab>) {
        let mut app = TestApp::new();
        app.background_executor().allow_parking();
        let host = hosted(&mut app);
        let source = pane_page(float);
        let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(900.0), px(400.0)));
        let mut window = app.open_window_with_options(
            gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
            |_, cx| Tab(gpui::AppContext::new(cx, |cx| PageView::in_plugin(&host, &source, cx))),
        );
        window.update(|_, window, _| window.activate_window());
        wait(&app, &mut window, "Main 0");
        (app, window)
    }

    fn wait(app: &TestApp, window: &mut TestAppWindow<Tab>, shows: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !window.read(|tab, cx| tab.0.read(cx).text().contains(shows)) {
            assert!(Instant::now() < deadline, "the page never showed {shows}");
            app.run_until_parked();
            window.draw();
            thread::sleep(Duration::from_millis(5));
        }
        window.draw();
    }

    /// `ms` pass, and the frame that comes after.
    fn pass(app: &TestApp, window: &mut TestAppWindow<Tab>, ms: u64) {
        app.advance_clock(Duration::from_millis(ms));
        app.run_until_parked();
        window.update(|_, window, cx| {
            window.simulate_next_frame(cx);
        });
        app.run_until_parked();
        window.draw();
    }

    /// What the slots of the pane are clipped to: the column, or the floating card with the padding round it.
    fn pane_bounds(float: bool) -> Option<gpui::Bounds<gpui::Pixels>> {
        match float {
            true => crate::ui::spot_at("page-split-float-under-1").map(|card| card.dilate(px(12.0))),
            false => crate::ui::spot_at("page-split-dock-1"),
        }
    }

    /// The spinner and the counting time, laid out by the layer on the last frame.
    fn slots() -> Vec<String> {
        let mut names: Vec<String> = live::names().into_iter().map(|name| name.to_string()).collect();
        names.retain(|name| name == "spinner-30" || name.ends_with("-31"));
        names.sort();
        names
    }

    /// Every one of them is inside the pane, and as faded as the pane has been (`fades` is how faded the last frame was);
    /// returns how faded they are now.
    fn follows_the_pane(frame: &str, float: bool, fades: &mut Vec<f32>) {
        let pane = pane_bounds(float).expect("the pane is drawn");
        let names = slots();
        assert_eq!(names.len(), 2, "{frame}: the spinner and the time were laid out: {names:?}");
        for name in names {
            let mask = live::masked(&name).unwrap_or_else(|| panic!("{frame}: {name} was not laid out"));
            assert!(
                mask.left() >= pane.left() - px(1.0) && mask.right() <= pane.right() + px(1.0),
                "{frame}: {name} is clipped to {mask:?}, past the pane {pane:?}"
            );
            fades.push(live::faded(&name).unwrap());
        }
    }

    /// The pane comes and goes: its slots stay in it and fade with it, on every frame of both.
    fn slides(float: bool) {
        let (app, mut window) = open_tab(float);
        window.read(|tab, cx| tab.0.read(cx).tell("9:go"));
        wait(&app, &mut window, "Main 1");
        let mut opening = Vec::new();
        for step in 0..4 {
            live::forget_laid();
            pass(&app, &mut window, 50);
            follows_the_pane(&format!("opening, step {step}"), float, &mut opening);
        }
        assert!(opening.iter().all(|fade| *fade > 0.0) && opening.windows(2).all(|pair| pair[0] <= pair[1] + 0.001), "opening fades in: {opening:?}");
        assert!(opening.iter().any(|fade| *fade < 0.99), "it has not come in yet, so its slots are not at full strength: {opening:?}");
        for _ in 0..8 {
            pass(&app, &mut window, 60);
        }
        window.read(|tab, cx| tab.0.read(cx).tell("9:go"));
        wait(&app, &mut window, "Main 2");
        let mut closing = Vec::new();
        for step in 0..4 {
            live::forget_laid();
            pass(&app, &mut window, 50);
            follows_the_pane(&format!("closing, step {step}"), float, &mut closing);
        }
        assert!(closing.windows(2).all(|pair| pair[0] + 0.001 >= pair[1]), "closing fades out: {closing:?}");
        assert!(closing.iter().any(|fade| *fade < 0.99), "it has not gone yet, so its slots are not at full strength: {closing:?}");
    }

    #[test]
    fn what_moves_in_a_docked_pane_is_clipped_and_faded_as_it_slides_in_and_out() {
        slides(false);
    }

    /// A page with a floating pane draws its spinners and times in place, not in the window's layer (it would draw them
    /// over the card), so they fade and clip with the pane as any of its drawing does: nothing of them is left in the layer.
    #[test]
    fn a_floating_pane_keeps_what_moves_in_it_out_of_the_layer() {
        let (app, mut window) = open_tab(true);
        window.read(|tab, cx| tab.0.read(cx).tell("9:go"));
        wait(&app, &mut window, "Main 1");
        for _ in 0..4 {
            live::forget_laid();
            pass(&app, &mut window, 50);
            assert_eq!(slots(), Vec::<String>::new(), "something of the floating pane drew in the layer");
        }
    }
}

/// A long chat with its message box, as Claude chat draws one: 120 messages with copy and bookmark buttons, and a box
/// whose text the page sends back on each change.
fn long_chat_with_box() -> String {
    let mut typed = String::new();
    fake::page("page", move |event| {
        if let Some((_, change)) = event {
            typed = change["value"].as_str().unwrap_or_default().to_owned();
        }
        let turns: Vec<Value> = (0..120usize)
            .map(|turn| {
                let id = 100 + turn * 10;
                json!({ "id": id, "type": "Card", "props": {}, "children": [
                    text(id + 1, id + 2, format!("Turn {turn}: refactor the API client")),
                    text(id + 3, id + 4, "The client now retries once on a dropped connection and reads the token from the keychain. ".repeat(4)),
                    { "id": id + 5, "type": "Button", "props": { "onClick": format!("{}:onClick", id + 5) }, "children": [text_node(id + 6, "Copy")] },
                    { "id": id + 7, "type": "Button", "props": { "onClick": format!("{}:onClick", id + 7) }, "children": [text_node(id + 8, "Bookmark")] }
                ] })
            })
            .collect();
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Page", "props": { "flush": true }, "children": [
            { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                { "id": 3, "type": "Scroll", "props": {}, "children": [{ "id": 4, "type": "Stack", "props": { "gap": "l" }, "children": turns }] },
                { "id": 5, "type": "Textarea", "props": { "label": "Message", "rows": 3, "value": typed, "onChange": "5:change" } }
            ] }] }] })
    })
}

/// The page in a tab, kept as last drawn, as the workspace draws one.
struct InTab(gpui::Entity<PageView>);

impl gpui::Render for InTab {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
        use gpui::{ParentElement, Styled};
        gpui::div().size_full().child(self.0.clone().cached(gpui::StyleRefinement::default().size_full()))
    }
}

/// The long chat in a tab, drawn, with the keyboard in its message box.
fn open_long_chat() -> (TestApp, TestAppWindow<InTab>, gpui::Entity<PageView>) {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let host = hosted(&mut app);
    let source = long_chat_with_box();
    let mut window = app.open_window(move |_, cx| InTab(gpui::AppContext::new(cx, |cx| PageView::in_plugin(&host, &source, cx))));
    let page = window.read(|tab, _| tab.0.clone());
    let deadline = Instant::now() + Duration::from_secs(10);
    while !window.read(|_, cx| page.read(cx).text().contains("Turn 119")) {
        assert!(Instant::now() < deadline, "the page never drew its tree");
        app.run_until_parked();
        window.draw();
        thread::sleep(Duration::from_millis(5));
    }
    window.update(|_, window, cx| page.read(cx).input_focus("Message", cx).expect("the box").focus(window, cx));
    window.draw();
    (app, window, page)
}

/// What a keystroke in a long chat's message box costs: how many times the page renders for it.
#[test]
fn a_key_typed_in_a_long_chat_renders_the_page_once() {
    let (app, mut window, page) = open_long_chat();
    let renders = |window: &TestAppWindow<InTab>| window.read(|_, cx| page.read(cx).renders());
    let before = renders(&window);
    let keys = "hello there";
    for key in keys.chars() {
        let trees = window.read(|_, cx| page.read(cx).trees_sent());
        window.simulate_input(&key.to_string());
        window.draw();
        // The page's echo of the key arrives from its own thread. Typed before it came, the next key makes it stale, which
        // draws the page: under a whole test run's load the echo took longer than a fixed wait.
        let deadline = Instant::now() + Duration::from_secs(10);
        while window.read(|_, cx| page.read(cx).trees_sent()) == trees {
            assert!(Instant::now() < deadline, "no echo of {key:?}");
            app.run_until_parked();
            window.draw();
            thread::sleep(Duration::from_millis(2));
        }
        let until = Instant::now() + Duration::from_millis(30);
        while Instant::now() < until {
            app.run_until_parked();
            window.draw();
            thread::sleep(Duration::from_millis(2));
        }
    }
    let rendered = renders(&window) - before;
    // How long a key's frame takes: the field's change and the page drawn again.
    let started = Instant::now();
    for _ in 0..20 {
        window.simulate_input("x");
        window.draw();
    }
    eprintln!("[measure] a key's frame in a long chat: {:.2} ms", started.elapsed().as_secs_f64() * 1000.0 / 20.0);
    eprintln!("[measure] {} keys typed in a long chat rendered the page {rendered} times", keys.len());
    // The field drawing its new text is one; the page's echo of it and the field's own notice of the change were two
    // more, each a whole long chat laid out again.
    assert!(rendered <= keys.len() + 1, "{rendered} renders for {} keys", keys.len());
}

/// A key typed in a long chat's message box draws the messages in view and half a view either side, not all 120: each
/// one drawn is laid out and its lines wrapped again.
#[test]
fn a_key_typed_in_a_long_chat_lays_out_only_the_messages_in_view() {
    let (app, mut window, page) = open_long_chat();
    window.simulate_input("x");
    window.draw();
    app.run_until_parked();
    window.draw();
    let (drawn, of, _) = window.read(|_, cx| page.read(cx).windowed_drawn(3)).expect("the chat is drawn a window at a time");
    eprintln!("[measure] a key in a {of}-message chat drew messages {drawn:?}, {} of them", drawn.len());
    assert_eq!(of, 120);
    assert!(drawn.len() * 4 <= of, "{drawn:?}");
}

/// Pages in a window drawn as the workspace draws one: the page kept as last drawn in a piece kept as last drawn, and the
/// window's field layer over them, which draws the text of the field being typed in.
mod field_layer {
    use gpui::{Entity, StyleRefinement, Window, div, prelude::*};

    use super::*;
    use crate::{
        text_field::FieldLayer,
        ui::{drawing_piece, in_piece, place_view, spinner_layer},
    };

    /// The main column's piece (`workspace::parts::Part`), putting the page on screen and counting its renders.
    struct Main {
        page: Entity<PageView>,
        drawn: usize,
    }

    impl Render for Main {
        fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.drawn += 1;
            let id = window.window_handle().window_id();
            let card = drawing_piece("main", id, || {
                place_view(self.page.entity_id(), id);
                div().size_full().child(self.page.clone().cached(StyleRefinement::default().size_full()))
            });
            in_piece(Some("main".into()), false, card)
        }
    }

    struct Root {
        main: Entity<Main>,
        fields: Entity<FieldLayer>,
    }

    impl Render for Root {
        fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            // Starts the window's draw for the slots, as the workspace does first.
            let spinners = spinner_layer(window);
            div()
                .relative()
                .size_full()
                .child(self.main.clone().cached(StyleRefinement::default().size_full()))
                .child(self.fields.clone())
                .child(spinners)
        }
    }

    /// `source` in the window, drawn once it shows `shown`, with the keyboard in its field `label` and GPUI turned to
    /// keyboard input, which draws the whole window once.
    fn open(source: String, shown: &'static str, label: &str) -> (TestApp, TestAppWindow<Root>, Entity<PageView>) {
        let mut app = TestApp::new();
        app.background_executor().allow_parking();
        let host = hosted(&mut app);
        let mut window = app.open_window(move |_, cx| Root {
            main: cx.new(|cx| Main { page: cx.new(|cx| PageView::in_plugin(&host, &source, cx).in_card()), drawn: 0 }),
            fields: cx.new(|_| FieldLayer),
        });
        let page = window.read(|root, cx| root.main.read(cx).page.clone());
        let deadline = Instant::now() + Duration::from_secs(10);
        while !window.read(|_, cx| page.read(cx).text().contains(shown)) {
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
        window.update(|_, window, cx| page.read(cx).input_focus(label, cx).expect("the field").focus(window, cx));
        window.draw();
        window.simulate_keystroke("right");
        window.draw();
        (app, window, page)
    }

    /// Types `keys`, each drawn, then the page's answer to it.
    fn type_keys(app: &TestApp, window: &mut TestAppWindow<Root>, page: &Entity<PageView>, keys: &str) {
        for key in keys.chars() {
            let trees = window.read(|_, cx| page.read(cx).trees_sent());
            window.simulate_input(&key.to_string());
            window.draw();
            let deadline = Instant::now() + Duration::from_secs(10);
            while window.read(|_, cx| page.read(cx).trees_sent()) == trees {
                assert!(Instant::now() < deadline, "no echo of {key:?}");
                app.run_until_parked();
                window.draw();
                thread::sleep(Duration::from_millis(2));
            }
            app.run_until_parked();
            window.draw();
        }
    }

    /// The page's renders and the main column's.
    fn drawn(window: &TestAppWindow<Root>, page: &Entity<PageView>) -> (usize, usize) {
        window.read(|root, cx| (page.read(cx).renders(), root.main.read(cx).drawn))
    }

    /// Each key typed in a long chat's message box drew the whole chat, and the main column around it, again: about 58%
    /// of a core while typing in a long chat. The window's field layer draws the box's text, so neither draws again, the
    /// page's echo of the text included.
    #[test]
    fn a_key_typed_in_a_long_chat_draws_neither_the_page_nor_the_column() {
        let (app, mut window, page) = open(long_chat_with_box(), "Turn 119", "Message");
        let before = drawn(&window, &page);
        type_keys(&app, &mut window, &page, "hello there");
        let (pages, columns) = (drawn(&window, &page).0 - before.0, drawn(&window, &page).1 - before.1);
        eprintln!("[measure] 11 keys typed in a long chat's box: the page rendered {pages} times, the column {columns}");
        assert_eq!((pages, columns), (0, 0));
        let field = window.read(|_, cx| page.read(cx).input_field("Message")).unwrap();
        assert_eq!(window.read(|_, cx| field.read(cx).drawn()), (Some("hello there".into()), true));
    }

    /// A message box with a long text grew with it, past the window, and had no way to scroll to the top of the text.
    /// Now it stops at 12 lines and scrolls inside itself: keys past that draw the field layer alone, the caret stays in
    /// view, and the wheel moves the text.
    #[test]
    fn a_long_text_in_a_textarea_stops_growing_and_scrolls_inside_it() {
        let mut value = String::new();
        let source = fake::page("page", move |event| {
            if let Some((_, change)) = event {
                value = change["value"].as_str().unwrap_or_default().to_owned();
            }
            json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Page", "children": [
                { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                    text(4, 5, "Type here".into()),
                    { "id": 3, "type": "Textarea", "props": { "label": "Message", "rows": 2, "value": value.clone(), "onChange": "3:change" } }] }] }] })
        });
        let (app, mut window, page) = open(source, "Type here", "Message");
        let field = window.read(|_, cx| page.read(cx).input_field("Message")).unwrap();
        let height = |window: &TestAppWindow<Root>| window.read(|_, cx| field.read(cx).bounds().size.height);
        type_keys(&app, &mut window, &page, &"line\n".repeat(30));
        let capped = height(&window);
        assert!(capped < px(12.0 * 20.0), "the box grew to {capped:?}");
        assert!(capped > px(8.0 * 13.0), "the box is only {capped:?}");
        // The caret is on the last line, so the text is scrolled to its end.
        let end = window.read(|_, cx| field.read(cx).scrolled());
        assert!(end > px(100.0), "scrolled {end:?}");
        // More keys past the cap draw the field layer and nothing else.
        let before = drawn(&window, &page);
        type_keys(&app, &mut window, &page, "abc\nabc");
        let (pages, columns) = (drawn(&window, &page).0 - before.0, drawn(&window, &page).1 - before.1);
        eprintln!("[measure] 8 keys typed in a capped, scrolled Textarea: the page rendered {pages} times, the column {columns}");
        assert_eq!((pages, columns), (0, 0));
        assert_eq!(height(&window), capped);
        let now = window.read(|_, cx| field.read(cx).scrolled());
        assert!(now > end, "scrolled {now:?}, was {end:?}");
        // The wheel scrolls the text up, and the page doesn't draw for it.
        let at = window.read(|_, cx| field.read(cx).bounds().center());
        let before = drawn(&window, &page);
        window.simulate_event(gpui::ScrollEvent {
            position: at,
            delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(5000.0))),
            modifiers: gpui::Modifiers::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: Default::default(),
        });
        app.run_until_parked();
        window.draw();
        assert_eq!(window.read(|_, cx| field.read(cx).scrolled()), px(0.0));
        assert_eq!(drawn(&window, &page), before);
        // A caret moved out of view is brought back.
        window.simulate_keystroke("left");
        window.draw();
        assert!(window.read(|_, cx| field.read(cx).scrolled()) > end);
    }

    /// A page with something of its own over a field it shows, its dialog or a chat's side panel floating over the
    /// transcript and its message box: typed into, the field draws its text in place, under that, not in the window's
    /// layer over it. A field the floating pane covers only part of draws in the layer while its text stays clear of the
    /// pane, as a short message in a chat's box under a tall panel; one the pane doesn't reach does.
    #[test]
    fn a_field_under_the_pages_own_dialog_or_floating_pane_draws_in_place() {
        let long = "words that run on along the field until they pass under the pane at its right, ".repeat(3);
        for (over, typed, in_layer) in
            [("dialog", "abc", false), ("float", "abc", true), ("float", long.as_str(), false), ("float-above", "abc", true)]
        {
            let mut value = String::new();
            let source = fake::page("page", move |event| {
                if let Some((_, change)) = event {
                    value = change["value"].as_str().unwrap_or_default().to_owned();
                }
                let field = json!({ "id": 3, "type": "TextInput", "props": { "label": "Name", "value": value.clone(), "onChange": "3:change" } });
                let over_it = text(7, 8, "Over the field".into());
                // Far enough down the start that a pane of one line doesn't reach it.
                let lines: Vec<Value> = (0..12).map(|at| text(20 + 2 * at, 21 + 2 * at, format!("Line {at}"))).collect();
                let start = match over {
                    "float" => json!([field]),
                    _ => json!([{ "id": 11, "type": "Stack", "props": {}, "children": lines }, field]),
                };
                let body = match over {
                    "dialog" => json!([field, { "id": 6, "type": "Dialog", "props": { "title": "Rename", "onClose": "6:onClose" }, "children": [over_it] }]),
                    _ => json!([{ "id": 6, "type": "Split", "props": { "defaultSize": 200, "side": "end", "float": true }, "children": [
                        { "id": 9, "type": "Slot", "props": { "name": "start" }, "children": start },
                        { "id": 10, "type": "Slot", "props": { "name": "end" }, "children": [over_it] }] }]),
                };
                json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Page", "children": [
                    { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": body }] }] })
            });
            let (app, mut window, page) = open(source, "Over the field", "Name");
            let before = drawn(&window, &page).0;
            type_keys(&app, &mut window, &page, typed);
            let field = window.read(|_, cx| page.read(cx).input_field("Name")).unwrap();
            assert_eq!(window.read(|_, cx| field.read(cx).drawn()), (Some(typed.to_owned()), in_layer), "{over} {typed}");
            let renders = drawn(&window, &page).0 - before;
            if in_layer {
                assert_eq!(renders, 0, "{over} {typed}");
            } else {
                assert!(renders >= 3, "{over} {typed}: the page drew {renders} times");
            }
        }
    }

    /// A long chat's page took longer to answer a key than the next key took to come, so its answers came back behind
    /// what the box showed, and each was drawn as the page's own change: most keys rebuilt the chat again. Typed faster
    /// than the page answers, the box keeps what was typed and the page draws nothing again.
    #[test]
    fn answers_that_come_back_behind_the_typing_draw_nothing() {
        let mut value = String::new();
        let source = fake::page("page", move |event| {
            if let Some((_, change)) = event {
                thread::sleep(Duration::from_millis(30));
                value = change["value"].as_str().unwrap_or_default().to_owned();
            }
            json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Page", "children": [
                { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                    text(4, 5, "Type here".into()),
                    { "id": 3, "type": "TextInput", "props": { "label": "Name", "value": value.clone(), "onChange": "3:change" } }] }] }] })
        });
        let (app, mut window, page) = open(source, "Type here", "Name");
        let (before, trees) = (drawn(&window, &page).0, window.read(|_, cx| page.read(cx).trees_sent()));
        for key in ["a", "b", "c", "d", "e"] {
            window.simulate_input(key);
            window.draw();
        }
        // Every answer let in: none has come for a while after the first.
        let (deadline, mut last, mut quiet) = (Instant::now() + Duration::from_secs(10), trees, Instant::now());
        while last == trees || quiet.elapsed() < Duration::from_millis(300) {
            assert!(Instant::now() < deadline, "the page never answered");
            app.run_until_parked();
            window.draw();
            let now = window.read(|_, cx| page.read(cx).trees_sent());
            if now != last {
                (last, quiet) = (now, Instant::now());
            }
            thread::sleep(Duration::from_millis(2));
        }
        let field = window.read(|_, cx| page.read(cx).input_field("Name")).unwrap();
        assert_eq!(window.read(|_, cx| field.read(cx).drawn()), (Some("abcde".into()), true));
        assert_eq!(drawn(&window, &page).0 - before, 0, "an answer behind the typing drew the page");
    }
}

/// Row `i` of a long column: one to five lines, as a chat's messages are, so a row never drawn isn't as tall as the
/// guess for it.
fn varied_row(i: usize) -> Value {
    text(1_000 + 2 * i, 1_001 + 2 * i, format!("Row {i}. {}", "Some words of a reply. ".repeat(i * 7 % 12)))
}

/// A text that grows is never narrower than its longest word, which is measured a character at a time, as is a select's
/// widest option. A page drawn again asks the text system for none of them again: a long chat's page asked it for every
/// character of its growing texts on every render, a tenth of the frame of a key typed there.
#[test]
fn a_page_drawn_again_measures_no_character_again() {
    let source = fake::page("page", |_| {
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 2, "type": "Text", "props": { "grow": true }, "children": [text_node(3, "Words of a reply, each measured for the longest one")] }] })
    });
    let (app, mut window) = open_narrow(source, 500.0);
    settle(&app, &mut window, shows("longest one"));
    window.draw();
    let asked = super::view::chars_asked();
    for _ in 0..3 {
        window.update(|_, _, cx| cx.notify());
        window.draw();
    }
    assert_eq!(super::view::chars_asked(), asked, "the text system was asked again for characters already measured");
}

/// 120 varied rows in the column `3` of the `Scroll` `2`, which has `props`.
fn long_column(props: Value) -> String {
    fake::page("page", move |_| {
        let rows: Vec<Value> = (0..120).map(varied_row).collect();
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 2, "type": "Scroll", "props": props.clone(), "children": [{ "id": 3, "type": "Stack", "props": {}, "children": rows }] }] })
    })
}

/// The wheel turned by `by` points over the page's scroll, down for less than 0.
fn scroll_by(window: &mut View, by: f32) {
    window.simulate_event(gpui::ScrollEvent {
        position: point(px(60.0), px(150.0)),
        delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(by))),
        modifiers: gpui::Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
        source: Default::default(),
    });
}

/// A few draws, for what a draw asks of the next.
fn draws(app: &TestApp, window: &mut View) {
    for _ in 0..4 {
        app.run_until_parked();
        window.draw();
    }
}

/// A long column draws the rows in view, at its top and scrolled to its middle, and none far from them.
#[test]
fn a_long_column_draws_the_rows_in_view_wherever_it_is_scrolled() {
    let (app, mut window) = open_narrow(long_column(json!({})), 500.0);
    settle(&app, &mut window, |view| view.windowed_drawn(2).is_some_and(|(_, of, tops)| of == 120 && tops.len() == 120));
    let (drawn, _, _) = window.read(|view, _| view.windowed_drawn(2)).unwrap();
    assert!(drawn.start == 0 && drawn.len() < 40, "{drawn:?}");
    scroll_by(&mut window, -3_000.0);
    draws(&app, &mut window);
    let (drawn, _, tops) = window.read(|view, _| view.windowed_drawn(2)).unwrap();
    // Every row with any of it in the 400 point window is drawn.
    let in_view: Vec<usize> = (0..120).filter(|at| tops[*at] < 400.0 && tops.get(at + 1).is_none_or(|next| *next > 0.0)).collect();
    assert!(in_view.len() > 2 && in_view.iter().all(|at| drawn.contains(at)), "{in_view:?} not all in {drawn:?}");
    assert!(drawn.start > 20 && drawn.len() < 40, "{drawn:?}");
}

/// A long column told to scroll to a row it hasn't drawn puts that row at the top of the view, though the rows above it
/// were only guessed at, and keeps it there.
#[test]
fn a_long_column_scrolled_to_a_row_it_has_not_drawn_puts_it_at_the_top() {
    let (app, mut window) = open_narrow(long_column(json!({ "scrollTo": { "index": 100, "token": 1 } })), 500.0);
    let at_top = |view: &PageView| view.windowed_drawn(2).is_some_and(|(drawn, _, tops)| drawn.contains(&100) && tops[100].abs() < 1.0);
    settle(&app, &mut window, at_top);
    draws(&app, &mut window);
    let tops = window.read(|view, _| view.windowed_drawn(2)).unwrap().2;
    assert!(tops[100].abs() < 1.0, "row 100 is {} below the view's top", tops[100]);
}

/// 100 varied rows and three more for each press of More, in a following `Scroll` whose rows rise in.
fn growing_column() -> String {
    counting(|heard| {
        let rows: Vec<Value> = (0..100 + 3 * heard as usize).map(varied_row).collect();
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Button", "props": { "onClick": "1:onClick" }, "children": [text_node(9, "More")] },
            { "id": 2, "type": "Scroll", "props": { "follow": "end" }, "children": [{ "id": 3, "type": "Stack", "props": { "enter": "rise" }, "children": rows }] }] })
    })
}

/// A following long column stays at its end as rows come, and draws the newest.
#[test]
fn a_following_long_column_stays_at_its_end_as_rows_come() {
    let (app, mut window) = open_narrow(growing_column(), 500.0);
    settle(&app, &mut window, |view| view.follow_scrolled(2).is_some_and(|(top, max)| max > 1_000.0 && top >= max - 1.0));
    for more in 1..=3usize {
        window.simulate_click(point(px(30.0), px(16.0)), MouseButton::Left);
        let newest = format!("Row {}.", 99 + 3 * more);
        settle(&app, &mut window, move |view| view.text().contains(&newest));
        draws(&app, &mut window);
        let (drawn, of, _) = window.read(|view, _| view.windowed_drawn(2)).unwrap();
        let (top, max) = window.read(|view, _| view.follow_scrolled(2)).unwrap();
        assert!(of == 100 + 3 * more && drawn.end == of && drawn.len() < 40, "{drawn:?} of {of}");
        assert!(top >= max - 1.0, "scrolled {top} of {max}");
    }
}

/// 100 varied rows in a following `Scroll` that asks for older ones at its top, and 50 older rows above them once asked.
fn older_long_rows(heard: u32) -> Value {
    let mut rows: Vec<Value> = (0..100).map(varied_row).collect();
    if heard > 0 {
        let older = (0..50).map(|i| text(5_000 + 2 * i, 5_001 + 2 * i, format!("Older {i}. {}", "Earlier words. ".repeat(i % 9))));
        rows.splice(0..0, older);
    }
    let props = if heard > 0 { json!({ "follow": "end" }) } else { json!({ "follow": "end", "onReachStart": "2:onReachStart" }) };
    json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
        { "id": 2, "type": "Scroll", "props": props, "children": [{ "id": 3, "type": "Stack", "props": {}, "children": rows }] }] })
}

/// Older rows loaded above a long column, never drawn and so only guessed at, leave its first row where it was, at the
/// top of the view, as they come and as the ones near it are drawn.
#[test]
fn older_rows_loaded_above_a_long_column_keep_the_row_in_view_where_it_was() {
    let (app, mut window) = open_narrow(counting(older_long_rows), 500.0);
    settle(&app, &mut window, |view| view.follow_scrolled(2).is_some_and(|(top, max)| max > 1_000.0 && top >= max - 1.0));
    scroll_by(&mut window, 100_000.0);
    settle(&app, &mut window, |view| view.text().contains("Older 0.") && view.windowed_drawn(2).is_some_and(|(_, of, tops)| of == 150 && tops.len() == 150));
    draws(&app, &mut window);
    let (drawn, _, tops) = window.read(|view, _| view.windowed_drawn(2)).unwrap();
    assert!(tops[50].abs() < 1.0, "row 0 is {} below the view's top, drawn {drawn:?}", tops[50]);
}

/// 120 rows of a line each in a `Scroll`.
fn worded_column() -> String {
    fake::page("page", |_| {
        let rows: Vec<Value> = (0..120).map(|i| text(1_000 + 2 * i, 1_001 + 2 * i, format!("Line {i} words"))).collect();
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 2, "type": "Scroll", "props": {}, "children": [{ "id": 3, "type": "Stack", "props": {}, "children": rows }] }] })
    })
}

/// A selection over rows of a long column copies them whole, and still does once they are scrolled far out of view: the
/// rows it holds are drawn wherever they are.
#[test]
fn a_selection_over_rows_of_a_long_column_copies_them_after_they_are_scrolled_away() {
    let (app, mut window) = open_narrow(worded_column(), 500.0);
    settle(&app, &mut window, |view| view.windowed_drawn(2).is_some_and(|(_, _, tops)| tops.len() == 120));
    let (tops, view_top) = window.read(|view, _| (view.windowed_drawn(2).unwrap().2, view.scroll_view_top(2).unwrap()));
    let y = |row: usize| px(view_top + tops[row] + 6.0);
    drag(&mut window, point(px(20.0), y(1)), point(px(400.0), y(3)));
    let copied = |window: &mut View| {
        key(window, "cmd-c");
        app.read(|cx| cx.read_from_clipboard().and_then(|item| item.text())).unwrap_or_default()
    };
    let whole = |copy: &str| copy.contains("1 words\nLine 2 words\nLine 3 words");
    let copy = copied(&mut window);
    assert!(whole(&copy), "{copy:?}");
    scroll_by(&mut window, -2_000.0);
    draws(&app, &mut window);
    let (drawn, _, tops) = window.read(|view, _| view.windowed_drawn(2)).unwrap();
    assert!(tops[3] < -1_000.0 && drawn.start <= 1, "row 3 at {}, drawn {drawn:?}", tops[3]);
    let selected = window.read(|view, _| view.selected_text()).unwrap_or_default();
    assert!(whole(&selected), "{selected:?}");
    let copy = copied(&mut window);
    assert!(whole(&copy), "{copy:?}");
}

/// 120 varied rows in a following `Scroll` whose text is 1.5 times as big once More is pressed, as Cmd-+ makes a chat's.
fn scaled_column() -> String {
    counting(|heard| {
        let rows: Vec<Value> = (0..120).map(varied_row).collect();
        let scale = if heard > 0 { 1.5 } else { 1.0 };
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Button", "props": { "onClick": "1:onClick" }, "children": [text_node(9, "More")] },
            { "id": 2, "type": "Scroll", "props": { "follow": "end", "textScale": scale }, "children": [{ "id": 3, "type": "Stack", "props": {}, "children": rows }] }] })
    })
}

/// Bigger text wraps every row again, and the kept heights of the rows not drawn are of the old size: the row at the top
/// of the view stays there.
#[test]
fn a_long_column_keeps_the_row_at_its_top_through_a_change_of_text_size() {
    let (app, mut window) = open_narrow(scaled_column(), 500.0);
    settle(&app, &mut window, |view| view.follow_scrolled(2).is_some_and(|(top, max)| max > 1_000.0 && top >= max - 1.0));
    scroll_by(&mut window, 2_500.0);
    draws(&app, &mut window);
    // The row whose top is the last at or above the view's top.
    let at_top = |window: &View| {
        let tops = window.read(|view, _| view.windowed_drawn(2)).unwrap().2;
        let at = tops.iter().rposition(|top| *top <= 0.5).unwrap();
        (at, tops[at])
    };
    let (row, top) = at_top(&window);
    window.simulate_click(point(px(30.0), px(16.0)), MouseButton::Left);
    settle(&app, &mut window, |view| view.trees_sent() >= 2);
    draws(&app, &mut window);
    let (after, moved) = at_top(&window);
    assert!(after == row && (moved - top).abs() < 1.0, "row {row} was {top} below the view's top, now row {after} is, {moved}");
}

/// A page with a tall body (a button "Top" over 60 lines) and a danger toast in its `toasts` slot whose close button
/// the page counts.
fn toasting() -> String {
    let (mut top, mut dismissed) = (0, 0);
    fake::page("page", move |event| {
        match event {
            Some(("5:dismiss", _)) => dismissed += 1,
            Some(_) => top += 1,
            None => {}
        }
        let lines: Vec<Value> = (0..60).map(|row| text(100 + row * 2, 101 + row * 2, format!("Line {row}"))).collect();
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Page", "children": [
            { "id": 2, "type": "Slot", "props": { "name": "toolbar" }, "children": [{ "id": 10, "type": "Toolbar", "children": [
                { "id": 11, "type": "Slot", "props": { "name": "title" }, "children": [text_node(12, "Title")] }] }] },
            { "id": 3, "type": "Slot", "props": { "name": "body" }, "children": std::iter::once(
                json!({ "id": 6, "type": "Button", "props": { "onClick": "6:click" }, "children": [text_node(7, &format!("Top {top}"))] })).chain(lines).collect::<Vec<_>>() },
            { "id": 4, "type": "Slot", "props": { "name": "toasts" }, "children": [
                { "id": 5, "type": "Toast", "props": { "tone": "danger", "onDismiss": "5:dismiss" }, "children": [text_node(8, &format!("Could not add it. Dismissed {dismissed}."))] }] }] }] })
    })
}

#[test]
fn a_toast_floats_over_the_foot_of_a_page_whatever_its_body_has_scrolled_to_and_its_close_button_reaches_the_page() {
    let (app, mut window) = open(toasting());
    settle(&app, &mut window, shows("Top 0"));
    let size = window.update(|_, window, _| window.viewport_size());
    let (width, height) = (size.width.as_f32(), size.height.as_f32());
    assert!(width > 800.0, "the window is narrower than the toast's 480pt cap");
    // The close button: 480pt card centred, 12pt of padding and a 28pt button inside the card's right edge, and its
    // foot 20pt above the page's.
    let close = ((width + 480.0) / 2.0 - 27.0, height - 20.0 - 27.0);
    assert!(window.read(|view, _| view.text().contains("Could not add it. Dismissed 0.")));
    click(&mut window, close);
    settle(&app, &mut window, shows("Dismissed 1."));
    // The body scrolls away; the toast stays where it was, so its button is still there to press.
    scroll_by(&mut window, -400.0);
    draws(&app, &mut window);
    click(&mut window, (60.0, 66.0));
    nothing_happens(&app);
    draws(&app, &mut window);
    assert!(window.read(|view, _| view.text().contains("Top 0")), "the body's first button was still under the pointer: it hadn't scrolled");
    click(&mut window, close);
    settle(&app, &mut window, shows("Dismissed 2."));
    assert!(window.read(|view, _| view.press("Dismiss", 0)));
    settle(&app, &mut window, shows("Dismissed 3."));
}

#[path = "tab_strip_tests.rs"]
mod tab_strip;

/// A page's tab, drawn before it, has the keyboard when the page opens a dialog or a field that takes it. The keyboard
/// moves between draws, never in the middle of one: the accessibility tree reports one focused element per draw, and
/// the tab and the dialog both asking for it in the same draw aborted a debug build.
mod focus_between_draws {
    use gpui::{Entity, FocusHandle, InteractiveElement, StyleRefinement, Role, Window, canvas, div, prelude::*};
    use std::{cell::RefCell, rc::Rc};

    use super::*;

    /// The keyboard as the window saw it before the page was drawn and after, in each draw.
    type Seen = Rc<RefCell<Vec<(Option<FocusHandle>, Option<FocusHandle>)>>>;

    struct Shell {
        tab: FocusHandle,
        page: Entity<PageView>,
        seen: Seen,
    }

    impl Render for Shell {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let (before, after) = (Rc::new(std::cell::Cell::new(None)), self.seen.clone());
            let first = before.clone();
            div()
                .size_full()
                .child(
                    canvas(
                        move |_, window, cx| first.set(Some(window.focused(cx))),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_0(),
                )
                .child(div().id("tab").role(Role::Tab).track_focus(&self.tab).absolute().size_0())
                .child(self.page.clone().cached(StyleRefinement::default().size_full()))
                .child(
                    canvas(
                        move |_, window, cx| {
                            let first = before.take().flatten();
                            after.borrow_mut().push((first, window.focused(cx)));
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_0(),
                )
        }
    }

    #[test]
    fn a_dialog_with_a_field_takes_the_keyboard_from_the_pages_tab_between_draws() {
        let mut app = TestApp::new();
        app.background_executor().allow_parking();
        let host = hosted(&mut app);
        let source = dialog_by_itself();
        let seen = Seen::default();
        let mut window = app.open_window({
            let seen = seen.clone();
            move |_, cx| {
                let tab = cx.focus_handle();
                let page = cx.new(|cx| {
                    let mut page = PageView::in_plugin(&host, &source, cx);
                    page.set_host_focus(tab.clone());
                    page
                });
                Shell { tab, page, seen }
            }
        });
        settle_shell(&app, &mut window, "Waiting.");
        let tab = window.read(|shell, _| shell.tab.clone());
        window.update(|_, window, cx| window.focus(&tab, cx));
        window.draw();
        settle_shell(&app, &mut window, "Inside the dialog");
        window.draw();
        app.run_until_parked();
        window.draw();

        assert!(!window.update(|_, window, _| tab.is_focused(window)), "the dialog took the keyboard");
        let split: Vec<_> = seen.borrow().iter().filter(|(first, last)| first != last).cloned().collect();
        assert!(split.is_empty(), "the keyboard moved in the middle of a draw: {split:?}");
    }

    fn settle_shell(app: &TestApp, window: &mut TestAppWindow<Shell>, shown: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            app.run_until_parked();
            window.draw();
            if window.read(|shell, cx| shell.page.read(cx).text().contains(shown)) {
                return;
            }
            assert!(Instant::now() < deadline, "the page never showed {shown:?}");
            thread::sleep(Duration::from_millis(5));
        }
    }
}

/// A page of one `Diagram` node.
fn diagram_page(source: &'static str) -> String {
    fake::page("page", move |_| {
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
            { "id": 1, "type": "Diagram", "props": { "kind": "mermaid", "source": source } }] })
    })
}

fn diagram_look() -> crate::page::diagram::Look {
    crate::page::diagram::Look::of(&theme::palette())
}

fn diagram_outcome(source: &str) -> Option<Arc<crate::page::diagram::Outcome>> {
    crate::page::diagram::get(source, &diagram_look(), (u64::MAX, 0)).ok()
}

/// A diagram is laid out and drawn on a thread of its own, once, however many times the page renders after.
#[test]
fn a_diagram_is_drawn_off_the_window_thread_once_however_often_the_page_renders() {
    let source = "flowchart LR\n  Gather --> Weigh --> Decide";
    let (app, mut window) = open(diagram_page(source));
    settle(&app, &mut window, |view| view.diagram_shown(1) == Some("picture"));
    assert!(matches!(diagram_outcome(source).as_deref(), Some(crate::page::diagram::Outcome::Drawn(_))));
    let renders = window.read(|view, _| view.renders());
    for _ in 0..5 {
        window.update(|_, _, cx| cx.notify());
        app.run_until_parked();
        window.draw();
    }
    assert!(window.read(|view, _| view.renders()) >= renders + 5, "the page drew again");
    assert_eq!(window.read(|view, _| view.diagram_shown(1)), Some("picture"));
    assert_eq!(crate::page::diagram::made(source, &diagram_look()), 1, "a kept diagram is not drawn again");
}

/// A diagram that doesn't parse is shown as its code, and kept as failed so it is not tried again on every render.
#[test]
fn a_diagram_that_does_not_parse_falls_back_to_its_code() {
    let source = "flowchart LR\n  Broken --> -->";
    let (app, mut window) = open(diagram_page(source));
    settle(&app, &mut window, |view| view.diagram_shown(1) == Some("source"));
    assert!(matches!(diagram_outcome(source).as_deref(), Some(crate::page::diagram::Outcome::Failed(why)) if !why.is_empty()));
    for _ in 0..3 {
        window.update(|_, _, cx| cx.notify());
        app.run_until_parked();
        window.draw();
    }
    assert_eq!(crate::page::diagram::made(source, &diagram_look()), 1);
}

/// "Show source" opens the code under the picture, and a render the page makes after leaves it open.
#[test]
fn show_source_opens_the_code_under_a_diagram() {
    let source = "sequenceDiagram\n  Ann->>Bob: Hello\n  Bob-->>Ann: Hi";
    let (app, mut window) = open(diagram_page(source));
    settle(&app, &mut window, |view| view.diagram_shown(1) == Some("picture"));
    assert!(window.update(|view, _, cx| view.press_diagram_source(cx)));
    settle(&app, &mut window, |view| view.diagram_shown(1) == Some("picture and source"));
    window.update(|_, _, cx| cx.notify());
    app.run_until_parked();
    window.draw();
    assert_eq!(window.read(|view, _| view.diagram_shown(1)), Some("picture and source"));
    assert!(window.update(|view, _, cx| view.press_diagram_source(cx)));
    settle(&app, &mut window, |view| view.diagram_shown(1) == Some("picture"));
}

/// What opens and closes in a page moves for a moment and then draws nothing: a docked pane slides in from its edge and
/// out again, and the children of a stack with `exit: "fade"` ease to their heights and leave as ghosts (`page::view::split_slide`,
/// `page::view::stack_motion`). The page sits in a cached piece, as in the workspace, so its renders are its own.
mod motion {
    use super::*;

    /// A page that shows its pane when it has heard an odd number of events.
    fn pane_page() -> String {
        counting(|heard| {
            let end = if heard % 2 == 1 { vec![text(7, 8, "Side".into())] } else { Vec::new() };
            json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split",
                "props": { "defaultSize": 240, "side": "end", "dock": true }, "children": [
                { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [text(3, 4, format!("Main {heard}"))] },
                { "id": 6, "type": "Slot", "props": { "name": "end" }, "children": end }] }] })
        })
    }

    /// A stack whose children rise and fade out: Alpha, Bravo and Charlie of one, two and one lines. After the first event Bravo
    /// is gone, after the second Alpha has three lines.
    fn cards_page() -> String {
        counting(|heard| {
            let card = |id: usize, lines: usize, word: &str| {
                let children: Vec<Value> = (0..lines).map(|n| text(id + 1 + 2 * n, id + 2 + 2 * n, format!("{word} {n}"))).collect();
                json!({ "id": id, "type": "Stack", "props": { "gap": "none" }, "children": children })
            };
            let mut cards = vec![card(100, if heard >= 2 { 3 } else { 1 }, "Alpha")];
            if heard == 0 {
                cards.push(card(200, 2, "Bravo"));
            }
            cards.push(card(300, 1, "Charlie"));
            json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [
                text(5, 6, format!("heard {heard}")),
                { "id": 1, "type": "Stack", "props": { "enter": "rise", "exit": "fade", "gap": "s" }, "children": cards }] })
        })
    }

    fn open_cached(source: String, waits_for: &str) -> (TestApp, TestAppWindow<DockTab>) {
        let mut app = TestApp::new();
        app.background_executor().allow_parking();
        let host = hosted(&mut app);
        let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(900.0), px(400.0)));
        let mut window = app.open_window_with_options(
            gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
            |_, cx| DockTab(gpui::AppContext::new(cx, |cx| PageView::in_plugin(&host, &source, cx))),
        );
        wait(&app, &mut window, |view| view.text().contains(waits_for));
        for _ in 0..3 {
            pass(&app, &mut window, 400);
        }
        (app, window)
    }

    fn wait(app: &TestApp, window: &mut TestAppWindow<DockTab>, done: impl Fn(&PageView) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            app.run_until_parked();
            window.draw();
            if window.read(|tab, cx| done(tab.0.read(cx))) {
                return;
            }
            assert!(Instant::now() < deadline, "the page never showed it");
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// The page hears an event, and the tree it answers with is drawn.
    fn tell(app: &TestApp, window: &mut TestAppWindow<DockTab>, shows: &str) {
        window.read(|tab, cx| tab.0.read(cx).tell("9:go"));
        wait(app, window, |view| view.text().contains(shows));
    }

    /// `ms` pass, and the frame that comes after.
    fn pass(app: &TestApp, window: &mut TestAppWindow<DockTab>, ms: u64) {
        app.advance_clock(Duration::from_millis(ms));
        app.run_until_parked();
        window.update(|_, window, cx| {
            window.simulate_next_frame(cx);
        });
        app.run_until_parked();
        window.draw();
    }

    fn renders(window: &TestAppWindow<DockTab>) -> usize {
        window.read(|tab, cx| tab.0.read(cx).renders())
    }

    /// Draws no more once what moves is over.
    fn stops(app: &TestApp, window: &mut TestAppWindow<DockTab>) {
        for _ in 0..3 {
            pass(app, window, 100);
        }
        let done = renders(window);
        for _ in 0..5 {
            pass(app, window, 100);
        }
        assert_eq!(renders(window), done, "the page draws on after it is over");
    }

    fn column_width() -> Option<f32> {
        crate::ui::spot_at("page-split-dock-1").map(|bounds| f32::from(bounds.size.width))
    }

    #[test]
    fn a_docked_pane_slides_in_and_out_and_the_page_stops_drawing_when_it_is_over() {
        let (app, mut window) = open_cached(pane_page(), "Main 0");
        stops(&app, &mut window);
        assert_eq!(column_width(), None, "a closed pane has no column");

        crate::ui::forget_spots();
        tell(&app, &mut window, "Main 1");
        assert!(column_width().expect("the column comes") < 30.0, "it starts shut: {:?}", column_width());
        let told = renders(&window);
        pass(&app, &mut window, 100);
        let partway = column_width().unwrap();
        assert!(partway > 30.0 && partway < 238.0, "it is on its way: {partway}");
        assert!(renders(&window) > told, "it asks for its frames");
        for _ in 0..8 {
            pass(&app, &mut window, 60);
        }
        assert!(column_width().unwrap() >= 238.0, "it ends the width it is");
        stops(&app, &mut window);

        crate::ui::forget_spots();
        tell(&app, &mut window, "Main 2");
        assert!(column_width().expect("what closes is still drawn") >= 238.0, "it starts where it was");
        pass(&app, &mut window, 100);
        let partway = column_width().expect("still on its way out");
        assert!(partway > 0.0 && partway < 238.0, "it is on its way out: {partway}");
        for _ in 0..8 {
            pass(&app, &mut window, 60);
        }
        crate::ui::forget_spots();
        pass(&app, &mut window, 60);
        assert_eq!(column_width(), None, "it is gone once it has gone");
        stops(&app, &mut window);
    }

    /// A centred column with a prompt rail at its left, and a docked pane that opens at the right on an event.
    fn rail_and_pane_page() -> String {
        counting(|heard| {
            let marks: Vec<Value> = (0..4).map(|n| json!({ "title": format!("Prompt {n}"), "preview": format!("Reply {n}") })).collect();
            let end = if heard % 2 == 1 { vec![text(7, 8, "Side".into())] } else { Vec::new() };
            let props = json!({ "defaultSize": 240, "side": "end", "dock": true });
            json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split", "props": props, "children": [
                { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [
                    { "id": 3, "type": "Stack", "props": { "fill": true }, "children": [
                        { "id": 20, "type": "PromptRail", "props": { "beside": 300, "marks": marks, "current": 1 } },
                        { "id": 9, "type": "Stack", "props": { "maxWidth": 300 }, "children": [text(4, 5, format!("Column {heard}"))] }] }] },
                { "id": 6, "type": "Slot", "props": { "name": "end" }, "children": end }] }] })
        })
    }

    /// The rail beside a column is placed by the frame it is drawn in. While a docked pane slides the room the column is centred
    /// in changes every frame, and a rail placed from the room of the frame before sat one step behind it: it jiggled. Whatever
    /// frame is drawn, drawing it again with no time passing leaves the rail where it was.
    #[test]
    fn a_prompt_rail_beside_a_column_does_not_lag_a_frame_behind_a_pane_sliding_open() {
        let (app, mut window) = open_cached(rail_and_pane_page(), "Column 0");
        let rail_x = |window: &TestAppWindow<DockTab>| window.read(|tab, cx| tab.0.read(cx).rail_bounds(20)).map(|bounds| f32::from(bounds.origin.x));
        assert!(rail_x(&window).is_some(), "the rail shows before the pane opens");
        tell(&app, &mut window, "Column 1");
        let mut moved = std::collections::BTreeSet::new();
        for step in 0..10 {
            // One frame per step, as the app draws a slide: the clock moves and the window draws once.
            app.advance_clock(Duration::from_millis(30));
            app.run_until_parked();
            window.update(|_, window, cx| {
                window.simulate_next_frame(cx);
            });
            let (x, dock) = (rail_x(&window), column_width());
            let room = 900.0 - dock.unwrap_or(0.0);
            let want = (room - 300.0) / 2.0 - 92.0;
            let x = x.expect("the rail shows");
            assert!((x - want).abs() < 1.5, "step {step}: the rail is at {x}, this frame's column wants it at {want}");
            moved.insert(x as i32);
        }
        assert!(moved.len() > 2, "the rail was meant to be on the move: {moved:?}");
    }

    #[test]
    fn under_reduce_motion_a_docked_pane_takes_its_width_at_once() {
        let (mut app, mut window) = open_cached(pane_page(), "Main 0");
        app.update(|cx| cx.set_reduce_motion(true));
        crate::ui::forget_spots();
        tell(&app, &mut window, "Main 1");
        assert!(column_width().expect("the column comes") >= 238.0, "no slide: {:?}", column_width());
        stops(&app, &mut window);
    }

    /// Draws its page in every draw of the window, with the window's slots started, so where a terminal's slot is can be read.
    struct SlotTab(gpui::Entity<PageView>);

    impl gpui::Render for SlotTab {
        fn render(&mut self, window: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
            use gpui::{Styled, div, prelude::*};
            crate::ui::start_draw(window.window_handle().window_id());
            div().size_full().child(self.0.clone())
        }
    }

    /// A terminal moved from a closing docked pane to the main pane shows in the main pane while the pane slides shut: the
    /// copy the closing pane holds took the terminal's place, and it was blank until the slide was over.
    #[test]
    fn a_terminal_moved_out_of_a_closing_docked_pane_shows_where_it_went_while_the_pane_slides() {
        let source = counting(|heard| {
            let terminal = |id: usize| json!({ "id": id, "type": "Terminal", "props": { "pane": "5", "fill": true } });
            let (start, end) = match heard % 2 {
                1 => (vec![text(3, 4, format!("Main {heard}"))], vec![terminal(10)]),
                _ => (vec![text(3, 4, format!("Main {heard}")), terminal(11)], Vec::new()),
            };
            json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split",
                "props": { "defaultSize": 240, "side": "end", "dock": true }, "children": [
                { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": start },
                { "id": 6, "type": "Slot", "props": { "name": "end" }, "children": end }] }] })
        });
        let mut app = TestApp::new();
        app.background_executor().allow_parking();
        let host = hosted(&mut app);
        let bounds = gpui::Bounds::new(point(px(0.0), px(0.0)), gpui::size(px(900.0), px(400.0)));
        let mut window = app.open_window_with_options(
            gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
            |_, cx| SlotTab(gpui::AppContext::new(cx, |cx| PageView::in_plugin(&host, &source, cx))),
        );
        window.update(|tab, _, cx| tab.0.update(cx, |view, cx| view.set_terminals(vec![5], "[5]".into(), cx)));
        let until = |app: &TestApp, window: &mut TestAppWindow<SlotTab>, shows: &str| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !window.read(|tab, cx| tab.0.read(cx).text().contains(shows)) {
                assert!(Instant::now() < deadline, "the page never showed {shows}");
                app.run_until_parked();
                window.draw();
                thread::sleep(Duration::from_millis(5));
            }
        };
        let pass = |app: &TestApp, window: &mut TestAppWindow<SlotTab>, ms: u64| {
            app.advance_clock(Duration::from_millis(ms));
            app.run_until_parked();
            window.update(|_, window, cx| {
                window.simulate_next_frame(cx);
            });
            app.run_until_parked();
            window.draw();
        };
        let terminal_x = |window: &mut TestAppWindow<SlotTab>| {
            window.update(|_, window, _| {
                let slots = crate::ui::slots::shown(window.window_handle().window_id(), crate::page::TERMINALS);
                let name = crate::page::terminal_slot(5);
                slots.iter().find(|(slot, _)| *slot == name).map(|(_, slot)| f32::from(slot.bounds.origin.x))
            })
        };
        until(&app, &mut window, "Main 0");
        window.read(|tab, cx| tab.0.read(cx).tell("9:go"));
        until(&app, &mut window, "Main 1");
        for _ in 0..10 {
            pass(&app, &mut window, 100);
        }
        assert!(terminal_x(&mut window).expect("the docked terminal has its place") > 600.0, "it starts in the pane");

        window.read(|tab, cx| tab.0.read(cx).tell("9:go"));
        until(&app, &mut window, "Main 2");
        pass(&app, &mut window, 60);
        let x = terminal_x(&mut window).expect("the moved terminal has its place");
        assert!(x < 50.0, "mid-slide it shows in the main pane, not in the pane going away: at {x}");
    }

    #[test]
    fn a_child_that_leaves_a_stack_lingers_as_a_ghost_while_its_height_eases_to_nothing_and_then_goes() {
        let (app, mut window) = open_cached(cards_page(), "heard 0");
        let now = || app.background_executor().now();
        let heights = |window: &TestAppWindow<DockTab>| window.read(|tab, cx| tab.0.read(cx).stack_heights(1, now()));
        let ghosts = |window: &TestAppWindow<DockTab>| window.read(|tab, cx| tab.0.read(cx).stack_ghosts(1));
        let measured = heights(&window);
        assert_eq!(measured.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [100, 200, 300], "each child's height is measured");
        let bravo = measured[1].1;
        assert!(bravo > 20.0 && bravo > measured[0].1 + 5.0, "two lines are taller than one: {measured:?}");
        stops(&app, &mut window);

        tell(&app, &mut window, "heard 1");
        assert_eq!(ghosts(&window), 1, "it stays");
        pass(&app, &mut window, 80);
        let partway = heights(&window).iter().find(|(id, _)| *id == 200).map(|(_, height)| *height).expect("its height is kept while it goes");
        assert_eq!(ghosts(&window), 1, "it is still there");
        assert!(partway < bravo - 1.0, "it is on its way to nothing: {partway} of {bravo}");
        for _ in 0..6 {
            pass(&app, &mut window, 60);
        }
        assert_eq!(ghosts(&window), 0, "and then it goes");
        assert!(heights(&window).iter().all(|(id, _)| *id != 200));
        stops(&app, &mut window);
    }

    #[test]
    fn a_child_whose_height_changes_eases_to_it_and_the_page_stops_drawing_after() {
        let (app, mut window) = open_cached(cards_page(), "heard 0");
        let now = || app.background_executor().now();
        let alpha = |window: &TestAppWindow<DockTab>| window.read(|tab, cx| tab.0.read(cx).stack_heights(1, now())).iter().find(|(id, _)| *id == 100).map(|(_, height)| *height).unwrap();
        tell(&app, &mut window, "heard 1");
        for _ in 0..8 {
            pass(&app, &mut window, 60);
        }
        stops(&app, &mut window);
        let one_line = alpha(&window);
        tell(&app, &mut window, "heard 2");
        // Drawn once at the old height, which holds while it is measured, then it moves.
        assert!((alpha(&window) - one_line).abs() < 1.0, "it starts where it was: {} from {one_line}", alpha(&window));
        pass(&app, &mut window, 20);
        let partway = alpha(&window);
        for _ in 0..8 {
            pass(&app, &mut window, 60);
        }
        let three_lines = alpha(&window);
        assert!(three_lines > one_line + 15.0, "three lines are taller: {three_lines} from {one_line}");
        assert!(partway > one_line && partway < three_lines, "it is on its way: {one_line} {partway} {three_lines}");
        stops(&app, &mut window);
    }

    #[test]
    fn under_reduce_motion_a_child_that_leaves_goes_at_once() {
        let (mut app, mut window) = open_cached(cards_page(), "heard 0");
        app.update(|cx| cx.set_reduce_motion(true));
        tell(&app, &mut window, "heard 1");
        assert_eq!(window.read(|tab, cx| tab.0.read(cx).stack_ghosts(1)), 0);
        stops(&app, &mut window);
    }

    /// `ms` pass in an uncached window, and the frame that comes after.
    fn pass_view(app: &TestApp, window: &mut View, ms: u64) {
        app.advance_clock(Duration::from_millis(ms));
        app.run_until_parked();
        window.update(|_, window, cx| {
            window.simulate_next_frame(cx);
        });
        app.run_until_parked();
        window.draw();
    }

    /// What closes goes the way a popover does: it stays a moment, fading, out of the pointer's reach, and then it goes.
    fn leaves(app: &TestApp, window: &mut View, name: &str) {
        let (opacity, _) = crate::ui::motion::noted(&format!("popup:{name}")).expect("it is drawn on its way out");
        assert!(opacity > 0.9, "it starts as it was: {opacity}");
        pass_view(app, window, 50);
        let (opacity, _) = crate::ui::motion::noted(&format!("popup:{name}")).expect("still drawn");
        assert!(opacity > 0.05 && opacity < 0.9, "it is fading: {opacity}");
        pass_view(app, window, 300);
        crate::ui::motion::forget_noted();
        pass_view(app, window, 50);
        assert_eq!(crate::ui::motion::noted(&format!("popup:{name}")), None, "it is gone once it has gone");
    }

    #[test]
    fn a_page_menu_fades_out_when_it_closes() {
        let (app, mut window) = open(row_menu());
        settle(&app, &mut window, shows("picked nothing"));
        window.draw();
        let trigger = crate::ui::spot_at("page-menu:More").expect("the menu's button is drawn");
        click(&mut window, center(trigger));
        settle(&app, &mut window, PageView::menu_open);
        pass_view(&app, &mut window, 300);
        key(&mut window, "escape");
        settle(&app, &mut window, |view| !view.menu_open());
        leaves(&app, &mut window, "menu");
    }

    #[test]
    fn a_popup_menu_the_page_leaves_out_fades_out_where_it_was() {
        let mut heard = false;
        let source = fake::page("page", move |event| {
            heard |= event.is_some_and(|(handler, _)| handler == "3:onClose");
            let menu = json!({ "id": 3, "type": "PopupMenu", "props": { "x": 100, "y": 100, "onClose": "3:onClose" }, "children": [
                { "id": 4, "type": "Button", "props": { "onClick": "4:onCopy" }, "children": [text_node(5, "Copy link")] }] });
            let mut children = vec![text(1, 2, format!("Closed {heard}."))];
            if !heard {
                children.push(menu);
            }
            json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": children })
        });
        let (app, mut window) = open(source);
        settle(&app, &mut window, shows("Copy link"));
        pass_view(&app, &mut window, 300);
        key(&mut window, "escape");
        settle(&app, &mut window, shows("Closed true."));
        leaves(&app, &mut window, "popup-menu");
    }

    #[test]
    fn a_hover_card_fades_out_when_the_pointer_leaves() {
        let (app, mut window) = open(hover_card_page());
        settle(&app, &mut window, shows("Elsewhere"));
        window.simulate_mouse_move(point(px(10.0), px(8.0)));
        settle(&app, &mut window, |view| view.hover_card_waiting(1));
        app.advance_clock(crate::page::view::hover_card_view::OPEN_DELAY);
        settle(&app, &mut window, |view| view.hover_card_shown(1));
        pass_view(&app, &mut window, 300);
        assert!(crate::ui::motion::noted("popup:hover-card").is_some_and(|(opacity, _)| opacity > 0.99), "it came in");
        window.simulate_mouse_move(point(px(400.0), px(280.0)));
        settle(&app, &mut window, |view| !view.hover_card_shown(1));
        leaves(&app, &mut window, "hover-card");
    }
}
