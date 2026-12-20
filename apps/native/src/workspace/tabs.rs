//! The tab strip: opening, closing, moving and switching tabs, and showing the active one.

use crate::workspace::NotifyWorkspace;
use gpui::{
    AnyElement, App, Context, Div, FocusHandle, Focusable, Stateful, FontWeight, MouseButton,
    MouseDownEvent, Role, SharedString, Window, div, prelude::*, px, rgb, rgba,
};

use crate::ui::behaviors::{Reveal, RevealExt};
use crate::{
    agents::AgentState,
    icons::{Icon, icon, plugin_glyph},
    layout::{Dir, Layout},
    theme,
    ui::{self, ButtonSize},
};

use super::{Active, TerminalTab, Workspace, context_menu::MenuTarget, shortcut_label, views::View};

/// The close button's `top-1 right-1`, measured inside the tab's 1px border.
const CLOSE_INSET: f32 = 3.0;
/// The widest a tab grows for a long name, which it then cuts short.
const TAB_MAX: f32 = 220.0;
/// The design's tab radius.
pub(super) const TAB_RADIUS: f32 = 8.0;

/// The look of the tab shown: a raised pill, which the sliding highlight (`tab_motion`) draws too.
pub(crate) fn raised<E: Styled>(tab: E) -> E {
    ui::material::raised(tab)
}

impl Workspace {
    pub fn active(&self) -> Active {
        self.shown.active
    }

    /// The tabs in strip order: each terminal tab's id, each plugin page's, the project page if it is open, then Issues.
    pub fn tabs(&self) -> Vec<Active> {
        self.shown.strip(!self.has_tasks_board())
    }

    /// A tab is named after its focused pane.
    pub fn label(&self, tab: usize, cx: &App) -> SharedString {
        self.shown.terminals
            .iter()
            .find(|t| t.id == tab)
            .map_or_else(|| "Terminal".into(), |t| self.pane_title(t.focused, cx))
    }

    /// The + button: what Settings, General says it opens. A plugin page that is gone opens a terminal.
    pub(super) fn new_tab_button(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prefs.new_tab == "project" && self.project_info.is_some() {
            return self.open_project_page(self.config.project.clone(), window, cx);
        }
        if let Some((plugin, view)) = self.prefs.new_tab.clone().split_once(':')
            && self.open_plugin_view(plugin, view, None, window, cx)
        {
            return;
        }
        self.new_terminal(window, cx);
    }

