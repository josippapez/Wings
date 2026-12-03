//! shadcn's `Switch`: a 32 by 18.4 track inside a transparent 1px border, with a 16px knob, on the right and dark when
//! on. The knob slides across when the switch flips, as shadcn's `transition-transform` has it; it jumped before.

use std::time::Duration;

use gpui::{
    BoxShadow, Animation, AnimationExt, Div, ElementId, InteractiveElement, ParentElement, Role, Stateful, Styled, Toggled, div,
    hsla, linear_color_stop, linear_gradient, point, prelude::*, px, rgb, rgba,
};

use crate::{
    theme,
    ui::{material, motion},
};

/// Tailwind's `transition` time, which shadcn's switch takes.
const FLIP: Duration = Duration::from_millis(150);
/// How far the knob moves: the 30 inside the track's border, less the knob's 16.
const TRAVEL: f32 = 14.0;

pub fn switch(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    let id = id.into();
    let flipped = motion::flips(&id, on);
    let to = if on { TRAVEL } else { 0.0 };
    // The design's `--knob`: the light theme's is paper, the dark one's a little grey at its foot.
    let knob = if theme::is_light() { (0xffffff, 0xf1f1f4) } else { (0xf4f4f6, 0xcfcfd5) };
    let knob = div()
        .relative()
        .children(super::spot(|| format!("switch-knob:{id}")))
        .size(px(16.0))
        .rounded_full()
        // A light knob that sits above its track, whatever the track's colour.
        .bg(linear_gradient(180.0, linear_color_stop(rgb(knob.0), 0.0), linear_color_stop(rgb(knob.1), 1.0)))
        .shadow(vec![
            BoxShadow { color: hsla(0.0, 0.0, 0.0, if theme::is_light() { 0.25 } else { 0.35 }), offset: point(px(0.0), px(1.0)), blur_radius: px(2.0), spread_radius: px(0.0), inset: false },
            BoxShadow { color: hsla(0.0, 0.0, 0.0, 0.12), offset: point(px(0.0), px(0.0)), blur_radius: px(0.0), spread_radius: px(0.5), inset: false },
        ]);
    // A new animation each flip, from where the knob was; GPUI draws its end at once under Reduce motion.
    let knob = match flipped {
        0 => knob.ml(px(to)).into_any_element(),
        flipped => {
            let ease = motion::cubic_bezier(motion::EASE);
            let from = TRAVEL - to;
            knob.with_animation(("switch-knob", flipped), Animation::new(FLIP).with_easing(ease), move |knob, t| {
                knob.ml(px(from + (to - from) * t))
            })
            .into_any_element()
        }
    };
    div()
        .id(id)
        .role(Role::Switch)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .w(px(32.0))
        .h(px(18.4))
        .flex_none()
        .flex()
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(rgba(0))
        .cursor_pointer()
        // A sunk track, filled with the info colour while on.
        .map(|track| {
            if on {
                track
                    .bg(rgb(theme::palette().info))
                    .shadow(vec![BoxShadow { color: hsla(0.0, 0.0, 0.0, 0.3), offset: point(px(0.0), px(1.0)), blur_radius: px(2.0), spread_radius: px(0.0), inset: true }])
            } else {
                material::sunk(track)
            }
        })
        .child(knob)
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use gpui::{Context, Render, TestApp, Window};

    use super::*;

    struct Probe {
        on: bool,
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().p(px(20.0)).child(switch("probe", self.on))
        }
    }

    #[test]
    fn the_knob_slides_across_when_the_switch_flips_and_not_when_it_first_shows() {
        let mut app = TestApp::new();
        let mut window = app.open_window(|_, _| Probe { on: true });
        window.draw();
        let knob = |window: &mut gpui::TestAppWindow<Probe>| {
            window.draw();
            crate::ui::spot_at("switch-knob:probe").expect("the knob").left()
        };
        let right = knob(&mut window);
        app.advance_clock(FLIP / 2);
        assert_eq!(knob(&mut window), right, "shown on, it is already at the right");
        window.update(|probe, _, cx| {
            probe.on = false;
            cx.notify();
        });
        let start = knob(&mut window);
        app.advance_clock(FLIP / 2);
        app.run_until_parked();
        let halfway = knob(&mut window);
        app.advance_clock(FLIP);
        app.run_until_parked();
        let left = knob(&mut window);
        assert_eq!(right - left, px(TRAVEL), "it ends at the left");
        assert!(start > left && halfway > left && halfway < right, "on its way: {start:?}, {halfway:?}, from {right:?} to {left:?}");
    }
}
