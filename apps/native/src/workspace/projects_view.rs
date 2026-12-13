//! The Projects view's sidebar and blank state: a list of the homes, each with the repos it works in, and what shows with
//! no home. A home is the project the view shows; its page is the coordinator chat (`views::open_coordinator`).

use std::path::PathBuf;

use gpui::{AnyElement, Context, FontWeight, MouseButton, MouseDownEvent, Role, div, prelude::*, px, rgb};

use crate::{
    icons::{Icon, icon},
    projects::HomeEntry,
    theme,
    ui::{self, ButtonSize, Variant},
};

use super::{
    Workspace,
    context_menu::MenuTarget,
    project::sidebar_foreground,
    sidebar::{Scale, project_color},
};

impl Workspace {
    /// "Projects" and its plus, over the list of homes. The Chat view's repo header, with no filter or sort.
    pub(super) fn homes_header(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .h(px(32.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .pl(px(16.0))
            .pr(px(8.0))
            .text_size(Scale::of(cx).px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme::muted_foreground()))
            .child("Projects")
            .children(ui::spot(|| "list-header:Projects".into()))
            .child(
                ui::icon_button("new-project", Icon::Plus, "New project", ButtonSize::Xs)
                    .children(ui::spot(|| "projects-new".into()))
                    .on_click(cx.listener(|this, _, window, cx| this.open_new_project(None, window, cx))),
            )
            .into_any_element()
    }

    /// One row per home. The one on screen is lit in its color, with the plugins' sections for it under its row, where a
    /// repo's chats are listed.
    pub(super) fn home_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let rows: Vec<AnyElement> = self
            .homes
            .iter()
            .enumerate()
            .map(|(index, home)| {
                let row = self.home_row(index, home, cx);
                let groups = self.section_groups(&home.path);
                let sections = (!groups.is_empty()).then(|| div().pr(px(8.0)).child(self.project_sections(&home.path, groups, cx)));
                if home.path == self.config.project && !self.welcome {
                    div()
                        .relative()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .rounded(px(theme::RADIUS))
                        .child(ui::material::project_card(
                            div().absolute().top_0().left_0().size_full().rounded(px(theme::RADIUS)),
                            self.project_color(&home.path),
                        ))
                        .children(ui::spot(|| "current-project-card".into()))
                        .child(row)
                        .children(sections)
                        .into_any_element()
                } else {
                    div().flex_none().flex().flex_col().child(row).children(sections).into_any_element()
                }
            })
            .collect();
        let empty = rows.is_empty();
        let list = div()
            .id("sidebar")
            .role(Role::Navigation)
            .aria_label("Projects")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .px(px(8.0))
            .pb(px(8.0))
            .overflow_y_scroll()
            .track_scroll(&self.side.scroll)
            .children(rows);
        // GPUI measures a list with no rows as running on by its padding, so an empty one isn't shaded.
        let list = if empty { div().relative().child(list) } else { ui::scroll_fade(list, &self.side.scroll, theme::glass(), "sidebar") };
        list.flex_1()
            .flex_basis(Scale::of(cx).px(43.0) * self.homes.len().min(4) as f32 + px(8.0))
            .min_h_0()
            .into_any_element()
    }

    /// A home: its colored tile, its name and the repos it works in, muted. A click shows it; right-click, or the "…" that
    /// shows under the pointer, offers Edit and Remove.
    fn home_row(&self, index: usize, home: &HomeEntry, cx: &mut Context<Self>) -> AnyElement {
        let scale = Scale::of(cx);
        let active = home.path == self.config.project && !self.welcome;
        let repos = home.repos.iter().map(|repo| repo.name.as_str()).collect::<Vec<_>>().join(" · ");
        let (shown, menu_of, more_of) = (home.path.clone(), home.path.clone(), home.path.clone());
        let group = format!("home-row-{index}");
        div()
            .id(("home", index))
            .group(group.clone())
            .role(Role::Button)
            .aria_label(home.name.clone())
            .aria_selected(active)
            .relative()
            .rounded(px(theme::RADIUS))
            .cursor_pointer()
            .when(!active, |row| row.hover(|style| ui::material::hovered(style)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.leave_loose(cx);
                this.switch_project(shown.clone(), window, cx)
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| this.open_menu(MenuTarget::Home(menu_of.clone()), event.position, cx)),
            )
            .children(ui::spot(|| format!("home:{}", home.name)))
            .child(
                div()
                    .min_h(scale.px(44.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .border_1()
                    .border_color(gpui::rgba(0))
                    .py(px(3.0))
                    .pr(px(32.0))
                    .pl(px(8.0))
                    .child(project_color::tile(&home.name, self.project_color(&home.path), 18.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(scale.px(13.0))
                                    .line_height(scale.px(18.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(sidebar_foreground()))
                                    .child(home.name.clone()),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(scale.px(11.0))
                                    .line_height(scale.px(16.0))
                                    .text_color(rgb(theme::muted_foreground()))
                                    .child(if repos.is_empty() { "No repos".to_owned() } else { repos }),
                            ),
                    ),
            )
            .child(
                div().absolute().top_0().bottom_0().right(px(6.0)).flex().items_center().child(
                    ui::icon_button(("home-more", index), Icon::Ellipsis, "Project menu", ButtonSize::Xs)
                        .opacity(0.0)
                        .group_hover(group, |style| style.opacity(1.0))
                        .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                            let at = event.position();
                            this.open_menu(MenuTarget::Home(more_of.clone()), at, cx)
                        })),
                ),
            )
            .into_any_element()
    }

