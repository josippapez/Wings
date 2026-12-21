//! The page's form controls: checkboxes, chips, list buttons, search fields, text inputs, disclosures, selects and
//! comboboxes, and the menus they open.

use std::{collections::HashMap, rc::Rc};

use gpui::{
    AnyElement, Context, ElementId, FontWeight, KeyDownEvent, Pixels, Role, SharedString, Toggled,
    canvas, div, prelude::*, px, rgb, };
use crate::theme::rgba;

use super::{
    InputState, Node, PageView, SearchState, line_height, plain_text, scaled, send_shortcut, tree,
};
use crate::{
    theme, ui,
    ui::behaviors::{
        DismissReason, MenuKey, Placement, Reveal, RevealExt, Side, bind_layer, listbox, popup_on_parent, position,
    },
};

/// The padding over and under a `ListButton`'s parts, inside its 1pt border.
pub(super) const LIST_BUTTON_PADDING: f32 = 2.0;

/// A raised card's 10pt padding and 1pt border over the field a message box's list opens upward from.
const MESSAGE_CARD_EDGE: f32 = 11.0;
/// White at a third over a card's `#2a282f`: `#717076`, 3:1 against it.
const CHECKBOX_EDGE: u32 = 0xffffff55;

impl PageView {
    pub(super) fn checkbox(&self, checkbox: &tree::Checkbox, cx: &mut Context<Self>) -> AnyElement {
        let label = match plain_text(&checkbox.children) {
            words if words.is_empty() => checkbox.label.clone(),
            words => words,
        };
        let checked = checkbox.checked;
        let element = div()
            .id(ElementId::NamedInteger("page-checkbox".into(), checkbox.id))
            .role(Role::Button)
            .aria_label(label)
            .aria_toggled(if checkbox.checked {
                Toggled::True
            } else {
                Toggled::False
            })
            // A label longer than the room wraps under itself: it ran past a 360 point sidebar's card.
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.0))
            .cursor_pointer()
            .opacity(if checkbox.disabled { 0.5 } else { 1.0 })
            .child(if checkbox.switch {
                ui::switch(
                    ElementId::NamedInteger("page-switch".into(), checkbox.id),
                    checked,
                )
                .into_any_element()
            } else {
                div()
                    .size(px(16.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0))
                    .border_1()
                    // Its edge is all that shows an unchecked box: 3:1 against a card (WCAG 1.4.11). The divider's
                    // hairline it had was 1.1:1, barely there.
                    .border_color(rgba(CHECKBOX_EDGE))
                    .bg(rgba(if checkbox.checked {
                        theme::palette().info << 8 | 0xff
                    } else {
                        ui::INPUT_FILL
                    }))
                    .text_size(px(12.0))
                    .text_color(rgb(theme::palette().background))
                    .child(if checkbox.checked {
                        "✓".into_any_element()
                    } else {
                        div().into_any_element()
                    })
                    .into_any_element()
            })
            .when(!checkbox.children.is_empty(), |element| {
                element.child(div().min_w_0().child(self.inline(&checkbox.children, cx)))
            });
        match checkbox.on_change.clone() {
            Some(handler) => {
                let keyboard_handler = handler.clone();
                element
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(|style| style.border_color(rgb(theme::palette().foreground)))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _, _| {
                        if !event.keystroke.modifiers.modified()
                            && matches!(event.keystroke.key.as_str(), "space" | "enter")
                        {
                            view.act(
                                &keyboard_handler,
                                Some(&serde_json::json!({ "checked": !checked })),
                            );
                        }
                    }))
                    .on_click(cx.listener(move |view, _, _, _| {
                        view.act(&handler, Some(&serde_json::json!({ "checked": !checked })))
                    }))
                    .into_any_element()
            }
            None => element
                .cursor_default()
                .a11y_synthetic_children(|builder| {
                    builder.parent_node().set_disabled();
                })
                .into_any_element(),
        }
    }

    pub(super) fn chips(&self, select: &tree::Select, cx: &mut Context<Self>) -> AnyElement {
        if !select.line && select.segmented {
            // On a track as wide as its buttons, not as its row.
            return div()
                .flex()
                .child(self.sheet_chips(select, cx))
                .into_any_element();
        }
        if !select.line && super::sheet_view::in_header() {
            return self.sheet_chips(select, cx);
        }
        // Every chip's keys move along the same chips, so they share one list of them and their focus.
        let focus = Rc::new(
            select
                .options
                .iter()
                .filter(|o| !o.disabled)
                .map(|option| {
                    let handle = self
                        .chip_focus
                        .borrow_mut()
                        .entry((select.id, option.value.clone()))
                        .or_insert_with(|| cx.focus_handle().tab_stop(true))
                        .clone();
                    (option.value.clone(), handle)
                })
                .collect::<HashMap<_, _>>(),
        );
        let next = select
            .options
            .iter()
            .filter(|o| !o.disabled)
            .map(|o| o.value.clone())
            .collect::<Rc<[_]>>();
        let options = select
            .options
            .iter()
            .enumerate()
            .map(|(index, option)| {
                let handler = select.on_change.clone();
                let value = option.value.clone();
                let keyboard_handler = handler.clone();
                let keyboard_value = value.clone();
                let next = next.clone();
                let selected = select.current() == Some(value.as_str());
                let disabled = option.disabled;
                let keyboard_focus = focus.clone();
                let click_focus = focus.get(&value).cloned();
                let id = ElementId::NamedInteger(
                    format!("page-chips-{}", select.id).into(),
                    index as u64,
                );
                let label = SharedString::from(option.label.clone());
                if select.line {
                    line_tab(id, label, selected, disabled)
                } else {
                    ui::chip(id, label.clone(), selected, disabled, label)
                }
                .when_some(focus.get(&value), |button, focus| button.track_focus(focus))
                .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                    let at = next
                        .iter()
                        .position(|v| v == &keyboard_value)
                        .unwrap_or_default();
                    let target = match event.keystroke.key.as_str() {
                        "left" => {
                            next.get(at.checked_sub(1).unwrap_or(next.len().saturating_sub(1)))
                        }
                        "right" => next.get((at + 1) % next.len().max(1)),
                        "home" => next.first(),
                        "end" => next.last(),
                        "space" | "enter" => next.get(at),
                        _ => return,
                    };
                    if let (Some(handler), Some(value)) = (&keyboard_handler, target) {
                        view.act(handler, Some(&serde_json::json!({ "value": value })));
                        if let Some(focus) = keyboard_focus.get(value) {
                            focus.focus(window, cx);
                        }
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                }))
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !disabled {
                        if let Some(focus) = &click_focus {
                            focus.focus(window, cx);
                        }
                        if let Some(handler) = &handler {
                            view.act(handler, Some(&serde_json::json!({ "value": value })));
                        }
                    }
                }))
                .into_any_element()
            })
            .collect::<Vec<_>>();
        div()
            .id(ElementId::NamedInteger("page-chips".into(), select.id))
            .role(Role::Group)
            .aria_label(select.label.clone())
            .flex()
            .flex_wrap()
            // plugin-ui.css's `.w-chips`, and `.w-tabs[data-variant="line"]`, which starts its first label at
            // the content's edge, not its tab's padding and edge in from it.
            .gap(px(if select.line { 4.0 } else { 8.0 }))
            .when(select.line, |tabs| tabs.ml(px(-7.0)))
            .children(options)
            .into_any_element()
    }

    /// A `ListButton`. In a baseline row it starts `drop` points down, as a text there does, and takes the room the
    /// row's texts leave: at the row's whole width it squeezed a log line's number beside it onto two lines.
    pub(super) fn list_button(
        &self,
        item: &tree::ListButton,
        drop: Option<f32>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button = &item.button;
        let handler = button.on_click.clone();
        let keyboard = handler.clone();
        let key_handler = button.on_key_down.clone();
        let mut element = div()
            .id(ElementId::NamedInteger(
                "page-list-button".into(),
                button.id,
            ))
            .role(Role::Button)
            .aria_label(plain_text(&button.children))
            .w_full()
            .min_w_0()
            .flex()
            .gap(px(8.0))
            .items_center()
            .px(px(6.0))
            .pl(px(6.0 + item.indent))
            .py(px(LIST_BUTTON_PADDING))
            .rounded(px(6.0))
            .border_1()
            .border_color(rgba(0))
            .when_some(drop, |el, drop| {
                el.flex_1().when(drop > 0.0, |el| el.mt(px(drop)))
            })
            // Its lines 2pt apart, as Changes' `.commit` stacks a commit's subject over its hash and author:
            // 8pt between a commit's own lines put them further apart than the commits were.
            .when(item.vertical, |el| {
                el.flex_col().items_stretch().gap(px(2.0))
            })
            // Lined up on the first lines of its texts, as `.w-list-button[data-align="baseline"]`: Session
            // detail's "You" and the time sat halfway down a prompt that wraps to three lines.
            .when_some(
                line_height(&button.children).filter(|_| item.baseline),
                |el, height| el.items_start().line_height(px(height)),
            )
            // The twisty is a 12pt chevron centred on the row, as the desktop's and a disclosure's are: the
            // "⌄" glyph it was sits at the bottom of its line, below the row's text.
            .when_some(item.expanded, |el, expanded| {
                let chevron = crate::icons::disclosure(
                    ElementId::NamedInteger("page-disclosure".into(), button.id),
                    expanded,
                    12.0,
                    theme::palette().muted_foreground,
                );
                // On a row lined up on its first lines, the chevron is centred on the first.
                let first = line_height(&button.children).filter(|_| item.baseline);
                el.aria_expanded(expanded).child(match first {
                    Some(height) => div()
                        .flex_none()
                        .mt(px((height - 12.0) / 2.0))
                        .child(chevron)
                        .into_any_element(),
                    None => chevron.into_any_element(),
                })
            })
            .when_some(button.title.clone(), |el, title| el.tooltip(ui::tooltip(title, None)))
            .children(self.nodes(&button.children, cx));
        if !button.disabled {
            element = element
                .focusable()
                .tab_stop(true)
                .cursor_pointer()
                .hover(crate::ui::material::hovered)
                .focus_visible(|s| s.border_color(rgb(theme::palette().foreground)))
                .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                    if let Some(handler) = &key_handler
                        && send_shortcut(view, handler, event, window, cx)
                    {
                        return;
                    }
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        if let Some(handler) = &keyboard {
                            view.act(handler, None);
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }))
                .on_click(cx.listener(move |view, _, _, cx| {
                    cx.stop_propagation();
                    // A drag over the row's words selected them: its release is no click on the row.
                    if view.selected_text().is_some() {
                        return;
                    }
                    if let Some(handler) = &handler {
                        view.act(handler, None);
                    }
                }));
        }
        element.into_any_element()
    }

    pub(super) fn search_field(
        &self,
        field: &tree::SearchField,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // In a sheet's header it is the sheet's search, drawn as Past sessions' is.
        if super::sheet_view::in_header() {
            let entity = self.search_entity(field, px(ui::SHEET_SEARCH_WIDTH), cx);
            return ui::search_box(entity, None).into_any_element();
        }
        let entity = self.search_entity(field, px(280.0), cx);
        div()
            .min_w_0()
            .border_1()
            .border_color(rgba(ui::HAIRLINE))
            .rounded(px(6.0))
            .child(entity)
            .into_any_element()
    }

    /// The field a `SearchField` types into, `width` wide, made the first time it is drawn.
    fn search_entity(
        &self,
        field: &tree::SearchField,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> gpui::Entity<crate::text_field::TextField> {
        let mut fields = self.fields.borrow_mut();
        let state = fields.entry(field.id).or_insert_with(|| {
            let value = field.value.clone().unwrap_or_default();
            let entity = cx.new(|cx| {
                let mut input = crate::text_field::TextField::new(
                    Role::SearchInput,
                    field.label.clone(),
                    field.placeholder.clone(),
                    width,
                    cx,
                );
                input.text = value;
                input
            });
            let id = field.id;
            cx.subscribe(&entity, move |view, entity, event, cx| {
                if matches!(event, crate::text_field::FieldEvent::Changed)
                    && let Some(handler) = view
                        .fields
                        .borrow()
                        .get(&id)
                        .and_then(|state| state.handler.as_deref())
                {
                    view.send(
                        handler,
                        Some(&serde_json::json!({ "value": entity.read(cx).text })),
                    );
                }
            })
            .detach();
            SearchState {
                field: entity,
                handler: field.on_input.clone(),
            }
        });
        state.handler = field.on_input.clone();
        state.field.clone()
    }

    pub(super) fn input(&self, input: &tree::Input, cx: &mut Context<Self>) -> AnyElement {
        let mut inputs = self.inputs.borrow_mut();
        let state = inputs.entry(input.id).or_insert_with(|| {
            let entity = cx.new(|cx| {
                let role = if input.rows.is_some() {
                    Role::MultilineTextInput
                } else {
                    Role::TextInput
                };
                // A browser's empty time field shows --:--.
                let placeholder = if input.time && input.placeholder.is_empty() {
                    "--:--".to_string()
                } else {
                    input.placeholder.clone()
                };
                let mut field = crate::text_field::TextField::new(
                    role,
                    input.label.clone(),
                    placeholder,
                    px(0.0),
                    cx,
                );
                field.fill = true;
                field.rows = input.rows;
                field.max_rows = input.max_rows;
                field.enter_submits = input.enter_submits;
                field.bare = input.bare;
                field.time = input.time;
                field.select_on_focus = input.select_on_focus;
                field
            });
            let id = input.id;
            cx.subscribe(&entity, move |view, _, pasted: &crate::text_field::PastedImage, _| {
                let handler = view.inputs.borrow().get(&id).and_then(|state| state.paste_image_handler.clone());
                if let Some(handler) = handler {
                    let payload = match &pasted.picture {
                        Ok((media_type, data)) => serde_json::json!({ "mediaType": media_type, "data": data }),
                        Err(why) => serde_json::json!({ "error": why }),
                    };
                    // A paste is a key gesture, as Enter is.
                    view.act(&handler, Some(&payload));
                }
            })
            .detach();
            cx.subscribe(&entity, move |view, _, refused: &crate::text_field::PasteRefused, _| {
                let handler = view.inputs.borrow().get(&id).and_then(|state| state.paste_refused_handler.clone());
                if let Some(handler) = handler {
                    view.act(&handler, Some(&serde_json::json!({ "bytes": refused.bytes })));
                }
            })
            .detach();
            cx.subscribe(&entity, move |view, _, tab: &crate::text_field::TabPressed, _| {
                let handler = view.inputs.borrow().get(&id).and_then(|state| state.key_handler.clone());
                if let Some(handler) = handler {
                    let payload = serde_json::json!({"type":"keydown", "key":"Tab", "shiftKey":tab.back});
                    view.act(&handler, Some(&payload));
                }
            })
            .detach();
            cx.subscribe(&entity, move |view, _, recall: &crate::text_field::HistoryKey, _| {
                let handler = view.inputs.borrow().get(&id).and_then(|state| state.key_handler.clone());
                if let Some(handler) = handler {
                    let key = if recall.up { "ArrowUp" } else { "ArrowDown" };
                    view.act(&handler, Some(&serde_json::json!({"type":"keydown", "key":key})));
                }
            })
            .detach();
            cx.subscribe(&entity, move |view, entity, event, cx| {
                if let crate::text_field::FieldEvent::Submit { .. }
                | crate::text_field::FieldEvent::Cancel = event
                {
                    let handler = view
                        .inputs
                        .borrow()
                        .get(&id)
                        .and_then(|state| state.key_handler.clone());
                    if let Some(handler) = handler {
                        let key = if matches!(event, crate::text_field::FieldEvent::Cancel) {
                            "Escape"
                        } else {
                            "Enter"
                        };
                        let shift = matches!(event, crate::text_field::FieldEvent::Submit { back: true });
                        let payload = serde_json::json!({"type":"keydown", "key":key, "shiftKey":shift});
                        // Escape is a key gesture too: a chat stops the turn on it.
                        view.act(&handler, Some(&payload));
                    }
                    return;
                }
                if !matches!(event, crate::text_field::FieldEvent::Changed) {
                    return;
                }
                // Typing brings a combobox's options back, with none of them picked out. The field draws its own text, so
                // the page draws again only when that changes: each key drew a whole long chat again.
                if view.suggestions_closed || view.highlight.is_some() {
                    view.suggestions_closed = false;
                    view.highlight = None;
                    cx.notify();
                }
                let text = entity.read(cx).value().to_string();
                let handler = view.inputs.borrow_mut().get_mut(&id).and_then(|state| {
                    let handler = state.handler.clone()?;
                    state.sent.push(text.clone());
                    Some(handler)
                });
                if let Some(handler) = handler {
                    view.send(&handler, Some(&serde_json::json!({ "value": text })));
                }
            })
            .detach();
            InputState {
                field: entity,
                handler: None,
                key_handler: None,
                paste_image_handler: None,
                paste_refused_handler: None,
                blur_handler: None,
                initialized: false,
                auto_focus: input.auto_focus,
                select_on_focus: input.select_on_focus,
                open_on_focus: input.open_on_focus,
                blur_subscription: None,
                given: String::new(),
                sent: Vec::new(),
            }
        });
        state.handler = input.on_change.clone();
        state.key_handler = input.on_key_down.clone();
        state.paste_image_handler = input.on_paste_image.clone();
        state.paste_refused_handler = input.on_paste_refused.clone();
        state.blur_handler = input.on_blur.clone();
        state.open_on_focus = input.open_on_focus;
        let (disabled, max_chars) = (input.disabled, input.max_length);
        let echo = state.sent.iter().position(|sent| *sent == input.value);
        if let Some(echo) = echo {
            state.sent.drain(..=echo);
        }
        state.field.update(cx, |field, cx| {
            if echo.is_none() && state.given != input.value && field.text != input.value {
                field.set_text(input.value.clone());
                state.sent.clear();
                cx.notify();
            }
            if field.disabled != disabled
                || field.max_chars != max_chars
                || field.secret != input.password
            {
                (field.disabled, field.max_chars) = (disabled, max_chars);
                field.secret = input.password;
                cx.notify();
            }
            field.select_on_focus = input.select_on_focus;
            field.takes_tab = input.takes_tab;
            field.takes_shift_tab = input.takes_shift_tab;
            field.history_keys = input.history_keys;
            if !input.time {
                field.set_placeholder(&input.placeholder, cx);
            }
            // Without a handler a pasted image is left alone, so the field's text paste is all it does.
            field.pastes_images = input.on_paste_image.is_some();
            field.paste_limit = input.paste_limit;
        });
        state.given = input.value.clone();
        state.field.clone().into_any_element()
    }

    pub(super) fn disclosure(
        &self,
        disclosure: &tree::Disclosure,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = disclosure.id;
        let open = disclosure.open.unwrap_or_else(|| self.open.contains(&id));
        let handler = disclosure.on_open_change.clone();
        let trigger = ui::disclosure_trigger(
            ElementId::NamedInteger("page-disclosure".into(), id),
            plain_text(&disclosure.summary),
            open,
            // A summary longer than the line wraps under itself, as in the desktop, instead of running past the card.
            // The trigger's 12 points, as a `Scroll`'s `textScale` makes them.
            div()
                .min_w_0()
                // A collapsible section's heading looks like a plain section's: the page's quiet heading, with its count.
                .text_size(px(scaled(12.0)))
                .when(disclosure.section, |el| el.font_weight(FontWeight::MEDIUM).text_color(rgb(theme::palette().muted_foreground)))
                .child(self.inline(&disclosure.summary, cx)),
        )
        .on_click(cx.listener(move |view, _, _, cx| {
            cx.stop_propagation();
            if let Some(handler) = &handler {
                view.act(handler, Some(&serde_json::json!({"open":!open})));
            } else {
                view.toggle_disclosure(id, cx);
            }
        }));
        div()
            .min_w_0()
            .flex()
            .flex_col()
            .child(trigger)
            // The body rises in each time it opens: closed, it isn't drawn, so its tween starts over.
            .when(open, |el| {
                // Under the summary's words, past the trigger's padding, chevron and gap: what it holds is inside it, and a
                // fold in it sits a step further in.
                // A section's rows start at the section's own edge instead.
                let body = div().min_w_0().when(!disclosure.section, |el| el.pl(px(22.0))).flex().flex_col().children(self.nodes(&disclosure.body, cx));
                el.child(crate::ui::motion::tween(
                    body,
                    ElementId::NamedInteger("page-disclosure-body".into(), id),
                    crate::ui::motion::RISE,
                    |el, t, reduced| {
                        let (opacity, below) = crate::ui::motion::rise_frame(t, reduced);
                        el.opacity(opacity).relative().top(px(below))
                    },
                ))
            })
            .into_any_element()
    }

    /// Fills a select or combobox and keeps where it was drawn, and how tall the window was, for its menu.
    fn measure_menu(id: u64, cx: &mut Context<Self>) -> gpui::Canvas<()> {
        let entity = cx.entity();
        canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                let height = window.viewport_size().height;
                entity.update(cx, |view, _| {
                    view.select_bounds.insert(id, (bounds, height));
                });
            },
        )
        .absolute()
        .size_full()
    }

    pub(super) fn select(&self, select: &tree::Select, cx: &mut Context<Self>) -> AnyElement {
        let id = select.id;
        let on_open = select.on_open.clone();
        let open = self.menu == Some(id);
        let name = if select.label.is_empty() {
            "Select"
        } else {
            &select.label
        };
        // Pressed before the menu's own press-outside closes it, so the click knows the menu was open.
        let shown = div().flex().items_center().gap(px(5.0)).min_w_0().child(
            div().truncate().child(select.shown().to_owned()),
        ).children(select.badge.clone().map(|badge| {
            div()
                .flex_none()
                .text_color(rgb(ui::toggle_accent()))
                .child(format!("· {badge}"))
        }));
        let trigger = ui::select_trigger_with(
            ElementId::NamedInteger("page-select".into(), id),
            name.to_owned(),
            shown,
        )
        .map(|trigger| match select.quiet {
            true => trigger
                .w_auto()
                .h(px(28.0))
                .gap(px(4.0))
                .pl(px(8.0))
                .pr(px(6.0))
                .text_size(px(13.0))
                // A small raised chip, as the buttons beside it in a message box.
                .text_color(rgb(theme::palette().foreground)),
            false => trigger.w_full(),
        })
        .capture_any_mouse_down(cx.listener(move |view, _, _, _| {
            view.pressed_open = view.menu == Some(id);
        }))
        .on_click(cx.listener(move |view, _, _, cx| {
            view.toggle_menu(id, cx);
            if let Some(handler) = on_open.as_deref().filter(|_| view.menu == Some(id)) {
                view.act(handler, None);
            }
        }));
        let measure = Self::measure_menu(id, cx);
        // Closed, its menu fades out where it was (`motion::popup`'s exit) instead of vanishing.
        let phase = self.popovers.phase(format!("page-select-{id}"), open, |this: &mut Self| &mut this.popovers, cx);
        let menu = phase.map(|phase| ui::motion::with_phase(phase, || {
            let (bounds, window_height) = self.select_bounds.get(&id).copied().unwrap_or_default();
            // As wide as the select, and no narrower than the desktop's 144px. A quiet select is only as wide as its
            // choice, so its menu fits its longest option instead: a chat's "Opus 5.5 · Extra high" under "Opus 5.5 ·
            // High".
            let fit = if select.quiet {
                widest_option(select, cx)
            } else {
                px(0.0)
            };
            let width = bounds.size.width.max(px(144.0)).max(fit);
            let room = menu_room(bounds, window_height);
            let current = select.current();
            let items = select.options.iter().enumerate().map(|(at, option)| {
                let item_id =
                    ElementId::NamedInteger(format!("page-select-{id}-item").into(), at as u64);
                if let Some(on) = option.toggle {
                    let item = ui::toggle_item(
                        item_id,
                        option.label.clone(),
                        option.detail.clone().map(Into::into),
                        on,
                    );
                    let item = match option.disabled {
                        true => item.opacity(0.5).cursor_default(),
                        false => {
                            let (on_change, value) = (select.on_change.clone(), option.value.clone());
                            item.on_click(cx.listener(move |view, _, _, cx| {
                                view.pick(on_change.as_deref(), &value, cx)
                            }))
                        }
                    };
                    return div()
                        .mt(px(4.0))
                        .pt(px(4.0))
                        .border_t_1()
                        .border_color(rgba(theme::hairline_strong()))
                        .flex()
                        .flex_col()
                        .child(item)
                        .into_any_element();
                }
                if !option.children.is_empty() {
                    let open = self.menu_folds.contains(&(id, at));
                    let head = ui::select_expander(
                        item_id,
                        option.label.clone(),
                        option.pill.clone().map(Into::into),
                        option.trailing.clone().map(Into::into),
                        open,
                    )
                    .children(ui::spot(|| format!("select-fold:{}", option.label)))
                    .on_click(cx.listener(move |view, _, _, cx| view.toggle_menu_fold(id, at, cx)));
                    let levels = open
                        .then(|| {
                            option.children.iter().enumerate().map(|(n, level)| {
                                let level_id = ElementId::NamedInteger(
                                    format!("page-select-{id}-item-{at}").into(),
                                    n as u64,
                                );
                                let (on_change, value) =
                                    (select.on_change.clone(), level.value.clone());
                                ui::select_item(
                                    level_id,
                                    level.label.clone(),
                                    level.checked.unwrap_or(false),
                                )
                                .children(ui::spot(|| format!("select-level:{}", level.label)))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.pick(on_change.as_deref(), &value, cx)
                                }))
                            })
                        })
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>();
                    return div()
                        .mt(px(4.0))
                        .pt(px(4.0))
                        .border_t_1()
                        .border_color(rgba(theme::hairline_strong()))
                        .flex()
                        .flex_col()
                        .child(head)
                        .children(levels)
                        .into_any_element();
                }
                if option.heading {
                    return ui::select_heading(option.label.clone(), at == 0).into_any_element();
                }
                let selected = option
                    .checked
                    .unwrap_or(current == Some(option.value.as_str()));
                let item = match &option.detail {
                    Some(detail) => ui::select_item_detail(
                        item_id,
                        option.label.clone(),
                        detail.clone(),
                        selected,
                        // Under another row with a detail: the models, as a card's rows.
                        at > 0 && select.options[at - 1].detail.is_some() && !select.options[at - 1].heading,
                    ),
                    None => ui::select_item(item_id, option.label.clone(), selected),
                };
                if option.disabled {
                    return item.opacity(0.5).cursor_default().into_any_element();
                }
                let (on_change, value) = (select.on_change.clone(), option.value.clone());
                item.on_click(
                    cx.listener(move |view, _, _, cx| view.pick(on_change.as_deref(), &value, cx)),
                )
                .into_any_element()
            });
            let list = ui::select_menu(items)
                .mt(px(0.0))
                .w(width)
                .max_h(room)
                .id(ElementId::NamedInteger("page-select-menu".into(), id))
                .overflow_y_scroll();
            let list = bind_layer(
                list,
                cx.listener(|view, _: &DismissReason, _, cx| {
                    view.menu = None;
                    cx.notify();
                }),
            );
            let list = ui::motion::popup("popover", ui::motion::From::Above, ui::motion::POPUP_IN, list);
            // Beside the select as it's laid out in this frame, which is the popup's parent.
            popup_on_parent(list).priority(0).layer()
        }));
        div()
            .relative()
            .when(!select.quiet, |el| el.w_full())
            .min_w_0()
            .flex()
            .flex_col()
            .child(measure)
            .child(trigger)
            .children(menu)
            .into_any_element()
    }

    /// A combobox's field, and while it has the keyboard the options that match it in a list under it, over the page,
    /// as the desktop's: arrows move through them, Enter or a click picks one, and Escape, a pick or a press outside
    /// put the list away.
    pub(super) fn combobox(&self, combobox: &tree::Combobox, cx: &mut Context<Self>) -> AnyElement {
        let id = combobox.id;
        let field = combobox.field.iter().find_map(|node| match node {
            Node::Input(input) => Some((input.id, input.disabled)),
            _ => None,
        });
        // A picker, whose field selects its pick when it takes the keyboard, has its first match picked out until the
        // arrows move, so Enter takes it, as ui.js's `autoHighlight`.
        // A message box's too: its Enter sends, so with nothing picked out it would send what was meant to be completed.
        let picker = combobox
            .field
            .iter()
            .any(|node| matches!(node, Node::Input(input) if input.auto_highlight && (input.select_on_focus || input.enter_submits)));
        let options = combobox
            .options
            .iter()
            .filter_map(|node| match node {
                Node::Button(button) => {
                    // A label, then a detail as a text of its own.
                    let (label, detail) = match button.children.split_last() {
                        Some((Node::Text(detail), label)) => {
                            (plain_text(label), Some(plain_text(&detail.children)))
                        }
                        _ => (plain_text(&button.children), None),
                    };
                    Some((label, detail, button.on_click.clone()?))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        // A message box sits at the foot of its page, as a chat's does: its list opens over it, upwards, instead of
        // under it over its buttons.
        let upward = combobox
            .field
            .iter()
            .any(|node| matches!(node, Node::Input(input) if input.enter_submits));
        let listed = !options.is_empty() || !combobox.empty.is_empty();
        let shows = move |view: &Self| {
            field.is_some_and(|(input, disabled)| {
                view.focused == Some(input) && !view.suggestions_closed && !disabled && listed
            })
        };
        let highlight = self
            .highlight
            .or(picker.then_some(0))
            .filter(|at| *at < options.len());
        let handlers = options
            .iter()
            .map(|(_, _, handler)| handler.clone())
            .collect::<Vec<_>>();
        let measure = Self::measure_menu(id, cx);
        let list = shows(self).then(|| {
            let (bounds, window_height) = self.select_bounds.get(&id).copied().unwrap_or_default();
            // A message box's field sits inside its card's edge and padding: the list ends above the card, not over its
            // border.
            let offset = if upward { 4.0 + MESSAGE_CARD_EDGE } else { 4.0 };
            let room = menu_room(bounds, window_height) - px(offset - 4.0);
            let rows = options
                .into_iter()
                .enumerate()
                .map(|(at, (label, detail, handler))| {
                    ui::option_item(
                        ElementId::NamedInteger(
                            format!("page-combobox-{id}-option").into(),
                            at as u64,
                        ),
                        label.clone(),
                        detail.map(SharedString::from),
                    )
                    .children(ui::spot(|| format!("combobox-option:{label}")))
                    .when(highlight == Some(at), |row| {
                        crate::ui::material::row_selected(row)
                    })
                    .on_click(cx.listener(move |view, _, _, cx| view.pick_suggestion(&handler, cx)))
                    .into_any_element()
                })
                .collect::<Vec<_>>();
            // plugin-ui.css's `.w-option-empty`.
            let empty = (!combobox.empty.is_empty()).then(|| {
                div()
                    .px(px(6.0))
                    .py(px(8.0))
                    .text_center()
                    .text_color(rgb(theme::palette().muted_foreground))
                    .child(self.inline(&combobox.empty, cx))
                    .into_any_element()
            });
            let list = ui::select_menu(rows.into_iter().chain(empty))
                .mt(px(0.0))
                // As wide as the field, and no taller than 252pt, as the desktop's `.w-combobox-popup`: Cyclops' 165
                // projects filled the window over the field they were picked for.
                .w(bounds.size.width)
                .max_h(room.min(px(252.0)))
                .id(ElementId::NamedInteger("page-combobox-list".into(), id))
                .overflow_y_scroll()
                .track_scroll(&self.combobox_scroll)
                // A press on the list is the list's: the button under it doesn't hear it, and a focusable frame around
                // the page doesn't take the keyboard from the field.
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation());
            // The field keeps the keyboard, so its own keys close the list on Escape; a press in it keeps the list.
            let list = bind_layer(
                list,
                cx.listener(move |view, reason: &DismissReason, _, cx| {
                    if let DismissReason::OutsidePress(at) = reason
                        && view.select_bounds.get(&id).is_some_and(|(bounds, _)| bounds.contains(at))
                    {
                        return;
                    }
                    view.suggestions_closed = true;
                    cx.notify();
                }),
            );
            // Without motion, unlike a select's menu: the desktop's `.w-combobox-popup` has `transition: none`, as a
            // list that changes with each key has nothing to animate.
            // Beside the field as it's laid out in this frame, which is the popup's parent.
            popup_on_parent(list)
                .side(if upward { Side::Top } else { Side::Bottom })
                .side_offset(offset)
                .priority(0)
                .layer()
        });
        if list.is_some() {
            self.listing.set(true);
        }
        // As wide as its place, as a select is: beside a button, Cyclops' project field shrank to its text.
        div()
            .relative()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            // Before the field's own keys, which move its caret on up and down and send Enter and Escape to the page.
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if !shows(view) || event.keystroke.modifiers.modified() {
                    return;
                }
                let count = handlers.len();
                let highlight = view.highlight.or(picker.then_some(0));
                let key = event.keystroke.key.as_str();
                // The page hasn't given back all the text typed, so these options were drawn for older text: Enter and Tab
                // go to the page with the field's, which it answers with the text it has. Picking from them took `/m`'s
                // first option for a `/mcp` typed in full.
                let behind = field.is_some_and(|(input, _)| {
                    view.inputs.borrow().get(&input).is_some_and(|state| !state.sent.is_empty())
                });
                if behind && matches!(key, "enter" | "tab") {
                    return;
                }
                let moved = listbox::highlight_after(key, listbox::Focus::Virtual, highlight, count, |_| true);
                match key {
                    _ if moved.is_some() => view.highlight = moved.flatten(),
                    "enter" => match highlight.and_then(|at| handlers.get(at)) {
                        Some(handler) => view.pick_suggestion(handler, cx),
                        None => return,
                    },
                    // A message box's Tab completes, as a terminal's does: the picked option, else the first. Another field's
                    // Tab still moves on to the next control.
                    "tab" if upward => match highlight.or(Some(0)).and_then(|at| handlers.get(at)) {
                        Some(handler) => view.pick_suggestion(handler, cx),
                        None => return,
                    },
                    "escape" => {
                        view.suggestions_closed = true;
                        view.highlight = None;
                    }
                    _ => return,
                }
                if let Some(at) = view.highlight {
                    view.combobox_scroll.reveal(at, Reveal::Nearest);
                }
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }))
            // A press in the field brings the options back, as focusing it does: one outside put them away, and left
            // the field the keyboard. The field takes the keyboard from this press, so it is counted as focused now,
            // and the next render doesn't shut the options again for a field that doesn't open on focus.
            .capture_any_mouse_down(cx.listener(move |view, _, _, cx| {
                if let Some((input, false)) = field
                    && view.focused != Some(input)
                {
                    view.focused = Some(input);
                    view.highlight = None;
                }
                if view.suggestions_closed {
                    view.suggestions_closed = false;
                    cx.notify();
                }
            }))
            .child(measure)
            .children(self.nodes(&combobox.field, cx))
            .children(list)
            .into_any_element()
    }

    /// A menu's button and, while it's open, its items in a box over the page under it. A click on an item tells the
    /// page and closes the menu, as do Escape and a press outside it. Disk usage's ⋯ drew its items in the row's
    /// flow, as bare buttons running past the page's edge.
    pub(super) fn menu(&self, menu: &tree::Menu, cx: &mut Context<Self>) -> AnyElement {
        self.menu_in(menu, false, cx)
    }

    /// A menu; `pill` when it is all a pill holds, so its button fills the pill with the pill's padding and corners
    /// (as `pill_button` does a plain button) and pointing at it lights the whole pill.
    pub(super) fn menu_in(&self, menu: &tree::Menu, pill: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = menu.id;
        let Some(Node::Button(trigger)) = menu.trigger.first() else {
            return div().into_any_element();
        };
        let name = trigger
            .label
            .clone()
            .unwrap_or_else(|| plain_text(&trigger.children));
        let spot = ui::spot(|| format!("page-menu:{name}"));
        let trigger = menu_trigger(trigger, self.menu == Some(id), menu.chip);
        let search = menu.search.clone();
        let trigger = self
            .button_element(&trigger, 0.0, cx)
            .when(pill, |button| {
                button.h_full().px(px(10.0)).rounded(px(theme::RADIUS)).children(ui::spot(move || format!("page-pill-button-{id}")))
            })
            // A title that opens a menu gives up room, its text cut short.
            .when(menu.shrink, |button| button.flex_shrink(1.0).min_w_0().max_w_full().overflow_hidden())
            .when(menu.chip && self.menu == Some(id), |mut button| {
                let lit = crate::ui::material::pressed(button.style().clone());
                *button.style() = lit;
                button
            })
            .aria_expanded(self.menu == Some(id))
            .capture_any_mouse_down(cx.listener(move |view, _, _, _| {
                view.pressed_open = view.menu == Some(id);
            }))
            .on_click(cx.listener(move |view, _, window, cx| {
                cx.stop_propagation();
                view.toggle_menu(id, cx);
                match &search {
                    Some(search) if view.menu == Some(id) => view.open_search_menu(id, search, window, cx),
                    None if view.menu == Some(id) => {
                        view.menu_keys.highlight = None;
                        view.menu_recovery.open(&view.menu_focus, window, cx);
                    }
                    _ => {}
                }
            }));
        // A searchable menu draws in a layer of the window, so typing in it never draws the page (`menu_search_view`).
        let searched = menu.search.is_some().then(|| self.search_menu_slot(menu, &name, cx)).flatten();
        let phase = if menu.search.is_some() {
            None
        } else {
            self.popovers.phase(format!("page-menu-{id}"), self.menu == Some(id), |this: &mut Self| &mut this.popovers, cx)
        };
        let popup = phase.map(|phase| ui::motion::with_phase(phase, || {
            let (bounds, window_height) = self.select_bounds.get(&id).copied().unwrap_or_default();
            // About as tall as `ui::menu_item_text`'s 28pt rows and the box's padding: a menu with no room under its
            // button is tried over it first and rises into place, as a chat's Remote Control menu at the foot of the
            // window covered its own button. The popup checks the side against its measured height.
            let described = menu.items.iter().filter(|node| matches!(node, Node::Button(item) if item.description.is_some())).count();
            let tall = px(menu.items.len() as f32 * 28.0 + described as f32 * 16.0 + 10.0);
            let upward = window_height - bounds.bottom() - px(12.0) < tall && bounds.top() > window_height - bounds.bottom();
            // One item with an icon gives every item a slot for it, so the labels line up.
            let has_icons = menu.items.iter().any(|node| matches!(node, Node::Button(item) if menu_icon(item).is_some()));
            let items = menu.items.iter().enumerate().filter_map(|(at, node)| {
                let item = match node {
                    Node::Button(item) => item,
                    Node::Heading(heading) => return Some(menu_heading(plain_text(&heading.children))),
                    _ => return None,
                };
                let text = plain_text(&item.children);
                let label = if text.trim().is_empty() {
                    item.label.clone().unwrap_or_default()
                } else {
                    text
                };
                // A `pressed` item is the one in use, as a select's picked option: checked at its end.
                let destructive = item.variant == tree::Variant::Destructive;
                let item_id = ElementId::NamedInteger(format!("page-menu-{id}-item").into(), at as u64);
                let row = ui::menu_highlight(
                    if let Some(description) = item.description.clone() {
                        let glyph = has_icons.then(|| menu_glyph(item, &label, destructive));
                        ui::menu_item_described(item_id, glyph, label.clone(), description, destructive, item.disabled)
                    } else if has_icons {
                        ui::menu_item_with(item_id, menu_glyph(item, &label, destructive), label.clone(), destructive, item.disabled)
                    } else {
                        ui::menu_item_text(item_id, label, destructive, item.disabled)
                    },
                    self.menu_keys.highlight == Some(at),
                )
                .when(item.pressed, |row| {
                    row.aria_selected(true).child(crate::icons::icon(
                        crate::icons::Icon::Check,
                        14.0,
                        crate::theme::palette().foreground,
                    ))
                });
                Some(match item.on_click.clone() {
                    Some(handler) if !item.disabled => row
                        .on_click(cx.listener(move |view, _, window, cx| {
                            cx.stop_propagation();
                            view.pick_menu_item(&handler, window, cx);
                        }))
                        .into_any_element(),
                    _ => row.into_any_element(),
                })
            });
            // What Enter picks for each item, none for one that's off or isn't a button.
            let picks: Vec<Option<String>> = menu
                .items
                .iter()
                .map(|node| match node {
                    Node::Button(item) if !item.disabled => item.on_click.clone(),
                    _ => None,
                })
                .collect();
            // What typing jumps by: each item's text, none for one that can't be picked.
            let labels: Vec<Option<String>> = menu
                .items
                .iter()
                .zip(&picks)
                .map(|(node, pick)| match node {
                    Node::Button(item) if pick.is_some() => {
                        let text = plain_text(&item.children);
                        Some(if text.trim().is_empty() { item.label.clone().unwrap_or_default() } else { text })
                    }
                    _ => None,
                })
                .collect();
            let list = ui::menu(ElementId::NamedInteger("page-menu".into(), id), name)
                .track_focus(&self.menu_focus)
                .children(items)
                .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                    match view.menu_keys.press(event, &labels) {
                        MenuKey::Moved => {}
                        MenuKey::Pick(at) => {
                            if let Some(handler) = picks[at].clone() {
                                view.pick_menu_item(&handler, window, cx);
                            }
                        }
                        MenuKey::Ignored => return,
                    }
                    cx.stop_propagation();
                    cx.notify();
                }));
            let list = bind_layer(
                list,
                cx.listener(|view, _: &DismissReason, window, cx| {
                    view.menu = None;
                    view.menu_recovery.restore(&view.menu_focus, window, cx);
                    cx.notify();
                }),
            );
            let open = if upward { ui::dropup_menu } else { ui::dropdown_menu };
            open(bounds, menu.end, list)
        }));
        div()
            .relative()
            .map(|wrap| if menu.shrink { wrap.flex().min_w_0() } else { wrap.flex_none() })
            .when(pill, |wrap| wrap.h_full())
            .child(Self::measure_menu(id, cx))
            .children(spot)
            .child(trigger)
            .children(popup)
            .children(searched)
            .into_any_element()
    }
}

