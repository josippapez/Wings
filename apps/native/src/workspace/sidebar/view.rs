//! Drawing the sidebar: the desktop's project list with its header buttons, rows, git counts and "Older" group, the edge
//! you drag to resize it, the row you drag to move a project, and the question before a project with tabs open is
//! removed.

use crate::workspace::NotifyWorkspace;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use gpui::{
    AnyElement, Axis, Context, Div, ElementId, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, Role, ScrollEvent, SharedString, StyleRefinement, div, prelude::*, px, rgb, rgba,
};
use wings_spaces::{spaces::GitStatus, worktree::slug};

use crate::ui::behaviors::{Reveal, RevealExt};
use crate::{
    agents,
    icons::{Icon, icon},
    theme,
    ui::{self, behaviors::{EscapeExt, TrapTabExt}, ButtonSize, Variant, motion},
};

use crate::workspace::{
    Workspace,
    context_menu::MenuTarget,
    drag_slot::Slot,
    project::sidebar_foreground,
    project_sections::ListItem,
    views::View,
};

use super::{
    MIN_WIDTH, arrivals::ProjectSnap, now_ms,
    text::{Scale, text_size},
    order::{self, Context as OrderBy, Ordered, Sort},
};

/// How many project rows a long Agents section leaves in view.
const ROWS_KEPT: usize = 4;

