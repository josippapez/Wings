//! Settings, Appearance, Text and Cursor.

use gpui::{AnyElement, Context, Role, div, prelude::*, px, rgb};

use crate::{
    terminal_view::{CONTRASTS, CURSOR_STYLES, INACTIVE_CURSORS, LINE_HEIGHTS, look},
    theme::{self, rgba},
    ui,
    workspace::Workspace,
};

use super::Choose;

/// Colours offered for a custom terminal background: dark grounds that suit the themes, and one light one.
const TERMINAL_SWATCHES: [(u32, &str); 6] = [
    (0x000000, "Black"),
    (0x17151b, "Plum"),
    (0x1e1e2e, "Indigo"),
    (0x0d1b2a, "Navy"),
    (0x14211a, "Forest"),
    (0xfdf6e3, "Paper"),
];

impl Workspace {
    /// The colour theme and the glass behind the sidebar and title bar.
    pub(super) fn appearance_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        let themes = theme::Theme::ALL
            .map(|theme| {
                let choose: Choose = Box::new(move |this, cx| this.set_appearance(theme, this.prefs.transparent, cx));
                (theme.label().into(), theme == self.prefs.theme, choose)
            })
            .into();
        let custom = look(cx).background;
        let follow: Choose = Box::new(|this, cx| this.set_terminal_background(None, cx));
        // It starts from the colour the terminals have now, so choosing it changes nothing until you pick another.
        let own: Choose = Box::new(|this, cx| this.set_terminal_background(Some(theme::surface()), cx));
        let mut card = vec![
            self.select_row(
                "theme",
                "Theme",
                "The colours of the window, its pages and plugin pages that don't bring their own. Terminals take \
                 its background; their text colours stay their own.",
                themes,
                cx,
            ),
            self.switch_row(
                "follow-system",
                "Follow the system",
                "Shows the Light theme while macOS is in light mode, and the theme chosen above while it is in dark \
                 mode (Wings if that is Light).",
                self.prefs.follow_system,
                |this, on, cx| this.set_follow_system(on, cx),
                cx,
            ),
            self.switch_row(
                "transparent",
                "Transparent sidebar and title bar",
                "Lets what is behind the window show through them, blurred. Turned off, they have a solid \
                 background from the theme.",
                self.prefs.transparent,
                |this, on, cx| this.set_appearance(this.prefs.theme, on, cx),
                cx,
            ),
            self.select_row(
                "terminal-background",
                "Terminal background",
                "Follows the theme, or a colour of your own. Programs that set their own background keep it.",
                vec![
                    ("Follow the theme".into(), custom.is_none(), follow),
                    ("Custom colour".into(), custom.is_some(), own),
                ],
                cx,
            ),
        ];
        if let Some(color) = custom {
            let dialog = self.settings.as_ref().expect("the dialog is open");
            let swatches = div().flex().items_center().gap(px(6.0)).children(TERMINAL_SWATCHES.map(|(swatch, name)| {
                div()
                    .id(name)
                    .role(Role::Button)
                    .aria_label(format!("Terminal background {name}, {}", crate::terminal_view::hex(swatch)))
                    .size(px(20.0))
                    .rounded_full()
                    .cursor_pointer()
                    .bg(rgb(swatch))
                    .border_1()
                    .border_color(rgba(if swatch == color { theme::foreground() << 8 | 0xcc } else { theme::line_strong() }))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_terminal_background(Some(swatch), cx)))
            }));
            card.push(ui::setting_row(
                "Background colour",
                "Pick a swatch, or type #rrggbb and press Enter. Text turns dark on a light background.",
                dialog.background_error.clone(),
                div().flex().items_center().gap(px(12.0)).child(swatches).child(ui::input(dialog.background.clone())),
            ));
        }
        let mut cards = vec![card];
        // The sections plugins add under each project, each shown or hidden everywhere at once. A project's menu turns one
        // off for that project alone.
        let sections: Vec<AnyElement> = self
            .plugins
            .iter()
            .flat_map(|installed| {
                let plugin = &installed.plugin.manifest;
                plugin.contributes.project_sections.iter().map(move |section| {
                    (crate::workspace::project_sections::section_key(&plugin.id, &section.id), section.title.clone(), plugin.name.clone())
                })
            })
            .enumerate()
            .map(|(at, (key, title, plugin))| {
                let on = !self.side.section_hidden(&key);
                ui::setting_row(
                    &title,
                    &format!("From {plugin}. Off hides it under every project."),
                    None,
                    ui::switch(gpui::ElementId::NamedInteger("sidebar-section".into(), at as u64), on)
                        .aria_label(format!("Show {title} in the sidebar"))
                        .children(ui::spot(move || format!("sidebar-section-{at}")))
                        .on_click(cx.listener(move |this, _, _, cx| this.set_section_hidden(&key, on, cx))),
                )
            })
            .collect();
        if !sections.is_empty() {
            cards.push(sections);
        }
        cards
    }

    /// The terminals' font, line height and contrast.
    pub(super) fn text_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        let current = look(cx);
        let family = self
            .settings
            .as_ref()
            .map(|d| (d.family.clone(), d.family_error.clone()));
        let (field, error) = family.expect("the dialog is open");
        let sidebar = crate::workspace::sidebar::text_size(cx);
        vec![vec![
            ui::setting_row(
                "Font family",
                "Tried before the default monospace fonts. Leave empty for the default. Enter applies it.",
                error,
                ui::input(field),
            ),
            self.select_row(
                "sidebar-text",
                "Sidebar text",
                "The size of the project names and the other text in the sidebar.",
                crate::workspace::sidebar::TEXT_SIZES
                    .map(|(size, label)| {
                        let choose: Choose = Box::new(move |this, cx| this.set_sidebar_text(size, cx));
                        (label.into(), size == sidebar, choose)
                    })
                    .into(),
                cx,
            ),
            ui::setting_row(
                "Sidebar style",
                "Projects lists your projects, with the agents under them. Sessions lists every agent in one list.",
                None,
                self.sidebar_style_control(cx),
            ),
            self.select_row(
                "line-height",
                "Line height",
                "Spacing between lines, as a multiple of the font size.",
                Self::look_choices(
                    LINE_HEIGHTS.map(|value| (value, format!("{value:.1}"))),
                    current.line_height,
                    |look, value| look.line_height = value,
                ),
                cx,
            ),
            self.select_row(
                "min-contrast",
                "Minimum contrast",
                "Lightens or darkens text that is hard to read on its background.",
                Self::look_choices(
                    CONTRASTS.map(|(value, label)| (value, label.to_owned())),
                    current.min_contrast,
                    |look, value| look.min_contrast = value,
                ),
                cx,
            ),
        ]]
    }

    /// The cursor's style, whether it blinks, and how it looks in the panes you aren't typing in.
    pub(super) fn cursor_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        let current = look(cx);
        vec![vec![
            self.select_row(
                "cursor-style",
                "Cursor style",
                "The cursor programs get until they set their own.",
                Self::look_choices(
                    CURSOR_STYLES.map(|(shape, _, label)| (shape, label.to_owned())),
                    current.cursor,
                    |look, shape| look.cursor = shape,
                ),
                cx,
            ),
            self.switch_row(
                "cursor-blink",
                "Blink",
                "The cursor turns off and on in the pane you're typing in.",
                current.cursor_blink,
                |this, on, cx| this.set_look(|look| look.cursor_blink = on, cx),
                cx,
            ),
            self.select_row(
                "cursor-inactive",
                "When the pane isn't focused",
                "How the cursor looks in the panes you aren't typing in.",
                Self::look_choices(
                    INACTIVE_CURSORS.map(|(style, _, label)| (style, label.to_owned())),
                    current.inactive_cursor,
                    |look, style| look.inactive_cursor = style,
                ),
                cx,
            ),
        ]]
    }
}
