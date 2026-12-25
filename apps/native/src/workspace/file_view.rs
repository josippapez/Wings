//! A file a page asked Wings to show (`showFile`, a click on a file link in a chat), docked beside the tab it was asked
//! from where a plugin's diff docks (`diff.rs`), or filling the window without room for that. Its lines show with their
//! numbers, coloured as the diff viewer colours them, and the line it was asked at is marked and scrolled to. A Markdown
//! file reads as a page, with its source a click away. The header opens the file in the editor chosen in Settings, and
//! its arrow in each other editor Wings found. An HTML file also opens in Wings' Browser, or by its arrow in the default
//! browser.

use std::{
    cell::Cell,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use gpui::{
    AnyElement, App, Bounds, Context, EventEmitter, FocusHandle, Focusable, FontStyle, FontWeight, HighlightStyle,
    KeyDownEvent, ListAlignment, ListOffset, ListState, MouseDownEvent, Pixels, Render, Role, SharedString, StyledText,
    Task, Window, canvas, div, list, prelude::*, px, rgb, rgba,
};

use super::Workspace;
use crate::{
    diff::{
        highlight::{self, Span},
        viewer::{toggle, toggle_group},
    },
    fonts::{MONO, SANS},
    icons::{Icon, icon},
    markdown::{self, Block},
    page::plugin::{Env, MAX_SHOWN_BYTES},
    theme,
    ui::{self, Variant, behaviors::EscapeExt},
    workspace::NotifyWorkspace,
};

/// Lines shown above the one the file was asked at, so it doesn't sit against the header.
const ABOVE: usize = 5;
const SIDE: f32 = 14.0;
/// A file whose first bytes hold a NUL is shown as not text, as git judges a binary file.
const SNIFF: usize = 8000;

pub(super) enum Event {
    Close,
    Expand(bool),
    /// Open in the editor with this id, or in the one chosen in Settings.
    OpenInEditor(Option<String>),
    /// Open an HTML file in Wings' Browser.
    OpenInWingsBrowser,
    /// Open an HTML file in the system's default browser.
    OpenInDefaultBrowser,
}

/// What the viewer has to show.
enum Body {
    Loading,
    Empty,
    TooLarge,
    Binary,
    Failed(String),
    Text {
        lines: Arc<Vec<SharedString>>,
        colors: Arc<Vec<Vec<Span>>>,
        /// The parsed page of a Markdown file.
        page: Option<Arc<Vec<Block>>>,
    },
}

pub(super) struct FileView {
    pub(super) file: PathBuf,
    pub(super) line: Option<u32>,
    /// Where the file is in its project, as the header shows it.
    shown: String,
    body: Body,
    /// The Markdown page rather than its source.
    preview: bool,
    rows: ListState,
    /// The editors Wings found, by id and name, the one chosen in Settings first.
    editors: Vec<(String, SharedString)>,
    menu: bool,
    menu_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// The arrow beside "Open in Wings Browser", on an HTML file.
    browser_menu: bool,
    browser_bounds: Rc<Cell<Bounds<Pixels>>>,
    docked: bool,
    can_dock: bool,
    focus: FocusHandle,
    _load: Task<()>,
}

impl EventEmitter<Event> for FileView {}

impl Focusable for FileView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Whether `file` reads as a page.
fn is_markdown(file: &Path) -> bool {
    file.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "md" | "markdown" | "mdx"))
}

/// Whether `file` is a web page a browser can show.
fn is_html(file: &Path) -> bool {
    file.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "html" | "htm"))
}

