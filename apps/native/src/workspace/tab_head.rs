//! The Chat view's head for every page but a chat, which draws its own: a status dot, the shown tab's title as a pill
//! with a chevron, and the project's name, muted, as the chat's head has them (`chat`'s `title_menu`). The pill
//! opens the same searchable menu of the project's tabs: Chats, Terminals and Pages with the shown one checked and an X
//! on the others, then New chat, New terminal and "Search everything", which takes what was typed to the palette.
//!
//! A page with no head of its own has it in the title row, in the project bar; one with a head has it at the head's
//! start, with the page's own content after it (`HeadPlace::left`).

use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, Bounds, Context, ElementId, Entity, Focusable, KeyDownEvent, Pixels, Role, ScrollHandle, SharedString, Subscription, Window,
    canvas, div, prelude::*, px, rgb, rgba,
};

use crate::{
    agents::AgentState,
    icons::{Icon, icon},
    text_field::{FieldEvent, TextField},
    theme,
    ui::{
        self, ButtonSize, Variant,
        behaviors::{DismissReason, FocusRecovery, Reveal, RevealExt, bind_layer},
    },
};

use super::{
    Active, NotifyWorkspace,
    agent_list::tab_state,
    pane_card::{TERMINALS, terminal_slot},
    project_tab_list::ProjectTab,
    tabs_rail::glyph,
    title_bar::TITLE_BAR_HEIGHT,
    Workspace,
};

/// The chat's head: the gap between its parts (a row's `m`), the pill's height, and its padding.
const GAP: f32 = 8.0;
const PILL_HEIGHT: f32 = 28.0;
/// What the pill takes besides its title: padding, border, the gap and the chevron.
const PILL_EXTRA: f32 = 2.0 * 10.0 + 2.0 + 4.0 + 12.0;
/// A letter of the pill's 12.8 point semibold title and of the muted 12 point name, as the head counts them.
const TITLE_LETTER: f32 = 8.0;
const NAME_LETTER: f32 = 7.0;
const PILL_MIN: f32 = 84.0;

/// The tab list's row that opens the palette, with its key.
const SEARCH: &str =
    if cfg!(target_os = "macos") { "Search everything ⌘K" } else { "Search everything Ctrl+Shift+K" };
const PILL_MAX: f32 = 240.0;
const NAME_MIN: f32 = 36.0;
const NAME_MAX: f32 = 140.0;
/// The status dot's box.
const DOT: f32 = 10.0;
/// The share of the main column the head may take in the project bar.
pub(super) const BAR_SHARE: f32 = 0.55;
/// What a headed page keeps of its head's row for its own title and buttons.
const HEAD_KEEPS: f32 = 210.0;
/// What the terminal shown alone keeps at the bar's end: its "Your terminal" and Close.
const TERMINAL_TOOLS: f32 = 150.0;
/// How tall the menu's list is at most before it scrolls, and the field's row with the line under it.
const MAX_LIST_HEIGHT: f32 = 360.0;
/// The menu's widest, as the app's other cards cap theirs (the inbox's, a plugin's popover): a long title is cut in it.
const MAX_MENU_WIDTH: f32 = 384.0;
const MAX_QUERY_CHARS: usize = 200;

/// The open menu of tabs: its field and the line the arrow keys are on, by its index in `Workspace::tabs_menu_lines`.
pub(super) struct TabsMenu {
    field: Entity<TextField>,
    highlight: Option<usize>,
    scroll: ScrollHandle,
    recovery: FocusRecovery,
    _events: Subscription,
}

/// Where the pill was last drawn, for the menu to open under.
#[derive(Default)]
pub(super) struct PillBounds(Rc<Cell<Option<Bounds<Pixels>>>>);

/// A tab's line in the menu.
#[derive(Clone)]
struct TabLine {
    active: Active,
    title: SharedString,
    glyph: Icon,
    state: Option<AgentState>,
    running: bool,
    current: bool,
}

