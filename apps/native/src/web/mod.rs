//! Web pages in plugin pages: a `WebView` node (`page::tree::WebView`) is a place in the page where the system's web
//! engine shows the page. GPUI can't draw a web page, so the engine's own view (a `WKWebView` on macOS, `mac.rs`) shows at
//! the place the page left for it in its last draw, and the page never draws for what the web page does.
//!
//! A WebKit page is composited by GPUI at its place (`gpui::NativeView`, drawn by `views::slot`), so what the window draws
//! after it (a menu, a tooltip, a dialog's backdrop) lies over it as over any part of the page. A Chromium page's view is
//! above everything GPUI draws, so it only shows while its place does, while the page is on screen (`ui::place_view`),
//! and shows what lies over it through holes cut in it (`slots::overlays`) and is dimmed under a dialog's backdrop
//! (`slots::backdrops`), the page's own or the window's (`views::overlaid`). It is gone with its node or its page.

pub mod downloads;
pub mod engine;
pub mod extensions;
pub mod folders;
#[cfg(all(feature = "ui", target_os = "macos"))]
pub mod diff;
#[cfg(all(feature = "ui", target_os = "macos"))]
pub mod guard;
#[cfg(all(feature = "ui", target_os = "macos"))]
pub mod heap;
#[cfg(all(feature = "ui", target_os = "macos"))]
pub mod record;
// The rules for agents' files are Unix's owners and modes, so off Unix they are left out rather than loosened, and nothing
// is served or added by them.
#[cfg(unix)]
pub mod policy;
pub mod prompts;
#[cfg(unix)]
pub mod serve;
/// Stands in for `serve.rs` off Unix.
#[cfg(not(unix))]
pub mod serve {
    use std::path::{Path, PathBuf};

    /// A file served to an agent's tab: none off Unix.
    #[derive(Debug)]
    pub struct Served {
        pub url: String,
        pub path: PathBuf,
    }

    pub fn serve(_: &Path, _: &str) -> Result<Served, String> {
        Err("Opening local files in the browser isn't available on Windows yet".into())
    }

    pub fn serve_shared(project: &Path, _: &Path) -> Result<Served, String> {
        serve(project, "")
    }
}
pub mod sites;
pub mod snapshot;
#[cfg(feature = "ui")]
mod views;

#[cfg(all(feature = "ui", target_os = "macos"))]
pub mod mac;
#[cfg(all(feature = "ui", target_os = "macos"))]
pub mod chromium;

#[cfg(feature = "ui")]
pub use views::{Auth, Certificate, Extension, Found, Heard, Spec, State, Tell, Told, claim, claimed_by, forget_page, in_window, key_from, leave_window, shown, slot, sync, take_key_from, update};
#[cfg(all(test, feature = "test-support"))]
pub(crate) use views::{place, testing};

#[cfg(all(feature = "ui", target_os = "macos"))]
pub use mac::host_natively;

/// What a plugin's call asks of WebKit, which only the window's thread may do (`page::plugin::Env::web`).
pub enum Job {
    /// Whether this Mac has extensions (macOS 15.4): `true` or `false`.
    Supported,
    /// The system's picker, for a folder or a package (ZIP, CRX or XPI): its path, or null.
    Pick,
    /// The system's picker, for a folder only: its path, or null.
    PickFolder,
    /// The profile's pages hear again whether agents may use the sites they are on (`sites`).
    Sites(Profile),
    /// Every cookie and all site data the profiles' web views kept go.
    Clear(Vec<Profile>),
    /// An extension that passed `extensions::verify` loads into the profile's web views, or one unloads.
    Load { profile: Profile, extension: extensions::Verified },
    Unload { profile: Profile, id: String },
    /// Wings asks the person in its own dialog, with what an extension being added can do: `{ "allowed": true }` only on
    /// its Add (`allowed`).
    Add { ask: Ask },
    /// What the extension `id` stored goes (WebKit keeps it apart from its folder), then it unloads.
    Remove { profile: Profile, id: String },
    /// Another browser's cookies go into the profile's store, kept or not: how many it took. Unless `keep_signins`, they
    /// go as session cookies, which no store keeps past the run.
    Cookies { profile: Profile, keep_data: bool, keep_signins: bool, cookies: Vec<wings_browser_cookies::Cookie> },
    /// The profile's web views use this engine from now on (`engine::set_choice`), then the window redraws so they are
    /// placed again.
    Engine(Profile, engine::Kind),
    /// Wings asks the person in its own dialog, before something a page can't undo: `true` only on its action's button.
    Confirm(Confirm),
}

/// A question Wings asks in its own dialog, which no click in a page answers. Its words are Wings', never a plugin's.
pub struct Confirm {
    pub question: &'static str,
    pub detail: &'static str,
    /// The button that goes ahead; the other is Cancel.
    pub action: &'static str,
}

/// The one gate every command a plugin's page sends its web view goes through, here and in WebKit (`views::update`,
/// `mac::WebPage::go`): moving about (load, back, forward, reload, stop) always goes; anything that reads or acts on what
/// the page holds (a script, its picture, its logs, the answer to its dialog) needs the plugin's `webScripts`
/// (`scripts`), never touches a page signed in with imported cookies (`imported`, of the document it would act on: the
/// one committed, or the dialog's own frame), and waits while a new page is on its way (`settled`), as it would act on
/// whichever page is there when it runs. Each command is named here, so a new one has to say which it is.
pub fn gate(go: &crate::page::tree::WebGo, scripts: bool, imported: bool, settled: bool) -> Result<(), &'static str> {
    use crate::page::tree::{WebGo, WebMemory, WebRecord};
    match go {
        WebGo::Load(_) | WebGo::Back | WebGo::Forward | WebGo::Reload { .. } | WebGo::Stop => Ok(()),
        // A PDF shows what the page holds, as a picture does, and a memory snapshot is made of it.
        WebGo::Eval { .. } | WebGo::Snapshot(_) | WebGo::Pdf(_) | WebGo::Memory(WebMemory::Take { .. }) | WebGo::Logs | WebGo::Dialog { .. } | WebGo::Network(_) => match (scripts, imported, settled) {
            (false, _, _) => Err(NO_SCRIPTS),
            (true, true, _) => Err(IMPORTED),
            (true, false, false) => Err(LOADING),
            (true, false, true) => Ok(()),
        },
        // What an agent has on the tab comes off, and is told, whatever page it is on and while that loads: the person isn't
        // asked for anything while it is on.
        WebGo::Mock(list) | WebGo::Logpoints(list) if list.as_ref().is_none_or(Vec::is_empty) => if scripts { Ok(()) } else { Err(NO_SCRIPTS) },
        // What is read of memory snapshots is read of their files.
        WebGo::Memory(WebMemory::Compare { .. } | WebMemory::Retainers { .. }) => if scripts { Ok(()) } else { Err(NO_SCRIPTS) },
        // Files in the page, a picture compared, a recording, what it is told it shows on, fake responses, logpoints, its
        // styles: they read or act on the page as a script does. A recording runs on through the pages it moves to, so asking
        // after it, or ending it, needs nothing of the page it is on.
        WebGo::Upload { .. } | WebGo::ScreenshotDiff { .. } | WebGo::Input(_) | WebGo::Emulate(_) | WebGo::Mock(_) | WebGo::Logpoints(_) | WebGo::Styles { .. } | WebGo::Record(WebRecord::Start { .. }) => match (scripts, imported, settled) {
            (false, _, _) => Err(NO_SCRIPTS),
            (true, true, _) => Err(IMPORTED),
            (true, false, false) => Err(LOADING),
            (true, false, true) => Ok(()),
        },
        WebGo::Record(_) => if scripts { Ok(()) } else { Err(NO_SCRIPTS) },
        // An extension's button opens its own popup, which the plugin never sees, on any page: it needs your click
        // (`needs_click`) and nothing more.
        WebGo::Extension(_) => Ok(()),
        // A file the page's views downloaded, never the page itself.
        WebGo::Download { .. } => Ok(()),
        // The person's choices about the page, which read nothing of it for the plugin: a certificate, the find bar (whose
        // result an engine keeps to "found" on a page signed in with imported cookies, `prompts::shown_find`), the zoom and
        // the inspector.
        WebGo::Certificate { .. } | WebGo::Find { .. } | WebGo::StopFind | WebGo::Zoom(_) | WebGo::Inspect => Ok(()),
    }
}

