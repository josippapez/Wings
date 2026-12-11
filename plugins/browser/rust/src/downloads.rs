//! The downloads of one Browser page, newest first, as its tabs' views tell them (`onDownload`), with the tab and group
//! each came from: the person sees all of them, an agent only its own group's. Plain data, nothing drawn.

use wings_plugin::ui::WebDownload;

use crate::profile::Profile;

/// The most downloads a page keeps; the oldest that ended go first.
const KEPT: usize = 50;

pub struct Download {
    pub event: WebDownload,
    /// The tab whose view started it, and that tab's group then: none for the person's own.
    pub tab: String,
    pub group: Option<String>,
    /// Its tab showed a site signed in with imported cookies then, so an agent hears only the origin of its address.
    pub imported: bool,
    /// The profile of the tab that started it: Wings finds it only through a view of the same profile.
    pub profile: Option<Profile>,
}

#[derive(Default)]
pub struct Downloads {
    pub list: Vec<Download>,
    /// The list shows under the page.
    pub open: bool,
}

impl Downloads {
    /// What a view of `tab` (in `group`, `imported` when it shows a site signed in with imported cookies) says of a
    /// download: a new one goes first, one already listed changes where it is. True for a new one.
    pub fn heard(&mut self, tab: &str, group: Option<&str>, imported: bool, profile: Option<Profile>, event: WebDownload) -> bool {
        if let Some(known) = self.list.iter_mut().find(|known| known.event.id == event.id) {
            known.event = event;
            return false;
        }
        self.list.insert(0, Download { event, tab: tab.to_owned(), group: group.map(str::to_owned), imported, profile });
        while self.list.len() > KEPT {
            match self.list.iter().rposition(|download| download.event.state != "progress") {
                Some(at) => drop(self.list.remove(at)),
                None => break,
            }
        }
        true
    }

    /// The downloads of a group, or for an empty key the person's own.
    pub fn of(&self, key: &str) -> Vec<&Download> {
        self.list.iter().filter(|download| download.group.as_deref().unwrap_or_default() == key).collect()
    }

    /// How many are under way.
    pub fn running(&self) -> usize {
        self.list.iter().filter(|download| download.event.state == "progress").count()
    }

    /// Takes the ones that ended off the list, which closes when nothing is left.
    pub fn clear(&mut self) {
        self.list.retain(|download| download.event.state == "progress");
        if self.list.is_empty() {
            self.open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: u64, state: &str) -> WebDownload {
        WebDownload { id, state: state.into(), name: format!("file{id}.pdf"), ..WebDownload::default() }
    }

    #[test]
    fn a_download_is_listed_once_newest_first_and_changes_in_place() {
        let mut downloads = Downloads::default();
        assert!(downloads.heard("t1", None, false, None, event(1, "progress")));
        assert!(downloads.heard("t2", Some("ses-a"), false, None, event(2, "progress")));
        assert!(!downloads.heard("t1", None, false, None, event(1, "done")), "the same download again");
        let ids: Vec<(u64, &str)> = downloads.list.iter().map(|download| (download.event.id, download.event.state.as_str())).collect();
        assert_eq!(ids, [(2, "progress"), (1, "done")]);
        assert_eq!(downloads.running(), 1);
        // An agent hears only its own group's; the person's own are the ones with none.
        assert_eq!(downloads.of("ses-a").iter().map(|download| download.event.id).collect::<Vec<_>>(), [2]);
        assert_eq!(downloads.of("").iter().map(|download| download.event.id).collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn clearing_keeps_the_ones_under_way_and_the_list_is_bounded() {
        let mut downloads = Downloads { open: true, ..Downloads::default() };
        downloads.heard("t1", None, false, None, event(1, "done"));
        downloads.heard("t1", None, false, None, event(2, "progress"));
        downloads.clear();
        assert_eq!((downloads.list.len(), downloads.open), (1, true));
        downloads.heard("t1", None, false, None, event(2, "failed"));
        downloads.clear();
        assert_eq!((downloads.list.len(), downloads.open), (0, false), "nothing left closes it");
        for id in 0..80 {
            downloads.heard("t1", None, false, None, event(id, "done"));
        }
        assert_eq!(downloads.list.len(), KEPT);
        assert_eq!(downloads.list[0].event.id, 79, "the newest stay");
    }
}
