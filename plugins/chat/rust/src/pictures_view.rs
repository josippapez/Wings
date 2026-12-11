//! Pictures in the conversation: thumbnails in your messages and under the tool call that gave them back, and the viewer
//! that shows one large when you click it, with every other picture of the chat a step away. Every picture shows; only
//! one Wings wouldn't keep is a note.

use std::collections::HashSet;

use wings_plugin::ui::{Node, fill_dialog, icon_button, icons, image, muted, row, stack, zoom_image};

use crate::{
    chat::{self, Chat},
    images,
    session::Row,
};

/// A thumbnail's box, in points, and one in the viewer's strip.
const THUMB: (u32, u32) = (200, 150);
const STRIP: (u32, u32) = (96, 64);
/// A picture pasted into the message box, before it is sent.
const PASTED: (u32, u32) = (72, 54);

/// The pictures `ids` as a wrapping row of thumbnails, each opening the viewer. `what` is how a screen reader names them.
pub fn thumbs(ids: &[String], what: &str) -> Option<Node> {
    if ids.is_empty() {
        return None;
    }
    let shown = ids.iter().enumerate().map(|(at, id)| {
        let name = if ids.len() > 1 { format!("{what} {} of {}", at + 1, ids.len()) } else { what.to_owned() };
        if !images::is_shown(id) {
            return muted("Picture not kept").prop("size", "small").key(format!("pic-{at}"));
        }
        let open = id.clone();
        image(id, &name, THUMB.0, THUMB.1).prop("radius", 8).on("onClick", move |_| chat::show_picture(&open)).key(format!("pic-{at}"))
    });
    Some(row().prop("gap", "s").prop("wrap", true).children(shown))
}

/// The pictures pasted into the message box, before it is sent: a small thumbnail of each that opens it large, with a
/// button beside it that takes it out (`remove`). One too large for Wings to keep is named by its place instead.
pub fn pasted(images: &[(String, String)], remove: fn(usize)) -> Option<Node> {
    if images.is_empty() {
        return None;
    }
    let chips = images.iter().enumerate().map(|(at, (_, data))| {
        let id = images::id(data);
        let name = format!("Image {}", at + 1);
        let shown = match images::is_shown(&id) {
            true => image(&id, &name, PASTED.0, PASTED.1).prop("fit", "cover").prop("radius", 6).prop("title", "Open").on("onClick", move |_| chat::show_picture(&id)),
            false => muted(&name).prop("size", "small"),
        };
        let take_out = icon_button(&format!("Remove image {}", at + 1), &icons::CLOSE, move || remove(at));
        row().prop("gap", "xs").prop("align", "start").child(shown).child(take_out).key(format!("pasted-{at}"))
    });
    Some(row().prop("gap", "s").prop("wrap", true).children(chips))
}

/// A picture of the conversation the viewer steps through: its id and where it came from.
#[derive(Debug, PartialEq)]
pub struct Picture {
    pub id: String,
    pub from: String,
}

/// Every picture of the conversation that shows, yours and Claude's, in the order they came, each once.
pub fn all(c: &Chat) -> Vec<Picture> {
    let mut seen = HashSet::new();
    let mut all = Vec::new();
    for (_, row) in c.session.rows_in(..) {
        let (ids, from) = match row {
            Row::Message { pictures: ids, .. } => (ids, "From you".to_owned()),
            Row::Pictures(ids) => (ids, "From Claude".to_owned()),
            Row::Call(tool) => {
                let target = tool.summary.rsplit('/').next().unwrap_or_default();
                (tool.images.as_slice(), format!("From Claude · {} {target}", tool.name).trim_end().to_owned())
            }
            _ => continue,
        };
        for id in ids.iter().filter(|id| images::is_shown(id)) {
            if seen.insert(id.clone()) {
                all.push(Picture { id: id.clone(), from: from.clone() });
            }
        }
    }
    all
}

/// The pictures the viewer steps through and which of them it shows: the one you opened among the chat's, or alone
/// when it isn't one of them (a subagent's).
fn viewed(c: &Chat) -> Option<(Vec<Picture>, usize)> {
    let id = c.picture.as_ref()?;
    let all = all(c);
    Some(match all.iter().position(|picture| &picture.id == id) {
        Some(at) => (all, at),
        None => (vec![Picture { id: id.clone(), from: String::new() }], 0),
    })
}

/// Shows the picture `by` steps from the one shown, when there is one there.
pub fn step(by: isize) {
    let next = chat::with(|c| {
        let (all, at) = viewed(c)?;
        let to = at.checked_add_signed(by)?;
        all.into_iter().nth(to).map(|picture| picture.id)
    });
    if let Some(id) = next {
        chat::with(|c| c.picture = Some(id));
    }
}

/// A key the viewer's picture sends on: ← and → step through the pictures.
pub fn key(key: &str) {
    match key {
        "ArrowLeft" => step(-1),
        "ArrowRight" => step(1),
        _ => {}
    }
}

