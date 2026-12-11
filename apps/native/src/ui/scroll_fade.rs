//! A shade over the top or the foot of a scrolling list while rows run on past it, so a list cut at its height reads as
//! continuing.

use gpui::{Bounds, Div, Pixels, ScrollHandle, Styled, canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::*, px, rgba, size};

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
/// The shades are chosen once the list is laid out and scrolled for this frame, so a list scrolled to a row as it is
/// drawn (`ScrollHandle::scroll_to_item`) is shaded where it ends up. Chosen before, they asked for another draw on
/// every frame of a list that keeps going back to a row: 40% of a core at rest.
pub(crate) fn scroll_fade(list: impl IntoElement, handle: &ScrollHandle, ground: u32, name: &str) -> Div {
    let handle = handle.clone();
    #[cfg(feature = "test-support")]
    let name = name.to_string();
    #[cfg(not(feature = "test-support"))]
    let _ = name;
    let shades = canvas(
        move |bounds, _, _| {
            let more = runs_on(&handle);
            let edges = [edge(bounds, true), edge(bounds, false)];
            #[cfg(feature = "test-support")]
            for (side, (shown, at)) in ["top", "bottom"].into_iter().zip(more.into_iter().zip(edges)) {
                if shown {
                    super::SPOTS.with_borrow_mut(|spots| spots.insert(format!("{name}-fade-{side}"), at));
                }
            }
            (more, edges)
        },
        move |_, (more, edges), window, _| {
            for (top, (shown, at)) in [true, false].into_iter().zip(more.into_iter().zip(edges)) {
                if shown {
                    window.paint_quad(fill(at, shade(top, ground)));
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    div().relative().child(list).child(shades)
}

/// Where the shade over the top or the foot of `list` goes.
fn edge(list: Bounds<Pixels>, top: bool) -> Bounds<Pixels> {
    let y = if top { list.top() } else { list.bottom() - px(EDGE) };
    Bounds::new(point(list.left(), y), size(list.size.width, px(EDGE)))
}

/// `ground` at the edge, fading to nothing towards the middle.
fn shade(top: bool, ground: u32) -> gpui::Background {
    linear_gradient(
        if top { 180.0 } else { 0.0 },
        linear_color_stop(rgba(ground), 0.0),
        linear_color_stop(rgba(ground & !0xff), 1.0),
    )
}
