//! The popover a sidebar's button shows while the pointer rests on it.

use crate::theme::rgba;
use crate::workspace::{NotifyWorkspace, Workspace};
use crate::{
    page::PageView,
    theme,
    ui::{
        self, motion,
        behaviors::{Align, popup_on_parent},
    },
};
use gpui::{
    AnyElement, BoxShadow, Context, Entity, FocusHandle, HoverListenerMode, MouseButton, Role, SharedString,
    Subscription, Task, Window, div, hsla, point, prelude::*, px, rgb,
};
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

/// How long the pointer rests on a sidebar's button before its popover shows, and how long after it leaves the button
/// and the popover before it goes: the desktop's `HoverCardTrigger delay={300} closeDelay={200}`.
const POPOVER_OPEN_DELAY: Duration = Duration::from_millis(300);
const POPOVER_CLOSE_DELAY: Duration = Duration::from_millis(200);
/// How long a hidden popover's page is kept before it is dropped: the desktop's `POPOVER_UNLOAD_MS`.
const POPOVER_UNLOAD: Duration = Duration::from_secs(120);

/// A popover's page and its size in points.
pub(in crate::workspace) type PopoverPage = (Entity<PageView>, (u32, u32));

/// The sidebars' popover pages (`contributes.sidebars[].popover`), by plugin and sidebar id.
#[derive(Default)]
pub(in crate::workspace) struct HoverPopover {
    /// The one shown.
    pub(in crate::workspace) open: Option<(String, String)>,
    /// The pages loaded, shown or kept hidden until they unload, with their size in points.
    pub(in crate::workspace) pages: HashMap<(String, String), PopoverPage>,
    /// Popovers a manifest declares that have no native build.
    pub(in crate::workspace) missing: HashSet<(String, String)>,
    /// The sidebar the pointer was last on, and whether it is over its button and over its popover.
    pub(in crate::workspace) hovered: Option<(String, String)>,
    over: [bool; 2],
    /// Shows or hides it after its delay.
    timer: Option<Task<()>>,
    unload: HashMap<(String, String), Task<()>>,
    /// Held by the shown card, so it knows when a field in its page has the keyboard, and hears when it leaves.
    focus: Option<FocusHandle>,
    focus_out: Option<Subscription>,
}

impl HoverPopover {
    /// Drops what a plugin that stopped showed.
    pub(in crate::workspace) fn forget(&mut self, plugin: &str) {
        if self.open.as_ref().is_some_and(|(open, _)| open == plugin) {
            self.open = None;
            self.timer = None;
        }
        self.pages.retain(|(owner, _), _| owner != plugin);
        self.unload.retain(|(owner, _), _| owner != plugin);
        self.missing.retain(|(owner, _)| owner != plugin);
    }
}

impl Workspace {
    /// The popover page of the sidebar `key` under its button, while it is shown or on its way out.
    pub(in crate::workspace) fn popover_card(&self, key: &(String, String), cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = self.plugin_ui.popover.open.as_ref() == Some(key);
        let phase = self.popover_phase(format!("plugin-popover-{}-{}", key.0, key.1), shown, cx)?;
        let (page, (width, height)) = self.plugin_ui.popover.pages.get(key)?;
        let hovered = key.clone();
        let card = div()
            .id(SharedString::from(format!(
                "plugin-popover-{}-{}",
                key.0, key.1
            )))
            .role(Role::Dialog)
            .w(px(*width as f32))
            .h(px(*height as f32))
            .overflow_hidden()
            .rounded(px(theme::RADIUS))
            .border_1()
            .border_color(rgba(0xece9e41a))
            .bg(rgb(theme::dialog()))
            // shadcn's `shadow-md`.
            .shadow(vec![
                BoxShadow {
                    color: hsla(0.0, 0.0, 0.0, 0.1),
                    offset: point(px(0.0), px(4.0)),
                    blur_radius: px(6.0),
                    spread_radius: px(-1.0),
                    inset: false,
                },
                BoxShadow {
                    color: hsla(0.0, 0.0, 0.0, 0.1),
                    offset: point(px(0.0), px(2.0)),
                    blur_radius: px(4.0),
                    spread_radius: px(-2.0),
                    inset: false,
                },
            ])
            .when_some(self.plugin_ui.popover.focus.as_ref(), |card, focus| {
                card.track_focus(focus)
            })
            // gpui reads a key press as the pointer leaving until it moves again: typing in the popover would close it.
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_hover(cx.listener(move |this, over: &bool, window, cx| {
                this.hover_popover(hovered.clone(), true, *over, window, cx)
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // A press anywhere else closes it, and takes the keyboard from a field in it, as one outside a desktop
            // popover does; one on a menu its page opened over the window, which can reach past the card, doesn't.
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                let popover = &this.plugin_ui.popover;
                let menu = popover.open.as_ref().and_then(|key| popover.pages.get(key));
                if menu.is_some_and(|(page, _)| page.read(cx).shows_menu()) {
                    return;
                }
                if this.popover_has_focus(window, cx) {
                    window.blur(cx);
                }
                this.hide_popover(cx);
            }))
            .child(page.clone())
            .children(ui::spot(|| "plugin-popover".to_owned()));
        Some(motion::with_phase(phase, || {
            // 6pt under the button, right edge to right edge, as the desktop's `align="end" sideOffset={6}`: the
            // button's box is the popover's parent.
            let card = motion::popup("plugin-popover", motion::From::Above, motion::POPUP_IN, card);
            popup_on_parent(card)
                .align(Align::End)
                .side_offset(6.0)
                .priority(0)
                .layer()
        }))
    }

