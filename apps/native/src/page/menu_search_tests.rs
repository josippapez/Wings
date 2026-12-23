//! A `Menu` with `search`, as a project's tabs under a chat's title are listed: the field takes the keyboard as the menu
//! opens, typing filters the items and their headings in the window's layer without drawing the page, the kept item
//! stays, the arrows and Enter go over what shows, and the pick carries what was typed.

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use gpui::{
    Entity, Focusable, Global, Keystroke, MouseButton, StyleRefinement, TestApp, TestAppWindow, Window, div, point,
    prelude::*,
};
use serde_json::{Value, json};

use super::{
    plugin::{PluginHost, tests::Root},
    runtime::fake,
    view::PageView,
};
use crate::{
    text_field::FieldLayer,
    ui::{
        self,
        live::{self, Kind},
        place_view, slots,
    },
};

struct Hosted {
    _host: Arc<PluginHost>,
    _root: Root,
}

impl Global for Hosted {}

/// The page kept as last drawn and put on screen, as the workspace draws a tab's page, with the window's layers over it,
/// each a view of its own, counting the window's draws.
pub(super) struct Tab {
    pub(super) page: Entity<PageView>,
    fields: Entity<FieldLayer>,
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
            .child(self.fields.clone())
            .children(self.layers.clone())
    }
}

fn text_node(id: u64, text: &str) -> Value {
    json!({ "id": id, "type": "#text", "text": text })
}

fn item(id: u64, text: &str) -> Value {
    json!({ "id": id, "type": "Button", "props": { "onClick": format!("{id}:onClick") }, "children": [text_node(id + 100, text)] })
}

/// A page with a searchable menu of two groups and a kept last item, and a line saying what it last heard picked.
fn searchable() -> String {
    let mut picked = "nothing".to_owned();
    fake::page("page", move |event| {
        if let Some((handler, payload)) = event {
            picked = format!("{handler} query={}", payload["query"].as_str().unwrap_or("none"));
        }
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Text", "children": [text_node(2, &format!("picked {picked}"))] },
            { "id": 3, "type": "Menu", "props": { "search": { "placeholder": "Search tabs" } }, "children": [
                { "id": 4, "type": "Button", "props": { "label": "Tabs" }, "children": [text_node(40, "Tabs")] },
                { "id": 10, "type": "Heading", "props": { "level": 4 }, "children": [text_node(11, "Chats")] },
                item(5, "Fix the build"),
                item(6, "Release notes"),
                { "id": 12, "type": "Heading", "props": { "level": 4 }, "children": [text_node(13, "Terminals")] },
                { "id": 7, "type": "Button", "props": { "onClick": "7:onClick", "onClose": "7:onClose" }, "children": [text_node(107, "zsh")] },
                { "id": 14, "type": "Heading", "props": { "level": 4 }, "children": [] },
                { "id": 9, "type": "Button", "props": { "onClick": "9:onClick", "keep": true }, "children": [text_node(109, "Search everything")] },
            ]},
        ]})
    })
}

fn open() -> (TestApp, TestAppWindow<Tab>) {
    open_page(searchable())
}

/// A page whose searchable menu has a project's worth of tabs, the first with a dot, under a title too long for the
/// window that shrinks.
fn long() -> String {
    fake::page("page", move |_| {
        let title = "A title that runs on ".repeat(12);
        let mut items = vec![json!({ "id": 5, "type": "Button", "props": { "onClick": "5:onClick" }, "children": [
            text_node(105, "Tab 0"),
            { "id": 205, "type": "Dot", "props": { "tone": "info" } },
        ]})];
        items.extend((1..40).map(|n| item(5 + n, &format!("Tab {n}"))));
        let trigger = json!({ "id": 50, "type": "Button", "props": { "label": "Tabs" }, "children": [
            { "id": 51, "type": "Text", "props": { "truncate": true }, "children": [text_node(52, &title)] },
        ]});
        let children: Vec<Value> = std::iter::once(trigger).chain(items).collect();
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Text", "children": [text_node(2, "picked nothing")] },
            { "id": 3, "type": "Row", "children": [
                { "id": 4, "type": "Menu", "props": { "search": { "placeholder": "Search tabs" }, "shrink": true }, "children": children },
            ]},
        ]})
    })
}

