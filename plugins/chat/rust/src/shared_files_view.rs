//! The block for what Claude shares with `SendUserFile` (`shared_files.rs`): its caption, then each picture inline, large,
//! opening the enlarged picture on a click, and every other file (or a picture Wings couldn't read) as a card with Open and
//! Show in Finder.

use wings_plugin::{
    format::plural,
    host, task,
    ui::{Node, button, card, icon, image, muted, row, spinner, stack, text},
};

use crate::{
    chat::{self, Chat},
    images,
    session::Tool,
    shared_files::{Shared, is_picture, split},
    view::lead,
};

/// The most a picture takes: the reading column's width and about 400 points of height. With several, each is about half of it, so two sit side by side.
const ONE: (u32, u32) = (820, 400);
const OF_MANY: (u32, u32) = (280, 220);
/// A page with a corner folded, in a 24-point box.
const FILE: [&str; 2] = ["M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z", "M14 2v6h6"];

/// The block for the call `tool`, which shares `shared`: a line while it runs or if it failed, else what it shares.
pub fn block_of(tool: &Tool, shared: &Shared, c: &Chat) -> Node {
    let key = format!("shared-{}", tool.id);
    let count = plural(shared.files.len(), "file");
    match &tool.output {
        None => row().prop("gap", "s").prop("align", "center").child(lead(spinner())).child(muted(format!("Sharing {count}")).prop("size", "small")).key(key),
        Some((error, true)) => row()
            .prop("gap", "s")
            .prop("align", "baseline")
            .child(lead(text("✗").prop("tone", "danger")))
            .child(text(format!("Couldn't share {count}: {}", error.trim().lines().next().unwrap_or_default())).prop("size", "small").prop("tone", "danger"))
            .key(key),
        Some(_) => {
            let (pictures, others): (Vec<&String>, Vec<&String>) = shared.files.iter().partition(|file| is_picture(file) && images::file_picture(file).is_some());
            let (width, height) = if pictures.len() == 1 { ONE } else { OF_MANY };
            let shown = pictures.iter().enumerate().map(|(at, file)| {
                let id = images::file_picture(file).unwrap_or_default();
                let open = id.clone();
                image(&id, split(file).0, width, height).prop("radius", 8).on("onClick", move |_| chat::show_picture(&open)).key(format!("pic-{at}"))
            });
            let caption = (!shared.caption.is_empty()).then(|| crate::edits_view::prose(&shared.caption, c));
            stack()
                .prop("gap", "s")
                .maybe(caption)
                .maybe((!pictures.is_empty()).then(|| row().prop("gap", "s").prop("wrap", true).children(shown)))
                .children(others.iter().enumerate().map(|(at, file)| file_card(file).key(format!("file-{at}"))))
                .key(key)
        }
    }
}

/// A file as a compact card: its icon, name and folder, and the buttons that open it and show it in Finder.
fn file_card(path: &str) -> Node {
    let (name, folder) = split(path);
    let words = stack()
        .prop("grow", true)
        .child(text(name).prop("weight", "medium").prop("truncate", true).prop("title", path))
        .maybe((!folder.is_empty()).then(|| muted(folder).prop("size", "small").prop("truncate", true).prop("title", folder)));
    let (to_open, to_show) = (path.to_owned(), path.to_owned());
    card().prop("variant", "raised").child(
        row()
            .prop("gap", "s")
            .prop("align", "center")
            .child(lead(icon(24, 2.0, &FILE)))
            .child(words)
            .child(button("Open", "outline", false, move || went(host::open_local_file(&to_open))).prop("size", "sm"))
            .child(button(format!("Show in {}", wings_plugin::paths::file_manager(path)), "ghost", false, move || went(host::reveal_file(&to_show))).prop("size", "sm")),
    )
}

/// Says why a file didn't open: a Wings before 0.2.161 has no such call, and a file may be gone.
fn went(call: host::Pending<Result<serde_json::Value, String>>) {
    task::spawn(async move {
        if let Err(why) = call.await {
            drop(host::notify("Couldn't open the file", &why));
        }
    });
}
