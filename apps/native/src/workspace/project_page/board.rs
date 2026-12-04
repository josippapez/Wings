//! The Project page as a board: its sections and blocks flow left to right in up to `MAX_SPAN` columns, as many as the
//! page's width holds, each item spanning one or more of them (`Info::spans`, the full width when it has none). An item
//! moves by dragging its title bar onto another item's place, and resizes by dragging its corner: across the columns,
//! and a block also down in 40-point rows. Both are saved once, when they are let go, and Escape puts them back. The
//! item's Layout menu does the same from the keyboard.
//!
//! A drag draws the page again only when what it would do changes (another place, another span or row), never for
//! each move of the pointer: every frame of the page draws its blocks' frames too.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gpui::{
    AnyElement, Bounds, ClickEvent, Context, CursorStyle, MouseButton, MouseDownEvent, Pixels, Point, SharedString,
    Subscription, canvas, div, prelude::*, px, rgb,
};
use wings_spaces::project_info::{Item, MAX_SPAN, Op};

use super::ProjectPage;
use crate::{
    icons::Icon,
    theme,
    ui::{
        self, ButtonSize,
        behaviors::{DismissReason, bind_layer, drag as pointer_drag},
    },
};

/// The space between two columns.
pub(super) const GAP: f32 = 16.0;
/// The least width of a column: below two of these side by side, the board is one column.
const MIN_COLUMN: f32 = 300.0;
/// A block's height moves in steps of this.
pub(super) const ROW: u32 = 40;
/// What Taller and Shorter add or take from a block.
pub(super) const STEP: u32 = 2 * ROW;

/// Where each item's card was drawn last, by item id, which a drag measures by.
pub(super) type Laid = Rc<RefCell<HashMap<String, Bounds<Pixels>>>>;

/// How many columns a board `width` points wide holds.
pub(super) fn columns(width: f32) -> u8 {
    (((width + GAP) / (MIN_COLUMN + GAP)).floor() as i32).clamp(1, MAX_SPAN as i32) as u8
}

/// The columns an item with the stored `span` takes on a board of `cols`: the full width when it has none, and never
/// more than the board has.
pub(super) fn shown_span(span: Option<u8>, cols: u8) -> u8 {
    span.map_or(cols, |span| span.clamp(1, cols))
}

/// The items, by their index, in the rows they fill on a board of `cols`, each with the columns it takes. An item that
/// doesn't fit in what is left of a row starts the next one, so the order reads left to right, then down.
pub(super) fn rows(spans: &[u8], cols: u8) -> Vec<Vec<(usize, u8)>> {
    let mut rows: Vec<Vec<(usize, u8)>> = Vec::new();
    let mut used = cols;
    for (index, &span) in spans.iter().enumerate() {
        let span = span.clamp(1, cols);
        if used + span > cols {
            rows.push(Vec::new());
            used = 0;
        }
        used += span;
        rows.last_mut().expect("a row was started").push((index, span));
    }
    rows
}

/// The span a resize reaches: `from` columns, each `column` points wide, dragged `dx` points across.
pub(super) fn resized_span(from: u8, column: f32, dx: f32, cols: u8) -> u8 {
    let steps = (dx / (column + GAP)).round() as i32;
    (from as i32 + steps).clamp(1, cols as i32) as u8
}

/// The height a resize reaches: `from` points dragged `dy` down, in whole rows, within `least` and `most`.
pub(super) fn resized_height(from: u32, dy: f32, least: u32, most: u32) -> u32 {
    let to = ((from as f32 + dy) / ROW as f32).round() as i64 * ROW as i64;
    (to.max(0) as u32).clamp(least, most)
}

/// The span to store for `span` columns on a board of `cols`: as wide as it goes is the full width, which then follows
/// the board as it widens.
pub(super) fn stored_span(span: u8, cols: u8) -> u8 {
    if span >= cols { 0 } else { span }
}

