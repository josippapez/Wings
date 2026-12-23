//! A `PromptRail`'s list: pointing at the ticks opens it, searching and picking go by the prompt's own index, and
//! hovering, typing and scrolling draw the window's layer for it, never the page.

use std::{thread, time::Duration};

use gpui::{Focusable, MouseButton, Pixels, Point, TestApp, TestAppWindow, point, px};
use serde_json::{Value, json};

use super::{
    menu_search_tests::{Tab, click_spot, key, open_page, renders, settle, type_in},
    runtime::fake,
    view::{PageView, prompt_rail_view::GRACE},
};
use crate::ui;

/// A conversation of 60 prompts with the rail beside its column, the 31st in view, and a line saying which was picked.
/// The reply to prompt 7 says "coupon".
fn conversation() -> String {
    let mut picked = "nothing".to_owned();
    fake::page("page", move |event| {
        if let Some(("20:onSelect", payload)) = event {
            picked = payload["index"].to_string();
        }
        let marks: Vec<Value> = (0..60)
            .map(|n| {
                let preview = if n == 7 { "The coupon is applied twice." } else { "Done." };
                json!({ "title": format!("Prompt {n}"), "preview": preview, "time": "16:42", "day": if n < 30 { "Yesterday" } else { "Today" } })
            })
            .collect();
        let mut rows: Vec<Value> = (0..60).map(|n| json!({ "id": 100 + n, "type": "Text", "children": [{ "id": 1_000 + n, "type": "#text", "text": format!("Said {n}") }] })).collect();
        rows.insert(0, json!({ "id": 8, "type": "Text", "children": [{ "id": 9, "type": "#text", "text": format!("picked {picked}") }] }));
        json!({ "id": 0, "type": "#root", "props": { "fill": true }, "children": [{ "id": 1, "type": "Stack", "props": { "fill": true, "gap": "none" }, "children": [
            { "id": 20, "type": "PromptRail", "props": { "beside": 300, "marks": marks, "current": 30, "onSelect": "20:onSelect" } },
            { "id": 5, "type": "Stack", "props": { "fill": true, "gap": "none" }, "children": [
                { "id": 2, "type": "Scroll", "props": { "track": [1, 2], "onTrack": "2:onTrack" }, "children": [
                    { "id": 3, "type": "Stack", "props": { "maxWidth": 300 }, "children": rows }] }] }] }] })
    })
}

fn open() -> (TestApp, TestAppWindow<Tab>) {
    let (app, mut window) = open_page(conversation());
    settle(&app, &mut window, |page| page.rail_bounds(20).is_some() && page.follow_scrolled(2).is_some_and(|(_, max)| max > 300.0));
    (app, window)
}

/// Draws what the last event did, from a clean slate of spots.
fn draw(app: &TestApp, window: &mut TestAppWindow<Tab>) {
    app.run_until_parked();
    window.draw();
    ui::forget_spots();
    window.draw();
}

fn move_to(app: &TestApp, window: &mut TestAppWindow<Tab>, at: Point<Pixels>) {
    window.simulate_mouse_move(at);
    draw(app, window);
}

/// The middle of the rail's ticks, and the top of the rail, above them.
fn rail(window: &TestAppWindow<Tab>) -> (Point<Pixels>, Point<Pixels>) {
    let bounds = window.read(|tab, cx| tab.page.read(cx).rail_bounds(20).unwrap());
    (point(bounds.origin.x + px(12.0), bounds.center().y), point(bounds.origin.x + px(12.0), bounds.origin.y + px(20.0)))
}

/// The row the open list has at its top, none while it is closed.
fn list_top(window: &TestAppWindow<Tab>) -> Option<usize> {
    window.read(|tab, cx| tab.page.read(cx).rail_panel(20).map(|(_, top)| top))
}

fn row(at: usize) -> Option<gpui::Bounds<Pixels>> {
    ui::spot_at(&format!("rail-row:{at}"))
}

fn conversation_scrolled(window: &TestAppWindow<Tab>) -> f32 {
    window.read(|tab, cx| PageView::follow_scrolled(tab.page.read(cx), 2).unwrap().0)
}

/// Closes what the pointer left, once the grace is over.
fn wait_out(app: &TestApp, window: &mut TestAppWindow<Tab>) {
    app.run_until_parked();
    app.advance_clock(GRACE * 2);
    draw(app, window);
}

