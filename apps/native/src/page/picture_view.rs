//! The `Image` a page shows: a picture it registered, drawn at the size its box allows. Its pixels come from
//! `page::images`, which decodes it once on a thread of its own; until then, and when it can't be shown, a quiet box of
//! the same size stands in, so the page doesn't move when the picture arrives.
use super::*;
use crate::page::images::{self, Shown, Wake};
use gpui::{ObjectFit, StyledImage, img};
use std::rc::Rc;

impl PageView {
    pub(super) fn picture(&self, picture: &tree::Picture, cx: &mut Context<Self>) -> AnyElement {
        if picture.zoom {
            return self.zoom_picture(picture, cx);
        }
        let (window_w, window_h, scale) = self.viewport.get();
        // In a dialog, what it leaves; elsewhere, what a wide dialog over the whole window would.
        let window = DIALOG_ROOM.with(Cell::get).or_else(|| (window_w > 0.0).then(|| tree::picture_room((window_w, window_h), f32::INFINITY)));
        // The pixels it needs on its longest side: its box's, as a screen of this density has them.
        let level = (picture.max_width.max(picture.max_height) * scale.max(1.0)).ceil() as u32;
        // A render that finds it still decoding doesn't ask to be woken again: the first one's wake is enough.
        let (done, heard) = async_channel::bounded::<()>(1);
        let waiting = self.images_waiting.borrow().contains(&picture.id);
        let wake: Option<Wake> = (!waiting).then(|| Box::new(move || { let _ = done.try_send(()); }) as Wake);
        let shown = images::show(self.source.plugin(), &picture.src, level, wake);
        let (size, inside) = match &shown {
            Shown::Ready { width, height, .. } | Shown::Waiting { width, height } | Shown::Broken { width, height } => {
                (picture.size(*width, *height, window), None)
            }
            Shown::Missing => ((picture.max_width.min(160.0), picture.max_height.min(90.0)), Some("Image no longer kept")),
        };
        let inside = match &shown {
            Shown::Broken { .. } => Some("Can't show this image"),
            _ => inside,
        };
        if matches!(shown, Shown::Waiting { .. }) && !waiting {
            let id = picture.id;
            self.images_waiting.borrow_mut().insert(id);
            cx.spawn(async move |view, cx| {
                // Woken by a decode that ended, or by the picture being let go of: either way the page draws it again.
                let _ = heard.recv().await;
                let _ = view.update(cx, |view, cx| {
                    view.images_waiting.borrow_mut().remove(&id);
                    cx.notify();
                });
            })
            .detach();
        }
        let frame = div()
            .id(ElementId::NamedInteger("page-image".into(), picture.id))
            .role(Role::Image)
            .when_some(picture.label.clone(), |el, label| el.aria_label(label))
            .flex_none()
            .w(px(size.0))
            .h(px(size.1))
            .rounded(px(picture.radius))
            .overflow_hidden();
        let frame = match shown {
            Shown::Ready { decoded, .. } => frame.child(
                img(decoded.image.clone())
                    .size_full()
                    .rounded(px(picture.radius))
                    .object_fit(if picture.cover { ObjectFit::Cover } else { ObjectFit::Fill }),
            ),
            _ => frame
                .bg(rgba(0xffffff12))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.0))
                .text_color(rgb(theme::palette().muted_foreground))
                .children(inside),
        };
        match picture.on_click.clone() {
            Some(handler) => frame
                .cursor_pointer()
                .on_click(cx.listener(move |view, _, _, cx| {
                    cx.stop_propagation();
                    view.act(&handler, None);
                }))
                .into_any_element(),
            None => frame.into_any_element(),
        }
    }
}

