//! The `PromptRail`: a window of ticks around the prompt in view, painted in one canvas, and the list of every prompt
//! that opens over them when pointed at, with a search field and the start of a reply under it. The page sends the words
//! once; the list, what is typed in it and how far it is scrolled are the view's own state, so none of it reaches the
//! page. Only picking a prompt does, with the mark's index.
//!
//! The list draws in the window's layer for what changes without its page (`live::Kind::Hovers`), as a searchable menu
//! does (`menu_search_view`): the page leaves a live slot on the rail, and opening, hovering, typing and scrolling draw
//! the layer alone.

use super::*;
use crate::text_field::{FieldEvent, TextField};
use crate::ui::behaviors::{DismissReason, FocusRecovery, bind_layer, popup_at};
use crate::ui::{live, motion};
use gpui::{
    Bounds, ClickEvent, DispatchPhase, Entity, HighlightStyle, HitboxBehavior, ListAlignment, ListOffset, ListState,
    MouseMoveEvent, ScrollEvent, StyledText, WeakEntity, canvas, fill, list, point, size,
};
use std::ops::Range;
use std::sync::Arc;
use tree::{PromptRail, prompt_rail as geo};
use wings_agents::history::{fold, highlights, terms};

/// The layer the list draws in.
const LAYER: live::Kind = live::Kind::Hovers;
/// How wide a rail beside a column is: the longest tick with its margin, and the room it leaves before the column.
const BESIDE_WIDTH: f32 = 64.0;
const BESIDE_GAP: f32 = 28.0;

/// The list's panel: its width, the room it keeps from the rail's and the window's edges, and the least height it takes
/// in a short rail.
const PANEL_WIDTH: f32 = 332.0;
const PANEL_LEFT: f32 = 4.0;
const PANEL_MARGIN: f32 = 8.0;
const PANEL_LEAST: f32 = 260.0;
/// The search field's row, the foot with the start of a reply, and the rows of the list. Each is fixed, so nothing
/// shifts and the current row can be put in the middle.
const FIELD_HEIGHT: f32 = 40.0;
const FOOT_HEIGHT: f32 = 61.0;
const ROW_HEIGHT: f32 = 28.0;
const REPLY_ROW_HEIGHT: f32 = 46.0;
const DAY_HEIGHT: f32 = 30.0;

/// How long the pointer may be on neither the rail nor the list before it closes.
pub(crate) const GRACE: Duration = Duration::from_millis(150);
/// The most characters typed in the search field.
const MAX_QUERY_CHARS: usize = 200;
/// How long the long tick takes to move to the prompt now in view.
const FOCUS_EASE: std::time::Duration = std::time::Duration::from_millis(150);

/// What the view keeps of a rail between renders.
#[derive(Default)]
pub(super) struct RailState {
    bounds: Bounds<Pixels>,
    over_rail: bool,
    over_panel: bool,
    /// The list was closed with the pointer on the rail: pointing opens it again only once the pointer has left.
    shut: bool,
    /// How wide the page beside a `beside` rail is, as last drawn: it shows only where the column leaves it room.
    room: f32,
    /// Where the long tick is, as a mark position that eases toward `current` when the page moves it.
    focus: Option<crate::ui::motion::Transition>,
    /// When the ease ends: the rail asks for frames until then.
    focus_until: Option<std::time::Instant>,
    panel: Option<Panel>,
}

/// The open list.
struct Panel {
    field: Entity<TextField>,
    list: ListState,
    /// The mark the pointer or the arrow keys are on.
    highlight: Option<usize>,
    rows: Rc<Vec<Row>>,
    /// What `rows` were found for: the typed text and the marks.
    built: Option<(String, Arc<Vec<tree::prompt_rail::Mark>>)>,
    recovery: FocusRecovery,
}

/// A row of the list: a day's heading, or a prompt with where the searched words are in it.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    Day(String),
    Mark {
        at: usize,
        title: String,
        marked: Vec<Range<usize>>,
        /// The part of the reply that matched, shown when the title doesn't hold every word.
        reply: Option<(String, Vec<Range<usize>>)>,
    },
}

impl Row {
    fn height(&self) -> f32 {
        match self {
            Row::Day(_) => DAY_HEIGHT,
            Row::Mark { reply: Some(_), .. } => REPLY_ROW_HEIGHT,
            Row::Mark { .. } => ROW_HEIGHT,
        }
    }

