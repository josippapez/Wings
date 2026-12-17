//! A `Split`: its panes, edge and floating card.
use super::*;

impl PageView {
    /// Each pane scrolls on its own, as plugin-ui.css's `.w-split-pane { overflow: auto }`: Disk usage's list of
    /// files ran past the bottom of its tab. With `side: "end"` the fixed pane is on the right, borderless with 12
    /// points round it, for floating cards, and the other pane doesn't scroll: it is a page that fills its frame and
    /// scrolls what it holds itself. That fixed pane isn't drawn while the split is narrower than `collapseBelow`
    /// (unless pinned), or when it holds nothing.
    pub(super) fn split(&self, split: &tree::Split, cx: &mut Context<Self>) -> AnyElement {
        let id = split.id;
        // Measures the split's own width, which the fixed pane doesn't change, and draws again only when it crosses
        // the threshold. A drag that crosses it shows or hides the pane a frame late, which nobody sees as wrong, and
        // it saves sizing the split from what it holds.
        let (collapse_below, inset_below) = (split.collapse_below, split.inset_below.filter(|_| split.float));
        let (inset_column, inset_least, pane) = (split.inset_column, split.inset_least, self.split_size(split));
        let resizable = split.dock && split.on_resize.is_some();
        // A docked column with `insetColumn` keeps start's centred column where it would be without the column, so it needs the
        // width and the step too, but only while the column shows: a closed pane's steps drew the page for nothing on every resize.
        let keeps_column = split.dock && split.fixed_end && !split.float && inset_column.is_some() && !split.end.is_empty();
        let pinned = split.pinned;
        let tracks = inset_below.is_some() || keeps_column;
        // The step this draw sets the column in by, worked out from the width the split was measured at and the column's width now:
        // a drag of the edge moves it each step, and read back from the measure of the frame before, the page drew again each
        // step to catch up, with the column a frame behind the pointer.
        let rendered = inset_column.filter(|_| keeps_column).and_then(|column| match self.split_narrow.get(&id) {
            Some(true) if !pinned => Some(0.0),
            _ => self.split_widths.get(&id).map(|width| docked_pad(*width, pane, column, inset_least)),
        });
        let measure = (collapse_below.is_some() || inset_below.is_some() || resizable || keeps_column).then(|| {
            let entity = cx.entity();
            let on_narrow = split.on_narrow.clone();
            canvas(
                move |bounds, _, cx| {
                    let width = bounds.size.width.as_f32();
                    let narrow = collapse_below.is_some_and(|below| width < below);
                    let inset = keeps_column || inset_below.is_some_and(|below| width >= below);
                    let by = match (inset, inset_column) {
                        (true, Some(column)) if keeps_column => match narrow && !pinned {
                            true => 0.0,
                            false => docked_pad(width, pane, column, inset_least),
                        },
                        (true, _) => inset_by(width, pane, inset_column),
                        _ => 0.0,
                    };
                    entity.update(cx, |view, cx| {
                        view.split_widths.insert(id, width);
                        let moved = view.split_narrow.insert(id, narrow) != Some(narrow);
                        let was = if tracks { view.split_inset.insert(id, (inset, by)) } else { None };
                        // The page hears when the split crosses a threshold; a step of how far it is set in only draws this view.
                        let crossed = moved || (inset_below.is_some() && was.map(|(was, _)| was) != Some(inset));
                        // Only a split that sets its start in has a step to draw; any other, measured once per frame, drew its page
                        // again on every frame it was drawn.
                        let stale = match keeps_column {
                            true => rendered != Some(by),
                            false => tracks && was.map(|(_, was)| was) != Some(by),
                        };
                        if crossed || stale {
                            cx.notify();
                        }
                        if crossed {
                            if let Some(handler) = &on_narrow {
                                let mut payload = serde_json::json!({ "narrow": narrow });
                                if inset_below.is_some() {
                                    payload["inset"] = serde_json::json!(inset);
                                }
                                view.send(handler, Some(&payload));
                            }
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
        let narrow = self.split_narrow.get(&id).copied().unwrap_or(false);
        let fixed = if split.fixed_end { &split.end } else { &split.start };
        let drawn = !fixed.is_empty() && (split.pinned || !narrow);
        let fixed_pane = |name: &'static str| {
            div()
                .id(ElementId::NamedInteger(name.into(), id))
                .overflow_y_scroll()
                .w(px(split.size))
                .max_w(relative(0.5))
                .flex_none()
                .min_h_0()
                .flex()
                .flex_col()
        };
        let container = div().relative().flex_1().min_h_0().min_w_0().flex().children(measure);
        if split.fixed_end && split.float {
            return self.floating_split(split, container, cx);
        }
        if split.fixed_end && split.dock {
            // The column opens and closes by sliding (`slide_split`); while it closes it holds what it held.
            let slid = self.slide_split(id, drawn, &split.end, cx);
            let showing = drawn || slid.leaving;
            let end: &[Node] = if split.end.is_empty() { &slid.held } else { &split.end };
            // Never while the edge is dragged: the width follows the pointer.
            let moving = slid.started.is_some() && !self.split_dragging(id);
            // The width the column has at rest, which a column that may take half the page at most keeps while it moves.
            let width = self.split_size(split);
            let width = match (resizable, self.split_widths.get(&id)) {
                (false, Some(whole)) => width.min(whole * 0.5),
                _ => width,
            };
            // A column docked beside `start`: flush, full height, a hairline between (unless `hairline: false`), and what it
            // holds shares its height.
            // With `onResize` its inner edge is dragged: the width is the app's while it moves (`split_size`).
            let column = div()
                .id(ElementId::NamedInteger("page-split-dock".into(), id))
                .relative()
                .w(px(if moving { width * slid.share } else { width }))
                .when(!resizable, |column| column.max_w(relative(0.5)))
                .flex_none()
                .min_h_0()
                .flex()
                .flex_col()
                .when(moving, |column| column.opacity(slid.fade))
                // A page whose column holds a card of its own (`hairline: false`) has no line between: beside the card's edge it
                // read as a second border. Dragged, the edge still lights its own line.
                .when(split.hairline, |column| column.border_l_1().border_color(rgba(ui::HAIRLINE)))
                .children(ui::spot(move || format!("page-split-dock-{id}")))
                // The pane keeps its width as the column opens: it is wiped in from its right edge, not squeezed.
                .child(ui::clip(
                    if moving { slid.fade } else { 1.0 },
                    div()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .flex()
                        .justify_end()
                        .when(moving, |clip| clip.overflow_hidden())
                        // The wipe cuts off the pane's left side on purpose while the column opens or closes: the screenshots'
                        // check, run mid-slide, said the chat's terminal card ran past its column's left edge.
                        .children(moving.then(ui::cutoff::clips_on_purpose).flatten())
                        .child(
                            div()
                                .h_full()
                                .min_h_0()
                                .flex()
                                .flex_col()
                                .map(|inner| if moving { inner.w(px(width)).flex_none() } else { inner.w_full() })
                                .children(self.held_nodes(end, split.end.is_empty(), cx)),
                        ),
                ))
                .when(resizable && !slid.leaving, |column| column.child(self.split_edge(split, cx)));
            // Padding on the left puts start's centred column where `docked_pad` worked out, eased in with the column.
            let keep = match self.split_inset.get(&id) {
                Some((_, by)) if keeps_column && drawn && !split.end.is_empty() => rendered.unwrap_or(*by),
                Some((_, by)) if slid.leaving && inset_column.is_some() => *by,
                _ => 0.0,
            } * if moving { slid.share } else { 1.0 };
            let before = self.dock_pad.replace(keep);
            let start = self.nodes(&split.start, cx);
            self.dock_pad.set(before);
            return container
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .when(keep > 0.0, |main| main.pl(px(keep)))
                        .children(start),
                )
                .when(showing, |el| el.child(slid.frames(column, id)))
                .into_any_element();
        }
        if split.fixed_end {
            return container
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .children(self.nodes(&split.start, cx)),
                )
                .when(drawn, |el| {
                    el.child(fixed_pane("page-split-end-fixed").p(px(12.0)).gap(px(8.0)).children(self.nodes(&split.end, cx)))
                })
                .into_any_element();
        }
        let gutter = px(gap(split.gap));
        container
            .when(drawn, |el| {
                el.child(
                    fixed_pane("page-split-start")
                        .pr(gutter)
                        .when(split.hairline, |pane| pane.border_r_1().border_color(rgba(ui::HAIRLINE)))
                        .children(self.nodes(&split.start, cx)),
                )
            })
            .child(
                div()
                    .id(ElementId::NamedInteger("page-split-end".into(), id))
                    .overflow_y_scroll()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .when(drawn, |el| el.pl(gutter))
                    .children(self.nodes(&split.end, cx)),
            )
            .into_any_element()
    }

    /// The inner edge of a docked column with `onResize`: the grab area on the column's left, its hairline lit while the
    /// pointer is on it or drags it, and a double press that sends the page's `resetSize`.
    pub(super) fn split_edge(&self, split: &tree::Split, cx: &mut Context<Self>) -> AnyElement {
        let (start, reset) = (split.clone(), split.clone());
        ui::resize_edge(
            "page-split-dock-edge",
            "Resize column",
            ui::Side::Right,
            self.split_dragging(split.id),
            cx,
            move |this, x, _, cx| this.start_split_drag(&start, x, cx),
            |this, x, _, cx| this.split_drag_to(x, cx),
            Self::end_split_drag,
        )
        .left(px(-ui::RESIZE_EDGE))
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                if event.click_count == 2 {
                    this.reset_split(&reset, cx);
                }
            }),
        )
        .into_any_element()
    }

    /// A split with `float: true`: `start` takes the whole width and the fixed `end` pane floats over its right edge,
    /// as tall as what it holds, so the main pane never moves for it. The page decides when it shows (it hears
    /// `onNarrow`). With `onClose` the pane is open over the content: it has the keyboard, Escape in it and a press
    /// outside it send `onClose`.
    pub(super) fn floating_split(&self, split: &tree::Split, container: gpui::Div, cx: &mut Context<Self>) -> AnyElement {
        let id = split.id;
        // The pane fades in from its edge and out again (`slide_split`); closing, it holds what it held.
        let slid = self.slide_split(id, !split.end.is_empty(), &split.end, cx);
        let leaving = slid.leaving && split.end.is_empty();
        let end: &[Node] = if leaving { &slid.held } else { &split.end };
        // Set in by the pane's width where the split has room, so nothing of the main pane goes under the pane.
        let inset = match self.split_inset.get(&id) {
            Some((true, by)) if !end.is_empty() => *by * if slid.started.is_some() { slid.share } else { 1.0 },
            _ => 0.0,
        };
        let main = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .when(inset > 0.0, |main| main.pr(px(inset)))
            .children(self.nodes(&split.start, cx));
        if end.is_empty() {
            return container.child(main).into_any_element();
        }
        // A field of the start's under the pane, being typed in, draws its text under the pane, in place.
        let over = Rc::new(Cell::new(gpui::Bounds::default()));
        let container = container.child(ui::under(over.clone(), main));
        // A card that scrolls what it holds (`scroll: true`) shrinks to the pane, which then neither scrolls nor clips: its
        // clip cut off the card's foot and its shadow. Any other pane scrolls as a whole.
        let card_scrolls = end.iter().any(|node| matches!(node, Node::Card(card) if card.scrolls));
        let mut pane = div()
            .id(ElementId::NamedInteger("page-split-float".into(), id))
            .absolute()
            .top_0()
            .right_0()
            .w(px(split.size))
            .max_w(relative(0.5))
            .max_h(relative(1.0))
            .when(!card_scrolls, |pane| pane.overflow_y_scroll())
            // The pane, not its cards, keeps the pointer from the page under it: a card that did was hit first and hid
            // the pane from the wheel, so a panel taller than the page didn't scroll.
            .occlude()
            .p(px(super::node::FLOAT_PANE_PAD))
            .flex()
            .flex_col()
            .gap(px(8.0));
        let mut container = container;
        // A press on a button that opened the pane, before it showed, isn't one now.
        self.pressed_button.set(false);
        if let Some(close) = split.on_close.clone().filter(|_| !leaving) {
            let focus = self.sheet_focus.borrow_mut().entry(id).or_insert_with(|| cx.focus_handle()).clone();
            self.sheets_drawn.borrow_mut().push((id, focus.clone()));
            // A press beside the split, on the page's header, another pane or the sidebar, closes it too, unless it is on
            // one of the page's buttons: the one that opened the pane closes it with its own click, which would open it
            // again after the press closed it. While a menu is open, the press is the menu's to close.
            let outside = close.clone();
            container = container.on_mouse_down_out(cx.listener(move |view, _, _, _| {
                if !view.pressed_button.take() && !view.shows_menu() {
                    view.act(&outside, None);
                }
            }));
            let on_press = close.clone();
            // Over the page's terminals too, which the window draws in a layer over the page: a press on one is a press
            // outside the pane.
            container = container.child(self.over_terminals(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |view, _, _, _| view.act(&on_press, None)))
                    .into_any_element(),
            ));
            let page = cx.entity();
            pane = pane.track_focus(&focus).capture_escape(move |_, window, cx| {
                page.update(cx, |view, _| {
                    if view.shows_menu() {
                        return false;
                    }
                    view.send(&close, None);
                    window.prevent_default();
                    true
                })
            });
        }
        // The cards' surface is see-through, which only shows once the pane floats over the page's text: an opaque layer
        // under them, at the raised card's radius, keeps that text out, and the pointer with it. It is the dialogs' and
        // menus' lighter fill with their deep soft shadow, so the pane stands off the page as they do: on the page's own
        // colour only its light edge told it apart, which read as an outline.
        // Pills under the cards float on their own, each on its own opaque base, not on the cards' layer.
        let (alone, backed): (Vec<Node>, Vec<Node>) = end.iter().cloned().partition(pills_only);
        // Each says where it is (`ui::cover`), so a web view the window draws over the page (the browser beside the chat)
        // gives way where the pane lies over it, instead of hiding it.
        let under = div()
            .map(|under| if card_scrolls { ui::material::floating(under) } else { ui::material::floating_within(under, super::node::FLOAT_PANE_PAD) })
            .id(ElementId::NamedInteger("page-split-float-under".into(), id))
            .flex()
            .flex_col()
            .when(card_scrolls, |under| under.min_h_0())
            .gap(px(8.0))
            .rounded(px(14.0))
            .children(ui::spot(move || format!("page-split-float-under-{id}")))
            .child(ui::bounds_into(over))
            .children(super::node::in_float_pane(|| self.nodes(&backed, cx)));
        let under = ui::cover(under).rounded(14.0);
        // Over the page's terminals (`over_terminals`), as a sheet is: their layer draws over everything in the page.
        let moving = slid.started.is_some();
        let pane = pane
            .child(under)
            .children(self.nodes(&alone, cx).into_iter().map(|pill| ui::cover(pill).rounded(14.0)))
            .when(moving, |pane| pane.opacity(slid.fade).right(px(-slid.offset())));
        container.child(self.over_terminals(slid.frames_of(pane))).into_any_element()
    }
}

