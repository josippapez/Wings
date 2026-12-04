//! The stack of toasts at the window's bottom right: the update toast, the plugin update notices and the notices the
//! system couldn't show. Each rises in, and once it is put away, by a click, a timer or what it announced being done,
//! it is kept as it was last drawn and goes out fading (`motion::toast`), out of the pointer's reach.

use std::cell::{Cell, RefCell};

use gpui::{
    AnyElement, Context, FontWeight, Role, SharedString, Task, Window, div, prelude::*, px, rgb,
};

use crate::{
    theme::{self, rgba},
    ui::motion::{self, Phase},
};

use super::{NotifyWorkspace, Workspace, plugin_manage::Announcement};

/// A toast, with what it says, so it can be drawn after what it came from is gone.
#[derive(Clone)]
pub(super) enum Toast {
    Update {
        version: String,
        notes: String,
    },
    Plugin(Announcement),
    Notice {
        id: usize,
        title: SharedString,
        body: SharedString,
    },
    /// The zoom a step just asked for, in percent.
    Zoom(u32),
}

impl Toast {
    /// Its group, and which one it is in the group: the order they stack in, and what tells one from another.
    fn key(&self) -> (u8, usize) {
        match self {
            Toast::Update { .. } => (0, 0),
            Toast::Plugin(notice) => (1, notice.review.slot()),
            Toast::Notice { id, .. } => (2, *id),
            Toast::Zoom(_) => (3, 0),
        }
    }
}

struct Shown {
    toast: Toast,
    exit: Option<(u64, Task<()>)>,
}

#[derive(Default)]
pub(super) struct Toasts {
    count: Cell<u64>,
    /// The toasts drawn, in the order they stack, and the exit of those put away.
    shown: RefCell<Vec<Shown>>,
    /// The zoom a step just went to, shown until its timer puts it away.
    zoom: RefCell<Option<(u32, Task<()>)>>,
}

#[cfg(test)]
impl Toasts {
    /// The zoom the toast says, while it shows.
    pub(super) fn zoom_shown(&self) -> Option<u32> {
        self.zoom.borrow().as_ref().map(|(percent, _)| *percent)
    }
}

/// How long the zoom shows after a step: long enough to read, short enough for the next step to replace.
const ZOOM_SHOWN: std::time::Duration = std::time::Duration::from_millis(1500);