/// What a pressed title bar or corner does as the pointer moves.
pub(super) enum Gesture {
    /// The item takes the place of the one it is let go over: `target` is that one's index in the page's order.
    Move { target: Option<usize> },
    /// The item spans `span` columns and, for a block, is `height` tall.
    Resize { column: f32, from_span: u8, from_height: Option<u32>, least: u32, span: u8, height: Option<u32> },
}

pub(super) struct BoardDrag {
    pub(super) id: String,
    from: Point<Pixels>,
    /// Past the threshold: a drag, not a click.
    pub(super) moving: bool,
    pub(super) gesture: Gesture,
    /// Where each item was when it was pressed, which the drag measures by while the page doesn't move under it.
    laid: HashMap<String, Bounds<Pixels>>,
    _escape: Option<Subscription>,
}

impl ProjectPage {
    /// The left button went down on the title bar of item `id` at `at`.
    pub(super) fn press_move(&mut self, id: &str, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.press(id, at, Gesture::Move { target: None }, cx);
    }

    /// The left button went down on the corner of item `id` at `at`.
    pub(super) fn press_resize(&mut self, id: &str, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(data) = self.data.clone() else { return };
        let Some(bounds) = self.laid.borrow().get(id).copied() else { return };
        let span = shown_span(data.span(id), self.cols);
        let column = (f32::from(bounds.size.width) - GAP * (span as f32 - 1.0)) / span as f32;
        let (from_height, least) = match data.items.iter().find(|item| item.id() == id) {
            Some(Item::Block { plugin_id, block_id, height, .. }) => {
                let least = self.block_min_height(plugin_id, block_id);
                (Some(height.unwrap_or(least).clamp(least, super::items::BLOCK_MAX_HEIGHT)), least)
            }
            _ => (None, 0),
        };
        let gesture = Gesture::Resize { column, from_span: span, from_height, least, span, height: from_height };
        self.press(id, at, gesture, cx);
    }

    fn press(&mut self, id: &str, at: Point<Pixels>, gesture: Gesture, cx: &mut Context<Self>) {
        self.drag = Some(BoardDrag {
            id: id.to_owned(),
            from: at,
            moving: false,
            gesture,
            laid: self.laid.borrow().clone(),
            _escape: None,
        });
        // Drawn once more, with the listeners that follow the pointer anywhere in the window.
        cx.notify();
    }