/// A zooming picture (`zoom: true`) as the page last drew it, kept across its renders by node id: what it shows, how it is
/// zoomed and where its box is. A zoom or a move changes it and draws the window's layer that shows it (`ZoomedDraw`),
/// never the page.
pub(super) struct Zoomed {
    src: RefCell<String>,
    natural: Cell<(f32, f32)>,
    image: RefCell<Option<Arc<gpui::RenderImage>>>,
    zoom: Cell<tree::Zoom>,
    /// Its box in the window, as last laid out.
    stage: Cell<gpui::Bounds<Pixels>>,
    /// Where a drag started and where the picture was then.
    drag: Cell<Option<(gpui::Point<Pixels>, (f32, f32))>>,
    focus: gpui::FocusHandle,
    /// It takes the keyboard at its next draw: it has just opened, or shows another picture.
    take_focus: Cell<bool>,
}

/// A square of 6 points, nearly transparent, that the layer paints at the corner of its picture's box, so a test reads
/// from the painted scene what is drawn before and after it.
#[cfg(feature = "test-support")]
fn mark(at: gpui::Point<Pixels>, window: &mut Window) {
    window.paint_quad(gpui::fill(gpui::Bounds::new(at, gpui::size(px(6.0), px(6.0))), gpui::hsla(0.0, 0.0, 0.0, 0.004)));
}

/// The layer a zooming picture draws in: it changes only as you zoom or move it, as the words a pointer shows do.
const ZOOM_LAYER: ui::live::Kind = ui::live::Kind::Hovers;

impl Zoomed {
    fn new(cx: &mut gpui::App) -> Self {
        Self {
            src: RefCell::default(),
            natural: Cell::new((1.0, 1.0)),
            image: RefCell::default(),
            zoom: Cell::default(),
            stage: Cell::default(),
            drag: Cell::new(None),
            focus: cx.focus_handle(),
            take_focus: Cell::new(true),
        }
    }

    /// What holds the keyboard while the picture has it.
    pub(super) fn focus_handle(&self) -> &gpui::FocusHandle {
        &self.focus
    }

    fn room(&self) -> (f32, f32) {
        let size = self.stage.get().size;
        (f32::from(size.width).max(1.0), f32::from(size.height).max(1.0))
    }

    /// `at`, a point in the window, from the middle of the box.
    fn around(&self, at: gpui::Point<Pixels>) -> (f32, f32) {
        let center = self.stage.get().center();
        (f32::from(at.x - center.x), f32::from(at.y - center.y))
    }

    /// Changes the zoom with `change`, and draws the layer that shows it when that moved it.
    fn change(&self, change: impl FnOnce(&mut tree::Zoom, (f32, f32), (f32, f32)), window: &Window, cx: &mut gpui::App) {
        let mut zoom = self.zoom.get();
        change(&mut zoom, self.natural.get(), self.room());
        if zoom != self.zoom.replace(zoom) {
            ui::live::redraw(ZOOM_LAYER, window, cx);
        }
    }

    fn scale(&self) -> f32 {
        self.zoom.get().scale(self.natural.get(), self.room())
    }

    /// A key it takes itself: + and − step the zoom, 0 fits and 1 shows 100%.
    fn key(&self, key: &str, window: &Window, cx: &mut gpui::App) -> bool {
        let to = match key {
            "=" | "+" => self.scale() * tree::ZOOM_STEP,
            "-" => self.scale() / tree::ZOOM_STEP,
            "0" => 0.0,
            "1" => 1.0,
            _ => return false,
        };
        self.change(|zoom, natural, room| zoom.zoom_to(to, (0.0, 0.0), natural, room), window, cx);
        true
    }
}

/// The picture zoomed and moved in its box, and the map of what shows of it while it is larger than the box.
struct ZoomedDraw(Rc<Zoomed>);

impl ui::live::Draw for ZoomedDraw {
    fn pace(&self, _: &Window, _: &gpui::App) -> Option<Duration> {
        None
    }

