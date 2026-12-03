//! Text buttons and badges in shadcn's variants, as plugin pages ask for them (`wings-plugin-ui`'s `Button` and
//! `Badge`). The square icon buttons are `ghost_button` and `icon_button`.

use gpui::{
    Div, ElementId, IntoElement, MouseButton, Role, SharedString, Stateful, div, prelude::*, px,
    rgb, rgba,
};

use super::{INPUT_BORDER, material};
use crate::theme;

/// The `variant` of both a button and a badge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Variant {
    #[default]
    Default,
    Secondary,
    Outline,
    Ghost,
    Destructive,
    Link,
}

/// `--wings-primary-fg`: the dark text on the light filled button.
const PRIMARY_FG: u32 = 0x17151a;

/// A variant's text colour, background and hover background, as plugin-ui.css sets them.
fn colors(variant: Variant) -> (u32, u32, u32) {
    match variant {
        Variant::Default => (PRIMARY_FG, theme::palette().foreground << 8 | 0xff, 0xece9e4cc),
        Variant::Secondary => (theme::palette().foreground, 0xffffff14, 0xffffff1d),
        Variant::Outline => (theme::palette().foreground, theme::hover(), theme::hover_strong()),
        Variant::Ghost => (theme::palette().foreground, 0, 0xffffff08),
        Variant::Destructive => (
            theme::palette().danger,
            theme::palette().danger << 8 | 0x33,
            theme::palette().danger << 8 | 0x4d,
        ),
        Variant::Link => (theme::palette().foreground, 0, 0),
    }
}

/// shadcn's `Button` at its default size, 32px tall around `content`. A disabled one is dimmed and, with no
/// click handler on it, does nothing, and the keyboard skips it. Add the click handler to the result.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    variant: Variant,
    disabled: bool,
    content: impl IntoElement,
) -> Stateful<Div> {
    let (fg, bg, hover) = colors(variant);
    let label = label.into();
    div()
        .id(id)
        .children(super::cutoff::named(&label))
        .role(Role::Button)
        .aria_label(label)
        .h(px(32.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .px(px(10.0))
        .rounded(px(theme::RADIUS))
        .border_1()
        .border_color(rgba(0))
        .bg(rgba(bg))
        .text_color(rgb(fg))
        .text_size(px(14.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .whitespace_nowrap()
        .focus_visible(|style| style.border_color(rgb(theme::palette().foreground)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .when(disabled, |button| {
            button.opacity(0.5).a11y_synthetic_children(|builder| {
                builder.parent_node().set_disabled();
            })
        })
        .when(!disabled, |button| {
            button.focusable().tab_stop(true).cursor_pointer()
        })
        // Raised variants lift and sink instead of changing fill; a disabled one keeps the look and loses the press.
        .map(|button| match variant {
            Variant::Default => material::solid_hover(button, theme::palette().foreground),
            Variant::Secondary | Variant::Outline => material::raised_hover(button),
            Variant::Destructive => material::tinted_hover(button, theme::palette().danger),
            Variant::Ghost | Variant::Link => {
                button.when(!disabled, |button| button.hover(|style| style.bg(rgba(hover))))
            }
        })
        // The tint's text mixes toward the accent, the solid's is dark on it.
        .when(variant == Variant::Default, |button| button.text_color(rgb(fg)))
        .child(content)
}

/// plugin-ui.css's `.w-chip`: a small quiet button, 28px tall with 12.8px text, tinted while `pressed` as when
/// pointed at. A disabled one is dimmed and the keyboard skips it. Add the click handler to the result.
pub fn chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    pressed: bool,
    disabled: bool,
    content: impl IntoElement,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .children(super::cutoff::named(&label))
        .role(Role::Button)
        .aria_label(label)
        .aria_toggled(if pressed {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        // At least 28 high: a chip whose content is two lines, like a day and its hours, grows to hold them.
        .min_h(px(28.0))
        .min_w(px(28.0))
        // No wider than its row: a long label, like a Cyclops task suggested under its field, ends in an ellipsis, as
        // the desktop's list of suggestions cuts it, instead of running past the page's edge.
        .max_w_full()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .px(px(10.0))
        .rounded(px(8.0))
        .text_color(rgb(theme::palette().foreground))
        .map(|chip| if pressed {
            material::tinted(chip, theme::palette().info)
        } else {
            material::raised(chip)
        })
        .text_size(px(12.8))
        .font_weight(gpui::FontWeight::MEDIUM)
        .whitespace_nowrap()
        .focus_visible(|style| style.border_color(rgb(theme::palette().foreground)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .when(disabled, |chip| {
            chip.opacity(0.5).a11y_synthetic_children(|builder| {
                builder.parent_node().set_disabled();
            })
        })
        .when(!disabled, |chip| {
            chip.focusable().tab_stop(true).cursor_pointer().hover(|style| style.shadow(material::lifted())).active(material::pressed)
        })
        .child(div().min_w_0().truncate().child(content))
}

/// shadcn's `Badge`: a small pill. `tone` is a colour that says something (plugin pages' `tone`), as an RGB; it
/// tints the pill and colours the text, and with it a badge no longer has its variant's fill.
pub fn badge(variant: Variant, tone: Option<u32>, small: bool, content: impl IntoElement) -> Div {
    let (fg, bg, _) = colors(variant);
    let (fg, bg, border) = match (tone, variant) {
        (Some(tone), Variant::Outline) => (tone, 0, tone << 8 | 0x73),
        (Some(tone), _) => (tone, tone << 8 | 0x33, 0),
        (None, Variant::Outline) => (fg, 0, INPUT_BORDER),
        // A secondary badge is the same pill as a secondary button, and a default one the filled pill.
        (None, _) => (fg, bg, 0),
    };
    let chip = div()
        .h(px(if small { 18.0 } else { 20.0 }))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .px(px(8.0))
        .overflow_hidden()
        .rounded_full()
        .border_1()
        .border_color(rgba(border))
        .bg(rgba(bg))
        .text_color(rgb(fg))
        .text_size(px(if small { 11.0 } else { 12.0 }))
        .font_weight(gpui::FontWeight::MEDIUM)
        .whitespace_nowrap()
        // Words wider than a pill that is made narrower end in an ellipsis, rather than clipped on both sides.
        .child(div().min_w_0().truncate().child(content));
    // A status in a colour is the raised fill with that colour over it.
    match (tone, variant) {
        (Some(_), Variant::Outline) | (None, _) => chip,
        (Some(tone), _) => material::tinted(chip, tone),
    }
}