/// How wide a select's menu is with its longest option whole: the label at 13pt, then `ui::select_row`'s padding, gap
/// and check and `ui::select_menu`'s padding and border. At most 360pt.
fn widest_option(select: &tree::Select, cx: &gpui::App) -> Pixels {
    let font = super::page_font(FontWeight::NORMAL, false, cx);
    let width = |label: &str| label.chars().map(|c| super::char_width(font, 13.0, c, cx)).sum::<f32>();
    let widest = select
        .options
        .iter()
        .map(|option| width(&option.label))
        .fold(0.0, f32::max);
    // A toggle row also holds a sparkle, a switch and a line of detail.
    let toggles = select.options.iter().any(|option| option.toggle.is_some());
    let detailed = select.options.iter().any(|option| option.detail.is_some());
    let least = if toggles { 320.0 } else if detailed { 260.0 } else { 0.0 };
    px((widest.ceil() + 48.0).max(least).min(360.0))
}

/// How tall a select's or combobox's menu may be: as the desktop's, no taller than the room under `anchor`, or over it
/// when there is more there, and it scrolls; the popup then opens on that side. Cyclops' hundred projects ran off the
/// window, and once taller than the window it was moved up to cover it from the top.
pub(super) fn menu_room(anchor: gpui::Bounds<Pixels>, window_height: Pixels) -> Pixels {
    let window = gpui::size(Pixels::ZERO, window_height);
    let (below, above) = position::room(anchor, window, Placement::default());
    below.max(above)
}

