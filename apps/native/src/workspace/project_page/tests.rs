//! The project page in a window: a plugin's section under the project in the sidebar, the page opening as a tab over
//! the desktop's stored facts, sections and blocks, editing it, and an agent's change reaching an open editor.

use std::time::{Duration, Instant};

use gpui::{TestApp, TestAppWindow, px, size};
use serde_json::{Value, json};
use wings_spaces::project_info::{Item, Op, Place, Who};

use super::{Added, InfoStore};
use crate::{
    installed::fixture::Data,
    page::runtime::fake::{self, Cx, Hear, Pending, idle},
    workspace::{Active, Workspace, tests::open_sized},
};

/// A main that sets two issues as a section under each project it hears of, and sets the sort the window confirms.
fn lister() -> String {
    fake::script("main", || {
        let mut wait = Pending::default();
        move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Deliver("projects", _, text) => {
                for project in serde_json::from_str::<Value>(text)
                    .unwrap()
                    .as_array()
                    .unwrap()
                {
                    let rows = json!([
                        { "id": "r1", "label": "[ui] First issue", "detail": "#12 · open", "badge": { "text": "open", "tone": "success" },
                          "icon": "todo", "open": { "view": "board", "args": { "id": "r1" } } },
                        { "id": "r2", "label": "Second", "parent": "r1", "open": { "view": "board" } },
                    ]);
                    cx.call(
                        "setProjectSection",
                        json!({ "projectId": project["id"], "sectionId": "issues", "rows": rows }),
                    );
                }
            }
            Hear::Deliver("sectionSort", _, text) => {
                let sorted: Value = serde_json::from_str(text).unwrap();
                let params = json!({ "sectionId": sorted["sectionId"], "sort": sorted["sort"] });
                wait.call(cx, "setSectionSort", params, sorted["sort"].clone());
            }
            Hear::Deliver(kind, id, text) => {
                if let Some((sort, Ok(_))) = wait.answered(kind, id, text) {
                    cx.save("sorted", &sort);
                }
            }
            _ => {}
        }
    })
}

/// A page that shows the args it was opened with.
fn board() -> String {
    fake::script("page", || {
        |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Start = hear {
                let args = cx.link().view_args().unwrap_or_else(|| "null".into());
                cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": [{ "id": 1, "type": "#text", "text": format!("Board {args}") }] }));
            }
        }
    })
}

/// A page that shows "Block page".
fn notes() -> String {
    fake::page(
        "page",
        |_| json!({ "id": 0, "type": "#root", "props": {}, "children": [{ "id": 1, "type": "#text", "text": "Block page" }] }),
    )
}