/// Reads `file` and splits it into what the viewer draws. Slow on a big file: run it off the window's thread.
fn read(file: &Path) -> Body {
    match std::fs::metadata(file) {
        Ok(meta) if meta.len() > MAX_SHOWN_BYTES => return Body::TooLarge,
        Ok(_) => {}
        Err(error) => return Body::Failed(error.to_string()),
    }
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(error) => return Body::Failed(error.to_string()),
    };
    if bytes.is_empty() {
        return Body::Empty;
    }
    if bytes[..bytes.len().min(SNIFF)].contains(&0) {
        return Body::Binary;
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return Body::Binary;
    };
    let mut lines: Vec<String> = text.split('\n').map(|line| line.trim_end_matches('\r').replace('\t', "    ")).collect();
    // The newline that ends the last line starts no line of its own.
    if text.ends_with('\n') {
        lines.pop();
    }
    let colors = highlight::text_colors(&file.to_string_lossy(), &lines);
    let page = is_markdown(file).then(|| Arc::new(markdown::parse(&text)));
    Body::Text { lines: Arc::new(lines.into_iter().map(SharedString::from).collect()), colors: Arc::new(colors), page }
}

/// A line's colours as the highlights `StyledText` takes. Text in the plain colour is left out.
fn highlights(spans: &[Span], len: usize) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut out = Vec::new();
    let mut from = 0;
    for span in spans {
        let end = span.end.min(len);
        if end > from && (span.color != highlight::FOREGROUND || span.italic) {
            let style = HighlightStyle {
                color: Some(rgb(highlight::drawn(span.color)).into()),
                font_style: span.italic.then_some(FontStyle::Italic),
                ..Default::default()
            };
            out.push((from..end, style));
        }
        from = end.max(from);
    }
    out
}

impl FileView {
    pub(super) fn new(file: PathBuf, shown: String, line: Option<u32>, editors: Vec<(String, SharedString)>, cx: &mut Context<Self>) -> Self {
        let reading = file.clone();
        let load = cx.spawn(async move |this, cx| {
            let body = cx.background_executor().spawn(async move { read(&reading) }).await;
            let _ = this.update(cx, |this, cx| this.loaded(body, cx));
        });
        Self {
            file,
            line,
            shown,
            body: Body::Loading,
            preview: false,
            rows: ListState::new(0, ListAlignment::Top, px(400.0)),
            editors,
            menu: false,
            menu_bounds: Rc::default(),
            browser_menu: false,
            browser_bounds: Rc::default(),
            docked: true,
            can_dock: true,
            focus: cx.focus_handle(),
            _load: load,
        }
    }

    /// Shows what was read: a Markdown file as its page unless a line was asked for, which only its source has, and
    /// the source scrolled to that line.
    fn loaded(&mut self, body: Body, cx: &mut Context<Self>) {
        self.preview = matches!(&body, Body::Text { page: Some(_), .. }) && self.line.is_none();
        self.body = body;
        self.reset_rows();
        if !self.preview
            && let Some(line) = self.line
        {
            let item_ix = (line as usize).saturating_sub(1 + ABOVE);
            self.rows.scroll_to(ListOffset { item_ix, offset_in_item: px(0.0) });
        }
        cx.notify();
    }

    fn reset_rows(&self) {
        let count = match &self.body {
            Body::Text { page: Some(page), .. } if self.preview => page.len(),
            Body::Text { lines, .. } => lines.len(),
            _ => 0,
        };
        self.rows.reset(count);
    }

    fn set_preview(&mut self, preview: bool, cx: &mut Context<Self>) {
        if self.preview != preview {
            self.preview = preview;
            self.reset_rows();
            cx.notify();
        }
    }

    /// Docked beside its tab, or filling the window, with a button to dock again when the window has room.
    pub(super) fn set_dock(&mut self, docked: bool, can_dock: bool, cx: &mut Context<Self>) {
        if (self.docked, self.can_dock) != (docked, can_dock) {
            self.docked = docked;
            self.can_dock = can_dock;
            cx.notify();
        }
    }

    fn open_in(&mut self, editor: Option<String>, cx: &mut Context<Self>) {
        self.menu = false;
        cx.emit(Event::OpenInEditor(editor));
        cx.notify();
    }

    fn open_in_browser(&mut self, wings: bool, cx: &mut Context<Self>) {
        self.browser_menu = false;
        cx.emit(if wings { Event::OpenInWingsBrowser } else { Event::OpenInDefaultBrowser });
        cx.notify();
    }

