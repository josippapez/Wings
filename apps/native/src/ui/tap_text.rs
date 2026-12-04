//! A text whose ranges click on a trackpad's tap too. GPUI's `InteractiveText::on_click` starts listening for the release
//! only in the frame drawn after the press, and a tap sends both at once, so a tap on a link opened nothing. A div's
//! click listens for both in every frame.

use std::ops::Range;

use gpui::{App, ClickEvent, Div, ElementId, InteractiveText, Stateful, TextLayout, Window, div, prelude::*};

/// `text` in a box whose click calls `on_click` with the index of the range in `ranges` that both the press and the
/// release were on, as `InteractiveText::on_click` would. `layout` is the layout of `text`'s `StyledText`. `text` keeps
/// a click that does nothing, for the pointing hand over the ranges.
pub fn tap_text(
    id: impl Into<ElementId>,
    text: InteractiveText,
    layout: TextLayout,
    ranges: Vec<Range<usize>>,
    on_click: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div().id(id).child(text.on_click(ranges.clone(), |_, _, _| {})).on_click(move |event, window, cx| {
        let ClickEvent::Mouse(click) = event else {
            return;
        };
        let (Ok(down), Ok(up)) = (layout.index_for_position(click.down.position), layout.index_for_position(click.up.position)) else {
            return;
        };
        if let Some(index) = ranges.iter().position(|range| range.contains(&down) && range.contains(&up)) {
            on_click(index, window, cx);
        }
    })
}
