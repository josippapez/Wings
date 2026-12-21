//! What a page's text can hold beyond a plain string: spans inside a line (a bold word, a code span, a link), avatars
//! and the blocks that stand in for content that is loading.

use std::ops::Range;

use gpui::{
    AnyElement, Bounds, Context, ElementId, FontStyle, FontWeight, StrikethroughStyle, HighlightStyle, InteractiveText, IntoElement, Pixels, Point,
    SharedString, StyledText, TextLayout, UnderlineStyle, canvas, div, fill, hsla, point, prelude::*, px, relative, rgb,
    };
use crate::theme::rgba;

use super::{
    PageView,
    selection_view::{Mark, Written, with_found, with_selection},
    tone_color,
    tree::{Avatar, HoverCard, Length, Node, Skeleton, Tone, Weight},
};
use crate::{
    page::links::{LinkTarget, PageLinks},
    fonts::MONO,
    theme,
};
use wings_plugins::links::Found;

/// How a run of text looks, and what a click on it does.
#[derive(Clone, Debug, Default, PartialEq)]
struct Style {
    tone: Option<Tone>,
    weight: Weight,
    mono: bool,
    italic: bool,
    strike: bool,
    click: Option<String>,
    mark: bool,
    /// One of Wings' links, by its place among the line's.
    link: Option<usize>,
    /// The address of a link the page drew, for a right-click on it.
    href: Option<String>,
    /// The `HoverCard` inside the line whose trigger the run is.
    card: Option<u64>,
}

/// A run of the line's text with a look of its own.
struct Span {
    range: Range<usize>,
    style: Style,
}

/// How a copy writes a line with these runs.
fn written(spans: &[Span]) -> Written {
    let mark = |style: &Style| Mark { strong: style.weight == Weight::Strong, italic: style.italic, strike: style.strike, mono: style.mono, href: style.href.clone() };
    Written { marks: spans.iter().map(|span| (span.range.clone(), mark(&span.style))).filter(|(_, mark)| *mark != Mark::default()).collect(), ..Written::default() }
}

