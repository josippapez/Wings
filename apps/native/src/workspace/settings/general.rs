//! Settings, General.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, rgb};

use crate::{
    theme,
    ui,
    workspace::{Workspace, shortcut_label},
};

use super::{Choice, Choose, Prefs};

/// A select's choices from the tabs offered: each with its label, `chosen` marked, and `set` putting the key in the prefs.
fn tab_choices(tabs: Vec<(String, String)>, chosen: &str, set: fn(&mut Prefs, String)) -> Vec<Choice> {
    tabs.into_iter()
        .map(|(key, label)| {
            let selected = key == chosen;
            let choose: Choose = Box::new(move |this, cx| {
                let key = key.clone();
                this.set_prefs(|prefs| set(prefs, key), cx)
            });
            (label.into(), selected, choose)
        })
        .collect()
}

/// `saved` when it is one of the tabs offered, else the terminal.
fn offered_or_terminal<'a>(tabs: &[(String, String)], saved: &'a str) -> &'a str {
    if tabs.iter().any(|(key, _)| key == saved) { saved } else { "terminal" }
}

impl Workspace {
    /// What the + button opens, a project's first tab, and whether terminals outlive Wings.
    pub(super) fn general_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        let mut tabs: Vec<(String, String)> = vec![
            ("terminal".into(), "Terminal".into()),
            ("ask".into(), "Choose each time".into()),
            ("project".into(), "Project page".into()),
        ];
        for installed in &self.plugins {
            for page in installed.pages.iter().filter(|page| page.new_tab) {
                tabs.push((format!("{}:{}", installed.id, page.id), page.title.clone()));
            }
        }
        let new_tab = tab_choices(
            tabs.clone(),
            offered_or_terminal(&tabs, &self.prefs.new_tab),
            |prefs, key| prefs.new_tab = key,
        );
        let firsts: Vec<(String, String)> = tabs.into_iter().filter(|(key, _)| key != "ask").collect();
        let first = offered_or_terminal(&firsts, &self.prefs.project_opens);
        let opens = tab_choices(firsts, first, |prefs, key| prefs.project_opens = key);
        let mut cards = vec![vec![
            self.select_row(
                "new-tab-page",
                "New tab button opens",
                format!(
                    "What the + button does: open a terminal or the Project page, choose each time from the \
                     menu, or open a plugin page. Plugin pages that can open as a new tab show here and in the \
                     menu next to the button. {} always opens a terminal.",
                    shortcut_label("T", false)
                ),
                new_tab,
                cx,
            ),
            self.select_row(
                "new-project-opens",
                "Projects open with",
                "The first tab of a project that has no tabs open, like one you just added.",
                opens,
                cx,
            ),
            self.select_row(
                "update-channel",
                "Updates",
                "Stable offers each release once it's out. Preview also offers the newest preview, a release that \
                 comes out earlier to try what's next, and may still change.",
                [(crate::updater::Channel::Stable, "Stable"), (crate::updater::Channel::Preview, "Preview")]
                    .into_iter()
                    .map(|(channel, label)| {
                        let choose: Choose =
                            Box::new(move |this, cx| this.set_prefs(|prefs| prefs.update_channel = channel, cx));
                        (label.into(), channel == self.prefs.update_channel, choose)
                    })
                    .collect(),
                cx,
            ),
        ]];
        if cfg!(unix) {
            let mut card = vec![self.switch_row(
                "terminal-server",
                "Keep terminals running when Wings quits",
                "New terminals run in a background process, so what runs in them keeps going when Wings \
                 quits or updates, and is there when Wings opens again. Changing this applies to new \
                 terminals. Turned off, new terminals end when Wings quits; ones already running in the \
                 background keep running until you close them.",
                self.terminal_server_on(),
                |this, on, cx| this.set_terminal_server(on, cx),
                cx,
            )];
            card.extend(self.disk_access_row(cx));
            #[cfg(unix)]
            card.extend(self.server_rows(cx));
            cards.push(card);
        }
        cards.push(vec![
            div()
                .px(px(16.0))
                .pt(px(12.0))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::muted_foreground()))
                .child("Feature previews")
                .into_any_element(),
            ui::setting_row(
                "Chat and Terminals views",
                "A switch in the title bar between a full-height chat view and today's tabs.",
                None,
                ui::switch("preview-views", self.prefs.preview_views).on_click(cx.listener({
                    let on = self.prefs.preview_views;
                    move |this, _, window, cx| this.set_preview_views(!on, window, cx)
                })),
            ),
        ]);
        cards
    }
}