    fn mark(&self) -> Option<usize> {
        match self {
            Row::Mark { at, .. } => Some(*at),
            Row::Day(_) => None,
        }
    }
}

/// `text` from a little before its first match, when that is more than `lead` bytes in, so a row cut short still shows
/// what matched.
fn excerpt(text: &str, marked: Vec<Range<usize>>, lead: usize) -> (String, Vec<Range<usize>>) {
    let Some(first) = marked.first().map(|range| range.start).filter(|start| *start > lead) else {
        return (text.to_owned(), marked);
    };
    let mut cut = first - lead / 2;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    cut = text[..cut].rfind(' ').map_or(cut, |space| space + 1);
    let marked = marked.into_iter().map(|range| range.start - cut + '…'.len_utf8()..range.end - cut + '…'.len_utf8()).collect();
    (format!("…{}", &text[cut..]), marked)
}

/// The rows that show for `query`: every prompt while nothing is typed, else those whose first line or reply holds every
/// typed word, in any case; each day's under its heading.
fn found(marks: &[tree::prompt_rail::Mark], query: &str) -> Vec<Row> {
    let terms = terms(query);
    let one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut rows = Vec::new();
    let mut day = "";
    for (at, mark) in marks.iter().enumerate() {
        let title = one_line(&mark.title);
        let (mut marked, mut reply) = (Vec::new(), None);
        let mut title = title;
        if !terms.is_empty() {
            let preview = one_line(&mark.preview);
            let (in_title, in_reply) = (fold(&title), fold(&preview));
            if !terms.iter().all(|term| in_title.contains(term.as_str()) || in_reply.contains(term.as_str())) {
                continue;
            }
            if !terms.iter().all(|term| in_title.contains(term.as_str())) {
                reply = Some(excerpt(&preview, highlights(&preview, &terms), 30));
            }
            (title, marked) = excerpt(&title, highlights(&title, &terms), 28);
        }
        // A prompt with no reply has no day: it stays under the heading before it.
        if !mark.day.is_empty() && mark.day != day {
            day = &mark.day;
            rows.push(Row::Day(day.to_owned()));
        }
        rows.push(Row::Mark { at, title, marked, reply });
    }
    rows
}

/// The mark drawn lit, whose reply the foot shows and Enter picks: the one pointed at or arrowed to while it shows, else
/// the first match once something is typed, else the current one.
fn lit(highlight: Option<usize>, rows: &[Row], typed: bool, current: usize) -> Option<usize> {
    let shows = |at: &usize| rows.iter().any(|row| row.mark() == Some(*at));
    highlight
        .filter(shows)
        .or_else(|| if typed { rows.iter().find_map(Row::mark) } else { Some(current).filter(shows) })
}

/// Scrolls `list` so row `at` of `rows` is in the middle of a list `height` tall.
fn centre_row(list: &ListState, rows: &[Row], at: usize, height: f32) {
    let mut room = ((height - rows[at].height()) / 2.0).max(0.0);
    let mut item_ix = at;
    let mut offset = 0.0;
    while room > 0.0 && item_ix > 0 {
        item_ix -= 1;
        let tall = rows[item_ix].height();
        offset = (tall - room).max(0.0);
        room -= tall;
    }
    list.scroll_to(ListOffset { item_ix, offset_in_item: px(offset) });
}

/// The panel's height beside a rail `rail` tall in a window `window` tall.
fn panel_height(rail: f32, window: f32) -> f32 {
    (rail - 2.0 * PANEL_MARGIN).max(PANEL_LEAST).min(window - 2.0 * PANEL_MARGIN)
}

fn mix(from: gpui::Rgba, to: gpui::Rgba, by: f32) -> gpui::Rgba {
    let lerp = |a: f32, b: f32| a + (b - a) * by;
    gpui::Rgba { r: lerp(from.r, to.r), g: lerp(from.g, to.g), b: lerp(from.b, to.b), a: lerp(from.a, to.a) }
}

#[derive(Clone, Copy)]
enum Part {
    Rail,
    Panel,
}