    /// The pointer came onto (`hovered`) or left the button of the sidebar `key`, or its popover (`card`). It shows
    /// after `POPOVER_OPEN_DELAY` over either and goes `POPOVER_CLOSE_DELAY` after leaving both, as Base UI's
    /// `HoverCardTrigger delay={300} closeDelay={200}`; never over its own open sidebar, which shows the same and more.
    /// While a field in it has the keyboard or a menu of its page is open it stays, and goes once that ends with the
    /// pointer away (`popover_focus_left`).
    pub(in crate::workspace) fn hover_popover(
        &mut self,
        key: (String, String),
        card: bool,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.plugin_ui.popover.focus.is_none() {
            let focus = cx.focus_handle();
            self.plugin_ui.popover.focus_out =
                Some(cx.on_focus_out(&focus, window, |this, _, window, cx| {
                    this.popover_focus_left(window, cx)
                }));
            self.plugin_ui.popover.focus = Some(focus);
        }
        let popover = &mut self.plugin_ui.popover;
        if hovered && popover.hovered.as_ref() != Some(&key) {
            popover.hovered = Some(key.clone());
            popover.over = [false; 2];
        }
        if popover.hovered.as_ref() == Some(&key) {
            popover.over[card as usize] = hovered;
        }
        let over = popover.hovered.as_ref() == Some(&key) && popover.over.contains(&true);
        let shown = popover.open.as_ref() == Some(&key);
        if over && (shown || self.right.contains(&key)) {
            popover.timer = None;
        } else if over {
            popover.timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(POPOVER_OPEN_DELAY).await;
                let _ = this.update(cx, |this, cx| this.show_popover(key, cx));
            }));
        } else if shown {
            self.close_popover_later(window, cx);
        } else {
            popover.timer = None;
        }
    }

    /// Closes the popover after `POPOVER_CLOSE_DELAY`, unless by then a field in it has the keyboard or a menu of its
    /// page is open.
    fn close_popover_later(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popover_holds_keyboard(window, cx) {
            self.plugin_ui.popover.timer = None;
            return;
        }
        self.plugin_ui.popover.timer = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(POPOVER_CLOSE_DELAY).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !this.popover_holds_keyboard(window, cx) {
                    this.hide_popover(cx);
                }
            });
        }));
    }

    /// The keyboard left the popover: it goes as it would have when the pointer left, unless the pointer is on it.
    fn popover_focus_left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let popover = &self.plugin_ui.popover;
        let Some(open) = popover.open.as_ref() else {
            return;
        };
        let over = popover.hovered.as_ref() == Some(open) && popover.over.contains(&true);
        if !over {
            self.close_popover_later(window, cx);
        }
    }

    /// Whether the keyboard is in the shown popover.
    fn popover_has_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        let popover = &self.plugin_ui.popover;
        popover.open.is_some()
            && popover
                .focus
                .as_ref()
                .is_some_and(|focus| focus.contains_focused(window, cx))
    }

    /// Whether the shown popover is in use beyond the pointer: a field in it has the keyboard, or its page opened a
    /// menu, which is drawn over the window and can reach past the card.
    fn popover_holds_keyboard(&self, window: &Window, cx: &gpui::App) -> bool {
        let popover = &self.plugin_ui.popover;
        let menu = popover.open.as_ref().and_then(|key| popover.pages.get(key));
        self.popover_has_focus(window, cx)
            || menu.is_some_and(|(page, _)| page.read(cx).shows_menu())
    }

    /// Shows the popover page of the sidebar `key`, loading it the first time or after it was unloaded.
    pub(in crate::workspace) fn show_popover(&mut self, key: (String, String), cx: &mut Context<Self>) {
        if self.right.contains(&key) {
            return;
        }
        if !self.plugin_ui.popover.pages.contains_key(&key) {
            let Some(installed) = self.plugins.iter().find(|installed| installed.id == key.0)
            else {
                return;
            };
            let Some((source, width, height)) = crate::installed::popover(installed, &key.1) else {
                // Declared, with no native build: the button keeps its tooltip.
                self.plugin_ui.popover.missing.insert(key);
                cx.notify_workspace();
                return;
            };
            let host = installed.host.clone();
            let page = cx.new(|cx| PageView::in_plugin_popover(&host, &source, cx));
            self.plugin_ui
                .popover
                .pages
                .insert(key.clone(), (page, (width, height)));
        }
        if self.plugin_ui.popover.open.as_ref() != Some(&key) {
            self.hide_popover(cx);
        }
        let popover = &mut self.plugin_ui.popover;
        popover.unload.remove(&key);
        if let Some((page, _)) = popover.pages.get(&key) {
            page.read(cx).set_visible(true);
        }
        popover.open = Some(key);
        cx.notify_workspace();
    }

    /// Hides the popover that is shown. Its page stays, out of view, for `POPOVER_UNLOAD` so it shows again at once, and
    /// is then dropped: the next show loads it again.
    pub(in crate::workspace) fn hide_popover(&mut self, cx: &mut Context<Self>) {
        let popover = &mut self.plugin_ui.popover;
        popover.timer = None;
        let Some(key) = popover.open.take() else {
            return;
        };
        if let Some((page, _)) = popover.pages.get(&key) {
            page.read(cx).set_visible(false);
        }
        let unloaded = key.clone();
        popover.unload.insert(
            key,
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(POPOVER_UNLOAD).await;
                let _ = this.update(cx, |this, _| {
                    let popover = &mut this.plugin_ui.popover;
                    if popover.open.as_ref() != Some(&unloaded) {
                        popover.pages.remove(&unloaded);
                    }
                    popover.unload.remove(&unloaded);
                });
            }),
        );
        cx.notify_workspace();
    }
}