    fn draw(&self, _: Duration, _: &gpui::TextStyle, _: &Window, _: &gpui::App) -> AnyElement {
        let zoomed = &self.0;
        let Some(image) = zoomed.image.borrow().clone() else { return div().into_any_element() };
        let (natural, room, zoom) = (zoomed.natural.get(), zoomed.room(), zoomed.zoom.get());
        let (left, top, width, height) = zoom.placed(natural, room);
        let map = zoom.seen(natural, room).map(|(x0, y0, x1, y1)| {
            // The map's longest side is 120 points.
            let m = 120.0 / natural.0.max(natural.1);
            let (w, h) = (natural.0 * m, natural.1 * m);
            div()
                .absolute()
                .right(px(16.0))
                .bottom(px(16.0))
                .p(px(6.0))
                .rounded(px(10.0))
                .bg(rgba(theme::palette().dialog << 8 | 0xeb))
                .border_1()
                .border_color(rgba(ui::HAIRLINE))
                .child(
                    div()
                        .relative()
                        .w(px(w))
                        .h(px(h))
                        .overflow_hidden()
                        .rounded(px(3.0))
                        .child(img(image.clone()).size_full().opacity(0.55))
                        .child(
                            div()
                                .absolute()
                                .left(px(x0 * w))
                                .top(px(y0 * h))
                                .w(px((x1 - x0) * w))
                                .h(px((y1 - y0) * h))
                                .rounded(px(2.0))
                                .border(px(1.5))
                                .border_color(rgb(theme::palette().info))
                                .bg(rgba(theme::palette().info << 8 | 0x24)),
                        ),
                )
        });
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(img(image).absolute().left(px(left)).top(px(top)).w(px(width)).h(px(height)).object_fit(ObjectFit::Fill))
            .children(map)
            .children(marked_as_painted())
            .into_any_element()
    }
}

#[cfg(feature = "test-support")]
fn marked_as_painted() -> Option<impl IntoElement> {
    Some(canvas(|_, _, _| {}, |bounds, _, window, _| mark(bounds.origin, window)).absolute().top_0().left_0())
}

#[cfg(not(feature = "test-support"))]
fn marked_as_painted() -> Option<gpui::Empty> {
    None
}

/// How far a zooming picture is zoomed, as a percentage, in its bar.
struct ZoomedPercent(Rc<Zoomed>);

impl ui::live::Draw for ZoomedPercent {
    fn pace(&self, _: &Window, _: &gpui::App) -> Option<Duration> {
        None
    }

    fn draw(&self, _: Duration, _: &gpui::TextStyle, _: &Window, _: &gpui::App) -> AnyElement {
        let percent = (self.0.scale() * 100.0).round();
        div().size_full().flex().items_center().justify_center().child(format!("{percent}%")).into_any_element()
    }
}

/// What a click on a zooming picture's Copy, Save or Open does with the bytes its page registered.
#[derive(Clone, Copy)]
enum Keep {
    Copy,
    Save,
    Open,
}

fn keep_picture(plugin: &str, src: &str, keep: Keep, cx: &mut gpui::App) {
    use image::ImageFormat as F;
    let Some((bytes, format)) = images::original(plugin, src) else { return };
    let (kind, ext) = match format {
        F::Png => (gpui::ImageFormat::Png, "png"),
        F::Jpeg => (gpui::ImageFormat::Jpeg, "jpg"),
        F::Gif => (gpui::ImageFormat::Gif, "gif"),
        F::WebP => (gpui::ImageFormat::Webp, "webp"),
        _ => return,
    };
    let path = match keep {
        Keep::Copy => {
            cx.write_to_clipboard(gpui::ClipboardItem::new_image(&gpui::Image::from_bytes(kind, bytes.to_vec())));
            return;
        }
        Keep::Save => {
            let Some(folder) = crate::web::downloads::folder() else { return };
            crate::web::downloads::unique_path(&folder, &format!("Picture.{ext}"), |path| path.exists())
        }
        Keep::Open => std::env::temp_dir().join("wings-pictures").join(format!("{src}.{ext}")),
    };
    // Written off the UI thread, then shown in Finder or opened in its app.
    cx.spawn(async move |cx| {
        let written = cx
            .background_executor()
            .spawn({
                let path = path.clone();
                async move { path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&path, &bytes)) }
            })
            .await;
        if written.is_ok() {
            let _ = cx.update(|cx| match keep {
                Keep::Save => cx.reveal_path(&path),
                _ => cx.open_with_system(&path),
            });
        }
    })
    .detach();
}

