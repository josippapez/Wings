//! Text a person selects on a page by dragging the mouse over it: the selection is kept on the page, drawn as a
//! background over the words, copied with Cmd-C, and sent to the page with a right-click in a `Stack` that has an
//! `onContextMenu`. A selection starts in the line of text the press was in and runs, in the order the page draws its
//! lines, to the one the pointer is over: across paragraphs, code blocks and messages in one column.

use std::{
    cell::Cell,
    collections::HashMap,
    ops::Range,
    rc::Rc,
};

use gpui::{
    AnyElement, Bounds, ClipboardItem, Context, HighlightStyle, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, StyledText, TextLayout, Window, canvas, div, point, prelude::*, px, rgb, };
use crate::theme::rgba;

use super::{FIND, PageView, WRITING, tree::{Node, Stack, Text, TextSize, Weight}};
use crate::theme;

/// The desktop terminal's `selectionBackground`, as a text field draws its selection.
const SELECTED: u32 = 0xffffff33;

/// The id of the `at`th line of the code block `node`, as a line of text a person selects: the line's number over the
/// node's whole id, so a line is known as its block's. A plugin's ids are hashes up to 2^53: kept to their low 40 bits
/// to make room for the number, they matched no node, and every new tree dropped a selection.
pub(super) fn line_id(node: u64, at: usize) -> u128 {
    u128::from(node) | ((at as u128 + 1) << 64)
}

/// The node a line of text is in: itself, or the code block it is a line of.
fn node_of(id: u128) -> u64 {
    id as u64
}

/// A place in the line of text `id`: the byte `at`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    id: u128,
    at: usize,
}

/// What a person has dragged over: from where the press was (`anchor`) to where the pointer is (`head`), either of them
/// the first. `text` is the line the press was in, to know it has not changed since.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Selection {
    anchor: Spot,
    head: Spot,
    text: String,
}

impl Selection {
    /// The two ends in the order the lines are drawn, by `order` (a line's place on the page).
    fn ordered(&self, order: &HashMap<u128, usize>) -> Option<(Spot, Spot)> {
        let (anchor, head) = (self.anchor, self.head);
        let anchor_first = if anchor.id == head.id { anchor.at <= head.at } else { order.get(&anchor.id)? < order.get(&head.id)? };
        Some(if anchor_first { (anchor, head) } else { (head, anchor) })
    }

    /// The part of the line `id`, `len` bytes long, that is selected: None when none of it is.
    fn range_in(&self, id: u128, len: usize, order: &HashMap<u128, usize>) -> Option<Range<usize>> {
        let (start, end) = self.ordered(order)?;
        let range = if start.id == end.id {
            (id == start.id).then_some(start.at..end.at)?
        } else if id == start.id {
            start.at..len
        } else if id == end.id {
            0..end.at
        } else {
            let at = order.get(&id)?;
            (order.get(&start.id)? < at && at < order.get(&end.id)?).then_some(0..len)?
        };
        let range = range.start.min(len)..range.end.min(len);
        (!range.is_empty()).then_some(range)
    }
}

/// What a copy of a line writes that its text alone doesn't say.
#[derive(Clone, Default)]
pub(super) struct Written {
    /// What the line starts with that isn't drawn as text, a code line's indent, which a copy of the whole line keeps.
    pub(super) lead: String,
    /// The line's text is a space that stands in for an empty line, which a copy leaves out.
    pub(super) empty: bool,
    /// The block of code the line is in, and its language, if any. A diff's bands are all one block, 0.
    pub(super) code: Option<(u64, String)>,
    pub(super) marks: Vec<(Range<usize>, Mark)>,
}

/// Where in the Markdown being drawn a line is.
#[derive(Clone, Default)]
pub(in crate::page) struct Place {
    /// It is in a `Stack` with `markdown`.
    markdown: bool,
    /// The quotes it is in, by their nodes, the outermost first.
    quotes: Vec<u64>,
    /// The level of the heading it is, 0 for none.
    pub(super) heading: usize,
}

impl Place {
    /// `stack`, a Markdown one or a quote, is drawn next.
    pub(super) fn enter(&mut self, stack: &Stack) {
        self.markdown |= stack.markdown;
        if stack.quote {
            self.quotes.push(stack.id);
        }
    }
}