/// Runs the window, and the clock the page's timers read, until `done`.
fn until(
    app: &TestApp,
    window: &mut TestAppWindow<Workspace>,
    what: &str,
    done: impl Fn(&Workspace, &gpui::App) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !window.read(|w, cx| done(w, cx)) {
        assert!(Instant::now() < deadline, "{what}");
        app.advance_clock(Duration::from_millis(250));
        app.run_until_parked();
        window.draw();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_plugins_section_lists_under_the_project_and_the_project_page_opens_over_the_stored_page() {
    let data = Data::temp();
    let project = data.root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let app_data = data.root.join("app-data");
    let info = InfoStore::open(&app_data);
    let id = project.to_string_lossy().into_owned();
    info.store
        .apply(
            &id,
            Op::SetFact {
                key: "Dev server".into(),
                value: "pnpm dev".into(),
                by: Who::Agent,
                old_key: None,
            },
        )
        .unwrap();
    info.store
        .apply(
            &id,
            Op::AppendSection {
                title: "Architecture".into(),
                body: "# Layers\n\n- **core**".into(),
                by: Who::You,
            },
        )
        .unwrap();
    data.install_script(
        "lister",
        json!({ "contributes": {
            "views": [{ "id": "board", "title": "Board", "page": "dist/board.html", "opens": ["tab"], "newTab": true }],
            "projectSections": [{ "id": "issues", "title": "Issues", "all": "board",
                "sorts": [{ "id": "status", "label": "Status" }, { "id": "date", "label": "Latest" }] }],
            "blocks": [{ "id": "notes", "title": "Notes block", "page": "dist/notes.html", "minHeight": 100 }],
        } }),
        &lister(),
        &[("board", &board()), ("notes", &notes())],
        "lister-scope",
    );
    let (app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |config| {
        config.plugins = Some(data.paths());
        config.project = project.clone();
        config.project_info = Some(app_data.clone());
    });
    window.draw();

    // The plugin's section reaches the window, under the project it was set for.
    let key = "lister:issues";
    until(
        &app,
        &mut window,
        "the section never reached the sidebar",
        |w, _| {
            w.sections
                .rows(&project, key)
                .is_some_and(|rows| rows.len() == 2)
        },
    );
    window.draw();

    // The project page is a tab before Issues, and shows what the desktop stored.
    window.update(|w, window, cx| w.open_project_page(project.clone(), window, cx));
    window.read(|w, _| {
        assert_eq!(w.active(), Active::Project);
        assert_eq!(
            w.tabs().iter().rev().take(2).copied().collect::<Vec<_>>(),
            [Active::Issues, Active::Project]
        );
    });
    until(&app, &mut window, "the page never loaded", |w, cx| {
        w.shown.project_page
            .as_ref()
            .is_some_and(|page| page.read(cx).data.is_some())
    });
    let page = window.read(|w, _| w.shown.project_page.clone().unwrap());
    let stored = window.read(|_, cx| page.read(cx).data.clone().unwrap());
    assert_eq!(stored.facts[0].key, "Dev server");
    assert!(matches!(&stored.items[0], Item::Section { title, .. } if title == "Architecture"));

    // A fact typed in the add row is stored.
    window.update(|_, _, cx| {
        page.update(cx, |page, cx| {
            page.facts
                .name
                .update(cx, |field, _| field.text = "Test".into());
            page.facts
                .value
                .update(cx, |field, _| field.text = "cargo test".into());
            page.submit_fact(cx);
        });
    });
    until(&app, &mut window, "the fact was never stored", |_, cx| {
        page.read(cx)
            .data
            .as_ref()
            .is_some_and(|data| data.facts.len() == 2)
    });
    assert_eq!(info.store.get(&id).unwrap().facts[1].value, "cargo test");

    // A plugin's block is placed after the section and runs the plugin's page.
    window.update(|_, _, cx| {
        page.update(cx, |page, cx| {
            page.add_at(
                Place::End,
                Added::Block("lister".into(), "notes".into()),
                cx,
            )
        });
    });
    until(
        &app,
        &mut window,
        "the block never ran its page",
        |_, cx| {
            page.read(cx)
                .block_views
                .values()
                .any(|view| view.read(cx).text().contains("Block page"))
        },
    );

    // An open editor writes after typing stops, and takes what an agent appends meanwhile, keeping what was typed.
    let section = stored.items[0].id().to_owned();
    window.update(|_, window, cx| {
        page.update(cx, |page, cx| page.edit_section(&section, window, cx))
    });
    window.update(|_, _, cx| {
        page.update(cx, |page, cx| {
            page.editors[&section]
                .body
                .update(cx, |field, _| field.text = "# Layers\n\nmine".into());
            page.touched(&section, cx);
        });
    });
    until(
        &app,
        &mut window,
        "the edit was never stored",
        |_, _| matches!(&info.store.get(&id).unwrap().items[0], Item::Section { body, by: Who::You, .. } if body == "# Layers\n\nmine"),
    );
    info.store
        .apply(
            &id,
            Op::AppendSection {
                title: "Architecture".into(),
                body: "from an agent".into(),
                by: Who::Agent,
            },
        )
        .unwrap();
    until(
        &app,
        &mut window,
        "the open editor never took the agent's text",
        |_, cx| {
            page.read(cx).editors[&section]
                .body
                .read(cx)
                .text
                .ends_with("from an agent")
        },
    );
    window
        .update(|_, window, cx| page.update(cx, |page, cx| page.finish_edit(&section, window, cx)));
    assert!(window.read(|_, cx| page.read(cx).editors.is_empty()));

    // A sort picked in the section's menu reaches the plugin, which confirms it.
    window.update(|w, _, cx| w.pick_section_sort("lister", "issues", "date", cx));
    until(
        &app,
        &mut window,
        "the plugin never heard the sort",
        |_, _| data.saved("lister", "lister-scope", "sorted") == Some(json!("date")),
    );
    assert_eq!(
        window.read(|w, _| w.sections.sort(key).map(str::to_owned)),
        Some("date".into())
    );

    // A row opens its view as a tab of the project, with its args.
    window.update(|w, window, cx| {
        w.open_section_view(
            project.clone(),
            "lister",
            "board",
            Some(json!({ "id": "r1" })),
            false,
            window,
            cx,
        )
    });
    window.read(|w, _| {
        assert_eq!(w.shown.plugin_tabs.len(), 1);
        assert_eq!(w.shown.plugin_tabs[0].args, Some(json!({ "id": "r1" })));
        assert_eq!(w.active(), Active::Plugin(w.shown.plugin_tabs[0].id));
    });

    // Closing the page's tab shows a neighbour and stops the page.
    window.update(|w, window, cx| {
        w.show(Active::Project, window, cx);
        w.close_project_page(window, cx)
    });
    window.read(|w, _| {
        assert!(w.shown.project_page.is_none());
        assert!(!w.tabs().contains(&Active::Project));
    });
}

/// A block page that finds its state, sets `{ n: 1 }` if it found none, and shows what it found.
fn keeps_block_state() -> String {
    #[derive(Clone)]
    enum Step {
        Read,
        Set,
    }
    fake::script("page", || {
        let (mut wait, mut found) = (Pending::default(), Value::Null);
        move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Start => wait.call(cx, "blockState", json!({}), Step::Read),
            Hear::Deliver(kind, id, text) => {
                let show = |cx: &mut Cx<'_>, state: &Value| {
                    cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": [{ "id": 1, "type": "#text", "text": format!("State {state}") }] }));
                };
                match wait.answered(kind, id, text) {
                    Some((Step::Read, Ok(state))) if state.is_null() => {
                        found = state;
                        wait.call(
                            cx,
                            "setBlockState",
                            json!({ "state": { "n": 1 } }),
                            Step::Set,
                        );
                    }
                    Some((Step::Read, Ok(state))) => show(cx, &state),
                    Some((Step::Set, Ok(_))) => show(cx, &found),
                    _ => {}
                }
            }
            _ => {}
        }
    })
}