/// plugin-ui.css's tab of `.w-tabs[data-variant="line"]`: its label at 14px, muted until it's picked, with a 2px line
/// in the text colour under the picked one, and no fill.
fn line_tab(
    id: ElementId,
    label: SharedString,
    selected: bool,
    disabled: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_toggled(if selected {
            Toggled::True
        } else {
            Toggled::False
        })
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(rgba(0))
        .text_size(px(14.0))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .text_color(rgb(if selected {
            theme::palette().foreground
        } else {
            theme::palette().muted_foreground
        }))
        .child(div().px(px(6.0)).pt(px(2.0)).child(label))
        .child(
            div()
                .h(px(2.0))
                .when(selected, |line| line.bg(rgb(theme::palette().foreground))),
        )
        .focus_visible(|style| style.border_color(rgb(theme::palette().foreground)))
        .when(disabled, |tab| {
            tab.opacity(0.5).a11y_synthetic_children(|builder| {
                builder.parent_node().set_disabled();
            })
        })
        .when(!disabled, |tab| {
            tab.focusable()
                .tab_stop(true)
                .cursor_pointer()
                .hover(|style| style.text_color(rgb(theme::palette().foreground)))
        })
}

/// A menu's button as it is drawn: while its menu is open it keeps its tooltip to itself, which the Browser's "More"
/// showed over the menu's item.
fn menu_trigger(trigger: &tree::Button, open: bool, chip: bool) -> std::borrow::Cow<'_, tree::Button> {
    if !chip && !(open && trigger.title.is_some()) {
        return std::borrow::Cow::Borrowed(trigger);
    }
    let mut owned = trigger.clone();
    if open {
        owned.title = None;
    }
    // A chip trigger is the raised outline button, whatever variant the page gave it.
    if chip {
        owned.variant = tree::Variant::Outline;
    }
    std::borrow::Cow::Owned(owned)
}