/// The level of the heading that Markdown draws as `text` (the Rust SDK's `heading_node`), 0 for none. A table's head is
/// muted as well.
pub(super) fn heading(text: &Text) -> usize {
    match text.size {
        _ if text.weight != Weight::Strong || text.tone.is_some() => 0,
        TextSize::Large => 1,
        TextSize::Field => 2,
        TextSize::Normal => 3,
        _ => 4,
    }
}

/// How Markdown writes a run of a line.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Mark {
    pub(super) strong: bool,
    pub(super) italic: bool,
    pub(super) strike: bool,
    pub(super) mono: bool,
    pub(super) href: Option<String>,
}

impl Mark {
    /// `words` as Markdown, the spaces around them outside the marks, where Markdown wants them.
    fn markdown(&self, words: &str) -> String {
        let inner = words.trim();
        if inner.is_empty() {
            return words.to_owned();
        }
        let mut out = match self.mono {
            true => {
                let ticks = "`".repeat(ticks_in(inner) + 1);
                let pad = if inner.starts_with('`') || inner.ends_with('`') { " " } else { "" };
                format!("{ticks}{pad}{inner}{pad}{ticks}")
            }
            false => inner.to_owned(),
        };
        for (on, mark) in [(self.italic, "*"), (self.strong, "**"), (self.strike, "~~")] {
            if on {
                out = format!("{mark}{out}{mark}");
            }
        }
        // A local file's path stays out of what is copied: the words name it.
        if let Some(href) = self.href.as_deref().filter(|href| *href != inner && href.starts_with("https://")) {
            out = format!("[{out}]({href})");
        }
        let (before, after) = (&words[..words.len() - words.trim_start().len()], &words[words.trim_end().len()..]);
        format!("{before}{out}{after}")
    }
}

/// The longest run of backticks in `text`.
fn ticks_in(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

/// A selected part of a line: where the line was drawn, how it is written, its words and where they start in it.
type Part<'a> = (Option<Bounds<Pixels>>, &'a Written, &'a str, usize, &'a Place);

/// Parts of a selection as Markdown: each block of code fenced, lists, tables, headings, code in a line, links and bold as
/// they were written. A quote is its words, with no `>`: a reply quotes a draft for it to be copied out.
fn markdown(parts: &[Part]) -> String {
    #[derive(Clone, Copy, PartialEq)]
    enum Is {
        Code,
        Item,
        Table,
        Words,
    }
    let (mut out, mut last, mut at) = (String::new(), None::<(Is, &[u64])>, 0);
    // Where the first item of the list being written starts, which the ones nested in it are set in from.
    let mut list_left = None::<Pixels>;
    while at < parts.len() {
        let mut end = at + 1;
        let (bounds, written, words, from, place) = parts[at];
        let (is, text) = if let Some((block, language)) = &written.code {
            while end < parts.len() && parts[end].1.code.as_ref().is_some_and(|(next, _)| next == block) {
                end += 1;
            }
            let code = parts[at..end].iter().map(plain).collect::<Vec<_>>().join("\n");
            let fence = "`".repeat((ticks_in(&code) + 1).max(3));
            (Is::Code, format!("{fence}{language}\n{code}\n{fence}"))
        } else {
            while end < parts.len() && parts[end - 1].0.zip(parts[end].0).is_some_and(|(before, after)| beside(before, after)) {
                end += 1;
            }
            let row: Vec<String> = parts[at..end].iter().map(marked).collect();
            let bullet = words == "\u{2022}";
            let mark = bullet || words.strip_suffix('.').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            if row.len() > 1 && mark {
                let left = bounds.map_or(px(0.0), |bounds| bounds.left());
                let base = list_left.filter(|base| *base <= left && matches!(last, Some((Is::Item, _)))).unwrap_or(left);
                list_left = Some(base);
                let set_in = " ".repeat(3 * ((left - base) / px(ITEM_INSET)).round() as usize);
                (Is::Item, format!("{set_in}{} {}", if bullet { "-" } else { words }, row[1..].join(" ")))
            } else if row.len() > 1 && place.markdown {
                let head = if matches!(last, Some((Is::Table, _))) { String::new() } else { format!("\n|{}", " --- |".repeat(row.len())) };
                (Is::Table, format!("| {} |{head}", row.join(" | ")))
            } else if place.markdown && words.chars().all(|c| c == '\u{2500}') {
                (Is::Words, "---".to_owned())
            } else if place.markdown && place.heading > 0 && from == 0 {
                (Is::Words, format!("{} {}", "#".repeat(place.heading), row.join(" ")))
            } else {
                (Is::Words, row.join(" "))
            }
        };
        if let Some((before, quotes)) = last {
            let next = quotes == place.quotes && (before == Is::Code || is == Is::Code || is == Is::Item || (before, is) == (Is::Table, Is::Table));
            out.push_str(if next { "\n" } else { "\n\n" });
        }
        out.push_str(&text);
        last = Some((is, &place.quotes));
        at = end;
    }
    out
}

