//! What plugins draw in the window: badges in pane headers, the status strip under a pane's terminal, their sidebar pages
//! in a panel on the right, and the notifications the system couldn't show. These follow the desktop's
//! `pane-badge.tsx`, `pane-status.tsx` and `right-sidebar.tsx`.

use std::rc::Rc;

use crate::theme::rgba;
use gpui::{AnyElement, Context, Entity, FontWeight, IntoElement, Render, Window, div, prelude::*, px, rgb};

use crate::{
    icons::plugin_glyph,
    installed::Installed,
    page::{
        PageView,
        plugin::ui::{Row, Tone},
    },
    theme,
    ui::{self, HAIRLINE, motion},
};

use super::Workspace;

mod bar;
mod file_page;
mod pane_badges;
mod popover;
mod right_panel;

pub(super) use file_page::{FILE_PREFIX, FilePage, OWNER, file_of};
pub(super) use pane_badges::BadgeCard;
pub(super) use popover::HoverPopover;
pub(super) use right_panel::RightSlide;

/// The desktop's `--popover`, the card's colour.
fn card() -> u32 {
    if theme::is_light() { theme::dialog() } else { 0x201d23 }
}
/// A pane's status strip: fixed, so an update never changes the terminal's rows. Only the strip appearing or going away
/// does (`STATUS_STRIP_HEIGHT`).
pub(super) const STRIP_HEIGHT: f32 = 22.0;

/// The pill, text, ring and dot colours of a tone: the desktop's `toneClass`.
pub(super) struct Palette {
    pill: u32,
    pub(super) text: u32,
    ring: u32,
    dot: u32,
}

pub(super) fn palette(tone: Tone) -> Palette {
    let (pill, text, ring, dot) = match tone {
        Tone::Neutral => (0xffffff0f, theme::muted_foreground(), 0xffffff1a, theme::idle()),
        Tone::Info => (0x7aa7f21f, 0x9cc0ff, 0x7aa7f240, 0x7aa7f2),
        Tone::Success => (0x7dd3a71f, theme::done(), 0x7dd3a740, theme::done()),
        Tone::Warning => (0xe9b65f1f, theme::working(), 0xe9b65f40, theme::working()),
        Tone::Danger => (0xf2786a1f, theme::blocked(), 0xf2786a4d, theme::blocked()),
        Tone::Merged => (0xb392f024, 0xc9b2f7, 0xb392f04d, 0xb392f0),
    };
    Palette {
        pill,
        text,
        ring,
        dot,
    }
}

/// The icon of `installed`'s sidebar `sidebar`, as the desktop's `PluginGlyph`: the one its manifest names, else the
/// plugin's own SVG.
pub(super) fn sidebar_glyph(installed: &Installed, sidebar: &str, size: f32) -> AnyElement {
    let named = installed
        .plugin
        .manifest
        .contributes
        .sidebars
        .iter()
        .find(|declared| declared.id == sidebar)
        .map_or("", |declared| declared.icon.as_str());
    plugin_glyph(
        named,
        installed.plugin.icon_svg.as_deref(),
        size,
        theme::muted_foreground(),
    )
}


/// Label and value pairs, a column each: a badge card's rows, and the card a status strip shows on hover.
fn rows_grid(rows: &[Row], tinted: bool) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .when(tinted, |grid| {
            grid.p(px(10.0)).rounded(px(8.0)).bg(rgba(0xffffff08))
        })
        .children(rows.iter().map(|row| {
            let colors = row.tone.map(palette);
            div()
                .flex()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_none()
                        .text_color(rgb(theme::muted_foreground()))
                        .child(row.label.clone()),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .children(colors.as_ref().map(|colors| {
                            div()
                                .size(px(6.0))
                                .flex_none()
                                .rounded_full()
                                .bg(rgb(colors.dot))
                        }))
                        .text_color(rgb(colors.as_ref().map_or(theme::foreground(), |c| c.text)))
                        .child(div().truncate().child(row.value.clone())),
                )
        }))
        .into_any_element()
}



/// The dot before a sidebar's label: green with no tone, amber or red when the plugin needs attention (the desktop's
/// `ToneDot`).
/// A plugin button's title after its icon, as the redesign's `.btn` draws it.
fn title_text(title: &str) -> AnyElement {
    div().text_size(px(12.5)).whitespace_nowrap().child(title.to_owned()).into_any_element()
}

fn titled(glyph: AnyElement, title: &str) -> AnyElement {
    div().flex().items_center().gap(px(6.0)).child(glyph).child(title_text(title)).into_any_element()
}

/// A bar button that grows to its title: 26 tall with 10 points at each side, its text a step under the foreground.
fn button_with_title(button: gpui::Stateful<gpui::Div>, on: bool) -> gpui::Stateful<gpui::Div> {
    button
        .w_auto()
        .h(px(26.0))
        .px(px(10.0))
        .rounded(px(6.0))
        .when(!on, |button| button.text_color(rgb(theme::secondary_foreground())))
}

/// The label a plugin set when it is a count: digits only.
pub(super) fn count_of(text: &str) -> Option<&str> {
    let text = text.trim();
    (!text.is_empty() && text.chars().all(|c| c.is_ascii_digit())).then_some(text)
}