#[cfg(test)]
mod menu_trigger_tests {
    use super::*;

    #[test]
    fn a_menu_s_button_has_no_tooltip_while_its_menu_is_open() {
        let json = r##"{ "id": 0, "type": "#root", "children": [{ "id": 4, "type": "Button", "props": { "label": "More", "title": "More" }, "children": [] }] }"##;
        let tree = tree::Tree::parse(json).unwrap();
        let Some(Node::Button(button)) = tree.children.first() else { panic!("a button") };
        assert_eq!(menu_trigger(&button, false, false).title.as_deref(), Some("More"));
        assert_eq!(menu_trigger(&button, true, false).title, None);
        assert_eq!(menu_trigger(&button, true, false).label.as_deref(), Some("More"), "it keeps its name");
    }

    #[test]
    fn a_chip_menu_s_button_is_drawn_raised() {
        let json = r##"{ "id": 0, "type": "#root", "children": [{ "id": 3, "type": "Menu", "props": { "trigger": "chip" }, "children": [
            { "id": 4, "type": "Button", "props": { "label": "Tabs", "variant": "ghost" }, "children": [] }
        ] }, { "id": 5, "type": "Menu", "props": {}, "children": [
            { "id": 6, "type": "Button", "props": { "label": "More", "variant": "ghost" }, "children": [] }
        ] }] }"##;
        let tree = tree::Tree::parse(json).unwrap();
        let [Node::Menu(chip), Node::Menu(plain)] = tree.children.as_slice() else { panic!("two menus") };
        assert!(chip.chip && !plain.chip);
        let Some(Node::Button(button)) = chip.trigger.first() else { panic!("a trigger") };
        assert_eq!(menu_trigger(button, false, true).variant, tree::Variant::Outline);
        assert_eq!(menu_trigger(button, false, false).variant, tree::Variant::Ghost);
    }
}

