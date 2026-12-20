//! A plugin's diff, as the desktop's: docked beside the tab it was opened from and shown only while that tab is, or
//! filling the window. One a plugin opens from its sidebar shows in that sidebar's place instead: the sidebar widens
//! into it, floating over the panes, which keep their size. The dock's left edge drags within the desktop's
//! `SIDES.diff`, and its width is kept with the sidebars'.

use crate::workspace::NotifyWorkspace;
use std::{path::PathBuf, time::Duration};

use gpui::{
    AnyElement, AnyView, App, AppContext, Context, ElementId, FocusHandle, Focusable, Pixels, SharedString,
    StyleRefinement, Window, div, prelude::*, px, rgb, rgba,
};

use super::{Active, HAIRLINE, Workspace};
use crate::{
    diff::{
        View,
        viewer::{Event, Viewer},
    },
    saved, theme,
    ui::{self, motion},
};

/// The desktop's `SIDES.diff`: how narrow and how wide the dock can be dragged, and where it starts.
pub(super) const MIN_WIDTH: f32 = 360.0;
pub(super) const MAX_WIDTH: f32 = 1600.0;
pub(super) const INITIAL_WIDTH: f32 = 620.0;
/// The desktop's `minSize={320}` of the tabs beside the dock: they keep this much while the window has it.
const TABS_MIN: f32 = 320.0;
/// The panes keep this much showing beside a diff that floats over them from the sidebar. With less room the diff fills
/// the window.
const SLIVER: f32 = 64.0;

pub(super) struct Dock {
    /// The project and tab on screen when the diff opened, which it docks beside. None, as with no project, fills the
    /// window.
    tab: Option<(PathBuf, Active)>,
    /// The plugin and sidebar the diff opened from, whose place it takes while that sidebar is open.
    pub(super) sidebar: Option<(String, String)>,
    /// How many diffs have opened in a sidebar, so each widening starts its own animation.
    opened: u64,
    /// Filling the window though it has a tab to dock beside.
    expanded: bool,
    /// The window has room for the dock beside the tab's 320. Without it the diff fills the window, as squeezing the
    /// tab left its terminal a sliver.
    fits: bool,
    pub(super) width: f32,
    /// While the edge is dragged: where the pointer was, and how wide the dock was drawn, when the drag started.
    resize: Option<(Pixels, f32)>,
}

impl Default for Dock {
    fn default() -> Self {
        Self {
            tab: None,
            sidebar: None,
            opened: 0,
            expanded: false,
            fits: true,
            width: INITIAL_WIDTH,
            resize: None,
        }
    }
}

impl Dock {
    /// What the workspace file kept. A width outside the limits starts again from the initial one, as the desktop's
    /// `fit` does.
    pub(super) fn load(settings: &saved::Settings) -> Self {
        let width = settings
            .diff_width
            .filter(|width| (MIN_WIDTH..=MAX_WIDTH).contains(width))
            .unwrap_or(INITIAL_WIDTH);
        Self {
            width,
            ..Self::default()
        }
    }
}

/// How the open diff is on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shown {
    Docked,
    /// In its sidebar's place, wider than the sidebar and floating over the panes.
    Sidebar,
    Full,
}