impl Workspace {
    /// The toasts drawn now, each coming in or on its way out. A toast put away is kept for its exit, and one that
    /// comes back before it is over comes in again.
    fn toasts_now(&self, cx: &mut Context<Self>) -> Vec<(Toast, Phase)> {
        let current = self
            .update_toast_content()
            .into_iter()
            .chain(self.manage.announcements.iter().cloned().map(Toast::Plugin))
            .chain(self.plugin_ui.notices.iter().map(|notice| Toast::Notice {
                id: notice.id,
                title: notice.title.clone(),
                body: notice.body.clone(),
            }))
            .chain(self.exits.toasts.zoom.borrow().as_ref().map(|(percent, _)| Toast::Zoom(*percent)))
            .collect::<Vec<_>>();
        let toasts = &self.exits.toasts;
        let mut shown = toasts.shown.borrow_mut();
        for toast in &mut shown.iter_mut() {
            if !current.iter().any(|now| now.key() == toast.toast.key()) && toast.exit.is_none() {
                toasts.count.set(toasts.count.get() + 1);
                let number = toasts.count.get();
                let timer = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(motion::POPUP_IN).await;
                    let _ = this.update(cx, |this, cx| {
                        let mut shown = this.exits.toasts.shown.borrow_mut();
                        let before = shown.len();
                        shown.retain(|toast| !matches!(toast.exit, Some((n, _)) if n == number));
                        let gone = shown.len() != before;
                        drop(shown);
                        if gone {
                            cx.notify_workspace();
                        }
                    });
                });
                toast.exit = Some((number, timer));
            }
        }
        for toast in current {
            match shown.iter_mut().find(|old| old.toast.key() == toast.key()) {
                Some(old) => *old = Shown { toast, exit: None },
                None => shown.push(Shown { toast, exit: None }),
            }
        }
        shown.sort_by_key(|toast| toast.toast.key());
        shown
            .iter()
            .map(|toast| {
                let phase = toast.exit.as_ref().map_or(Phase::In, |(n, _)| Phase::Out(*n));
                (toast.toast.clone(), phase)
            })
            .collect()
    }

    /// Notifications the system couldn't show, at the bottom right, as an overlay (`ui::cover`). A click puts one away.
    pub(super) fn notices_layer(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let toasts = self.toasts_now(cx);
        if toasts.is_empty() {
            return None;
        }
        // The zoom alone takes no click: a web page under it stays, as under a tooltip, rather than hiding at every step.
        let passive = toasts.iter().all(|(toast, _)| matches!(toast, Toast::Zoom(_)));
        let stack = div()
            .absolute()
            .right(px(16.0))
            // The padding is room for a toast rising in, which the scroll box would clip.
            .bottom(px(8.0))
            .pb(px(8.0))
            .w(px(320.0))
            .max_h(gpui::relative(0.9))
            .id("notification-stack")
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .children(toasts.into_iter().map(|(toast, phase)| {
                let (group, id) = toast.key();
                let card = match &toast {
                    Toast::Update { version, notes } => self.update_toast(version, notes, cx),
                    Toast::Plugin(notice) => self.plugin_update_notice(notice, cx),
                    Toast::Notice { id, title, body } => self.notice_card(*id, title, body, cx),
                    Toast::Zoom(asked) => zoom_card(*asked, crate::ui::zoom::percent(crate::ui::zoom::of(window))),
                };
                motion::toast(group, id, phase, card)
            }));
        Some(if passive { crate::ui::passive_cover(stack).into_any_element() } else { crate::ui::cover(stack).into_any_element() })
    }

    /// Says the zoom a step went to, for a moment: the steps' toast stays put, its number changing.
    pub(super) fn show_zoom(&mut self, cx: &mut Context<Self>) {
        let percent = crate::ui::zoom::percent(crate::ui::zoom::level());
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ZOOM_SHOWN).await;
            let _ = this.update(cx, |this, cx| {
                this.exits.toasts.zoom.take();
                cx.notify_workspace();
            });
        });
        self.exits.toasts.zoom.replace(Some((percent, timer)));
        cx.notify_workspace();
    }

    fn notice_card(
        &self,
        id: usize,
        title: &SharedString,
        body: &SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(("notice", id))
            .role(Role::Alert)
            .aria_label(title.clone())
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(rgba(theme::hairline_strong()))
            .bg(rgba(theme::popover()))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.dismiss_notice(id, cx)))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title.clone()),
            )
            .when(!body.is_empty(), |card| {
                card.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(theme::muted_foreground()))
                        .child(body.clone()),
                )
            })
            .into_any_element()
    }
}

/// The zoom the window draws at, and the one asked for when the window is too small for it (`ui::zoom::fits`).
fn zoom_card(asked: u32, shown: u32) -> AnyElement {
    let title = SharedString::from(format!("Zoom {shown}%"));
    let short = (shown < asked).then(|| SharedString::from(format!("{asked}% needs a larger window")));
    div()
        .id("zoom-toast")
        .role(Role::Status)
        .aria_label(match &short {
            Some(short) => SharedString::from(format!("{title}, {short}")),
            None => title.clone(),
        })
        .p(px(12.0))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .rounded(px(12.0))
        .border_1()
        .border_color(rgba(theme::hairline_strong()))
        .bg(rgba(theme::popover()))
        .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child(title))
        .children(short.map(|short| div().text_size(px(12.0)).text_color(rgb(theme::muted_foreground())).child(short)))
        .into_any_element()
}

#[cfg(feature = "test-support")]
impl Workspace {
    /// Made-up notices for the screenshots: `show` puts two up, `away` puts them away.
    pub fn sample_toasts(&mut self, state: &str, cx: &mut Context<Self>) {
        if state == "away" {
            let ids = self.plugin_ui.notices.iter().map(|notice| notice.id).collect::<Vec<_>>();
            ids.into_iter().for_each(|id| self.dismiss_notice(id, cx));
            return;
        }
        self.show_notice("Plugin reactor: Done".into(), "All 42 checks passed.".into(), cx);
        self.show_notice("Couldn't open the link".into(), "No plugin opens that address.".into(), cx);
    }
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use std::time::Duration;

    use gpui::{TestApp, TestAppWindow};

    use super::*;
    use crate::workspace::{plugin_manage::Review, tests::open_config};

    fn open() -> (TestApp, TestAppWindow<Workspace>) {
        let (app, mut window) = open_config(|_| {});
        pass(&app, &mut window, 500);
        (app, window)
    }

    /// Lets `ms` pass, with the frame that comes after it.
    fn pass(app: &TestApp, window: &mut TestAppWindow<Workspace>, ms: u64) {
        app.advance_clock(Duration::from_millis(ms));
        app.run_until_parked();
        window.update(|_, window, cx| {
            window.simulate_next_frame(cx);
        });
        app.run_until_parked();
        window.draw();
    }