/// How far the Rust SDK's `list_node` sets a nested item in.
const ITEM_INSET: f32 = 16.0;

/// A part as it is, with the indent its line starts with.
fn plain((_, written, words, from, _): &Part) -> String {
    let lead = if *from == 0 { written.lead.as_str() } else { "" };
    format!("{lead}{}", if written.empty { "" } else { words })
}

/// A part with its line's marks written out.
fn marked((_, written, words, from, _): &Part) -> String {
    let (mut out, mut at) = (String::new(), 0);
    for (range, mark) in &written.marks {
        let (start, end) = (range.start.max(*from) - from, range.end.saturating_sub(*from).min(words.len()));
        if start >= end || start < at {
            continue;
        }
        out.push_str(&words[at..start]);
        out.push_str(&mark.markdown(&words[start..end]));
        at = end;
    }
    out.push_str(&words[at..]);
    out
}

/// A line of text a person can select, as the page drew it: its text, how it was laid out, and where it was drawn,
/// known once it has been (a line scrolled out of a list may not be).
pub(super) struct Line {
    id: u128,
    text: String,
    written: Written,
    place: Place,
    layout: TextLayout,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

/// The lines of text the page drew, in the order it drew them: the last render's, which a render reads to know which
/// lines lie between a selection's ends, and the ones the render under way draws, which the mouse then goes by.
#[derive(Default)]
pub(super) struct Lines {
    drawn: HashMap<u128, usize>,
    drawing: Vec<Line>,
}

impl Lines {
    /// A render starts: what the last one drew becomes the order it goes by.
    pub(super) fn start(&mut self) {
        self.drawn = order_of(&std::mem::take(&mut self.drawing));
    }
}

fn order_of(lines: &[Line]) -> HashMap<u128, usize> {
    lines.iter().enumerate().map(|(at, line)| (line.id, at)).collect()
}

/// Where the pointer `at` is among `lines`, keeping to those in the `column` the selection started in: in the line it is
/// over, else at the near end of the row of the line it is beside, else at the end of the last line above it, else at the
/// start of the first.
fn spot_at(lines: &[Line], at: Point<Pixels>, column: Bounds<Pixels>) -> Option<Spot> {
    let shown: Vec<(&Line, Bounds<Pixels>)> = lines
        .iter()
        .filter_map(|line| Some((line, line.bounds.get()?)))
        .filter(|(_, bounds)| bounds.left() < column.right() && column.left() < bounds.right())
        .collect();
    if let Some((line, _)) = shown.iter().find(|(_, bounds)| bounds.contains(&at)) {
        return Some(Spot { id: line.id, at: line.layout.index_for_position(at).unwrap_or_else(|edge| edge) });
    }
    // Past a line's right edge, its row goes on to its end, also the part of a line that scrolls sideways out of sight.
    let off = |bounds: &Bounds<Pixels>| (bounds.left() - at.x).max(at.x - bounds.right());
    let beside = shown.iter().filter(|(_, bounds)| bounds.top() <= at.y && at.y < bounds.bottom());
    if let Some((line, bounds)) = beside.min_by(|a, b| off(&a.1).partial_cmp(&off(&b.1)).unwrap_or(std::cmp::Ordering::Equal)) {
        let end = point(if at.x < bounds.left() { -FAR } else { FAR }, at.y);
        return Some(Spot { id: line.id, at: line.layout.index_for_position(end).unwrap_or_else(|edge| edge) });
    }
    if let Some((line, _)) = shown.iter().filter(|(_, bounds)| bounds.bottom() <= at.y).max_by(|a, b| a.1.bottom().partial_cmp(&b.1.bottom()).unwrap_or(std::cmp::Ordering::Equal)) {
        return Some(Spot { id: line.id, at: line.text.len() });
    }
    shown.iter().min_by(|a, b| a.1.top().partial_cmp(&b.1.top()).unwrap_or(std::cmp::Ordering::Equal)).map(|(line, _)| Spot { id: line.id, at: 0 })
}

/// A line drawn at `drawn`, as far across as what it is in shows of it: a line of code runs on past what scrolls it, where a
/// drag takes the line to its end.
fn in_sight(drawn: Bounds<Pixels>, mask: Bounds<Pixels>) -> Bounds<Pixels> {
    let left = drawn.left().max(mask.left());
    let right = drawn.right().min(mask.right()).max(left);
    Bounds::from_corners(point(left, drawn.top()), point(right, drawn.bottom()))
}

/// Further sideways than any line is drawn.
const FAR: Pixels = px(1_000_000.0);

/// Whether a line drawn at `after` is on the same row as one drawn at `before`, to the right of it.
fn beside(before: Bounds<Pixels>, after: Bounds<Pixels>) -> bool {
    after.left() >= before.right() && after.top() < before.bottom() && before.top() < after.bottom()
}

/// The word `at` is in, or where it is when it is between words.
fn word_at(text: &str, at: usize) -> Range<usize> {
    if !text.is_char_boundary(at) {
        return at..at;
    }
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let start = text[..at]
        .char_indices()
        .rev()
        .take_while(|(_, c)| word(*c))
        .last()
        .map_or(at, |(start, _)| start);
    let end = text[at..]
        .char_indices()
        .find(|(_, c)| !word(*c))
        .map_or(text.len(), |(end, _)| at + end);
    start..end
}

/// `highlights` with `selected` laid over them.
pub(super) fn with_selection(
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    selected: Option<Range<usize>>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    laid_over(highlights, selected.as_slice(), |style| style.background_color = Some(rgba(SELECTED).into()))
}

/// `highlights`, of `text`, with what the `Stack` being drawn marks (`find`) laid over them.
pub(super) fn with_found(highlights: Vec<(Range<usize>, HighlightStyle)>, text: &str) -> Vec<(Range<usize>, HighlightStyle)> {
    let Some((words, current)) = FIND.with_borrow(Clone::clone) else {
        return highlights;
    };
    // The hit in use is solid, with the page's ground for its words; the others read as Past sessions marks them.
    let (color, ground) = match current {
        true => (rgb(theme::palette().surface), rgb(theme::working())),
        false => (rgb(theme::palette().foreground), rgba(crate::ui::search_mark())),
    };
    laid_over(highlights, &found_in(text, &words), |style| {
        style.color = Some(color.into());
        style.background_color = Some(ground.into());
    })
}

/// Where `text` holds `words`, which are in lower case, in any case.
fn found_in(text: &str, words: &str) -> Vec<Range<usize>> {
    let ends = |from: usize| {
        let mut want = words.chars().peekable();
        for (at, letter) in text[from..].char_indices() {
            if want.peek().is_none() {
                return Some(from + at);
            }
            // A letter's lower case can be more than one.
            if !letter.to_lowercase().all(|lower| want.next() == Some(lower)) {
                return None;
            }
        }
        want.peek().is_none().then_some(text.len())
    };
    let (mut found, mut past) = (Vec::new(), 0);
    for (at, _) in text.char_indices() {
        if at >= past && let Some(end) = ends(at) {
            found.push(at..end);
            past = end;
        }
    }
    found
}

/// `highlights` with `over` laid over them, each run in it as `set` makes it: runs cut where one of `over` starts and ends,
/// in order and none overlapping another, as `StyledText` takes them.
fn laid_over(
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    over: &[Range<usize>],
    set: impl Fn(&mut HighlightStyle),
) -> Vec<(Range<usize>, HighlightStyle)> {
    if over.is_empty() {
        return highlights;
    }
    let mut cuts: Vec<usize> = highlights
        .iter()
        .map(|(range, _)| range)
        .chain(over)
        .flat_map(|range| [range.start, range.end])
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .filter_map(|cut| {
            let (start, end) = (cut[0], cut[1]);
            let base = highlights
                .iter()
                .find(|(range, _)| range.start <= start && end <= range.end)
                .map(|(_, style)| *style);
            let inside = over.iter().any(|over| over.start <= start && end <= over.end);
            if base.is_none() && !inside {
                return None;
            }
            let mut style = base.unwrap_or_default();
            if inside {
                set(&mut style);
            }
            Some((start..end, style))
        })
        .collect()
}

/// Whether the node of the line `id` (or the node `id`) is anywhere in `nodes`.
pub(super) fn has_node(nodes: &[Node], id: u128) -> bool {
    nodes
        .iter()
        .any(|node| node.id() == Some(node_of(id)) || node.parts().into_iter().any(|part| has_node(part, id)))
}

impl PageView {
    /// The words selected on the page, lines apart on lines of their own, None when there are none. Lines drawn side by
    /// side, a list item's mark and its words or a table row's cells, are one line, a space apart. Markdown, and code with
    /// words around it, is Markdown, so it stays what it is where it is pasted. Inside one block it is the code alone, to
    /// run, and inside one bold word, link or piece of code in a line those words alone.
    pub(crate) fn selected_text(&self) -> Option<String> {
        let selection = self.selection.borrow();
        let selection = selection.as_ref()?;
        if selection.anchor.id == selection.head.id {
            let range = selection.range_in(selection.anchor.id, selection.text.len(), &HashMap::new())?;
            let words = selection.text.get(range.clone())?;
            let lines = self.lines.borrow();
            let line = lines.drawing.iter().find(|line| line.id == selection.anchor.id).filter(|line| line.place.markdown && line.written.code.is_none());
            return Some(match line {
                Some(line) if !line.written.marks.iter().any(|(mark, _)| mark.start <= range.start && range.end <= mark.end) => {
                    marked(&(None, &line.written, words, range.start, &line.place))
                }
                _ => words.to_owned(),
            });
        }
        let lines = self.lines.borrow();
        let order = order_of(&lines.drawing);
        let parts: Vec<Part> = lines
            .drawing
            .iter()
            .filter_map(|line| {
                let range = selection.range_in(line.id, line.text.len(), &order)?;
                Some((line.bounds.get(), &line.written, line.text.get(range.clone())?, range.start, &line.place))
            })
            .collect();
        let block = |part: &Part| part.1.code.as_ref().map(|(block, _)| *block);
        let first = block(parts.first()?);
        if parts.iter().any(|part| part.4.markdown || block(part).is_some()) && (first.is_none() || parts.iter().any(|part| block(part) != first)) {
            return Some(markdown(&parts));
        }
        let mut text = plain(&parts[0]);
        for pair in parts.windows(2) {
            text.push(if pair[0].0.zip(pair[1].0).is_some_and(|(before, after)| beside(before, after)) { ' ' } else { '\n' });
            text.push_str(&plain(&pair[1]));
        }
        Some(text)
    }

