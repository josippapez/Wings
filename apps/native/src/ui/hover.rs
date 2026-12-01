//! Words that show while the pointer is on what holds them, as a chat's reply shows when it was done. They draw in the
//! window's layer for them (`live::Kind::Hovers`), so the pointer coming and going draws that layer and never the page. A
//! view has one slot and one listener for all of its groups: one each made every draw of a long chat longer.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gpui::{
    AnyElement, App, Bounds, Hitbox, HitboxBehavior, IntoElement, MouseMoveEvent, Pixels, Point, SharedString, TextStyle, Window,
    canvas, div, prelude::*,
};

use super::live::{self, Kind};

/// A view's groups and their words as it last drew them, and which group the pointer is on.
#[derive(Default)]
pub struct Hovers {
    on: Cell<Option<u64>>,
    groups: RefCell<Vec<(u64, Bounds<Pixels>)>>,
    words: RefCell<Vec<Words>>,
}

struct Words {
    group: u64,
    words: SharedString,
    bounds: Bounds<Pixels>,
    clip: Bounds<Pixels>,
    style: TextStyle,
}

impl Hovers {
    /// The view draws again, and its groups and words with it.
    pub fn start(&self) {
        self.groups.borrow_mut().clear();
        self.words.borrow_mut().clear();
    }

    /// Which group the pointer is on.
    pub fn on(&self) -> Option<u64> {
        self.on.get()
    }

    /// The group `at` is in: the innermost, which is drawn before the one it is in says where it is.
    fn at(&self, at: Point<Pixels>) -> Option<u64> {
        self.groups.borrow().iter().find(|(_, bounds)| bounds.contains(&at)).map(|(id, _)| *id)
    }
}

/// Over all of the group `id`, its last child: says where the group is. The group is `relative`.
pub fn hover_area(id: u64, hovers: Rc<Hovers>) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            let shown = bounds.intersect(&window.content_mask().bounds);
            hovers.groups.borrow_mut().push((id, shown));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Over `words` of the group `id` as the view drew them, in no colour, which keep their room.
pub fn hover_words(id: u64, hovers: Rc<Hovers>, words: SharedString) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            let (clip, style) = (window.content_mask().bounds, window.text_style());
            hovers.words.borrow_mut().push(Words { group: id, words, bounds, clip, style });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// All of a view whose groups are in `hovers`, over them: follows the pointer, and leaves the slot their words draw in.
pub fn hover_layer(name: impl Into<SharedString>, hovers: Rc<Hovers>) -> impl IntoElement {
    let shown = Shown(hovers.clone());
    let follow = canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            // What is under a pointer that stands still changes as the view scrolls: the layer is laid out already in this
            // draw, so it draws again in the next.
            if on_now(&hitbox, &hovers, window) != hovers.on.get() {
                let (hitbox, hovers) = (hitbox.clone(), hovers.clone());
                window.on_next_frame(move |window, cx| note(&hitbox, &hovers, window, cx));
            }
            window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
                if phase.bubble() {
                    note(&hitbox, &hovers, window, cx);
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    div().absolute().top_0().left_0().size_full().child(follow).child(live::slot(Kind::Hovers, name, shown))
}

fn on_now(hitbox: &Hitbox, hovers: &Hovers, window: &Window) -> Option<u64> {
    hitbox.is_hovered(window).then(|| hovers.at(window.mouse_position())).flatten()
}

fn note(hitbox: &Hitbox, hovers: &Hovers, window: &Window, cx: &mut App) {
    let now = on_now(hitbox, hovers, window);
    if hovers.on.replace(now) != now {
        live::redraw(Kind::Hovers, window, cx);
    }
}

struct Shown(Rc<Hovers>);

impl live::Draw for Shown {
    fn pace(&self, _: &Window, _: &App) -> Option<Duration> {
        None
    }

    fn draw(&self, _: Duration, _: &TextStyle, window: &Window, _: &App) -> AnyElement {
        let on = self.0.on.get();
        let all = self.0.words.borrow();
        let drawn = all.iter().filter(|words| Some(words.group) == on).map(|it| {
            let (clip, at) = (it.bounds.intersect(&it.clip), it.bounds);
            let wraps = at.size.height > it.style.line_height_in_pixels(window.rem_size()) * 1.5;
            let mut words = div().absolute().left(at.left() - clip.left()).top(at.top() - clip.top()).w(at.size.width).h(at.size.height);
            *words.text_style() = live::refinement(&it.style);
            let words = words.map(|el| if wraps { el.whitespace_normal() } else { el.whitespace_nowrap() }).child(it.words.clone());
            div().absolute().left(clip.left()).top(clip.top()).w(clip.size.width).h(clip.size.height).overflow_hidden().child(words)
        });
        div().size_full().children(drawn).into_any_element()
    }

    /// All of the window, as the words say where they are in it.
    fn place(&self, _: Bounds<Pixels>, window: &Window) -> Bounds<Pixels> {
        Bounds::new(Point::default(), window.viewport_size())
    }
}