/// Whether the command `go` runs only right after your click in the page, which it uses up, as `copyText` does: an
/// extension's button tells the extension you acted on the page (`activeTab`) and opens its popup, which takes the
/// keyboard, so neither a plugin nor an agent clicks it alone. A downloaded file opens in its app, or shows in Finder,
/// only for you as well: a file a website wrote is never opened for it.
pub fn needs_click(go: &crate::page::tree::WebGo) -> bool {
    use crate::page::tree::{WebDownload, WebGo};
    matches!(go, WebGo::Extension(_) | WebGo::Certificate { .. } | WebGo::Inspect | WebGo::Download { act: WebDownload::Open | WebDownload::Reveal, .. })
}

/// Why an extension's button didn't open without a click.
pub const NO_CLICK: &str = "A page can do that only right after you click or type in it: an extension's button, a certificate choice, the inspector";

/// What a web view's place says on Windows, where no engine draws one yet, and what each command sent to it answers.
pub const NOT_ON_WINDOWS: &str = "The browser isn't available on Windows yet";

/// What WebKit says to a command only Chromium does (`upload`, `screenshotDiff`, `record`, `input`, `network`, `emulate`,
/// `styles`, `pdf`, `mock`, `logpoints`, `memory`, and a `snapshot` of more than what shows or with a `path`).
pub const NEEDS_CHROMIUM: &str = "This needs the Chromium engine: turn it on in Browser settings.";

/// Why one didn't run while a page loads.
pub const LOADING: &str = "The page is still loading: wait for it, then try again";

/// Why a command that reads or acts on a page didn't run, for a plugin that may not run scripts in its pages.
pub const NO_SCRIPTS: &str = "This plugin may not read or act on the web pages it shows (permissions.webScripts)";
/// Why one didn't run on a page signed in with imported cookies.
pub const IMPORTED: &str = "This page is signed in with cookies you imported, so no plugin reads or acts on it";

/// Notes the sites whose cookies are about to be imported into the profile in `profile_dir`, or that a sign-in carried
/// over from one (`taint`), by their domains (never the cookies), so nothing of the plugin's reads or acts on them
/// (`holds_imported`). Written before the cookies go in, and an import fails when it can't be: a cookie never goes where
/// the note doesn't name it. What this run knows is kept even when the file can't be written.
pub fn note_imported(profile_dir: &std::path::Path, domains: impl IntoIterator<Item = String>) -> Result<(), String> {
    let noted: std::collections::BTreeSet<String> = domains.into_iter().map(|domain| site(&domain)).filter(|domain| !domain.is_empty()).collect();
    let known = imports(profile_dir, |known| {
        let known = known.as_mut()?;
        known.extend(noted);
        Some(known.clone())
    })
    .ok_or("The list of imported sites is unreadable")?;
    std::fs::create_dir_all(profile_dir).map_err(|error| error.to_string())?;
    let json = serde_json::to_vec(&known).map_err(|error| error.to_string())?;
    // Written whole beside it and moved over, so a crash never leaves half a list.
    let (file, next) = (profile_dir.join("imported-sites.json"), profile_dir.join("imported-sites.json.next"));
    std::fs::write(&next, json).and_then(|()| std::fs::rename(&next, &file)).map_err(|error| format!("Couldn't note the imported sites: {error}"))
}

/// Whether a main-frame navigation from the page at `from` to `to` (or a redirect's hop to it) starts from or passes
/// through a site signed in with imported cookies, so where it ends may be signed in by it (a "Continue with" sign-in
/// coming back).
/// A site the person lets agents use (`sites`) carries it too: where a sign-in with it lands is a site of its own, which
/// they weren't asked about.
pub fn carries_imported(profile_dir: &std::path::Path, from: &str, to: &str) -> bool {
    [from, to].into_iter().filter_map(host_of).any(|host| names_imported(profile_dir, &site(host)))
}

/// Whether `url`, where a navigation goes, is `address`, which a plugin's `load` asked for: such a navigation starts
/// afresh, as an address typed in does, and carries nothing of the page it leaves (`carries_imported`).
pub fn same_address(address: &str, url: &str) -> bool {
    address.trim_end_matches('/') == url.trim_end_matches('/')
}

/// A domain or host as the list keeps it: lower case, with no leading dot (a cookie's) or trailing one (`github.com.`).
fn site(domain: &str) -> String {
    domain.trim_start_matches('.').trim_end_matches('.').to_ascii_lowercase()
}

/// The sites agents are kept out of, and those the person lets them use (`sites`), each with whether they may: not one
/// under another listed. Fails when the list can't be read, which keeps them out of every site.
pub fn agent_sites(profile_dir: &std::path::Path) -> Result<Vec<(String, bool)>, String> {
    let known = imports(profile_dir, |known| known.clone()).ok_or("Wings can't read its list of sites with imported sign-ins, so agents can't use any site")?;
    let allowed = sites::list(profile_dir);
    let top = |host: &String| !known.iter().any(|other| other != host && sites::under(host, other));
    let all: std::collections::BTreeSet<String> = known.iter().filter(|host| top(host)).chain(&allowed).cloned().collect();
    Ok(all.into_iter().map(|host| (host.clone(), sites::allows(profile_dir, &host))).collect())
}

/// Whether the page at `url` is on a site whose cookies were imported into `profile`: one signed in with them, which the
/// person doesn't let agents use (`sites`). A list that is there but can't be read counts as naming every site; none at all means nothing was ever imported, as it is
/// written before any cookie goes in.
pub fn holds_imported(profile_dir: &std::path::Path, url: &str) -> bool {
    host_of(url).is_some_and(|host| holds_imported_host(profile_dir, host))
}

/// The host of `url`, without its port.
fn host_of(url: &str) -> Option<&str> {
    let host = url.split_once("://").and_then(|(_, rest)| rest.split(['/', '?', '#']).next())?;
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    host.split(':').next()
}

