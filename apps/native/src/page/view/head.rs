//! A page's head: the header at the top of a page that fills its tab, which the window can lift into its title row.
//!
//! In the Chat view the window has one top row instead of two: the page's own header sits at the window's top, level
//! with the sidebar's nav row, and Wings draws "Open in <editor>" at its right end. The page is told its place
//! (`set_head_place`), keeps room on each side for what the window draws there, is as tall as the nav row, and its
//! empty space moves the window.
use super::*;

/// How tall a head in the title row is: the title bar's (`workspace::title_bar::TITLE_BAR_HEIGHT`).
pub const HEAD_HEIGHT: f32 = 40.0;

/// Where a page's head is: in the window's title row, with room left on each side for what the window draws there.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HeadPlace {
    /// The width of the nav cluster floating over the head's start, while the sidebar is hidden.
    pub left: f32,
    /// The width of what the window draws at the head's end.
    pub right: f32,
}

/// The page's head gained or lost (`PageView::has_head`): the window lays out around it.
pub struct HeadChanged;

impl gpui::EventEmitter<HeadChanged> for PageView {}

impl PageView {
    /// The page's head, its first node, when the page is one `flush` page whose body starts with a `Bar` (and has no
    /// toolbar over it). A `Toolbar` is not one: its own height, title and filters don't fit the row. A page in a
    /// popover or a dialog has none.
    fn head(&self) -> Option<&tree::Bar> {
        if self.popover || self.in_dialog {
            return None;
        }
        let tree = self.tree.as_ref().filter(|tree| tree.fill)?;
        match tree.children.as_slice() {
            [Node::Page(page)] if page.flush && page.toolbar.is_empty() && page.column.is_none() => match page.body.first() {
                Some(Node::Bar(bar)) => Some(bar),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether the page has a head the window can lift into its title row.
    pub fn has_head(&self) -> bool {
        self.head().is_some()
    }

    /// Tells the page where its head is. The page draws again only when the place changes.
    pub fn set_head_place(&mut self, place: Option<HeadPlace>, cx: &mut Context<Self>) {
        if self.head_place != place {
            self.head_place = place;
            cx.notify();
        }
    }

    /// The place of the head last set.
    pub fn head_place(&self) -> Option<HeadPlace> {
        self.head_place
    }

    /// Emits `HeadChanged` when the tree just taken in has a head the last one didn't, or the other way round.
    pub(super) fn head_after(&self, had: bool, cx: &mut Context<Self>) {
        if self.has_head() != had {
            cx.emit(HeadChanged);
        }
    }

    /// The head in the title row: `bar` as tall as the nav row with its content centred, room for the window's parts
    /// at both ends, and its empty space moving the window (a double press zooms it, as the title bar does). A control
    /// in it stops the press itself (`ui::button`), so its click is its own.
    pub(super) fn head_bar(&self, bar: &tree::Bar, place: HeadPlace, cx: &mut Context<Self>) -> AnyElement {
        // The slim bar's 4 points at the end, and its 14 at the start unless the nav cluster floats there.
        let start = if place.left > 0.0 { place.left + 8.0 } else { 14.0 };
        let line = || div().absolute().left_0().right_0().h(px(1.0)).bg(rgba(ui::HAIRLINE));
        div()
            .id(ElementId::NamedInteger("page-head".into(), bar.id))
            .children(ui::spot(|| "page-head".into()))
            .relative()
            .flex_none()
            .min_w_0()
            .h(px(HEAD_HEIGHT))
            .flex()
            // Windows moves and maximizes the window itself from here.
            .when(ui::caption::shown(), |el| el.window_control_area(gpui::WindowControlArea::Drag))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|_view, event: &gpui::MouseDownEvent, window, _| {
                    #[cfg(feature = "test-support")]
                    _view.head_presses.set(_view.head_presses.get() + 1);
                    // The test platform has no window to move (`start_window_move` is `unimplemented!()` there).
                    #[cfg(test)]
                    return;
                    #[allow(unreachable_code)]
                    if event.click_count == 2 {
                        window.titlebar_double_click();
                    } else {
                        window.start_window_move();
                    }
                }),
            )
            // A hairline on the edge the bar asks for, drawn over its row, so the row is the whole 40 points.
            .when(bar.edge == tree::Edge::Top, |el| el.child(line().top_0()))
            .when(bar.edge == tree::Edge::Bottom, |el| el.child(line().bottom_0()))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .ml(px(start))
                    .mr(px(4.0 + place.right))
                    .children(ui::spot(|| "page-head-content".into()))
                    .children(self.nodes(&bar.children, cx)),
            )
            .into_any_element()
    }

    /// How many presses on the head's own space the page took, for tests.
    #[cfg(feature = "test-support")]
    pub fn head_presses(&self) -> usize {
        self.head_presses.get()
    }
}
