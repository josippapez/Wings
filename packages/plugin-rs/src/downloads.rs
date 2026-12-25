//! The downloads of a page with `web_view`s that hear `onDownload`, as a person sees them: a toolbar button that shows and
//! hides the list, and the list under the page with each file's name, how far it is, and Open, Show in Finder or Stop. The
//! Browser and Claude chat's artifact tab both draw theirs with these, so a download looks and acts the same in each.

use crate::ui::{
    Node, WebDownload, badge, bar, button, icon, icon_button, icons, meter, muted, row, section_label, small, stack, text,
};

/// How many downloads the list under the page shows, newest first.
pub const SHOWN: usize = 4;

/// The most downloads a plain list (`List`) keeps; the oldest that ended go first.
const KEPT: usize = 50;

/// The downloads of a page whose views tell them, newest first, and whether the list shows under the page.
#[derive(Default)]
pub struct List {
    pub list: Vec<WebDownload>,
    pub open: bool,
}

impl List {
    /// What a view says of a download: a new one goes first and opens the list, one already listed changes where it is.
    pub fn heard(&mut self, event: WebDownload) {
        if let Some(known) = self.list.iter_mut().find(|known| known.id == event.id) {
            *known = event;
            return;
        }
        self.list.insert(0, event);
        self.open = true;
        while self.list.len() > KEPT {
            match self.list.iter().rposition(|download| download.state != "progress") {
                Some(at) => drop(self.list.remove(at)),
                None => break,
            }
        }
    }

    /// How many are under way.
    pub fn running(&self) -> usize {
        self.list.iter().filter(|download| download.state == "progress").count()
    }

    /// Takes the ones that ended off the list, which closes when nothing is left.
    pub fn clear(&mut self) {
        self.list.retain(|download| download.state == "progress");
        if self.list.is_empty() {
            self.open = false;
        }
    }
}

/// `bytes` as a person reads a size: "840 B", "12 KB", "3.4 MB", "1.2 GB".
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    match unit {
        0 => format!("{bytes} B"),
        _ if value < 10.0 => format!("{value:.1} {}", UNITS[unit]),
        _ => format!("{value:.0} {}", UNITS[unit]),
    }
}

/// What a download's line under its name says: how far it is, what it came to, or why it stopped.
pub fn status(event: &WebDownload) -> String {
    match event.state.as_str() {
        "progress" => match event.total {
            Some(total) if total > 0 => format!("{}% · {} of {}", event.received * 100 / total, size(event.received), size(total)),
            _ => format!("{} so far", size(event.received)),
        },
        "done" => format!("Done · {}", size(event.total.unwrap_or(event.received))),
        "canceled" => "Canceled".into(),
        _ => event.error.clone().unwrap_or_else(|| "It didn't download".into()),
    }
}

/// The toolbar's button that shows and hides the list, with how many are under way: none while `total` is 0, before the
/// page downloads anything.
pub fn toggle(total: usize, running: usize, open: bool, on_click: impl Fn() + 'static) -> Option<Node> {
    if total == 0 {
        return None;
    }
    let label = match running {
        0 => "Downloads".to_owned(),
        n => format!("Downloads, {n} under way"),
    };
    let glyph = icon(24, 2.0, &icons::DOWNLOAD).prop("size", 16);
    let button = Node::new("Button")
        .prop("variant", "ghost")
        .prop("label", label.as_str())
        .prop("title", if open { "Hide downloads" } else { "Show downloads" })
        .on("onClick", move |_| on_click())
        .key("downloads");
    Some(match running {
        0 => button.prop("size", "icon-sm").child(glyph),
        n => button.prop("size", "sm").child(row().prop("gap", "s").prop("align", "center").child(glyph).child(badge(n.to_string(), Some("info")))),
    })
}

