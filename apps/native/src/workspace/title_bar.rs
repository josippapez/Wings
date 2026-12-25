//! The title bar, drawn by the app like the desktop's: the sidebar, Back and Forward buttons beside the traffic
//! lights, then the tabs, the new tab button and its menu. Its empty parts move the window.

use crate::workspace::NotifyWorkspace;
use gpui::{
    AnyElement, App, Context, Div, MouseButton, MouseDownEvent, Role, SharedString, Window, WindowControlArea, div,
    prelude::*, px,
};

use crate::{
    actions::{GoBack, GoForward, ToggleSidebar},
    icons::{Icon, icon, plugin_glyph},
    theme,
    ui::{self, ButtonSize, motion, shortcut_icon_button},
};

use super::{Active, Workspace, shortcut_label, views::View};

/// The view switch's width: three 22 point segments, their two gaps and the track's padding.
const VIEW_SWITCH: f32 = 3.0 * 22.0 + 2.0 * 2.0 + 6.0;

/// What the docked nav cluster keeps free at its end, so the switch ends where the sidebar's rows do.
const NAV_END: f32 = 24.0;

/// How near the sidebar's divider the switch may move on a sidebar too narrow for `NAV_END`.
const NAV_END_MIN: f32 = 4.0;

/// The space after the switch when it sits past the divider, before the project bar or a page's head.
const NAV_PAST_GAP: f32 = 12.0;

/// The desktop's `h-10`.
pub(super) const TITLE_BAR_HEIGHT: f32 = 40.0;

/// The width of the shade at a cut end of the tab strip, and how far from its end the strip counts as scrolled.
const TAB_EDGE: f32 = 20.0;
const TAB_EDGE_SLACK: f32 = 1.0;

/// One entry of the new tab menu: a plugin page that offers itself as a new tab.
struct NewPage {
    plugin: String,
    view: String,
    title: String,
    icon: String,
    own: Option<String>,
}

impl Workspace {
    /// The title bar with the tabs, drawn as a piece of its own (`parts`).
    pub(super) fn title_bar_part(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // The Chat and Projects views have no strip: the project bar takes its place.
        if self.view().paged() {
            return self.title_bar(Vec::new(), window, cx);
        }
        let highlight = self.tab_highlight(window, cx);
        // With the Issues plugin's own board, that is the Issues tab, among the plugin pages.
        let strip = self.shown.strip(!self.has_tasks_board());
        let mut named: Vec<(Active, SharedString)> = strip.iter().map(|&tab| (tab, self.strip_label(tab, cx))).collect();
        if self.welcome {
            named.clear();
        }
        self.track_tabs(named, cx);
        let mut tabs: Vec<(Active, AnyElement)> = strip
            .into_iter()
            .filter_map(|active| {
                let (state, focus) = match active {
                    Active::Terminal(id) => {
                        (self.tab_state(id), &self.shown.terminals.iter().find(|tab| tab.id == id)?.focus)
                    }
                    Active::Plugin(id) => (None, &self.shown.plugin_tabs.iter().find(|tab| tab.id == id)?.focus),
                    Active::Project => (None, &self.project_page_focus),
                    Active::Issues => (None, &self.issues_focus),
                };
                let shown = self.tab(active, self.strip_label(active, cx), state, focus, cx);
                Some((active, self.tab_in(active, shown, cx)))
            })
            .collect();
        if self.welcome {
            tabs.clear();
        }
        let mut tabs = self.tab_strip(tabs);
        for (at, ghost) in self.tab_ghosts(cx) {
            tabs.insert(at.min(tabs.len()), ghost);
        }
        // After the tabs, so their indexes in the strip stay what `tab_scroll` reveals by.
        tabs.extend(highlight);
        self.title_bar(tabs, window, cx)
    }

    /// What the strip calls a tab of the shown project.
    fn strip_label(&self, tab: Active, cx: &App) -> SharedString {
        match tab {
            Active::Terminal(id) => self.label(id, cx),
            Active::Plugin(id) => self.shown.plugin_tabs.iter().find(|t| t.id == id).map_or_else(SharedString::default, |t| t.label()),
            Active::Project => "Project page".into(),
            Active::Issues => "Issues".into(),
        }
    }

