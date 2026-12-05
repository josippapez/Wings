//! Settings, Agents: the agent CLIs' connections to Wings, and what agents may do.

use gpui::{AnyElement, Context, Div, SharedString, div, prelude::*, px, rgb};

use crate::{
    theme,
    ui,
    workspace::{Workspace, agent_terminals::Opens},
};

use super::Choose;

/// Where an agent's connection to Wings stands, as its card in Agents names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConnState {
    Checking,
    NotChecked,
    NotInstalled,
    Connected,
    /// Claude Code with its tools but not its status line and hooks, or the other way round.
    Partly,
    NotConnected,
}

impl ConnState {
    fn label(self) -> &'static str {
        match self {
            ConnState::Checking => "Checking…",
            ConnState::NotChecked => "Not checked",
            ConnState::NotInstalled => "Not installed",
            ConnState::Connected => "Connected",
            ConnState::Partly => "Partly connected",
            ConnState::NotConnected => "Not connected",
        }
    }

    fn installed(self) -> bool {
        matches!(
            self,
            ConnState::Connected | ConnState::Partly | ConnState::NotConnected
        )
    }
}

impl Workspace {
    /// Claude Code's connection, as the desktop's Agents chip shows it: whether its sessions get Wings' tools, and its
    /// status line and hooks go through Wings, with Connect, Reconnect and Disconnect for every account at once, then
    /// each account's own state.
    pub(super) fn agents_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        use crate::workspace::claude::Change;
        let link = &self.claude;
        let default = link
            .accounts
            .as_ref()
            .and_then(|accounts| accounts.first())
            .map(|account| account.status.clone());
        let state = match &default {
            None if link.busy => ConnState::Checking,
            None => ConnState::NotChecked,
            Some(s) if !s.claude => ConnState::NotInstalled,
            Some(s) if s.connected && s.statusline => ConnState::Connected,
            Some(s) if s.connected || s.statusline => ConnState::Partly,
            Some(_) => ConnState::NotConnected,
        };
        let summary = match state {
            ConnState::NotInstalled => "Install Claude Code to give it plugin tools.",
            ConnState::NotChecked => "Check whether it is installed and connected, so its sessions can get Wings' and plugin tools.",
            ConnState::Connected => {
                "Its sessions get Wings' and plugin tools, and plugins get its usage numbers. Your own status line \
                 still shows."
            }
            _ => {
                "Connect it so its sessions get Wings' and plugin tools and plugins get its usage numbers. Your own \
                 status line keeps showing, and Disconnect puts your settings back as they were."
            }
        };
        let busy = link.busy;
        let buttons = Self::connection_buttons(
            "claude",
            "Claude Code",
            state,
            busy,
            |this, connect, cx| {
                let change = if connect {
                    Change::Connect(None)
                } else {
                    Change::Disconnect
                };
                this.change_claude(change, cx)
            },
            cx,
        );
        // Not read yet: Check reads it, which then offers Connect.
        let buttons = buttons.when(state == ConnState::NotChecked, |row| {
            row.child(
                ui::button("claude-check", "Check Claude Code", ui::Variant::Secondary, busy, "Check")
                    .children(ui::spot(|| "claude-check".into()))
                    .when(!busy, |b| b.on_click(cx.listener(|this, _, _, cx| this.load_claude_status(cx)))),
            )
        });
        // Its buttons' row stays, empty, while it isn't installed.
        let mut main = vec![Self::connection_card(
            "Claude Code",
            state,
            format!("{summary} Connect and Disconnect apply to every account a project uses."),
            link.error.clone(),
            Some(buttons),
        )];
        if let Some(status) = default.as_ref().filter(|s| s.connected) {
            let on = status.always_load;
            main.push(ui::setting_row(
                "Load Wings tools at session start",
                "Claude sees every plugin tool from the first message, instead of only when something tells it to look. \
                 Takes more of its context. New sessions only.",
                None,
                ui::switch("claude-always-load", on).when(!busy, |s| {
                    s.on_click(cx.listener(move |this, _, _, cx| this.change_claude(Change::Connect(Some(!on)), cx)))
                }),
            ));
            // Each project's own choice, which its menu in the sidebar also opens.
            for (at, project) in self.projects.iter().filter(|entry| !entry.child).enumerate() {
                let chosen = self.spaces.always_load(&project.path.to_string_lossy());
                let said = match chosen.as_ref().map(Vec::len) {
                    None => "Tools at session start: the default.".to_owned(),
                    Some(1) => "Tools at session start: 1 chosen for this project.".to_owned(),
                    Some(count) => format!("Tools at session start: {count} chosen for this project."),
                };
                let path = project.path.clone();
                main.push(ui::setting_row(
                    &project.name,
                    &said,
                    None,
                    ui::button(
                        gpui::ElementId::NamedInteger("tools-at-start-project".into(), at as u64),
                        format!("Choose tools for {}", project.name),
                        ui::Variant::Secondary,
                        false,
                        "Choose…",
                    )
                    .children(ui::spot(move || format!("tools-at-start-project-{at}")))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_tools_at_start(path.clone(), window, cx))),
                ));
            }
        }
        let accounts: Vec<AnyElement> = link
            .accounts
            .iter()
            .flatten()
            .map(|account| {
                let s = &account.status;
                let state = match (s.connected, s.statusline) {
                    (true, true) => "Connected",
                    (true, false) => "Tools only: no status line or hooks",
                    (false, true) => "Status line and hooks only: no tools",
                    (false, false) => "Not connected",
                };
                let (name, folder) = match &account.name {
                    None => ("Default account".to_owned(), "~/.claude".to_owned()),
                    Some(name) => (name.clone(), format!("~/.claude-{name}")),
                };
                ui::setting_row(
                    name,
                    folder,
                    None,
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(theme::muted_foreground()))
                        .child(state),
                )
            })
            .collect();
        let enter = vec![
            self.switch_row(
                "agents-run-commands",
                "Let Claude run commands in new tabs",
                "When Claude opens a tab for a command, like a dev server, Wings presses Enter for it. Claude Code still \
                 asks you before it opens the tab, unless you allowed the tool it uses to open a tab without asking. Off: the command waits \
                 for you to press Enter.",
                self.prefs.agents_run_commands,
                |this, on, cx| this.set_prefs(|prefs| prefs.agents_run_commands = on, cx),
                cx,
            ),
            self.switch_row(
                "agents-message",
                "Let agents message each other",
                "When an agent, or a plugin like the PR tracker, sends a message to another agent, Wings presses Enter \
                 for it, so that agent starts on it. Off: the message waits in its prompt for you to press Enter.",
                self.prefs.agents_message,
                |this, on, cx| this.set_prefs(|prefs| prefs.agents_message = on, cx),
                cx,
            ),
            ui::setting_row(
                "Agent terminals open",
                "Where the first terminal an agent opens for a command goes: in a split below the agent, in a split \
                 to its right, or floating over it. Its next ones follow, and the buttons on the split switch that \
                 agent afterwards.",
                None,
                self.select_of_width(
                    "agent-terminals-open",
                    "Agent terminals open",
                    Opens::CHOICES
                        .into_iter()
                        .map(|(opens, label)| {
                            let choose: Choose = Box::new(move |this, cx| {
                                this.set_prefs(|prefs| prefs.agent_terminals_open = opens, cx)
                            });
                            (label.into(), opens == self.prefs.agent_terminals_open, choose)
                        })
                        .collect(),
                    px(224.0),
                    cx,
                ),
            ),
        ];
        // The CLIs first, as the desktop's Agents section starts with them.
        let mut cards = vec![self.harnesses_card(cx)];
        // Where the desktop puts it: after the CLIs, before the connection.
        cards.extend(self.summaries_card(cx));
        cards.extend(self.semantic_card(cx));
        cards.push(self.sleep_card(cx));
        cards.push(main);
        if !accounts.is_empty() {
            cards.push(accounts);
        }
        cards.push(vec![self.opencode_card(cx)]);
        cards.push(enter);
        cards
    }

    /// OpenCode's connection, as the desktop's OpenCode chip: whether its global config has Wings' MCP server.
    fn opencode_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let link = &self.opencode;
        let state = match &link.status {
            None if link.busy => ConnState::Checking,
            None => ConnState::NotChecked,
            Some(s) if !s.opencode => ConnState::NotInstalled,
            Some(s) if s.connected => ConnState::Connected,
            Some(_) => ConnState::NotConnected,
        };
        let summary = match state {
            ConnState::NotInstalled => "Install OpenCode to give it plugin tools.",
            ConnState::Connected => "Its sessions get Wings' and plugin tools.",
            _ => {
                "Connect it so its sessions get Wings' and plugin tools. Wings adds itself to OpenCode's global \
                 config and keeps the rest of it as it was."
            }
        };
        let buttons = state.installed().then(|| {
            Self::connection_buttons(
                "opencode",
                "OpenCode",
                state,
                link.busy,
                |this, connect, cx| this.change_opencode(connect, cx),
                cx,
            )
        });
        Self::connection_card("OpenCode", state, summary, link.error.clone(), buttons)
    }

    /// An agent's connection card: "<name> · <state>" and what it means, then its buttons. They go under the text, so a
    /// narrow window doesn't squeeze it into a column of single words.
    fn connection_card(
        name: &str,
        state: ConnState,
        summary: impl Into<SharedString>,
        error: Option<String>,
        buttons: Option<Div>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .child(ui::setting_row(
                format!("{name} · {}", state.label()),
                summary,
                error.map(SharedString::from),
                div(),
            ))
            .children(buttons.map(|buttons| {
                div()
                    .flex()
                    .justify_end()
                    .px(px(16.0))
                    .pb(px(12.0))
                    .child(buttons)
            }))
            .into_any_element()
    }

    /// An installed agent's Connect, or Reconnect once it is connected, after Disconnect while it is connected at all.
    /// `change` connects it on `true` and disconnects it on `false`.
    fn connection_buttons(
        id: &str,
        name: &str,
        state: ConnState,
        busy: bool,
        change: fn(&mut Workspace, bool, &mut Context<Workspace>),
        cx: &mut Context<Self>,
    ) -> Div {
        let mut buttons = div().flex().items_center().gap(px(8.0));
        if matches!(state, ConnState::Connected | ConnState::Partly) {
            buttons = buttons.child(
                ui::button(
                    format!("{id}-disconnect"),
                    format!("Disconnect {name}"),
                    ui::Variant::Ghost,
                    busy,
                    "Disconnect",
                )
                .when(!busy, |b| {
                    b.on_click(cx.listener(move |this, _, _, cx| change(this, false, cx)))
                }),
            );
        }
        if state.installed() {
            let (label, variant) = if state == ConnState::Connected {
                ("Reconnect", ui::Variant::Outline)
            } else {
                ("Connect", ui::Variant::Secondary)
            };
            buttons = buttons.child(
                ui::button(
                    format!("{id}-connect"),
                    format!("{label} {name}"),
                    variant,
                    busy,
                    label,
                )
                .when(!busy, |b| {
                    b.on_click(cx.listener(move |this, _, _, cx| change(this, true, cx)))
                }),
            );
        }
        buttons
    }
}
