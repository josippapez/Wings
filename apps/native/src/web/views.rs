//! Which web views the pages hold, and where each shows in the window's last draw.

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui::{App, Bounds, EntityId, IntoElement, Pixels, SharedString, Styled, Window, WindowId, canvas};
use serde::Serialize;

use super::{LAYER, Profile};
use crate::{
    page::tree::{WebCommand, WebGo},
    ui::slots,
};

/// What a page says of one of its web views, from its `WebView` node.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub name: SharedString,
    pub url: Option<String>,
    pub keep_data: bool,
    /// The named store of the plugin's it keeps its cookies in (`Profile::with_partition`); empty is the plugin's one.
    pub partition: String,
    pub commands: Vec<WebCommand>,
    /// The page draws no place for it (a tab in the background), yet its view is made and keeps its commands and tellings.
    pub hidden: bool,
    /// With `hidden`: the engine keeps it rendering, so its screenshots and scripts work.
    pub live: bool,
    /// The view the engine made for a window another view of the page opened, which this one takes (`popup`).
    pub popup: Option<u64>,
    /// Its node hears the windows its page opens (`onPopup`) and its downloads (`onDownload`): without, a link to a new
    /// window loads in it and nothing downloads.
    pub popups: bool,
    pub downloads: bool,
}

/// Where a web view is, which its page hears with `onState`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub url: String,
    pub title: String,
    pub loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    /// Why the last page didn't load, until another starts.
    pub error: Option<String>,
    /// The `alert`, `confirm` or `prompt` the page waits on, which a `dialog` command answers.
    pub dialog: Option<Dialog>,
    /// The page is on a site signed in with imported cookies: its plugin shows its address, and tells no agent more than
    /// its origin.
    pub imported: bool,
    /// The buttons of the extensions that are on and have one, for the page's toolbar.
    pub extensions: Vec<Extension>,
    /// The engine that draws it: `chromium` or `webkit`, which differ in what Inspect does.
    pub engine: &'static str,
    /// The site's certificate isn't valid and the person hasn't chosen: the page's notice offers Go back and Proceed, and a
    /// `certificate` command carries the choice out.
    pub certificate: Option<Certificate>,
    /// A server asks for a name and a password in Wings' own sheet. Only that it waits and for which site: what is typed
    /// goes to the engine and nowhere else.
    pub auth: Option<Auth>,
    /// What the page's search found, while the find bar is open.
    pub find: Option<Found>,
    /// The page's zoom in percent, for this view only.
    pub zoom: u32,
}

/// A certificate the engine refused, for the person to choose about.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Certificate {
    /// `host:port` as the person reads it.
    pub site: String,
    pub reason: String,
}

/// The site a password sheet is open for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Auth {
    pub site: String,
}

/// What a find bar shows: how many matches and which is current (`matches` is none where the engine can't count), and
/// whether the text was found at all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub matches: Option<u32>,
    pub current: u32,
    pub found: bool,
}

/// An extension's button for a page (`WKWebExtensionAction`): what its plugin draws in its toolbar, and the `id` its
/// `extension` command clicks.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Extension {
    pub id: String,
    pub name: String,
    /// What the button says on hover, which the extension may set for each page.
    pub label: String,
    /// The id of its icon among the plugin's images.
    pub icon: Option<String>,
    /// A few characters over the icon, a count most often; empty for none.
    pub badge: String,
    pub enabled: bool,
}

/// The most characters of a button's name or label, and of its badge, which an extension sets: a toolbar shows a few.
const LABEL_MOST: usize = 100;
const BADGE_MOST: usize = 8;

/// The buttons a page's plugin gets, in a steady order (by name), each name and label one line cut short. On a page signed
/// in with imported cookies (`imported`) none has a badge, which an extension works out from the page, and the caller
/// reads each extension's default button rather than the page's own: no plugin learns what an extension saw there.
pub fn shown(mut extensions: Vec<Extension>, imported: bool) -> Vec<Extension> {
    let line = |text: &str, most: usize| -> String {
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        line.chars().filter(|c| !c.is_control()).take(most).collect()
    };
    for extension in &mut extensions {
        extension.name = line(&extension.name, LABEL_MOST);
        extension.label = line(&extension.label, LABEL_MOST);
        extension.badge = if imported { String::new() } else { line(&extension.badge, BADGE_MOST) };
    }
    extensions.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
    extensions
}

/// A page's `alert`, `confirm` or `prompt`, and the site that shows it, which its plugin's page shows as its own.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dialog {
    pub kind: String,
    pub message: String,
    pub default_text: Option<String>,
    pub site: String,
}

/// What a web view tells its page: where it is, or what a command came to.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    State(State),
    /// What the `eval` or `snapshot` command of `token` came to: its value as JSON, or why it failed.
    Result { token: u64, result: Result<serde_json::Value, String> },
    /// The page opened a window at `url` (a link to a new one, `window.open`, a Cmd-click), to show as a tab, in the
    /// background for a Cmd-click: `popup` is the view the engine made for it, which keeps its opener, for the node that
    /// takes it (`Spec::popup`), and none for a plain new tab at `url`.
    Popup { popup: Option<u64>, url: String, background: bool },
    /// The page opened a window with no click of yours, which wasn't opened.
    Blocked { url: String },
    /// The page closed its own window (`window.close()` in one a script opened).
    Closed,
    /// How one of its downloads goes.
    Download(super::downloads::Report),
}

/// A web view's page hears what it does through this: the view's name and what it heard.
pub type Told = async_channel::Sender<(SharedString, Heard)>;

/// The most a popup tells before its page makes its tab: its last state and its downloads.
const HELD_MOST: usize = 32;

/// How one web view tells its page, from any thread (a snapshot is encoded off the main one).
#[derive(Clone)]
pub struct Tell {
    told: Told,
    /// The view's name in its page: none for a popup whose tab the page hasn't made yet, whose tellings wait in `held`.
    name: Arc<Mutex<Option<SharedString>>>,
    held: Arc<Mutex<Vec<Heard>>>,
    /// The last address it told, which the other engine opens it at when the page switches engines.
    at: Arc<Mutex<Option<String>>>,
    /// The page that holds it, and what its node hears (`Spec::popups`, `Spec::downloads`).
    page: EntityId,
    popups: Arc<AtomicBool>,
    downloads: Arc<AtomicBool>,
}