impl PageView {
    pub(super) fn prompt_rail(&self, rail: &PromptRail, cx: &mut Context<Self>) -> AnyElement {
        let id = rail.id;
        let count = rail.marks.len();
        let current = rail.current;
        let room = self.prompt_rails.borrow().get(&id).map_or(0.0, |state| state.room);
        let entity = cx.entity();
        let surface = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, cx| {
                // On the way down: the conversation is drawn over the rail, so on the way up it would take the wheel first.
                // The open list covers the rail and scrolls itself; before it opens, the wheel opens it.
                window.on_mouse_event({
                    let entity = entity.clone();
                    move |_: &ScrollEvent, phase, window, cx| {
                        if count > 0 && phase == DispatchPhase::Capture && hitbox.should_handle_scroll(window) {
                            entity.update(cx, |view, cx| view.open_rail_panel(id, count, window, cx));
                            cx.stop_propagation();
                        }
                    }
                });
                let height = f32::from(bounds.size.height);
                let now = cx.background_executor().now();
                let snap = crate::ui::motion::reduced(cx);
                let (focus, easing) = entity.update(cx, |view, _| {
                    let mut states = view.prompt_rails.borrow_mut();
                    let state = states.entry(id).or_default();
                    state.bounds = bounds;
                    // The long tick follows `current` along an ease, so a page that moves it doesn't make it jump.
                    let to = current as f32;
                    let moving = state.focus.unwrap_or_else(|| crate::ui::motion::Transition::at(to, now));
                    if snap {
                        state.focus = Some(crate::ui::motion::Transition::at(to, now));
                        state.focus_until = None;
                    } else if moving.target() != to {
                        state.focus = Some(moving.retarget(to, FOCUS_EASE, crate::ui::motion::EASE_OUT_SOFT, now));
                        state.focus_until = Some(now + FOCUS_EASE);
                    } else {
                        state.focus = Some(moving);
                    }
                    let easing = state.focus_until.is_some_and(|end| now < end);
                    (state.focus.map_or(to, |focus| focus.value(now)), easing)
                });
                if easing {
                    window.request_animation_frame();
                }
                let first = geo::first(focus, count, height);
                let last = ((first + geo::shown(count, height) as f32).ceil() as usize).min(count);
                for at in first as usize..last {
                    let mut rest = rgba(theme::palette().muted_foreground << 8 | 0x80);
                    if let Some(alpha) = geo::fade(at, count, height, first) {
                        rest.a = alpha;
                    }
                    let color = mix(rest, rgb(theme::palette().foreground), geo::weight(at, focus));
                    let centre = geo::centre(at, count, height, first);
                    let tick = Bounds::new(
                        point(bounds.origin.x + px(geo::PAD_X), bounds.origin.y + px(centre - geo::TICK_HEIGHT / 2.0)),
                        size(px(geo::length(at, focus)), px(geo::TICK_HEIGHT)),
                    );
                    window.paint_quad(fill(tick, color).corner_radii(px(geo::TICK_HEIGHT / 2.0)));
                }
            },
        )
        .absolute()
        .size_full();
        let draw = PanelDraw {
            view: cx.entity().downgrade(),
            id,
            marks: rail.marks.clone(),
            current,
            on_select: rail.on_select.clone(),
        };
        let slot = format!("page-prompt-rail-{}-{id}", cx.entity_id());
        let rail_view = div()
            .id(ElementId::NamedInteger("page-prompt-rail".into(), id))
            .role(Role::List)
            .aria_label(format!("{count} prompts"))
            .relative()
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(surface)
            .child(div().absolute().top_0().left_0().size_full().child(live::slot(LAYER, slot, draw)))
            .on_mouse_move(cx.listener(move |view, event: &MouseMoveEvent, window, cx| {
                if event.pressed_button.is_none() {
                    view.prompt_rail_point(id, count, event.position, window, cx);
                }
            }))
            .on_hover(cx.listener(move |view, over: &bool, window, cx| {
                view.prompt_rail_over(id, Part::Rail, *over, window, cx);
            }))
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                if count > 0 && event.mouse_position().is_some_and(|at| view.on_rail_ticks(id, count, at)) {
                    view.open_rail_panel(id, count, window, cx);
                    view.focus_rail_search(id, window, cx);
                }
            }));
        let Some(column) = rail.beside else {
            return rail_view.into_any_element();
        };
        // Over the page, against the left of its centred column: only the ticks take the pointer, so the page under the
        // rest scrolls and clicks as before. It shows once the page is known to leave it room.
        // The column is centred in the room this page has (`room`), or sits at its left edge when it narrows to it; a docked pane
        // sets the page in from the left (`dock_pad`), and that padding is room for the rail too: only what is left of the
        // column counts, not the pane at its right.
        let pad = self.dock_pad.get();
        let left = ((room - column) / 2.0).max(0.0);
        let entity = cx.entity();
        let measure = canvas(
            move |bounds, _, cx| {
                let width = f32::from(bounds.size.width);
                entity.update(cx, |view, cx| {
                    let changed = {
                        let mut states = view.prompt_rails.borrow_mut();
                        let state = states.entry(id).or_default();
                        let changed = (state.room - width).abs() > 0.5;
                        state.room = width;
                        changed
                    };
                    if changed {
                        cx.notify();
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(measure)
            .when(room > 0.0 && left + pad >= BESIDE_WIDTH + BESIDE_GAP, |el| {
                // Where the rail sits comes from this frame's layout, not from `room`: a stand-in as wide as the column, centred
                // and shrinking to the room as the column does, with the rail hung off its left. `room` is the last frame's width,
                // and while a pane slides it changes every frame, so a rail placed from it ran a frame behind the column.
                el.child(
                    div()
                        .relative()
                        .h_full()
                        .w(px(column))
                        .flex_shrink(1.0)
                        .min_w_0()
                        .child(div().absolute().top_0().bottom_0().left(px(-(BESIDE_WIDTH + BESIDE_GAP))).w(px(BESIDE_WIDTH)).flex().child(rail_view.w(px(BESIDE_WIDTH)).flex_none())),
                )
            })
            .into_any_element()
    }

    /// Whether `position` (in the window) is on rail `id`'s group of ticks, not the empty strip above or below it.
    fn on_rail_ticks(&self, id: u64, count: usize, position: gpui::Point<Pixels>) -> bool {
        self.prompt_rails.borrow().get(&id).is_some_and(|state| {
            let y = f32::from(position.y - state.bounds.origin.y);
            let (top, foot) = geo::span(count, f32::from(state.bounds.size.height));
            y >= top - geo::PAD_Y && y <= foot + geo::PAD_Y
        })
    }

    /// The pointer moved over the rail: on its ticks, the list opens.
    fn prompt_rail_point(&mut self, id: u64, count: usize, position: gpui::Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let on = count > 0 && self.on_rail_ticks(id, count, position);
        let shut = {
            let mut states = self.prompt_rails.borrow_mut();
            let state = states.entry(id).or_default();
            state.over_rail = true;
            state.shut &= on;
            state.shut
        };
        if on && !shut {
            self.open_rail_panel(id, count, window, cx);
        }
    }

    /// Opens rail `id`'s list, unless it is open. It doesn't take the keyboard.
    fn open_rail_panel(&mut self, id: u64, count: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt_rails.borrow().get(&id).is_some_and(|state| state.panel.is_some()) {
            return;
        }
        let words = format!("Search {}", prompts(count));
        let field = cx.new(|cx| {
            let mut field = TextField::new(Role::SearchInput, "Search prompts", words, px(0.0), cx);
            field.fill = true;
            field.bare = true;
            field.max_chars = Some(MAX_QUERY_CHARS);
            field
        });
        // A key draws the layer the list is in, never the page.
        cx.subscribe_in(&field, window, move |view, _, event: &FieldEvent, window, cx| {
            if let FieldEvent::Changed = event {
                if let Some(panel) = view.prompt_rails.borrow_mut().get_mut(&id).and_then(|state| state.panel.as_mut()) {
                    panel.highlight = None;
                }
                live::redraw(LAYER, window, cx);
            }
        })
        .detach();
        let panel = Panel {
            field,
            list: ListState::new(0, ListAlignment::Top, px(200.0)),
            highlight: None,
            rows: Rc::default(),
            built: None,
            recovery: FocusRecovery::default(),
        };
        self.prompt_rails.borrow_mut().entry(id).or_default().panel = Some(panel);
        live::redraw(LAYER, window, cx);
    }

    /// Gives the keyboard to the open list's search field, remembering what had it.
    fn focus_rail_search(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = self.prompt_rails.borrow_mut().get_mut(&id).and_then(|state| state.panel.as_mut()) {
            let focus = panel.field.read(cx).focus_handle(cx);
            if !focus.is_focused(window) {
                panel.recovery.open(&focus, window, cx);
            }
        }
    }

    /// Closes rail `id`'s list and gives the keyboard back, if the search field has it.
    fn close_rail_panel(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut panel) = self.prompt_rails.borrow_mut().get_mut(&id).and_then(|state| {
            state.over_panel = false;
            state.shut = state.bounds.contains(&window.mouse_position());
            state.panel.take()
        }) else {
            return;
        };
        panel.recovery.restore(&panel.field.read(cx).focus_handle(cx), window, cx);
        live::redraw(LAYER, window, cx);
    }

    /// The pointer entered or left the rail or its list. The list stays while the pointer is on either, and while its field
    /// holds text or the keyboard; else it goes a moment after the pointer is on neither.
    fn prompt_rail_over(&mut self, id: u64, part: Part, over: bool, window: &mut Window, cx: &mut Context<Self>) {
        {
            let mut states = self.prompt_rails.borrow_mut();
            let state = states.entry(id).or_default();
            match part {
                Part::Rail => state.over_rail = over,
                Part::Panel => state.over_panel = over,
            }
            if !over && matches!(part, Part::Rail) && !state.bounds.contains(&window.mouse_position()) {
                state.shut = false;
            }
            if over || state.panel.is_none() {
                return;
            }
        }
        cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(GRACE).await;
            let _ = view.update_in(cx, |view, window, cx| {
                let gone = view.prompt_rails.borrow().get(&id).is_some_and(|state| {
                    !state.over_rail
                        && !state.over_panel
                        && state.panel.as_ref().is_some_and(|panel| {
                            let field = panel.field.read(cx);
                            field.text.is_empty() && !field.focus_handle(cx).is_focused(window)
                        })
                });
                if gone {
                    view.close_rail_panel(id, window, cx);
                }
            });
        })
        .detach();
    }

    /// The pointer is on mark `at`'s row.
    fn highlight_rail_row(&mut self, id: u64, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = self.prompt_rails.borrow_mut().get_mut(&id).and_then(|state| state.panel.as_mut()) {
            panel.highlight = Some(at);
            live::redraw(LAYER, window, cx);
        }
    }

    /// The person picked mark `at`: the list closes and the page hears `handler` with its index.
    fn pick_rail_row(&mut self, id: u64, at: usize, handler: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.close_rail_panel(id, window, cx);
        if let Some(handler) = handler {
            self.act(handler, Some(&serde_json::json!({ "index": at })));
        }
    }

    /// Up, Down, Enter or Escape in the open list. Says whether it took the key.
    fn prompt_rail_key(&mut self, id: u64, key: &str, current: usize, handler: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (field, rows, highlight, scroll) = {
            let states = self.prompt_rails.borrow();
            let Some(panel) = states.get(&id).and_then(|state| state.panel.as_ref()) else {
                return false;
            };
            (panel.field.clone(), panel.rows.clone(), panel.highlight, panel.list.clone())
        };
        let typed = !field.read(cx).text.is_empty();
        let at = lit(highlight, &rows, typed, current);
        match key {
            "escape" if typed => {
                field.update(cx, |field, cx| {
                    field.set_text(String::new());
                    cx.notify();
                });
                if let Some(panel) = self.prompt_rails.borrow_mut().get_mut(&id).and_then(|state| state.panel.as_mut()) {
                    panel.highlight = None;
                }
                live::redraw(LAYER, window, cx);
            }
            "escape" => self.close_rail_panel(id, window, cx),
            "enter" => {
                if let Some(at) = at {
                    self.pick_rail_row(id, at, handler, window, cx);
                }
            }
            "up" | "down" => {
                let picks: Vec<usize> = rows.iter().filter_map(Row::mark).collect();
                if let Some(next) = super::menu_search_view::moved(at, &picks, key == "up") {
                    if let Some(row) = rows.iter().position(|row| row.mark() == Some(next)) {
                        scroll.scroll_to_reveal_item(row);
                    }
                    self.highlight_rail_row(id, next, window, cx);
                }
            }
            _ => return false,
        }
        true
    }

    /// Whether `focused` is an open list's search field.
    pub(super) fn holds_rail_search(&self, focused: &gpui::FocusHandle, cx: &gpui::App) -> bool {
        self.prompt_rails
            .borrow()
            .values()
            .any(|state| state.panel.as_ref().is_some_and(|panel| panel.field.read(cx).focus_handle(cx) == *focused))
    }

    /// Where rail `id` was last drawn.
    #[cfg(all(test, feature = "test-support"))]
    pub(crate) fn rail_bounds(&self, id: u64) -> Option<Bounds<Pixels>> {
        let bounds = self.prompt_rails.borrow().get(&id)?.bounds;
        (bounds.size.height > px(0.0)).then_some(bounds)
    }

    /// The open list of rail `id`: its search field and the row at its top.
    #[cfg(all(test, feature = "test-support"))]
    pub(crate) fn rail_panel(&self, id: u64) -> Option<(Entity<TextField>, usize)> {
        let states = self.prompt_rails.borrow();
        let panel = states.get(&id)?.panel.as_ref()?;
        Some((panel.field.clone(), panel.list.logical_scroll_top().item_ix))
    }
}

