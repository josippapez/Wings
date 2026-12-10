//! A shade over the top or the foot of a scrolling list while rows run on past it, so a list cut at its height reads as
//! continuing.

use gpui::{Div, ScrollHandle, Styled, canvas, div, linear_color_stop, linear_gradient, prelude::*, px, rgba};

/// The height of a shade, and how far from an end a list still counts as being at it.
const EDGE: f32 = 28.0;
const SLACK: f32 = 1.0;

/// Whether rows run on above and below, by where the list was last laid out.
fn runs_on(handle: &ScrollHandle) -> [bool; 2] {
    let (offset, max) = (handle.offset(), handle.max_offset());
    [offset.y < px(-SLACK), max.y > px(0.0) && offset.y > -max.y + px(SLACK)]
}

/// `list`, a scroll container that tracks `handle`, with a shade over each end that has more beyond it. `ground` is the
/// colour (RGBA) the list sits on, so rows fade into it. The result is `relative` and as big as the list: give it the
/// layout (flex, height) that the list had, and `list` the fill of it. Spots `<name>-fade-top` and `<name>-fade-bottom`
/// mark the shades for tests.
///
/// A wheel step needs no draw of its own for the shades: the scroll already redraws the view, which reads the new offset.
/// A list drawn for the first time has not been laid out when its shades are chosen, so a draw that finds the layout says
/// otherwise than what it drew asks for one more draw of its view, once: the second finds them agreeing.
pub(crate) fn scroll_fade(list: impl IntoElement, handle: &ScrollHandle, ground: u32, name: &str) -> Div {
    let drawn = runs_on(handle);
    let handle = handle.clone();
    let settled = canvas(
        |_, _, _| (),
        move |_, _, window, cx| {
            if runs_on(&handle) != drawn {
                cx.notify(window.current_view());
            }
        },
    )
    .absolute()
    .size_0();
    div()
        .relative()
        .child(list)
        .children(edge(true, drawn[0], ground, name))
        .children(edge(false, drawn[1], ground, name))
        .child(settled)
}

fn edge(top: bool, more: bool, ground: u32, name: &str) -> Option<Div> {
    more.then(|| {
        let shade = linear_gradient(
            if top { 180.0 } else { 0.0 },
            linear_color_stop(rgba(ground), 0.0),
            linear_color_stop(rgba(ground & !0xff), 1.0),
        );
        // No id and no handlers, so a click on the row under the shade still reaches the row.
        let edge = div().absolute().left_0().right_0().h(px(EDGE)).bg(shade);
        let spot = |side: &str| super::spot(move || format!("{name}-fade-{side}"));
        if top { edge.top_0().children(spot("top")) } else { edge.bottom_0().children(spot("bottom")) }
    })
}
