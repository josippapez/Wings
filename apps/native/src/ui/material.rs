//! The app's four heights as style helpers: ground (flat, nothing to apply), raised, sunk and floating, plus the two
//! accent finishes on a raised control. On a dark theme every recipe is white and black at an alpha, never a fixed grey,
//! so it reads on each of them; on the light one (`theme::is_light`) a raised control is paper (white to #f5f5f7) with an
//! ink edge, and wells and shades are ink. The numbers are from `design/tactile`, its `:root` and its `.light`.

use gpui::{
    BoxShadow, Hsla, StatefulInteractiveElement, Styled, hsla, linear_color_stop, linear_gradient, point, px, rgb,
};

use crate::theme;

fn white(alpha: f32) -> Hsla {
    hsla(0.0, 0.0, 1.0, alpha)
}

fn black(alpha: f32) -> Hsla {
    hsla(0.0, 0.0, 0.0, alpha)
}

/// The design's light ink, `rgb(20 20 30)`, at `alpha`.
fn ink(alpha: f32) -> Hsla {
    Hsla::from(rgb(theme::INK).alpha(alpha))
}

fn paper(color: u32) -> Hsla {
    Hsla::from(rgb(color))
}

fn light() -> bool {
    theme::is_light()
}

/// `top` over `bottom`, the colour a translucent accent has when laid on a raised fill, as an opaque-enough Hsla.
fn over(top: (u32, f32), bottom: (u32, f32)) -> Hsla {
    let channels = |c: u32| [(c >> 16) as u8, (c >> 8) as u8, c as u8].map(|v| v as f32 / 255.0);
    let (t, b) = (channels(top.0), channels(bottom.0));
    let alpha = top.1 + bottom.1 * (1.0 - top.1);
    let mixed = |i: usize| (t[i] * top.1 + b[i] * bottom.1 * (1.0 - top.1)) / alpha;
    let rgba = gpui::Rgba { r: mixed(0), g: mixed(1), b: mixed(2), a: alpha };
    rgba.into()
}

/// `a` moved `by` of the way toward `b`, for text and edges tinted toward an accent.
fn mix(a: u32, b: u32, by: f32) -> u32 {
    let channel = |shift: u32| {
        let (x, y) = ((a >> shift & 0xff) as f32, (b >> shift & 0xff) as f32);
        (x + (y - x) * by).round() as u32
    };
    channel(16) << 16 | channel(8) << 8 | channel(0)
}

fn shadow(y: f32, blur: f32, spread: f32, color: Hsla, inset: bool) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.0), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset,
    }
}

/// A fill that is `top` at its top edge and `bottom` at its foot: GPUI's angle 180 runs down, as CSS does.
fn fill(top: Hsla, bottom: Hsla) -> gpui::Background {
    linear_gradient(180.0, linear_color_stop(top, 0.0), linear_color_stop(bottom, 1.0))
}

/// What a raised control rests on: its lip, its bottom shade and a short drop.
fn raised_shadows() -> Vec<BoxShadow> {
    if light() {
        return vec![
            shadow(1.0, 0.0, 0.0, paper(0xffffff), true),
            shadow(-1.0, 0.0, 0.0, ink(0.06), true),
            shadow(1.0, 1.0, 0.0, ink(0.05), false),
            shadow(1.0, 3.0, 0.0, ink(0.08), false),
        ];
    }
    vec![
        shadow(1.0, 0.0, 0.0, white(LIP), true),
        shadow(-1.0, 0.0, 0.0, black(SHADE), true),
        shadow(1.0, 2.0, 0.0, black(0.16), false),
        shadow(2.0, 5.0, -1.0, black(0.08), false),
    ]
}

/// The lit top edge and the shade along the foot of a raised control: a hint of light, not a sheen.
const LIP: f32 = 0.035;
const SHADE: f32 = 0.10;

/// A raised control or the chosen tab: a lit top edge and a drop say it can be pressed. It colours the edge but leaves
/// its width to the element, since the project card has none and a border there would shift its rows.
pub fn raised<E: Styled>(el: E) -> E {
    if light() {
        return el.border_color(ink(0.12)).bg(fill(paper(0xffffff), paper(0xf5f5f7))).shadow(raised_shadows());
    }
    el.border_color(white(0.08))
        .bg(fill(white(0.065), white(0.055)))
        .shadow(raised_shadows())
}

/// `raised` that lifts when pointed at and sinks while pressed. The press shows on mouse down, so a click reads at once.
pub fn raised_hover<E: Styled + StatefulInteractiveElement>(el: E) -> E {
    raised(el)
        .hover(|style| {
            style.shadow(lifted())
        })
        .active(pressed)
}