/// "1 prompt", "12 prompts".
fn prompts(count: usize) -> String {
    format!("{count} prompt{}", if count == 1 { "" } else { "s" })
}

/// The open list, drawn by its layer from what its page last left it.
struct PanelDraw {
    view: WeakEntity<PageView>,
    id: u64,
    marks: Arc<Vec<tree::prompt_rail::Mark>>,
    current: usize,
    on_select: Option<String>,
}

/// `text` with the searched words marked.
fn marked_text(text: &str, marked: &[Range<usize>]) -> StyledText {
    let mark = HighlightStyle {
        color: Some(rgb(theme::palette().foreground).into()),
        background_color: Some(rgba(ui::search_mark()).into()),
        ..Default::default()
    };
    StyledText::new(text.to_owned()).with_highlights(marked.iter().map(|range| (range.clone(), mark)).collect::<Vec<_>>())
}

impl live::Draw for PanelDraw {
    fn pace(&self, _: &Window, _: &gpui::App) -> Option<Duration> {
        None
    }

    fn escapes(&self) -> bool {
        true
    }

    fn draw(&self, _: Duration, _: &gpui::TextStyle, window: &Window, cx: &gpui::App) -> AnyElement {
        let none = || div().into_any_element();
        let Some(page) = self.view.upgrade() else { return none() };
        let mut states = page.read(cx).prompt_rails.borrow_mut();
        let Some(state) = states.get_mut(&self.id) else { return none() };
        let bounds = state.bounds;
        let Some(panel) = state.panel.as_mut() else { return none() };
        let view_size = window.viewport_size();
        let height = panel_height(f32::from(bounds.size.height), f32::from(view_size.height));
        let width = PANEL_WIDTH.min(f32::from(view_size.width) - 2.0 * PANEL_MARGIN);
        let list_height = height - FIELD_HEIGHT - FOOT_HEIGHT - 2.0;
        let query = panel.field.read(cx).text.clone();
        let stale = panel.built.as_ref().is_none_or(|(of, marks)| *of != query || !Arc::ptr_eq(marks, &self.marks));
        if stale {
            let rows = found(&self.marks, &query);
            let typed_anew = panel.built.as_ref().is_none_or(|(of, _)| *of != query);
            if typed_anew {
                panel.list.reset(rows.len());
                let here = rows.iter().position(|row| row.mark() == Some(self.current));
                match here.filter(|_| query.is_empty()) {
                    Some(at) => centre_row(&panel.list, &rows, at, list_height),
                    None => panel.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.0) }),
                }
                panel.rows = Rc::new(rows);
            } else if rows != *panel.rows {
                // The page sent the words again (a reply grew): the list stays where it was.
                let at = panel.list.logical_scroll_top();
                panel.list.reset(rows.len());
                panel.list.scroll_to(at);
                panel.rows = Rc::new(rows);
            }
            panel.built = Some((query.clone(), self.marks.clone()));
        }
        let rows = panel.rows.clone();
        let lit_at = lit(panel.highlight, &rows, !query.is_empty(), self.current);
        let (field, scroll) = (panel.field.clone(), panel.list.clone());
        drop(states);

        let id = self.id;
        let current = self.current;
        let muted = rgb(theme::palette().muted_foreground);
        let items = {
            let (rows, marks, view, handler) = (rows.clone(), self.marks.clone(), self.view.clone(), self.on_select.clone());
            list(scroll, move |index, _, _| {
                let Some(row) = rows.get(index) else { return div().into_any_element() };
                match row {
                    Row::Day(day) => div()
                        .relative()
                        .h(px(DAY_HEIGHT))
                        .px(px(14.0))
                        .pt(px(10.0))
                        .text_size(px(12.0))
                        .text_color(muted)
                        .children(ui::spot(|| format!("rail-day:{day}")))
                        .child(day.clone())
                        .into_any_element(),
                    Row::Mark { at, title, marked, reply } => {
                        let at = *at;
                        let time = marks.get(at).map(|mark| mark.time.clone()).unwrap_or_default();
                        let here = at == current;
                        let on = lit_at == Some(at);
                        let line = div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(div().flex_1().min_w_0().truncate().child(marked_text(title, marked)))
                            .child(div().flex_none().text_size(px(12.0)).font_weight(FontWeight::NORMAL).text_color(muted).child(time.clone()));
                        let row_box = div()
                            .id(ElementId::NamedInteger("page-prompt-rail-row".into(), at as u64))
                            .role(Role::ListBoxOption)
                            .aria_label(format!("{title}, {time}"))
                            .aria_selected(on)
                            .relative()
                            .h_full()
                            .px(px(8.0))
                            .flex()
                            .flex_col()
                            .justify_center()
                            .rounded(px(8.0))
                            .cursor_pointer()
                            .text_size(px(13.0))
                            .children(ui::spot(|| format!("rail-row:{at}")))
                            .child(line)
                            .children(reply.as_ref().map(|(text, marked)| {
                                div()
                                    .relative()
                                    .truncate()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(muted)
                                    .children(ui::spot(|| format!("rail-reply:{at}")))
                                    .child(marked_text(text, marked))
                            }))
                            .on_hover({
                                let view = view.clone();
                                move |over: &bool, window, cx| {
                                    if *over && let Some(view) = view.upgrade() {
                                        view.update(cx, |view, cx| view.highlight_rail_row(id, at, window, cx));
                                    }
                                }
                            })
                            .on_click({
                                let (view, handler) = (view.clone(), handler.clone());
                                move |_, window, cx| {
                                    cx.stop_propagation();
                                    if let Some(view) = view.upgrade() {
                                        view.update(cx, |view, cx| view.pick_rail_row(id, at, handler.as_deref(), window, cx));
                                    }
                                }
                            });
                        let row_box = ui::menu_highlight(row_box, on || here).when(here, |row| row.font_weight(FontWeight::SEMIBOLD));
                        div().h(px(row.height())).px(px(6.0)).child(row_box).into_any_element()
                    }
                }
            })
            .size_full()
        };
        let nothing = rows.is_empty().then(|| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .px(px(14.0))
                .py(px(10.0))
                .text_size(px(13.0))
                .text_color(muted)
                .children(ui::spot(|| "rail-none".to_owned()))
                .child("No prompts match")
        });
        let field_row = div()
            .id(ElementId::NamedInteger("page-prompt-rail-search".into(), id))
            .relative()
            .h(px(FIELD_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(14.0))
            .border_b_1()
            .border_color(rgba(theme::border()))
            .text_size(px(13.0))
            .children(ui::spot(|| "rail-search".to_owned()))
            .child(crate::icons::icon(crate::icons::Icon::Search, 14.0, theme::palette().muted_foreground))
            .child(div().flex_1().min_w_0().overflow_hidden().child(field))
            .capture_any_mouse_down({
                let view = self.view.clone();
                move |_, window, cx| {
                    if let Some(view) = view.upgrade() {
                        view.update(cx, |view, cx| view.focus_rail_search(id, window, cx));
                    }
                }
            });
        let preview = lit_at.and_then(|at| self.marks.get(at)).map(|mark| mark.preview.clone()).unwrap_or_default();
        let foot = div()
            .h(px(FOOT_HEIGHT))
            .flex_none()
            .overflow_hidden()
            .border_t_1()
            .border_color(rgba(theme::border()))
            .px(px(14.0))
            .py(px(6.0))
            .child(div().w_full().line_clamp(3).text_ellipsis().text_size(px(12.0)).line_height(px(16.0)).text_color(muted).child(preview));
        let (keys, hover) = (self.view.clone(), self.view.clone());
        let handler = self.on_select.clone();
        let panel = div()
            .id(ElementId::NamedInteger("page-prompt-rail-panel".into(), id))
            .relative()
            .occlude()
            .w(px(width))
            .h(px(height))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(14.0))
            .border_1()
            .border_color(rgba(theme::hairline_strong()))
            // Opaque: the popover colour is 95% opaque, and the page's words showed through.
            .bg(rgba(theme::palette().popover | 0xff))
            .text_color(rgb(theme::palette().foreground))
            .shadow(vec![gpui::BoxShadow {
                color: gpui::hsla(0.0, 0.0, 0.0, 0.28),
                offset: point(px(0.0), px(6.0)),
                blur_radius: px(18.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            .children(ui::spot(|| "rail-panel".to_owned()))
            .child(field_row)
            .child(
                div()
                    .id(ElementId::NamedInteger("page-prompt-rail-list".into(), id))
                    .role(Role::ListBox)
                    .aria_label("Prompts")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(items)
                    .children(nothing),
            )
            .child(foot)
            .on_hover(move |over: &bool, window, cx| {
                if let Some(view) = hover.upgrade() {
                    view.update(cx, |view, cx| view.prompt_rail_over(id, Part::Panel, *over, window, cx));
                }
            })
            // Before the field, which would move its caret with the arrows and hear Enter and Escape itself.
            .capture_key_down(move |event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                let Some(view) = keys.upgrade() else { return };
                let key = event.keystroke.key.as_str();
                if view.update(cx, |view, cx| view.prompt_rail_key(id, key, current, handler.as_deref(), window, cx)) {
                    cx.stop_propagation();
                    window.prevent_default();
                }
            });
        let close = self.view.clone();
        let panel = bind_layer(panel, move |_: &DismissReason, window, cx| {
            if let Some(view) = close.upgrade() {
                view.update(cx, |view, cx| view.close_rail_panel(id, window, cx));
            }
        });
        // At the rail's place, moved up where the window has no room under its top.
        let top = f32::from(bounds.origin.y) + PANEL_MARGIN;
        let top = top.min(f32::from(view_size.height) - PANEL_MARGIN - height).max(PANEL_MARGIN);
        let at = point(bounds.origin.x + px(PANEL_LEFT), px(top));
        popup_at(at, motion::popup("prompt-rail", motion::From::Left, motion::POPUP_IN, panel)).layer()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_finds_the_words_in_the_prompt_or_the_reply_and_marks_them() {
        let mark = |title: &str, preview: &str, day: &str| tree::prompt_rail::Mark {
            title: title.to_owned(),
            preview: preview.to_owned(),
            time: String::new(),
            day: day.to_owned(),
        };
        let marks = [
            mark("Fix the Build", "It was the tax.", "Yesterday"),
            mark("Add a test", "The build passes now.", "Today"),
            mark("Ship it", "Done.", "Today"),
        ];
        assert_eq!(found(&marks, "").len(), 5, "three prompts under two days");
        let rows = found(&marks, "BUILD");
        assert_eq!(rows, [
            Row::Day("Yesterday".into()),
            Row::Mark { at: 0, title: "Fix the Build".into(), marked: vec![8..13], reply: None },
            Row::Day("Today".into()),
            Row::Mark { at: 1, title: "Add a test".into(), marked: vec![], reply: Some(("The build passes now.".into(), vec![4..9])) },
        ]);
        assert_eq!(lit(None, &rows, true, 2), Some(0), "Enter picks the first match");
        assert!(found(&marks, "nothing like it").is_empty());
        let unanswered = [mark("One", "Done.", "Today"), mark("Two", "", ""), mark("Three", "Done.", "Today")];
        assert_eq!(found(&unanswered, "").iter().filter(|row| row.mark().is_none()).count(), 1, "one heading for the day");
        let long = format!("{} needle", "word ".repeat(20));
        let Row::Mark { title, marked, .. } = found(&[mark(&long, "", "")], "needle").remove(0) else { panic!("one row") };
        assert_eq!(&title[marked[0].clone()], "needle");
        assert!(title.starts_with('…') && title.len() < 40, "{title}");
    }
}
