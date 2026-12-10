//! What the title's menu draws a tab of the project with: its icon, its dot, and a new terminal at the chat's folder.

use crate::chat;
use crate::project_tabs::{Kind, ProjectTab};
use wings_plugin::ui::{Node, icons};
use wings_plugin::{host, task};

/// Lucide's `message-square-text`, for a chat.
const CHAT: [&str; 4] = ["M22 17a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 21.286V5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2z", "M7 11h10", "M7 15h6", "M7 7h8"];
/// Lucide's `app-window`, for a page whose view names no icon the menu knows.
const PAGE: [&str; 4] = ["M4 4h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2z", "M10 4v4", "M2 8h20", "M6 4v4"];
const GLOBE: [&str; 3] = ["M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0", "M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20", "M2 12h20"];
const GIT_COMPARE: [&str; 6] = ["M2 6a3 3 0 1 0 6 0a3 3 0 1 0-6 0", "M12 6h5a2 2 0 0 1 2 2v7", "m15 9-3-3 3-3", "M16 18a3 3 0 1 0 6 0a3 3 0 1 0-6 0", "M12 18H7a2 2 0 0 1-2-2V9", "m9 15 3 3-3 3"];
const GIT_GRAPH: [&str; 6] = ["M2 6a3 3 0 1 0 6 0a3 3 0 1 0-6 0", "M5 9v6", "M2 18a3 3 0 1 0 6 0a3 3 0 1 0-6 0", "M12 3v18", "M16 6a3 3 0 1 0 6 0a3 3 0 1 0-6 0", "M16 15.7A9 9 0 0 0 19 9"];
const TODO: [&str; 5] = ["M13 5h8", "M13 12h8", "M13 19h8", "m3 17 2 2 4-4", "M4 4h4a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1z"];
const SCROLL: [&str; 4] = ["M15 12h-5", "M15 8h-5", "M19 17V5a2 2 0 0 0-2-2H4", "M8 21h12a2 2 0 0 0 2-2v-1a1 1 0 0 0-1-1H11a1 1 0 0 0-1 1v1a2 2 0 1 1-4 0V5a2 2 0 1 0-4 0v2a1 1 0 0 0 1 1h3"];
const GAUGE: [&str; 2] = ["m12 14 4-4", "M3.34 19a10 10 0 1 1 17.32 0"];

/// The picture of a tab: a chat's, a terminal's (a panel's for one docked beside this chat), else its view's icon where the
/// menu knows it, else a window.
pub(crate) fn glyph(tab: &ProjectTab) -> &'static [&'static str] {
    match tab.kind {
        Kind::Chat => &CHAT,
        Kind::Terminal if tab.docked => &icons::PANEL_RIGHT,
        Kind::Terminal => &icons::SQUARE_TERMINAL,
        Kind::Page => match tab.icon.as_deref() {
            Some("message") => &CHAT,
            Some("terminal") => &icons::SQUARE_TERMINAL,
            Some("globe") => &GLOBE,
            Some("git-compare") => &GIT_COMPARE,
            Some("git-graph") => &GIT_GRAPH,
            Some("todo") => &TODO,
            Some("scroll") => &SCROLL,
            Some("gauge") => &GAUGE,
            _ => &PAGE,
        },
    }
}

/// A tab's dot: its agent's status dot while it works or waits on you, else a quiet dot while its terminal runs something.
pub(crate) fn dot(tab: &ProjectTab) -> Option<Node> {
    if tab.working() || tab.blocked() {
        Some(Node::new("Dot").prop("state", tab.state.as_deref().unwrap_or("idle")))
    } else if !tab.running.is_empty() {
        Some(Node::new("Dot").prop("tone", "info"))
    } else {
        None
    }
}

/// A new terminal at the chat's folder, beside the chat: the window stays in the chat, which shows it.
pub(crate) fn new_terminal() {
    let cwd = chat::with(|c| c.cwd.clone());
    task::spawn(async move {
        let _ = host::OpenPane::new().cwd(&cwd).placement("beside").open().await;
    });
}