#[test]
fn a_plugins_block_keeps_the_state_it_saved_with_the_project_page() {
    let data = Data::temp();
    let project = data.root.join("block-state-project");
    std::fs::create_dir_all(&project).unwrap();
    let app_data = data.root.join("block-state-app-data");
    let info = InfoStore::open(&app_data);
    let id = project.to_string_lossy().into_owned();
    data.install_script(
        "keeper",
        json!({ "contributes": { "blocks": [{ "id": "kept", "title": "Kept", "page": "dist/kept.html" }] } }),
        &idle("main"),
        &[("kept", &keeps_block_state())],
        "keeper-scope",
    );
    let (app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |config| {
        config.plugins = Some(data.paths());
        config.project = project.clone();
        config.project_info = Some(app_data.clone());
    });
    window.update(|w, window, cx| w.open_project_page(project.clone(), window, cx));
    until(&app, &mut window, "the page never loaded", |w, cx| {
        w.shown.project_page
            .as_ref()
            .is_some_and(|page| page.read(cx).data.is_some())
    });
    let page = window.read(|w, _| w.shown.project_page.clone().unwrap());
    window.update(|_, _, cx| {
        page.update(cx, |page, cx| {
            page.add_at(Place::End, Added::Block("keeper".into(), "kept".into()), cx)
        })
    });
    until(
        &app,
        &mut window,
        "the block's state was never stored",
        |_, _| {
            info.store.get(&id).unwrap().items.iter().any(|item| matches!(item, Item::Block { state: Some(state), .. } if *state == json!({ "n": 1 })))
        },
    );

    window.update(|w, window, cx| {
        w.show(Active::Project, window, cx);
        w.close_project_page(window, cx);
        w.open_project_page(project.clone(), window, cx);
    });
    until(
        &app,
        &mut window,
        "the reopened block never read its state",
        |w, cx| {
            w.shown.project_page.as_ref().is_some_and(|page| {
                page.read(cx)
                    .block_views
                    .values()
                    .any(|view| view.read(cx).text().contains(r#"State {"n":1}"#))
            })
        },
    );
}

/// A plugin names `kanban` for a block, which the block's title and the Add menu showed on the desktop.
#[test]
fn a_plugins_block_shows_the_icon_its_manifest_names_over_it_and_in_the_add_menu() {
    let data = Data::temp();
    let project = data.root.join("block-icon-project");
    std::fs::create_dir_all(&project).unwrap();
    let app_data = data.root.join("block-icon-app-data");
    data.install_script(
        "sprints",
        json!({ "contributes": { "blocks": [{ "id": "sprint", "title": "Sprint", "page": "dist/sprint.html", "icon": "kanban" }] } }),
        &idle("main"),
        &[("sprint", &notes())],
        "sprints-scope",
    );
    let (app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |config| {
        config.plugins = Some(data.paths());
        config.project = project.clone();
        config.project_info = Some(app_data.clone());
    });
    window.update(|w, window, cx| w.open_project_page(project.clone(), window, cx));
    until(&app, &mut window, "the page never loaded", |w, cx| {
        w.shown.project_page
            .as_ref()
            .is_some_and(|page| page.read(cx).data.is_some())
    });
    let page = window.read(|w, _| w.shown.project_page.clone().unwrap());
    let glyph = || crate::ui::spot_at("plugin-glyph:kanban");
    // Offered in the Add menu of the empty page.
    window.update(|_, _, cx| {
        page.update(cx, |page, cx| {
            page.menu = Some(Place::Top);
            cx.notify();
        })
    });
    window.draw();
    let offered = glyph().expect("the Add menu shows the block's icon");
    assert_eq!(offered.size, size(px(16.0), px(16.0)));
    window.update(|_, _, cx| {
        page.update(cx, |page, cx| {
            page.add_at(
                Place::End,
                Added::Block("sprints".into(), "sprint".into()),
                cx,
            )
        })
    });
    until(&app, &mut window, "the block was never placed", |_, cx| {
        page.read(cx).block_views.len() == 1
    });
    // Before the block's title, once the menu has slid away.
    app.advance_clock(Duration::from_secs(1));
    app.run_until_parked();
    window.draw();
    let titled = glyph().unwrap();
    assert_eq!(titled.size, size(px(14.0), px(14.0)));
}

#[test]
fn the_project_page_in_a_narrow_column_cuts_nothing_off_and_keeps_its_page_edge_once_it_widens() {
    let dir = std::env::temp_dir().join(format!("wings-narrow-page-{}", std::process::id()));
    let project = dir.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let app_data = dir.join("app-data");
    let (mut app, mut window) = open_sized(Some(size(px(400.0), px(700.0))), |config| {
        config.project = project.clone();
        config.project_info = Some(app_data.clone());
    });
    window.update(|w, window, cx| w.open_project_page(project.clone(), window, cx));
    for _ in 0..40 {
        app.advance_clock(std::time::Duration::from_millis(250));
        app.run_until_parked();
        window.draw();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let page = window.read(|w, _| w.shown.project_page.clone().expect("the page opened"));
    assert!(window.read(|_, cx| page.read(cx).data.is_some()), "the page loaded");
    assert!(window.read(|_, cx| page.read(cx).compact), "a column this narrow is compact");
    let cuts = crate::workspace::narrow_tests::cut_off(&mut app, &mut window);
    assert!(cuts.is_empty(), "{cuts:#?}");
    window.simulate_resize(size(px(1280.0), px(700.0)));
    // The test window's resize reaches the window only so (as in `workspace::plugin_tests`).
    window.update(|_, window, cx| window.bounds_changed(cx));
    // The first frame draws the wider card, which notes its width; the next draws the page for it.
    for _ in 0..4 {
        app.run_until_parked();
        window.draw();
    }
    assert!(!window.read(|_, cx| page.read(cx).compact), "a wide column isn't");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A project with two sections, each stored a column wide, in a window `width` points wide with the page open and
/// drawn for its width: the app, the window, the page, the store, the project's id and the two items' ids.
fn two_sections_a_column_wide(
    data: &Data,
    width: f32,
) -> (TestApp, TestAppWindow<Workspace>, gpui::Entity<super::ProjectPage>, InfoStore, String, [String; 2]) {
    let project = data.root.join("board-project");
    std::fs::create_dir_all(&project).unwrap();
    let app_data = data.root.join("board-app-data");
    let info = InfoStore::open(&app_data);
    let id = project.to_string_lossy().into_owned();
    for title in ["Architecture", "Release steps"] {
        info.store
            .apply(&id, Op::AppendSection { title: title.into(), body: "Some text.".into(), by: Who::You })
            .unwrap();
    }
    let items: Vec<String> = info.store.get(&id).unwrap().items.iter().map(|item| item.id().to_owned()).collect();
    for item in &items {
        info.store.apply(&id, Op::SetLayout { id: item.clone(), span: 1, height: None }).unwrap();
    }
    let (app, mut window) = open_sized(Some(size(px(width), px(700.0))), |config| {
        config.plugins = Some(data.paths());
        config.project = project.clone();
        config.project_info = Some(app_data.clone());
    });
    window.update(|w, window, cx| w.open_project_page(project.clone(), window, cx));
    until(&app, &mut window, "the page never loaded", |w, cx| {
        w.shown.project_page.as_ref().is_some_and(|page| page.read(cx).data.is_some())
    });
    // The first frame measures the board's width, the next draws its columns.
    for _ in 0..3 {
        app.run_until_parked();
        window.draw();
    }
    let page = window.read(|w, _| w.shown.project_page.clone().unwrap());
    (app, window, page, info, id, [items[0].clone(), items[1].clone()])
}

fn cell(id: &str) -> gpui::Bounds<gpui::Pixels> {
    crate::ui::spot_at(&format!("board-item-{id}")).unwrap_or_else(|| panic!("{id} was never drawn"))
}

/// The pointer pressed at `from` and moved to `to` in `steps`, the button held, each step drawn.
fn drag_by(
    app: &TestApp,
    window: &mut TestAppWindow<Workspace>,
    from: gpui::Point<gpui::Pixels>,
    to: gpui::Point<gpui::Pixels>,
    steps: usize,
) {
    // Pointed at first, as a real pointer is: what is under it is found as it moves.
    window.simulate_mouse_move(from);
    window.draw();
    window.simulate_mouse_down(from, gpui::MouseButton::Left);
    window.draw();
    for step in 1..=steps {
        let t = step as f32 / steps as f32;
        window.simulate_event(gpui::MouseMoveEvent {
            position: gpui::point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t),
            pressed_button: Some(gpui::MouseButton::Left),
            modifiers: gpui::Modifiers::default(),
        });
        app.run_until_parked();
        window.draw();
    }
}

#[test]
fn items_a_column_wide_sit_side_by_side_on_a_wide_page_and_stack_on_a_narrow_one() {
    let data = Data::temp();
    let (app, mut window, page, _info, _id, [a, b]) = two_sections_a_column_wide(&data, 1280.0);
    assert!(window.read(|_, cx| page.read(cx).cols) >= 2, "a wide page holds more than one column");
    let (left, right) = (cell(&a), cell(&b));
    assert_eq!(left.origin.y, right.origin.y, "in one row");
    assert!(right.origin.x >= left.origin.x + left.size.width, "{left:?} and {right:?} side by side");

    window.simulate_resize(size(px(640.0), px(700.0)));
    window.update(|_, window, cx| window.bounds_changed(cx));
    crate::ui::forget_spots();
    for _ in 0..4 {
        app.run_until_parked();
        window.draw();
    }
    assert_eq!(window.read(|_, cx| page.read(cx).cols), 1);
    let (top, under) = (cell(&a), cell(&b));
    assert!(under.origin.y >= top.origin.y + top.size.height, "{top:?} over {under:?}");
    assert_eq!(top.size.width, under.size.width, "each the full width");
}

#[test]
fn an_item_dragged_by_its_title_onto_another_takes_its_place_and_escape_puts_it_back() {
    let data = Data::temp();
    let (app, mut window, page, info, id, [a, b]) = two_sections_a_column_wide(&data, 1280.0);
    let order = || info.store.get(&id).unwrap().items.iter().map(|item| item.id().to_owned()).collect::<Vec<_>>();
    let title = |id: &str| {
        let head = crate::ui::spot_at(&format!("card-head-{id}")).expect("the title bar was drawn");
        gpui::point(head.origin.x + px(60.0), head.center().y)
    };

    // Release steps onto Architecture: ringed while it is over it, stored once it is let go.
    let (from, onto) = (title(&b), cell(&a).center());
    drag_by(&app, &mut window, from, onto, 10);
    window.read(|_, cx| {
        assert_eq!(page.read(cx).move_target(), Some((b.as_str(), 0)));
        assert_eq!(page.read(cx).moving_item(), Some(b.as_str()));
    });
    assert_eq!(order(), [a.clone(), b.clone()], "nothing is stored while it moves");
    window.simulate_mouse_up(onto, gpui::MouseButton::Left);
    app.run_until_parked();
    window.draw();
    assert_eq!(order(), [b.clone(), a.clone()]);
    assert!(window.read(|_, cx| page.read(cx).drag.is_none()));

    // Escape in the middle of the next drag leaves the order as it was, and the release after it stores nothing.
    let (from, onto) = (title(&a), cell(&b).center());
    drag_by(&app, &mut window, from, onto, 10);
    assert!(window.read(|_, cx| page.read(cx).move_target().is_some()));
    window.simulate_keystrokes("escape");
    app.run_until_parked();
    window.draw();
    assert!(window.read(|_, cx| page.read(cx).drag.is_none()), "Escape ends the drag");
    window.simulate_mouse_up(onto, gpui::MouseButton::Left);
    app.run_until_parked();
    window.draw();
    assert_eq!(order(), [b, a]);
}

/// A resize drag draws the page, and with it its blocks' pages, only when the size it reaches changes: never for the
/// pointer's moves within one column and row.
#[test]
fn a_resize_drag_draws_the_page_only_when_it_reaches_another_column_or_row() {
    let data = Data::temp();
    let (app, mut window, page, info, id, _, block) = with_a_block_a_column_wide(&data);
    let view = window.read(|_, cx| page.read(cx).block_views.values().next().unwrap().clone());
    let column = cell(&block).size.width;
    window.simulate_mouse_move(cell(&block).center());
    window.draw();
    let corner = crate::ui::spot_at(&format!("resize-{block}")).expect("the corner was drawn").center();

    // Pressed, and past the threshold: the page draws once, for the drag.
    drag_by(&app, &mut window, corner, gpui::point(corner.x + px(10.0), corner.y), 1);
    assert!(window.read(|_, cx| page.read(cx).drag.as_ref().is_some_and(|drag| drag.moving)));
    let counts = |window: &TestAppWindow<Workspace>| window.read(|_, cx| (page.read(cx).renders, view.read(cx).renders()));
    let before = counts(&window);

    let move_to = |window: &mut TestAppWindow<Workspace>, at: gpui::Point<gpui::Pixels>| {
        window.simulate_event(gpui::MouseMoveEvent {
            position: at,
            pressed_button: Some(gpui::MouseButton::Left),
            modifiers: gpui::Modifiers::default(),
        });
        app.run_until_parked();
        window.draw();
    };

    // 30 moves over the block, within its column and row.
    let (moves, began) = (30, Instant::now());
    for step in 1..=moves {
        move_to(&mut window, gpui::point(corner.x + px(10.0 - 3.0 * step as f32), corner.y - px(step as f32 / 3.0)));
    }
    let within = began.elapsed();
    let after = counts(&window);
    assert_eq!(after, before, "moves within one column and row drew the page (page, block) {before:?} -> {after:?}");

    // 30 more past the block's edge, still within its column and row.
    for step in 1..=moves {
        move_to(&mut window, gpui::point(corner.x + px(20.0 + 4.0 * step as f32), corner.y));
    }
    let outside = counts(&window);
    // Once, as the pointer leaves the block and its hover look goes, as any hover does; not a move.
    assert!(outside.0 - after.0 <= 1, "moves past the edge drew the page {} times", outside.0 - after.0);

    // A column and two rows further: drawn again, and stored once it is let go.
    let to = gpui::point(corner.x + column + px(super::board::GAP), corner.y + px(80.0));
    move_to(&mut window, to);
    let stepped = counts(&window);
    assert!(stepped.0 > outside.0, "a step to the next column draws the page");
    assert_eq!(info.store.get(&id).unwrap().span(&block), Some(1), "nothing is stored while it moves");
    window.simulate_mouse_up(to, gpui::MouseButton::Left);
    app.run_until_parked();
    window.draw();
    let stored = info.store.get(&id).unwrap();
    let cols = window.read(|_, cx| page.read(cx).cols);
    assert_eq!(stored.span(&block), if cols == 2 { None } else { Some(2) });
    assert!(matches!(stored.items.iter().find(|item| item.id() == block), Some(Item::Block { height: Some(200), .. })));
    println!(
        "[measure] resize drag: {moves} moves within one column and row drew the page {} and its block {} times \
         ({:.2} ms a move); {moves} past its edge drew them {} and {} times; one step to the next column drew \
         them {} and {} times",
        after.0 - before.0,
        after.1 - before.1,
        within.as_secs_f64() * 1000.0 / moves as f64,
        outside.0 - after.0,
        outside.1 - after.1,
        stepped.0 - outside.0,
        stepped.1 - outside.1,
    );
}

/// As `two_sections_a_column_wide`, with a plugin's block a column wide after them: the block's id last.
#[allow(clippy::type_complexity)]
fn with_a_block_a_column_wide(
    data: &Data,
) -> (TestApp, TestAppWindow<Workspace>, gpui::Entity<super::ProjectPage>, InfoStore, String, [String; 2], String) {
    data.install_script(
        "work",
        json!({ "contributes": { "blocks": [{ "id": "pulls", "title": "Pull requests", "page": "dist/pulls.html", "minHeight": 120 }] } }),
        &idle("main"),
        &[("pulls", &notes())],
        "work-scope",
    );
    let (app, mut window, page, info, id, sections) = two_sections_a_column_wide(data, 1280.0);
    window.update(|_, _, cx| {
        page.update(cx, |page, cx| page.add_at(Place::End, Added::Block("work".into(), "pulls".into()), cx))
    });
    until(&app, &mut window, "the block was never placed", |_, cx| page.read(cx).block_views.len() == 1);
    let block = info.store.get(&id).unwrap().items.last().unwrap().id().to_owned();
    window.update(|_, _, cx| page.update(cx, |page, cx| page.set_layout(&block, Some(1), 0, cx)));
    for _ in 0..3 {
        app.run_until_parked();
        window.draw();
    }
    (app, window, page, info, id, sections, block)
}

/// A section and a block side by side start level: the block's title bar is inside its card, as the section's is,
/// not over it.
#[test]
fn a_section_and_a_block_in_one_row_have_their_title_bars_level() {
    let data = Data::temp();
    let (app, mut window, page, _info, _id, [a, _], block) = with_a_block_a_column_wide(&data);
    window.update(|_, _, cx| page.update(cx, |page, cx| page.act(Op::MoveTo { id: block.clone(), index: 1 }, cx)));
    for _ in 0..3 {
        app.run_until_parked();
        window.draw();
    }
    let head = |id: &str| crate::ui::spot_at(&format!("card-head-{id}")).unwrap_or_else(|| panic!("{id} has no title bar"));
    let (section, block_head) = (head(&a), head(&block));
    assert_eq!(cell(&a).origin.y, cell(&block).origin.y, "in one row");
    assert_eq!(section.origin.y, block_head.origin.y, "{section:?} and {block_head:?} start level");
    assert_eq!(section.size.height, block_head.size.height);
    assert_eq!(section.origin.y, cell(&a).origin.y + px(1.0), "the title bar is inside the card, under its edge");
    assert_eq!(block_head.origin.y, cell(&block).origin.y + px(1.0));
}

/// A block page with sixty rows, far taller than its card.
fn long_block() -> String {
    fake::page("page", |_| {
        let rows: Vec<Value> = (0..60)
            .map(|i| json!({ "id": 10 + i, "type": "Text", "children": [{ "id": 100 + i, "type": "#text", "text": format!("Row {i}") }] }))
            .collect();
        json!({ "id": 0, "type": "#root", "props": {}, "children": [{ "id": 1, "type": "Stack", "props": {}, "children": rows }] })
    })
}

/// The wheel over a block whose page is taller than its card scrolls that page, not the project page under it.
#[test]
fn the_wheel_over_a_block_taller_than_its_card_scrolls_the_block_not_the_project_page() {
    let data = Data::temp();
    let project = data.root.join("block-scroll-project");
    std::fs::create_dir_all(&project).unwrap();
    let app_data = data.root.join("block-scroll-app-data");
    let _info = InfoStore::open(&app_data);
    data.install_script(
        "longer",
        json!({ "contributes": { "blocks": [{ "id": "long", "title": "Long", "page": "dist/long.html" }] } }),
        &idle("main"),
        &[("long", &long_block())],
        "longer-scope",
    );
    let (app, mut window) = open_sized(Some(size(px(1000.0), px(500.0))), |config| {
        config.plugins = Some(data.paths());
        config.project = project.clone();
        config.project_info = Some(app_data.clone());
    });
    window.update(|w, window, cx| w.open_project_page(project.clone(), window, cx));
    until(&app, &mut window, "the page never loaded", |w, cx| {
        w.shown.project_page.as_ref().is_some_and(|page| page.read(cx).data.is_some())
    });
    let page = window.read(|w, _| w.shown.project_page.clone().unwrap());
    window.update(|_, _, cx| {
        page.update(cx, |page, cx| page.add_at(Place::End, Added::Block("longer".into(), "long".into()), cx))
    });
    until(&app, &mut window, "the block never ran its page", |_, cx| {
        page.read(cx).block_views.values().any(|view| view.read(cx).text().contains("Row 59"))
    });
    let block = window.read(|_, cx| page.read(cx).block_views.values().next().cloned().unwrap());
    window.draw();
    let page_can_scroll = window.read(|_, cx| page.read(cx).scroll.max_offset().y > px(0.0));
    // The block's body starts 385 points down and the page is 500 tall, so 450 is over the block.
    window.simulate_event(gpui::ScrollEvent {
        position: gpui::point(px(500.0), px(450.0)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(-120.0))),
        modifiers: gpui::Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
        source: Default::default(),
    });
    app.run_until_parked();
    window.draw();
    let inner = window.read(|_, cx| block.read(cx).scrolled());
    let outer = -window.read(|_, cx| page.read(cx).scroll.offset().y.as_f32());
    assert!(page_can_scroll, "the project page has no overflow, so the test proves nothing");
    assert!(inner > 0.0 && outer == 0.0, "the block scrolled {inner}, the page {outer}");
}