    /// The pointer moved with the button down: past the threshold, the drag reaches a place or a size, and the page is
    /// drawn again only when that changes.
    pub(super) fn drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let cols = self.cols;
        let order: Vec<String> = self
            .data
            .as_ref()
            .map(|data| data.items.iter().map(|item| item.id().to_owned()).collect())
            .unwrap_or_default();
        let Some(drag) = &mut self.drag else { return };
        let mut changed = false;
        if !drag.moving {
            if !pointer_drag::past_threshold(drag.from, at) {
                return;
            }
            drag.moving = true;
            drag._escape = Some(pointer_drag::cancel_on_escape(cx, |this, cx| this.cancel_board_drag(cx)));
            changed = true;
        }
        let (dx, dy) = (f32::from(at.x - drag.from.x), f32::from(at.y - drag.from.y));
        match &mut drag.gesture {
            Gesture::Move { target } => {
                // Over another item, it takes that one's place; over a gap, it keeps the place it had reached.
                let over = order.iter().position(|id| {
                    *id != drag.id && drag.laid.get(id).is_some_and(|bounds| bounds.contains(&at))
                });
                let own = order.iter().position(|id| *id == drag.id);
                let next = match over {
                    Some(over) => Some(over),
                    None if drag.laid.get(&drag.id).is_some_and(|bounds| bounds.contains(&at)) => None,
                    None => *target,
                };
                let next = next.filter(|&next| Some(next) != own);
                if *target != next {
                    *target = next;
                    changed = true;
                }
            }
            Gesture::Resize { column, from_span, from_height, least, span, height } => {
                let next_span = resized_span(*from_span, *column, dx, cols);
                let next_height =
                    from_height.map(|from| resized_height(from, dy, *least, super::items::BLOCK_MAX_HEIGHT));
                if (next_span, next_height) != (*span, *height) {
                    (*span, *height) = (next_span, next_height);
                    changed = true;
                }
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// The button came up: a drag that went somewhere is saved, once.
    pub(super) fn drop_board_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else { return };
        if drag.moving {
            let op = match drag.gesture {
                Gesture::Move { target: Some(index) } => Some(Op::MoveTo { id: drag.id, index }),
                Gesture::Move { target: None } => None,
                Gesture::Resize { from_span, from_height, span, height, .. } => {
                    ((span, height) != (from_span, from_height)).then(|| Op::SetLayout {
                        id: drag.id,
                        span: stored_span(span, self.cols),
                        height,
                    })
                }
            };
            if let Some(op) = op {
                self.act(op, cx);
            }
        }
        cx.notify();
    }

    /// Escape: everything stays where it was and nothing is saved.
    fn cancel_board_drag(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    /// The columns item `id` is drawn across, and for a block its height: as stored, or as the resize under way has it.
    pub(super) fn shown_layout(&self, id: &str, span: Option<u8>, height: Option<u32>) -> (u8, Option<u32>) {
        match &self.drag {
            Some(BoardDrag { id: dragged, moving: true, gesture: Gesture::Resize { span, height, .. }, .. })
                if dragged == id =>
            {
                (*span, *height)
            }
            _ => (shown_span(span, self.cols), height),
        }
    }

    /// The place a move under way has reached, and the item moving there.
    pub(super) fn move_target(&self) -> Option<(&str, usize)> {
        match &self.drag {
            Some(BoardDrag { id, moving: true, gesture: Gesture::Move { target: Some(target) }, .. }) => {
                Some((id.as_str(), *target))
            }
            _ => None,
        }
    }

    /// The item being moved, which is drawn faded while it goes.
    pub(super) fn moving_item(&self) -> Option<&str> {
        match &self.drag {
            Some(BoardDrag { id, moving: true, gesture: Gesture::Move { .. }, .. }) => Some(id.as_str()),
            _ => None,
        }
    }

    /// While a title bar or corner is pressed: the window's listeners that follow the pointer wherever it goes and end
    /// the drag where the button comes up.
    pub(super) fn board_drag_listeners(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.drag.as_ref()?;
        let entity = cx.entity();
        Some(
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    ui::window_drag(
                        window,
                        &entity,
                        |this, event, _, cx| {
                            // Let go outside the window, it ends where it is.
                            if event.dragging() {
                                this.drag_to(event.position, cx);
                            } else {
                                this.drop_board_drag(cx);
                            }
                        },
                        |this, event, cx| {
                            if event.button == MouseButton::Left {
                                this.drop_board_drag(cx);
                            }
                        },
                    );
                },
            )
            .absolute()
            .size_full()
            .into_any_element(),
        )
    }