impl PageView {
    /// A zooming picture (`zoom: true`): its bar (its size, the zoom's buttons and Copy, Save and Open) over its box, which
    /// it fills, fitted at first. The wheel, a pinch, the bar and + − 0 1 zoom it, a double click goes to 100% and back,
    /// and a drag moves it once it is larger than its box. All of that is the app's: it draws the window's layer the
    /// picture is drawn in (`ZoomedDraw`), and never the page. Another picture starts fitted again.
    fn zoom_picture(&self, picture: &tree::Picture, cx: &mut Context<Self>) -> AnyElement {
        let zoomed = self.zooms.borrow_mut().entry(picture.id).or_insert_with(|| Rc::new(Zoomed::new(cx))).clone();
        if *zoomed.src.borrow() != picture.src {
            zoomed.src.replace(picture.src.clone());
            zoomed.zoom.set(tree::Zoom::default());
            zoomed.image.replace(None);
            zoomed.take_focus.set(true);
        }
        let (done, heard) = async_channel::bounded::<()>(1);
        let waiting = self.images_waiting.borrow().contains(&picture.id);
        let wake: Option<Wake> = (!waiting).then(|| Box::new(move || { let _ = done.try_send(()); }) as Wake);
        let shown = images::show(self.source.plugin(), &picture.src, images::MAX_SIDE, wake);
        let (size, note) = match &shown {
            Shown::Ready { decoded, width, height } => {
                zoomed.image.replace(Some(decoded.image.clone()));
                (Some((*width, *height)), None)
            }
            Shown::Waiting { width, height } => (Some((*width, *height)), None),
            Shown::Broken { width, height } => (Some((*width, *height)), Some("Can't show this image")),
            Shown::Missing => (None, Some("Image no longer kept")),
        };
        if let Some((width, height)) = size {
            zoomed.natural.set((width as f32, height as f32));
        }
        if matches!(shown, Shown::Waiting { .. }) && !waiting {
            let id = picture.id;
            self.images_waiting.borrow_mut().insert(id);
            cx.spawn(async move |view, cx| {
                let _ = heard.recv().await;
                let _ = view.update(cx, |view, cx| {
                    view.images_waiting.borrow_mut().remove(&id);
                    cx.notify();
                });
            })
            .detach();
        }
        let id = picture.id;
        let name = format!("zoom-{}-{id}", cx.entity_id());
        let plugin = self.source.plugin().to_owned();
        let page = cx.weak_entity();
        // Lays the box out where the layer draws it, takes the keyboard where the page may take it, and follows a drag past
        // the box's edges.
        let stage_watch = canvas(
            {
                let zoomed = zoomed.clone();
                move |bounds, window, cx| {
                    zoomed.stage.set(bounds);
                    // As its dialog opens, the keyboard is still where it was (the message box you clicked the picture from):
                    // the dialog takes it only after this draw. So this asks what the dialog asked, whether the page may take
                    // it, and takes it after the dialog does. Asking whether the dialog had it already never was true then.
                    if zoomed.take_focus.take() && page.upgrade().is_some_and(|page| page.read(cx).may_take_keyboard(window, cx)) {
                        let focus = zoomed.focus.clone();
                        window.defer(cx, move |window, cx| window.focus(&focus, cx));
                    }
                }
            },
            {
                let zoomed = zoomed.clone();
                move |_, _, window, _| {
                    let moved = zoomed.clone();
                    window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, cx| {
                        let Some((from, pan)) = moved.drag.get().filter(|_| phase.bubble()) else { return };
                        if !event.dragging() {
                            moved.drag.set(None);
                            return;
                        }
                        let by = (f32::from(event.position.x - from.x), f32::from(event.position.y - from.y));
                        moved.change(|zoom, natural, room| zoom.pan_by(pan, by, natural, room), window, cx);
                    });
                    let up = zoomed.clone();
                    window.on_mouse_event(move |_: &gpui::MouseUpEvent, phase, _, _| {
                        if phase.bubble() {
                            up.drag.set(None);
                        }
                    });
                }
            },
        )
        .absolute()
        .size_full();
        let stage = div()
            .id(ElementId::NamedInteger("page-zoom".into(), id))
            .role(Role::Image)
            .when_some(picture.label.clone(), |el, label| el.aria_label(label))
            .track_focus(&zoomed.focus)
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            // A sunk box, so where the picture may go reads as one, whatever its own ground.
            .rounded(px(8.0))
            .bg(rgba(0x0000002e))
            .cursor(gpui::CursorStyle::OpenHand)
            .on_scroll({
                let zoomed = zoomed.clone();
                move |event, window, cx| {
                    cx.stop_propagation();
                    let steps = match event.delta {
                        gpui::ScrollDelta::Pixels(delta) => f32::from(delta.y) / 50.0,
                        gpui::ScrollDelta::Lines(delta) => delta.y,
                    };
                    let (to, around) = (zoomed.scale() * 1.12f32.powf(steps), zoomed.around(event.position));
                    zoomed.change(|zoom, natural, room| zoom.zoom_to(to, around, natural, room), window, cx);
                }
            })
            .on_pinch({
                let zoomed = zoomed.clone();
                move |event, window, cx| {
                    let (to, around) = (zoomed.scale() * (1.0 + event.delta), zoomed.around(event.position));
                    zoomed.change(|zoom, natural, room| zoom.zoom_to(to, around, natural, room), window, cx);
                }
            })
            // A press, not a click, and one no element under it marks pressed: GPUI draws every view again for the press and
            // the release of anything that takes a click or shows itself pressed. It takes the keyboard itself.
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .on_mouse_down(gpui::MouseButton::Left, {
                let zoomed = zoomed.clone();
                move |event, window, cx| {
                    cx.stop_propagation();
                    if !zoomed.focus.is_focused(window) {
                        window.focus(&zoomed.focus, cx);
                    }
                    if event.click_count == 2 {
                        let around = zoomed.around(event.position);
                        zoomed.change(|zoom, natural, room| zoom.toggle(around, natural, room), window, cx);
                        return;
                    }
                    let zoom = zoomed.zoom.get();
                    if zoom.movable(zoomed.natural.get(), zoomed.room()) {
                        zoomed.drag.set(Some((event.position, zoom.pan)));
                    }
                }
            })
            .child(stage_watch)
            .child(div().absolute().top_0().left_0().size_full().child(ui::live::slot(ZOOM_LAYER, name.clone(), ZoomedDraw(zoomed.clone()))))
            .children(note.map(|note| {
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.0))
                    .text_color(rgb(theme::palette().muted_foreground))
                    .child(note)
            }));
        let step = |what: &'static str, glyph: crate::icons::Icon, label: &'static str, key: &'static str| {
            let zoomed = zoomed.clone();
            ui::shortcut_icon_button(ElementId::Name(format!("page-zoom-{what}-{id}").into()), glyph, label, Some(key.into()), ui::ButtonSize::Sm)
                .on_click(move |_, window, cx| {
                    zoomed.key(key, window, cx);
                })
        };
        let text = |what: &'static str, label: &'static str, key: &'static str| {
            let zoomed = zoomed.clone();
            ui::button(ElementId::Name(format!("page-zoom-{what}-{id}").into()), label, ui::Variant::Ghost, false, label)
                .h(px(28.0))
                .px(px(8.0))
                .text_size(px(13.0))
                .tooltip(ui::tooltip(label, Some(key.into())))
                .on_click(move |_, window, cx| {
                    zoomed.key(key, window, cx);
                })
        };
        let keep = |keep: Keep, glyph: crate::icons::Icon, label: &'static str, tip: &'static str| {
            let (plugin, src) = (plugin.clone(), picture.src.clone());
            ui::button(ElementId::Name(format!("page-zoom-{label}-{id}").into()), label, ui::Variant::Ghost, false, div().flex().items_center().gap(px(6.0)).child(crate::icons::icon(glyph, 14.0, theme::palette().muted_foreground)).child(label))
                .h(px(28.0))
                .px(px(8.0))
                .text_size(px(13.0))
                .tooltip(ui::tooltip(tip, None))
                .on_click(move |_, _, cx| keep_picture(&plugin, &src, keep, cx))
        };
        let size = size.map(|(width, height)| format!("{width} × {height}"));
        let bar = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            .pb(px(8.0))
            .child(div().flex_1().min_w_0().truncate().text_size(px(12.0)).text_color(rgb(theme::palette().muted_foreground)).children(size))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .p(px(2.0))
                    .rounded(px(9.0))
                    .border_1()
                    .border_color(rgba(ui::HAIRLINE))
                    .child(step("out", crate::icons::Icon::Minus, "Zoom out", "-"))
                    .child(div().w(px(48.0)).h(px(28.0)).font_weight(FontWeight::SEMIBOLD).child(ui::live::slot(ZOOM_LAYER, format!("{name}-percent"), ZoomedPercent(zoomed.clone()))))
                    .child(step("in", crate::icons::Icon::Plus, "Zoom in", "="))
                    .child(div().w(px(1.0)).h(px(18.0)).mx(px(4.0)).bg(rgba(ui::HAIRLINE)))
                    .child(text("fit", "Fit", "0"))
                    .child(text("actual", "100%", "1")),
            )
            .child(div().w(px(8.0)))
            .child(keep(Keep::Copy, crate::icons::Icon::Copy, "Copy", "Copy the picture"))
            .child(keep(Keep::Save, crate::icons::Icon::ArrowDown, "Save", "Save to Downloads"))
            .child(keep(Keep::Open, crate::icons::Icon::ExternalLink, "Open", "Open in its app"));
        let key_handler = picture.on_key_down.clone();
        div()
            .size_full()
            .min_h_0()
            .flex_1()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                let keys = &event.keystroke;
                if keys.modifiers.platform || keys.modifiers.control || keys.modifiers.alt {
                    return;
                }
                if zoomed.key(keys.key.as_str(), window, cx) {
                    cx.stop_propagation();
                    return;
                }
                let key = match keys.key.as_str() {
                    "left" => "ArrowLeft",
                    "right" => "ArrowRight",
                    _ => return,
                };
                if let Some(handler) = &key_handler {
                    view.act(handler, Some(&serde_json::json!({ "type": "keydown", "key": key })));
                    cx.stop_propagation();
                }
            }))
            .child(bar)
            .child(stage)
            .into_any_element()
    }
}

