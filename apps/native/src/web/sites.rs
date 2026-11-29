//! The sites signed in with imported cookies that the person lets a Browser profile's agents use, each with the sites under
//! it. They are the app's own record, as `folders`' are and for the same reason: never where a plugin can write. A site
//! goes in only from Wings' own Browser, right after the person's click (`webSites` `allow`).

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

use super::folders;

const FILE: &str = "web-agent-sites.json";

/// Each web folder's list, read once: a page's every console line asks (`allows`).
static LISTS: Mutex<BTreeMap<PathBuf, Vec<String>>> = Mutex::new(BTreeMap::new());

fn record_of(web: &Path) -> Option<(PathBuf, String)> {
    let (folders, key) = folders::record_of(web)?;
    Some((folders.with_file_name(FILE), key))
}

/// The sites listed for the profile whose web folder is `web`: none when the list can't be read.
pub fn list(web: &Path) -> Vec<String> {
    let mut lists = LISTS.lock().unwrap();
    let read = || record_of(web).and_then(|(file, key)| folders::read(&file).remove(&key)).unwrap_or_default();
    lists.entry(web.to_path_buf()).or_insert_with(read).clone()
}

/// Whether the person lets agents use `host`, a listed site or one under it.
pub fn allows(web: &Path, host: &str) -> bool {
    list(web).iter().any(|site| under(host, site))
}

/// Whether `host` is `site`, or under it.
pub fn under(host: &str, site: &str) -> bool {
    host == site || host.strip_suffix(site).is_some_and(|rest| rest.ends_with('.'))
}

/// Lists `host` for the profile whose web folder is `web`, or takes it off.
pub fn set(web: &Path, host: &str, on: bool) -> Result<(), String> {
    let host = super::site(host);
    if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) {
        return Err(format!("{host:?} isn't a site"));
    }
    let (file, key) = record_of(web).ok_or("Wings has no data folder")?;
    let mut lists = LISTS.lock().unwrap();
    let mut all = folders::read(&file);
    let sites: &mut Vec<String> = all.entry(key.clone()).or_default();
    sites.retain(|site| *site != host);
    if on {
        sites.push(host);
        sites.sort();
    }
    let now = sites.clone();
    if now.is_empty() {
        all.remove(&key);
    }
    folders::write(&file, &all)?;
    lists.insert(web.to_path_buf(), now);
    Ok(())
}
