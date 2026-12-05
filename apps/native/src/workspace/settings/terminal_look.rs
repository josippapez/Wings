//! How terminals look and type, read from the saved settings and written back to them.

use crate::{
    saved,
    terminal_view::{
        CONTRASTS, CURSOR_STYLES, CursorShape, DEFAULT_FONT_FAMILY, INACTIVE_CURSORS, LINE_HEIGHTS, OPTION_AS_META,
        SCROLLBACKS, TerminalLook,
    },
};

/// The look the saved settings ask for, each setting its default when unsaved or not offered. `installed` says whether a
/// font family is installed.
pub(in crate::workspace) fn load_look(settings: &saved::Settings, installed: impl Fn(&str) -> bool) -> TerminalLook {
    let defaults = TerminalLook::default();
    // Only the desktop's choices, so a hand-edited file can't ask for a million lines.
    let offered = |value: Option<f32>, choices: &[f32], default: f32| {
        value
            .filter(|value| choices.contains(value))
            .unwrap_or(default)
    };
    TerminalLook {
        family: settings
            .font_family
            .clone()
            .filter(|family| installed(family))
            .map_or(DEFAULT_FONT_FAMILY.into(), Into::into),
        shift_return_meta: settings.shift_return_meta.unwrap_or(true),
        option_as_meta: OPTION_AS_META
            .iter()
            .find(|(_, name, _)| settings.option_as_meta.as_deref() == Some(*name))
            .map_or(defaults.option_as_meta, |(choice, ..)| *choice),
        cursor: CURSOR_STYLES
            .iter()
            .find(|(_, name, _)| settings.cursor_style.as_deref() == Some(*name))
            .map_or(CursorShape::Block, |(shape, ..)| *shape),
        cursor_blink: settings.cursor_blink.unwrap_or(defaults.cursor_blink),
        inactive_cursor: INACTIVE_CURSORS
            .iter()
            .find(|(_, name, _)| settings.cursor_inactive_style.as_deref() == Some(*name))
            .map_or(defaults.inactive_cursor, |(style, ..)| *style),
        line_height: offered(settings.line_height, &LINE_HEIGHTS, defaults.line_height),
        min_contrast: offered(
            settings.minimum_contrast_ratio,
            &CONTRASTS.map(|(ratio, _)| ratio),
            defaults.min_contrast,
        ),
        scrollback: settings
            .scrollback
            .filter(|lines| SCROLLBACKS.contains(lines))
            .unwrap_or(defaults.scrollback),
        copy_on_select: settings.copy_on_select.unwrap_or(defaults.copy_on_select),
        clipboard_write: settings.clipboard_write.unwrap_or(defaults.clipboard_write),
        images: settings.images.unwrap_or(defaults.images),
        background: settings.terminal_background.as_deref().and_then(crate::terminal_view::parse_hex),
    }
}

/// Puts `look` into the file's settings, each as `load_look` reads it back.
pub(in crate::workspace) fn write_look(look: &TerminalLook, settings: &mut saved::Settings) {
    settings.font_family = (look.family != DEFAULT_FONT_FAMILY).then(|| look.family.to_string());
    settings.shift_return_meta = Some(look.shift_return_meta);
    settings.option_as_meta = OPTION_AS_META
        .iter()
        .find(|(choice, ..)| *choice == look.option_as_meta)
        .map(|(_, name, _)| name.to_string());
    settings.cursor_style = CURSOR_STYLES
        .iter()
        .find(|(shape, ..)| *shape == look.cursor)
        .map(|(_, name, _)| name.to_string());
    settings.cursor_blink = Some(look.cursor_blink);
    settings.cursor_inactive_style = INACTIVE_CURSORS
        .iter()
        .find(|(style, ..)| *style == look.inactive_cursor)
        .map(|(_, name, _)| name.to_string());
    settings.line_height = Some(look.line_height);
    settings.minimum_contrast_ratio = Some(look.min_contrast);
    settings.terminal_background = look.background.map(crate::terminal_view::hex);
    settings.scrollback = Some(look.scrollback);
    settings.copy_on_select = Some(look.copy_on_select);
    settings.clipboard_write = Some(look.clipboard_write);
    settings.images = Some(look.images);
}