    /// Item `id`'s place on the board, `span` columns wide: its card, faded while it is moved, ringed while another is
    /// let go over it, and its corner that resizes it.
    pub(super) fn board_cell(
        &self,
        id: &str,
        span: u8,
        card: AnyElement,
        target: bool,
        faded: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = SharedString::from(format!("cell-{id}"));
        let resizing = matches!(&self.drag, Some(BoardDrag { id: d, gesture: Gesture::Resize { .. }, .. }) if d == id);
        let corner_id = id.to_owned();
        let corner = div()
            .id(SharedString::from(format!("resize-{id}")))
            .absolute()
            .right(px(4.0))
            .bottom(px(4.0))
            .size(px(16.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .children(ui::spot(|| format!("resize-{id}")))
            .when(!resizing, |c| c.opacity(0.0).group_hover(group.clone(), |s| s.opacity(1.0)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.press_resize(&corner_id, event.position, cx);
                }),
            )
            .child(
                div()
                    .size(px(8.0))
                    .border_r_2()
                    .border_b_2()
                    .rounded_br(px(3.0))
                    .border_color(rgb(theme::muted_foreground())),
            );
        div()
            .id(SharedString::from(format!("board-item-{id}")))
            .group(group)
            .relative()
            .min_w_0()
            .flex()
            .flex_col()
            .col_span(span as u16)
            .when(faded, |cell| cell.opacity(0.5))
            .child(track(&self.laid, id))
            .children(ui::spot(|| format!("board-item-{id}")))
            .child(card)
            .when(target, |cell| {
                cell.child(
                    div()
                        .absolute()
                        .top(px(-4.0))
                        .bottom(px(-4.0))
                        .left(px(-4.0))
                        .right(px(-4.0))
                        .rounded(px(16.0))
                        .border_2()
                        .border_color(rgb(theme::info())),
                )
            })
            .child(corner)
            .into_any_element()
    }

    /// The Layout button in item `id`'s title bar, which opens its menu: the columns it spans, and a block's height.
    pub(super) fn layout_button(&self, id: &str, title: &str, cx: &mut Context<Self>) -> AnyElement {
        let open = self.layout_menu.as_deref() == Some(id);
        let key = format!("layout-{id}");
        let target = id.to_owned();
        ui::icon_button(SharedString::from(key.clone()), Icon::Columns, format!("Layout of {title}"), ButtonSize::Xs)
            .aria_expanded(open)
            .child(track(&self.triggers, id))
            .children(ui::spot(|| format!("layout-{id}")))
            .map(|button| ui::behaviors::note_press(button, key.clone(), open))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let was_open = ui::behaviors::was_open(key.clone(), open, cx);
                this.layout_menu = (!was_open).then(|| target.clone());
                cx.notify();
            }))
            .into_any_element()
    }

    /// The open Layout menu, under its button.
    pub(super) fn layout_menu_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.layout_menu.clone()?;
        let trigger = self.triggers.borrow().get(&id).copied()?;
        let data = self.data.clone()?;
        let item = data.items.iter().find(|item| item.id() == id)?;
        let span = data.span(&id);
        let mut menu = ui::menu("layout-menu", "Layout");
        let widths = (1..self.cols).map(|n| (Some(n), format!("{n} column{}", if n == 1 { "" } else { "s" })));
        for (n, (width, label)) in std::iter::once((None, "Full width".to_owned())).chain(widths).enumerate() {
            let current = span.filter(|&s| s < self.cols) == width;
            let target = id.clone();
            menu = menu.child(
                ui::menu_item(
                    SharedString::from(format!("layout-width-{n}")),
                    if current { Icon::Check } else { Icon::Columns },
                    label,
                    false,
                    false,
                )
                .aria_selected(current)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_layout(&target, Some(width.unwrap_or(0)), 0, cx)
                })),
            );
        }
        if let Item::Block { plugin_id, block_id, height, .. } = item {
            let least = self.block_min_height(plugin_id, block_id);
            let now = height.unwrap_or(least).clamp(least, super::items::BLOCK_MAX_HEIGHT);
            let (taller, shorter) = (id.clone(), id.clone());
            menu = menu
                .child(ui::menu_separator())
                .child(
                    ui::menu_item("layout-taller", Icon::ArrowDown, "Taller", false, now >= super::items::BLOCK_MAX_HEIGHT)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_layout(&taller, None, STEP as i32, cx)
                        })),
                )
                .child(
                    ui::menu_item("layout-shorter", Icon::ArrowUp, "Shorter", false, now <= least)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_layout(&shorter, None, -(STEP as i32), cx)
                        })),
                );
        }
        let menu = bind_layer(
            menu,
            cx.listener(move |this, reason: &DismissReason, _, cx| {
                // A press on the button that opened it is its own toggle.
                if let DismissReason::OutsidePress(at) = reason
                    && trigger.contains(at)
                {
                    return;
                }
                this.layout_menu = None;
                cx.notify();
            }),
        );
        Some(ui::dropdown_menu(trigger, true, menu))
    }

    /// The least height of a block, as its plugin asks.
    pub(super) fn block_min_height(&self, plugin: &str, block: &str) -> u32 {
        self.blocks
            .iter()
            .find(|b| b.plugin == plugin && b.id == block)
            .map_or(wings_spaces::project_info::MIN_HEIGHT, |b| b.min_height)
    }

    /// The Layout menu's change: `span` columns (0 is the full width), and for a block a height `by` points taller.
    pub(super) fn set_layout(&mut self, id: &str, span: Option<u8>, by: i32, cx: &mut Context<Self>) {
        self.layout_menu = None;
        let Some(data) = self.data.clone() else { return };
        let Some(item) = data.items.iter().find(|item| item.id() == id) else { return };
        let span = span.unwrap_or_else(|| data.span(id).unwrap_or(0));
        let height = match item {
            Item::Block { plugin_id, block_id, height, .. } if by != 0 => {
                let least = self.block_min_height(plugin_id, block_id);
                let from = height.unwrap_or(least).clamp(least, super::items::BLOCK_MAX_HEIGHT) as i32;
                Some((from + by).clamp(least as i32, super::items::BLOCK_MAX_HEIGHT as i32) as u32)
            }
            _ => None,
        };
        self.act(Op::SetLayout { id: id.to_owned(), span, height }, cx);
        cx.notify();
    }
}

