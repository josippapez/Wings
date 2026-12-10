//! The project sidebar: its width you drag, the order and "Older" group of its projects, the git counts on its rows,
//! adding, removing, pinning and moving projects, and the peek of a closed sidebar. The window draws it from `view`.

mod arrivals;
mod drag;
mod activity;
mod filters;
pub(in crate::workspace) use activity::AgentKey;
pub(in crate::workspace) use arrivals::Snap;
mod git;
pub(super) mod highlight;
mod nav_rows;
mod recent;
mod sessions;
mod style;
mod theme_menu;
pub(super) use style::{GroupBy, SidebarStyle};
pub(super) use sessions::{CardParts, card};
pub(super) use nav_rows::{Look, NAV_GAP, NAV_ROW, nav_row, nav_row_tipped, row_hint};
pub(super) use text::{Scale, SidebarText, TEXT_SIZES, snap_text, text_size};
mod text;
mod order;
pub(super) mod project_color;
mod peek;
#[cfg(all(test, feature = "test-support"))]
mod tests;
mod view;

use crate::workspace::NotifyWorkspace;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use gpui::{Context, FocusHandle, PathPromptOptions, Pixels, ScrollHandle, Task, Window};

use crate::{projects::ProjectEntry, saved, ui::{behaviors::FocusRecovery, motion}};

use super::Workspace;
use order::{Sort, TOUCH_EVERY_MS};

/// The desktop's `SIDES.left`: how narrow and how wide the sidebar can be dragged, and where it starts.
const MIN_WIDTH: f32 = 200.0;
const MAX_WIDTH: f32 = 420.0;
const INITIAL_WIDTH: f32 = 248.0;

/// A drag of the sidebar's edge: where the pointer was, and how wide the sidebar was, when it started.
struct Resize {
    from_x: Pixels,
    from_width: f32,
}

pub(super) struct State {
    pub(super) width: f32,
    sort: Sort,
    older_open: bool,
    /// Projects (the project list) or Sessions (one list of every agent).
    style: SidebarStyle,
    /// How the Sessions list is grouped.
    group: GroupBy,
    /// The Sessions list's "Earlier" group and its "Projects" part are open.
    earlier_open: bool,
    projects_open: bool,
    /// The chat tabs whose finished helpers are listed under their row in the Agents section.
    pub(in crate::workspace) helpers_open: BTreeSet<usize>,
    /// The past sessions under the Sessions list.
    pub(super) recent: recent::Recent,
    style_menu: Option<style::Menu>,
    style_trigger: style::Trigger,
    /// The footer's theme button: its open menu, and where the button is.
    theme_menu: Option<style::Menu>,
    theme_trigger: style::Trigger,
    /// The plugin sections turned off under each project, as `plugin:section`, by folder.
    sections_off: BTreeMap<String, BTreeSet<String>>,
    /// The plugin sections hidden under every project, as `plugin:section`.
    sections_hidden: BTreeSet<String>,
    /// When each project was last worked on, in ms, by folder.
    last_active: BTreeMap<String, u64>,
    resize: Option<Resize>,
    /// The row the pointer is on, which shows its buttons.
    hovered: Option<usize>,
    /// A project's row pressed, and moving up or down the list once it is dragged.
    drag: Option<drag::Drag>,
    /// Where the rows a drag moves among were laid out.
    rows: drag::Rows,
    /// What the lists rise in and fade out.
    pub(in crate::workspace) arrivals: arrivals::Lists,
    /// A drag just ended: the click its release makes doesn't select the project.
    swallow_click: bool,
    /// The sort menu is open.
    sort_menu: bool,
    filters: filters::Filters,
    filter_menu: Option<filters::Menu>,
    activity: activity::Activity,
    /// The project asked to be removed while it has tabs open, with the focus of the question.
    pub(in crate::workspace) removing: Option<(PathBuf, FocusHandle)>,
    recovery: FocusRecovery,
    git: git::Git,
    peek: peek::Peek,
    slide: Slide,
    /// The project list's scroll, so going to an agent brings its project into view.
    scroll: ScrollHandle,
    /// The project the list last went to, until the list is scrolled by hand: each draw shows it with as little scroll
    /// as that takes, so a list that gets more room gives back the scroll it no longer needs.
    follow: Option<PathBuf>,
    /// The current project's card sliding to the next one's (`highlight`).
    pub(in crate::workspace) highlight: highlight::Shared,
}