/// `holds_imported` for a host. One with no host (a frame of `about:`, `data:`, `blob:` or a `srcdoc`, whose origin
/// says nothing of the site) counts as imported, as it may be on one.
pub fn holds_imported_host(profile_dir: &std::path::Path, host: &str) -> bool {
    let host = site(host);
    names_imported(profile_dir, &host) && (host.is_empty() || !sites::allows(profile_dir, &host))
}

/// Whether the list of imported sites names `host`, whatever the person lets agents use.
fn names_imported(profile_dir: &std::path::Path, host: &str) -> bool {
    host.is_empty() || imports(profile_dir, |known| known.as_ref().is_none_or(|known| known.iter().any(|domain| sites::under(host, domain))))
}

/// The domains of the sites whose cookies were imported into a profile: none when nothing was, and `None` when the list is
/// there but can't be read, which counts as every site. Nothing takes one off: not clearing the data either, as a page that
/// is open then may write its sign-in again.
type Known = Option<std::collections::BTreeSet<String>>;

/// Each profile's list, read once: a page's every console line asks.
static IMPORTS: std::sync::Mutex<std::collections::BTreeMap<std::path::PathBuf, Known>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

fn imports<R>(profile_dir: &std::path::Path, with: impl FnOnce(&mut Known) -> R) -> R {
    let mut all = IMPORTS.lock().unwrap();
    with(all.entry(profile_dir.to_path_buf()).or_insert_with(|| read_imported(profile_dir)))
}

fn read_imported(profile_dir: &std::path::Path) -> Known {
    match std::fs::read(profile_dir.join("imported-sites.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).ok(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(Default::default()),
        Err(_) => None,
    }
}

/// The origin of `url` (`https://host:port`), which a page keeps as it moves about within itself (`pushState`, a
/// `#`), or none.
pub fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    Some(format!("{}://{}", scheme.to_ascii_lowercase(), authority.to_ascii_lowercase()))
}

/// What an extension's add answers when the person didn't allow it.
pub const NOT_ALLOWED: &str = "The extension wasn't added: you didn't allow it";

/// Whether the person allowed an extension in Wings' dialog, from what `Job::Add` answered: only `{ "allowed": true }`,
/// which only that dialog's Add makes, with why it didn't load if it didn't. Anything else is not allowed.
pub fn allowed(answer: &Result<String, String>) -> Option<Option<String>> {
    let answer: serde_json::Value = serde_json::from_str(answer.as_ref().ok()?).ok()?;
    (answer["allowed"] == true).then(|| answer["error"].as_str().map(str::to_owned))
}

/// What Wings' dialog asks before an extension is added: it is granted what it lists, and only once it is allowed.
pub struct Ask {
    pub name: String,
    pub permissions: Vec<String>,
    pub hosts: Vec<String>,
    /// Wings put its compatibility script in front of its background worker (`extensions::Added::compat`).
    pub compat: bool,
    /// What it may ask for later (`extensions::Added::optional`).
    pub optional: Vec<String>,
}

/// What an extension may ask for later that Wings' dialog offers to allow as it is added: its name, the button that
/// allows it, and what the dialog says of it. Anything else it may ask for later it never gets.
const OPT_IN: [(&str, &str, &str); 1] = [(
    "privacy",
    "Add with privacy settings",
    "It may also ask to change the Browser's privacy settings for every site, such as password saving, autofill, \
     third-party cookies and Safe Browsing. A password manager asks for this to become your default one. Only \
     \"Add with privacy settings\" allows it.",
)];

/// The optional permissions the person allowed in the dialog, from what `Job::Add` answered: only names Wings offers
/// (`OPT_IN`).
pub fn also_allowed(answer: &Result<String, String>) -> Vec<String> {
    let Some(answer) = answer.as_ref().ok().and_then(|answer| serde_json::from_str::<serde_json::Value>(answer).ok()) else { return Vec::new() };
    answer["also"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .filter(|name| OPT_IN.iter().any(|(offered, _, _)| offered == name))
        .map(str::to_owned)
        .collect()
}

impl Ask {
    /// The optional permission the dialog offers to allow, and its button: one it may ask for later that Wings offers
    /// (`OPT_IN`) and doesn't ask for from the start.
    pub fn opt_in(&self) -> Option<(&'static str, &'static str)> {
        self.offered().map(|(name, button, _)| (name, button))
    }

    fn offered(&self) -> Option<(&'static str, &'static str, &'static str)> {
        OPT_IN.into_iter().find(|(name, _, _)| self.optional.iter().any(|optional| optional == name) && !self.permissions.iter().any(|permission| permission == name))
    }

    /// The dialog's question and what it says under it: what it reaches first, then what else it asks for. The names come
    /// from the extension, so each is one line of printable text, cut short: a name with line breaks wrote a list of
    /// harmless permissions of its own over the real one.
    pub fn words(&self) -> (String, String) {
        let everywhere = self.hosts.iter().any(|host| every_website(host));
        let mut detail = Vec::new();
        if everywhere {
            detail.push("It can read and change everything on every website you open in the Browser.".to_owned());
        } else if !self.hosts.is_empty() {
            // The ones that reach many sites first, and never counted away under "and N more".
            let mut hosts: Vec<&String> = self.hosts.iter().collect();
            hosts.sort_by_key(|host| !broad(host));
            let broad_ones = hosts.iter().filter(|host| broad(host)).count();
            let shown_count = if broad_ones > HOSTS_SHOWN { broad_ones } else { HOSTS_SHOWN };
            let shown: Vec<String> = hosts.iter().take(shown_count).map(|host| one_line(host, 120)).collect();
            let more = self.hosts.len().saturating_sub(shown.len());
            let more = if more > 0 { format!(" and {more} more") } else { String::new() };
            detail.push(format!("It can read and change your data on: {}{more}.", shown.join(", ")));
        }
        if !self.permissions.is_empty() {
            let permissions: Vec<String> = self.permissions.iter().map(|permission| one_line(permission, 60)).collect();
            detail.push(format!("It asks for: {}.", permissions.join(", ")));
            // What the raw names that reach the most mean, one line each, in the order it asks for them.
            let meant: Vec<String> = self
                .permissions
                .iter()
                .filter_map(|permission| SENSITIVE.iter().find(|(name, _)| name == permission))
                .map(|(name, means)| format!("{name}: {means}"))
                .collect();
            if !meant.is_empty() {
                detail.push(meant.join("\n"));
            }
        }
        // Any site it reaches is reached signed in: its scripts on those pages, and its requests to them, carry the
        // cookies there, the ones imported from another browser too.
        if !self.hosts.is_empty() {
            detail.push("On those sites it acts as you, with the sign-ins you imported from another browser too.".into());
        }
        if detail.is_empty() {
            detail.push("It asks for no permissions.".into());
        }
        if let Some((_, _, says)) = self.offered() {
            detail.push(says.to_owned());
        }
        if self.compat {
            detail.push(COMPAT_ADDED.into());
        }
        (format!("Add the extension \"{}\" to the Browser?", one_line(&self.name, 60)), detail.join("\n\n"))
    }
}

/// What the dialog says of an extension Wings put its compatibility script in front of (`COMPAT`).
const COMPAT_ADDED: &str = "Wings adds a compatibility file so it runs in WebKit.";

/// What Wings runs first in an extension's own pages (`mac.rs`), and in its background worker from a file Wings adds to
/// its folder as it is added (`extensions::prepare`).
pub const COMPAT: &str = include_str!("compat.js");

/// The most host patterns the dialog names; the rest are counted.
const HOSTS_SHOWN: usize = 8;

/// The permissions whose names don't say what they reach, and what they do, as the dialog says it.
const SENSITIVE: [(&str, &str); 9] = [
    ("clipboardRead", "it can read what you copy"),
    ("webRequest", "it sees the requests the pages you open make"),
    ("tabs", "it sees the address and title of every page you open"),
    ("nativeMessaging", "it asks to talk to apps on this Mac, which Wings never allows"),
    ("scripting", "it can run its code in the pages it reaches"),
    ("cookies", "it can read and change the cookies of the sites it reaches, sign-ins included"),
    ("history", "it can read and delete the pages you visited"),
    ("downloads", "it can download files and see your downloads"),
    ("privacy", "it can change the Browser's privacy settings for every site, such as password saving, autofill and third-party cookies"),
];

/// `text` as one line of printable characters, at most `most` of them.
fn one_line(text: &str, most: usize) -> String {
    let line: String = text.chars().map(|c| if c.is_control() || c == '\u{2028}' || c == '\u{2029}' { ' ' } else { c }).collect();
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line,
    }
}

