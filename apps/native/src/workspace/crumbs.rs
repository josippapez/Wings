//! Breadcrumbs in the Chat view: a tab a page opened beside itself (`openView` with `after: "self"`, as a chat opens an
//! artifact or a subagent) leads back to its opener, so the way back is on screen and one click away.
//!
//! A page without a head has them in the project bar, in the title row: the project's name, the tabs it was opened
//! from, and this tab as plain text. A page with a head keeps its own title as the last crumb, and Wings draws the
//! tabs before it at the head's start (`head_crumbs`), with room reserved through `HeadPlace::left`. Terminals has a tab
//! strip, so no crumbs. They are worked out when the title bar or the main column draws, nothing on a timer.

use gpui::{AnyElement, Context, SharedString, Window, div, prelude::*, px, rgb};

use crate::{
    icons::{Icon, icon},
    theme, ui,
};

use super::{Active, Workspace, title_bar::TITLE_BAR_HEIGHT, views::View};

/// How many tabs the trail shows before the older ones go into one "…" crumb.
const MOST_ANCESTORS: usize = 3;
/// A crumb button's height, the bar's other buttons' height.
const CRUMB_HEIGHT: f32 = 26.0;
/// A crumb's padding on each side, and its text's size.
const CRUMB_PAD: f32 = 8.0;
const CRUMB_TEXT: f32 = 12.5;
/// A crumb's width limits: the longest a title takes, the least a narrow bar squeezes it to, and the "…" crumb's.
pub(super) const CRUMB_MAX: f32 = 200.0;
pub(super) const CRUMB_MIN: f32 = 60.0;
const MORE_WIDTH: f32 = 30.0;
/// What a letter of 12.5 point text takes, as the bar counts it.
const CRUMB_LETTER: f32 = 6.4;
/// The chevron between crumbs, and the gap each side of it.
const CHEVRON: f32 = 12.0;
const CHEVRON_GAP: f32 = 2.0;
/// The share of the main column Wings' crumbs before a page's head may take.
const HEAD_SHARE: f32 = 0.3;
/// What a headed page keeps of its head's row for its own title and buttons, besides Open in, in points.
const HEAD_KEEPS: f32 = 210.0;
/// The longest the shown tab's own title is in the project bar.
const CURRENT_MAX: f32 = 280.0;

/// One tab in the trail.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Crumb {
    /// The tab a click shows.
    pub(super) tab: usize,
    pub(super) label: SharedString,
    /// The "…" that stands for the older tabs.
    pub(super) more: bool,
}

impl Crumb {
    /// What the crumb takes in a head, before it is made to fit.
    fn natural(&self) -> f32 {
        if self.more {
            return MORE_WIDTH;
        }
        (self.label.chars().count() as f32 * CRUMB_LETTER + 2.0 * CRUMB_PAD).clamp(CRUMB_MIN, CRUMB_MAX)
    }

    fn least(&self) -> f32 {
        if self.more { MORE_WIDTH } else { CRUMB_MIN }
    }
}

/// What a crumb and the chevron after it take together.
fn slot(width: f32) -> f32 {
    width + CHEVRON + 2.0 * CHEVRON_GAP
}

/// The crumbs' widths in a head with `budget` points for them, dropping the oldest while the rest can't fit even at
/// their least, and cutting the longest first. Each crumb keeps its tab.
pub(super) fn fit_head(mut crumbs: Vec<Crumb>, budget: f32) -> (Vec<Crumb>, Vec<f32>) {
    while crumbs.len() > 1 && crumbs.iter().map(|crumb| slot(crumb.least())).sum::<f32>() > budget {
        crumbs.remove(0);
    }
    let mut widths: Vec<f32> = crumbs.iter().map(Crumb::natural).collect();
    for _ in 0..crumbs.len() {
        let excess = widths.iter().map(|width| slot(*width)).sum::<f32>() - budget;
        if excess <= 0.5 {
            break;
        }
        let room: Vec<usize> = (0..widths.len()).filter(|i| widths[*i] > crumbs[*i].least() + 0.1).collect();
        if room.is_empty() {
            break;
        }
        let cut = excess / room.len() as f32;
        for i in room {
            widths[i] = (widths[i] - cut).max(crumbs[i].least());
        }
    }
    (crumbs, widths)
}