pub(super) fn open_page(source: String) -> (TestApp, TestAppWindow<Tab>) {
    let mut app = TestApp::new();
    app.background_executor().allow_parking();
    let root = Root::new();
    let host = Arc::new(PluginHost::new(root.config("fixture")));
    app.update(|cx| cx.set_global(Hosted { _host: host.clone(), _root: root }));
    let mut window = app.open_window(move |_, cx| Tab {
        page: cx.new(|cx| PageView::in_plugin(&host, &source, cx)),
        fields: cx.new(|_| FieldLayer),
        layers: [Kind::ViewSpinners, Kind::Pulses, Kind::Counts, Kind::Hovers, Kind::Progress].map(|kind| cx.new(|_| live::Layer::new(kind))),
        drawn: 0,
    });
    window.update(|_, window, _| window.activate_window());
    settle(&app, &mut window, |page| page.text().contains("picked nothing"));
    // Past the page's coming in, so what is pressed is in its place.
    app.advance_clock(ui::motion::RISE * 2);
    app.run_until_parked();
    window.draw();
    (app, window)
}

/// Waits in real time for the page, on its own thread, to be as `done` says.
pub(super) fn settle(app: &TestApp, window: &mut TestAppWindow<Tab>, done: impl Fn(&PageView) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.run_until_parked();
        window.draw();
        if window.read(|tab, cx| done(tab.page.read(cx))) {
            return;
        }
        let text = window.read(|tab, cx| tab.page.read(cx).text());
        assert!(Instant::now() < deadline, "the page shows {text:?}");
        thread::sleep(Duration::from_millis(5));
    }
}

pub(super) fn click_spot(window: &mut TestAppWindow<Tab>, name: &str) {
    let at = ui::spot_at(name).unwrap_or_else(|| panic!("{name} is drawn")).center();
    window.simulate_click(point(at.x, at.y), MouseButton::Left);
}

pub(super) fn key(window: &mut TestAppWindow<Tab>, key: &'static str) {
    window.simulate_event(gpui::KeyDownEvent { keystroke: Keystroke::parse(key).unwrap(), is_held: false, prefer_character_input: false });
    window.simulate_event(gpui::KeyUpEvent { keystroke: Keystroke::parse(key).unwrap() });
}

/// Opens the menu with a click on its button.
fn open_menu(app: &TestApp, window: &mut TestAppWindow<Tab>) {
    click_spot(window, "page-menu:Tabs");
    settle(app, window, |page| page.menu_open() && page.search_menu_field().is_some());
    app.run_until_parked();
    window.draw();
}

/// Types `text` into what has the keyboard and draws what that did, from a clean slate of spots.
pub(super) fn type_in(app: &TestApp, window: &mut TestAppWindow<Tab>, text: &str) {
    window.simulate_input(text);
    app.run_until_parked();
    ui::forget_spots();
    window.draw();
}

pub(super) fn renders(window: &TestAppWindow<Tab>) -> usize {
    window.read(|tab, cx| tab.page.read(cx).renders())
}

#[test]
fn the_search_field_has_the_keyboard_as_the_menu_opens() {
    let (app, mut window) = open();
    open_menu(&app, &mut window);
    let focused = window.update(|tab, window, cx| {
        let field = tab.page.read(cx).search_menu_field().expect("the menu has a search field");
        field.read(cx).focus_handle(cx).is_focused(window)
    });
    assert!(focused, "the search field takes the keyboard");
    assert!(ui::spot_at("page-menu-search:Tabs").is_some(), "the field is drawn in the menu");
    assert!(ui::spot_at("menu-heading:Chats").is_some() && ui::spot_at("menu:Fix the build").is_some());
}