#[cfg(feature = "test-support")]
impl PageView {
    /// The zoom of the zooming picture `id`, where its box is in the window, and whether its pixels are in.
    pub fn zoom_of(&self, id: u64) -> Option<(tree::Zoom, gpui::Bounds<Pixels>, bool)> {
        let zooms = self.zooms.borrow();
        let zoomed = zooms.get(&id)?;
        Some((zoomed.zoom.get(), zoomed.stage.get(), zoomed.image.borrow().is_some()))
    }

    /// Whether the zooming picture `id` has the keyboard.
    pub fn zoom_has_keyboard(&self, id: u64, window: &Window) -> bool {
        self.zooms.borrow().get(&id).is_some_and(|zoomed| zoomed.focus.is_focused(window))
    }

    /// Zooms every zooming picture of the page to `scale`, moved by `pan` points, as the screenshots' `zoom:` does.
    pub fn zoom_pictures(&self, scale: f32, pan: (f32, f32)) {
        for zoomed in self.zooms.borrow().values() {
            let (natural, room) = (zoomed.natural.get(), zoomed.room());
            let mut zoom = zoomed.zoom.get();
            zoom.zoom_to(scale, (0.0, 0.0), natural, room);
            zoom.pan_by(zoom.pan, pan, natural, room);
            zoomed.zoom.set(zoom);
        }
    }
}
