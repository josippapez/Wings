//! The `Diagram` a page shows: its picture in a card, and a "Show source" fold under it with the code. The picture is made
//! on a thread of its own and kept by what the source says (`page::diagram`), so a page that renders again draws it from a
//! lookup. While the first one is made a quiet box of its size stands in, and a node whose source changed (a reply that is
//! still streaming) keeps its last picture until the new one is ready. A source that can't be drawn shows as code, with a
//! line saying why. The page is told once when a picture is ready, never for a step of it.
use gpui::{ObjectFit, StyledImage, img};

use super::*;
use crate::page::diagram::{self, Look, Outcome};

/// The height of the box that stands in for a picture still being made.
const PLACEHOLDER_HEIGHT: f32 = 96.0;

impl PageView {
    pub(super) fn diagram(&self, diagram: &tree::Diagram, cx: &mut Context<Self>) -> AnyElement {
        let id = diagram.id;
        let look = Look::of(&theme::palette());
        let page = (cx.entity_id().as_u64(), id);
        let outcome = match diagram::get(&diagram.source, &look, page) {
            Ok(found) => Some(found),
            Err(last) => {
                self.make_diagram(id, diagram.source.clone(), look, page, cx);
                last
            }
        };
        let muted = rgb(theme::palette().muted_foreground);
        let note = |text: String| div().min_w_0().px(px(6.0)).text_size(px(scaled(12.0))).text_color(muted).child(text);
        let source_open = self.open.contains(&id);
        let mut column = div().min_w_0().flex().flex_col().gap(px(6.0));
        match outcome.as_deref() {
            Some(Outcome::Drawn(drawn)) => {
                let picture = div()
                    .id(ElementId::NamedInteger("page-diagram".into(), id))
                    .role(Role::Image)
                    .aria_label("Diagram")
                    .min_w_0()
                    .flex()
                    .justify_center()
                    .child(img(drawn.image.clone()).w(px(drawn.width)).max_w_full().object_fit(ObjectFit::Contain));
                let toggle = ui::disclosure_trigger(
                    ElementId::NamedInteger("page-diagram-source".into(), id),
                    if source_open { "Hide source" } else { "Show source" },
                    source_open,
                    div().child(if source_open { "Hide source" } else { "Show source" }),
                )
                .on_click(cx.listener(move |view, _, _, cx| {
                    cx.stop_propagation();
                    view.toggle_disclosure(id, cx);
                }));
                column = column.child(ui::plain_card([picture.into_any_element()])).child(div().flex().child(toggle));
                self.shown(id, if source_open { "picture and source" } else { "picture" });
                if source_open {
                    column = column.children(self.nodes(&diagram.code, cx));
                }
            }
            Some(Outcome::Failed(why)) => {
                self.shown(id, "source");
                column = column.child(note(format!("Can't draw this diagram: {why}"))).children(self.nodes(&diagram.code, cx));
            }
            None => {
                let holder = div()
                    .h(px(PLACEHOLDER_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(scaled(12.0)))
                    .text_color(muted)
                    .child("Drawing the diagram");
                self.shown(id, "placeholder");
                column = column.child(ui::plain_card([holder.into_any_element()]));
            }
        }
        column.into_any_element()
    }

    #[cfg(feature = "test-support")]
    fn shown(&self, id: u64, what: &'static str) {
        self.diagrams_shown.borrow_mut().insert(id, what);
    }

    #[cfg(not(feature = "test-support"))]
    fn shown(&self, _: u64, _: &'static str) {}

    /// Starts drawing `source` on a thread of its own, unless this node already has one running, and draws the page again
    /// when it is done. The next render after that starts another for what the source has become.
    fn make_diagram(&self, id: u64, source: String, look: Look, page: (u64, u64), cx: &mut Context<Self>) {
        if !self.images_waiting.borrow_mut().insert(id) {
            return;
        }
        let renderer = cx.svg_renderer();
        cx.spawn(async move |view, cx| {
            cx.background_executor().spawn(async move { diagram::make(&renderer, &source, &look, page) }).await;
            let _ = view.update(cx, |view, cx| {
                view.images_waiting.borrow_mut().remove(&id);
                cx.notify();
            });
        })
        .detach();
    }
}