    fn notice(window: &mut TestAppWindow<Workspace>) -> usize {
        window.update(|w, _, cx| w.show_notice("Done".into(), "all green".into(), cx));
        window.draw();
        window.read(|w, _| w.plugin_ui.notices.last().unwrap().id)
    }

    fn kept(window: &TestAppWindow<Workspace>) -> usize {
        window.read(|w, _| w.exits.toasts.shown.borrow().len())
    }

    fn drawn(group: u8, id: usize) -> Option<(f32, f32)> {
        motion::noted(&format!("toast:{group}:{id}"))
    }

    #[test]
    fn a_notice_fades_and_rises_in_and_settles() {
        let (app, mut window) = open();
        motion::forget_noted();
        let id = notice(&mut window);
        let (opacity, offset) = drawn(2, id).expect("it comes in");
        assert!(opacity < 0.05 && offset > 7.0, "clear and below its place: {opacity} {offset}");
        pass(&app, &mut window, 80);
        let (opacity, offset) = drawn(2, id).unwrap();
        assert!(opacity > 0.2 && opacity < 0.98 && offset > 0.0 && offset < 7.0, "partway: {opacity} {offset}");
        for _ in 0..8 {
            pass(&app, &mut window, 40);
        }
        assert_eq!(drawn(2, id), Some((1.0, 0.0)), "in its place");
    }

    #[test]
    fn a_notice_put_away_fades_out_where_it_is_then_goes() {
        let (app, mut window) = open();
        let id = notice(&mut window);
        pass(&app, &mut window, 400);
        motion::forget_noted();
        window.update(|w, _, cx| w.dismiss_notice(id, cx));
        window.draw();
        assert!(window.read(|w, _| w.plugin_ui.notices.is_empty()));
        assert_eq!(kept(&window), 1, "kept for its exit");
        let (opacity, offset) = drawn(2, id).expect("still drawn");
        assert!(opacity > 0.95 && offset == 0.0, "{opacity} {offset}");
        pass(&app, &mut window, 50);
        let (opacity, _) = drawn(2, id).unwrap();
        assert!(opacity > 0.0 && opacity < 0.5, "going: {opacity}");
        assert_eq!(kept(&window), 1);
        pass(&app, &mut window, 60);
        assert_eq!(kept(&window), 0, "gone once its exit is over");
    }

    #[test]
    fn a_notice_that_times_out_goes_out_too() {
        let (app, mut window) = open();
        let id = notice(&mut window);
        pass(&app, &mut window, 8000);
        window.draw();
        assert!(window.read(|w, _| w.plugin_ui.notices.is_empty()));
        assert_eq!(kept(&window), 1, "on its way out");
        assert!(drawn(2, id).is_some());
        pass(&app, &mut window, 150);
        assert_eq!(kept(&window), 0);
    }

    #[test]
    fn a_plugin_update_notice_goes_out_like_a_notice_and_the_stack_keeps_its_order() {
        let (app, mut window) = open();
        window.update(|w, _, cx| {
            w.manage.announcements.push(Announcement {
                title: "Reactor 1.2.0".into(),
                body: "Installed".into(),
                review: Review::Installed("reactor".into()),
            });
            cx.notify();
        });
        window.draw();
        let id = notice(&mut window);
        assert!(drawn(1, 0).is_some());
        pass(&app, &mut window, 400);
        motion::forget_noted();
        window.update(|w, _, cx| {
            w.manage.announcements.clear();
            cx.notify();
        });
        window.draw();
        assert_eq!(kept(&window), 2, "the notice stays, the update notice goes out");
        let (opacity, _) = drawn(1, 0).expect("still drawn");
        assert!(opacity > 0.95);
        assert_eq!(drawn(2, id), Some((1.0, 0.0)), "the notice that stays doesn't come in again");
        pass(&app, &mut window, 150);
        assert_eq!(kept(&window), 1);
    }

    #[test]
    fn under_reduce_motion_a_notice_only_fades() {
        let (mut app, mut window) = open();
        app.update(|cx| cx.set_reduce_motion(true));
        motion::forget_noted();
        let id = notice(&mut window);
        assert_eq!(drawn(2, id).map(|(_, offset)| offset), Some(0.0), "no rise");
        pass(&app, &mut window, 80);
        let (opacity, offset) = drawn(2, id).unwrap();
        assert!(opacity > 0.2 && opacity < 0.98 && offset == 0.0, "{opacity} {offset}");
    }
}
