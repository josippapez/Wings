//! The Agents section as it is laid out: a header for each project, one line for each agent, the agents an agent opened
//! under its row, and a chat's helpers under it, the finished ones folded into a line.

use gpui::{MouseButton, Pixels, point, px};
use serde_json::json;

use crate::{
    agents::{Agent, AgentKind, AgentState},
    installed::{WINGS_VERSION, fixture::Data},
    page::{
        plugin::{HelperState, TabAgent, TabHelper},
        runtime::fake,
    },
    workspace::{NotifyWorkspace, sidebar::Scale, tests::open_config},
};

fn chat(name: &str, session: &str, opener: Option<&str>, helpers: Vec<TabHelper>) -> TabAgent {
    TabAgent {
        state: "idle".into(),
        name: name.into(),
        summary: Some("Reading the tests".into()),
        asking: false,
        session_id: Some(session.into()),
        account: None,
        mark: None,
        opener: opener.map(Into::into),
        helpers,
    }
}

fn helper(id: &str, state: HelperState) -> TabHelper {
    TabHelper { id: id.into(), name: format!("Helper {id}"), state, since: Some(1) }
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
            chat("Parent chat", "s-parent", None, vec![helper("a", HelperState::Working), helper("b", HelperState::Done), helper("c", HelperState::Failed)]),
            chat("Opened chat", "s-child", Some("s-parent"), Vec::new()),
            // Opened by a terminal's agent that runs in another project.
            chat("Far chat", "s-far", Some("s-terminal"), Vec::new()),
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
    let (line, small) = window.read(|_, cx| (Scale::of(cx).px(32.5), Scale::of(cx).px(28.0)));
    let (p, c, f) = (bounds(&format!("tab-agent-row:{parent}")), bounds(&format!("tab-agent-row:{child}")), bounds(&format!("tab-agent-row:{far}")));
    let terminal = bounds("agent-row:900");
    assert_eq!(p.size.height + px(2.0), line);
    assert_eq!(terminal.size.height + px(2.0), line);
    // The chat a chat opened is under it, a step in. The one a terminal's agent in another project opened is under that
    // agent, not in its own project's group.
    assert!(c.origin.y > p.origin.y && f32::from(c.origin.x - p.origin.x) == 16.0, "{c:?} under {p:?}");
    assert!(f.origin.y > terminal.origin.y && f32::from(f.origin.x - terminal.origin.x) == 16.0, "{f:?} under {terminal:?}");
    assert!(f.origin.y < here.origin.y, "in the other project's group, above this one's header");

    // The running helper is its own small row; the two finished ones are folded into one line.
    let running = bounds(&format!("helper-row:{parent}:a"));
    assert_eq!(running.size.height + px(2.0), small);
    assert!(running.origin.y > p.origin.y);
    assert!(crate::ui::spot_at(&format!("helper-row:{parent}:b")).is_none(), "a finished helper shows only when its line is opened");
    let fold = bounds(&format!("helper-fold:{parent}"));
    crate::ui::forget_spots();
    window.simulate_click(point(fold.origin.x + fold.size.width / 2.0, fold.origin.y + fold.size.height / 2.0), MouseButton::Left);
    app.run_until_parked();
    window.draw();
    assert!(crate::ui::spot_at(&format!("helper-row:{parent}:b")).is_some() && crate::ui::spot_at(&format!("helper-row:{parent}:c")).is_some(), "both finished helpers are listed");
}
