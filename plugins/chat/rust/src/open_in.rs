//! "Open in <editor>" in the header's "…" menu: the chat's folder in the editor chosen in Wings' Settings, and a row for each
//! other editor Wings found. Wings lists the editors (`host::editors`) and opens the folder (`host::open_in_editor`).

use std::cell::RefCell;

use wings_plugin::{
    host::{self, Editor},
    task,
    ui::Node,
};

use crate::{chat::Chat, view::{menu_glyph, menu_item}};

/// Lucide's `code`, in a 24-point box.
pub(crate) const CODE: [&str; 2] = ["m16 18 6-6-6-6", "m8 6-6 6 6 6"];

thread_local! {
    /// The editors Wings found, the chosen one first; none until Wings answers, and none on a Wings that can't list them.
    static EDITORS: RefCell<Vec<Editor>> = const { RefCell::new(Vec::new()) };
}

/// Asks Wings for its editors, once as the chat starts: they are looked up once as Wings starts.
pub fn start() {
    task::spawn(async {
        if let Ok(found) = host::editors().await {
            EDITORS.with(|editors| *editors.borrow_mut() = found);
        }
    });
}

/// The "…" menu's rows: "Open in <editor>" for each editor, the chosen one first. None until the chat has a folder.
pub fn menu_items(c: &Chat) -> Vec<Node> {
    if c.cwd.is_empty() {
        return Vec::new();
    }
    EDITORS.with(|editors| {
        editors
            .borrow()
            .iter()
            .map(|editor| {
                let (id, folder) = (editor.id.clone(), c.cwd.clone());
                let label = format!("Open in {}", editor.name);
                menu_item(&label, move || drop(host::open_in_editor(&folder, Some(&id)))).key(format!("open-in-{}", editor.id))
            })
            .collect()
    })
}

/// The editors other than the chosen one, as the rows of a menu that opens the chat's folder in each.
pub(crate) fn other_items(c: &Chat) -> Vec<Node> {
    menu_items(c).into_iter().skip(1).collect()
}

/// The editor chosen in Wings' Settings, which Wings lists first.
pub(crate) fn chosen() -> Option<Editor> {
    EDITORS.with(|editors| editors.borrow().first().cloned())
}

#[cfg(test)]
pub(crate) fn set_editors(editors: &[(&str, &str)]) {
    EDITORS.with(|kept| *kept.borrow_mut() = editors.iter().map(|(id, name)| Editor { id: (*id).into(), name: (*name).into() }).collect());
}