    /// What the file shows as, for the tests.
    #[cfg(test)]
    pub(super) fn shows(&self) -> &'static str {
        match &self.body {
            Body::Loading => "loading",
            Body::Empty => "empty",
            Body::TooLarge => "too-large",
            Body::Binary => "binary",
            Body::Failed(_) => "failed",
            Body::Text { .. } if self.preview => "page",
            Body::Text { .. } => "source",
        }
    }

    /// The first line on screen, for the tests.
    #[cfg(test)]
    pub(super) fn top_line(&self) -> usize {
        self.rows.logical_scroll_top().item_ix + 1
    }

    fn header(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (folder, name) = match self.shown.rsplit_once('/') {
            Some((folder, name)) => (format!("{folder}/"), name.to_owned()),
            None => (String::new(), self.shown.clone()),
        };
        let has_page = matches!(&self.body, Body::Text { page: Some(_), .. });
        // Docked, the switch shows only its icons, as the diff viewer's.
        let text = |label| (!self.docked).then_some(label);
        div()
            .flex_none()
            .h(px(44.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .pr(px(8.0 + if self.docked { 0.0 } else { ui::caption::width(window) }))
            .pl(px(if self.docked { SIDE } else { ui::zoom::traffic_lights(window) }))
            .border_b_1()
            .border_color(rgba(ui::HAIRLINE))
            .child(icon(Icon::FileText, 16.0, theme::muted_foreground()))
            .child(
                div()
                    .id("file-path")
                    // A path cut short shows whole on hover.
                    .tooltip(ui::tooltip(self.shown.clone(), None))
                    .ml(px(4.0))
                    .mr(px(8.0))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .whitespace_nowrap()
                    .text_size(px(13.0))
                    .when(!folder.is_empty(), |path| {
                        // The folder gives way before the name.
                        path.child(div().min_w_0().truncate().text_color(rgb(theme::muted_foreground())).child(folder).map(|mut folder| {
                            folder.style().flex_shrink = Some(100.0);
                            folder
                        }))
                    })
                    .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(name))
                    .when_some(self.line, |path, line| {
                        path.child(div().flex_none().text_size(px(12.0)).text_color(rgb(theme::muted_foreground())).child(format!("· line {line}")))
                    }),
            )
            .when(has_page, |bar| {
                bar.child(
                    toggle_group([
                        toggle("file-preview", Icon::FileText, "Preview", text("Preview"), self.preview)
                            .on_click(cx.listener(|this, _, _, cx| this.set_preview(true, cx))),
                        toggle("file-source", Icon::Code, "Source", text("Source"), !self.preview)
                            .on_click(cx.listener(|this, _, _, cx| this.set_preview(false, cx))),
                    ])
                    .mr(px(4.0)),
                )
            })
            .children(self.browser_button(cx))
            .children(self.editor_button(cx))
            .child(div().mx(px(4.0)).h(px(16.0)).w(px(1.0)).bg(rgba(ui::HAIRLINE)))
            .when(self.docked, |bar| {
                bar.child(
                    ui::icon_button("file-expand", Icon::Maximize, "Fill the window", ui::ButtonSize::Sm)
                        .children(ui::spot(|| "file-expand".into()))
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Expand(true)))),
                )
            })
            .when(!self.docked && self.can_dock, |bar| {
                bar.child(
                    ui::icon_button("file-dock", Icon::Minimize, "Dock beside the tab", ui::ButtonSize::Sm)
                        .children(ui::spot(|| "file-dock".into()))
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Expand(false)))),
                )
            })
            .child(
                ui::icon_button("file-close", Icon::X, "Close file", ui::ButtonSize::Sm)
                    .children(ui::spot(|| "file-close".into()))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Close))),
            )
            .into_any_element()
    }

    /// "Open in Wings Browser" joined to an arrow that lists the default browser. None for a file that isn't a web page.
    fn browser_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !is_html(&self.file) {
            return None;
        }
        // Docked, the button shows only its icon, as the switch beside it.
        let label = "Open in Wings Browser";
        let main = ui::button("file-open-in-wings-browser", label, Variant::Outline, false, {
            div().flex().items_center().gap(px(6.0)).child(icon(Icon::Globe, 14.0, theme::foreground())).children((!self.docked).then_some(label))
        })
        .h(px(28.0))
        .text_size(px(12.0))
        .rounded_r(px(0.0))
        .children(ui::spot(|| "file-open-in-wings-browser".into()))
        .on_click(cx.listener(|this, _, _, cx| this.open_in_browser(true, cx)));
        let bounds = self.browser_bounds.clone();
        let arrow = ui::button("file-browsers", "Other browsers", Variant::Outline, false, icon(Icon::ChevronDown, 14.0, theme::muted_foreground()))
            .aria_expanded(self.browser_menu)
            .h(px(28.0))
            .w(px(26.0))
            .px(px(0.0))
            .rounded_l(px(0.0))
            .child(canvas(move |at, _, _| bounds.set(at), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            .children(ui::spot(|| "file-browsers".into()))
            .on_click(cx.listener(|this, _, _, cx| {
                this.browser_menu = !this.browser_menu;
                cx.notify();
            }));
        Some(div().flex_none().flex().gap(px(1.0)).mr(px(4.0)).child(main).child(arrow).into_any_element())
    }

    /// The default browser, under the arrow beside "Open in Wings Browser".
    fn browser_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.browser_menu {
            return None;
        }
        let trigger = self.browser_bounds.get();
        Some(ui::dropdown_menu(
            trigger,
            true,
            ui::menu("file-browsers-menu", "Other browsers")
                .child(
                    ui::menu_item("file-open-in-default-browser", Icon::ExternalLink, "Open in default browser", false, false)
                        .children(ui::spot(|| "file-open-in-default-browser".into()))
                        .on_click(cx.listener(|this, _, _, cx| this.open_in_browser(false, cx))),
                )
                .on_mouse_down_out(cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if !trigger.contains(&event.position) {
                        this.browser_menu = false;
                        cx.notify();
                    }
                })),
        ))
    }

    /// "Open in <editor>" for the chosen editor, joined to an arrow that lists the others. None without an editor.
    fn editor_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, name) = self.editors.first()?;
        let others = self.editors.len() > 1;
        let label = format!("Open in {name}");
        let main = ui::button("file-open-in-editor", label.clone(), Variant::Outline, false, {
            div().flex().items_center().gap(px(6.0)).child(icon(Icon::Code, 14.0, theme::foreground())).child(label)
        })
        .h(px(28.0))
        .text_size(px(12.0))
        .when(others, |button| button.rounded_r(px(0.0)))
        .children(ui::spot(|| "file-open-in-editor".into()))
        .on_click(cx.listener(|this, _, _, cx| this.open_in(None, cx)));
        let bounds = self.menu_bounds.clone();
        let arrow = others.then(|| {
            ui::button("file-editors", "Other editors", Variant::Outline, false, icon(Icon::ChevronDown, 14.0, theme::muted_foreground()))
                .aria_expanded(self.menu)
                .h(px(28.0))
                .w(px(26.0))
                .px(px(0.0))
                .rounded_l(px(0.0))
                .child(canvas(move |at, _, _| bounds.set(at), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
                .children(ui::spot(|| "file-editors".into()))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menu = !this.menu;
                    cx.notify();
                }))
        });
        Some(div().flex_none().flex().gap(px(1.0)).child(main).children(arrow).into_any_element())
    }

    /// The other editors, under the arrow.
    fn menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.menu {
            return None;
        }
        let trigger = self.menu_bounds.get();
        let items: Vec<AnyElement> = self
            .editors
            .iter()
            .skip(1)
            .map(|(id, name)| {
                let editor = id.clone();
                ui::menu_item(SharedString::from(format!("file-open-in-{id}")), Icon::Code, format!("Open in {name}"), false, false)
                    .children(ui::spot({
                        let id = id.clone();
                        move || format!("file-open-in-{id}")
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_in(Some(editor.clone()), cx)))
                    .into_any_element()
            })
            .collect();
        Some(ui::dropdown_menu(
            trigger,
            true,
            ui::menu("file-editors-menu", "Other editors")
                .children(items)
                // A click on the arrow itself toggles it.
                .on_mouse_down_out(cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if !trigger.contains(&event.position) {
                        this.menu = false;
                        cx.notify();
                    }
                })),
        ))
    }

    fn quiet(&self, text: impl Into<SharedString>, tone: u32) -> AnyElement {
        div().p(px(SIDE)).text_size(px(13.0)).text_color(rgb(tone)).child(text.into()).into_any_element()
    }

    fn content(&self) -> AnyElement {
        let muted = theme::muted_foreground();
        let (lines, colors, page) = match &self.body {
            Body::Loading => return self.quiet("Loading…", muted),
            Body::Empty => return self.quiet("This file is empty.", muted),
            Body::TooLarge => return self.quiet("Too large to show here. Open it in your editor.", muted),
            Body::Binary => return self.quiet("This file isn't text. Open it in your editor.", muted),
            Body::Failed(error) => return self.quiet(format!("Couldn't read the file: {error}"), theme::danger()),
            Body::Text { lines, colors, page } => (lines.clone(), colors.clone(), page.clone().filter(|_| self.preview)),
        };
        let last = self.rows.item_count().saturating_sub(1);
        // Rows are drawn as they scroll into view, so a long file costs what is on screen.
        if let Some(page) = page {
            let id = format!("{:x}", self.file.to_string_lossy().bytes().fold(0u64, |hash, byte| hash.wrapping_mul(31).wrapping_add(u64::from(byte))));
            return list(self.rows.clone(), move |index, _, _| {
                div()
                    .px(px(SIDE + 6.0))
                    .pb(px(8.0))
                    .when(index == 0, |row| row.pt(px(SIDE + 4.0)))
                    .when(index == last, |row| row.pb(px(SIDE + 8.0)))
                    .child(markdown::render(&format!("file-view-{id}-{index}"), &page[index..=index]))
                    .into_any_element()
            })
            .size_full()
            .into_any_element();
        }
        let marked = self.line.map(|line| line as usize);
        let digits = lines.len().max(1).to_string().len().max(2) as f32;
        let gutter = px(digits * 7.5 + 22.0);
        list(self.rows.clone(), move |index, _, _| {
            let number = index + 1;
            let here = marked == Some(number);
            let line = lines[index].clone();
            let styles = colors.get(index).map_or_else(Vec::new, |spans| highlights(spans, line.len()));
            div()
                .w_full()
                .flex()
                .font_family(MONO)
                .text_size(px(12.0))
                .line_height(px(20.0))
                .when(index == 0, |row| row.mt(px(8.0)))
                .when(index == last, |row| row.mb(px(SIDE)))
                .when(here, |row| row.bg(rgba(theme::working() << 8 | 0x1f)))
                .child(
                    div()
                        .w(gutter)
                        .flex_none()
                        .text_right()
                        .pr(px(14.0))
                        .border_l_2()
                        .border_color(rgba(if here { theme::working() << 8 | 0xff } else { 0 }))
                        .text_color(rgb(if here { theme::working() } else { theme::muted_foreground() }))
                        .child(number.to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .pr(px(SIDE))
                        .text_color(rgb(highlight::foreground()))
                        // An empty line keeps its height.
                        .child(if line.is_empty() { StyledText::new(" ") } else { StyledText::new(line).with_highlights(styles) }),
                )
                .into_any_element()
        })
        .size_full()
        .into_any_element()
    }
}

