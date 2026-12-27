//! The desktop's Inbox (`notification-bell.tsx`, `lib/notifications.ts`): the sidebar row with the unread count, and the
//! list beside it of what agents and plugins said, newest first. An agent that comes to need you or finishes is kept,
//! as is every notification a plugin shows. Opening the list marks everything read.

use crate::workspace::NotifyWorkspace;
use std::{cell::Cell, collections::HashSet, path::PathBuf};

use gpui::{
    AnyElement, Context, Div, ElementId, FontWeight, Role, SharedString, Stateful,
    Window, div, prelude::*, px, rgb, };
use crate::theme::rgba;

use crate::{
    agents::{self, Agent, AgentState},
    icons::{Icon, icon},
    page::plugin::{Notification, NotifyButton},
    theme,
    ui::{self, HAIRLINE},
};

use super::{
    Workspace,
    sidebar::{NAV_GAP, NAV_ROW},
    sound,
    title_bar::TITLE_BAR_HEIGHT,
};

/// The most the list keeps (the desktop's `MAX_NOTIFICATIONS` is 100): a busy day of agents and plugins filled 100.
const MAX: usize = 1000;
/// The desktop's `--chart-1`, the count's colour while a plugin's notification is unread.
const ACCENT: u32 = 0x7aa7f2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Blocked,
    Done,
    Plugin,
}

/// What the list keeps about one thing that happened.
pub(super) struct Event {
    id: usize,
    /// ms since 1970.
    at: u64,
    pub(super) kind: Kind,
    pub(super) title: SharedString,
    /// The project for an agent, the plugin's name for a plugin.
    project: String,
    /// What the agent was waiting for, or the plugin's body.
    pub(super) detail: String,
    /// The agent's pane, for Go to pane.
    pub(super) pane: Option<usize>,
    pub(super) read: bool,
    pub(super) plugin: Option<Notification>,
}

#[derive(Default)]
pub(super) struct Inbox {
    pub(super) events: Vec<Event>,
    /// While the list is open: what was unread when it opened, so those rows stay marked while you look at them.
    pub(super) open: Option<HashSet<usize>>,
    next: usize,
    /// What Clear took away, for Undo while the list stays open.
    cleared: Vec<Event>,
    /// Notifications close together share one sound.
    sound: sound::Burst,
    /// The panes whose agent finished, with a sound, since you last looked at them or opened the list.
    finished: HashSet<usize>,
    /// The same for the tabs whose page runs an agent, like Claude chat's.
    finished_tabs: HashSet<usize>,
    /// The unread count last drawn, and how many times it has gone up since the window opened: each rise beats the
    /// count, as the desktop's `pulse`.
    drawn_unread: Cell<Option<usize>>,
    pulse: Cell<u64>,
}

impl Inbox {
    /// Adds an unread event at the top.
    fn add(
        &mut self,
        kind: Kind,
        title: String,
        project: String,
        detail: String,
        pane: Option<usize>,
        plugin: Option<Notification>,
    ) {
        let id = self.next;
        self.next += 1;
        self.events.insert(
            0,
            Event {
                id,
                at: now_ms(),
                kind,
                title: title.into(),
                project,
                detail,
                pane,
                read: false,
                plugin,
            },
        );
        self.events.truncate(MAX);
    }

    pub(super) fn unread(&self) -> usize {
        self.events.iter().filter(|event| !event.read).count()
    }
}

impl Workspace {
    /// Plays the chosen sound for something new, unless it's off or one just played, as the desktop's
    /// `notificationSound`. `watching`: it's about the pane on screen.
    pub(super) fn notification_sound(&mut self, watching: bool) {
        let settings = self.prefs.notify_sound;
        if watching && !settings.watching {
            return;
        }
        if settings.enabled && self.inbox.sound.due(now_ms()) {
            sound::play(settings.sound);
        }
    }

    /// A tab's agent, like Claude chat's, stopped working: its turn ended or it asks you something. It sounds also in the
    /// tab you're looking at, as `watching` allows; one that finishes again before you look at it sounds once, as a
    /// pane's agent does in `inbox_agents`.
    pub(super) fn tab_agent_stopped(&mut self, tab: usize, state: AgentState) {
        let seen = self.window_active && self.shown.active == super::Active::Plugin(tab);
        if seen {
            self.inbox.finished_tabs.remove(&tab);
        } else if state == AgentState::Done && !self.inbox.finished_tabs.insert(tab) {
            return;
        }
        self.notification_sound(seen);
    }

