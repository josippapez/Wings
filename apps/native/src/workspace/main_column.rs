//! The main column: the project bar and the active tab's body under it, with the terminals of the tab on screen.

use gpui::{AnyElement, Context, SharedString, StyleRefinement, Window, canvas, div, prelude::*, rgb};

use crate::{theme, ui};

use super::{Active, QUICK, Workspace, diff, pane_card, views};

/// How far inside the main column a tab's content holds off its edges: none, it runs flat edge to edge.
const CARD_INSET: f32 = 0.0;

/// A tab's body, a page or the panes: flat on the canvas under the project bar, edge to edge. The project bar's own line
/// is its top edge.
fn page_card(page: impl IntoElement) -> AnyElement {
    page_card_over(page, None)
}

/// `page_card`, with the slot of the backdrop the page asks for (`ui::backdrop_slot`) under the page in place of the
/// ground.
fn page_card_over(page: impl IntoElement, backdrop: Option<AnyElement>) -> AnyElement {
    div()
        .relative()
        .children(ui::spot(|| "page-card".into()))
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .when(backdrop.is_none(), |card| card.bg(rgb(theme::surface())))
        .children(backdrop)
        .child(page)
        .into_any_element()
}

impl Workspace {
    /// The project bar and the active tab's content under it, drawn as a piece of its own (`parts`).
    pub(super) fn main_part(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let viewport = window.viewport_size().width;
        let main_width = self.main_width(viewport);
        // The panes' share: the main column less the diff docked beside the tab.
        let docked = match self.diff_shown() {
            Some(diff::Shown::Docked) => self.diff_width(viewport),
            _ => 0.0,
        };
        let tab_width = (main_width - docked - 2.0 * CARD_INSET).max(0.0);
        let body: AnyElement = if self.welcome {
            self.welcome(cx)
        } else if self.chat_blank() {
            self.chat_blank_state(cx)
        } else {
            match self.shown.active {
                Active::Terminal(id) => match self.shown.terminals.iter().find(|tab| tab.id == id) {
                    Some(tab) => {
                        let entity = cx.entity();
                        let measure = canvas(
                            move |bounds, _, cx| {
                                entity.update(cx, |this, _| this.area = Some(bounds))
                            },
                            {
                                let entity = cx.entity();
                                move |_, _, window, _| {
                                    ui::window_drag(
                                        window,
                                        &entity,
                                        |this, event, _, cx| {
                                            if event.dragging() {
                                                this.drag_to(event.position, cx)
                                            }
                                        },
                                        |this, _, cx| {
                                            if this.drag.take().is_some() {
                                                this.save(cx);
                                            }
                                        },
                                    );
                                }
                            },
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full();
                        let alone = if self.chat_terminal() == Some(id) { self.chat_terminal_card(tab) } else { None };
                        let layout = match (alone, tab.zoomed) {
                            (Some(alone), _) => alone,
                            (None, Some(pane)) => self.pane_card(pane, true, true, tab_width, gpui::Corners::all(pane_card::ROUND), cx),
                            (None, None) => self.layout_element(
                                tab.id,
                                &tab.layout,
                                &mut Vec::new(),
                                tab.focused,
                                &self.floating_in(&tab.layout),
                                tab_width,
                                gpui::Corners::all(pane_card::ROUND),
                                cx,
                            ),
                        };
                        // The panes share their lines, in one card as a page tab's.
                        page_card(div().relative().size_full().child(layout).child(measure))
                    }
                    None => div().into_any_element(),
                },
                Active::Plugin(id) => match self.shown.plugin_tabs.iter().find(|tab| tab.id == id) {
                    // Kept as last drawn until the page changes, so a busy terminal doesn't rebuild it every frame. Over the
                    // backdrop the page asks for once the window has the layer that draws it (`parts`), at the card's
                    // radius less its border.
                    Some(tab) => {
                        let backdrop = tab.page.read(cx).backdrop().filter(|_| self.parts.is_some());
                        // On screen unless a terminal fills the area in its place: its spinners turn in the window's
                        // layer for them then (`render`), and a step of them no longer draws the whole page again.
                        if self.loose_page().is_none() {
                            ui::place_view(tab.page.entity_id(), window.window_handle().window_id());
                        }
                        let card = page_card_over(
                            tab.page
                                .clone()
                                .cached(StyleRefinement::default().size_full()),
                            backdrop.map(|(kind, palette)| {
                                ui::backdrop_slot(format!("tab-{}", tab.id), kind, palette, 0.0).into_any_element()
                            }),
                        );
                        // The tab's focus is its button in the strip, which Chat doesn't draw: there the page holds it,
                        // so Cmd-W and the other shortcuts still reach the window with the page on screen.
                        if self.view() == views::View::Chat {
                            div().size_full().track_focus(&tab.focus).child(card).into_any_element()
                        } else {
                            card
                        }
                    }
                    None => div().into_any_element(),
                },
                // As a plugin page's, its focus is its button in the strip, which Chat doesn't draw.
                Active::Project if self.view() == views::View::Chat => div()
                    .size_full()
                    .track_focus(&self.project_page_focus)
                    .children(self.shown.project_page.clone().map(page_card))
                    .into_any_element(),
                Active::Project => match &self.shown.project_page {
                    Some(page) => page_card(page.clone()),
                    None => div().into_any_element(),
                },
                Active::Issues => page_card(self.issues.clone()),
            }
        };
        let dock = self.diff_dock(window.viewport_size().width, cx);
        let rail = (self.tabs_rail_width(main_width) > 0.0).then(|| self.tabs_rail(cx));
        // In the page's head, which is in the window's top row (`chat_head`), Wings draws Open in <editor> at its end.
        let open_in = if self.chat_head(cx) && self.loose_page().is_none() { self.head_open_in(window, cx) } else { None };
        // And, unless it is a chat's, which draws its own, Wings' dot, pill and project name at the head's start.
        let head_start = if self.chat_head(cx) && self.loose_page().is_none() { self.head_start(window, cx) } else { None };
        div()
            .size_full()
            .flex()
            .flex_col()
            // In Chat the title bar carries it, so the page runs the full height.
            .when(!self.welcome && self.view() == views::View::Terminals, |column| {
                column.child(self.project_bar(main_width, false, cx))
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    // At the main column's left edge, on every page of the Chat view.
                    .children(rail)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            // The terminal filling the area stands in for the tab, so the tab is out of sight, not just
                            // under it: laid out at its size, but not painted or clickable.
                            .child(self.fade_in(
                                div()
                                    .size_full()
                                    .when(self.loose_page().is_some(), |tab| tab.invisible())
                                    .child(body),
                                cx,
                            ))
                            .children(open_in)
                            .children(head_start)
                            // The terminals floating over the tab draw at this slot in the window's quick layer, over
                            // the panes' terminals (`render`).
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .size_full()
                                    .child(ui::slot(QUICK, QUICK, None)),
                            ),
                    )
                    // Beside the tab, as the desktop's `diff` panel in the same group as its tabs.
                    .children(dock),
            )
            .into_any_element()
    }

