//! The Chat view's rail of the project's tabs, down the main column's left edge (Settings, Experimental; off by default):
//! a button for each tab with its icon and a mark for what runs in it, and a + for a new chat or terminal at its foot. It
//! is drawn on every page of the view, a chat or not. A chat or a page comes to the front; a terminal is lent to the chat in
//! front, which shows it beside the conversation, and with no chat in front is shown alone, with a head of its own.

use gpui::{AnyElement, Context, SharedString, Window, div, prelude::*, px, rgb};

use crate::{
    agents::AgentState,
    icons::{Icon, icon},
    theme,
    ui::{self, ButtonSize},
};

use super::{
    Active, HAIRLINE, NotifyWorkspace, Workspace,
    agent_list::tab_state,
    context_menu::{Item, MenuTarget},
    pane_card::{HEADER, terminal_slot, TERMINALS},
    project_tab_list::ProjectTab,
    views::View,
};

/// How wide the rail is: a status mark, an icon button and as much room after it, so the button sits in the middle.
const WIDTH: f32 = 2.0 * MARK + 28.0;
/// The room either side of a tab's button, the status dot's on the left.
const MARK: f32 = 14.0;
/// Narrower than this the main column leaves the rail out, so the chat keeps its least column (480) and its gutters.
const BELOW: f32 = WIDTH + 480.0 + 2.0 * 14.0;

impl Workspace {
    /// How wide the rail is in a main column `main_width` wide: none while the setting is off, outside the Chat view or
    /// where the column is too narrow.
    pub(super) fn tabs_rail_width(&self, main_width: f32) -> f32 {
        if self.prefs.chat_tabs_rail && self.view() == View::Chat && !self.welcome && main_width >= BELOW { WIDTH } else { 0.0 }
    }

    /// The rail: the project's tabs at the top, the + at the foot.
    pub(super) fn tabs_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let front_page = match self.shown.active {
            Active::Plugin(page) => Some(page),
            _ => None,
        };
        let items = self.project_tab_list().into_iter().filter_map(|tab| {
            let id = tab.tab.parse::<usize>().ok()?;
            let terminal = tab.kind == "terminal";
            let active = if terminal { Active::Terminal(id) } else { Active::Plugin(id) };
            let docked = terminal && front_page.is_some_and(|page| self.shown.lent.get(&id) == Some(&page));
            Some(self.rail_item(&tab, active, docked, cx))
        });
        div()
            .id("tabs-rail")
            .children(ui::spot(|| "tabs-rail".into()))
            .w(px(WIDTH))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(rgb(theme::surface()))
            .border_r_1()
            .border_color(theme::rgba(HAIRLINE))
            .child(div().id("tabs-rail-list").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(4.0)).pt(px(6.0)).children(items))
            .child(
                div().flex().justify_center().py(px(6.0)).child(
                    ui::icon_button("tabs-rail-new", Icon::Plus, "New chat or terminal", ButtonSize::Sm)
                        .children(ui::spot(|| "rail-new".into()))
                        .on_click(cx.listener(
                        |this, event: &gpui::ClickEvent, _, cx| this.open_menu(MenuTarget::RailNew, event.position(), cx),
                    )),
                ),
            )
            .into_any_element()
    }

    fn rail_item(&self, tab: &ProjectTab, active: Active, docked: bool, cx: &mut Context<Self>) -> AnyElement {
        let current = self.shown.active == active && !self.chat_blank();
        let state = tab.state.as_deref().map(tab_state);
        let mut said = if tab.title.is_empty() { "Untitled tab".to_owned() } else { tab.title.clone() };
        match state {
            Some(AgentState::Blocked) => said.push_str(" · needs you"),
            Some(AgentState::Working) => said.push_str(" · working"),
            _ => {}
        }
        if !tab.running.is_empty() {
            said.push_str(&format!(" · running {}", tab.running.join(", ")));
        }
        if docked {
            said.push_str(" · beside the chat");
        }
        let mark = match state {
            Some(state @ (AgentState::Working | AgentState::Blocked)) => Some(ui::status_dot_slot(state, format!("rail-{}", tab.tab))),
            _ if !tab.running.is_empty() => Some(ui::dot(theme::info()).into_any_element()),
            _ => None,
        };
        div()
            .id(SharedString::from(format!("rail-tab-{}", tab.tab)))
            .flex()
            .items_center()
            .child(div().w(px(MARK)).flex_none().flex().justify_end().pr(px(MARK - 4.0 - 10.0)).children(mark))
            .child(
                ui::ghost_button(
                    SharedString::from(format!("rail-button-{}", tab.tab)),
                    said,
                    None,
                    ButtonSize::Sm,
                    Some(current),
                    icon(glyph(tab, docked), 16.0, if current { theme::foreground() } else { theme::muted_foreground() }),
                )
                .children(ui::spot(|| format!("rail-tab:{}", tab.tab)))
                .on_click(cx.listener(move |this, _, window, cx| this.press_rail_tab(active, window, cx))),
            )
            .into_any_element()
    }

    /// A press of a tab of the rail.
    pub(super) fn press_rail_tab(&mut self, tab: Active, window: &mut Window, cx: &mut Context<Self>) {
        let Active::Terminal(terminal) = tab else {
            return self.show(tab, window, cx);
        };
        match self.shown.active {
            // The chat in front shows it beside the conversation: it brings a terminal lent to it to the front when it hears
            // the list change, so one already lent is taken out and put back to be heard so.
            Active::Plugin(page) if self.shows_terminals(page) => {
                if self.shown.lent.remove(&terminal).is_some_and(|was| was == page) {
                    self.sync_page_terminals(cx);
                }
                self.shown.lent.insert(terminal, page);
                self.sync_pane_visibility(cx);
                cx.notify_workspace();
            }
            _ => {
                // What the Chat view showed before comes back when it closes.
                self.remember_tab();
                self.show_now(tab, window, cx);
            }
        }
    }

    /// The + menu's items: a new chat and a new terminal.
    pub(super) fn rail_new_items(&self) -> Vec<Vec<Item>> {
        let chat = self.has_chat().then(|| super::context_menu::run(|this, window, cx| drop(this.new_chat(window, cx)))).flatten();
        vec![vec![
            Item(Icon::MessageSquareText, "New chat".into(), false, chat),
            Item(
                Icon::SquareTerminal,
                "New terminal".into(),
                false,
                super::context_menu::run(|this, window, cx| {
                    if !this.welcome {
                        let id = this.add_terminal(cx);
                        this.press_rail_tab(Active::Terminal(id), window, cx);
                    }
                }),
            ),
        ]]
    }

    /// A terminal shown alone in the Chat view: the head the chat's side panel has over its terminals, with the terminal in
    /// all the room under it.
    pub(super) fn chat_terminal_card(&self, tab: &super::TerminalTab, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pane = tab.zoomed.unwrap_or(tab.focused);
        if !matches!(self.panes.get(&pane).map(|pane| &pane.view), Some(Ok(_))) {
            return None;
        }
        let said = match (self.pane_info.get(&pane).is_some_and(|info| info.busy), self.opened_for_any_page(pane)) {
            (true, true) => "Running · Claude's terminal",
            (false, true) => "Claude's terminal",
            (true, false) => "Running · your terminal",
            (false, false) => "Your terminal",
        };
        let id = tab.id;
        let head = div()
            .id("chat-terminal-head")
            .children(ui::spot(|| "chat-terminal-head".into()))
            .h(px(HEADER))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.0))
            .pl(px(12.0))
            .pr(px(6.0))
            .border_b_1()
            .border_color(theme::rgba(HAIRLINE))
            .child(div().min_w_0().truncate().font_weight(gpui::FontWeight::SEMIBOLD).child(self.steady_pane_title(tab.focused)))
            .child(div().flex_1().min_w_0().truncate().text_size(px(12.0)).text_color(rgb(theme::muted_foreground())).child(said))
            .child(
                ui::icon_button("chat-terminal-close", Icon::X, "Close the terminal: ends what runs in it", ButtonSize::Sm)
                    .children(ui::spot(|| "chat-terminal-close".into()))
                    .on_click(cx.listener(move |this, _, window, cx| this.close_tab_of(Active::Terminal(id), window, cx))),
            );
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(head)
                // The terminal draws in the window's terminal layer at this slot (`pane_card`).
                .child(div().relative().flex_1().min_h_0().child(ui::slot(TERMINALS, terminal_slot(pane), None)))
                .into_any_element(),
        )
    }
}