    /// A plugin's notification, unread.
    pub(super) fn inbox_plugin(&mut self, notification: Notification) {
        self.notification_sound(false);
        let title = if notification.title.is_empty() {
            notification.name.clone()
        } else {
            notification.title.clone()
        };
        let (project, detail) = (notification.name.clone(), notification.body.clone());
        self.inbox.add(
            Kind::Plugin,
            title,
            project,
            detail,
            None,
            Some(notification),
        );
    }

    /// Keeps each agent that came to need you or finished since the last check. One you are looking at, in the window
    /// in front, counts as read.
    pub(super) fn inbox_agents(&mut self, before: &std::collections::HashMap<usize, Agent>) {
        let seen = self.window_active.then(|| self.focused_pane()).flatten();
        if let Some(pane) = seen {
            self.inbox.finished.remove(&pane);
        }
        let mut changed: Vec<(usize, Agent)> = self
            .agents
            .iter()
            .filter(|(pane, agent)| {
                before.get(pane).is_some_and(|was| was.state != agent.state)
                    && matches!(agent.state, AgentState::Blocked | AgentState::Done)
            })
            .map(|(pane, agent)| (*pane, agent.clone()))
            .collect();
        changed.sort_by_key(|(pane, _)| *pane);
        // The agent you're looking at goes from working to idle, never done (the detector's `with_done`): its turn's end
        // sounds all the same, as `watching` allows.
        let ended_here = self.agents.iter().any(|(pane, agent)| {
            agent.state == AgentState::Idle
                && before.get(pane).is_some_and(|was| was.state == AgentState::Working)
        });
        if ended_here {
            self.notification_sound(true);
        }
        for (pane, agent) in changed {
            let name = agent
                .name
                .clone()
                .unwrap_or_else(|| agents::label(agent.kind).to_owned());
            let project = self
                .projects
                .iter()
                .find(|project| project.path.to_string_lossy() == agent.space_id)
                .map_or_else(String::new, |project| project.name.clone());
            let (kind, title, detail) = if agent.state == AgentState::Blocked {
                let waiting = agent.waiting_for.clone();
                (
                    Kind::Blocked,
                    format!("{name} needs you"),
                    waiting.unwrap_or_else(|| "waiting for input".into()),
                )
            } else {
                (Kind::Done, format!("{name} finished"), String::new())
            };
            // Finished again before you looked: a command it ran in the background ended, which starts a turn of its
            // own, and every such turn's end sounded. Its row moves up instead.
            if kind == Kind::Done && seen != Some(pane) && !self.inbox.finished.insert(pane) {
                let unread = self.inbox.events.iter().position(|event| {
                    event.kind == Kind::Done && event.pane == Some(pane) && !event.read
                });
                if let Some(at) = unread {
                    let mut event = self.inbox.events.remove(at);
                    event.at = now_ms();
                    self.inbox.events.insert(0, event);
                    continue;
                }
            }
            self.inbox
                .add(kind, title, project, detail, Some(pane), None);
            self.inbox.events[0].read = seen == Some(pane);
            self.notification_sound(seen == Some(pane));
        }
    }

    pub(super) fn open_inbox(&mut self, cx: &mut Context<Self>) {
        let unread = self.inbox.events.iter().filter(|event| !event.read);
        self.inbox.open = Some(unread.map(|event| event.id).collect());
        for event in &mut self.inbox.events {
            event.read = true;
        }
        self.inbox.finished.clear();
        self.inbox.finished_tabs.clear();
        cx.notify_workspace();
    }

    pub(super) fn close_inbox(&mut self, cx: &mut Context<Self>) {
        self.inbox.cleared.clear();
        if let Some(open) = self.inbox.open.take() {
            self.leave("inbox", open, crate::ui::motion::POPUP_IN, cx);
        }
    }

    /// Clear: empties the list, keeping what it held until Undo or until the list closes.
    pub(super) fn clear_inbox(&mut self, cx: &mut Context<Self>) {
        if self.inbox.events.is_empty() {
            return;
        }
        self.inbox.cleared = std::mem::take(&mut self.inbox.events);
        cx.notify_workspace();
    }