#[test]
fn typing_filters_the_items_hides_empty_groups_keeps_the_kept_item_and_never_draws_the_page() {
    let (app, mut window) = open();
    open_menu(&app, &mut window);
    // GPUI draws the whole window again, every view kept as last drawn too, when the input turns from the mouse that
    // opened the menu to the keyboard (`Window::dispatch_event`'s modality): a key that does nothing takes that first.
    let before = renders(&window);
    key(&mut window, "f1");
    app.run_until_parked();
    window.draw();
    eprintln!("[measure] the first key after the click that opened the menu: the page rendered {} times", renders(&window) - before);
    let (pages, frames) = (renders(&window), window.read(|tab, _| tab.drawn));
    type_in(&app, &mut window, "zsh");
    let (pages, frames) = (renders(&window) - pages, window.read(|tab, _| tab.drawn) - frames);
    eprintln!("[measure] typing 3 letters in a searchable menu: the page rendered {pages} times, the window drew {frames}");
    assert_eq!(pages, 0, "typing drew the page {pages} times");
    assert!(ui::spot_at("menu:zsh").is_some(), "the match shows");
    assert!(ui::spot_at("menu:Fix the build").is_none() && ui::spot_at("menu:Release notes").is_none(), "the rest don't");
    assert!(ui::spot_at("menu-heading:Chats").is_none(), "a group with nothing that matches loses its heading");
    assert!(ui::spot_at("menu-heading:Terminals").is_some(), "the match's group keeps its heading");
    assert!(ui::spot_at("menu:Search everything").is_some(), "the kept item stays");
    assert!(ui::spot_at("menu-separator").is_some(), "a heading with no words is a line over the kept item");

    type_in(&app, &mut window, " and more");
    assert!(ui::spot_at("menu:zsh").is_none());
    assert!(ui::spot_at("menu:Search everything").is_some(), "the kept item stays when nothing matches");
    assert!(ui::spot_at("menu-separator").is_none(), "no line opens the list, under the field's own");
}

#[test]
fn the_arrow_keys_skip_the_items_that_dont_show() {
    let (app, mut window) = open();
    open_menu(&app, &mut window);
    type_in(&app, &mut window, "build");
    // "Fix the build" and then the kept item, past "Release notes" and "zsh", which don't show.
    key(&mut window, "down");
    key(&mut window, "down");
    key(&mut window, "enter");
    settle(&app, &mut window, |page| page.text().contains("picked 9:onClick query=build"));
    assert!(!window.read(|tab, cx| tab.page.read(cx).menu_open()), "the pick closes the menu");
}

#[test]
fn enter_with_nothing_highlighted_picks_the_first_match_and_tells_the_page_what_was_typed() {
    let (app, mut window) = open();
    open_menu(&app, &mut window);
    type_in(&app, &mut window, "NOTES");
    key(&mut window, "enter");
    settle(&app, &mut window, |page| page.text().contains("picked 6:onClick query=NOTES"));
}

#[test]
fn a_click_on_an_item_tells_the_page_what_was_typed() {
    let (app, mut window) = open();
    open_menu(&app, &mut window);
    type_in(&app, &mut window, "fix");
    click_spot(&mut window, "menu:Fix the build");
    settle(&app, &mut window, |page| page.text().contains("picked 5:onClick query=fix"));
}

#[test]
fn escape_closes_the_menu() {
    let (app, mut window) = open();
    open_menu(&app, &mut window);
    type_in(&app, &mut window, "z");
    key(&mut window, "escape");
    settle(&app, &mut window, |page| !page.menu_open());
    assert!(window.read(|tab, cx| tab.page.read(cx).text().contains("picked nothing")), "the page heard no pick");
}