impl Workspace {
    pub(super) fn open_diff_view(
        &mut self,
        view: View,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self
            .plugins
            .iter()
            .find(|installed| installed.id == view.plugin_id)
            .map(|installed| installed.host.clone())
        else {
            return;
        };
        self.plugin_ui.diff = None;
        self.plugin_ui.file = None;
        window.activate_window();
        let fits = self.dock_fits(window.viewport_size().width);
        // From a sidebar that is open, it takes the sidebar's place. Otherwise it docks beside the tab as before.
        let sidebar = view
            .sidebar
            .clone()
            .map(|id| (view.plugin_id.clone(), id))
            .filter(|key| self.right.contains(key));
        let in_sidebar = sidebar.is_some();
        let dock = &mut self.plugin_ui.diff_dock;
        if in_sidebar && dock.sidebar != sidebar {
            dock.opened += 1;
        }
        dock.sidebar = sidebar;
        dock.fits = fits;
        dock.tab =
            (!self.welcome && !in_sidebar).then(|| (self.config.project.clone(), self.shown.active));
        dock.expanded = false;
        let can_dock = dock.tab.is_some() && dock.fits;
        let prefs = &self.prefs;
        let (wrap, tree, files, split) = (prefs.diff_wrap, prefs.diff_tree, prefs.diff_dock_files, prefs.diff_split);
        let editor = self
            .default_editor()
            .map(|editor| SharedString::from(editor.name.clone()));
        let viewer = cx.new(|cx| {
            let mut viewer = Viewer::new(view, host, cx);
            viewer.set_layout(wrap, tree, cx);
            viewer.set_dock_files(files, cx);
            viewer.set_dock(can_dock || in_sidebar, can_dock, cx);
            viewer.set_back(in_sidebar, cx);
            // In a sidebar's place it shows every file in one scroll, as the sidebar lists them.
            viewer.set_stack_split(split, cx);
            viewer.set_stacked(in_sidebar, cx);
            viewer.set_editor(editor, cx);
            viewer
        });
        let events = cx.subscribe_in(&viewer, window, |this, _, event, window, cx| match event {
            Event::Close => this.close_diff_view(window, cx),
            Event::Layout { wrap, tree } => this.set_prefs(
                |prefs| {
                    prefs.diff_wrap = *wrap;
                    prefs.diff_tree = *tree;
                },
                cx,
            ),
            Event::SideBySide(split) => this.set_prefs(|prefs| prefs.diff_split = *split, cx),
            Event::Expand(expanded) => this.expand_diff(*expanded, window, cx),
            Event::DockFiles(shown) => this.set_prefs(|prefs| prefs.diff_dock_files = *shown, cx),
            Event::OpenInEditor { path, line } => this.open_diff_file(path.clone(), *line, cx),
        });
        // Docked, the keys stay with the tab, as the desktop's dock is no dialog.
        if !can_dock {
            viewer.focus_handle(cx).focus(window, cx);
        }
        self.plugin_ui.diff = Some((viewer, events));
        cx.notify_workspace();
    }