/// Joins the strings under `nodes` into one line of `text`, with the runs that look unlike the rest. Nested `Text` adds
/// to the look it is in. False when `nodes` hold anything that is not text, which has to be laid out as boxes. `first`
/// is the id of the first nested `Text`, which names the line.
fn collect(
    nodes: &[Node],
    outer: &Style,
    text: &mut String,
    spans: &mut Vec<Span>,
    first: &mut Option<u64>,
) -> bool {
    for node in nodes {
        match node {
            Node::Str { text: piece, .. } => {
                let start = text.len();
                text.push_str(piece);
                if *outer != Style::default() && !piece.is_empty() {
                    spans.push(Span {
                        range: start..text.len(),
                        style: outer.clone(),
                    });
                }
            }
            Node::Text(inner) => {
                first.get_or_insert(inner.id);
                let style = Style {
                    tone: inner.tone.or(outer.tone),
                    weight: if inner.weight == Weight::Normal {
                        outer.weight
                    } else {
                        inner.weight
                    },
                    mono: outer.mono || inner.mono,
                    italic: outer.italic || inner.italic,
                    strike: outer.strike || inner.strike,
                    click: inner.on_click.clone().or_else(|| outer.click.clone()),
                    mark: outer.mark || inner.mark,
                    link: None,
                    href: inner.href.clone().or_else(|| outer.href.clone()),
                    card: outer.card,
                };
                if !collect(&inner.children, &style, text, spans, first) {
                    return false;
                }
            }
            // A card on a run of the line, like a link's preview: what it holds is the run.
            Node::HoverCard(card) => {
                let style = Style { card: Some(card.id), ..outer.clone() };
                if !collect(&card.children, &style, text, spans, first) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

fn highlight(style: &Style) -> HighlightStyle {
    let clicks = style.click.is_some() || style.link.is_some();
    let tone = style.tone.or_else(|| clicks.then_some(Tone::Info));
    // A word a search found reads in full colour on the search's mark, as Past sessions shows it.
    if style.mark {
        return HighlightStyle {
            color: Some(rgb(theme::palette().foreground).into()),
            background_color: Some(rgba(crate::ui::search_mark()).into()),
            ..Default::default()
        };
    }
    HighlightStyle {
        color: tone.map(|tone| rgb(tone_color(tone)).into()),
        font_weight: match style.weight {
            Weight::Normal => None,
            Weight::Medium => Some(FontWeight::MEDIUM),
            Weight::Strong => Some(FontWeight::SEMIBOLD),
        },
        font_style: style.italic.then_some(FontStyle::Italic),
        strikethrough: style.strike.then(|| StrikethroughStyle { thickness: px(1.0), color: None }),
        underline: clicks.then(|| UnderlineStyle {
            thickness: px(1.0),
            color: None,
            wavy: false,
        }),
        ..Default::default()
    }
}

/// The runs of a line that are cards' triggers, one for each card: from the start of its first span to the end of its last.
fn run_cards(spans: &[Span]) -> Vec<(u64, Range<usize>)> {
    let mut runs: Vec<(u64, Range<usize>)> = Vec::new();
    for span in spans {
        let Some(id) = span.style.card else { continue };
        match runs.iter_mut().find(|(card, _)| *card == id) {
            Some((_, range)) => *range = range.start.min(span.range.start)..range.end.max(span.range.end),
            None => runs.push((id, span.range.clone())),
        }
    }
    runs
}

/// The `HoverCard`s inside a line's nodes.
fn cards_in(nodes: &[Node]) -> Vec<&HoverCard> {
    let mut cards = Vec::new();
    for node in nodes {
        match node {
            Node::Text(text) => cards.extend(cards_in(&text.children)),
            Node::HoverCard(card) => {
                cards.push(card);
                cards.extend(cards_in(&card.children));
            }
            _ => {}
        }
    }
    cards
}

/// The piece of `range` laid out on the line the pointer at `at` is on, in the window, or its first piece: where a card on
/// the run opens under.
fn piece_at(layout: &TextLayout, text: &str, range: &Range<usize>, at: Point<Pixels>) -> Option<Bounds<Pixels>> {
    let starts: Vec<usize> = text.get(range.clone())?.char_indices().map(|(i, _)| range.start + i).chain([range.end]).collect();
    let height = layout.line_height();
    let pieces = pieces(layout, &starts, height);
    let (from, to) = pieces.iter().find(|(from, _)| at.y >= from.y && at.y < from.y + height).or(pieces.first())?;
    Some(Bounds::from_corners(*from, point(to.x, from.y + height)))
}

/// What a line's text does as the pointer moves over it, for the cards on its runs (`run_cards`): the card whose run the
/// pointer is on is over, the others aren't.
type CardHover = Box<dyn Fn(Option<usize>, &gpui::MouseMoveEvent, &mut gpui::Window, &mut gpui::App)>;

impl PageView {
    /// `card_hover` for the line of `text` drawn with `layout`, whose `nodes` were collected into `spans`. None when the
    /// line has no card.
    fn card_hover(&self, nodes: &[Node], spans: &[Span], text: &str, layout: &TextLayout, cx: &mut Context<Self>) -> Option<CardHover> {
        let runs = run_cards(spans);
        if runs.is_empty() {
            return None;
        }
        let empty: Vec<u64> = cards_in(nodes).iter().filter(|card| card.card.is_empty()).map(|card| card.id).collect();
        let (view, text, layout) = (cx.weak_entity(), text.to_owned(), layout.clone());
        Some(Box::new(move |index, event, window, cx| {
            let _ = view.update(cx, |view, cx| {
                for (id, range) in &runs {
                    let over = index.is_some_and(|index| range.contains(&index));
                    let anchor = over.then(|| piece_at(&layout, &text, range, event.position)).flatten();
                    view.line_card_over(*id, empty.contains(id), anchor, over, window, cx);
                }
            });
        }))
    }

    /// `element`, a drawn line, with the cards of the `HoverCard`s among its `nodes`, if any.
    fn with_cards(&self, line: u64, nodes: &[Node], element: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let cards = cards_in(nodes);
        if cards.is_empty() {
            return element;
        }
        self.with_line_cards(line, element, &cards, cx)
    }

    /// `nodes` as one wrapping line of text, when they are strings and `Text` spans; None for anything else. Spans
    /// that are clicked send the page their `onClick`. With `select`, dragging over it selects words.
    pub(super) fn rich_text(&self, nodes: &[Node], select: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (mut text, mut spans, mut first) = (String::new(), Vec::new(), None);
        if !collect(nodes, &Style::default(), &mut text, &mut spans, &mut first) {
            return None;
        }
        let id = first?;
        let links: Vec<(Range<usize>, String, String)> = spans
            .iter()
            .filter_map(|span| Some((span.range.clone(), span.style.href.clone()?, text.get(span.range.clone())?.to_owned())))
            .collect();
        let looks = spans.iter().map(|span| (span.range.clone(), highlight(&span.style))).collect();
        let marks = with_selection(
            if select { with_found(looks, &text) } else { looks },
            select.then(|| self.selection_in(id.into(), &text)).flatten(),
        );
        let mut styled = StyledText::new(text.clone()).with_highlights(marks);
        let layout = styled.layout().clone();
        let families: Vec<_> = spans
            .iter()
            .filter(|span| span.style.mono)
            .map(|span| (span.range.clone(), SharedString::from(MONO)))
            .collect();
        let chips: Vec<Range<usize>> = families.iter().map(|(range, _)| range.clone()).collect();
        if !families.is_empty() {
            styled = styled.with_font_family_overrides(families);
        }
        let written = written(&spans);
        let hover = self.card_hover(nodes, &spans, &text, &layout, cx);
        let carded: Vec<Range<usize>> = run_cards(&spans).into_iter().map(|(_, range)| range).collect();
        let (ranges, handlers): (Vec<_>, Vec<_>) = spans
            .into_iter()
            .filter_map(|span| span.style.click.map(|handler| (span.range, handler)))
            .unzip();
        let finish = |element: AnyElement, cx: &mut Context<Self>| {
            let element = with_chips(element, layout.clone(), &text, &chips);
            let element = self.with_cards(id, nodes, element, cx);
            if select { self.selectable(id.into(), text.clone(), written.clone(), layout.clone(), element, cx) } else { element }
        };
        if ranges.is_empty() && hover.is_none() {
            return Some(finish(styled.into_any_element(), cx));
        }
        let view = cx.weak_entity();
        // The character the pointer is on, so a right-click on a link can say which one it was. Kept by the line's id: a
        // move redraws the page, and the text says where the pointer is only when that changes.
        let pointed = self.pointed_chars.borrow_mut().entry(id).or_default().clone();
        let on = pointed.clone();
        let interactive = InteractiveText::new(ElementId::NamedInteger("page-rich".into(), id), styled).on_hover(move |index, event, window, cx| {
            on.set(index);
            if let Some(hover) = &hover {
                hover(index, &event, window, cx);
            }
        });
        // A link's address shows as a tooltip while the pointer rests on it. GPUI builds it from the window, not from
        // the page, so a move over the line draws no more than it did.
        let interactive = if links.is_empty() {
            interactive
        } else {
            // A link with a card shows the card instead.
            let addresses: Vec<(Range<usize>, SharedString)> = links
                .iter()
                .filter(|(range, ..)| !carded.iter().any(|card| card.start < range.end && range.start < card.end))
                .map(|(range, href, _)| (range.clone(), href.clone().into()))
                .collect();
            interactive.tooltip(move |index, window, cx| {
                let (_, href) = addresses.iter().find(|(range, _)| range.contains(&index))?;
                Some(crate::ui::tooltip(href.clone(), None)(window, cx))
            })
        };
        let clicked = crate::ui::tap_text(ElementId::NamedInteger("page-rich-tap".into(), id), interactive, layout.clone(), ranges, move |index, window, cx| {
            if let Some(handler) = handlers.get(index) {
                // In a row that is a button, the click is the link's alone.
                cx.stop_propagation();
                let _ = view.update(cx, |view, _| view.act(handler, Some(&super::clicked(window.modifiers()))));
            }
        });
        if links.is_empty() {
            return Some(finish(clicked.into_any_element(), cx));
        }
        let linked = clicked
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |view, event: &gpui::MouseDownEvent, _, _| {
                        let Some(at) = pointed.get() else {
                            return;
                        };
                        if let Some((_, href, text)) = links.iter().find(|(range, ..)| range.contains(&at)) {
                            let hit = serde_json::json!({ "link": { "href": href, "text": text } });
                            *view.context_hit.borrow_mut() = Some((event.position, hit));
                        }
                    }),
                )
                .into_any_element();
        Some(finish(linked, cx))
    }
}

/// The background of a code span: the desktop's `--code-bg`.
const CHIP: u32 = 0xffffff14;

/// `element`, the line of `text` that `layout` draws, over a rounded background for each code span in `chips`. It is
/// painted from where the text laid the span out, a little shorter than a line and wider than its letters, so a span
/// reads as a chip and spans on lines one under the other keep apart; a background in the text's own runs fills the
/// whole line's height, square.
fn with_chips(element: AnyElement, layout: TextLayout, text: &str, chips: &[Range<usize>]) -> AnyElement {
    let chips = merged(chips);
    if chips.is_empty() {
        return element;
    }
    // Each chip's character starts, as the layout is known only once it is drawn.
    let starts: Vec<Vec<usize>> = chips
        .iter()
        .map(|range| text[range.clone()].char_indices().map(|(at, _)| range.start + at).chain([range.end]).collect())
        .collect();
    let paint = move |_: Bounds<Pixels>, _: (), window: &mut gpui::Window, _: &mut gpui::App| {
        let height = layout.line_height();
        let inset = (height * 0.12).round();
        for chip in &starts {
            for (from, to) in pieces(&layout, chip, height) {
                let bounds = Bounds::from_corners(point(from.x - px(3.0), from.y + inset), point(to.x + px(3.0), to.y + height - inset));
                window.paint_quad(fill(bounds, rgba(CHIP)).corner_radii(px(4.0)));
            }
        }
    };
    div()
        .relative()
        .child(canvas(|_, _, _| (), paint).absolute().top_0().left_0().size_full())
        .child(element)
        .into_any_element()
}

/// Code spans that touch made one, so a span a link cuts in two is one chip.
fn merged(chips: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut sorted = chips.to_vec();
    sorted.sort_by_key(|range| range.start);
    let mut out: Vec<Range<usize>> = Vec::new();
    for range in sorted {
        match out.last_mut() {
            Some(last) if last.end >= range.start => last.end = last.end.max(range.end),
            _ => out.push(range),
        }
    }
    out
}

/// A chip's stretches, one for each line it is laid out on, from the positions of its characters' starts: a stretch ends
/// at the start after its last character, or, where the line wraps, one character's width past its last one's start.
fn pieces(layout: &TextLayout, starts: &[usize], height: Pixels) -> Vec<(Point<Pixels>, Point<Pixels>)> {
    let at: Vec<Point<Pixels>> = starts.iter().filter_map(|index| layout.position_for_index(*index)).collect();
    let Some(first) = at.first() else {
        return Vec::new();
    };
    let (mut out, mut from) = (Vec::new(), *first);
    for i in 1..at.len() {
        if at[i].y > at[i - 1].y + height / 2.0 {
            let width = if i >= 2 && at[i - 2].y == at[i - 1].y { at[i - 1].x - at[i - 2].x } else { height / 2.0 };
            out.push((from, point(at[i - 1].x + width, at[i - 1].y)));
            from = at[i];
        }
    }
    out.push((from, at[at.len() - 1]));
    out
}

/// The runs of a line with its links laid over its spans, in order and none overlapping another, as `StyledText` takes
/// them: a key in a code span is both code and a link.
fn with_links(spans: &[Span], links: &[Found]) -> Vec<Span> {
    let mut cuts: Vec<usize> = spans
        .iter()
        .flat_map(|span| [span.range.start, span.range.end])
        .chain(links.iter().flat_map(|link| [link.start, link.end]))
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .filter_map(|cut| {
            let (start, end) = (cut[0], cut[1]);
            let base = spans
                .iter()
                .find(|span| span.range.start <= start && end <= span.range.end)
                .map(|span| span.style.clone())
                .unwrap_or_default();
            let link = links.iter().position(|link| link.start <= start && end <= link.end);
            let style = Style { link, ..base };
            (style != Style::default()).then_some(Span { range: start..end, style })
        })
        .collect()
}

/// What a click on a run of a linked line does.
enum Click {
    Page(String),
    Link(LinkTarget),
}

impl PageView {
    /// A `Text` with `links: true` as one line with Wings' links in it, which a click opens, or None when it holds no link
    /// or more than text. A link inside a run the page made clickable is left to the page.
    pub(super) fn linked_text(&self, nodes: &[Node], id: u64, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (rules, generation) = {
            let links = cx.try_global::<PageLinks>()?;
            (links.rules.clone(), links.generation)
        };
        if rules.is_empty() {
            return None;
        }
        let (mut text, mut spans, mut first) = (String::new(), Vec::new(), None);
        if !collect(nodes, &Style::default(), &mut text, &mut spans, &mut first) {
            return None;
        }
        let found = self.found_links(id, &text, &rules, generation);
        let links: Vec<Found> = found
            .iter()
            .filter(|link| {
                !spans
                    .iter()
                    .any(|span| span.style.click.is_some() && span.range.start < link.end && link.start < span.range.end)
            })
            .copied()
            .collect();
        if links.is_empty() {
            return None;
        }
        let targets: Vec<LinkTarget> = links
            .iter()
            .map(|link| LinkTarget {
                plugin: rules[link.rule].plugin.clone(),
                link: rules[link.rule].link.clone(),
                text: text[link.start..link.end].to_owned(),
            })
            .collect();
        let runs = with_links(&spans, &links);
        let marks = with_selection(
            with_found(runs.iter().map(|run| (run.range.clone(), highlight(&run.style))).collect(), &text),
            self.selection_in(id.into(), &text),
        );
        let mut styled = StyledText::new(text.clone()).with_highlights(marks);
        let layout = styled.layout().clone();
        let families: Vec<_> = runs
            .iter()
            .filter(|run| run.style.mono)
            .map(|run| (run.range.clone(), SharedString::from(MONO)))
            .collect();
        let chips: Vec<Range<usize>> = families.iter().map(|(range, _)| range.clone()).collect();
        if !families.is_empty() {
            styled = styled.with_font_family_overrides(families);
        }
        let (ranges, clicks): (Vec<_>, Vec<_>) = runs
            .into_iter()
            .filter_map(|run| match (run.style.click, run.style.link) {
                (Some(handler), _) => Some((run.range, Click::Page(handler))),
                (None, Some(link)) => Some((run.range, Click::Link(targets[link].clone()))),
                (None, None) => None,
            })
            .unzip();
        let view = cx.weak_entity();
        let text_element = InteractiveText::new(ElementId::NamedInteger("page-linked".into(), id), styled);
        let text_element = match self.card_hover(nodes, &spans, &text, &layout, cx) {
            Some(hover) => text_element.on_hover(move |index, event, window, cx| hover(index, &event, window, cx)),
            None => text_element,
        };
        let linked = crate::ui::tap_text(ElementId::NamedInteger("page-linked-tap".into(), id), text_element, layout.clone(), ranges, move |index, window, cx| {
            match clicks.get(index) {
                Some(Click::Page(handler)) => {
                    let _ = view.update(cx, |view, _| view.act(handler, Some(&super::clicked(window.modifiers()))));
                }
                Some(Click::Link(target)) => {
                    let open = cx.try_global::<PageLinks>().map(|links| links.open.clone());
                    if let Some(open) = open {
                        open(target.clone(), window, cx);
                    }
                }
                None => {}
            }
        })
        .into_any_element();
        let linked = with_chips(linked, layout.clone(), &text, &chips);
        let linked = self.with_cards(id, nodes, linked, cx);
        Some(self.selectable(id.into(), text, written(&spans), layout, linked, cx))
    }
}

/// The first letters of up to two words of `name`, in capitals.
fn initials(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let letters: Vec<char> = match words.as_slice() {
        [] => vec![],
        [one] => one.chars().take(2).collect(),
        [first, .., last] => first.chars().take(1).chain(last.chars().take(1)).collect(),
    };
    letters.iter().flat_map(|c| c.to_uppercase()).collect()
}

/// A person looks the same everywhere: the colour is the name's alone.
pub(super) fn avatar(avatar: &Avatar) -> AnyElement {
    let hue = avatar.name.bytes().fold(5381u32, |hash, byte| {
        hash.wrapping_mul(33) ^ u32::from(byte)
    }) % 360;
    let side = if avatar.large { 28.0 } else { 20.0 };
    div()
        .flex_none()
        .size(px(side))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(hue as f32 / 360.0, 0.42, 0.36, 1.0))
        .text_color(rgb(theme::palette().foreground))
        .text_size(px(if avatar.large { 11.0 } else { 9.0 }))
        .font_weight(FontWeight::SEMIBOLD)
        .child(initials(&avatar.name))
        .into_any_element()
}

pub(super) fn skeleton(skeleton: &Skeleton) -> AnyElement {
    div()
        .h(px(skeleton.height))
        .rounded(px(6.0))
        .bg(rgba(0xffffff12))
        .map(|block| match skeleton.width {
            Some(Length::Points(width)) => block.w(px(width)).flex_none(),
            Some(Length::Percent(percent)) => block.w(relative(percent / 100.0)),
            None => block.w_full(),
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(range: std::ops::Range<usize>, mono: bool) -> Span {
        Span { range, style: Style { mono, ..Style::default() } }
    }

    /// Emphasis is slanted and a struck word has a line through it, the two looks `Text`'s `italic` and `strike` ask for.
    #[test]
    fn an_italic_run_is_slanted_and_a_struck_run_has_a_line_through_it() {
        let plain = highlight(&Style::default());
        assert!(plain.font_style.is_none() && plain.strikethrough.is_none());
        assert_eq!(highlight(&Style { italic: true, ..Style::default() }).font_style, Some(FontStyle::Italic));
        assert!(highlight(&Style { strike: true, ..Style::default() }).strikethrough.is_some());
    }

    /// "See `ABC-12` and ABC-7": a code span around the first key, and two links.
    #[test]
    fn links_are_laid_over_the_spans_of_a_line_without_overlapping_them() {
        let spans = [span(4..10, true)];
        let links = [Found { start: 4, end: 10, rule: 0 }, Found { start: 15, end: 20, rule: 0 }];
        let runs: Vec<(std::ops::Range<usize>, bool, Option<usize>)> =
            with_links(&spans, &links).into_iter().map(|run| (run.range, run.style.mono, run.style.link)).collect();
        assert_eq!(runs, [(4..10, true, Some(0)), (15..20, false, Some(1))]);
        // A link across the end of a code span is cut where the span ends, both halves the same link.
        let runs: Vec<(std::ops::Range<usize>, bool, Option<usize>)> = with_links(&[span(0..6, true)], &[Found { start: 4, end: 9, rule: 0 }])
            .into_iter()
            .map(|run| (run.range, run.style.mono, run.style.link))
            .collect();
        assert_eq!(runs, [(0..4, true, None), (4..6, true, Some(0)), (6..9, false, Some(0))]);
    }
}

#[cfg(test)]
mod chip_tests {
    use super::merged;

    #[test]
    fn code_spans_that_touch_are_one_chip() {
        assert_eq!(merged(&[4..9, 0..2, 2..3, 12..14]), [0..3, 4..9, 12..14]);
    }
}