/// Whether a match pattern reaches more than one site: any wildcard in its host, like `*.example.com`.
fn broad(pattern: &str) -> bool {
    every_website(pattern) || pattern.split_once("://").map_or(pattern, |(_, rest)| rest).split('/').next().unwrap_or_default().contains('*')
}

/// Whether a match pattern reaches every website: `<all_urls>`, or a host of `*` whatever the scheme and path.
fn every_website(pattern: &str) -> bool {
    if pattern == "<all_urls>" {
        return true;
    }
    let host = pattern.split_once("://").map_or(pattern, |(_, rest)| rest).split('/').next().unwrap_or_default();
    host == "*" || host.starts_with("*:")
}

/// Whether a web view may go to `url`: the page itself only to an address a `WebView` may load (`web_address`), and a
/// frame in it also to a picture or a document the page made itself (`data:`, `blob:`), or to a page of an extension
/// (`webkit-extension:` in WebKit, `chrome-extension:` in Chromium), which the engine loads only when the extension
/// lists it for pages to load: Bitwarden's menu by a password field is one. A link to `file:`, `javascript:` or another app's scheme is dropped, so a page can neither read
/// this Mac's files nor open other apps.
pub fn may_navigate(url: &str, main_frame: bool) -> bool {
    if crate::page::tree::web_address(url).is_some() {
        return true;
    }
    let scheme = url.split_once(':').map(|(scheme, _)| scheme.to_ascii_lowercase());
    !main_frame && matches!(scheme.as_deref(), Some("about" | "data" | "blob" | "webkit-extension" | "chrome-extension"))
}

/// Whether the address a view's document was committed at is none: a window a page opened that has shown no page of its
/// own.
pub fn blank_address(committed: &str) -> bool {
    committed.is_empty() || committed == "about:blank"
}

/// What a view does with a link or a script's click that goes to `url` (`<a href download>`, `asks_download`) in the page itself
/// (`main_frame`), where `hears` says its page hears downloads: a file the page made itself (`blob:`, `data:`) is
/// downloaded though the page may not go to it, as it may go to a web address, since a download shows it nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Go,
    Download,
    Drop,
}

pub fn link(url: &str, main_frame: bool, hears: bool, asks_download: bool) -> Link {
    let made_by_the_page = matches!(url.split_once(':').map(|(scheme, _)| scheme.to_ascii_lowercase()).as_deref(), Some("data" | "blob"));
    match (may_navigate(url, main_frame), hears && asks_download) {
        (true, true) => Link::Download,
        (false, true) if made_by_the_page => Link::Download,
        (true, false) => Link::Go,
        (false, _) => Link::Drop,
    }
}

/// Why cookies can't go into a kept store on this Mac, if they can't: only a store of the plugin's own may keep them, and
/// WebKit has those from macOS 14 (`WKWebsiteDataStore(forIdentifier:)`). Before that the only kept store is the app's
/// default one, which any web view in Wings could read, so an import or a kept cookie never goes there.
pub fn keeps_refusal(keep_data: bool, per_plugin_stores: bool) -> Option<&'static str> {
    (keep_data && !per_plugin_stores).then_some(
        "Keeping cookies for one plugin alone needs macOS 14 or newer. Turn off Keep cookies to import them for this run of Wings only.",
    )
}

/// The layer of the window the places of the pages' web views are kept in (`ui::slots`).
pub const LAYER: &str = "page-webviews";

/// The folder of a plugin's web folder that holds its partitions, one folder each.
pub const PARTITIONS: &str = "partitions";

/// The names of the partitions `profile` has folders for, which are the ones to forget when its plugin is removed.
pub fn partitions(profile: &Profile) -> Vec<String> {
    let Ok(read) = std::fs::read_dir(profile.base_dir().join(PARTITIONS)) else { return Vec::new() };
    read.flatten().filter(|entry| entry.path().is_dir()).filter_map(|entry| entry.file_name().into_string().ok()).collect()
}

/// `profile`'s plugin's own profile and each of its partitions, also one no page asks for any more (a removed account's).
pub fn every(profile: &Profile) -> Vec<Profile> {
    std::iter::once(String::new()).chain(partitions(profile)).map(|partition| profile.with_partition(&partition)).collect()
}

/// What a plugin's web pages are kept under: its id and install scope, so one removed and added again starts with no
/// cookies, and the folder its extensions are kept in.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Profile {
    pub plugin: String,
    pub scope: String,
    /// The plugin's web folder: its extensions, apart from its storage.
    pub dir: std::path::PathBuf,
    /// A named store of the plugin's of its own, apart from the plugin's one (`WebView`'s `partition`): empty is that one.
    pub partition: String,
}

impl Profile {
    /// The profile of the plugin `plugin` installed as `scope`, whose storage is kept under `storage_root`.
    pub fn of(plugin: &str, scope: &str, storage_root: &std::path::Path) -> Self {
        // A renamed plugin goes on under the id it had, whose name its folder, WebKit's store (`uuid`) and Chromium's
        // folders carry and can't be renamed, so its sign-ins survive the rename (`wings_plugins::store::renamed_from`).
        let plugin = wings_plugins::store::renamed_from(plugin).unwrap_or(plugin);
        let base = storage_root.parent().unwrap_or(storage_root);
        Self { plugin: plugin.into(), scope: scope.into(), dir: base.join("plugin-web").join(format!("{plugin}.{scope}")), partition: String::new() }
    }