/// A line of the menu.
#[derive(Clone)]
enum Line {
    Heading(&'static str),
    Tab(TabLine),
    Separator,
    NewChat,
    /// A new chat that runs one agent, whatever a chat starts with: its provider and name.
    NewChatWith(String, String),
    NewTerminal,
    Search,
}

impl Line {
    /// What the line says, which the search matches.
    fn label(&self) -> Option<SharedString> {
        match self {
            Line::Tab(tab) => Some(tab.title.clone()),
            Line::NewChat => Some("New chat".into()),
            Line::NewChatWith(_, name) => Some(format!("New {name} chat").into()),
            Line::NewTerminal => Some("New terminal".into()),
            Line::Search => Some(SEARCH.into()),
            Line::Heading(_) | Line::Separator => None,
        }
    }

    fn pickable(&self) -> bool {
        self.label().is_some()
    }
}

/// The lines that show for `query`, by their index: every one while nothing is typed; then those whose text holds it, in
/// any case, and "Search everything" whatever is typed, each under the heading or line before it, which shows only when
/// something after it does.
fn shown(lines: &[Line], query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return (0..lines.len()).collect();
    }
    let mut shown = Vec::new();
    let mut heading = None;
    for (at, line) in lines.iter().enumerate() {
        match line {
            Line::Heading(_) | Line::Separator => heading = Some(at),
            line => {
                let holds = matches!(line, Line::Search) || line.label().is_some_and(|label| label.to_lowercase().contains(&query));
                if holds {
                    shown.extend(heading.take());
                    shown.push(at);
                }
            }
        }
    }
    shown
}

/// The line Enter picks and that is drawn lit: the one the arrow keys are on while it shows, else, once something is typed,
/// the first that matches.
fn lit(highlight: Option<usize>, picks: &[usize], typed: bool) -> Option<usize> {
    highlight.filter(|at| picks.contains(at)).or_else(|| picks.first().copied().filter(|_| typed))
}

/// Where Up (`up`) or Down moves the highlight among `picks`, wrapping at the ends.
fn moved(highlight: Option<usize>, picks: &[usize], up: bool) -> Option<usize> {
    let last = picks.len().checked_sub(1)?;
    let next = match highlight.and_then(|at| picks.iter().position(|pick| *pick == at)) {
        Some(place) if up => place.checked_sub(1).unwrap_or(last),
        Some(place) => if place == last { 0 } else { place + 1 },
        None if up => last,
        None => 0,
    };
    Some(picks[next])
}

/// What the status dot before the title says.
pub(super) enum Face {
    State(AgentState),
    Running,
    Idle,
}

/// What the head takes, in points, for a title of `title` letters and a name of `name` letters.
fn head_width(title: usize, name: usize) -> f32 {
    let pill = (title as f32 * TITLE_LETTER + PILL_EXTRA).clamp(PILL_MIN, PILL_MAX);
    let name = (name as f32 * NAME_LETTER).clamp(NAME_MIN, NAME_MAX);
    DOT + GAP + pill + GAP + name
}

impl Workspace {
    /// The Chat view shows a page the head is Wings': any but a chat, which draws its own.
    pub(super) fn tab_head_applies(&self) -> bool {
        if !self.view().paged() || self.welcome {
            return false;
        }
        match self.shown.active {
            Active::Plugin(id) => self.shown.plugin_tabs.iter().find(|tab| tab.id == id).is_some_and(|tab| !self.is_chat_page(&tab.plugin, &tab.view)),
            _ => true,
        }
    }