/// The picture you opened, over the whole chat: it zooms and moves in Wings, the arrows and ← → step through every
/// picture of the chat, the strip under it shows them all on one line that scrolls to the one shown, with the arrows at
/// its ends, and Escape, a click outside and the close button close it.
pub fn dialog_of(c: &Chat) -> Option<Node> {
    let (all, at) = viewed(c)?;
    let shown = &all[at];
    let place = if all.len() > 1 { format!("Picture {} of {}", at + 1, all.len()) } else { "Picture".to_owned() };
    let named = if shown.from.is_empty() { place.clone() } else { format!("{place} · {}", shown.from) };
    let picture = zoom_image(&shown.id, &named).on("onKeyDown", |payload| key(payload["key"].as_str().unwrap_or_default()));
    let strip = (all.len() > 1).then(|| {
        let thumbs = all.iter().enumerate().map(|(n, picture)| {
            let open = picture.id.clone();
            let thumb = image(&picture.id, &format!("Picture {} of {}", n + 1, all.len()), STRIP.0, STRIP.1)
                .prop("fit", "cover")
                .prop("radius", 6)
                .on("onClick", move |_| chat::with(|c| c.picture = Some(open.clone())));
            // The one shown sits in a well, the others as they are.
            let held = if n == at { wings_plugin::ui::well([thumb]).prop("compact", true) } else { stack().child(thumb) };
            held.key(format!("strip-{}", picture.id))
        });
        row()
            .prop("gap", "s")
            .prop("align", "center")
            .prop("justify", "center")
            .child(icon_button("Previous picture", &icons::CHEVRON_LEFT, || step(-1)).tooltip("Previous picture (←)").disabled(at == 0))
            // One line that scrolls sideways, kept on the one shown, however many pictures the chat has: 37 wrapped onto
            // four rows that covered the foot of the picture.
            .child(row().prop("gap", "s").prop("align", "center").prop("scroll", true).prop("reveal", at).children(thumbs))
            .child(icon_button("Next picture", &icons::CHEVRON_RIGHT, || step(1)).tooltip("Next picture (→)").disabled(at + 1 == all.len()))
    });
    Some(fill_dialog(&named, chat::close_picture).child(picture).maybe(strip))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::session::{Item, Session, Tool};

    fn tool(name: &str, summary: &str, images: &[&str]) -> Item {
        Item::Tool(Tool {
            id: "t".into(),
            name: name.into(),
            summary: summary.into(),
            output: None,
            detail: crate::session::Detail::Plain,
            input: Default::default(),
            images: images.iter().map(|id| (*id).to_owned()).collect(),
        })
    }

    fn chat_of(items: Vec<Item>) {
        chat::with(|c| {
            c.session = Session::default();
            c.session.set_rows(items);
            c.picture = None;
        });
    }

    fn shown() -> Option<String> {
        chat::with(|c| c.picture.clone())
    }

    #[test]
    fn the_viewer_steps_through_every_picture_of_the_chat_in_order() {
        chat_of(vec![
            Item::UserImages("why".into(), vec!["pa".into()]),
            Item::Text("Looking".into()),
            tool("Read", "/work/shots/checkout.png", &["pb"]),
            Item::Images(vec!["pc".into(), "gone".into()]),
            // The same picture again is the one already listed.
            Item::UserImages(String::new(), vec!["pa".into(), "pd".into()]),
        ]);
        let all = chat::with(|c| all(c));
        let ids: Vec<&str> = all.iter().map(|picture| picture.id.as_str()).collect();
        assert_eq!(ids, ["pa", "pb", "pc", "pd"], "yours and Claude's, in order, once each, and none Wings didn't keep");
        assert_eq!(all[1].from, "From Claude · Read checkout.png");
        assert_eq!(all[0].from, "From you");
        // It opens on the one clicked, and → and ← go on from there, no further than the ends.
        chat::show_picture("pb");
        key("ArrowRight");
        assert_eq!(shown().as_deref(), Some("pc"));
        key("ArrowRight");
        key("ArrowRight");
        assert_eq!(shown().as_deref(), Some("pd"), "→ on the last stays");
        key("ArrowLeft");
        key("ArrowLeft");
        key("ArrowLeft");
        key("ArrowLeft");
        assert_eq!(shown().as_deref(), Some("pa"), "← on the first stays");
    }

    #[test]
    fn the_viewer_names_where_it_is_and_its_keys_and_arrows_reach_the_page() {
        chat_of(vec![Item::UserImages(String::new(), vec!["pa".into()]), tool("Read", "/a/b.png", &["pb"])]);
        chat::show_picture("pb");
        let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![dialog_of(c).unwrap()]));
        let dialog = &tree[0];
        assert_eq!(dialog["props"]["title"], "Picture 2 of 2 · From Claude · Read b.png");
        assert_eq!(dialog["props"]["fill"], true);
        let picture = &dialog["children"][0];
        assert_eq!((picture["props"]["src"].as_str(), picture["props"]["zoom"].as_bool()), (Some("pb"), Some(true)));
        // ← from the page's picture shows the first.
        assert!(handlers.call(picture["props"]["onKeyDown"].as_str().unwrap(), &json!({ "key": "ArrowLeft" })));
        assert_eq!(shown().as_deref(), Some("pa"));
        // The strip is one line that scrolls sideways to the one shown, between the arrows.
        let strip = &dialog["children"][1];
        let line = &strip["children"][1];
        assert_eq!((line["props"]["scroll"].as_bool(), line["props"]["wrap"].as_bool()), (Some(true), None), "{line}");
        assert_eq!(line["props"]["reveal"], 1);
        assert_eq!(line["children"].as_array().map(Vec::len), Some(2));
        // A subagent's picture, not in this chat, shows alone with no strip.
        chat::with(|c| c.picture = Some("elsewhere".into()));
        let alone = chat::with(|c| wings_plugin::ui::tree_json(dialog_of(c).unwrap()));
        assert_eq!(alone["props"]["title"], "Picture");
        assert_eq!(alone["children"].as_array().map(Vec::len), Some(1));
    }
}