    pub(super) fn title_bar(&self, tabs: Vec<AnyElement>, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (sidebar, width) = (self.docked(), self.side.width);
        let over = self.nav_overflow(window);
        let chat = self.view().paged();
        // Projects with no home shows no project, so no bar either.
        let blank_projects = self.view() == View::Projects && !self.home_shown();
        // Over a page's head the bar is the nav cluster alone (`chat_head`).
        let headed = self.chat_head(cx);
        let (offset, max) = (self.tab_scroll.offset(), self.tab_scroll.max_offset());
        // Windows' caption buttons lie over the bar's right end, unless a page's head has the row (`chat_head`).
        let caption = if headed { 0.0 } else { ui::caption::width(window) };
        div()
            .id("title-bar")
            // As wide as the window, not as its tabs: wider, the tabs pushed the + button off the window instead of
            // scrolling.
            .when(!headed, |bar| bar.w_full())
            .h(px(TITLE_BAR_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            // Windows moves and maximizes the window itself from the bar's empty parts.
            .when(ui::caption::shown(), |bar| bar.window_control_area(WindowControlArea::Drag))
            .on_mouse_down(MouseButton::Left, |event: &MouseDownEvent, window, _| {
                if event.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
            .child(self.follow_slide(
                "title-bar-slide",
                self.nav_cluster(window, cx),
                move |left, share, _| left.w_auto().min_w(px((width + 12.0 + over) * share)),
            ))
            // In Chat the project bar, where the strip and its buttons are in Terminals.
            .when(chat && !headed && !blank_projects, |bar| {
                let left = if sidebar { width + 12.0 + over } else { self.nav_width(window) };
                bar.child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .child(self.project_bar((window.viewport_size().width.as_f32() - left - caption).max(0.0), true, cx))
                        // The hairline spans the main column, from its edge (12 points before this box) or the window's.
                        .child(
                            div()
                                .absolute()
                                .bottom_0()
                                .right_0()
                                .left(px(-if sidebar { 12.0 + over } else { left }))
                                .h(px(1.0))
                                .bg(gpui::rgba(ui::HAIRLINE)),
                        ),
                )
            })
            // The strip, its buttons and the hairline under them: the chrome's ground is the window's glass.
            .when(!chat, |bar| bar.child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .pr(px(10.0))
                    .child(
                    div()
                        .relative()
                        // On Windows the strip is as wide as its tabs, leaving the rest of the bar to move the window by,
                        // and takes its own presses, so a tab drags as a tab.
                        .map(|strip| if ui::caption::shown() { strip.flex_initial().flex().occlude() } else { strip.flex_1() })
                        .min_w_0()
                        .h_full()
                        .children(ui::spot(|| "tab-strip".into()))
                        .child(
                            div()
                                .id("tabs")
                                .role(Role::TabList)
                                .aria_label("Tabs")
                                .map(|tabs| if ui::caption::shown() { tabs.h_full().min_w_0() } else { tabs.size_full() })
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .overflow_x_scroll()
                                .track_scroll(&self.tab_scroll)
                                .children(tabs)
                                .children(crate::ui::cutoff::clips_on_purpose()),
                        )
                        .children(self.tab_edge(90.0, offset.x < px(-TAB_EDGE_SLACK)))
                        .children(self.tab_edge(270.0, offset.x > -max.x + px(TAB_EDGE_SLACK))),
                    )
                    // With no project there is nothing to open a tab in.
                    .when(!self.welcome, |bar| bar.child(self.new_tab_buttons(cx)))
                    .child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px(1.0))
                            .bg(gpui::rgba(ui::HAIRLINE)),
                    ),
            ))
            .when(caption > 0.0, |bar| {
                // The room under the caption buttons, with the bar's hairline on under it.
                bar.child(div().relative().flex_none().w(px(caption)).h_full().child(
                    div().absolute().bottom_0().left_0().right_0().h(px(1.0)).bg(gpui::rgba(ui::HAIRLINE)),
                ))
            })
            .children(self.tab_drag_listeners(cx))
            .into_any_element()
    }