impl Render for FileView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.file.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        div()
            .id("file-view")
            .size_full()
            .flex()
            .flex_col()
            .when(!self.docked, |view| view.bg(rgb(theme::background())))
            .text_color(rgb(theme::foreground()))
            .font_family(SANS)
            .text_size(px(13.0))
            // Only filling the window is it a dialog; in the dock it's a part of the window beside the tab.
            .role(if self.docked { Role::Region } else { Role::Dialog })
            .aria_label(SharedString::from(name))
            .track_focus(&self.focus)
            // The menu closes first; else the viewer does.
            .on_escape(cx.listener(|this, _: &KeyDownEvent, _, cx| {
                if this.menu || this.browser_menu {
                    this.menu = false;
                    this.browser_menu = false;
                    cx.notify();
                } else {
                    cx.emit(Event::Close);
                }
            }))
            .child(self.header(window, cx))
            .child(div().flex_1().min_h_0().child(self.content()))
            .children(self.menu(cx))
            .children(self.browser_menu(cx))
    }
}

impl Workspace {
    /// Shows `file` in the dock beside the tab on screen, in place of a diff or another file there, at `line`. It fills
    /// the window when there's no room beside the tab.
    pub(super) fn show_file_view(&mut self, file: PathBuf, line: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        window.activate_window();
        self.plugin_ui.diff = None;
        let can_dock = self.dock_beside_tab(window.viewport_size().width);
        let shown = self.project_path(&file);
        let chosen = self.default_editor().map(|editor| editor.id.clone());
        let editors: Vec<(String, SharedString)> = self
            .editors
            .iter()
            .filter(|editor| Some(&editor.id) == chosen.as_ref())
            .chain(self.editors.iter().filter(|editor| Some(&editor.id) != chosen.as_ref()))
            .map(|editor| (editor.id.clone(), SharedString::from(editor.name.clone())))
            .collect();
        let view = cx.new(|cx| {
            let mut view = FileView::new(file, shown, line, editors, cx);
            view.set_dock(can_dock, can_dock, cx);
            view
        });
        let events = cx.subscribe_in(&view, window, |this, view, event, window, cx| match event {
            Event::Close => this.close_diff_view(window, cx),
            Event::Expand(expanded) => this.expand_diff(*expanded, window, cx),
            Event::OpenInEditor(editor) => {
                let (file, line) = {
                    let view = view.read(cx);
                    (view.file.clone(), view.line)
                };
                this.open_file_in_editor(file, line, editor.as_deref(), cx);
            }
            Event::OpenInWingsBrowser => {
                let file = view.read(cx).file.clone();
                this.open_file_in_wings_browser(&file, window, cx);
            }
            Event::OpenInDefaultBrowser => {
                let file = view.read(cx).file.clone();
                if let Err(error) = this.plugin_env.open_local_file(&file, false) {
                    this.show_notice("Couldn't open it in the default browser".into(), error, cx);
                }
            }
        });
        // Docked, the keys stay with the tab, as a docked diff's do.
        if !can_dock {
            view.focus_handle(cx).focus(window, cx);
        }
        self.plugin_ui.file = Some((view, events));
        cx.notify_workspace();
    }