/// The pressed look, for `.active(...)`: the fill goes dark and the control sinks, with no edge or lip.
pub fn pressed(style: gpui::StyleRefinement) -> gpui::StyleRefinement {
    if light() {
        return style.bg(ink(0.05)).border_color(ink(0.0)).shadow(vec![
            shadow(1.0, 2.0, 0.0, ink(0.14), true),
            shadow(0.0, 0.0, 1.0, ink(0.04), true),
        ]);
    }
    style
        .bg(black(0.16))
        .border_color(black(0.0))
        .shadow(vec![shadow(1.0, 2.0, 0.0, black(0.30), true)])
}

/// Black at `alpha` laid on `ground`, as one colour.
fn shaded(alpha: f32, ground: gpui::Rgba) -> Hsla {
    let a = alpha + ground.a * (1.0 - alpha);
    let mix = |c: f32| c * ground.a * (1.0 - alpha) / a;
    gpui::Rgba { r: mix(ground.r), g: mix(ground.g), b: mix(ground.b), a }.into()
}

/// A card or the current project: a plate a step darker than what it lies on, with a faint light edge and a long soft
/// drop. GPUI draws a drop shadow under the card as well as around it, so on a known `ground` the fill is laid on it,
/// opaque, and the card is as dark as it is meant to be wherever the drop falls.
pub fn raised_card<E: Styled>(el: E, ground: Option<gpui::Rgba>) -> E {
    raised_card_drop(el, ground, (6.0, 16.0, -8.0))
}

/// `raised_card` inside a box that clips it `room` points from the card (a floating pane's padding): its deep drop ends
/// within that, where the full one was cut off square at the box and showed as a faint rectangle round the card.
pub fn raised_card_within<E: Styled>(el: E, ground: Option<gpui::Rgba>, room: f32) -> E {
    // The drop reaches `y + 1.5 * blur + spread` (gpui blurs out to about 1.5 times the radius).
    raised_card_drop(el, ground, (room * 0.15, room * 0.5, -room * 0.3))
}

fn raised_card_drop<E: Styled>(el: E, ground: Option<gpui::Rgba>, (y, blur, spread): (f32, f32, f32)) -> E {
    if light() {
        // Paper on the page's grey: opaque, so the drop shows only around it, as on a known dark ground.
        return el.border_1().border_color(ink(0.09)).bg(fill(paper(0xffffff), paper(0xfcfcfd))).shadow(vec![
            shadow(1.0, 0.0, 0.0, paper(0xffffff), true),
            shadow(1.0, 2.0, 0.0, ink(0.05), false),
            shadow(y, blur, spread, ink(0.09), false),
        ]);
    }
    let (top, bottom) = match ground {
        Some(ground) => (shaded(0.16, ground), shaded(0.19, ground)),
        None => (black(0.16), black(0.19)),
    };
    el.border_1().border_color(white(0.06)).bg(fill(top, bottom)).shadow(vec![
        shadow(1.0, 0.0, 0.0, white(0.025), true),
        shadow(1.0, 2.0, 0.0, black(0.14), false),
        shadow(y, blur, spread, black(0.22), false),
    ])
}

/// The current project's card: `raised_card`'s drop with a fill and border lit in the project's `color` (0xRRGGBB),
/// so the project you're in stands out from the others in the sidebar.
pub fn project_card<E: Styled>(el: E, color: u32) -> E {
    let tint = |alpha: f32| Hsla::from(rgb(color).alpha(alpha));
    if light() {
        return el.border_1().border_color(tint(0.75)).bg(tint(0.1)).shadow(vec![
            shadow(1.0, 2.0, 0.0, ink(0.05), false),
            shadow(6.0, 16.0, -8.0, ink(0.09), false),
        ]);
    }
    el.border_1().border_color(tint(0.5)).bg(tint(0.1)).shadow(vec![
        shadow(1.0, 0.0, 0.0, white(0.025), true),
        shadow(1.0, 2.0, 0.0, black(0.14), false),
        shadow(6.0, 16.0, -8.0, black(0.22), false),
    ])
}