    /// Back and Forward beside the traffic lights (after the sidebar toggle while the sidebar is hidden), and the view
    /// switch: at the docked sidebar's right edge, or after Forward while it is hidden.
    fn nav_cluster(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let (sidebar, width) = (self.docked(), self.side.width);
        let (back, forward) = (self.can_navigate(true), self.can_navigate(false));
        // Open, it is as wide as the sidebar plus the project bar's padding, so the tabs start where the project name
        // does; sliding, the tabs move with the sidebar's edge.
        div()
            .h_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            .pl(px(ui::zoom::traffic_lights(window)))
            // The switch ends where the sidebar's rows do, 12 points in from its edge.
            .when(sidebar, |left| {
                let (end, over) = self.nav_fit(window);
                left.w(px(width + 12.0 + over)).pr(px(end))
            })
            .when(!sidebar, |left| left.pr(px(4.0)))
            // Docked, the sidebar's footer has the toggle, so three views fit beside the arrows.
            .when(!sidebar, |left| left.child(self.sidebar_toggle()))
            .child(nav_button("go-back", Icon::ArrowLeft, "Back", "[", back))
            .child(nav_button("go-forward", Icon::ArrowRight, "Forward", "]", forward))
            .when(sidebar, |left| left.child(div().flex_1()))
            .child(self.view_switch(cx))
            .children(self.dock_alert(window))
    }

    /// How far `nav_cluster` runs past the docked sidebar's column when the sidebar is dragged narrower than its buttons
    /// and the switch need: what the project bar and a page's head start after, so they never sit under it.
    pub(super) fn nav_overflow(&self, window: &Window) -> f32 {
        self.nav_fit(window).1
    }

    /// What `nav_cluster` keeps free at its end beside the docked sidebar, and how far it runs past the sidebar's column.
    /// The switch ends 12 points in from the sidebar's edge; on a narrower sidebar it moves right, up to `NAV_END_MIN`
    /// from the divider, and narrower still it sits wholly past the divider, at the start of the main column: never
    /// across it.
    fn nav_fit(&self, window: &Window) -> (f32, f32) {
        if !self.docked() {
            return (NAV_END, 0.0);
        }
        let (column, packed) = (self.side.width + 12.0, self.docked_nav_width(window));
        if packed + NAV_END <= column {
            (NAV_END, 0.0)
        } else if packed + 12.0 + NAV_END_MIN <= column {
            (column - packed, 0.0)
        } else {
            (NAV_PAST_GAP, VIEW_SWITCH + NAV_PAST_GAP)
        }
    }