/// The docked sidebar sliding open or shut, as the desktop's panel does when you toggle it.
struct Slide {
    /// Still sliding, so a closing sidebar is drawn until it is gone.
    running: bool,
    /// Tells one slide from the next, so each starts over.
    count: usize,
    /// Where its width and its contents' opacity are heading, and from where.
    motion: motion::SidebarSlide,
    /// Ends the slide when its time is up.
    timer: Option<Task<()>>,
}

impl Default for Slide {
    fn default() -> Self {
        Self {
            running: false,
            count: 0,
            motion: motion::SidebarSlide::at(true, Instant::now()),
            timer: None,
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            width: INITIAL_WIDTH,
            sort: Sort::default(),
            older_open: false,
            style: SidebarStyle::default(),
            group: GroupBy::default(),
            earlier_open: true,
            projects_open: false,
            recent: Default::default(),
            style_menu: None,
            style_trigger: style::Trigger::default(),
            theme_menu: None,
            theme_trigger: style::Trigger::default(),
            sections_off: BTreeMap::new(),
            sections_hidden: BTreeSet::new(),
            last_active: BTreeMap::new(),
            resize: None,
            hovered: None,
            drag: None,
            rows: drag::Rows::default(),
            arrivals: Default::default(),
            helpers_open: BTreeSet::new(),
            swallow_click: false,
            sort_menu: false,
            filters: filters::Filters::default(),
            filter_menu: None,
            activity: activity::Activity::default(),
            removing: None,
            recovery: FocusRecovery::default(),
            git: git::Git::default(),
            peek: peek::Peek::default(),
            slide: Slide::default(),
            scroll: ScrollHandle::new(),
            follow: None,
            highlight: Default::default(),
        }
    }
}

impl State {
    /// A refresh of the git counts that you asked for is running.
    pub(in crate::workspace) fn checking_git(&self) -> bool {
        self.git.checking
    }

    /// What the workspace file kept. A width outside the limits starts again from the initial one, as the desktop does.
    fn load(settings: &saved::Settings, projects: &[ProjectEntry]) -> Self {
        let width = settings.sidebar_width.unwrap_or(INITIAL_WIDTH);
        let mut state = Self {
            width: if (MIN_WIDTH..=MAX_WIDTH).contains(&width) {
                width
            } else {
                INITIAL_WIDTH
            },
            sort: Sort::parse(settings.project_sort.as_deref()),
            older_open: settings.older_open.unwrap_or(false),
            style: SidebarStyle::parse(settings.sidebar_style.as_deref()),
            group: GroupBy::parse(settings.sidebar_group.as_deref()),
            earlier_open: settings.sessions_earlier_open.unwrap_or(true),
            projects_open: settings.sessions_projects_open.unwrap_or(false),
            recent: Default::default(),
            filters: filters::Filters {
                idle: settings.sidebar_show_idle.unwrap_or(true),
                worktrees: settings.sidebar_show_worktrees.unwrap_or(true),
                ..filters::Filters::default()
            },
            sections_off: settings.sections_off.clone(),
            sections_hidden: settings.sections_hidden.clone(),
            last_active: settings.last_active.clone(),
            ..Self::default()
        };
        state.forget_removed(projects);
        state
    }

    /// The part of the workspace file this owns.
    pub(super) fn saved(&self) -> saved::Settings {
        saved::Settings {
            sidebar_width: Some(self.width),
            project_sort: Some(self.sort.key().to_owned()),
            older_open: Some(self.older_open),
            sidebar_style: Some(self.style.key().to_owned()),
            sidebar_group: Some(self.group.key().to_owned()),
            sessions_earlier_open: Some(self.earlier_open),
            sessions_projects_open: Some(self.projects_open),
            sidebar_show_idle: Some(self.filters.idle),
            sidebar_show_worktrees: Some(self.filters.worktrees),
            sections_off: self.sections_off.clone(),
            sections_hidden: self.sections_hidden.clone(),
            last_active: self.last_active.clone(),
            ..saved::Settings::default()
        }
    }

    /// A project with no time yet counts as worked on now, so none goes under "Older" the first time.
    fn stamp_missing(&mut self, projects: &[ProjectEntry]) {
        let now = now_ms();
        for project in projects {
            self.last_active
                .entry(project.path.to_string_lossy().into_owned())
                .or_insert(now);
        }
    }