/// The sidebar row of the agent or chat that is open: a fill and edge in `color` (its project's, 0xRRGGBB), so it reads
/// as chosen on the sidebar's ground, where the sunk well it had was dark on dark. The fill is light enough that muted
/// text keeps 4.5:1 on it for every project color in every theme; `hovered` stays neutral, so the two never look alike.
pub fn row_current<E: Styled>(el: E, color: u32) -> E {
    if light() {
        return el
            .border_color(Hsla::from(rgb(color)))
            .bg(over((color, 0.10), (0xffffff, 1.0)))
            .shadow(vec![shadow(1.0, 1.0, 0.0, ink(0.05), false), shadow(1.0, 3.0, 0.0, ink(0.08), false)]);
    }
    let tint = |alpha: f32| Hsla::from(rgb(color).alpha(alpha));
    el.border_color(tint(0.8)).bg(tint(0.12)).shadow(vec![shadow(1.0, 0.0, 0.0, white(LIP), true)])
}

/// A row pointed at, or focused by the keyboard: the raised fill at half strength and its lit top edge, no drop, so a
/// list of them stays quiet. The one place rows get their hover: for `.hover(...)`, `.focus_visible(...)`,
/// `.group_hover(...)`.
pub fn hovered(style: gpui::StyleRefinement) -> gpui::StyleRefinement {
    if light() {
        return style.bg(ink(0.045)).shadow(vec![shadow(1.0, 0.0, 0.0, paper(0xffffff), true)]);
    }
    style.bg(fill(white(0.06), white(0.05))).shadow(vec![shadow(1.0, 0.0, 0.0, white(LIP), true)])
}

/// A small pill or badge (a count, a key hint, an avatar): a faint fill, not a row.
pub fn chip<E: Styled>(el: E) -> E {
    if light() {
        return el.bg(ink(0.06));
    }
    el.bg(white(0.06))
}

/// `el` that takes the `hovered` look when pointed at.
pub fn row_hover<E: Styled + StatefulInteractiveElement>(el: E) -> E {
    el.hover(hovered)
}

/// The row the keyboard or a selection is on (a palette result, a menu item, the chosen file): raised, as the chosen
/// tab is.
pub fn row_selected<E: Styled>(el: E) -> E {
    raised(el)
}

/// The row that is the page you are on: sunk, as the open chat is.
pub fn row_here<E: Styled>(el: E) -> E {
    sunk(el)
}

/// A well in the surface: text fields, tracks and "you are here".
pub fn sunk<E: Styled>(el: E) -> E {
    el.bg(if light() { ink(0.05) } else { black(0.18) }).shadow(sunk_shadows())
}

fn sunk_shadows() -> Vec<BoxShadow> {
    if light() {
        return vec![shadow(1.0, 2.0, 0.0, ink(0.09), true), shadow(0.0, 0.0, 1.0, ink(0.05), true)];
    }
    vec![shadow(1.0, 2.0, 0.0, black(0.26), true), shadow(0.0, 0.0, 1.0, white(0.035), true)]
}

/// A sunk field's focus: a 2 point `accent` ring just inside its edge, over the well's own fill. The ring is inset: an
/// outer shadow is painted under the whole box, and the well's fill is see-through, so it flooded the field with the
/// accent and left the text and placeholder on a muted blue.
pub fn sunk_focus(style: gpui::StyleRefinement, accent: u32) -> gpui::StyleRefinement {
    style.shadow(focus_shadows(accent))
}

fn focus_shadows(accent: u32) -> Vec<BoxShadow> {
    let mut shadows = sunk_shadows();
    shadows.push(shadow(0.0, 0.0, 2.0, Hsla::from(rgb(accent)), true));
    shadows
}

/// Dialogs, menus, popovers and floating panels: the dialog's fill, a 1px ring and a deep drop. No outline besides.
pub fn floating<E: Styled>(el: E) -> E {
    if light() {
        return el.border_1().border_color(ink(0.08)).bg(rgb(theme::palette().dialog)).shadow(vec![
            shadow(14.0, 36.0, 0.0, ink(0.14), false),
            shadow(2.0, 6.0, 0.0, ink(0.06), false),
        ]);
    }
    el.border_1().border_color(white(0.06)).bg(rgb(theme::palette().dialog)).shadow(vec![
        shadow(1.0, 0.0, 0.0, white(0.03), true),
        shadow(12.0, 32.0, 0.0, black(0.34), false),
        shadow(2.0, 6.0, 0.0, black(0.18), false),
    ])
}

/// `floating` for what sits inside a box that clips it (a pane that scrolls): a drop that ends within `room` points of
/// the edge (it blurs out to about 1.5 times its radius). The deep one was cut off square at the box, a grey rectangle
/// round the card.
pub fn floating_within<E: Styled>(el: E, room: f32) -> E {
    let drop = |y: f32, blur: f32, color: Hsla| shadow(y.min(room * 0.15), blur.min(room * 0.5), 0.0, color, false);
    if light() {
        return floating(el).shadow(vec![drop(2.0, 12.0, ink(0.14)), drop(1.0, 4.0, ink(0.06))]);
    }
    floating(el).shadow(vec![shadow(1.0, 0.0, 0.0, white(0.03), true), drop(2.0, 12.0, black(0.34)), drop(1.0, 4.0, black(0.18))])
}