#[test]
fn pointing_opens_the_list_and_a_search_by_title_or_reply_picks_the_prompts_own_index_without_drawing_the_page() {
    let (app, mut window) = open();
    let (ticks, above) = rail(&window);
    move_to(&app, &mut window, above);
    assert_eq!(list_top(&window), None, "the empty strip over the ticks opens nothing");
    move_to(&app, &mut window, ticks);
    assert!(ui::spot_at("rail-panel").is_some());
    // The current prompt is in the middle of the list, under its day.
    let (panel, current) = (ui::spot_at("rail-panel").unwrap(), row(30).expect("the current row shows"));
    assert!((f32::from(current.center().y - panel.center().y)).abs() < 40.0, "{current:?} in {panel:?}");
    assert!(ui::spot_at("rail-day:Today").is_some());

    let pages = renders(&window);
    for y in [40.0, 70.0, 100.0] {
        move_to(&app, &mut window, point(ticks.x + px(100.0), panel.origin.y + px(y)));
    }
    let hovered = renders(&window) - pages;
    let top = list_top(&window);
    window.simulate_scroll(point(ticks.x + px(100.0), panel.center().y), point(px(0.0), px(-200.0)));
    draw(&app, &mut window);
    let scrolled = renders(&window) - pages - hovered;
    assert!(list_top(&window) > top, "the wheel scrolls the list");
    assert_eq!(conversation_scrolled(&window), 0.0);

    // A click in the field takes the keyboard; GPUI draws every view once for a change of focus.
    click_spot(&mut window, "rail-search");
    draw(&app, &mut window);
    // And once as input turns from the pointer to the keys, so the count starts after the first letter.
    type_in(&app, &mut window, "c");
    let pages = renders(&window);
    type_in(&app, &mut window, "oupon");
    let typed = renders(&window) - pages;
    eprintln!("[measure] rail list: the page rendered {hovered} times for 3 row hovers, {scrolled} for a wheel step, {typed} for 5 typed keys");
    assert_eq!((hovered, scrolled, typed), (0, 0, 0));
    assert!(row(7).is_some() && ui::spot_at("rail-reply:7").is_some(), "found by its reply, which shows");
    assert!(row(30).is_none());
    type_in(&app, &mut window, "zzz");
    assert!(ui::spot_at("rail-none").is_some());

    // Escape clears, and the title finds it too.
    key(&mut window, "escape");
    type_in(&app, &mut window, "prompt 4");
    assert!(row(4).is_some() && ui::spot_at("rail-reply:4").is_none());
    click_spot_in_frame(&app, &mut window, "rail-row:41");
    settle(&app, &mut window, |page| page.text().contains("picked 41"));
    assert_eq!(list_top(&window), None, "picking closes it");
}

fn click_spot_in_frame(app: &TestApp, window: &mut TestAppWindow<Tab>, name: &str) {
    draw(app, window);
    click_spot(window, name);
}

#[test]
fn the_list_stays_from_the_rail_to_itself_closes_when_left_and_holds_on_to_typed_text() {
    let (app, mut window) = open();
    let (ticks, _) = rail(&window);
    let (beside_rail, away) = (point(ticks.x + px(250.0), ticks.y), point(ticks.x + px(600.0), ticks.y));
    move_to(&app, &mut window, ticks);
    move_to(&app, &mut window, beside_rail);
    wait_out(&app, &mut window);
    assert!(list_top(&window).is_some(), "crossing from the rail keeps it open");
    move_to(&app, &mut window, away);
    wait_out(&app, &mut window);
    assert_eq!(list_top(&window), None);

    // With the keyboard and text in its field, leaving keeps it; Escape clears, then closes and gives the keyboard back.
    move_to(&app, &mut window, ticks);
    // As the message box has it.
    let before = window.update(|_, window, cx| {
        let handle = cx.focus_handle();
        window.focus(&handle, cx);
        handle
    });
    click_spot_in_frame(&app, &mut window, "rail-search");
    type_in(&app, &mut window, "1");
    move_to(&app, &mut window, away);
    wait_out(&app, &mut window);
    let field = window.read(|tab, cx| tab.page.read(cx).rail_panel(20).expect("still open").0);
    assert!(window.update(|_, window, cx| field.read(cx).focus_handle(cx).is_focused(window)));
    key(&mut window, "escape");
    assert_eq!(window.read(|_, cx| field.read(cx).text.clone()), "");
    assert!(list_top(&window).is_some());
    key(&mut window, "escape");
    draw(&app, &mut window);
    assert_eq!(list_top(&window), None);
    assert!(window.update(|_, window, _| before.is_focused(window)));

    // A press outside closes a held one, and Up and Enter pick.
    move_to(&app, &mut window, ticks);
    click_spot_in_frame(&app, &mut window, "rail-search");
    window.simulate_click(away, MouseButton::Left);
    draw(&app, &mut window);
    assert_eq!(list_top(&window), None);
    move_to(&app, &mut window, ticks);
    click_spot_in_frame(&app, &mut window, "rail-search");
    draw(&app, &mut window);
    // The still pointer is on the row under the current one as the list appears; two Ups are two rows over it.
    key(&mut window, "up");
    key(&mut window, "up");
    key(&mut window, "enter");
    settle(&app, &mut window, |page| page.text().contains("picked 29"));
}

#[test]
fn the_wheel_over_the_closed_rail_opens_the_list_and_leaves_the_conversation_still() {
    let (app, mut window) = open();
    let (_, above) = rail(&window);
    move_to(&app, &mut window, above);
    assert_eq!(list_top(&window), None);
    for _ in 0..3 {
        window.simulate_scroll(above, point(px(0.0), px(-50.0)));
        draw(&app, &mut window);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(list_top(&window).is_some());
    assert_eq!(conversation_scrolled(&window), 0.0);
}
