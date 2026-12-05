//! How the sidebar lists the work: "Projects" (a list of projects, the default) or "Sessions" (one list of every agent,
//! grouped as chosen). The choice, Settings, the palette and the button in the list's heading all set it here, and it is
//! kept with the sidebar's other saved choices.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, Bounds, Context, FocusHandle, KeyDownEvent, Pixels, Role, SharedString, Toggled, Window, div,
    prelude::*, px, rgb,
};

use crate::{
    icons::{Icon, icon},
    theme,
    ui::{self, ButtonSize, behaviors::{self, DismissReason, MenuKey, MenuKeys}},
    workspace::{NotifyWorkspace, Workspace},
};

use super::{order::Sort, text::Scale};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::workspace) enum SidebarStyle {
    #[default]
    Projects,
    Sessions,
}

impl SidebarStyle {
    pub(in crate::workspace) const ALL: [SidebarStyle; 2] = [SidebarStyle::Projects, SidebarStyle::Sessions];

    pub(in crate::workspace) fn label(self) -> &'static str {
        match self {
            SidebarStyle::Projects => "Projects",
            SidebarStyle::Sessions => "Sessions",
        }
    }

    /// The name in the workspace file.
    pub(super) fn key(self) -> &'static str {
        match self {
            SidebarStyle::Projects => "projects",
            SidebarStyle::Sessions => "sessions",
        }
    }

    /// Anything unknown, or a file from before the setting, is `Projects`.
    pub(super) fn parse(key: Option<&str>) -> Self {
        Self::ALL.into_iter().find(|style| Some(style.key()) == key).unwrap_or_default()
    }
}

/// How the Sessions list is grouped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::workspace) enum GroupBy {
    #[default]
    Flat,
    Status,
    Project,
    Date,
}

impl GroupBy {
    pub(in crate::workspace) const ALL: [GroupBy; 4] = [GroupBy::Flat, GroupBy::Status, GroupBy::Project, GroupBy::Date];

    pub(in crate::workspace) fn label(self) -> &'static str {
        match self {
            GroupBy::Flat => "None",
            GroupBy::Status => "Status",
            GroupBy::Project => "Project",
            GroupBy::Date => "Date",
        }
    }

    pub(super) fn key(self) -> &'static str {
        match self {
            GroupBy::Flat => "none",
            GroupBy::Status => "status",
            GroupBy::Project => "project",
            GroupBy::Date => "date",
        }
    }

    pub(super) fn parse(key: Option<&str>) -> Self {
        Self::ALL.into_iter().find(|group| Some(group.key()) == key).unwrap_or_default()
    }
}

/// The open menu of the heading's button, with where its button is so a press on it toggles rather than reopens.
pub(super) struct Menu {
    pub(super) focus: FocusHandle,
    pub(super) keys: MenuKeys,
}

impl Menu {
    pub(super) fn new(focus: FocusHandle) -> Self {
        Self { focus, keys: MenuKeys::default() }
    }
}

#[derive(Default)]
pub(super) struct Trigger(pub(super) Rc<Cell<Option<Bounds<Pixels>>>>);

impl Workspace {
    /// Changes the style, from the menu, Settings or the palette, and shows it at once, docked or in the peek.
    pub(in crate::workspace) fn set_sidebar_style(&mut self, style: SidebarStyle, cx: &mut Context<Self>) {
        if self.side.style != style {
            self.side.style = style;
            self.save(cx);
        }
        cx.notify_workspace();
        self.refresh_recent(true, cx);
    }

    pub(in crate::workspace) fn set_group_by(&mut self, group: GroupBy, cx: &mut Context<Self>) {
        if self.side.group != group {
            self.side.group = group;
            self.save(cx);
        }
        cx.notify_workspace();
    }