    /// What the Projects view shows with no home to show: what a project is and a button to make one. With a home on
    /// screen and no chat plugin to draw its coordinator, it says what to turn on instead.
    pub(super) fn projects_blank_state(&self, cx: &mut Context<Self>) -> AnyElement {
        let base = div()
            .id("projects-blank")
            .track_focus(&self.issues_focus)
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.0))
            .p(px(24.0));
        if self.home_shown() {
            return base
                .child(icon(Icon::Layers, 20.0, theme::muted_foreground()))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::muted_foreground()))
                        .child("Turn on the Chat plugin to use projects"),
                )
                .into_any_element();
        }
        base.child(icon(Icon::Layers, 20.0, theme::muted_foreground()))
            .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).child("One chat for work that spans repos"))
            .child(
                div()
                    .max_w(px(400.0))
                    .text_center()
                    .text_size(px(13.0))
                    .text_color(rgb(theme::muted_foreground()))
                    .child(
                        "Pick the repos a piece of work touches. The project's chat splits it into threads, one in each repo, and \
                         tells you what's done and what needs you.",
                    ),
            )
            .child(
                div().pt(px(4.0)).child(
                    ui::button(
                        "projects-blank-new",
                        "New project",
                        Variant::Default,
                        false,
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(icon(Icon::Plus, 16.0, theme::on_foreground()))
                            .child("New project"),
                    )
                    .children(ui::spot(|| "projects-blank-new".into()))
                    .on_click(cx.listener(|this, _, window, cx| this.open_new_project(None, window, cx))),
                ),
            )
            .into_any_element()
    }

    /// A home's menu: New project chat, Edit and Remove.
    pub(super) fn home_items(&self, home: &PathBuf) -> Vec<Vec<super::context_menu::Item>> {
        use super::context_menu::{Item, run};
        let (chat, edit, remove) = (home.clone(), home.clone(), home.clone());
        let chat = self.has_chat().then(|| run(move |this, window, cx| drop(this.open_project_chat(chat.clone(), window, cx)))).flatten();
        vec![
            vec![Item(Icon::SquarePen, "New project chat".into(), false, chat)],
            vec![Item(
                Icon::Pencil,
                "Edit project…".into(),
                false,
                run(move |this, window, cx| this.open_new_project(Some(edit.clone()), window, cx)),
            )],
            vec![Item(
                Icon::Trash,
                "Remove project".into(),
                true,
                run(move |this, window, cx| this.request_remove(remove.clone(), window, cx)),
            )],
        ]
    }

    /// Takes the home off the list. Its folder and the repos stay on disk. The home on screen gives way to the next one, or
    /// with none left to the Projects view's blank state over the last repo.
    pub(super) fn remove_home(&mut self, home: PathBuf, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.side.removing = None;
        if home == self.config.project && !self.welcome {
            match self.homes.iter().find(|other| other.path != home) {
                Some(next) => self.switch_project(next.path.clone(), window, cx),
                None => {
                    match self.repo_to_show() {
                        Some(repo) => self.switch_project(repo, window, cx),
                        None => self.show_welcome(cx),
                    }
                    if !self.welcome {
                        self.show_projects_blank(window, cx);
                    }
                }
            }
        }
        for tab in self.parked.remove(&home).map(|parked| parked.tabs.terminals).into_iter().flatten() {
            for pane in tab.layout.panes() {
                self.panes.remove(&pane);
            }
        }
        if self.last_home.as_ref() == Some(&home) {
            self.last_home = None;
        }
        let _ = self.spaces.remove_home(&home.to_string_lossy());
        self.projects_changed(cx);
    }
}