impl Tell {
    fn new(told: Told, page: EntityId, name: Option<SharedString>) -> Self {
        Self { told, name: Arc::new(Mutex::new(name)), held: Arc::default(), at: Arc::default(), page, popups: Arc::default(), downloads: Arc::default() }
    }

    pub fn tell(&self, heard: Heard) {
        if let Heard::State(state) = &heard
            && !state.url.is_empty()
        {
            *self.at.lock().unwrap() = Some(state.url.clone());
        }
        let name = self.name.lock().unwrap().clone();
        match name {
            Some(name) => drop(self.told.try_send((name, heard))),
            None => {
                let mut held = self.held.lock().unwrap();
                // Its newest state is all that matters of the ones before.
                if matches!(heard, Heard::State(_)) {
                    held.retain(|heard| !matches!(heard, Heard::State(_)));
                }
                if held.len() < HELD_MOST {
                    held.push(heard);
                }
            }
        }
    }

    /// The page that holds the view, which the keys it takes for itself are looked up by (`claimed_by`).
    pub fn page_id(&self) -> EntityId {
        self.page
    }

    /// Whether its page shows the windows it opens as tabs of their own (`onPopup`).
    pub fn popups(&self) -> bool {
        self.popups.load(Ordering::Relaxed)
    }

    /// Whether its page hears its downloads (`onDownload`): it downloads nothing otherwise.
    pub fn downloads(&self) -> bool {
        self.downloads.load(Ordering::Relaxed)
    }

    /// How a view the engine makes for a window this one opens tells the same page, once the page names it. It downloads
    /// from the start when its opener's page hears downloads: a window opened at a file (`window.open(zipUrl)`) starts its
    /// download before the page has made its tab, which would otherwise find nothing that hears it.
    pub fn for_popup(&self) -> Tell {
        let tell = Tell::new(self.told.clone(), self.page, None);
        tell.downloads.store(self.downloads(), Ordering::Relaxed);
        tell
    }

    /// Names a popup's view as its page's node does, and tells the page what it said while it had no name.
    fn named(&self, name: SharedString) {
        *self.name.lock().unwrap() = Some(name.clone());
        for heard in std::mem::take(&mut *self.held.lock().unwrap()) {
            let _ = self.told.try_send((name.clone(), heard));
        }
    }
}

/// The engine's view of one web view, or a stand-in in tests.
pub trait Native {
    /// Shows it at `frame`, the window's points from its top left, in `window`, or hides it for `None`.
    fn place(&mut self, window: &Window, frame: Option<Bounds<Pixels>>);
    /// Hides it at `frame` while it keeps rendering and takes no click, for an engine that stops drawing what it hides.
    /// Hidden as `place(None)` does for one that keeps drawing.
    fn keep_live(&mut self, window: &Window, _frame: Bounds<Pixels>) {
        self.place(window, None);
    }
    /// Lets what lies over the page show through it and take the clicks there, and dims it under a dialog's backdrop, which
    /// then takes every click: true when it can, and false for one that is hidden instead while anything does.
    fn overlaid(&mut self, _over: &Overlaid) -> bool {
        false
    }
    /// Does `go`, the command of `token`, which `eval` and `snapshot` answer by.
    fn go(&mut self, go: &WebGo, token: u64);
    /// Its view as GPUI composites it at its place (`slot`), under whatever the window draws after it, made the first time
    /// it is asked for. None for an engine whose view lies over the window.
    fn composited(&mut self, _window: &mut Window, _cx: &mut App) -> Option<gpui::NativeView> {
        None
    }
}

/// Where an overlay lies over a web view, in the view's own points from its top left, and how round each of its corners
/// is: top left, top right, bottom right, bottom left.
#[derive(Clone, Debug, PartialEq)]
pub struct Hole {
    pub at: Bounds<Pixels>,
    pub corners: [f32; 4],
}

/// What lies over a web view: the overlays it shows through, and whether a dialog's backdrop dims all of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Overlaid {
    pub holes: Vec<Hole>,
    pub dimmed: bool,
}

impl Overlaid {
    /// As the view's AppKit frame has it, at the window's `zoom`.
    fn in_points(&self, zoom: f32) -> Self {
        let holes = self
            .holes
            .iter()
            .map(|hole| Hole {
                at: crate::ui::zoom::scale_bounds(hole.at, zoom),
                corners: hole.corners.map(|corner| corner * zoom),
            })
            .collect();
        Self { holes, dimmed: self.dimmed }
    }
}

thread_local! {
    /// The zoom each window's engines' views were last placed at.
    static PLACED_AT: RefCell<HashMap<gpui::WindowId, f32>> = RefCell::new(HashMap::new());
}

/// How round an overlay's corners are when it doesn't say, as a menu's (`ui::menu`).
const ROUND: f32 = 8.0;

/// What of a web view at `at` the overlays `covers` (menus, popovers, dialogs, tooltips, each with its corners' radius
/// when it says) lie over, under the dialogs' `backdrops`: `None` when one lies over all of it but a dialog's backdrop,
/// which dims it. An overlay's own corners are round in its hole, so the page doesn't show dark corners around a menu, and
/// a corner the page's edge cuts off is square. Overlays that overlap are cut as rectangles that don't, all square.
fn overlaid(at: Bounds<Pixels>, covers: &[(Bounds<Pixels>, Option<f32>)], backdrops: &[Bounds<Pixels>]) -> Option<Overlaid> {
    let whole = |over: &Bounds<Pixels>, of: &Bounds<Pixels>| over.intersect(of) == *of;
    let dim: Vec<_> = backdrops.iter().filter(|backdrop| whole(backdrop, &at)).collect();
    let mut over: Vec<(Bounds<Pixels>, f32)> = Vec::new();
    for (cover, round) in covers.iter().filter(|(cover, _)| cover.intersects(&at)) {
        // The layer a window's dialog is drawn in, as large as its backdrop.
        if dim.iter().any(|backdrop| whole(cover, backdrop)) {
            continue;
        }
        if whole(cover, &at) {
            return None;
        }
        // A tooltip draws twice as it comes in.
        if !over.iter().any(|(seen, _)| seen == cover) {
            over.push((*cover, round.unwrap_or(ROUND)));
        }
    }
    let dimmed = !dim.is_empty();
    let in_page = |cut: Bounds<Pixels>| Bounds::new(cut.origin - at.origin, cut.size);
    let apart = over.iter().enumerate().all(|(index, (one, _))| over[index + 1..].iter().all(|(other, _)| !one.intersects(other)));
    if !apart {
        let cuts: Vec<_> = over.iter().map(|(cover, _)| in_page(cover.intersect(&at))).collect();
        let holes = disjoint(&cuts).into_iter().map(|at| Hole { at, corners: [0.0; 4] }).collect();
        return Some(Overlaid { holes, dimmed });
    }
    let holes = over
        .iter()
        .map(|(cover, round)| {
            let cut = cover.intersect(&at);
            let round = round.min(f32::from(cut.size.width) / 2.0).min(f32::from(cut.size.height) / 2.0);
            let (top, bottom) = (cut.top() == cover.top(), cut.bottom() == cover.bottom());
            let (left, right) = (cut.left() == cover.left(), cut.right() == cover.right());
            let corner = |own: bool| if own { round } else { 0.0 };
            Hole {
                at: in_page(cut),
                corners: [corner(top && left), corner(top && right), corner(bottom && right), corner(bottom && left)],
            }
        })
        .collect();
    Some(Overlaid { holes, dimmed })
}