impl Workspace {
    pub(in crate::workspace) fn current_project_group(&self, index: usize) -> bool {
        let root = |at: usize| (0..=at).rev().find(|&at| !self.projects[at].child).unwrap_or(at);
        self.projects.iter().position(|entry| entry.path == self.config.project)
            .is_some_and(|active| root(active) == root(index))
    }
    /// The docked sidebar, as wide as it was dragged, while it is docked or still sliding shut. Toggling it slides the
    /// panes over, as the desktop does, while its contents fade, narrowing with it down to the narrowest sidebar and
    /// clipped below that, as the desktop's `min-w-[200px]` list; the terminals refit once the panes hold still.
    pub(in crate::workspace) fn sidebar_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.docked() && !self.side.slide.running {
            return None;
        }
        let width = self.side.width;
        // The list, kept as last drawn until the workspace changes, and the edge that drags it wider.
        let list = match &self.parts {
            Some(parts) => parts
                .sidebar
                .clone()
                .cached(StyleRefinement::default().size_full())
                .into_any_element(),
            None => self.sidebar_column(cx).w_full().into_any_element(),
        };
        let panel = div()
            .relative()
            .flex_none()
            .h_full()
            .child(list)
            .child(self.resize_edge(cx));
        if !self.side.slide.running {
            return Some(panel.w(px(width)).into_any_element());
        }
        let clip = div().flex_none().h_full().overflow_hidden().children(crate::ui::cutoff::clips_on_purpose());
        Some(
            self.follow_slide("sidebar-slide", clip, move |clip, share, opacity| {
                clip.w(px(width * share))
                    .opacity(opacity)
                    .child(panel.w(px((width * share).max(MIN_WIDTH))))
            }),
        )
    }

    /// The 1px line on the docked sidebar's right edge, from the window's top to its bottom. It takes no pointer: it has
    /// no id and no handlers.
    pub(in crate::workspace) fn sidebar_edge_line(&self) -> Option<AnyElement> {
        if !self.docked() && !self.side.slide.running {
            return None;
        }
        let width = self.side.width;
        let line = div()
            .absolute()
            .top_0()
            .h_full()
            .w(px(1.0))
            .left(px((width - 1.0).max(0.0)))
            .bg(gpui::rgba(crate::ui::HAIRLINE));
        Some(self.follow_slide("sidebar-edge-slide", line, move |line, share, _| {
            line.left(px((width * share - 1.0).max(0.0)))
        }))
    }

    /// `element` moving with the docked sidebar while it slides: `animate` gets the share of its width the sidebar
    /// takes and the opacity of its contents, each frame. Just `element` when it isn't sliding.
    pub(in crate::workspace) fn follow_slide<E: IntoElement + 'static>(
        &self,
        name: &'static str,
        element: E,
        animate: impl FnOnce(E, f32, f32) -> E + 'static,
    ) -> AnyElement {
        let slide = &self.side.slide;
        if !slide.running {
            return element.into_any_element();
        }
        let (motion, duration) = (slide.motion, slide.motion.duration());
        motion::tween(
            element,
            ElementId::NamedInteger(name.into(), slide.count as u64),
            duration,
            move |element, t, _| {
                let (share, opacity) = motion.after(duration.mul_f32(t));
                animate(element, share, opacity)
            },
        )
        .into_any_element()
    }

    /// Everything the sidebar lists, for the docked sidebar and the peek: the project list scrolls, and the plugins and
    /// agents stay at the bottom, as in the desktop sidebar.
    pub(in crate::workspace) fn sidebar_column(&self, cx: &mut Context<Self>) -> Div {
        div()
            .text_size(px(text_size(cx)))
            .relative()
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            // The desktop's `nav px-2 pb-2` and its Terminals, the Projects heading, the list, the sections under it,
            // then Settings in `mx-2 mt-1` above the sidebar's `pb-2`.
            .children(self.sidebar_nav(cx))
            .child(match (self.view() == View::Projects, self.sessions_view()) {
                (true, _) => self.homes_header(cx),
                (_, true) => self.sessions_header(cx),
                _ => self.projects_header(cx),
            })
            .child(match (self.view() == View::Projects, self.sessions_view()) {
                (true, _) => self.home_list(cx),
                (_, true) => self.sessions_column(cx),
                _ => self.project_list(cx),
            })
            .children(self.plugin_list(cx))
            .children((!self.sessions_view()).then(|| self.agent_list(cx)).flatten())
            .children(self.dock_line(cx))
            .child(
                div()
                    .mx(px(8.0))
                    .mt(px(4.0))
                    .mb(px(8.0))
                    .children(self.update_row(cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(div().flex_1().min_w_0().child(self.settings_row(cx)))
                            .child(self.theme_button(cx))
                            .when(self.docked(), |row| row.child(self.sidebar_toggle())),
                    ),
            )
            .children(self.drag_listeners(cx))
    }

    pub(super) fn project_order(&self) -> Ordered {
        let tabs = self.tab_agents();
        let busy: HashSet<PathBuf> = self
            .agents
            .values()
            .map(|agent| PathBuf::from(&agent.space_id))
            .chain(tabs.iter().map(|(project, _, _)| project.clone()))
            .collect();
        let mut ordered = order::order(
            &self.projects,
            &OrderBy {
                sort: self.side.sort,
                last_active: &self.side.last_active,
                now: now_ms(),
                active: &self.config.project,
                busy: &busy,
            },
        );
        let keep = |rows: &mut Vec<usize>| {
            let mut filtered = Vec::new();
            let mut at = 0;
            while at < rows.len() {
                let end = (at + 1..rows.len())
                    .find(|&next| !self.projects[rows[next]].child)
                    .unwrap_or(rows.len());
                let group = &rows[at..end];
                let active = group.iter().any(|&index| self.projects[index].path == self.config.project);
                let busy = group.iter().any(|&index| {
                    let path = &self.projects[index].path;
                    self.project_agents(path).iter().any(|state| matches!(state, agents::AgentState::Working | agents::AgentState::Blocked))
                        || tabs.iter().any(|(project, _, agent)| project == path && matches!(agent.state.as_str(), "working" | "blocked"))
                        || self.side.git.status.get(path).is_some_and(|status| status.changed + status.ahead + status.behind > 0)
                });
                if self.side.filters.idle || active || busy {
                    filtered.extend(group.iter().copied().filter(|&index| self.side.filters.worktrees || !self.projects[index].child));
                }
                at = end;
            }
            *rows = filtered;
        };
        keep(&mut ordered.shown);
        keep(&mut ordered.older);
        ordered
    }

    fn project_list(&self, cx: &mut Context<Self>) -> AnyElement {
        // Room for the first rows, which a long Agents section leaves it (`agent_list`): a row with its branch is 42px.
        let order = self.project_order();
        self.follow_project(&order);
        let kept = order.shown.len().min(ROWS_KEPT);
        let list = div()
            .id("sidebar")
            .role(Role::Navigation)
            .aria_label("Repos")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .px(px(8.0))
            .pb(px(8.0))
            .overflow_y_scroll()
            .track_scroll(&self.side.scroll)
            .on_scroll(cx.listener(|this, _: &ScrollEvent, _, _| this.side.follow = None))
            .children(self.project_rows(order, cx));
        ui::scroll_fade(list, &self.side.scroll, theme::glass(), "sidebar")
            .flex_1()
            .flex_basis(Scale::of(cx).px(43.0) * kept as f32 + px(8.0))
            .min_h_0()
            .into_any_element()
    }

    /// Scrolls the list from its top to the project it last went to, as little as it takes, on this draw. Nothing once
    /// the list is scrolled by hand.
    fn follow_project(&self, order: &Ordered) {
        let Some(row) = self.side.follow.as_deref().and_then(|path| self.list_row(path, order.shown.clone())) else {
            return;
        };
        self.side.scroll.set_offset(gpui::point(px(0.0), px(0.0)));
        self.side.scroll.reveal(row, Reveal::Nearest);
    }

    /// The project rows, then the "Older" group and, while it is open, its rows.
    pub(super) fn project_rows(&self, Ordered { shown, older }: Ordered, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let scale = Scale::of(cx);
        let shown = self.dragged_order(shown);
        let tops = older
            .iter()
            .filter(|&&row| !self.projects[row].child)
            .count();
        let open = self.side.older_open;
        let now = cx.background_executor().now();
        let snap = |index: usize| {
            let entry = &self.projects[index];
            let branch = self.side.git.status.get(&entry.path).and_then(|status| status.branch.clone()).or_else(|| entry.branch.clone());
            (entry.path.clone(), ProjectSnap::new(&entry.name, branch, entry.child, self.project_color(&entry.path)))
        };
        let plan = self.side.arrivals.projects.track(shown.iter().chain(&older).map(|&index| snap(index)).collect(), now);
        if plan.fresh {
            self.after_exit(motion::ROW_OUT, cx);
        }
        let mut rows = self.sidebar_rows(&shown, cx);
        // The projects that went, where they were among the listed ones.
        let mut gone = Vec::new();
        for index in 0..=shown.len() {
            let at = shown
                .get(index)
                .and_then(|&row| self.list_row(&self.projects[row].path, shown.clone()))
                .unwrap_or(rows.len());
            gone.extend(plan.ghosts_at("projects", index, |snap| self.project_ghost(snap, cx)).into_iter().map(|ghost| (at, ghost)));
        }
        for (at, ghost) in gone.into_iter().rev() {
            rows.insert(at.min(rows.len()), ghost);
        }
        if tops > 0 {
            rows.push(
                div()
                    .id("older")
                    .role(Role::Button)
                    .aria_label(format!("Older, {tops}"))
                    .mt(px(4.0))
                    .h(px(24.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .text_size(scale.px(11.0))
                    .text_color(rgb(theme::muted_foreground()))
                    .hover(|style| crate::ui::material::hovered(style))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_older(cx)))
                    .children(ui::spot(|| "older".into()))
                    .child(crate::icons::disclosure("older", open, 12.0, theme::muted_foreground()))
                    .child("Older")
                    .child(tops.to_string())
                    .into_any_element(),
            );
        }
        rows.extend(self.disclosure_body("older", open, 1.0, false, now, || self.sidebar_rows(&older, cx)));
        rows
    }

    /// Scrolls the project list just enough to show the row of `path`, the project on screen, which is never under Older,
    /// and keeps it so while the list's room changes (`follow_project`).
    pub(in crate::workspace) fn reveal_project(&mut self, path: &Path) {
        self.side.follow = Some(path.to_path_buf());
    }

    /// Which of the list's children is the row of `path`, the current project's rows and sections being one card.
    fn list_row(&self, path: &Path, shown: Vec<usize>) -> Option<usize> {
        let shown = self.dragged_order(shown);
        let mut position = 0;
        let mut in_card = false;
        let mut row = None;
        for item in self.sidebar_slots(&shown) {
            let card = matches!(&item, ListItem::Row(index) if self.current_project_group(*index));
            if in_card && matches!(&item, ListItem::Sections(..)) {
                continue;
            }
            if card && in_card {
                if matches!(&item, ListItem::Row(index) if self.projects[*index].path == path) {
                    row = Some(position - 1);
                    break;
                }
                continue;
            }
            in_card = card;
            if matches!(&item, ListItem::Row(index) if self.projects[*index].path == path) {
                row = Some(position);
                break;
            }
            position += 1;
        }
        row
    }

    /// "Projects" and its buttons: filter, sort, add.
    fn projects_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let sorts = Sort::ALL.map(|sort| {
            ui::select_item(
                SharedString::from(format!("sort-{}", sort.key())),
                sort.label(),
                sort == self.side.sort,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.set_sort(sort, cx)))
            .children(ui::spot(|| format!("sort:{}", sort.label())))
            .into_any_element()
        });
        let chat = self.view().paged();
        // The desktop's `h-8 pr-2 pl-4`, above the list rather than in it, so it stays put while the list scrolls.
        div()
            .group("projects-header")
            .h(px(32.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .pl(px(8.0))
            .pr(px(8.0))
            .child(self.sidebar_mode(cx))
            .children(ui::spot(|| "list-header:Repos".into()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            // The Chat view's header is "Repos" and a plus: the filter and sort come up where the pointer is.
                            .when(chat, |tools| tools.opacity(0.0).group_hover("projects-header", |style| style.opacity(1.0)))
                    .child(
                        div().relative()
                            .child(ui::icon_button("filter-projects", Icon::SlidersHorizontal, "Filter repos", ButtonSize::Xs)
                                .focusable().tab_stop(true)
                                .aria_expanded(self.side.filter_menu.is_some())
                                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                                    if matches!(event.keystroke.key.as_str(), "enter" | "space" | "down") {
                                        this.toggle_project_filters(window, cx);
                                        cx.stop_propagation();
                                    }
                                }))
                                .on_click(cx.listener(|this, _, window, cx| this.toggle_project_filters(window, cx)))
                                .children(ui::spot(|| "sidebar-filter".into()))
                                .child({
                                    let trigger = self.side.filters.trigger.clone();
                                    gpui::canvas(move |bounds, _, _| trigger.set(Some(bounds)), |_, _, _, _| {}).absolute().top_0().left_0().size_full()
                                }))
                            .children(self.project_filter_menu(cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                ui::behaviors::note_press(
                                    ui::icon_button(
                                        "sort-projects",
                                        Icon::ArrowUpDown,
                                        "Sort repos",
                                        ButtonSize::Xs,
                                    ),
                                    "sort-projects",
                                    self.side.sort_menu,
                                )
                                .on_click(cx.listener({
                                    let open = self.side.sort_menu;
                                    move |this, _, _, cx| {
                                        this.side.sort_menu = !ui::behaviors::was_open("sort-projects", open, cx);
                                        cx.notify_workspace();
                                    }
                                }))
                                .children(ui::spot(|| "sidebar-sort".into())),
                            )
                            .children(
                                self.popover_phase("sort-menu", self.side.sort_menu, cx)
                                    .map(|phase| {
                                        motion::with_phase(phase, || {
                                            ui::popover(
                                                ui::select_menu(sorts)
                                                    .mt(px(28.0))
                                                    .on_mouse_down_out(cx.listener(
                                                        |this, _, _, cx| {
                                                            this.side.sort_menu = false;
                                                            cx.notify_workspace();
                                                        },
                                                    )),
                                            )
                                        })
                                    }),
                            ),
                    )
                    )
                    .child(
                        ui::icon_button("add-project", Icon::Plus, "Add repo", ButtonSize::Xs)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.choose_project(window, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// A project, as the desktop's row: its name and branch, the git counts, and the agents it runs. Pointing at it swaps
    /// the agents' count or pin for the buttons to pin and remove it.
    pub(in crate::workspace) fn sidebar_row(
        &self,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = Scale::of(cx);
        let entry = &self.projects[index];
        let active = entry.path == self.config.project;
        // A worktree's row is lit like a terminal's; the main project's is the lit card around its group.
        let lit = self.row_selected(entry);
        let unread = self.project_unread(&entry.path);
        let states = self.row_agents(entry);
        let agents = states.len();
        let rolled = agents::roll_up(states);
        let dot = |state| ui::status_dot_slot(state, format!("project-{}", entry.path.display()));
        // A project shows its colored tile, with its agents' state beside their count; a worktree shows that state in
        // place of its branch icon.
        let glyph = match rolled {
            _ if !entry.child => {
                super::project_color::tile(&entry.name, self.project_color(&entry.path), 18.0).into_any_element()
            }
            Some(state) => div()
                .size(px(16.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(dot(state))
                .into_any_element(),
            None => project_icon(true),
        };
        let beside_count = rolled.filter(|_| !entry.child).map(dot);
        let status = self.side.git.status.get(&entry.path);
        let branch = status
            .and_then(|status| status.branch.clone())
            .or_else(|| entry.branch.clone());
        let (title, subtitle) = if entry.child {
            worktree_title(&entry.name, branch)
        } else {
            (entry.name.clone(), branch)
        };
        let counts = status.and_then(|status| git_counts(index, status, scale));
        let (beside_title, beside_branch) = if subtitle.is_some() {
            (None, counts)
        } else {
            (counts, None)
        };
        let dragged = self.dragged_top(&entry.path);
        // The dragged row stays under the pointer, so it keeps the buttons of the row pointed at, as the desktop's
        // does; GPUI reports no hover over a row while it is pressed.
        let hovered = self.side.hovered == Some(index) || dragged.is_some();
        let (shown, pinned) = (entry.path.clone(), entry.pinned);
        let (pin_it, remove_it) = (entry.path.clone(), entry.path.clone());
        let page_of = entry.path.clone();
        let menu_of = entry.path.clone();
        let pressed = entry.path.clone();
        let row = div()
            .id(("project", index))
            .role(Role::Button)
            .aria_label(entry.name.clone())
            .aria_selected(active || lit)
            .relative()
            .rounded(px(theme::RADIUS))
            .cursor_pointer()
            // A worktree's row is held off the card's edges, so it doesn't touch them lit or pointed at.
            .when(entry.child, |row| row.mx(px(WORKTREE_INSET)))
            .when(lit, crate::ui::material::row_selected)
            .when(!active && !lit && dragged.is_none(), |row| {
                row.hover(|style| crate::ui::material::hovered(style))
            })
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                let next = if *over {
                    Some(index)
                } else {
                    this.side.hovered.filter(|&at| at != index)
                };
                if this.side.hovered != next {
                    this.side.hovered = next;
                    cx.notify_workspace();
                }
            }))
            .when(dragged.is_some(), |row| {
                crate::ui::material::dragged(row.cursor_grabbing().block_mouse_except_scroll())
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.drag_click() {
                    return;
                }
                this.leave_loose(cx);
                this.switch_project(shown.clone(), window, cx)
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.press_project(&pressed, event.position, cx)
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.open_menu(MenuTarget::Project(menu_of.clone()), event.position, cx)
                }),
            )
            .children(ui::spot(|| format!("project:{}", entry.name)))
            .child(
                // The desktop's `Item`, with its transparent 1px border. The redesign's rows are 44px tall (a worktree's
                // 40px) with or without a branch line, so a project with none is as easy to hit.
                div()
                    .min_h(scale.px(if entry.child { 40.0 } else { 44.0 }))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .border_1()
                    .border_color(rgba(0))
                    .py(px(3.0))
                    .pr(px(if hovered { 86.0 } else { 32.0 }))
                    .pl(px(if entry.child { 24.0 - WORKTREE_INSET } else { 8.0 }))
                    .child(glyph)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .truncate()
                                            .text_size(scale.px(13.0))
                                            .line_height(scale.px(18.0))
                                            .font_weight(if unread {
                                                FontWeight::BOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .when(unread, |name| name.children(ui::spot(|| format!("project-unread:{}", entry.name))))
                                            .text_color(rgb(sidebar_foreground()))
                                            .child(title),
                                    )
                                    .children(beside_title),
                            )
                            .when_some(subtitle, |text, branch| {
                                text.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .flex_1()
                                                .truncate()
                                                .text_size(scale.px(11.0))
                                                .line_height(scale.px(16.0))
                                                .text_color(rgb(theme::muted_foreground()))
                                                .child(branch),
                                        )
                                        .children(beside_branch),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(6.0))
                    .flex()
                    .items_center()
                    .when(!hovered, |slot| {
                        slot.child(
                            div()
                                .when(agents > 0, |slot| {
                                    slot.px(px(4.0))
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .text_size(scale.px(11.0))
                                        .text_color(rgb(theme::muted_foreground()))
                                        .children(beside_count)
                                        .child(agents.to_string())
                                })
                                .when(agents == 0 && pinned, |slot| {
                                    slot.child(
                                        icon(Icon::Pin, 12.0, theme::muted_foreground())
                                            .opacity(0.7)
                                            .mx(px(4.0)),
                                    )
                                }),
                        )
                    })
                    .when(hovered, |slot| {
                        slot.child(
                            ui::icon_button(
                                ("project-page", index),
                                Icon::FileText,
                                "Project page",
                                ButtonSize::Xs,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.open_project_page(page_of.clone(), window, cx)
                                },
                            )),
                        )
                        .when(!entry.child, |buttons| {
                            buttons.child(
                                ui::icon_button(
                                    ("pin-project", index),
                                    if pinned { Icon::PinOff } else { Icon::Pin },
                                    if pinned { "Unpin" } else { "Pin to top" },
                                    ButtonSize::Xs,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| this.pin_project(&pin_it, !pinned, cx),
                                )),
                            )
                        })
                        .child(
                            ui::icon_button(
                                ("remove-project", index),
                                Icon::X,
                                "Remove from sidebar",
                                ButtonSize::Xs,
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.request_remove(remove_it.clone(), window, cx)
                            }))
                            .children(ui::spot(|| format!("project-remove:{}", entry.name))),
                        )
                    }),
            )
            .into_any_element();
        let row = match self.side.arrivals.projects.entering_now(&entry.path, cx.background_executor().now()) {
            Some(number) => motion::row("projects", &format!("{:?}", entry.path), number, motion::Phase::In, row),
            None => row,
        };
        // A project's row can be dragged up or down in the Manual sort, so where it is laid out is noted.
        if self.side.sort == Sort::Manual && !entry.child {
            Slot::new(
                row,
                entry.path.clone(),
                self.side.rows.clone(),
                Axis::Vertical,
                dragged,
            )
            .into_any_element()
        } else {
            row
        }
    }

    /// The edge you drag. Invisible until you point at it. The window listens for the pointer while it is down, so the
    /// drag goes on wherever the pointer is.
    fn resize_edge(&self, cx: &mut Context<Self>) -> AnyElement {
        ui::resize_edge(
            "sidebar-edge",
            "Resize sidebar",
            ui::Side::Right,
            self.side.resize.is_some(),
            cx,
            |this, x, _, cx| this.start_resize(x, cx),
            |this, x, _, cx| this.resize_to(x, cx),
            Self::end_resize,
        )
        .right_0()
        .into_any_element()
    }

    /// Asks before a project with tabs open is removed, which closes them and any agents running in them.
    pub(in crate::workspace) fn remove_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (project, focus) = self.side.removing.as_ref()?;
        let name = self.project_name(project).map_or_else(|| project.to_string_lossy().into_owned(), str::to_owned);
        let is_home = self.homes.iter().any(|home| &home.path == project);
        let tabs = self.open_tabs(project);
        let (backdrop, panel) = ui::dialog("remove-project", "Remove project", focus, 400.0, 176.0);
        let project = project.clone();
        Some(
            backdrop
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.cancel_remove(window, cx)),
                )
                .child(ui::dialog_panel(
                    panel
                        .trap_tab(focus)
                        .on_escape(cx.listener(|this, _: &KeyDownEvent, window, cx| {
                            this.cancel_remove(window, cx);
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(8.0))
                                .p(px(20.0))
                                .child(
                                    div()
                                        .text_size(px(15.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format!("Remove {name}?")),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(px(13.0))
                                        .text_color(rgb(theme::muted_foreground()))
                                        .child(if is_home {
                                            "It leaves Wings and its open chats close, running agents included. Its folder and your repos stay where they are."
                                                .to_owned()
                                        } else {
                                            format!(
                                                "Its {tabs} open tab{} will close, running agents included. The folder stays where it is.",
                                                if tabs == 1 { "" } else { "s" }
                                            )
                                        }),
                                )
                                .child(
                                    ui::dialog_footer()
                                        .child(
                                            ui::button(
                                                "cancel-remove",
                                                "Cancel",
                                                Variant::Secondary,
                                                false,
                                                "Cancel",
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.cancel_remove(window, cx)
                                            })),
                                        )
                                        .child(
                                            ui::button(
                                                "confirm-remove",
                                                "Remove",
                                                Variant::Destructive,
                                                false,
                                                "Remove",
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.remove_project(project.clone(), window, cx)
                                            })),
                                        ),
                                ),
                        ),))
                .into_any_element(),
        )
    }
}

