//! The Agents section as it is laid out: a header for each project, one line for each agent, the agents an agent opened
//! under its row. A chat's helpers (subagents) are not listed: its own row is all it has.

use gpui::{MouseButton, Pixels, point, px};
use serde_json::json;

use crate::{
    agents::{Agent, AgentKind, AgentState},
    installed::{WINGS_VERSION, fixture::Data},
    page::{
        plugin::{TabAgent, tab_agent},
        runtime::fake,
    },
    workspace::{NotifyWorkspace, sidebar::Scale, tests::open_config},
};

fn chat(name: &str, session: &str, opener: Option<&str>) -> TabAgent {
    TabAgent {
        state: "idle".into(),
        name: name.into(),
        summary: Some("Reading the tests".into()),
        asking: false,
        session_id: Some(session.into()),
        account: None,
        mark: None,
        opener: opener.map(Into::into),
    }
}

fn bounds(name: &str) -> gpui::Bounds<Pixels> {
    crate::ui::spot_at(name).unwrap_or_else(|| panic!("{name} isn't drawn: {:?}", crate::ui::spot_names()))
}

#[test]
fn agents_sit_on_one_line_under_their_project_with_the_ones_they_opened_nested() {
    let data = Data::temp();
    data.install_script("chatty", json!({
        "contributes": { "ui": ["agents"], "views": [{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }] }
    }), &fake::idle("main"), &[("chat", &fake::page("page", |_| json!({ "id": 0, "type": "#root", "children": [] })))], WINGS_VERSION);
    let (app, mut window) = open_config(|config| config.plugins = Some(data.paths()));
    let (parent, child, far, project) = window.update(|w, window, cx| {
        let mut ids = Vec::new();
        for n in 0..3 {
            assert!(w.open_plugin_view("chatty", "chat", Some(json!({ "n": n })), window, cx));
            ids.push(w.shown.plugin_tabs.last().unwrap().id);
        }
        let reports = [
            chat("Parent chat", "s-parent", None),
            chat("Opened chat", "s-child", Some("s-parent")),
            // Opened by a terminal's agent that runs in another project.
            chat("Far chat", "s-far", Some("s-terminal")),
        ];
        for (id, report) in ids.iter().zip(reports) {
            w.shown.plugin_tabs.iter().find(|tab| tab.id == *id).unwrap().state.set_agent(Some(report)).unwrap();
        }
        w.agents.insert(900, Agent {
            pane_id: "900".into(), space_id: "/elsewhere".into(), pid: 1, kind: AgentKind::Claude, session_id: Some("s-terminal".into()),
            name: Some("Terminal agent".into()), state: AgentState::Idle, waiting_for: None, args: Vec::new(), launcher: None,
            started_at: 0, state_since: None, direct: true, summary: None, weak_name: false, claude_dir: None,
        });
        cx.notify_workspace();
        (ids[0], ids[1], ids[2], w.tab_agent_project(&w.config.project))
    });
    app.run_until_parked();
    window.draw();

    // A header for each project, in the order its first agent came: the terminal's agent (pane agents come first) is in
    // the other project.
    let (here, there) = (bounds(&format!("agent-group:{project}")), bounds("agent-group:/elsewhere"));
    assert!(there.origin.y < here.origin.y, "the terminal's group comes first: {there:?} {here:?}");
    // One line each: 30 points tall at the default text size, which is 28 inside the row's 1px border, where its spot is.
    let line = window.read(|_, cx| Scale::of(cx).px(32.5));
    let (p, c, f) = (bounds(&format!("tab-agent-row:{parent}")), bounds(&format!("tab-agent-row:{child}")), bounds(&format!("tab-agent-row:{far}")));
    let terminal = bounds("agent-row:900");
    assert_eq!(p.size.height + px(2.0), line);
    assert_eq!(terminal.size.height + px(2.0), line);
    // The chat a chat opened is under it, a step in. The one a terminal's agent in another project opened is under that
    // agent, not in its own project's group.
    assert!(c.origin.y > p.origin.y && f32::from(c.origin.x - p.origin.x) == 16.0, "{c:?} under {p:?}");
    assert!(f.origin.y > terminal.origin.y && f32::from(f.origin.x - terminal.origin.x) == 16.0, "{f:?} under {terminal:?}");
    assert!(f.origin.y < here.origin.y, "in the other project's group, above this one's header");
}