    /// The byte range of `text`, the line `id`, that is selected. A selection whose first line has since changed is
    /// dropped: its range would be of other words.
    pub(super) fn selection_in(&self, id: u128, text: &str) -> Option<Range<usize>> {
        let mut selection = self.selection.borrow_mut();
        let current = selection.as_ref()?;
        if current.anchor.id == id && current.text != text {
            *selection = None;
            return None;
        }
        current.range_in(id, text.len(), &self.lines.borrow().drawn)
    }

    /// The lines the selection starts and ends in, by id.
    pub(super) fn selection_ends(&self) -> Option<(u128, u128)> {
        self.selection.borrow().as_ref().map(|selection| (selection.anchor.id, selection.head.id))
    }

    /// Where the first line of text that starts with `words` was drawn in the last frame.
    #[cfg(feature = "test-support")]
    pub fn line_bounds(&self, words: &str) -> Option<Bounds<Pixels>> {
        self.lines.borrow().drawing.iter().find(|line| line.text.starts_with(words))?.bounds.get()
    }

    /// Where that line's text was drawn, the part of it out of sight too.
    #[cfg(all(test, feature = "test-support"))]
    pub(in crate::page) fn text_bounds(&self, words: &str) -> Option<Bounds<Pixels>> {
        Some(self.lines.borrow().drawing.iter().find(|line| line.text.starts_with(words))?.layout.bounds())
    }