/// A pill card, or a row of nothing but pill cards.
fn pills_only(node: &Node) -> bool {
    match node {
        Node::Card(card) => card.pill,
        Node::Row(row) => !row.children.is_empty() && row.children.iter().all(pills_only),
        _ => false,
    }
}

impl PageView {
    /// A `ByWidth`: its narrow layout while it is narrower than `below`, else its wide one. It measures its own width as
    /// a split with `collapseBelow` does and draws again only when that crosses `below`, so a drag that crosses it
    /// changes the layout a frame late, and one that doesn't draws nothing more.
    pub(super) fn by_width(&self, fit: &tree::ByWidth, cx: &mut Context<Self>) -> AnyElement {
        let (id, below) = (fit.id, fit.below);
        let entity = cx.entity();
        let measure = canvas(
            move |bounds, _, cx| {
                let narrow = bounds.size.width.as_f32() < below;
                entity.update(cx, |view, cx| {
                    if view.split_narrow.insert(id, narrow) != Some(narrow) {
                        cx.notify();
                    }
                })
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let narrow = self.split_narrow.get(&id).copied().unwrap_or(false);
        div()
            .relative()
            .min_w_0()
            .flex()
            .flex_col()
            .child(measure)
            .children(self.nodes(if narrow { &fit.narrow } else { &fit.wide }, cx))
            .into_any_element()
    }
}