/// The area `rects` cover, as rectangles that don't overlap: the cells of the grid their edges make that one of them
/// covers. A page's mask cuts every rectangle it gets, and two that overlapped cut each other back in: a tooltip, which
/// draws twice as it comes in, didn't show over the page.
fn disjoint(rects: &[Bounds<Pixels>]) -> Vec<Bounds<Pixels>> {
    let edges = |of: &dyn Fn(&Bounds<Pixels>) -> [Pixels; 2]| {
        let mut edges: Vec<Pixels> = rects.iter().flat_map(of).collect();
        edges.sort_by(|a, b| f32::from(*a).total_cmp(&f32::from(*b)));
        edges.dedup();
        edges
    };
    let xs = edges(&|rect| [rect.left(), rect.right()]);
    let ys = edges(&|rect| [rect.top(), rect.bottom()]);
    let mut cells = Vec::new();
    for x in xs.windows(2) {
        for y in ys.windows(2) {
            let cell = Bounds::from_corners(gpui::point(x[0], y[0]), gpui::point(x[1], y[1]));
            if rects.iter().any(|rect| rect.contains(&cell.center())) {
                cells.push(cell);
            }
        }
    }
    cells
}

/// Makes the engine's views of a window (`host_natively`). A window without one (offscreen: tests, `pnpm shot`) draws
/// only the places.
pub trait Maker {
    /// `scripts`: the plugin may run scripts in its pages, so the page's console and requests are kept for `logs`.
    fn make(&self, profile: &Profile, keep_data: bool, scripts: bool, url: Option<&str>, told: Tell) -> Box<dyn Native>;
    /// Which engine it makes `profile`'s web views with now (`web::engine::choice`): a view made by another is made
    /// again by this one, at the address it was on.
    fn engine(&self, _profile: &Profile) -> super::engine::Kind {
        super::engine::Kind::WebKit
    }
}

struct Entry {
    profile: Profile,
    keep_data: bool,
    scripts: bool,
    url: Option<String>,
    /// How its view tells its page, which keeps the last address it told.
    tell: Tell,
    native: Option<Box<dyn Native>>,
    /// The engine that made `native`.
    engine: super::engine::Kind,
    /// What the page asked before the engine's view was made, done once it is, with each command's token.
    waiting: Vec<(WebGo, u64)>,
    /// The token of the last command done, so each runs once: a page's tokens only grow.
    token: Option<u64>,
    /// Where it shows now, and in which window.
    shown: Option<Bounds<Pixels>>,
    /// The last place it had while the page drew one, which its size stays while it is hidden.
    last: Option<Bounds<Pixels>>,
    hidden: bool,
    live: bool,
    /// Where it is kept rendering while hidden (`Native::keep_live`).
    kept: Option<Bounds<Pixels>>,
    window: Option<WindowId>,
    /// What lies over it now, and whether that shows through it (`Native::overlaid`).
    over: Overlaid,
    cuts: bool,
}

/// A view the engine made for a window a page opened, waiting for the page's node to take it (`Spec::popup`).
struct Waiting {
    id: u64,
    page: EntityId,
    profile: Profile,
    keep_data: bool,
    engine: super::engine::Kind,
    native: Box<dyn Native>,
    tell: Tell,
}

/// The most popups that wait for one page: a page that opens more than it shows as tabs loses the oldest.
const WAITING_MOST: usize = 8;

thread_local! {
    static VIEWS: RefCell<HashMap<(EntityId, SharedString), Entry>> = RefCell::default();
    /// The pages with a window of their own (`in_window`): every other page is the main window's.
    static OWN_WINDOWS: RefCell<HashMap<EntityId, WindowId>> = RefCell::default();
    static MAKERS: RefCell<HashMap<WindowId, Rc<dyn Maker>>> = RefCell::default();
    static WAITING: RefCell<Vec<Waiting>> = RefCell::default();
    static NEXT_POPUP: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
}

/// The engine made `native` for a window the view of `opener` opened at `url`, which tells its page through `tell`
/// (`Tell::for_popup`): it waits for the page's node to take it as a tab of its own, and the page hears of it.
pub fn popup(opener: &Tell, profile: &Profile, keep_data: bool, engine: super::engine::Kind, native: Box<dyn Native>, tell: Tell, url: &str, background: bool) {
    let id = NEXT_POPUP.with(|next| next.replace(next.get() + 1));
    let page = opener.page;
    let dropped = WAITING.with_borrow_mut(|waiting| {
        waiting.push(Waiting { id, page, profile: profile.clone(), keep_data, engine, native, tell });
        let of_page = waiting.iter().filter(|one| one.page == page).count();
        let oldest = waiting.iter().position(|one| one.page == page);
        (of_page > WAITING_MOST).then(|| waiting.remove(oldest.unwrap_or(0)))
    });
    drop(dropped);
    opener.tell(Heard::Popup { popup: Some(id), url: url.to_owned(), background });
}

/// The popup view `id` waiting for `page` of `profile`'s plugin, taken. It keeps its opener's store, whichever partition its
/// own node asks for: a page asked for a sign-in popup without its opener's partition, and got an empty view instead.
fn take_popup(id: u64, page: EntityId, profile: &Profile) -> Option<Waiting> {
    WAITING.with_borrow_mut(|waiting| {
        let plugin = profile.with_partition("");
        let at = waiting.iter().position(|one| one.id == id && one.page == page && one.profile.with_partition("") == plugin)?;
        Some(waiting.remove(at))
    })
}