    /// Where the character at byte `index` of that line was drawn: its top left.
    #[cfg(all(test, feature = "test-support"))]
    pub(in crate::page) fn char_position(&self, words: &str, index: usize) -> Option<Point<Pixels>> {
        self.lines.borrow().drawing.iter().find(|line| line.text.starts_with(words))?.layout.position_for_index(index)
    }

    /// The part of that line the last render drew as selected.
    #[cfg(all(test, feature = "test-support"))]
    pub(in crate::page) fn highlighted(&self, words: &str) -> Option<Range<usize>> {
        let lines = self.lines.borrow();
        let line = lines.drawing.iter().find(|line| line.text.starts_with(words))?;
        self.selection.borrow().as_ref()?.range_in(line.id, line.text.len(), &lines.drawn)
    }

    /// Drops the selection when a line it starts or ends in has left the page.
    pub(super) fn keep_selection_in(&self, nodes: &[Node]) {
        self.selection
            .borrow_mut()
            .take_if(|selection| !has_node(nodes, selection.anchor.id) || !has_node(nodes, selection.head.id));
    }

    /// `text`, a plain string of the node `id`, as a line a person can select words of.
    pub(super) fn selectable_string(&self, id: u64, text: String, cx: &mut Context<Self>) -> AnyElement {
        let marks = with_selection(with_found(Vec::new(), &text), self.selection_in(id.into(), &text));
        let styled = StyledText::new(text.clone()).with_highlights(marks);
        let layout = styled.layout().clone();
        self.selectable(id.into(), text, Written::default(), layout, styled.into_any_element(), cx)
    }