/// What the project bar needs for the trail beside the project's name, so `bar_plan` leaves it room: each crumb at its
/// least, with the chevron before it, and the shown tab's title after them.
pub(super) fn trail_reserve(ancestors: &[Crumb]) -> f32 {
    if ancestors.is_empty() {
        return 0.0;
    }
    let before: f32 = ancestors.iter().map(|crumb| slot(crumb.least())).sum();
    before + slot(CRUMB_MIN)
}

fn chevron() -> AnyElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .child(icon(Icon::ChevronRight, CHEVRON, theme::muted_foreground()).opacity(0.6))
        .into_any_element()
}

impl Workspace {
    /// The tabs the shown one was opened from, the oldest first, in the Chat view. A tab that closed ends the trail: what
    /// it opened has no way back through it.
    fn ancestors(&self) -> Vec<Crumb> {
        if self.view() != View::Chat || self.welcome || self.chat_blank() {
            return Vec::new();
        }
        let Active::Plugin(shown) = self.shown.active else { return Vec::new() };
        let mut trail = Vec::new();
        let mut at = self.shown.plugin_tabs.iter().find(|tab| tab.id == shown);
        while let Some(opener) = at.and_then(|tab| tab.opener) {
            let Some(tab) = self.shown.plugin_tabs.iter().find(|tab| tab.id == opener) else { break };
            if tab.id == shown || trail.len() >= 32 {
                break;
            }
            trail.push(Crumb { tab: tab.id, label: tab.label(), more: false });
            at = Some(tab);
        }
        trail.reverse();
        trail
    }

    #[cfg(all(test, feature = "test-support"))]
    pub(super) fn ancestors_for_test(&self) -> Vec<usize> {
        self.ancestors().iter().map(|crumb| crumb.tab).collect()
    }

    /// The trail as drawn: at most three tabs, the older ones behind a "…" that shows the oldest of them.
    pub(super) fn crumbs(&self) -> Vec<Crumb> {
        let mut trail = self.ancestors();
        if trail.len() > MOST_ANCESTORS {
            let hidden = trail.len() - MOST_ANCESTORS;
            let oldest = trail[0].tab;
            trail.drain(..hidden);
            trail.insert(0, Crumb { tab: oldest, label: "…".into(), more: true });
        }
        trail
    }

    /// The shown tab's own title, the last crumb.
    pub(super) fn crumb_current(&self) -> Option<SharedString> {
        let Active::Plugin(shown) = self.shown.active else { return None };
        self.shown.plugin_tabs.iter().find(|tab| tab.id == shown).map(|tab| tab.label())
    }

