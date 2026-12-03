//! "Recent" in the Sessions style of the sidebar: the past Claude Code and OpenCode sessions, newest first, that aren't
//! running in Wings. The list is read from the history on a background thread, kept on the workspace, and read again
//! only when the style is picked, when the window comes to the front (at most every 15 s), and when an agent's session
//! ends, so the one that just closed moves in. The workspace is told only when the list is not what it was.

use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use gpui::{Context, Task};
use wings_agents::history::{Agent, Filter};

use super::SidebarStyle;
use crate::{
    agents::Agent as Running,
    workspace::{
        NotifyWorkspace, Workspace,
        history::{SessionRef, hit_title},
    },
};

/// Rows listed at first, and added by each "Show more".
pub(super) const PAGE: usize = 15;
/// A read caused by the window coming to the front waits this long after the last one.
const EVERY: Duration = Duration::from_secs(15);
/// OpenCode's sessions load in the background, so the list asks again this often while they do.
const OPENCODE_POLL: Duration = Duration::from_secs(2);

/// A past session as a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::workspace) struct Past {
    pub(in crate::workspace) session: SessionRef,
    pub(in crate::workspace) title: String,
    /// The folder's name.
    pub(in crate::workspace) place: String,
    /// When it was last used, in ms.
    pub(in crate::workspace) at: u64,
}

impl Past {
    pub(in crate::workspace) fn agent(&self) -> Agent {
        self.session.agent
    }
}

#[derive(Default)]
pub(in crate::workspace) struct Recent {
    /// Newest first, running ones included: the sidebar leaves those out when it draws.
    pub(in crate::workspace) rows: Vec<Past>,
    /// Sessions the history has, of which `rows` are the first.
    pub(in crate::workspace) total: usize,
    /// Rows asked for, 0 being `PAGE`.
    shown: usize,
    started: Option<Instant>,
    loading: bool,
    again: bool,
    task: Option<Task<()>>,
}

impl Recent {
    pub(super) fn shown(&self) -> usize {
        self.shown.max(PAGE)
    }
}

impl Workspace {
    /// The ids of the sessions that run in Wings, or wait in a pane to resume.
    pub(in crate::workspace) fn running_session_ids(&self) -> HashSet<String> {
        self.agents
            .values()
            .chain(self.loose_agents.values())
            .filter_map(|agent| agent.session_id.clone())
            .chain(self.panes.values().filter_map(|pane| Some(pane.session.as_ref()?.id.clone())))
            .collect()
    }

    /// Whether a session in `before` no longer runs.
    pub(in crate::workspace) fn session_ended<'a>(&self, before: impl Iterator<Item = &'a Running>) -> bool {
        let now: HashSet<_> = self.agents.values().chain(self.loose_agents.values()).filter_map(|a| a.session_id.as_deref()).collect();
        before.filter_map(|agent| agent.session_id.as_deref()).any(|id| !now.contains(id))
    }

    /// Reads the past sessions again, when the Sessions style is shown. `force` skips the wait between two reads.
    pub(in crate::workspace) fn refresh_recent(&mut self, force: bool, cx: &mut Context<Self>) {
        if self.side.style != SidebarStyle::Sessions {
            return;
        }
        let recent = &mut self.side.recent;
        if recent.loading {
            recent.again |= force;
            return;
        }
        if !force && recent.started.is_some_and(|at| at.elapsed() < EVERY) {
            return;
        }
        recent.loading = true;
        recent.started = Some(Instant::now());
        recent.task = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok((sessions, limit)) = this.update(cx, |this, _| {
                    (this.sessions.clone(), this.side.recent.shown() + this.running_session_ids().len())
                }) else {
                    return;
                };
                let found = cx
                    .background_executor()
                    .spawn(async move { sessions.search("", &Filter::default(), limit) })
                    .await;
                let rows: Vec<Past> = found
                    .sessions
                    .iter()
                    .filter_map(|hit| {
                        let session = SessionRef::of_hit(hit)?;
                        let place = session.cwd.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_owned();
                        Some(Past { session, title: hit_title(hit), place, at: hit.last_active_ms })
                    })
                    .collect();
                let (total, loading) = (found.total, found.opencode_loading);
                let Ok((go_on, wait)) = this.update(cx, |this, cx| {
                    let recent = &mut this.side.recent;
                    let changed = recent.rows != rows || recent.total != total;
                    if changed {
                        recent.rows = rows;
                        recent.total = total;
                    }
                    let again = std::mem::take(&mut recent.again);
                    let go_on = again || loading;
                    if !go_on {
                        recent.loading = false;
                    }
                    if changed {
                        cx.notify_workspace();
                    }
                    (go_on, !again)
                }) else {
                    return;
                };
                if !go_on {
                    return;
                }
                if wait {
                    cx.background_executor().timer(OPENCODE_POLL).await;
                }
            }
        }));
    }

    /// "Show more" under Recent.
    pub(in crate::workspace) fn show_more_recent(&mut self, cx: &mut Context<Self>) {
        self.side.recent.shown = self.side.recent.shown() + PAGE;
        cx.notify_workspace();
        self.refresh_recent(true, cx);
    }
}