/// A status or a toggle that is on: the raised fill with `accent` over it, an accent edge and text mixed toward it.
pub fn tinted<E: Styled>(el: E, accent: u32) -> E {
    let (top, bottom) = if light() {
        (over((accent, 0.16), (0xffffff, 1.0)), over((accent, 0.12), (0xf5f5f7, 1.0)))
    } else {
        (over((accent, 0.18), (0xffffff, 0.065)), over((accent, 0.15), (0xffffff, 0.055)))
    };
    el.border_1()
        .border_color(Hsla::from(rgb(accent).alpha(if light() { 0.38 } else { 0.30 })))
        .bg(fill(top, bottom))
        .text_color(rgb(mix(accent, theme::palette().foreground, 0.25)))
        .shadow(raised_shadows())
}

/// `tinted` that lifts and sinks like `raised_hover`.
pub fn tinted_hover<E: Styled + StatefulInteractiveElement>(el: E, accent: u32) -> E {
    tinted(el, accent).hover(|style| style.shadow(lifted())).active(pressed)
}

/// A row or tab dragged over others: the popover's surface, opaque so what it passes under doesn't show through, and
/// lifted.
pub fn dragged<E: Styled>(el: E) -> E {
    el.bg(gpui::rgba(theme::popover() | 0xff)).shadow(lifted())
}

pub fn lifted() -> Vec<BoxShadow> {
    if light() {
        return vec![
            shadow(1.0, 0.0, 0.0, paper(0xffffff), true),
            shadow(-1.0, 0.0, 0.0, ink(0.06), true),
            shadow(1.0, 2.0, 0.0, ink(0.06), false),
            shadow(4.0, 10.0, -2.0, ink(0.12), false),
        ];
    }
    vec![
        shadow(1.0, 0.0, 0.0, white(LIP), true),
        shadow(-1.0, 0.0, 0.0, black(SHADE), true),
        shadow(2.0, 4.0, 0.0, black(0.18), false),
        shadow(4.0, 10.0, -3.0, black(0.14), false),
    ]
}

/// The one primary action: `accent` lit a little at the top, with an edge darker than itself and dark text on it.
pub fn solid<E: Styled>(el: E, accent: u32) -> E {
    el.border_1()
        .border_color(rgb(mix(accent, 0x000000, 0.25)))
        .bg(fill(rgb(mix(accent, 0xffffff, 0.06)).into(), rgb(accent).into()))
        .shadow(if light() {
            vec![
                shadow(1.0, 0.0, 0.0, white(0.35), true),
                shadow(-1.0, 0.0, 0.0, black(0.18), true),
                shadow(1.0, 1.0, 0.0, ink(0.05), false),
                shadow(1.0, 3.0, 0.0, ink(0.08), false),
            ]
        } else {
            vec![
                shadow(1.0, 0.0, 0.0, white(0.14), true),
                shadow(-1.0, 0.0, 0.0, black(0.12), true),
                shadow(1.0, 2.0, 0.0, black(0.16), false),
                shadow(2.0, 5.0, -1.0, black(0.08), false),
            ]
        })
}

/// `solid` that lifts when pointed at and darkens a little while pressed.
pub fn solid_hover<E: Styled + StatefulInteractiveElement>(el: E, accent: u32) -> E {
    solid(el, accent)
        .hover(|style| style.shadow(lifted_solid()))
        .active(|style| style.bg(fill(rgb(mix(accent, 0x000000, 0.12)).into(), rgb(mix(accent, 0x000000, 0.2)).into())))
}

