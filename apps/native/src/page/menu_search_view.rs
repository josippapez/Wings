//! A `Menu` with `search`: a field at the top of the open menu that filters its items by their text as you type, with
//! the arrow keys and Enter over the items that show. What is typed stays in the app until an item is picked, whose
//! click then carries it as `{ "query": ... }`, so the page hears nothing while you type.
//!
//! The open menu draws in the window's layer for what changes without its page (`live::Kind::Hovers`), never in the
//! page: GPUI draws a view again with every view it is in, so a list drawn in the page that changed with each key drew
//! the whole page again for it, which in a chat is the whole conversation. The page leaves a live slot on the menu's
//! button, and a key draws the layer, and the field it holds, alone.

use super::*;
use super::controls_view::{menu_glyph, menu_heading, menu_icon, menu_room};
use crate::text_field::{FieldEvent, TextField};
use crate::ui::behaviors::{DismissReason, Reveal, RevealExt, bind_layer};
use crate::ui::live;
use gpui::{Entity, ScrollHandle, WeakEntity};

/// The layer the open menu draws in: it changes only as you type or move through it, as the words a pointer shows do.
const LAYER: live::Kind = live::Kind::Hovers;

/// The most characters typed in a menu's search field.
const MAX_QUERY_CHARS: usize = 200;

/// How tall the items under the field are at most before they scroll: a project's thirty tabs ran off the window.
const MAX_LIST_HEIGHT: f32 = 360.0;

/// The field's row and the line under it, over the items.
const FIELD_HEIGHT: f32 = 38.0;

/// The open searchable menu: its field and the item the arrow keys are on, by its index in the menu's items.
pub(super) struct SearchMenu {
    id: u64,
    field: Entity<TextField>,
    highlight: Rc<Cell<Option<usize>>>,
    scroll: ScrollHandle,
}

/// What an item says: its text, or its `label` when it has none.
fn item_label(item: &tree::Button) -> String {
    let text = plain_text(&item.children);
    if text.trim().is_empty() { item.label.clone().unwrap_or_default() } else { text }
}

/// What picking the item at `node` sends, none for one that is off or isn't a button.
fn pick_of(node: &Node) -> Option<&str> {
    match node {
        Node::Button(item) if !item.disabled => item.on_click.as_deref(),
        _ => None,
    }
}

/// The items that show for `query`, by their index: every one while nothing is typed; then the buttons whose text holds
/// it, in any case, and those kept whatever is typed (`keep`), each under the heading of its group, which shows only
/// when something in its group does.
pub(super) fn shown(items: &[Node], query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return (0..items.len()).collect();
    }
    let mut shown = Vec::new();
    let mut heading = None;
    for (at, node) in items.iter().enumerate() {
        match node {
            Node::Heading(_) => heading = Some(at),
            Node::Button(item) if item.keep || item_label(item).to_lowercase().contains(&query) => {
                shown.extend(heading.take());
                shown.push(at);
            }
            _ => {}
        }
    }
    shown
}

/// The items among `shown` that can be picked.
fn pickable(items: &[Node], shown: &[usize]) -> Vec<usize> {
    shown.iter().copied().filter(|at| pick_of(&items[*at]).is_some()).collect()
}

/// The item Enter picks and that is drawn lit: the one the arrow keys are on while it shows, else, once something is
/// typed, the first that matches.
fn lit(highlight: Option<usize>, picks: &[usize], typed: bool) -> Option<usize> {
    highlight.filter(|at| picks.contains(at)).or_else(|| picks.first().copied().filter(|_| typed))
}

/// Where Up (`up`) or Down moves the highlight among `picks`, wrapping at the ends.
fn moved(highlight: Option<usize>, picks: &[usize], up: bool) -> Option<usize> {
    let last = picks.len().checked_sub(1)?;
    let next = match highlight.and_then(|at| picks.iter().position(|pick| *pick == at)) {
        Some(place) if up => place.checked_sub(1).unwrap_or(last),
        Some(place) => if place == last { 0 } else { place + 1 },
        None if up => last,
        None => 0,
    };
    Some(picks[next])
}

