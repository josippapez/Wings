//! A row or tab that can be dragged into another place in its list, as the sidebar's projects and the title bar's tabs:
//! notes where it was laid out, which a drag measures the others by, and draws the dragged one under the pointer
//! instead, over the others as the desktop's `z-index` puts it, with its hitbox, so it stays the one pointed at and the
//! ones it passes over aren't.

use std::{
    cell::{Cell, Ref, RefCell},
    collections::HashMap,
    fmt::Debug,
    hash::Hash,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, App, Axis, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    LayoutId, Pixels, Window, point, px,
};

use crate::ui::motion;

/// How long the items that make room glide to their places, and the one let go settles into its.
const GLIDE: Duration = Duration::from_millis(170);

/// Where each item was laid out when last drawn, in the window, by key, and the glides of the ones moving to a new place.
pub(super) type Laid<K> = Rc<Spots<K>>;

/// An item gliding to its place: how far from it it was when it began, along the axis, and when.
struct Glide {
    from: f32,
    start: Instant,
}

pub(super) struct Spots<K> {
    bounds: RefCell<HashMap<K, Bounds<Pixels>>>,
    glides: RefCell<HashMap<K, Glide>>,
    /// A drag moves the items now: the ones that are laid out in a new place glide there instead of jumping.
    dragging: Cell<bool>,
    /// Until when they still do, after the drag ended and put them back.
    until: Cell<Option<Instant>>,
    /// The item let go, and where it was drawn (its top or left edge in the window), so it settles from there.
    settle: RefCell<Option<(K, Pixels)>>,
}

impl<K> Default for Spots<K> {
    fn default() -> Self {
        Self {
            bounds: RefCell::default(),
            glides: RefCell::default(),
            dragging: Cell::new(false),
            until: Cell::new(None),
            settle: RefCell::new(None),
        }
    }
}

impl<K> Spots<K> {
    pub(super) fn borrow(&self) -> Ref<'_, HashMap<K, Bounds<Pixels>>> {
        self.bounds.borrow()
    }

    /// Whether a drag moves the items as drawn next.
    pub(super) fn drag(&self, moving: bool) {
        self.dragging.set(moving);
    }

    /// The drag ended with `item` drawn at `at`: it settles into its place from there, and the others glide back if a
    /// cancel put them there.
    pub(super) fn dropped(&self, item: K, at: Pixels, now: Instant) {
        self.dragging.set(false);
        self.until.set(Some(now + GLIDE));
        *self.settle.borrow_mut() = Some((item, at));
    }
}

pub(super) struct Slot<K> {
    item: Option<AnyElement>,
    key: K,
    laid: Laid<K>,
    axis: Axis,
    /// Where the dragged one is drawn instead along `axis`, its top or left edge in the window.
    at: Option<Pixels>,
}

impl<K> Slot<K> {
    pub(super) fn new(
        item: AnyElement,
        key: K,
        laid: Laid<K>,
        axis: Axis,
        at: Option<Pixels>,
    ) -> Self {
        Self {
            item: Some(item),
            key,
            laid,
            axis,
            at,
        }
    }
}

impl<K: Hash + Eq + Clone + Debug + 'static> Slot<K> {
    /// How far from its place the item is drawn now, along the axis: it began a glide when it was laid out in another
    /// place than in the draw before while a drag moves the items (or just ended), or when it was let go. Reduce motion
    /// has the items jump.
    fn glide(&self, old: Option<Bounds<Pixels>>, new: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> f32 {
        let now = cx.background_executor().now();
        let at = |bounds: Bounds<Pixels>| match self.axis {
            Axis::Vertical => f32::from(bounds.top()),
            Axis::Horizontal => f32::from(bounds.left()),
        };
        let laid = &self.laid;
        let mut glides = laid.glides.borrow_mut();
        let current = glides.get(&self.key).map_or(0.0, |glide| {
            let t = (now.saturating_duration_since(glide.start).as_secs_f32() / GLIDE.as_secs_f32()).min(1.0);
            glide.from * (1.0 - motion::cubic_bezier(motion::EASE_OUT_SOFT)(t))
        });
        let active = laid.dragging.get() || laid.until.get().is_some_and(|until| now < until);
        let from = if motion::reduced(cx) {
            None
        } else if self.at.is_none()
            && let Some((_, dropped)) = laid.settle.borrow().as_ref().filter(|(key, _)| *key == self.key)
        {
            Some(f32::from(*dropped) - at(new))
        } else {
            old.filter(|_| active && self.at.is_none())
                .map(|old| current + at(old) - at(new))
                .filter(|from| from.abs() > 0.5)
        };
        if self.at.is_none() {
            let mut settle = laid.settle.borrow_mut();
            if settle.as_ref().is_some_and(|(key, _)| *key == self.key) {
                *settle = None;
            }
        }
        let current = match from {
            Some(from) => {
                glides.insert(self.key.clone(), Glide { from, start: now });
                from
            }
            None => current,
        };
        if current.abs() < 0.05 {
            if glides.remove(&self.key).is_some() {
                motion::note(|| format!("glide:{:?}", self.key), 1.0, 0.0);
            }
            return 0.0;
        }
        window.request_animation_frame();
        motion::note(|| format!("glide:{:?}", self.key), 1.0, current);
        current
    }
}

impl<K: Hash + Eq + Clone + Debug + 'static> Element for Slot<K> {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let item = self.item.as_mut().expect("laid out once");
        (item.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let old = self.laid.bounds.borrow_mut().insert(self.key.clone(), bounds);
        let offset = self.glide(old, bounds, window, cx);
        match (self.at, self.item.take()) {
            // Drawn after everything else, still clipped by the list.
            (Some(at), Some(item)) => {
                let moved = match self.axis {
                    Axis::Vertical => point(px(0.0), at - bounds.top()),
                    Axis::Horizontal => point(at - bounds.left(), px(0.0)),
                };
                window.defer_draw(
                    item,
                    window.element_offset() + moved,
                    1,
                    Some(window.content_mask()),
                );
            }
            (None, Some(mut item)) => {
                let moved = match self.axis {
                    Axis::Vertical => point(px(0.0), px(offset)),
                    Axis::Horizontal => point(px(offset), px(0.0)),
                };
                window.with_element_offset(moved, |window| item.prepaint(window, cx));
                self.item = Some(item);
            }
            (_, None) => {}
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(item) = &mut self.item {
            item.paint(window, cx);
        }
    }
}