fn lifted_solid() -> Vec<BoxShadow> {
    let mut shadows = lifted();
    shadows[0] = shadow(1.0, 0.0, 0.0, white(0.14), true);
    shadows[1] = shadow(-1.0, 0.0, 0.0, black(0.12), true);
    shadows
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every row highlight comes from this file: a pane that paints `theme::hover()` or `hover_strong()` itself skips the
    /// four heights, so a design change would miss it. Files that use them for something that is not a row are listed.
    #[test]
    fn rows_take_their_hover_and_selection_from_the_helpers() {
        const NOT_ROWS: [&str; 4] = ["theme.rs", "ui/button.rs", "workspace/semantic.rs", "workspace/project_page/items.rs"];
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    out.push(path);
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        walk(&root, &mut files);
        let offenders: Vec<_> = files
            .iter()
            .filter(|path| {
                let rel = path.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
                rel != "ui/material.rs"
                    && !rel.ends_with("tests.rs")
                    && !NOT_ROWS.contains(&rel.as_str())
                    && std::fs::read_to_string(path).unwrap().contains("theme::hover")
            })
            .collect();
        assert!(offenders.is_empty(), "use ui::material::{{hovered, row_hover, row_selected, row_here, chip}}: {offenders:?}");
    }

    /// A focused well keeps its fill and shows an accent ring inside its edge: an outer ring is painted under the
    /// well's see-through fill, which turned the whole field blue.
    #[test]
    fn a_focused_well_draws_its_ring_inside_and_keeps_its_fill() {
        let shadows = sunk_focus(gpui::StyleRefinement::default(), 0x9cc0ff).box_shadow.expect("focus sets shadows");
        let ring = shadows.last().unwrap();
        assert!(ring.inset, "an outer ring shows through the fill");
        assert_eq!(ring.color, Hsla::from(rgb(0x9cc0ff)), "the ring is the whole accent");
        assert_eq!(ring.spread_radius, px(2.0));
        assert_eq!(shadows.len(), sunk_shadows().len() + 1, "the well's own shadows stay");
        assert!(shadows.iter().filter(|s| !s.inset).count() == sunk_shadows().iter().filter(|s| !s.inset).count());
    }

    /// The light recipes are paper and ink, the dark ones are what they were.
    #[test]
    fn light_recipes_are_paper_and_ink_and_dark_is_unchanged() {
        crate::theme::set(crate::theme::Theme::Light, true);
        let (raised, well, press) = (raised_shadows(), sunk_shadows(), lifted());
        assert_eq!(raised[0].color, paper(0xffffff), "a raised control's lit top edge is white");
        assert!(raised[0].inset && raised[0].offset.y == px(1.0));
        assert!(raised.iter().filter(|s| !s.inset).all(|s| s.color.l < 0.2), "its drop is ink, not black at a dark alpha");
        assert_eq!(well[0].color, ink(0.09), "a well's top shade is ink");
        assert_eq!(press[0].color, paper(0xffffff));
        crate::theme::set(crate::theme::Theme::Wings, true);
        assert_eq!(raised_shadows()[0].color, white(LIP));
        assert_eq!(sunk_shadows()[0].color, black(0.26));
        assert_eq!(lifted()[0].color, white(LIP));
    }

    /// A card's fill on a known ground hides the drop under it, and is that ground a step darker.
    #[test]
    fn a_card_on_a_known_ground_is_opaque_and_darker_than_it() {
        let ground = gpui::rgb(0x15131a);
        let fill = gpui::Rgba::from(shaded(0.26, ground));
        assert!((fill.a - 1.0).abs() < 1e-6, "{fill:?} lets the drop show through");
        let expected = |c: f32| c * (1.0 - 0.26);
        assert!((fill.r - expected(ground.r)).abs() < 1e-4 && (fill.b - expected(ground.b)).abs() < 1e-4, "{fill:?}");
    }

    /// How far the farthest drop of `el` reaches below it: its offset, and a blur out to 1.5 times its radius, less the spread.
    fn reach(mut el: gpui::Div) -> f32 {
        let shadows = el.style().box_shadow.clone().expect("it sets shadows");
        shadows.iter().filter(|s| !s.inset).map(|s| f32::from(s.offset.y) + 1.5 * f32::from(s.blur_radius) + f32::from(s.spread_radius)).fold(0.0, f32::max)
    }

    /// A floating pane clips what its cards drop 12 points round them: a deeper drop was cut off square there and showed as
    /// a grey rectangle bigger than the card (light) or a card's text drawn through it. Inside it, the drops end within it.
    #[test]
    fn the_drops_of_a_card_in_a_clipping_pane_end_inside_its_padding() {
        for theme in [crate::theme::Theme::Light, crate::theme::Theme::Wings] {
            crate::theme::set(theme, true);
            assert!(reach(floating(gpui::div())) > 12.0 && reach(raised_card(gpui::div(), None)) > 12.0, "the plain ones don't fit");
            assert!(reach(floating_within(gpui::div(), 12.0)) <= 12.0, "{theme:?}: floating");
            assert!(reach(raised_card_within(gpui::div(), None, 12.0)) <= 12.0, "{theme:?}: raised card");
        }
        crate::theme::set(crate::theme::Theme::Wings, true);
    }
}
