//! The Chat view's breadcrumbs: a tab a page opened beside itself leads back to its opener, in the project bar for a page
//! without a head and at the head's start for one with it.

use gpui::{MouseButton, TestApp, TestAppWindow, px, size};
use serde_json::json;

use super::{
    Active::Plugin,
    Workspace,
    tests::open_sized,
    title_bar::TITLE_BAR_HEIGHT,
    views::View,
    views_tests::{head_page, preview_on, redraw, set_view, spot},
};
use crate::installed::fixture::Data;

/// The text the page of tab `index` shows, or nothing before it has.
fn shows(window: &TestAppWindow<Workspace>, index: usize, text: &str) -> bool {
    window.read(|w, cx| w.shown.plugin_tabs.get(index).is_some_and(|tab| tab.page.read(cx).text().contains(text)))
}

fn until_tab_shows(app: &TestApp, window: &mut TestAppWindow<Workspace>, index: usize) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !shows(window, index, "Clicked 0") {
        assert!(std::time::Instant::now() < deadline, "tab {index}'s page never showed");
        app.run_until_parked();
        window.draw();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// The Chat view on a page "Planner" (with a head when `first`), then a tab "Artifact" opened beside it, as `openView`
/// with `after: "self"` records, shown (with a head when `second`). The window is `width` wide.
fn open_pair(first: bool, second: bool, width: f32) -> (Data, TestApp, TestAppWindow<Workspace>) {
    let data = Data::temp();
    let views = json!([
        { "id": "first", "title": "Planner", "page": "dist/first.html", "opens": ["tab"], "multiple": true },
        { "id": "second", "title": "Artifact", "page": "dist/second.html", "opens": ["tab"], "multiple": true }
    ]);
    let pages = [("first", head_page(first)), ("second", head_page(second))];
    let pages: Vec<(&str, &str)> = pages.iter().map(|(name, page)| (*name, page.as_str())).collect();
    data.install_script("chatty", json!({ "contributes": { "views": views } }), &crate::page::runtime::fake::idle("main"), &pages, "chatty-scope");
    let (app, mut window) = open_sized(Some(size(px(width), px(640.0))), |config| {
        config.plugins = Some(data.paths());
        config.editors = Some(vec![wings_editors::EditorView { id: "code".into(), name: "VS Code".into() }]);
    });
    window.draw();
    preview_on(&mut window);
    window.update(|w, window, cx| assert!(w.open_plugin_view("chatty", "first", None, window, cx)));
    set_view(&mut window, View::Chat);
    until_tab_shows(&app, &mut window, 0);
    window.update(|w, window, cx| {
        let opener = w.shown.plugin_tabs[0].id;
        let id = w.new_plugin_tab("chatty", "second", None, cx).expect("the second view");
        w.shown.plugin_tabs.last_mut().unwrap().opener = Some(opener);
        w.show(Plugin(id), window, cx);
    });
    until_tab_shows(&app, &mut window, 1);
    app.advance_clock(std::time::Duration::from_secs(2));
    redraw(&mut window);
    redraw(&mut window);
    (data, app, window)
}

fn ids(window: &TestAppWindow<Workspace>) -> (usize, usize) {
    window.read(|w, _| (w.shown.plugin_tabs[0].id, w.shown.plugin_tabs[1].id))
}

#[test]
fn a_page_headed_or_not_opened_beside_another_leads_back_to_it() {
    // `place_after` records the opener (the plugin_tab_place tests); here the tab shows it.
    let (_data, _app, window) = open_pair(true, false, 1000.0);
    let (chat, artifact) = ids(&window);
    assert_eq!(window.read(|w, _| w.shown.plugin_tabs[1].opener), Some(chat));
    assert_eq!(window.read(|w, _| w.crumbs().iter().map(|crumb| crumb.tab).collect::<Vec<_>>()), vec![chat]);
    assert_ne!(chat, artifact);
}

#[test]
fn a_tab_without_a_head_opened_from_a_chat_has_the_chat_as_a_crumb_in_the_title_row_and_a_click_shows_it() {
    let (_data, app, mut window) = open_pair(true, false, 1000.0);
    let (chat, artifact) = ids(&window);
    assert_eq!(window.read(|w, _| w.shown.active), Plugin(artifact));
    let bar = spot("project-bar").expect("the project bar");
    let crumb = spot(&format!("crumb:{chat}")).expect("a crumb for the chat");
    assert!(crumb.top() >= bar.top() && crumb.bottom() <= bar.bottom(), "{crumb:?} outside {bar:?}");
    assert_eq!(crumb.size.height, px(26.0));
    let name = spot("project-name").unwrap_or(bar);
    let current = spot("crumb-current").expect("the shown tab's title");
    assert!(crumb.left() >= name.left() && current.left() >= crumb.right(), "the trail is out of order: {crumb:?} {current:?}");
    assert!(spot(&format!("crumb:{artifact}")).is_none(), "the shown tab is a button");

    window.simulate_click(crumb.center(), MouseButton::Left);
    app.run_until_parked();
    window.draw();
    assert_eq!(window.read(|w, _| w.shown.active), Plugin(chat), "the click didn't show the chat");
    // The chat has nothing to lead back to.
    redraw(&mut window);
    assert!(spot(&format!("crumb:{chat}")).is_none());
}

#[test]
fn a_headed_tab_opened_from_a_headed_one_keeps_its_title_clear_of_the_crumb_before_it() {
    let (_data, _app, mut window) = open_pair(true, true, 1000.0);
    let (chat, _) = ids(&window);
    let crumb = spot(&format!("crumb:{chat}")).expect("a crumb for the opener");
    let content = spot("page-head-content").expect("the head's content");
    let head = spot("page-head").unwrap();
    assert!(spot("project-bar").is_none());
    assert!(crumb.left() >= head.left() && crumb.top() >= head.top() && crumb.bottom() <= head.bottom());
    assert!(crumb.right() + px(12.0) <= content.left(), "the crumb {crumb:?} and its chevron run into the head's content {content:?}");

    // With the sidebar hidden the crumb comes after the floating nav cluster, and the content after it.
    window.update(|w, _, cx| w.toggle_docked(cx));
    window.update(|_, _, _| {});
    redraw(&mut window);
    redraw(&mut window);
    redraw(&mut window);
    let switch = spot("view-switch:Terminals").expect("the switch");
    let crumb = spot(&format!("crumb:{chat}")).expect("the crumb");
    let content = spot("page-head-content").unwrap();
    assert!(crumb.left() >= switch.right(), "the crumb {crumb:?} is under the nav cluster {switch:?}");
    assert!(crumb.right() + px(12.0) <= content.left(), "the crumb {crumb:?} runs into the content {content:?}");
}

#[test]
fn a_narrow_window_squeezes_the_crumbs_and_cuts_nothing_off() {
    for headed in [false, true] {
        let (_data, mut app, mut window) = open_pair(true, headed, 640.0);
        let cut = super::narrow_tests::cut_off(&mut app, &mut window);
        assert!(cut.is_empty(), "headed {headed}: {cut:?}");
        let (chat, _) = ids(&window);
        assert!(spot(&format!("crumb:{chat}")).is_some());
    }
}

#[test]
fn terminals_draws_no_crumbs_and_a_closed_opener_draws_none() {
    let (_data, _app, mut window) = open_pair(true, false, 1000.0);
    let (chat, _) = ids(&window);
    assert!(spot(&format!("crumb:{chat}")).is_some());
    set_view(&mut window, View::Terminals);
    redraw(&mut window);
    assert!(window.read(|w, _| w.crumbs().is_empty()));
    assert!(spot(&format!("crumb:{chat}")).is_none() && spot("crumb-current").is_none(), "Terminals drew crumbs");

    set_view(&mut window, View::Chat);
    window.update(|w, window, cx| {
        w.show(Plugin(w.shown.plugin_tabs[1].id), window, cx);
        w.shown.plugin_tabs.remove(0);
    });
    redraw(&mut window);
    assert!(window.read(|w, _| w.crumbs().is_empty()));
    assert!(spot(&format!("crumb:{chat}")).is_none() && spot("crumb-current").is_none());
}

#[test]
fn more_than_three_ancestors_collapse_into_a_crumb_that_shows_the_oldest_hidden_one() {
    let (_data, _app, mut window) = open_pair(true, false, 1000.0);
    window.update(|w, _, cx| {
        // A chain of five more tabs, each opened from the one before.
        for _ in 0..5 {
            let id = w.new_plugin_tab("chatty", "second", None, cx).unwrap();
            let before = w.shown.plugin_tabs[w.shown.plugin_tabs.len() - 2].id;
            w.shown.plugin_tabs.last_mut().unwrap().opener = Some(before);
            w.shown.active = Plugin(id);
        }
    });
    let (trail, ancestors) = window.read(|w, _| (w.crumbs(), w.ancestors_for_test()));
    assert_eq!(ancestors.len(), 6);
    assert_eq!(trail.len(), 4);
    assert!(trail[0].more && trail[0].tab == ancestors[0]);
    assert_eq!(trail[1..].iter().map(|crumb| crumb.tab).collect::<Vec<_>>(), ancestors[3..]);
}

#[test]
fn the_head_crumbs_shrink_to_their_least_and_the_oldest_give_way_in_a_narrow_head() {
    use super::crumbs::{CRUMB_MIN, Crumb, fit_head};
    let crumb = |tab, label: &str| Crumb { tab, label: label.to_owned().into(), more: false };
    let long = "A very long title that would take the whole of a narrow head";
    let (kept, widths) = fit_head(vec![crumb(1, long), crumb(2, long)], 1000.0);
    assert_eq!((kept.len(), widths.clone()), (2, vec![200.0, 200.0]));
    let (kept, widths) = fit_head(vec![crumb(1, long), crumb(2, long)], 250.0);
    assert_eq!(kept.len(), 2);
    assert!(widths.iter().all(|width| *width >= CRUMB_MIN) && widths.iter().map(|w| w + 16.0).sum::<f32>() <= 250.5, "{widths:?}");
    let (kept, _) = fit_head(vec![crumb(1, long), crumb(2, long), crumb(3, long)], 100.0);
    assert_eq!(kept.iter().map(|c| c.tab).collect::<Vec<_>>(), vec![3]);
}

#[test]
fn showing_the_opener_through_a_crumb_draws_no_more_than_a_tab_switch_does() {
    let (_data, app, mut window) = open_pair(true, true, 1000.0);
    let (chat, artifact) = ids(&window);
    let renders = |window: &TestAppWindow<Workspace>, i: usize| window.read(|w, cx| w.shown.plugin_tabs[i].page.read(cx).renders());
    // A redraw with nothing changed draws no page again.
    window.draw();
    let before = (renders(&window, 0), renders(&window, 1));
    window.update(|w, window, cx| w.sync_chat_head(window, cx));
    window.draw();
    assert_eq!((renders(&window, 0), renders(&window, 1)), before, "crumbs made a page draw again");
    // A crumb is a tab switch: what showing the tab by hand costs, the crumb costs.
    let by_hand = {
        let base = renders(&window, 0);
        window.update(|w, window, cx| w.show(Plugin(chat), window, cx));
        app.advance_clock(std::time::Duration::from_secs(2));
        redraw(&mut window);
        renders(&window, 0) - base
    };
    window.update(|w, window, cx| w.show(Plugin(artifact), window, cx));
    app.advance_clock(std::time::Duration::from_secs(2));
    redraw(&mut window);
    let base = renders(&window, 0);
    let crumb = spot(&format!("crumb:{chat}")).unwrap();
    window.simulate_click(crumb.center(), MouseButton::Left);
    app.advance_clock(std::time::Duration::from_secs(2));
    redraw(&mut window);
    assert!(renders(&window, 0) - base <= by_hand, "a crumb drew the page {} times, a tab switch {by_hand}", renders(&window, 0) - base);
    let _ = TITLE_BAR_HEIGHT;
}