    fn toggle_style_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.style_menu.is_some() {
            self.close_style_menu(window, cx);
        } else {
            let focus = cx.focus_handle();
            self.side.recovery.open(&focus, window, cx);
            self.side.style_menu = Some(Menu { focus, keys: MenuKeys::default() });
            cx.notify_workspace();
        }
    }

    fn close_style_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.side.style_menu.take() {
            self.side.recovery.restore(&menu.focus, window, cx);
            cx.notify_workspace();
        }
    }

    /// The menu's items in order: the two styles, then, in Sessions, the groupings and the sorts.
    fn style_menu_choices(&self) -> Vec<(String, bool)> {
        let mut choices: Vec<_> = SidebarStyle::ALL
            .into_iter()
            .map(|style| (style.label().to_owned(), style == self.side.style))
            .collect();
        if self.side.style == SidebarStyle::Sessions {
            choices.extend(GroupBy::ALL.into_iter().map(|group| (group.label().to_owned(), group == self.side.group)));
            choices.extend(Sort::ALL.into_iter().map(|sort| (sort.label().to_owned(), sort == self.side.sort)));
        }
        choices
    }

    fn pick_style_menu(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        match at {
            0 | 1 => self.set_sidebar_style(SidebarStyle::ALL[at], cx),
            _ => {
                let at = at - SidebarStyle::ALL.len();
                match (GroupBy::ALL.get(at), at.checked_sub(GroupBy::ALL.len()).and_then(|at| Sort::ALL.get(at))) {
                    (Some(group), _) => self.set_group_by(*group, cx),
                    (None, Some(sort)) => self.set_sort(*sort, cx),
                    (None, None) => return,
                }
            }
        }
        self.close_style_menu(window, cx);
    }

    /// The icon button in a list's heading that opens the menu. It is the same in both styles.
    pub(super) fn style_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.side.style_menu.is_some();
        div()
            .relative()
            .child(
                ui::icon_button("sidebar-style", Icon::Rows3, "Sidebar style", ButtonSize::Xs)
                    .focusable()
                    .tab_stop(true)
                    .aria_expanded(open)
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space" | "down") {
                            this.toggle_style_menu(window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_style_menu(window, cx)))
                    .children(ui::spot(|| "sidebar-style".into()))
                    .child({
                        let trigger = self.side.style_trigger.0.clone();
                        gpui::canvas(move |bounds, _, _| trigger.set(Some(bounds)), |_, _, _, _| {})
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                    }),
            )
            .children(self.style_menu(cx))
            .into_any_element()
    }

    /// The open menu, in a layer over the window.
    pub(super) fn style_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.side.style_menu.as_ref()?;
        let trigger = self.side.style_trigger.0.get()?;
        let choices = self.style_menu_choices();
        let styles = SidebarStyle::ALL.len();
        let item = |at: usize, label: &str, on: bool, id: &'static str, spot: String, cx: &mut Context<Self>| {
            let check = if on {
                icon(Icon::Check, 16.0, theme::muted_foreground()).into_any_element()
            } else {
                div().size(px(16.0)).into_any_element()
            };
            ui::menu_highlight(
                ui::menu_item_with((id, at), check, label.to_owned(), false, false)
                    .role(Role::MenuItemRadio)
                    .aria_toggled(if on { Toggled::True } else { Toggled::False })
                    .children(ui::spot(move || spot))
                    .on_click(cx.listener(move |this, _, window, cx| this.pick_style_menu(at, window, cx))),
                menu.keys.highlight == Some(at),
            )
            .into_any_element()
        };
        let mut items: Vec<AnyElement> = Vec::new();
        let sorts = styles + GroupBy::ALL.len();
        for (at, (label, on)) in choices.iter().enumerate() {
            if at == styles || at == sorts {
                items.push(ui::menu_separator());
                items.push(
                    div()
                        .px(px(6.0))
                        .py(px(4.0))
                        .text_size(px(12.0))
                        .text_color(rgb(theme::muted_foreground()))
                        .child(SharedString::from(if at == styles { "Group by" } else { "Sort by" }))
                        .into_any_element(),
                );
            }
            let (id, spot) = if at < styles {
                ("sidebar-style-choice", format!("sidebar-style:{label}"))
            } else if at < sorts {
                ("sidebar-group-choice", format!("sidebar-group:{label}"))
            } else {
                ("sidebar-sort-choice", format!("sidebar-sort:{label}"))
            };
            items.push(item(at, label, *on, id, spot, cx));
        }
        let labels: Vec<Option<String>> = choices.iter().map(|(label, _)| Some(label.clone())).collect();
        let content = behaviors::bind_layer(
            ui::menu("sidebar-style-menu", "Sidebar style")
                .track_focus(&menu.focus)
                .children(items)
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    let Some(menu) = this.side.style_menu.as_mut() else { return };
                    match menu.keys.press(event, &labels) {
                        MenuKey::Ignored => return,
                        MenuKey::Moved => cx.notify_workspace(),
                        MenuKey::Pick(at) => this.pick_style_menu(at, window, cx),
                    }
                    cx.stop_propagation();
                })),
            cx.listener(move |this, reason: &DismissReason, window, cx| {
                // The button's own click toggles it, rather than closing and reopening it.
                if let DismissReason::OutsidePress(at) = reason
                    && trigger.contains(at)
                {
                    return;
                }
                this.close_style_menu(window, cx);
            }),
        );
        Some(ui::dropdown_menu(trigger, true, content))
    }

    /// Settings' "Sidebar style": the two styles side by side.
    pub(in crate::workspace) fn sidebar_style_control(&self, cx: &mut Context<Self>) -> AnyElement {
        ui::segmented(SidebarStyle::ALL.map(|style| {
            ui::segment(format!("sidebar-style-{}", style.key()), style.label(), self.side.style == style)
                .children(ui::spot(move || format!("setting-sidebar-style:{}", style.label())))
                .on_click(cx.listener(move |this, _, _, cx| this.set_sidebar_style(style, cx)))
        }))
        .into_any_element()
    }
}

/// The small muted label over a group of the list, with its count.
pub(super) fn group_label(scale: Scale, label: &str, count: usize) -> AnyElement {
    div()
        .id(SharedString::from(format!("sessions-group-{label}")))
        .role(Role::Group)
        .aria_label(format!("{label}, {count}"))
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .px(px(8.0))
        .pt(px(8.0))
        .pb(px(2.0))
        .text_size(scale.px(11.0))
        .line_height(scale.px(16.0))
        .text_color(rgb(theme::muted_foreground()))
        .children(ui::spot(|| format!("sessions-group:{label}")))
        .child(div().min_w_0().truncate().child(label.to_owned()))
        .child(count.to_string())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_from_before_the_setting_or_with_an_unknown_name_is_the_default() {
        assert_eq!(SidebarStyle::parse(None), SidebarStyle::Projects);
        assert_eq!(SidebarStyle::parse(Some("grid")), SidebarStyle::Projects);
        assert_eq!(SidebarStyle::parse(Some("sessions")), SidebarStyle::Sessions);
        assert_eq!(GroupBy::parse(None), GroupBy::Flat);
        for group in GroupBy::ALL {
            assert_eq!(GroupBy::parse(Some(group.key())), group);
        }
    }
}
