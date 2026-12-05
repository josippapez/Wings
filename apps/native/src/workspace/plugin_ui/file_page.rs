//! A local file shown in the right panel, as a page of the window's own: what a plugin's `openLocalFile` opens for
//! Markdown and plain text (`page::plugin::calls::local_files`). It sits in the panel's stack under a key of its own,
//! `("wings", "file:<path>")`, one per file, beside the plugins' sidebar pages (`right_stack`).

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui::{
    AnyElement, ClickEvent, Context, ListAlignment, ListState, Render, Role, SharedString, Task, WeakEntity, Window, div,
    list, prelude::*, px, rgb,
};

use crate::{
    fonts::MONO,
    icons::Icon,
    markdown::{self, Block},
    page::plugin::{Env, LocalFileView, runs_when_opened},
    theme,
    ui::{self, Variant},
    workspace::{Workspace, right_stack::Key},
};

/// The id the window's own pages in the panel go under, where a plugin's sidebar has its plugin's.
pub(in crate::workspace) const OWNER: &str = "wings";
pub(in crate::workspace) const FILE_PREFIX: &str = "file:";
/// The page's side padding, as a plugin page's.
const SIDE: f32 = 14.0;

/// The panel's key for `file`'s page.
pub(in crate::workspace) fn key(file: &Path) -> Key {
    (OWNER.to_owned(), format!("{FILE_PREFIX}{}", file.display()))
}

/// The file a panel key is the page of, or None for a plugin's sidebar.
pub(in crate::workspace) fn file_of(key: &Key) -> Option<PathBuf> {
    (key.0 == OWNER).then(|| key.1.strip_prefix(FILE_PREFIX).map(PathBuf::from)).flatten()
}

/// What the page has to show, read and split into what it draws in rows.
enum Body {
    Loading,
    Empty,
    Markdown(Arc<Vec<Block>>),
    Text(Arc<Vec<SharedString>>),
    TooLarge,
}

pub(in crate::workspace) struct FilePage {
    file: PathBuf,
    body: Body,
    rows: ListState,
    workspace: WeakEntity<Workspace>,
    /// Tells the last read from one that was asked for since.
    generation: u64,
    task: Option<Task<()>>,
}

impl FilePage {
    pub(in crate::workspace) fn new(file: PathBuf, workspace: WeakEntity<Workspace>) -> Self {
        Self { file, body: Body::Loading, rows: ListState::new(0, ListAlignment::Top, px(400.0)), workspace, generation: 0, task: None }
    }

    /// Shows what was read of the file. The text is split, and Markdown parsed, off the window's thread; the page keeps
    /// what it showed until that is done, so opening a file again doesn't blink.
    pub(in crate::workspace) fn load(&mut self, view: LocalFileView, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        self.task = Some(cx.spawn(async move |this, cx| {
            let body = cx
                .background_executor()
                .spawn(async move {
                    match view {
                        LocalFileView::TooLarge => Body::TooLarge,
                        LocalFileView::Markdown(text) if text.trim().is_empty() => Body::Empty,
                        LocalFileView::Text(text) if text.is_empty() => Body::Empty,
                        LocalFileView::Markdown(text) => Body::Markdown(Arc::new(markdown::parse(&text))),
                        LocalFileView::Text(text) => {
                            Body::Text(Arc::new(text.lines().map(|line| SharedString::from(line.replace('\t', "    "))).collect()))
                        }
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                let rows = match &body {
                    Body::Markdown(blocks) => blocks.len(),
                    Body::Text(lines) => lines.len(),
                    _ => 0,
                };
                this.rows.reset(rows);
                this.body = body;
                cx.notify();
            });
        }));
    }

    #[cfg(test)]
    pub(in crate::workspace) fn shows(&self) -> &'static str {
        match self.body {
            Body::Loading => "loading",
            Body::Empty => "empty",
            Body::Markdown(_) => "markdown",
            Body::Text(_) => "text",
            Body::TooLarge => "too-large",
        }
    }

    /// The headings of the rendered Markdown, for tests.
    #[cfg(test)]
    pub(in crate::workspace) fn headings(&self) -> Vec<String> {
        match &self.body {
            Body::Markdown(blocks) => blocks
                .iter()
                .filter_map(|block| match block {
                    Block::Heading(_, text) => Some(text.text.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    #[cfg(test)]
    pub(in crate::workspace) fn lines(&self) -> Vec<String> {
        match &self.body {
            Body::Text(lines) => lines.iter().map(|line| line.to_string()).collect(),
            _ => Vec::new(),
        }
    }

    fn open_outside(&self, reveal: bool, cx: &mut Context<Self>) {
        let file = self.file.clone();
        let _ = self.workspace.update(cx, |workspace, cx| workspace.open_local_file_outside(&file, reveal, cx));
    }

    fn note(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .p(px(SIDE))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(rgb(theme::muted_foreground()))
                    .child("Too large to show here."),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        ui::button("file-too-large-open", "Open in default app", Variant::Secondary, false, "Open in default app")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_outside(false, cx))),
                    )
                    .child(
                        ui::button("file-too-large-reveal", "Show in Finder", Variant::Secondary, false, "Show in Finder")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_outside(true, cx))),
                    ),
            )
            .into_any_element()
    }

    fn quiet(&self, text: &'static str) -> AnyElement {
        div()
            .size_full()
            .p(px(SIDE))
            .text_size(px(13.0))
            .text_color(rgb(theme::muted_foreground()))
            .child(text)
            .into_any_element()
    }
}