    /// Undo of Clear: what it took away goes back under what came since.
    pub(super) fn undo_clear_inbox(&mut self, cx: &mut Context<Self>) {
        let cleared = std::mem::take(&mut self.inbox.cleared);
        self.inbox.events.extend(cleared);
        cx.notify_workspace();
    }

    fn inbox_go_to_pane(&mut self, pane: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_inbox(cx);
        let project = self
            .agents
            .get(&pane)
            .map(|agent| PathBuf::from(&agent.space_id));
        match project {
            Some(project) => self.go_to_pane(project, pane, window, cx),
            None => self.show_notice("That pane has closed".into(), String::new(), cx),
        }
    }

    /// A plugin notification's button: its view as a new tab of the notification's project, else the one on screen, or
    /// its link in the browser if the plugin may open it.
    pub(super) fn inbox_button(
        &mut self,
        notification: &Notification,
        button: &NotifyButton,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_inbox(cx);
        match button {
            NotifyButton::Url { url, .. } => {
                let installed = self
                    .plugins
                    .iter()
                    .find(|installed| installed.id == notification.plugin);
                let allowed = installed.is_some_and(|installed| {
                    wings_plugins::fetch::may_open_url(&installed.plugin, url)
                });
                let opened = if allowed {
                    self.open_web_link(&notification.plugin, url, window, cx)
                } else {
                    Err(format!("{} may not open {url}", notification.plugin))
                };
                if let Err(error) = opened {
                    self.show_notice("Couldn't open the link".into(), error, cx);
                }
            }
            NotifyButton::Open { view, args, .. } => {
                let project = notification
                    .project
                    .as_ref()
                    .map_or_else(|| self.config.project.clone(), PathBuf::from);
                self.open_section_view(
                    project,
                    &notification.plugin,
                    view,
                    args.clone(),
                    true,
                    window,
                    cx,
                );
            }
        }
        cx.notify_workspace();
    }

    /// The sidebar's Inbox row, with the unread count in the accent colour while a plugin's notification is unread.
    pub(super) fn inbox_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let unread = self.inbox.unread();
        let accent = self
            .inbox
            .events
            .iter()
            .any(|event| !event.read && event.kind == Kind::Plugin);
        let open = self.inbox.open.is_some();
        // The first count drawn doesn't beat, as the desktop's starts from the count it mounts with.
        if self
            .inbox
            .drawn_unread
            .get()
            .is_some_and(|drawn| unread > drawn)
        {
            self.inbox.pulse.set(self.inbox.pulse.get() + 1);
        }
        self.inbox.drawn_unread.set(Some(unread));
        let pulse = self.inbox.pulse.get();
        let size = super::sidebar::Scale::of(cx);
        super::sidebar::nav_row("inbox", Icon::Inbox, "Inbox", super::sidebar::Look::Plain)
            .aria_label(if unread > 0 {
                format!("Inbox, {unread} unread")
            } else {
                "Inbox".into()
            })
            .aria_expanded(open)
            .when(open, |row| {
                crate::ui::material::row_here(row)
                    .text_color(rgb(theme::foreground()))
            })
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // While the list is open, a click here lands on the layer that closes it.
            .on_click(cx.listener(|this, _, _, cx| this.open_inbox(cx)))
            .when(unread > 0, |row| {
                let count = div()
                    .h(size.px(16.0))
                    .min_w(size.px(16.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(4.0))
                    .rounded_full()
                    .bg(rgba(if accent {
                        ACCENT << 8 | 0xff
                    } else {
                        0xffffff1a
                    }))
                    .text_color(rgb(if accent { 0x17151a } else { theme::foreground() }))
                    .child(if unread > 99 {
                        "99+".to_string()
                    } else {
                        unread.to_string()
                    });
                if pulse == 0 {
                    return row.child(count.text_size(size.px(10.0)));
                }
                // Three beats from the count's middle, its pill and its number, as the desktop's `scale` transform;
                // Reduce motion keeps it still, as the desktop's `animation: none`.
                row.child(ui::motion::tween_zoom(
                    div()
                        .flex_none()
                        .child(ui::motion::surface(count, (0.5, 0.5))),
                    ElementId::NamedInteger("inbox-pulse".into(), pulse),
                    ui::motion::PULSE * ui::motion::PULSE_BEATS,
                    move |count, t, reduced| {
                        let scale = if reduced {
                            1.0
                        } else {
                            ui::motion::pulse_scale(t)
                        };
                        (count.text_size(size.px(10.0) * scale), scale)
                    },
                ))
            })
            .into_any_element()
    }

