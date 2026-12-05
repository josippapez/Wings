//! Pane badges, the card a badge opens and the status strip under a pane's terminal.

use super::{RowsTip, STRIP_HEIGHT, card, palette, rows_grid};
use crate::theme::rgba;
use crate::workspace::{NotifyWorkspace, Workspace, plugin_env::ACTION_TIMEOUT};
use crate::{
    page::plugin::ui::{Badge, CountIcon, PaneStatus, StatusItem, Tone},
    theme,
    ui::{
        self, HAIRLINE, Variant,
        behaviors::{Align, DismissReason, bind_layer, popup_on_parent},
    },
};
use gpui::{
    AnyElement, Bounds, BoxShadow, Context, FontWeight, IntoElement, MouseButton, Pixels, Role, SharedString, Task,
    canvas, div, hsla, point, prelude::*, px, relative, rgb,
};

/// A badge's card, open: which badge, and its buttons while one of them waits for the plugin.
pub(in crate::workspace) struct BadgeCard {
    pub(in crate::workspace) pane: usize,
    pub(in crate::workspace) plugin: String,
    /// The button that was clicked and hasn't been answered.
    pub(in crate::workspace) pending: Option<String>,
    /// What the plugin threw in answer to the last click.
    pub(in crate::workspace) error: Option<SharedString>,
    /// Where the pill is, so a click on it isn't also a click outside the card.
    pill: Option<Bounds<Pixels>>,
    /// Gives up on the plugin after `ACTION_TIMEOUT`.
    _timeout: Option<Task<()>>,
}

impl Workspace {
    /// A pane header's badges, by plugin id.
    pub(in crate::workspace) fn badge_pills(&self, pane: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(badges) = self.plugin_ui.badges.get(&pane) else {
            return Vec::new();
        };
        badges
            .iter()
            .map(|(plugin, badge)| {
                let open = self
                    .badge_card
                    .as_ref()
                    .is_some_and(|card| card.pane == pane && card.plugin == *plugin);
                self.badge(pane, plugin, badge, open, cx)
            })
            .collect()
    }

