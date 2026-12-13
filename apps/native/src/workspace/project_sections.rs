//! The lists plugins fill under each project in the sidebar with `wings.setProjectSection`: one collapsible section per
//! list, a row for each item, as `apps/desktop/src/components/project-sections.tsx` and `lib/project-sections.ts` draw
//! them. A click on a row opens the view it names, as a tab of that project.
//!
//! A section starts folded to its first row and a count, so one project's lists don't push the next project off the
//! sidebar; a click on its name opens it. Not kept from one launch to the next: which sections are open.

use crate::workspace::NotifyWorkspace;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use gpui::{
    AnyElement, ClickEvent, Context, ElementId, FontWeight, Role, SharedString, Window, div,
    prelude::*, px, rgb, rgba,
};

use crate::{
    agents,
    icons::{Icon, icon},
    page::plugin::{SectionIcon, SectionMark, SectionRow, SectionStatus, ui::Tone},
    theme, ui,
};
use wings_agents::detect::AgentState;

use super::{Active, Workspace, plugin_ui::palette, sidebar::Scale};

/// Rows a section lists before "Show more".
const ROWS_SHOWN: usize = 5;
/// A row draws at most this many levels in.
const DEPTH_MAX: usize = 3;
/// `px-1.5`, the indent a level of nesting adds, and half an icon's width: a child's guide line runs down its ancestors'
/// icon centres.
const ROW_PAD: f32 = 6.0;
const INDENT: f32 = 14.0;
const ICON_CENTER: f32 = 7.0;

/// A section's identity in a project: `plugin:section`.
pub(super) fn section_key(plugin: &str, section: &str) -> String {
    format!("{plugin}:{section}")
}

/// What plugins put under projects, and how the user has the sections.
#[derive(Default)]
pub(super) struct Sections {
    /// By project folder, then `plugin:section`. A section with no rows isn't kept.
    rows: HashMap<(PathBuf, String), Vec<SectionRow>>,
    /// Sections opened past their first row.
    opened: HashSet<(PathBuf, String)>,
    /// Sections whose whole list is showing.
    expanded: HashSet<(PathBuf, String)>,
    /// The sort each section's plugin last confirmed, by `plugin:section`, for every project.
    sorts: HashMap<String, String>,
    /// The sort menu that is open: its project and section.
    menu: Option<(PathBuf, String)>,
}

impl Sections {
    /// Drops what a plugin that stopped listed, so a new start begins with nothing.
    pub(super) fn forget_plugin(&mut self, plugin: &str) {
        let prefix = format!("{plugin}:");
        self.rows.retain(|(_, key), _| !key.starts_with(&prefix));
    }

    /// Sets or, with no rows, removes one section. Whether anything changed.
    pub(super) fn set(&mut self, project: &Path, key: &str, rows: Option<Vec<SectionRow>>) -> bool {
        let at = (project.to_path_buf(), key.to_owned());
        match rows.filter(|rows| !rows.is_empty()) {
            Some(rows) if self.rows.get(&at) == Some(&rows) => false,
            Some(rows) => {
                self.rows.insert(at, rows);
                true
            }
            None => self.rows.remove(&at).is_some(),
        }
    }

    /// Whether it changed the sort.
    pub(super) fn set_sort(&mut self, key: &str, sort: &str) -> bool {
        if self.sorts.get(key).map(String::as_str) == Some(sort) {
            return false;
        }
        self.sorts.insert(key.to_owned(), sort.to_owned());
        true
    }

    /// Drops one section's rows under every project.
    fn forget_section(&mut self, key: &str) {
        self.rows.retain(|(_, at), _| at != key);
    }

    #[cfg(all(test, feature = "test-support"))]
    pub(super) fn rows(&self, project: &Path, key: &str) -> Option<&Vec<SectionRow>> {
        self.rows.get(&(project.to_path_buf(), key.to_owned()))
    }

    #[cfg(all(test, feature = "test-support"))]
    pub(super) fn sort(&self, key: &str) -> Option<&str> {
        self.sorts.get(key).map(String::as_str)
    }
}

/// The rows in the order they draw, each followed by the rows that name it as their parent and theirs, siblings in the
/// order the plugin sent them: the index of each row and its depth. A row whose parent isn't listed is a top-level row.
/// Rows in or under a loop of parents start at the top instead, so every row appears exactly once.
pub(super) fn nest(rows: &[SectionRow]) -> Vec<(usize, usize)> {
    let ids: HashSet<&str> = rows.iter().map(|row| row.id.as_str()).collect();
    let mut below: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut top = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        match row.parent.as_deref() {
            Some(parent) if parent != row.id && ids.contains(parent) => {
                below.entry(parent).or_default().push(index)
            }
            _ => top.push(index),
        }
    }
    fn walk(
        rows: &[SectionRow],
        below: &HashMap<&str, Vec<usize>>,
        index: usize,
        depth: usize,
        seen: &mut HashSet<usize>,
        out: &mut Vec<(usize, usize)>,
    ) {
        if !seen.insert(index) {
            return;
        }
        out.push((index, depth.min(DEPTH_MAX)));
        for child in below.get(rows[index].id.as_str()).into_iter().flatten() {
            walk(rows, below, *child, depth + 1, seen, out);
        }
    }
    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    for index in top {
        walk(rows, &below, index, 0, &mut seen, &mut out);
    }
    // What no top-level row reaches is in or under a loop of parents.
    for index in 0..rows.len() {
        walk(rows, &below, index, 0, &mut seen, &mut out);
    }
    out
}