/// The redesign's `.badge`: 11 point semibold digits in an 18 tall pill tinted with the accent.
fn count_badge(count: &str) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .min_w(px(18.0))
        .h(px(18.0))
        .px(px(5.0))
        .rounded(px(9.0))
        .bg(rgba(theme::info() << 8 | 0x24))
        .text_color(rgb(theme::info()))
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(count.to_owned())
        .into_any_element()
}

pub(super) fn tone_dot(tone: Option<Tone>) -> u32 {
    match tone {
        Some(Tone::Warning) => theme::working(),
        Some(Tone::Danger) => theme::blocked(),
        _ => theme::done(),
    }
}

/// What a sidebar's button shows when you point at it while its plugin set a label with rows: the title over them.
#[derive(Clone)]
struct LabelTip {
    title: String,
    rows: Vec<(String, String)>,
}

impl Render for LabelTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (title, rows) = (self.title.clone(), self.rows.clone());
        ui::tip(
            motion::TOOLTIP_IN,
            Rc::new(move || {
                // The desktop's `<dl>` in the tooltip: labels at 60%, values cut to the width.
                let grid = rows.iter().map(|(label, value)| {
                    div()
                        .flex()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex_none()
                                .text_color(rgba(theme::background() << 8 | 0x99))
                                .child(label.clone()),
                        )
                        .child(div().min_w_0().truncate().child(value.clone()))
                });
                div()
                    .max_w(px(320.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .rounded(px(6.0))
                    .bg(rgb(theme::foreground()))
                    .text_size(px(12.0))
                    .text_color(rgb(theme::background()))
                    .child(div().font_weight(FontWeight::MEDIUM).child(title.clone()))
                    .child(div().flex().flex_col().gap(px(2.0)).children(grid))
            }),
        )
    }
}

/// The card a status strip shows when you point at it.
struct RowsTip(Vec<Row>);

impl Render for RowsTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let rows = self.0.clone();
        // The desktop's `HoverCard`: in and out over `duration-100`, as tooltips move.
        ui::tip(
            motion::POPUP_IN,
            Rc::new(move || {
                div()
                    .w(px(288.0))
                    .p(px(12.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(rgba(HAIRLINE))
                    .bg(rgb(card()))
                    .text_size(px(12.0))
                    .text_color(rgb(theme::foreground()))
                    .child(rows_grid(&rows, false))
            }),
        )
    }
}

/// For the screenshots: a plugin's sidebar and popover shown, and their pages.
#[cfg(feature = "test-support")]
impl Workspace {
    /// How many times the file pages and their rows were drawn since the last call.
    pub fn shot_file_draws() -> (usize, usize) {
        file_page::drawn_since_last()
    }

    /// A local file in the right panel: its Markdown source, or `None` for the too-large note.
    pub fn shot_file(&mut self, file: std::path::PathBuf, markdown: Option<String>, cx: &mut Context<Self>) {
        let view = markdown.map_or(crate::page::plugin::LocalFileView::TooLarge, crate::page::plugin::LocalFileView::Markdown);
        self.show_local_file(file, view, cx);
    }

    pub fn shot_sidebar(&mut self, plugin: &str, sidebar: &str, cx: &mut Context<Self>) {
        self.show_sidebar(plugin, sidebar, cx);
    }

    /// Pins a plugin button to the project bar, as "Keep in bar" does.
    pub fn shot_pin(&mut self, key: &str, cx: &mut Context<Self>) {
        self.toggle_pin(key, cx);
    }

    /// Adds the plugin's sidebar as a split below the open ones, as a Cmd+click on its button does.
    pub fn shot_split_sidebar(&mut self, plugin: &str, sidebar: &str, cx: &mut Context<Self>) {
        self.split_sidebar(plugin, sidebar, cx);
    }


    pub fn shot_popover(&mut self, plugin: &str, sidebar: &str, cx: &mut Context<Self>) {
        self.right.clear();
        self.sync_plugin_visibility(cx);
        self.show_popover((plugin.to_owned(), sidebar.to_owned()), cx);
    }

    /// The page of the plugin tab on screen.
    pub fn tab_page(&self) -> Option<Entity<PageView>> {
        let super::Active::Plugin(id) = self.shown.active else {
            return None;
        };
        self.shown.plugin_tabs.iter().find(|tab| tab.id == id).map(|tab| tab.page.clone())
    }

    pub fn sidebar_page(&self, plugin: &str, sidebar: &str) -> Option<Entity<PageView>> {
        self.sidebar_pages
            .get(&(plugin.to_owned(), sidebar.to_owned()))
            .cloned()
    }

    /// A running plugin's host, to call its tools as Claude does.
    pub fn plugin_host(&self, plugin: &str) -> Option<std::sync::Arc<crate::page::plugin::PluginHost>> {
        self.plugins
            .iter()
            .find(|installed| installed.id == plugin)
            .map(|installed| installed.host.clone())
    }

    pub fn popover_page(&self, plugin: &str, sidebar: &str) -> Option<Entity<PageView>> {
        let key = (plugin.to_owned(), sidebar.to_owned());
        self.plugin_ui
            .popover
            .pages
            .get(&key)
            .map(|(page, _)| page.clone())
    }
}