/// How far a worktree's row sits in from the project card's sides.
const WORKTREE_INSET: f32 = 6.0;

/// A folder for a project, a branch for its worktrees, as in the desktop sidebar.
pub(super) fn project_icon(worktree: bool) -> AnyElement {
    icon(
        if worktree {
            Icon::GitBranch
        } else {
            Icon::Folder
        },
        16.0,
        theme::muted_foreground(),
    )
    .into_any_element()
}

/// What a worktree row is titled and whether it still needs a branch line: a folder that is just the branch spelled as
/// a path says nothing more, so the branch alone is the title.
pub(super) fn worktree_title(name: &str, branch: Option<String>) -> (String, Option<String>) {
    match branch {
        Some(branch) if slug(&branch) == name => (branch, None),
        branch => (name.to_owned(), branch),
    }
}

/// The desktop's `GitCounts`, tinted: changed files, commits to push and commits to pull.
fn git_counts(index: usize, status: &GitStatus, scale: Scale) -> Option<AnyElement> {
    let plural = |n: u32, noun: &str| format!("{n} {noun}{}", if n == 1 { "" } else { "s" });
    let chips: Vec<AnyElement> = [
        (
            Icon::Pencil,
            status.changed,
            theme::muted_foreground(),
            plural(status.changed, "changed file"),
        ),
        (
            Icon::ArrowUp,
            status.ahead,
            theme::info(),
            format!("{} to push", plural(status.ahead, "commit")),
        ),
        (
            Icon::ArrowDown,
            status.behind,
            theme::working(),
            format!(
                "{} to pull, as of the last fetch",
                plural(status.behind, "commit")
            ),
        ),
    ]
    .into_iter()
    .filter(|(_, value, ..)| *value > 0)
    .map(|(glyph, value, color, label)| {
        div()
            .id(ElementId::Name(
                format!("git-{index}-{}", glyph as usize).into(),
            ))
            .role(Role::Label)
            .aria_label(label)
            .flex()
            .items_center()
            .gap(px(2.0))
            .text_size(scale.px(11.0))
            .line_height(scale.px(16.0))
            .text_color(rgb(color))
            .child(icon(glyph, 12.0, color))
            .child(value.to_string())
            .into_any_element()
    })
    .collect();
    (!chips.is_empty()).then(|| {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .children(chips)
            .into_any_element()
    })
}