    /// Times of projects no longer listed are dropped.
    fn forget_removed(&mut self, projects: &[ProjectEntry]) {
        let listed = |folder: &String| {
            projects
                .iter()
                .any(|project| project.path.as_os_str() == folder.as_str())
        };
        self.last_active.retain(|folder, _| listed(folder));
        self.sections_off.retain(|folder, _| listed(folder));
    }

    /// Whether `project` leaves out the section, under it alone or under every project.
    pub(in crate::workspace) fn section_off(&self, project: &Path, key: &str) -> bool {
        self.section_hidden(key)
            || self
                .sections_off
                .get(project.to_string_lossy().as_ref())
                .is_some_and(|keys| keys.contains(key))
    }

    /// The `plugin:section` keys `project` leaves out, under it alone or under every project.
    pub(in crate::workspace) fn sections_off(&self, project: &Path) -> Vec<String> {
        let mut keys: BTreeSet<String> = self.sections_hidden.clone();
        if let Some(own) = self.sections_off.get(project.to_string_lossy().as_ref()) {
            keys.extend(own.iter().cloned());
        }
        keys.into_iter().collect()
    }

    /// Whether the section is hidden under every project.
    pub(in crate::workspace) fn section_hidden(&self, key: &str) -> bool {
        self.sections_hidden.contains(key)
    }

    /// Hides the section under every project, or shows it again. Whether anything changed.
    pub(in crate::workspace) fn set_section_hidden(&mut self, key: &str, hidden: bool) -> bool {
        match hidden {
            true => self.sections_hidden.insert(key.to_owned()),
            false => self.sections_hidden.remove(key),
        }
    }

    /// Whether anything changed.
    pub(in crate::workspace) fn set_section_off(&mut self, project: &Path, key: &str, off: bool) -> bool {
        let folder = project.to_string_lossy().into_owned();
        if off {
            return self
                .sections_off
                .entry(folder)
                .or_default()
                .insert(key.to_owned());
        }
        let Some(keys) = self.sections_off.get_mut(&folder) else {
            return false;
        };
        let changed = keys.remove(key);
        if keys.is_empty() {
            self.sections_off.remove(&folder);
        }
        changed
    }

    /// `project` was worked on now, at most once a minute.
    pub(super) fn touch(&mut self, project: &Path) {
        let now = now_ms();
        let last = self
            .last_active
            .entry(project.to_string_lossy().into_owned())
            .or_insert(0);
        if now.saturating_sub(*last) >= TOUCH_EVERY_MS {
            *last = now;
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

impl Workspace {
    /// Reads the saved state and starts keeping the git counts. Called once the window has its projects.
    pub(super) fn start_sidebar(
        &mut self,
        settings: &saved::Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(size) = settings.sidebar_text {
            cx.set_global(SidebarText(snap_text(size)));
        }
        self.side = State::load(settings, &self.projects);
        self.side.stamp_missing(&self.projects);
        self.side.touch(&self.config.project);
        self.start_git(window, cx);
    }

    pub(super) fn toggle_docked(&mut self, cx: &mut Context<Self>) {
        self.sidebar = !self.sidebar;
        self.side.peek = peek::Peek::default();
        let (now, reduced) = (cx.background_executor().now(), motion::reduced(cx));
        let slide = &mut self.side.slide;
        // Toggled mid-slide, it turns around from where it is, as the desktop's CSS transition does.
        let from = if slide.running {
            slide.motion
        } else {
            motion::SidebarSlide::at(!self.sidebar, now)
        };
        slide.motion = from.toggle(self.sidebar, reduced, now);
        slide.running = true;
        slide.count += 1;
        let duration = slide.motion.duration();
        slide.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(duration).await;
            let _ = this.update(cx, |this, cx| {
                this.side.slide.running = false;
                cx.notify_workspace();
            });
        }));
        self.save(cx);
        cx.notify_workspace();
    }

    /// The edge was grabbed with the pointer at `x`.
    fn start_resize(&mut self, x: Pixels, cx: &mut Context<Self>) {
        self.side.resize = Some(Resize {
            from_x: x,
            from_width: self.side.width,
        });
        cx.notify_workspace();
    }