    /// The open list, beside the sidebar at the Inbox row's height.
    pub(super) fn inbox_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let fresh = self.inbox.open.as_ref()?;
        let left = if self.docked() {
            self.side.width + 8.0
        } else {
            8.0
        };
        let events = &self.inbox.events;
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(rgba(HAIRLINE))
            .py(px(8.0))
            .pr(px(8.0))
            .pl(px(14.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Notifications"),
            )
            .child(xs_button("inbox-clear", "Clear", events.is_empty()).when(
                !events.is_empty(),
                |button| {
                    button.on_click(cx.listener(|this, _, _, cx| this.clear_inbox(cx)))
                },
            ));
        let body = if events.is_empty() {
            div()
                .py(px(40.0))
                .px(px(24.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.0))
                .text_center()
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .child("Nothing yet"),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(rgb(theme::muted_foreground()))
                        .child("When an agent needs you or finishes, it shows up here."),
                )
                .when(!self.inbox.cleared.is_empty(), |body| {
                    let count = self.inbox.cleared.len();
                    body.child(
                        div()
                            .mt(px(8.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(theme::muted_foreground()))
                                    .child(if count == 1 {
                                        "Cleared 1 notification".to_string()
                                    } else {
                                        format!("Cleared {count} notifications")
                                    }),
                            )
                            .child(
                                action_button("inbox-undo", "Undo")
                                    .on_click(cx.listener(|this, _, _, cx| this.undo_clear_inbox(cx))),
                            ),
                    )
                })
                .into_any_element()
        } else {
            let now = now_ms();
            div()
                .id("inbox-list")
                .role(Role::List)
                .max_h(px(384.0))
                .overflow_y_scroll()
                .p(px(6.0))
                .flex()
                .flex_col()
                .children(
                    events
                        .iter()
                        .map(|event| self.inbox_entry(event, fresh.contains(&event.id), now, cx)),
                )
                .into_any_element()
        };
        // A click anywhere else lands on this clear layer and only closes the list, so a click on the Inbox row closes it
        // rather than closing it and opening it again.
        let outside = div()
            .id("inbox-outside")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .on_any_mouse_down(cx.listener(|this, _, _, cx| this.close_inbox(cx)));
        Some(
            outside
                .child(ui::motion::surface(
                    div()
                        .id("inbox-popover")
                        .role(Role::Dialog)
                        .aria_label("Notifications")
                        .absolute()
                        // Beside the Inbox row, the third in the sidebar's nav.
                        .top(px(TITLE_BAR_HEIGHT + 8.0 + 2.0 * (NAV_ROW + NAV_GAP)))
                        // Both edges set and no width: it fills what the window leaves, up to 384.
                        .left(px(left))
                        .right(px(8.0))
                        .max_w(px(384.0))
                        .flex()
                        .flex_col()
                        .rounded(px(8.0))
                        .map(crate::ui::material::floating)
                        .text_color(rgb(theme::foreground()))
                        .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                        .child(header)
                        .child(body),
                    // Base UI's `--transform-origin`: the corner by the Inbox row it opens from.
                    (0.0, 0.0),
                ))
                .into_any_element(),
        )
    }

    fn inbox_entry(
        &self,
        event: &Event,
        fresh: bool,
        now: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = event.id;
        let glyph = match event.kind {
            Kind::Plugin => icon(Icon::Puzzle, 14.0, theme::muted_foreground()).into_any_element(),
            Kind::Blocked => ui::status_dot(AgentState::Blocked).into_any_element(),
            Kind::Done => ui::status_dot(AgentState::Done).into_any_element(),
        };
        let detail = [event.project.as_str(), event.detail.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(": ");
        let mut buttons: Vec<AnyElement> = Vec::new();
        if let Some(notification) = &event.plugin {
            for (index, button) in notification.buttons.iter().enumerate() {
                let (notification, button) = (notification.clone(), button.clone());
                let id = ElementId::NamedInteger(format!("inbox-{id}-button").into(), index as u64);
                buttons.push(
                    action_button(id, button.label().to_owned())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.inbox_button(&notification, &button, window, cx)
                        }))
                        .into_any_element(),
                );
            }
        }
        div()
            .id(("inbox-entry", id as usize))
            .flex()
            .items_start()
            .gap(px(10.0))
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .map(crate::ui::material::row_hover)
            .when(fresh, crate::ui::material::row_here)
            .child(
                div()
                    .mt(px(4.0))
                    .w(px(12.0))
                    .flex_none()
                    .flex()
                    .justify_center()
                    .child(glyph),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(8.0))
                            .text_size(px(13.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(event.title.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(11.0))
                                    .text_color(rgb(theme::muted_foreground()))
                                    .child(super::history::ago(now, event.at)),
                            ),
                    )
                    .child(
                        div()
                            .line_clamp(2)
                            .text_size(px(12.0))
                            .text_color(rgb(theme::muted_foreground()))
                            .child(detail),
                    )
                    .when_some(event.pane, |entry, pane| {
                        entry.child(div().mt(px(6.0)).flex().child(
                            action_button(("inbox-go", id), "Go to pane").on_click(cx.listener(
                                move |this, _, window, cx| this.inbox_go_to_pane(pane, window, cx),
                            )),
                        ))
                    })
                    .when(!buttons.is_empty(), |entry| {
                        entry.child(
                            div()
                                .mt(px(6.0))
                                .flex()
                                .flex_wrap()
                                .gap_x(px(4.0))
                                .children(buttons),
                        )
                    }),
            )
            .into_any_element()
    }
}