    /// Opens a file of the diff in the editor at `line`. Its path comes from the plugin's patch, so it opens only from
    /// inside the diff's repository folder.
    fn open_diff_file(&mut self, path: String, line: Option<u32>, cx: &mut Context<Self>) {
        let Some((viewer, _)) = &self.plugin_ui.diff else {
            return;
        };
        let root = PathBuf::from(&viewer.read(cx).view.cwd);
        let found = cx
            .background_executor()
            .spawn(async move { crate::diff::worktree::confined(&root, &path) });
        cx.spawn(async move |this, cx| {
            let found = found.await;
            this.update(cx, |this, cx| match found {
                Ok(file) => this.open_file_in_editor(file, line, None, cx),
                Err(error) => this.show_notice("Couldn't open the file".into(), error, cx),
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn close_diff_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.plugin_ui.diff = None;
        self.plugin_ui.file = None;
        self.plugin_ui.diff_dock.tab = None;
        self.plugin_ui.diff_dock.sidebar = None;
        self.show(self.shown.active, window, cx);
    }

    /// Fills the window with the diff, or docks it beside its tab again.
    pub(super) fn expand_diff(
        &mut self,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(focus) = self.dock_focus(cx) else {
            return;
        };
        let dock = &mut self.plugin_ui.diff_dock;
        dock.expanded = expanded && dock.tab.is_some();
        let can_dock = dock.tab.is_some() && dock.fits;
        let docked = can_dock && !dock.expanded;
        self.set_docked(docked, can_dock, cx);
        focus.focus(window, cx);
        cx.notify_workspace();
    }

    /// Tells the viewer how wide it is drawn, so a narrow one leaves its file list out and its comment cards span it.
    pub(super) fn sync_diff_width(&mut self, viewport: Pixels, cx: &mut Context<Self>) {
        let width = match self.diff_shown() {
            Some(Shown::Docked) => self.diff_width(viewport),
            Some(Shown::Sidebar) => self.right_width(viewport),
            Some(Shown::Full) => viewport.as_f32(),
            None => return,
        };
        if let Some((viewer, _)) = &self.plugin_ui.diff {
            viewer.update(cx, |viewer, cx| viewer.set_width(width, cx));
        }
    }

    /// Notes whether a window `viewport` wide has room for the dock, and tells the viewer when that changes, so it
    /// draws itself filling the window, with no button to dock.
    pub(super) fn sync_diff_room(&mut self, viewport: Pixels, cx: &mut Context<Self>) {
        let fits = self.dock_fits(viewport);
        let dock = &mut self.plugin_ui.diff_dock;
        if dock.fits == fits {
            return;
        }
        dock.fits = fits;
        if dock.tab.is_some() {
            let docked = fits && !dock.expanded;
            self.set_docked(docked, fits, cx);
        }
    }

    /// Docked only while its tab is on screen; on another tab it's kept, out of sight, for when that tab comes back.
    pub(super) fn diff_shown(&self) -> Option<Shown> {
        if self.plugin_ui.diff.is_none() && self.plugin_ui.file.is_none() {
            return None;
        }
        let dock = &self.plugin_ui.diff_dock;
        if let Some(key) = &dock.sidebar {
            return self.right.contains(key).then_some(Shown::Sidebar);
        }
        match &dock.tab {
            Some(_) if dock.expanded || !dock.fits => Some(Shown::Full),
            Some((project, tab)) => {
                (!self.welcome && *project == self.config.project && *tab == self.shown.active)
                    .then_some(Shown::Docked)
            }
            None => Some(Shown::Full),
        }
    }

    /// The diff closes with the tab it docks beside, as the desktop's does once `diffTab` is no longer among the tabs.
    pub(super) fn close_diff_without_tab(&mut self) {
        // A sidebar's diff goes with its sidebar: closed, or another one shown in the panel.
        if let Some(key) = &self.plugin_ui.diff_dock.sidebar {
            if !self.right.contains(key) {
                self.plugin_ui.diff = None;
                self.plugin_ui.diff_dock.sidebar = None;
            }
            return;
        }
        let Some((project, tab)) = &self.plugin_ui.diff_dock.tab else {
            return;
        };
        let open = if *project == self.config.project {
            !self.welcome && self.tabs().contains(tab)
        } else {
            self.parked.get(project).is_some_and(|parked| parked.tabs.has(*tab))
        };
        if !open {
            self.plugin_ui.diff = None;
            self.plugin_ui.file = None;
            self.plugin_ui.diff_dock.tab = None;
        }
    }

    /// The window leaves the dock its 360 beside the tab's 320.
    fn dock_fits(&self, viewport: Pixels) -> bool {
        self.diff_space(viewport) >= MIN_WIDTH
    }

    /// The width beside the sidebars and the tab's 320.
    fn diff_space(&self, viewport: Pixels) -> f32 {
        let left = if self.docked() { self.side.width } else { 0.0 };
        let right = if !self.right.is_empty() {
            self.right_width(viewport)
        } else {
            0.0
        };
        viewport.as_f32() - left - right - TABS_MIN
    }

    /// The widest the dock can be in a window `viewport` wide: the tab beside it keeps its 320, but the dock never goes
    /// under its 360.
    fn diff_room(&self, viewport: Pixels) -> f32 {
        if self.plugin_ui.diff_dock.sidebar.is_some() {
            return self
                .sidebar_diff_space(viewport)
                .clamp(MIN_WIDTH, MAX_WIDTH);
        }
        self.diff_space(viewport).clamp(MIN_WIDTH, MAX_WIDTH)
    }

    /// The width over the panes of a diff in a sidebar's place: all but the project sidebar and a sliver of the panes.
    fn sidebar_diff_space(&self, viewport: Pixels) -> f32 {
        let left = if self.docked() { self.side.width } else { 0.0 };
        viewport.as_f32() - left - SLIVER
    }

    /// How wide the dock is drawn: as dragged, within the room the window leaves it. In a sidebar's place it is never
    /// narrower than the sidebar, and with no room for the diff it fills the window.
    pub(super) fn diff_width(&self, viewport: Pixels) -> f32 {
        let dock = &self.plugin_ui.diff_dock;
        if dock.sidebar.is_some() {
            if self.sidebar_diff_space(viewport) < MIN_WIDTH {
                return viewport.as_f32();
            }
            return dock
                .width
                .max(self.right_width(viewport))
                .min(self.diff_room(viewport));
        }
        dock.width.min(self.diff_room(viewport))
    }

    /// The edge was grabbed with the pointer at `x`.
    fn start_diff_resize(&mut self, x: Pixels, viewport: Pixels, cx: &mut Context<Self>) {
        let from = self.diff_width(viewport);
        self.plugin_ui.diff_dock.resize = Some((x, from));
        cx.notify_workspace();
    }

    /// Follows the pointer within the limits. Nothing is saved until the pointer is released: the terminals refit when
    /// the panes settle (`RESIZE_DELAY`), and the file is written once.
    fn diff_resize_to(&mut self, x: Pixels, viewport: Pixels, cx: &mut Context<Self>) {
        let Some((from_x, from_width)) = self.plugin_ui.diff_dock.resize else {
            return;
        };
        let room = self.diff_room(viewport);
        let width = (from_width + (from_x - x).as_f32()).clamp(MIN_WIDTH, room);
        if width != self.plugin_ui.diff_dock.width {
            self.plugin_ui.diff_dock.width = width;
            cx.notify_workspace();
        }
    }

    fn end_diff_resize(&mut self, cx: &mut Context<Self>) {
        if self.plugin_ui.diff_dock.resize.take().is_some() {
            self.save(cx);
            cx.notify_workspace();
        }
    }

    /// The docked diff right of the tab, under the project bar: flat, edge to edge, a hairline between it and the panes.
    /// None unless the diff is docked and its tab is on screen.
    pub(super) fn diff_dock(&self, viewport: Pixels, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.diff_shown() != Some(Shown::Docked) {
            return None;
        }
        let viewer = self.docked_view()?;
        let width = self.diff_width(viewport);
        let card = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            // Flat beside the panes, with one line between them as a split's.
            .border_l_1()
            .border_color(rgba(HAIRLINE))
            .bg(rgb(theme::surface()))
            // Kept as last drawn until it changes, so a busy terminal beside it doesn't rebuild it.
            .child(viewer.cached(StyleRefinement::default().size_full()));
        if self.plugin_ui.diff.is_some() {
            return Some(
                div()
                    .relative()
                    .flex_none()
                    .w(px(width))
                    .h_full()
                    .flex()
                    .child(card)
                    .child(self.diff_resize_edge(cx))
                    .into_any_element(),
            );
        }
        // A file widens from nothing to the dock's width as a sidebar's diff does. Its card is laid out once at its full
        // width and the widening only uncovers it; the terminals beside it refit when the width holds still.
        let panel = div()
            .relative()
            .flex_none()
            .h_full()
            .flex()
            .child(
                div().flex_1().min_w_0().relative().overflow_hidden().child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .w(px(width.max(0.0)))
                        .flex()
                        .child(card),
                )
                .children(ui::spot(|| "file-dock".into())),
            )
            .child(self.diff_resize_edge(cx));
        let duration = if motion::reduced(cx) {
            Duration::ZERO
        } else {
            motion::SLIDE
        };
        let spring = motion::spring();
        Some(
            motion::tween(
                panel,
                ElementId::NamedInteger("docked-file".into(), self.plugin_ui.diff_dock.opened),
                duration,
                move |panel, t, _| {
                    let share = if t >= 1.0 { 1.0 } else { spring(t) };
                    panel.w(px(width * share))
                },
            )
            .into_any_element(),
        )
    }

    /// The diff of a sidebar's page, in the sidebar's place: it widens from the sidebar's width to the dock's, floating
    /// over the panes, which keep their size, so nothing refits as it grows. Its card is laid out once at its full width
    /// and the widening only uncovers it. None unless the diff is open from the sidebar that is on screen.
    pub(super) fn sidebar_diff(
        &self,
        viewport: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.diff_shown() != Some(Shown::Sidebar) {
            return None;
        }
        let (viewer, _) = self.plugin_ui.diff.as_ref()?;
        let width = self.diff_width(viewport);
        let from = self.right_width(viewport).min(width);
        let card = div()
            .size_full()
            .overflow_hidden()
            .border_l_1()
            .border_color(rgba(HAIRLINE))
            .bg(rgb(theme::surface()))
            .child(
                viewer
                    .clone()
                    .cached(StyleRefinement::default().size_full()),
            );
        let panel = div()
            .id("sidebar-diff")
            .occlude()
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .flex()
            .child(
                div().flex_1().min_w_0().relative().overflow_hidden().child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .w(px(width.max(0.0)))
                        .child(card),
                ),
            )
            .child(self.diff_resize_edge(cx));
        let duration = if motion::reduced(cx) {
            Duration::ZERO
        } else {
            motion::SLIDE
        };
        let spring = motion::spring();
        Some(
            motion::tween(
                panel,
                ElementId::NamedInteger("sidebar-diff".into(), self.plugin_ui.diff_dock.opened),
                duration,
                move |panel, t, _| {
                    let share = if t >= 1.0 { 1.0 } else { spring(t) };
                    panel.w(px(from + (width - from) * share))
                },
            )
            .into_any_element(),
        )
    }

    /// Docks what opens now beside the tab on screen, unless the window has no room for it there, and says whether it
    /// docks.
    pub(super) fn dock_beside_tab(&mut self, viewport: Pixels) -> bool {
        let fits = self.dock_fits(viewport);
        let tab = (!self.welcome).then(|| (self.config.project.clone(), self.shown.active));
        let first = self.plugin_ui.file.is_none();
        let dock = &mut self.plugin_ui.diff_dock;
        // A file shown while another is, as when switching files, doesn't widen the dock again.
        if first {
            dock.opened += 1;
        }
        dock.sidebar = None;
        dock.fits = fits;
        dock.tab = tab;
        dock.expanded = false;
        dock.tab.is_some() && fits
    }

    /// What the dock draws: the diff, or the file shown in its place.
    pub(super) fn docked_view(&self) -> Option<AnyView> {
        match (&self.plugin_ui.diff, &self.plugin_ui.file) {
            (Some((viewer, _)), _) => Some(viewer.clone().into()),
            (None, Some((file, _))) => Some(file.clone().into()),
            (None, None) => None,
        }
    }

    fn dock_focus(&self, cx: &App) -> Option<FocusHandle> {
        match (&self.plugin_ui.diff, &self.plugin_ui.file) {
            (Some((viewer, _)), _) => Some(viewer.focus_handle(cx)),
            (None, Some((file, _))) => Some(file.focus_handle(cx)),
            (None, None) => None,
        }
    }

    /// Tells what the dock shows whether it is docked beside its tab, and whether it could be.
    fn set_docked(&self, docked: bool, can_dock: bool, cx: &mut Context<Self>) {
        if let Some((viewer, _)) = &self.plugin_ui.diff {
            viewer.update(cx, |viewer, cx| viewer.set_dock(docked, can_dock, cx));
        }
        if let Some((file, _)) = &self.plugin_ui.file {
            file.update(cx, |file, cx| file.set_dock(docked, can_dock, cx));
        }
    }

    /// The dock's left edge, the gap between the tab's cards and the dock's, which you drag. Its line shows when you
    /// point at it. The window listens for the pointer while it is down, so the drag goes on wherever the pointer is.
    fn diff_resize_edge(&self, cx: &mut Context<Self>) -> AnyElement {
        ui::resize_edge(
            "diff-dock-edge",
            "Resize diff",
            ui::Side::Right,
            self.plugin_ui.diff_dock.resize.is_some(),
            cx,
            |this, x, window, cx| this.start_diff_resize(x, window.viewport_size().width, cx),
            |this, x, window, cx| this.diff_resize_to(x, window.viewport_size().width, cx),
            Self::end_diff_resize,
        )
        .left(px(-ui::RESIZE_EDGE))
        .into_any_element()
    }
}

/// For the screenshots: a diff opened from a plugin's open sidebar, as its `openDiff` with `sidebar` does.
#[cfg(feature = "test-support")]
impl Workspace {
    /// `payload` is what `openDiff` takes besides the title, like `patch`, `scopes` and `worktree`, and `cwd` the folder
    /// the diff is of.
    pub fn shot_sidebar_stack(
        &mut self,
        plugin: &str,
        sidebar: &str,
        payload: serde_json::Value,
        cwd: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = View {
            id: format!("{plugin}:stack"),
            plugin_id: plugin.to_owned(),
            sidebar: Some(sidebar.to_owned()),
            title: "Changes".into(),
            subtitle: "acme-web".into(),
            cwd: cwd.to_owned(),
            refresh: true,
            update: crate::diff::clean_update(&payload).expect("a diff to show"),
        };
        self.open_diff_view(view, window, cx);
    }
}