/// One download's line: its name, how far it is, and what can be done to it. `act` makes the handler of a click that sends
/// the file `reveal`, `open` or `cancel` (`web_download`).
pub fn download_row(event: &WebDownload, act: impl Fn(&'static str) -> Box<dyn Fn()>) -> Node {
    let id = event.id;
    let name = if event.name.is_empty() { event.url.clone() } else { event.name.clone() };
    let tone = if matches!(event.state.as_str(), "failed" | "blocked") { "danger" } else { "muted" };
    let words = stack()
        .prop("grow", true)
        .prop("gap", "xs")
        .child(text(name.as_str()).prop("weight", "medium").prop("truncate", true).prop("title", if event.path.is_empty() { event.url.as_str() } else { event.path.as_str() }))
        .child(small(status(event)).prop("tone", tone));
    let progress = match (event.state.as_str(), event.total) {
        ("progress", Some(total)) if total > 0 => Some(stack().prop("width", 120).child(meter(&format!("{name} downloading"), (event.received * 100 / total) as f64, Some("info")))),
        _ => None,
    };
    let buttons: Vec<Node> = match event.state.as_str() {
        "progress" => vec![icon_button("Stop downloading", &icons::CLOSE, act("cancel"))],
        "done" => vec![button("Open", "ghost", false, act("open")).size("sm").tooltip("Open it in its app"), icon_button(&format!("Show in {}", crate::paths::file_manager(&event.path)), &icons::FOLDER_OPEN, act("reveal"))],
        _ => Vec::new(),
    };
    row().prop("gap", "m").prop("align", "center").key(format!("download-{id}")).child(words).maybe(progress).children(buttons)
}

/// The list under the page: `total` downloads of which `rows` (the newest `SHOWN`) are drawn, a Clear that takes the finished
/// ones off, and a button that hides it.
pub fn panel(total: usize, rows: Vec<Node>, on_clear: impl Fn() + 'static, on_hide: impl Fn() + 'static) -> Node {
    let head = row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(stack().prop("grow", true).child(section_label(format!("Downloads · {total}"))))
        .child(button("Clear", "ghost", false, on_clear).size("sm").tooltip("Take the finished ones off the list"))
        .child(icon_button("Hide downloads", &icons::CLOSE, on_hide));
    let more = total.saturating_sub(SHOWN);
    let list = stack().prop("gap", "s").child(head).children(rows).maybe((more > 0).then(|| muted(format!("{more} more, in ~/Downloads")).prop("size", "small")));
    bar("top", [list]).key("downloads")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: u64, state: &str) -> WebDownload {
        WebDownload { id, state: state.into(), name: format!("file{id}.pdf"), ..WebDownload::default() }
    }

    #[test]
    fn a_download_is_listed_once_newest_first_opens_the_list_and_changes_in_place() {
        let mut list = List::default();
        list.heard(event(1, "progress"));
        list.heard(event(2, "progress"));
        list.open = false;
        list.heard(event(1, "done"));
        assert!(!list.open, "one already listed doesn't open it again");
        assert_eq!(list.list.iter().map(|download| (download.id, download.state.as_str())).collect::<Vec<_>>(), [(2, "progress"), (1, "done")]);
        assert_eq!(list.running(), 1);
        list.clear();
        assert_eq!(list.list.len(), 1, "the one under way stays");
        list.heard(event(2, "failed"));
        list.clear();
        assert!(list.list.is_empty() && !list.open, "nothing left closes it");
    }

    #[test]
    fn a_downloads_line_says_how_far_it_is_and_what_it_came_to() {
        let at = |state: &str, received: u64, total: Option<u64>| status(&WebDownload { state: state.into(), received, total, ..WebDownload::default() });
        assert_eq!(at("progress", 1_200_000, Some(2_600_000)), "46% · 1.2 MB of 2.6 MB");
        assert_eq!(at("progress", 840, None), "840 B so far");
        assert_eq!(at("done", 0, Some(48_000_000)), "Done · 48 MB");
        assert_eq!(at("canceled", 0, None), "Canceled");
        let blocked = WebDownload { state: "blocked".into(), error: Some("The page tried to download more files by itself.".into()), ..WebDownload::default() };
        assert_eq!(status(&blocked), "The page tried to download more files by itself.");
    }
}