/// A row's short reference and what is left of its detail: `#6399 · needs your review` is `#6399` and `needs your
/// review`. The reference is the first `#123` or `!123` word, wherever it is.
pub(super) fn reference(detail: &str) -> (Option<&str>, String) {
    let word = detail.split_whitespace().find(|word| {
        word.strip_prefix(['#', '!'])
            .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
    });
    let Some(word) = word else {
        return (None, detail.to_owned());
    };
    let at = word.as_ptr() as usize - detail.as_ptr() as usize;
    let without = format!("{}{}", &detail[..at], &detail[at + word.len()..]);
    let rest: Vec<&str> = without
        .split(" · ")
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    (Some(word), rest.join(" · "))
}

/// A row's title without its leading `[tag]` groups; the original when nothing else is left.
pub(super) fn title(label: &str) -> &str {
    let mut rest = label;
    loop {
        let trimmed = rest.trim_start();
        let Some(inner) = trimmed.strip_prefix('[') else {
            break;
        };
        let Some(end) = inner.find(']') else {
            break;
        };
        rest = &inner[end + 1..];
    }
    let rest = rest.trim_start();
    if rest.is_empty() { label } else { rest }
}

/// What a screen reader says for a row, and the tooltip's text: `label, status, detail`.
fn name(row: &SectionRow) -> String {
    [
        Some(row.label.as_str()),
        row.badge.as_ref().map(|(text, _)| text.as_str()),
        row.detail.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ")
}

fn glyph(icon: SectionIcon) -> Icon {
    match icon {
        SectionIcon::PrOpen => Icon::GitPullRequest,
        SectionIcon::PrMerged => Icon::GitMerge,
        SectionIcon::PrClosed => Icon::GitPullRequestClosed,
        SectionIcon::PrDraft => Icon::GitPullRequestDraft,
        SectionIcon::Todo => Icon::Circle,
        SectionIcon::InProgress => Icon::CircleDotDashed,
        SectionIcon::InReview => Icon::CircleDot,
        SectionIcon::Done => Icon::CircleCheck,
        SectionIcon::Canceled => Icon::CircleX,
    }
}

/// One element of the project list: a project's row, or the sections after a project's last row.
pub(super) enum ListItem<'a> {
    Row(usize),
    Sections(&'a Path, Vec<Group>),
}

/// A terminal tab as the Terminals view lists it under its project.
pub(super) struct TerminalRow {
    id: usize,
    label: SharedString,
    state: Option<AgentState>,
}

/// The colour of a row's badge text: warning and danger have theirs, the rest is muted.
pub(super) fn badge_color(tone: Tone) -> u32 {
    match tone {
        Tone::Warning | Tone::Danger => palette(tone).text,
        _ => theme::muted_foreground(),
    }
}

/// A section as the sidebar draws it.
pub(super) struct Group {
    key: String,
    plugin: String,
    section: String,
    title: String,
    all: Option<String>,
    /// The view the header's + opens fresh, and the button's name.
    new: Option<(String, String)>,
    sorts: Vec<(String, String)>,
    rows: Vec<SectionRow>,
}

impl Group {
    #[cfg(test)]
    pub(super) fn key(&self) -> &str {
        &self.key
    }
}

impl Workspace {
    /// The project rows `order` lists (indexes into the projects, in the order the sidebar shows them), with each
    /// project's sections after it and its worktrees: issues, pull requests and schedules belong to the repo, so they
    /// come once after its worktrees.
    pub(super) fn sidebar_rows(&self, order: &[usize], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut elements = Vec::new();
        let mut slots = self.sidebar_slots(order).into_iter().peekable();
        while let Some(slot) = slots.next() {
            match slot {
                ListItem::Row(index) if self.current_project_group(index) => {
                    let mut rows = vec![self.sidebar_row(index, cx)];
                    while matches!(slots.peek(), Some(ListItem::Row(next)) if self.current_project_group(*next)) {
                        if let Some(ListItem::Row(next)) = slots.next() {
                            rows.push(self.sidebar_row(next, cx));
                        }
                    }
                    // Its chats, issues and pull requests sit in the card too.
                    if let Some(ListItem::Sections(..)) = slots.peek()
                        && let Some(ListItem::Sections(project, groups)) = slots.next()
                    {
                        // Held off the card's right edge, as the rows are off its left, so a lit row doesn't touch it.
                        rows.push(div().pr(px(8.0)).child(self.project_sections(project, groups, cx)).into_any_element());
                    }
                    // A card under the project's rows, lit in its color. While it slides from
                    // the project shown before (`sidebar::highlight`), a view under the sidebar draws it.
                    let now = cx.background_executor().now();
                    let sliding = self.docked() && self.side.highlight.borrow().hides(now);
                    let card = div()
                        .relative().flex_none().flex().flex_col().gap(px(1.0))
                        .rounded(px(theme::RADIUS))
                        .when(!sliding, |card| {
                            // A layer of its own, so the card's border doesn't move its rows by a point.
                            card.child(ui::material::project_card(
                                div().absolute().top_0().left_0().size_full().rounded(px(theme::RADIUS)),
                                self.project_color(&self.config.project),
                            ))
                        })
                        .children(ui::spot(|| "current-project-card".into()))
                        .children(self.card_recorder())
                        .children(rows);
                    elements.push(card.into_any_element());
                }
                ListItem::Row(index) => elements.push(self.sidebar_row(index, cx)),
                ListItem::Sections(project, groups) => elements.push(self.project_sections(project, groups, cx)),
            }
        }
        elements
    }

    /// What `sidebar_rows` draws for `order`, one slot per element.
    pub(super) fn sidebar_slots(&self, order: &[usize]) -> Vec<ListItem<'_>> {
        let mut slots = Vec::new();
        let mut project: Option<&Path> = None;
        for (at, &index) in order.iter().enumerate() {
            let entry = &self.projects[index];
            if !entry.child {
                project = Some(&entry.path);
            }
            slots.push(ListItem::Row(index));
            let last = !order
                .get(at + 1)
                .is_some_and(|&next| self.projects[next].child);
            // Every project lists its chats and counts its other sections, not only the one you are in: the chat plugin
            // reads every project's chats anyway, and hiding them made a project's chats appear only once you went to it.
            if let (true, Some(project)) = (last, project) {
                let groups = self.section_groups(project);
                // A project with terminals listed or rows hidden has its list to draw even
                // with no plugin section to show.
                if !groups.is_empty() || self.has_view_rows(project) {
                    slots.push(ListItem::Sections(project, groups));
                }
            }
        }
        slots
    }

    /// The chat plugin's chats section, which Chat lists first.
    pub(super) fn is_chats_section(&self, key: &str) -> bool {
        self.chat.chats_section.as_deref() == Some(key)
    }

    /// Chats are what Chat lists, not a row to hide.
    fn hideable(&self, key: &str) -> bool {
        !self.is_chats_section(key)
    }

    pub(super) fn section_groups(&self, project: &Path) -> Vec<Group> {
        let mut groups = self.plugin_section_groups(project);
        // The Chat view lists the chats first, then the counts.
        if self.view().paged() {
            groups.sort_by_key(|group| !self.is_chats_section(&group.key));
        }
        groups
    }

    fn plugin_section_groups(&self, project: &Path) -> Vec<Group> {
        self.plugins
            .iter()
            .flat_map(|installed| {
                let plugin = &installed.plugin.manifest;
                plugin
                    .contributes
                    .project_sections
                    .iter()
                    .filter_map(move |section| {
                        let key = section_key(&plugin.id, &section.id);
                        if self.side.section_off(project, &key) {
                            return None;
                        }
                        let rows = self
                            .sections
                            .rows
                            .get(&(project.to_path_buf(), key.clone()))?;
                        Some(Group {
                            key,
                            plugin: plugin.id.clone(),
                            section: section.id.clone(),
                            title: section.title.clone(),
                            all: Some(section.all.clone()).filter(|all| !all.is_empty()),
                            new: section.new.as_ref().map(|new| (new.view.clone(), new.label.clone())),
                            sorts: section
                                .sorts
                                .iter()
                                .map(|sort| (sort.id.clone(), sort.label.clone()))
                                .collect(),
                            rows: rows.clone(),
                        })
                    })
            })
            .collect()
    }

    /// Every section the plugins declare and haven't been hidden everywhere, with whether `project` shows it: what the
    /// project's menu turns on and off.
    pub(super) fn section_choices(&self, project: &Path) -> Vec<(String, String, bool)> {
        self.plugins
            .iter()
            .flat_map(|installed| {
                let plugin = &installed.plugin.manifest;
                plugin
                    .contributes
                    .project_sections
                    .iter()
                    .map(move |section| (section_key(&plugin.id, &section.id), section.title.clone()))
            })
            .filter(|(key, _)| !self.side.section_hidden(key))
            .map(|(key, title)| {
                let on = !self.side.section_off(project, &key);
                (key, title, on)
            })
            .collect()
    }

    /// Turns a plugin's section off under `project`, or back on. Off drops its rows, and the plugins hear it with the
    /// project, so the one that fills the section stops working for it.
    pub(super) fn set_section_off(
        &mut self,
        project: &Path,
        key: &str,
        off: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.side.set_section_off(project, key, off) {
            return;
        }
        if off {
            self.sections.set(project, key, None);
        }
        self.save(cx);
        cx.notify_workspace();
    }

    /// Hides a plugin's section under every project, or shows it again, from the plugin's page in Settings. Hiding drops
    /// its rows, and the plugins hear it with each project, so the one that fills it stops working for them.
    pub(super) fn set_section_hidden(&mut self, key: &str, hidden: bool, cx: &mut Context<Self>) {
        if !self.side.set_section_hidden(key, hidden) {
            return;
        }
        if hidden {
            self.sections.forget_section(key);
        }
        self.save(cx);
        cx.notify_workspace();
    }

    /// The project's sections, or nothing while no plugin has put anything under it.
    pub(super) fn project_sections(
        &self,
        project: &Path,
        groups: Vec<Group>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hover = SharedString::from(format!("sections-{}", project.display()));
        div()
            .id(SharedString::from(format!(
                "project-sections-{}",
                project.display()
            )))
            .group(hover.clone())
            .flex()
            .flex_col()
            .pt(px(1.0))
            .pb(px(4.0))
            .pl(px(20.0))
            .children(
                self.terminal_rows(project, cx)
                    .into_iter()
                    .map(|row| self.terminal_row(project, row, cx)),
            )
            .children(
                groups
                    .into_iter()
                    .map(|group| self.section_group(project, group, &hover, cx)),
            )
            .children(self.restore_row(project, cx))
            .into_any_element()
    }

    /// The Terminals view lists each project's terminal tabs.
    fn lists_terminals(&self) -> bool {
        self.view() == super::views::View::Terminals
    }

    /// The sections `project` has turned off for itself and nothing else hid, by key.
    pub(super) fn own_hidden_sections(&self, project: &Path) -> Vec<String> {
        self.section_choices(project)
            .into_iter()
            .filter(|(_, _, on)| !on)
            .map(|(key, _, _)| key)
            .collect()
    }

    /// Whether there is a row to draw under `project` besides its plugin sections.
    fn has_view_rows(&self, project: &Path) -> bool {
        (self.lists_terminals()
            && self.all_tabs().any(|(path, tabs)| path == project && !tabs.terminals.is_empty()))
            || !self.own_hidden_sections(project).is_empty()
    }

    /// What a tab shows of its agents: the one in its focused pane, else whichever needs you most.
    fn terminal_state(&self, tab: &super::TerminalTab) -> Option<AgentState> {
        self.agents.get(&tab.focused).map(|agent| agent.state).or_else(|| {
            agents::roll_up(
                tab.layout.panes().iter().filter_map(|pane| self.agents.get(pane).map(|agent| agent.state)),
            )
        })
    }

    /// The terminal tabs of `project`, shown or parked, as the Terminals view lists them.
    pub(super) fn terminal_rows(&self, project: &Path, cx: &mut Context<Self>) -> Vec<TerminalRow> {
        if !self.lists_terminals() {
            return Vec::new();
        }
        self.all_tabs()
            .filter(|(path, _)| *path == project)
            .flat_map(|(_, tabs)| tabs.terminals.iter())
            .map(|tab| TerminalRow {
                id: tab.id,
                label: self.pane_title(tab.focused, cx),
                state: self.terminal_state(tab),
            })
            .collect()
    }

    fn terminal_row(&self, project: &Path, row: TerminalRow, cx: &mut Context<Self>) -> AnyElement {
        let scale = Scale::of(cx);
        let selected = self.config.project == project && self.shown.active == Active::Terminal(row.id);
        let (text, tone) = match row.state {
            Some(AgentState::Blocked) => (Some(agents::state_label(AgentState::Blocked)), Tone::Warning),
            Some(state @ (AgentState::Working | AgentState::Done)) => (Some(agents::state_label(state)), Tone::Neutral),
            _ => (None, Tone::Neutral),
        };
        let (target, id) = (project.to_path_buf(), row.id);
        div()
            .id(SharedString::from(format!("terminal-row-{}-{}", project.display(), id)))
            .children(ui::spot(move || format!("terminal-row:{id}")))
            .role(Role::Button)
            .aria_label(match text {
                Some(text) => format!("{}, {text}", row.label),
                None => row.label.to_string(),
            })
            .aria_selected(selected)
            .h(scale.px(28.0))
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(ROW_PAD))
            .rounded(px(6.0))
            .cursor_pointer()
            .when(selected, ui::material::row_selected)
            .hover(|style| crate::ui::material::hovered(style))
            .focusable()
            .focus_visible(|style| crate::ui::material::hovered(style))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if this.config.project != target {
                    this.switch_project(target.clone(), window, cx);
                }
                this.show(Active::Terminal(id), window, cx);
            }))
            .child(icon(Icon::Terminal, 14.0, theme::muted_foreground()))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(scale.px(12.5))
                    .text_color(rgb(theme::foreground()))
                    .child(row.label),
            )
            .children(text.map(|text| {
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_size(scale.px(11.5))
                    .text_color(rgb(badge_color(tone)))
                    .child(text)
            }))
            .into_any_element()
    }

    /// "Show N hidden": the sections the project turned off, back on.
    fn restore_row(&self, project: &Path, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hidden = self.own_hidden_sections(project);
        if hidden.is_empty() {
            return None;
        }
        let scale = Scale::of(cx);
        let target = project.to_path_buf();
        Some(
            div()
                .id(SharedString::from(format!("sections-restore-{}", project.display())))
                .children(ui::spot(|| "sections-restore".into()))
                .role(Role::Button)
                .h(scale.px(26.0))
                .flex()
                .items_center()
                .px(px(ROW_PAD))
                .rounded(px(6.0))
                .cursor_pointer()
                .text_size(scale.px(12.0))
                .text_color(rgb(theme::muted_foreground()))
                .hover(|style| crate::ui::material::hovered(style).text_color(rgb(theme::foreground())))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    for key in this.own_hidden_sections(&target) {
                        this.set_section_off(&target, &key, false, cx);
                    }
                }))
                .child(format!("Show {} hidden", hidden.len()))
                .into_any_element(),
        )
    }

    fn section_group(
        &self,
        project: &Path,
        group: Group,
        hover: &SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = Scale::of(cx);
        let at = (project.to_path_buf(), group.key.clone());
        // In the Chat view the chats are listed, and every other section is a line with its count, opening its page.
        let chat_view = self.view().paged();
        let summary = chat_view && group.all.is_some();
        let open = self.sections.opened.contains(&at) || (chat_view && !summary);
        let all = self.sections.expanded.contains(&at);
        let nested = nest(&group.rows);
        let shown = if summary {
            0
        } else if !open {
            nested.len().min(1)
        } else if all {
            nested.len()
        } else {
            nested.len().min(ROWS_SHOWN)
        };
        let hidden = nested.len() - shown;
        let id = SharedString::from(format!("section-{}-{}", project.display(), group.key));
        let count = group.rows.len();
        let label = format!(
            "{}, {count} {}",
            group.title,
            if count == 1 { "item" } else { "items" }
        );
        let toggle = {
            let at = at.clone();
            let (plugin, target, view) = (group.plugin.clone(), project.to_path_buf(), group.all.clone().filter(|_| summary));
            cx.listener(move |this, event: &ClickEvent, window, cx| {
                if let Some(view) = &view {
                    let new_tab = event.modifiers().secondary(cx);
                    return this.open_section_view(target.clone(), &plugin, view, None, new_tab, window, cx);
                }
                if !this.sections.opened.remove(&at) {
                    this.sections.opened.insert(at.clone());
                }
                cx.notify_workspace();
            })
        };
        let chevron = div()
            .flex_none()
            .opacity(0.0)
            .group_hover(hover.clone(), |style| style.opacity(1.0))
            .child(icon(
                if open {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                },
                12.0,
                theme::muted_foreground(),
            ));
        let line = SharedString::from(format!("{id}-line"));
        let hide = summary && self.hideable(&group.key);
        let header = div()
            .relative()
            .group(line.clone())
            .flex()
            .items_center()
            .child(
                div()
                    .id(SharedString::from(format!("{id}-toggle")))
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .aria_expanded(open)
                    .h(scale.px(24.0))
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .px(px(6.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .text_size(scale.px(11.0))
                    .text_color(rgb(theme::muted_foreground()))
                    .hover(|style| crate::ui::material::hovered(style))
                    .focusable()
                    .focus_visible(|style| crate::ui::material::hovered(style))
                    .on_click(toggle)
                    .children(ui::spot({
                        let key = group.key.clone();
                        move || format!("section-toggle:{key}")
                    }))
                    .child(div().truncate().when(chat_view, |title| title.font_weight(FontWeight::SEMIBOLD)).when(summary, |title| title.flex_1()).child(group.title.clone()))
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(theme::muted_foreground()))
                            .opacity(0.7)
                            .when(hide, |count| count.group_hover(line.clone(), |style| style.opacity(0.0)))
                            .child(count.to_string()),
                    )
                    .when(!chat_view, |header| header.child(chevron)),
            )
            .when(hide, |header| {
                let (target, key) = (project.to_path_buf(), group.key.clone());
                let name = format!("{}:{}", project.display(), group.key);
                header.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .flex()
                        .items_center()
                        .opacity(0.0)
                        .group_hover(line.clone(), |style| style.opacity(1.0))
                        .children(ui::spot(move || format!("section-hide-line:{name}")))
                        .child(
                            ui::icon_button(
                                SharedString::from(format!("{id}-hide")),
                                Icon::EyeOff,
                                format!("Hide {} in this project", group.title),
                                ui::ButtonSize::Xs,
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_section_off(&target, &key, true, cx))),
                        ),
                )
            })
            .when(!group.sorts.is_empty() && !summary, |header| {
                header.child(self.sort_button(project, &group, &id, cx))
            })
            .when_some(group.new.clone().filter(|_| !summary), |header, (view, label)| {
                let (plugin, target) = (group.plugin.clone(), project.to_path_buf());
                let name = project.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                let at = format!("section-new:{}:{}", project.display(), group.key);
                header.child(
                    ui::icon_button(SharedString::from(format!("{id}-new")), Icon::Plus, format!("{label} in {name}"), ui::ButtonSize::Xs)
                        .children(ui::spot(move || at.clone()))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.open_section_view(target.clone(), &plugin, &view, None, true, window, cx)
                        })),
                )
            })
            .when_some(group.all.clone().filter(|_| !summary), |header, view| {
                let (plugin, target, lower) = (
                    group.plugin.clone(),
                    project.to_path_buf(),
                    group.title.to_lowercase(),
                );
                header.child(
                    div()
                        .id(SharedString::from(format!("{id}-all")))
                        .role(Role::Button)
                        .aria_label(format!("All {lower}"))
                        .h(scale.px(24.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .px(px(6.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .text_size(scale.px(11.0))
                        .text_color(rgb(theme::muted_foreground()))
                        .hover(|style| {
                            crate::ui::material::hovered(style)
                                .text_color(rgb(theme::foreground()))
                        })
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            let new_tab = event.modifiers().secondary(cx);
                            this.open_section_view(
                                target.clone(),
                                &plugin,
                                &view,
                                None,
                                new_tab,
                                window,
                                cx,
                            );
                        }))
                        .child("All"),
                )
            });
        let rows = {
            let mut list = div().flex().flex_col();
            for &(index, depth) in &nested[..shown] {
                list = list.child(self.section_row(project, &group, index, depth, &id, cx));
            }
            if open && (hidden > 0 || (all && nested.len() > ROWS_SHOWN)) {
                let at = at.clone();
                list = list.child(
                    div()
                        .id(SharedString::from(format!("{id}-more")))
                        .role(Role::Button)
                        .h(scale.px(28.0))
                        .flex()
                        .items_center()
                        .px(px(6.0))
                        .pl(px(18.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .text_size(scale.px(12.5))
                        .text_color(rgb(theme::muted_foreground()))
                        .hover(|style| {
                            crate::ui::material::hovered(style)
                                .text_color(rgb(theme::foreground()))
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if !this.sections.expanded.remove(&at) {
                                this.sections.expanded.insert(at.clone());
                            }
                            cx.notify_workspace();
                        }))
                        .child(if all {
                            "Show less".to_owned()
                        } else {
                            format!("Show {hidden} more")
                        }),
                );
            }
            list
        };
        div()
            .id(id)
            .role(Role::Group)
            .aria_label(group.title.clone())
            .child(header)
            .child(rows)
            .into_any_element()
    }

    fn sort_button(
        &self,
        project: &Path,
        group: &Group,
        id: &SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let at = (project.to_path_buf(), group.key.clone());
        let open = self.sections.menu.as_ref() == Some(&at);
        let current = self.sections.sorts.get(&group.key);
        let lower = group.title.to_lowercase();
        let key = SharedString::from(format!("{id}-sort"));
        let button = ui::behaviors::note_press(
            ui::icon_button(key.clone(), Icon::ArrowUpDown, format!("Sort {lower}"), ui::ButtonSize::Xs),
            key.clone(),
            open,
        )
        .on_click({
            let at = at.clone();
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                let was_open = ui::behaviors::was_open(key.clone(), open, cx);
                this.sections.menu = (!was_open).then(|| at.clone());
                cx.notify_workspace();
            })
        });
        let items: Vec<AnyElement> = group
            .sorts
            .iter()
            .enumerate()
            .map(|(index, (sort, label))| {
                let (plugin, section, sort) =
                    (group.plugin.clone(), group.section.clone(), sort.clone());
                ui::select_item(
                    ElementId::NamedInteger(format!("{id}-sort-item").into(), index as u64),
                    label.clone(),
                    current == Some(&sort),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.pick_section_sort(&plugin, &section, &sort, cx)
                }))
                .into_any_element()
            })
            .collect();
        div()
            .flex_none()
            .child(button)
            .children(
                self.popover_phase(format!("{id}-sort-menu"), open, cx)
                    .map(|phase| {
                        ui::motion::with_phase(phase, || {
                            ui::popover(ui::select_menu(items).mt(px(26.0)).on_mouse_down_out(
                                cx.listener(|this, _, _, cx| {
                                    this.sections.menu = None;
                                    cx.notify_workspace();
                                }),
                            ))
                        })
                    }),
            )
            .into_any_element()
    }

    fn section_row(
        &self,
        project: &Path,
        group: &Group,
        index: usize,
        depth: usize,
        id: &SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = Scale::of(cx);
        let row = &group.rows[index];
        let tone = row.badge.as_ref().map_or(Tone::Neutral, |(_, tone)| *tone);
        let color = palette(tone).text;
        let filled = matches!(tone, Tone::Success | Tone::Danger | Tone::Merged);
        let mark = match (row.mark, row.icon) {
            // Whose chat it is: Claude's spark in its own colour, the other in the muted text.
            (Some(SectionMark::Claude), _) => div().w(px(14.0)).flex_none().flex().justify_center().child(icon(Icon::Claude, 12.0, crate::icons::provider_mark("claude").map_or(theme::claude(), |(_, color)| color))).into_any_element(),
            (Some(SectionMark::OpenCode), _) => div().w(px(14.0)).flex_none().flex().justify_center().child(icon(Icon::Opencode, 11.0, theme::muted_foreground())).into_any_element(),
            (None, Some(row_icon)) => icon(glyph(row_icon), 14.0, color).into_any_element(),
            (None, None) => div()
                .size(px(6.0))
                .flex_none()
                .rounded_full()
                .border_1()
                .border_color(rgb(color))
                .when(filled, |dot| dot.bg(rgb(color)))
                .into_any_element(),
        };
        let reference = row
            .detail
            .as_deref()
            .and_then(|detail| reference(detail).0.map(str::to_owned));
        let reference_text = reference.clone();
        let (target, plugin, opened) = (project.to_path_buf(), group.plugin.clone(), row.clone());
        let label = name(row);
        let line = SharedString::from(format!("{id}-row-{}", row.id));
        let hover = SharedString::from(format!("{line}-hover"));
        let guide = ROW_PAD + (depth as f32) * INDENT;
        let here = self.row_is_open(project, group, row);
        div()
            .relative()
            .children((0..depth).map(|level| {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(ROW_PAD + level as f32 * INDENT + ICON_CENTER))
                    .w(px(1.0))
                    .bg(rgba(theme::hairline_strong()))
            }))
            .child(
                div()
                    .id(line)
                    .group(hover.clone())
                    .relative()
                    .children(ui::spot({ let row = row.id.clone(); move || format!("section-row:{row}") }))
                    .role(Role::Button)
                    .aria_label(label)
                    .h(scale.px(28.0))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(ROW_PAD))
                    .when(depth > 0, |row| row.pl(px(guide)))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .when(here, ui::material::row_here)
                    .when(!here, |line| line.hover(|style| crate::ui::material::hovered(style)))
                    .focusable()
                    .focus_visible(|style| crate::ui::material::hovered(style))
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        let new_tab = event.modifiers().secondary(cx);
                        this.open_section_row(target.clone(), &plugin, &opened, new_tab, window, cx);
                    }))
                    .child(mark)
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(scale.px(12.5))
                            .text_color(rgb(theme::foreground()))
                            .child(title(&row.label).to_owned()),
                    )
                    .child(self.row_end(project, group, index, &hover, reference_text, cx)),
            )
            .into_any_element()
    }

    /// Whether `row` is the page on screen: the active tab is the plugin's view opened with the row's args.
    fn row_is_open(&self, project: &Path, group: &Group, row: &SectionRow) -> bool {
        if self.config.project != project {
            return false;
        }
        let Active::Plugin(id) = self.shown.active else { return false };
        self.shown
            .plugin_tabs
            .iter()
            .any(|tab| tab.id == id && tab.plugin == group.plugin && tab.view == row.view && tab.args == row.args)
    }

    /// The end of a row: its badge text, and in place of it while pointed at a button that hides the
    /// row's section under this project. The text never wraps, and the label before it gives way first.
    fn row_end(
        &self,
        project: &Path,
        group: &Group,
        index: usize,
        hover: &SharedString,
        reference: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = Scale::of(cx);
        let row = &group.rows[index];
        let value = match &row.badge {
            Some((text, tone)) => Some((text.clone(), badge_color(*tone))),
            None => reference.map(|text| (text, theme::muted_foreground())),
        };
        let hideable = self.hideable(&group.key);
        if let Some(status) = row.status {
            return div()
                .flex_none()
                .h_full()
                .flex()
                .items_center()
                .child(match status {
                    SectionStatus::Working => ui::status_dot_slot(AgentState::Working, format!("section-row-{}", row.id)),
                    SectionStatus::Waiting => div().size(px(7.0)).rounded_full().bg(rgb(palette(Tone::Warning).text)).into_any_element(),
                })
                .into_any_element();
        }
        let name = row.id.clone();
        let mut end = div().relative().flex_none().h_full().flex().items_center().justify_end();
        if hideable {
            end = end.min_w(scale.px(22.0));
        }
        let covered = value.is_some() && hideable;
        end.children(value.map(|(text, color)| {
            div()
                .whitespace_nowrap()
                .text_size(scale.px(11.5))
                .text_color(rgb(color))
                .children(ui::spot({
                    let name = name.clone();
                    move || format!("section-badge:{name}")
                }))
                .when(covered, |value| value.group_hover(hover.clone(), |style| style.opacity(0.0)))
                .child(text)
        }))
        .children(hideable.then(|| {
            let (target, key) = (project.to_path_buf(), group.key.clone());
            let id = SharedString::from(format!("section-hide-{}-{}-{name}", project.display(), group.key));
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .flex()
                .items_center()
                .opacity(0.0)
                .group_hover(hover.clone(), |style| style.opacity(1.0))
                .children(ui::spot(move || format!("section-hide:{name}")))
                .child(
                    ui::icon_button(id, Icon::EyeOff, format!("Hide {} in this project", group.title), ui::ButtonSize::Xs).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.set_section_off(&target, &key, true, cx)),
                    ),
                )
        }))
        .into_any_element()
    }

    /// Opens the view a row names as a tab of `project`, showing that project first. `new_tab` opens another tab even
    /// where the view has one.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn open_section_view(
        &mut self,
        project: PathBuf,
        plugin: &str,
        view: &str,
        args: Option<serde_json::Value>,
        new_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.switch_project(project, window, cx);
        let opened = if new_tab {
            self.new_plugin_tab(plugin, view, args, cx)
                .map(|id| {
                    self.show(Active::Plugin(id), window, cx);
                })
                .is_some()
        } else {
            self.open_plugin_view(plugin, view, args, window, cx)
        };
        if !opened {
            self.show_notice(
                "Wings".into(),
                format!("{plugin} has no native page {view} yet."),
                cx,
            );
        }
        cx.notify_workspace();
    }

    /// The row under a home that names the plugin tab `tab`, with the home and the row's plugin: a row of the tab's plugin whose
    /// `select` the tab's args all carry, as a home's Threads row `{ thread }` names the thread's tab.
    pub(super) fn home_row_naming(&self, tab: usize) -> Option<(PathBuf, String, SectionRow)> {
        let (_, tab) = self.all_plugin_tabs().find(|(_, found)| found.id == tab)?;
        let args = tab.args.as_ref()?;
        let prefix = section_key(&tab.plugin, "");
        self.sections.rows.iter().filter(|((project, key), _)| key.starts_with(&prefix) && self.homes.iter().any(|home| home.path == *project)).find_map(|((home, _), rows)| {
            let row = rows.iter().find(|row| {
                row.select.as_ref().and_then(|select| select.as_object()).is_some_and(|select| !select.is_empty() && select.iter().all(|(key, value)| args.get(key) == Some(value)))
            })?;
            Some((home.clone(), tab.plugin.clone(), row.clone()))
        })
    }

    /// A click on a row: opens its view as `open_section_view` does, then hands the shown tab's page the row's `select`, so
    /// a row that names a part of the page (a thread of the project's chat) shows it without leaving the view.
    pub(super) fn open_section_row(
        &mut self,
        project: PathBuf,
        plugin: &str,
        row: &SectionRow,
        new_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_section_view(project, plugin, &row.view, row.args.clone(), new_tab, window, cx);
        let Some(select) = &row.select else { return };
        let Active::Plugin(id) = self.shown.active else { return };
        if let Some(tab) = self.shown.plugin_tabs.iter().find(|tab| tab.id == id && tab.plugin == plugin) {
            let select = select.to_string();
            tab.page.update(cx, |page, _| page.hear_section_select(select));
        }
    }

    /// The user picked a sort: the section shows it at once, and the plugin sorts its rows and confirms.
    pub(super) fn pick_section_sort(
        &mut self,
        plugin: &str,
        section: &str,
        sort: &str,
        cx: &mut Context<Self>,
    ) {
        self.sections.menu = None;
        self.sections.set_sort(&section_key(plugin, section), sort);
        if let Some(installed) = self.plugins.iter().find(|installed| installed.id == plugin) {
            installed.host.hear_section_sort(section, sort);
        }
        cx.notify_workspace();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, parent: Option<&str>) -> SectionRow {
        SectionRow {
            id: id.into(),
            label: id.into(),
            detail: None,
            badge: None,
            icon: None,
            mark: None,
            status: None,
            parent: parent.map(Into::into),
            view: "board".into(),
            args: None,
            select: None,
        }
    }

    #[test]
    fn rows_nest_under_their_parent_in_the_order_sent_and_a_loop_or_a_missing_parent_still_shows_every_row()
     {
        let rows = [
            row("a", None),
            row("b", Some("a")),
            row("c", Some("b")),
            row("d", Some("a")),
            row("e", Some("nowhere")),
            row("x", Some("y")),
            row("y", Some("x")),
        ];
        let nested = nest(&rows);
        let drawn: Vec<(&str, usize)> = nested
            .iter()
            .map(|&(i, depth)| (rows[i].id.as_str(), depth))
            .collect();
        assert_eq!(
            drawn,
            [
                ("a", 0),
                ("b", 1),
                ("c", 2),
                ("d", 1),
                ("e", 0),
                ("x", 0),
                ("y", 1)
            ]
        );
    }

    #[test]
    fn a_row_draws_at_most_three_levels_in() {
        let rows = [
            row("a", None),
            row("b", Some("a")),
            row("c", Some("b")),
            row("d", Some("c")),
            row("e", Some("d")),
        ];
        let depths: Vec<usize> = nest(&rows).iter().map(|&(_, depth)| depth).collect();
        assert_eq!(depths, [0, 1, 2, 3, 3]);
    }

    #[test]
    fn a_reference_is_the_first_number_word_and_the_rest_is_what_is_left_of_the_detail() {
        assert_eq!(
            reference("#6399 · needs your review"),
            (Some("#6399"), "needs your review".into())
        );
        assert_eq!(
            reference("Defect #185638"),
            (Some("#185638"), "Defect".into())
        );
        assert_eq!(reference("!42"), (Some("!42"), String::new()));
        assert_eq!(reference("in #7a and 12"), (None, "in #7a and 12".into()));
    }

    #[test]
    fn a_title_loses_its_leading_tags_unless_nothing_else_is_left() {
        assert_eq!(title("[ui] [wip] First issue"), "First issue");
        assert_eq!(title("Fix [x] later"), "Fix [x] later");
        assert_eq!(title("[only]"), "[only]");
    }

    #[test]
    fn an_empty_section_is_taken_away_and_a_repeat_changes_nothing() {
        let mut sections = Sections::default();
        let project = Path::new("/work");
        assert!(sections.set(project, "p:s", Some(vec![row("a", None)])));
        assert!(!sections.set(project, "p:s", Some(vec![row("a", None)])));
        assert!(sections.set(project, "p:s", Some(Vec::new())));
        assert!(!sections.set(project, "p:s", None));
    }
}