    /// The shown tab's title and what its dot says. "Nothing open" with no page.
    pub(super) fn head_face(&self) -> (SharedString, Face) {
        if self.chat_blank() {
            return ("Nothing open".into(), Face::Idle);
        }
        let face = |state: Option<AgentState>, running: bool| match (state, running) {
            (Some(state), _) => Face::State(state),
            (None, true) => Face::Running,
            (None, false) => Face::Idle,
        };
        match self.shown.active {
            Active::Terminal(id) => match self.shown.terminals.iter().find(|tab| tab.id == id) {
                Some(tab) => (self.steady_pane_title(tab.focused), face(self.tab_state(id), !self.tab_running(id).is_empty())),
                None => ("Terminal".into(), Face::Idle),
            },
            Active::Plugin(id) => match self.shown.plugin_tabs.iter().find(|tab| tab.id == id) {
                Some(tab) => (tab.label(), face(tab.state.agent().map(|agent| tab_state(&agent.state)), false)),
                None => (SharedString::default(), Face::Idle),
            },
            Active::Project => ("Project page".into(), Face::Idle),
            Active::Issues => ("Issues".into(), Face::Idle),
        }
    }

    /// How wide the head is where it sits unwrapped: its title, a name's worth of room and the dot, at most `room`.
    pub(super) fn tab_head_width(&self, room: f32) -> f32 {
        let (title, _) = self.head_face();
        head_width(title.chars().count(), self.project_label().chars().count()).min(room.max(DOT + GAP + PILL_MIN))
    }

    /// The head: the dot, the title as the menu's pill, and the project's name, at most `cap` wide. With no cap it takes
    /// what its row leaves it, as the chat's own head does.
    pub(super) fn tab_head(&self, cap: Option<f32>, cx: &mut Context<Self>) -> AnyElement {
        let (title, face) = self.head_face();
        let open = self.tabs_menu.is_some();
        let dot = match face {
            Face::State(state) => ui::status_dot_slot(state, "tab-head-dot"),
            Face::Running => div().size(px(DOT)).flex_none().flex().items_center().justify_center().child(ui::dot(theme::info())).into_any_element(),
            Face::Idle => ui::status_dot(AgentState::Idle).into_any_element(),
        };
        let bounds = self.tabs_pill.0.clone();
        let pill = ui::button(
            "tab-head-pill",
            title.clone(),
            Variant::Outline,
            false,
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(div().min_w_0().truncate().font_weight(gpui::FontWeight::SEMIBOLD).child(title.clone()))
                .child(icon(Icon::ChevronDown, 12.0, theme::muted_foreground()).flex_none()),
        )
        .h(px(PILL_HEIGHT))
        .px(px(10.0))
        .rounded(px(8.0))
        .text_size(px(12.8))
        .relative()
        .flex_shrink(1.0)
        .min_w_0()
        .max_w_full()
        .overflow_hidden()
        .aria_expanded(open)
        .children(ui::spot(|| "tab-head-pill".into()))
        .when(open, |mut button| {
            let lit = ui::material::pressed(button.style().clone());
            *button.style() = lit;
            button
        })
        .when(!open, |button| button.tooltip(ui::tooltip(title.clone(), None)))
        .on_click(cx.listener(|this, _, window, cx| this.toggle_tabs_menu(window, cx)))
        .child(canvas(move |at, _, _| bounds.set(Some(at)), |_, _, _, _| {}).absolute().top_0().left_0().size_full());
        div()
            .id("tab-head")
            .children(ui::spot(|| "tab-head".into()))
            .when_some(cap, |head, cap| head.max_w(px(cap)))
            .min_w_0()
            .flex_shrink(1.0)
            .flex()
            .items_center()
            .gap(px(GAP))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(dot)
            .child(pill)
            .child(
                div()
                    .id("project-name")
                    .children(ui::spot(|| "project-name".into()))
                    .min_w(px(0.0))
                    .flex_shrink(1.0)
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(rgb(theme::muted_foreground()))
                    .tooltip(ui::tooltip(self.project_label(), None))
                    .child(self.project_label()),
            )
            .into_any_element()
    }

