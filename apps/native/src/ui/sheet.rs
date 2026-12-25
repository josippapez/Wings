//! The desktop's `Sheet` from the right, as Past sessions draws it and a plugin page's `Sheet` does: a panel the height
//! of what it covers over a dimmed backdrop, its heading and controls over a hairline, and what it lists under that.

use gpui::{
    AnyElement, BoxShadow, Div, ElementId, FocusHandle, FontWeight, IntoElement, MouseButton,
    Role, SharedString, Stateful, Toggled, div, hsla, point, prelude::*, px, relative, rgb, rgba,
};

use super::{HAIRLINE, dialog};
use crate::{
    icons::{Icon, icon},
    theme,
};

/// The sheet's width: the desktop's `data-[side=right]:w-[480px]`.
pub const SHEET_WIDTH: f32 = 480.0;
/// The room `search_box` leaves its field in a sheet's header: the sheet less its padding, the box's own and its icons.
pub const SHEET_SEARCH_WIDTH: f32 = 388.0;
/// Behind a searched word where it is found, as Past sessions marks it.
pub fn search_mark() -> u32 {
    theme::working() << 8 | 0x40
}

/// The sheet's backdrop, over what `id`'s sheet covers, and its panel against the right edge, as `dialog` makes them:
/// add the close handlers to the backdrop, and the header and the list to the panel.
pub fn sheet(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    focus: &FocusHandle,
) -> (Stateful<Div>, Stateful<Div>) {
    let (backdrop, panel) = dialog(id, label, focus, SHEET_WIDTH, 0.0);
    let panel = panel
        .h_full()
        .max_h(relative(1.0))
        .max_w(relative(0.92))
        .rounded_l(px(14.0))
        .border_0()
        .border_l_1()
        .border_color(rgba(theme::hairline_strong()))
        .shadow(vec![BoxShadow {
            color: hsla(0.0, 0.0, 0.0, 0.5),
            offset: point(px(0.0), px(24.0)),
            blur_radius: px(64.0),
            spread_radius: px(0.0),
            inset: false,
        }])
        .flex_col()
        // Opaque: the popover colour is 95% opaque, and the terminal's text showed through behind the search and filters.
        .bg(rgba(theme::palette().popover | 0xff));
    // `dialog`'s backdrop keeps 32 points off the window's top and foot so a panel doesn't reach the composer; a sheet is
    // the height of what it covers.
    // Below Windows' caption buttons, which lie over the window's top right corner (`caption`).
    let top = if super::caption::shown() { super::caption::HEIGHT } else { 0.0 };
    (backdrop.py_0().pt(px(top)).items_stretch().justify_end(), panel)
}

/// The sheet's top: its title over a line saying what it lists, then what the caller adds (a search, filters), 12
/// points apart, over a hairline.
pub fn sheet_header(title: impl IntoElement, description: impl IntoElement) -> Div {
    let heading = div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .text_size(px(16.0))
                .font_weight(FontWeight::MEDIUM)
                .child(title),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(theme::palette().muted_foreground))
                .child(description),
        );
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .p(px(16.0))
        .border_b_1()
        .border_color(rgba(HAIRLINE))
        .child(heading)
}

/// What a sheet lists, under its header: a column 8 points in from its edges.
pub fn sheet_list() -> Div {
    div().flex().flex_col().p(px(8.0))
}

/// `button`, the sheet's close button, in its top right corner.
pub fn sheet_corner(button: impl IntoElement) -> Div {
    div().absolute().top(px(12.0)).right(px(12.0)).child(button)
}

/// The sheet's search: a search icon, `field`, and a slot after it for `status`, like a spinner while it searches.
pub fn search_box(field: impl IntoElement, status: Option<AnyElement>) -> Div {
    div()
        .h(px(32.0))
        .flex()
        .items_center()
        .gap(px(4.0))
        .pl(px(10.0))
        .pr(px(8.0))
        .rounded(px(8.0))
        .map(super::material::sunk)
        .child(icon(Icon::Search, 16.0, theme::palette().muted_foreground))
        .child(div().min_w_0().flex_1().overflow_hidden().child(field))
        .child(
            div()
                .size(px(16.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .children(status),
        )
}

/// The desktop's `ToggleGroup`: buttons side by side on a faint track.
pub fn segmented(items: impl IntoIterator<Item = Stateful<Div>>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(2.0))
        .p(px(3.0))
        .rounded(px(9.0))
        .map(super::material::sunk)
        .children(items)
}

/// How long a segment's light takes to come or go when the choice moves: Tailwind's `transition` time.
const SEGMENT_FADE: std::time::Duration = std::time::Duration::from_millis(150);
/// How much of its light a segment shows `t` of the way through turning `on` or off.
fn segment_light(on: bool, t: f32) -> f32 {
    if on { t } else { 1.0 - t }
}

/// One button of `segmented`, lit while `on`. When the choice moves, the light fades from the old segment to the new
/// one rather than jumping, only when it moves, and at once under Reduce motion.
pub fn segment(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    let label = label.into();
    segment_of(id, label.clone(), on, label)
}

/// `segment` with something other than words inside, named `label` for screen readers.
pub fn segment_of(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    content: impl IntoElement,
) -> Stateful<Div> {
    use gpui::{Animation, AnimationExt};
    let id = id.into();
    let label = label.into();
    // The chosen segment is a raised chip, which fades in and out as the choice moves.
    let ground = super::material::raised(div().absolute().top_0().left_0().size_full().rounded(px(6.0)).border_1());
    let ground = match super::motion::flips(&id, on) {
        0 => ground.when(!on, |ground| ground.opacity(0.0)).into_any_element(),
        flipped => {
            let ease = super::motion::cubic_bezier(super::motion::EASE);
            ground
                .with_animation(("segment-light", flipped), Animation::new(SEGMENT_FADE).with_easing(ease), move |ground, t| {
                    ground.opacity(segment_light(on, t))
                })
                .into_any_element()
        }
    };
    div()
        .id(id)
        .relative()
        .child(ground)
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .h(px(24.0))
        .flex()
        .items_center()
        .px(px(10.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .text_size(px(12.0))
        .text_color(rgb(if on {
            theme::palette().foreground
        } else {
            theme::palette().muted_foreground
        }))
        .when(!on, |item| {
            item.hover(|style| style.text_color(rgb(theme::palette().foreground)))
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        // Over its light, which is drawn first.
        .child(div().relative().child(content))
}

#[cfg(test)]
mod segment_tests {
    use super::*;

    #[test]
    fn a_segments_light_fades_in_as_it_is_chosen_and_out_as_it_is_left() {
        assert_eq!((segment_light(true, 0.0), segment_light(true, 0.5), segment_light(true, 1.0)), (0.0, 0.5, 1.0));
        assert_eq!((segment_light(false, 0.0), segment_light(false, 1.0)), (1.0, 0.0));
        let key = ElementId::Name("segment-test".into());
        assert_eq!(super::super::motion::flips(&key, true), 0, "shown lit: no fade");
        assert_eq!(super::super::motion::flips(&key, false), 1, "left: a fade");
    }
}