/// Has `maker` make the engine's views of the pages shown in the window `id`.
pub(crate) fn make_with(id: WindowId, maker: Rc<dyn Maker>) {
    MAKERS.with_borrow_mut(|makers| makers.insert(id, maker));
}

/// The page `page` of `profile`'s plugin holds these web views now, from its newest tree: new ones are added, gone ones
/// end, and each command the page sends for the first time is done. An `eval` is refused unless the plugin may run
/// scripts in its pages (`scripts`, `permissions.webScripts`), and one that needs your click (`needs_click`) unless
/// `take_click` uses up a click of yours in the page.
pub fn update(page: EntityId, profile: &Profile, specs: &[Spec], told: &Told, scripts: bool, take_click: &mut dyn FnMut() -> bool) {
    // Dropped after the borrow, as a view that ends may call back.
    let mut ended = Vec::new();
    VIEWS.with_borrow_mut(|views| {
        let keep: Vec<_> = views
            .keys()
            .filter(|(of, name)| *of != page || specs.iter().any(|spec| spec.name == *name))
            .cloned()
            .collect();
        views.retain(|key, entry| {
            let kept = keep.contains(key);
            if !kept {
                ended.extend(entry.native.take());
            }
            kept
        });
        for spec in specs {
            let key = (page, spec.name.clone());
            if !views.contains_key(&key) {
                // Its popups and downloads are of its store too.
                let profile = &profile.with_partition(&spec.partition);
                // The folder is what lists a kept partition (`web::partitions`), so removing the plugin finds its store
                // and forgets it: Chromium keeps the cookies elsewhere, and WebKit by an id.
                if !spec.partition.is_empty() && spec.keep_data {
                    let _ = std::fs::create_dir_all(&profile.dir);
                }
                let mut entry = Entry {
                    profile: profile.clone(),
                    keep_data: spec.keep_data,
                    scripts,
                    url: spec.url.clone(),
                    tell: Tell::new(told.clone(), page, Some(spec.name.clone())),
                    native: None,
                    engine: super::engine::Kind::WebKit,
                    waiting: Vec::new(),
                    // A command the page sent before the view was made runs once it is.
                    token: None,
                    shown: None,
                    last: None,
                    hidden: spec.hidden,
                    live: spec.live,
                    kept: None,
                    window: None,
                    over: Overlaid::default(),
                    cuts: false,
                };
                // The view its engine made for the window another view opened, with its opener, rather than a new one
                // at its address: only one waiting for this page.
                if let Some(popup) = spec.popup.and_then(|id| take_popup(id, page, profile)) {
                    popup.tell.named(spec.name.clone());
                    (entry.profile, entry.keep_data, entry.engine, entry.tell, entry.native) = (popup.profile, popup.keep_data, popup.engine, popup.tell, Some(popup.native));
                }
                views.insert(key.clone(), entry);
            }
            let entry = views.get_mut(&key).expect("just made");
            entry.hidden = spec.hidden;
            entry.live = spec.live;
            entry.tell.popups.store(spec.popups, Ordering::Relaxed);
            entry.tell.downloads.store(spec.downloads, Ordering::Relaxed);
            // In the order sent, each past the last one run.
            for command in &spec.commands {
                if entry.token.is_some_and(|done| command.token <= done) {
                    continue;
                }
                entry.token = Some(command.token);
                // Whether it may at all; WebKit's side checks the page it is on as it runs (`gate`).
                // Answered at once on Windows, or it would wait for a view no engine makes there.
                let refused = cfg!(windows)
                    .then_some(super::NOT_ON_WINDOWS)
                    .or_else(|| super::gate(&command.go, scripts, false, true).err())
                    .or_else(|| (super::needs_click(&command.go) && !take_click()).then_some(super::NO_CLICK));
                if let Some(why) = refused {
                    let refused = Err(why.to_owned());
                    let _ = told.try_send((spec.name.clone(), Heard::Result { token: command.token, result: refused }));
                    continue;
                }
                // A downloaded file is Wings', whichever view or engine wrote it.
                if let WebGo::Download { id, act } = &command.go {
                    let result = super::downloads::act(profile, *id, *act);
                    let _ = told.try_send((spec.name.clone(), Heard::Result { token: command.token, result }));
                    continue;
                }
                match &mut entry.native {
                    Some(native) => native.go(&command.go, command.token),
                    None => entry.waiting.push((command.go.clone(), command.token)),
                }
            }
        }
    });
    drop(ended);
}

thread_local! {
    /// The keys each page takes for itself (`Page::claims`), which a Chromium page's window sends to Wings when one is
    /// pressed in it, where only the keys Wings binds go (`chromium::keys`).
    static CLAIMS: RefCell<HashMap<EntityId, Vec<(crate::page::tree::Shortcut, bool)>>> = RefCell::default();
}

thread_local! {
    /// The page whose web page last handed Wings' window a key (`key_from`), until the window hears it.
    static KEY_FROM: std::cell::Cell<Option<EntityId>> = const { std::cell::Cell::new(None) };
}

/// A key pressed in a web page of the page `page` goes to Wings' window: the page takes it when it claims it, wherever
/// Wings' own keyboard was (`Workspace::page_claims`).
pub fn key_from(page: EntityId) {
    KEY_FROM.set(Some(page));
}

/// The page whose web page handed Wings' window the key it hears now, once.
pub fn take_key_from() -> Option<EntityId> {
    KEY_FROM.take()
}

/// Notes the keys the page `page` takes for itself now, each with whether it leaves the keyboard in the page's web page
/// (`Claim::keeps_page`), none for a page that takes none.
pub fn claim(page: EntityId, keys: Vec<(crate::page::tree::Shortcut, bool)>) {
    CLAIMS.with_borrow_mut(|claims| {
        if keys.is_empty() {
            claims.remove(&page);
        } else {
            claims.insert(page, keys);
        }
    });
}

/// The keys the page `page` takes for itself, each with whether it leaves the keyboard in the page's web page.
pub fn claimed_by(page: EntityId) -> Vec<(crate::page::tree::Shortcut, bool)> {
    CLAIMS.with_borrow(|claims| claims.get(&page).cloned().unwrap_or_default())
}

/// The page `page` is the window `id`'s own, so its web views are made there, and no other page's are.
pub fn in_window(page: EntityId, id: WindowId) {
    OWN_WINDOWS.with_borrow_mut(|own| own.insert(page, id));
}

/// The window of the page `page`'s own is gone, with the page.
pub fn leave_window(page: EntityId) {
    OWN_WINDOWS.with_borrow_mut(|own| own.remove(&page));
}