    /// The button that hides or shows the sidebar: in the docked sidebar's footer, and beside the traffic lights while
    /// the sidebar is hidden.
    pub(in crate::workspace) fn sidebar_toggle(&self) -> AnyElement {
        let label = if self.docked() { "Hide sidebar" } else { "Show sidebar" };
        shortcut_icon_button("toggle-sidebar", Icon::PanelLeft, label, Some(shortcut_label("B", false).into()), ButtonSize::Sm)
            .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleSidebar), cx))
            .children(ui::spot(|| "toggle-sidebar".into()))
            .into_any_element()
    }

    /// How wide `nav_cluster` packs beside the docked sidebar: the traffic lights, Back, Forward and the switch.
    fn docked_nav_width(&self, window: &Window) -> f32 {
        ui::zoom::traffic_lights(window) + 2.0 * 28.0 + 3.0 * 4.0 + VIEW_SWITCH
    }

    /// How wide `nav_cluster` is with the sidebar hidden: the traffic lights, three buttons and the switch.
    pub(super) fn nav_width(&self, window: &Window) -> f32 {
        ui::zoom::traffic_lights(window) + 3.0 * 28.0 + 3.0 * 4.0 + VIEW_SWITCH + 4.0 + self.dock_alert_width(window)
    }

    /// Chat, Terminals and Projects, side by side, the one in front lit.
    fn view_switch(&self, cx: &mut Context<Self>) -> AnyElement {
        let view = self.view();
        let key: SharedString = shortcut_label("B", true).into();
        ui::segmented([
            (View::Chat, Icon::MessageSquare, "Chat"),
            (View::Terminals, Icon::Terminal, "Terminals"),
            (View::Projects, Icon::Layers, "Projects"),
        ]
        .map(
            |(target, glyph, name)| {
                let on = view == target;
                let tint = if on { theme::foreground() } else { theme::muted_foreground() };
                ui::segment_of(format!("view-{}", target.key()), name, on, icon(glyph, 14.0, tint))
                    .px(px(4.0))
                    .children(ui::spot(move || format!("view-switch:{name}")))
                    .tooltip(ui::tooltip(name, (target != View::Projects).then(|| key.clone())))
                    .on_click(cx.listener(move |this, _, window, cx| this.set_view(target, None, window, cx)))
            },
        ))
        .flex_none()
        .into_any_element()
    }

    /// A shade over one end of the tab strip where tabs run on past it, so a cut tab reads as continuing. `angle` is the
    /// gradient's, 90 for the start and 270 for the end; it is black, as the bar's own ground may be see-through.
    fn tab_edge(&self, angle: f32, more: bool) -> Option<gpui::Div> {
        let shade = gpui::linear_gradient(
            angle,
            gpui::linear_color_stop(gpui::rgba(0x0000005c), 0.0),
            gpui::linear_color_stop(gpui::rgba(0x00000000), 1.0),
        );
        more.then(|| {
            // No id and no handlers, so a click or a drag on the tab under the shade still reaches the tab.
            let edge = div().absolute().top_0().h_full().w(px(TAB_EDGE)).bg(shade);
            if angle < 180.0 {
                edge.left_0().children(ui::spot(|| "tabs-fade-start".into()))
            } else {
                edge.right_0().children(ui::spot(|| "tabs-fade-end".into()))
            }
        })
    }

    /// The + button, and the chevron beside it that opens the menu of what a new tab can be. With "Choose each time"
    /// in Settings, + opens the menu too.
    fn new_tab_buttons(&self, cx: &mut Context<Self>) -> AnyElement {
        let ask = self.prefs.new_tab == "ask";
        let pages: Vec<NewPage> = self
            .plugins
            .iter()
            .flat_map(|installed| {
                installed
                    .pages
                    .iter()
                    .filter(|page| page.new_tab)
                    .map(move |page| NewPage {
                        plugin: installed.id.clone(),
                        view: page.id.clone(),
                        title: page.title.clone(),
                        icon: installed
                            .plugin
                            .manifest
                            .contributes
                            .views
                            .iter()
                            .find(|view| view.id == page.id)
                            .map(|view| view.icon.clone())
                            .unwrap_or_default(),
                        own: installed.plugin.icon_svg.clone(),
                    })
            })
            .collect();
        // With two or more agents the chat's own entry is one per agent, which each start a new chat of their own; the +
        // button keeps the agent a chat starts with.
        let agents = self.chat_agents();
        let pages: Vec<NewPage> = if agents.len() > 1 {
            pages.into_iter().filter(|page| !self.is_chat_page(&page.plugin, &page.view)).collect()
        } else {
            pages
        };
        let has_page = self.project_info.is_some();
        let mut items: Vec<AnyElement> = agents
            .iter()
            .filter(|_| agents.len() > 1)
            .map(|agent| {
                let provider = agent.provider.clone();
                ui::menu_item_with(
                    SharedString::from(format!("new-tab-chat-{}", agent.provider.replace('/', "-"))),
                    plugin_glyph(&agent.icon, None, 16.0, theme::muted_foreground()),
                    format!("{} chat", agent.name),
                    false,
                    false,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.new_tab_menu = false;
                    this.new_chat_with(&provider, window, cx);
                }))
                .into_any_element()
            })
            .collect();
        items.extend([
            ui::menu_item("new-tab-terminal", Icon::Terminal, "Terminal", false, false)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.new_tab_menu = false;
                    this.new_terminal(window, cx);
                }))
                .into_any_element(),
            ui::menu_item(
                "new-tab-project-page",
                Icon::FileText,
                "Project page",
                false,
                !has_page,
            )
            .when(has_page, |item| {
                item.on_click(cx.listener(|this, _, window, cx| {
                    this.new_tab_menu = false;
                    this.open_project_page(this.config.project.clone(), window, cx);
                }))
            })
            .into_any_element(),
        ]);
        items.extend(pages.into_iter().map(|page| {
            let NewPage {
                plugin,
                view,
                title,
                icon,
                own,
            } = page;
            ui::menu_item_with(
                SharedString::from(format!("new-tab-{plugin}-{view}")),
                plugin_glyph(&icon, own.as_deref(), 16.0, theme::muted_foreground()),
                title,
                false,
                false,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.new_tab_menu = false;
                this.open_plugin_view(&plugin, &view, None, window, cx);
            }))
            .into_any_element()
        }));
        let menu_open = self.new_tab_menu;
        let toggle_menu =
            move |this: &mut Self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.new_tab_menu = !ui::behaviors::was_open("new-tab-menu", menu_open, cx);
                cx.notify_workspace();
            };
        div()
            .flex_none()
            .flex()
            .flex_col()
            .ml(px(4.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        shortcut_icon_button(
                            "new-terminal",
                            Icon::Plus,
                            "New tab",
                            Some(shortcut_label("T", false).into()),
                            ButtonSize::Sm,
                        )
                        .map(|button| {
                            if ask {
                                ui::behaviors::note_press(button, "new-tab-menu", menu_open)
                                    .on_click(cx.listener(toggle_menu))
                            } else {
                                button.on_click(cx.listener(|this, _, window, cx| {
                                    this.new_tab_button(window, cx)
                                }))
                            }
                        })
                        .track_focus(&self.new_focus),
                    )
                    // The desktop's `-ml-1 w-4` chevron, a narrow ghost button.
                    .child(
                        ui::behaviors::note_press(
                            ui::ghost_button(
                                "new-tab-menu",
                                "New tab menu",
                                None,
                                ButtonSize::Sm,
                                None,
                                icon(Icon::ChevronDown, 12.0, theme::muted_foreground()),
                            ),
                            "new-tab-menu",
                            menu_open,
                        )
                        .w(px(16.0))
                        .ml(px(-4.0))
                        .on_click(cx.listener(toggle_menu)),
                    ),
            )
            .children(
                self.popover_phase("new-tab-menu", self.new_tab_menu, cx)
                    .map(|phase| {
                        motion::with_phase(phase, || {
                            ui::popover(
                                ui::menu("new-tab-items", "New tab")
                                    // A popover starts where its column does, so it clears the buttons itself.
                                    .mt(px(32.0))
                                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                        this.new_tab_menu = false;
                                        cx.notify_workspace();
                                    }))
                                    .children(items),
                            )
                        })
                    }),
            )
            .into_any_element()
    }
}

/// Back or Forward: the desktop's `IconButton`, dimmed and inert while there is nowhere to go.
fn nav_button(
    id: &'static str,
    glyph: Icon,
    label: &'static str,
    key: &str,
    enabled: bool,
) -> AnyElement {
    // The desktop's `alt` commands: Alt on top of the usual modifier.
    let shortcut = if cfg!(target_os = "macos") {
        format!("⌥⌘{key}")
    } else {
        format!("Ctrl+Shift+Alt+{key}")
    };
    if !enabled {
        return div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .size(px(28.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .opacity(0.5)
            .a11y_synthetic_children(|builder| {
                builder.parent_node().set_disabled();
            })
            .child(icon(glyph, 16.0, theme::muted_foreground()))
            .into_any_element();
    }
    let action: Box<dyn gpui::Action> = if id == "go-back" {
        Box::new(GoBack)
    } else {
        Box::new(GoForward)
    };
    shortcut_icon_button(id, glyph, label, Some(shortcut.into()), ButtonSize::Sm)
        .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
        .into_any_element()
}