#[test]
fn a_long_list_scrolls_under_the_field_and_the_arrows_bring_the_item_they_are_on_into_view() {
    let (app, mut window) = open_page(long());
    open_menu(&app, &mut window);
    let rows = ui::spot_at("menu-search-rows").expect("the items are drawn");
    assert!(rows.size.height <= gpui::px(361.0), "forty items are {:?} tall", rows.size.height);
    let last = ui::spot_at("menu:Tab 39").expect("the last item");
    assert!(last.top() >= rows.bottom(), "the last item is out of view at first");
    // Up from nothing lit goes to the last item, which scrolls into view.
    key(&mut window, "up");
    app.run_until_parked();
    ui::forget_spots();
    window.draw();
    let (rows, last) = (ui::spot_at("menu-search-rows").unwrap(), ui::spot_at("menu:Tab 39").unwrap());
    assert!(last.top() >= rows.top() && last.bottom() <= rows.bottom() + gpui::px(1.0), "{last:?} in {rows:?}");
}

#[test]
fn an_item_draws_its_dot_and_a_shrinking_title_stays_in_the_window() {
    let (app, mut window) = open_page(long());
    let width = window.update(|_, window, _| window.viewport_size().width);
    let button = ui::spot_at("page-menu:Tabs").expect("the menu's button");
    assert!(button.right() <= width, "the title's button runs to {:?} in a window {width:?} wide", button.right());
    open_menu(&app, &mut window);
    assert!(ui::spot_at("menu-dot:Tab 0").is_some(), "the first item's dot is drawn");
    assert!(ui::spot_at("menu-dot:Tab 1").is_none(), "an item without one has none");
}

#[test]
fn an_item_s_x_tells_the_page_its_close_and_leaves_the_menu_open() {
    let (app, mut window) = open();
    open_menu(&app, &mut window);
    assert!(ui::spot_at("menu-close:Fix the build").is_none(), "an item without onClose has no X");
    click_spot(&mut window, "menu-close:zsh");
    settle(&app, &mut window, |page| page.text().contains("picked 7:onClose query=none"));
    assert!(window.read(|tab, cx| tab.page.read(cx).menu_open()), "the menu stays open");
}

/// A searchable menu with a tab, a row that opens the view "new" (its own field, a heading and an item) and, in the first
/// view while something is typed, the same item and a kept "Search everything".
fn viewed() -> String {
    let mut picked = "nothing".to_owned();
    fake::page("page", move |event| {
        if let Some((handler, payload)) = event {
            picked = format!("{handler} query={}", payload["query"].as_str().unwrap_or("none"));
        }
        let with = |id: u64, text: &str, props: Value| {
            let mut props = props;
            props["onClick"] = json!(format!("{id}:onClick"));
            json!({ "id": id, "type": "Button", "props": props, "children": [text_node(id + 100, text)] })
        };
        let heading = |id: u64, text: &str, view: &str| json!({ "id": id, "type": "Heading", "props": { "level": 4, "view": view }, "children": [text_node(id + 100, text)] });
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Text", "children": [text_node(2, &format!("picked {picked}"))] },
            { "id": 3, "type": "Menu", "props": { "search": { "placeholder": "Search tabs", "views": { "new": "New..." } } }, "children": [
                { "id": 4, "type": "Button", "props": { "label": "Tabs" }, "children": [text_node(40, "Tabs")] },
                item(5, "Fix the build"),
                { "id": 14, "type": "Heading", "props": { "level": 4 }, "children": [] },
                with(6, "New...", json!({ "opens": "new" })),
                heading(10, "Beside the chat", "new"),
                with(7, "Terminal", json!({ "view": "new" })),
                heading(11, "New", "search"),
                with(8, "New terminal", json!({ "view": "search" })),
                with(9, "Search everything", json!({ "view": "search", "keep": true })),
            ]},
        ]})
    })
}