/// The page `page` is gone: its web views end, and the popups that waited for it.
pub fn forget_page(page: EntityId) {
    claim(page, Vec::new());
    let ended: Vec<Entry> = VIEWS.with_borrow_mut(|views| {
        let gone: Vec<_> = views.keys().filter(|(of, _)| *of == page).cloned().collect();
        gone.into_iter().filter_map(|key| views.remove(&key)).collect()
    });
    let waited: Vec<Waiting> = WAITING.with_borrow_mut(|waiting| waiting.extract_if(.., |one| one.page == page).collect());
    drop((ended, waited));
}

fn slot_name(page: EntityId, name: &str) -> SharedString {
    format!("{}/{name}", page.as_u64()).into()
}

/// The place of the page `page`'s web view `name`, filling what holds it. It is left for the window's draw only while the
/// page is drawn as a view a piece puts on screen. A dialog of the page's own over it says where it is, as the window's
/// do, so the page shows dimmed under it. A view GPUI composites (`Native::composited`) is drawn here, so what the window
/// draws after it lies over it.
pub fn slot(page: EntityId, name: SharedString) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let piece = slots::view_piece()?;
            slots::leave_slot(window, piece, LAYER, slot_name(page, &name), bounds);
            let mut view = composited(page, &name, window, cx)?.into_any_element();
            view.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
            Some(view)
        },
        |_, view, window, cx| {
            if let Some(mut view) = view {
                view.paint(window, cx);
            }
        },
    )
    .size_full()
}

/// The composited view of the page `page`'s web view `name`, when its engine made one in this window and it shows.
fn composited(page: EntityId, name: &SharedString, window: &mut Window, cx: &mut App) -> Option<gpui::NativeView> {
    let id = window.window_handle().window_id();
    VIEWS.with_borrow_mut(|views| {
        let entry = views.get_mut(&(page, name.clone()))?;
        if entry.hidden || entry.window != Some(id) {
            return None;
        }
        entry.native.as_mut()?.composited(window, cx)
    })
}