    /// Serves `file` to a tab, as an agent's Browser call does, and opens the Browser's tab on it. A notice says why when
    /// the file is outside the project and the temporary folders, or the Browser isn't running.
    fn open_file_in_wings_browser(&mut self, file: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let served = match crate::web::serve::serve(&self.config.project, &file.to_string_lossy()) {
            Ok(served) => served,
            Err(error) => return self.show_notice("Couldn't open it in Wings Browser".into(), error, cx),
        };
        if !self.open_plugin_view("browser", "browser", Some(serde_json::json!({ "url": served.url })), window, cx) {
            self.show_notice("Couldn't open it in Wings Browser".into(), "The Browser plugin isn't installed or isn't running.".into(), cx);
        }
    }

    /// `file` as the header shows it: from the project's folder when it is inside it, else from the home folder.
    fn project_path(&self, file: &Path) -> String {
        let project = &self.config.project;
        let inside = file.strip_prefix(project).ok().or_else(|| file.strip_prefix(project.canonicalize().ok()?).ok());
        match inside {
            Some(inside) => inside.to_string_lossy().into_owned(),
            None => super::panes::tildify(&file.to_string_lossy()),
        }
    }
}

/// For the screenshots: a file shown as a page's `showFile` shows it.
#[cfg(feature = "test-support")]
impl Workspace {
    pub fn shot_show_file(&mut self, file: PathBuf, line: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        self.show_file_view(file, line, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use std::{path::Path, sync::Arc};

    use gpui::{TestApp, TestAppWindow};

    use super::*;
    use crate::{
        installed::fixture::Data,
        page::plugin::Env,
        workspace::plugin_tests::{FakeSystem, open_plugins},
    };

    /// Shows `file` at `line` as a page's `showFile` does, and waits for the viewer to hold what it read.
    fn show(app: &TestApp, window: &mut TestAppWindow<Workspace>, file: &Path, line: Option<u32>) -> gpui::Entity<FileView> {
        window.read(|w, _| w.plugin_env.show_file(file, line).unwrap());
        for _ in 0..500 {
            app.run_until_parked();
            window.draw();
            if let Some(view) = window.read(|w, cx| w.plugin_ui.file.as_ref().map(|(view, _)| view.clone()).filter(|view| view.read(cx).shows() != "loading")) {
                return view;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the viewer never showed {}", file.display());
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let folder = std::env::temp_dir().join(format!("wings-file-view-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn a_file_shows_in_the_dock_at_the_line_it_was_asked_at() {
        let data = Data::temp();
        let (app, mut window) = open_plugins(&data, &Arc::new(FakeSystem::default()), |_| {});
        let file = folder("code").join("total.ts");
        let text: String = (1..=200).map(|n| format!("const line{n} = {n};\n")).collect();
        std::fs::write(&file, text).unwrap();
        let view = show(&app, &mut window, &file, Some(120));
        window.read(|w, cx| {
            let view = view.read(cx);
            assert_eq!((view.shows(), view.top_line()), ("source", 115));
            assert!(w.diff_shown().is_some(), "the dock shows it");
        });
    }

    #[test]
    fn markdown_shows_as_a_page_and_asked_at_a_line_as_its_source() {
        let data = Data::temp();
        let (app, mut window) = open_plugins(&data, &Arc::new(FakeSystem::default()), |_| {});
        let file = folder("markdown").join("notes.md");
        std::fs::write(&file, "# Notes\n\nA line.\n\n## More\n\n- one\n- two\n").unwrap();
        let page = show(&app, &mut window, &file, None);
        assert_eq!(window.read(|_, cx| page.read(cx).shows()), "page");
        let source = show(&app, &mut window, &file, Some(5));
        assert_eq!(window.read(|_, cx| source.read(cx).shows()), "source");
    }

    #[test]
    fn an_html_file_opens_in_the_default_browser_from_the_header_and_other_files_have_no_such_action() {
        let data = Data::temp();
        let system = Arc::new(FakeSystem::default());
        let (app, mut window) = open_plugins(&data, &system, |_| {});
        let dir = folder("html");
        let page = dir.join("report.html");
        std::fs::write(&page, "<p>hi</p>\n").unwrap();
        let other = dir.join("notes.txt");
        std::fs::write(&other, "hi\n").unwrap();

        let view = show(&app, &mut window, &other, None);
        window.read(|_, cx| assert!(!is_html(&view.read(cx).file)));
        assert!(!is_html(&other) && is_html(&page) && is_html(Path::new("A.HTM")));

        let view = show(&app, &mut window, &page, None);
        window.update(|_, _, cx| view.update(cx, |view, cx| view.open_in_browser(false, cx)));
        app.run_until_parked();
        assert_eq!(*system.local.lock().unwrap(), vec![(page, false)]);
    }

    #[test]
    fn a_file_that_is_not_text_says_so() {
        let data = Data::temp();
        let (app, mut window) = open_plugins(&data, &Arc::new(FakeSystem::default()), |_| {});
        let file = folder("binary").join("logo.png");
        std::fs::write(&file, [0x89, b'P', b'N', b'G', 0, 0, 0, 13]).unwrap();
        let view = show(&app, &mut window, &file, None);
        assert_eq!(window.read(|_, cx| view.read(cx).shows()), "binary");
    }
}
