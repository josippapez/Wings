//! A shade over the top or the foot of a scrolling list while rows run on past it, so a list cut at its height reads as
//! continuing.

use gpui::{Div, ScrollHandle, Styled, div, linear_color_stop, linear_gradient, prelude::*, px, rgba};

/// The height of a shade, and how far from an end a list still counts as being at it.
const EDGE: f32 = 28.0;
const SLACK: f32 = 1.0;

/// `list`, a scroll container that tracks `handle`, with a shade over each end that has more beyond it. `ground` is the
/// colour (RGBA) the list sits on, so rows fade into it. The result is `relative` and as big as the list: give it the
/// layout (flex, height) that the list had, and `list` the fill of it. Spots `<name>-fade-top` and `<name>-fade-bottom`
/// mark the shades for tests.
///
/// The handle holds where the list was last laid out, so a draw reads it and a wheel step needs no draw of its own for it:
/// the scroll already redraws the list's view, which reads the new offset. A list not laid out yet shows no shade.
pub(crate) fn scroll_fade(list: impl IntoElement, handle: &ScrollHandle, ground: u32, name: &str) -> Div {
    let (offset, max) = (handle.offset(), handle.max_offset());
    div()
        .relative()
        .child(list)
        .children(edge(true, offset.y < px(-SLACK), ground, name))
        .children(edge(false, offset.y > -max.y + px(SLACK) && max.y > px(0.0), ground, name))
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