    /// `element`, the line of `text` that `layout` draws, with a press on it starting a selection. A press without a
    /// drag selects none, so a click on a link or a clickable span is still a click; a double press takes the word. `id`
    /// names the line. A press anywhere on the page first drops what was selected, and the page follows the drag
    /// (`drag_selection`), over this line and the ones after or before it.
    pub(super) fn selectable(
        &self,
        id: u128,
        text: String,
        written: Written,
        layout: TextLayout,
        element: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bounds = Rc::new(Cell::new(None));
        self.lines.borrow_mut().drawing.push(Line { id, text: text.clone(), written, place: WRITING.with_borrow(Clone::clone), layout: layout.clone(), bounds: bounds.clone() });
        // While the screenshot examples check a frame for what it cuts off, the line says what it drew and where.
        #[cfg(feature = "test-support")]
        let noted = crate::ui::cutoff::watching().then(|| (text.clone(), layout.clone()));
        div()
            .relative()
            .child(element)
            // Says where the line was drawn, for a drag that goes past it.
            .child(
                canvas(move |drawn, window, _| bounds.set(Some(in_sight(drawn, window.content_mask().bounds))), move |_drawn, _, _window, _| {
                    #[cfg(feature = "test-support")]
                    if let Some((words, layout)) = &noted {
                        crate::ui::cutoff::note_text(words, layout, _drawn, _window);
                    }
                })
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    let at = layout.index_for_position(event.position).unwrap_or_else(|edge| edge);
                    let (anchor, head) = if event.click_count == 2 {
                        let word = word_at(&text, at);
                        (word.start, word.end)
                    } else {
                        (at, at)
                    };
                    *view.selection.borrow_mut() =
                        Some(Selection { anchor: Spot { id, at: anchor }, head: Spot { id, at: head }, text: text.clone() });
                    if anchor != head {
                        window.focus(&view.selection_focus, cx);
                        // Or the tab around the page takes the keyboard on this press, and Cmd-C never reaches the page.
                        window.prevent_default();
                        cx.notify();
                    }
                }),
            )
            .into_any_element()
    }

    /// The pointer moved with the left button down: a selection started on a line runs to where it is now.
    pub(super) fn drag_selection(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let head = {
            let selection = self.selection.borrow();
            let Some(anchor) = selection.as_ref().map(|selection| selection.anchor) else {
                return;
            };
            let lines = self.lines.borrow();
            let Some(column) = lines.drawing.iter().find(|line| line.id == anchor.id).and_then(|line| line.bounds.get()) else {
                return;
            };
            spot_at(&lines.drawing, event.position, column)
        };
        let mut selection = self.selection.borrow_mut();
        if let (Some(selection), Some(head)) = (selection.as_mut(), head)
            && selection.head != head
        {
            selection.head = head;
            window.focus(&self.selection_focus, cx);
            cx.notify();
        }
    }

    /// A left press on the page, anywhere: what was selected is let go before the line pressed on selects anew.
    pub(super) fn release_selection(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        if event.button == MouseButton::Left && self.selection.borrow_mut().take().is_some() {
            cx.notify();
        }
    }

    /// Cmd-C (Ctrl-C elsewhere) with words selected puts them on the clipboard. A field that has the keyboard copies its
    /// own selection first and stops the key, so this never takes it from one.
    pub(super) fn copy_selection(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let mods = event.keystroke.modifiers;
        let secondary = if cfg!(target_os = "macos") { mods.platform } else { mods.control };
        if event.keystroke.key != "c" || !secondary || mods.shift || mods.alt {
            return;
        }
        if let Some(text) = self.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            cx.stop_propagation();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{*, super::finding};

    fn bold() -> HighlightStyle {
        HighlightStyle { font_weight: Some(gpui::FontWeight::BOLD), ..Default::default() }
    }

    #[test]
    fn a_selection_is_laid_over_the_runs_of_a_line_without_overlapping_them() {
        let runs: Vec<_> = with_selection(vec![(2..6, bold())], Some(4..9))
            .into_iter()
            .map(|(range, style)| (range, style.font_weight.is_some(), style.background_color.is_some()))
            .collect();
        assert_eq!(runs, [(2..4, true, false), (4..6, true, true), (6..9, false, true)]);
        assert_eq!(with_selection(vec![(2..6, bold())], None).len(), 1);
    }

    #[test]
    fn found_words_are_marked_in_any_case_whole_and_over_what_they_had() {
        assert_eq!(found_in("Build the build, REBUILD", "build"), [0..5, 10..15, 19..24]);
        assert_eq!(found_in("aaaa", "aa"), [0..2, 2..4], "one never overlaps the next");
        assert_eq!(found_in("ÉTÉ été", "été"), ["ÉTÉ".len() - 5..5, 6..11]);
        // A letter whose lower case is two letters is marked whole or not at all.
        assert_eq!(found_in("İstanbul", "i\u{307}stan"), [0..6]);
        assert!(found_in("İstanbul", "i").is_empty());
        assert!(found_in("", "a").is_empty());
        assert_eq!(with_found(vec![(0..4, bold())], "plan").len(), 1, "nothing is looked for");
        FIND.set(Some(("an".into(), false)));
        let marked = with_found(vec![(0..3, bold())], "plan");
        FIND.set(None);
        assert_eq!(marked.iter().map(|(range, _)| range.clone()).collect::<Vec<_>>(), [0..2, 2..3, 3..4]);
        assert!(marked[0].1.background_color.is_none() && marked[1].1.background_color.is_some() && marked[2].1.background_color.is_some());
        assert_eq!(marked[1].1.font_weight, bold().font_weight, "the word keeps its weight");
    }

    #[test]
    fn what_a_stack_marks_ends_with_it() {
        let stack = |props: serde_json::Value| {
            let page = serde_json::json!({ "id": 0, "type": "#root", "props": {}, "children": [{ "id": 1, "type": "Stack", "props": props, "children": [] }] });
            match crate::page::tree::Tree::parse(&page.to_string()).unwrap().children.remove(0) {
                Node::Stack(stack) => stack,
                other => panic!("{other:?}"),
            }
        };
        let now = || FIND.with_borrow(Clone::clone).map(|(words, current)| (words.to_string(), current));
        let (outer, inner) = (stack(serde_json::json!({ "find": "Plan" })), stack(serde_json::json!({ "findCurrent": true })));
        finding(&outer, || {
            assert_eq!(now(), Some(("plan".to_owned(), false)));
            finding(&inner, || assert_eq!(now(), Some(("plan".to_owned(), true))));
            assert_eq!(now(), Some(("plan".to_owned(), false)));
        });
        assert_eq!(now(), None);
    }

    #[test]
    fn a_double_press_takes_the_word_under_it() {
        assert_eq!(word_at("one two_x three", 5), 4..9);
        assert_eq!(word_at("one two", 3), 0..3);
        assert_eq!(word_at("a  b", 2), 2..2);
    }
}
