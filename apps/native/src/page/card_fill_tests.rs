//! A raised card with `fill` takes the height its parent leaves, so a stack in it that fills reaches the card's foot, where a
//! card that doesn't shrinks to what it holds (Claude chat's browser pane is a card round a tab that fills it).

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use gpui::{AppContext, Bounds, Global, TestApp, WindowBounds, WindowOptions, point, px, size};
use serde_json::{Value, json};

use super::{
    plugin::{PluginHost, tests::Root},
    runtime::fake,
    view::PageView,
};

struct Hosted {
    _host: Arc<PluginHost>,
    _root: Root,
}

impl Global for Hosted {}

/// The height of the card drawn in a window 600 points tall, in a stack that fills it, with `fill` on the card or not and a
/// stack that fills inside it.
fn card_height(fill: bool) -> f32 {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let root = Root::new();
    let host = Arc::new(PluginHost::new(root.config("fixture")));
    app.update(|cx| cx.set_global(Hosted { _host: host.clone(), _root: root }));
    let source = fake::page("page", move |_| {
        let card = json!({ "id": 3, "type": "Card", "props": { "variant": "raised", "fill": fill }, "children": [
            { "id": 4, "type": "Text", "children": [{ "id": 5, "type": "#text", "text": "Head" }] },
            { "id": 6, "type": "Stack", "props": { "fill": true }, "children": [] }] });
        json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Stack", "props": { "fill": true }, "children": [card] }] })
    });
    let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(500.0), px(600.0)));
    let mut window = app.open_window_with_options(
        WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
        move |_, cx| PageView::in_plugin(&host, &source, cx),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while !window.read(|view, _| view.text().contains("Head")) {
        assert!(Instant::now() < deadline, "the page never drew its tree");
        app.run_until_parked();
        window.draw();
        thread::sleep(Duration::from_millis(5));
    }
    window.draw();
    f32::from(crate::ui::spot_at("page-card-3").expect("the card is drawn").size.height)
}

#[test]
fn a_filling_card_is_as_tall_as_the_room_and_one_that_doesnt_shrinks_to_what_it_holds() {
    let (filled, held) = (card_height(true), card_height(false));
    assert!(filled > 450.0, "the card fills the window's height: {filled}");
    assert!(held < 100.0, "a card without fill holds only its head: {held}");
}