#[test]
fn a_chat_with_helpers_shows_only_its_own_row() {
    let data = Data::temp();
    data.install_script("chatty", json!({
        "contributes": { "ui": ["agents"], "views": [{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }] }
    }), &fake::idle("main"), &[("chat", &fake::page("page", |_| json!({ "id": 0, "type": "#root", "children": [] })))], WINGS_VERSION);
    let (app, mut window) = open_config(|config| config.plugins = Some(data.paths()));
    let tab = window.update(|w, window, cx| {
        assert!(w.open_plugin_view("chatty", "chat", None, window, cx));
        let tab = w.shown.plugin_tabs.last().unwrap();
        // A report as an older page sends it, with helpers: the sidebar takes the chat and nothing of them.
        let report = tab_agent(&json!({
            "state": "working", "name": "Parent chat", "sessionId": "s-parent",
            "helpers": [{ "id": "a", "name": "Look", "state": "working" }, { "id": "b", "name": "Read", "state": "done" }],
        })).unwrap();
        tab.state.set_agent(Some(report)).unwrap();
        let id = tab.id;
        cx.notify_workspace();
        id
    });
    app.run_until_parked();
    window.draw();
    assert!(crate::ui::spot_at(&format!("tab-agent-row:{tab}")).is_some(), "the chat's own row: {:?}", crate::ui::spot_names());
    let strays: Vec<_> = crate::ui::spot_names().into_iter().filter(|name| name.starts_with("helper")).collect();
    assert!(strays.is_empty(), "no helper rows or folded line in the sidebar: {strays:?}");
}

/// A terminal an agent opens with `open_pane` remembers that agent, so the OpenCode the user starts in it is listed under the
/// chat that opened it, as a chat an agent opened is, here from another project.
#[test]
fn an_agent_started_in_a_terminal_a_chat_opened_nests_under_that_chat() {
    let data = Data::temp();
    data.install_script("chatty", json!({
        "contributes": { "ui": ["agents"], "views": [{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }] }
    }), &fake::idle("main"), &[("chat", &fake::page("page", |_| json!({ "id": 0, "type": "#root", "children": [] })))], WINGS_VERSION);
    let (app, mut window) = open_config(|config| config.plugins = Some(data.paths()));
    let (chat_tab, pane) = window.update(|w, window, cx| {
        assert!(w.open_plugin_view("chatty", "chat", None, window, cx));
        let tab = w.shown.plugin_tabs.last().unwrap();
        tab.state.set_agent(Some(chat("Parent chat", "s-parent", None))).unwrap();
        let id = tab.id;
        let plan = wings_connect::panes::OpenPlan {
            space_id: w.config.project.to_string_lossy().into_owned(),
            cwd: None,
            input: None,
            run: false,
            next_to: Some(format!("tab-{id}")),
        };
        let pane = w.claude_open_pane(plan, window, cx).unwrap().pane_id.parse::<usize>().unwrap();
        assert_eq!(w.panes[&pane].opener.as_deref(), Some("s-parent"), "the pane remembers the chat that opened it");
        // The user starts OpenCode in it, in a project of its own.
        w.agents.insert(pane, Agent {
            pane_id: pane.to_string(), space_id: "/elsewhere".into(), pid: 1, kind: AgentKind::Opencode, session_id: Some("s-opencode".into()),
            name: Some("OpenCode".into()), state: AgentState::Idle, waiting_for: None, args: Vec::new(), launcher: None,
            started_at: 0, state_since: None, direct: true, summary: None, weak_name: false, claude_dir: None,
        });
        cx.notify_workspace();
        (id, pane)
    });
    app.run_until_parked();
    window.draw();
    let (parent, child) = (bounds(&format!("tab-agent-row:{chat_tab}")), bounds(&format!("agent-row:{pane}")));
    assert!(child.origin.y > parent.origin.y && f32::from(child.origin.x - parent.origin.x) == 16.0, "{child:?} under {parent:?}");
}

/// In the Sessions view a chat's card shows its tab, as the chat's Agents row does.
#[test]
fn a_chat_sessions_card_opens_its_tab() {
    let data = Data::temp();
    data.install_script("chatty", json!({
        "contributes": { "ui": ["agents"], "views": [{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }] }
    }), &fake::idle("main"), &[("chat", &fake::page("page", |_| json!({ "id": 0, "type": "#root", "children": [] })))], WINGS_VERSION);
    let (app, mut window) = open_config(|config| config.plugins = Some(data.paths()));
    let (first, second) = window.update(|w, window, cx| {
        let mut ids = Vec::new();
        for n in 0..2 {
            assert!(w.open_plugin_view("chatty", "chat", Some(json!({ "n": n })), window, cx));
            ids.push(w.shown.plugin_tabs.last().unwrap().id);
        }
        let mut working = chat("Working chat", "s-first", None);
        working.state = "working".into();
        w.shown.plugin_tabs.iter().find(|tab| tab.id == ids[0]).unwrap().state.set_agent(Some(working)).unwrap();
        w.side.sessions = true;
        cx.notify_workspace();
        (ids[0], ids[1])
    });
    app.run_until_parked();
    window.draw();
    window.read(|w, _| assert_eq!(w.shown.active, crate::workspace::Active::Plugin(second)));
    window.simulate_click(bounds(&format!("session-card:tab-{first}")).center(), MouseButton::Left);
    window.read(|w, _| assert_eq!(w.shown.active, crate::workspace::Active::Plugin(first), "the card didn't show its tab"));
}