    pub fn new_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // With no project there is no folder to open it in.
        if self.welcome {
            return;
        }
        let id = self.add_terminal(cx);
        self.show(Active::Terminal(id), window, cx);
    }

    /// A new terminal tab, not shown.
    pub(super) fn add_terminal(&mut self, cx: &mut Context<Self>) -> usize {
        let pane = self.open_pane(None, None, cx);
        let id = self.next_tab;
        self.next_tab += 1;
        self.shown.terminals.push(TerminalTab {
            id,
            layout: Layout::Pane(pane),
            focused: pane,
            zoomed: None,
            focus: cx.focus_handle().tab_stop(true),
        });
        id
    }

    pub(super) fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.shown.terminals.remove(index);
        for pane in tab.layout.panes() {
            self.panes.remove(&pane);
        }
        if self.shown.lent.remove(&tab.id).is_some() {
            self.sync_page_terminals(cx);
        }
        self.after_closing(Active::Terminal(tab.id), index, window, cx);
    }

    /// Once `closed` has left the strip from `position` (Issues, last, never counts): when it was shown, the neighbour to
    /// its right takes over, else the one to its left, else Issues if it is open, else a new terminal.
    pub(super) fn after_closing(
        &mut self,
        closed: Active,
        position: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shown.active == closed {
            let chat = self.view().paged();
            // The terminal the Chat view showed alone gives it back to what it showed before.
            if chat && matches!(closed, Active::Terminal(_)) {
                return self.show_view_tab(None, window, cx);
            }
            let strip: Vec<Active> = self
                .view_tabs(self.view())
                .into_iter()
                .filter(|tab| *tab != Active::Issues)
                .collect();
            // Chat's strip leaves the terminals out, which come first.
            let position = if chat { position.saturating_sub(self.shown.terminals.len()) } else { position };
            let next = strip
                .get(position)
                .or_else(|| position.checked_sub(1).and_then(|left| strip.get(left)))
                .copied();
            match next {
                Some(next) => self.show(next, window, cx),
                None if self.shown.issues_open => self.show(Active::Issues, window, cx),
                None if chat => self.show_blank(window, cx),
                None => self.new_terminal(window, cx),
            }
        } else {
            self.save(cx);
        }
    }

    pub fn show(&mut self, active: Active, window: &mut Window, cx: &mut Context<Self>) {
        if active == Active::Issues && self.has_tasks_board() {
            self.open_plugin_view("tasks", "board", None, window, cx);
            return;
        }
        // A terminal isn't in the Chat view, but for the one the rail showed alone (`show_chat_terminal`): showing another
        // is what the Terminals view is for.
        if matches!(active, Active::Terminal(_)) && self.view().paged() && !self.home_shown() && self.shown.active != active {
            return self.set_view(View::Terminals, Some(active), window, cx);
        }
        self.show_now(active, window, cx);
    }

    /// Shows the tab on screen again and gives it the keys, as closing the palette, a dialog or a terminal over it does.
    /// With nothing open Issues stands for no tab (`show_blank`), and the view stays blank instead of opening Issues.
    pub(super) fn show_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shown.active != Active::Issues || !self.chat_blank() {
            return self.show(self.shown.active, window, cx);
        }
        self.sync_plugin_visibility(cx);
        self.sync_pane_visibility(cx);
        self.focus_shown(window, cx);
        cx.notify_workspace();
    }

    /// `show` with no view to check.
    pub(super) fn show_now(&mut self, active: Active, window: &mut Window, cx: &mut Context<Self>) {
        let moved = self.shown.active != active;
        if moved {
            // No strip is drawn in Chat, so no tab for a highlight to slide to.
            if self.view().paged() {
                self.begin_fade(cx);
            } else {
                self.begin_tab_motion(cx);
            }
        }
        self.shown.active = active;
        match active {
            Active::Plugin(tab) => self.see_agent(super::sidebar::AgentKey::Tab(tab)),
            Active::Terminal(_) => {
                if let Some(pane) = self.focused_pane() {
                    self.see_agent(super::sidebar::AgentKey::Pane(pane));
                }
            }
            _ => {}
        }
        self.shown.issues_open |= active == Active::Issues;
        if moved {
            self.leave_loose(cx);
        }
        if self.view() == View::Terminals
            && let Some(index) = self.tabs().iter().position(|tab| *tab == active)
        {
            self.tab_scroll.reveal(index, Reveal::Nearest);
        }
        self.sync_plugin_visibility(cx);
        self.sync_pane_visibility(cx);
        if moved {
            // The plugin's sidebars show the terminals of its tab in front.
            self.sync_page_terminals(cx);
        }
        self.focus_shown(window, cx);
        self.sync_project_page(cx);
        self.save(cx);
        cx.notify_workspace();
    }

    /// Gives the keys to what is on screen: the active tab, or the sidebar terminal filling the pane area over it.
    pub(super) fn focus_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.shown.active {
            Active::Terminal(id) => {
                let focused = self
                    .shown
                    .terminals
                    .iter()
                    .find(|tab| tab.id == id)
                    .map(|t| t.focused);
                if let Some(pane) = focused.and_then(|pane| self.panes.get(&pane)) {
                    match &pane.view {
                        Ok(view) => view.focus_handle(cx).focus(window, cx),
                        Err(_) => pane.focus.focus(window, cx),
                    }
                }
            }
            // The page has no focus of its own to land on, so the tab does, and the shortcuts keep working.
            Active::Plugin(id) => {
                if let Some(tab) = self.shown.plugin_tabs.iter().find(|tab| tab.id == id) {
                    tab.focus.focus(window, cx);
                }
            }
            Active::Project => self.project_page_focus.focus(window, cx),
            // Standing for no tab, the blank view's.
            Active::Issues if self.chat_blank() => self.issues_focus.focus(window, cx),
            Active::Issues => self.issues.focus_handle(cx).focus(window, cx),
        }
        if let Some(page) = self.loose_page().and_then(|key| self.loose_terminal(key)) {
            page.view().focus_handle(cx).focus(window, cx);
        }
    }

    /// Paints the active tab's panes, unless a sidebar terminal fills the pane area over them, as the desktop's
    /// `invisible` tab under the terminal page. Hidden terminals keep parsing output and keep their size.
    pub(super) fn sync_pane_visibility(&mut self, cx: &mut Context<Self>) {
        // A lent tab's page draws the pane filling the tab or its focused one, which a split, a zoom or a close changes.
        if !self.shown.lent.is_empty() {
            let terminals: Vec<usize> = self.shown.terminals.iter().map(|tab| tab.id).collect();
            let pages: Vec<usize> = self.shown.plugin_tabs.iter().map(|tab| tab.id).collect();
            self.shown.lent.retain(|terminal, page| terminals.contains(terminal) && pages.contains(page));
            self.sync_page_terminals(cx);
        }
        let shown = self.shown_terminal_panes();
        for (id, pane) in &self.panes {
            if let Ok(view) = &pane.view {
                let visible = shown.contains(id);
                view.update(cx, |view, cx| view.set_visible(visible, cx));
            }
        }
        // A sleeping agent shown again wakes, and one out of sight starts its clock.
        self.wake_shown(cx);
        self.plan_sleep(cx);
    }

    /// Next or previous tab, wrapping round.
    pub(super) fn cycle(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.view_tabs(self.view());
        if tabs.is_empty() {
            return;
        }
        let current = tabs.iter().position(|tab| *tab == self.shown.active).unwrap_or(0);
        let next = if forward {
            (current + 1) % tabs.len()
        } else {
            (current + tabs.len() - 1) % tabs.len()
        };
        self.show(tabs[next], window, cx);
    }

    /// Swaps the active tab with its neighbour of the same kind: terminals among terminals, plugin pages among plugin
    /// pages. Issues stays at the end.
    pub(super) fn move_active_tab(&mut self, right: bool, cx: &mut Context<Self>) {
        self.move_tab(self.shown.active, right, cx);
    }

    /// Where `tab` sits among its own kind, and whether it can move left and right.
    pub(super) fn tab_moves(&self, tab: Active) -> (bool, bool) {
        let len = match tab {
            Active::Terminal(_) => self.shown.terminals.len(),
            Active::Plugin(_) => self.shown.plugin_tabs.len(),
            Active::Project | Active::Issues => 0,
        };
        self.shown.index_of(tab).map_or((false, false), |index| (index > 0, index + 1 < len))
    }

    pub(super) fn move_tab(&mut self, tab: Active, right: bool, cx: &mut Context<Self>) {
        let Some(index) = self.shown.index_of(tab) else {
            return;
        };
        let other = if right {
            index + 1
        } else {
            index.wrapping_sub(1)
        };
        self.move_tab_to(tab, other, cx);
    }

    /// Puts `tab` at `index` among its own kind and saves, as Move Tab Left and Right and letting go of a dragged tab do.
    pub(super) fn move_tab_to(&mut self, tab: Active, index: usize, cx: &mut Context<Self>) {
        fn place<T>(list: &mut Vec<T>, from: Option<usize>, to: usize) -> bool {
            match from {
                Some(from) if from != to && to < list.len() => {
                    let item = list.remove(from);
                    list.insert(to, item);
                    true
                }
                _ => false,
            }
        }
        let from = self.shown.index_of(tab);
        let moved = match tab {
            Active::Terminal(_) => place(&mut self.shown.terminals, from, index),
            Active::Plugin(_) => place(&mut self.shown.plugin_tabs, from, index),
            Active::Project | Active::Issues => false,
        };
        if moved {
            self.save(cx);
            cx.notify_workspace();
        }
    }

    pub(super) fn close_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_blank() {
            return;
        }
        self.close_tab_of(self.shown.active, window, cx);
    }

    pub(super) fn close_tab_of(
        &mut self,
        tab: Active,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match tab {
            Active::Terminal(id) => {
                if let Some(index) = self.shown.terminals.iter().position(|tab| tab.id == id) {
                    self.close_tab(index, window, cx);
                    cx.notify_workspace();
                }
            }
            Active::Plugin(id) => {
                if let Some(index) = self.shown.plugin_tabs.iter().position(|tab| tab.id == id) {
                    self.close_plugin_tab(index, window, cx);
                    cx.notify_workspace();
                }
            }
            Active::Project => {
                self.close_project_page(window, cx);
                cx.notify_workspace();
            }
            Active::Issues => {
                self.close_issues(window, cx);
                cx.notify_workspace();
            }
        }
    }

    fn close_issues(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let position = self.tabs().len() - 1;
        self.shown.issues_open = false;
        self.after_closing(Active::Issues, position, window, cx);
    }

    pub(super) fn tab(
        &self,
        active: Active,
        label: SharedString,
        state: Option<AgentState>,
        focus: &FocusHandle,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        // While a sidebar terminal fills the pane area, no tab is the one shown, as in the desktop app.
        let selected = self.shown.active == active && self.loose_page().is_none();
        let id = match active {
            Active::Terminal(id) => SharedString::from(format!("terminal-tab-{id}")),
            Active::Plugin(id) => SharedString::from(format!("plugin-tab-{id}")),
            Active::Project => "project-tab".into(),
            Active::Issues => "issues-tab".into(),
        };
        let glyph = match (state, active) {
            (Some(state), _) => crate::ui::status_dot_slot(state, id.clone()),
            (None, Active::Terminal(_)) => {
                icon(Icon::Terminal, 14.0, theme::muted_foreground()).into_any_element()
            }
            (None, Active::Plugin(tab)) => self.plugin_tab_glyph(tab),
            (None, Active::Project) => {
                icon(Icon::FileText, 14.0, theme::muted_foreground()).into_any_element()
            }
            (None, Active::Issues) => {
                icon(Icon::List, 14.0, theme::muted_foreground()).into_any_element()
            }
        };
        let color = if selected {
            theme::foreground()
        } else {
            theme::muted_foreground()
        };
        let splits = match active {
            Active::Terminal(id) => self
                .shown
                .terminals
                .iter()
                .find(|tab| tab.id == id)
                .and_then(|tab| layout_glyph(tab.id, &tab.layout, tab.focused, color)),
            _ => None,
        };
        // The desktop's `size-1.5 rounded-full bg-done` after the title. It doesn't pulse here: an endless animation would
        // redraw the window every frame for as long as a dev server runs.
        let running = match active {
            Active::Terminal(tab) => self.tab_running(tab),
            _ => Vec::new(),
        };
        let running_dot = (!running.is_empty()).then(|| {
            div()
                .id(SharedString::from(format!("{id}-running")))
                .role(Role::Image)
                .aria_label(format!("Running {}", running.join(", ")))
                .size(px(6.0))
                .flex_none()
                .rounded_full()
                .bg(rgb(theme::done()))
                .children(ui::spot(|| format!("running:{active:?}")))
        });
        let tooltip_label: SharedString = if running.is_empty() {
            label.clone()
        } else {
            format!("{label}\nRunning {}", running.join(", ")).into()
        };
        let group = SharedString::from(format!("{id}-group"));
        let close = ui::icon_button(
            SharedString::from(format!("{id}-close")),
            Icon::X,
            "Close tab",
            ButtonSize::Tiny,
        )
        .absolute()
        .top(px(CLOSE_INSET))
        .right(px(CLOSE_INSET))
        .opacity(if selected { 1.0 } else { 0.0 })
        .group_hover(group.clone(), |style| style.opacity(1.0))
        .on_click(cx.listener(move |this, _, window, cx| this.close_tab_of(active, window, cx)));
        // Cmd-1 to Cmd-9 reach the first nine.
        let key = self
            .tabs()
            .iter()
            .position(|tab| *tab == active)
            .filter(|index| *index < 9)
            .map(|index| shortcut_label(&(index + 1).to_string(), false).into());
        // Each tab as wide as its name, up to `TAB_MAX`, and a raised pill for the one shown.
        div()
            .id(id)
            .group(group)
            .role(Role::Tab)
            .aria_label(label.clone())
            .tooltip(ui::tooltip(tooltip_label, key))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.open_menu(MenuTarget::Tab(active), event.position, cx)
                }),
            )
            .aria_selected(selected)
            .track_focus(focus)
            .flex_initial()
            .max_w(px(TAB_MAX))
            // Tabs shrink to 100 before the strip scrolls: at 144, five in a 1000 point window cut the first to a letter.
            // The split map and the running dot don't shrink, so they add their room: the title keeps its own.
            .min_w(px(
                100.0 + if splits.is_some() { 22.0 } else { 0.0 } + if running_dot.is_some() { 12.0 } else { 0.0 },
            ))
            .h(px(28.0))
            .relative()
            .flex()
            .items_center()
            .gap(px(7.0))
            .pl(px(12.0))
            // `pr-7`: the close button sits over this room, so the title never runs under it.
            .pr(px(28.0))
            .rounded(px(TAB_RADIUS))
            .border_1()
            .border_color(rgba(0))
            .cursor_pointer()
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(if selected {
                theme::foreground()
            } else {
                theme::muted_foreground()
            }))
            // While the highlight slides to it (`tab_motion`), the highlight is the raised look.
            .when(selected && !self.tab_motion.highlighted, raised)
            .when(!selected && self.dragged_left(active).is_none(), |tab| {
                tab.hover(|style| {
                    crate::ui::material::hovered(style)
                        .text_color(rgb(theme::foreground()))
                })
            })
            .focus_visible(|style| style.border_color(rgb(theme::foreground())))
            // Over the tabs it passes, which don't take the pointer from it, as the sidebar's dragged row.
            .when(self.dragged_left(active).is_some(), |tab| {
                crate::ui::material::dragged(tab.cursor_grabbing().block_mouse_except_scroll())
            })
            // Not a window drag: a press that moves 5px drags the tab instead.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.press_tab(active, event.position, cx)
                }),
            )
            .on_click(cx.listener(move |this, event, window, cx| {
                if this.tab_drag_click(event) {
                    return;
                }
                this.leave_loose(cx);
                this.show(active, window, cx)
            }))
            .children(ui::spot(|| format!("tab:{active:?}")))
            .child(glyph)
            .child(div().min_w_0().truncate().child(label))
            .children(running_dot)
            .children(splits)
            .child(close)
    }

    /// A plugin page's tab icon: the one its view names in the manifest, as the desktop's `PluginGlyph`.
    fn plugin_tab_glyph(&self, tab: usize) -> AnyElement {
        let page = self.shown.plugin_tabs.iter().find(|page| page.id == tab);
        let installed = page.and_then(|page| self.plugins.iter().find(|p| p.id == page.plugin));
        let name = installed
            .zip(page)
            .and_then(|(installed, page)| {
                let views = &installed.plugin.manifest.contributes.views;
                views.iter().find(|view| view.id == page.view)
            })
            .map_or("", |view| view.icon.as_str());
        let own = installed.and_then(|installed| installed.plugin.icon_svg.as_deref());
        plugin_glyph(name, own, 14.0, theme::muted_foreground())
    }
}