    /// The terminal shown alone's end of the bar: what it is, muted, and Close, which ends what runs in it. None for
    /// any other page.
    pub(super) fn chat_terminal_tools(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.chat_terminal()?;
        let tab = self.shown.terminals.iter().find(|tab| tab.id == id)?;
        let pane = tab.zoomed.unwrap_or(tab.focused);
        let said = if self.opened_for_any_page(pane) { "Claude's terminal" } else { "Your terminal" };
        Some(
            div()
                .flex_none()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(div().min_w_0().truncate().text_size(px(12.0)).text_color(rgb(theme::muted_foreground())).child(said))
                .child(
                    ui::icon_button("chat-terminal-close", Icon::X, "Close the terminal: ends what runs in it", ButtonSize::Sm)
                        .children(ui::spot(|| "chat-terminal-close".into()))
                        .on_click(cx.listener(move |this, _, window, cx| this.close_tab_of(Active::Terminal(id), window, cx))),
                )
                .into_any_element(),
        )
    }

    /// What the terminal's tools take at the bar's end, for the bar to leave room for.
    pub(super) fn chat_terminal_reserve(&self) -> f32 {
        if self.chat_terminal().is_some() { TERMINAL_TOOLS } else { 0.0 }
    }

    /// A terminal shown alone: it fills the area under the bar, which carries its title.
    pub(super) fn chat_terminal_card(&self, tab: &super::TerminalTab) -> Option<AnyElement> {
        let pane = tab.zoomed.unwrap_or(tab.focused);
        if !matches!(self.panes.get(&pane).map(|pane| &pane.view), Some(Ok(_))) {
            return None;
        }
        // The terminal draws in the window's terminal layer at this slot (`pane_card`).
        Some(div().size_full().relative().child(ui::slot(TERMINALS, terminal_slot(pane), None)).into_any_element())
    }

    /// Where the head's first content would start with no head before it: after the floating nav cluster, or the inset.
    pub(super) fn head_base(&self, window: &Window) -> f32 {
        if self.docked() { self.nav_overflow(window) } else { self.nav_width(window) }
    }

    /// What the head takes at a headed page's start, with the gap after it, and None where the page's own head has no
    /// room for it.
    fn head_start_width(&self, window: &Window) -> f32 {
        let main = self.main_width(window.viewport_size().width);
        let room = main - self.head_base(window) - self.head_end(window);
        self.tab_head_width((room - HEAD_KEEPS).max(0.0))
    }

    /// How much of a headed page's head start the Wings head takes, for `HeadPlace::left`: what the page keeps clear of,
    /// besides the nav cluster it already counts. The page starts its content `left + 8` in, or 14 with nothing there.
    /// None when the page is a chat, which draws its own.
    pub(super) fn head_start_reserve(&self, window: &Window) -> f32 {
        if !self.tab_head_applies() {
            return 0.0;
        }
        self.head_start_width(window) + GAP + if self.head_base(window) > 0.0 { 0.0 } else { 6.0 }
    }

    /// Wings' head over the start of a page's head, in the title row's height, ending where the page's own content starts.
    pub(super) fn head_start(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.tab_head_applies() {
            return None;
        }
        let base = self.head_base(window);
        let start = if base > 0.0 { base + 8.0 } else { 14.0 };
        Some(
            div()
                .id("head-start")
                .absolute()
                .top_0()
                .left(px(start))
                .h(px(TITLE_BAR_HEIGHT))
                .flex()
                .items_center()
                .child(self.tab_head(Some(self.head_start_width(window)), cx))
                .into_any_element(),
        )
    }

