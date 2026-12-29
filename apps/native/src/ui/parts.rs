//! The small parts plugin pages are made of (`wings-plugin-ui`'s `Card`, `Heading`, `List`, `Dot`, `Gauge` and
//! `Disclosure`), drawn as `packages/plugin-ui/plugin-ui.css` draws them. They have no shadcn twin in the app, so they
//! sit apart from the kit's settings controls.

use gpui::{
    AnyElement, Div, ElementId, FontWeight, IntoElement, Role, SharedString, Stateful, div,
    prelude::*, px, rgb, };
use crate::theme::rgba;

use super::HAIRLINE;
use crate::theme;

/// `--wings-surface`, under a card.
const SURFACE: u32 = 0xffffff0a;
/// `--wings-hairline-strong` as it sits under a bar's fill, in either theme: white's tint was lost on a light ground.
fn track() -> u32 {
    theme::hairline_strong()
}

/// `.w-card`: a rounded box with a hairline edge around related content, 10px apart.
pub fn plain_card(content: impl IntoIterator<Item = AnyElement>) -> Div {
    let (opens, closes) = super::cutoff::card();
    div()
        .children(opens)
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(theme::RADIUS))
        .border_1()
        .border_color(rgba(HAIRLINE))
        .bg(rgba(SURFACE))
        .children(content)
        .children(closes)
}

/// `.w-board-column` and `.w-board-cell`: a box on the surface colour with a hairline edge, 8px in.
pub fn board_box() -> Div {
    div()
        .p(px(8.0))
        .rounded(px(theme::RADIUS))
        .border_1()
        .border_color(rgba(HAIRLINE))
        .bg(rgba(SURFACE))
}

/// `.w-heading`: a section's name in small muted type, a little further from what's above than other rows are.
pub fn heading(content: impl IntoElement) -> Div {
    div()
        .mt(px(6.0))
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme::palette().muted_foreground))
        .child(content)
}

/// `.w-list`: rows one under the other, in 12px type.
pub fn list(rows: impl IntoIterator<Item = AnyElement>) -> Div {
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .text_size(px(12.0))
        .children(rows)
}

/// `.w-list-item`: a row that lights up under the pointer, its parts side by side.
pub fn list_item(
    id: impl Into<ElementId>,
    parts: impl IntoIterator<Item = AnyElement>,
) -> Stateful<Div> {
    div()
        .id(id)
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(6.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .hover(|style| crate::ui::material::hovered(style))
        .children(parts)
}

/// `.w-dot`: a 6px status dot in `color`.
pub fn dot(color: u32) -> Div {
    div()
        .size(px(6.0))
        .flex_none()
        .rounded_full()
        .bg(rgb(color))
}

/// A gauge's number in whole percents, as "<1%" for a share too small to round to one.
pub(crate) fn percent_text(percent: f64) -> String {
    if percent > 0.0 && percent < 0.5 { "<1%".to_owned() } else { format!("{}%", percent.round()) }
}

/// `.w-gauge`: a label, with a `badge` right after it when there is one, and its percentage over a 4px bar filled to
/// `percent` (0 to 100) in `color`, in `parts` lines, and a note under them when there is one. With no `percent` yet, a light sweeps the
/// empty bar; `motion` (`gauge::track`) grows the bar to the number when it comes, `key` naming the gauge in its window, in
/// the window's layer when `in_layer`.
pub fn gauge(
    id: impl Into<ElementId>,
    key: SharedString,
    label: impl Into<SharedString>,
    percent: Option<f64>,
    motion: super::gauge::Motion,
    in_layer: bool,
    color: u32,
    parts: u32,
    badge: Option<AnyElement>,
    note: Option<AnyElement>,
) -> Stateful<Div> {
    let label = label.into();
    let loading = percent.is_none();
    let number: SharedString = percent.map(percent_text).unwrap_or_default().into();
    div()
        .id(id)
        .role(Role::Meter)
        .aria_label(label.clone())
        .aria_min_numeric_value(0.0)
        .aria_max_numeric_value(100.0)
        .when_some(percent, |gauge, percent| gauge.aria_numeric_value(percent))
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .text_size(px(12.0))
        .child(
            div()
                .flex()
                .gap(px(8.0))
                .child(match badge {
                    Some(badge) => div().flex_1().min_w_0().flex().items_center().gap(px(6.0)).child(div().min_w_0().child(label)).child(div().flex_none().child(badge)),
                    None => div().flex_1().min_w_0().child(label),
                })
                .child(
                    // The number fades in as it arrives, in the window's layer (`ui::gauge`), never the page.
                    div()
                        .flex_none()
                        .relative()
                        .font_weight(FontWeight::MEDIUM)
                        .child(div().invisible().child(if loading { "100%".into() } else { number.clone() }))
                        .when(!loading, |box_| box_.child(div().absolute().top_0().left_0().size_full().child(super::gauge::number(&key, motion, number, in_layer)))),
                ),
        )
        .child(div().h(px(4.0)).child(super::gauge::bar(&key, motion, color, track(), parts, in_layer)))
        .when_some(note, |gauge, note| {
            // While the number loads, what the note will say is a grey line its size, so nothing moves when it comes.
            let note = if loading {
                div().relative().child(div().invisible().child(note)).child(div().absolute().top(px(3.0)).bottom(px(3.0)).left_0().w(px(64.0)).rounded(px(3.0)).bg(rgba(track())))
            } else {
                div().text_color(rgb(theme::palette().muted_foreground)).child(note)
            };
            gauge.child(note)
        })
}

/// `.w-disclosure-trigger`: the line that opens a disclosure, a chevron and its summary in muted type that lights up
/// under the pointer. The chevron turns down while it's open. Add the click handler to the result.
pub fn disclosure_trigger(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    open: bool,
    summary: impl IntoElement,
) -> Stateful<Div> {
    let id = id.into();
    div()
        .id(id.clone())
        .role(Role::Button)
        .aria_label(label)
        .aria_expanded(open)
        .flex()
        // The chevron is on the summary's first line: a summary that wraps had it between its lines.
        .items_start()
        .gap(px(4.0))
        .px(px(6.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .text_size(px(12.0))
        .text_color(rgb(theme::palette().muted_foreground))
        .hover(|style| style.text_color(rgb(theme::palette().foreground)))
        .focusable()
        .tab_stop(true)
        .focus_visible(|style| crate::ui::material::hovered(style))
        .child(
            div().flex_none().h(px(12.0 * 1.45)).flex().items_center().child(crate::icons::disclosure(
                id,
                open,
                12.0,
                theme::palette().muted_foreground,
            )),
        )
        .child(summary)
}

#[cfg(test)]
mod percent_tests {
    #[test]
    fn a_gauge_shows_its_percent_rounded() {
        let shown: Vec<String> = [28.407565, 0.6268, 0.24, 0.0, 77.0, 99.6].into_iter().map(super::percent_text).collect();
        assert_eq!(shown, ["28%", "1%", "<1%", "0%", "77%", "100%"]);
    }
}