    /// The terminals of the tab on screen, each at the slot its pane's card leaves in the main column
    /// (`pane_card::TERMINALS`). Each is drawn again only when it changes, which no longer draws the main column again.
    /// None while a terminal fills the area in place of the tab, as the tab isn't painted then.
    pub(super) fn tab_terminals(&self, cx: &gpui::App) -> Vec<(SharedString, AnyElement)> {
        let Active::Terminal(id) = self.shown.active else {
            return Vec::new();
        };
        let Some(tab) = self.shown.terminals.iter().find(|tab| tab.id == id) else {
            return Vec::new();
        };
        if self.welcome || self.loose_page().is_some() {
            return Vec::new();
        }
        self.card_panes(tab)
            .into_iter()
            .filter_map(|pane| {
                let view = self.panes.get(&pane)?.view.as_ref().ok()?;
                // Named after its pane, as the card around it is: drawn in its own layer, the terminal is no longer
                // inside the card's group, and a screen reader would lose which pane it is.
                let terminal = div()
                    .id(("terminal-pane", pane))
                    .size_full()
                    .role(gpui::Role::Group)
                    .aria_label(self.pane_title(pane, cx))
                    .child(match self.rising_terminal(pane, cx) {
                        Some(rise) => rise.cached(StyleRefinement::default().size_full()).into_any_element(),
                        None => view.clone().cached(StyleRefinement::default().size_full()).into_any_element(),
                    })
                    .into_any_element();
                Some((pane_card::terminal_slot(pane), terminal))
            })
            .collect()
    }
}