/// The picture of a tab: a chat's, a terminal's (a panel's while it is lent to the chat in front), else its view's icon
/// where the rail knows it, else a window.
fn glyph(tab: &ProjectTab, docked: bool) -> Icon {
    match tab.kind {
        "chat" => Icon::MessageSquareText,
        "terminal" if docked => Icon::PanelRight,
        "terminal" => Icon::SquareTerminal,
        _ => match tab.icon.as_deref() {
            Some("message") => Icon::MessageSquareText,
            Some("terminal") => Icon::SquareTerminal,
            Some("globe") => Icon::Globe,
            Some("git-compare") => Icon::GitCompareArrows,
            Some("git-graph") => Icon::GitGraph,
            Some("todo") => Icon::ListTodo,
            Some("scroll") => Icon::ScrollText,
            Some("gauge") => Icon::Gauge,
            _ => Icon::AppWindow,
        },
    }
}

/// For the screenshots.
#[cfg(feature = "test-support")]
impl Workspace {
    /// The rail on, and two terminals named `pnpm dev` and `pnpm test`.
    pub fn shot_chat_rail(&mut self, cx: &mut Context<Self>) {
        self.set_prefs(|prefs| prefs.chat_tabs_rail = true, cx);
        while self.shown.terminals.len() < 2 {
            self.add_terminal(cx);
        }
        let panes: Vec<usize> = self.shown.terminals.iter().map(|tab| tab.focused).collect();
        for (pane, command) in panes.into_iter().zip(["pnpm dev", "pnpm test"]) {
            if let Some(entry) = self.panes.get_mut(&pane) {
                entry.name = Some(command.into());
            }
        }
        cx.notify_workspace();
    }

    /// Those terminals running their programs, put in after the window has settled: the detection takes them out again.
    pub fn shot_chat_rail_running(&mut self, cx: &mut Context<Self>) {
        let panes: Vec<usize> = self.shown.terminals.iter().map(|tab| tab.focused).collect();
        for (pane, command) in panes.into_iter().zip(["pnpm dev", "pnpm test"]) {
            self.pane_info.insert(pane, crate::agents::PaneInfo { command: command.into(), cwd: None, busy: true });
        }
        cx.notify_workspace();
    }

    /// A press on the rail's `nth` terminal.
    pub fn shot_press_rail_terminal(&mut self, nth: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.shown.terminals.get(nth).map(|tab| tab.id) {
            self.press_rail_tab(Active::Terminal(id), window, cx);
        }
    }
}