/// How often the page and its rows were drawn, for the tests and the scene that scroll it.
#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static DRAWN: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// How often the file pages and their rows were drawn since the last call.
#[cfg(any(test, feature = "test-support"))]
pub fn drawn_since_last() -> (usize, usize) {
    DRAWN.with(|drawn| drawn.replace((0, 0)))
}

impl Render for FilePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(any(test, feature = "test-support"))]
        DRAWN.with(|drawn| drawn.set((drawn.get().0 + 1, drawn.get().1)));
        let name = self.file.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let root = div().id("file-page").role(Role::Document).aria_label(SharedString::from(name)).size_full().min_h_0().bg(rgb(theme::surface()));
        let (blocks, lines) = match &self.body {
            Body::Loading => return root.child(self.quiet("Loading...")),
            Body::Empty => return root.child(self.quiet("This file is empty.")),
            Body::TooLarge => return root.child(self.note(cx)),
            Body::Markdown(blocks) => (Some(blocks.clone()), None),
            Body::Text(lines) => (None, Some(lines.clone())),
        };
        let last = self.rows.item_count().saturating_sub(1);
        let id = format!("{:x}", self.file.to_string_lossy().bytes().fold(0u64, |hash, byte| hash.wrapping_mul(31).wrapping_add(u64::from(byte))));
        // Rows are drawn as they scroll into view, so a long file costs what is on screen.
        let rows = list(self.rows.clone(), move |index, _, _| {
            #[cfg(any(test, feature = "test-support"))]
            DRAWN.with(|drawn| drawn.set((drawn.get().0, drawn.get().1 + 1)));
            let row = div().px(px(SIDE)).when(index == 0, |row| row.pt(px(SIDE))).when(index == last, |row| row.pb(px(SIDE)));
            if let Some(blocks) = &blocks {
                return row.pb(px(8.0)).child(markdown::render(&format!("file-{id}-{index}"), &blocks[index..=index])).into_any_element();
            }
            let line = lines.as_ref().map_or(SharedString::default(), |lines| lines[index].clone());
            row.font_family(MONO)
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(rgb(theme::foreground()))
                // An empty line keeps its height.
                .child(if line.is_empty() { SharedString::from(" ") } else { line })
                .into_any_element()
        })
        .size_full();
        root.child(rows)
    }
}

impl Workspace {
    /// Shows `file` in the right panel with what was read of it: its page is made the first time and read again on every
    /// later ask, and the panel brings it forward.
    pub(in crate::workspace) fn show_local_file(&mut self, file: PathBuf, view: LocalFileView, cx: &mut Context<Self>) {
        let key = key(&file);
        let page = match self.plugin_ui.files.get(&key) {
            Some(page) => page.clone(),
            None => {
                let workspace = cx.weak_entity();
                let page = cx.new(|_| FilePage::new(file, workspace));
                self.plugin_ui.files.insert(key.clone(), page.clone());
                page
            }
        };
        page.update(cx, |page, cx| page.load(view, cx));
        self.right.add(key);
        self.right_changed(cx);
    }

    /// The page's buttons: the file in its default app, which refuses what the system would run, or shown in Finder.
    pub(in crate::workspace) fn open_local_file_outside(&mut self, file: &Path, reveal: bool, cx: &mut Context<Self>) {
        let result = if !reveal && runs_when_opened(file) {
            Err(format!("{} is a program or script, so it isn't opened: show it in Finder instead", file.display()))
        } else {
            self.plugin_env.open_local_file(file, reveal)
        };
        if let Err(error) = result {
            self.show_notice("Couldn't open the file".into(), error, cx);
        }
    }