impl PageView {
    /// Opens the searchable menu `id`: an empty field that takes the keyboard, and nothing lit.
    pub(super) fn open_search_menu(&mut self, id: u64, search: &tree::MenuSearch, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| {
            let mut field = TextField::new(Role::SearchInput, search.placeholder.clone(), search.placeholder.clone(), px(0.0), cx);
            field.fill = true;
            field.bare = true;
            field.max_chars = Some(MAX_QUERY_CHARS);
            field
        });
        let highlight = Rc::new(Cell::new(None));
        let lit = highlight.clone();
        // A key draws the layer the menu is in, never the page.
        cx.subscribe_in(&field, window, move |_, _, event: &FieldEvent, window, cx| {
            if let FieldEvent::Changed = event {
                lit.set(None);
                live::redraw(LAYER, window, cx);
            }
        })
        .detach();
        self.menu_recovery.open(&field.focus_handle(cx), window, cx);
        self.menu_search = Some(SearchMenu { id, field, highlight, scroll: ScrollHandle::new() });
    }

    /// Closes the searchable menu and gives the keyboard back to its button.
    fn close_search_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        if let Some(search) = self.menu_search.take() {
            self.menu_recovery.restore(&search.field.focus_handle(cx), window, cx);
        }
        cx.notify();
    }

    /// The person picked an item of the searchable menu, whose click is `handler`: the menu closes and the page hears
    /// the click with what was typed.
    fn pick_searched(&mut self, handler: &str, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.menu_search.as_ref().map(|search| search.field.read(cx).text.clone()).unwrap_or_default();
        self.close_search_menu(window, cx);
        self.act(handler, Some(&serde_json::json!({ "query": query })));
    }

    /// The person clicked the X of an item of the searchable menu, whose `onClose` is `handler`: the page hears it and the
    /// menu stays open, so they can close another.
    fn close_searched_item(&mut self, handler: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(search) = &self.menu_search {
            search.highlight.set(None);
        }
        self.act(handler, None);
        live::redraw(LAYER, window, cx);
    }

    /// Whether `focused` is the open searchable menu's field.
    pub(super) fn holds_search_menu(&self, focused: &gpui::FocusHandle, cx: &gpui::App) -> bool {
        self.menu_search.as_ref().is_some_and(|search| search.field.read(cx).focus_handle(cx) == *focused)
    }

    /// The open searchable menu `menu`, as a live slot over its button that the window's layer draws the menu from.
    pub(super) fn search_menu_slot(&self, menu: &tree::Menu, name: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let search = self.menu_search.as_ref().filter(|search| search.id == menu.id && self.menu == Some(menu.id))?;
        let draw = SearchDraw {
            view: cx.entity().downgrade(),
            menu: Rc::new(menu.clone()),
            name: name.to_owned().into(),
            field: search.field.clone(),
            highlight: search.highlight.clone(),
            scroll: search.scroll.clone(),
        };
        let slot = format!("page-menu-search-{}-{}", cx.entity_id(), menu.id);
        Some(div().absolute().top_0().left_0().size_full().child(live::slot(LAYER, slot, draw)).into_any_element())
    }

    /// The open searchable menu's field, for tests.
    #[cfg(feature = "test-support")]
    pub fn search_menu_field(&self) -> Option<Entity<TextField>> {
        self.menu_search.as_ref().map(|search| search.field.clone())
    }
}

/// The open menu, drawn by its layer from what its page last left it.
struct SearchDraw {
    view: WeakEntity<PageView>,
    menu: Rc<tree::Menu>,
    name: SharedString,
    field: Entity<TextField>,
    highlight: Rc<Cell<Option<usize>>>,
    scroll: ScrollHandle,
}

/// An item's `Dot` at its end, as a tab's status, in its state's colour: still, since the menu draws again only as you
/// type or move.
fn item_dot(item: &tree::Button, label: &str) -> Option<AnyElement> {
    let dot = item.children.iter().find_map(|child| match child {
        Node::Dot(dot) => Some(dot),
        _ => None,
    })?;
    use crate::agents::AgentState;
    let color = match dot.state {
        Some(AgentState::Working) => theme::working(),
        Some(AgentState::Blocked) => theme::blocked(),
        Some(AgentState::Done) => theme::palette().done,
        Some(AgentState::Idle) => theme::idle(),
        None => dot.color.unwrap_or_else(|| dot.tone.map_or(theme::palette().done, tone_color)),
    };
    Some(ui::dot(color).relative().children(ui::spot(|| format!("menu-dot:{label}"))).into_any_element())
}

impl live::Draw for SearchDraw {
    fn pace(&self, _: &Window, _: &gpui::App) -> Option<Duration> {
        None
    }

    fn escapes(&self) -> bool {
        true
    }