/// A canvas that notes in `map`, under `id`, where its parent is drawn.
pub(super) fn track(map: &Laid, id: &str) -> AnyElement {
    let (map, id) = (map.clone(), id.to_owned());
    canvas(
        move |bounds, _, _| {
            map.borrow_mut().insert(id.clone(), bounds);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_board_holds_as_many_columns_as_its_width_fits() {
        assert_eq!(columns(280.0), 1);
        assert_eq!(columns(615.0), 1);
        assert_eq!(columns(616.0), 2);
        assert_eq!(columns(931.0), 2);
        assert_eq!(columns(932.0), 3);
        assert_eq!(columns(3000.0), MAX_SPAN);
    }

    #[test]
    fn items_fill_rows_in_order_and_one_that_does_not_fit_starts_the_next() {
        assert_eq!(rows(&[1, 1, 1, 2, 2, 3], 3), vec![
            vec![(0, 1), (1, 1), (2, 1)],
            vec![(3, 2)],
            vec![(4, 2)],
            vec![(5, 3)],
        ]);
        // On a narrower board a wide item takes the whole row.
        assert_eq!(rows(&[3, 1, 1], 2), vec![vec![(0, 2)], vec![(1, 1), (2, 1)]]);
        assert_eq!(rows(&[2, 1], 1), vec![vec![(0, 1)], vec![(1, 1)]]);
        assert!(rows(&[], 3).is_empty());
        assert_eq!(shown_span(None, 2), 2);
        assert_eq!(shown_span(Some(3), 2), 2);
        assert_eq!(shown_span(Some(1), 3), 1);
    }

    #[test]
    fn a_resize_steps_by_whole_columns_and_rows() {
        // Columns 300 wide: past half a column and its gap, it takes one more.
        assert_eq!(resized_span(1, 300.0, 157.0, 3), 1);
        assert_eq!(resized_span(1, 300.0, 159.0, 3), 2);
        assert_eq!(resized_span(1, 300.0, 900.0, 3), 3);
        assert_eq!(resized_span(2, 300.0, -400.0, 3), 1);
        assert_eq!(resized_span(1, 300.0, 900.0, 2), 2);
        assert_eq!(resized_height(200, 19.0, 120, 1200), 200);
        assert_eq!(resized_height(200, 21.0, 120, 1200), 240);
        assert_eq!(resized_height(200, -500.0, 120, 1200), 120);
        assert_eq!(resized_height(200, 5000.0, 120, 1200), 1200);
        assert_eq!(stored_span(2, 2), 0);
        assert_eq!(stored_span(1, 3), 1);
    }
}
