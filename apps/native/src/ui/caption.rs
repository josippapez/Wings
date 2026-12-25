//! Windows 11's caption buttons, which the app draws at the top right of the title bar it draws itself: Minimize,
//! Maximize or Restore, and Close. Each only names its window control area: Windows hit-tests it, so hovering Maximize
//! offers Snap Layouts, and a click does what the system's own button does. The hover fills are GPUI's.

use gpui::{
    AnyElement, FontFallbacks, Role, SharedString, Window, WindowControlArea, deferred, div, prelude::*, px,
};

use super::zoom;
use crate::theme::{self, rgba};

/// The title row's height (`workspace::title_bar::TITLE_BAR_HEIGHT`), which the buttons fill.
pub(crate) const HEIGHT: f32 = crate::page::HEAD_HEIGHT;

/// Windows' width of one caption button.
const WIDTH: f32 = 46.0;

/// Segoe Fluent Icons is Windows 11's; Segoe MDL2 Assets, with the same code points, is Windows 10's.
const FONT: &str = "Segoe Fluent Icons";
const FALLBACK_FONT: &str = "Segoe MDL2 Assets";

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static AS_WINDOWS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Lays this thread's windows out as on Windows, for a test or a screenshot on macOS.
#[cfg(any(test, feature = "test-support"))]
pub fn as_windows(on: bool) {
    AS_WINDOWS.set(on);
}

/// Whether the window has these buttons.
pub(crate) fn shown() -> bool {
    #[cfg(any(test, feature = "test-support"))]
    if AS_WINDOWS.get() {
        return true;
    }
    cfg!(windows)
}

/// The room the buttons take at the right of the title row, in `window`'s points: none where there are none. Like the
/// traffic lights they keep their size at any zoom.
pub(crate) fn width(window: &Window) -> f32 {
    if shown() { 3.0 * WIDTH / zoom::of(window) } else { 0.0 }
}

/// The three buttons over the window's top right corner, above everything, or nothing off Windows.
pub(crate) fn buttons(window: &Window) -> Option<AnyElement> {
    if !shown() {
        return None;
    }
    let each = width(window) / 3.0;
    let maximized = window.is_maximized();
    let button = |id: &'static str, label: &'static str, area: WindowControlArea, glyph: &'static str| {
        let close = area == WindowControlArea::Close;
        let fill = (theme::foreground() << 8) | if close { 0 } else { 0x14 };
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .w(px(each))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .window_control_area(area)
            .map(|button| {
                if close {
                    button.hover(|style| style.bg(rgba(0xc42b1cff)).text_color(rgba(0xffffffff)))
                } else {
                    button.hover(move |style| style.bg(rgba(fill)))
                }
            })
            .children(super::spot(move || id.to_owned()))
            .child(SharedString::from(glyph))
    };
    let mut glyphs = div()
        .absolute()
        .top_0()
        .right_0()
        .h(px(HEIGHT))
        .flex()
        .text_size(px(10.0 / zoom::of(window)))
        .text_color(gpui::rgb(theme::foreground()))
        .font_family(FONT);
    glyphs.text_style().font_fallbacks = Some(FontFallbacks::from_fonts(vec![FALLBACK_FONT.into()]));
    let maximize = if maximized { ("Restore", "\u{e923}") } else { ("Maximize", "\u{e922}") };
    let buttons = glyphs
        .child(button("caption-minimize", "Minimize", WindowControlArea::Min, "\u{e921}"))
        .child(button("caption-maximize", maximize.0, WindowControlArea::Max, maximize.1))
        .child(button("caption-close", "Close", WindowControlArea::Close, "\u{e8bb}"));
    // Over the sheets, dialogs and the launch's splash, so the window can always be closed and moved aside.
    Some(deferred(buttons).with_priority(30).into_any_element())
}