    fn draw(&self, _: Duration, _: &gpui::TextStyle, _: &Window, cx: &gpui::App) -> AnyElement {
        let Some(page) = self.view.upgrade() else {
            return div().into_any_element();
        };
        let id = self.menu.id;
        let (bounds, window_height) = page.read(cx).select_bounds.get(&id).copied().unwrap_or_default();
        let query = self.field.read(cx).text.clone();
        let items = &self.menu.items;
        let visible = shown(items, &query);
        let picks = pickable(items, &visible);
        let lit_at = lit(self.highlight.get(), &picks, !query.trim().is_empty());
        // As a plain menu decides it, with the field's row, and by all of its items, so it doesn't jump as you type.
        let tall = px((items.len() as f32 * 28.0).min(MAX_LIST_HEIGHT) + 10.0 + FIELD_HEIGHT);
        let upward = window_height - bounds.bottom() - px(12.0) < tall && bounds.top() > window_height - bounds.bottom();
        // The items scroll under the field past `MAX_LIST_HEIGHT`, or past the room the window has on the menu's side.
        let list_height = (menu_room(bounds, window_height) - px(FIELD_HEIGHT + 10.0)).min(px(MAX_LIST_HEIGHT)).max(px(84.0));
        let has_icons = items.iter().any(|node| matches!(node, Node::Button(item) if menu_icon(item).is_some()));
        // One checked item gives the others an empty place for the check, so their dots line up; one item with an X
        // makes that place as wide as the X, which takes it in its row.
        let has_check = items.iter().any(|node| matches!(node, Node::Button(item) if item.pressed || item.on_close.is_some()));
        let end_width = if items.iter().any(|node| matches!(node, Node::Button(item) if item.on_close.is_some())) { 20.0 } else { 14.0 };
        let rows = visible.iter().enumerate().map(|(place, &at)| match &items[at] {
            // A line between groups doesn't open the list, right under the field's own.
            Node::Heading(heading) if place == 0 && plain_text(&heading.children).trim().is_empty() => div().into_any_element(),
            Node::Heading(heading) => menu_heading(plain_text(&heading.children)),
            Node::Button(item) => {
                let label = item_label(item);
                let dot = item_dot(item, &label);
                let destructive = item.variant == tree::Variant::Destructive;
                let item_id = ElementId::NamedInteger(format!("page-menu-{id}-item").into(), at as u64);
                let row = ui::menu_highlight(
                    if has_icons {
                        ui::menu_item_with(item_id, menu_glyph(item, &label, destructive), label.clone(), destructive, item.disabled)
                    } else {
                        ui::menu_item_text(item_id, label.clone(), destructive, item.disabled)
                    },
                    lit_at == Some(at),
                )
                .children(dot)
                .when(item.pressed, |row| {
                    row.aria_selected(true).child(
                        div()
                            .w(px(end_width))
                            .flex_none()
                            .flex()
                            .justify_center()
                            .child(crate::icons::icon(crate::icons::Icon::Check, 14.0, theme::palette().foreground)),
                    )
                })
                .when_some(item.on_close.clone().filter(|_| !item.pressed), |row, handler| {
                    let view = self.view.clone();
                    let close = ui::icon_button(
                        ElementId::NamedInteger(format!("page-menu-{id}-close").into(), at as u64),
                        crate::icons::Icon::X,
                        format!("Close {label}"),
                        ui::ButtonSize::Tiny,
                    )
                    .relative()
                    .flex_none()
                    .children(ui::spot(|| format!("menu-close:{label}")))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        if let Some(view) = view.upgrade() {
                            view.update(cx, |view, cx| view.close_searched_item(&handler, window, cx));
                        }
                    });
                    row.child(close)
                })
                .when(has_check && !item.pressed && item.on_close.is_none(), |row| row.child(div().w(px(end_width)).h(px(14.0)).flex_none()));
                match pick_of(&items[at]) {
                    Some(handler) => {
                        let (view, handler) = (self.view.clone(), handler.to_owned());
                        row.on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            if let Some(view) = view.upgrade() {
                                view.update(cx, |view, cx| view.pick_searched(&handler, window, cx));
                            }
                        })
                        .into_any_element()
                    }
                    None => row.into_any_element(),
                }
            }
            _ => div().into_any_element(),
        });
        let nothing = visible.is_empty().then(|| {
            div()
                .px(px(6.0))
                .py(px(4.0))
                .text_size(px(14.0))
                .text_color(rgb(theme::palette().muted_foreground))
                .children(ui::spot(|| "menu-search-none".to_owned()))
                .child("No matches")
        });
        let field_row = div()
            .relative()
            .h(px(30.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(6.0))
            .children(ui::spot(|| format!("page-menu-search:{}", self.name)))
            .child(crate::icons::icon(crate::icons::Icon::Search, 14.0, theme::palette().muted_foreground))
            .child(div().flex_1().min_w_0().overflow_hidden().child(self.field.clone()));
        let (keys_view, keys_menu, keys_field, keys_highlight, keys_scroll) =
            (self.view.clone(), self.menu.clone(), self.field.clone(), self.highlight.clone(), self.scroll.clone());
        let rows = div()
            .id(ElementId::NamedInteger("page-menu-search-rows".into(), id))
            .flex()
            .flex_col()
            .max_h(list_height)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(rows)
            .children(nothing);
        let rows = div().relative().flex().flex_col().children(ui::spot(|| "menu-search-rows".to_owned())).child(rows);
        let list = ui::menu(ElementId::NamedInteger("page-menu".into(), id), self.name.clone())
            .min_w(px(240.0))
            .child(field_row)
            .child(ui::menu_separator())
            .child(rows)
            // Before the field, which would move its caret with the arrows and hear Enter and Escape itself.
            .capture_key_down(move |event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                let key = event.keystroke.key.as_str();
                if !matches!(key, "up" | "down" | "enter" | "escape") {
                    return;
                }
                cx.stop_propagation();
                window.prevent_default();
                let Some(view) = keys_view.upgrade() else { return };
                if key == "escape" {
                    view.update(cx, |view, cx| view.close_search_menu(window, cx));
                    return;
                }
                let query = keys_field.read(cx).text.clone();
                let items = &keys_menu.items;
                let picks = pickable(items, &shown(items, &query));
                if key == "enter" {
                    let at = lit(keys_highlight.get(), &picks, true);
                    if let Some(handler) = at.and_then(|at| pick_of(&items[at])).map(str::to_owned) {
                        view.update(cx, |view, cx| view.pick_searched(&handler, window, cx));
                    }
                    return;
                }
                let visible = shown(items, &query);
                keys_highlight.set(moved(keys_highlight.get(), &picks, key == "up"));
                // The item the arrows are on scrolls into view in a long list.
                if let Some(place) = keys_highlight.get().and_then(|at| visible.iter().position(|shown| *shown == at)) {
                    keys_scroll.reveal(place, Reveal::Nearest);
                }
                live::redraw(LAYER, window, cx);
            });
        let close_view = self.view.clone();
        let list = bind_layer(list, move |_: &DismissReason, window, cx| {
            if let Some(view) = close_view.upgrade() {
                view.update(cx, |view, cx| view.close_search_menu(window, cx));
            }
        });
        let open = if upward { ui::dropup_menu } else { ui::dropdown_menu };
        open(bounds, self.menu.end, list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(id: u64, text: &str, keep: bool) -> Node {
        let json = format!(
            r##"{{ "id": 0, "type": "#root", "children": [{{ "id": {id}, "type": "Button", "props": {{ "onClick": "{id}:onClick", "keep": {keep} }}, "children": [{{ "id": {}, "type": "#text", "text": "{text}" }}] }}] }}"##,
            id + 1000
        );
        tree::Tree::parse(&json).unwrap().children.remove(0)
    }

    fn heading(id: u64, text: &str) -> Node {
        let json = format!(
            r##"{{ "id": 0, "type": "#root", "children": [{{ "id": {id}, "type": "Heading", "props": {{ "level": 4 }}, "children": [{{ "id": {}, "type": "#text", "text": "{text}" }}] }}] }}"##,
            id + 1000
        );
        tree::Tree::parse(&json).unwrap().children.remove(0)
    }

    #[test]
    fn a_query_shows_the_items_that_hold_it_under_their_headings_and_the_kept_one() {
        let items = vec![
            heading(1, "Chats"),
            button(2, "Fix the build", false),
            button(3, "Release notes", false),
            heading(4, "Terminals"),
            button(5, "zsh", false),
            button(6, "Search everything", true),
        ];
        assert_eq!(shown(&items, ""), vec![0, 1, 2, 3, 4, 5]);
        assert_eq!(shown(&items, "BUILD"), vec![0, 1, 3, 5], "a heading shows over what shows of its group");
        assert_eq!(shown(&items, "zsh"), vec![3, 4, 5], "a group with nothing that shows loses its heading");
        assert_eq!(shown(&items, "nothing like it"), vec![3, 5], "the kept item shows whatever is typed");
        let picks = pickable(&items, &shown(&items, "e"));
        assert_eq!(picks, vec![1, 2, 5]);
        assert_eq!(moved(None, &picks, false), Some(1));
        assert_eq!(moved(Some(1), &picks, true), Some(5), "Up wraps past the top");
        assert_eq!(lit(None, &picks, true), Some(1), "Enter picks the first match");
        assert_eq!(lit(Some(4), &picks, true), Some(1), "a highlight that no longer shows is dropped");
    }
}