/// The drawing an item of a menu has in front of its text, if any.
pub(super) fn menu_icon(item: &tree::Button) -> Option<&Node> {
    item.children.iter().find(|child| matches!(child, Node::Svg(_) | Node::Icon(_)))
}

/// A menu's `Heading`: a small muted label over the items of its group, or a line between groups when it has no words.
pub(super) fn menu_heading(label: String) -> AnyElement {
    if label.trim().is_empty() {
        // `ui::menu_separator`'s hairline, kept inside the items' box, which a searchable menu's list clips as it scrolls.
        return div().relative().my(px(4.0)).h(px(1.0)).bg(rgba(theme::border())).children(ui::spot(|| "menu-separator".to_owned())).into_any_element();
    }
    div()
        .px(px(6.0))
        .pt(px(6.0))
        .pb(px(2.0))
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme::palette().muted_foreground))
        .whitespace_nowrap()
        .children(ui::spot(|| format!("menu-heading:{label}")))
        .child(label)
        .into_any_element()
}

/// An item's icon at the app's own menu icon size and colour (`ui::menu_item`'s), or an empty slot as wide.
pub(super) fn menu_glyph(item: &tree::Button, label: &str, destructive: bool) -> AnyElement {
    let palette = crate::theme::palette();
    let slot = div().relative().size(px(16.0)).flex_none();
    match menu_icon(item) {
        // An app icon a plugin names (an AI provider's mark) keeps its own colour.
        Some(Node::Icon(named)) => slot
            .children(ui::spot(|| format!("menu-icon:{label}")))
            .child(crate::page::view::node::named_icon(named.name, 16.0))
            .into_any_element(),
        Some(Node::Svg(drawing)) => slot
            .children(ui::spot(|| format!("menu-icon:{label}")))
            .child(
                gpui::svg()
                    .data(drawing.markup.as_bytes())
                    .size(px(16.0))
                    .text_color(rgb(if destructive { palette.danger } else { palette.muted_foreground })),
            )
            .into_any_element(),
        _ => slot.children(ui::spot(|| format!("menu-slot:{label}"))).into_any_element(),
    }
}