    /// The project's tabs as the menu lists them: under Chats, Terminals and Pages (a heading only over a group that has
    /// some), a line, then a new chat, a new terminal and "Search everything".
    fn tabs_menu_lines(&self) -> Vec<Line> {
        let current = (!self.chat_blank()).then_some(self.shown.active);
        let tabs = self.project_tab_list();
        let mut lines = Vec::new();
        for (kind, heading) in [("chat", "Chats"), ("terminal", "Terminals"), ("page", "Pages")] {
            let group: Vec<Line> = tabs
                .iter()
                .filter(|tab| tab.kind == kind)
                .filter_map(|tab| {
                    let id = tab.tab.parse::<usize>().ok()?;
                    let active = if kind == "terminal" { Active::Terminal(id) } else { Active::Plugin(id) };
                    Some(Line::Tab(self.tab_line(tab, active, current == Some(active))))
                })
                .collect();
            if !group.is_empty() {
                lines.push(Line::Heading(heading));
                lines.extend(group);
            }
        }
        if !lines.is_empty() {
            lines.push(Line::Separator);
        }
        if self.has_chat() {
            lines.push(Line::NewChat);
            let agents = self.chat_agents();
            if agents.len() > 1 {
                lines.extend(agents.into_iter().map(|agent| Line::NewChatWith(agent.provider, agent.name)));
            }
        }
        lines.push(Line::NewTerminal);
        lines.push(Line::Search);
        lines
    }

    fn tab_line(&self, tab: &ProjectTab, active: Active, current: bool) -> TabLine {
        TabLine {
            active,
            title: if tab.title.is_empty() { "Untitled tab".into() } else { tab.title.clone().into() },
            glyph: glyph(tab, false),
            state: tab.state.as_deref().map(tab_state).filter(|state| matches!(state, AgentState::Working | AgentState::Blocked)),
            running: !tab.running.is_empty(),
            current,
        }
    }