/// The desktop's `LayoutGlyph`: a 16 by 12 map of a tab's splits after its title, the focused pane filled. Only for a
/// tab of more than one pane.
fn layout_glyph(tab: usize, layout: &Layout, focused: usize, color: u32) -> Option<AnyElement> {
    const W: f32 = 16.0;
    const H: f32 = 12.0;
    const GAP: f32 = 1.5;
    fn rects(node: &Layout, x: f32, y: f32, w: f32, h: f32, out: &mut Vec<(usize, [f32; 4])>) {
        match node {
            Layout::Pane(id) => out.push((*id, [x, y, w, h])),
            Layout::Split {
                dir: Dir::Row,
                ratio,
                a,
                b,
            } => {
                let first = (w - GAP) * ratio;
                rects(a, x, y, first, h, out);
                rects(b, x + first + GAP, y, w - first - GAP, h, out);
            }
            Layout::Split {
                dir: Dir::Column,
                ratio,
                a,
                b,
            } => {
                let first = (h - GAP) * ratio;
                rects(a, x, y, w, first, out);
                rects(b, x, y + first + GAP, w, h - first - GAP, out);
            }
        }
    }
    let mut boxes = Vec::new();
    rects(layout, 0.5, 0.5, W - 1.0, H - 1.0, &mut boxes);
    if boxes.len() < 2 {
        return None;
    }
    let count = boxes.len();
    Some(
        div()
            .id(SharedString::from(format!("layout-glyph-{tab}")))
            .role(Role::Image)
            .aria_label(format!("{count} panes"))
            .relative()
            .flex_none()
            .w(px(W))
            .h(px(H))
            .children(boxes.into_iter().map(|(id, [x, y, w, h])| {
                let (w, h) = (w.max(1.0), h.max(1.0));
                // An SVG stroke sits on the edge: half of it outside the box, so the outline is drawn half a point out.
                if id == focused {
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(w))
                        .h(px(h))
                        .rounded(px(1.5))
                        .bg(rgb(color))
                        .opacity(0.7)
                } else {
                    div()
                        .absolute()
                        .left(px(x - 0.5))
                        .top(px(y - 0.5))
                        .w(px(w + 1.0))
                        .h(px(h + 1.0))
                        .rounded(px(2.0))
                        .border_1()
                        .border_color(rgb(color))
                        .opacity(0.5)
                }
            }))
            .into_any_element(),
    )
}
