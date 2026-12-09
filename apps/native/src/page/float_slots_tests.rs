//! A floating pane (the usage popover of Claude chat's header) draws what moves in it, a gauge's bar and number, in
//! place, as it does while it is open: the window's layer draws over the whole page, so over the card. Closing, the pane is
//! still on screen for the length of its fade, and what moves in it stays in place, fading and going with it: in the
//! layer it kept its place at full strength for a while after the card had gone.

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use gpui::{Entity, Global, StyleRefinement, TestApp, TestAppWindow, Window, div, prelude::*};
use serde_json::json;

use super::{
    plugin::{PluginHost, tests::Root},
    runtime::fake,
    view::PageView,
};
use crate::ui::{
    live::{self, Kind},
    place_view, slots,
};

struct Hosted {
    _host: Arc<PluginHost>,
    _root: Root,
}

impl Global for Hosted {}

struct Tab {
    page: Entity<PageView>,
    layers: [Entity<live::Layer>; 5],
}

impl Render for Tab {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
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

/// A page whose floating pane, holding a gauge, is open after an odd number of events.
fn source() -> String {
    let mut heard = 0u32;
    fake::page("page", move |event| {
        heard += u32::from(event.is_some());
        let end = if heard % 2 == 1 {
            vec![json!({ "id": 30, "type": "Gauge", "props": { "label": "Week", "percent": 40 } })]
        } else {
            Vec::new()
        };
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Split",
            "props": { "defaultSize": 240, "side": "end", "float": true }, "children": [
            { "id": 2, "type": "Slot", "props": { "name": "start" }, "children": [
                { "id": 3, "type": "Text", "children": [{ "id": 4, "type": "#text", "text": format!("Main {heard}") }] }] },
            { "id": 6, "type": "Slot", "props": { "name": "end" }, "children": end }] }] })
    })
}

fn wait(app: &TestApp, window: &mut TestAppWindow<Tab>, shows: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !window.read(|tab, cx| tab.page.read(cx).text().contains(shows)) {
        assert!(Instant::now() < deadline, "the page never showed {shows}");
        app.run_until_parked();
        window.draw();
        thread::sleep(Duration::from_millis(5));
    }
    window.draw();
}

fn pass(app: &TestApp, window: &mut TestAppWindow<Tab>, ms: u64) {
    app.advance_clock(Duration::from_millis(ms));
    app.run_until_parked();
    window.update(|_, window, cx| {
        window.simulate_next_frame(cx);
    });
    app.run_until_parked();
    window.draw();
}

/// What the layers hold of the gauge.
fn in_layer() -> Vec<String> {
    live::names().into_iter().map(|name| name.to_string()).filter(|name| name.starts_with("gauge-")).collect()
}

#[test]
fn what_moves_in_a_floating_pane_stays_out_of_the_layer_as_it_closes() {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let root = Root::new();
    let host = Arc::new(PluginHost::new(root.config("fixture")));
    app.update(|cx| cx.set_global(Hosted { _host: host.clone(), _root: root }));
    let source = source();
    let bounds = gpui::Bounds::new(gpui::point(gpui::px(0.0), gpui::px(0.0)), gpui::size(gpui::px(900.0), gpui::px(400.0)));
    let mut window = app.open_window_with_options(
        gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() },
        |_, cx| Tab {
            page: cx.new(|cx| PageView::in_plugin(&host, &source, cx)),
            layers: [Kind::ViewSpinners, Kind::Pulses, Kind::Counts, Kind::Hovers, Kind::Progress].map(|kind| cx.new(|_| live::Layer::new(kind))),
        },
    );
    window.update(|_, window, _| window.activate_window());
    wait(&app, &mut window, "Main 0");
    window.read(|tab, cx| tab.page.read(cx).tell("9:go"));
    wait(&app, &mut window, "Main 1");
    for step in 0..8 {
        pass(&app, &mut window, 60);
        assert_eq!(in_layer(), Vec::<String>::new(), "open, step {step}: the gauge draws in the layer");
    }
    window.read(|tab, cx| tab.page.read(cx).tell("9:go"));
    wait(&app, &mut window, "Main 2");
    for step in 0..4 {
        live::forget_laid();
        pass(&app, &mut window, 50);
        assert_eq!(in_layer(), Vec::<String>::new(), "closing, step {step}: the gauge draws in the layer");
    }
}