    /// Follows the pointer within the limits. Nothing is saved until the pointer is released: the terminals refit
    /// when the panes settle (`RESIZE_DELAY`), and the file is written once.
    fn resize_to(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(resize) = &self.side.resize else {
            return;
        };
        let width = (resize.from_width + (x - resize.from_x).as_f32()).clamp(MIN_WIDTH, MAX_WIDTH);
        if width != self.side.width {
            self.side.width = width;
            cx.notify_workspace();
        }
    }

    fn end_resize(&mut self, cx: &mut Context<Self>) {
        if self.side.resize.take().is_some() {
            self.save(cx);
            cx.notify_workspace();
        }
    }

    /// Re-reads the projects after they changed, from here or from a plugin.
    pub(super) fn projects_changed(&mut self, cx: &mut Context<Self>) {
        self.projects = self.spaces.entries();
        self.side.stamp_missing(&self.projects);
        self.side.forget_removed(&self.projects);
        let projects = &self.projects;
        self.side
            .git
            .status
            .retain(|folder, _| projects.iter().any(|project| &project.path == folder));
        self.watch_projects_again();
        self.refresh_git(None, false, cx);
        cx.notify_workspace();
    }

    fn set_sort(&mut self, sort: Sort, cx: &mut Context<Self>) {
        self.side.sort = sort;
        self.side.sort_menu = false;
        self.save(cx);
        cx.notify_workspace();
    }

    fn toggle_older(&mut self, cx: &mut Context<Self>) {
        self.side.older_open = !self.side.older_open;
        self.flip_disclosure("older", self.side.older_open, cx);
        self.save(cx);
        cx.notify_workspace();
    }

    pub(in crate::workspace) fn pin_project(
        &mut self,
        project: &Path,
        pinned: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(folder) = project.to_str() {
            self.spaces.set_pinned(folder, pinned);
        }
        self.projects = self.spaces.entries();
        cx.notify_workspace();
    }

    /// Asks for a folder, as the desktop's "Add project" does, and adds it.
    pub(in crate::workspace) fn choose_project(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(folders))) = chosen.await else {
                return;
            };
            for folder in folders {
                let _ =
                    this.update_in(cx, |this, window, cx| this.add_project(&folder, window, cx));
            }
        })
        .detach();
    }

    /// Lists the folder and shows it.
    fn add_project(&mut self, folder: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = folder.to_str() else {
            eprintln!("Couldn't add {}: its path isn't UTF-8", folder.display());
            return;
        };
        let space = self.spaces.add(text);
        self.projects_changed(cx);
        self.switch_project(PathBuf::from(space.path), window, cx);
    }

    /// Tabs the project has open, shells included.
    fn open_tabs(&self, project: &Path) -> usize {
        if project == self.config.project {
            self.shown.terminals.len() + self.shown.plugin_tabs.len()
        } else {
            self.parked.get(project).map_or(0, |parked| {
                parked.tabs.terminals.len() + parked.tabs.plugin_tabs.len()
            })
        }
    }

    /// Removing closes the project's tabs, running agents included, so a project with tabs open asks first.
    pub(in crate::workspace) fn request_remove(
        &mut self,
        project: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open_tabs(&project) == 0 {
            return self.remove_project(project, window, cx);
        }
        let focus = cx.focus_handle();
        self.side.recovery.open(&focus, window, cx);
        self.side.removing = Some((project, focus));
        cx.notify_workspace();
    }

    fn cancel_remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut restored = false;
        if let Some(removing) = self.side.removing.take() {
            restored = self.side.recovery.restore_within(&removing.1, window, cx);
            self.leave("remove", removing, motion::POPUP_IN, cx);
        }
        if !restored && let Some(pane) = self.focused_pane() {
            self.focus_pane(pane, window, cx);
        }
        cx.notify_workspace();
    }

    /// Takes the project off the list and closes its tabs. The project on screen gives way to the first other one; with
    /// none left, the window shows the welcome, as the desktop does with no project.
    fn remove_project(&mut self, project: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.side.removing = None;
        if project == self.config.project {
            match self.projects.iter().find(|other| other.path != project) {
                Some(next) => self.switch_project(next.path.clone(), window, cx),
                None => self.show_welcome(cx),
            }
        }
        let closed = self.parked.remove(&project).map(|parked| parked.tabs.terminals);
        for tab in closed.into_iter().flatten() {
            for pane in tab.layout.panes() {
                self.panes.remove(&pane);
            }
        }
        if let Some(folder) = project.to_str() {
            self.spaces.remove(folder);
        }
        self.projects_changed(cx);
    }
}