    pub(super) fn toggle_tabs_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs_menu.is_some() {
            return self.close_tabs_menu(window, cx);
        }
        let field = cx.new(|cx| {
            let mut field = TextField::new(Role::SearchInput, "Search tabs", "Search tabs", px(0.0), cx);
            field.fill = true;
            field.bare = true;
            field.max_chars = Some(MAX_QUERY_CHARS);
            field
        });
        let events = cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
            FieldEvent::Changed => {
                if let Some(menu) = &mut this.tabs_menu {
                    menu.highlight = None;
                }
                this.redraw_tabs_menu(cx);
            }
            FieldEvent::Submit { .. } => this.pick_lit_tabs_line(window, cx),
            FieldEvent::Cancel => this.close_tabs_menu(window, cx),
        });
        let mut recovery = FocusRecovery::default();
        recovery.open(&field.focus_handle(cx), window, cx);
        self.tabs_menu = Some(TabsMenu { field, highlight: None, scroll: ScrollHandle::new(), recovery, _events: events });
        cx.notify_workspace();
    }

    pub(super) fn close_tabs_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut menu) = self.tabs_menu.take() {
            menu.recovery.restore(&menu.field.focus_handle(cx), window, cx);
            self.leave("tabs-menu", menu, ui::motion::POPUP_IN, cx);
            cx.notify_workspace();
        }
    }

    /// Draws a change of the open menu, over the window's pieces, which keep their drawing (`redraw_palette`).
    fn redraw_tabs_menu(&self, cx: &mut Context<Self>) {
        match &self.parts {
            Some(parts) => parts.redraw_window(cx),
            None => cx.notify_workspace(),
        }
    }

    /// The lines that show, and among them the ones that can be picked, for what is typed.
    fn tabs_menu_picks(&self, lines: &[Line], cx: &gpui::App) -> (Vec<usize>, Vec<usize>, bool) {
        let query = self.tabs_menu.as_ref().map(|menu| menu.field.read(cx).text.clone()).unwrap_or_default();
        let visible = shown(lines, &query);
        let picks = visible.iter().copied().filter(|at| lines[*at].pickable()).collect();
        (visible, picks, !query.trim().is_empty())
    }

    fn pick_lit_tabs_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lines = self.tabs_menu_lines();
        let (_, picks, typed) = self.tabs_menu_picks(&lines, cx);
        let highlight = self.tabs_menu.as_ref().and_then(|menu| menu.highlight);
        if let Some(at) = lit(highlight, &picks, typed) {
            self.pick_tabs_line(at, window, cx);
        }
    }

    /// A pick of line `at`: the menu closes and the line's tab shows, or its action runs.
    fn pick_tabs_line(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let lines = self.tabs_menu_lines();
        let Some(line) = lines.get(at).cloned() else { return };
        let query = self.tabs_menu.as_ref().map(|menu| menu.field.read(cx).text.clone()).unwrap_or_default();
        self.close_tabs_menu(window, cx);
        match line {
            Line::Tab(tab) => match tab.active {
                // With no chat in front a terminal shows on its own, and what the view showed comes back when it closes.
                Active::Terminal(_) => {
                    self.remember_tab();
                    self.show_now(tab.active, window, cx);
                }
                active => self.show(active, window, cx),
            },
            Line::NewChat => {
                self.new_chat(window, cx);
            }
            Line::NewChatWith(provider, _) => {
                self.new_chat_with(&provider, window, cx);
            }
            Line::NewTerminal => {
                if !self.welcome {
                    let id = self.add_terminal(cx);
                    self.remember_tab();
                    self.show_now(Active::Terminal(id), window, cx);
                }
            }
            Line::Search => self.open_palette_typed(&query, window, cx),
            Line::Heading(_) | Line::Separator => {}
        }
    }

    /// The X of a tab's line: the tab closes and the menu stays open, so another can be closed.
    fn close_tabs_menu_tab(&mut self, active: Active, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.tabs_menu {
            menu.highlight = None;
        }
        self.close_tab_of(active, window, cx);
        self.redraw_tabs_menu(cx);
    }

    /// The open menu, under the pill.
    pub(super) fn tabs_menu_layer(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.tabs_menu.as_ref()?;
        let trigger = self.tabs_pill.0.get()?;
        let lines = self.tabs_menu_lines();
        let (visible, picks, typed) = self.tabs_menu_picks(&lines, cx);
        let lit_at = lit(menu.highlight, &picks, typed);
        let has_check = lines.iter().any(|line| matches!(line, Line::Tab(_)));
        let rows = visible.iter().enumerate().map(|(place, &at)| match &lines[at] {
            // A line between groups doesn't open the list, right under the field's own.
            Line::Separator if place == 0 => div().into_any_element(),
            Line::Separator => div().relative().my(px(4.0)).h(px(1.0)).bg(rgba(theme::border())).into_any_element(),
            Line::Heading(heading) => div()
                .px(px(6.0))
                .pt(px(6.0))
                .pb(px(2.0))
                .text_size(px(12.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(theme::muted_foreground()))
                .whitespace_nowrap()
                .children(ui::spot(|| format!("menu-heading:{heading}")))
                .child(*heading)
                .into_any_element(),
            Line::Tab(tab) => {
                let title = tab.title.to_string();
                let active = tab.active;
                let dot = match (tab.state, tab.running) {
                    (Some(state), _) => Some(ui::dot(match state {
                        AgentState::Blocked => theme::blocked(),
                        _ => theme::working(),
                    })),
                    (None, true) => Some(ui::dot(theme::info())),
                    (None, false) => None,
                };
                ui::menu_highlight(
                    ui::menu_item_with(
                        ElementId::NamedInteger("tabs-menu-row".into(), at as u64),
                        icon(tab.glyph, 16.0, theme::muted_foreground()),
                        tab.title.clone(),
                        false,
                        false,
                    )
                    .children(ui::spot({
                        let title = title.clone();
                        move || format!("tabs-menu-row:{title}")
                    }))
                    .children(dot.map(|dot| dot.relative()))
                    .when(tab.current, |row| {
                        row.aria_selected(true).child(
                            div()
                                .w(px(20.0))
                                .flex_none()
                                .flex()
                                .justify_center()
                                .child(icon(Icon::Check, 14.0, theme::palette().foreground)),
                        )
                    })
                    .when(!tab.current, |row| {
                        row.child(
                            ui::icon_button(ElementId::NamedInteger("tabs-menu-close".into(), at as u64), Icon::X, format!("Close {title}"), ButtonSize::Tiny)
                                .relative()
                                .flex_none()
                                .children(ui::spot({
                                    let title = title.clone();
                                    move || format!("tabs-menu-close:{title}")
                                }))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.close_tabs_menu_tab(active, window, cx);
                                })),
                        )
                    }),
                    lit_at == Some(at),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.pick_tabs_line(at, window, cx);
                }))
                .into_any_element()
            }
            line => {
                let (glyph, label): (Icon, SharedString) = match &line {
                    Line::NewChat => (Icon::Plus, "New chat".into()),
                    Line::NewChatWith(..) => (Icon::Plus, line.label().unwrap_or_default()),
                    Line::NewTerminal => (Icon::SquareTerminal, "New terminal".into()),
                    _ => (Icon::Search, SEARCH.into()),
                };
                ui::menu_highlight(
                    ui::menu_item_with(
                        ElementId::NamedInteger("tabs-menu-row".into(), at as u64),
                        icon(glyph, 16.0, theme::muted_foreground()),
                        label.clone(),
                        false,
                        false,
                    )
                    .children(ui::spot(move || format!("tabs-menu-row:{label}")))
                    .when(has_check, |row| row.child(div().w(px(20.0)).h(px(14.0)).flex_none())),
                    lit_at == Some(at),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.pick_tabs_line(at, window, cx);
                }))
                .into_any_element()
            }
        });
        let nothing = visible.is_empty().then(|| {
            div().px(px(6.0)).py(px(4.0)).text_size(px(14.0)).text_color(rgb(theme::muted_foreground())).child("No matches")
        });
        let field_row = div()
            .relative()
            .h(px(30.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(6.0))
            .children(ui::spot(|| "tabs-menu-search".into()))
            .child(icon(Icon::Search, 14.0, theme::palette().muted_foreground))
            .child(div().flex_1().min_w_0().overflow_hidden().child(menu.field.clone()));
        let list_height = (window.viewport_size().height - trigger.bottom() - px(48.0)).min(px(MAX_LIST_HEIGHT)).max(px(84.0));
        let list = div()
            .id("tabs-menu-rows")
            .flex()
            .flex_col()
            .max_h(list_height)
            .overflow_y_scroll()
            .track_scroll(&menu.scroll)
            .children(rows)
            .children(nothing);
        let scroll = menu.scroll.clone();
        let panel = ui::menu("tabs-menu", "Tabs")
            .min_w(px(240.0))
            .max_w(px(MAX_MENU_WIDTH))
            .child(field_row)
            .child(ui::menu_separator())
            .child(ui::scroll_fade(list, &menu.scroll, theme::palette().dialog << 8 | 0xff, "tabs-menu").flex().flex_col().children(ui::spot(|| "tabs-menu-rows".into())))
            // Before the field, which would move its caret with the arrows.
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                if event.keystroke.modifiers.modified() || !matches!(key, "up" | "down") {
                    return;
                }
                cx.stop_propagation();
                window.prevent_default();
                let lines = this.tabs_menu_lines();
                let (visible, picks, _) = this.tabs_menu_picks(&lines, cx);
                let Some(menu) = this.tabs_menu.as_mut() else { return };
                menu.highlight = moved(menu.highlight, &picks, key == "up");
                if let Some(place) = menu.highlight.and_then(|at| visible.iter().position(|shown| *shown == at)) {
                    scroll.reveal(place, Reveal::Nearest);
                }
                this.redraw_tabs_menu(cx);
            }));
        let panel = bind_layer(
            panel,
            cx.listener(move |this, reason: &DismissReason, window, cx| {
                // A press on the pill is its own toggle.
                if let DismissReason::OutsidePress(at) = reason
                    && trigger.contains(at)
                {
                    return;
                }
                this.close_tabs_menu(window, cx);
            }),
        );
        Some(ui::dropdown_menu(trigger, false, panel))
    }
}