#[test]
fn an_item_that_opens_a_view_shows_its_items_under_a_back_row_and_the_page_hears_nothing() {
    let (app, mut window) = open_page(viewed());
    open_menu(&app, &mut window);
    assert!(ui::spot_at("menu:Fix the build").is_some() && ui::spot_at("menu:New...").is_some());
    assert!(ui::spot_at("menu:Terminal").is_none() && ui::spot_at("menu:New terminal").is_none(), "the other views' items are out of the first");
    let before = renders(&window);
    click_spot(&mut window, "page-menu-search:Tabs");
    app.run_until_parked();
    window.draw();
    // A click draws the page twice whatever it hits (the window's input turned to the mouse), so that is the floor.
    let floor = renders(&window) - before;
    let before = renders(&window);
    click_spot(&mut window, "menu:New...");
    app.run_until_parked();
    ui::forget_spots();
    window.draw();
    assert!(window.read(|tab, cx| tab.page.read(cx).menu_open()), "opening a view leaves the menu open");
    assert!(ui::spot_at("menu:Terminal").is_some() && ui::spot_at("menu-heading:Beside the chat").is_some());
    assert!(ui::spot_at("menu:Back").is_some(), "a back row leads to the first view");
    assert!(ui::spot_at("menu:Fix the build").is_none(), "the first view's items are gone");
    assert_eq!(renders(&window) - before, floor, "opening a view draws the page no more than any click does");
    assert!(window.read(|tab, cx| tab.page.read(cx).text()).contains("picked nothing"), "the page heard nothing");
    // Typing filters the view's own items, and Back returns.
    type_in(&app, &mut window, "zzz");
    assert!(ui::spot_at("menu:Terminal").is_none());
    click_spot(&mut window, "menu:Back");
    app.run_until_parked();
    ui::forget_spots();
    window.draw();
    assert!(ui::spot_at("menu:Fix the build").is_some() && ui::spot_at("menu:Terminal").is_none());
    let text = window.update(|tab, _, cx| tab.page.read(cx).search_menu_field().unwrap().read(cx).text.clone());
    assert_eq!(text, "", "going back empties the field");
}

#[test]
fn typing_in_the_first_view_shows_the_search_view_items_and_enter_opens_a_view() {
    let (app, mut window) = open_page(viewed());
    open_menu(&app, &mut window);
    type_in(&app, &mut window, "term");
    assert!(ui::spot_at("menu:New terminal").is_some() && ui::spot_at("menu-heading:New").is_some());
    assert!(ui::spot_at("menu:Search everything").is_some(), "the kept item of search shows");
    assert!(ui::spot_at("menu:Fix the build").is_none() && ui::spot_at("menu:Terminal").is_none());
    key(&mut window, "enter");
    settle(&app, &mut window, |page| page.text().contains("picked 8:onClick query=term"));
    // Enter on a row that opens a view opens it.
    let (app, mut window) = open_page(viewed());
    open_menu(&app, &mut window);
    type_in(&app, &mut window, "new...");
    key(&mut window, "enter");
    app.run_until_parked();
    ui::forget_spots();
    window.draw();
    assert!(ui::spot_at("menu:Terminal").is_some(), "Enter opened the view");
    assert!(window.read(|tab, cx| tab.page.read(cx).menu_open()));
}

/// A tab named for a long command keeps the menu narrow: the menu stops at its widest and the name is cut short.
#[test]
fn a_long_item_keeps_the_menu_narrow() {
    let long = "wings call project_info_write_section title=\"A section\" markdown=\"$(cat notes.md)\" ".repeat(4);
    let (app, mut window) = open_page(fake::page("page", move |_| {
        json!({ "id": 0, "type": "#root", "children": [
            { "id": 1, "type": "Text", "children": [text_node(2, "picked nothing")] },
            { "id": 3, "type": "Menu", "props": { "search": { "placeholder": "Search tabs" } }, "children": [
                { "id": 4, "type": "Button", "props": { "label": "Tabs" }, "children": [text_node(40, "Tabs")] },
                item(5, "Fix the build"),
                item(6, &long),
            ]},
        ]})
    }));
    window.update(|_, window, _| window.resize(gpui::size(gpui::px(1600.0), gpui::px(800.0))));
    open_menu(&app, &mut window);
    let rows = ui::spot_at("menu-search-rows").expect("the items are drawn");
    assert!(rows.size.width <= gpui::px(480.0), "the menu is {:?} wide", rows.size.width);
}