    /// The header buttons of a file page: open in the default app, show in Finder.
    pub(in crate::workspace) fn file_header_buttons(&self, file: &Path, cx: &mut Context<Self>) -> [AnyElement; 2] {
        let (open, reveal) = (file.to_owned(), file.to_owned());
        [
            ui::icon_button("file-page-open", Icon::ExternalLink, "Open in default app", ui::ButtonSize::Xs)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.open_local_file_outside(&open, false, cx)))
                .into_any_element(),
            ui::icon_button("file-page-reveal", Icon::FolderOpen, "Show in Finder", ui::ButtonSize::Xs)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.open_local_file_outside(&reveal, true, cx)))
                .into_any_element(),
        ]
    }

    /// Drops the file pages the panel doesn't hold.
    pub(in crate::workspace) fn forget_closed_files(&mut self) {
        let right = &self.right;
        self.plugin_ui.files.retain(|key, _| right.contains(key));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui::{TestApp, TestAppWindow};

    use super::*;
    use crate::{
        installed::fixture::Data,
        workspace::plugin_tests::{FakeSystem, open_plugins},
    };

    fn rig() -> (TestApp, TestAppWindow<Workspace>, Arc<FakeSystem>) {
        let data = Data::temp();
        let system = Arc::new(FakeSystem::default());
        let (app, window) = open_plugins(&data, &system, |_| {});
        (app, window, system)
    }

    /// Asks the window to show `file` as a plugin's `openLocalFile` does, and waits for its page to hold what it read.
    fn show(app: &TestApp, window: &mut TestAppWindow<Workspace>, file: &Path, view: LocalFileView) -> gpui::Entity<FilePage> {
        window.read(|w, _| w.plugin_env.show_local_file(file, view).unwrap());
        let key = key(file);
        for _ in 0..500 {
            app.run_until_parked();
            window.draw();
            if let Some(page) = window.read(|w, cx| w.plugin_ui.files.get(&key).filter(|page| page.read(cx).shows() != "loading").cloned()) {
                return page;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the file page never showed {}", file.display());
    }

    #[test]
    fn markdown_opens_rendered_in_the_right_panel_and_not_in_another_app() {
        let (app, mut window, system) = rig();
        let file = std::env::temp_dir().join("wings-file-page-report.md");
        let page = show(&app, &mut window, &file, LocalFileView::Markdown("# Report\n\nA line.\n\n## Details\n\n- one\n- two\n".into()));
        window.read(|w, cx| {
            let page = page.read(cx);
            assert_eq!((page.shows(), page.headings()), ("markdown", vec!["Report".to_owned(), "Details".to_owned()]));
            assert_eq!(w.right.only(), Some(&key(&file)));
        });
        assert!(system.local.lock().unwrap().is_empty(), "nothing opened outside Wings");
    }

    #[test]
    fn text_shows_line_by_line_and_a_file_too_large_shows_a_note() {
        let (app, mut window, _) = rig();
        let (text, big) = (std::env::temp_dir().join("wings-file-page-a.txt"), std::env::temp_dir().join("wings-file-page-big.log"));
        let page = show(&app, &mut window, &text, LocalFileView::Text("one\n\ttwo\n\nfour".into()));
        window.read(|_, cx| assert_eq!(page.read(cx).lines(), ["one", "    two", "", "four"]));
        let page = show(&app, &mut window, &big, LocalFileView::TooLarge);
        window.read(|w, cx| {
            assert_eq!(page.read(cx).shows(), "too-large");
            assert_eq!(w.right.len(), 2, "the second file joins the first");
        });
    }

    #[test]
    fn the_same_file_opened_again_keeps_one_page_and_reads_it_again() {
        let (app, mut window, _) = rig();
        let file = std::env::temp_dir().join("wings-file-page-twice.md");
        let first = show(&app, &mut window, &file, LocalFileView::Markdown("# Old".into()));
        let other = std::env::temp_dir().join("wings-file-page-other.txt");
        show(&app, &mut window, &other, LocalFileView::Text("x".into()));
        window.update(|w, _, cx| w.show_local_file(file.clone(), LocalFileView::Markdown("# New".into()), cx));
        for _ in 0..50 {
            app.run_until_parked();
            window.draw();
            if window.read(|_, cx| first.read(cx).headings() == ["New"]) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        window.read(|w, cx| {
            assert_eq!(first.read(cx).headings(), ["New"]);
            assert_eq!(w.plugin_ui.files.len(), 2);
            assert_eq!(w.right.len(), 2);
            assert_eq!(w.right.focused(), Some(&key(&file)), "brought forward");
            assert_eq!(w.plugin_ui.files[&key(&file)].entity_id(), first.entity_id());
        });
    }

    #[test]
    fn closing_the_panel_forgets_its_file_pages_and_none_is_saved() {
        let (app, mut window, _) = rig();
        let file = std::env::temp_dir().join("wings-file-page-closed.md");
        show(&app, &mut window, &file, LocalFileView::Markdown("# Hi".into()));
        window.read(|w, _| assert!(w.right.to_saved().is_empty(), "a file has no plugin to start it again"));
        window.update(|w, _, cx| w.close_right(cx));
        for _ in 0..30 {
            app.run_until_parked();
            window.draw();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        window.read(|w, _| assert!(w.plugin_ui.files.is_empty()));
    }

    #[test]
    fn the_pages_buttons_open_the_file_in_its_app_or_in_finder_and_refuse_a_program() {
        let (_app, mut window, system) = rig();
        let (file, script) = (std::env::temp_dir().join("wings-file-page-b.md"), std::env::temp_dir().join("wings-file-page-b.command"));
        window.update(|w, _, cx| {
            w.open_local_file_outside(&file, false, cx);
            w.open_local_file_outside(&file, true, cx);
            w.open_local_file_outside(&script, false, cx);
            assert_eq!(w.plugin_ui.notices.len(), 1, "a script isn't opened");
        });
        assert_eq!(*system.local.lock().unwrap(), [(file.clone(), false), (file, true)]);
    }
}