    fn badge(
        &self,
        pane: usize,
        plugin: &str,
        badge: &Badge,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = palette(badge.tone);
        let id = SharedString::from(format!("pane-badge-{pane}-{plugin}"));
        let owner = plugin.to_owned();
        let pill = div()
            .id(id)
            .role(Role::Button)
            .aria_label(badge.label.clone())
            .h(px(24.0))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .rounded_full()
            .border_1()
            .border_color(rgba(colors.ring))
            .bg(rgba(colors.pill))
            .text_color(rgb(colors.text))
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .cursor_pointer()
            .focusable()
            .tab_stop(true)
            .focus_visible(|style| style.border_color(rgb(theme::foreground())))
            .hover(|style| style.bg(rgba(colors.pill + 0x10)))
            .when(open, |pill| pill.bg(rgba(colors.pill + 0x10)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(
                cx.listener(move |this, _, _, cx| this.toggle_badge_card(pane, owner.clone(), cx)),
            )
            // The spinner: a ring, while the plugin refreshes.
            .when(badge.loading, |pill| {
                pill.child(
                    div()
                        .size(px(10.0))
                        .flex_none()
                        .rounded_full()
                        .border_2()
                        .border_color(rgba(colors.ring)),
                )
            })
            .child(
                div()
                    .max_w(px(176.0))
                    .min_w_0()
                    .truncate()
                    .child(badge.label.clone()),
            )
            .children(badge.counts.iter().map(|(kind, value)| {
                let glyph = match kind {
                    CountIcon::Changed => "±",
                    CountIcon::Push => "↑",
                    CountIcon::Pull => "↓",
                };
                div().flex_none().child(format!("{glyph}{value}"))
            }));
        let card = open.then(|| self.badge_card_element(pane, plugin, badge, cx));
        let measure = open.then(|| {
            let entity = cx.entity();
            canvas(
                move |bounds, _, cx| {
                    entity.update(cx, |this, _| {
                        if let Some(card) = &mut this.badge_card {
                            card.pill = Some(bounds);
                        }
                    })
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        });
        div()
            .relative()
            .flex_none()
            .child(pill)
            .children(measure)
            .children(card)
            .into_any_element()
    }

    /// The card under an open badge: its title and rows and its buttons, over everything else and right-aligned to the pill.
    fn badge_card_element(
        &self,
        pane: usize,
        plugin: &str,
        badge: &Badge,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self.badge_card.as_ref();
        let pending = state.and_then(|card| card.pending.clone());
        let error = state.and_then(|card| card.error.clone());
        let busy = pending.is_some();
        let actions = badge.actions.iter().map(|action| {
            let (owner, action_id) = (plugin.to_owned(), action.id.clone());
            let waiting = pending.as_deref() == Some(action.id.as_str());
            let label = SharedString::from(action.label.clone());
            ui::button(
                SharedString::from(format!("badge-action-{pane}-{plugin}-{}", action.id)),
                label.clone(),
                if action.primary {
                    Variant::Default
                } else {
                    Variant::Secondary
                },
                busy,
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .when(waiting, |content| content.child("…"))
                    .child(label),
            )
            .when(!busy, |button| {
                button.on_click(cx.listener(move |this, _, _, cx| {
                    this.run_badge_action(pane, owner.clone(), action_id.clone(), cx)
                }))
            })
        });
        let card = div()
            .id(SharedString::from(format!("badge-card-{pane}-{plugin}")))
            .role(Role::Dialog)
            .aria_label(badge.title.clone().unwrap_or_else(|| badge.label.clone()))
            .w(px(320.0))
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .rounded(px(12.0))
            // The desktop's card is 95% over a blur; without the blur the text behind would show through, so it's solid.
            .bg(rgb(card()))
            .border_1()
            .border_color(rgba(HAIRLINE))
            .shadow(vec![BoxShadow {
                color: hsla(0.0, 0.0, 0.0, 0.4),
                offset: point(px(0.0), px(8.0)),
                blur_radius: px(24.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            .text_size(px(12.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(badge.title.is_some() || badge.subtitle.is_some(), |card| {
                card.child(
                    div()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .children(badge.title.clone().map(|title| {
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::foreground()))
                                .child(title)
                        }))
                        .children(badge.subtitle.clone().map(|subtitle| {
                            div()
                                .truncate()
                                .text_color(rgb(theme::muted_foreground()))
                                .child(subtitle)
                        })),
                )
            })
            .when(!badge.rows.is_empty(), |card| {
                card.child(rows_grid(&badge.rows, true))
            })
            .children(error.map(|error| {
                div()
                    .id(("badge-error", pane))
                    .role(Role::Alert)
                    .text_color(rgb(theme::blocked()))
                    .child(error)
            }))
            .when(!badge.actions.is_empty(), |card| {
                card.child(div().flex().flex_wrap().gap(px(6.0)).children(actions))
            });
        // A press on the pill is its own: it toggles the card.
        let card = bind_layer(
            card,
            cx.listener(|this, reason: &DismissReason, _, cx| {
                let on_pill = this
                    .badge_card
                    .as_ref()
                    .and_then(|card| card.pill)
                    .zip(match reason {
                        DismissReason::OutsidePress(at) => Some(*at),
                        DismissReason::EscapeKey => None,
                    })
                    .is_some_and(|(pill, at)| pill.contains(&at));
                if !on_pill {
                    this.badge_card = None;
                    cx.notify_workspace();
                }
            }),
        );
        // 8pt under the pill, right edge to right edge: the pill's box is the card's parent.
        popup_on_parent(card)
            .align(Align::End)
            .side_offset(8.0)
            .priority(0)
            .layer()
    }

    pub(in crate::workspace) fn toggle_badge_card(
        &mut self,
        pane: usize,
        plugin: String,
        cx: &mut Context<Self>,
    ) {
        let same = self
            .badge_card
            .as_ref()
            .is_some_and(|card| card.pane == pane && card.plugin == plugin);
        self.badge_card = (!same).then_some(BadgeCard {
            pane,
            plugin,
            pending: None,
            error: None,
            pill: None,
            _timeout: None,
        });
        cx.notify_workspace();
    }

    /// A click on a badge's button: the plugin's main hears it with `onAction`, and the card shows the button busy until
    /// every listener has settled, or the error one threw.
    pub(in crate::workspace) fn run_badge_action(
        &mut self,
        pane: usize,
        plugin: String,
        action: String,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self
            .plugins
            .iter()
            .find(|installed| installed.id == plugin)
            .map(|installed| installed.host.clone())
        else {
            return;
        };
        let (answer, answered) = async_channel::bounded(1);
        let give_up = answer.clone();
        let timeout = cx.spawn(async move |_, cx| {
            cx.background_executor().timer(ACTION_TIMEOUT).await;
            let _ = give_up.try_send(Err("The plugin didn't respond".to_owned()));
        });
        if let Some(card) = &mut self.badge_card {
            card.pending = Some(action.clone());
            card.error = None;
            card._timeout = Some(timeout);
        }
        cx.notify_workspace();
        host.send_action(&pane.to_string(), &action, move |result| {
            let _ = answer.try_send(result);
        });
        cx.spawn(async move |this, cx| {
            let Ok(result) = answered.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(card) = this
                    .badge_card
                    .as_mut()
                    .filter(|card| card.pane == pane && card.plugin == plugin)
                {
                    card.pending = None;
                    card._timeout = None;
                    card.error = result.err().map(Into::into);
                }
                cx.notify_workspace();
            });
        })
        .detach();
    }

    /// The strip under a pane's terminal, if a plugin shows something there.
    pub(in crate::workspace) fn status_strip(&self, pane: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let statuses = self.plugin_ui.statuses.get(&pane)?;
        let groups: Vec<AnyElement> = statuses
            .iter()
            .enumerate()
            .flat_map(|(index, (plugin, status))| {
                let dot = (index > 0).then(|| {
                    div()
                        .size(px(3.0))
                        .flex_none()
                        .rounded_full()
                        .bg(rgba(0xffffff33))
                        .into_any_element()
                });
                dot.into_iter()
                    .chain([self.status_group(pane, plugin, status, cx)])
            })
            .collect();
        Some(
            div()
                .id(("pane-status", pane))
                .role(Role::Group)
                .aria_label("Status")
                .h(px(STRIP_HEIGHT))
                .flex_none()
                .flex()
                .flex_wrap()
                .content_start()
                .items_center()
                .gap_x(px(12.0))
                .overflow_hidden()
                .border_t_1()
                .border_color(rgba(HAIRLINE))
                .pl(px(14.0))
                .pr(px(12.0))
                .text_size(px(11.0))
                .children(groups)
                .into_any_element(),
        )
    }

    /// One plugin's items: a button when the status names a page to `open`. Pointing at it shows its `rows`.
    fn status_group(
        &self,
        pane: usize,
        plugin: &str,
        status: &PaneStatus,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (owner, page) = (plugin.to_owned(), status.open.clone());
        let label = status
            .items
            .iter()
            .map(|item| match &item.label {
                Some(label) => format!("{label} {}", item.value),
                None => item.value.clone(),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let rows = status.rows.clone();
        div()
            .id(SharedString::from(format!("pane-status-{pane}-{plugin}")))
            .role(if page.is_some() {
                Role::Button
            } else {
                Role::Group
            })
            .aria_label(label)
            .h(px(STRIP_HEIGHT))
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(12.0))
            .overflow_hidden()
            .whitespace_nowrap()
            .when(page.is_some(), |group| {
                group
                    .cursor_pointer()
                    .focusable()
                    .tab_stop(true)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(page) = &page {
                            this.open_plugin_page(&owner, page, window, cx);
                        }
                    }))
            })
            .when(!rows.is_empty(), |group| {
                group.tooltip(move |_, cx| cx.new(|_| RowsTip(rows.clone())).into())
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(status.items.iter().map(status_item))
            .into_any_element()
    }
}

/// One figure of a status strip: its label, its meter and its value.
fn status_item(item: &StatusItem) -> AnyElement {
    let tone = item.tone.unwrap_or(Tone::Neutral);
    let colors = palette(tone);
    div()
        .h(px(STRIP_HEIGHT))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.0))
        .whitespace_nowrap()
        .children(
            item.label
                .clone()
                .map(|label| div().text_color(rgb(theme::muted_foreground())).child(label)),
        )
        .children(item.percent.map(|percent| {
            div()
                .w(px(40.0))
                .h(px(3.0))
                .flex_none()
                .overflow_hidden()
                .rounded_full()
                .bg(rgba(0xffffff1a))
                .child(
                    div()
                        .h_full()
                        .w(relative((percent / 100.0) as f32))
                        .rounded_full()
                        .bg(rgb(colors.dot)),
                )
        }))
        .child(
            div()
                .text_color(rgb(match item.tone {
                    Some(tone) if tone != Tone::Neutral => colors.text,
                    _ => theme::foreground(),
                }))
                .child(item.value.clone()),
        )
        .into_any_element()
}
