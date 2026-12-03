//! The interface's fonts: Geist for the interface, Geist Mono for code shown in it (SIL OFL 1.1, assets/fonts/OFL.txt).
//! Terminals keep their own family (`terminal_view::DEFAULT_FONT_FAMILY`, or the one chosen in Settings).
//!
//! Only the weights the app draws are embedded: Regular, Medium, SemiBold and Bold, and Italic (with Bold Italic) for markdown
//! and syntax colours. GPUI picks the nearest face for any other weight.

use std::borrow::Cow;

use gpui::App;

pub const SANS: &str = "Geist";
pub const MONO: &str = "Geist Mono";

const FILES: [&[u8]; 11] = [
    include_bytes!("../assets/fonts/Geist-Regular.ttf"),
    include_bytes!("../assets/fonts/Geist-Medium.ttf"),
    include_bytes!("../assets/fonts/Geist-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Geist-Bold.ttf"),
    include_bytes!("../assets/fonts/Geist-Italic.ttf"),
    // Markdown can be bold and italic at once.
    include_bytes!("../assets/fonts/Geist-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/GeistMono-Regular.ttf"),
    include_bytes!("../assets/fonts/GeistMono-Medium.ttf"),
    include_bytes!("../assets/fonts/GeistMono-SemiBold.ttf"),
    include_bytes!("../assets/fonts/GeistMono-Bold.ttf"),
    include_bytes!("../assets/fonts/GeistMono-Italic.ttf"),
];

/// Adds the fonts to the text system. Once at startup, before the first window opens.
pub fn load(cx: &App) {
    if let Err(error) = cx.text_system().add_fonts(FILES.iter().map(|bytes| Cow::Borrowed(*bytes)).collect()) {
        eprintln!("Couldn't load the interface fonts: {error}");
    }
}