#[cfg(feature = "test-support")]
impl Workspace {
    /// Made-up notifications for screenshots, the newest unread: an agent that finished an hour ago, a plugin's with a
    /// button five minutes ago, and an agent that needs you now.
    pub fn sample_inbox(&mut self, cx: &mut Context<Self>) {
        let project = self
            .projects
            .first()
            .map_or_else(String::new, |p| p.name.clone());
        let plugin = Notification {
            plugin: "ci".into(),
            name: "Build bot".into(),
            title: "Build passed".into(),
            body: "main is green after 4 minutes".into(),
            project: None,
            buttons: vec![NotifyButton::Url {
                label: "Open run".into(),
                url: "https://ci.example/run/1".into(),
            }],
            tab: None,
        };
        let inbox = &mut self.inbox;
        inbox.add(
            Kind::Done,
            "Claude finished".into(),
            project.clone(),
            String::new(),
            Some(0),
            None,
        );
        inbox.events[0].at -= 60 * 60 * 1000;
        inbox.events[0].read = true;
        inbox.add(
            Kind::Plugin,
            plugin.title.clone(),
            plugin.name.clone(),
            plugin.body.clone(),
            None,
            Some(plugin),
        );
        inbox.events[0].at -= 5 * 60 * 1000;
        inbox.add(
            Kind::Blocked,
            "Claude needs you".into(),
            project,
            "Allow Bash: cargo test".into(),
            Some(0),
            None,
        );
        cx.notify_workspace();
    }

    pub fn show_inbox(&mut self, cx: &mut Context<Self>) {
        self.open_inbox(cx);
    }
}

/// shadcn's ghost `Button` at size `xs`, in muted type.
fn xs_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .h(px(24.0))
        .flex_none()
        .flex()
        .items_center()
        .px(px(8.0))
        .rounded(px(6.0))
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme::muted_foreground()))
        .when(disabled, |button| {
            button.opacity(0.5).a11y_synthetic_children(|builder| {
                builder.parent_node().set_disabled();
            })
        })
        .when(!disabled, |button| {
            button.cursor_pointer().hover(|style| {
                style
                    .bg(rgba(0xffffff0f))
                    .text_color(rgb(theme::foreground()))
            })
        })
        .child(label)
}

/// A button in an entry or the empty list: `xs_button` with an outline and full-strength type, so it reads as a button.
fn action_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    xs_button(id, label, false)
        .border_1()
        .border_color(rgba(HAIRLINE))
        .text_color(rgb(theme::foreground()))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_keeps_a_thousand_notifications_and_drops_the_oldest() {
        let mut inbox = Inbox::default();
        for n in 0..1_100 {
            inbox.add(Kind::Done, format!("n{n}"), String::new(), String::new(), None, None);
        }
        assert_eq!(inbox.events.len(), 1000);
        assert_eq!(inbox.events[0].title.as_ref(), "n1099");
        assert_eq!(inbox.events[999].title.as_ref(), "n100");
    }
}