    /// The profile of the partition `partition` of this plugin's store, whose cookies and site data are its own, so a
    /// plugin can keep two accounts of a site signed in at once. Empty is this profile again. Its folder is under the
    /// plugin's web folder (`PARTITIONS`), so removing the plugin removes it.
    pub fn with_partition(&self, partition: &str) -> Self {
        let base = self.base_dir();
        let dir = if partition.is_empty() { base.clone() } else { base.join(PARTITIONS).join(partition) };
        Self { plugin: self.plugin.clone(), scope: self.scope.clone(), dir, partition: partition.into() }
    }

    /// The plugin's own web folder, whichever partition this is.
    pub fn base_dir(&self) -> std::path::PathBuf {
        if self.partition.is_empty() {
            return self.dir.clone();
        }
        self.dir.parent().and_then(std::path::Path::parent).map(std::path::Path::to_path_buf).unwrap_or_else(|| self.dir.clone())
    }

    /// The identifier of the profile's kept store: the same for the same plugin and scope in every run, as WebKit asks
    /// a UUID of a store it finds again (`WKWebsiteDataStore(forIdentifier:)`).
    pub fn uuid(&self) -> [u8; 16] {
        use sha2::{Digest, Sha256};
        // A partition adds to the input, and none leaves it as it was, so the stores made before partitions keep their ids.
        let mut input = format!("wings-web\0{}\0{}", self.plugin, self.scope);
        if !self.partition.is_empty() {
            input.push_str(&format!("\0{}", self.partition));
        }
        let digest = Sha256::digest(input);
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&digest[..16]);
        // A version 8 (custom) UUID of RFC 9562, so it is a valid one.
        bytes[6] = (bytes[6] & 0x0f) | 0x80;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        bytes
    }
    /// `uuid` as text, `8-4-4-4-12` hex digits: `NSUUID` is made from this, as its byte constructor's argument type
    /// differs between Foundation's classes and a debug build refuses the call.
    pub fn uuid_text(&self) -> String {
        let hex: String = self.uuid().iter().map(|byte| format!("{byte:02x}")).collect();
        format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_keeps_its_store_through_runs_and_another_scope_gets_its_own() {
        let profile = |scope: &str| Profile::of("browser", scope, std::path::Path::new("/data/plugin-storage"));
        assert_eq!(profile("a").uuid(), profile("a").uuid());
        assert_ne!(profile("a").uuid(), profile("b").uuid());
        let uuid = profile("a").uuid();
        assert_eq!((uuid[6] >> 4, uuid[8] >> 6), (8, 0b10), "a version 8 UUID");
        assert_eq!(profile("a").dir, std::path::Path::new("/data/plugin-web/browser.a"));
    }

    #[test]
    fn a_renamed_plugin_keeps_the_web_store_it_had_under_its_old_id() {
        let storage = std::path::Path::new("/data/plugin-storage");
        let (new, old) = (Profile::of("chat", "s", storage), Profile::of("claude-chat", "s", storage));
        assert_eq!(new, old);
        assert_eq!(new.dir, std::path::Path::new("/data/plugin-web/claude-chat.s"));
        assert_ne!(Profile::of("chat", "t", storage).uuid(), new.uuid());
    }

    #[test]
    fn a_partition_has_a_store_of_its_own_and_none_is_the_plugins_one() {
        let base = Profile::of("demo", "s", std::path::Path::new("/data/plugin-storage"));
        let (a, b) = (base.with_partition("a"), base.with_partition("b"));
        assert_eq!(a.dir, std::path::Path::new("/data/plugin-web/demo.s/partitions/a"));
        assert_ne!((a.dir.clone(), a.uuid()), (b.dir.clone(), b.uuid()));
        assert_ne!(a.uuid(), base.uuid());
        // None is today's profile, with the id WebKit's stores made before partitions have.
        let none = base.with_partition("");
        assert_eq!((&none, none.uuid()), (&base, base.uuid()));
        use sha2::{Digest, Sha256};
        assert_eq!(base.uuid()[..6], Sha256::digest("wings-web\0demo\0s")[..6], "the digest input of a plugin's one store is as it was");
        // A partition of a partition is of the plugin, and its folder is found from either.
        assert_eq!(a.with_partition("b"), b);
        assert_eq!(a.base_dir(), base.dir);
    }

    #[cfg(all(feature = "ui", target_os = "macos"))]
    #[test]
    fn chromium_keeps_each_partition_in_a_folder_of_its_own() {
        let base = Profile::of("demo", "s", std::path::Path::new("/data/plugin-storage"));
        let name = |partition: &str| chromium::runtime::dir_name(&base.with_partition(partition));
        assert_eq!((name("").as_str(), name("a").as_str(), name("b").as_str()), ("demo.s", "demo.s~a", "demo.s~b"));
    }

    /// Opening a Browser tab in a debug build quit the app: `NSUUID::from_bytes` failed objc2's argument type check.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_profiles_uuid_makes_an_nsuuid_of_the_same_bytes() {
        let profile = Profile::of("browser", "a", std::path::Path::new("/data/plugin-storage"));
        let made = objc2_foundation::NSUUID::from_string(&objc2_foundation::NSString::from_str(&profile.uuid_text())).expect("a valid UUID");
        assert_eq!(made.UUIDString().to_string().to_lowercase(), profile.uuid_text());
    }

    #[test]
    fn the_dialog_before_an_extension_says_when_it_reaches_every_website() {
        let ask = |hosts: &[&str], permissions: &[&str]| Ask {
            name: "Blocker".into(),
            hosts: hosts.iter().map(|host| host.to_string()).collect(),
            permissions: permissions.iter().map(|permission| permission.to_string()).collect(),
            compat: false,
            optional: vec![],
        };
        let (question, detail) = ask(&["<all_urls>"], &["storage", "tabs"]).words();
        assert_eq!(question, "Add the extension \"Blocker\" to the Browser?");
        assert!(detail.contains("every website") && detail.contains("storage, tabs"), "{detail}");
        let (_, some) = ask(&["https://github.com/*"], &[]).words();
        assert_eq!(some.split("\n\n").next(), Some("It can read and change your data on: https://github.com/*."));
        for everywhere in ["*://*/*", "http://*/x", "https://*:8080/*", "ws://*/", "<all_urls>"] {
            assert!(ask(&[everywhere], &[]).words().1.contains("every website"), "{everywhere}");
        }
        // Wildcard hosts come first and are never hidden in the count.
        let many: Vec<String> = (0..12).map(|at| format!("https://site{at}.com/*")).chain(["*://*.bank.example/*".to_owned(), "https://*.mail.example/*".to_owned()]).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let (_, listed) = ask(&many, &[]).words();
        assert!(listed.starts_with("It can read and change your data on: *://*.bank.example/*, https://*.mail.example/*,"), "{listed}");
        assert!(listed.split("\n\n").next().unwrap().ends_with("and 6 more."), "{listed}");
        // A name can't write lines of its own into the dialog.
        let spoof = Ask { name: "Helper\"\n\nIt asks for no permissions.\u{2028}x".repeat(5), hosts: vec!["<all_urls>".into()], permissions: vec![], compat: false, optional: vec![] };
        let (question, detail) = spoof.words();
        assert!(!question.contains('\n') && !question.contains('\u{2028}') && question.chars().count() <= 100, "{question}");
        assert!(detail.starts_with("It can read and change everything on every website"));
        assert_eq!(ask(&[], &[]).words().1, "It asks for no permissions.");
        assert!(ask(&["https://github.com/*"], &["cookies"]).words().1.contains("sign-ins you imported"));
        assert!(!ask(&[], &["cookies"]).words().1.contains("sign-ins you imported"));
    }

    /// Any site it reaches is reached with the imported sign-ins, cookies permission or not: its content scripts and its
    /// requests carry them.
    #[test]
    fn the_dialog_says_the_imported_sign_ins_reach_any_site_it_reaches() {
        let ask = |hosts: &[&str], permissions: &[&str]| Ask {
            name: "Blocker".into(),
            hosts: hosts.iter().map(|host| host.to_string()).collect(),
            permissions: permissions.iter().map(|permission| permission.to_string()).collect(),
            compat: false,
            optional: vec![],
        };
        for hosts in [&["https://github.com/*"][..], &["<all_urls>"], &["*://*.bank.example/*"]] {
            let (_, detail) = ask(hosts, &["storage"]).words();
            assert!(detail.contains("with the sign-ins you imported"), "{hosts:?}: {detail}");
        }
        assert!(!ask(&[], &["storage"]).words().1.contains("sign-ins"));
    }

    /// Only an extension Wings put its compatibility script in front of says so, on a line of its own, last.
    #[test]
    fn the_dialog_says_when_wings_adds_its_compatibility_file() {
        let ask = |compat| Ask { name: "Bitwarden".into(), hosts: vec!["https://*/*".into()], permissions: vec!["storage".into()], compat, optional: vec![] };
        assert!(ask(true).words().1.ends_with("\n\nWings adds a compatibility file so it runs in WebKit."), "{}", ask(true).words().1);
        assert!(!ask(false).words().1.contains("compatibility"));
    }

    /// The raw names that reach the most each say what they do, on a line of their own.
    #[test]
    fn the_dialog_says_what_sensitive_permissions_do() {
        let ask = Ask { name: "Helper".into(), hosts: vec![], permissions: ["storage", "tabs", "nativeMessaging", "clipboardRead"].map(String::from).to_vec(), compat: false, optional: vec![] };
        let (_, detail) = ask.words();
        assert_eq!(
            detail,
            "It asks for: storage, tabs, nativeMessaging, clipboardRead.\n\n\
             tabs: it sees the address and title of every page you open\n\
             nativeMessaging: it asks to talk to apps on this Mac, which Wings never allows\n\
             clipboardRead: it can read what you copy"
        );
        for (name, _) in SENSITIVE {
            let one = Ask { name: "x".into(), hosts: vec![], permissions: vec![name.into()], compat: false, optional: vec![] };
            assert!(one.words().1.contains(&format!("\n\n{name}: ")), "{name}");
        }
    }

    /// An extension that may ask to change the privacy settings later, as Bitwarden does to become the default password
    /// manager, is offered them on a button of their own, which the dialog explains; one that asks for them from the
    /// start lists them with what they do, and nothing else optional is offered.
    #[test]
    fn the_dialog_offers_the_privacy_settings_on_a_button_of_their_own() {
        let ask = |permissions: &[&str], optional: &[&str]| Ask {
            name: "Bitwarden".into(),
            hosts: vec![],
            permissions: permissions.iter().map(|name| name.to_string()).collect(),
            compat: false,
            optional: optional.iter().map(|name| name.to_string()).collect(),
        };
        let bitwarden = ask(&["storage"], &["nativeMessaging", "privacy"]);
        assert_eq!(bitwarden.opt_in(), Some(("privacy", "Add with privacy settings")));
        assert!(bitwarden.words().1.ends_with("Only \"Add with privacy settings\" allows it."), "{}", bitwarden.words().1);
        assert_eq!(ask(&["storage"], &["nativeMessaging", "proxy"]).opt_in(), None);
        let from_the_start = ask(&["privacy"], &["privacy"]);
        assert_eq!(from_the_start.opt_in(), None);
        assert!(from_the_start.words().1.contains("privacy: it can change the Browser's privacy settings for every site"));
        assert!(!from_the_start.words().1.contains("Only \"Add with"));
    }

    /// Only names the dialog offers count as allowed with it, whatever the answer says.
    #[test]
    fn only_an_offered_optional_permission_is_allowed_with_the_extension() {
        assert_eq!(also_allowed(&Ok(r#"{"allowed":true,"also":["privacy"]}"#.into())), ["privacy"]);
        assert!(also_allowed(&Ok(r#"{"allowed":true,"also":["nativeMessaging","debugger"]}"#.into())).is_empty());
        assert!(also_allowed(&Ok(r#"{"allowed":true}"#.into())).is_empty());
        assert!(also_allowed(&Err(NOT_ALLOWED.into())).is_empty());
    }

    #[test]
    fn an_extension_counts_as_allowed_only_on_the_dialogs_add() {
        assert_eq!(allowed(&Ok(r#"{"allowed":true,"error":null}"#.into())), Some(None));
        assert_eq!(allowed(&Ok(r#"{"allowed":true,"error":"bad manifest"}"#.into())), Some(Some("bad manifest".into())));
        for other in [Ok("null".into()), Ok(r#"{"allowed":"yes"}"#.into()), Err(NOT_ALLOWED.into()), Err("The Wings window is closed or busy".into())] {
            assert_eq!(allowed(&other), None, "{other:?}");
        }
    }

    #[test]
    fn every_command_that_reads_or_acts_on_a_page_needs_scripts_and_a_page_without_imported_cookies() {
        use crate::page::tree::WebGo;
        let moves = [WebGo::Load("https://a.com/".into()), WebGo::Back, WebGo::Forward, WebGo::Reload { ignore_cache: false }, WebGo::Reload { ignore_cache: true }, WebGo::Stop];
        let reads = [
            WebGo::Eval { script: "1".into(), page: false },
            WebGo::Eval { script: "1".into(), page: true },
            WebGo::Snapshot(Default::default()),
            WebGo::Snapshot(crate::page::tree::WebShot { full_page: true, path: Some("/tmp/x/a.png".into()), ..Default::default() }),
            WebGo::Pdf(crate::page::tree::WebPdf { path: None, landscape: false, background: false, scale: 1.0, page_ranges: None }),
            WebGo::Memory(crate::page::tree::WebMemory::Take { path: None }),
            WebGo::Logs,
            WebGo::Dialog { accept: true, text: None },
            WebGo::Network(Default::default()),
        ];
        for go in &moves {
            assert_eq!(gate(go, false, true, false), Ok(()), "{go:?} moves about");
        }
        for go in &reads {
            assert_eq!(gate(go, false, false, true), Err(NO_SCRIPTS), "{go:?}");
            assert_eq!(gate(go, true, true, true), Err(IMPORTED), "{go:?}");
            assert_eq!(gate(go, true, false, false), Err(LOADING), "{go:?} while another page is on its way");
            assert_eq!(gate(go, true, false, true), Ok(()), "{go:?}");
        }
        for go in moves.iter().chain(&reads) {
            assert!(!needs_click(go), "{go:?}");
        }
    }

    /// Files, a compared picture and starting a recording act on the page as a script does; asking about a recording or
    /// ending it needs only the plugin's scripts, so it works through a page that is loading or signed in with imports.
    #[test]
    fn upload_diff_and_recording_are_gated_as_scripts_and_the_rest_of_a_recording_only_by_them() {
        use crate::page::tree::{WebGo, WebRecord};
        let acts = [
            WebGo::Upload { reference: Some("e1".into()), selector: None, files: vec![] },
            WebGo::ScreenshotDiff { baseline: "/tmp/a.png".into(), threshold: 0.1, clip: None, current: None, diff: None },
            WebGo::Record(WebRecord::Start { path: "/tmp/a.mp4".into(), fps: 30, max_ms: 1000 }),
            WebGo::Input(vec![crate::page::tree::WebInput::Text("a".into())]),
            WebGo::Emulate(serde_json::json!({ "colorScheme": "dark" }).as_object().unwrap().clone()),
            WebGo::Mock(Some(vec![Default::default()])),
            WebGo::Logpoints(Some(vec![Default::default()])),
            WebGo::Styles { reference: "e1".into(), properties: vec![] },
        ];
        for go in &acts {
            assert_eq!(gate(go, false, false, true), Err(NO_SCRIPTS), "{go:?}");
            assert_eq!(gate(go, true, true, true), Err(IMPORTED), "{go:?}");
            assert_eq!(gate(go, true, false, false), Err(LOADING), "{go:?}");
            assert_eq!(gate(go, true, false, true), Ok(()), "{go:?}");
            assert!(!needs_click(go));
        }
        for record in [WebRecord::Status, WebRecord::Stop, WebRecord::Cancel] {
            let go = WebGo::Record(record);
            assert_eq!(gate(&go, false, false, true), Err(NO_SCRIPTS), "{go:?}");
            assert_eq!(gate(&go, true, true, false), Ok(()), "{go:?}");
        }
    }

    /// A page that was loading kept an agent's fake responses on, and the person was asked for nothing: what comes off does so
    /// on any page, and what is read of files already saved needs none.
    #[test]
    fn what_an_agent_has_on_a_tab_comes_off_on_any_page_and_saved_snapshots_are_read_on_any() {
        use crate::page::tree::{WebGo, WebMemory};
        let gos = [
            WebGo::Mock(None),
            WebGo::Mock(Some(vec![])),
            WebGo::Logpoints(None),
            WebGo::Logpoints(Some(vec![])),
            WebGo::Memory(WebMemory::Compare { before: "a".into(), after: "b".into() }),
            WebGo::Memory(WebMemory::Retainers { path: "a".into(), name: "Row".into(), limit: 3 }),
        ];
        for go in gos {
            assert_eq!(gate(&go, false, false, true), Err(NO_SCRIPTS), "{go:?}");
            assert_eq!(gate(&go, true, true, false), Ok(()), "{go:?}");
            assert!(!needs_click(&go));
        }
    }

    /// The person's choices about a page read nothing of it for the plugin, so they go on any page, but a certificate
    /// choice and the inspector only right after a click of theirs.
    #[test]
    fn a_certificate_choice_find_zoom_and_inspect_go_on_any_page_and_the_choice_and_the_inspector_need_a_click() {
        use crate::page::tree::{WebGo, WebZoom};
        let gos = [
            (WebGo::Certificate { proceed: true }, true),
            (WebGo::Certificate { proceed: false }, true),
            (WebGo::Inspect, true),
            (WebGo::Find { text: "a".into(), forward: true, again: false }, false),
            (WebGo::StopFind, false),
            (WebGo::Zoom(WebZoom::In), false),
        ];
        for (go, click) in gos {
            assert_eq!(gate(&go, false, true, false), Ok(()), "{go:?}");
            assert_eq!(needs_click(&go), click, "{go:?}");
        }
    }

    /// An extension's button reads nothing of the page for the plugin, so it opens on any page, a signed-in one too, but
    /// only on a click of yours.
    #[test]
    fn an_extensions_button_needs_a_click_and_reads_nothing_of_the_page() {
        use crate::page::tree::WebGo;
        let button = WebGo::Extension("e1".into());
        assert!(needs_click(&button));
        assert_eq!(gate(&button, false, true, false), Ok(()));
    }

    /// A downloaded file is shown in Finder or opened only on your click, on any page; a download under way stops without one.
    #[test]
    fn a_download_opens_or_shows_only_on_your_click_and_stops_without_one() {
        use crate::page::tree::{WebDownload, WebGo};
        for act in [WebDownload::Reveal, WebDownload::Open, WebDownload::Cancel] {
            let go = WebGo::Download { id: 1, act };
            assert_eq!(gate(&go, false, true, false), Ok(()), "{act:?} reads nothing of the page");
            assert_eq!(needs_click(&go), act != WebDownload::Cancel, "{act:?}");
        }
    }

    /// A script's `<a download href="blob:...">` click, which is how a page built in JavaScript (a zip of a project) hands
    /// over its file, was dropped as a page going to an address it may not: WebKit then downloaded nothing.
    /// `window.open(zipUrl)` left a tab loading for good: a window that never committed a page of its own is blank, and
    /// closes when its download is over; one that showed a page stays.
    #[test]
    fn a_window_that_showed_no_page_is_blank() {
        assert!(blank_address("") && blank_address("about:blank"));
        assert!(!blank_address("https://a.com/report"));
    }

    #[test]
    fn a_link_to_a_file_the_page_made_is_downloaded_not_dropped() {
        for url in ["blob:https://claude.ai/3b1c", "data:application/zip;base64,UEsFBgAAAAAA", "https://a.com/x.zip"] {
            assert_eq!(link(url, true, true, true), Link::Download, "{url}");
        }
        assert_eq!(link("blob:https://claude.ai/3b1c", true, true, false), Link::Drop, "a plain click on it is still no page to go to");
        assert_eq!(link("blob:https://claude.ai/3b1c", true, false, true), Link::Drop, "a page that hears no downloads gets none");
        assert_eq!(link("https://a.com/x.zip", true, false, true), Link::Go);
        assert_eq!(link("file:///etc/passwd", true, true, true), Link::Drop, "never a file of this Mac, as a download either");
        assert_eq!(link("slack://open", false, true, true), Link::Drop);
    }

    #[test]
    fn a_page_goes_only_to_web_addresses_and_its_frames_also_to_what_it_made() {
        for url in ["https://example.com/", "http://localhost:3000/", "about:blank"] {
            assert!(may_navigate(url, true), "{url}");
        }
        for url in ["file:///etc/passwd", "javascript:alert(1)", "slack://open", "x-apple.systempreferences:", "data:text/html,hi", "about:srcdoc"] {
            assert!(!may_navigate(url, true), "{url} as the page");
        }
        assert!(may_navigate("data:text/html,hi", false) && may_navigate("blob:https://a.com/1", false) && may_navigate("about:srcdoc", false));
        assert!(!may_navigate("file:///etc/passwd", false) && !may_navigate("slack://open", false));
        // An extension's page in a frame, as Bitwarden's menu by a password field is, but never as the page.
        let menu = "webkit-extension://0cc71a78-376b-4518-bfa8-2713243fd8e7/overlay/menu-button.html";
        assert!(may_navigate(menu, false) && !may_navigate(menu, true));
        // And Chromium's.
        let menu = "chrome-extension://nngceckbapebfimnlniiiahkandclblb/overlay/menu-button.html";
        assert!(may_navigate(menu, false) && !may_navigate(menu, true));
    }

    #[test]
    fn a_site_signed_in_with_imported_cookies_is_known_by_its_domain() {
        let dir = tempfile::tempdir().unwrap();
        let profile = Profile::of("browser", "s", &dir.path().join("plugin-storage"));
        assert!(!holds_imported(&profile.dir, "https://github.com/"));
        note_imported(&profile.dir, [".github.com".to_owned(), "Example.org".to_owned()]).unwrap();
        for url in ["https://github.com/", "https://gist.github.com/x", "http://user@example.org:8080/a"] {
            assert!(holds_imported(&profile.dir, url), "{url}");
        }
        for url in ["https://notgithub.com/", "https://github.com.evil.dev/", "about:blank"] {
            assert!(!holds_imported(&profile.dir, url), "{url}");
        }
        // A frame with no host of its own may be on any site.
        assert!(holds_imported_host(&profile.dir, "") && holds_imported_host(&profile.dir, "GIST.github.com"));
        assert!(!holds_imported_host(&profile.dir, "example.com"));
        // A trailing dot is the same site.
        assert!(holds_imported(&profile.dir, "https://github.com./x") && holds_imported_host(&profile.dir, "Example.org."));
        // A list it can't read names every site, and no import goes in past it.
        std::fs::write(profile.dir.join("imported-sites.json"), b"{not json").unwrap();
        IMPORTS.lock().unwrap().remove(&profile.dir);
        assert!(holds_imported(&profile.dir, "https://anything.example/"));
        assert!(note_imported(&profile.dir, ["a.com".to_owned()]).is_err());
    }

    /// An agent was refused a public GitHub page, as GitHub's cookies had been imported, and nothing could let it in.
    #[test]
    fn a_site_the_person_lets_agents_use_is_theirs_with_the_sites_under_it_and_no_other_is() {
        let dir = tempfile::tempdir().unwrap();
        let profile = Profile::of("browser", "s", &dir.path().join("plugin-storage"));
        let names = [".github.com", "docs.github.com", "google.com", "mail.google.com"];
        note_imported(&profile.dir, names.map(str::to_owned)).unwrap();
        let blocked = |url: &str| holds_imported(&profile.dir, url);
        assert!(blocked("https://github.com/a/b") && blocked("https://google.com/"));
        let off = |site: &str| (site.to_owned(), false);
        assert_eq!(agent_sites(&profile.dir).unwrap(), [off("github.com"), off("google.com")]);

        sites::set(&profile.dir, "GitHub.com.", true).unwrap();
        for url in ["https://github.com/a/b", "https://gist.github.com/x", "https://docs.github.com/"] {
            assert!(!blocked(url), "{url}");
        }
        for url in ["https://google.com/", "https://mail.google.com/", "https://github.com.google.com/"] {
            assert!(blocked(url), "{url}");
        }
        // A frame with no host of its own may still be on any site.
        assert!(holds_imported_host(&profile.dir, ""));
        // Only the site asked for, not the one above it.
        sites::set(&profile.dir, "mail.google.com", true).unwrap();
        assert!(!blocked("https://mail.google.com/u/0") && blocked("https://google.com/"));
        let on = |site: &str| (site.to_owned(), true);
        assert_eq!(agent_sites(&profile.dir).unwrap(), [on("github.com"), off("google.com"), on("mail.google.com")]);
        // A sign-in with it opens no other site: where it lands counts as imported, and is asked about on its own.
        assert!(carries_imported(&profile.dir, "https://github.com/login/oauth", "https://app.example/"));
        assert!(carries_imported(&profile.dir, "https://app.example/", "https://github.com/login/oauth"));
        assert!(carries_imported(&profile.dir, "https://google.com/oauth", "https://app.example/"));

        let other = Profile::of("other", "s", &dir.path().join("plugin-storage"));
        note_imported(&other.dir, [".github.com".to_owned()]).unwrap();
        assert!(holds_imported(&other.dir, "https://github.com/"), "another plugin's profile has its own list");
        for bad in ["", ".", "[::1]", "a b.com", "a.com/x"] {
            assert!(sites::set(&profile.dir, bad, true).is_err(), "{bad:?}");
        }
        sites::set(&profile.dir, "github.com", false).unwrap();
        assert!(blocked("https://github.com/a/b"));
        // Kept for the next run, in Wings' own data and not in the plugin's web folder.
        let kept = std::fs::read_to_string(dir.path().join("web-agent-sites.json")).unwrap();
        assert_eq!(serde_json::from_str::<serde_json::Value>(&kept).unwrap(), serde_json::json!({ "browser.s": ["mail.google.com"] }));
        // A list of imports that can't be read keeps agents out of all but what the person let them use.
        std::fs::write(profile.dir.join("imported-sites.json"), b"{not json").unwrap();
        IMPORTS.lock().unwrap().remove(&profile.dir);
        assert!(blocked("https://example.com/") && !blocked("https://mail.google.com/") && agent_sites(&profile.dir).is_err());
    }

    #[test]
    fn a_sign_in_that_passes_through_an_imported_site_taints_where_it_lands() {
        let dir = tempfile::tempdir().unwrap();
        let profile = Profile::of("browser", "s", &dir.path().join("plugin-storage"));
        note_imported(&profile.dir, ["github.com".to_owned()]).unwrap();
        // From a plain site to GitHub's sign-in, and from there back: both carry it.
        assert!(carries_imported(&profile.dir, "https://app.example/", "https://github.com/login/oauth"));
        assert!(carries_imported(&profile.dir, "https://github.com/login/oauth", "https://app.example/callback?code=1"));
        assert!(!carries_imported(&profile.dir, "https://app.example/", "https://app.example/next"));
        // Where it landed counts from then on.
        note_imported(&profile.dir, ["app.example".to_owned()]).unwrap();
        assert!(holds_imported(&profile.dir, "https://app.example/inbox"));
    }

    #[test]
    fn a_page_moving_within_itself_keeps_its_origin() {
        assert_eq!(origin("https://App.example.com:8443/a?b#c"), Some("https://app.example.com:8443".into()));
        assert_eq!(origin("https://app.example.com/inbox"), origin("https://app.example.com/inbox/42"));
        assert_ne!(origin("https://app.example.com/"), origin("https://evil.example/"));
        assert_eq!(origin("about:blank"), None);
    }

    #[test]
    fn cookies_are_kept_only_in_a_store_of_the_plugins_own() {
        assert!(keeps_refusal(true, false).is_some_and(|why| why.contains("macOS 14")));
        assert_eq!(keeps_refusal(false, false), None, "a store kept only while Wings runs is the plugin's own");
        assert_eq!(keeps_refusal(true, true), None);
    }
}