    /// A crumb button: ghost, a hover fill, the title cut with an ellipsis. A click shows its tab, which the history
    /// keeps, so Back goes where it was.
    fn crumb_button(&self, crumb: &Crumb, width: Option<f32>, cx: &mut Context<Self>) -> AnyElement {
        let tab = crumb.tab;
        let label = crumb.label.clone();
        let tip = if crumb.more { SharedString::from(format!("Older: {}", self.tab_label_of(tab))) } else { label.clone() };
        div()
            .id(("crumb", tab))
            .children(ui::spot(|| format!("crumb:{tab}")))
            .role(gpui::Role::Button)
            .aria_label(tip.clone())
            .h(px(CRUMB_HEIGHT))
            .px(px(CRUMB_PAD))
            .flex()
            .items_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .text_size(px(CRUMB_TEXT))
            .text_color(rgb(theme::secondary_foreground()))
            .hover(|style| ui::material::hovered(style).text_color(rgb(theme::foreground())))
            .tooltip(ui::tooltip(tip, None))
            .when_some(width, |button, width| button.w(px(width)).flex_none())
            .when(width.is_none(), |button| {
                button.flex_shrink(1.0).min_w(px(if crumb.more { MORE_WIDTH } else { CRUMB_MIN })).max_w(px(CRUMB_MAX))
            })
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| this.show(Active::Plugin(tab), window, cx)))
            .child(div().min_w_0().truncate().child(label))
            .into_any_element()
    }

    fn tab_label_of(&self, id: usize) -> SharedString {
        self.shown.plugin_tabs.iter().find(|tab| tab.id == id).map(|tab| tab.label()).unwrap_or_default()
    }

    /// The tabs the project bar's trail shows in a bar `width` wide after a name `name` wide: the oldest give way while the
    /// rest, each at its least, would take over three fifths of the bar.
    pub(super) fn bar_crumbs(&self, width: f32, name: f32) -> Vec<Crumb> {
        let mut crumbs = self.crumbs();
        if self.crumb_current().is_none() {
            return Vec::new();
        }
        while crumbs.len() > 1 && trail_reserve(&crumbs) > width * 0.6 - name {
            crumbs.remove(0);
        }
        crumbs
    }

    /// The trail for the project bar, after the project's name: each tab it was opened from as a button, then the shown
    /// tab as plain text. Empty without a trail.
    pub(super) fn bar_trail(&self, ancestors: &[Crumb], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(current) = self.crumb_current().filter(|_| !ancestors.is_empty()) else { return Vec::new() };
        let mut parts: Vec<AnyElement> = Vec::new();
        for crumb in ancestors {
            parts.push(chevron());
            parts.push(self.crumb_button(crumb, None, cx));
        }
        parts.push(chevron());
        parts.push(
            div()
                .id("crumb-current")
                .children(ui::spot(|| "crumb-current".into()))
                .h(px(CRUMB_HEIGHT))
                .px(px(CRUMB_PAD))
                .flex()
                .items_center()
                .flex_shrink(1.0)
                .min_w(px(CRUMB_MIN))
                .max_w(px(CURRENT_MAX))
                .text_size(px(CRUMB_TEXT))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(theme::foreground()))
                .child(div().min_w_0().truncate().child(current))
                .into_any_element(),
        );
        vec![
            div()
                .id("crumb-trail")
                .min_w_0()
                .flex_shrink(1.0)
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(CHEVRON_GAP))
                .children(parts)
                .into_any_element(),
        ]
    }

    /// The tabs before a headed page's title, fitted into the head's start, with the width they take there: their
    /// buttons and the chevron after each. None when the page has no head or no opener.
    fn head_trail(&self, window: &Window) -> Option<(Vec<Crumb>, Vec<f32>, f32)> {
        let crumbs = self.crumbs();
        if crumbs.is_empty() {
            return None;
        }
        let base = self.head_base(window);
        let main = self.main_width(window.viewport_size().width);
        // The page's own head keeps what it needs (its title, buttons and Open in); a head with no room over that for
        // even one crumb shows none, and Back is still there.
        let room = main - base;
        let open_in = self.head_open_in_reserve(window);
        let budget = (room * HEAD_SHARE).min(room - HEAD_KEEPS - open_in);
        if budget < slot(CRUMB_MIN) {
            return None;
        }
        let (crumbs, widths) = fit_head(crumbs, budget);
        let total = crumbs.iter().zip(&widths).map(|(_, width)| slot(*width)).sum();
        Some((crumbs, widths, total))
    }

    /// Where the head's first content would start with no crumbs: after the floating nav cluster, or the plain inset.
    fn head_base(&self, window: &Window) -> f32 {
        if self.docked() { 0.0 } else { self.nav_width(window) }
    }

    /// How much of the head's start the crumbs take, for `HeadPlace::left`: what the page keeps clear of, besides the
    /// nav cluster it already counts. The page starts its content `left + 8` in, or 14 with nothing there.
    pub(super) fn head_crumbs_reserve(&self, window: &Window) -> f32 {
        match self.head_trail(window) {
            Some((_, _, total)) => total + if self.head_base(window) > 0.0 { 0.0 } else { 6.0 },
            None => 0.0,
        }
    }

    /// Wings' crumbs over the start of a page's head, in the title row's height, ending where the page's title starts.
    pub(super) fn head_crumbs(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (crumbs, widths, _) = self.head_trail(window)?;
        let base = self.head_base(window);
        let start = if base > 0.0 { base + 8.0 } else { 14.0 };
        let mut parts: Vec<AnyElement> = Vec::new();
        for (crumb, width) in crumbs.iter().zip(&widths) {
            parts.push(self.crumb_button(crumb, Some(*width), cx));
            parts.push(chevron());
        }
        Some(
            div()
                .id("head-crumbs")
                .absolute()
                .top_0()
                .left(px(start))
                .h(px(TITLE_BAR_HEIGHT))
                .flex()
                .items_center()
                .gap(px(CHEVRON_GAP))
                .children(parts)
                .into_any_element(),
        )
    }
}
