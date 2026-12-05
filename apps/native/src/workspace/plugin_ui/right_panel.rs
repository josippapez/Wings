//! The panel on the right, with the open sidebar's page, and its slide.

use crate::theme::rgba;
use crate::ui::{HAIRLINE, motion};
use crate::workspace::{NotifyWorkspace, Workspace};
use gpui::{AnyElement, Context, ElementId, IntoElement, Pixels, Role, Task, div, prelude::*, px};
use std::time::Duration;

/// The panel on the right sliding open or shut.
#[derive(Default)]
pub(in crate::workspace) struct RightSlide {
    /// Whether it was open in the last render, from the first one on.
    open: Option<bool>,
    /// The sidebars it shows, kept while it slides shut.
    shown: crate::workspace::right_stack::Stack,
    /// The share of its width it takes, while it slides.
    share: Option<motion::Transition>,
    /// Tells one slide from the next, so each starts over.
    count: u64,
    timer: Option<Task<()>>,
}

impl Workspace {
    /// The panel on the right, with the open sidebar's page, or nothing while none is open. Opening or closing it
    /// slides it, as the desktop's right panel does, its page narrowing with it down to its 250px and clipped below;
    /// moving from one sidebar to another doesn't.
    pub(in crate::workspace) fn right_panel(
        &mut self,
        viewport: Pixels,
        window: gpui::WindowId,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let now = cx.background_executor().now();
        let open = !self.right.is_empty();
        let reduced = motion::reduced(cx);
        let slide = &mut self.plugin_ui.right_slide;
        if open && slide.shown != self.right {
            slide.shown = self.right.clone();
        }
        match slide.open {
            // The first placement, as the window opens, doesn't slide.
            None => slide.open = Some(open),
            Some(was) if was != open => {
                slide.open = Some(open);
                let duration = if reduced {
                    Duration::ZERO
                } else {
                    motion::SLIDE
                };
                let from = slide
                    .share
                    .unwrap_or(motion::Transition::at(if was { 1.0 } else { 0.0 }, now));
                let share = from.retarget(
                    if open { 1.0 } else { 0.0 },
                    duration,
                    motion::EASE_SLIDE,
                    now,
                );
                slide.share = Some(share);
                slide.count += 1;
                let count = slide.count;
                slide.timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(share.duration()).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.plugin_ui.right_slide.count == count {
                            this.plugin_ui.right_slide.share = None;
                            cx.notify_workspace();
                        }
                    });
                }));
            }
            Some(_) => {}
        }
        let share = slide.share;
        if !open && share.is_none() {
            slide.shown.clear();
        }
        // A file page lives while the panel holds it, or slides shut with it.
        if open || share.is_none() {
            self.forget_closed_files();
        }
        let slide = &mut self.plugin_ui.right_slide;
        let count = slide.count;
        let shown = slide.shown.clone();
        let pages = self.right_pages(&shown, window, cx)?;
        let title = match shown.only() {
            Some(key) if super::file_of(key).is_some() => {
                super::file_of(key).and_then(|file| file.file_name().map(|name| name.to_string_lossy().into_owned())).unwrap_or_default()
            }
            Some((plugin, sidebar)) => self
                .sidebar_pages
                .get(&(plugin.clone(), sidebar.clone()))
                .and_then(|page| page.read(cx).header_title())
                .or_else(|| {
                    self.plugins
                        .iter()
                        .find(|installed| installed.id == *plugin)
                        .and_then(|installed| installed.sidebars.iter().find(|page| page.id == *sidebar))
                        .map(|page| page.title.clone())
                })
                .unwrap_or_else(|| "Sidebar".to_owned()),
            None => "Sidebars".to_owned(),
        };
        let width = self.right_width(viewport);
        let panel = div()
            .id("right-sidebar")
            .role(Role::Complementary)
            .aria_label(title.clone())
            .relative()
            .min_w(px(crate::workspace::right_edge::MIN_WIDTH))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            // Flush with the main column, with one line between them.
            .border_l_1()
            .border_color(rgba(HAIRLINE))
            .child(pages);
        let panel = panel.child(self.right_resize_edge(cx));
        let Some(share) = share else {
            return Some(panel.w(px(width)).into_any_element());
        };
        let clip = div().flex_none().h_full().overflow_hidden();
        Some(
            motion::tween(
                clip,
                ElementId::NamedInteger("right-slide".into(), count),
                share.duration(),
                move |clip, t, _| {
                    let share = share.value_after(share.duration().mul_f32(t));
                    clip.w(px(width * share)).child(panel.w_full())
                },
            )
            .into_any_element(),
        )
    }
}