/// Where each web view goes in the window's draw that just ended: at its place while that shows and no overlay that takes
/// clicks lies over it, else hidden. Last in the window's root, once every overlay has its place (`ui::cover`).
pub fn sync(window: &Window) -> impl IntoElement {
    let _ = window;
    canvas(|_, _, _| {}, move |_, _, window, cx| place(window, cx))
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

/// `sync`'s work, in a draw of `window`.
pub fn place(window: &Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let maker = MAKERS.with_borrow(|makers| makers.get(&id).cloned());
    // A view that is kept live before its page drew a place for it is made by the first draw of any window: an agent's
    // page put back in a tab was made in the window it came from, and went black as that closed.
    let own = OWN_WINDOWS.with_borrow(Clone::clone);
    let has_page = own.values().any(|window| *window == id);
    let places = slots::shown(id, LAYER);
    // Every overlay is a hole in a page whose engine can show through it, and a dialog's backdrop dims it; one that takes
    // clicks hides a page whose engine can't, and a tooltip leaves that one as it is, as hiding it for a tooltip made it
    // blink.
    let covers = slots::overlays(id);
    let backdrops = slots::backdrops(id);
    let mut blocking = slots::blocking_covers(id);
    blocking.extend(backdrops.iter().copied());
    // Dropped after the borrow, as a view that ends may call back.
    let mut ended = Vec::new();
    // The pages of the views made in this draw, drawn again so a view GPUI composites shows at its place.
    let mut made = Vec::new();
    // The engines' views are AppKit's, placed in the window's real points: a zoom step places each again, where it is.
    let zoom = crate::ui::zoom::of(window);
    let rezoomed = PLACED_AT.with_borrow_mut(|placed| placed.insert(id, zoom).unwrap_or(1.0) != zoom);
    let points = |bounds| crate::ui::zoom::to_points(bounds, zoom);
    VIEWS.with_borrow_mut(|views| {
        // Where each page's shown web view is, or was last while its Wings tab is in the background: a hidden one of its
        // page has that size.
        let mut sibling: HashMap<EntityId, Bounds<Pixels>> = HashMap::new();
        for ((page, name), entry) in views.iter().filter(|(_, entry)| !entry.hidden) {
            let shown = places
                .iter()
                .find(|(slot, _)| *slot == slot_name(*page, name))
                .map(|(_, slot)| slot.bounds.intersect(&slot.mask.bounds))
                .filter(|at| !at.is_empty());
            match (shown, entry.last) {
                (Some(at), _) => drop(sibling.insert(*page, at)),
                (None, Some(last)) => drop(sibling.entry(*page).or_insert(last)),
                (None, None) => {}
            }
        }
        // A page never shown yet (an agent opened it while the person looked elsewhere) has the window's size.
        let window_frame = Bounds::new(gpui::point(gpui::px(0.0), gpui::px(0.0)), window.viewport_size());
        for ((page, name), entry) in views.iter_mut() {
            let elsewhere = match own.get(page) {
                Some(window) => *window != id,
                None => has_page,
            };
            if elsewhere || entry.window.is_some_and(|window| window != id) {
                continue;
            }
            let slot = places
                .iter()
                .find(|(slot, _)| *slot == slot_name(*page, name))
                .map(|(_, slot)| slot.bounds.intersect(&slot.mask.bounds))
                .filter(|at| !at.is_empty());
            // A hidden one, or an agent's tab off screen with its Wings tab in the background: put away, an agent's
            // recording got one frame and its screenshots stopped coming, and one never shown wasn't even made.
            if entry.hidden || (entry.live && slot.is_none()) {
                // Its own frame is the page's shown view's, else the last it had or is kept at (a tab the person never
                // looked at stays live while its Wings tab is in the background), else the window's.
                let frame = sibling.get(page).copied().or(entry.last).or(entry.kept).unwrap_or(window_frame);
                let mut fresh = false;
                if entry.native.is_none() {
                    let Some(maker) = &maker else { continue };
                    entry.engine = maker.engine(&entry.profile);
                    let mut native = maker.make(&entry.profile, entry.keep_data, entry.scripts, entry.url.as_deref(), entry.tell.clone());
                    for (go, token) in entry.waiting.drain(..) {
                        native.go(&go, token);
                    }
                    entry.native = Some(native);
                    entry.window = Some(id);
                    fresh = true;
                }
                let Some(native) = &mut entry.native else { continue };
                let kept = entry.live.then_some(frame);
                if let Some(frame) = kept {
                    if entry.kept != kept || rezoomed {
                        native.keep_live(window, points(frame));
                    }
                } else if fresh || entry.shown.is_some() || entry.kept.is_some() {
                    native.place(window, None);
                }
                entry.kept = kept;
                entry.shown = None;
                continue;
            }
            // What lies over part of it shows through it where its engine can, and else hides it, as an overlay over all
            // of it does: hiding the page for a menu left it black under the menu.
            entry.last = slot.or(entry.last);
            let over = slot.and_then(|at| overlaid(at, &covers, &backdrops));
            let at = slot.filter(|_| over.is_some());
            // The profile switched engines: its page opens again in the other one, where it was.
            if let Some(maker) = &maker
                && entry.native.is_some()
                && maker.engine(&entry.profile) != entry.engine
            {
                ended.extend(entry.native.take());
                entry.shown = None;
                entry.kept = None;
                entry.over = Overlaid::default();
                entry.cuts = false;
                if let Some(at) = entry.tell.at.lock().unwrap().clone() {
                    entry.url = Some(at);
                }
            }
            if entry.native.is_none() {
                let (Some(maker), Some(_)) = (&maker, at) else { continue };
                entry.engine = maker.engine(&entry.profile);
                let mut native = maker.make(&entry.profile, entry.keep_data, entry.scripts, entry.url.as_deref(), entry.tell.clone());
                for (go, token) in entry.waiting.drain(..) {
                    native.go(&go, token);
                }
                entry.native = Some(native);
                entry.window = Some(id);
                made.push(*page);
            }
            let over = over.unwrap_or_default();
            if let Some(native) = &mut entry.native
                && (over != entry.over || rezoomed)
            {
                entry.cuts = native.overlaid(&over.in_points(zoom));
                entry.over = over;
            }
            let at = at.filter(|at| entry.cuts || !blocking.iter().any(|cover| cover.intersects(at)));
            if (entry.shown != at || entry.kept.is_some() || rezoomed)
                && let Some(native) = &mut entry.native
            {
                native.place(window, at.map(points));
                entry.shown = at;
                entry.kept = None;
            }
        }
    });
    drop(ended);
    if !made.is_empty() {
        cx.defer(move |cx| made.into_iter().for_each(|page| cx.notify(page)));
    }
}

#[cfg(all(test, feature = "test-support"))]
pub(crate) mod testing {
    //! A stand-in for the engine, which records what it was asked.

    use std::cell::RefCell;

    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    pub enum Did {
        Made { name: Option<String>, keep_data: bool, url: Option<String> },
        Placed(Option<Bounds<Pixels>>),
        /// Hidden at the frame while it keeps rendering.
        Live(Bounds<Pixels>),
        /// What lies over it, told to an engine that shows through it.
        Over(Overlaid),
        Went(WebGo, u64),
        /// Asked for its view as GPUI composites it, at its place.
        Composited,
        Ended,
    }

    #[derive(Default)]
    pub struct Record {
        pub did: Rc<RefCell<Vec<Did>>>,
        /// What each view made tells its page, by the order they were made in.
        pub tells: Rc<RefCell<Vec<Tell>>>,
        /// It says it makes views with Chromium, which a test switches.
        pub chromium: Rc<std::cell::Cell<bool>>,
        /// Its WebKit views are composited by GPUI, as WebKit's are, which a test switches.
        pub composites: Rc<std::cell::Cell<bool>>,
    }

    /// What it did, whether it shows through what lies over it, as Chromium's pages do, and its view as GPUI composites it,
    /// for one that is.
    struct Fake {
        did: Rc<RefCell<Vec<Did>>>,
        chromium: bool,
        composites: bool,
        view: Option<gpui::NativeView>,
    }

    impl Fake {
        fn new(did: Rc<RefCell<Vec<Did>>>, chromium: bool, composites: bool) -> Self {
            Self { did, chromium, composites, view: None }
        }
    }

    impl Native for Fake {
        fn place(&mut self, _: &Window, frame: Option<Bounds<Pixels>>) {
            self.did.borrow_mut().push(Did::Placed(frame));
        }
        fn keep_live(&mut self, _: &Window, frame: Bounds<Pixels>) {
            self.did.borrow_mut().push(Did::Live(frame));
        }
        fn overlaid(&mut self, over: &Overlaid) -> bool {
            if self.chromium {
                self.did.borrow_mut().push(Did::Over(over.clone()));
            }
            self.chromium || self.composites
        }
        fn go(&mut self, go: &WebGo, token: u64) {
            self.did.borrow_mut().push(Did::Went(go.clone(), token));
        }
        fn composited(&mut self, window: &mut Window, cx: &mut App) -> Option<gpui::NativeView> {
            if !self.composites {
                return None;
            }
            self.did.borrow_mut().push(Did::Composited);
            if self.view.is_none() {
                // SAFETY: the test platform's windows keep no view, only a count of them.
                self.view = unsafe { gpui::NativeView::new(std::ptr::NonNull::dangling(), window, cx) }.ok();
            }
            self.view.clone()
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            self.did.borrow_mut().push(Did::Ended);
        }
    }

    /// The profile the view `name` of `page` has, as `update` made it.
    pub fn profile_of(page: EntityId, name: &str) -> Option<Profile> {
        VIEWS.with_borrow(|views| views.get(&(page, name.into())).map(|entry| entry.profile.clone()))
    }

    /// How a view of no page on screen tells, and what it told.
    pub fn tell() -> (Tell, async_channel::Receiver<(SharedString, Heard)>) {
        let (told, heard) = async_channel::unbounded();
        (Tell::new(told, EntityId::from(1), Some("view".into())), heard)
    }

    thread_local! {
        /// The profile of the last view made, which a popup it opens has too.
        static PROFILE: RefCell<Option<Profile>> = const { RefCell::new(None) };
    }

    /// A window the view of `opener` opened at `url`, as an engine makes one: a view of its own, with the opener's
    /// profile, which waits for its page to take it, recording what is done to it in `did`. How it tells its page.
    pub fn open_popup(opener: &Tell, did: &Rc<RefCell<Vec<Did>>>, url: &str) -> Tell {
        let profile = PROFILE.with_borrow(Clone::clone).expect("a view was made");
        let tell = opener.for_popup();
        super::popup(opener, &profile, true, crate::web::engine::Kind::WebKit, Box::new(Fake::new(did.clone(), false, false)), tell.clone(), url, false);
        tell
    }

    impl Maker for Record {
        fn make(&self, profile: &Profile, keep_data: bool, _: bool, url: Option<&str>, told: Tell) -> Box<dyn Native> {
            PROFILE.with_borrow_mut(|kept| *kept = Some(profile.clone()));
            self.did.borrow_mut().push(Did::Made { name: Some(profile.plugin.clone()), keep_data, url: url.map(str::to_owned) });
            self.tells.borrow_mut().push(told);
            Box::new(Fake::new(self.did.clone(), self.chromium.get(), self.composites.get()))
        }
        fn engine(&self, _: &Profile) -> crate::web::engine::Kind {
            if self.chromium.get() { crate::web::engine::Kind::Chromium } else { crate::web::engine::Kind::WebKit }
        }
    }

    /// Records the web views of the window `id`: what was done to them, and how to tell their pages.
    pub fn record(id: WindowId) -> (Rc<RefCell<Vec<Did>>>, Rc<RefCell<Vec<Tell>>>) {
        let (did, tells, _) = record_engines(id);
        (did, tells)
    }

    /// `record`, with whether it says it makes views with Chromium, which the test switches.
    pub fn record_engines(id: WindowId) -> (Rc<RefCell<Vec<Did>>>, Rc<RefCell<Vec<Tell>>>, Rc<std::cell::Cell<bool>>) {
        let (did, tells, chromium, _) = record_all(id);
        (did, tells, chromium)
    }

    /// `record_engines`, with whether GPUI composites its WebKit views, which the test switches.
    pub fn record_all(id: WindowId) -> (Rc<RefCell<Vec<Did>>>, Rc<RefCell<Vec<Tell>>>, Rc<std::cell::Cell<bool>>, Rc<std::cell::Cell<bool>>) {
        let record = Record::default();
        let (did, tells, chromium, composites) = (record.did.clone(), record.tells.clone(), record.chromium.clone(), record.composites.clone());
        make_with(id, Rc::new(record));
        (did, tells, chromium, composites)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(id: &str, name: &str, badge: &str) -> Extension {
        Extension { id: id.into(), name: name.into(), label: format!("{name}\n  for this page"), badge: badge.into(), enabled: true, ..Extension::default() }
    }

    #[test]
    fn a_pages_extension_buttons_come_by_name_on_one_line_each_and_with_no_badge_on_a_signed_in_site() {
        let found = vec![button("b2", "react Developer Tools", ""), button("a1", "Bitwarden", "3"), button("a0", "Bitwarden", "12345678910")];
        let buttons = shown(found.clone(), false);
        let order: Vec<&str> = buttons.iter().map(|button| button.id.as_str()).collect();
        assert_eq!(order, ["a0", "a1", "b2"], "by name, then by id");
        assert_eq!(buttons[1].label, "Bitwarden for this page");
        assert_eq!((buttons[0].badge.as_str(), buttons[1].badge.as_str()), ("12345678", "3"), "a badge is a few characters");
        let long = shown(vec![button("c", &"x".repeat(500), "")], false);
        assert_eq!(long[0].name.chars().count(), 100);
        // What an extension worked out from a page signed in with imported cookies never reaches the plugin.
        assert!(shown(found, true).iter().all(|button| button.badge.is_empty()));
    }

    /// `window.open(zipUrl)` left its tab on "loading" for good. A window that held only its download closes once it is over,
    /// whichever way (stopped, failed or refused); one that showed a page of its own stays.
    #[test]
    fn a_window_that_held_only_its_download_closes_when_it_is_over() {
        let (sender, heard) = async_channel::unbounded();
        let tell = Tell::new(sender, EntityId::from(1u64), Some("pop".into()));
        let profile = Profile::of("demo", "s", std::path::Path::new("/data/plugin-storage"));
        let closed = |heard: &async_channel::Receiver<(SharedString, Heard)>| std::iter::from_fn(|| heard.try_recv().ok()).any(|(_, heard)| matches!(heard, Heard::Closed));
        let start = |close: bool| super::super::downloads::begin(&tell, &profile, "https://a.com/x.zip", "", "x.zip", close, std::rc::Rc::new(|| {})).expect("a downloads folder").0;
        let id = start(true);
        assert!(!closed(&heard), "it stays while the download runs");
        super::super::downloads::canceled(id);
        assert!(closed(&heard), "stopped: the window closes");
        let id = start(true);
        super::super::downloads::failed(id, "network");
        assert!(closed(&heard), "failed: the window closes");
        let id = start(false);
        super::super::downloads::canceled(id);
        assert!(!closed(&heard), "a window that showed a page stays");
        super::super::downloads::blocked(&tell, "https://a.com/x.zip", "", true);
        assert!(closed(&heard), "refused in a blank window: it closes");
        super::super::downloads::blocked(&tell, "https://a.com/x.zip", "", false);
        assert!(!closed(&heard));
    }

    /// Two web views of one page kept their cookies in the plugin's one store whatever they asked for, so a plugin could
    /// not keep two accounts of a site signed in at once.
    #[test]
    fn web_views_of_different_partitions_have_different_profiles() {
        let base = Profile::of("demo", "s", std::path::Path::new("/data/plugin-storage"));
        let spec = |name: &str, partition: &str| Spec {
            name: name.to_owned().into(),
            url: None,
            keep_data: true,
            partition: partition.into(),
            commands: Vec::new(),
            hidden: true,
            live: true,
            popup: None,
            popups: false,
            downloads: false,
        };
        let page = EntityId::from(u64::MAX >> 2);
        let (told, _) = async_channel::unbounded();
        update(page, &base, &[spec("a", "personal"), spec("b", "work"), spec("c", "")], &told, false, &mut || false);
        let of = |name: &str| testing::profile_of(page, name).unwrap();
        assert_eq!(of("a"), base.with_partition("personal"));
        assert_eq!(of("b"), base.with_partition("work"));
        assert_ne!(of("a"), of("b"));
        assert_eq!(of("c"), base, "no partition is the plugin's one store");
        forget_page(page);
    }

    /// A sign-in popup of a web view in a partition waited for a node of that partition, and the page's popup node, which
    /// names none, got an empty view: Google sign-in in a claude.ai artifact was a white page.
    #[test]
    fn a_popup_is_taken_by_its_node_whatever_partition_it_names_and_keeps_its_openers_store() {
        struct Nothing;
        impl Native for Nothing {
            fn place(&mut self, _: &Window, _: Option<Bounds<Pixels>>) {}
            fn go(&mut self, _: &WebGo, _: u64) {}
        }
        let base = Profile::of("demo", "s", std::path::Path::new("/data/plugin-storage"));
        let spec = |name: &str, partition: &str, popup: Option<u64>| Spec {
            name: name.to_owned().into(),
            url: None,
            keep_data: true,
            partition: partition.into(),
            commands: Vec::new(),
            hidden: true,
            live: true,
            popup,
            popups: true,
            downloads: false,
        };
        let page = EntityId::from((u64::MAX >> 2) - 2);
        let (told, heard) = async_channel::unbounded();
        update(page, &base, &[spec("artifact", "personal", None)], &told, false, &mut || false);
        let opener = Tell::new(told.clone(), page, Some("artifact".into()));
        let personal = base.with_partition("personal");
        popup(&opener, &personal, true, crate::web::engine::Kind::Chromium, Box::new(Nothing), opener.for_popup(), "https://accounts.example/", false);
        let Ok((_, Heard::Popup { popup: Some(id), .. })) = heard.try_recv() else { panic!("the page hears of its popup") };
        update(page, &base, &[spec("artifact", "personal", None), spec("popup", "", Some(id))], &told, false, &mut || false);
        assert_eq!(testing::profile_of(page, "popup"), Some(personal), "the popup keeps its opener's store");
        assert!(VIEWS.with_borrow(|views| views[&(page, "popup".into())].native.is_some()), "its node shows the popup, not an empty view");
        assert!(WAITING.with_borrow(|waiting| waiting.iter().all(|one| one.page != page)));
        forget_page(page);
    }

    /// A partition kept no folder, so removing its plugin found none to forget and left its sign-ins behind.
    #[test]
    fn a_kept_partition_is_listed_for_removal_and_one_kept_only_while_wings_runs_is_not() {
        let storage = tempfile::tempdir().unwrap();
        let base = Profile::of("demo", "s", &storage.path().join("plugin-storage"));
        let spec = |name: &str, partition: &str, keep_data: bool| Spec {
            name: name.to_owned().into(),
            url: None,
            keep_data,
            partition: partition.into(),
            commands: Vec::new(),
            hidden: true,
            live: true,
            popup: None,
            popups: false,
            downloads: false,
        };
        let page = EntityId::from((u64::MAX >> 2) - 1);
        let (told, _) = async_channel::unbounded();
        update(page, &base, &[spec("a", "personal", true), spec("b", "passing", false), spec("c", "", true)], &told, false, &mut || false);
        assert_eq!(crate::web::partitions(&base), vec!["personal".to_owned()]);
        assert_eq!(crate::web::every(&base), [base.clone(), base.with_partition("personal")], "what clearing everything clears");
        forget_page(page);
    }

    #[test]
    fn the_page_hears_its_extension_buttons_with_its_state() {
        let state = State { extensions: vec![Extension { icon: Some("ext-btn-1".into()), ..button("a1", "Bitwarden", "3") }], ..State::default() };
        let heard = serde_json::to_value(&state).unwrap();
        assert_eq!(
            heard["extensions"],
            serde_json::json!([{ "id": "a1", "name": "Bitwarden", "label": "Bitwarden\n  for this page", "icon": "ext-btn-1", "badge": "3", "enabled": true }])
        );
    }
}

#[cfg(test)]
mod holes_tests {
    use gpui::{point, px, size};

    use super::*;

    /// A menu over part of a web page is a hole in it, which the page shows through; an overlay over all of it hides it,
    /// but a dialog's backdrop, which dims it around the dialog.
    #[test]
    fn an_overlay_over_part_of_a_web_page_is_a_hole_in_it_and_a_dialog_dims_it() {
        let at = |x: f32, y: f32, w: f32, h: f32| Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        let hole = |at, corners| Hole { at, corners };
        let holes = |holes: Vec<Hole>| Some(Overlaid { holes, dimmed: false });
        let over = |covers: &[Bounds<Pixels>]| {
            let covers: Vec<_> = covers.iter().map(|cover| (*cover, None)).collect();
            overlaid(at(100.0, 50.0, 800.0, 600.0), &covers, &[])
        };
        assert_eq!(over(&[]), holes(vec![]));
        assert_eq!(over(&[at(0.0, 0.0, 50.0, 40.0)]), holes(vec![]), "an overlay beside it");
        assert_eq!(
            over(&[at(300.0, 100.0, 200.0, 150.0)]),
            holes(vec![hole(at(200.0, 50.0, 200.0, 150.0), [ROUND; 4])]),
            "a menu inside it, with its round corners"
        );
        // Only the corner the page's edges don't cut off is round.
        let menu = at(700.0, 40.0, 250.0, 60.0);
        assert_eq!(over(&[menu]), holes(vec![hole(at(600.0, 0.0, 200.0, 50.0), [0.0, 0.0, 0.0, ROUND])]));
        assert_eq!(over(&[menu, at(0.0, 0.0, 1200.0, 900.0)]), None, "an overlay over all of it");
        // A tooltip drawn twice as it comes in is one hole, which the mask cuts once.
        let tooltip = at(800.0, 40.0, 150.0, 30.0);
        assert_eq!(over(&[tooltip, tooltip]), holes(vec![hole(at(700.0, 0.0, 100.0, 20.0), [0.0, 0.0, 0.0, ROUND])]));
        // Two that overlap cover what both do, once each part.
        let cut = over(&[at(200.0, 100.0, 100.0, 100.0), at(250.0, 150.0, 100.0, 100.0)]).unwrap().holes;
        let area: f32 = cut.iter().map(|hole| f32::from(hole.at.size.width) * f32::from(hole.at.size.height)).sum();
        assert_eq!(area, 100.0 * 100.0 * 2.0 - 50.0 * 50.0);
        for (index, one) in cut.iter().enumerate() {
            assert!(cut[index + 1..].iter().all(|other| !other.at.intersects(&one.at)), "{cut:?}");
        }
        // A dialog: its layer and backdrop over the whole window, and its panel, as round as it says.
        let window = at(0.0, 0.0, 1200.0, 900.0);
        let dialog = [(window, None), (at(400.0, 250.0, 400.0, 300.0), Some(14.0))];
        assert_eq!(
            overlaid(at(100.0, 50.0, 800.0, 600.0), &dialog, &[window]),
            Some(Overlaid { holes: vec![hole(at(300.0, 200.0, 400.0, 300.0), [14.0; 4])], dimmed: true })
        );
    }
}
